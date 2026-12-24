import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  PlanStepStatus,
  QuotaSnapshotDto,
  RoleSessionRuntimeSummary,
  SubtaskDispatchSummary,
  SupervisorNoteEntry,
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
import {
  formatSupervisorTriggerBadge,
  supervisorTriggerTone,
} from './SupervisorNotePill';
import {
  formatPermissionLabel,
  formatTeamRoleLabel,
  formatTeamRoleShort,
  formatTripleSummary,
  getHarnessBadgeTone,
  getTeamRoleBadgeTone,
  isForcedReadOnlyRole,
  isStructuredAppError,
  roleSlotKey,
} from './teamValidation';
import './Team.css';

const SUBTASKS_VIRTUALIZE_THRESHOLD = 50;
const SUPERVISOR_NOTES_VIRTUALIZE_THRESHOLD = 50;
const REVIEW_ARTIFACT_REL_PATH = '.agents/task/review.md';
const SUPERVISOR_ARTIFACT_REL_PATH = '.agents/task/supervisor.md';

type SupervisorTriggerPhase = 'idle' | 'silent' | 'inline' | 'slow';

function formatCountdownMmSs(targetMs: number | null | undefined, nowMs: number): string {
  if (targetMs === null || targetMs === undefined || !Number.isFinite(targetMs)) {
    return '--:--';
  }
  const remainSec = Math.max(0, Math.ceil((targetMs - nowMs) / 1000));
  const mins = Math.floor(remainSec / 60);
  const secs = remainSec % 60;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}

const SHORT_CLOCK_FMT = new Intl.DateTimeFormat('zh-CN', {
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hour12: false,
});

function formatShortTime(tsMs: number): string {
  try {
    return SHORT_CLOCK_FMT.format(new Date(tsMs));
  } catch {
    return '--:--:--';
  }
}

export interface TeamTopologyPanelProps {
  hostId: string;
  hostAlias?: string;
  task: TaskDetail;
  isOffline?: boolean;
  quotas?: readonly QuotaSnapshotDto[];
  effectiveSettings?: EffectiveSettings | null;
  onManageTeamTemplates: () => void;
  onReadTaskArtifact: (relPath: string) => Promise<string>;
  onTriggerSupervisorNow?: () => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
}

function formatSubtaskStatusLabel(
  sub: SubtaskDispatchSummary,
  waitingQueuePos: number | null,
): string {
  if (sub.leaseKind === 'exclusive_writer' && sub.status === 'dispatched') {
    return waitingQueuePos !== null
      ? `等待写租约（队列第 ${waitingQueuePos} 位）`
      : '等待写租约 (WaitingWriteLease)';
  }
  switch (sub.status) {
    case 'pending':
      return '待派发';
    case 'dispatched':
      return '已派发';
    case 'running':
      return '运行中';
    case 'completed':
      return '已完成';
    case 'failed':
      return '执行失败';
    case 'changes_requested':
      return '已打回返工';
  }
}

function subtaskStatusTone(
  status: PlanStepStatus,
  waitingWriteLease: boolean,
): 'accent' | 'success' | 'warning' | 'danger' | 'neutral' {
  if (waitingWriteLease) return 'warning';
  switch (status) {
    case 'completed':
      return 'success';
    case 'running':
      return 'accent';
    case 'failed':
      return 'danger';
    case 'changes_requested':
      return 'warning';
    case 'dispatched':
    case 'pending':
      return 'neutral';
  }
}

/**
 * Right-pane & mobile segmented «团队与监督» topology & Stateless Supervisor inspector (`S-25` + `S-26`).
 *
 * Strictly zero-stub (`CS-02`): unlocks `S-26` Stateless Supervisor section (0-idle-process status,
 * watermark & `15m`/`20m` tabular-nums countdowns, `Shared Quota Guard` `45m / Low` throttle badge,
 * `[立即唤醒监督巡检]` with 3-tier latency & guards, and `.agents/task/supervisor.md` reverse-chronological
 * note stream switching to `<VirtualList />` at `> 50`).
 * NEVER renders `S-27` design tab, `S-28` cron panel, or `M4` multi-host inbox / kanban / `⌘K`.
 */
