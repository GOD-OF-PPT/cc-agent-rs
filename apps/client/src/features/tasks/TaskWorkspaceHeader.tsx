import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  ExecutorTriple,
  HarnessKind,
  HostDoctorReport,
  ProjectSummary,
  QuotaSnapshotDto,
  TaskDetail,
} from '../../bridge/generated';
import { Badge, Button, ErrorBanner, Kbd, MiddleTruncate, ResponsiveOverlay } from '../../design-system';
import { SessionTrustOverlay } from '../approvals';
import { ExecutorHandoffOverlay } from '../handoff';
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
  mobileActivePane?: 'stream' | 'diff' | 'pty';
  onSelectMobilePane?: (pane: 'stream' | 'diff' | 'pty') => void;
  diffInspectorOpen?: boolean;
  onToggleDiffInspector?: () => void;
  diffChangedFileCount?: number;
  diffDraftCommentCount?: number;
  ptyActive?: boolean;
  onOpenDisposeTask?: () => void;
  disposeDisabledReason?: string;
}

export function TaskWorkspaceHeader({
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
  diffInspectorOpen = false,
  onToggleDiffInspector,
  diffChangedFileCount = 0,
  diffDraftCommentCount = 0,
  ptyActive = false,
  onOpenDisposeTask,
  disposeDisabledReason,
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
  const trustAnchorRef = useRef<HTMLDivElement | null>(null);
  const handoffAnchorRef = useRef<HTMLDivElement | null>(null);
  const channelAnchorRef = useRef<HTMLDivElement | null>(null);
  const channelSwitchSeqRef = useRef(0);
  const channelInlineTimerRef = useRef<number | null>(null);
  const channelStalledTimerRef = useRef<number | null>(null);
  const cancelSbSeqRef = useRef(0);
  const cancelSbInlineTimerRef = useRef<number | null>(null);
  const cancelSbStalledTimerRef = useRef<number | null>(null);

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
    clearChannelTimers();
    clearCancelSbTimers();
    setChannelPickerOpen(false);
    setUncontrolledHandoffOpen(false);
    setChannelSwitchPhase('idle');
    setPendingTargetChannel(null);
    setChannelSwitchError(null);
    setCancelSwitchbackPhase('idle');
    setCancelSwitchbackError(null);
  }, [task.hostId, task.taskId, clearChannelTimers, clearCancelSbTimers]);

  useEffect(
    () => () => {
      channelSwitchSeqRef.current += 1;
      cancelSbSeqRef.current += 1;
      clearChannelTimers();
      clearCancelSbTimers();
    },
    [clearChannelTimers, clearCancelSbTimers],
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
  const safeSwitchback = task.safeSwitchback ?? null;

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
          {task.status !== 'cancelled' && onOpenDisposeTask ? (
            <Button
              variant="primary"
              size="sm"
              disabled={Boolean(disposeDisabledReason)}
              disabledReason={disposeDisabledReason}
              onClick={onOpenDisposeTask}
              data-testid="task-header-dispose-btn"
            >
              交付收尾
            </Button>
          ) : null}
          {canCancel ? (
            <Button
              variant="danger"
              size="sm"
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
        </div>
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
        <ExecutorHandoffOverlay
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
        <SessionTrustOverlay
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
}
