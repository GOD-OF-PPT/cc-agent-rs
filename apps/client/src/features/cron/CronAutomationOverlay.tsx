import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  CronJobSummary,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  OfflineQueueItem,
  ProjectSummary,
  TaskDetail,
  TeamTemplateDto,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  Skeleton,
  VirtualList,
} from '../../design-system';
import {
  buildCronEditorDraft,
  CronJobEditorOverlay,
  type CronEditorDraft,
} from './CronJobEditorOverlay';
import {
  formatCronFullTimestamp,
  formatCronTimestamp,
  formatMissedPolicyLabel,
  formatTriggerKindBadge,
  formatWorkModeLabel,
  getMissedPolicyTone,
  sortCronJobsForDisplay,
} from './cronValidation';
import './Cron.css';

export interface CronAutomationOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  projects: readonly ProjectSummary[];
  tasks: readonly TaskDetail[];
  teamTemplates: readonly TeamTemplateDto[];
  effectiveSettings: EffectiveSettings | null;
  doctorReport: HostDoctorReport | null;
  cronJobs: readonly CronJobSummary[];
  cronJobsLoading: boolean;
  offlineQueueItems: readonly OfflineQueueItem[];
  onRefreshCronJobs: (projectId?: string) => Promise<void>;
  onRevokeOfflineCommand: (clientCmdId: string) => Promise<unknown>;
  onJumpToTask: (projectId: string, taskId: string) => boolean;
}

type RowActionKind = 'toggle' | 'trigger' | 'delete';
type ActionPhase = 'silent' | 'inline' | 'stalled';

interface ActiveRowAction {
  cronId: string;
  kind: RowActionKind;
  phase: ActionPhase;
  targetEnabled?: boolean;
  initialEnabled?: boolean;
  seq: number;
}

type FailedPanelAction =
  | { kind: 'reload' }
  | { kind: 'toggle'; cronId: string; enabled: boolean }
  | { kind: 'trigger'; cronId: string }
  | { kind: 'delete'; cronId: string }
  | { kind: 'revoke_offline'; clientCmdId: string };

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;
const VIRTUAL_LIST_THRESHOLD = 50;

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function isCronOfflineQueueItem(item: OfflineQueueItem): boolean {
  return (
    item.summaryLabel.includes('本地定时任务') ||
    item.summaryLabel.includes('定时任务')
  );
}

function stageCopyForRowAction(kind: RowActionKind): string {
  switch (kind) {
    case 'toggle':
      return '正在更新定时任务启停状态…';
    case 'trigger':
      return '正在宿主机派生定时试跑任务…';
    case 'delete':
      return '正在删除本地定时任务…';
  }
}