export function TeamTopologyPanel({
  hostId,
  hostAlias,
  task,
  isOffline = false,
  quotas = [],
  effectiveSettings = null,
  onManageTeamTemplates,
  onReadTaskArtifact,
  onTriggerSupervisorNow,
}: TeamTopologyPanelProps) {
  const topology = task.teamTopology ?? null;
  const taskScopeKey = `${hostId}:${task.taskId}`;
  const isTaskTerminal = task.status === 'completed' || task.status === 'cancelled';

  // CS-05 `userToggled = true` immunity for `.agents/task/review.md` disclosure
  const [reviewExpanded, setReviewExpanded] = useState(false);
  const [reviewUserToggled, setReviewUserToggled] = useState(false);
  const [reviewLoading, setReviewLoading] = useState(false);
  const [reviewShowLoading, setReviewShowLoading] = useState(false);
  const [reviewContent, setReviewContent] = useState<string | null>(null);
  const [reviewError, setReviewError] = useState<string | null>(null);
  const prevTaskScopeRef = useRef(taskScopeKey);
  const reviewLoadTimerRef = useRef<number | null>(null);
  const reviewFetchSeqRef = useRef(0);

  // S-26 Stateless Supervisor on-demand wakeup & note disclosure states
  const [supTriggerPhase, setSupTriggerPhase] = useState<SupervisorTriggerPhase>('idle');
  const [supTriggerError, setSupTriggerError] = useState<AppError | null>(null);
  const [expandedSupNoteIds, setExpandedSupNoteIds] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [nowMs, setNowMs] = useState<number>(() => Date.now());
  const supTriggerSeqRef = useRef(0);
  const supInlineTimerRef = useRef<number | null>(null);
  const supSlowTimerRef = useRef<number | null>(null);

  const clearReviewLoadTimer = useCallback(() => {
    if (reviewLoadTimerRef.current !== null && typeof window !== 'undefined') {
      window.clearTimeout(reviewLoadTimerRef.current);
      reviewLoadTimerRef.current = null;
    }
  }, []);

  const clearSupTriggerTimers = useCallback(() => {
    if (typeof window === 'undefined') return;
    if (supInlineTimerRef.current !== null) {
      window.clearTimeout(supInlineTimerRef.current);
      supInlineTimerRef.current = null;
    }
    if (supSlowTimerRef.current !== null) {
      window.clearTimeout(supSlowTimerRef.current);
      supSlowTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      clearReviewLoadTimer();
      clearSupTriggerTimers();
    };
  }, [clearReviewLoadTimer, clearSupTriggerTimers]);

  useEffect(() => {
    if (prevTaskScopeRef.current !== taskScopeKey) {
      prevTaskScopeRef.current = taskScopeKey;
      reviewFetchSeqRef.current += 1;
      supTriggerSeqRef.current += 1;
      clearReviewLoadTimer();
      clearSupTriggerTimers();
      setReviewExpanded(false);
      setReviewUserToggled(false);
      setReviewLoading(false);
      setReviewShowLoading(false);
      setReviewContent(null);
      setReviewError(null);
      setSupTriggerPhase('idle');
      setSupTriggerError(null);
      setExpandedSupNoteIds(new Set());
    }
  }, [taskScopeKey, clearReviewLoadTimer, clearSupTriggerTimers]);

  const supervisor = topology?.supervisor ?? null;
  const hasCountdowns = Boolean(
    supervisor?.nextPeriodicCheckAtMs || supervisor?.stallDeadlineAtMs,
  );
  useEffect(() => {
    if (!hasCountdowns || typeof window === 'undefined') return;
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 1_000);
    return () => window.clearInterval(id);
  }, [hasCountdowns]);

  const handleTriggerSupervisorNow = useCallback(async () => {
    if (!onTriggerSupervisorNow) return;
    const seq = ++supTriggerSeqRef.current;
    clearSupTriggerTimers();
    setSupTriggerPhase('silent');
    setSupTriggerError(null);

    if (typeof window !== 'undefined') {
      supInlineTimerRef.current = window.setTimeout(() => {
        if (supTriggerSeqRef.current === seq) {
          setSupTriggerPhase('inline');
        }
      }, 150);
      supSlowTimerRef.current = window.setTimeout(() => {
        if (supTriggerSeqRef.current === seq) {
          setSupTriggerPhase('slow');
        }
      }, 5_000);
    }

    try {
      await onTriggerSupervisorNow();
      if (supTriggerSeqRef.current !== seq) return;
      clearSupTriggerTimers();
      setSupTriggerPhase('idle');
      setSupTriggerError(null);
    } catch (err) {
      if (supTriggerSeqRef.current !== seq) return;
      clearSupTriggerTimers();
      setSupTriggerPhase('idle');
      if (isStructuredAppError(err)) {
        setSupTriggerError(err);
      } else {
        setSupTriggerError({
          code: 'INTERNAL_ERROR',
          hostId: hostAlias ?? hostId,
          harness: task.defaultTriple.harness,
          summary: '唤醒监督者失败，已保留原任务态',
          recovery: { kind: 'retry_operation', label: '重试操作' },
        });
      }
    }
  }, [clearSupTriggerTimers, hostAlias, hostId, onTriggerSupervisorNow, task.defaultTriple.harness]);

  const handleCancelSlowSupTrigger = useCallback(() => {
    supTriggerSeqRef.current += 1;
    clearSupTriggerTimers();
    setSupTriggerPhase('idle');
  }, [clearSupTriggerTimers]);

  const handleToggleSupNote = useCallback((noteId: string) => {
    setExpandedSupNoteIds((prev) => {
      const next = new Set(prev);
      if (next.has(noteId)) {
        next.delete(noteId);
      } else {
        next.add(noteId);
      }
      return next;
    });
  }, []);

  const derivedQuotaThrottled = useMemo(() => {
    if (supervisor?.sharedQuotaThrottled) return true;
    if (!topology || quotas.length === 0) return false;
    const supRole = topology.roles.find((r) => r.role === 'supervisor');
    const supHarness = supRole?.resolvedTriple.harness ?? 'claude';
    const sharesHarness =
      task.defaultTriple.harness === supHarness ||
      topology.roles.some(
        (r) => r.role !== 'supervisor' && r.resolvedTriple.harness === supHarness,
      );
    if (!sharesHarness) return false;
    const warningPct = effectiveSettings?.quotaWarningPct ?? 80;
    return quotas.some(
      (q) =>
        q.harness === supHarness &&
        (q.health === 'warning' || q.health === 'exhausted' || q.usagePct >= warningPct),
    );
  }, [effectiveSettings?.quotaWarningPct, quotas, supervisor?.sharedQuotaThrottled, task.defaultTriple.harness, topology]);

  const reverseChronologicalNotes = useMemo<SupervisorNoteEntry[]>(() => {
    if (!supervisor || supervisor.recentNotes.length === 0) return [];
    return [...supervisor.recentNotes].sort((a, b) => b.createdAtMs - a.createdAtMs);
  }, [supervisor]);

  const loadReviewArtifact = useCallback(async () => {
    const seq = ++reviewFetchSeqRef.current;
    clearReviewLoadTimer();
    setReviewLoading(true);
    setReviewShowLoading(false);
    setReviewError(null);
    if (typeof window !== 'undefined') {
      reviewLoadTimerRef.current = window.setTimeout(() => {
        if (reviewFetchSeqRef.current === seq) {
          setReviewShowLoading(true);
        }
      }, 150);
    }
    try {
      const md = await onReadTaskArtifact(REVIEW_ARTIFACT_REL_PATH);
      if (reviewFetchSeqRef.current !== seq) return;
      setReviewContent(md);
    } catch {
      if (reviewFetchSeqRef.current !== seq) return;
      setReviewError('暂未生成 .agents/task/review.md 或读取失败，可稍后重试。');
    } finally {
      if (reviewFetchSeqRef.current === seq) {
        clearReviewLoadTimer();
        setReviewLoading(false);
        setReviewShowLoading(false);
      }
    }
  }, [onReadTaskArtifact, clearReviewLoadTimer]);

  const handleToggleReview = useCallback(() => {
    setReviewUserToggled(true);
    setReviewExpanded((prev) => {
      const next = !prev;
      if (next && reviewContent === null && !reviewLoading) {
        void loadReviewArtifact();
      }
      return next;
    });
  }, [loadReviewArtifact, reviewContent, reviewLoading]);

  const waitingWriterQueueOrder = useMemo(() => {
    const map = new Map<string, number>();
    if (!topology) return map;
    let runningWriters = 0;
    for (const sub of topology.subtasks) {
      if (sub.leaseKind === 'exclusive_writer' && sub.status === 'running') {
        runningWriters += 1;
      }
    }
    let pos = runningWriters > 0 ? 2 : 1;
    for (const sub of topology.subtasks) {
      if (sub.leaseKind === 'exclusive_writer' && sub.status === 'dispatched') {
        map.set(sub.subtaskId, pos);
        pos += 1;
      }
    }
    return map;
  }, [topology]);

  const totalReworkCount = useMemo(() => {
    if (!topology) return 0;
    return topology.subtasks.reduce((sum, s) => sum + (s.reworkCount ?? 0), 0);
  }, [topology]);

  const hasReviewActivity = useMemo(() => {
    if (!topology) return false;
    return (
      totalReworkCount > 0 ||
      topology.subtasks.some((s) => s.role === 'reviewer')
    );
  }, [topology, totalReworkCount]);

  if (!topology) {
    return (
      <div className="cc-team-topology" data-testid="team-topology-empty">
        <EmptyState
          title="1v1 单执行器模式"
          description="当前任务运行在 1v1 单执行器模式，新建任务时选择 5 角色团队模板即可启用多角色协作"
          actionLabel="管理团队模板"
          onAction={onManageTeamTemplates}
          data-testid="team-empty-manage-templates-card"
        />
      </div>
    );
  }

  const renderRoleCard = (roleRow: RoleSessionRuntimeSummary) => {
    const key = roleSlotKey(roleRow.role);
    const lockedReadOnly = isForcedReadOnlyRole(roleRow.role);
    const statusLabel = roleRow.waitingWriteLease
      ? '等待写租约 (WaitingWriteLease)'
      : roleRow.activeProcess
        ? roleRow.role === 'implementer'
          ? '持有独占写租约 · 运行中'
          : lockedReadOnly
            ? '强制只读并行 · 运行中'
            : '运行中'
        : '空闲 · 0 驻留进程';
    const statusTone: 'accent' | 'warning' | 'neutral' = roleRow.waitingWriteLease
      ? 'warning'
      : roleRow.activeProcess
        ? 'accent'
        : 'neutral';

    return (
      <article
        key={key}
        className="cc-team-role-card"
        data-testid={`team-role-card-${key}`}
      >
        <div className="cc-team-role-card-top">
          <div className="cc-team-role-badges">
            <Badge tone={getTeamRoleBadgeTone(roleRow.role)}>
              {formatTeamRoleLabel(roleRow.role)}
            </Badge>
            <Badge tone={lockedReadOnly ? 'warning' : 'neutral'}>
              {lockedReadOnly ? '强制只读' : formatPermissionLabel(roleRow.permissionLevel)}
            </Badge>
          </div>
          <Badge tone={statusTone} dot={roleRow.activeProcess}>
            {statusLabel}
          </Badge>
        </div>

        <div className="cc-team-role-metrics">
          <span className="cc-team-role-badges">
            <Badge tone={getHarnessBadgeTone(roleRow.resolvedTriple.harness)}>
              <span translate="no">{roleRow.resolvedTriple.harness}</span>
            </Badge>
            <span className="cc-team-role-triple" translate="no">
              <MiddleTruncate text={formatTripleSummary(roleRow.resolvedTriple)} />
            </span>
          </span>
          <span className="cc-team-role-ctx" data-testid={`team-role-ctx-${key}`}>
            上下文 {Math.round(roleRow.contextUsagePct)}%
          </span>
        </div>
      </article>
    );
  };

  const renderSubtaskRow = (sub: SubtaskDispatchSummary) => {
    const isWriter = sub.leaseKind === 'exclusive_writer';
    const isWaitingWrite = isWriter && sub.status === 'dispatched';
    const queuePos = waitingWriterQueueOrder.get(sub.subtaskId) ?? null;
    const statusLabel = formatSubtaskStatusLabel(sub, queuePos);

    return (
      <article
        key={sub.subtaskId}
        className="cc-team-subtask-row"
        data-testid={`team-subtask-row-${sub.subtaskId}`}
      >
        <div className="cc-team-subtask-top">
          <div className="cc-team-role-badges">
            {sub.stepNo !== null && sub.stepNo !== undefined ? (
              <Badge tone="neutral" numeric>{`#${sub.stepNo}`}</Badge>
            ) : null}
            <Badge tone={getTeamRoleBadgeTone(sub.role)}>
              {formatTeamRoleShort(sub.role)}
            </Badge>
            <Badge tone={isWriter ? 'warning' : 'success'}>
              {isWriter ? 'ExclusiveWriter 串行' : 'SharedReader 并行'}
            </Badge>
          </div>
          <Badge tone={subtaskStatusTone(sub.status, isWaitingWrite)} numeric>
            {statusLabel}
          </Badge>
        </div>

        <div className="cc-team-role-metrics">
          <span className="cc-team-role-triple" translate="no">
            <MiddleTruncate text={formatTripleSummary(sub.resolvedTriple)} />
          </span>
          {sub.reworkCount > 0 ? (
            <Badge
              tone="warning"
              numeric
              data-testid={`team-subtask-rework-${sub.subtaskId}`}
            >
              {`已打回返工 ${sub.reworkCount} 次`}
            </Badge>
          ) : null}
        </div>

        {sub.summary ? (
          <p className="cc-team-subtask-summary">{sub.summary}</p>
        ) : null}
      </article>
    );
  };

  return (
    <div className="cc-team-topology" data-testid="team-topology-panel">
      <div className="cc-team-section-head">
        <div className="cc-team-role-badges">
          <Badge tone="accent">5 角色团队</Badge>
          <span className="cc-team-card-name">
            <MiddleTruncate text={topology.templateName} />
          </span>
        </div>
        <Button
          variant="ghost"
          size="sm"
          onClick={onManageTeamTemplates}
          data-testid="team-topology-manage-templates-btn"
        >
          管理团队模板
        </Button>
      </div>

      {/* 5-Role Runtime Matrix */}
      <section className="cc-team-section" aria-label="5 角色运行态矩阵">
        <div className="cc-team-section-head">
          <h4 className="cc-team-section-title">角色槽位运行态（单 Worktree 1 写 N 读）</h4>
          <Badge tone="neutral" numeric>{`${topology.roles.length} 角色`}</Badge>
        </div>
        <div className="cc-team-role-matrix" data-testid="team-role-matrix">
          {topology.roles.map((r) => renderRoleCard(r))}
        </div>
      </section>

      {/* Dispatched Subtask Topology */}
      <section className="cc-team-section" aria-label="子任务派发拓扑">
        <div className="cc-team-section-head">
          <h4 className="cc-team-section-title">派发子任务与单 Worktree 租约排队</h4>
          <div className="cc-team-role-badges">
            <Badge tone="neutral" numeric>{`${topology.subtasks.length} 项`}</Badge>
            {totalReworkCount > 0 ? (
              <Badge tone="warning" numeric data-testid="team-total-rework-badge">
                {`已打回返工 ${totalReworkCount} 次`}
              </Badge>
            ) : null}
          </div>
        </div>

        {topology.subtasks.length === 0 ? (
          <div className="cc-team-status-bar" data-testid="team-subtasks-empty">
            <span>Orchestrator 尚未派发子任务，发送指令或批准计划后将实时展示 1 写 N 读拓扑。</span>
          </div>
        ) : topology.subtasks.length > SUBTASKS_VIRTUALIZE_THRESHOLD ? (
          <div className="cc-team-subtasks-virtual" data-testid="team-subtasks-virtual-list">
            <VirtualList
              items={topology.subtasks}
              getItemKey={(s) => s.subtaskId}
              estimateItemHeight={92}
              height={256}
              renderItem={(s) => renderSubtaskRow(s)}
            />
          </div>
        ) : (
          <div className="cc-team-subtasks-list" data-testid="team-subtasks-list">
            {topology.subtasks.map((s) => renderSubtaskRow(s))}
          </div>
        )}
      </section>

      {/* Expandable .agents/task/review.md artifact with CS-05 userToggled immunity */}
      {hasReviewActivity || reviewExpanded ? (
        <section
          className="cc-team-review-box"
          aria-label="只读审查产物"
          data-testid="team-review-artifact-box"
          data-user-toggled={reviewUserToggled ? 'true' : 'false'}
        >
          <div className="cc-team-review-trigger">
            <span className="cc-team-review-path" translate="no">
              <MiddleTruncate text={REVIEW_ARTIFACT_REL_PATH} />
            </span>
            <Button
              variant="secondary"
              size="sm"
              aria-expanded={reviewExpanded}
              onClick={handleToggleReview}
              data-testid="team-review-toggle-btn"
            >
              {reviewExpanded ? '收起审查结论' : '展开审查结论'}
            </Button>
          </div>

          {reviewExpanded ? (
            reviewLoading ? (
              reviewShowLoading ? (
                <div className="cc-team-status-bar" role="status">
                  <span>正在读取脱敏审查结论…</span>
                </div>
              ) : null
            ) : reviewError ? (
              <div className="cc-team-status-bar" role="status">
                <span>{reviewError}</span>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    void loadReviewArtifact();
                  }}
                >
                  重试读取
                </Button>
              </div>
            ) : (
              <pre
                className="cc-team-review-pre"
                translate="no"
                data-testid="team-review-markdown"
              >
                {reviewContent ?? ''}
              </pre>
            )
          ) : null}
        </section>
      ) : null}

      {/* S-26: Stateless Read-Only Supervisor Section */}
      {(() => {
        const isSupTriggerBusy = supTriggerPhase !== 'idle';
        const showSupTriggerActive =
          supTriggerPhase === 'inline' || supTriggerPhase === 'slow';
        const supActiveFlight = Boolean(supervisor?.activeFlight) || showSupTriggerActive;
        const supZeroResident = !supActiveFlight && (supervisor?.zeroResidentProcess ?? true);
        const coalescedPending = supervisor?.coalescedPendingTriggers ?? 0;
        const watermarkSeq = supervisor?.lastInspectedEventSeq ?? 0;
        const nextPeriodicText = formatCountdownMmSs(supervisor?.nextPeriodicCheckAtMs, nowMs);
        const stallCountdownText = formatCountdownMmSs(supervisor?.stallDeadlineAtMs, nowMs);
        const supWakeupDisabledReason = isTaskTerminal
          ? '当前任务已结束，无需唤醒监督巡检'
          : isOffline
            ? '宿主机离线，恢复在线后可手动唤醒巡检'
            : Boolean(supervisor?.activeFlight)
              ? '已有监督巡检正在执行中，新增触发将自动单飞合并'
              : undefined;

        const renderSupervisorNoteRow = (entry: SupervisorNoteEntry) => {
          const isExpanded = entry.escalated || expandedSupNoteIds.has(entry.noteId);
          const triggerText = formatSupervisorTriggerBadge(entry.trigger);
          const tone = supervisorTriggerTone(entry.trigger, entry.escalated);
          const isLong = entry.summary.length > 96;

          return (
            <article
              key={entry.noteId}
              className={`cc-supervisor-note-item${
                entry.escalated ? ' cc-supervisor-note-item--escalated' : ''
              }`}
              data-testid={`supervisor-panel-note-${entry.noteId}`}
            >
              <div className="cc-supervisor-note-item-head">
                <div className="cc-team-role-badges">
                  <Badge tone={tone}>{triggerText}</Badge>
                  {entry.escalated ? <Badge tone="danger">升级告警</Badge> : null}
                </div>
                <span className="cc-supervisor-note-item-time cc-tabular">
                  {formatShortTime(entry.createdAtMs)}
                </span>
              </div>
              <p className="cc-supervisor-note-item-summary">
                {isExpanded || !isLong ? entry.summary : `${entry.summary.slice(0, 96)}…`}
              </p>
              {!entry.escalated && isLong ? (
                <div className="cc-supervisor-note-item-footer">
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-expanded={isExpanded}
                    onClick={() => handleToggleSupNote(entry.noteId)}
                    data-testid={`supervisor-panel-note-toggle-${entry.noteId}`}
                  >
                    {isExpanded ? '收起笔记' : '展开完整笔记'}
                  </Button>
                </div>
              ) : null}
            </article>
          );
        };

        return (
          <section
            className="cc-team-section cc-supervisor-section"
            aria-label="无状态监督巡检"
            data-testid="supervisor-section"
          >
            <div className="cc-team-section-head">
              <div className="cc-team-role-badges">
                <h4 className="cc-team-section-title">无状态监督巡检</h4>
                <Badge tone="warning">强制只读</Badge>
              </div>
              <Badge
                tone={supZeroResident ? 'success' : 'accent'}
                dot={!supZeroResident}
                data-testid="supervisor-process-state-badge"
              >
                {supZeroResident ? '空闲 · 0 驻留进程' : '正在无状态巡检…'}
              </Badge>
            </div>

            {derivedQuotaThrottled ? (
              <div className="cc-supervisor-badge-row">
                <Badge tone="warning" data-testid="supervisor-quota-throttle-badge">
                  共享额度保护 · 已自动降频至 45m / Low
                </Badge>
              </div>
            ) : null}

            <div
              className="cc-supervisor-telemetry-card"
              data-testid="supervisor-telemetry-card"
            >
              <div className="cc-supervisor-telemetry-line cc-tabular">
                <span data-testid="supervisor-watermark-summary">
                  {supZeroResident
                    ? `空闲 · 0 驻留进程 · 已巡检至事件 #${watermarkSeq} · 下次增量检查 ${nextPeriodicText}`
                    : `正在以只读权限无状态唤醒监督者巡检进度… · 事件水位 #${watermarkSeq}`}
                </span>
              </div>
              <div className="cc-supervisor-countdown-grid">
                <div className="cc-supervisor-countdown-chip">
                  <span className="cc-supervisor-countdown-label">
                    {derivedQuotaThrottled ? '45m 降频增量检查' : '15m 增量检查'}
                  </span>
                  <span
                    className="cc-supervisor-countdown-val cc-tabular"
                    data-testid="supervisor-periodic-countdown"
                  >
                    {nextPeriodicText}
                  </span>
                </div>
                <div className="cc-supervisor-countdown-chip">
                  <span className="cc-supervisor-countdown-label">20m 卡死看门狗</span>
                  <span
                    className="cc-supervisor-countdown-val cc-tabular"
                    data-testid="supervisor-stall-countdown"
                  >
                    {stallCountdownText}
                  </span>
                </div>
              </div>

              {coalescedPending > 0 ? (
                <div
                  className="cc-supervisor-coalesce-bar"
                  role="status"
                  data-testid="supervisor-coalesced-bar"
                >
                  <Badge tone="accent" numeric>
                    {`已合并 ${coalescedPending} 条待巡检事件（Single-Flight 防并发冲突）`}
                  </Badge>
                  <span>已合并新到达的触发摘要，本轮巡检完成后自动统一汇总…</span>
                </div>
              ) : null}

              {supTriggerPhase === 'inline' ? (
                <div
                  className="cc-team-status-bar"
                  role="status"
                  data-testid="supervisor-wakeup-inline-progress"
                >
                  <span>正在以只读权限无状态唤醒监督者巡检进度…</span>
                </div>
              ) : null}

              {supTriggerPhase === 'slow' ? (
                <div
                  className="cc-team-status-bar"
                  role="alert"
                  data-testid="supervisor-wakeup-slow-escape"
                >
                  <span>唤醒监督者巡检响应较慢（已等待 5s）</span>
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={handleCancelSlowSupTrigger}
                    data-testid="supervisor-wakeup-slow-cancel-btn"
                  >
                    取消并恢复
                  </Button>
                </div>
              ) : null}

              {supTriggerError ? (
                <ErrorBanner
                  stacked
                  summary={supTriggerError.summary}
                  hostLabel={supTriggerError.hostId ?? hostAlias ?? hostId}
                  harness={supTriggerError.harness ?? task.defaultTriple.harness}
                  recoveryLabel={supTriggerError.recovery.label || '重试操作'}
                  onRecover={() => {
                    void handleTriggerSupervisorNow();
                  }}
                  data-testid="supervisor-wakeup-error-banner"
                />
              ) : null}

              <div className="cc-supervisor-control-row">
                <span className="cc-team-review-path" translate="no">
                  <MiddleTruncate text={SUPERVISOR_ARTIFACT_REL_PATH} />
                </span>
                <Button
                  variant="secondary"
                  size="sm"
                  loading={isSupTriggerBusy}
                  loadingDelayMs={150}
                  disabled={
                    !onTriggerSupervisorNow ||
                    isSupTriggerBusy ||
                    Boolean(supWakeupDisabledReason)
                  }
                  disabledReason={supWakeupDisabledReason}
                  onClick={() => {
                    void handleTriggerSupervisorNow();
                  }}
                  data-testid="supervisor-trigger-now-btn"
                >
                  立即唤醒监督巡检
                </Button>
              </div>
            </div>

            {reverseChronologicalNotes.length === 0 ? (
              <div data-testid="supervisor-notes-empty">
                <EmptyState
                  title="监督者空闲待命"
                  description="监督者当前处于空闲零进程待命状态，将在关键事件、15 分钟新进展或 20 分钟无进展时自动唤醒"
                />
              </div>
            ) : reverseChronologicalNotes.length > SUPERVISOR_NOTES_VIRTUALIZE_THRESHOLD ? (
              <div
                className="cc-supervisor-notes-virtual"
                data-testid="supervisor-notes-virtual-list"
              >
                <VirtualList
                  items={reverseChronologicalNotes}
                  getItemKey={(n) => n.noteId}
                  estimateItemHeight={88}
                  height={256}
                  renderItem={(n) => renderSupervisorNoteRow(n)}
                />
              </div>
            ) : (
              <div className="cc-supervisor-notes-list" data-testid="supervisor-notes-list">
                {reverseChronologicalNotes.map((n) => renderSupervisorNoteRow(n))}
              </div>
            )}
          </section>
        );
      })()}
    </div>
  );
}
