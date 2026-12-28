import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type MemoExoticComponent,
  type ReactNode,
} from 'react';
import type {
  AppError,
  ContextMention,
  DomainEvent,
  EffectiveSettings,
  HarnessKind,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  OfflineQueueItem,
  ProjectSummary,
  QuotaSnapshotDto,
  RollbackStrategy,
  SlashCommandItem,
  TaskAssetSummary,
  TaskDetail,
  WorkspaceFileMatch,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  ComposerInput,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  Skeleton,
  VirtualList,
  useScopedDraft,
  type ComposerSubmissionPhase,
  type VirtualListViewportRange,
} from '../../design-system';
import {
  ApprovalCard,
  StickyApprovalBanner,
  type ApprovalSubmitRequest,
} from '../approvals';
import {
  AssetPreviewLightbox,
  ComposerAttachmentBar,
  ContextMentionPopover,
  MAX_IMAGE_ATTACHMENTS,
  MAX_IMAGE_BYTES,
  MAX_MENTIONS,
  SlashCommandPopover,
  formatMentionRangeLabel,
  isAllowedImageMime,
  mentionIdentityKey,
  parseComposerTrigger,
  replaceComposerTriggerRange,
  useScopedComposerAttachments,
  type AssetPreviewTarget,
  type ComposerTrigger,
  type DraftImageAttachment,
} from '../composer';
import '../composer/ComposerContext.css';
import { FileEditRow } from './FileEditRow';
import { MarkdownMessage } from './MarkdownMessage';
import { ReadOnlyToolGroupCapsule } from './ReadOnlyToolGroupCapsule';
import { RollbackConfirmCard } from './RollbackConfirmCard';
import { ShellExecRow } from './ShellExecRow';
import { ThinkingBlock } from './ThinkingBlock';
import { HandoffDividerCard } from '../handoff';
import { GoalRatchetHud, isRatchetViolationReason } from '../goal';
import {
  PlanApprovalCard,
  StickyPlanBanner,
  type PlanDecisionSubmitRequest,
  type StickyPlanSubmitPhase,
} from '../plans';
import {
  AgentsMdSyncCard,
  StickyAgentsMdBanner,
  SupervisorEscalationBanner,
  SupervisorNotePill,
  type AgentsMdDecisionSubmitRequest,
  type ResolveEscalationRequest,
  type StickyAgentsMdSubmitPhase,
} from '../team';
import {
  DesignAssetStreamCard,
  DesignPreviewOverlay,
  StickyDesignBanner,
  type StickyDesignSubmitPhase,
} from '../design';
import '../external-sessions/ExternalSessions.css';
import {
  QuotaDetailOverlay,
  formatResetCountdown,
  resolveQuotaRecoveryTarget,
  type QuotaRecoveryRecommendation,
} from '../quota';

function memoWhenClosed<P extends { open: boolean }>(
  Component: ComponentType<P>,
): MemoExoticComponent<ComponentType<P>> {
  return memo(Component, (prev, next) => !prev.open && !next.open);
}

const ClosedMemoDesignPreviewOverlay = memoWhenClosed(DesignPreviewOverlay);
const ClosedMemoQuotaDetailOverlay = memoWhenClosed(QuotaDetailOverlay);

function areTaskPropsEqualForStream(
  prev: TaskDetail | null | undefined,
  next: TaskDetail | null | undefined,
): boolean {
  if (Object.is(prev, next)) return true;
  if (!prev || !next) return false;
  return (
    prev.taskId === next.taskId &&
    prev.projectId === next.projectId &&
    prev.title === next.title &&
    prev.branchName === next.branchName &&
    prev.workMode === next.workMode &&
    prev.permissionLevel === next.permissionLevel &&
    prev.channelId === next.channelId &&
    prev.defaultTriple.harness === next.defaultTriple.harness &&
    prev.defaultTriple.modelId === next.defaultTriple.modelId &&
    prev.defaultTriple.effort === next.defaultTriple.effort &&
    prev.checkpoints === next.checkpoints &&
    prev.activePlan === next.activePlan &&
    prev.goalState === next.goalState &&
    prev.teamTopology?.supervisor?.activeEscalation ===
      next.teamTopology?.supervisor?.activeEscalation &&
    prev.status === next.status
  );
}

function areEngineeringStreamPropsEqual(
  prev: EngineeringStreamViewProps,
  next: EngineeringStreamViewProps,
): boolean {
  const prevKeys = Object.keys(prev) as Array<keyof EngineeringStreamViewProps>;
  const nextKeys = Object.keys(next) as Array<keyof EngineeringStreamViewProps>;
  if (prevKeys.length !== nextKeys.length) return false;
  for (const key of prevKeys) {
    if (key === 'task') {
      if (!areTaskPropsEqualForStream(prev.task, next.task)) return false;
    } else if (!Object.is(prev[key], next[key])) {
      return false;
    }
  }
  return true;
}
import {
  LAB_MOCK_ENABLED,
  MOCK_DEV_MODEL_ID,
  getHarnessAuthNotReadyVerifyCopy,
  getHarnessLoginCommand,
  getHarnessShortTag,
  getPermissionLevelLabel,
  getWorkModeLabel,
  parseHarnessDoctorReadiness,
} from '../tasks/taskValidation';
import {
  appendOptimisticSteer,
  appendOptimisticUserPrompt,
  applyLiveEventBatch,
  applySavedBlockToggles,
  createEmptyStreamState,
  markApprovalOfflineQueued,
  markAgentsMdOfflineQueued,
  markDesignAssetOfflineQueued,
  markPlanOfflineQueued,
  prependBackfillEvents,
  prunePreFailureShellToggles,
  reconcileOfflineQueuedAgentsMd,
  reconcileOfflineQueuedApprovals,
  reconcileOfflineQueuedDesignAssets,
  reconcileOfflineQueuedPlans,
  reconcileOfflineQueuedPrompts,
  removeOfflineQueuedPrompt,
  toggleAgentsMdCardBlock,
  toggleDesignAssetCardBlock,
  toggleHandoffDividerBlock,
  togglePlanCardBlock,
  toggleRolledBackBlock,
  toggleSupervisorNoteBlock,
  toggleThinkingBlock,
  toggleToolBlock,
  type SteerAnchorItem,
  type StreamBlock,
  type StreamTimelineState,
  type TurnErrorBlock,
} from './streamReducer';
import './EngineeringStreamView.css';

const DEFAULT_TASK_ID = 'task-default';
const SCROLL_STORAGE_PREFIX = 'cc-agent-scroll:';
const FILE_CACHE_STORAGE_PREFIX = 'cc-agent-file-cache:';
const INTERRUPT_TIMEOUT_MS = 5_000;
const COLD_LOAD_SKELETON_DELAY_MS = 150;

const STREAM_EVENT_KINDS: ReadonlySet<DomainEvent['kind']> = new Set([
  'turn_started',
  'turn_completed',
  'turn_failed',
  'turn_steered',
  'turn_rolled_back',
  'thinking_delta',
  'thinking_completed',
  'tool_call_started',
  'tool_call_output_delta',
  'tool_call_completed',
  'file_edited',
  'approval_requested',
  'approval_resolved',
  'approval_hibernated',
  'plan_submitted',
  'plan_decided',
  'agents_md_sync_proposed',
  'agents_md_sync_decided',
  'supervisor_noted',
  'asset_produced',
  'message_delta',
  'message_completed',
  'task_status_changed',
  'handoff_prepared',
  'executor_switched',
  'external_session_synced',
  'goal_iterated',
]);

const HARNESS_LABEL: Record<HarnessKind, string> = {
  codex: 'Codex',
  claude: 'Claude',
  droid: 'Droid',
  agy: 'AGY',
};

const HARNESS_SWITCH_TARGET_LABEL: Record<HarnessKind, string> = {
  codex: 'Codex',
  claude: 'Claude',
  droid: 'Factory Droid',
  agy: 'Antigravity',
};

function renderQuotaSwitchCtaContent(
  rec: Extract<QuotaRecoveryRecommendation, { kind: 'switch_target' }>,
): ReactNode {
  if (rec.tier.kind === 'standby_channel') {
    return (
      <span className="cc-quota-switch-cta-inner">
        <span>切换备用订阅通道 · </span>
        <span className="cc-quota-switch-channel" translate="no">
          <MiddleTruncate text={rec.channelId} />
        </span>
      </span>
    );
  }
  const targetName = HARNESS_SWITCH_TARGET_LABEL[rec.target.harness];
  if (rec.tier.kind === 'equivalence_group') {
    return (
      <span className="cc-quota-switch-cta-inner">
        <span>一键切换同等价组执行器 · </span>
        <span translate="no">{targetName}</span>
      </span>
    );
  }
  return (
    <span className="cc-quota-switch-cta-inner">
      <span>按项目降级链切换 · </span>
      <span translate="no">{targetName}</span>
    </span>
  );
}

const CLOCK_TIME_FORMATTER = new Intl.DateTimeFormat('zh-CN', {
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hour12: false,
});

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function isCoarseOrMobile(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(max-width: 767px), (pointer: coarse)').matches;
}

function formatClockTime(tsMs: number): string {
  try {
    return CLOCK_TIME_FORMATTER.format(new Date(tsMs));
  } catch {
    return '--:--:--';
  }
}

function readSavedScrollOffset(scopeKey: string): number | undefined {
  try {
    const raw = localStorage.getItem(`${SCROLL_STORAGE_PREFIX}${scopeKey}`);
    if (raw === null) return undefined;
    const parsed = Number(raw);
    return Number.isFinite(parsed) && parsed >= 0 ? parsed : undefined;
  } catch {
    return undefined;
  }
}

function writeSavedScrollOffset(scopeKey: string, offsetPx: number): void {
  try {
    const clamped = Math.max(0, Math.round(offsetPx));
    localStorage.setItem(`${SCROLL_STORAGE_PREFIX}${scopeKey}`, String(clamped));
  } catch {
    // Ignore restricted storage mode
  }
}

function writeScopedDraftIfEmpty(scopeKey: string, text: string): void {
  if (!text) return;
  try {
    const key = `cc-agent-draft:${scopeKey}`;
    if (!localStorage.getItem(key)) {
      localStorage.setItem(key, text);
    }
  } catch {
    // Ignore restricted storage mode
  }
}

function readCachedWorkspaceFiles(scopeKey: string): WorkspaceFileMatch[] | null {
  try {
    const raw = localStorage.getItem(`${FILE_CACHE_STORAGE_PREFIX}${scopeKey}`);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return null;
    const valid = parsed.filter(
      (item): item is WorkspaceFileMatch =>
        typeof item === 'object' &&
        item !== null &&
        typeof (item as WorkspaceFileMatch).relPath === 'string' &&
        typeof (item as WorkspaceFileMatch).isDir === 'boolean' &&
        typeof (item as WorkspaceFileMatch).score === 'number',
    );
    return valid.length > 0 ? valid : null;
  } catch {
    return null;
  }
}

function writeCachedWorkspaceFiles(scopeKey: string, items: WorkspaceFileMatch[]): void {
  if (items.length === 0) return;
  try {
    localStorage.setItem(`${FILE_CACHE_STORAGE_PREFIX}${scopeKey}`, JSON.stringify(items.slice(0, 60)));
  } catch {
    // Ignore restricted storage mode
  }
}

function reconstructReadyAttachments(
  assetHashes: readonly string[],
  thumbMap: Readonly<Record<string, string>>,
): DraftImageAttachment[] {
  return assetHashes.map((blake3Hex, idx) => ({
    id: `restored-${blake3Hex.slice(0, 12)}-${idx}`,
    name: `附件图片 ${idx + 1}.png`,
    mime: 'image/png',
    byteLen: 0,
    status: 'ready',
    progressPct: 100,
    blake3Hex,
    relPath: `.agents/task/assets/input-${blake3Hex}.png`,
    previewUrl: thumbMap[blake3Hex] ?? null,
    errorMessage: null,
  }));
}

export interface StreamHostCache {
  timelines: Map<string, StreamTimelineState>;
  scrollOffsets: Map<string, number>;
  hydratedColdScopes: Set<string>;
  /** CS-07 / S-11 §4.1: `userToggled` expanded state persisted in memory per `hostId:taskId` -> `blockId`. */
  toggledBlocks: Map<string, Map<string, boolean>>;
}

export function createStreamHostCache(): StreamHostCache {
  return {
    timelines: new Map(),
    scrollOffsets: new Map(),
    hydratedColdScopes: new Set(),
    toggledBlocks: new Map(),
  };
}

export type InlineOfflineRevokeOutcome = 'removed' | 'already_consumed' | 'failed';

export interface RestoredDraftInjection {
  token: number;
  text: string;
  targetTaskId?: string;
}

export interface AutoSubmitTurnInjection {
  token: number;
  prompt: string;
  targetTaskId: string;
}