export function CronAutomationOverlay({
  open,
  onClose,
  host,
  snapshot,
  projects,
  tasks,
  teamTemplates,
  effectiveSettings,
  doctorReport,
  cronJobs,
  cronJobsLoading,
  offlineQueueItems,
  onRefreshCronJobs,
  onRevokeOfflineCommand,
  onJumpToTask,
}: CronAutomationOverlayProps) {
  const bridge = useClientBridge();
  const hostId = host?.hostId ?? null;
  const hostAlias = host?.alias ?? snapshot?.hostAlias ?? '宿主机';

  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingCronId, setEditingCronId] = useState<string | null>(null);
  const [restoredDraft, setRestoredDraft] = useState<CronEditorDraft | null>(null);
  const [panelError, setPanelError] = useState<AppError | null>(null);
  const [lastFailedAction, setLastFailedAction] = useState<FailedPanelAction | null>(null);
  const [softNotice, setSoftNotice] = useState<string | null>(null);
  const [trialSuccessNotice, setTrialSuccessNotice] = useState<{
    cronId: string;
    projectId: string;
    taskId: string;
  } | null>(null);
  const [activeRowAction, setActiveRowAction] = useState<ActiveRowAction | null>(null);
  const [revokingIds, setRevokingIds] = useState<ReadonlySet<string>>(() => new Set());

  // User-toggled history expansion state (`userToggled = true`, immune to CronJobsUpdated / CronJobFired collapse)
  const [expandedHistoryMap, setExpandedHistoryMap] = useState<Record<string, boolean>>({});
  const offlineDraftsByCmdIdRef = useRef<
    Map<string, { draft: CronEditorDraft; targetCronId: string | null }>
  >(new Map());
  const actionSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);
  const pendingTrialRef = useRef<{ cronId: string; prevTopRunId: string | null } | null>(null);

  const clearActionTimers = useCallback(() => {
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
  }, []);

  useEffect(
    () => () => {
      actionSeqRef.current += 1;
      clearActionTimers();
    },
    [clearActionTimers],
  );

  // Refresh list on open without wiping cached jobs (`< 2 ms` cached render)
  useEffect(() => {
    if (!open) {
      setTrialSuccessNotice(null);
      return;
    }
    if (!hostId) return;
    setPanelError(null);
    setSoftNotice(null);
    void onRefreshCronJobs(selectedProjectId ?? undefined).catch((err: unknown) => {
      setLastFailedAction({ kind: 'reload' });
      setPanelError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              hostId: hostAlias,
              harness: null,
              summary: '读取宿主机本地定时任务列表失败，已保留本地缓存',
              recovery: { kind: 'refresh_cron_jobs', label: '重试读取' },
            },
      );
    });
  }, [open, hostId, hostAlias, selectedProjectId, onRefreshCronJobs]);

  // Reset selectedProjectId if the project was removed
  useEffect(() => {
    if (selectedProjectId && !projects.some((p) => p.projectId === selectedProjectId)) {
      setSelectedProjectId(null);
    }
  }, [selectedProjectId, projects]);

  const sortedJobs = useMemo(() => sortCronJobsForDisplay(cronJobs), [cronJobs]);
  const filteredJobs = useMemo(
    () =>
      selectedProjectId
        ? sortedJobs.filter((j) => j.projectId === selectedProjectId)
        : sortedJobs,
    [sortedJobs, selectedProjectId],
  );

  const projectById = useMemo(() => {
    const map = new Map<string, ProjectSummary>();
    for (const p of projects) {
      map.set(p.projectId, p);
    }
    return map;
  }, [projects]);

  const cronOfflineItems = useMemo(
    () => offlineQueueItems.filter(isCronOfflineQueueItem),
    [offlineQueueItems],
  );

  const editingJob = useMemo(
    () => (editingCronId ? cronJobs.find((j) => j.cronId === editingCronId) ?? null : null),
    [cronJobs, editingCronId],
  );

  // CS-07 multi-device convergence: clear in-flight row action when authoritative state converges
  useEffect(() => {
    if (!activeRowAction) return;
    const match = cronJobs.find((j) => j.cronId === activeRowAction.cronId);
    if (activeRowAction.kind === 'delete' && !match) {
      actionSeqRef.current += 1;
      clearActionTimers();
      setActiveRowAction(null);
      return;
    }
    if (
      activeRowAction.kind === 'toggle' &&
      match &&
      activeRowAction.targetEnabled !== undefined &&
      activeRowAction.initialEnabled !== activeRowAction.targetEnabled &&
      match.enabled === activeRowAction.targetEnabled
    ) {
      actionSeqRef.current += 1;
      clearActionTimers();
      setActiveRowAction(null);
    }
  }, [cronJobs, activeRowAction, clearActionTimers]);

  // Detect newly fired trial run (strictly newer runId than prior top run) for `[跳转任务会话]` CTA
  useEffect(() => {
    const pending = pendingTrialRef.current;
    if (!pending) return;
    const match = cronJobs.find((j) => j.cronId === pending.cronId);
    const latestRun = match?.payload.recentRuns[0];
    if (match && latestRun && latestRun.runId !== pending.prevTopRunId) {
      pendingTrialRef.current = null;
      setTrialSuccessNotice({
        cronId: match.cronId,
        projectId: match.projectId,
        taskId: latestRun.taskId,
      });
      setExpandedHistoryMap((prev) =>
        match.cronId in prev ? prev : { ...prev, [match.cronId]: true },
      );
    }
  }, [cronJobs]);

  const beginRowAction = useCallback(
    (
      cronId: string,
      kind: RowActionKind,
      meta?: { targetEnabled?: boolean; initialEnabled?: boolean },
    ): number => {
      const seq = ++actionSeqRef.current;
      clearActionTimers();
      setPanelError(null);
      setSoftNotice(null);
      setActiveRowAction({
        cronId,
        kind,
        phase: 'silent',
        targetEnabled: meta?.targetEnabled,
        initialEnabled: meta?.initialEnabled,
        seq,
      });
      inlineTimerRef.current = window.setTimeout(() => {
        setActiveRowAction((prev) =>
          prev && prev.seq === seq ? { ...prev, phase: 'inline' } : prev,
        );
      }, INLINE_PHASE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        setActiveRowAction((prev) =>
          prev && prev.seq === seq ? { ...prev, phase: 'stalled' } : prev,
        );
      }, STALLED_ESCAPE_DELAY_MS);
      return seq;
    },
    [clearActionTimers],
  );

  const finishRowAction = useCallback(
    (seq: number) => {
      if (actionSeqRef.current !== seq) return;
      clearActionTimers();
      setActiveRowAction(null);
    },
    [clearActionTimers],
  );

  const handleToggleEnabled = useCallback(
    async (job: CronJobSummary, nextEnabled: boolean, preferOfflineMailbox = false) => {
      if (!hostId) return;
      const seq = beginRowAction(job.cronId, 'toggle', {
        targetEnabled: nextEnabled,
        initialEnabled: job.enabled,
      });
      try {
        await bridge.sendCommand(
          hostId,
          {
            type: 'set_cron_job_enabled',
            cron_id: job.cronId,
            enabled: nextEnabled,
          },
          preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
        );
        finishRowAction(seq);
      } catch (err) {
        finishRowAction(seq);
        setLastFailedAction({ kind: 'toggle', cronId: job.cronId, enabled: nextEnabled });
        setPanelError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '更新定时任务启停状态失败，已回滚原状态',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        );
      }
    },
    [hostId, hostAlias, bridge, beginRowAction, finishRowAction],
  );

  const handleTriggerNow = useCallback(
    async (job: CronJobSummary, preferOfflineMailbox = false) => {
      if (!hostId) return;
      const seq = beginRowAction(job.cronId, 'trigger');
      pendingTrialRef.current = {
        cronId: job.cronId,
        prevTopRunId: job.payload.recentRuns[0]?.runId ?? null,
      };
      try {
        const res = await bridge.sendCommand(
          hostId,
          {
            type: 'trigger_cron_now',
            cron_id: job.cronId,
          },
          preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
        );
        finishRowAction(seq);
        if (res.queuedOffline) {
          pendingTrialRef.current = null;
        }
      } catch (err) {
        pendingTrialRef.current = null;
        finishRowAction(seq);
        setLastFailedAction({ kind: 'trigger', cronId: job.cronId });
        setPanelError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '立即试跑定时任务失败，列表未受影响',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        );
      }
    },
    [hostId, hostAlias, bridge, beginRowAction, finishRowAction],
  );

  const handleDeleteJob = useCallback(
    async (job: CronJobSummary, preferOfflineMailbox = false) => {
      if (!hostId) return;
      const seq = beginRowAction(job.cronId, 'delete');
      try {
        await bridge.sendCommand(
          hostId,
          {
            type: 'delete_cron_job',
            cron_id: job.cronId,
          },
          preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
        );
        finishRowAction(seq);
        if (trialSuccessNotice?.cronId === job.cronId) {
          setTrialSuccessNotice(null);
        }
      } catch (err) {
        finishRowAction(seq);
        setLastFailedAction({ kind: 'delete', cronId: job.cronId });
        setPanelError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '删除本地定时任务失败，已保留原任务规则',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        );
      }
    },
    [hostId, hostAlias, bridge, beginRowAction, finishRowAction, trialSuccessNotice],
  );

  const handleRevokeOffline = useCallback(
    async (clientCmdId: string) => {
      setPanelError(null);
      setRevokingIds((prev) => new Set(prev).add(clientCmdId));
      try {
        const outcome = await onRevokeOfflineCommand(clientCmdId);
        if (outcome === 'failed') {
          setLastFailedAction({ kind: 'revoke_offline', clientCmdId });
          setPanelError({
            code: 'INTERNAL_ERROR',
            hostId: hostAlias,
            harness: null,
            summary: '撤回离线定时任务指令失败，请稍后重试',
            recovery: { kind: 'retry_operation', label: '重试操作' },
          });
          return;
        }
        if (outcome === 'already_consumed') {
          offlineDraftsByCmdIdRef.current.delete(clientCmdId);
          setSoftNotice('宿主机已上线接收执行该定时任务指令，无需撤回');
          return;
        }
        const savedEntry = offlineDraftsByCmdIdRef.current.get(clientCmdId);
        if (savedEntry) {
          offlineDraftsByCmdIdRef.current.delete(clientCmdId);
          setEditingCronId(savedEntry.targetCronId);
          setRestoredDraft(savedEntry.draft);
          setEditorOpen(true);
        }
      } catch (err) {
        setLastFailedAction({ kind: 'revoke_offline', clientCmdId });
        setPanelError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '撤回离线定时任务指令失败，请稍后重试',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        );
      } finally {
        setRevokingIds((prev) => {
          const next = new Set(prev);
          next.delete(clientCmdId);
          return next;
        });
      }
    },
    [onRevokeOfflineCommand, hostAlias],
  );

  const refreshListWithErrorSurface = useCallback(async () => {
    try {
      await onRefreshCronJobs(selectedProjectId ?? undefined);
    } catch (refreshErr) {
      setLastFailedAction({ kind: 'reload' });
      setPanelError(
        isStructuredAppError(refreshErr)
          ? refreshErr
          : {
              code: 'INTERNAL_ERROR',
              hostId: hostAlias,
              harness: null,
              summary: '读取宿主机本地定时任务列表失败，已保留本地缓存',
              recovery: { kind: 'refresh_cron_jobs', label: '重试读取' },
            },
      );
    }
  }, [onRefreshCronJobs, selectedProjectId, hostAlias]);

  const handleRecoverPanelError = useCallback(() => {
    const err = panelError;
    const failed = lastFailedAction;
    setPanelError(null);
    if (
      err?.code === 'CRON_JOB_NOT_FOUND' ||
      err?.recovery.kind === 'refresh_cron_jobs' ||
      err?.recovery.kind === 'sync_latest_events' ||
      !failed ||
      failed.kind === 'reload'
    ) {
      void refreshListWithErrorSurface();
      return;
    }
    if (failed.kind === 'revoke_offline') {
      void handleRevokeOffline(failed.clientCmdId);
      return;
    }
    const job = cronJobs.find((j) => j.cronId === failed.cronId);
    if (!job) {
      void refreshListWithErrorSurface();
      return;
    }
    if (
      err?.code === 'WORKSPACE_MAIN_DIR_BUSY' ||
      err?.recovery.kind === 'switch_to_worktree'
    ) {
      setEditingCronId(job.cronId);
      setRestoredDraft({
        ...buildCronEditorDraft(projects, selectedProjectId, job),
        workMode: 'worktree',
      });
      setEditorOpen(true);
      return;
    }
    if (
      err?.code === 'INVALID_CRON_SCHEDULE' ||
      err?.recovery.kind === 'focus_invalid_field' ||
      err?.recovery.kind === 'edit_task_form'
    ) {
      setEditingCronId(job.cronId);
      setRestoredDraft({
        ...buildCronEditorDraft(projects, selectedProjectId, job),
        enabled: failed.kind === 'toggle' ? failed.enabled : job.enabled,
      });
      setEditorOpen(true);
      return;
    }
    if (failed.kind === 'toggle') {
      void handleToggleEnabled(job, failed.enabled, false);
    } else if (failed.kind === 'trigger') {
      void handleTriggerNow(job, false);
    } else if (failed.kind === 'delete') {
      void handleDeleteJob(job, false);
    }
  }, [
    panelError,
    lastFailedAction,
    refreshListWithErrorSurface,
    handleRevokeOffline,
    cronJobs,
    projects,
    selectedProjectId,
    handleToggleEnabled,
    handleTriggerNow,
    handleDeleteJob,
  ]);

  const handleJump = useCallback(
    (projectId: string, taskId: string) => {
      setSoftNotice(null);
      const jumped = onJumpToTask(projectId, taskId);
      if (!jumped) {
        setSoftNotice(`目标历史任务 ${taskId} 当前不可用或尚未同步完成`);
      }
    },
    [onJumpToTask],
  );

  const handleOpenCreate = useCallback(() => {
    setEditingCronId(null);
    setRestoredDraft(null);
    setEditorOpen(true);
  }, []);

  const handleOpenEdit = useCallback((job: CronJobSummary) => {
    setEditingCronId(job.cronId);
    setRestoredDraft(null);
    setEditorOpen(true);
  }, []);

  const handleEditorSaved = useCallback(
    (
      savedDraft: CronEditorDraft,
      result: { clientCmdId: string; queuedOffline: boolean },
      targetCronId: string | null,
    ) => {
      if (result.queuedOffline) {
        offlineDraftsByCmdIdRef.current.set(result.clientCmdId, {
          draft: savedDraft,
          targetCronId,
        });
      }
      setPanelError(null);
    },
    [],
  );

  const handleToggleHistory = useCallback((cronId: string) => {
    setExpandedHistoryMap((prev) => ({
      ...prev,
      [cronId]: !prev[cronId],
    }));
  }, []);

  const handleCancelStalledRowAction = useCallback(() => {
    actionSeqRef.current += 1;
    clearActionTimers();
    setActiveRowAction(null);
  }, [clearActionTimers]);

  const handleQueueStalledRowActionOffline = useCallback(() => {
    if (!activeRowAction) return;
    const job = cronJobs.find((j) => j.cronId === activeRowAction.cronId);
    if (!job) {
      handleCancelStalledRowAction();
      return;
    }
    if (activeRowAction.kind === 'toggle' && activeRowAction.targetEnabled !== undefined) {
      void handleToggleEnabled(job, activeRowAction.targetEnabled, true);
    } else if (activeRowAction.kind === 'trigger') {
      void handleTriggerNow(job, true);
    } else if (activeRowAction.kind === 'delete') {
      void handleDeleteJob(job, true);
    }
  }, [
    activeRowAction,
    cronJobs,
    handleCancelStalledRowAction,
    handleToggleEnabled,
    handleTriggerNow,
    handleDeleteJob,
  ]);

  const renderCronRow = useCallback(
    (job: CronJobSummary) => {
      const proj = projectById.get(job.projectId);
      const projectName = proj?.name ?? job.projectId;
      const isRowBusy = activeRowAction?.cronId === job.cronId;
      const effectiveEnabled =
        isRowBusy &&
        activeRowAction?.kind === 'toggle' &&
        activeRowAction.targetEnabled !== undefined
          ? activeRowAction.targetEnabled
          : job.enabled;
      const latestRun = job.payload.recentRuns[0] ?? null;
      const hasCoalescedLatest =
        latestRun !== null &&
        latestRun.triggerKind === 'missed_coalesced' &&
        latestRun.coalescedMissedCount > 0;
      const isExpanded = Boolean(expandedHistoryMap[job.cronId]);
      const runCounterText =
        job.maxRuns !== null
          ? `已运行 ${job.runCount}/${job.maxRuns} 次`
          : `已运行 ${job.runCount} 次`;
      const nextFireText = !effectiveEnabled
        ? '已停用'
        : job.nextFireAtMs !== null
          ? `下次触发 ${formatCronTimestamp(job.nextFireAtMs)}`
          : '无后续触发';

      return (
        <article
          key={job.cronId}
          className={`cc-cron-card${effectiveEnabled ? '' : ' cc-cron-card--disabled'}`}
          data-testid={`cron-job-row-${job.cronId}`}
        >
          <div className="cc-cron-card-head">
            <div className="cc-cron-card-title-group">
              <div className="cc-cron-card-title" translate="no">
                <MiddleTruncate text={job.payload.title} />
              </div>
              <div className="cc-cron-card-meta">
                <span className="cc-cron-card-project" translate="no">
                  <MiddleTruncate text={projectName} />
                </span>
                <span className="cc-cron-meta-sep" aria-hidden="true">
                  ·
                </span>
                <span className="cc-cron-mono-code cc-tabular" translate="no">
                  {job.scheduleExpr
                    ? job.scheduleExpr
                    : `一次性 ${formatCronTimestamp(job.runAtMs)}`}
                </span>
                <span className="cc-cron-meta-sep" aria-hidden="true">
                  ·
                </span>
                <span className="cc-cron-card-next cc-tabular">{nextFireText}</span>
                <span className="cc-cron-meta-sep" aria-hidden="true">
                  ·
                </span>
                <span className="cc-cron-card-count cc-tabular">{runCounterText}</span>
              </div>
            </div>

            <div className="cc-cron-card-badges">
              <Badge tone={getMissedPolicyTone(job.missedPolicy)}>
                {formatMissedPolicyLabel(job.missedPolicy)}
              </Badge>
              <Badge tone="neutral">{formatWorkModeLabel(job.payload.workMode)}</Badge>
            </div>
          </div>

          {hasCoalescedLatest && latestRun ? (
            <div
              className="cc-cron-coalesced-row"
              data-testid={`cron-coalesced-badge-${job.cronId}`}
            >
              <Badge tone="warning" numeric>
                {`开机合并补偿（错过 ${latestRun.coalescedMissedCount} 次已合并为 1 次）`}
              </Badge>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => handleJump(job.projectId, latestRun.taskId)}
                data-testid={`cron-coalesced-jump-${job.cronId}`}
              >
                跳转任务会话
              </Button>
            </div>
          ) : null}

          <div className="cc-cron-card-actions">
            <Button
              variant={effectiveEnabled ? 'secondary' : 'ghost'}
              size="sm"
              role="switch"
              aria-checked={effectiveEnabled}
              loading={isRowBusy && activeRowAction?.kind === 'toggle'}
              loadingDelayMs={150}
              loadingLabel="更新中…"
              disabled={isRowBusy}
              onClick={() => {
                void handleToggleEnabled(job, !job.enabled, false);
              }}
              data-testid={`cron-toggle-${job.cronId}`}
            >
              {effectiveEnabled ? '已启用' : '已停用'}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              loading={isRowBusy && activeRowAction?.kind === 'trigger'}
              loadingDelayMs={150}
              loadingLabel="试跑中…"
              disabled={isRowBusy}
              onClick={() => {
                void handleTriggerNow(job, false);
              }}
              data-testid={`cron-trigger-now-${job.cronId}`}
            >
              立即试跑
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={isRowBusy}
              onClick={() => handleOpenEdit(job)}
              data-testid={`cron-edit-${job.cronId}`}
            >
              编辑
            </Button>
            <Button
              variant="danger"
              size="sm"
              loading={isRowBusy && activeRowAction?.kind === 'delete'}
              loadingDelayMs={150}
              loadingLabel="删除中…"
              disabled={isRowBusy}
              armToConfirm={{
                armedLabel: '确认删除（保留历史任务）',
                timeoutMs: 3000,
              }}
              onClick={() => {
                void handleDeleteJob(job, false);
              }}
              data-testid={`cron-delete-${job.cronId}`}
            >
              删除
            </Button>
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={isExpanded}
              onClick={() => handleToggleHistory(job.cronId)}
              data-testid={`cron-history-toggle-${job.cronId}`}
            >
              <span className="cc-tabular">
                {isExpanded
                  ? `收起执行历史 (${job.payload.recentRuns.length})`
                  : `最近执行历史 (${job.payload.recentRuns.length})`}
              </span>
            </Button>
          </div>

          {isRowBusy && activeRowAction?.phase === 'inline' ? (
            <div className="cc-cron-phase-banner" role="status">
              {stageCopyForRowAction(activeRowAction.kind)}
            </div>
          ) : null}

          {isRowBusy && activeRowAction?.phase === 'stalled' ? (
            <div className="cc-cron-escape-banner" role="status">
              <span>宿主机响应较慢，可转入离线密文信箱或取消恢复：</span>
              <div className="cc-cron-escape-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleQueueStalledRowActionOffline}
                  data-testid={`cron-row-escape-offline-${job.cronId}`}
                >
                  转入离线密文信箱排队
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={handleCancelStalledRowAction}
                  data-testid={`cron-row-escape-cancel-${job.cronId}`}
                >
                  取消并恢复
                </Button>
              </div>
            </div>
          ) : null}

          {isExpanded ? (
            <div
              className="cc-cron-history-box"
              data-testid={`cron-history-list-${job.cronId}`}
            >
              {job.payload.recentRuns.length === 0 ? (
                <div className="cc-cron-history-empty">暂无执行记录，可点击「立即试跑」验证。</div>
              ) : (
                <ul className="cc-cron-history-items">
                  {job.payload.recentRuns.map((run) => {
                    const badgeMeta = formatTriggerKindBadge(
                      run.triggerKind,
                      run.coalescedMissedCount,
                    );
                    return (
                      <li
                        key={run.runId}
                        className="cc-cron-history-item"
                        data-testid={`cron-history-item-${run.runId}`}
                      >
                        <div className="cc-cron-history-meta">
                          <span className="cc-cron-history-time cc-tabular">
                            {formatCronFullTimestamp(run.firedAtMs)}
                          </span>
                          <Badge tone={badgeMeta.tone} numeric={run.triggerKind === 'missed_coalesced'}>
                            {badgeMeta.label}
                          </Badge>
                          <span className="cc-cron-history-task-id" translate="no">
                            <MiddleTruncate text={run.taskId} />
                          </span>
                        </div>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => handleJump(job.projectId, run.taskId)}
                          data-testid={`cron-jump-task-${run.runId}`}
                        >
                          跳转任务会话
                        </Button>
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>
          ) : null}
        </article>
      );
    },
    [
      projectById,
      activeRowAction,
      expandedHistoryMap,
      handleJump,
      handleToggleEnabled,
      handleTriggerNow,
      handleOpenEdit,
      handleDeleteJob,
      handleToggleHistory,
      handleQueueStalledRowActionOffline,
      handleCancelStalledRowAction,
    ],
  );

  const showEmptySingleCta =
    !cronJobsLoading && filteredJobs.length === 0 && projects.length > 0;
  const useVirtual = filteredJobs.length > VIRTUAL_LIST_THRESHOLD;

  return (
    <>
      <ResponsiveOverlay
        open={open}
        onClose={onClose}
        title="定时自动化（Cron）"
        altitude="overlay"
        desktopVariant="modal"
        desktopSize="medium"
        data-testid="cron-automation-overlay"
      >
        <div className="cc-cron-panel">
          <div className="cc-cron-topbar">
            <div
              className="cc-cron-filter-tabs"
              role="tablist"
              aria-label="按项目筛选本地定时任务"
            >
              <Button
                variant={selectedProjectId === null ? 'secondary' : 'ghost'}
                size="sm"
                role="tab"
                aria-selected={selectedProjectId === null}
                onClick={() => setSelectedProjectId(null)}
                data-testid="cron-filter-all"
              >
                <span className="cc-tabular">全部项目 ({sortedJobs.length})</span>
              </Button>
              {projects.map((proj) => {
                const count = sortedJobs.filter((j) => j.projectId === proj.projectId).length;
                const active = selectedProjectId === proj.projectId;
                return (
                  <Button
                    key={proj.projectId}
                    variant={active ? 'secondary' : 'ghost'}
                    size="sm"
                    role="tab"
                    aria-selected={active}
                    className="cc-cron-filter-tab-btn"
                    onClick={() => setSelectedProjectId(proj.projectId)}
                    data-testid={`cron-filter-${proj.projectId}`}
                  >
                    <span className="cc-cron-pill-truncate" translate="no">
                      <MiddleTruncate text={proj.name} />
                    </span>
                    <span className="cc-tabular"> ({count})</span>
                  </Button>
                );
              })}
            </div>

            {!showEmptySingleCta ? (
              <Button
                variant="primary"
                size="sm"
                disabledReason={
                  projects.length === 0
                    ? '请先在左栏注册至少 1 个本地项目仓库'
                    : undefined
                }
                onClick={handleOpenCreate}
                data-testid="cron-open-create-btn"
              >
                新建定时任务
              </Button>
            ) : null}
          </div>

          {cronOfflineItems.length > 0 ? (
            <div
              className="cc-cron-offline-banner"
              role="status"
              data-testid="cron-offline-queued-banner"
            >
              <div className="cc-cron-offline-head">
                <Badge tone="warning" dot>
                  离线排队
                </Badge>
                <span>宿主机离线，定时任务变更已加密暂存至离线信箱</span>
              </div>
              <div className="cc-cron-offline-list">
                {cronOfflineItems.map((item) => {
                  const revoking = revokingIds.has(item.clientCmdId);
                  return (
                    <div
                      key={item.clientCmdId}
                      className="cc-cron-offline-item"
                      data-testid={`cron-offline-item-${item.clientCmdId}`}
                    >
                      <span className="cc-cron-offline-label">{item.summaryLabel}</span>
                      <Button
                        variant="ghost"
                        size="sm"
                        loading={revoking}
                        loadingDelayMs={150}
                        loadingLabel="撤回中…"
                        disabled={revoking}
                        onClick={() => {
                          void handleRevokeOffline(item.clientCmdId);
                        }}
                        data-testid={`cron-offline-revoke-${item.clientCmdId}`}
                      >
                        撤回
                      </Button>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : null}

          {trialSuccessNotice ? (
            <div
              className="cc-cron-trial-banner"
              role="status"
              data-testid="cron-trial-success-banner"
            >
              <span>已触发立即试跑并创建任务，点击立即查看执行流</span>
              <Button
                variant="primary"
                size="sm"
                onClick={() =>
                  handleJump(trialSuccessNotice.projectId, trialSuccessNotice.taskId)
                }
                data-testid="cron-trial-jump-btn"
              >
                跳转任务会话
              </Button>
            </div>
          ) : null}

          {softNotice ? (
            <div className="cc-cron-soft-notice" role="status" data-testid="cron-soft-notice">
              <span>{softNotice}</span>
              <Button variant="ghost" size="sm" onClick={() => setSoftNotice(null)}>
                知道了
              </Button>
            </div>
          ) : null}

          {panelError ? (
            <ErrorBanner
              stacked
              summary={panelError.summary}
              hostLabel={panelError.hostId ?? hostAlias}
              recoveryLabel={panelError.recovery.label || '重试操作'}
              onRecover={handleRecoverPanelError}
              data-testid="cron-panel-error-banner"
            />
          ) : null}

          {cronJobsLoading && filteredJobs.length === 0 ? (
            <Skeleton
              rows={3}
              rowHeight={84}
              label="正在载入宿主机本地定时任务…"
              data-testid="cron-loading-skeleton"
            />
          ) : filteredJobs.length === 0 ? (
            projects.length === 0 ? (
              <EmptyState
                title="暂无本地定时任务"
                description="请先在左栏注册至少 1 个本地项目仓库后再创建宿主机本地定时任务。"
                data-testid="cron-empty-no-projects"
              />
            ) : (
              <EmptyState
                title="暂无本地定时任务"
                description="当前宿主机暂无本地定时任务，可按项目配置 5 段 Cron 或一次性定时，关机错过自动防雪崩补偿"
                actionLabel="新建定时任务"
                onAction={handleOpenCreate}
                data-testid="cron-empty-state"
              />
            )
          ) : useVirtual ? (
            <div className="cc-cron-virtual-wrap" data-testid="cron-virtual-list-wrap">
              <VirtualList
                items={filteredJobs}
                estimateItemHeight={168}
                dynamicRowHeight
                getItemKey={(item) => item.cronId}
                renderItem={(item) => renderCronRow(item)}
              />
            </div>
          ) : (
            <div className="cc-cron-list" role="list" data-testid="cron-job-list">
              {filteredJobs.map((job) => (
                <div key={job.cronId} role="listitem" className="cc-cron-list-item">
                  {renderCronRow(job)}
                </div>
              ))}
            </div>
          )}
        </div>
      </ResponsiveOverlay>

      <CronJobEditorOverlay
        open={editorOpen}
        onClose={() => {
          setEditorOpen(false);
          setEditingCronId(null);
        }}
        host={host}
        snapshot={snapshot}
        projects={projects}
        tasks={tasks}
        teamTemplates={teamTemplates}
        effectiveSettings={effectiveSettings}
        doctorReport={doctorReport}
        initialProjectId={selectedProjectId}
        editingJob={editingJob}
        restoredDraft={restoredDraft}
        onClearRestoredDraft={() => setRestoredDraft(null)}
        onRefreshCronJobs={() => onRefreshCronJobs(selectedProjectId ?? undefined)}
        onSaved={handleEditorSaved}
      />
    </>
  );
}
