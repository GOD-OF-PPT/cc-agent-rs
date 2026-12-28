import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  HarnessKind,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  ProjectSummary,
  QuotaSnapshotDto,
  TaskDetail,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  VirtualList,
} from '../../design-system';
import { formatCompactRouteTierLabel, formatRttUs } from '../connection/routeFormatting';
import { DEFAULT_QUOTA_WARNING_PCT, effectiveQuotaUsagePct } from '../quota';
import { getHarnessDisplayName, getTaskStatusMeta } from '../tasks/taskValidation';
import {
  GLOBAL_KANBAN_COLUMNS,
  KANBAN_COLUMN_VIRTUALIZE_THRESHOLD,
  formatKanbanRelativeTime,
  projectGlobalKanbanColumns,
  type KanbanCardItem,
  type KanbanColumnKey,
  type KanbanFilterState,
} from './kanbanModel';
import './Kanban.css';

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

const HARNESS_FILTERS: ReadonlyArray<{ value: HarnessKind | 'all'; label: string }> = [
  { value: 'all', label: '全部执行器' },
  { value: 'claude', label: 'Claude' },
  { value: 'codex', label: 'Codex' },
  { value: 'agy', label: 'AGY' },
  { value: 'droid', label: 'Droid' },
];

function harnessBadgeTone(harness: HarnessKind): 'claude' | 'codex' | 'agy' | 'droid' {
  return harness;
}

function isAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

interface PendingArchiveState {
  hostId: string;
  hostAlias: string;
  projectId: string;
  taskId: string;
  archive: boolean;
  phase: 'silent' | 'inline' | 'stalled';
}

interface OfflineArchiveNotice {
  hostId: string;
  hostAlias: string;
  taskId: string;
  clientCmdId: string;
}

export interface GlobalKanbanViewProps {
  hosts: readonly HostSummary[];
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot | undefined>>;
  projectsByHost: Readonly<Record<string, readonly ProjectSummary[] | undefined>>;
  tasksByHost: Readonly<Record<string, readonly TaskDetail[] | undefined>>;
  offlineQueueByHost?: Readonly<Record<string, readonly OfflineQueueItem[] | undefined>>;
  quotasByHost?: Readonly<Record<string, readonly QuotaSnapshotDto[] | undefined>>;
  settingsByHost?: Readonly<Record<string, EffectiveSettings | null | undefined>>;
  isMobile?: boolean;
  onJumpToTask: (hostId: string, projectId: string, taskId: string) => boolean | void;
  onArchiveTask: (
    hostId: string,
    taskId: string,
    archive: boolean,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCommand: (hostId: string, clientCmdId: string) => Promise<void>;
  onOpenGlobalQuotaDashboard: () => void;
  onOpenWorktreeGc: (hostId?: string) => void;
  onOpenOfflineQueue?: (hostId: string) => void;
}

export const GlobalKanbanView = memo(function GlobalKanbanView({
  hosts,
  snapshotsByHost,
  projectsByHost,
  tasksByHost,
  offlineQueueByHost = {},
  quotasByHost = {},
  settingsByHost = {},
  isMobile = false,
  onJumpToTask,
  onArchiveTask,
  onRevokeOfflineCommand,
  onOpenGlobalQuotaDashboard,
  onOpenWorktreeGc,
  onOpenOfflineQueue,
}: GlobalKanbanViewProps) {
  const [filter, setFilter] = useState<KanbanFilterState>({
    hostId: 'all',
    projectKey: 'all',
    harness: 'all',
    showArchived: false,
  });
  const [mobileColumnKey, setMobileColumnKey] = useState<KanbanColumnKey>('running');
  const [pendingArchive, setPendingArchive] = useState<PendingArchiveState | null>(null);
  const [offlineNotice, setOfflineNotice] = useState<OfflineArchiveNotice | null>(null);
  const [jumpNotice, setJumpNotice] = useState<string | null>(null);
  const [revokingCmdId, setRevokingCmdId] = useState<string | null>(null);
  const [actionError, setActionError] = useState<{
    hostId: string;
    hostAlias: string;
    taskId: string;
    projectId: string;
    error: AppError;
  } | null>(null);

  const archiveSeqRef = useRef(0);
  const revokeSeqRef = useRef(0);
  const unmountedRef = useRef(false);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);

  const clearArchiveTimers = useCallback(() => {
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
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      archiveSeqRef.current += 1;
      revokeSeqRef.current += 1;
      clearArchiveTimers();
    };
  }, [clearArchiveTimers]);

