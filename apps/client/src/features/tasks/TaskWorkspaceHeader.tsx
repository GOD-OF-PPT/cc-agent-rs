import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type MemoExoticComponent,
} from 'react';
import type {
  AppError,
  EffectiveSettings,
  ExecutorTriple,
  HarnessKind,
  HostDoctorReport,
  OfflineQueueItem,
  ProjectSummary,
  QuotaSnapshotDto,
  TaskDetail,
} from '../../bridge/generated';
import { Badge, Button, ErrorBanner, Kbd, MiddleTruncate, ResponsiveOverlay } from '../../design-system';
import { SessionTrustOverlay } from '../approvals';
import { ExecutorHandoffOverlay } from '../handoff';
import { TaskMuteControl } from '../inbox';
import '../external-sessions/ExternalSessions.css';
import {
  LAB_MOCK_ENABLED,
  MOCK_DEV_MODEL_ID,
  getHarnessBadgeTone,
  getHarnessDisplayName,
  getPermissionLevelLabel,
  getTaskStatusMeta,
  getWorkModeLabel,
  isCancellableTaskStatus,
  parseHarnessDoctorReadiness,
  resolveHarnessChannels,
} from './taskValidation';
import './Tasks.css';

const CHANNEL_INLINE_DELAY_MS = 150;
const CHANNEL_STALLED_DELAY_MS = 5_000;

function memoWhenClosed<P extends { open: boolean }>(
  Component: ComponentType<P>,
): MemoExoticComponent<ComponentType<P>> {
  return memo(Component, (prev, next) => !prev.open && !next.open);
}

