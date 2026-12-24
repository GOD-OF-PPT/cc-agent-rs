import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  PlanStepStatus,
  RoleSessionRuntimeSummary,
  SubtaskDispatchSummary,
  TaskDetail,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  MiddleTruncate,
  VirtualList,
} from '../../design-system';
import {
  formatPermissionLabel,
  formatTeamRoleLabel,
  formatTeamRoleShort,
  formatTripleSummary,
  getHarnessBadgeTone,
  getTeamRoleBadgeTone,
  isForcedReadOnlyRole,
  roleSlotKey,
} from './teamValidation';
import './Team.css';

const SUBTASKS_VIRTUALIZE_THRESHOLD = 50;
const REVIEW_ARTIFACT_REL_PATH = '.agents/task/review.md';

export interface TeamTopologyPanelProps {
  hostId: string;
  task: TaskDetail;
  onManageTeamTemplates: () => void;
  onReadTaskArtifact: (relPath: string) => Promise<string>;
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
 * Right-pane & mobile segmented «团队与监督» topology inspector (`S-25` §二/§三).
 *
 * Strictly zero-stub (`CS-02`): renders ONLY `S-25` 5-role runtime matrix, `1 ExclusiveWriter + N SharedReader`
 * subtask topology (`> 50` `<VirtualList />`), and on-demand `.agents/task/review.md` inspection.
 * NEVER renders `S-26` supervisor 3-trigger countdown / `Shared Quota Guard` supervisor throttle badge /
 * `escalate_to_user` banner, `S-27` design tab, `S-28` cron panel, or `M4` UI.
 */
export function TeamTopologyPanel({
  hostId,
  task,
  onManageTeamTemplates,
  onReadTaskArtifact,
}: TeamTopologyPanelProps) {
  const topology = task.teamTopology ?? null;
  const taskScopeKey = `${hostId}:${task.taskId}`;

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

  const clearReviewLoadTimer = useCallback(() => {
    if (reviewLoadTimerRef.current !== null && typeof window !== 'undefined') {
      window.clearTimeout(reviewLoadTimerRef.current);
      reviewLoadTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      clearReviewLoadTimer();
    };
  }, [clearReviewLoadTimer]);

  useEffect(() => {
    if (prevTaskScopeRef.current !== taskScopeKey) {
      prevTaskScopeRef.current = taskScopeKey;
      reviewFetchSeqRef.current += 1;
      clearReviewLoadTimer();
      setReviewExpanded(false);
      setReviewUserToggled(false);
      setReviewLoading(false);
      setReviewShowLoading(false);
      setReviewContent(null);
      setReviewError(null);
    }
  }, [taskScopeKey, clearReviewLoadTimer]);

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
          <span data-testid={`team-role-ctx-${key}`}>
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
    </div>
  );
}