  // Auto-fallback to `'all'` if the filtered host is detached (`S-30` multi-host lifecycle safety)
  const effectiveHostFilter = useMemo(() => {
    if (filter.hostId === 'all') return 'all';
    return hosts.some((h) => h.hostId === filter.hostId) ? filter.hostId : 'all';
  }, [filter.hostId, hosts]);

  const effectiveFilter = useMemo<KanbanFilterState>(
    () => ({
      ...filter,
      hostId: effectiveHostFilter,
    }),
    [filter, effectiveHostFilter],
  );

  const projection = useMemo(
    () =>
      projectGlobalKanbanColumns({
        hosts,
        snapshotsByHost,
        projectsByHost,
        tasksByHost,
        filter: effectiveFilter,
      }),
    [hosts, snapshotsByHost, projectsByHost, tasksByHost, effectiveFilter],
  );

  const effectiveProjectFilter = useMemo(() => {
    if (filter.projectKey === 'all') return 'all';
    return projection.projectOptions.some((p) => p.key === filter.projectKey)
      ? filter.projectKey
      : 'all';
  }, [filter.projectKey, projection.projectOptions]);

  // Clear stale offline notice if the queued item has already drained or been revoked externally
  useEffect(() => {
    if (!offlineNotice) return;
    const hostQueue = offlineQueueByHost[offlineNotice.hostId];
    if (hostQueue && !hostQueue.some((q) => q.clientCmdId === offlineNotice.clientCmdId)) {
      setOfflineNotice(null);
    }
  }, [offlineNotice, offlineQueueByHost]);