const ClosedMemoExecutorHandoffOverlay = memoWhenClosed(ExecutorHandoffOverlay);
const ClosedMemoSessionTrustOverlay = memoWhenClosed(SessionTrustOverlay);

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export interface TaskWorkspaceHeaderProps {
  task: TaskDetail;
  hostAlias: string;
  doctorReport?: HostDoctorReport | null;
  quotas?: readonly QuotaSnapshotDto[];
  effectiveSettings?: EffectiveSettings | null;
  project?: ProjectSummary | null;
  cancelling: boolean;
  cancelError: AppError | null;
  onCancelTask: () => void;
  onRetryCancelTask: () => void;
  onOpenHostDoctor?: () => void;
  onRevokeSessionTrust?: (ruleId: string | null) => Promise<void>;
  isTurnRunning?: boolean;
  isOffline?: boolean;
  onSwitchChannel?: (
    nextChannelId: string,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
  onSwitchExecutor?: (
    target: ExecutorTriple,
    channelId: string,
    enableSafeSwitchback: boolean,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
  onCancelSafeSwitchback?: (options?: {
    preferOfflineMailbox?: boolean;
  }) => Promise<{ queuedOffline: boolean }>;
  handoffOpen?: boolean;
  onHandoffOpenChange?: (open: boolean) => void;
  onOpenOfflineQueue?: () => void;
  isMobile?: boolean;
  mobileActivePane?: 'stream' | 'diff' | 'pty' | 'team' | 'design';
  onSelectMobilePane?: (pane: 'stream' | 'diff' | 'pty' | 'team' | 'design') => void;
  teamSubtaskCount?: number;
  designPendingCount?: number;
  designAssetCount?: number;
  diffInspectorOpen?: boolean;
  onToggleDiffInspector?: () => void;
  diffChangedFileCount?: number;
  diffDraftCommentCount?: number;
  ptyActive?: boolean;
  onOpenDisposeTask?: () => void;
  disposeDisabledReason?: string;
  onReleaseExternalSession?: (options?: {
    preferOfflineMailbox?: boolean;
  }) => Promise<{ queuedOffline: boolean }>;
  onSyncExternalSessionDelta?: (options?: {
    preferOfflineMailbox?: boolean;
  }) => Promise<{ queuedOffline: boolean }>;
  onOpenTerminalRelogin?: (commandText: string) => void;
  onOpenGoalContract?: () => void;
  isIncompatibleMajor?: boolean;
  offlineQueueItems?: readonly OfflineQueueItem[];
  onSetTaskMute?: (
    hostId: string,
    taskId: string,
    mutedUntilMs: number | null,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCommand?: (hostId: string, cmdId: string) => Promise<void>;
  onBackToMobileRoot?: () => void;
  onOpenQuickStart?: () => void;
}

export const TaskWorkspaceHeader = memo(function TaskWorkspaceHeader({
  task,
  hostAlias,
  doctorReport = null,
  quotas = [],
  effectiveSettings = null,
  project = null,
  cancelling,
  cancelError,
  onCancelTask,
  onRetryCancelTask,
  onOpenHostDoctor,
  onRevokeSessionTrust,
  isTurnRunning = false,
  isOffline = false,
  onSwitchChannel,
  onSwitchExecutor,
  onCancelSafeSwitchback,
  handoffOpen: controlledHandoffOpen,
  onHandoffOpenChange,
  onOpenOfflineQueue,
  isMobile = false,
  mobileActivePane = 'stream',
  onSelectMobilePane,
  teamSubtaskCount = 0,
  designPendingCount = 0,
  designAssetCount = 0,
  diffInspectorOpen = false,
  onToggleDiffInspector,
  diffChangedFileCount = 0,
  diffDraftCommentCount = 0,
  ptyActive = false,
  onOpenDisposeTask,
  disposeDisabledReason,
  onReleaseExternalSession,
  onSyncExternalSessionDelta,
  onOpenTerminalRelogin,
  onOpenGoalContract,
  isIncompatibleMajor = false,
  offlineQueueItems = [],
  onSetTaskMute,
  onRevokeOfflineCommand,
  onBackToMobileRoot,
  onOpenQuickStart,
}: TaskWorkspaceHeaderProps) {
  const [trustOpen, setTrustOpen] = useState(false);
  const [uncontrolledHandoffOpen, setUncontrolledHandoffOpen] = useState(false);
  const handoffOpen = controlledHandoffOpen ?? uncontrolledHandoffOpen;
  const setHandoffOpen = useCallback(
    (next: boolean | ((prev: boolean) => boolean)) => {
      const resolved = typeof next === 'function' ? next(handoffOpen) : next;
      if (onHandoffOpenChange) {
        onHandoffOpenChange(resolved);
      } else {
        setUncontrolledHandoffOpen(resolved);
      }
    },
    [handoffOpen, onHandoffOpenChange],
  );
  const [channelPickerOpen, setChannelPickerOpen] = useState(false);
  const [channelSwitchPhase, setChannelSwitchPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [pendingTargetChannel, setPendingTargetChannel] = useState<string | null>(null);
  const [channelSwitchError, setChannelSwitchError] = useState<AppError | null>(null);
  const [cancelSwitchbackPhase, setCancelSwitchbackPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [cancelSwitchbackError, setCancelSwitchbackError] = useState<AppError | null>(null);
  const [extReleasePhase, setExtReleasePhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [extReleaseError, setExtReleaseError] = useState<AppError | null>(null);
  const [extSyncPhase, setExtSyncPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [extSyncError, setExtSyncError] = useState<AppError | null>(null);
  const [resumeCopied, setResumeCopied] = useState(false);
  const [resumeCopyFallback, setResumeCopyFallback] = useState(false);
  const trustAnchorRef = useRef<HTMLDivElement | null>(null);
  const handoffAnchorRef = useRef<HTMLDivElement | null>(null);
  const channelAnchorRef = useRef<HTMLDivElement | null>(null);
  const resumeCmdCodeRef = useRef<HTMLElement | null>(null);
  const channelSwitchSeqRef = useRef(0);
  const channelInlineTimerRef = useRef<number | null>(null);
  const channelStalledTimerRef = useRef<number | null>(null);
  const cancelSbSeqRef = useRef(0);
  const cancelSbInlineTimerRef = useRef<number | null>(null);
  const cancelSbStalledTimerRef = useRef<number | null>(null);
  const extReleaseSeqRef = useRef(0);
  const extReleaseInlineTimerRef = useRef<number | null>(null);
  const extReleaseStalledTimerRef = useRef<number | null>(null);
  const extSyncSeqRef = useRef(0);
  const extSyncInlineTimerRef = useRef<number | null>(null);
  const extSyncStalledTimerRef = useRef<number | null>(null);
  const resumeCopyTimerRef = useRef<number | null>(null);

  const clearExtReleaseTimers = useCallback(() => {
    if (extReleaseInlineTimerRef.current !== null) {
      window.clearTimeout(extReleaseInlineTimerRef.current);
      extReleaseInlineTimerRef.current = null;
    }
    if (extReleaseStalledTimerRef.current !== null) {
      window.clearTimeout(extReleaseStalledTimerRef.current);
      extReleaseStalledTimerRef.current = null;
    }
  }, []);

  const clearExtSyncTimers = useCallback(() => {
    if (extSyncInlineTimerRef.current !== null) {
      window.clearTimeout(extSyncInlineTimerRef.current);
      extSyncInlineTimerRef.current = null;
    }
    if (extSyncStalledTimerRef.current !== null) {
      window.clearTimeout(extSyncStalledTimerRef.current);
      extSyncStalledTimerRef.current = null;
    }
  }, []);

  const clearResumeCopyTimer = useCallback(() => {
    if (resumeCopyTimerRef.current !== null) {
      window.clearTimeout(resumeCopyTimerRef.current);
      resumeCopyTimerRef.current = null;
    }
  }, []);

  const clearCancelSbTimers = useCallback(() => {
    if (cancelSbInlineTimerRef.current !== null) {
      window.clearTimeout(cancelSbInlineTimerRef.current);
      cancelSbInlineTimerRef.current = null;
    }
    if (cancelSbStalledTimerRef.current !== null) {
      window.clearTimeout(cancelSbStalledTimerRef.current);
      cancelSbStalledTimerRef.current = null;
    }
  }, []);

  const clearChannelTimers = useCallback(() => {
    if (channelInlineTimerRef.current !== null) {
      window.clearTimeout(channelInlineTimerRef.current);
      channelInlineTimerRef.current = null;
    }
    if (channelStalledTimerRef.current !== null) {
      window.clearTimeout(channelStalledTimerRef.current);
      channelStalledTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    channelSwitchSeqRef.current += 1;
    cancelSbSeqRef.current += 1;
    extReleaseSeqRef.current += 1;
    extSyncSeqRef.current += 1;
    clearChannelTimers();
    clearCancelSbTimers();
    clearExtReleaseTimers();
    clearExtSyncTimers();
    clearResumeCopyTimer();
    setChannelPickerOpen(false);
    setUncontrolledHandoffOpen(false);
    setChannelSwitchPhase('idle');
    setPendingTargetChannel(null);
    setChannelSwitchError(null);
    setCancelSwitchbackPhase('idle');
    setCancelSwitchbackError(null);
    setExtReleasePhase('idle');
    setExtReleaseError(null);
    setExtSyncPhase('idle');
    setExtSyncError(null);
    setResumeCopied(false);
    setResumeCopyFallback(false);
  }, [
    task.hostId,
    task.taskId,
    clearChannelTimers,
    clearCancelSbTimers,
    clearExtReleaseTimers,
    clearExtSyncTimers,
    clearResumeCopyTimer,
  ]);

  useEffect(
    () => () => {
      channelSwitchSeqRef.current += 1;
      cancelSbSeqRef.current += 1;
      extReleaseSeqRef.current += 1;
      extSyncSeqRef.current += 1;
      clearChannelTimers();
      clearCancelSbTimers();
      clearExtReleaseTimers();
      clearExtSyncTimers();
      clearResumeCopyTimer();
    },
    [
      clearChannelTimers,
      clearCancelSbTimers,
      clearExtReleaseTimers,
      clearExtSyncTimers,
      clearResumeCopyTimer,
    ],
  );

  const statusMeta = getTaskStatusMeta(task.status);
  const canCancel = isCancellableTaskStatus(task.status);
  const branchText = task.branchName ?? task.baseBranch ?? 'main';
  const activeHarness: HarnessKind = task.defaultTriple.harness;
  const harnessReadiness = parseHarnessDoctorReadiness(doctorReport, activeHarness);
  const isMockTask = LAB_MOCK_ENABLED && task.defaultTriple.modelId === MOCK_DEV_MODEL_ID;
  const showHarnessGuard = !isMockTask && !harnessReadiness.ready;
  const executorBadgeTone = isMockTask
    ? 'neutral'
    : showHarnessGuard
      ? 'warning'
      : getHarnessBadgeTone(activeHarness);
  const trustRules = task.sessionTrustRules ?? [];

  const channelsForHarness = useMemo(
    () => resolveHarnessChannels(doctorReport, activeHarness),
    [doctorReport, activeHarness],
  );
  const committedChannelId = task.channelId?.trim() || 'default';
  const displayedChannelId = pendingTargetChannel ?? committedChannelId;
  const showChannelSwitcher = !isMockTask && Boolean(onSwitchChannel) && channelsForHarness.length >= 2;
  const showHandoffSwitcher = !isMockTask && Boolean(onSwitchExecutor);
  const isTerminalTask = task.status === 'completed' || task.status === 'cancelled';
  const isReadyForDelivery =
    !isTerminalTask && !isTurnRunning && (diffChangedFileCount > 0 || task.lastTurnSeq > 0);
  const safeSwitchback = task.safeSwitchback ?? null;
  const externalTakeover = task.externalTakeover ?? null;
  const releaseExternalDisabledReason = isTerminalTask
    ? '当前任务已结束，无法释放回本地终端'
    : isTurnRunning
      ? '当前轮次正在执行中，请先等待完成或中断后再释放回本地终端'
      : undefined;

  const dispatchReleaseExternalSession = useCallback(
    async (preferOfflineMailbox = false) => {
      if (!onReleaseExternalSession) return;
      const seq = ++extReleaseSeqRef.current;
      clearExtReleaseTimers();
      setExtReleaseError(null);
      setExtReleasePhase('silent');

      extReleaseInlineTimerRef.current = window.setTimeout(() => {
        extReleaseInlineTimerRef.current = null;
        if (extReleaseSeqRef.current === seq) setExtReleasePhase('inline');
      }, CHANNEL_INLINE_DELAY_MS);
      extReleaseStalledTimerRef.current = window.setTimeout(() => {
        extReleaseStalledTimerRef.current = null;
        if (extReleaseSeqRef.current === seq) setExtReleasePhase('stalled');
      }, CHANNEL_STALLED_DELAY_MS);

      try {
        await onReleaseExternalSession({ preferOfflineMailbox });
        if (extReleaseSeqRef.current !== seq) return;
        clearExtReleaseTimers();
        setExtReleasePhase('idle');
      } catch (err) {
        if (extReleaseSeqRef.current !== seq) return;
        clearExtReleaseTimers();
        setExtReleasePhase('idle');
        setExtReleaseError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: activeHarness,
                summary: '释放外部会话回本地终端失败，已保持受管状态不丢数据，请重试',
                recovery: { kind: 'retry_operation', label: '重试释放' },
              },
        );
      }
    },
    [onReleaseExternalSession, clearExtReleaseTimers, hostAlias, activeHarness],
  );

  const dispatchSyncExternalDelta = useCallback(
    async (preferOfflineMailbox = false) => {
      if (!onSyncExternalSessionDelta) return;
      const seq = ++extSyncSeqRef.current;
      clearExtSyncTimers();
      setExtSyncError(null);
      setExtSyncPhase('silent');

      extSyncInlineTimerRef.current = window.setTimeout(() => {
        extSyncInlineTimerRef.current = null;
        if (extSyncSeqRef.current === seq) setExtSyncPhase('inline');
      }, CHANNEL_INLINE_DELAY_MS);
      extSyncStalledTimerRef.current = window.setTimeout(() => {
        extSyncStalledTimerRef.current = null;
        if (extSyncSeqRef.current === seq) setExtSyncPhase('stalled');
      }, CHANNEL_STALLED_DELAY_MS);

      try {
        await onSyncExternalSessionDelta({ preferOfflineMailbox });
        if (extSyncSeqRef.current !== seq) return;
        clearExtSyncTimers();
        setExtSyncPhase('idle');
      } catch (err) {
        if (extSyncSeqRef.current !== seq) return;
        clearExtSyncTimers();
        setExtSyncPhase('idle');
        setExtSyncError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: activeHarness,
                summary: '按游标追平外部新增对话失败，原字节游标已安全保留，请重试',
                recovery: { kind: 'retry_operation', label: '重试同步' },
              },
        );
      }
    },
    [onSyncExternalSessionDelta, clearExtSyncTimers, hostAlias, activeHarness],
  );

  const handleCopyResumeCommand = useCallback(async (resumeCmd: string) => {
    clearResumeCopyTimer();
    setResumeCopyFallback(false);
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(resumeCmd);
        setResumeCopied(true);
        resumeCopyTimerRef.current = window.setTimeout(() => {
          resumeCopyTimerRef.current = null;
          setResumeCopied(false);
        }, 2_000);
        return;
      }
    } catch {
      // Fall through to manual range selection fallback (`S-22` §三 row 6)
    }
    setResumeCopied(false);
    setResumeCopyFallback(true);
    if (resumeCmdCodeRef.current && typeof window !== 'undefined' && typeof document !== 'undefined') {
      const range = document.createRange();
      range.selectNodeContents(resumeCmdCodeRef.current);
      const sel = window.getSelection();
      sel?.removeAllRanges();
      sel?.addRange(range);
    }
  }, [clearResumeCopyTimer]);

  const dispatchCancelSafeSwitchback = useCallback(
    async (preferOfflineMailbox = false) => {
      if (!onCancelSafeSwitchback) return;
      const seq = ++cancelSbSeqRef.current;
      clearCancelSbTimers();
      setCancelSwitchbackError(null);
      setCancelSwitchbackPhase('silent');

      cancelSbInlineTimerRef.current = window.setTimeout(() => {
        cancelSbInlineTimerRef.current = null;
        if (cancelSbSeqRef.current === seq) {
          setCancelSwitchbackPhase('inline');
        }
      }, CHANNEL_INLINE_DELAY_MS);
      cancelSbStalledTimerRef.current = window.setTimeout(() => {
        cancelSbStalledTimerRef.current = null;
        if (cancelSbSeqRef.current === seq) {
          setCancelSwitchbackPhase('stalled');
        }
      }, CHANNEL_STALLED_DELAY_MS);

      try {
        await onCancelSafeSwitchback({ preferOfflineMailbox });
        if (cancelSbSeqRef.current !== seq) return;
        clearCancelSbTimers();
        setCancelSwitchbackPhase('idle');
      } catch (err) {
        if (cancelSbSeqRef.current !== seq) return;
        clearCancelSbTimers();
        setCancelSwitchbackPhase('idle');
        setCancelSwitchbackError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: hostAlias,
                harness: activeHarness,
                summary: '取消自动回切失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试取消' },
              },
        );
      }
    },
    [onCancelSafeSwitchback, clearCancelSbTimers, hostAlias, activeHarness],
  );
  const channelSwitchDisabledReason = isTerminalTask
    ? '当前任务已结束，无法切换订阅通道'
    : isTurnRunning
      ? '当前轮次正在执行中，请等待完成或中断后再切换订阅通道'
      : channelSwitchPhase !== 'idle'
        ? '正在切换订阅通道…'
        : undefined;

  const dispatchSwitchChannel = useCallback(
    async (nextChannelId: string, preferOfflineMailbox = false) => {
      if (!onSwitchChannel) return;
      setChannelPickerOpen(false);
      if (nextChannelId === committedChannelId && !preferOfflineMailbox) {
        return;
      }
      const seq = ++channelSwitchSeqRef.current;
      clearChannelTimers();
      setChannelSwitchError(null);
      setPendingTargetChannel(nextChannelId);
      setChannelSwitchPhase('silent');

      channelInlineTimerRef.current = window.setTimeout(() => {
        channelInlineTimerRef.current = null;
        if (channelSwitchSeqRef.current === seq) {
          setChannelSwitchPhase('inline');
        }
      }, CHANNEL_INLINE_DELAY_MS);
      channelStalledTimerRef.current = window.setTimeout(() => {
        channelStalledTimerRef.current = null;
        if (channelSwitchSeqRef.current === seq) {
          setChannelSwitchPhase('stalled');
        }
      }, CHANNEL_STALLED_DELAY_MS);

      try {
        await onSwitchChannel(nextChannelId, { preferOfflineMailbox });
        if (channelSwitchSeqRef.current !== seq) return;
        clearChannelTimers();
        setChannelSwitchPhase('idle');
        setPendingTargetChannel(null);
      } catch (err) {
        if (channelSwitchSeqRef.current !== seq) return;
        clearChannelTimers();
        setChannelSwitchPhase('idle');
        // Rollback optimistic channel label cleanly on failure (`S-19` §三 row 2)
        setPendingTargetChannel(null);
        setChannelSwitchError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: hostAlias,
                harness: activeHarness,
                summary: `切换至订阅通道 ${nextChannelId} 失败，已恢复原通道，会话上下文未受影响`,
                recovery: { kind: 'retry_operation', label: '重试切换' },
              },
        );
      }
    },
    [onSwitchChannel, committedChannelId, clearChannelTimers, hostAlias, activeHarness],
  );

  return (
    <header className="cc-task-header" data-testid="task-workspace-header">
      <div className="cc-task-header-main">
        <div className="cc-task-header-info">
          <div className="cc-task-header-title-row">
            {isMobile && onBackToMobileRoot ? (
              <Button
                variant="ghost"
                size="md"
                onClick={onBackToMobileRoot}
                data-testid="task-header-mobile-back-btn"
              >
                ← 会话列表
              </Button>
            ) : null}
            <h1 className="cc-task-header-title" data-testid="task-header-title">
              {task.title}
            </h1>
            <Badge
              tone={statusMeta.tone}
              dot
              pulse={statusMeta.pulse}
              data-testid="task-header-status-badge"
            >
              {statusMeta.label}
            </Badge>
          </div>
          <div className="cc-task-header-meta">
            {showHandoffSwitcher ? (
              <div className="cc-task-handoff-trigger-wrap" ref={handoffAnchorRef}>
                <Button
                  variant="ghost"
                  size="sm"
                  className="cc-task-handoff-trigger"
                  aria-expanded={handoffOpen}
                  aria-haspopup="dialog"
                  aria-label="切换执行器"
                  onClick={() => setHandoffOpen((prev) => !prev)}
                  data-testid="task-header-handoff-trigger"
                >
                  <span className="cc-task-header-executor-badge">
                    <Badge
                      tone={executorBadgeTone}
                      dot
                      data-testid="task-header-executor-badge"
                    >
                      <span className="cc-task-header-executor-label" translate="no">
                        <span>{getHarnessDisplayName(activeHarness)}</span>
                        <span aria-hidden="true">{' · '}</span>
                        <span className="cc-task-header-model-truncate">
                          <MiddleTruncate text={task.defaultTriple.modelId} />
                        </span>
                        <span aria-hidden="true">{' · '}</span>
                        <span>{task.defaultTriple.effort}</span>
                      </span>
                    </Badge>
                  </span>
                  <span className="cc-task-handoff-chevron" aria-hidden="true">
                    ▾
                  </span>
                </Button>
              </div>
            ) : (
              <span className="cc-task-header-executor-badge">
                <Badge
                  tone={executorBadgeTone}
                  dot
                  data-testid="task-header-executor-badge"
                >
                  {isMockTask ? (
                    <span translate="no">Mock</span>
                  ) : (
                    <span className="cc-task-header-executor-label" translate="no">
                      <span>{getHarnessDisplayName(activeHarness)}</span>
                      <span aria-hidden="true">{' · '}</span>
                      <span className="cc-task-header-model-truncate">
                        <MiddleTruncate text={task.defaultTriple.modelId} />
                      </span>
                      <span aria-hidden="true">{' · '}</span>
                      <span>{task.defaultTriple.effort}</span>
                    </span>
                  )}
                </Badge>
              </span>
            )}
            {showChannelSwitcher ? (
              <div className="cc-task-channel-trigger-wrap" ref={channelAnchorRef}>
                <Button
                  variant="secondary"
                  size="sm"
                  className="cc-task-channel-trigger"
                  aria-expanded={channelPickerOpen}
                  aria-haspopup="listbox"
                  disabled={Boolean(channelSwitchDisabledReason)}
                  disabledReason={channelSwitchDisabledReason}
                  onClick={() => setChannelPickerOpen((prev) => !prev)}
                  data-testid="task-header-channel-trigger"
                >
                  <span>通道:</span>
                  <span className="cc-task-channel-id-truncate" translate="no">
                    <MiddleTruncate text={displayedChannelId} />
                  </span>
                  <span aria-hidden="true">▾</span>
                </Button>
              </div>
            ) : null}
            <span className="cc-task-meta-divider" aria-hidden="true" />
            <Badge
              tone={task.workMode === 'worktree' ? 'success' : 'neutral'}
              data-testid="task-header-work-mode"
            >
              {getWorkModeLabel(task.workMode)}
            </Badge>
            <span className="cc-task-header-branch" translate="no" data-testid="task-header-branch">
              <MiddleTruncate text={branchText} />
            </span>
            <Badge tone="neutral" data-testid="task-header-permission">
              {getPermissionLevelLabel(task.permissionLevel)}
            </Badge>
            {externalTakeover ? (
              <Badge
                tone={externalTakeover.released ? 'warning' : 'accent'}
                data-testid="task-header-external-badge"
              >
                {externalTakeover.released ? '已释放至终端' : '外部接管'}
              </Badge>
            ) : null}
            {trustRules.length >= 1 && onRevokeSessionTrust ? (
              <div ref={trustAnchorRef}>
                <Button
                  variant="secondary"
                  size="sm"
                  className="cc-task-trust-trigger"
                  onClick={() => setTrustOpen((prev) => !prev)}
                  data-testid="task-header-trust-trigger"
                >
                  {`已临时信任 ${trustRules.length} 项 ▾`}
                </Button>
              </div>
            ) : null}
          </div>
        </div>

        <div className="cc-task-header-actions">
          {!isMobile && onOpenQuickStart ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={onOpenQuickStart}
              data-testid="task-header-quickstart-btn"
            >
              + 新任务
            </Button>
          ) : null}
          {onOpenGoalContract ? (
            <Button
              variant={task.goalState && task.goalState.status !== 'stopped' ? 'secondary' : 'ghost'}
              size="sm"
              disabled={isTerminalTask}
              disabledReason={isTerminalTask ? '当前任务已处于终态，不可启用或调整 Goal 2.0' : undefined}
              onClick={onOpenGoalContract}
              data-testid="task-header-goal-btn"
            >
              Goal 2.0
            </Button>
          ) : null}
          {!isMobile && onToggleDiffInspector ? (
            <Button
              variant={diffInspectorOpen ? 'secondary' : 'ghost'}
              size="sm"
              onClick={onToggleDiffInspector}
              aria-pressed={diffInspectorOpen}
              data-testid="task-header-diff-toggle-btn"
            >
              <span className="cc-task-diff-toggle-inner">
                <span>{diffInspectorOpen ? '收起 Diff' : 'Diff 审阅'}</span>
                {diffChangedFileCount > 0 ? (
                  <Badge tone="neutral" numeric>
                    {diffChangedFileCount}
                  </Badge>
                ) : null}
                {diffDraftCommentCount > 0 ? (
                  <Badge tone="warning" numeric>
                    {diffDraftCommentCount}
                  </Badge>
                ) : null}
                <Kbd keys={['Mod', '\\']} />
              </span>
            </Button>
          ) : null}
          {showHarnessGuard && onOpenHostDoctor ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={onOpenHostDoctor}
              data-testid="task-header-open-doctor-btn"
            >
              打开环境体检
            </Button>
          ) : null}
          {externalTakeover && !externalTakeover.released && !isTerminalTask && onReleaseExternalSession ? (
            <Button
              variant="secondary"
              size="sm"
              loading={extReleasePhase !== 'idle'}
              loadingDelayMs={150}
              loadingLabel="正在释放回本地终端…"
              disabled={Boolean(releaseExternalDisabledReason) || extReleasePhase !== 'idle'}
              disabledReason={releaseExternalDisabledReason}
              onClick={() => {
                void dispatchReleaseExternalSession(isOffline);
              }}
              data-testid="task-header-release-external-btn"
            >
              释放回本地终端 CLI
            </Button>
          ) : null}
          {externalTakeover && !externalTakeover.released && !isTerminalTask && onSyncExternalSessionDelta ? (
            <Button
              variant="ghost"
              size="sm"
              loading={extSyncPhase !== 'idle'}
              loadingDelayMs={150}
              loadingLabel="正在按游标追平外部新增对话…"
              disabled={extSyncPhase !== 'idle'}
              onClick={() => {
                void dispatchSyncExternalDelta(isOffline);
              }}
              data-testid="task-header-sync-external-btn"
            >
              同步外部增量
            </Button>
          ) : null}
          {onSetTaskMute ? (
            <TaskMuteControl
              hostId={task.hostId}
              hostAlias={hostAlias}
              taskId={task.taskId}
              taskStatus={task.status}
              mutedUntilMs={task.mutedUntilMs}
              isOffline={isOffline}
              isIncompatibleMajor={isIncompatibleMajor}
              offlineQueueItems={offlineQueueItems}
              onSetTaskMute={onSetTaskMute}
              onRevokeOfflineCommand={onRevokeOfflineCommand}
              onOpenOfflineQueue={onOpenOfflineQueue}
              isMobile={isMobile}
              testIdPrefix="task-header-mute"
            />
          ) : null}
          {task.status !== 'cancelled' && onOpenDisposeTask ? (
            <Button
              variant={isReadyForDelivery ? 'primary' : 'secondary'}
              size="sm"
              disabled={Boolean(disposeDisabledReason)}
              disabledReason={disposeDisabledReason}
              onClick={onOpenDisposeTask}
              data-delivery-ready={isReadyForDelivery ? 'true' : 'false'}
              data-testid="task-header-dispose-btn"
            >
              <span className="cc-task-diff-toggle-inner">
                <span>交付收尾</span>
                {diffChangedFileCount > 0 ? (
                  <Badge tone="neutral" numeric>
                    {diffChangedFileCount}
                  </Badge>
                ) : null}
              </span>
            </Button>
          ) : null}
          {canCancel ? (
            <Button
              variant="ghost"
              size="sm"
              className="cc-task-cancel-quiet-btn"
              armToConfirm={{
                armedLabel: '再次点击确认取消任务',
                timeoutMs: 3000,
              }}
              loading={cancelling}
              loadingDelayMs={150}
              loadingLabel="正在取消任务…"
              disabled={cancelling}
              onClick={onCancelTask}
              data-testid="task-header-cancel-btn"
            >
              取消任务
            </Button>
          ) : null}
        </div>
      </div>

      {isMobile && onSelectMobilePane ? (
        <div
          className="cc-mobile-pane-switcher"
          role="tablist"
          aria-label="任务视图切换"
          data-testid="mobile-pane-switcher"
          onKeyDown={(e) => {
            const order: Array<'stream' | 'diff' | 'pty' | 'team' | 'design'> = [
              'stream',
              'diff',
              'pty',
              'team',
              'design',
            ];
            const idx = order.indexOf(mobileActivePane);
            let nextIdx: number | null = null;
            if (e.key === 'ArrowRight') nextIdx = (idx + 1) % order.length;
            else if (e.key === 'ArrowLeft') nextIdx = (idx - 1 + order.length) % order.length;
            else if (e.key === 'Home') nextIdx = 0;
            else if (e.key === 'End') nextIdx = order.length - 1;
            if (nextIdx === null) return;
            e.preventDefault();
            const nextKey = order[nextIdx]!;
            onSelectMobilePane(nextKey);
            const btn = e.currentTarget.querySelector<HTMLElement>(
              `[data-testid="mobile-pane-tab-${nextKey}"]`,
            );
            btn?.focus();
          }}
        >
          <Button
            variant={mobileActivePane === 'stream' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'stream'}
            role="tab"
            onClick={() => onSelectMobilePane('stream')}
            data-testid="mobile-pane-tab-stream"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>会话流</span>
            </span>
          </Button>
          <Button
            variant={mobileActivePane === 'diff' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'diff'}
            role="tab"
            onClick={() => onSelectMobilePane('diff')}
            data-testid="mobile-pane-tab-diff"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>Diff 审阅</span>
              {diffChangedFileCount > 0 ? (
                <Badge tone="neutral" numeric>
                  {diffChangedFileCount}
                </Badge>
              ) : null}
              {diffDraftCommentCount > 0 ? (
                <Badge tone="warning" numeric>
                  {diffDraftCommentCount}
                </Badge>
              ) : null}
            </span>
          </Button>
          <Button
            variant={mobileActivePane === 'pty' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'pty'}
            role="tab"
            onClick={() => onSelectMobilePane('pty')}
            data-testid="mobile-pane-tab-pty"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>终端</span>
              {ptyActive ? (
                <span
                  className="cc-pty-tab-live-dot"
                  aria-label="终端运行中"
                  data-testid="pty-tab-live-dot"
                />
              ) : null}
            </span>
          </Button>
          <Button
            variant={mobileActivePane === 'team' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'team'}
            role="tab"
            onClick={() => onSelectMobilePane('team')}
            data-testid="mobile-pane-tab-team"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>团队</span>
              {teamSubtaskCount > 0 ? (
                <Badge tone="accent" numeric>
                  {teamSubtaskCount}
                </Badge>
              ) : null}
            </span>
          </Button>
          <Button
            variant={mobileActivePane === 'design' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'design'}
            role="tab"
            onClick={() => onSelectMobilePane('design')}
            data-testid="mobile-pane-tab-design"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>设计稿</span>
              {designPendingCount > 0 ? (
                <Badge tone="warning" numeric>
                  {designPendingCount}
                </Badge>
              ) : designAssetCount > 0 ? (
                <Badge tone="neutral" numeric>
                  {designAssetCount}
                </Badge>
              ) : null}
            </span>
          </Button>
        </div>
      ) : null}

      {externalTakeover && externalTakeover.released ? (
        <div
          className="cc-ext-released-card"
          role="status"
          data-testid="task-external-released-card"
        >
          <div className="cc-ext-released-head">
            <Badge tone="accent" dot>
              已释放回本地终端
            </Badge>
            <span className="cc-ext-released-copy">
              在原终端执行下方官方续跑命令即可无缝继续对话，回到此处随时可按游标同步增量
            </span>
          </div>
          <div className="cc-ext-resume-cmd-row">
            <code
              ref={resumeCmdCodeRef}
              className="cc-ext-resume-cmd"
              translate="no"
              data-testid="external-resume-command-text"
            >
              {externalTakeover.resumeCommand}
            </code>
            <div className="cc-ext-released-actions">
              <Button
                variant="primary"
                size={isMobile ? 'md' : 'sm'}
                onClick={() => {
                  void handleCopyResumeCommand(externalTakeover.resumeCommand);
                }}
                data-testid="external-copy-resume-btn"
              >
                {resumeCopied
                  ? '已复制'
                  : isMobile
                    ? '复制终端续跑命令'
                    : '复制命令'}
              </Button>
              {!isMobile && onOpenTerminalRelogin ? (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={isOffline}
                  disabledReason={isOffline ? '宿主机离线，暂无法打开内置终端' : undefined}
                  onClick={() => onOpenTerminalRelogin(externalTakeover.resumeCommand)}
                  data-testid="external-open-in-pty-btn"
                >
                  在内置终端打开
                </Button>
              ) : null}
              {onSyncExternalSessionDelta ? (
                <Button
                  variant="secondary"
                  size={isMobile ? 'md' : 'sm'}
                  loading={extSyncPhase !== 'idle'}
                  loadingDelayMs={150}
                  loadingLabel="正在按游标追平外部新增对话…"
                  disabled={extSyncPhase !== 'idle'}
                  onClick={() => {
                    void dispatchSyncExternalDelta(isOffline);
                  }}
                  data-testid="external-released-sync-delta-btn"
                >
                  同步外部增量
                </Button>
              ) : null}
            </div>
          </div>
          {resumeCopyFallback ? (
            <p className="cc-ext-copy-fallback-hint" role="status">
              剪贴板权限受限，已自动选中上方命令文本供手动复制。
            </p>
          ) : null}
        </div>
      ) : null}

      {extReleasePhase === 'stalled' ? (
        <div
          className="cc-task-channel-status-row cc-task-channel-status-row--stalled"
          role="alert"
          data-testid="external-release-stalled-escape"
        >
          <span>释放回本地终端响应较慢（已等待 5s）</span>
          <div className="cc-task-channel-stalled-actions">
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                extReleaseSeqRef.current += 1;
                clearExtReleaseTimers();
                void dispatchReleaseExternalSession(true);
              }}
              data-testid="external-release-stalled-queue-offline"
            >
              转入离线密文信箱排队
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                extReleaseSeqRef.current += 1;
                clearExtReleaseTimers();
                setExtReleasePhase('idle');
              }}
              data-testid="external-release-stalled-cancel"
            >
              取消并恢复
            </Button>
          </div>
        </div>
      ) : null}

      {extReleaseError ? (
        <ErrorBanner
          summary={extReleaseError.summary}
          hostLabel={extReleaseError.hostId ?? hostAlias}
          harness={extReleaseError.harness ?? activeHarness}
          recoveryLabel={
            extReleaseError.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue
              ? '管理离线队列'
              : extReleaseError.recovery.label || '重试释放'
          }
          onRecover={() => {
            if (extReleaseError.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue) {
              setExtReleaseError(null);
              onOpenOfflineQueue();
              return;
            }
            void dispatchReleaseExternalSession(isOffline);
          }}
          data-testid="external-release-error-banner"
        />
      ) : null}

      {extSyncPhase === 'stalled' ? (
        <div
          className="cc-task-channel-status-row cc-task-channel-status-row--stalled"
          role="alert"
          data-testid="external-sync-stalled-escape"
        >
          <span>按游标追平外部增量响应较慢（已等待 5s）</span>
          <div className="cc-task-channel-stalled-actions">
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                extSyncSeqRef.current += 1;
                clearExtSyncTimers();
                void dispatchSyncExternalDelta(true);
              }}
              data-testid="external-sync-stalled-queue-offline"
            >
              转入离线密文信箱排队
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                extSyncSeqRef.current += 1;
                clearExtSyncTimers();
                setExtSyncPhase('idle');
              }}
              data-testid="external-sync-stalled-cancel"
            >
              取消并恢复
            </Button>
          </div>
        </div>
      ) : null}

      {extSyncError ? (
        <ErrorBanner
          summary={extSyncError.summary}
          hostLabel={extSyncError.hostId ?? hostAlias}
          harness={extSyncError.harness ?? activeHarness}
          recoveryLabel={
            extSyncError.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue
              ? '管理离线队列'
              : extSyncError.recovery.label || '重试同步'
          }
          onRecover={() => {
            if (extSyncError.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue) {
              setExtSyncError(null);
              onOpenOfflineQueue();
              return;
            }
            void dispatchSyncExternalDelta(isOffline);
          }}
          data-testid="external-sync-error-banner"
        />
      ) : null}

      {safeSwitchback && onCancelSafeSwitchback ? (
        <div
          className={`cc-safe-switchback-pill${
            safeSwitchback.pendingSafePoint ? ' cc-safe-switchback-pill--pending' : ''
          }`}
          role="status"
          data-testid="task-header-safe-switchback-pill"
          data-pending-safe-point={safeSwitchback.pendingSafePoint ? 'true' : 'false'}
        >
          <span className="cc-safe-switchback-pill-text">
            <Badge tone={safeSwitchback.pendingSafePoint ? 'success' : 'accent'} dot>
              {safeSwitchback.pendingSafePoint ? '待安全点回切' : '已开启自动回切'}
            </Badge>
            <span>
              {safeSwitchback.pendingSafePoint ? (
                <>
                  首选{' '}
                  <span translate="no">
                    {getHarnessDisplayName(safeSwitchback.preferredTriple.harness)}
                  </span>{' '}
                  额度已恢复 · 将在本轮落定后自动切回
                </>
              ) : (
                <>
                  待首选{' '}
                  <span translate="no">
                    {getHarnessDisplayName(safeSwitchback.preferredTriple.harness)}
                  </span>{' '}
                  额度恢复后，在安全点自动切回
                </>
              )}
            </span>
          </span>
          <div className="cc-safe-switchback-pill-actions">
            {cancelSwitchbackPhase === 'inline' ? (
              <span data-testid="cancel-safe-switchback-inline">正在取消自动回切…</span>
            ) : null}
            {cancelSwitchbackPhase === 'stalled' ? (
              <>
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => {
                    void dispatchCancelSafeSwitchback(true);
                  }}
                  data-testid="cancel-safe-switchback-queue-offline"
                >
                  转入离线信箱
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    cancelSbSeqRef.current += 1;
                    clearCancelSbTimers();
                    setCancelSwitchbackPhase('idle');
                  }}
                  data-testid="cancel-safe-switchback-abort"
                >
                  取消等待
                </Button>
              </>
            ) : (
              <Button
                variant="ghost"
                size="sm"
                loading={cancelSwitchbackPhase !== 'idle'}
                loadingDelayMs={150}
                loadingLabel="正在取消…"
                disabled={cancelSwitchbackPhase !== 'idle'}
                onClick={() => {
                  void dispatchCancelSafeSwitchback(isOffline);
                }}
                data-testid="cancel-safe-switchback-btn"
              >
                取消自动回切
              </Button>
            )}
          </div>
        </div>
      ) : null}

      {cancelSwitchbackError ? (
        <ErrorBanner
          summary={cancelSwitchbackError.summary}
          hostLabel={cancelSwitchbackError.hostId ?? hostAlias}
          harness={cancelSwitchbackError.harness ?? activeHarness}
          recoveryLabel={cancelSwitchbackError.recovery.label || '重试取消'}
          onRecover={() => {
            void dispatchCancelSafeSwitchback(isOffline);
          }}
          data-testid="cancel-safe-switchback-error"
        />
      ) : null}

      {channelSwitchPhase === 'inline' && pendingTargetChannel ? (
        <div
          className="cc-task-channel-status-row"
          role="status"
          data-testid="task-channel-switch-inline"
        >
          <span>
            正在切换至订阅通道 <span translate="no">{pendingTargetChannel}</span>…
          </span>
        </div>
      ) : null}

      {channelSwitchPhase === 'stalled' && pendingTargetChannel ? (
        <div
          className="cc-task-channel-status-row cc-task-channel-status-row--stalled"
          role="alert"
          data-testid="task-channel-switch-stalled"
        >
          <span>
            切换订阅通道 <span translate="no">{pendingTargetChannel}</span> 响应较慢（已等待 5s）
          </span>
          <div className="cc-task-channel-stalled-actions">
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                const target = pendingTargetChannel;
                channelSwitchSeqRef.current += 1;
                clearChannelTimers();
                void dispatchSwitchChannel(target, true);
              }}
              data-testid="task-channel-stalled-queue-offline"
            >
              转入离线密文信箱排队
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                channelSwitchSeqRef.current += 1;
                clearChannelTimers();
                setChannelSwitchPhase('idle');
                setPendingTargetChannel(null);
              }}
              data-testid="task-channel-stalled-cancel"
            >
              取消并恢复原通道
            </Button>
          </div>
        </div>
      ) : null}

      {channelSwitchError ? (
        <ErrorBanner
          summary={channelSwitchError.summary}
          hostLabel={channelSwitchError.hostId ?? hostAlias}
          harness={channelSwitchError.harness ?? activeHarness}
          recoveryLabel={
            channelSwitchError.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue
              ? '管理离线队列'
              : channelSwitchError.recovery.label || '关闭提示'
          }
          onRecover={() => {
            if (channelSwitchError.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue) {
              setChannelSwitchError(null);
              onOpenOfflineQueue();
              return;
            }
            setChannelSwitchError(null);
            setChannelPickerOpen(true);
          }}
          data-testid="task-channel-switch-error"
        />
      ) : null}

      {cancelError ? (
        <ErrorBanner
          summary={cancelError.summary}
          hostLabel={cancelError.hostId ?? hostAlias}
          recoveryLabel={cancelError.recovery.label || '重试取消'}
          onRecover={onRetryCancelTask}
          data-testid="task-cancel-error-banner"
        />
      ) : null}

      {showChannelSwitcher ? (
        <ResponsiveOverlay
          open={channelPickerOpen}
          onClose={() => setChannelPickerOpen(false)}
          title="切换订阅通道"
          altitude="overlay"
          desktopVariant="popover"
          anchorRef={channelAnchorRef}
          data-testid={isMobile ? 'task-header-channel-sheet' : 'task-header-channel-popover'}
        >
          <div
            className={isMobile ? 'cc-task-model-sheet-list' : 'cc-task-model-popover-list'}
            role="listbox"
            aria-label="同执行器订阅通道池"
          >
            {channelsForHarness.map((ch) => {
              const selected = ch.channelId === displayedChannelId;
              return (
                <Button
                  key={ch.channelId}
                  variant="secondary"
                  size={isMobile ? 'md' : 'sm'}
                  role="option"
                  aria-selected={selected}
                  className={`cc-task-model-option${isMobile ? ' cc-task-model-option--sheet' : ''}${selected ? ' cc-task-model-option--active' : ''}`}
                  onClick={() => {
                    void dispatchSwitchChannel(ch.channelId, isOffline);
                  }}
                  data-testid={
                    isMobile
                      ? `task-header-channel-sheet-opt-${ch.channelId}`
                      : `task-header-channel-popover-opt-${ch.channelId}`
                  }
                >
                  <span className="cc-task-model-option-inner">
                    <span className="cc-task-model-option-head">
                      <span className="cc-task-model-option-name">{ch.displayName}</span>
                      {selected ? <Badge tone="success">当前通道</Badge> : null}
                    </span>
                    <span className="cc-task-model-option-meta">
                      <span translate="no">
                        <MiddleTruncate text={ch.channelId} />
                      </span>
                      <span> · 同执行器零交接池内直切</span>
                    </span>
                  </span>
                </Button>
              );
            })}
          </div>
        </ResponsiveOverlay>
      ) : null}

      {showHandoffSwitcher && onSwitchExecutor ? (
        <ClosedMemoExecutorHandoffOverlay
          open={handoffOpen}
          onClose={() => setHandoffOpen(false)}
          anchorRef={handoffAnchorRef}
          task={task}
          hostAlias={hostAlias}
          doctorReport={doctorReport}
          quotas={quotas}
          effectiveSettings={effectiveSettings}
          project={project}
          isOffline={isOffline}
          isMobile={isMobile}
          onOpenHostDoctor={onOpenHostDoctor}
          onOpenOfflineQueue={onOpenOfflineQueue}
          onConfirmSwitch={onSwitchExecutor}
        />
      ) : null}

      {onRevokeSessionTrust ? (
        <ClosedMemoSessionTrustOverlay
          open={trustOpen}
          onClose={() => setTrustOpen(false)}
          anchorRef={trustAnchorRef}
          hostAlias={hostAlias}
          rules={trustRules}
          onRevokeRule={onRevokeSessionTrust}
        />
      ) : null}
    </header>
  );
});
