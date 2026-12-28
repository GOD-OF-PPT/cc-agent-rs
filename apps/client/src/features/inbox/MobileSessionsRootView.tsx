import { useMemo, useState } from 'react';
import type {
  HostConnectionSnapshot,
  HostSummary,
  ProjectSummary,
  TaskDetail,
} from '../../bridge/generated';
import { Badge, Button, EmptyState, MiddleTruncate } from '../../design-system';
import { getHarnessShortTag, getTaskStatusMeta } from '../tasks/taskValidation';
import { MultiHostSwitcher } from './MultiHostSwitcher';
import { formatWaitingDuration, isTaskMuteActive } from './inboxModel';
import './Inbox.css';

export interface MobileSessionsRootViewProps {
  hosts: readonly HostSummary[];
  activeHost: HostSummary;
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot>>;
  unmutedCountByHost: Readonly<Record<string, number>>;
  projects: readonly ProjectSummary[];
  tasks: readonly TaskDetail[];
  activeProjectId: string | null;
  activeTaskId: string | null;
  onSelectHost: (hostId: string) => void;
  onOpenDiagnostics: () => void;
  onPairNewHost: () => void;
  onSelectTask: (projectId: string, taskId: string) => void;
  onOpenProjectsDrawer: () => void;
  onOpenCreateTask: (projectId: string) => void;
}

