import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  TaskDetail,
  UnifiedInboxItem,
  UnifiedInboxKind,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  Kbd,
  MiddleTruncate,
  ResponsiveOverlay,
  VirtualList,
} from '../../design-system';
import { TaskMuteControl } from './TaskMuteControl';
import {
  INBOX_VIRTUALIZE_THRESHOLD,
  countUnmutedInboxItemsByHost,
  formatGlobalDndSummary,
  formatWaitingDuration,
  getInboxKindMeta,
} from './inboxModel';
import './Inbox.css';

const DECISION_INLINE_DELAY_MS = 150;
const DECISION_STALLED_DELAY_MS = 5_000;

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

interface RowSubmissionState {
  action: 'approve' | 'reject';
  phase: 'silent' | 'inline' | 'stalled';
  seq: number;
}

const ALL_KINDS: readonly UnifiedInboxKind[] = [
  'supervisor_escalation',
  'approval',
  'plan',
  'agents_md_sync',
  'design_asset',
];

export interface UnifiedInboxOverlayProps {
  open: boolean;
  mode?: 'modal' | 'embedded';
  onClose: () => void;
  hosts: readonly HostSummary[];
  activeHostId: string | null;
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot>>;
  settingsByHost: Readonly<Record<string, EffectiveSettings>>;
  items: readonly UnifiedInboxItem[];
  tasksByHost: Readonly<Record<string, readonly TaskDetail[]>>;
  offlineQueueByHost: Readonly<Record<string, readonly OfflineQueueItem[]>>;
  loading?: boolean;
  loadError?: AppError | null;
  onRefreshInbox: () => Promise<void>;
  onDecideItem: (
    item: UnifiedInboxItem,
    action: 'approve' | 'reject',
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onSetTaskMute: (
    hostId: string,
    taskId: string,
    mutedUntilMs: number | null,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCommand: (hostId: string, cmdId: string) => Promise<void>;
  onJumpToTask: (hostId: string, projectId: string, taskId: string) => boolean | void;
  onOpenDndSettings: (hostId: string) => void;
  onOpenOfflineQueue?: (hostId: string) => void;
  isMobile?: boolean;
}

export function UnifiedInboxOverlay({
  open,
  mode = 'modal',
  onClose,
  hosts,
  activeHostId,
  snapshotsByHost,
  settingsByHost,
  items,
  tasksByHost,
  offlineQueueByHost,
  loading = false,
  loadError = null,
  onRefreshInbox,
  onDecideItem,
  onSetTaskMute,
  onRevokeOfflineCommand,
  onJumpToTask,
  onOpenDndSettings,
  onOpenOfflineQueue,
  isMobile = false,
}: UnifiedInboxOverlayProps) {
  const [hostFilter, setHostFilter] = useState<string>('all');
  const [kindFilter, setKindFilter] = useState<UnifiedInboxKind | 'all'>('all');
  const [includeMuted, setIncludeMuted] = useState(false);
  const [rowPendingById, setRowPendingById] = useState<Record<string, RowSubmissionState>>({});
  const [queuedDecisionByItemId, setQueuedDecisionByItemId] = useState<
    Record<string, { hostId: string; hostAlias: string; cmdId: string }>
  >({});
  const [revokingItemIds, setRevokingItemIds] = useState<Record<string, boolean>>({});
  const [actionError, setActionError] = useState<{ error: AppError; hostId: string } | null>(null);
  const [remoteSyncNotice, setRemoteSyncNotice] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const seqCounterRef = useRef(0);
  const rowSeqRef = useRef<Record<string, number>>({});
  const revokeSeqRef = useRef<Record<string, number>>({});
  const rowTimersRef = useRef<Record<string, { inline: number | null; stalled: number | null }>>({});
  const localResolvedIdsRef = useRef<Set<string>>(new Set());
  const prevItemMapRef = useRef<Map<string, UnifiedInboxItem>>(new Map());
  const remoteNoticeTimerRef = useRef<number | null>(null);
  const unmountedRef = useRef(false);

  const clearRowTimers = useCallback((itemId: string) => {
    const timers = rowTimersRef.current[itemId];
    if (!timers) return;
    if (timers.inline !== null) window.clearTimeout(timers.inline);
    if (timers.stalled !== null) window.clearTimeout(timers.stalled);
    delete rowTimersRef.current[itemId];
  }, []);

  const clearAllPendingRows = useCallback(() => {
    seqCounterRef.current += 1;
    rowSeqRef.current = {};
    revokeSeqRef.current = {};
    for (const itemId of Object.keys(rowTimersRef.current)) {
      clearRowTimers(itemId);
    }
    localResolvedIdsRef.current.clear();
  }, [clearRowTimers]);

  useEffect(() => {
    if (!open && mode === 'modal') return;
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 30_000);
    return () => window.clearInterval(id);
  }, [open, mode]);

  useEffect(() => {
    if (mode === 'modal' && !open) {
      if (remoteNoticeTimerRef.current !== null) {
        window.clearTimeout(remoteNoticeTimerRef.current);
        remoteNoticeTimerRef.current = null;
      }
      clearAllPendingRows();
      setRowPendingById({});
      setRevokingItemIds({});
      setRemoteSyncNotice(null);
      setActionError(null);
    }
  }, [mode, open, clearAllPendingRows]);

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      clearAllPendingRows();
      if (remoteNoticeTimerRef.current !== null) {
        window.clearTimeout(remoteNoticeTimerRef.current);
        remoteNoticeTimerRef.current = null;
      }
    };
  }, [clearAllPendingRows]);

  // State 4: detect remote concurrent resolution while overlay/view is visible (`< 100 ms` calm sync)
  // Also prune timers, in-flight sequence guards, and pending states whenever an item disappears.
  useEffect(() => {
    const isVisible = mode === 'embedded' || open;
    const nextMap = new Map<string, UnifiedInboxItem>();
    for (const item of items) {
      nextMap.set(item.itemId, item);
    }
    const removedIds: string[] = [];
    if (prevItemMapRef.current.size > 0) {
      for (const [prevId, prevItem] of prevItemMapRef.current.entries()) {
        if (!nextMap.has(prevId)) {
          removedIds.push(prevId);
          clearRowTimers(prevId);
          delete rowSeqRef.current[prevId];
          delete revokeSeqRef.current[prevId];
          if (localResolvedIdsRef.current.has(prevId)) {
            localResolvedIdsRef.current.delete(prevId);
          } else if (isVisible) {
            setRemoteSyncNotice(
              `已由 ${prevItem.hostAlias} 其他终端处理完成，收件箱已自动同步`,
            );
            if (remoteNoticeTimerRef.current !== null) {
              window.clearTimeout(remoteNoticeTimerRef.current);
            }
            remoteNoticeTimerRef.current = window.setTimeout(() => {
              remoteNoticeTimerRef.current = null;
              if (!unmountedRef.current) {
                setRemoteSyncNotice(null);
              }
            }, 4_500);
          }
        }
      }
    }
    if (removedIds.length > 0) {
      setRowPendingById((prev) => {
        let changed = false;
        const next = { ...prev };
        for (const id of removedIds) {
          if (id in next) {
            delete next[id];
            changed = true;
          }
        }
        return changed ? next : prev;
      });
      setRevokingItemIds((prev) => {
        let changed = false;
        const next = { ...prev };
        for (const id of removedIds) {
          if (id in next) {
            delete next[id];
            changed = true;
          }
        }
        return changed ? next : prev;
      });
    }
    prevItemMapRef.current = nextMap;
  }, [items, open, mode, clearRowTimers]);

  // Prune offline-queued decision chips once consumed or revoked from host queue
  useEffect(() => {
    setQueuedDecisionByItemId((prev) => {
      let changed = false;
      const next: Record<string, { hostId: string; hostAlias: string; cmdId: string }> = {};
      for (const [itemId, rec] of Object.entries(prev)) {
        const hostQueue = offlineQueueByHost[rec.hostId] ?? [];
        if (hostQueue.some((q) => q.clientCmdId === rec.cmdId)) {
          next[itemId] = rec;
        } else {
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [offlineQueueByHost]);

  const unmutedByHost = useMemo(() => countUnmutedInboxItemsByHost(items), [items]);
  const totalUnmutedCount = useMemo(
    () => items.filter((item) => !item.muted).length,
    [items],
  );
  const totalMutedCount = items.length - totalUnmutedCount;

  const effectiveHostFilter = useMemo(
    () =>
      hostFilter === 'all' || hosts.some((h) => h.hostId === hostFilter)
        ? hostFilter
        : 'all',
    [hostFilter, hosts],
  );

  const filteredWithoutMute = useMemo(
    () =>
      items.filter((item) => {
        if (effectiveHostFilter !== 'all' && item.hostId !== effectiveHostFilter) return false;
        if (kindFilter !== 'all' && item.kind !== kindFilter) return false;
        return true;
      }),
    [items, effectiveHostFilter, kindFilter],
  );

  const visibleItems = useMemo(
    () => (includeMuted ? filteredWithoutMute : filteredWithoutMute.filter((i) => !i.muted)),
    [filteredWithoutMute, includeMuted],
  );

  const hiddenMutedCount = filteredWithoutMute.length - visibleItems.length;

  const dndHostId =
    effectiveHostFilter !== 'all'
      ? effectiveHostFilter
      : (activeHostId ?? hosts[0]?.hostId ?? null);
  const dndSettings = dndHostId ? settingsByHost[dndHostId] : undefined;
  const dndHostAlias =
    hosts.find((h) => h.hostId === dndHostId)?.alias ?? '当前宿主机';

  const handleDecision = useCallback(
    async (
      item: UnifiedInboxItem,
      action: 'approve' | 'reject',
      preferOfflineMailbox = false,
    ) => {
      const snap = snapshotsByHost[item.hostId];
      if (snap?.phase === 'incompatible_major') return;
      const isHostOffline = snap?.routeTier === 'offline' || snap?.phase === 'offline';
      const seq = ++seqCounterRef.current;
      rowSeqRef.current[item.itemId] = seq;
      clearRowTimers(item.itemId);
      setActionError(null);
      setRowPendingById((prev) => ({
        ...prev,
        [item.itemId]: { action, phase: 'silent', seq },
      }));

      const inlineId = window.setTimeout(() => {
        if (rowSeqRef.current[item.itemId] !== seq) return;
        setRowPendingById((prev) =>
          prev[item.itemId]?.seq === seq
            ? { ...prev, [item.itemId]: { action, phase: 'inline', seq } }
            : prev,
        );
      }, DECISION_INLINE_DELAY_MS);
      const stalledId = window.setTimeout(() => {
        if (rowSeqRef.current[item.itemId] !== seq) return;
        setRowPendingById((prev) =>
          prev[item.itemId]?.seq === seq
            ? { ...prev, [item.itemId]: { action, phase: 'stalled', seq } }
            : prev,
        );
      }, DECISION_STALLED_DELAY_MS);
      rowTimersRef.current[item.itemId] = { inline: inlineId, stalled: stalledId };

      try {
        localResolvedIdsRef.current.add(item.itemId);
        const res = await onDecideItem(item, action, {
          preferOfflineMailbox: preferOfflineMailbox || isHostOffline,
        });
        if (unmountedRef.current || rowSeqRef.current[item.itemId] !== seq) return;
        clearRowTimers(item.itemId);
        setRowPendingById((prev) => {
          const next = { ...prev };
          delete next[item.itemId];
          return next;
        });
        if (res.queuedOffline) {
          localResolvedIdsRef.current.delete(item.itemId);
          setQueuedDecisionByItemId((prev) => ({
            ...prev,
            [item.itemId]: {
              hostId: item.hostId,
              hostAlias: item.hostAlias,
              cmdId: res.clientCmdId,
            },
          }));
        }
      } catch (err) {
        if (unmountedRef.current || rowSeqRef.current[item.itemId] !== seq) return;
        localResolvedIdsRef.current.delete(item.itemId);
        clearRowTimers(item.itemId);
        setRowPendingById((prev) => {
          const next = { ...prev };
          delete next[item.itemId];
          return next;
        });
        setActionError({
          hostId: item.hostId,
          error: isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: item.hostAlias,
                harness: null,
                summary: `向 ${item.hostAlias} 提交待办决策失败，请同步最新状态后重试`,
                recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
              },
        });
      }
    },
    [snapshotsByHost, clearRowTimers, onDecideItem],
  );

  const handleCancelStalledRow = useCallback(
    (itemId: string) => {
      rowSeqRef.current[itemId] = ++seqCounterRef.current;
      clearRowTimers(itemId);
      localResolvedIdsRef.current.delete(itemId);
      setRowPendingById((prev) => {
        const next = { ...prev };
        delete next[itemId];
        return next;
      });
    },
    [clearRowTimers],
  );

  const handleRevokeQueuedDecision = useCallback(
    async (itemId: string) => {
      const rec = queuedDecisionByItemId[itemId];
      if (!rec) return;
      const seq = ++seqCounterRef.current;
      revokeSeqRef.current[itemId] = seq;
      setActionError(null);
      setRevokingItemIds((prev) => ({ ...prev, [itemId]: true }));
      try {
        await onRevokeOfflineCommand(rec.hostId, rec.cmdId);
        if (unmountedRef.current || revokeSeqRef.current[itemId] !== seq) return;
        setQueuedDecisionByItemId((prev) => {
          const next = { ...prev };
          delete next[itemId];
          return next;
        });
      } catch (err) {
        if (unmountedRef.current || revokeSeqRef.current[itemId] !== seq) return;
        setActionError({
          hostId: rec.hostId,
          error: isStructuredAppError(err)
            ? err
            : {
                code: 'RELAY_UNREACHABLE',
                hostId: rec.hostAlias,
                harness: null,
                summary: `撤回 ${rec.hostAlias} 离线排队决策失败，请检查连接后重试`,
                recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
              },
        });
      } finally {
        if (!unmountedRef.current && revokeSeqRef.current[itemId] === seq) {
          setRevokingItemIds((prev) => {
            const next = { ...prev };
            delete next[itemId];
            return next;
          });
        }
      }
    },
    [queuedDecisionByItemId, onRevokeOfflineCommand],
  );

  const renderInboxRow = useCallback(
    (item: UnifiedInboxItem) => {
      const meta = getInboxKindMeta(item.kind);
      const snap = snapshotsByHost[item.hostId];
      const isHostOffline = snap?.routeTier === 'offline' || snap?.phase === 'offline';
      const isIncompatible = snap?.phase === 'incompatible_major';
      const rowState = rowPendingById[item.itemId];
      const isBusy = Boolean(rowState);
      const queuedRec = queuedDecisionByItemId[item.itemId];
      const owningTask = (tasksByHost[item.hostId] ?? []).find((t) => t.taskId === item.taskId);
      const decisionDisabledReason = isIncompatible
        ? '宿主机主版本不兼容，请升级后再操作'
        : undefined;

      return (
        <article
          key={item.itemId}
          tabIndex={0}
          className={`cc-inbox-row${item.muted ? ' cc-inbox-row--muted' : ''}`}
          data-testid={`inbox-item-${item.itemId}`}
          data-host-id={item.hostId}
          data-kind={item.kind}
          data-muted={item.muted ? 'true' : 'false'}
          onKeyDown={(e) => {
            if (isMobile || isBusy || isIncompatible) return;
            if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
              e.preventDefault();
              void handleDecision(item, 'approve');
            }
          }}
        >
          <div className="cc-inbox-row-head">
            <div className="cc-inbox-row-badges">
              <Badge tone={isHostOffline ? 'neutral' : 'accent'}>
                <span className="cc-inbox-host-tag" translate="no">
                  <MiddleTruncate text={item.hostAlias} />
                </span>
              </Badge>
              <Badge tone={meta.tone}>{meta.label}</Badge>
              {isHostOffline ? (
                <Badge tone="warning" dot>
                  离线
                </Badge>
              ) : null}
              {item.muted ? (
                <Badge tone="neutral" data-testid={`inbox-item-muted-badge-${item.itemId}`}>
                  已静音
                </Badge>
              ) : null}
            </div>
            <span className="cc-inbox-waiting cc-tabular">
              等待 {formatWaitingDuration(item.createdAtMs, nowMs)}
            </span>
          </div>

          <div className="cc-inbox-row-body">
            <div className="cc-inbox-task-title" translate="no">
              <MiddleTruncate text={item.taskTitle} />
            </div>
            <p className="cc-inbox-summary">{item.summary}</p>
          </div>

          {rowState?.phase === 'inline' ? (
            <div
              className="cc-inbox-inline-status"
              role="status"
              data-testid={`inbox-item-inline-${item.itemId}`}
            >
              正在向 <span translate="no">{item.hostAlias}</span> 提交
              {rowState.action === 'approve' ? meta.approveActionVerb : meta.rejectActionVerb}…
            </div>
          ) : null}

          {rowState?.phase === 'stalled' ? (
            <div
              className="cc-inbox-stalled-bar"
              role="alert"
              data-testid={`inbox-item-stalled-${item.itemId}`}
            >
              <span>
                向 <span translate="no">{item.hostAlias}</span> 提交决策响应较慢（已等待 5s）
              </span>
              <div className="cc-inbox-stalled-actions">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => {
                    void handleDecision(item, rowState.action, true);
                  }}
                  data-testid={`inbox-item-stalled-queue-${item.itemId}`}
                >
                  转入离线密文信箱排队
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => handleCancelStalledRow(item.itemId)}
                  data-testid={`inbox-item-stalled-cancel-${item.itemId}`}
                >
                  取消并恢复
                </Button>
              </div>
            </div>
          ) : null}

          {queuedRec ? (
            <div
              className="cc-inbox-offline-chip"
              role="status"
              data-testid={`inbox-item-offline-queued-${item.itemId}`}
            >
              <span>
                <Badge tone="warning" dot>
                  离线排队
                </Badge>{' '}
                <span translate="no">{queuedRec.hostAlias}</span>{' '}
                当前离线，决策已加密暂存至该机离线信箱
              </span>
              <Button
                variant="secondary"
                size="sm"
                loading={Boolean(revokingItemIds[item.itemId])}
                loadingDelayMs={150}
                loadingLabel="正在撤回…"
                onClick={() => {
                  void handleRevokeQueuedDecision(item.itemId);
                }}
                data-testid={`inbox-item-offline-revoke-${item.itemId}`}
              >
                撤回
              </Button>
            </div>
          ) : null}

          <div className="cc-inbox-row-footer">
            <div className="cc-inbox-row-utils">
              <TaskMuteControl
                hostId={item.hostId}
                hostAlias={item.hostAlias}
                taskId={item.taskId}
                taskStatus={owningTask?.status ?? 'running'}
                mutedUntilMs={owningTask?.mutedUntilMs ?? (item.muted ? -1 : null)}
                isOffline={isHostOffline}
                isIncompatibleMajor={isIncompatible}
                offlineQueueItems={offlineQueueByHost[item.hostId] ?? []}
                onSetTaskMute={onSetTaskMute}
                onRevokeOfflineCommand={onRevokeOfflineCommand}
                onOpenOfflineQueue={
                  onOpenOfflineQueue ? () => onOpenOfflineQueue(item.hostId) : undefined
                }
                compact
                isMobile={isMobile}
                testIdPrefix={`inbox-mute-${item.itemId}`}
              />
              <Button
                variant="ghost"
                size={isMobile ? 'md' : 'sm'}
                onClick={() => {
                  if (!item.hostId || !item.projectId || !item.taskId) {
                    setActionError({
                      hostId: item.hostId,
                      error: {
                        code: 'INVALID_PROJECT_CONFIG',
                        hostId: item.hostAlias,
                        harness: null,
                        summary: '目标任务当前不可用或已被移除，请同步最新状态',
                        recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
                      },
                    });
                    return;
                  }
                  const jumped = onJumpToTask(item.hostId, item.projectId, item.taskId);
                  if (jumped === false) {
                    setActionError({
                      hostId: item.hostId,
                      error: {
                        code: 'INVALID_PROJECT_CONFIG',
                        hostId: item.hostAlias,
                        harness: null,
                        summary: '目标任务当前不可用或已被移除，请同步最新状态',
                        recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
                      },
                    });
                    return;
                  }
                  setActionError(null);
                  if (mode === 'modal') {
                    onClose();
                  }
                }}
                data-testid={`inbox-jump-${item.itemId}`}
              >
                跳转任务会话
              </Button>
            </div>

            {/* Strictly Reject-left / Approve-right (`ui-design-spec.md` §3.1 & `S-29` §4.1) */}
            <div className="cc-inbox-decision-group">
              <Button
                variant="secondary"
                size={isMobile ? 'md' : 'sm'}
                className={isMobile ? 'cc-inbox-mobile-decision-btn' : undefined}
                disabled={Boolean(decisionDisabledReason) || isBusy}
                disabledReason={decisionDisabledReason}
                loading={rowState?.action === 'reject' && rowState.phase !== 'stalled'}
                loadingDelayMs={DECISION_INLINE_DELAY_MS}
                loadingLabel="提交中…"
                onClick={() => {
                  void handleDecision(item, 'reject');
                }}
                data-testid={`inbox-reject-${item.itemId}`}
              >
                {meta.rejectLabel}
              </Button>
              <Button
                variant="primary"
                size={isMobile ? 'md' : 'sm'}
                className={isMobile ? 'cc-inbox-mobile-decision-btn' : undefined}
                disabled={Boolean(decisionDisabledReason) || isBusy}
                disabledReason={decisionDisabledReason}
                loading={rowState?.action === 'approve' && rowState.phase !== 'stalled'}
                loadingDelayMs={DECISION_INLINE_DELAY_MS}
                loadingLabel="提交中…"
                onClick={() => {
                  void handleDecision(item, 'approve');
                }}
                data-testid={`inbox-approve-${item.itemId}`}
              >
                <span className="cc-inbox-approve-inner">
                  <span>{meta.approveLabel}</span>
                  {!isMobile ? <Kbd keys={['Mod', 'Enter']} /> : null}
                </span>
              </Button>
            </div>
          </div>
        </article>
      );
    },
    [
      snapshotsByHost,
      rowPendingById,
      queuedDecisionByItemId,
      tasksByHost,
      nowMs,
      isMobile,
      revokingItemIds,
      offlineQueueByHost,
      onSetTaskMute,
      onRevokeOfflineCommand,
      onOpenOfflineQueue,
      onJumpToTask,
      mode,
      onClose,
      handleDecision,
      handleCancelStalledRow,
      handleRevokeQueuedDecision,
    ],
  );

  const inboxBody = (
    <div className="cc-inbox-content" data-testid="unified-inbox-content">
      <div className="cc-inbox-dnd-bar" data-testid="inbox-dnd-status-bar">
        <div className="cc-inbox-dnd-text">
          <Badge tone={dndSettings?.dndStartHhmm ? 'accent' : 'neutral'} dot>
            <span translate="no">{dndHostAlias}</span>
          </Badge>
          <span className="cc-inbox-dnd-summary" data-testid="inbox-dnd-summary-text">
            {formatGlobalDndSummary(dndSettings)}
          </span>
        </div>
        {dndHostId ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              if (mode === 'modal') onClose();
              onOpenDndSettings(dndHostId);
            }}
            data-testid="inbox-adjust-dnd-btn"
          >
            调整全局免打扰
          </Button>
        ) : null}
      </div>

      <div className="cc-inbox-filters" data-testid="inbox-filters">
        <div className="cc-inbox-filter-row" role="group" aria-label="按宿主机筛选">
          <Button
            variant={effectiveHostFilter === 'all' ? 'secondary' : 'ghost'}
            size="sm"
            aria-pressed={effectiveHostFilter === 'all'}
            onClick={() => setHostFilter('all')}
            data-testid="inbox-filter-host-all"
          >
            全部宿主机（<span className="cc-tabular">{totalUnmutedCount}</span>）
          </Button>
          {hosts.map((host) => {
            const count = unmutedByHost[host.hostId] ?? 0;
            const active = effectiveHostFilter === host.hostId;
            return (
              <Button
                key={host.hostId}
                variant={active ? 'secondary' : 'ghost'}
                size="sm"
                aria-pressed={active}
                onClick={() => setHostFilter(host.hostId)}
                data-testid={`inbox-filter-host-${host.hostId}`}
              >
                <span translate="no">{host.alias}</span>（
                <span className="cc-tabular">{count}</span>）
              </Button>
            );
          })}
        </div>

        <div className="cc-inbox-filter-row" role="group" aria-label="按待办类型与静音状态筛选">
          <Button
            variant={kindFilter === 'all' ? 'secondary' : 'ghost'}
            size="sm"
            aria-pressed={kindFilter === 'all'}
            onClick={() => setKindFilter('all')}
            data-testid="inbox-filter-kind-all"
          >
            全部类型
          </Button>
          {ALL_KINDS.map((kind) => {
            const meta = getInboxKindMeta(kind);
            const active = kindFilter === kind;
            return (
              <Button
                key={kind}
                variant={active ? 'secondary' : 'ghost'}
                size="sm"
                aria-pressed={active}
                onClick={() => setKindFilter(kind)}
                data-testid={`inbox-filter-kind-${kind}`}
              >
                {meta.label}
              </Button>
            );
          })}
          <Button
            variant={includeMuted ? 'secondary' : 'ghost'}
            size="sm"
            aria-pressed={includeMuted}
            onClick={() => setIncludeMuted((prev) => !prev)}
            data-testid="inbox-toggle-include-muted"
          >
            包含已静音任务
            {totalMutedCount > 0 ? (
              <>
                （<span className="cc-tabular">{totalMutedCount}</span>）
              </>
            ) : null}
          </Button>
        </div>
      </div>

      {remoteSyncNotice ? (
        <div
          className="cc-inbox-remote-notice"
          role="status"
          data-testid="inbox-remote-synced-banner"
        >
          <Badge tone="success" dot>
            实时同步
          </Badge>
          <span>{remoteSyncNotice}</span>
        </div>
      ) : null}

      {loadError ? (
        <ErrorBanner
          stacked
          summary={loadError.summary}
          hostLabel={loadError.hostId ?? undefined}
          recoveryLabel={loadError.recovery.label || '同步最新状态'}
          onRecover={() => {
            void onRefreshInbox();
          }}
          data-testid="inbox-load-error-banner"
        />
      ) : null}

      {actionError ? (
        <ErrorBanner
          stacked
          summary={actionError.error.summary}
          hostLabel={actionError.error.hostId ?? undefined}
          recoveryLabel={
            actionError.error.code === 'MAILBOX_QUOTA_EXCEEDED' &&
            onOpenOfflineQueue &&
            actionError.hostId
              ? '管理离线队列'
              : actionError.error.recovery.label || '同步最新状态'
          }
          onRecover={() => {
            if (
              actionError.error.code === 'MAILBOX_QUOTA_EXCEEDED' &&
              onOpenOfflineQueue &&
              actionError.hostId
            ) {
              const targetHostId = actionError.hostId;
              setActionError(null);
              onOpenOfflineQueue(targetHostId);
              return;
            }
            setActionError(null);
            void onRefreshInbox();
          }}
          data-testid="inbox-action-error-banner"
        />
      ) : null}

      {loading && items.length === 0 ? (
        <div className="cc-inbox-loading" role="status" data-testid="inbox-loading-state">
          正在聚合全部已配对宿主机的待办队列…
        </div>
      ) : visibleItems.length === 0 ? (
        hiddenMutedCount > 0 && !includeMuted ? (
          <EmptyState
            title="未静音待办已清零"
            description="当前仅有已静音任务的待办项；单任务静音仅抑制推送，绝不自动批准。"
            actionLabel={`显示 ${hiddenMutedCount} 条已静音待办`}
            onAction={() => setIncludeMuted(true)}
            data-testid="inbox-empty-muted-only"
          />
        ) : (
          <EmptyState
            title="全部宿主机待办已清零"
            description="全部宿主机待办已清零，所有运行中的任务当前无需人工干预"
            data-testid="inbox-empty-state"
          />
        )
      ) : visibleItems.length > INBOX_VIRTUALIZE_THRESHOLD ? (
        <div className="cc-inbox-virtual-wrap" data-testid="inbox-virtual-list-wrap">
          <VirtualList<UnifiedInboxItem>
            items={visibleItems}
            estimateItemHeight={isMobile ? 184 : 138}
            height={460}
            dynamicRowHeight
            getItemKey={(it) => it.itemId}
            renderItem={(it) => renderInboxRow(it)}
            className="cc-inbox-virtual-list"
            data-testid="inbox-virtual-list"
          />
        </div>
      ) : (
        <div className="cc-inbox-list" role="list" data-testid="inbox-list">
          {visibleItems.map((item) => (
            <div key={item.itemId} role="listitem" className="cc-inbox-list-item">
              {renderInboxRow(item)}
            </div>
          ))}
        </div>
      )}
    </div>
  );

  if (mode === 'embedded') {
    return (
      <section
        className="cc-inbox-embedded-shell"
        aria-label="统一待办收件箱"
        data-testid="unified-inbox-embedded"
      >
        <header className="cc-inbox-embedded-header">
          <h2 className="cc-inbox-embedded-title">统一待办收件箱</h2>
          <Badge tone={totalUnmutedCount > 0 ? 'warning' : 'success'} numeric>
            {totalUnmutedCount}
          </Badge>
        </header>
        {inboxBody}
      </section>
    );
  }

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="统一待办收件箱"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="medium"
      data-testid="unified-inbox-overlay"
    >
      {inboxBody}
    </ResponsiveOverlay>
  );
}