export interface EngineeringStreamViewProps {
  host: HostSummary;
  snapshot: HostConnectionSnapshot | null;
  offlineQueue?: readonly OfflineQueueItem[];
  taskId?: string;
  task?: TaskDetail | null;
  hostCache?: StreamHostCache;
  quotas?: readonly QuotaSnapshotDto[];
  doctorReport?: HostDoctorReport | null;
  effectiveSettings?: EffectiveSettings | null;
  project?: ProjectSummary | null;
  restoredDraftInjection?: RestoredDraftInjection | null;
  autoSubmitTurnInjection?: AutoSubmitTurnInjection | null;
  onRunningChange?: (running: boolean) => void;
  onCopyDraftToNewTask?: (draftText: string) => void;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<InlineOfflineRevokeOutcome>;
  onReconnectHost?: () => Promise<void>;
  onOpenOfflineQueue?: () => void;
  onOpenHostDoctor?: () => void;
  onOpenQuotaSettings?: () => void;
  onOpenHandoffSwitcher?: () => void;
  onOpenGoalContract?: () => void;
  onControlGoal?: (
    action: import('../../bridge/generated').GoalControlAction,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
  onOpenDiffFile?: (relPath: string) => void;
  /** Desktop `HARNESS_AUTH_EXPIRED` recovery: open right-pane PTY & prefill `agy login` / `claude login` without newline (`S-17` §三 row 4). */
  onOpenTerminalRelogin?: (commandText: string) => void;
  /** Mobile `HARNESS_AUTH_EXPIRED` optional recovery: switch mobile pane to `终端` tab (`S-17` §四 4.1). */
  onOpenMobileTerminalPane?: () => void;
  /** Cross-host FTS5 `Cmd+K` jump target anchor (`S-31` §一 #1 & §三 row 4). */
  focusEventAnchor?: { eventSeq: number; nonce: number } | null;
  onConsumeFocusEventAnchor?: () => void;
  /** Non-intrusive slot rendered immediately above `ComposerInput` (e.g. `S-39` *MGM* routing pill). */
  composerHeaderSlot?: ReactNode;
  /** Zero-project guided onboarding triggers (`HF-02`). */
  onOpenAddProjectMode?: (mode: 'local' | 'clone') => void;
  /** Enforces project registration before dispatching turns when no task/project is bound (defaults to `!LAB_MOCK_ENABLED`). */
  requireProjectForSend?: boolean;
}

/**
 * Single-column centered bubble-less engineering stream (`S-06`):
 * - Desktop max reading width `860px`; Mobile `100%` width (`16px` horizontal padding via shell).
 * - Q2 3-tier async send envelope (`0-150ms` silent lock -> `150ms-5s` phase copy -> `>5s` dual escape hatch).
 * - Q3 `< 32px` sticky-bottom lock + unread pill + `userToggled = true` permanent manual-expand immunity.
 * - Q4 `hostId:taskId` scoped draft & scroll persistence + upward `fetchEventsBefore` zero-jump backfill.
 */
export const EngineeringStreamView = memo(function EngineeringStreamView({
  host,
  snapshot,
  offlineQueue = [],
  taskId: explicitTaskId,
  task = null,
  hostCache,
  quotas = [],
  doctorReport = null,
  effectiveSettings = null,
  project = null,
  restoredDraftInjection,
  autoSubmitTurnInjection,
  onRunningChange,
  onCopyDraftToNewTask,
  onRevokeOfflineCmd,
  onReconnectHost,
  onOpenOfflineQueue,
  onOpenHostDoctor,
  onOpenQuotaSettings,
  onOpenHandoffSwitcher,
  onOpenGoalContract,
  onControlGoal,
  onOpenDiffFile,
  onOpenTerminalRelogin,
  onOpenMobileTerminalPane,
  focusEventAnchor = null,
  onConsumeFocusEventAnchor,
  composerHeaderSlot = null,
  onOpenAddProjectMode,
  requireProjectForSend = !LAB_MOCK_ENABLED,
}: EngineeringStreamViewProps) {
  const bridge = useClientBridge();
  const taskId = explicitTaskId ?? task?.taskId ?? DEFAULT_TASK_ID;
  const scopeKey = `${host.hostId}:${taskId}`;
  const [draft, setDraft] = useScopedDraft(scopeKey);
  const { mentions, attachments, setMentions, setAttachments } = useScopedComposerAttachments(
    scopeKey,
    host.hostId,
    bridge,
  );
  const [activeTrigger, setActiveTrigger] = useState<ComposerTrigger | null>(null);
  const [mentionItems, setMentionItems] = useState<WorkspaceFileMatch[]>([]);
  const [mentionLoading, setMentionLoading] = useState(false);
  const [slashItems, setSlashItems] = useState<SlashCommandItem[]>([]);
  const [menuActiveIndex, setMenuActiveIndex] = useState(0);
  const [previewTarget, setPreviewTarget] = useState<AssetPreviewTarget | null>(null);
  const [sessionResetNotice, setSessionResetNotice] = useState<string | null>(null);
  const [pendingRollbackTurnSeq, setPendingRollbackTurnSeq] = useState<number | null>(null);
  const [rollingBack, setRollingBack] = useState(false);
  const [rollbackDriftError, setRollbackDriftError] = useState<AppError | null>(null);
  const [rollbackGeneralError, setRollbackGeneralError] = useState<AppError | null>(null);
  const [rollbackRestoredBanner, setRollbackRestoredBanner] = useState<string | null>(null);
  const [pendingRollbackDraftRestore, setPendingRollbackDraftRestore] = useState<{
    prompt: string;
    mentions: ContextMention[];
    assetHashes: string[];
  } | null>(null);
  const [resolvedThumbUrls, setResolvedThumbUrls] = useState<Record<string, string>>({});
  const [viewportRange, setViewportRange] = useState<VirtualListViewportRange>({
    firstVisibleIndex: 0,
    lastVisibleIndex: Number.MAX_SAFE_INTEGER,
  });
  const [highlightedApprovalId, setHighlightedApprovalId] = useState<string | null>(null);
  const [highlightedEventSeq, setHighlightedEventSeq] = useState<number | null>(null);
  const [anchorUnavailableSeq, setAnchorUnavailableSeq] = useState<number | null>(null);
  const [coldHydratedTick, setColdHydratedTick] = useState(0);
  const [anchorFetchSettledTick, setAnchorFetchSettledTick] = useState(0);
  const coldHydrationSettledScopeRef = useRef<Set<string>>(new Set());
  const eventAnchorHighlightTimerRef = useRef<number | null>(null);
  const lastFetchedAnchorNonceRef = useRef<number | null>(null);
  const fetchingAnchorNonceRef = useRef<number | null>(null);
  const activeAnchorNonceRef = useRef<number | null>(focusEventAnchor?.nonce ?? null);
  activeAnchorNonceRef.current = focusEventAnchor?.nonce ?? null;
  const [highlightedPlanId, setHighlightedPlanId] = useState<string | null>(null);
  const [highlightedAgentsMdId, setHighlightedAgentsMdId] = useState<string | null>(null);
  const [highlightedDesignHash, setHighlightedDesignHash] = useState<string | null>(null);
  const [streamPreviewDesignHash, setStreamPreviewDesignHash] = useState<string | null>(null);
  const [streamPreviewUrlState, setStreamPreviewUrlState] = useState<{
    blake3Hex: string | null;
    loading: boolean;
    error: string | null;
  }>({ blake3Hex: null, loading: false, error: null });
  const streamPreviewUrlReqRef = useRef(0);
  const [stickyPlanSubmitState, setStickyPlanSubmitState] = useState<{
    planId: string | null;
    phase: StickyPlanSubmitPhase;
  }>({ planId: null, phase: 'idle' });
  const [stickyAgentsMdSubmitState, setStickyAgentsMdSubmitState] = useState<{
    proposalId: string | null;
    phase: StickyAgentsMdSubmitPhase;
  }>({ proposalId: null, phase: 'idle' });
  const [stickyDesignSubmitState, setStickyDesignSubmitState] = useState<{
    blake3Hex: string | null;
    phase: StickyDesignSubmitPhase;
  }>({ blake3Hex: null, phase: 'idle' });
  const scrollToIndexRef = useRef<((index: number) => void) | null>(null);
  const scrollToBottomRef = useRef<(() => void) | null>(null);
  const userScrollBottomRafRef = useRef<number | null>(null);
  const highlightTimerRef = useRef<number | null>(null);
  const planHighlightTimerRef = useRef<number | null>(null);
  const agentsMdHighlightTimerRef = useRef<number | null>(null);
  const designHighlightTimerRef = useRef<number | null>(null);
  const stickyPlanPhaseTimerRef = useRef<number | null>(null);
  const stickyPlanSlowTimerRef = useRef<number | null>(null);
  const stickyPlanGenRef = useRef(0);
  const stickyAgentsMdPhaseTimerRef = useRef<number | null>(null);
  const stickyAgentsMdSlowTimerRef = useRef<number | null>(null);
  const stickyAgentsMdGenRef = useRef(0);
  const stickyDesignPhaseTimerRef = useRef<number | null>(null);
  const stickyDesignSlowTimerRef = useRef<number | null>(null);
  const stickyDesignGenRef = useRef(0);

  const imeComposingRef = useRef(false);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const setDraftRef = useRef(setDraft);
  setDraftRef.current = setDraft;
  const setMentionsRef = useRef(setMentions);
  setMentionsRef.current = setMentions;
  const setAttachmentsRef = useRef(setAttachments);
  setAttachmentsRef.current = setAttachments;
  const taskIdRef = useRef(taskId);
  taskIdRef.current = taskId;
  const mentionsRef = useRef<ContextMention[]>(mentions);
  mentionsRef.current = mentions;
  const attachmentsRef = useRef<DraftImageAttachment[]>(attachments);
  attachmentsRef.current = attachments;
  const uploadControllersRef = useRef<Map<string, AbortController>>(new Map());
  const cachedWorkspaceFilesRef = useRef<Map<string, WorkspaceFileMatch[]>>(new Map());
  const resolvedThumbUrlsRef = useRef<Record<string, string>>(resolvedThumbUrls);
  resolvedThumbUrlsRef.current = resolvedThumbUrls;
  const inFlightMentionsRef = useRef<ContextMention[]>([]);
  const inFlightAttachmentsRef = useRef<DraftImageAttachment[]>([]);

  const fallbackCacheRef = useRef<StreamHostCache | null>(null);
  if (!fallbackCacheRef.current) {
    fallbackCacheRef.current = createStreamHostCache();
  }
  const activeCache = hostCache ?? fallbackCacheRef.current;
  const streamCacheRef = useRef<Map<string, StreamTimelineState>>(activeCache.timelines);
  streamCacheRef.current = activeCache.timelines;
  const inMemoryScrollOffsetsRef = useRef<Map<string, number>>(activeCache.scrollOffsets);
  inMemoryScrollOffsetsRef.current = activeCache.scrollOffsets;
  const hydratedColdScopesRef = useRef<Set<string>>(activeCache.hydratedColdScopes);
  hydratedColdScopesRef.current = activeCache.hydratedColdScopes;
  const toggledBlocksRef = useRef<Map<string, Map<string, boolean>>>(activeCache.toggledBlocks);
  toggledBlocksRef.current = activeCache.toggledBlocks;

  const scrollSaveTimersRef = useRef<Map<string, number>>(new Map());
  const pendingScrollSavesRef = useRef<Map<string, number>>(new Map());
  const scopeKeyRef = useRef(scopeKey);
  scopeKeyRef.current = scopeKey;

  const [streamState, setStreamState] = useState<{
    scopeKey: string;
    timeline: StreamTimelineState;
  }>(() => ({
    scopeKey,
    timeline: streamCacheRef.current.get(scopeKey) ?? createEmptyStreamState(),
  }));
  // Zero-bleed synchronous `< 2 ms` task switch: serve cached target timeline on the very first render frame
  const stream: StreamTimelineState =
    streamState.scopeKey === scopeKey
      ? streamState.timeline
      : (streamCacheRef.current.get(scopeKey) ?? createEmptyStreamState());
  const [coldLoading, setColdLoading] = useState(false);
  const [submissionPhase, setSubmissionPhase] = useState<ComposerSubmissionPhase>('idle');
  const [phaseText, setPhaseText] = useState<string | undefined>(undefined);
  const [interrupting, setInterrupting] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [hasMoreHistory, setHasMoreHistory] = useState(true);
  const [streamActionError, setStreamActionError] = useState<AppError | null>(null);
  const [viewportHeight, setViewportHeight] = useState(460);
  const [isMobileViewport, setIsMobileViewport] = useState<boolean>(isCoarseOrMobile);
  const [softPreemptNowMs, setSoftPreemptNowMs] = useState<number>(() => Date.now());
  const [forcePreemptingSteerId, setForcePreemptingSteerId] = useState<string | null>(null);
  const [authResumeState, setAuthResumeState] = useState<{
    blockId: string | null;
    phase: 'idle' | 'silent' | 'inline' | 'stalled';
  }>({ blockId: null, phase: 'idle' });
  const [authGuardNoticeByBlock, setAuthGuardNoticeByBlock] = useState<Record<string, string>>({});
  const authResumeTimerRef = useRef<number | null>(null);
  const authResumeStalledTimerRef = useRef<number | null>(null);
  const authResumeAttemptRef = useRef(0);
  const [quotaSwitchState, setQuotaSwitchState] = useState<{
    blockId: string | null;
    phase: 'idle' | 'silent' | 'inline' | 'stalled';
  }>({ blockId: null, phase: 'idle' });
  const [quotaSwitchNoticeByBlock, setQuotaSwitchNoticeByBlock] = useState<Record<string, string>>(
    {},
  );
  const [quotaCountdownNowMs, setQuotaCountdownNowMs] = useState<number>(() => Date.now());
  const [quotaDetailOpen, setQuotaDetailOpen] = useState(false);
  const quotaSwitchTimerRef = useRef<number | null>(null);
  const quotaSwitchStalledTimerRef = useRef<number | null>(null);
  const quotaSwitchAttemptRef = useRef(0);

  const viewportHostRef = useRef<HTMLDivElement | null>(null);
  const composerTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const composerFileInputRef = useRef<HTMLInputElement | null>(null);
  const sendAttemptIdRef = useRef(0);
  const rollbackAttemptRef = useRef(0);
  const scopeGenRef = useRef(0);
  const inFlightDraftRef = useRef('');
  const lastFailedActionRef = useRef<
    | { kind: 'send_turn' | 'steer_turn'; text: string }
    | { kind: 'reset_task_session' }
    | null
  >(null);
  const phaseTimerRef = useRef<number | null>(null);
  const escapeTimerRef = useRef<number | null>(null);
  const interruptTimerRef = useRef<number | null>(null);
  const coldLoadTimerRef = useRef<number | null>(null);
  const loadingOlderRef = useRef(false);
  const hasMoreHistoryRef = useRef(true);
  const earliestSeqRef = useRef<number | null>(null);
  const hostAliasRef = useRef(host.alias);
  hostAliasRef.current = host.alias;

  earliestSeqRef.current = stream.earliestEventSeq;
  hasMoreHistoryRef.current = hasMoreHistory;

  const commitScopeStream = useCallback(
    (targetScope: string, updater: (prev: StreamTimelineState) => StreamTimelineState) => {
      const prev = streamCacheRef.current.get(targetScope) ?? createEmptyStreamState();
      const rawNext = updater(prev);
      const savedToggles = toggledBlocksRef.current.get(targetScope);
      if (savedToggles) {
        prunePreFailureShellToggles(prev, rawNext, savedToggles);
      }
      const next = savedToggles ? applySavedBlockToggles(rawNext, savedToggles) : rawNext;
      streamCacheRef.current.set(targetScope, next);
      if (scopeKeyRef.current === targetScope) {
        setStreamState({ scopeKey: targetScope, timeline: next });
      }
    },
    [],
  );

  const [showDroidColdBootStage, setShowDroidColdBootStage] = useState(false);

  const isDroidColdBootPending = useMemo(() => {
    if (!task || task.defaultTriple.harness !== 'droid') return false;
    if (LAB_MOCK_ENABLED && task.defaultTriple.modelId === MOCK_DEV_MODEL_ID) return false;
    if (!stream.running || stream.activeTurnSeq === null) return false;
    const activeSeq = stream.activeTurnSeq;
    for (let i = stream.blocks.length - 1; i >= 0; i -= 1) {
      const b = stream.blocks[i]!;
      if (b.kind === 'user_prompt' && b.turnSeq === activeSeq) {
        return true;
      }
      if (
        b.kind === 'thinking' ||
        b.kind === 'assistant_message' ||
        b.kind === 'readonly_tool_group' ||
        b.kind === 'file_edit_row' ||
        b.kind === 'shell_exec_row' ||
        b.kind === 'approval_card' ||
        b.kind === 'turn_error'
      ) {
        if (b.turnSeq === activeSeq || b.turnSeq === null) {
          return false;
        }
      }
    }
    return true;
  }, [task, stream.running, stream.activeTurnSeq, stream.blocks]);

  // CS-03 Q2: 0–150 ms silent anti-flicker -> >= 150 ms non-blocking Droid cold-boot stage hint
  useEffect(() => {
    if (!isDroidColdBootPending) {
      setShowDroidColdBootStage(false);
      return;
    }
    const timer = window.setTimeout(() => {
      setShowDroidColdBootStage(true);
    }, 150);
    return () => window.clearTimeout(timer);
  }, [isDroidColdBootPending, scopeKey]);

  const initialScrollTop = useMemo(
    () => inMemoryScrollOffsetsRef.current.get(scopeKey) ?? readSavedScrollOffset(scopeKey),
    [scopeKey],
  );

  const clearSendTimers = useCallback(() => {
    if (phaseTimerRef.current !== null) {
      window.clearTimeout(phaseTimerRef.current);
      phaseTimerRef.current = null;
    }
    if (escapeTimerRef.current !== null) {
      window.clearTimeout(escapeTimerRef.current);
      escapeTimerRef.current = null;
    }
  }, []);

  const clearInterruptTimer = useCallback(() => {
    if (interruptTimerRef.current !== null) {
      window.clearTimeout(interruptTimerRef.current);
      interruptTimerRef.current = null;
    }
  }, []);

  const clearAuthResumeTimers = useCallback(() => {
    if (authResumeTimerRef.current !== null) {
      window.clearTimeout(authResumeTimerRef.current);
      authResumeTimerRef.current = null;
    }
    if (authResumeStalledTimerRef.current !== null) {
      window.clearTimeout(authResumeStalledTimerRef.current);
      authResumeStalledTimerRef.current = null;
    }
  }, []);

  const clearQuotaSwitchTimers = useCallback(() => {
    if (quotaSwitchTimerRef.current !== null) {
      window.clearTimeout(quotaSwitchTimerRef.current);
      quotaSwitchTimerRef.current = null;
    }
    if (quotaSwitchStalledTimerRef.current !== null) {
      window.clearTimeout(quotaSwitchStalledTimerRef.current);
      quotaSwitchStalledTimerRef.current = null;
    }
  }, []);

  const hasUnresolvedQuotaError = useMemo(
    () =>
      stream.blocks.some(
        (b) =>
          b.kind === 'turn_error' &&
          !b.resolvedByResume &&
          !b.resolvedBySwitch &&
          (b.error.code === 'RATE_LIMIT_EXHAUSTED' || b.error.code === 'HARNESS_AUTH_EXPIRED'),
      ),
    [stream.blocks],
  );

  useEffect(() => {
    if (!hasUnresolvedQuotaError) return;
    setQuotaCountdownNowMs(Date.now());
    const id = window.setInterval(() => {
      setQuotaCountdownNowMs(Date.now());
    }, 1_000);
    return () => window.clearInterval(id);
  }, [hasUnresolvedQuotaError]);

  useEffect(() => {
    return () => {
      clearQuotaSwitchTimers();
    };
  }, [clearQuotaSwitchTimers]);

  const flushAllPendingScrollOffsets = useCallback(() => {
    for (const timer of scrollSaveTimersRef.current.values()) {
      window.clearTimeout(timer);
    }
    scrollSaveTimersRef.current.clear();
    for (const [key, offsetPx] of pendingScrollSavesRef.current.entries()) {
      writeSavedScrollOffset(key, offsetPx);
    }
    pendingScrollSavesRef.current.clear();
  }, []);

  // Switch task stream synchronously (< 2 ms warm cache hit; cold tasks hydrate once via `fetchEventsBefore`)
  useEffect(() => {
    flushAllPendingScrollOffsets();
    clearSendTimers();
    clearInterruptTimer();
    if (coldLoadTimerRef.current !== null) {
      window.clearTimeout(coldLoadTimerRef.current);
      coldLoadTimerRef.current = null;
    }
    sendAttemptIdRef.current += 1;
    rollbackAttemptRef.current += 1;
    const gen = ++scopeGenRef.current;
    lastFailedActionRef.current = null;
    inFlightDraftRef.current = '';
    inFlightMentionsRef.current = [];
    inFlightAttachmentsRef.current = [];
    setSubmissionPhase('idle');
    setPhaseText(undefined);
    setInterrupting(false);
    setLoadingOlder(false);
    loadingOlderRef.current = false;
    setHasMoreHistory(true);
    setStreamActionError(null);
    setActiveTrigger(null);
    setMentionItems([]);
    setSlashItems([]);
    setMenuActiveIndex(0);
    setPreviewTarget(null);
    setSessionResetNotice(null);
    setPendingRollbackTurnSeq(null);
    setRollingBack(false);
    setRollbackDriftError(null);
    setRollbackGeneralError(null);
    setRollbackRestoredBanner(null);
    setPendingRollbackDraftRestore(null);
    authResumeAttemptRef.current += 1;
    clearAuthResumeTimers();
    quotaSwitchAttemptRef.current += 1;
    clearQuotaSwitchTimers();
    if (userScrollBottomRafRef.current !== null) {
      window.cancelAnimationFrame(userScrollBottomRafRef.current);
      userScrollBottomRafRef.current = null;
    }
    setForcePreemptingSteerId(null);
    setAuthResumeState({ blockId: null, phase: 'idle' });
    setAuthGuardNoticeByBlock({});
    setQuotaSwitchState({ blockId: null, phase: 'idle' });
    setQuotaSwitchNoticeByBlock({});
    setQuotaDetailOpen(false);
    if (eventAnchorHighlightTimerRef.current !== null) {
      window.clearTimeout(eventAnchorHighlightTimerRef.current);
      eventAnchorHighlightTimerRef.current = null;
    }
    lastFetchedAnchorNonceRef.current = null;
    fetchingAnchorNonceRef.current = null;
    setHighlightedEventSeq(null);
    setAnchorUnavailableSeq(null);
    setHighlightedPlanId(null);
    setHighlightedAgentsMdId(null);
    setHighlightedDesignHash(null);
    setStreamPreviewDesignHash(null);
    streamPreviewUrlReqRef.current += 1;
    setStreamPreviewUrlState({ blake3Hex: null, loading: false, error: null });
    stickyPlanGenRef.current += 1;
    if (stickyPlanPhaseTimerRef.current !== null) {
      window.clearTimeout(stickyPlanPhaseTimerRef.current);
      stickyPlanPhaseTimerRef.current = null;
    }
    if (stickyPlanSlowTimerRef.current !== null) {
      window.clearTimeout(stickyPlanSlowTimerRef.current);
      stickyPlanSlowTimerRef.current = null;
    }
    setStickyPlanSubmitState({ planId: null, phase: 'idle' });
    stickyAgentsMdGenRef.current += 1;
    if (stickyAgentsMdPhaseTimerRef.current !== null) {
      window.clearTimeout(stickyAgentsMdPhaseTimerRef.current);
      stickyAgentsMdPhaseTimerRef.current = null;
    }
    if (stickyAgentsMdSlowTimerRef.current !== null) {
      window.clearTimeout(stickyAgentsMdSlowTimerRef.current);
      stickyAgentsMdSlowTimerRef.current = null;
    }
    setStickyAgentsMdSubmitState({ proposalId: null, phase: 'idle' });
    stickyDesignGenRef.current += 1;
    if (stickyDesignPhaseTimerRef.current !== null) {
      window.clearTimeout(stickyDesignPhaseTimerRef.current);
      stickyDesignPhaseTimerRef.current = null;
    }
    if (stickyDesignSlowTimerRef.current !== null) {
      window.clearTimeout(stickyDesignSlowTimerRef.current);
      stickyDesignSlowTimerRef.current = null;
    }
    setStickyDesignSubmitState({ blake3Hex: null, phase: 'idle' });

    const cached = streamCacheRef.current.get(scopeKey);
    if (cached) {
      setStreamState({ scopeKey, timeline: cached });
      setColdLoading(false);
    } else {
      setStreamState({ scopeKey, timeline: createEmptyStreamState() });
      setColdLoading(false);
    }

    if (hydratedColdScopesRef.current.has(scopeKey)) {
      coldHydrationSettledScopeRef.current.add(scopeKey);
      return;
    }
    coldHydrationSettledScopeRef.current.delete(scopeKey);

    const beforeSeq = cached?.earliestEventSeq ?? Number.MAX_SAFE_INTEGER;
    if (!cached || cached.blocks.length === 0) {
      coldLoadTimerRef.current = window.setTimeout(() => {
        if (scopeGenRef.current === gen) {
          setColdLoading(true);
        }
      }, COLD_LOAD_SKELETON_DELAY_MS);
    }

    void bridge
      .fetchEventsBefore(host.hostId, taskId, beforeSeq, 100)
      .then((older) => {
        if (scopeGenRef.current !== gen) return;
        hydratedColdScopesRef.current.add(scopeKey);
        if (older.length > 0) {
          commitScopeStream(scopeKey, (prev) =>
            prependBackfillEvents(prev, older, hostAliasRef.current),
          );
        } else {
          if (!streamCacheRef.current.has(scopeKey)) {
            streamCacheRef.current.set(scopeKey, createEmptyStreamState());
          }
          setHasMoreHistory(false);
        }
      })
      .catch(() => {
        // Non-fatal cold fetch failure: allow retry on revisit
      })
      .finally(() => {
        if (coldLoadTimerRef.current !== null) {
          window.clearTimeout(coldLoadTimerRef.current);
          coldLoadTimerRef.current = null;
        }
        if (scopeGenRef.current === gen) {
          coldHydrationSettledScopeRef.current.add(scopeKey);
          setColdLoading(false);
          setColdHydratedTick((tick) => tick + 1);
        }
      });

    return () => {
      scopeGenRef.current += 1;
      if (coldLoadTimerRef.current !== null) {
        window.clearTimeout(coldLoadTimerRef.current);
        coldLoadTimerRef.current = null;
      }
    };
  }, [
    scopeKey,
    host.hostId,
    taskId,
    bridge,
    commitScopeStream,
    flushAllPendingScrollOffsets,
    clearSendTimers,
    clearInterruptTimer,
    clearAuthResumeTimers,
    clearQuotaSwitchTimers,
  ]);

  // Reconcile offline-queued stream blocks across ALL cached task scopes on this host (`CS-07`)
  useEffect(() => {
    const activeIds = new Set(offlineQueue.map((item) => item.clientCmdId));
    for (const [cachedScope, cachedTimeline] of streamCacheRef.current.entries()) {
      const nextPrompts = reconcileOfflineQueuedPrompts(cachedTimeline, activeIds);
      const nextApprovals = reconcileOfflineQueuedApprovals(nextPrompts, activeIds);
      const nextPlans = reconcileOfflineQueuedPlans(nextApprovals, activeIds);
      const nextAgents = reconcileOfflineQueuedAgentsMd(nextPlans, activeIds);
      const next = reconcileOfflineQueuedDesignAssets(nextAgents, activeIds);
      if (next !== cachedTimeline) {
        streamCacheRef.current.set(cachedScope, next);
        if (cachedScope === scopeKeyRef.current) {
          setStreamState({ scopeKey: cachedScope, timeline: next });
        }
      }
    }
  }, [offlineQueue]);

  // Apply externally injected restored draft (e.g. `OfflineSkippedBanner` -> `[恢复原草稿至输入框]` or `S-09` copy-draft)
  const lastInjectedTokenRef = useRef<number>(0);
  useEffect(() => {
    if (!restoredDraftInjection) return;
    if (restoredDraftInjection.targetTaskId && restoredDraftInjection.targetTaskId !== taskId) {
      return;
    }
    if (restoredDraftInjection.token === lastInjectedTokenRef.current) return;
    lastInjectedTokenRef.current = restoredDraftInjection.token;
    setDraft(restoredDraftInjection.text);
    if (!isCoarseOrMobile()) {
      window.requestAnimationFrame(() => {
        composerTextareaRef.current?.focus();
      });
    }
  }, [restoredDraftInjection, taskId, setDraft]);

  // Subscribe once per Host so live events hydrate active & background tasks and cancel clears running state
  useEffect(() => {
    const unsubscribe = bridge.subscribeEvents(host.hostId, (batch) => {
      const grouped = new Map<string, typeof batch>();
      const terminatedTaskIds = new Set<string>();
      for (const ev of batch) {
        if (
          ev.event.kind === 'task_status_changed' &&
          ev.taskId &&
          (ev.event.status === 'cancelled' || ev.event.status === 'completed')
        ) {
          terminatedTaskIds.add(ev.taskId);
          continue;
        }
        if (ev.event.kind === 'task_status_changed') {
          const targetTaskId = ev.taskId ?? DEFAULT_TASK_ID;
          const existingTimeline = streamCacheRef.current.get(`${host.hostId}:${targetTaskId}`);
          const isRetryReason = Boolean(ev.event.reason && ev.event.reason.includes('退避重试'));
          if (!isRetryReason && !existingTimeline?.transientRetryNotice) {
            continue;
          }
        }
        if (!STREAM_EVENT_KINDS.has(ev.event.kind)) continue;
        const targetTaskId = ev.taskId ?? DEFAULT_TASK_ID;
        const bucket = grouped.get(targetTaskId);
        if (bucket) {
          bucket.push(ev);
        } else {
          grouped.set(targetTaskId, [ev]);
        }
      }
      for (const [evTaskId, group] of grouped.entries()) {
        const targetScope = `${host.hostId}:${evTaskId}`;
        commitScopeStream(targetScope, (prev) =>
          applyLiveEventBatch(prev, group, hostAliasRef.current),
        );
        if (evTaskId === taskIdRef.current) {
          for (const ev of group) {
            if (ev.event.kind === 'turn_rolled_back') {
              const rb = ev.event;
              rollbackAttemptRef.current += 1;
              setPendingRollbackTurnSeq(null);
              setRollingBack(false);
              setRollbackDriftError(null);
              setRollbackGeneralError(null);
              setRollbackRestoredBanner(
                `已回滚至第 ${rb.target_turn_seq} 轮前（还原 ${rb.restored_files} 个文件），原指令已退回输入框`,
              );
              const restoredPrompt = rb.restored_prompt ?? '';
              const restoredMentions = rb.restored_mentions ?? [];
              const restoredHashes = rb.restored_asset_hashes ?? [];
              if (
                restoredPrompt.length > 0 ||
                restoredMentions.length > 0 ||
                restoredHashes.length > 0
              ) {
                const hasDirtyComposer =
                  draftRef.current.trim().length > 0 ||
                  mentionsRef.current.length > 0 ||
                  attachmentsRef.current.length > 0;
                if (hasDirtyComposer) {
                  setPendingRollbackDraftRestore({
                    prompt: restoredPrompt,
                    mentions: restoredMentions,
                    assetHashes: restoredHashes,
                  });
                } else {
                  setDraftRef.current(restoredPrompt);
                  setMentionsRef.current(restoredMentions);
                  setAttachmentsRef.current(
                    restoredHashes.length > 0
                      ? reconstructReadyAttachments(restoredHashes, resolvedThumbUrlsRef.current)
                      : [],
                  );
                }
              }
            }
          }
        }
      }
      for (const termTaskId of terminatedTaskIds) {
        const targetScope = `${host.hostId}:${termTaskId}`;
        const existing = streamCacheRef.current.get(targetScope);
        if (existing && (existing.running || existing.transientRetryNotice !== null)) {
          commitScopeStream(targetScope, (prev) => ({
            ...prev,
            running: false,
            activeTurnSeq: null,
            transientRetryNotice: null,
          }));
        }
      }
    });
    return unsubscribe;
  }, [bridge, host.hostId, commitScopeStream]);

  // Clear interrupting state & timeout as soon as host confirms task returned to idle
  useEffect(() => {
    if (!stream.running && interrupting) {
      clearInterruptTimer();
      setInterrupting(false);
    }
  }, [stream.running, interrupting, clearInterruptTimer]);

  useEffect(() => {
    onRunningChange?.(stream.running);
  }, [scopeKey, stream.running, onRunningChange]);

  // Measure available vertical stream container height responsively
  useEffect(() => {
    const el = viewportHostRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const syncHeight = () => {
      const next = Math.max(180, Math.floor(el.clientHeight));
      setViewportHeight((prev) => (Math.abs(prev - next) >= 2 ? next : prev));
    };
    syncHeight();
    const ro = new ResizeObserver(syncHeight);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(max-width: 767px), (pointer: coarse)');
    const onChange = () => setIsMobileViewport(mq.matches);
    onChange();
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const hasWaitingSoftPreempt = useMemo(
    () =>
      stream.running &&
      stream.blocks.some(
        (b) => b.kind === 'steer' && b.mode === 'soft_preempt' && b.waitingToolCallId !== null,
      ),
    [stream.running, stream.blocks],
  );

  useEffect(() => {
    if (!hasWaitingSoftPreempt) return;
    setSoftPreemptNowMs(Date.now());
    const id = window.setInterval(() => {
      setSoftPreemptNowMs(Date.now());
    }, 500);
    return () => window.clearInterval(id);
  }, [hasWaitingSoftPreempt]);

  useEffect(() => {
    const controllers = uploadControllersRef.current;
    return () => {
      for (const ctrl of controllers.values()) {
        ctrl.abort();
      }
      controllers.clear();
      flushAllPendingScrollOffsets();
      clearSendTimers();
      clearInterruptTimer();
      clearAuthResumeTimers();
      if (coldLoadTimerRef.current !== null) {
        window.clearTimeout(coldLoadTimerRef.current);
        coldLoadTimerRef.current = null;
      }
      if (userScrollBottomRafRef.current !== null) {
        window.cancelAnimationFrame(userScrollBottomRafRef.current);
        userScrollBottomRafRef.current = null;
      }
    };
  }, [
    flushAllPendingScrollOffsets,
    clearSendTimers,
    clearInterruptTimer,
    clearAuthResumeTimers,
    clearQuotaSwitchTimers,
  ]);

  const handleSaveScrollOffset = useCallback(
    (nextScrollTop: number) => {
      const rounded = Math.max(0, Math.round(nextScrollTop));
      inMemoryScrollOffsetsRef.current.set(scopeKey, rounded);
      pendingScrollSavesRef.current.set(scopeKey, rounded);
      const prevTimer = scrollSaveTimersRef.current.get(scopeKey);
      if (prevTimer !== undefined) {
        window.clearTimeout(prevTimer);
      }
      const nextTimer = window.setTimeout(() => {
        scrollSaveTimersRef.current.delete(scopeKey);
        const pending = pendingScrollSavesRef.current.get(scopeKey);
        if (pending !== undefined) {
          pendingScrollSavesRef.current.delete(scopeKey);
          writeSavedScrollOffset(scopeKey, pending);
        }
      }, 150);
      scrollSaveTimersRef.current.set(scopeKey, nextTimer);
    },
    [scopeKey],
  );

  const handleLoadOlder = useCallback(() => {
    const earliest = earliestSeqRef.current;
    if (loadingOlderRef.current || !hasMoreHistoryRef.current || earliest === null || earliest <= 1) {
      return;
    }
    const gen = scopeGenRef.current;
    const targetScope = scopeKeyRef.current;
    loadingOlderRef.current = true;
    setLoadingOlder(true);
    void bridge
      .fetchEventsBefore(host.hostId, taskId, earliest, 100)
      .then((older) => {
        if (scopeGenRef.current !== gen) return;
        if (older.length === 0) {
          setHasMoreHistory(false);
          return;
        }
        commitScopeStream(targetScope, (prev) =>
          prependBackfillEvents(prev, older, hostAliasRef.current),
        );
      })
      .catch(() => {
        // Non-fatal pagination error: allow user to scroll up again to retry
      })
      .finally(() => {
        if (scopeGenRef.current === gen) {
          loadingOlderRef.current = false;
          setLoadingOlder(false);
        }
      });
  }, [bridge, host.hostId, taskId, commitScopeStream]);

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';
  const supportsTurnRollback = snapshot?.capabilities.supportsTurnRollback !== false;
  const isTaskCancelled = task?.status === 'cancelled';
  const isTaskTerminal = task?.status === 'cancelled' || task?.status === 'completed';
  const activeHarness = task?.defaultTriple.harness ?? 'claude';
  const activeHarnessLabel = HARNESS_LABEL[activeHarness];

  const activeSettledTurnSeqs = useMemo(() => {
    const seqs: number[] = [];
    for (const block of stream.blocks) {
      if (block.kind === 'user_prompt' && block.turnSeq !== null && !block.offlineQueued) {
        seqs.push(block.turnSeq);
      }
    }
    return seqs;
  }, [stream.blocks]);

  const rollbackWindowSet = useMemo(() => {
    const recent = new Set(activeSettledTurnSeqs.slice(-10));
    if (task?.checkpoints) {
      for (const ckpt of task.checkpoints) {
        if (!ckpt.available) {
          recent.delete(ckpt.turnSeq);
        }
      }
    }
    return recent;
  }, [activeSettledTurnSeqs, task?.checkpoints]);

  // Hydrate thumbnail URLs for sent user prompt image hashes (`S-12` §15) & design mockups (`S-27`)
  useEffect(() => {
    const hashesToLoad: string[] = [];
    for (const block of stream.blocks) {
      if (block.kind === 'user_prompt') {
        for (const h of block.assetHashes) {
          if (h && !resolvedThumbUrlsRef.current[h] && !hashesToLoad.includes(h)) {
            hashesToLoad.push(h);
          }
        }
      } else if (block.kind === 'design_asset') {
        const h = block.blake3Hex;
        if (h && !resolvedThumbUrlsRef.current[h] && !hashesToLoad.includes(h)) {
          hashesToLoad.push(h);
        }
      }
    }
    if (hashesToLoad.length === 0) return;

    let cancelled = false;
    void Promise.all(
      hashesToLoad.map(async (blake3Hex) => {
        try {
          const url = await bridge.resolveAssetUrl(host.hostId, blake3Hex);
          return { blake3Hex, url };
        } catch {
          return { blake3Hex, url: '' };
        }
      }),
    ).then((pairs) => {
      if (cancelled) return;
      const additions: Record<string, string> = {};
      for (const { blake3Hex, url } of pairs) {
        if (url) additions[blake3Hex] = url;
      }
      if (Object.keys(additions).length > 0) {
        setResolvedThumbUrls((prev) => ({ ...prev, ...additions }));
      }
    });

    return () => {
      cancelled = true;
    };
  }, [stream.blocks, bridge, host.hostId]);

  // Query `@file`/`@dir` fuzzy workspace index (`< 20 ms`, persistent offline cache fallback per State 5)
  const mentionQueryKey = activeTrigger?.kind === 'mention' ? activeTrigger.pathQuery : null;
  useEffect(() => {
    if (mentionQueryKey === null) {
      setMentionLoading(false);
      return;
    }
    let cancelled = false;
    const memCached = cachedWorkspaceFilesRef.current.get(scopeKey);
    const cached = memCached ?? readCachedWorkspaceFiles(scopeKey);
    if (cached && !memCached) {
      cachedWorkspaceFilesRef.current.set(scopeKey, cached);
    }
    if (isOffline) {
      const q = mentionQueryKey.trim().toLowerCase();
      const filtered =
        cached && cached.length > 0
          ? q
            ? cached.filter((item) => item.relPath.toLowerCase().includes(q))
            : cached
          : [];
      setMentionItems(filtered.slice(0, 30));
      setMentionLoading(false);
      setMenuActiveIndex(0);
      return;
    }

    const skeletonTimer = window.setTimeout(() => {
      if (!cancelled) setMentionLoading(true);
    }, 150);

    void bridge
      .searchWorkspaceFiles(host.hostId, taskId, mentionQueryKey, 30)
      .then((matches) => {
        if (cancelled) return;
        window.clearTimeout(skeletonTimer);
        setMentionLoading(false);
        setMentionItems(matches);
        setMenuActiveIndex(0);
        // Only persist full unfiltered workspace listings so single-file queries never starve offline cache
        if (mentionQueryKey.trim() === '' && matches.length > 0) {
          cachedWorkspaceFilesRef.current.set(scopeKey, matches);
          writeCachedWorkspaceFiles(scopeKey, matches);
        }
      })
      .catch(() => {
        if (cancelled) return;
        window.clearTimeout(skeletonTimer);
        setMentionLoading(false);
        setMentionItems([]);
      });

    return () => {
      cancelled = true;
      window.clearTimeout(skeletonTimer);
    };
  }, [mentionQueryKey, isOffline, scopeKey, bridge, host.hostId, taskId]);

  // Query two-group strictly scoped `/` slash commands (`S-12` §14 & `FD-2` §2.4)
  const slashQueryKey = activeTrigger?.kind === 'slash' ? activeTrigger.query : null;
  useEffect(() => {
    if (slashQueryKey === null) return;
    let cancelled = false;
    void bridge
      .listSlashCommands(host.hostId, taskId)
      .then((all) => {
        if (cancelled) return;
        const capFiltered = supportsTurnRollback
          ? all
          : all.filter((item) => item.name !== '/undo');
        const q = slashQueryKey.trim().toLowerCase();
        const filtered = q
          ? capFiltered.filter(
              (item) =>
                item.name.replace(/^\//, '').toLowerCase().includes(q) ||
                item.description.toLowerCase().includes(q),
            )
          : capFiltered;
        const ordered = [
          ...filtered.filter((item) => item.scope === 'builtin'),
          ...filtered.filter((item) => item.scope !== 'builtin'),
        ];
        setSlashItems(ordered);
        setMenuActiveIndex(0);
      })
      .catch(() => {
        if (!cancelled) setSlashItems([]);
      });
    return () => {
      cancelled = true;
    };
  }, [slashQueryKey, supportsTurnRollback, bridge, host.hostId, taskId]);

  const startSingleImageUpload = useCallback(
    (attId: string, file: File, mime: 'image/png' | 'image/jpeg' | 'image/webp', targetScope: string) => {
      const prevController = uploadControllersRef.current.get(attId);
      if (prevController) {
        prevController.abort();
      }
      const controller = new AbortController();
      uploadControllersRef.current.set(attId, controller);

      setAttachments(
        (prev) =>
          prev.map((item) =>
            item.id === attId
              ? { ...item, status: 'uploading', progressPct: 0, errorMessage: null }
              : item,
          ),
        targetScope,
      );

      void bridge
        .uploadAsset(
          host.hostId,
          taskId,
          file,
          mime,
          (pct) => {
            if (controller.signal.aborted) return;
            setAttachments(
              (prev) =>
                prev.map((item) =>
                  item.id === attId && item.status === 'uploading'
                    ? { ...item, progressPct: pct }
                    : item,
                ),
              targetScope,
            );
          },
          controller.signal,
        )
        .then((res) => {
          if (uploadControllersRef.current.get(attId) === controller) {
            uploadControllersRef.current.delete(attId);
          }
          if (controller.signal.aborted) return;
          setAttachments(
            (prev) =>
              prev.map((item) =>
                item.id === attId
                  ? {
                      ...item,
                      status: 'ready',
                      progressPct: 100,
                      blake3Hex: res.blake3Hex,
                      relPath: res.relPath,
                      errorMessage: null,
                    }
                  : item,
              ),
            targetScope,
          );
        })
        .catch((err) => {
          if (uploadControllersRef.current.get(attId) === controller) {
            uploadControllersRef.current.delete(attId);
          }
          if (
            controller.signal.aborted ||
            (err instanceof DOMException && err.name === 'AbortError')
          ) {
            return;
          }
          const summary = isStructuredAppError(err) ? err.summary : '图片上传中断';
          setAttachments(
            (prev) =>
              prev.map((item) =>
                item.id === attId
                  ? { ...item, status: 'error', errorMessage: summary }
                  : item,
              ),
            targetScope,
          );
          if (isStructuredAppError(err) && scopeKeyRef.current === targetScope) {
            setStreamActionError(err);
          }
        });
    },
    [bridge, host.hostId, taskId, setAttachments],
  );

  const handlePickImages = useCallback(
    (files: File[]) => {
      if (files.length === 0) return;
      if (isOffline) {
        setStreamActionError({
          code: 'PAIRING_HOST_UNREACHABLE',
          hostId: host.alias,
          harness: null,
          summary: '宿主机离线，暂无法上传新图片；文字与 @ 引用可先入离线信箱',
          recovery: { kind: 'reconnect_now', label: '立即重连' },
        });
        return;
      }

      const targetScope = scopeKeyRef.current;
      let currentCount = attachmentsRef.current.length;
      let batchError: AppError | null = null;
      const toUpload: Array<{
        att: DraftImageAttachment;
        file: File;
        mime: 'image/png' | 'image/jpeg' | 'image/webp';
      }> = [];

      for (const file of files) {
        if (!isAllowedImageMime(file.type)) {
          batchError = {
            code: 'UNSUPPORTED_ASSET_MIME',
            hostId: host.alias,
            harness: null,
            summary: '当前仅支持 PNG、JPEG 与 WebP 格式图片附件',
            recovery: { kind: 'reselect_asset', label: '重新选择图片' },
          };
          continue;
        }
        if (file.size > MAX_IMAGE_BYTES) {
          batchError = {
            code: 'ASSET_TOO_LARGE',
            hostId: host.alias,
            harness: null,
            summary: '单个附件超过 10 MiB 体积上限',
            recovery: { kind: 'replace_asset', label: '压缩或更换图片' },
          };
          continue;
        }
        if (currentCount >= MAX_IMAGE_ATTACHMENTS) {
          batchError = {
            code: 'MENTION_LIMIT_EXCEEDED',
            hostId: host.alias,
            harness: null,
            summary: '单条消息最多附加 4 张图片',
            recovery: { kind: 'trim_attachments', label: '精简已选附件' },
          };
          break;
        }

        const id = `img-${Date.now()}-${Math.random().toString(16).slice(2, 8)}`;
        const previewUrl =
          typeof URL !== 'undefined' && typeof URL.createObjectURL === 'function'
            ? URL.createObjectURL(file)
            : null;
        const att: DraftImageAttachment = {
          id,
          name: file.name || `screenshot-${currentCount + 1}.png`,
          mime: file.type,
          byteLen: file.size,
          status: 'uploading',
          progressPct: 0,
          blake3Hex: null,
          relPath: null,
          previewUrl,
          errorMessage: null,
          file,
        };
        currentCount += 1;
        toUpload.push({ att, file, mime: file.type });
      }

      setStreamActionError(batchError);
      if (toUpload.length === 0) return;
      setAttachments((prev) => [...prev, ...toUpload.map((t) => t.att)], targetScope);
      for (const item of toUpload) {
        startSingleImageUpload(item.att.id, item.file, item.mime, targetScope);
      }
    },
    [isOffline, host.alias, setAttachments, startSingleImageUpload],
  );

  const handleRemoveAttachment = useCallback(
    (id: string) => {
      const controller = uploadControllersRef.current.get(id);
      if (controller) {
        controller.abort();
        uploadControllersRef.current.delete(id);
      }
      const existing = attachmentsRef.current.find((a) => a.id === id);
      if (
        existing?.previewUrl?.startsWith('blob:') &&
        typeof URL !== 'undefined' &&
        typeof URL.revokeObjectURL === 'function'
      ) {
        URL.revokeObjectURL(existing.previewUrl);
      }
      setAttachments((prev) => prev.filter((a) => a.id !== id));
    },
    [setAttachments],
  );

  const handleRetryAttachment = useCallback(
    (id: string) => {
      const target = attachmentsRef.current.find((a) => a.id === id);
      if (!target?.file) return;
      setStreamActionError(null);
      startSingleImageUpload(id, target.file, target.mime, scopeKeyRef.current);
    },
    [startSingleImageUpload],
  );

  const handleRemoveMention = useCallback(
    (index: number) => {
      setMentions((prev) => prev.filter((_, idx) => idx !== index));
    },
    [setMentions],
  );

  const handleSelectMention = useCallback(
    (match: WorkspaceFileMatch) => {
      if (!activeTrigger || activeTrigger.kind !== 'mention') return;
      const current = mentionsRef.current;
      const nextMention: ContextMention = {
        relPath: match.relPath,
        isDir: match.isDir,
        startLine: match.isDir ? null : activeTrigger.startLine,
        endLine: match.isDir ? null : activeTrigger.endLine,
      };
      const key = mentionIdentityKey(nextMention);
      const alreadyAdded = current.some((m) => mentionIdentityKey(m) === key);
      if (!alreadyAdded && current.length >= MAX_MENTIONS) {
        setStreamActionError({
          code: 'MENTION_LIMIT_EXCEEDED',
          hostId: host.alias,
          harness: null,
          summary: '单条消息最多附加 10 个文件引用与 4 张图片',
          recovery: { kind: 'trim_attachments', label: '精简已选附件' },
        });
        setActiveTrigger(null);
        return;
      }

      if (!alreadyAdded) {
        setMentions((prev) => [...prev, nextMention]);
      }
      const { nextText, nextCaret } = replaceComposerTriggerRange(draft, activeTrigger, '');
      setDraft(nextText);
      setActiveTrigger(null);
      setStreamActionError(null);
      if (!isCoarseOrMobile()) {
        window.requestAnimationFrame(() => {
          const el = composerTextareaRef.current;
          if (el) {
            el.focus();
            el.setSelectionRange(nextCaret, nextCaret);
          }
        });
      }
    },
    [activeTrigger, draft, host.alias, setDraft, setMentions],
  );

  const executeResetTaskSession = useCallback(() => {
    if (isTaskCancelled) return;
    const gen = scopeGenRef.current;
    setStreamActionError(null);
    lastFailedActionRef.current = null;
    void bridge
      .sendCommand(host.hostId, {
        type: 'reset_task_session',
        task_id: taskId,
      })
      .then(() => {
        if (scopeGenRef.current !== gen) return;
        setSessionResetNotice('已在当前隔离 Worktree 开启新会话（代码改动均完整保留）');
      })
      .catch((err) => {
        if (scopeGenRef.current !== gen) return;
        lastFailedActionRef.current = { kind: 'reset_task_session' };
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: activeHarness,
                summary: '开启新会话失败，请稍后重试',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        );
      });
  }, [isTaskCancelled, bridge, host.hostId, host.alias, taskId, activeHarness]);

  const handleSelectSlashCommand = useCallback(
    (item: SlashCommandItem) => {
      if (!activeTrigger || activeTrigger.kind !== 'slash') return;
      setActiveTrigger(null);

      if (item.name === '/doctor') {
        const { nextText } = replaceComposerTriggerRange(draft, activeTrigger, '');
        setDraft(nextText);
        onOpenHostDoctor?.();
        return;
      }

      if (item.name === '/new') {
        if (isTaskCancelled) return;
        const { nextText } = replaceComposerTriggerRange(draft, activeTrigger, '');
        setDraft(nextText);
        executeResetTaskSession();
        return;
      }

      if (item.name === '/handoff') {
        const { nextText } = replaceComposerTriggerRange(draft, activeTrigger, '');
        setDraft(nextText);
        onOpenHandoffSwitcher?.();
        return;
      }

      if (item.name === '/goal') {
        if (isTaskCancelled || task?.status === 'completed') return;
        const { nextText } = replaceComposerTriggerRange(draft, activeTrigger, '');
        setDraft(nextText);
        onOpenGoalContract?.();
        return;
      }

      if (item.name === '/undo') {
        if (!supportsTurnRollback || isTaskCancelled) return;
        const { nextText } = replaceComposerTriggerRange(draft, activeTrigger, '');
        setDraft(nextText);
        if (isOffline) {
          setStreamActionError({
            code: 'PAIRING_HOST_UNREACHABLE',
            hostId: host.alias,
            harness: null,
            summary: '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付',
            recovery: { kind: 'reconnect_now', label: '立即重连' },
          });
          return;
        }
        if (stream.running) {
          setStreamActionError({
            code: 'TURN_EXECUTION_FAILED',
            hostId: host.alias,
            harness: activeHarness,
            summary: '任务正在执行中，请先中断后再回滚或交付',
            recovery: { kind: 'dismiss', label: '我知道了' },
          });
          return;
        }
        const latestTurnSeq = activeSettledTurnSeqs[activeSettledTurnSeqs.length - 1];
        if (latestTurnSeq === undefined || !rollbackWindowSet.has(latestTurnSeq)) {
          setStreamActionError({
            code: 'ROLLBACK_CHECKPOINT_EXPIRED',
            hostId: host.alias,
            harness: null,
            summary:
              latestTurnSeq === undefined
                ? '当前任务尚无可回滚的已完成轮次检查点'
                : '仅保留最近 10 轮文件快照，该轮检查点已过期',
            recovery: { kind: 'view_available_checkpoints', label: '查看可用检查点' },
          });
          return;
        }
        rollbackAttemptRef.current += 1;
        setPendingRollbackTurnSeq(latestTurnSeq);
        setRollbackDriftError(null);
        setRollbackGeneralError(null);
        return;
      }

      const replacement = item.template ?? `${item.name} `;
      const { nextText, nextCaret } = replaceComposerTriggerRange(draft, activeTrigger, replacement);
      setDraft(nextText);
      if (!isCoarseOrMobile()) {
        window.requestAnimationFrame(() => {
          const el = composerTextareaRef.current;
          if (el) {
            el.focus();
            el.setSelectionRange(nextCaret, nextCaret);
          }
        });
      }
    },
    [
      activeTrigger,
      draft,
      setDraft,
      onOpenHostDoctor,
      onOpenHandoffSwitcher,
      onOpenGoalContract,
      task?.status,
      isTaskCancelled,
      executeResetTaskSession,
      supportsTurnRollback,
      isOffline,
      host.alias,
      stream.running,
      activeHarness,
      activeSettledTurnSeqs,
      rollbackWindowSet,
    ],
  );

  const handleClosePopover = useCallback(() => {
    setActiveTrigger(null);
  }, []);

  const handleCaretOrTextChange = useCallback(
    (nextText: string, caret: number, composing: boolean) => {
      if (isTaskCancelled || composing || imeComposingRef.current) {
        setActiveTrigger(null);
        return;
      }
      const parsed = parseComposerTrigger(nextText, caret, false);
      setActiveTrigger(parsed);
    },
    [isTaskCancelled],
  );

  const handleCompositionChange = useCallback((composing: boolean) => {
    imeComposingRef.current = composing;
    if (composing) {
      setActiveTrigger(null);
    }
  }, []);

  const handleMenuKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLTextAreaElement>): boolean => {
      if (!activeTrigger) return false;
      const visibleCount =
        activeTrigger.kind === 'mention'
          ? Math.min(8, mentionItems.length)
          : slashItems.length;

      if (event.key === 'Escape') {
        event.preventDefault();
        setActiveTrigger(null);
        return true;
      }
      if (visibleCount === 0) return false;

      if (event.key === 'ArrowDown') {
        event.preventDefault();
        setMenuActiveIndex((prev) => (prev + 1) % visibleCount);
        return true;
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        setMenuActiveIndex((prev) => (prev - 1 + visibleCount) % visibleCount);
        return true;
      }
      if (event.key === 'Enter' || event.key === 'Tab') {
        event.preventDefault();
        if (activeTrigger.kind === 'mention') {
          const picked = mentionItems[menuActiveIndex];
          if (picked) handleSelectMention(picked);
        } else {
          const picked = slashItems[menuActiveIndex];
          if (picked) handleSelectSlashCommand(picked);
        }
        return true;
      }
      return false;
    },
    [activeTrigger, mentionItems, slashItems, menuActiveIndex, handleSelectMention, handleSelectSlashCommand],
  );

  const dispatchTurnPrompt = useCallback(
    async (
      promptText: string,
      clearComposerOnAck: boolean,
      overrideMentions?: ContextMention[],
      overrideAttachments?: DraftImageAttachment[],
    ) => {
      const outgoingMentions = overrideMentions ?? (clearComposerOnAck ? mentionsRef.current : []);
      const outgoingAttachments =
        overrideAttachments ?? (clearComposerOnAck ? attachmentsRef.current : []);
      const readyAssetHashes = outgoingAttachments
        .filter((a) => a.status === 'ready' && a.blake3Hex)
        .map((a) => a.blake3Hex as string);
      const trimmed = promptText.trim();
      if (trimmed.length === 0 && outgoingMentions.length === 0 && readyAssetHashes.length === 0) {
        return;
      }

      // System 2 Composer `/feedback <内容>` interception (`S-42` §三 row 7):
      // Validates non-empty body, submits directly to Findings Backlog under 3-stage envelope,
      // and restores exact `/feedback <内容>` verbatim on failure!
      if (trimmed === '/feedback' || /^\/feedback\s+/.test(trimmed)) {
        const feedbackBody = trimmed.replace(/^\/feedback\s*/, '').trim();
        if (feedbackBody.length === 0) {
          setStreamActionError({
            code: 'INVALID_PROJECT_CONFIG',
            hostId: host.alias,
            harness: null,
            summary: '请在 /feedback 后输入具体缺陷或改进建议，例如：/feedback 离线重连后列表闪烁',
            recovery: { kind: 'dismiss', label: '继续补充' },
          });
          setDraft('/feedback ');
          return;
        }
        const targetProjectId = task?.projectId ?? '';
        if (!targetProjectId) {
          setStreamActionError({
            code: 'INVALID_PROJECT_CONFIG',
            hostId: host.alias,
            harness: null,
            summary: '当前会话尚未关联项目，无法写入项目自优化问题池',
            recovery: { kind: 'dismiss', label: '我知道了' },
          });
          setDraft(promptText);
          return;
        }
        const attemptId = ++sendAttemptIdRef.current;
        inFlightDraftRef.current = promptText;
        lastFailedActionRef.current = null;
        setStreamActionError(null);
        setSessionResetNotice(null);
        setActiveTrigger(null);
        setSubmissionPhase('silent_lock');
        setPhaseText(undefined);
        clearSendTimers();

        phaseTimerRef.current = window.setTimeout(() => {
          if (sendAttemptIdRef.current !== attemptId) return;
          setSubmissionPhase('phase_progress');
          setPhaseText('正在写入项目自优化问题池…');
        }, 150);

        escapeTimerRef.current = window.setTimeout(() => {
          if (sendAttemptIdRef.current !== attemptId) return;
          setSubmissionPhase('stalled_escape');
          setPhaseText('响应较慢（已等待 5s）');
        }, 5_000);

        try {
          const ack = await bridge.submitOptimizationFeedback(
            host.hostId,
            targetProjectId,
            feedbackBody,
          );
          if (sendAttemptIdRef.current !== attemptId) return;
          clearSendTimers();
          setSubmissionPhase('idle');
          setPhaseText(undefined);
          if (clearComposerOnAck) {
            setDraft('');
            setMentions([]);
            setAttachments([]);
          }
          setSessionResetNotice(
            ack.queuedOffline
              ? '宿主机离线，/feedback 已入离线密文信箱等待写入项目自优化问题池'
              : '已写入项目自优化问题池（Findings Backlog），下一轮自优化巡检将优先认领',
          );
        } catch (err) {
          if (sendAttemptIdRef.current !== attemptId) return;
          clearSendTimers();
          setSubmissionPhase('idle');
          setPhaseText(undefined);
          // Zero-loss verbatim draft restore (`S-42` §三 row 7)
          setDraft(promptText);
          setStreamActionError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId: host.alias,
                  harness: null,
                  summary: '写入项目自优化问题池失败，/feedback 草稿已原样保留在输入框中',
                  recovery: { kind: 'restore_draft', label: '重试提交' },
                },
          );
        }
        return;
      }

      const effectivePrompt =
        trimmed.length > 0 ? promptText : '请结合所附上下文与截图进行分析。';

      const attemptId = ++sendAttemptIdRef.current;
      inFlightDraftRef.current = promptText;
      inFlightMentionsRef.current = [...outgoingMentions];
      inFlightAttachmentsRef.current = [...outgoingAttachments];
      lastFailedActionRef.current = null;
      setStreamActionError(null);
      setSessionResetNotice(null);
      setActiveTrigger(null);
      setSubmissionPhase('silent_lock');
      setPhaseText(undefined);
      clearSendTimers();

      // Q2 3-tier envelope: 0–150 ms silent lock -> 150 ms–5 s phase copy -> > 5 s dual escape hatch
      const resolvedHarness = task?.defaultTriple.harness ?? 'claude';
      const activeModelId = task?.defaultTriple.modelId ?? 'claude-sonnet-4-6';
      const isDevMockModel =
        LAB_MOCK_ENABLED && task?.defaultTriple.modelId === MOCK_DEV_MODEL_ID;
      const isInitialHarnessBoot = task !== null && !isDevMockModel && stream.lastTurnSeq === 0;
      const bootPhaseCopy = !isInitialHarnessBoot
        ? '正在投递指令…'
        : resolvedHarness === 'droid'
          ? '正在启动 Factory Droid ACP 会话（冷启动约 6–8s）…'
          : resolvedHarness === 'agy'
            ? '正在启动 Antigravity ACP 会话…'
            : resolvedHarness === 'codex'
              ? '正在启动 Codex 会话…'
              : '正在启动 Claude Code 会话…';
      phaseTimerRef.current = window.setTimeout(() => {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('phase_progress');
        setPhaseText(bootPhaseCopy);
      }, 150);

      escapeTimerRef.current = window.setTimeout(() => {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('stalled_escape');
        setPhaseText('响应较慢（已等待 5s）');
      }, 5_000);

      try {
        const ack = await bridge.sendCommand(host.hostId, {
          type: 'send_turn',
          task_id: taskId,
          prompt: effectivePrompt,
          mentions: outgoingMentions,
          asset_hashes: readyAssetHashes,
          expected_last_turn_seq: stream.lastTurnSeq,
        });
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        if (clearComposerOnAck) {
          setDraft('');
          setMentions([]);
          setAttachments([]);
        }
        commitScopeStream(scopeKeyRef.current, (prev) =>
          appendOptimisticUserPrompt(prev, {
            clientCmdId: ack.clientCmdId,
            prompt: effectivePrompt,
            mentions: outgoingMentions,
            assetHashes: readyAssetHashes,
            hostAlias: host.alias,
            tsMs: Date.now(),
            offlineQueued: ack.queuedOffline,
            harness: resolvedHarness,
            modelId: activeModelId,
          }),
        );
        if (userScrollBottomRafRef.current !== null) {
          window.cancelAnimationFrame(userScrollBottomRafRef.current);
        }
        userScrollBottomRafRef.current = window.requestAnimationFrame(() => {
          userScrollBottomRafRef.current = null;
          scrollToBottomRef.current?.();
        });
      } catch (err) {
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        // Zero-loss draft + `@` chips + uploaded images restoration on any failure (Q2 / S-12 §三 row 5)
        setDraft(promptText);
        if (outgoingMentions.length > 0) setMentions(outgoingMentions);
        if (outgoingAttachments.length > 0) setAttachments(outgoingAttachments);
        lastFailedActionRef.current = { kind: 'send_turn', text: promptText };
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_SEND_TIMEOUT',
                hostId: host.alias,
                harness: task?.defaultTriple.harness ?? 'claude',
                summary: '指令投递失败，原草稿与已选附件已完整保留在输入框中',
                recovery: { kind: 'restore_draft', label: '恢复草稿' },
              },
        );
      }
    },
    [
      bridge,
      host.hostId,
      host.alias,
      taskId,
      task,
      stream.lastTurnSeq,
      clearSendTimers,
      setDraft,
      setMentions,
      setAttachments,
      commitScopeStream,
    ],
  );

  const dispatchSteer = useCallback(
    async (steerText: string) => {
      const trimmed = steerText.trim();
      if (trimmed.length === 0) return;

      const attemptId = ++sendAttemptIdRef.current;
      inFlightDraftRef.current = steerText;
      lastFailedActionRef.current = null;
      setStreamActionError(null);
      setSubmissionPhase('silent_lock');
      setPhaseText(undefined);
      clearSendTimers();

      phaseTimerRef.current = window.setTimeout(() => {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('phase_progress');
        setPhaseText('正在注入引导…');
      }, 150);

      try {
        const ack = await bridge.sendCommand(host.hostId, {
          type: 'steer_turn',
          task_id: taskId,
          text: steerText,
          force_preempt: false,
        });
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        setDraft('');
        commitScopeStream(scopeKeyRef.current, (prev) =>
          appendOptimisticSteer(prev, {
            clientCmdId: ack.clientCmdId,
            text: steerText,
            tsMs: Date.now(),
            mode:
              task?.defaultTriple.harness === 'agy' || task?.defaultTriple.harness === 'droid'
                ? 'soft_preempt'
                : 'native_live',
          }),
        );
        if (userScrollBottomRafRef.current !== null) {
          window.cancelAnimationFrame(userScrollBottomRafRef.current);
        }
        userScrollBottomRafRef.current = window.requestAnimationFrame(() => {
          userScrollBottomRafRef.current = null;
          scrollToBottomRef.current?.();
        });
      } catch (err) {
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        // Restore steer guidance verbatim on failure (`S-06` §3 row 2)
        setDraft(steerText);
        lastFailedActionRef.current = { kind: 'steer_turn', text: steerText };
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: task?.defaultTriple.harness ?? 'claude',
                summary: '插入引导失败，引导文本已退回输入框',
                recovery: { kind: 'retry_turn', label: '重试操作' },
              },
        );
      }
    },
    [
      bridge,
      host.hostId,
      host.alias,
      taskId,
      task?.defaultTriple.harness,
      clearSendTimers,
      setDraft,
      commitScopeStream,
    ],
  );

  const handleForcePreemptSteer = useCallback(
    async (block: SteerAnchorItem) => {
      if (forcePreemptingSteerId === block.id || isOffline) return;
      const gen = scopeGenRef.current;
      setForcePreemptingSteerId(block.id);
      setStreamActionError(null);
      try {
        await bridge.sendCommand(host.hostId, {
          type: 'steer_turn',
          task_id: taskId,
          text: block.text,
          force_preempt: true,
        });
      } catch (err) {
        if (scopeGenRef.current !== gen) return;
        // Settle-vs-click race: if the tool already settled and turn went idle, silently ignore (`S-17` §4.2)
        if (isStructuredAppError(err) && err.code === 'TASK_ALREADY_IDLE') {
          return;
        }
        if (draftRef.current.trim().length === 0) {
          setDraft(block.text);
        }
        lastFailedActionRef.current = { kind: 'steer_turn', text: block.text };
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: task?.defaultTriple.harness ?? 'agy',
                summary: '强断并改向失败，引导文本已完整保留',
                recovery: { kind: 'retry_turn', label: '重试操作' },
              },
        );
      } finally {
        if (scopeGenRef.current === gen) {
          setForcePreemptingSteerId((prev) => (prev === block.id ? null : prev));
        }
      }
    },
    [
      forcePreemptingSteerId,
      isOffline,
      bridge,
      host.hostId,
      host.alias,
      taskId,
      task?.defaultTriple.harness,
      setDraft,
    ],
  );

  const handleVerifyAndResumeSuspendedTurn = useCallback(
    async (block: TurnErrorBlock, preferOfflineMailbox = false) => {
      const gen = scopeGenRef.current;
      const errHarness: HarnessKind =
        block.error.harness ?? task?.defaultTriple.harness ?? 'claude';
      const isAuthExpired = block.error.code === 'HARNESS_AUTH_EXPIRED';

      if (isOffline && !preferOfflineMailbox) {
        setStreamActionError({
          code: 'PAIRING_HOST_UNREACHABLE',
          hostId: host.alias,
          harness: errHarness,
          summary: '宿主机离线，暂无法验证登录态并恢复挂起轮次',
          recovery: { kind: 'reconnect_now', label: '立即重连' },
        });
        return;
      }

      const attemptId = ++authResumeAttemptRef.current;
      clearAuthResumeTimers();
      setStreamActionError(null);
      setAuthGuardNoticeByBlock((prev) => {
        if (!(block.id in prev)) return prev;
        const next = { ...prev };
        delete next[block.id];
        return next;
      });
      setAuthResumeState({ blockId: block.id, phase: 'silent' });
      authResumeTimerRef.current = window.setTimeout(() => {
        authResumeTimerRef.current = null;
        if (scopeGenRef.current === gen && authResumeAttemptRef.current === attemptId) {
          setAuthResumeState({ blockId: block.id, phase: 'inline' });
        }
      }, 150);
      authResumeStalledTimerRef.current = window.setTimeout(() => {
        authResumeStalledTimerRef.current = null;
        if (scopeGenRef.current === gen && authResumeAttemptRef.current === attemptId) {
          setAuthResumeState({ blockId: block.id, phase: 'stalled' });
        }
      }, 5_000);

      try {
        if (isAuthExpired && !preferOfflineMailbox) {
          await bridge.sendCommand(host.hostId, { type: 'run_host_doctor' });
          if (scopeGenRef.current !== gen || authResumeAttemptRef.current !== attemptId) return;
          const latestDoctor = await bridge.getHostDoctor(host.hostId);
          if (scopeGenRef.current !== gen || authResumeAttemptRef.current !== attemptId) return;
          const readiness = parseHarnessDoctorReadiness(latestDoctor, errHarness);
          if (!readiness.ready) {
            setAuthGuardNoticeByBlock((prev) => ({
              ...prev,
              [block.id]: getHarnessAuthNotReadyVerifyCopy(errHarness),
            }));
            return;
          }
        }

        const ack = await bridge.sendCommand(
          host.hostId,
          {
            type: 'resume_suspended_turn',
            task_id: taskId,
          },
          preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
        );
        if (scopeGenRef.current !== gen || authResumeAttemptRef.current !== attemptId) return;
        if (ack.queuedOffline) {
          setAuthGuardNoticeByBlock((prev) => ({
            ...prev,
            [block.id]: '宿主机响应较慢，已加密暂存至离线信箱，上线后自动恢复本轮',
          }));
        }
      } catch (err) {
        if (scopeGenRef.current !== gen || authResumeAttemptRef.current !== attemptId) return;
        if (isStructuredAppError(err) && err.code === 'HARNESS_AUTH_EXPIRED') {
          setAuthGuardNoticeByBlock((prev) => ({
            ...prev,
            [block.id]: err.summary || getHarnessAuthNotReadyVerifyCopy(errHarness),
          }));
          return;
        }
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: errHarness,
                summary: '恢复挂起轮次失败，任务上下文未丢失，请稍后重试',
                recovery: { kind: 'retry_operation', label: '重试恢复' },
              },
        );
      } finally {
        if (authResumeAttemptRef.current === attemptId) {
          clearAuthResumeTimers();
          if (scopeGenRef.current === gen) {
            setAuthResumeState({ blockId: null, phase: 'idle' });
          }
        }
      }
    },
    [
      bridge,
      clearAuthResumeTimers,
      host.hostId,
      host.alias,
      isOffline,
      task?.defaultTriple.harness,
      taskId,
    ],
  );

  const handleCancelStalledResume = useCallback(
    (block: TurnErrorBlock) => {
      authResumeAttemptRef.current += 1;
      clearAuthResumeTimers();
      setAuthResumeState({ blockId: null, phase: 'idle' });
      if (block.prompt.trim().length > 0) {
        setDraft(block.prompt);
      }
      if (block.mentions.length > 0) {
        setMentions(block.mentions);
      }
      if (block.assetHashes.length > 0) {
        setAttachments(
          reconstructReadyAttachments(block.assetHashes, resolvedThumbUrlsRef.current),
        );
      }
      if (!isCoarseOrMobile()) {
        window.requestAnimationFrame(() => {
          composerTextareaRef.current?.focus();
        });
      }
    },
    [clearAuthResumeTimers, setDraft, setMentions, setAttachments],
  );

  const handleRecommendedQuotaSwitch = useCallback(
    async (
      block: TurnErrorBlock,
      rec: Extract<QuotaRecoveryRecommendation, { kind: 'switch_target' }>,
      preferOfflineMailbox = false,
    ) => {
      if (isOffline && !preferOfflineMailbox) return;
      const gen = scopeGenRef.current;
      const attemptId = ++quotaSwitchAttemptRef.current;
      clearQuotaSwitchTimers();
      setStreamActionError(null);
      setQuotaSwitchNoticeByBlock((prev) => {
        if (!(block.id in prev)) return prev;
        const next = { ...prev };
        delete next[block.id];
        return next;
      });
      setQuotaSwitchState({ blockId: block.id, phase: 'silent' });
      quotaSwitchTimerRef.current = window.setTimeout(() => {
        if (scopeGenRef.current === gen && quotaSwitchAttemptRef.current === attemptId) {
          setQuotaSwitchState({ blockId: block.id, phase: 'inline' });
        }
      }, 150);
      quotaSwitchStalledTimerRef.current = window.setTimeout(() => {
        if (scopeGenRef.current === gen && quotaSwitchAttemptRef.current === attemptId) {
          setQuotaSwitchState({ blockId: block.id, phase: 'stalled' });
        }
      }, 5_000);

      try {
        const ack = await bridge.sendCommand(
          host.hostId,
          {
            type: 'switch_executor',
            task_id: taskId,
            target: rec.target,
            channel_id: rec.channelId,
            enable_safe_switchback: rec.tier.kind !== 'standby_channel',
          },
          preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
        );
        if (scopeGenRef.current !== gen || quotaSwitchAttemptRef.current !== attemptId) return;
        if (ack.queuedOffline) {
          setQuotaSwitchNoticeByBlock((prev) => ({
            ...prev,
            [block.id]: '宿主机响应较慢，执行器切换指令已加密暂存至离线信箱，上线后自动生效',
          }));
        }
      } catch (err) {
        if (scopeGenRef.current !== gen || quotaSwitchAttemptRef.current !== attemptId) return;
        setQuotaSwitchNoticeByBlock((prev) => ({
          ...prev,
          [block.id]: isStructuredAppError(err)
            ? err.summary
            : '切换至推荐执行器失败，当前任务保持安全挂起且草稿完整保留，请稍后重试',
        }));
      } finally {
        if (quotaSwitchAttemptRef.current === attemptId) {
          clearQuotaSwitchTimers();
          if (scopeGenRef.current === gen) {
            setQuotaSwitchState({ blockId: null, phase: 'idle' });
          }
        }
      }
    },
    [bridge, clearQuotaSwitchTimers, host.hostId, isOffline, taskId],
  );

  const handleCancelStalledQuotaSwitch = useCallback(
    (block: TurnErrorBlock) => {
      quotaSwitchAttemptRef.current += 1;
      clearQuotaSwitchTimers();
      setQuotaSwitchState({ blockId: null, phase: 'idle' });
      // CS-07: Preserve any user-edited Composer draft; only backfill block.prompt if Composer is empty
      if (draftRef.current.trim().length === 0 && block.prompt.trim().length > 0) {
        setDraft(block.prompt);
      }
      if (!isCoarseOrMobile()) {
        window.requestAnimationFrame(() => {
          composerTextareaRef.current?.focus();
        });
      }
    },
    [clearQuotaSwitchTimers, setDraft],
  );

  const handleComposerSubmit = useCallback(
    (text: string) => {
      if (isTaskCancelled) return;
      const trimmed = text.trim();
      const isFeedbackSlash = trimmed === '/feedback' || /^\/feedback\s+/.test(trimmed);
      if (isFeedbackSlash) {
        void dispatchTurnPrompt(text, true);
      } else if (stream.running) {
        void dispatchSteer(text);
      } else {
        void dispatchTurnPrompt(text, true);
      }
    },
    [isTaskCancelled, stream.running, dispatchSteer, dispatchTurnPrompt],
  );

  // Externally dispatched turn (e.g. `TaskDisposalOverlay` -> `[派当前执行器自动解冲突并跑测试]`)
  const lastAutoSubmitTokenRef = useRef<number>(0);
  useEffect(() => {
    if (!autoSubmitTurnInjection) return;
    if (autoSubmitTurnInjection.targetTaskId !== taskId) return;
    if (autoSubmitTurnInjection.token === lastAutoSubmitTokenRef.current) return;
    lastAutoSubmitTokenRef.current = autoSubmitTurnInjection.token;
    void dispatchTurnPrompt(autoSubmitTurnInjection.prompt, false);
  }, [autoSubmitTurnInjection, taskId, dispatchTurnPrompt]);

  const handleConfirmRollbackStrategy = useCallback(
    async (strategy: RollbackStrategy) => {
      if (pendingRollbackTurnSeq === null || rollingBack) return;
      const gen = scopeGenRef.current;
      const attemptId = ++rollbackAttemptRef.current;
      setRollingBack(true);
      setRollbackGeneralError(null);
      if (strategy !== 'clean') {
        setRollbackDriftError(null);
      }
      try {
        await bridge.sendCommand(host.hostId, {
          type: 'rollback_turn',
          task_id: taskId,
          target_turn_seq: pendingRollbackTurnSeq,
          strategy,
        });
        if (scopeGenRef.current !== gen || rollbackAttemptRef.current !== attemptId) return;
        setRollingBack(false);
        setPendingRollbackTurnSeq(null);
        setRollbackDriftError(null);
      } catch (err) {
        if (scopeGenRef.current !== gen || rollbackAttemptRef.current !== attemptId) return;
        setRollingBack(false);
        const mapped: AppError = isStructuredAppError(err)
          ? err
          : {
              code: 'TURN_EXECUTION_FAILED',
              hostId: host.alias,
              harness: null,
              summary: '单轮检查点回滚失败，当前工作区文件保持原样',
              recovery: { kind: 'retry_operation', label: '重试回滚' },
            };
        if (mapped.code === 'ROLLBACK_EXTERNAL_DRIFT') {
          setRollbackDriftError(mapped);
          setRollbackGeneralError(null);
        } else {
          setRollbackGeneralError(mapped);
        }
      }
    },
    [pendingRollbackTurnSeq, rollingBack, bridge, host.hostId, host.alias, taskId],
  );

  const handleApplyRollbackDraftRestore = useCallback(
    (mode: 'overwrite' | 'append') => {
      if (!pendingRollbackDraftRestore) return;
      const { prompt: restoredPrompt, mentions: restoredMentions, assetHashes: restoredHashes } =
        pendingRollbackDraftRestore;
      if (mode === 'overwrite') {
        setDraft(restoredPrompt);
        setMentions(restoredMentions);
        setAttachments(
          restoredHashes.length > 0
            ? reconstructReadyAttachments(restoredHashes, resolvedThumbUrlsRef.current)
            : [],
        );
      } else {
        const current = draftRef.current;
        const merged =
          current.trim().length > 0 && restoredPrompt.trim().length > 0
            ? `${current}\n\n${restoredPrompt}`
            : current || restoredPrompt;
        setDraft(merged);
        if (restoredMentions.length > 0) {
          setMentions((prev) => {
            const keys = new Set(prev.map(mentionIdentityKey));
            const next = [...prev];
            for (const m of restoredMentions) {
              const k = mentionIdentityKey(m);
              if (!keys.has(k) && next.length < MAX_MENTIONS) {
                keys.add(k);
                next.push(m);
              }
            }
            return next;
          });
        }
        if (restoredHashes.length > 0) {
          const rebuilt = reconstructReadyAttachments(
            restoredHashes,
            resolvedThumbUrlsRef.current,
          );
          setAttachments((prev) => {
            const seen = new Set(prev.map((a) => a.blake3Hex).filter(Boolean));
            const next = [...prev];
            for (const item of rebuilt) {
              if (!seen.has(item.blake3Hex) && next.length < MAX_IMAGE_ATTACHMENTS) {
                next.push(item);
              }
            }
            return next;
          });
        }
      }
      setPendingRollbackDraftRestore(null);
      if (!isCoarseOrMobile()) {
        window.requestAnimationFrame(() => {
          composerTextareaRef.current?.focus();
        });
      }
    },
    [pendingRollbackDraftRestore, setDraft, setMentions, setAttachments],
  );

  const handleCancelRestoreEscape = useCallback(() => {
    sendAttemptIdRef.current += 1;
    clearSendTimers();
    setSubmissionPhase('idle');
    setPhaseText(undefined);
    if (inFlightDraftRef.current.length > 0) {
      setDraft(inFlightDraftRef.current);
    }
    if (inFlightMentionsRef.current.length > 0) {
      setMentions(inFlightMentionsRef.current);
    }
    if (inFlightAttachmentsRef.current.length > 0) {
      setAttachments(inFlightAttachmentsRef.current);
    }
    if (!isCoarseOrMobile()) {
      window.requestAnimationFrame(() => {
        composerTextareaRef.current?.focus();
      });
    }
  }, [clearSendTimers, setDraft, setMentions, setAttachments]);

  /**
   * Routes stalled `> 5 s` send escape genuinely through `ClientBridge.sendCommand(..., { preferOfflineMailbox: true })`
   * so the command receives a real UUIDv7, persists in the Sealed Offline Mailbox, updates topbar/queue drawer,
   * and clears the Composer draft ONLY after durable enqueue acknowledgement (`CS-02` / `CS-03 Q2`).
   */
  const handleQueueStalledOffline = useCallback(async () => {
    const promptToQueue = inFlightDraftRef.current || draft;
    const queuedMentions =
      inFlightMentionsRef.current.length > 0 ? inFlightMentionsRef.current : mentionsRef.current;
    const queuedAttachments =
      inFlightAttachmentsRef.current.length > 0
        ? inFlightAttachmentsRef.current
        : attachmentsRef.current;
    const readyHashes = queuedAttachments
      .filter((a) => a.status === 'ready' && a.blake3Hex)
      .map((a) => a.blake3Hex as string);
    if (promptToQueue.trim().length === 0 && queuedMentions.length === 0 && readyHashes.length === 0) {
      return;
    }
    const trimmedPrompt = promptToQueue.trim();
    if (trimmedPrompt === '/feedback' || /^\/feedback\s+/.test(trimmedPrompt)) {
      const feedbackBody = trimmedPrompt.replace(/^\/feedback\s*/, '').trim();
      const targetProjectId = task?.projectId ?? '';
      if (feedbackBody.length === 0 || !targetProjectId) {
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        setDraft(promptToQueue);
        return;
      }
      const attemptId = ++sendAttemptIdRef.current;
      clearSendTimers();
      setStreamActionError(null);
      setSubmissionPhase('silent_lock');
      setPhaseText(undefined);
      try {
        await bridge.submitOptimizationFeedback(
          host.hostId,
          targetProjectId,
          feedbackBody,
          { preferOfflineMailbox: true },
        );
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        setDraft('');
        setMentions([]);
        setAttachments([]);
        setSessionResetNotice(
          '响应较慢，/feedback 已转入离线密文信箱排队等待写入项目自优化问题池',
        );
      } catch (err) {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        setDraft(promptToQueue);
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'RELAY_UNREACHABLE',
                hostId: host.alias,
                harness: null,
                summary: '/feedback 写入离线密文信箱失败，草稿已原样保留在输入框中',
                recovery: { kind: 'restore_draft', label: '重试提交' },
              },
        );
      }
      return;
    }

    const effectivePrompt =
      promptToQueue.trim().length > 0 ? promptToQueue : '请结合所附上下文与截图进行分析。';

    const attemptId = ++sendAttemptIdRef.current;
    clearSendTimers();
    setStreamActionError(null);
    setSubmissionPhase('silent_lock');
    setPhaseText(undefined);

    try {
      const ack = await bridge.sendCommand(
        host.hostId,
        {
          type: 'send_turn',
          task_id: taskId,
          prompt: effectivePrompt,
          mentions: queuedMentions,
          asset_hashes: readyHashes,
          expected_last_turn_seq: stream.lastTurnSeq,
        },
        { preferOfflineMailbox: true },
      );
      if (sendAttemptIdRef.current !== attemptId) return;
      setSubmissionPhase('idle');
      setPhaseText(undefined);
      setDraft('');
      setMentions([]);
      setAttachments([]);
      commitScopeStream(scopeKeyRef.current, (prev) =>
        appendOptimisticUserPrompt(prev, {
          clientCmdId: ack.clientCmdId,
          prompt: effectivePrompt,
          mentions: queuedMentions,
          assetHashes: readyHashes,
          hostAlias: host.alias,
          tsMs: Date.now(),
          offlineQueued: ack.queuedOffline,
          harness: task?.defaultTriple.harness ?? 'claude',
          modelId: task?.defaultTriple.modelId ?? 'claude-sonnet-4-6',
        }),
      );
    } catch (err) {
      if (sendAttemptIdRef.current !== attemptId) return;
      setSubmissionPhase('idle');
      setPhaseText(undefined);
      // Preserve draft verbatim if offline mailbox enqueue failed (e.g., 8 MiB quota full)
      setDraft(promptToQueue);
      lastFailedActionRef.current = { kind: 'send_turn', text: promptToQueue };
      setStreamActionError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'RELAY_UNREACHABLE',
              hostId: host.alias,
              harness: null,
              summary: '转入离线密文信箱失败，原草稿已完整保留在输入框中',
              recovery: { kind: 'reconnect_now', label: '立即重连' },
            },
      );
    }
  }, [
    bridge,
    host.hostId,
    host.alias,
    taskId,
    task?.defaultTriple.harness,
    task?.defaultTriple.modelId,
    stream.lastTurnSeq,
    draft,
    clearSendTimers,
    setDraft,
    setMentions,
    setAttachments,
    commitScopeStream,
  ]);

  const handleInterrupt = useCallback(async () => {
    if (!stream.running || interrupting) return;
    const gen = scopeGenRef.current;
    setInterrupting(true);
    setStreamActionError(null);
    clearInterruptTimer();

    // `S-06` §3 row 3: timeout prompts user to reconnect if host stop confirmation does not arrive
    interruptTimerRef.current = window.setTimeout(() => {
      if (scopeGenRef.current !== gen) return;
      interruptTimerRef.current = null;
      setInterrupting(false);
      setStreamActionError({
        code: 'TURN_SEND_TIMEOUT',
        hostId: host.alias,
        harness: task?.defaultTriple.harness ?? 'claude',
        summary: '中断任务响应超时，宿主机尚未确认停止，请重新连接宿主机同步状态',
        recovery: { kind: 'reconnect_now', label: '立即重连' },
      });
    }, INTERRUPT_TIMEOUT_MS);

    try {
      await bridge.sendCommand(host.hostId, {
        type: 'interrupt_task',
        task_id: taskId,
      });
    } catch (err) {
      if (scopeGenRef.current !== gen) return;
      clearInterruptTimer();
      setInterrupting(false);
      if (isStructuredAppError(err) && err.code === 'TASK_ALREADY_IDLE') {
        commitScopeStream(scopeKeyRef.current, (prev) => ({
          ...prev,
          running: false,
          activeTurnSeq: null,
        }));
      } else {
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: task?.defaultTriple.harness ?? 'claude',
                summary: '中断任务请求失败，请重新连接宿主机后重试',
                recovery: { kind: 'reconnect_now', label: '立即重连' },
              },
        );
      }
    }
  }, [
    bridge,
    host.hostId,
    host.alias,
    taskId,
    task?.defaultTriple.harness,
    stream.running,
    interrupting,
    clearInterruptTimer,
    commitScopeStream,
  ]);

  const handleRevokeInlineOffline = useCallback(
    async (
      clientCmdId: string,
      originalPrompt: string,
      originalMentions: ContextMention[] = [],
      originalAssetHashes: string[] = [],
    ) => {
      const gen = scopeGenRef.current;
      const targetScope = scopeKeyRef.current;
      let outcome: InlineOfflineRevokeOutcome = 'failed';
      if (onRevokeOfflineCmd) {
        outcome = await onRevokeOfflineCmd(clientCmdId);
      } else {
        try {
          await bridge.sendCommand(host.hostId, {
            type: 'revoke_offline_command',
            target_cmd_id: clientCmdId,
          });
          outcome = 'removed';
        } catch (err) {
          if (isStructuredAppError(err) && err.code === 'OFFLINE_CMD_ALREADY_CONSUMED') {
            outcome = 'already_consumed';
          } else {
            outcome = 'failed';
            if (scopeGenRef.current === gen) {
              setStreamActionError(
                isStructuredAppError(err)
                  ? err
                  : {
                      code: 'RELAY_UNREACHABLE',
                      hostId: host.alias,
                      harness: null,
                      summary: '撤回离线指令失败，请检查与中继节点的连接后重试',
                      recovery: { kind: 'reconnect_now', label: '立即重连' },
                    },
              );
            }
          }
        }
      }

      if (outcome === 'removed') {
        commitScopeStream(targetScope, (prev) => removeOfflineQueuedPrompt(prev, clientCmdId));
        if (originalMentions.length > 0) {
          setMentions(
            (prev) => (prev.length > 0 ? prev : originalMentions),
            targetScope,
          );
        }
        if (originalAssetHashes.length > 0) {
          const restoredAssets = reconstructReadyAttachments(
            originalAssetHashes,
            resolvedThumbUrlsRef.current,
          );
          setAttachments(
            (prev) => (prev.length > 0 ? prev : restoredAssets),
            targetScope,
          );
        }
        if (scopeGenRef.current === gen) {
          setDraft(originalPrompt);
          if (!isCoarseOrMobile()) {
            window.requestAnimationFrame(() => {
              composerTextareaRef.current?.focus();
            });
          }
        } else {
          // User already switched away: preserve restored draft in originating task's slot without clobbering active Composer
          writeScopedDraftIfEmpty(targetScope, originalPrompt);
        }
      } else if (outcome === 'already_consumed') {
        commitScopeStream(targetScope, (prev) => removeOfflineQueuedPrompt(prev, clientCmdId));
      }
    },
    [
      bridge,
      host.hostId,
      host.alias,
      onRevokeOfflineCmd,
      setDraft,
      setMentions,
      setAttachments,
      commitScopeStream,
    ],
  );

  const handleRecoverStreamActionError = useCallback(() => {
    const err = streamActionError;
    if (!err) return;
    setStreamActionError(null);

    if (
      err.recovery.kind === 'reconnect_now' ||
      err.recovery.kind === 'sync_latest_state' ||
      err.recovery.kind === 'sync_latest_events'
    ) {
      if (onReconnectHost) {
        void onReconnectHost();
      } else {
        void bridge.reconnectHostNow(host.hostId);
      }
      return;
    }

    if (err.recovery.kind === 'manage_offline_queue' && onOpenOfflineQueue) {
      onOpenOfflineQueue();
      return;
    }

    if (err.recovery.kind === 'open_host_doctor' && onOpenHostDoctor) {
      onOpenHostDoctor();
      return;
    }

    if (err.recovery.kind === 'reselect_asset' || err.recovery.kind === 'replace_asset') {
      composerFileInputRef.current?.click();
      return;
    }

    if (err.recovery.kind === 'trim_attachments') {
      const firstRemoveBtn = document.querySelector<HTMLButtonElement>(
        '[data-testid="composer-attachment-bar"] [data-testid="composer-mention-remove-btn"], [data-testid="composer-attachment-bar"] [data-testid="composer-image-remove-btn"]',
      );
      firstRemoveBtn?.focus();
      return;
    }

    if (err.recovery.kind === 'retry_operation') {
      if (lastFailedActionRef.current?.kind === 'reset_task_session') {
        executeResetTaskSession();
        return;
      }
      const failedImages = attachmentsRef.current.filter((a) => a.status === 'error' && a.file);
      if (failedImages.length > 0) {
        for (const failedImg of failedImages) {
          handleRetryAttachment(failedImg.id);
        }
        return;
      }
    }

    if (err.recovery.kind === 'retry_turn' && lastFailedActionRef.current) {
      const pending = lastFailedActionRef.current;
      if (pending.kind === 'steer_turn') {
        void dispatchSteer(pending.text);
      } else if (pending.kind === 'send_turn') {
        void dispatchTurnPrompt(pending.text, true);
      }
      return;
    }

    if (!isCoarseOrMobile()) {
      composerTextareaRef.current?.focus();
    }
  }, [
    streamActionError,
    onReconnectHost,
    onOpenOfflineQueue,
    onOpenHostDoctor,
    bridge,
    host.hostId,
    executeResetTaskSession,
    handleRetryAttachment,
    dispatchSteer,
    dispatchTurnPrompt,
  ]);

  const recordToggleAndCommit = useCallback(
    (blockId: string, updater: (prev: StreamTimelineState) => StreamTimelineState) => {
      const targetScope = scopeKeyRef.current;
      const prev = streamCacheRef.current.get(targetScope) ?? createEmptyStreamState();
      const next = updater(prev);
      const findBlockById = (list: StreamBlock[]): StreamBlock | undefined => {
        for (const b of list) {
          if (b.id === blockId) return b;
          if (b.kind === 'rolled_back_group') {
            const nested = findBlockById(b.originalBlocks);
            if (nested) return nested;
          }
        }
        return undefined;
      };
      const toggled = findBlockById(next.blocks);
      if (
        toggled &&
        (toggled.kind === 'thinking' ||
          toggled.kind === 'readonly_tool_group' ||
          toggled.kind === 'file_edit_row' ||
          toggled.kind === 'shell_exec_row' ||
          toggled.kind === 'handoff_divider' ||
          toggled.kind === 'rolled_back_group' ||
          (toggled.kind === 'plan_card' && toggled.plan.status !== 'pending_approval') ||
          (toggled.kind === 'agents_md_sync' && toggled.proposal.status !== 'pending_approval') ||
          (toggled.kind === 'supervisor_note' && !toggled.escalated))
      ) {
        let scopeMap = toggledBlocksRef.current.get(targetScope);
        if (!scopeMap) {
          scopeMap = new Map<string, boolean>();
          toggledBlocksRef.current.set(targetScope, scopeMap);
        }
        scopeMap.set(blockId, toggled.expanded);
      }
      streamCacheRef.current.set(targetScope, next);
      if (scopeKeyRef.current === targetScope) {
        setStreamState({ scopeKey: targetScope, timeline: next });
      }
    },
    [],
  );

  const handleToggleThinking = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleThinkingBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleToggleToolBlock = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleToolBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleToggleRolledBackBlock = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleRolledBackBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleToggleHandoffDivider = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleHandoffDividerBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleTogglePlanCard = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => togglePlanCardBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleToggleAgentsMdCard = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleAgentsMdCardBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleToggleSupervisorNote = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleSupervisorNoteBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const resolveStreamPreviewUrl = useCallback(
    (blake3Hex: string, forceRetry = false) => {
      if (!forceRetry && resolvedThumbUrlsRef.current[blake3Hex]) {
        setStreamPreviewUrlState({ blake3Hex, loading: false, error: null });
        return;
      }
      const seq = ++streamPreviewUrlReqRef.current;
      setStreamPreviewUrlState({ blake3Hex, loading: true, error: null });
      void bridge
        .resolveAssetUrl(host.hostId, blake3Hex)
        .then((url) => {
          if (streamPreviewUrlReqRef.current !== seq) return;
          if (!url || url.trim().length === 0) {
            setStreamPreviewUrlState({
              blake3Hex,
              loading: false,
              error: '加载高清设计稿失败，请点击重试解码。',
            });
            return;
          }
          setResolvedThumbUrls((prev) => ({ ...prev, [blake3Hex]: url }));
          setStreamPreviewUrlState({ blake3Hex, loading: false, error: null });
        })
        .catch(() => {
          if (streamPreviewUrlReqRef.current !== seq) return;
          setStreamPreviewUrlState({
            blake3Hex,
            loading: false,
            error: '加载高清设计稿失败，请点击重试解码。',
          });
        });
    },
    [bridge, host.hostId],
  );

  useEffect(() => {
    if (!streamPreviewDesignHash) return;
    resolveStreamPreviewUrl(streamPreviewDesignHash, false);
  }, [streamPreviewDesignHash, resolveStreamPreviewUrl]);

  const handleToggleDesignAssetCard = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleDesignAssetCardBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleSubmitDesignAdopt = useCallback(
    async (
      blake3Hex: string,
      adopt: boolean,
      opts?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> => {
      const targetScope = scopeKeyRef.current;
      const ack = await bridge.sendCommand(
        host.hostId,
        {
          type: 'adopt_asset',
          task_id: taskId,
          blake3_hex: blake3Hex,
          adopt,
        },
        opts?.preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
      );
      if (ack.queuedOffline) {
        commitScopeStream(targetScope, (prev) =>
          markDesignAssetOfflineQueued(prev, blake3Hex, ack.clientCmdId),
        );
      }
      return ack;
    },
    [bridge, commitScopeStream, host.hostId, taskId],
  );

  const handleRevokeOfflineDesignAsset = useCallback(
    async (blake3Hex: string, clientCmdId: string) => {
      const targetScope = scopeKeyRef.current;
      if (onRevokeOfflineCmd) {
        const outcome = await onRevokeOfflineCmd(clientCmdId);
        if (outcome === 'removed' || outcome === 'already_consumed') {
          commitScopeStream(targetScope, (prev) =>
            markDesignAssetOfflineQueued(prev, blake3Hex, null),
          );
        }
        return;
      }
      await bridge.sendCommand(host.hostId, {
        type: 'revoke_offline_command',
        target_cmd_id: clientCmdId,
      });
      commitScopeStream(targetScope, (prev) =>
        markDesignAssetOfflineQueued(prev, blake3Hex, null),
      );
    },
    [bridge, commitScopeStream, host.hostId, onRevokeOfflineCmd],
  );

  const handleResolveSupervisorEscalation = useCallback(
    async (req: ResolveEscalationRequest) => {
      return bridge.sendCommand(
        host.hostId,
        {
          type: 'resolve_supervisor_escalation',
          task_id: taskId,
          escalation_id: req.escalationId,
          steer_prompt: req.steerPrompt,
          pause_task: req.pauseTask,
        },
        req.preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
      );
    },
    [bridge, host.hostId, taskId],
  );

  const handleSubmitAgentsMdDecision = useCallback(
    async (req: AgentsMdDecisionSubmitRequest) => {
      const targetScope = scopeKeyRef.current;
      const ack = await bridge.sendCommand(
        host.hostId,
        {
          type: 'decide_agents_md_sync',
          task_id: taskId,
          proposal_id: req.proposalId,
          approved: req.approved,
        },
        req.forceOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
      );
      if (ack.queuedOffline) {
        commitScopeStream(targetScope, (prev) =>
          markAgentsMdOfflineQueued(prev, req.proposalId, ack.clientCmdId),
        );
      }
      return { queuedOffline: ack.queuedOffline };
    },
    [bridge, commitScopeStream, host.hostId, taskId],
  );

  const handleRevokeOfflineAgentsMd = useCallback(
    async (proposalId: string, clientCmdId: string) => {
      const targetScope = scopeKeyRef.current;
      if (onRevokeOfflineCmd) {
        const outcome = await onRevokeOfflineCmd(clientCmdId);
        if (outcome === 'removed' || outcome === 'already_consumed') {
          commitScopeStream(targetScope, (prev) =>
            markAgentsMdOfflineQueued(prev, proposalId, null),
          );
        }
        return;
      }
      await bridge.sendCommand(host.hostId, {
        type: 'revoke_offline_command',
        target_cmd_id: clientCmdId,
      });
      commitScopeStream(targetScope, (prev) =>
        markAgentsMdOfflineQueued(prev, proposalId, null),
      );
    },
    [bridge, commitScopeStream, host.hostId, onRevokeOfflineCmd],
  );

  const handleSubmitPlanDecision = useCallback(
    async (req: PlanDecisionSubmitRequest) => {
      const targetScope = scopeKeyRef.current;
      const ack = await bridge.sendCommand(
        host.hostId,
        {
          type: 'decide_plan',
          plan_id: req.planId,
          approved: req.approved,
          feedback: req.feedback,
        },
        req.forceOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
      );
      if (ack.queuedOffline) {
        commitScopeStream(targetScope, (prev) =>
          markPlanOfflineQueued(prev, req.planId, ack.clientCmdId),
        );
      }
      return { queuedOffline: ack.queuedOffline };
    },
    [bridge, commitScopeStream, host.hostId],
  );

  const handleRevokeOfflinePlan = useCallback(
    async (planId: string, clientCmdId: string) => {
      const targetScope = scopeKeyRef.current;
      if (onRevokeOfflineCmd) {
        const outcome = await onRevokeOfflineCmd(clientCmdId);
        if (outcome === 'removed' || outcome === 'already_consumed') {
          commitScopeStream(targetScope, (prev) =>
            markPlanOfflineQueued(prev, planId, null),
          );
        }
        return;
      }
      await bridge.sendCommand(host.hostId, {
        type: 'revoke_offline_command',
        target_cmd_id: clientCmdId,
      });
      commitScopeStream(targetScope, (prev) =>
        markPlanOfflineQueued(prev, planId, null),
      );
    },
    [bridge, commitScopeStream, host.hostId, onRevokeOfflineCmd],
  );

  const handleSubmitApprovalDecision = useCallback(
    async (req: ApprovalSubmitRequest) => {
      const targetScope = scopeKeyRef.current;
      const ack = await bridge.sendCommand(
        host.hostId,
        {
          type: 'resolve_approval',
          approval_id: req.approvalId,
          decision: req.decision,
          updated_input_json: req.updatedInputJson,
          trust_prefix: req.trustPrefix,
        },
        req.forceOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
      );
      if (ack.queuedOffline) {
        commitScopeStream(targetScope, (prev) =>
          markApprovalOfflineQueued(prev, req.approvalId, ack.clientCmdId),
        );
      }
    },
    [bridge, commitScopeStream, host.hostId],
  );

  const handleRevokeOfflineApproval = useCallback(
    async (approvalId: string, clientCmdId: string) => {
      const targetScope = scopeKeyRef.current;
      if (onRevokeOfflineCmd) {
        const outcome = await onRevokeOfflineCmd(clientCmdId);
        if (outcome === 'removed' || outcome === 'already_consumed') {
          commitScopeStream(targetScope, (prev) =>
            markApprovalOfflineQueued(prev, approvalId, null),
          );
        }
        return;
      }
      await bridge.sendCommand(host.hostId, {
        type: 'revoke_offline_command',
        target_cmd_id: clientCmdId,
      });
      commitScopeStream(targetScope, (prev) =>
        markApprovalOfflineQueued(prev, approvalId, null),
      );
    },
    [bridge, commitScopeStream, host.hostId, onRevokeOfflineCmd],
  );

  const handleSyncLatestApprovalState = useCallback(() => {
    if (onReconnectHost) {
      void onReconnectHost();
    } else {
      void bridge.reconnectHostNow(host.hostId);
    }
  }, [bridge, host.hostId, onReconnectHost]);

  const pendingApprovalPositions = useMemo(() => {
    const indices: Array<{ index: number; approvalId: string }> = [];
    for (let i = 0; i < stream.blocks.length; i += 1) {
      const b = stream.blocks[i];
      if (b && b.kind === 'approval_card' && b.status === 'pending') {
        indices.push({ index: i, approvalId: b.approvalId });
      }
    }
    return indices;
  }, [stream.blocks]);

  const firstOutOfViewPending = useMemo(() => {
    if (pendingApprovalPositions.length === 0) return null;
    const out = pendingApprovalPositions.find(
      (entry) =>
        entry.index < viewportRange.firstVisibleIndex ||
        entry.index > viewportRange.lastVisibleIndex,
    );
    return out ?? null;
  }, [pendingApprovalPositions, viewportRange]);

  const handleJumpToPendingApproval = useCallback(() => {
    const target = firstOutOfViewPending ?? pendingApprovalPositions[0];
    if (!target) return;
    scrollToIndexRef.current?.(target.index);
    setHighlightedApprovalId(target.approvalId);
    if (highlightTimerRef.current !== null) {
      window.clearTimeout(highlightTimerRef.current);
    }
    highlightTimerRef.current = window.setTimeout(() => {
      highlightTimerRef.current = null;
      setHighlightedApprovalId(null);
    }, 1800);
  }, [firstOutOfViewPending, pendingApprovalPositions]);

  const pendingPlanPositions = useMemo(() => {
    const indices: Array<{
      index: number;
      planId: string;
      stepCount: number;
      offlineQueued: boolean;
    }> = [];
    for (let i = 0; i < stream.blocks.length; i += 1) {
      const b = stream.blocks[i];
      if (b && b.kind === 'plan_card' && b.plan.status === 'pending_approval') {
        indices.push({
          index: i,
          planId: b.planId,
          stepCount: b.plan.steps.length,
          offlineQueued: b.offlineQueuedCmdId !== null,
        });
      }
    }
    return indices;
  }, [stream.blocks]);

  const firstOutOfViewPendingPlan = useMemo(() => {
    if (pendingPlanPositions.length === 0) return null;
    const out = pendingPlanPositions.find(
      (entry) =>
        entry.index < viewportRange.firstVisibleIndex ||
        entry.index > viewportRange.lastVisibleIndex,
    );
    return out ?? null;
  }, [pendingPlanPositions, viewportRange]);

  const handleJumpToPendingPlan = useCallback(() => {
    const target = firstOutOfViewPendingPlan ?? pendingPlanPositions[0];
    if (!target) return;
    scrollToIndexRef.current?.(target.index);
    setHighlightedPlanId(target.planId);
    if (planHighlightTimerRef.current !== null) {
      window.clearTimeout(planHighlightTimerRef.current);
    }
    planHighlightTimerRef.current = window.setTimeout(() => {
      planHighlightTimerRef.current = null;
      setHighlightedPlanId(null);
    }, 1800);
  }, [firstOutOfViewPendingPlan, pendingPlanPositions]);

  const clearStickyPlanTimers = useCallback(() => {
    if (stickyPlanPhaseTimerRef.current !== null) {
      window.clearTimeout(stickyPlanPhaseTimerRef.current);
      stickyPlanPhaseTimerRef.current = null;
    }
    if (stickyPlanSlowTimerRef.current !== null) {
      window.clearTimeout(stickyPlanSlowTimerRef.current);
      stickyPlanSlowTimerRef.current = null;
    }
  }, []);

  const handleQuickApproveStickyPlan = useCallback(
    async (forceOfflineMailbox = false) => {
      const target = firstOutOfViewPendingPlan ?? pendingPlanPositions[0];
      if (!target || isTaskTerminal || target.offlineQueued) {
        return;
      }
      if (
        !forceOfflineMailbox &&
        stickyPlanSubmitState.planId === target.planId &&
        stickyPlanSubmitState.phase !== 'idle'
      ) {
        return;
      }
      const gen = ++stickyPlanGenRef.current;
      clearStickyPlanTimers();
      setStickyPlanSubmitState({ planId: target.planId, phase: 'locking' });
      setStreamActionError(null);

      stickyPlanPhaseTimerRef.current = window.setTimeout(() => {
        if (stickyPlanGenRef.current === gen) {
          setStickyPlanSubmitState({ planId: target.planId, phase: 'sending' });
        }
      }, 150);

      stickyPlanSlowTimerRef.current = window.setTimeout(() => {
        if (stickyPlanGenRef.current === gen) {
          setStickyPlanSubmitState({ planId: target.planId, phase: 'slow' });
        }
      }, 5_000);

      try {
        await handleSubmitPlanDecision({
          planId: target.planId,
          approved: true,
          feedback: null,
          forceOfflineMailbox,
        });
        if (stickyPlanGenRef.current !== gen) return;
        clearStickyPlanTimers();
        setStickyPlanSubmitState({ planId: null, phase: 'idle' });
      } catch (err) {
        if (stickyPlanGenRef.current !== gen) return;
        clearStickyPlanTimers();
        setStickyPlanSubmitState({ planId: null, phase: 'idle' });
        if (isStructuredAppError(err) && err.code === 'PLAN_ALREADY_DECIDED') {
          // Smooth dual-device convergence (`CS-07`): never render a red error banner on race loser
          handleSyncLatestApprovalState();
          return;
        }
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: host.alias,
                harness: null,
                summary: '批准执行计划失败，请定位至计划卡片重试或同步最新状态',
                recovery: { kind: 'sync_latest_state', label: '同步最新状态' },
              },
        );
      }
    },
    [
      firstOutOfViewPendingPlan,
      pendingPlanPositions,
      isTaskTerminal,
      stickyPlanSubmitState.planId,
      stickyPlanSubmitState.phase,
      clearStickyPlanTimers,
      handleSubmitPlanDecision,
      handleSyncLatestApprovalState,
      host.alias,
    ],
  );

  const handleCancelSlowStickyPlan = useCallback(() => {
    stickyPlanGenRef.current += 1;
    clearStickyPlanTimers();
    setStickyPlanSubmitState({ planId: null, phase: 'idle' });
  }, [clearStickyPlanTimers]);

  // Reset sticky plan submit state & timers whenever its target `planId` leaves pending state
  useEffect(() => {
    if (
      stickyPlanSubmitState.planId !== null &&
      !pendingPlanPositions.some((p) => p.planId === stickyPlanSubmitState.planId)
    ) {
      stickyPlanGenRef.current += 1;
      clearStickyPlanTimers();
      setStickyPlanSubmitState({ planId: null, phase: 'idle' });
    }
    setStreamActionError((prev) => (prev?.code === 'PLAN_ALREADY_DECIDED' ? null : prev));
  }, [pendingPlanPositions, stickyPlanSubmitState.planId, clearStickyPlanTimers]);

  const pendingAgentsMdPositions = useMemo(() => {
    const indices: Array<{
      index: number;
      proposalId: string;
      offlineQueued: boolean;
    }> = [];
    for (let i = 0; i < stream.blocks.length; i += 1) {
      const b = stream.blocks[i];
      if (b && b.kind === 'agents_md_sync' && b.proposal.status === 'pending_approval') {
        indices.push({
          index: i,
          proposalId: b.proposalId,
          offlineQueued: b.offlineQueuedCmdId !== null,
        });
      }
    }
    return indices;
  }, [stream.blocks]);

  const firstOutOfViewPendingAgentsMd = useMemo(() => {
    if (pendingAgentsMdPositions.length === 0) return null;
    const out = pendingAgentsMdPositions.find(
      (entry) =>
        entry.index < viewportRange.firstVisibleIndex ||
        entry.index > viewportRange.lastVisibleIndex,
    );
    return out ?? null;
  }, [pendingAgentsMdPositions, viewportRange]);

  const handleJumpToPendingAgentsMd = useCallback(() => {
    const target = firstOutOfViewPendingAgentsMd ?? pendingAgentsMdPositions[0];
    if (!target) return;
    scrollToIndexRef.current?.(target.index);
    setHighlightedAgentsMdId(target.proposalId);
    if (agentsMdHighlightTimerRef.current !== null) {
      window.clearTimeout(agentsMdHighlightTimerRef.current);
    }
    agentsMdHighlightTimerRef.current = window.setTimeout(() => {
      agentsMdHighlightTimerRef.current = null;
      setHighlightedAgentsMdId(null);
    }, 1800);
  }, [firstOutOfViewPendingAgentsMd, pendingAgentsMdPositions]);

  const clearStickyAgentsMdTimers = useCallback(() => {
    if (stickyAgentsMdPhaseTimerRef.current !== null) {
      window.clearTimeout(stickyAgentsMdPhaseTimerRef.current);
      stickyAgentsMdPhaseTimerRef.current = null;
    }
    if (stickyAgentsMdSlowTimerRef.current !== null) {
      window.clearTimeout(stickyAgentsMdSlowTimerRef.current);
      stickyAgentsMdSlowTimerRef.current = null;
    }
  }, []);

  const handleQuickApproveStickyAgentsMd = useCallback(
    async (forceOfflineMailbox = false) => {
      const target = firstOutOfViewPendingAgentsMd ?? pendingAgentsMdPositions[0];
      if (!target || isTaskTerminal || target.offlineQueued) {
        return;
      }
      if (
        !forceOfflineMailbox &&
        stickyAgentsMdSubmitState.proposalId === target.proposalId &&
        stickyAgentsMdSubmitState.phase !== 'idle'
      ) {
        return;
      }
      const gen = ++stickyAgentsMdGenRef.current;
      clearStickyAgentsMdTimers();
      setStickyAgentsMdSubmitState({ proposalId: target.proposalId, phase: 'locking' });
      setStreamActionError(null);

      stickyAgentsMdPhaseTimerRef.current = window.setTimeout(() => {
        if (stickyAgentsMdGenRef.current === gen) {
          setStickyAgentsMdSubmitState({ proposalId: target.proposalId, phase: 'sending' });
        }
      }, 150);

      stickyAgentsMdSlowTimerRef.current = window.setTimeout(() => {
        if (stickyAgentsMdGenRef.current === gen) {
          setStickyAgentsMdSubmitState({ proposalId: target.proposalId, phase: 'slow' });
        }
      }, 5_000);

      try {
        await handleSubmitAgentsMdDecision({
          proposalId: target.proposalId,
          approved: true,
          forceOfflineMailbox,
        });
        if (stickyAgentsMdGenRef.current !== gen) return;
        clearStickyAgentsMdTimers();
        setStickyAgentsMdSubmitState({ proposalId: null, phase: 'idle' });
      } catch (err) {
        if (stickyAgentsMdGenRef.current !== gen) return;
        clearStickyAgentsMdTimers();
        setStickyAgentsMdSubmitState({ proposalId: null, phase: 'idle' });
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'AGENTS_MD_BASELINE_CONFLICT',
                hostId: host.alias,
                harness: null,
                summary: '批准写入 AGENTS.md 失败，请定位至提案卡片同步最新状态后重试',
                recovery: { kind: 'sync_latest_state', label: '同步最新状态' },
              },
        );
      }
    },
    [
      clearStickyAgentsMdTimers,
      firstOutOfViewPendingAgentsMd,
      handleSubmitAgentsMdDecision,
      host.alias,
      isTaskTerminal,
      pendingAgentsMdPositions,
      stickyAgentsMdSubmitState.phase,
      stickyAgentsMdSubmitState.proposalId,
    ],
  );

  const handleCancelSlowStickyAgentsMd = useCallback(() => {
    stickyAgentsMdGenRef.current += 1;
    clearStickyAgentsMdTimers();
    setStickyAgentsMdSubmitState({ proposalId: null, phase: 'idle' });
  }, [clearStickyAgentsMdTimers]);

  useEffect(() => {
    if (
      stickyAgentsMdSubmitState.proposalId !== null &&
      !pendingAgentsMdPositions.some((p) => p.proposalId === stickyAgentsMdSubmitState.proposalId)
    ) {
      stickyAgentsMdGenRef.current += 1;
      clearStickyAgentsMdTimers();
      setStickyAgentsMdSubmitState({ proposalId: null, phase: 'idle' });
    }
  }, [pendingAgentsMdPositions, stickyAgentsMdSubmitState.proposalId, clearStickyAgentsMdTimers]);

  const findOfflineDesignQueueItem = useCallback(
    (blake3Hex: string, explicitCmdId: string | null): OfflineQueueItem | null => {
      if (explicitCmdId) {
        return offlineQueue.find((q) => q.clientCmdId === explicitCmdId) ?? null;
      }
      return (
        offlineQueue.find(
          (q) =>
            q.taskId === taskId &&
            (q.summaryLabel.includes(blake3Hex.slice(0, 10)) ||
              q.summaryLabel.includes(blake3Hex.slice(0, 8)) ||
              q.summaryLabel.includes(blake3Hex)),
        ) ?? null
      );
    },
    [offlineQueue, taskId],
  );

  const pendingDesignPositions = useMemo(() => {
    const indices: Array<{
      index: number;
      blake3Hex: string;
      offlineQueued: boolean;
    }> = [];
    for (let i = 0; i < stream.blocks.length; i += 1) {
      const b = stream.blocks[i];
      if (b && b.kind === 'design_asset' && b.state === 'pending') {
        indices.push({
          index: i,
          blake3Hex: b.blake3Hex,
          offlineQueued:
            findOfflineDesignQueueItem(b.blake3Hex, b.offlineQueuedCmdId) !== null,
        });
      }
    }
    return indices;
  }, [stream.blocks, findOfflineDesignQueueItem]);

  const firstOutOfViewPendingDesign = useMemo(() => {
    if (pendingDesignPositions.length === 0) return null;
    const out = pendingDesignPositions.find(
      (entry) =>
        entry.index < viewportRange.firstVisibleIndex ||
        entry.index > viewportRange.lastVisibleIndex,
    );
    return out ?? null;
  }, [pendingDesignPositions, viewportRange]);

  const handleJumpToPendingDesign = useCallback(() => {
    const target = firstOutOfViewPendingDesign ?? pendingDesignPositions[0];
    if (!target) return;
    scrollToIndexRef.current?.(target.index);
    setHighlightedDesignHash(target.blake3Hex);
    if (designHighlightTimerRef.current !== null) {
      window.clearTimeout(designHighlightTimerRef.current);
    }
    designHighlightTimerRef.current = window.setTimeout(() => {
      designHighlightTimerRef.current = null;
      setHighlightedDesignHash(null);
    }, 1800);
  }, [firstOutOfViewPendingDesign, pendingDesignPositions]);

  const clearStickyDesignTimers = useCallback(() => {
    if (stickyDesignPhaseTimerRef.current !== null) {
      window.clearTimeout(stickyDesignPhaseTimerRef.current);
      stickyDesignPhaseTimerRef.current = null;
    }
    if (stickyDesignSlowTimerRef.current !== null) {
      window.clearTimeout(stickyDesignSlowTimerRef.current);
      stickyDesignSlowTimerRef.current = null;
    }
  }, []);

  const handleQuickAdoptStickyDesign = useCallback(
    async (forceOfflineMailbox = false) => {
      const target = firstOutOfViewPendingDesign ?? pendingDesignPositions[0];
      if (!target || isTaskTerminal || target.offlineQueued) {
        return;
      }
      if (
        !forceOfflineMailbox &&
        stickyDesignSubmitState.blake3Hex === target.blake3Hex &&
        stickyDesignSubmitState.phase !== 'idle'
      ) {
        return;
      }
      const gen = ++stickyDesignGenRef.current;
      clearStickyDesignTimers();
      setStickyDesignSubmitState({ blake3Hex: target.blake3Hex, phase: 'locking' });
      setStreamActionError(null);

      stickyDesignPhaseTimerRef.current = window.setTimeout(() => {
        if (stickyDesignGenRef.current === gen) {
          setStickyDesignSubmitState({ blake3Hex: target.blake3Hex, phase: 'sending' });
        }
      }, 150);

      stickyDesignSlowTimerRef.current = window.setTimeout(() => {
        if (stickyDesignGenRef.current === gen) {
          setStickyDesignSubmitState({ blake3Hex: target.blake3Hex, phase: 'slow' });
        }
      }, 5_000);

      try {
        await handleSubmitDesignAdopt(target.blake3Hex, true, {
          preferOfflineMailbox: forceOfflineMailbox || isOffline,
        });
        if (stickyDesignGenRef.current !== gen) return;
        clearStickyDesignTimers();
        setStickyDesignSubmitState({ blake3Hex: null, phase: 'idle' });
      } catch (err) {
        if (stickyDesignGenRef.current !== gen) return;
        clearStickyDesignTimers();
        setStickyDesignSubmitState({ blake3Hex: null, phase: 'idle' });
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: host.alias,
                harness: null,
                summary: '采用设计稿失败，请定位至设计稿卡片重试操作',
                recovery: { kind: 'retry_operation', label: '重试采用' },
              },
        );
      }
    },
    [
      clearStickyDesignTimers,
      firstOutOfViewPendingDesign,
      handleSubmitDesignAdopt,
      host.alias,
      isOffline,
      isTaskTerminal,
      pendingDesignPositions,
      stickyDesignSubmitState.blake3Hex,
      stickyDesignSubmitState.phase,
    ],
  );

  const handleCancelSlowStickyDesign = useCallback(() => {
    stickyDesignGenRef.current += 1;
    clearStickyDesignTimers();
    setStickyDesignSubmitState({ blake3Hex: null, phase: 'idle' });
  }, [clearStickyDesignTimers]);

  useEffect(() => {
    if (
      stickyDesignSubmitState.blake3Hex !== null &&
      !pendingDesignPositions.some((p) => p.blake3Hex === stickyDesignSubmitState.blake3Hex)
    ) {
      stickyDesignGenRef.current += 1;
      clearStickyDesignTimers();
      setStickyDesignSubmitState({ blake3Hex: null, phase: 'idle' });
    }
  }, [pendingDesignPositions, stickyDesignSubmitState.blake3Hex, clearStickyDesignTimers]);

  useEffect(() => {
    return () => {
      if (highlightTimerRef.current !== null) {
        window.clearTimeout(highlightTimerRef.current);
      }
      if (planHighlightTimerRef.current !== null) {
        window.clearTimeout(planHighlightTimerRef.current);
      }
      if (agentsMdHighlightTimerRef.current !== null) {
        window.clearTimeout(agentsMdHighlightTimerRef.current);
      }
      if (designHighlightTimerRef.current !== null) {
        window.clearTimeout(designHighlightTimerRef.current);
      }
      if (eventAnchorHighlightTimerRef.current !== null) {
        window.clearTimeout(eventAnchorHighlightTimerRef.current);
      }
      clearStickyPlanTimers();
      clearStickyAgentsMdTimers();
      clearStickyDesignTimers();
    };
  }, [clearStickyPlanTimers, clearStickyAgentsMdTimers, clearStickyDesignTimers]);

  const turnAssistantMeta = useMemo(() => {
    const contextByTurn = new Map<
      number,
      { harness: HarnessKind; modelId: string; tsMs: number }
    >();
    const firstAssistantIdByTurn = new Map<string, string>();
    const partsByTurn = new Map<string, string[]>();
    const streamingByTurn = new Map<string, boolean>();
    for (const blk of stream.blocks) {
      if (blk.kind === 'user_prompt' && blk.turnSeq !== null) {
        contextByTurn.set(blk.turnSeq, {
          harness: blk.harness,
          modelId: blk.modelId,
          tsMs: blk.tsMs,
        });
      } else if (blk.kind === 'assistant_message') {
        const key = blk.turnSeq !== null ? `t:${blk.turnSeq}` : `b:${blk.id}`;
        if (!firstAssistantIdByTurn.has(key)) {
          firstAssistantIdByTurn.set(key, blk.id);
        }
        const trimmed = blk.text.trim();
        if (trimmed.length > 0) {
          const list = partsByTurn.get(key);
          if (list) {
            list.push(trimmed);
          } else {
            partsByTurn.set(key, [trimmed]);
          }
        }
        if (blk.streaming) {
          streamingByTurn.set(key, true);
        }
      }
    }
    const fullTextByTurn = new Map<string, string>();
    for (const [key, parts] of partsByTurn) {
      fullTextByTurn.set(key, parts.join('\n\n'));
    }
    return { contextByTurn, firstAssistantIdByTurn, fullTextByTurn, streamingByTurn };
  }, [stream.blocks]);

  const renderBlock = useCallback(
    (block: StreamBlock) => {
      if (block.kind === 'user_prompt') {
        return (
          <div className="cc-stream-row-pad cc-stream-row-pad--turn">
            <article
              className={`cc-user-anchor${block.offlineQueued ? ' cc-user-anchor--offline' : ''}`}
              data-testid={block.offlineQueued ? 'stream-user-anchor-offline' : 'stream-user-anchor'}
              data-event-seq={block.eventSeq ?? undefined}
            >
              <div className="cc-user-anchor-head">
                <div className="cc-user-anchor-identity">
                  <span className="cc-user-anchor-role">你</span>
                  <span className="cc-user-anchor-target">
                    <span>· 派发至 </span>
                    <span translate="no">{block.hostAlias}</span>
                    {task?.branchName ? (
                      <>
                        <span> · </span>
                        <span translate="no">{task.branchName}</span>
                      </>
                    ) : null}
                  </span>
                </div>
                <div className="cc-user-anchor-meta">
                  <Badge tone={block.harness} dot>
                    <span translate="no">{`${HARNESS_LABEL[block.harness]} · ${block.modelId}`}</span>
                  </Badge>
                  <span translate="no">{formatClockTime(block.tsMs)}</span>
                  {block.offlineQueued ? (
                    <Badge tone="warning" dot data-testid="stream-offline-badge">
                      已入离线信箱
                    </Badge>
                  ) : null}
                  {supportsTurnRollback &&
                  !isTaskCancelled &&
                  !block.offlineQueued &&
                  block.turnSeq !== null ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={
                        isOffline ||
                        stream.running ||
                        !rollbackWindowSet.has(block.turnSeq)
                      }
                      disabledReason={
                        isOffline
                          ? '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付'
                          : stream.running
                            ? '任务正在执行中，请先中断后再回滚或交付'
                            : !rollbackWindowSet.has(block.turnSeq)
                              ? '仅保留最近 10 轮文件快照，更早轮次不可回滚'
                              : undefined
                      }
                      onClick={() => {
                        rollbackAttemptRef.current += 1;
                        setPendingRollbackTurnSeq(block.turnSeq);
                        setRollbackDriftError(null);
                        setRollbackGeneralError(null);
                      }}
                      data-testid={`turn-rollback-btn-${block.turnSeq}`}
                    >
                      回滚至此轮前
                    </Button>
                  ) : null}
                </div>
              </div>
              <div className="cc-user-anchor-body">{block.prompt}</div>
              {block.mentions.length > 0 || block.assetHashes.length > 0 ? (
                <div
                  className="cc-user-anchor-attachments"
                  data-testid="stream-user-anchor-attachments"
                >
                  {block.mentions.map((mention) => {
                    const rangeLabel = formatMentionRangeLabel(mention);
                    return (
                      <span
                        key={mentionIdentityKey(mention)}
                        className="cc-user-anchor-mention-pill"
                        data-testid="stream-user-mention-pill"
                      >
                        <Badge tone={mention.isDir ? 'accent' : 'neutral'}>
                          {mention.isDir ? '目录' : '文件'}
                        </Badge>
                        <MiddleTruncate text={`@${mention.relPath}${rangeLabel}`} />
                      </span>
                    );
                  })}
                  {block.assetHashes.map((blake3Hex, idx) => {
                    const thumbUrl = resolvedThumbUrls[blake3Hex];
                    return (
                      <Button
                        key={`${blake3Hex}-${idx}`}
                        variant="ghost"
                        size="sm"
                        className="cc-user-anchor-thumb-btn"
                        aria-label={`预览已发送图片附件 ${idx + 1}`}
                        data-testid="stream-user-asset-thumb"
                        onClick={() =>
                          setPreviewTarget({
                            blake3Hex,
                            label: `附件图片 ${idx + 1}`,
                            initialUrl: thumbUrl ?? null,
                          })
                        }
                      >
                        {thumbUrl ? (
                          <img
                            src={thumbUrl}
                            alt={`附件图片 ${idx + 1}`}
                            className="cc-user-anchor-thumb-img"
                          />
                        ) : (
                          <Badge tone="neutral">{`图片 ${idx + 1}`}</Badge>
                        )}
                      </Button>
                    );
                  })}
                </div>
              ) : null}
              {block.missingMentions.length > 0 ? (
                <div
                  className="cc-user-anchor-missing-note"
                  role="status"
                  data-testid="stream-missing-mentions-notice"
                >
                  {`注：引用的 ${block.missingMentions.join('、')} 当前在磁盘不存在，已向模型明确说明`}
                </div>
              ) : null}
              {block.offlineQueued && block.clientCmdId ? (
                <div className="cc-user-anchor-offline-bar">
                  <span>宿主机离线，指令已加密暂存至离线信箱</span>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      void handleRevokeInlineOffline(
                        block.clientCmdId as string,
                        block.prompt,
                        block.mentions,
                        block.assetHashes,
                      );
                    }}
                    data-testid="stream-offline-revoke-btn"
                  >
                    撤回
                  </Button>
                </div>
              ) : null}
            </article>
          </div>
        );
      }

      if (block.kind === 'thinking') {
        return (
          <div className="cc-stream-row-pad cc-stream-row-pad--tool">
            <ThinkingBlock block={block} onToggle={handleToggleThinking} />
          </div>
        );
      }

      if (block.kind === 'readonly_tool_group') {
        return (
          <div className="cc-stream-row-pad cc-stream-row-pad--tool">
            <ReadOnlyToolGroupCapsule block={block} onToggle={handleToggleToolBlock} />
          </div>
        );
      }

      if (block.kind === 'file_edit_row') {
        return (
          <div className="cc-stream-row-pad cc-stream-row-pad--tool">
            <FileEditRow
              block={block}
              onToggle={handleToggleToolBlock}
              onOpenDiff={onOpenDiffFile}
            />
          </div>
        );
      }

      if (block.kind === 'shell_exec_row') {
        return (
          <div className="cc-stream-row-pad cc-stream-row-pad--tool">
            <ShellExecRow block={block} onToggle={handleToggleToolBlock} />
          </div>
        );
      }

      if (block.kind === 'approval_card') {
        return (
          <div className="cc-stream-row-pad">
            <ApprovalCard
              hostId={host.hostId}
              hostAlias={host.alias}
              taskId={taskId}
              block={block}
              isOffline={isOffline}
              highlighted={highlightedApprovalId === block.approvalId}
              onSubmitDecision={handleSubmitApprovalDecision}
              onRevokeOfflineDecision={(clientCmdId) =>
                handleRevokeOfflineApproval(block.approvalId, clientCmdId)
              }
              onSyncLatestState={handleSyncLatestApprovalState}
            />
          </div>
        );
      }

      if (block.kind === 'plan_card') {
        return (
          <div className="cc-stream-row-pad">
            <PlanApprovalCard
              key={`${host.hostId}:${taskId}:${block.id}`}
              hostId={host.hostId}
              hostAlias={host.alias}
              taskId={taskId}
              block={block}
              isTaskTerminal={isTaskTerminal}
              isOffline={isOffline}
              isMobile={isMobileViewport}
              highlighted={highlightedPlanId === block.planId}
              onToggleExpand={handleTogglePlanCard}
              onSubmitDecision={handleSubmitPlanDecision}
              onRevokeOfflineDecision={(clientCmdId) =>
                handleRevokeOfflinePlan(block.planId, clientCmdId)
              }
              onSyncLatestState={handleSyncLatestApprovalState}
            />
          </div>
        );
      }

      if (block.kind === 'agents_md_sync') {
        return (
          <div className="cc-stream-row-pad">
            <AgentsMdSyncCard
              key={`${host.hostId}:${taskId}:${block.id}`}
              hostAlias={host.alias}
              block={block}
              isTaskTerminal={isTaskTerminal}
              isOffline={isOffline}
              isMobile={isMobileViewport}
              highlighted={highlightedAgentsMdId === block.proposalId}
              onToggleExpand={handleToggleAgentsMdCard}
              onSubmitDecision={handleSubmitAgentsMdDecision}
              onRevokeOfflineDecision={(clientCmdId) =>
                handleRevokeOfflineAgentsMd(block.proposalId, clientCmdId)
              }
              onSyncLatestState={handleSyncLatestApprovalState}
            />
          </div>
        );
      }

      if (block.kind === 'supervisor_note') {
        return (
          <div className="cc-stream-row-pad">
            <SupervisorNotePill
              key={`${host.hostId}:${taskId}:${block.id}`}
              block={block}
              onToggleExpand={handleToggleSupervisorNote}
            />
          </div>
        );
      }

      if (block.kind === 'design_asset') {
        const queuedItem = findOfflineDesignQueueItem(
          block.blake3Hex,
          block.offlineQueuedCmdId,
        );
        return (
          <div className="cc-stream-row-pad">
            <DesignAssetStreamCard
              key={`${host.hostId}:${taskId}:${block.id}`}
              hostAlias={host.alias}
              blake3Hex={block.blake3Hex}
              relPath={block.relPath}
              mime={block.mime}
              byteLen={block.byteLen}
              width={block.width}
              height={block.height}
              role={block.role}
              state={block.state}
              prompt={block.prompt}
              resolvedUrl={resolvedThumbUrls[block.blake3Hex] ?? null}
              expanded={block.expanded}
              highlighted={highlightedDesignHash === block.blake3Hex}
              isTaskTerminal={isTaskTerminal}
              isOffline={isOffline}
              offlineQueueItem={queuedItem}
              onToggleExpand={() => handleToggleDesignAssetCard(block.id)}
              onOpenPreview={() => {
                setStreamPreviewDesignHash(block.blake3Hex);
                resolveStreamPreviewUrl(block.blake3Hex, false);
              }}
              onAdopt={(opts) => handleSubmitDesignAdopt(block.blake3Hex, true, opts)}
              onRevokeOfflineCmd={(cmdId) =>
                handleRevokeOfflineDesignAsset(block.blake3Hex, cmdId)
              }
            />
          </div>
        );
      }

      if (block.kind === 'steer') {
        if (
          block.mode === 'soft_preempt' &&
          block.waitingToolCallId !== null &&
          stream.running
        ) {
          const elapsedMs = Math.max(0, softPreemptNowMs - (block.waitingStartedAtMs ?? block.tsMs));
          const remainingSec = Math.max(0, Math.ceil((10_000 - elapsedMs) / 1000));
          const isForcing = forcePreemptingSteerId === block.id;
          return (
            <div className="cc-stream-row-pad">
              <div
                className="cc-steer-row cc-steer-row--waiting"
                role="status"
                data-testid="stream-steer-waiting-bar"
              >
                <div className="cc-steer-waiting-copy">
                  <span
                    className="cc-steer-prefix cc-steer-prefix--waiting"
                    data-testid="steer-waiting-countdown"
                  >
                    {`⏳ 等待当前工具落定后注入引导（剩余 ${remainingSec}s）`}
                  </span>
                  <span className="cc-steer-text">{block.text}</span>
                </div>
                <Button
                  variant="danger"
                  size="sm"
                  className="cc-steer-force-btn"
                  loading={isForcing}
                  loadingDelayMs={150}
                  loadingLabel="正在强断并改向…"
                  disabled={isForcing || isOffline}
                  disabledReason={isOffline ? '宿主机离线，暂无法强断当前工具' : undefined}
                  onClick={() => {
                    void handleForcePreemptSteer(block);
                  }}
                  data-testid="steer-force-preempt-btn"
                >
                  立即强断并改向
                </Button>
              </div>
            </div>
          );
        }
        const prefix =
          block.mode === 'soft_preempt'
            ? '⚡ 已改向并续跑'
            : block.mode === 'native_live'
              ? '⚡ 已实时注入引导'
              : '⏳ 已排队引导';
        return (
          <div className="cc-stream-row-pad">
            <div className="cc-steer-row" role="status" data-testid="stream-steer-anchor">
              <span className="cc-steer-prefix">{prefix}</span>
              <span className="cc-steer-text">{block.text}</span>
            </div>
          </div>
        );
      }

      if (block.kind === 'assistant_message') {
        const turnKey = block.turnSeq !== null ? `t:${block.turnSeq}` : `b:${block.id}`;
        const isFirstInTurn = turnAssistantMeta.firstAssistantIdByTurn.get(turnKey) === block.id;
        const turnCtx =
          block.turnSeq !== null ? turnAssistantMeta.contextByTurn.get(block.turnSeq) : undefined;
        const resolvedHarness = turnCtx?.harness ?? task?.defaultTriple.harness;
        const resolvedModelId = turnCtx?.modelId ?? task?.defaultTriple.modelId;
        return (
          <div className="cc-stream-row-pad">
            <MarkdownMessage
              block={block}
              harness={resolvedHarness}
              modelId={resolvedModelId}
              tsMs={block.startedAtMs}
              showHeader={isFirstInTurn}
              copyText={isFirstInTurn ? turnAssistantMeta.fullTextByTurn.get(turnKey) : undefined}
              copyStreaming={
                isFirstInTurn ? Boolean(turnAssistantMeta.streamingByTurn.get(turnKey)) : undefined
              }
            />
          </div>
        );
      }

      if (block.kind === 'handoff_divider') {
        return (
          <div className="cc-stream-row-pad">
            <HandoffDividerCard
              key={`${host.hostId}:${taskId}:${block.id}`}
              blockId={block.id}
              from={block.from}
              to={block.to}
              channelId={block.channelId}
              authoritativeVerbatim={block.authoritativeVerbatim}
              artifactPath={block.artifactPath}
              previewMarkdown={block.previewMarkdown}
              lineageCount={block.lineageCount}
              expanded={block.expanded}
              onToggleExpand={() => handleToggleHandoffDivider(block.id)}
              onReadFullArtifact={(relPath) =>
                bridge.readTaskArtifact(host.hostId, taskId, relPath)
              }
            />
          </div>
        );
      }

      if (block.kind === 'external_sync_banner') {
        const harnessName = HARNESS_LABEL[block.harness] ?? block.harness;
        const summaryCopy =
          block.deltaItems > 0 ? (
            <>
              已从原终端差量追平{' '}
              <span className="cc-tabular-num" data-testid="stream-external-sync-delta-count">
                {block.deltaItems}
              </span>{' '}
              条新增对话，无消息断层
            </>
          ) : block.releaseTransition ? (
            '已释放回本地终端 CLI（可随时按游标追平新增对话）'
          ) : (
            '已与原终端日志对齐，暂无新增对话'
          );
        return (
          <div className="cc-stream-row-pad">
            <section
              className={`cc-ext-sync-block${block.releaseTransition ? ' cc-ext-sync-block--released' : ''}`}
              role="status"
              data-testid="stream-external-sync-banner"
              data-delta-items={block.deltaItems}
              data-released={block.released ? 'true' : 'false'}
            >
              <div className="cc-ext-sync-head">
                <Badge tone={block.harness} dot>
                  <span translate="no">{harnessName}</span>
                </Badge>
                <span>{summaryCopy}</span>
              </div>
              {block.appendedEntries.length > 0 ? (
                <div className="cc-ext-sync-entries">
                  {block.appendedEntries.map((entry, idx) => (
                    <article
                      key={`${block.id}-entry-${idx}`}
                      className="cc-ext-sync-entry"
                      data-testid="stream-external-sync-entry"
                    >
                      <span className="cc-ext-sync-entry-role">
                        {entry.role === 'user'
                          ? '外部终端 · 用户'
                          : entry.role === 'assistant'
                            ? '外部终端 · 助手'
                            : '外部终端 · 工具'}
                      </span>
                      <p className="cc-ext-sync-entry-text">{entry.text}</p>
                    </article>
                  ))}
                </div>
              ) : null}
            </section>
          </div>
        );
      }

      if (block.kind === 'goal_iteration') {
        const isRatchetViolation = isRatchetViolationReason(block.statusReason);
        const showGoalErrorBanner = block.circuitBroken || isRatchetViolation;
        const cardMod = block.circuitBroken
          ? ' cc-goal-iter-card--broken'
          : block.rotated
            ? ' cc-goal-iter-card--rotated'
            : block.verifyExitCode === 0 && block.lockedAcCount >= block.totalAcCount && block.totalAcCount > 0
              ? ' cc-goal-iter-card--passed'
              : '';
        return (
          <div className="cc-stream-row-pad">
            <section
              className={`cc-goal-iter-card${cardMod}`}
              role="status"
              data-testid="stream-goal-iteration-row"
              data-iteration={block.iteration}
              data-rotated={block.rotated ? 'true' : 'false'}
              data-circuit-broken={block.circuitBroken ? 'true' : 'false'}
            >
              <div className="cc-goal-iter-head">
                <Badge tone={block.circuitBroken ? 'danger' : 'accent'} dot numeric>
                  {block.iteration === 0
                    ? 'Goal 2.0 契约更新'
                    : block.maxIterations
                      ? `Goal 2.0 · 第 ${block.iteration}/${block.maxIterations} 轮`
                      : `Goal 2.0 · 第 ${block.iteration} 轮`}
                </Badge>
                <Badge tone="success" numeric>
                  {`AC ${block.lockedAcCount}/${block.totalAcCount} 已锁定`}
                </Badge>
                {block.verifyExitCode !== null ? (
                  <Badge tone={block.verifyExitCode === 0 ? 'success' : 'danger'} numeric>
                    {block.verifyExitCode === 0
                      ? 'Verify 退出码 0'
                      : `Verify 退出码 ${block.verifyExitCode}`}
                  </Badge>
                ) : null}
                {block.rotated ? (
                  <Badge tone="accent" dot data-testid="stream-goal-rotated-badge">
                    {`${block.contextRotatePercent}% 安全点已自动 /handoff 轮转`}
                  </Badge>
                ) : null}
                {block.circuitBroken ? (
                  <Badge tone="danger" dot data-testid="stream-goal-circuit-broken-badge">
                    已触发空转 / 上限熔断
                  </Badge>
                ) : null}
              </div>
              {showGoalErrorBanner ? (
                <ErrorBanner
                  stacked
                  tone={block.circuitBroken ? 'danger' : 'warning'}
                  hostLabel={host.alias}
                  harness={task?.defaultTriple.harness ?? 'claude'}
                  extraTags={
                    block.verifyExitCode !== null ? (
                      <Badge tone={block.verifyExitCode === 0 ? 'success' : 'danger'} numeric>
                        {`退出码 ${block.verifyExitCode}`}
                      </Badge>
                    ) : undefined
                  }
                  summary={
                    block.statusReason ||
                    (block.circuitBroken
                      ? '连续 3 轮无有效进展，Goal 2.0 已自动熔断暂停以防空烧额度'
                      : '检测到已锁定验收项被尝试篡改，宿主机棘轮锁已拦截并自动恢复')
                  }
                  recoveryLabel={block.circuitBroken ? '调整契约并恢复' : '立即运行 Verify Gate'}
                  onRecover={
                    block.circuitBroken
                      ? onOpenGoalContract
                      : onControlGoal
                        ? () => {
                            void onControlGoal(
                              { action: 'verify_now' },
                              { preferOfflineMailbox: isOffline },
                            );
                          }
                        : onOpenGoalContract
                  }
                  data-testid={
                    block.circuitBroken
                      ? 'stream-goal-circuit-broken-banner'
                      : 'stream-goal-ratchet-violation-banner'
                  }
                  data-error-code={
                    block.circuitBroken ? 'GOAL_CIRCUIT_BROKEN' : 'GOAL_RATCHET_VIOLATION'
                  }
                />
              ) : block.statusReason ? (
                <p className="cc-goal-iter-reason">{block.statusReason}</p>
              ) : null}
              {block.verifyOutputExcerpt ? (
                <pre className="cc-goal-verify-log" translate="no">
                  {block.verifyOutputExcerpt}
                </pre>
              ) : null}
            </section>
          </div>
        );
      }

      if (block.kind === 'rolled_back_group') {
        const renderRolledBackGroup = (group: Extract<StreamBlock, { kind: 'rolled_back_group' }>): ReactNode => (
          <section
            key={group.id}
            className="cc-rolled-back-group"
            data-testid={`rolled-back-group-${group.targetTurnSeq}`}
          >
            <Button
              variant="ghost"
              size="sm"
              className="cc-rolled-back-toggle"
              aria-expanded={group.expanded}
              onClick={() => handleToggleRolledBackBlock(group.id)}
              data-testid={`rolled-back-attempt-toggle-${group.targetTurnSeq}`}
            >
              <span className="cc-rolled-back-toggle-main">
                <Badge tone="neutral">{`第 ${group.targetTurnSeq} 轮`}</Badge>
                <span>已回滚的尝试（点击展开原记录）</span>
              </span>
              <span className="cc-rolled-back-meta">
                {`还原 ${group.restoredFilesCount} 个文件${
                  group.keptExternalFilesCount > 0
                    ? ` · 保留 ${group.keptExternalFilesCount} 个手改`
                    : ''
                } ${group.expanded ? '▴' : '▾'}`}
              </span>
            </Button>
            {group.expanded ? (
              <div
                className="cc-rolled-back-body"
                data-testid={`rolled-back-attempt-body-${group.targetTurnSeq}`}
              >
                {group.originalBlocks.map((child): ReactNode => {
                  if (child.kind === 'user_prompt') {
                    return (
                      <article key={child.id} className="cc-user-anchor">
                        <div className="cc-user-anchor-head">
                          <span className="cc-user-anchor-role">原用户指令（已回滚）</span>
                          <span className="cc-user-anchor-meta" translate="no">
                            {formatClockTime(child.tsMs)}
                          </span>
                        </div>
                        <div className="cc-user-anchor-body">{child.prompt}</div>
                      </article>
                    );
                  }
                  if (child.kind === 'assistant_message') {
                    return <MarkdownMessage key={child.id} block={child} />;
                  }
                  if (child.kind === 'handoff_divider') {
                    return (
                      <HandoffDividerCard
                        key={`${host.hostId}:${taskId}:${child.id}`}
                        blockId={child.id}
                        from={child.from}
                        to={child.to}
                        channelId={child.channelId}
                        authoritativeVerbatim={child.authoritativeVerbatim}
                        artifactPath={child.artifactPath}
                        previewMarkdown={child.previewMarkdown}
                        lineageCount={child.lineageCount}
                        expanded={child.expanded}
                        onToggleExpand={() => handleToggleHandoffDivider(child.id)}
                        onReadFullArtifact={(relPath) =>
                          bridge.readTaskArtifact(host.hostId, taskId, relPath)
                        }
                      />
                    );
                  }
                  if (child.kind === 'readonly_tool_group') {
                    return (
                      <ReadOnlyToolGroupCapsule
                        key={child.id}
                        block={child}
                        onToggle={handleToggleToolBlock}
                      />
                    );
                  }
                  if (child.kind === 'file_edit_row') {
                    return (
                      <FileEditRow
                        key={child.id}
                        block={child}
                        onToggle={handleToggleToolBlock}
                        onOpenDiff={onOpenDiffFile}
                      />
                    );
                  }
                  if (child.kind === 'shell_exec_row') {
                    return (
                      <ShellExecRow
                        key={child.id}
                        block={child}
                        onToggle={handleToggleToolBlock}
                      />
                    );
                  }
                  if (child.kind === 'thinking') {
                    return (
                      <ThinkingBlock
                        key={child.id}
                        block={child}
                        onToggle={handleToggleThinking}
                      />
                    );
                  }
                  if (child.kind === 'approval_card') {
                    const decisionLabel =
                      child.decision === 'allow_once'
                        ? '曾允许本次'
                        : child.decision === 'allow_session'
                          ? '曾本会话信任'
                          : child.decision === 'reject'
                            ? '曾拒绝'
                            : '原待审批';
                    return (
                      <div
                        key={child.id}
                        className="cc-user-anchor-missing-note"
                        role="status"
                        data-testid={`rolled-back-approval-${child.approvalId}`}
                      >
                        <Badge tone={child.risk === 'high' ? 'danger' : 'warning'}>
                          {decisionLabel}
                        </Badge>
                        <span>{`原审批记录：${child.toolName}`}</span>
                      </div>
                    );
                  }
                  if (child.kind === 'plan_card') {
                    return (
                      <div
                        key={child.id}
                        className="cc-user-anchor-missing-note"
                        role="status"
                        data-testid={`rolled-back-plan-${child.planId}`}
                      >
                        <Badge tone="neutral" numeric>
                          {`原 DAG 计划 · ${child.plan.steps.length} 步`}
                        </Badge>
                        <span>{child.plan.summary ?? `计划 ${child.planId}`}</span>
                      </div>
                    );
                  }
                  if (child.kind === 'agents_md_sync') {
                    return (
                      <div
                        key={child.id}
                        className="cc-user-anchor-missing-note"
                        role="status"
                        data-testid={`rolled-back-agents-md-${child.proposalId}`}
                      >
                        <Badge tone="neutral">原 AGENTS.md 提案</Badge>
                        <span>{child.proposal.rationale}</span>
                      </div>
                    );
                  }
                  if (child.kind === 'supervisor_note') {
                    return (
                      <div
                        key={child.id}
                        className="cc-user-anchor-missing-note"
                        role="status"
                        data-testid={`rolled-back-supervisor-note-${child.eventSeq}`}
                      >
                        <Badge tone={child.escalated ? 'danger' : 'neutral'}>
                          {child.escalated ? '原监督升级告警' : '原监督巡检笔记'}
                        </Badge>
                        <span>{child.note}</span>
                      </div>
                    );
                  }
                  if (child.kind === 'design_asset') {
                    return (
                      <div
                        key={child.id}
                        className="cc-user-anchor-missing-note"
                        role="status"
                        data-testid={`rolled-back-design-asset-${child.blake3Hex.slice(0, 10)}`}
                      >
                        <Badge tone="neutral">原视觉设计稿</Badge>
                        {child.prompt ? (
                          <span>{child.prompt}</span>
                        ) : (
                          <span translate="no">
                            <MiddleTruncate text={child.relPath} />
                          </span>
                        )}
                      </div>
                    );
                  }
                  if (child.kind === 'steer') {
                    const prefix =
                      child.mode === 'soft_preempt'
                        ? '⚡ 已改向并续跑'
                        : child.mode === 'native_live'
                          ? '⚡ 已实时注入引导'
                          : '⏳ 已排队引导';
                    return (
                      <div key={child.id} className="cc-steer-row" role="status">
                        <span className="cc-steer-prefix">{prefix}</span>
                        <span className="cc-steer-text">{child.text}</span>
                      </div>
                    );
                  }
                  if (child.kind === 'turn_error') {
                    return (
                      <div key={child.id} className="cc-user-anchor-missing-note" role="status">
                        {`原轮次错误记录：${child.error.summary}`}
                      </div>
                    );
                  }
                  if (child.kind === 'rolled_back_group') {
                    return renderRolledBackGroup(child);
                  }
                  return null;
                })}
              </div>
            ) : null}
          </section>
        );
        return <div className="cc-stream-row-pad">{renderRolledBackGroup(block)}</div>;
      }

      // State 6: Error-Recoverable (never auto-collapses, Q3 / S-06, S-11, S-17, S-19 & S-20 §二 row 6)
      if (block.error.code === 'RATE_LIMIT_EXHAUSTED') {
        const errHarness: HarnessKind =
          block.error.harness ?? task?.defaultTriple.harness ?? 'claude';
        const errHostLabel = block.error.hostId ?? host.alias;
        const harnessTag = getHarnessShortTag(errHarness);

        if (block.resolvedBySwitch) {
          const switched = block.resolvedBySwitch;
          const switchedLabel = `${HARNESS_SWITCH_TARGET_LABEL[switched.to.harness]} · ${switched.to.modelId}${
            switched.channelId !== 'default' ? ` · ${switched.channelId}` : ''
          }`;
          return (
            <div className="cc-stream-row-pad">
              <div
                className="cc-auth-resumed-note"
                role="status"
                data-testid="stream-quota-switched-note"
              >
                <Badge tone="success" dot>
                  已切换执行器
                </Badge>
                <span>
                  已平滑切换至{' '}
                  <span className="cc-quota-switch-target-code" translate="no">
                    {switchedLabel}
                  </span>
                  ，原任务上下文与未发草稿均完整保留
                </span>
                {!stream.running && block.prompt.trim().length > 0 ? (
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      const restoredAssets =
                        block.assetHashes.length > 0
                          ? reconstructReadyAttachments(block.assetHashes, resolvedThumbUrls)
                          : undefined;
                      void dispatchTurnPrompt(
                        block.prompt,
                        false,
                        block.mentions.length > 0 ? block.mentions : undefined,
                        restoredAssets,
                      );
                    }}
                    data-testid="quota-switched-continue-btn"
                  >
                    在新执行器继续该轮
                  </Button>
                ) : null}
              </div>
            </div>
          );
        }

        const currentTriple = task?.defaultTriple ?? {
          harness: errHarness,
          modelId: errHarness === 'claude' ? 'claude-opus-5-5' : 'gpt-6.2-sol',
          effort: 'high' as const,
        };
        const recovery = resolveQuotaRecoveryTarget({
          currentTriple,
          currentChannelId: task?.channelId ?? 'default',
          trigger: 'rate_limit_exhausted',
          doctorReport,
          quotas,
          effectiveSettings,
          projectFallbackChain: project?.fallbackChain ?? [],
          nowMs: quotaCountdownNowMs,
        });
        const isSwitchingThis =
          quotaSwitchState.blockId === block.id && quotaSwitchState.phase !== 'idle';
        const showInlineSwitchHint =
          quotaSwitchState.blockId === block.id && quotaSwitchState.phase === 'inline';
        const isSwitchStalled =
          quotaSwitchState.blockId === block.id && quotaSwitchState.phase === 'stalled';
        const switchNotice = quotaSwitchNoticeByBlock[block.id];

        return (
          <div className="cc-stream-row-pad">
            <ErrorBanner
              stacked
              hostLabel={errHostLabel}
              harness={errHarness}
              extraTags={<Badge tone="warning">已安全挂起</Badge>}
              summary={`当前执行器订阅配额已耗尽，任务已安全挂起（${errHostLabel} · ${harnessTag}）`}
              details={
                <>
                  {recovery.kind === 'all_exhausted' ? (
                    <p
                      className="cc-quota-all-exhausted-countdown"
                      role="status"
                      data-testid="quota-all-exhausted-countdown"
                    >
                      {`同互通组与项目降级链配额均已耗尽，预计 ${formatResetCountdown(recovery.earliestResetAtMs, quotaCountdownNowMs)} 后重置`}
                    </p>
                  ) : (
                    <p
                      className="cc-quota-switch-target-hint"
                      data-testid="quota-switch-target-hint"
                      data-resolution-tier={recovery.tier.kind}
                    >
                      <span>推荐切换目标：</span>
                      <span className="cc-quota-switch-target-code" translate="no">
                        {`${HARNESS_SWITCH_TARGET_LABEL[recovery.target.harness]} · ${recovery.target.modelId} · ${recovery.channelId} (${Math.round(recovery.usagePct)}%)`}
                      </span>
                    </p>
                  )}
                  {showInlineSwitchHint ? (
                    <p
                      className="cc-auth-resume-phase"
                      role="status"
                      data-testid="quota-switch-phase-inline"
                    >
                      正在切换至推荐执行器…
                    </p>
                  ) : null}
                  {isSwitchStalled && recovery.kind === 'switch_target' ? (
                    <div
                      className="cc-auth-resume-stalled-bar"
                      role="alert"
                      data-testid="quota-switch-stalled-escape"
                    >
                      <span>切换执行器响应较慢（已等待 5s）</span>
                      <div className="cc-auth-resume-stalled-actions">
                        <Button
                          variant="primary"
                          size="sm"
                          onClick={() => {
                            void handleRecommendedQuotaSwitch(block, recovery, true);
                          }}
                          data-testid="quota-switch-stalled-queue-offline"
                        >
                          转入离线密文信箱排队
                        </Button>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => handleCancelStalledQuotaSwitch(block)}
                          data-testid="quota-switch-stalled-cancel-restore"
                        >
                          取消并恢复草稿
                        </Button>
                      </div>
                    </div>
                  ) : null}
                  {switchNotice ? (
                    <p
                      className="cc-auth-guard-notice"
                      role="status"
                      data-testid="quota-switch-notice"
                    >
                      {switchNotice}
                    </p>
                  ) : null}
                </>
              }
              actions={
                <>
                  {recovery.kind === 'switch_target' ? (
                    <Button
                      variant="primary"
                      size={isMobileViewport ? 'md' : 'sm'}
                      className={isMobileViewport ? 'cc-quota-mobile-switch-btn' : undefined}
                      loading={isSwitchingThis}
                      loadingDelayMs={150}
                      loadingLabel="正在切换至推荐执行器…"
                      disabled={isOffline || isSwitchingThis}
                      disabledReason={isOffline ? '宿主机离线，暂无法实时切换执行器' : undefined}
                      onClick={() => {
                        void handleRecommendedQuotaSwitch(block, recovery);
                      }}
                      data-testid="quota-switch-recommended-btn"
                      data-resolution-tier={recovery.tier.kind}
                    >
                      {renderQuotaSwitchCtaContent(recovery)}
                    </Button>
                  ) : null}
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => setQuotaDetailOpen(true)}
                    data-testid="banner-open-quota-detail-btn"
                  >
                    查看额度明细
                  </Button>
                  {onOpenQuotaSettings ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={onOpenQuotaSettings}
                      data-testid="quota-open-settings-btn"
                    >
                      调整等价组与降级链
                    </Button>
                  ) : null}
                </>
              }
              data-testid="stream-turn-error-banner"
              data-error-code="RATE_LIMIT_EXHAUSTED"
            />
          </div>
        );
      }

      if (block.error.code === 'HARNESS_AUTH_EXPIRED') {
        const errHarness: HarnessKind =
          block.error.harness ?? task?.defaultTriple.harness ?? 'claude';
        const errHostLabel = block.error.hostId ?? host.alias;
        const harnessTag = getHarnessShortTag(errHarness);
        const loginCommand = getHarnessLoginCommand(errHarness);
        const isResumingThis =
          authResumeState.blockId === block.id && authResumeState.phase !== 'idle';
        const showInlineResumeHint =
          authResumeState.blockId === block.id && authResumeState.phase === 'inline';
        const isResumeStalled =
          authResumeState.blockId === block.id && authResumeState.phase === 'stalled';
        const guardNotice = authGuardNoticeByBlock[block.id];
        const isSwitchingThis =
          quotaSwitchState.blockId === block.id && quotaSwitchState.phase !== 'idle';
        const showInlineSwitchHint =
          quotaSwitchState.blockId === block.id && quotaSwitchState.phase === 'inline';
        const isSwitchStalled =
          quotaSwitchState.blockId === block.id && quotaSwitchState.phase === 'stalled';
        const switchNotice = quotaSwitchNoticeByBlock[block.id];
        const authCurrentTriple = task?.defaultTriple ?? {
          harness: errHarness,
          modelId: errHarness === 'claude' ? 'claude-opus-5-5' : 'claude-opus-5-5-high',
          effort: 'high' as const,
        };
        const authRecovery = resolveQuotaRecoveryTarget({
          currentTriple: authCurrentTriple,
          currentChannelId: task?.channelId ?? 'default',
          trigger: 'auth_expired',
          doctorReport,
          quotas,
          effectiveSettings,
          projectFallbackChain: project?.fallbackChain ?? [],
          nowMs: quotaCountdownNowMs,
        });

        if (block.resolvedBySwitch) {
          const switched = block.resolvedBySwitch;
          const switchedLabel = `${HARNESS_SWITCH_TARGET_LABEL[switched.to.harness]} · ${switched.to.modelId}${
            switched.channelId !== 'default' ? ` · ${switched.channelId}` : ''
          }`;
          return (
            <div className="cc-stream-row-pad">
              <div
                className="cc-auth-resumed-note"
                role="status"
                data-testid="stream-quota-switched-note"
              >
                <Badge tone="success" dot>
                  已切换执行器
                </Badge>
                <span>
                  已平滑切换至{' '}
                  <span className="cc-quota-switch-target-code" translate="no">
                    {switchedLabel}
                  </span>
                  ，原任务上下文与未发草稿均完整保留
                </span>
              </div>
            </div>
          );
        }

        if (block.resolvedByResume) {
          return (
            <div className="cc-stream-row-pad">
              <div
                className="cc-auth-resumed-note"
                role="status"
                data-testid="stream-auth-resumed-note"
              >
                <Badge tone="success" dot>
                  已恢复登录态
                </Badge>
                <span>{`已通过官方 CLI 完成重新登录并原位恢复会话（${errHostLabel} · ${harnessTag}）`}</span>
              </div>
            </div>
          );
        }

        return (
          <div className="cc-stream-row-pad">
            <ErrorBanner
              stacked
              hostLabel={errHostLabel}
              harness={errHarness}
              extraTags={<Badge tone="warning">已安全挂起</Badge>}
              summary={`当前执行器订阅登录已过期，任务已安全挂起（${errHostLabel} · ${harnessTag}）`}
              details={
                <>
                  {isMobileViewport && !guardNotice ? (
                    <p className="cc-auth-mobile-hint" data-testid="auth-mobile-relogin-hint">
                      请在宿主机终端完成{' '}
                      <code className="cc-stream-inline-code" translate="no">
                        {loginCommand}
                      </code>{' '}
                      后点击下方恢复，所有任务上下文与附件均完整保留。
                    </p>
                  ) : null}
                  {showInlineResumeHint ? (
                    <p
                      className="cc-auth-resume-phase"
                      role="status"
                      data-testid="auth-resume-phase-inline"
                    >
                      正在验证登录态并恢复会话…
                    </p>
                  ) : null}
                  {isResumeStalled ? (
                    <div
                      className="cc-auth-resume-stalled-bar"
                      role="alert"
                      data-testid="auth-resume-stalled-escape"
                    >
                      <span>验证登录态并恢复会话响应较慢（已等待 5s）</span>
                      <div className="cc-auth-resume-stalled-actions">
                        <Button
                          variant="primary"
                          size="sm"
                          onClick={() => {
                            void handleVerifyAndResumeSuspendedTurn(block, true);
                          }}
                          data-testid="auth-resume-stalled-queue-offline"
                        >
                          转入离线密文信箱排队
                        </Button>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => handleCancelStalledResume(block)}
                          data-testid="auth-resume-stalled-cancel-restore"
                        >
                          取消并恢复草稿
                        </Button>
                      </div>
                    </div>
                  ) : null}
                  {guardNotice ? (
                    <p
                      className="cc-auth-guard-notice"
                      role="status"
                      data-testid="auth-resume-guard-notice"
                    >
                      {guardNotice}
                    </p>
                  ) : null}
                  {authRecovery.kind === 'all_exhausted' && authRecovery.earliestResetAtMs !== null ? (
                    <p
                      className="cc-quota-all-exhausted-countdown"
                      role="status"
                      data-testid="quota-all-exhausted-countdown"
                    >
                      {`同互通组与项目降级链配额均已耗尽，预计 ${formatResetCountdown(authRecovery.earliestResetAtMs, quotaCountdownNowMs)} 后重置`}
                    </p>
                  ) : null}
                  {showInlineSwitchHint ? (
                    <p
                      className="cc-auth-resume-phase"
                      role="status"
                      data-testid="quota-switch-phase-inline"
                    >
                      正在切换至推荐执行器…
                    </p>
                  ) : null}
                  {isSwitchStalled && authRecovery.kind === 'switch_target' ? (
                    <div
                      className="cc-auth-resume-stalled-bar"
                      role="alert"
                      data-testid="quota-switch-stalled-escape"
                    >
                      <span>切换执行器响应较慢（已等待 5s）</span>
                      <div className="cc-auth-resume-stalled-actions">
                        <Button
                          variant="primary"
                          size="sm"
                          onClick={() => {
                            void handleRecommendedQuotaSwitch(block, authRecovery, true);
                          }}
                          data-testid="quota-switch-stalled-queue-offline"
                        >
                          转入离线密文信箱排队
                        </Button>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => handleCancelStalledQuotaSwitch(block)}
                          data-testid="quota-switch-stalled-cancel-restore"
                        >
                          取消并恢复草稿
                        </Button>
                      </div>
                    </div>
                  ) : null}
                  {switchNotice ? (
                    <p
                      className="cc-auth-guard-notice"
                      role="status"
                      data-testid="quota-switch-notice"
                    >
                      {switchNotice}
                    </p>
                  ) : null}
                </>
              }
              actions={
                <>
                  {authRecovery.kind === 'switch_target' ? (
                    <Button
                      variant="secondary"
                      size={isMobileViewport ? 'md' : 'sm'}
                      className={isMobileViewport ? 'cc-quota-mobile-switch-btn' : undefined}
                      loading={isSwitchingThis}
                      loadingDelayMs={150}
                      loadingLabel="正在切换至推荐执行器…"
                      disabled={isOffline || isSwitchingThis}
                      disabledReason={isOffline ? '宿主机离线，暂无法实时切换执行器' : undefined}
                      onClick={() => {
                        void handleRecommendedQuotaSwitch(block, authRecovery);
                      }}
                      data-testid="auth-quota-switch-recommended-btn"
                      data-resolution-tier={authRecovery.tier.kind}
                    >
                      {renderQuotaSwitchCtaContent(authRecovery)}
                    </Button>
                  ) : null}
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => setQuotaDetailOpen(true)}
                    data-testid="banner-open-quota-detail-btn"
                  >
                    查看额度明细
                  </Button>
                  {!isMobileViewport && onOpenTerminalRelogin ? (
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={isOffline}
                      disabledReason={isOffline ? '宿主机离线，暂无法打开实时终端' : undefined}
                      onClick={() => onOpenTerminalRelogin(loginCommand)}
                      data-testid="auth-open-pty-relogin-btn"
                    >
                      打开内置终端重新登录
                    </Button>
                  ) : null}
                  <Button
                    variant={isMobileViewport ? 'primary' : 'secondary'}
                    size={isMobileViewport ? 'md' : 'sm'}
                    className={isMobileViewport ? 'cc-auth-mobile-resume-btn' : undefined}
                    loading={isResumingThis}
                    loadingDelayMs={150}
                    loadingLabel="正在验证登录态并恢复会话…"
                    disabled={isOffline || isResumingThis}
                    disabledReason={isOffline ? '宿主机离线，暂无法验证登录态' : undefined}
                    onClick={() => {
                      void handleVerifyAndResumeSuspendedTurn(block);
                    }}
                    data-testid="auth-verify-resume-btn"
                  >
                    {isMobileViewport ? '验证宿主机登录状态并恢复' : '已登录，验证并恢复本轮'}
                  </Button>
                  {isMobileViewport && onOpenMobileTerminalPane ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={isOffline}
                      disabledReason={isOffline ? '宿主机离线，暂无法切换至实时终端' : undefined}
                      onClick={onOpenMobileTerminalPane}
                      data-testid="auth-mobile-open-pty-btn"
                    >
                      切换至工作区终端
                    </Button>
                  ) : null}
                  {onOpenHostDoctor ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={onOpenHostDoctor}
                      data-testid="auth-open-doctor-btn"
                    >
                      打开环境体检
                    </Button>
                  ) : null}
                </>
              }
              data-testid="stream-turn-error-banner"
              data-error-code="HARNESS_AUTH_EXPIRED"
            />
          </div>
        );
      }

      if (block.error.code === 'HARNESS_BOOT_TIMEOUT') {
        const errHarness: HarnessKind =
          block.error.harness ?? task?.defaultTriple.harness ?? 'claude';
        const errHostLabel = block.error.hostId ?? host.alias;
        const isRetryingBoot =
          authResumeState.blockId === block.id && authResumeState.phase !== 'idle';
        const isBootRetryStalled =
          authResumeState.blockId === block.id && authResumeState.phase === 'stalled';
        const guardNotice = authGuardNoticeByBlock[block.id];
        const bootTimeoutSummary =
          errHarness === 'droid'
            ? block.error.summary || '执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响'
            : block.error.summary || '执行器启动超时，本地工作区未受影响';
        const bootLoadingLabel =
          errHarness === 'droid'
            ? '正在启动 Factory Droid ACP 会话（冷启动约 6–8s）…'
            : errHarness === 'agy'
              ? '正在启动 Antigravity ACP 会话…'
              : errHarness === 'codex'
                ? '正在启动 Codex 会话…'
                : '正在启动 Claude Code 会话…';

        if (block.resolvedByResume) {
          return (
            <div className="cc-stream-row-pad">
              <div className="cc-auth-resumed-note" role="status">
                <Badge tone="success" dot>
                  已重新启动
                </Badge>
                <span>{`执行器已重新启动并恢复会话（${errHostLabel}）`}</span>
              </div>
            </div>
          );
        }

        return (
          <div className="cc-stream-row-pad">
            <ErrorBanner
              stacked
              hostLabel={errHostLabel}
              harness={errHarness}
              summary={bootTimeoutSummary}
              details={
                isBootRetryStalled || guardNotice ? (
                  <>
                    {isBootRetryStalled ? (
                      <div
                        className="cc-auth-resume-stalled-bar"
                        role="alert"
                        data-testid="boot-retry-stalled-escape"
                      >
                        <span>重试启动响应较慢（已等待 5s）</span>
                        <div className="cc-auth-resume-stalled-actions">
                          <Button
                            variant="primary"
                            size="sm"
                            onClick={() => {
                              void handleVerifyAndResumeSuspendedTurn(block, true);
                            }}
                            data-testid="boot-retry-stalled-queue-offline"
                          >
                            转入离线密文信箱排队
                          </Button>
                          <Button
                            variant="secondary"
                            size="sm"
                            onClick={() => handleCancelStalledResume(block)}
                            data-testid="boot-retry-stalled-cancel-restore"
                          >
                            取消并恢复草稿
                          </Button>
                        </div>
                      </div>
                    ) : null}
                    {guardNotice ? (
                      <p
                        className="cc-auth-guard-notice"
                        role="status"
                        data-testid="boot-retry-guard-notice"
                      >
                        {guardNotice}
                      </p>
                    ) : null}
                  </>
                ) : undefined
              }
              actions={
                <Button
                  variant="secondary"
                  size="sm"
                  loading={isRetryingBoot}
                  loadingDelayMs={150}
                  loadingLabel={bootLoadingLabel}
                  disabled={isOffline || isRetryingBoot}
                  disabledReason={
                    isOffline
                      ? '宿主机离线，暂无法重试启动执行器'
                      : isRetryingBoot
                        ? '正在重试启动执行器…'
                        : undefined
                  }
                  onClick={() => {
                    void handleVerifyAndResumeSuspendedTurn(block);
                  }}
                  data-testid="boot-timeout-retry-btn"
                >
                  重试启动
                </Button>
              }
              data-testid="stream-turn-error-banner"
              data-error-code="HARNESS_BOOT_TIMEOUT"
            />
          </div>
        );
      }

      const isDoctorRecovery = block.error.recovery.kind === 'open_host_doctor';
      const canRetryPrompt =
        block.retryable &&
        (block.prompt.trim().length > 0 ||
          block.mentions.length > 0 ||
          block.assetHashes.length > 0);
      const restoreBlockContextToComposer = () => {
        setDraft(block.prompt);
        if (block.mentions.length > 0) {
          setMentions(block.mentions);
        }
        if (block.assetHashes.length > 0) {
          setAttachments(reconstructReadyAttachments(block.assetHashes, resolvedThumbUrls));
        }
      };
      const retryBlockTurn = () => {
        const restoredAssets =
          block.assetHashes.length > 0
            ? reconstructReadyAttachments(block.assetHashes, resolvedThumbUrls)
            : undefined;
        void dispatchTurnPrompt(
          block.prompt,
          false,
          block.mentions.length > 0 ? block.mentions : undefined,
          restoredAssets,
        );
      };
      const primaryLabel = isDoctorRecovery
        ? block.error.recovery.label || '打开环境体检'
        : canRetryPrompt
          ? '重试本轮'
          : '恢复草稿';
      const handlePrimaryRecover = () => {
        if (isDoctorRecovery) {
          onOpenHostDoctor?.();
          return;
        }
        if (canRetryPrompt) {
          retryBlockTurn();
          return;
        }
        restoreBlockContextToComposer();
      };
      const secondaryLabel = isDoctorRecovery
        ? canRetryPrompt
          ? '重试本轮'
          : '恢复草稿'
        : canRetryPrompt
          ? '恢复草稿'
          : undefined;
      const handleSecondaryRecover = () => {
        if (isDoctorRecovery && canRetryPrompt) {
          retryBlockTurn();
          return;
        }
        restoreBlockContextToComposer();
        if (!isCoarseOrMobile()) {
          window.requestAnimationFrame(() => {
            composerTextareaRef.current?.focus();
          });
        }
      };

      return (
        <div className="cc-stream-row-pad">
          <ErrorBanner
            summary={
              isDoctorRecovery ? block.error.summary : `本次执行中断：${block.error.summary}`
            }
            hostLabel={block.error.hostId ?? host.alias}
            harness={block.error.harness ?? task?.defaultTriple.harness ?? 'claude'}
            recoveryLabel={primaryLabel}
            onRecover={handlePrimaryRecover}
            secondaryLabel={secondaryLabel}
            onSecondary={secondaryLabel ? handleSecondaryRecover : undefined}
            data-testid="stream-turn-error-banner"
          />
        </div>
      );
    },
    [
      host.hostId,
      host.alias,
      taskId,
      isOffline,
      isTaskCancelled,
      isTaskTerminal,
      supportsTurnRollback,
      stream.running,
      rollbackWindowSet,
      highlightedApprovalId,
      highlightedPlanId,
      highlightedAgentsMdId,
      highlightedDesignHash,
      findOfflineDesignQueueItem,
      resolveStreamPreviewUrl,
      handleToggleDesignAssetCard,
      handleSubmitDesignAdopt,
      handleRevokeOfflineDesignAsset,
      task?.defaultTriple,
      task?.channelId,
      quotas,
      doctorReport,
      effectiveSettings,
      project?.fallbackChain,
      quotaCountdownNowMs,
      quotaSwitchState,
      quotaSwitchNoticeByBlock,
      handleRecommendedQuotaSwitch,
      handleCancelStalledQuotaSwitch,
      onOpenQuotaSettings,
      resolvedThumbUrls,
      turnAssistantMeta,
      handleRevokeInlineOffline,
      handleToggleThinking,
      handleToggleToolBlock,
      handleToggleRolledBackBlock,
      handleToggleHandoffDivider,
      handleTogglePlanCard,
      handleToggleAgentsMdCard,
      bridge,
      handleSubmitApprovalDecision,
      handleRevokeOfflineApproval,
      handleSubmitPlanDecision,
      handleSubmitAgentsMdDecision,
      handleRevokeOfflineAgentsMd,
      handleRevokeOfflinePlan,
      handleSyncLatestApprovalState,
      handleToggleSupervisorNote,
      onOpenHostDoctor,
      onOpenDiffFile,
      onOpenTerminalRelogin,
      onOpenMobileTerminalPane,
      onOpenGoalContract,
      onControlGoal,
      isMobileViewport,
      softPreemptNowMs,
      forcePreemptingSteerId,
      authResumeState,
      authGuardNoticeByBlock,
      handleForcePreemptSteer,
      handleVerifyAndResumeSuspendedTurn,
      handleCancelStalledResume,
      dispatchTurnPrompt,
      setDraft,
      setMentions,
      setAttachments,
    ],
  );

  const hasUploadingImages = attachments.some((a) => a.status === 'uploading');
  const hasFailedImages = attachments.some((a) => a.status === 'error');
  const readyImageCount = attachments.filter((a) => a.status === 'ready').length;
  const requiresProjectBeforeSend = !task && !project && requireProjectForSend;
  const canSubmitEmptyText =
    !stream.running && !requiresProjectBeforeSend && (mentions.length > 0 || readyImageCount > 0);
  const computedSubmitDisabledReason = isTaskCancelled
    ? '该任务已取消，请复制草稿新建任务'
    : requiresProjectBeforeSend
      ? '请先点击上方「+ 添加本地项目」接入代码仓库后再发送指令'
      : hasUploadingImages
        ? '有图片正在上传，完成后即可发送'
        : hasFailedImages
          ? '存在上传失败的图片，请重试上传或移除后再发送'
          : undefined;
  const composerPlaceholder = isTaskCancelled
    ? '该任务已取消，草稿仍安全保留在此处，可点击上方按钮复制草稿新建任务…'
    : requiresProjectBeforeSend
      ? '请先添加本地项目仓库或克隆远程仓库，再在此输入需求指令…'
      : stream.running
        ? '运行中：输入补充引导并按 Enter 实时注入（Esc 不会中断任务）…'
        : isOffline
          ? `宿主机 ${host.alias} 离线：输入指令或 @ 引用将加密暂存至离线信箱…`
          : `向 ${host.alias} 发送加密指令（输入 @ 引用文件，/ 唤起命令，Enter 发送）…`;

  const activeLineRangeLabel =
    activeTrigger?.kind === 'mention' && activeTrigger.startLine !== null
      ? activeTrigger.endLine !== null && activeTrigger.endLine !== activeTrigger.startLine
        ? `:L${activeTrigger.startLine}-${activeTrigger.endLine}`
        : `:L${activeTrigger.startLine}`
      : null;

  const composerOverlaySlot =
    activeTrigger?.kind === 'mention' ? (
      <ContextMentionPopover
        open
        loading={mentionLoading}
        isOffline={isOffline}
        items={mentionItems}
        activeIndex={menuActiveIndex}
        lineRangeSuffix={activeLineRangeLabel}
        onSelect={handleSelectMention}
        onClose={handleClosePopover}
      />
    ) : activeTrigger?.kind === 'slash' ? (
      <SlashCommandPopover
        open
        items={slashItems}
        activeIndex={menuActiveIndex}
        activeHarnessLabel={activeHarnessLabel}
        onSelect={handleSelectSlashCommand}
        onClose={handleClosePopover}
      />
    ) : null;

  const composerTopSlot =
    mentions.length > 0 || attachments.length > 0 ? (
      <ComposerAttachmentBar
        mentions={mentions}
        attachments={attachments}
        onRemoveMention={handleRemoveMention}
        onRemoveAttachment={handleRemoveAttachment}
        onRetryAttachment={handleRetryAttachment}
        onPreviewAttachment={(att) => {
          if (!att.blake3Hex) return;
          setPreviewTarget({
            blake3Hex: att.blake3Hex,
            label: att.name,
            initialUrl: att.previewUrl,
          });
        }}
      />
    ) : null;

  const offlineGoalQueueItems = useMemo(
    () =>
      offlineQueue.filter(
        (item) =>
          item.taskId === taskId && item.summaryLabel.includes('Goal 2.0'),
      ),
    [offlineQueue, taskId],
  );

  const activeSupervisorEscalation =
    task?.teamTopology?.supervisor?.activeEscalation &&
    !task.teamTopology.supervisor.activeEscalation.acknowledged
      ? task.teamTopology.supervisor.activeEscalation
      : null;

  const offlineEscalationQueueItem = useMemo(() => {
    if (!activeSupervisorEscalation) return null;
    return (
      offlineQueue.find(
        (item) =>
          item.taskId === taskId &&
          item.summaryLabel.includes(activeSupervisorEscalation.escalationId),
      ) ?? null
    );
  }, [activeSupervisorEscalation, offlineQueue, taskId]);

  // S-31 Cmd+K FTS5 event anchor scroll & highlight (`(hostId, taskId, eventSeq)`).
  useEffect(() => {
    if (!focusEventAnchor || focusEventAnchor.eventSeq <= 0) return;
    if (
      !hydratedColdScopesRef.current.has(scopeKey) &&
      !coldHydrationSettledScopeRef.current.has(scopeKey)
    ) {
      return;
    }

    const blockContainsEventSeq = (block: StreamBlock, seq: number): boolean => {
      if (block.eventSeq === seq) return true;
      if (block.kind === 'readonly_tool_group') {
        return block.items.some((item) => item.eventSeq === seq);
      }
      if (block.kind === 'rolled_back_group') {
        if (block.originalBlocks.some((child) => blockContainsEventSeq(child, seq))) {
          return true;
        }
        let minChildSeq: number | null = null;
        for (const child of block.originalBlocks) {
          if (child.eventSeq !== null) {
            minChildSeq = minChildSeq === null ? child.eventSeq : Math.min(minChildSeq, child.eventSeq);
          }
        }
        return minChildSeq !== null && seq >= minChildSeq && seq <= block.eventSeq;
      }
      return false;
    };

    const targetSeq = focusEventAnchor.eventSeq;
    const scrollAndHighlight = (idx: number, highlightSeq: number) => {
      scrollToIndexRef.current?.(idx);
      setAnchorUnavailableSeq(null);
      setHighlightedEventSeq(highlightSeq);
      if (eventAnchorHighlightTimerRef.current !== null) {
        window.clearTimeout(eventAnchorHighlightTimerRef.current);
      }
      eventAnchorHighlightTimerRef.current = window.setTimeout(() => {
        eventAnchorHighlightTimerRef.current = null;
        setHighlightedEventSeq(null);
      }, 2400);
      onConsumeFocusEventAnchor?.();
    };

    const exactIdx = stream.blocks.findIndex((b) => blockContainsEventSeq(b, targetSeq));
    if (exactIdx >= 0) {
      scrollAndHighlight(exactIdx, stream.blocks[exactIdx]?.eventSeq ?? targetSeq);
      return;
    }

    const isTargetSeen = stream.seenSeqs.includes(targetSeq);
    if (!isTargetSeen) {
      if (fetchingAnchorNonceRef.current === focusEventAnchor.nonce) {
        return;
      }
      if (lastFetchedAnchorNonceRef.current !== focusEventAnchor.nonce) {
        if (loadingOlder || loadingOlderRef.current) return;
        const nonce = focusEventAnchor.nonce;
        lastFetchedAnchorNonceRef.current = nonce;
        fetchingAnchorNonceRef.current = nonce;
        const gen = scopeGenRef.current;
        const targetScope = scopeKeyRef.current;
        void bridge
          .fetchEventsBefore(host.hostId, taskId, targetSeq + 25, 100)
          .then((older) => {
            if (fetchingAnchorNonceRef.current === nonce) {
              fetchingAnchorNonceRef.current = null;
            }
            if (scopeGenRef.current !== gen || activeAnchorNonceRef.current !== nonce) return;
            const liveSeen = new Set(streamCacheRef.current.get(targetScope)?.seenSeqs ?? []);
            const hasUnseen = older.some((ev) => !liveSeen.has(ev.eventSeq));
            if (!hasUnseen) {
              setAnchorUnavailableSeq(targetSeq);
              onConsumeFocusEventAnchor?.();
              return;
            }
            commitScopeStream(targetScope, (prev) =>
              prependBackfillEvents(prev, older, hostAliasRef.current),
            );
            setAnchorFetchSettledTick((t) => t + 1);
          })
          .catch(() => {
            if (fetchingAnchorNonceRef.current === nonce) {
              fetchingAnchorNonceRef.current = null;
            }
            if (scopeGenRef.current !== gen || activeAnchorNonceRef.current !== nonce) return;
            setAnchorUnavailableSeq(targetSeq);
            onConsumeFocusEventAnchor?.();
          });
        return;
      }
    }

    // Coalesced event already absorbed into an opening block (e.g., `message_completed`
    // coalesced into its `assistant_message` block whose `eventSeq <= targetSeq`).
    if (isTargetSeen) {
      let owningIdx = -1;
      for (let i = stream.blocks.length - 1; i >= 0; i -= 1) {
        const blk = stream.blocks[i];
        if (blk && blk.eventSeq !== null && blk.eventSeq <= targetSeq) {
          owningIdx = i;
          break;
        }
      }
      if (owningIdx < 0) {
        owningIdx = stream.blocks.findIndex(
          (b) => b.eventSeq !== null && b.eventSeq >= targetSeq,
        );
      }
      if (owningIdx >= 0) {
        scrollAndHighlight(owningIdx, stream.blocks[owningIdx]?.eventSeq ?? targetSeq);
        return;
      }
    }

    setAnchorUnavailableSeq(targetSeq);
    onConsumeFocusEventAnchor?.();
  }, [
    anchorFetchSettledTick,
    bridge,
    coldHydratedTick,
    commitScopeStream,
    focusEventAnchor,
    host.hostId,
    loadingOlder,
    onConsumeFocusEventAnchor,
    scopeKey,
    stream.blocks,
    stream.seenSeqs,
    taskId,
  ]);

  const renderAnchoredBlock = useCallback(
    (block: StreamBlock) => {
      const isEventHighlighted =
        highlightedEventSeq !== null &&
        block.eventSeq !== null &&
        block.eventSeq === highlightedEventSeq;
      return (
        <div
          className={
            isEventHighlighted
              ? 'cc-stream-event-anchor cc-stream-event-anchor--highlighted'
              : 'cc-stream-event-anchor'
          }
          data-event-seq={block.eventSeq ?? undefined}
          data-event-highlighted={isEventHighlighted ? 'true' : undefined}
        >
          {renderBlock(block)}
        </div>
      );
    },
    [highlightedEventSeq, renderBlock],
  );

  return (
    <section className="cc-stream-workspace" data-testid="engineering-stream-workspace">
      {task && activeSupervisorEscalation ? (
        <SupervisorEscalationBanner
          hostId={host.hostId}
          hostAlias={host.alias}
          taskId={task.taskId}
          harness={task.defaultTriple.harness}
          escalation={activeSupervisorEscalation}
          isTaskTerminal={isTaskTerminal}
          isOffline={isOffline}
          isMobile={isMobileViewport}
          offlineQueueItem={offlineEscalationQueueItem}
          onResolve={handleResolveSupervisorEscalation}
          onRevokeOfflineCmd={
            onRevokeOfflineCmd
              ? async (cmdId) => {
                  await onRevokeOfflineCmd(cmdId);
                }
              : undefined
          }
        />
      ) : null}
      {task && onOpenGoalContract && onControlGoal ? (
        <GoalRatchetHud
          task={task}
          hostAlias={host.alias}
          isOffline={isOffline}
          isMobile={isMobileViewport}
          isTurnRunning={stream.running}
          offlineGoalQueueItems={offlineGoalQueueItems}
          onControlGoal={onControlGoal}
          onOpenEditContract={onOpenGoalContract}
          onRevokeOfflineCmd={onRevokeOfflineCmd}
        />
      ) : null}
      <div
        className={`cc-stream-viewport-shell${
          firstOutOfViewPendingPlan !== null ||
          firstOutOfViewPendingAgentsMd !== null ||
          firstOutOfViewPendingDesign !== null
            ? ' cc-stream-viewport-shell--has-sticky-plan'
            : ''
        }`}
        data-highlighted-event-seq={highlightedEventSeq ?? undefined}
        ref={viewportHostRef}
      >
        {coldLoading && stream.blocks.length === 0 ? (
          <div className="cc-stream-empty-wrap">
            {task?.activePlan?.status === 'pending_approval' ||
            task?.status === 'awaiting_approval' ? (
              <div
                className="cc-plan-cold-loading"
                role="status"
                data-testid="plan-cold-loading-notice"
              >
                正在加载待确认执行计划…
              </div>
            ) : (
              <Skeleton
                rows={3}
                rowHeight={72}
                label="正在载入任务历史…"
                data-testid="stream-cold-skeleton"
              />
            )}
          </div>
        ) : stream.blocks.length === 0 && !loadingOlder ? (
          <div className="cc-stream-empty-wrap">
            {anchorUnavailableSeq !== null ? (
              <div
                className="cc-stream-anchor-unavailable-pill"
                role="status"
                data-testid="stream-anchor-unavailable-notice"
              >
                <span>
                  目标历史事件（#{anchorUnavailableSeq}）当前不可用或暂未同步至本机
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => setAnchorUnavailableSeq(null)}
                  data-testid="stream-anchor-unavailable-dismiss"
                >
                  知道了
                </Button>
              </div>
            ) : null}
            {!task && !project && onOpenAddProjectMode ? (
              <section
                className="cc-stream-onboarding-card"
                aria-label="项目接入引导"
                data-testid="stream-empty-state"
              >
                <h2 className="cc-stream-onboarding-title">{`已连接 ${host.alias}`}</h2>
                <p className="cc-stream-onboarding-desc">
                  {requiresProjectBeforeSend
                    ? '完成以下 3 步即可在隔离 Worktree 中并发驱动 AI 编码：'
                    : '接入代码仓库即可自动建立隔离 Worktree，或在下方输入指令即可验证端到端加密流式对话。'}
                </p>
                <ol className="cc-stream-onboarding-steps" aria-label="快速上手步骤">
                  <li className="cc-stream-onboarding-step cc-stream-onboarding-step--done">
                    <span className="cc-stream-onboarding-num" aria-hidden="true">
                      ✓
                    </span>
                    <span className="cc-stream-onboarding-step-text">① 宿主机已就绪</span>
                  </li>
                  <li className="cc-stream-onboarding-step cc-stream-onboarding-step--current">
                    <span className="cc-stream-onboarding-num" aria-hidden="true">
                      2
                    </span>
                    <span className="cc-stream-onboarding-step-text">② 添加项目仓库</span>
                  </li>
                  <li className="cc-stream-onboarding-step">
                    <span className="cc-stream-onboarding-num" aria-hidden="true">
                      3
                    </span>
                    <span className="cc-stream-onboarding-step-text">
                      ③ 输入需求自动建 Worktree
                    </span>
                  </li>
                </ol>
                <div className="cc-stream-onboarding-actions">
                  <Button
                    variant="primary"
                    size="md"
                    onClick={() => onOpenAddProjectMode('local')}
                    data-testid="stream-empty-add-project-btn"
                  >
                    + 添加本地项目
                  </Button>
                  <Button
                    variant="secondary"
                    size="md"
                    onClick={() => onOpenAddProjectMode('clone')}
                    data-testid="stream-empty-clone-project-btn"
                  >
                    克隆远程仓库
                  </Button>
                </div>
              </section>
            ) : (
              <EmptyState
                title={task ? `任务「${task.title}」已就绪` : `已连接 ${host.alias}`}
                description="在下方输入指令即可验证端到端加密流式对话。"
                data-testid="stream-empty-state"
              />
            )}
          </div>
        ) : (
          <VirtualList
            key={scopeKey}
            items={stream.blocks}
            estimateItemHeight={96}
            height={viewportHeight}
            followBottom
            stickyThresholdPx={32}
            dynamicRowHeight
            actionSeq={stream.actionSeq}
            onReachTop={handleLoadOlder}
            initialScrollTop={initialScrollTop}
            onScrollOffsetChange={handleSaveScrollOffset}
            onViewportRangeChange={setViewportRange}
            scrollToIndexRef={scrollToIndexRef}
            scrollToBottomRef={scrollToBottomRef}
            className="cc-stream-vlist"
            topSlot={
              loadingOlder ||
              anchorUnavailableSeq !== null ||
              firstOutOfViewPending !== null ? (
                <>
                  {loadingOlder ? (
                    <div
                      className="cc-stream-backfill-pill"
                      role="status"
                      data-testid="stream-backfill-loading"
                    >
                      正在加载更早记录…
                    </div>
                  ) : null}
                  {anchorUnavailableSeq !== null ? (
                    <div
                      className="cc-stream-anchor-unavailable-pill"
                      role="status"
                      data-testid="stream-anchor-unavailable-notice"
                    >
                      <span>
                        目标历史事件（#{anchorUnavailableSeq}）当前不可用或暂未同步至本机
                      </span>
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => setAnchorUnavailableSeq(null)}
                        data-testid="stream-anchor-unavailable-dismiss"
                      >
                        知道了
                      </Button>
                    </div>
                  ) : null}
                  {firstOutOfViewPending !== null ? (
                    <StickyApprovalBanner
                      pendingCount={pendingApprovalPositions.length}
                      onJumpToApproval={handleJumpToPendingApproval}
                    />
                  ) : null}
                </>
              ) : null
            }
            getItemKey={(item) => item.id}
            renderItem={renderAnchoredBlock}
            data-testid="stream-vlist"
          />
        )}
        {firstOutOfViewPendingPlan !== null ||
        firstOutOfViewPendingAgentsMd !== null ||
        firstOutOfViewPendingDesign !== null ? (
          <div className="cc-stream-bottom-hud-stack">
            {firstOutOfViewPendingDesign !== null ? (
              <StickyDesignBanner
                blake3Hex={firstOutOfViewPendingDesign.blake3Hex}
                pendingCount={pendingDesignPositions.length}
                isTaskTerminal={isTaskTerminal}
                isOfflineQueued={firstOutOfViewPendingDesign.offlineQueued}
                submitPhase={
                  stickyDesignSubmitState.blake3Hex === firstOutOfViewPendingDesign.blake3Hex
                    ? stickyDesignSubmitState.phase
                    : 'idle'
                }
                onJumpToDesign={handleJumpToPendingDesign}
                onAdoptDesign={() => {
                  void handleQuickAdoptStickyDesign(false);
                }}
                onQueueOffline={() => {
                  void handleQuickAdoptStickyDesign(true);
                }}
                onCancelSlow={handleCancelSlowStickyDesign}
              />
            ) : null}
            {firstOutOfViewPendingPlan !== null ? (
              <StickyPlanBanner
                planId={firstOutOfViewPendingPlan.planId}
                stepCount={firstOutOfViewPendingPlan.stepCount}
                pendingCount={pendingPlanPositions.length}
                isTaskTerminal={isTaskTerminal}
                isOfflineQueued={firstOutOfViewPendingPlan.offlineQueued}
                submitPhase={
                  stickyPlanSubmitState.planId === firstOutOfViewPendingPlan.planId
                    ? stickyPlanSubmitState.phase
                    : 'idle'
                }
                onJumpToPlan={handleJumpToPendingPlan}
                onApprovePlan={() => {
                  void handleQuickApproveStickyPlan(false);
                }}
                onQueueOffline={() => {
                  void handleQuickApproveStickyPlan(true);
                }}
                onCancelSlow={handleCancelSlowStickyPlan}
              />
            ) : null}
            {firstOutOfViewPendingAgentsMd !== null ? (
              <StickyAgentsMdBanner
                proposalId={firstOutOfViewPendingAgentsMd.proposalId}
                pendingCount={pendingAgentsMdPositions.length}
                isTaskTerminal={isTaskTerminal}
                isOfflineQueued={firstOutOfViewPendingAgentsMd.offlineQueued}
                submitPhase={
                  stickyAgentsMdSubmitState.proposalId === firstOutOfViewPendingAgentsMd.proposalId
                    ? stickyAgentsMdSubmitState.phase
                    : 'idle'
                }
                onJumpToProposal={handleJumpToPendingAgentsMd}
                onApproveProposal={() => {
                  void handleQuickApproveStickyAgentsMd(false);
                }}
                onQueueOffline={() => {
                  void handleQuickApproveStickyAgentsMd(true);
                }}
                onCancelSlow={handleCancelSlowStickyAgentsMd}
              />
            ) : null}
          </div>
        ) : null}
      </div>

      <div className="cc-stream-composer-dock">
        {isTaskCancelled ? (
          <div
            className="cc-task-cancelled-banner"
            role="status"
            data-testid="task-cancelled-draft-banner"
          >
            <div className="cc-task-cancelled-banner-copy">
              <Badge tone="neutral">已取消</Badge>
              <span>
                该任务已取消，无法继续发送指令
                {draft.trim().length > 0 ? '；未发草稿已完整保留在输入框中。' : '。'}
              </span>
            </div>
            {onCopyDraftToNewTask ? (
              <Button
                variant="secondary"
                size="sm"
                onClick={() => onCopyDraftToNewTask(draft)}
                data-testid="copy-draft-new-task-btn"
              >
                复制草稿新建任务
              </Button>
            ) : null}
          </div>
        ) : null}

        {sessionResetNotice ? (
          <div
            className="cc-task-cancelled-banner"
            role="status"
            data-testid="session-reset-banner"
          >
            <div className="cc-task-cancelled-banner-copy">
              <Badge tone="success">新会话就绪</Badge>
              <span>{sessionResetNotice}</span>
            </div>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setSessionResetNotice(null)}
              data-testid="session-reset-dismiss-btn"
            >
              知道了
            </Button>
          </div>
        ) : null}

        {pendingRollbackTurnSeq !== null ? (
          <RollbackConfirmCard
            targetTurnSeq={pendingRollbackTurnSeq}
            hostAlias={host.alias}
            rollingBack={rollingBack}
            driftError={rollbackDriftError}
            generalError={rollbackGeneralError}
            onConfirmStrategy={(strategy) => {
              void handleConfirmRollbackStrategy(strategy);
            }}
            onCancel={() => {
              rollbackAttemptRef.current += 1;
              setRollingBack(false);
              setPendingRollbackTurnSeq(null);
              setRollbackDriftError(null);
              setRollbackGeneralError(null);
            }}
          />
        ) : null}

        {rollbackRestoredBanner ? (
          <div
            className="cc-task-cancelled-banner"
            role="status"
            data-testid="rollback-restored-banner"
          >
            <div className="cc-task-cancelled-banner-copy">
              <Badge tone="success">已回滚</Badge>
              <span>{rollbackRestoredBanner}</span>
            </div>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setRollbackRestoredBanner(null)}
              data-testid="rollback-restored-dismiss-btn"
            >
              知道了
            </Button>
          </div>
        ) : null}

        {pendingRollbackDraftRestore ? (
          <div
            className="cc-rollback-dirty-draft-bar"
            role="status"
            data-testid="rollback-dirty-draft-guard"
          >
            <span>检测到输入框已有未发新草稿，如何处理已回滚轮次的原指令与附件？</span>
            <div className="cc-rollback-dirty-draft-actions">
              <Button
                variant="primary"
                size="sm"
                onClick={() => handleApplyRollbackDraftRestore('overwrite')}
                data-testid="rollback-draft-overwrite-btn"
              >
                覆盖输入框
              </Button>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => handleApplyRollbackDraftRestore('append')}
                data-testid="rollback-draft-append-btn"
              >
                追加到当前草稿后
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setPendingRollbackDraftRestore(null)}
                data-testid="rollback-draft-ignore-btn"
              >
                保留当前草稿
              </Button>
            </div>
          </div>
        ) : null}

        {stream.running && stream.transientRetryNotice ? (
          <div
            className="cc-transient-retry-stage"
            role="status"
            aria-live="polite"
            data-testid="stream-transient-retry-notice"
          >
            <span className="cc-transient-retry-dot" aria-hidden="true" />
            <span>{stream.transientRetryNotice}</span>
          </div>
        ) : null}

        {showDroidColdBootStage ? (
          <div
            className="cc-droid-cold-boot-stage"
            role="status"
            aria-live="polite"
            data-testid="stream-droid-cold-boot-stage"
          >
            <div className="cc-droid-cold-boot-copy">
              <span className="cc-droid-cold-boot-dot" aria-hidden="true" />
              <span>
                正在启动 <span translate="no">Factory Droid ACP</span> 会话（冷启动约 6–8s）…
              </span>
            </div>
            <Button
              variant="secondary"
              size="sm"
              className="cc-droid-cold-boot-interrupt-btn"
              loading={interrupting}
              loadingDelayMs={150}
              loadingLabel="正在中断…"
              disabled={interrupting}
              onClick={() => {
                void handleInterrupt();
              }}
              data-testid="stream-droid-cold-boot-interrupt-btn"
            >
              中断
            </Button>
          </div>
        ) : null}

        {streamActionError ? (
          <ErrorBanner
            summary={streamActionError.summary}
            hostLabel={streamActionError.hostId ?? host.alias}
            harness={streamActionError.harness ?? undefined}
            recoveryLabel={streamActionError.recovery.label}
            onRecover={handleRecoverStreamActionError}
            data-testid="stream-action-error-banner"
          />
        ) : null}

        {composerHeaderSlot}

        <ComposerInput
          value={draft}
          onChange={setDraft}
          onSubmit={handleComposerSubmit}
          mode={stream.running && !isTaskCancelled ? 'running' : 'idle'}
          submissionPhase={submissionPhase}
          phaseText={hasUploadingImages ? '正在等待图片上传完成…' : phaseText}
          onQueueOffline={() => {
            void handleQueueStalledOffline();
          }}
          onCancelRestore={handleCancelRestoreEscape}
          onInterrupt={() => {
            void handleInterrupt();
          }}
          interrupting={interrupting}
          emptyDisabledReason="请输入指令内容"
          submitDisabledReason={computedSubmitDisabledReason}
          canSubmitEmptyText={canSubmitEmptyText}
          onPickImages={isTaskCancelled ? undefined : handlePickImages}
          onPasteFiles={isTaskCancelled ? undefined : handlePickImages}
          attachDisabledReason={
            isOffline ? '宿主机离线时暂不支持上传图片附件' : undefined
          }
          overlaySlot={composerOverlaySlot}
          topSlot={composerTopSlot}
          onMenuKeyDown={handleMenuKeyDown}
          onCaretOrTextChange={handleCaretOrTextChange}
          onCompositionChange={handleCompositionChange}
          draftScopeKey={scopeKey}
          metaSlot={
            task ? (
              <span className="cc-stream-composer-ctx">
                {onOpenHandoffSwitcher &&
                !isTaskTerminal &&
                !(LAB_MOCK_ENABLED && task.defaultTriple.modelId === MOCK_DEV_MODEL_ID) ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="cc-stream-composer-switch-btn"
                    title="点击无损切换当前任务执行器、模型或思考深度（/handoff）"
                    aria-label="切换当前任务执行器与模型"
                    onClick={onOpenHandoffSwitcher}
                    data-testid="composer-executor-switch-btn"
                  >
                    <Badge tone={task.defaultTriple.harness} dot>
                      <span translate="no">
                        {`${HARNESS_LABEL[task.defaultTriple.harness]} · ${task.defaultTriple.modelId} · ${task.defaultTriple.effort}`}
                      </span>
                    </Badge>
                    <span className="cc-stream-composer-switch-chevron" aria-hidden="true">
                      ▾
                    </span>
                  </Button>
                ) : (
                  <Badge tone={task.defaultTriple.harness} dot>
                    <span translate="no">
                      {`${HARNESS_LABEL[task.defaultTriple.harness]} · ${task.defaultTriple.modelId}`}
                    </span>
                  </Badge>
                )}
                <Badge
                  tone={task.workMode === 'worktree' ? 'success' : 'neutral'}
                  data-testid="composer-workmode-badge"
                >
                  {getWorkModeLabel(task.workMode)}
                </Badge>
                <Badge tone="neutral" data-testid="composer-permission-badge">
                  {getPermissionLevelLabel(task.permissionLevel)}
                </Badge>
                {!isMobileViewport ? (
                  <span className="cc-stream-composer-ime-hint">
                    {stream.running
                      ? '运行中 · Enter 插入引导'
                      : 'Enter 发送 · Shift+Enter 换行 · @ 文件 · / 命令'}
                  </span>
                ) : null}
              </span>
            ) : null
          }
          placeholder={composerPlaceholder}
          textareaRef={composerTextareaRef}
          fileInputRef={composerFileInputRef}
          data-testid="stream-composer"
        />
      </div>

      <AssetPreviewLightbox
        open={previewTarget !== null}
        hostId={host.hostId}
        hostAlias={host.alias}
        bridge={bridge}
        target={previewTarget}
        onClose={() => setPreviewTarget(null)}
      />

      {(() => {
        const previewBlock = streamPreviewDesignHash
          ? stream.blocks.find(
              (b): b is Extract<StreamBlock, { kind: 'design_asset' }> =>
                b.kind === 'design_asset' && b.blake3Hex === streamPreviewDesignHash,
            ) ?? null
          : null;
        const previewAssetDto: TaskAssetSummary | null = previewBlock
          ? {
              taskId,
              blake3Hex: previewBlock.blake3Hex,
              kind: 'design_mockup',
              mime: previewBlock.mime,
              relPath: previewBlock.relPath,
              byteLen: previewBlock.byteLen,
              width: previewBlock.width,
              height: previewBlock.height,
              role: previewBlock.role,
              state: previewBlock.state,
              prompt: previewBlock.prompt,
              createdAtMs: previewBlock.tsMs,
            }
          : null;
        const previewOfflineItem = previewBlock
          ? findOfflineDesignQueueItem(
              previewBlock.blake3Hex,
              previewBlock.offlineQueuedCmdId,
            )
          : null;
        const previewResolvedUrl = previewAssetDto
          ? resolvedThumbUrls[previewAssetDto.blake3Hex] ?? null
          : null;
        const isCurrentPreview =
          previewAssetDto !== null &&
          streamPreviewUrlState.blake3Hex === previewAssetDto.blake3Hex;
        return (
          <ClosedMemoDesignPreviewOverlay
            open={Boolean(previewAssetDto)}
            onClose={() => setStreamPreviewDesignHash(null)}
            hostAlias={host.alias}
            asset={previewAssetDto}
            resolvedUrl={previewResolvedUrl}
            urlLoading={
              previewAssetDto === null
                ? false
                : isCurrentPreview
                  ? streamPreviewUrlState.loading
                  : !previewResolvedUrl
            }
            urlError={isCurrentPreview ? streamPreviewUrlState.error : null}
            onRetryResolveUrl={() => {
              if (previewAssetDto) {
                resolveStreamPreviewUrl(previewAssetDto.blake3Hex, true);
              }
            }}
            isTaskTerminal={isTaskTerminal}
            isOffline={isOffline}
            offlineQueueItem={previewOfflineItem}
            onAdoptDecision={(hash, adopt, opts) => handleSubmitDesignAdopt(hash, adopt, opts)}
            onRevokeOfflineCmd={(cmdId) => {
              if (previewAssetDto) {
                return handleRevokeOfflineDesignAsset(previewAssetDto.blake3Hex, cmdId);
              }
              return undefined;
            }}
          />
        );
      })()}

      <ClosedMemoQuotaDetailOverlay
        open={quotaDetailOpen}
        onClose={() => setQuotaDetailOpen(false)}
        quotas={quotas}
        effectiveSettings={effectiveSettings}
        isOffline={isOffline}
        onOpenQuotaSettings={onOpenQuotaSettings}
      />
    </section>
  );
}, areEngineeringStreamPropsEqual);
