import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { AppError, OfflineQueueItem, TaskDetail } from '../../bridge/generated';
import { Badge, Button, ErrorBanner, ResponsiveOverlay } from '../../design-system';
import {
  MUTE_ONE_HOUR_MS,
  MUTE_PERMANENT_SENTINEL,
  MUTE_TWENTY_FOUR_HOURS_MS,
  formatMuteBadgeLabel,
  isTaskMuteActive,
} from './inboxModel';
import './Inbox.css';

const MUTE_INLINE_DELAY_MS = 150;
const MUTE_STALLED_DELAY_MS = 5_000;

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export interface TaskMuteControlProps {
  hostId: string;
  hostAlias: string;
  taskId: string;
  taskStatus: TaskDetail['status'];
  mutedUntilMs: number | null | undefined;
  isOffline?: boolean;
  isIncompatibleMajor?: boolean;
  offlineQueueItems?: readonly OfflineQueueItem[];
  onSetTaskMute: (
    hostId: string,
    taskId: string,
    mutedUntilMs: number | null,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCommand?: (hostId: string, cmdId: string) => Promise<void>;
  onOpenOfflineQueue?: () => void;
  compact?: boolean;
  isMobile?: boolean;
  testIdPrefix?: string;
}

export function TaskMuteControl({
  hostId,
  hostAlias,
  taskId,
  taskStatus,
  mutedUntilMs,
  isOffline = false,
  isIncompatibleMajor = false,
  offlineQueueItems = [],
  onSetTaskMute,
  onRevokeOfflineCommand,
  onOpenOfflineQueue,
  compact = false,
  isMobile = false,
  testIdPrefix = 'task-mute',
}: TaskMuteControlProps) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [phase, setPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [pendingTargetMs, setPendingTargetMs] = useState<number | null | undefined>(undefined);
  const [error, setError] = useState<AppError | null>(null);
  const [queuedCmdId, setQueuedCmdId] = useState<string | null>(null);
  const [revokingQueued, setRevokingQueued] = useState(false);

  const anchorRef = useRef<HTMLDivElement | null>(null);
  const muteSeqRef = useRef(0);
  const revokeSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);

  const clearTimers = useCallback(() => {
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    muteSeqRef.current += 1;
    revokeSeqRef.current += 1;
    clearTimers();
    setMenuOpen(false);
    setPhase('idle');
    setPendingTargetMs(undefined);
    setError(null);
    setQueuedCmdId(null);
    setRevokingQueued(false);
  }, [hostId, taskId, clearTimers]);

  useEffect(
    () => () => {
      muteSeqRef.current += 1;
      revokeSeqRef.current += 1;
      clearTimers();
    },
    [clearTimers],
  );

  const activeQueuedItem = useMemo(() => {
    if (!queuedCmdId) return null;
    return offlineQueueItems.find((item) => item.clientCmdId === queuedCmdId) ?? null;
  }, [offlineQueueItems, queuedCmdId]);

  useEffect(() => {
    if (queuedCmdId && !activeQueuedItem) {
      setQueuedCmdId(null);
    }
  }, [queuedCmdId, activeQueuedItem]);

  const isTerminal = taskStatus === 'completed' || taskStatus === 'cancelled';
  const disabledReason = isIncompatibleMajor
    ? '宿主机主版本不兼容，请升级后再操作'
    : isTerminal
      ? '已完结任务无需设置通知静音'
      : undefined;

  const isMuted = isTaskMuteActive(mutedUntilMs);
  const muteBadgeLabel = formatMuteBadgeLabel(mutedUntilMs);

  const dispatchMute = useCallback(
    async (targetMutedUntilMs: number | null, preferOfflineMailbox = false) => {
      if (disabledReason) return;
      const seq = ++muteSeqRef.current;
      clearTimers();
      setError(null);
      setMenuOpen(false);
      setPendingTargetMs(targetMutedUntilMs);
      setPhase('silent');

      inlineTimerRef.current = window.setTimeout(() => {
        inlineTimerRef.current = null;
        if (muteSeqRef.current === seq) setPhase('inline');
      }, MUTE_INLINE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        stalledTimerRef.current = null;
        if (muteSeqRef.current === seq) setPhase('stalled');
      }, MUTE_STALLED_DELAY_MS);

      try {
        const res = await onSetTaskMute(hostId, taskId, targetMutedUntilMs, {
          preferOfflineMailbox: preferOfflineMailbox || isOffline,
        });
        if (muteSeqRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        setPendingTargetMs(undefined);
        if (res.queuedOffline) {
          setQueuedCmdId(res.clientCmdId);
        } else {
          setQueuedCmdId(null);
        }
      } catch (err) {
        if (muteSeqRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        setPendingTargetMs(undefined);
        setError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '更新任务静音状态失败，已恢复原通知设置，请重试',
                recovery: { kind: 'retry_operation', label: '重试静音设置' },
              },
        );
      }
    },
    [disabledReason, clearTimers, onSetTaskMute, hostId, taskId, isOffline, hostAlias],
  );

  const handleRevokeQueued = useCallback(async () => {
    if (!queuedCmdId || !onRevokeOfflineCommand) return;
    const seq = ++revokeSeqRef.current;
    setError(null);
    setRevokingQueued(true);
    try {
      await onRevokeOfflineCommand(hostId, queuedCmdId);
      if (revokeSeqRef.current !== seq) return;
      setQueuedCmdId(null);
    } catch (err) {
      if (revokeSeqRef.current !== seq) return;
      setError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'RELAY_UNREACHABLE',
              hostId: hostAlias,
              harness: null,
              summary: '撤回离线静音指令失败，请检查中继连接后重试',
              recovery: { kind: 'retry_operation', label: '重试撤回' },
            },
      );
    } finally {
      if (revokeSeqRef.current === seq) {
        setRevokingQueued(false);
      }
    }
  }, [queuedCmdId, onRevokeOfflineCommand, hostId, hostAlias]);

  const buttonLabel = isMuted
    ? compact
      ? '已静音 ▾'
      : `${muteBadgeLabel ?? '已静音'} ▾`
    : '静音通知 ▾';

  return (
    <div className="cc-task-mute-wrap" ref={anchorRef} data-testid={`${testIdPrefix}-wrap`}>
      <Button
        variant={isMuted ? 'secondary' : 'ghost'}
        size={isMobile && !compact ? 'md' : 'sm'}
        disabled={Boolean(disabledReason) || phase !== 'idle'}
        disabledReason={disabledReason}
        loading={phase === 'inline' || phase === 'silent'}
        loadingDelayMs={MUTE_INLINE_DELAY_MS}
        loadingLabel="正在更新任务静音状态…"
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onClick={() => setMenuOpen((prev) => !prev)}
        data-testid={`${testIdPrefix}-trigger`}
      >
        {buttonLabel}
      </Button>

      {activeQueuedItem ? (
        <span className="cc-task-mute-queued" role="status" data-testid={`${testIdPrefix}-offline-queued`}>
          <Badge tone="warning" dot>
            已加密暂存
          </Badge>
          {onRevokeOfflineCommand ? (
            <Button
              variant="ghost"
              size="sm"
              loading={revokingQueued}
              loadingDelayMs={150}
              loadingLabel="正在撤回…"
              onClick={() => {
                void handleRevokeQueued();
              }}
              data-testid={`${testIdPrefix}-offline-revoke`}
            >
              撤回
            </Button>
          ) : null}
        </span>
      ) : null}

      {phase === 'stalled' && pendingTargetMs !== undefined ? (
        <div
          className="cc-inbox-stalled-bar"
          role="alert"
          data-testid={`${testIdPrefix}-stalled-escape`}
        >
          <span>正在更新任务静音状态…（已等待 5s）</span>
          <div className="cc-inbox-stalled-actions">
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                const target = pendingTargetMs;
                muteSeqRef.current += 1;
                clearTimers();
                void dispatchMute(target, true);
              }}
              data-testid={`${testIdPrefix}-stalled-queue-offline`}
            >
              转入离线密文信箱排队
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                muteSeqRef.current += 1;
                clearTimers();
                setPhase('idle');
                setPendingTargetMs(undefined);
              }}
              data-testid={`${testIdPrefix}-stalled-cancel`}
            >
              取消并恢复
            </Button>
          </div>
        </div>
      ) : null}

      {error ? (
        <div className="cc-task-mute-error">
          <ErrorBanner
            stacked
            summary={error.summary}
            hostLabel={error.hostId ?? hostAlias}
            recoveryLabel={
              error.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue
                ? '管理离线队列'
                : error.recovery.label || '重新打开静音菜单'
            }
            onRecover={() => {
              if (error.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue) {
                setError(null);
                onOpenOfflineQueue();
                return;
              }
              setError(null);
              setMenuOpen(true);
            }}
            data-testid={`${testIdPrefix}-error-banner`}
          />
        </div>
      ) : null}

      <ResponsiveOverlay
        open={menuOpen}
        onClose={() => setMenuOpen(false)}
        title="单任务通知静音"
        altitude="overlay"
        desktopVariant="popover"
        anchorRef={anchorRef}
        data-testid={`${testIdPrefix}-menu`}
      >
        <div className="cc-task-mute-menu" role="menu" aria-label="单任务静音时长选择">
          <p className="cc-task-mute-hint">
            静音仅抑制远程推送与红点提醒，待审批与告警条目仍会在收件箱中保留，绝不自动放行。
          </p>
          <Button
            variant="secondary"
            size={isMobile ? 'md' : 'sm'}
            role="menuitem"
            className="cc-task-mute-option"
            onClick={() => {
              void dispatchMute(Date.now() + MUTE_ONE_HOUR_MS, isOffline);
            }}
            data-testid={`${testIdPrefix}-opt-1h`}
          >
            静音 1 小时
          </Button>
          <Button
            variant="secondary"
            size={isMobile ? 'md' : 'sm'}
            role="menuitem"
            className="cc-task-mute-option"
            onClick={() => {
              void dispatchMute(Date.now() + MUTE_TWENTY_FOUR_HOURS_MS, isOffline);
            }}
            data-testid={`${testIdPrefix}-opt-24h`}
          >
            静音 24 小时
          </Button>
          <Button
            variant="secondary"
            size={isMobile ? 'md' : 'sm'}
            role="menuitem"
            className="cc-task-mute-option"
            onClick={() => {
              void dispatchMute(MUTE_PERMANENT_SENTINEL, isOffline);
            }}
            data-testid={`${testIdPrefix}-opt-permanent`}
          >
            永久静音
          </Button>
          <Button
            variant={isMuted ? 'primary' : 'ghost'}
            size={isMobile ? 'md' : 'sm'}
            role="menuitem"
            className="cc-task-mute-option"
            disabled={!isMuted}
            disabledReason={!isMuted ? '当前任务已处于正常通知状态' : undefined}
            onClick={() => {
              void dispatchMute(null, isOffline);
            }}
            data-testid={`${testIdPrefix}-opt-unmute`}
          >
            恢复通知
          </Button>
        </div>
      </ResponsiveOverlay>
    </div>
  );
}