export function MobileSessionsRootView({
  hosts,
  activeHost,
  snapshotsByHost,
  unmutedCountByHost,
  projects,
  tasks,
  activeProjectId,
  activeTaskId,
  onSelectHost,
  onOpenDiagnostics,
  onPairNewHost,
  onSelectTask,
  onOpenProjectsDrawer,
  onOpenCreateTask,
}: MobileSessionsRootViewProps) {
  const projectNameById = useMemo(() => {
    const map = new Map<string, string>();
    for (const p of projects) {
      map.set(p.projectId, p.name);
    }
    return map;
  }, [projects]);

  const [showArchived, setShowArchived] = useState(false);

  const archivedCount = useMemo(
    () => tasks.filter((t) => Boolean(t.archivedAtMs)).length,
    [tasks],
  );

  const sortedTasks = useMemo(
    () =>
      [...tasks]
        .filter((t) => showArchived || !t.archivedAtMs)
        .sort((a, b) => b.updatedAtMs - a.updatedAtMs),
    [tasks, showArchived],
  );

  const createTargetProjectId = activeProjectId ?? projects[0]?.projectId ?? null;
  const nowMs = Date.now();

  return (
    <div className="cc-mobile-sessions-root" data-testid="mobile-sessions-root-view">
      <div className="cc-mobile-drawer-host-bar">
        <MultiHostSwitcher
          hosts={hosts}
          activeHostId={activeHost.hostId}
          snapshotsByHost={snapshotsByHost}
          unmutedCountByHost={unmutedCountByHost}
          onSelectHost={onSelectHost}
          onOpenDiagnostics={onOpenDiagnostics}
          onPairNewHost={onPairNewHost}
          isMobile
        />
      </div>

      <div className="cc-mobile-sessions-body">
        <div className="cc-mobile-sessions-header">
          <div className="cc-mobile-sessions-title-wrap">
            <h1 className="cc-mobile-sessions-title">
              <span translate="no">{activeHost.alias}</span> · 会话
            </h1>
            <Badge tone="neutral" numeric>
              {sortedTasks.length}
            </Badge>
          </div>
          <div className="cc-mobile-sessions-actions">
            {archivedCount > 0 ? (
              <Button
                variant={showArchived ? 'secondary' : 'ghost'}
                size="md"
                role="switch"
                aria-checked={showArchived}
                className="cc-tabular"
                onClick={() => setShowArchived((prev) => !prev)}
                data-testid="mobile-sessions-toggle-show-archived"
              >
                {`已归档 (${archivedCount})`}
              </Button>
            ) : null}
            <Button
              variant="secondary"
              size="md"
              onClick={onOpenProjectsDrawer}
              data-testid="mobile-sessions-projects-btn"
            >
              项目
            </Button>
            {createTargetProjectId ? (
              <Button
                variant="primary"
                size="md"
                onClick={() => onOpenCreateTask(createTargetProjectId)}
                data-testid="mobile-sessions-new-task-btn"
              >
                + 新建任务
              </Button>
            ) : null}
          </div>
        </div>

        {sortedTasks.length === 0 ? (
          createTargetProjectId ? (
            <EmptyState
              title="当前宿主机暂无任务会话"
              description="在任意已注册仓库下新建隔离 Worktree 任务即可开始流式执行。"
              actionLabel="新建任务"
              onAction={() => onOpenCreateTask(createTargetProjectId)}
              data-testid="mobile-sessions-empty-state"
            />
          ) : (
            <EmptyState
              title="当前宿主机暂无任务会话"
              description="在任意已注册仓库下新建隔离 Worktree 任务即可开始流式执行。"
              data-testid="mobile-sessions-empty-state"
            />
          )
        ) : (
          <div
            className="cc-mobile-sessions-list"
            role="list"
            data-testid="mobile-sessions-root-list"
          >
            {sortedTasks.map((task) => {
              const statusMeta = getTaskStatusMeta(task.status);
              const projectName = projectNameById.get(task.projectId) ?? task.projectId;
              const isSelected = task.taskId === activeTaskId;
              const isMuted = isTaskMuteActive(task.mutedUntilMs, nowMs);
              const hasPendingApproval = task.pendingApprovalCount > 0;
              const dotTone = hasPendingApproval ? 'warning' : statusMeta.tone;
              const dotPulse = hasPendingApproval || statusMeta.pulse;
              const repoBranchLabel = task.branchName
                ? `${projectName} · ${task.branchName}`
                : projectName;
              return (
                <div
                  key={task.taskId}
                  role="listitem"
                  className="cc-mobile-session-item"
                >
                  <Button
                    variant={isSelected ? 'secondary' : 'ghost'}
                    size="md"
                    className={`cc-mobile-session-card${
                      isSelected ? ' cc-mobile-session-card--active' : ''
                    }`}
                    onClick={() => onSelectTask(task.projectId, task.taskId)}
                    data-testid={`mobile-root-session-${task.taskId}`}
                  >
                    <span className="cc-mobile-session-card-inner">
                      <span className="cc-mobile-session-card-top">
                        <span className="cc-mobile-session-title-wrap">
                          <span
                            className={`cc-mobile-session-dot cc-mobile-session-dot--${dotTone}${
                              dotPulse ? ' cc-mobile-session-dot--pulse' : ''
                            }`}
                            aria-hidden="true"
                          />
                          <span className="cc-mobile-session-title">{task.title}</span>
                        </span>
                        <Badge
                          tone={hasPendingApproval ? 'warning' : statusMeta.tone}
                          dot
                          pulse={dotPulse}
                          numeric={hasPendingApproval}
                        >
                          {hasPendingApproval
                            ? `待审批 ${task.pendingApprovalCount}`
                            : statusMeta.label}
                        </Badge>
                      </span>
                      <span className="cc-mobile-session-card-meta">
                        <span className="cc-mobile-session-meta-left">
                          <Badge tone={task.defaultTriple.harness}>
                            <span translate="no">
                              {getHarnessShortTag(task.defaultTriple.harness)}
                            </span>
                          </Badge>
                          <span className="cc-mobile-session-project" translate="no">
                            <MiddleTruncate text={repoBranchLabel} />
                          </span>
                        </span>
                        <span className="cc-mobile-session-badges">
                          {isMuted ? <Badge tone="neutral">已静音</Badge> : null}
                          <span className="cc-mobile-session-time cc-tabular">
                            {formatWaitingDuration(task.updatedAtMs, nowMs)}前
                          </span>
                        </span>
                      </span>
                    </span>
                  </Button>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