  const executeArchive = useCallback(
    async (
      target: { hostId: string; hostAlias: string; projectId: string; taskId: string },
      archive: boolean,
      preferOfflineMailbox = false,
    ) => {
      const seq = ++archiveSeqRef.current;
      clearArchiveTimers();
      setActionError(null);
      setJumpNotice(null);
      setPendingArchive({
        hostId: target.hostId,
        hostAlias: target.hostAlias,
        projectId: target.projectId,
        taskId: target.taskId,
        archive,
        phase: 'silent',
      });

      inlineTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && archiveSeqRef.current === seq) {
          setPendingArchive((prev) => (prev ? { ...prev, phase: 'inline' } : null));
        }
      }, INLINE_PHASE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && archiveSeqRef.current === seq) {
          setPendingArchive((prev) => (prev ? { ...prev, phase: 'stalled' } : null));
        }
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const res = await onArchiveTask(target.hostId, target.taskId, archive, {
          preferOfflineMailbox,
        });
        if (unmountedRef.current || archiveSeqRef.current !== seq) return;
        clearArchiveTimers();
        setPendingArchive(null);
        if (res.queuedOffline) {
          setOfflineNotice({
            hostId: target.hostId,
            hostAlias: target.hostAlias,
            taskId: target.taskId,
            clientCmdId: res.clientCmdId,
          });
        } else {
          setOfflineNotice(null);
        }
      } catch (err) {
        if (unmountedRef.current || archiveSeqRef.current !== seq) return;
        clearArchiveTimers();
        setPendingArchive(null);
        const appErr: AppError = isAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              summary: '更新任务归档状态失败，请稍后重试',
              hostId: target.hostAlias,
              harness: null,
              recovery: { kind: 'retry_operation', label: '重试操作' },
            };
        setActionError({
          hostId: target.hostId,
          hostAlias: target.hostAlias,
          taskId: target.taskId,
          projectId: target.projectId,
          error: appErr,
        });
      }
    },
    [clearArchiveTimers, onArchiveTask],
  );

  const handleCancelStalledArchive = useCallback(() => {
    archiveSeqRef.current += 1;
    clearArchiveTimers();
    setPendingArchive(null);
  }, [clearArchiveTimers]);

  const handleRevokeOfflineArchive = useCallback(async () => {
    if (!offlineNotice) return;
    const notice = offlineNotice;
    const seq = ++revokeSeqRef.current;
    setRevokingCmdId(notice.clientCmdId);
    setActionError(null);
    try {
      await onRevokeOfflineCommand(notice.hostId, notice.clientCmdId);
      if (unmountedRef.current || revokeSeqRef.current !== seq) return;
      setOfflineNotice(null);
    } catch (err) {
      if (unmountedRef.current || revokeSeqRef.current !== seq) return;
      const appErr: AppError = isAppError(err)
        ? err
        : {
            code: 'INTERNAL_ERROR',
            summary: '撤回离线归档指令失败，请刷新离线队列确认',
            hostId: notice.hostAlias,
            harness: null,
            recovery: { kind: 'manage_offline_queue', label: '管理离线队列' },
          };
      setActionError({
        hostId: notice.hostId,
        hostAlias: notice.hostAlias,
        taskId: notice.taskId,
        projectId: '',
        error: appErr,
      });
    } finally {
      if (!unmountedRef.current && revokeSeqRef.current === seq) {
        setRevokingCmdId(null);
      }
    }
  }, [offlineNotice, onRevokeOfflineCommand]);

  const handleResetFilters = useCallback(() => {
    setFilter({
      hostId: 'all',
      projectKey: 'all',
      harness: 'all',
      showArchived: false,
    });
  }, []);

  const handleJumpCard = useCallback(
    (card: KanbanCardItem) => {
      setJumpNotice(null);
      const ok = onJumpToTask(card.hostId, card.projectId, card.task.taskId);
      if (ok === false) {
        setJumpNotice(`任务「${card.task.title}」或其所属宿主机当前不可用，请刷新后再试`);
      }
    },
    [onJumpToTask],
  );

  const renderKanbanCard = useCallback(
    (card: KanbanCardItem) => {
      const statusMeta = getTaskStatusMeta(card.task.status);
      const branchText = card.task.branchName ?? card.task.baseBranch ?? 'main';
      const isArchivingThis =
        pendingArchive !== null &&
        pendingArchive.hostId === card.hostId &&
        pendingArchive.taskId === card.task.taskId;
      const nextArchive = !card.archived;
      return (
        <article
          key={card.key}
          className={`cc-kanban-card${card.archived ? ' cc-kanban-card--archived' : ''}`}
          data-testid={`kanban-card-${card.hostId}-${card.task.taskId}`}
        >
          <Button
            variant="ghost"
            size="sm"
            className="cc-kanban-card-jump-btn"
            onClick={() => handleJumpCard(card)}
            data-testid={`kanban-card-jump-${card.hostId}-${card.task.taskId}`}
          >
            <span className="cc-kanban-card-inner">
              <span className="cc-kanban-card-meta-top">
                <span className="cc-kanban-card-badges">
                  <Badge tone={card.hostOnline ? 'neutral' : 'warning'} dot>
                    <span translate="no">{card.hostAlias}</span>
                  </Badge>
                  {!card.hostOnline ? <Badge tone="warning">离线缓存</Badge> : null}
                  {card.archived ? (
                    <Badge
                      tone="neutral"
                      data-testid={`kanban-card-archived-badge-${card.task.taskId}`}
                    >
                      已归档
                    </Badge>
                  ) : null}
                </span>
                <span className="cc-kanban-card-time cc-tabular">
                  {formatKanbanRelativeTime(card.task.updatedAtMs)}
                </span>
              </span>

              <span className="cc-kanban-card-title">
                <MiddleTruncate text={card.task.title} />
              </span>

              <span className="cc-kanban-card-project-row">
                <span className="cc-kanban-card-mono" translate="no">
                  <MiddleTruncate text={card.projectName} />
                </span>
                <span aria-hidden="true">·</span>
                <span className="cc-kanban-card-mono" translate="no">
                  <MiddleTruncate text={branchText} />
                </span>
              </span>
            </span>
          </Button>

          <div className="cc-kanban-card-footer">
            <div className="cc-kanban-card-executor">
              <Badge tone={harnessBadgeTone(card.task.defaultTriple.harness)} dot>
                <span translate="no">{getHarnessDisplayName(card.task.defaultTriple.harness)}</span>
              </Badge>
              <Badge tone={statusMeta.tone}>{statusMeta.label}</Badge>
            </div>

            {card.archivable ? (
              <Button
                variant="secondary"
                size="sm"
                loading={isArchivingThis && pendingArchive.phase !== 'stalled'}
                loadingDelayMs={INLINE_PHASE_DELAY_MS}
                loadingLabel="正在更新任务归档状态…"
                disabled={pendingArchive !== null}
                onClick={() => {
                  void executeArchive(
                    {
                      hostId: card.hostId,
                      hostAlias: card.hostAlias,
                      projectId: card.projectId,
                      taskId: card.task.taskId,
                    },
                    nextArchive,
                    false,
                  );
                }}
                data-testid={`kanban-card-archive-${card.hostId}-${card.task.taskId}`}
              >
                {card.archived ? '取消归档' : '归档'}
              </Button>
            ) : null}
          </div>
        </article>
      );
    },
    [executeArchive, handleJumpCard, pendingArchive],
  );

  const activeMobileColumn = useMemo(
    () =>
      projection.columns.find((c) => c.def.key === mobileColumnKey) ?? projection.columns[0] ?? null,
    [mobileColumnKey, projection.columns],
  );

  const selectedGcHostId = effectiveHostFilter !== 'all' ? effectiveHostFilter : undefined;

  const telemetrySummary = useMemo(() => {
    let onlineHosts = 0;
    let directHosts = 0;
    let offlineQueuedTotal = 0;
    for (const host of hosts) {
      const snap = snapshotsByHost[host.hostId];
      const online = snap
        ? snap.routeTier !== 'offline' && snap.phase !== 'offline'
        : host.online;
      if (online) {
        onlineHosts += 1;
        if (
          !snap ||
          snap.routeTier === 'tier0_ipc' ||
          snap.routeTier === 'tier1_lan_quic' ||
          snap.routeTier === 'tier2_p2p_quic'
        ) {
          directHosts += 1;
        }
      }
      offlineQueuedTotal += offlineQueueByHost[host.hostId]?.length ?? 0;
    }
    const directPct = onlineHosts > 0 ? Math.round((directHosts / onlineHosts) * 100) : 0;

    const nowMs = Date.now();
    const quotaCards: Array<{
      key: string;
      title: string;
      utilizationPct: number;
      warnPct: number;
      harness: HarnessKind;
    }> = [];
    for (const host of hosts) {
      const hostQuotas = quotasByHost[host.hostId] ?? [];
      const warnPct = settingsByHost[host.hostId]?.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT;
      for (const q of hostQuotas) {
        const pct = effectiveQuotaUsagePct(q, nowMs);
        quotaCards.push({
          key: `${host.hostId}:${q.harness}:${q.channelId}`,
          title: `${host.alias} · ${getHarnessDisplayName(q.harness)}`,
          utilizationPct: Math.max(0, Math.min(100, Math.round(pct * 10) / 10)),
          warnPct,
          harness: q.harness,
        });
      }
    }
    quotaCards.sort((a, b) => b.utilizationPct - a.utilizationPct);

    return {
      onlineHosts,
      totalHosts: hosts.length,
      directPct,
      offlineQueuedTotal,
      quotaCards: quotaCards.slice(0, 3),
    };
  }, [hosts, offlineQueueByHost, quotasByHost, settingsByHost, snapshotsByHost]);

  return (
    <section
      className="cc-kanban-root"
      aria-label="跨宿主机 7 列全局看板"
      data-testid="global-kanban-view"
    >
      {!isMobile ? (
        <div
          className="cc-kanban-telemetry-strip"
          aria-label="多机连线与额度遥测概览"
          data-testid="kanban-telemetry-strip"
        >
          <div className="cc-kanban-telemetry-card">
            <div className="cc-kanban-telemetry-head">
              <span className="cc-kanban-telemetry-label">多机连接与密文信箱</span>
              <Badge tone={telemetrySummary.onlineHosts > 0 ? 'success' : 'warning'} dot numeric>
                {`${telemetrySummary.onlineHosts}/${telemetrySummary.totalHosts} 在线`}
              </Badge>
            </div>
            <div className="cc-kanban-telemetry-value cc-tabular">
              {`直连率 ${telemetrySummary.directPct}%`}
            </div>
            <div className="cc-kanban-telemetry-sub cc-tabular">
              {`密文离线信箱待同步 ${telemetrySummary.offlineQueuedTotal} 条 · 零 VPS 数据库`}
            </div>
          </div>

          {telemetrySummary.quotaCards.length > 0 ? (
            telemetrySummary.quotaCards.map((card) => {
              const isDanger = card.utilizationPct >= 95;
              const isWarn = !isDanger && card.utilizationPct >= card.warnPct;
              const fillMod = isDanger
                ? ' cc-kanban-quota-fill--danger'
                : isWarn
                  ? ' cc-kanban-quota-fill--warning'
                  : '';
              return (
                <Button
                  key={card.key}
                  variant="ghost"
                  size="sm"
                  className="cc-kanban-telemetry-card cc-kanban-telemetry-card--interactive"
                  onClick={onOpenGlobalQuotaDashboard}
                >
                  <span className="cc-kanban-telemetry-card-inner">
                    <span className="cc-kanban-telemetry-head">
                      <span className="cc-kanban-telemetry-label" translate="no">
                        {card.title}
                      </span>
                      <Badge
                        tone={isDanger ? 'danger' : isWarn ? 'warning' : 'success'}
                        numeric
                      >
                        {isDanger ? '接近耗尽' : isWarn ? '预警' : '健康'}
                      </Badge>
                    </span>
                    <span className="cc-kanban-telemetry-value cc-tabular">
                      {`${card.utilizationPct.toFixed(1)}%`}
                    </span>
                    <span className="cc-kanban-quota-track" aria-hidden="true">
                      <span
                        className={`cc-kanban-quota-fill${fillMod}`}
                        style={{ transform: `scaleX(${Math.max(0.03, card.utilizationPct / 100)})` }}
                      />
                    </span>
                  </span>
                </Button>
              );
            })
          ) : (
            <Button
              variant="ghost"
              size="sm"
              className="cc-kanban-telemetry-card cc-kanban-telemetry-card--interactive"
              onClick={onOpenGlobalQuotaDashboard}
            >
              <span className="cc-kanban-telemetry-card-inner">
                <span className="cc-kanban-telemetry-head">
                  <span className="cc-kanban-telemetry-label">等价模型互通额度大盘</span>
                  <Badge tone="neutral">待探针上报</Badge>
                </span>
                <span className="cc-kanban-telemetry-sub">
                  点击查看 Claude / Codex / Antigravity / Droid 实时订阅额度与安全点回切配置
                </span>
              </span>
            </Button>
          )}
        </div>
      ) : null}
      <div className="cc-kanban-toolbar">
        <div className="cc-kanban-toolbar-top">
          <div className="cc-kanban-heading-group">
            <h2 className="cc-kanban-title">全局看板</h2>
            <Badge tone="neutral" numeric data-testid="kanban-visible-count">
              {projection.totalVisibleCards}
            </Badge>
            {projection.totalArchivedCount > 0 ? (
              <Badge tone="neutral" numeric data-testid="kanban-archived-total-badge">
                {`已归档 ${projection.totalArchivedCount}`}
              </Badge>
            ) : null}
          </div>

          <div className="cc-kanban-toolbar-actions">
            <Button
              variant="secondary"
              size="sm"
              role="switch"
              aria-checked={filter.showArchived}
              className={`cc-tabular${filter.showArchived ? ' cc-kanban-pill--active' : ''}`}
              onClick={() => setFilter((prev) => ({ ...prev, showArchived: !prev.showArchived }))}
              data-testid="kanban-toggle-show-archived"
            >
              {`显示已归档（${projection.totalArchivedCount}）`}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={onOpenGlobalQuotaDashboard}
              data-testid="kanban-open-quota-dashboard-btn"
            >
              全局额度大盘
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => onOpenWorktreeGc(selectedGcHostId)}
              data-testid="kanban-open-worktree-gc-btn"
            >
              归档与空间治理
            </Button>
          </div>
        </div>

        <div className="cc-kanban-filters-row">
          {!isMobile && hosts.length > 1 ? (
            <div className="cc-kanban-filter-group" role="radiogroup" aria-label="按宿主机筛选">
              <span className="cc-kanban-filter-label">宿主机</span>
              <Button
                variant="ghost"
                size="sm"
                role="radio"
                aria-checked={effectiveHostFilter === 'all'}
                className={effectiveHostFilter === 'all' ? 'cc-kanban-pill--active' : undefined}
                onClick={() =>
                  setFilter((prev) => ({ ...prev, hostId: 'all', projectKey: 'all' }))
                }
                data-testid="kanban-filter-host-all"
              >
                全部宿主机
              </Button>
              {hosts.map((host) => {
                const snap = snapshotsByHost[host.hostId];
                const online = snap
                  ? snap.routeTier !== 'offline' && snap.phase !== 'offline'
                  : host.online;
                const active = effectiveHostFilter === host.hostId;
                return (
                  <Button
                    key={host.hostId}
                    variant="ghost"
                    size="sm"
                    role="radio"
                    aria-checked={active}
                    className={active ? 'cc-kanban-pill--active' : undefined}
                    onClick={() =>
                      setFilter((prev) => ({ ...prev, hostId: host.hostId, projectKey: 'all' }))
                    }
                    data-testid={`kanban-filter-host-${host.hostId}`}
                  >
                    <span translate="no">{host.alias}</span>
                    {!online ? '（离线缓存）' : ''}
                  </Button>
                );
              })}
            </div>
          ) : null}

          {projection.projectOptions.length > 1 ? (
            <div className="cc-kanban-filter-group" role="radiogroup" aria-label="按项目筛选">
              <span className="cc-kanban-filter-label">项目</span>
              <Button
                variant="ghost"
                size="sm"
                role="radio"
                aria-checked={effectiveProjectFilter === 'all'}
                className={effectiveProjectFilter === 'all' ? 'cc-kanban-pill--active' : undefined}
                onClick={() => setFilter((prev) => ({ ...prev, projectKey: 'all' }))}
                data-testid="kanban-filter-project-all"
              >
                全部项目
              </Button>
              {projection.projectOptions.map((opt) => {
                const active = effectiveProjectFilter === opt.key;
                return (
                  <Button
                    key={opt.key}
                    variant="ghost"
                    size="sm"
                    role="radio"
                    aria-checked={active}
                    className={active ? 'cc-kanban-pill--active' : undefined}
                    onClick={() => setFilter((prev) => ({ ...prev, projectKey: opt.key }))}
                    data-testid={`kanban-filter-project-${opt.projectId}`}
                  >
                    <span translate="no">{opt.projectName}</span>
                  </Button>
                );
              })}
            </div>
          ) : null}

          <div className="cc-kanban-filter-group" role="radiogroup" aria-label="按执行器筛选">
            <span className="cc-kanban-filter-label">执行器</span>
            {HARNESS_FILTERS.map((opt) => {
              const active = filter.harness === opt.value;
              return (
                <Button
                  key={opt.value}
                  variant="ghost"
                  size="sm"
                  role="radio"
                  aria-checked={active}
                  className={active ? 'cc-kanban-pill--active' : undefined}
                  onClick={() => setFilter((prev) => ({ ...prev, harness: opt.value }))}
                  data-testid={`kanban-filter-harness-${opt.value}`}
                >
                  <span translate={opt.value === 'all' ? undefined : 'no'}>{opt.label}</span>
                </Button>
              );
            })}
          </div>
        </div>
      </div>

      {isMobile ? (
        <div
          className="cc-kanban-mobile-hosts"
          role="radiogroup"
          aria-label="移动端宿主机在线卡"
          data-testid="kanban-mobile-hosts-strip"
        >
          <Button
            variant="ghost"
            size="sm"
            role="radio"
            aria-checked={effectiveHostFilter === 'all'}
            className={`cc-kanban-mobile-host-card${
              effectiveHostFilter === 'all' ? ' cc-kanban-mobile-host-card--active' : ''
            }`}
            onClick={() => setFilter((prev) => ({ ...prev, hostId: 'all', projectKey: 'all' }))}
            data-testid="kanban-mobile-host-all"
          >
            <span className="cc-kanban-mobile-host-inner">
              <span className="cc-kanban-mobile-host-name">全部宿主机</span>
              <span className="cc-kanban-mobile-host-meta cc-tabular">{`${hosts.length} 台已配对`}</span>
            </span>
          </Button>
          {hosts.map((host) => {
            const snap = snapshotsByHost[host.hostId];
            const online = snap
              ? snap.routeTier !== 'offline' && snap.phase !== 'offline'
              : host.online;
            const tierLabel = snap ? formatCompactRouteTierLabel(snap.routeTier) : online ? '在线' : '离线';
            const rttLabel = snap ? formatRttUs(snap.rttUs) : null;
            const active = effectiveHostFilter === host.hostId;
            return (
              <Button
                key={host.hostId}
                variant="ghost"
                size="sm"
                role="radio"
                aria-checked={active}
                className={`cc-kanban-mobile-host-card${
                  active ? ' cc-kanban-mobile-host-card--active' : ''
                }`}
                onClick={() =>
                  setFilter((prev) => ({ ...prev, hostId: host.hostId, projectKey: 'all' }))
                }
                data-testid={`kanban-mobile-host-${host.hostId}`}
              >
                <span className="cc-kanban-mobile-host-inner">
                  <span className="cc-kanban-mobile-host-name" translate="no">
                    {host.alias}
                  </span>
                  <span className="cc-kanban-mobile-host-meta cc-tabular">
                    {online ? `${tierLabel}${rttLabel ? ` · ${rttLabel}` : ''}` : '离线缓存'}
                  </span>
                </span>
              </Button>
            );
          })}
        </div>
      ) : null}

      {pendingArchive?.phase === 'stalled' || offlineNotice || jumpNotice || actionError ? (
        <div className="cc-kanban-notices">
          {jumpNotice ? (
            <div
              className="cc-kanban-status-banner cc-kanban-status-banner--offline"
              role="status"
              data-testid="kanban-jump-unavailable-banner"
            >
              <span>{jumpNotice}</span>
              <Button variant="ghost" size="sm" onClick={() => setJumpNotice(null)}>
                知道了
              </Button>
            </div>
          ) : null}

          {pendingArchive?.phase === 'stalled' ? (
            <div
              className="cc-kanban-status-banner"
              role="alert"
              data-testid="kanban-archive-stalled-banner"
            >
              <span>正在更新任务归档状态（已超过 5 s），可转入离线信箱或取消等待</span>
              <div className="cc-kanban-status-banner-actions">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => {
                    void executeArchive(
                      {
                        hostId: pendingArchive.hostId,
                        hostAlias: pendingArchive.hostAlias,
                        projectId: pendingArchive.projectId,
                        taskId: pendingArchive.taskId,
                      },
                      pendingArchive.archive,
                      true,
                    );
                  }}
                  data-testid="kanban-archive-stalled-queue-offline"
                >
                  转入离线信箱
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleCancelStalledArchive}
                  data-testid="kanban-archive-stalled-cancel"
                >
                  取消等待
                </Button>
              </div>
            </div>
          ) : null}

          {offlineNotice ? (
            <div
              className="cc-kanban-status-banner cc-kanban-status-banner--offline"
              role="status"
              data-testid="kanban-archive-offline-queued-banner"
            >
              <span>{`${offlineNotice.hostAlias} 当前离线，任务归档指令已加密暂存至离线信箱`}</span>
              <div className="cc-kanban-status-banner-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  loading={revokingCmdId === offlineNotice.clientCmdId}
                  loadingDelayMs={INLINE_PHASE_DELAY_MS}
                  loadingLabel="正在撤回…"
                  disabled={revokingCmdId !== null}
                  onClick={() => {
                    void handleRevokeOfflineArchive();
                  }}
                  data-testid="kanban-archive-offline-revoke-btn"
                >
                  撤回
                </Button>
              </div>
            </div>
          ) : null}

          {actionError ? (
            <ErrorBanner
              stacked
              summary={actionError.error.summary}
              hostLabel={actionError.hostAlias}
              recoveryLabel={
                actionError.error.code === 'MAILBOX_QUOTA_EXCEEDED'
                  ? '管理离线队列'
                  : actionError.error.code === 'TASK_NOT_TERMINAL_FOR_ARCHIVE'
                    ? '跳转任务会话'
                    : actionError.error.recovery.label || '关闭提示'
              }
              onRecover={() => {
                if (actionError.error.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue) {
                  onOpenOfflineQueue(actionError.hostId);
                } else if (
                  actionError.error.code === 'TASK_NOT_TERMINAL_FOR_ARCHIVE' &&
                  actionError.projectId
                ) {
                  onJumpToTask(actionError.hostId, actionError.projectId, actionError.taskId);
                }
                setActionError(null);
              }}
              data-testid="kanban-action-error-banner"
            />
          ) : null}
        </div>
      ) : null}

      {projection.totalVisibleCards === 0 ? (
        <div className="cc-kanban-empty-wrap">
          <EmptyState
            title="当前筛选条件下暂无任务"
            description={
              projection.totalArchivedCount > 0 && !filter.showArchived
                ? `当前隐藏了 ${projection.totalArchivedCount} 个已归档历史任务，可点击「显示已归档」查阅或放宽筛选条件。`
                : '请放宽宿主机、项目或执行器筛选条件，或在会话流中新建任务。'
            }
            actionLabel="重置筛选条件"
            onAction={handleResetFilters}
            data-testid="kanban-empty-state"
          />
        </div>
      ) : isMobile ? (
        <>
          <div
            className="cc-kanban-mobile-status-strip"
            role="tablist"
            aria-label="7 列任务状态过滤"
            data-testid="kanban-mobile-status-strip"
          >
            {projection.columns.map((col) => {
              const selected = col.def.key === activeMobileColumn?.def.key;
              return (
                <Button
                  key={col.def.key}
                  variant={selected ? 'primary' : 'secondary'}
                  size="sm"
                  role="tab"
                  aria-selected={selected}
                  className="cc-kanban-mobile-status-pill"
                  onClick={() => setMobileColumnKey(col.def.key)}
                  data-testid={`kanban-mobile-status-pill-${col.def.key}`}
                >
                  <span>{`${col.def.indexLabel} ${col.def.shortLabel}`}</span>
                  <span className="cc-tabular">{` (${col.cards.length})`}</span>
                </Button>
              );
            })}
          </div>

          <div
            className="cc-kanban-mobile-list"
            role="tabpanel"
            aria-label={activeMobileColumn?.def.title ?? '任务列'}
            data-testid={`kanban-mobile-col-${activeMobileColumn?.def.key ?? 'running'}`}
          >
            {activeMobileColumn && activeMobileColumn.cards.length > 0 ? (
              activeMobileColumn.cards.length > KANBAN_COLUMN_VIRTUALIZE_THRESHOLD ? (
                <VirtualList
                  items={activeMobileColumn.cards}
                  estimateItemHeight={132}
                  height={480}
                  dynamicRowHeight
                  getItemKey={(item) => item.key}
                  renderItem={(item) => renderKanbanCard(item)}
                  data-testid={`kanban-col-virtual-${activeMobileColumn.def.key}`}
                />
              ) : (
                activeMobileColumn.cards.map((card) => renderKanbanCard(card))
              )
            ) : (
              <div className="cc-kanban-column-empty">该状态列暂无任务</div>
            )}
          </div>
        </>
      ) : (
        <div
          className="cc-kanban-board-scroll"
          role="region"
          aria-label="7 列任务看板区域"
          data-testid="global-kanban-board"
        >
          {projection.columns.map((col) => {
            const useVirtual = col.cards.length > KANBAN_COLUMN_VIRTUALIZE_THRESHOLD;
            return (
              <div
                key={col.def.key}
                className="cc-kanban-column"
                data-testid={`kanban-col-${col.def.key}`}
              >
                <div className="cc-kanban-column-head">
                  <div className="cc-kanban-column-title-wrap">
                    <span className="cc-kanban-column-index">{col.def.indexLabel}</span>
                    <span className="cc-kanban-column-title">{col.def.title}</span>
                  </div>
                  <Badge
                    tone={col.cards.length > 0 ? col.def.tone : 'neutral'}
                    numeric
                    data-testid={`kanban-col-count-${col.def.key}`}
                  >
                    {col.cards.length}
                  </Badge>
                </div>

                {col.cards.length === 0 ? (
                  <div className="cc-kanban-column-body">
                    <div className="cc-kanban-column-empty">暂无任务</div>
                  </div>
                ) : useVirtual ? (
                  <div className="cc-kanban-column-virtual">
                    <VirtualList
                      items={col.cards}
                      estimateItemHeight={132}
                      height={600}
                      dynamicRowHeight
                      getItemKey={(item) => item.key}
                      renderItem={(item) => renderKanbanCard(item)}
                      data-testid={`kanban-col-virtual-${col.def.key}`}
                    />
                  </div>
                ) : (
                  <div className="cc-kanban-column-body">
                    {col.cards.map((card) => renderKanbanCard(card))}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
});

export { GLOBAL_KANBAN_COLUMNS };
