import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  OptimizationDiffResultDto,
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
  TextField,
  VirtualList,
} from '../../design-system';
import {
  getDiffTierMeta,
  getSurfaceKindMeta,
  type OptimizationInboxProposal,
  type OptimizationSettledPeerNotice,
} from '../optimizer';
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

interface ProposalSubmissionState {
  action: 'approve' | 'discard';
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
  /** System 2 `review_ready` merge proposals aggregated across paired hosts (`S-42` §一/§四). */
  optimizationProposals?: readonly OptimizationInboxProposal[];
  settledOptimizationNotices?: readonly OptimizationSettledPeerNotice[];
  onDismissSettledOptimizationNotice?: (runId: string) => void;
  onApproveOptimizationProposal?: (
    hostId: string,
    projectId: string,
    runId: string,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onDiscardOptimizationProposal?: (
    hostId: string,
    projectId: string,
    runId: string,
    reason?: string,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onLoadOptimizationDiff?: (hostId: string, runId: string) => Promise<OptimizationDiffResultDto>;
  onOpenOptimizerConsole?: (hostId: string, projectId: string, runId: string) => void;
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
  optimizationProposals = [],
  settledOptimizationNotices = [],
  onDismissSettledOptimizationNotice,
  onApproveOptimizationProposal,
  onDiscardOptimizationProposal,
  onLoadOptimizationDiff,
  onOpenOptimizerConsole,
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
  const [proposalPendingById, setProposalPendingById] = useState<
    Record<string, ProposalSubmissionState>
  >({});
  const [queuedProposalByRunId, setQueuedProposalByRunId] = useState<
    Record<string, { hostId: string; hostAlias: string; cmdId: string; action: 'approve' | 'discard' }>
  >({});
  const [revokingProposalRunIds, setRevokingProposalRunIds] = useState<Record<string, boolean>>({});
  const [proposalDiffById, setProposalDiffById] = useState<
    Record<string, OptimizationDiffResultDto | 'loading'>
  >({});
  const [proposalExpandedDiffIds, setProposalExpandedDiffIds] = useState<Record<string, boolean>>(
    {},
  );
  const [proposalDiscardReasonById, setProposalDiscardReasonById] = useState<
    Record<string, string>
  >({});
  const [localPeerSettledNotices, setLocalPeerSettledNotices] = useState<
    OptimizationSettledPeerNotice[]
  >([]);
  const localProposalDecidedIdsRef = useRef<Set<string>>(new Set());
  const prevProposalsMapRef = useRef<Map<string, OptimizationInboxProposal>>(new Map());
  const proposalSeqRef = useRef<Record<string, number>>({});
  const proposalRevokeSeqRef = useRef<Record<string, number>>({});
  const proposalTimersRef = useRef<
    Record<string, { inline: number | null; stalled: number | null }>
  >({});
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

  const clearProposalTimers = useCallback((runId: string) => {
    const timers = proposalTimersRef.current[runId];
    if (!timers) return;
    if (timers.inline !== null) window.clearTimeout(timers.inline);
    if (timers.stalled !== null) window.clearTimeout(timers.stalled);
    delete proposalTimersRef.current[runId];
  }, []);

  const clearAllPendingRows = useCallback(() => {
    seqCounterRef.current += 1;
    rowSeqRef.current = {};
    revokeSeqRef.current = {};
    proposalSeqRef.current = {};
    proposalRevokeSeqRef.current = {};
    for (const itemId of Object.keys(rowTimersRef.current)) {
      clearRowTimers(itemId);
    }
    for (const runId of Object.keys(proposalTimersRef.current)) {
      clearProposalTimers(runId);
    }
    localResolvedIdsRef.current.clear();
  }, [clearRowTimers, clearProposalTimers]);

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
      setProposalPendingById({});
      setRevokingProposalRunIds({});
      setProposalExpandedDiffIds({});
      setLocalPeerSettledNotices([]);
      localProposalDecidedIdsRef.current.clear();
      prevProposalsMapRef.current = new Map();
    }
  }, [mode, open, clearAllPendingRows]);

  // Multi-device race detection for `review_ready` optimization proposals (`S-42` §4.2):
  // If a previously visible proposal disappears without local action and parent didn't pass an explicit notice,
  // smoothly transition to a read-only settled notice (<100ms, zero ErrorBanner).
  useEffect(() => {
    const isVisible = mode === 'embedded' || open;
    if (!isVisible) {
      prevProposalsMapRef.current = new Map();
      return;
    }
    const prevMap = prevProposalsMapRef.current;
    const nextMap = new Map<string, OptimizationInboxProposal>();
    for (const prop of optimizationProposals) {
      nextMap.set(prop.run.runId, prop);
    }
    const removedRunIds: string[] = [];
    if (prevMap.size > 0) {
      const newlyVanished: OptimizationSettledPeerNotice[] = [];
      for (const [runId, prevProp] of prevMap.entries()) {
        if (nextMap.has(runId)) continue;
        removedRunIds.push(runId);
        clearProposalTimers(runId);
        delete proposalSeqRef.current[runId];
        delete proposalRevokeSeqRef.current[runId];
        if (localProposalDecidedIdsRef.current.has(runId)) {
          localProposalDecidedIdsRef.current.delete(runId);
          continue;
        }
        if (settledOptimizationNotices.some((n) => n.runId === runId)) {
          continue;
        }
        newlyVanished.push({
          runId,
          hostId: prevProp.hostId,
          hostAlias: prevProp.hostAlias,
          projectName: prevProp.projectName,
          nodeKey: prevProp.run.nodeKey,
          disposition: 'merged',
          actorLabel: '其他设备',
          settledAtMs: Date.now(),
        });
      }
      if (newlyVanished.length > 0) {
        setLocalPeerSettledNotices((prev) => {
          const existingIds = new Set(prev.map((n) => n.runId));
          return [...newlyVanished.filter((n) => !existingIds.has(n.runId)), ...prev].slice(0, 6);
        });
      }
    }
    if (removedRunIds.length > 0) {
      setProposalPendingById((prev) => {
        let changed = false;
        const next = { ...prev };
        for (const id of removedRunIds) {
          if (id in next) {
            delete next[id];
            changed = true;
          }
        }
        return changed ? next : prev;
      });
    }
    prevProposalsMapRef.current = nextMap;
  }, [open, mode, optimizationProposals, settledOptimizationNotices, clearProposalTimers]);

  const visibleProposals = useMemo(() => {
    if (kindFilter !== 'all') return [];
    if (hostFilter === 'all') return [...optimizationProposals];
    return optimizationProposals.filter((p) => p.hostId === hostFilter);
  }, [optimizationProposals, hostFilter, kindFilter]);

  const combinedSettledNotices = useMemo(() => {
    const seen = new Set<string>();
    const out: OptimizationSettledPeerNotice[] = [];
    for (const n of [...settledOptimizationNotices, ...localPeerSettledNotices]) {
      if (seen.has(n.runId)) continue;
      if (hostFilter !== 'all' && n.hostId !== hostFilter) continue;
      seen.add(n.runId);
      out.push(n);
    }
    return out;
  }, [settledOptimizationNotices, localPeerSettledNotices, hostFilter]);

  const handleToggleProposalDiff = useCallback(
    async (proposal: OptimizationInboxProposal) => {
      const runId = proposal.run.runId;
      const nextExpanded = !proposalExpandedDiffIds[runId];
      setProposalExpandedDiffIds((prev) => ({ ...prev, [runId]: nextExpanded }));
      if (nextExpanded && !proposalDiffById[runId] && onLoadOptimizationDiff) {
        setProposalDiffById((prev) => ({ ...prev, [runId]: 'loading' }));
        try {
          const res = await onLoadOptimizationDiff(proposal.hostId, runId);
          if (!unmountedRef.current) {
            setProposalDiffById((prev) => ({ ...prev, [runId]: res }));
          }
        } catch (err) {
          if (!unmountedRef.current) {
            setProposalDiffById((prev) => {
              const next = { ...prev };
              delete next[runId];
              return next;
            });
            setActionError({
              error: isStructuredAppError(err)
                ? err
                : {
                    code: 'INTERNAL_ERROR',
                    hostId: proposal.hostAlias,
                    harness: null,
                    summary: '拉取三级离线 Diff 失败，请重试',
                    recovery: { kind: 'retry_operation', label: '重试' },
                  },
              hostId: proposal.hostId,
            });
          }
        }
      }
    },
    [proposalExpandedDiffIds, proposalDiffById, onLoadOptimizationDiff],
  );

  const handleCancelStalledProposal = useCallback(
    (runId: string) => {
      clearProposalTimers(runId);
      proposalSeqRef.current[runId] = (proposalSeqRef.current[runId] ?? 0) + 1;
      localProposalDecidedIdsRef.current.delete(runId);
      setProposalPendingById((prev) => {
        if (!(runId in prev)) return prev;
        const next = { ...prev };
        delete next[runId];
        return next;
      });
    },
    [clearProposalTimers],
  );

  const handleProposalAction = useCallback(
    async (
      proposal: OptimizationInboxProposal,
      action: 'approve' | 'discard',
      preferOfflineMailbox = false,
    ) => {
      const runId = proposal.run.runId;
      const existing = proposalPendingById[runId];
      if (existing && !preferOfflineMailbox) return;
      const handler =
        action === 'approve' ? onApproveOptimizationProposal : onDiscardOptimizationProposal;
      if (!handler) return;

      clearProposalTimers(runId);
      const seq = ++seqCounterRef.current;
      proposalSeqRef.current[runId] = seq;
      setProposalPendingById((prev) => ({
        ...prev,
        [runId]: { action, phase: 'silent', seq },
      }));
      setActionError(null);
      if (!preferOfflineMailbox) {
        localProposalDecidedIdsRef.current.add(runId);
      }

      const inlineTimer = window.setTimeout(() => {
        if (unmountedRef.current || proposalSeqRef.current[runId] !== seq) return;
        setProposalPendingById((prev) =>
          prev[runId]?.seq === seq ? { ...prev, [runId]: { action, phase: 'inline', seq } } : prev,
        );
      }, 150);

      const stalledTimer = window.setTimeout(() => {
        if (unmountedRef.current || proposalSeqRef.current[runId] !== seq) return;
        setProposalPendingById((prev) =>
          prev[runId]?.seq === seq
            ? { ...prev, [runId]: { action, phase: 'stalled', seq } }
            : prev,
        );
      }, 5_000);

      proposalTimersRef.current[runId] = { inline: inlineTimer, stalled: stalledTimer };

      try {
        const ack =
          action === 'approve'
            ? await onApproveOptimizationProposal?.(proposal.hostId, proposal.projectId, runId, {
                preferOfflineMailbox,
              })
            : await onDiscardOptimizationProposal?.(
                proposal.hostId,
                proposal.projectId,
                runId,
                proposalDiscardReasonById[runId]?.trim() || undefined,
                { preferOfflineMailbox },
              );
        if (unmountedRef.current || proposalSeqRef.current[runId] !== seq) return;
        clearProposalTimers(runId);
        setProposalPendingById((prev) => {
          const next = { ...prev };
          delete next[runId];
          return next;
        });
        if (ack?.queuedOffline) {
          localProposalDecidedIdsRef.current.delete(runId);
          setQueuedProposalByRunId((prev) => ({
            ...prev,
            [runId]: {
              hostId: proposal.hostId,
              hostAlias: proposal.hostAlias,
              cmdId: ack.clientCmdId,
              action,
            },
          }));
        }
      } catch (err) {
        if (unmountedRef.current || proposalSeqRef.current[runId] !== seq) return;
        clearProposalTimers(runId);
        localProposalDecidedIdsRef.current.delete(runId);
        setProposalPendingById((prev) => {
          const next = { ...prev };
          delete next[runId];
          return next;
        });
        setActionError({
          error: isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: proposal.hostAlias,
                harness: null,
                summary:
                  action === 'approve'
                    ? '批准合入自优化提案失败，请重试'
                    : '丢弃自优化提案失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
          hostId: proposal.hostId,
        });
      }
    },
    [
      proposalPendingById,
      clearProposalTimers,
      onApproveOptimizationProposal,
      onDiscardOptimizationProposal,
      proposalDiscardReasonById,
    ],
  );

  const handleRevokeQueuedProposal = useCallback(
    async (runId: string) => {
      const rec = queuedProposalByRunId[runId];
      if (!rec) return;
      const seq = ++seqCounterRef.current;
      proposalRevokeSeqRef.current[runId] = seq;
      setRevokingProposalRunIds((prev) => ({ ...prev, [runId]: true }));
      setActionError(null);
      try {
        await onRevokeOfflineCommand(rec.hostId, rec.cmdId);
        if (unmountedRef.current || proposalRevokeSeqRef.current[runId] !== seq) return;
        setQueuedProposalByRunId((prev) => {
          const next = { ...prev };
          delete next[runId];
          return next;
        });
      } catch (err) {
        if (unmountedRef.current || proposalRevokeSeqRef.current[runId] !== seq) return;
        setActionError({
          error: isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: rec.hostAlias,
                harness: null,
                summary: '撤回离线排队的自优化决策失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
          hostId: rec.hostId,
        });
      } finally {
        if (!unmountedRef.current && proposalRevokeSeqRef.current[runId] === seq) {
          setRevokingProposalRunIds((prev) => {
            const next = { ...prev };
            delete next[runId];
            return next;
          });
        }
      }
    },
    [queuedProposalByRunId, onRevokeOfflineCommand],
  );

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
    setQueuedProposalByRunId((prev) => {
      let changed = false;
      const next: Record<
        string,
        { hostId: string; hostAlias: string; cmdId: string; action: 'approve' | 'discard' }
      > = {};
      for (const [runId, rec] of Object.entries(prev)) {
        const hostQueue = offlineQueueByHost[rec.hostId] ?? [];
        if (hostQueue.some((q) => q.clientCmdId === rec.cmdId)) {
          next[runId] = rec;
        } else {
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [offlineQueueByHost]);

  const unmutedByHost = useMemo(() => {
    const base = countUnmutedInboxItemsByHost(items);
    const next: Record<string, number> = { ...base };
    for (const p of optimizationProposals) {
      next[p.hostId] = (next[p.hostId] ?? 0) + 1;
    }
    return next;
  }, [items, optimizationProposals]);
  const totalUnmutedItemsOnly = useMemo(
    () => items.filter((item) => !item.muted).length,
    [items],
  );
  const totalUnmutedCount = totalUnmutedItemsOnly + optimizationProposals.length;
  const totalMutedCount = items.length - totalUnmutedItemsOnly;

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

      {combinedSettledNotices.length > 0 ? (
        <div className="cc-inbox-proposals-section" data-testid="inbox-settled-proposals-section">
          {combinedSettledNotices.map((notice) => (
            <div
              key={notice.runId}
              className="cc-inbox-proposal-settled"
              role="status"
              data-testid={`inbox-proposal-settled-${notice.runId}`}
            >
              <div className="cc-inbox-row-badges">
                <Badge tone="success">已由其他设备处置</Badge>
                <Badge tone="neutral">{notice.hostAlias}</Badge>
                <span translate="no">{notice.nodeKey}</span>
              </div>
              <span>
                {notice.disposition === 'discarded'
                  ? `已由 ${notice.actorLabel} 丢弃提案（${notice.projectName}）`
                  : `已由 ${notice.actorLabel} 批准合入（${notice.projectName}）`}
              </span>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setLocalPeerSettledNotices((prev) =>
                    prev.filter((n) => n.runId !== notice.runId),
                  );
                  onDismissSettledOptimizationNotice?.(notice.runId);
                }}
              >
                知道了
              </Button>
            </div>
          ))}
        </div>
      ) : null}

      {visibleProposals.length > 0 ? (
        <div
          className="cc-inbox-proposals-section"
          role="region"
          aria-label="System 2 自优化合入提案"
          data-testid="inbox-optimization-proposals"
        >
          {visibleProposals.map((proposal) => {
            const { run } = proposal;
            const surfaceMeta = getSurfaceKindMeta(run.surfaceKind);
            const proposalState = proposalPendingById[run.runId];
            const queuedProposalRec = queuedProposalByRunId[run.runId];
            const expandedDiff = Boolean(proposalExpandedDiffIds[run.runId]);
            const diffEntry = proposalDiffById[run.runId];
            const gatesPassed = run.gateEvaluation?.allPassed ?? true;
            const passedRolesCount = run.roleReceipts.filter((r) => r.status === 'passed').length;

            return (
              <article
                key={run.runId}
                className="cc-inbox-proposal-card"
                data-testid={`inbox-proposal-card-${run.runId}`}
              >
                <div className="cc-inbox-row-head">
                  <div className="cc-inbox-row-badges">
                    <Badge tone="warning">自优化合入提案</Badge>
                    <Badge tone="neutral">{proposal.hostAlias}</Badge>
                    <Badge tone={surfaceMeta.tone}>{surfaceMeta.label}</Badge>
                    <Badge tone={gatesPassed ? 'success' : 'danger'}>
                      {gatesPassed ? '四重门禁绿灯' : '门禁待确认'}
                    </Badge>
                  </div>
                  <span className="cc-inbox-waiting">
                    6 角色回执 <span className="cc-tabular">{passedRolesCount}/6</span> ·{' '}
                    {proposal.projectName}
                  </span>
                </div>

                <div className="cc-inbox-row-body">
                  <div className="cc-inbox-task-title">
                    切片 <code translate="no">{run.nodeKey}</code>
                    {run.worktreeBranch ? (
                      <>
                        {' '}
                        · <MiddleTruncate text={run.worktreeBranch} />
                      </>
                    ) : null}
                  </div>
                  <p className="cc-inbox-summary">
                    涉及 <span className="cc-tabular">{run.touchedPaths.length}</span> 个受控文件
                    {run.gateEvaluation ? (
                      <>
                        {' '}
                        · 净变更{' '}
                        <span className="cc-tabular">
                          {run.gateEvaluation.netProdLoc >= 0
                            ? `+${run.gateEvaluation.netProdLoc}`
                            : run.gateEvaluation.netProdLoc}
                        </span>{' '}
                        行
                      </>
                    ) : null}
                    {run.claimedFindingIds.length > 0 ? (
                      <>
                        {' '}
                        · 合入后自动结项{' '}
                        <span className="cc-tabular">{run.claimedFindingIds.length}</span>{' '}
                        条问题池条目
                      </>
                    ) : null}
                  </p>
                </div>

                {proposalState?.phase === 'inline' ? (
                  <div
                    className="cc-inbox-inline-status"
                    role="status"
                    data-testid={`inbox-proposal-inline-${run.runId}`}
                  >
                    正在向 <span translate="no">{proposal.hostAlias}</span> 提交
                    {proposalState.action === 'approve' ? '批准合入提案' : '丢弃并回写负向反馈'}…
                  </div>
                ) : null}

                {proposalState?.phase === 'stalled' ? (
                  <div
                    className="cc-inbox-stalled-bar"
                    role="alert"
                    data-testid={`inbox-proposal-stalled-${run.runId}`}
                  >
                    <span>
                      向 <span translate="no">{proposal.hostAlias}</span> 提交提案决策响应较慢（已等待
                      5s）
                    </span>
                    <div className="cc-inbox-stalled-actions">
                      <Button
                        variant="primary"
                        size="sm"
                        onClick={() => {
                          void handleProposalAction(proposal, proposalState.action, true);
                        }}
                        data-testid={`inbox-proposal-stalled-queue-${run.runId}`}
                      >
                        转入离线密文信箱排队
                      </Button>
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => handleCancelStalledProposal(run.runId)}
                        data-testid={`inbox-proposal-stalled-cancel-${run.runId}`}
                      >
                        取消并恢复
                      </Button>
                    </div>
                  </div>
                ) : null}

                {queuedProposalRec ? (
                  <div
                    className="cc-inbox-offline-chip"
                    role="status"
                    data-testid={`inbox-proposal-offline-queued-${run.runId}`}
                  >
                    <span>
                      <Badge tone="warning" dot>
                        离线排队
                      </Badge>{' '}
                      <span translate="no">{queuedProposalRec.hostAlias}</span>{' '}
                      当前离线，
                      {queuedProposalRec.action === 'approve' ? '合入批准' : '丢弃反馈'}
                      决策已加密暂存至该机离线信箱
                    </span>
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={Boolean(revokingProposalRunIds[run.runId])}
                      loadingDelayMs={150}
                      loadingLabel="正在撤回…"
                      onClick={() => {
                        void handleRevokeQueuedProposal(run.runId);
                      }}
                      data-testid={`inbox-proposal-offline-revoke-${run.runId}`}
                    >
                      撤回
                    </Button>
                  </div>
                ) : null}

                <div className="cc-inbox-proposal-meta-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      void handleToggleProposalDiff(proposal);
                    }}
                    data-testid={`inbox-proposal-diff-toggle-${run.runId}`}
                  >
                    {expandedDiff ? '收起三级 Diff' : '查看三级 Diff'}
                  </Button>
                  {onOpenOptimizerConsole ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() =>
                        onOpenOptimizerConsole(proposal.hostId, proposal.projectId, run.runId)
                      }
                      data-testid={`inbox-proposal-open-console-${run.runId}`}
                    >
                      在自优化控制台审阅
                    </Button>
                  ) : null}
                </div>

                {expandedDiff ? (
                  <div
                    className="cc-inbox-proposal-diff-preview"
                    translate="no"
                    data-testid={`inbox-proposal-diff-body-${run.runId}`}
                  >
                    {diffEntry === 'loading' ? (
                      <span>正在加载三级离线 Diff…</span>
                    ) : diffEntry ? (
                      <>
                        <div className="cc-inbox-row-badges cc-inbox-proposal-diff-badges">
                          <Badge tone={getDiffTierMeta(diffEntry.tier).tone}>
                            {getDiffTierMeta(diffEntry.tier).label}
                          </Badge>
                        </div>
                        <pre className="cc-inbox-proposal-diff-pre">
                          {diffEntry.unifiedDiff || '暂无 Diff 摘要'}
                        </pre>
                      </>
                    ) : (
                      <span>暂无可用 Diff 快照</span>
                    )}
                  </div>
                ) : null}

                <TextField
                  label="丢弃负向反馈（可选）"
                  value={proposalDiscardReasonById[run.runId] ?? ''}
                  onChange={(val) =>
                    setProposalDiscardReasonById((prev) => ({ ...prev, [run.runId]: val }))
                  }
                  placeholder="丢弃时将此反馈写入 System 1 记忆底座"
                  data-testid={`inbox-proposal-discard-reason-${run.runId}`}
                />

                <div
                  className={`cc-inbox-proposal-cta-row${isMobile ? ' cc-inbox-proposal-cta-row--mobile' : ''}`}
                  data-testid={`inbox-proposal-actions-${run.runId}`}
                >
                  {/* S-42 §4.1: Discard on left, Approve Merge on right; >= 48px on iOS */}
                  <Button
                    variant="danger"
                    size="md"
                    disabled={Boolean(proposalState) || Boolean(queuedProposalRec)}
                    armToConfirm={{
                      armedLabel: '确认丢弃？',
                      timeoutMs: 3_000,
                    }}
                    onClick={() => {
                      void handleProposalAction(proposal, 'discard');
                    }}
                    data-testid={`inbox-proposal-discard-${run.runId}`}
                  >
                    丢弃并写负向反馈
                  </Button>
                  <Button
                    variant="primary"
                    size="md"
                    disabled={Boolean(proposalState) || Boolean(queuedProposalRec)}
                    armToConfirm={{
                      armedLabel: '确认批准合入？',
                      timeoutMs: 3_000,
                    }}
                    onClick={() => {
                      void handleProposalAction(proposal, 'approve');
                    }}
                    data-testid={`inbox-proposal-approve-${run.runId}`}
                  >
                    一键批准合入
                  </Button>
                </div>
              </article>
            );
          })}
        </div>
      ) : null}

      {loading && items.length === 0 && visibleProposals.length === 0 ? (
        <div className="cc-inbox-loading" role="status" data-testid="inbox-loading-state">
          正在聚合全部已配对宿主机的待办队列…
        </div>
      ) : visibleItems.length === 0 &&
        visibleProposals.length === 0 &&
        combinedSettledNotices.length === 0 ? (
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
