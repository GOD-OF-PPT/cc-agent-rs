import { memo, useCallback, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import type {
  AppError,
  CronJobSummary,
  EffectiveSettings,
  ExternalSessionSummary,
  ProjectSummary,
  QuotaSnapshotDto,
  TaskDetail,
  WorkMode,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  MiddleTruncate,
  Skeleton,
} from '../../design-system';
import { ExternalSessionsRailSection } from '../external-sessions';
import { SidebarQuotaHealthBar } from '../quota';
import { getTaskStatusMeta } from '../tasks/taskValidation';
import './Projects.css';

export interface ActiveCloneJobView {
  cloneJobId: string;
  repoUrl: string;
  targetDirName: string | null;
  phase: string;
  percent: number | null;
  cancelling: boolean;
  error: AppError | null;
}

export interface PendingOfflineTaskView {
  clientCmdId: string;
  projectId: string;
  title: string;
  workMode: WorkMode;
  baseBranch: string;
}

export interface ProjectSidebarProps {
  hostId?: string;
  hostAlias: string;
  projects: ProjectSummary[];
  projectsLoading: boolean;
  projectsError: AppError | null;
  activeProjectId: string | null;
  tasks?: readonly TaskDetail[];
  pendingOfflineTasks?: readonly PendingOfflineTaskView[];
  activeTaskId?: string | null;
  revokingOfflineIds?: ReadonlySet<string>;
  cloneJobs: ActiveCloneJobView[];
  onSelectProject: (projectId: string) => void;
  onSelectTask?: (projectId: string, taskId: string) => void;
  onOpenCreateTask?: (projectId: string) => void;
  onRevokeOfflineTask?: (clientCmdId: string) => void;
  onOpenAddProject: () => void;
  onOpenProjectSettings: (projectId: string) => void;
  onCancelClone: (cloneJobId: string) => void;
  onRetryClone: (job: ActiveCloneJobView) => void;
  onDismissFailedClone: (cloneJobId: string) => void;
  onOpenHostDoctor: () => void;
  onRetryLoadProjects: () => void;
  quotas?: readonly QuotaSnapshotDto[];
  effectiveSettings?: EffectiveSettings | null;
  isOffline?: boolean;
  onOpenQuotaSettings?: () => void;
  externalSessions?: readonly ExternalSessionSummary[];
  externalScanPhase?: 'idle' | 'silent' | 'inline' | 'stalled';
  externalScanError?: AppError | null;
  selectedExternalId?: string | null;
  onRefreshExternalSessions?: () => void;
  onCancelExternalScan?: () => void;
  onSelectExternalSession?: (session: ExternalSessionSummary) => void;
  onReconnectHost?: () => void;
  cronJobs?: readonly CronJobSummary[];
  onOpenCronAutomation?: () => void;
}

export const ProjectSidebar = memo(function ProjectSidebar({
  hostId,
  hostAlias,
  projects,
  projectsLoading,
  projectsError,
  activeProjectId,
  tasks = [],
  pendingOfflineTasks = [],
  activeTaskId = null,
  revokingOfflineIds,
  cloneJobs,
  onSelectProject,
  onSelectTask,
  onOpenCreateTask,
  onRevokeOfflineTask,
  onOpenAddProject,
  onOpenProjectSettings,
  onCancelClone,
  onRetryClone,
  onDismissFailedClone,
  onOpenHostDoctor,
  onRetryLoadProjects,
  quotas = [],
  effectiveSettings = null,
  isOffline = false,
  onOpenQuotaSettings,
  externalSessions = [],
  externalScanPhase = 'idle',
  externalScanError = null,
  selectedExternalId = null,
  onRefreshExternalSessions,
  onCancelExternalScan,
  onSelectExternalSession,
  onReconnectHost,
  cronJobs = [],
  onOpenCronAutomation,
}: ProjectSidebarProps) {
  const handleTreeKeyDown = useCallback((event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    const target = event.target as HTMLElement | null;
    const container = event.currentTarget;
    const focusables = Array.from(
      container.querySelectorAll<HTMLButtonElement>(
        '[data-testid^="project-item-"], [data-testid^="task-tree-item-"]',
      ),
    );
    if (focusables.length === 0) return;
    const idx = target ? focusables.findIndex((btn) => btn === target || btn.contains(target)) : -1;
    if (idx < 0) return;
    event.preventDefault();
    const nextIdx =
      event.key === 'ArrowDown'
        ? (idx + 1) % focusables.length
        : (idx - 1 + focusables.length) % focusables.length;
    focusables[nextIdx]?.focus();
  }, []);

  return (
    <aside className="cc-project-sidebar" aria-label="项目与任务列表" data-testid="project-sidebar">
      <div className="cc-project-sidebar-head">
        <div className="cc-project-sidebar-title-wrap">
          <span className="cc-project-sidebar-title">项目</span>
          {projects.length > 0 ? (
            <Badge tone="neutral" numeric data-testid="project-count-badge">
              {projects.length}
            </Badge>
          ) : null}
        </div>
        <Button
          variant="secondary"
          size="sm"
          onClick={onOpenAddProject}
          data-testid="sidebar-add-project-btn"
        >
          + 添加项目
        </Button>
      </div>

      <div className="cc-project-sidebar-body">
        {projectsError ? (
          <ErrorBanner
            summary={projectsError.summary}
            hostLabel={projectsError.hostId ?? hostAlias}
            recoveryLabel={projectsError.recovery.label || '重试读取'}
            onRecover={onRetryLoadProjects}
            data-testid="projects-load-error-banner"
          />
        ) : null}

        {cloneJobs.length > 0 ? (
          <div className="cc-clone-jobs" data-testid="project-clone-jobs">
            {cloneJobs.map((job) =>
              job.error ? (
                <div
                  key={job.cloneJobId}
                  className="cc-clone-error-card"
                  data-testid={`clone-job-error-${job.cloneJobId}`}
                >
                  <div className="cc-clone-error-url" translate="no">
                    <MiddleTruncate text={job.repoUrl} />
                  </div>
                  <ErrorBanner
                    summary={job.error.summary}
                    hostLabel={job.error.hostId ?? hostAlias}
                    recoveryLabel={
                      job.error.code === 'GIT_AUTH_FAILED'
                        ? '打开环境体检'
                        : job.error.recovery.kind === 'ack_cleanup_error'
                          ? job.error.recovery.label || '关闭提示'
                          : job.error.recovery.label || '重试克隆'
                    }
                    onRecover={() => {
                      if (job.error?.code === 'GIT_AUTH_FAILED') {
                        onOpenHostDoctor();
                      } else if (job.error?.recovery.kind === 'ack_cleanup_error') {
                        onDismissFailedClone(job.cloneJobId);
                      } else {
                        onRetryClone(job);
                      }
                    }}
                    data-testid={`clone-error-banner-${job.cloneJobId}`}
                  />
                  {job.error.recovery.kind !== 'ack_cleanup_error' ? (
                    <div className="cc-clone-error-actions">
                      {job.error.code === 'GIT_AUTH_FAILED' ? (
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => onRetryClone(job)}
                          data-testid={`clone-retry-${job.cloneJobId}`}
                        >
                          重试克隆
                        </Button>
                      ) : null}
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => onDismissFailedClone(job.cloneJobId)}
                        data-testid={`clone-dismiss-${job.cloneJobId}`}
                      >
                        关闭提示
                      </Button>
                    </div>
                  ) : null}
                </div>
              ) : (
                <div
                  key={job.cloneJobId}
                  className="cc-clone-card"
                  role="status"
                  data-testid={`clone-job-card-${job.cloneJobId}`}
                >
                  <div className="cc-clone-card-head">
                    <div className="cc-clone-card-url" translate="no">
                      <MiddleTruncate text={job.repoUrl} />
                    </div>
                    <Badge tone="accent" dot pulse>
                      克隆中
                    </Badge>
                  </div>
                  <div className="cc-clone-card-phase">
                    <span>
                      正在克隆仓库 · {job.phase}
                      {job.percent !== null ? ` ${job.percent}%` : ''}…
                    </span>
                  </div>
                  <div
                    className="cc-clone-progress-track"
                    role="progressbar"
                    aria-label="克隆进度"
                    aria-valuenow={job.percent ?? 0}
                    aria-valuemin={0}
                    aria-valuemax={100}
                  >
                    <div
                      className="cc-clone-progress-fill"
                      style={{
                        transform: `scaleX(${Math.max(0.06, Math.min(1, (job.percent ?? 8) / 100))})`,
                      }}
                    />
                  </div>
                  <div className="cc-clone-card-actions">
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={job.cancelling}
                      disabled={job.cancelling}
                      onClick={() => onCancelClone(job.cloneJobId)}
                      data-testid={`clone-cancel-${job.cloneJobId}`}
                    >
                      {job.cancelling ? '正在取消并清理目录…' : '取消并清理'}
                    </Button>
                  </div>
                </div>
              ),
            )}
          </div>
        ) : null}

        {projectsLoading && projects.length === 0 ? (
          <Skeleton
            rows={3}
            rowHeight={56}
            label="正在载入已注册项目…"
            data-testid="projects-skeleton"
          />
        ) : projects.length === 0 && cloneJobs.length === 0 ? (
          <EmptyState
            title="暂无已注册项目"
            description="注册宿主机本地 Git 仓库或直接克隆远程 URL 开始编码。"
            actionLabel="添加首个项目"
            onAction={onOpenAddProject}
            data-testid="projects-empty-state"
          />
        ) : (
          <div
            className="cc-project-list"
            role="list"
            onKeyDown={handleTreeKeyDown}
            data-testid="project-list"
          >
            {projects.map((project) => {
              const isSelected = project.projectId === activeProjectId;
              const projectTasks = tasks.filter((t) => t.projectId === project.projectId);
              const projectPendingTasks = pendingOfflineTasks.filter(
                (t) => t.projectId === project.projectId,
              );
              return (
                <div
                  key={project.projectId}
                  role="listitem"
                  className="cc-project-group"
                  data-testid={`project-group-${project.projectId}`}
                >
                  <div
                    className={`cc-project-row${isSelected ? ' cc-project-row--active' : ''}`}
                    data-testid={`project-row-${project.projectId}`}
                  >
                    <Button
                      variant="ghost"
                      size="md"
                      className="cc-project-select-btn"
                      aria-current={isSelected && !activeTaskId ? 'true' : undefined}
                      onClick={() => onSelectProject(project.projectId)}
                      data-testid={`project-item-${project.projectId}`}
                    >
                      <span className="cc-project-select-inner">
                        <span className="cc-project-name-line">
                          <span className="cc-project-name">{project.name}</span>
                          <Badge tone="neutral">
                            <span className="cc-project-branch-badge">
                              <span>默认分支：</span>
                              <span className="cc-project-branch-text" translate="no">
                                <MiddleTruncate text={project.defaultBranch} />
                              </span>
                            </span>
                          </Badge>
                        </span>
                        <span className="cc-project-path" translate="no">
                          <MiddleTruncate text={project.repoPath} />
                        </span>
                      </span>
                    </Button>
                    <IconButton
                      ariaLabel={`项目设置 ${project.name}`}
                      onClick={() => onOpenProjectSettings(project.projectId)}
                      data-testid={`project-settings-btn-${project.projectId}`}
                    >
                      <span aria-hidden="true">⚙</span>
                    </IconButton>
                  </div>

                  <div
                    className="cc-project-task-tree"
                    data-testid={`project-task-tree-${project.projectId}`}
                  >
                    {onOpenCreateTask ? (
                      <Button
                        variant="ghost"
                        size="sm"
                        className="cc-tree-new-task-btn"
                        onClick={() => onOpenCreateTask(project.projectId)}
                        data-testid={`project-new-task-btn-${project.projectId}`}
                      >
                        + 新建任务
                      </Button>
                    ) : null}

                    {projectPendingTasks.map((pending) => {
                      const revoking = revokingOfflineIds?.has(pending.clientCmdId) ?? false;
                      return (
                        <div
                          key={pending.clientCmdId}
                          className="cc-task-offline-row"
                          role="status"
                          data-testid={`offline-pending-task-${pending.clientCmdId}`}
                        >
                          <div className="cc-task-offline-head">
                            <span className="cc-task-tree-title">{pending.title}</span>
                            <Badge tone="warning" dot>
                              待同步
                            </Badge>
                          </div>
                          <div className="cc-task-offline-desc">
                            宿主机离线 · 新建任务指令已加密入队（上线后自动建 Worktree）
                          </div>
                          {onRevokeOfflineTask ? (
                            <div className="cc-task-offline-actions">
                              <Button
                                variant="ghost"
                                size="sm"
                                loading={revoking}
                                loadingDelayMs={150}
                                loadingLabel="正在撤回…"
                                disabled={revoking}
                                onClick={() => onRevokeOfflineTask(pending.clientCmdId)}
                                data-testid={`offline-pending-task-revoke-${pending.clientCmdId}`}
                              >
                                撤回
                              </Button>
                            </div>
                          ) : null}
                        </div>
                      );
                    })}

                    {projectTasks.length > 0 ? (
                      <div className="cc-task-tree-list" role="list">
                        {projectTasks.map((task) => {
                          const isTaskSelected = task.taskId === activeTaskId;
                          const statusMeta = getTaskStatusMeta(task.status);
                          const branchText = task.branchName ?? task.baseBranch ?? project.defaultBranch;
                          const activeEscalation =
                            task.teamTopology?.supervisor?.activeEscalation &&
                            !task.teamTopology.supervisor.activeEscalation.acknowledged
                              ? task.teamTopology.supervisor.activeEscalation
                              : null;
                          const dotTone = activeEscalation
                            ? 'danger'
                            : task.pendingApprovalCount > 0
                              ? 'warning'
                              : statusMeta.tone;
                          const dotPulse =
                            Boolean(activeEscalation) ||
                            task.pendingApprovalCount > 0 ||
                            statusMeta.pulse;
                          return (
                            <div
                              key={task.taskId}
                              role="listitem"
                              className="cc-task-tree-listitem"
                            >
                              <Button
                                variant="ghost"
                                size="sm"
                                className={`cc-task-tree-btn${isTaskSelected ? ' cc-task-tree-btn--active' : ''}`}
                                aria-current={isTaskSelected ? 'true' : undefined}
                                data-testid={`task-tree-item-${task.taskId}`}
                                onClick={() => onSelectTask?.(project.projectId, task.taskId)}
                              >
                                <span className="cc-task-tree-inner">
                                  <span className="cc-task-tree-top">
                                    <span
                                      className={`cc-task-status-dot cc-task-status-dot--${dotTone}${
                                        dotPulse ? ' cc-task-status-dot--pulse' : ''
                                      }`}
                                      data-testid={
                                        activeEscalation
                                          ? `task-escalation-dot-${task.taskId}`
                                          : task.pendingApprovalCount > 0 ||
                                              task.status === 'awaiting_approval'
                                            ? `task-pending-approval-dot-${task.taskId}`
                                            : undefined
                                      }
                                      aria-hidden="true"
                                    />
                                    <span className="cc-task-tree-title">{task.title}</span>
                                    {activeEscalation ? (
                                      <Badge
                                        tone="danger"
                                        data-testid={`task-escalation-badge-${task.taskId}`}
                                      >
                                        升级告警
                                      </Badge>
                                    ) : (
                                      <Badge
                                        tone={
                                          task.pendingApprovalCount > 0 ? 'warning' : statusMeta.tone
                                        }
                                        numeric={task.pendingApprovalCount > 0}
                                      >
                                        {task.pendingApprovalCount > 0
                                          ? `待审批 ${task.pendingApprovalCount}`
                                          : statusMeta.label}
                                      </Badge>
                                    )}
                                  </span>
                                  <span className="cc-task-tree-bottom">
                                    <span className="cc-task-tree-branch" translate="no">
                                      <MiddleTruncate text={branchText} />
                                    </span>
                                    <span className="cc-task-tree-mode-tag">
                                      {task.workMode === 'worktree' ? 'Worktree' : '主目录'}
                                    </span>
                                  </span>
                                </span>
                              </Button>
                            </div>
                          );
                        })}
                      </div>
                    ) : null}
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {onOpenCronAutomation ? (
          <div className="cc-project-cron-entry" data-testid="sidebar-cron-entry">
            <Button
              variant="secondary"
              size="sm"
              className="cc-project-cron-btn"
              onClick={onOpenCronAutomation}
              data-testid="sidebar-cron-automation-btn"
            >
              <span className="cc-project-cron-btn-inner">
                <span>定时自动化</span>
                {cronJobs.filter((j) => j.enabled).length > 0 ? (
                  <Badge tone="accent" numeric data-testid="sidebar-cron-enabled-count">
                    {cronJobs.filter((j) => j.enabled).length}
                  </Badge>
                ) : null}
              </span>
            </Button>
          </div>
        ) : null}

        {onRefreshExternalSessions && onCancelExternalScan && onSelectExternalSession ? (
          <ExternalSessionsRailSection
            hostId={hostId}
            hostAlias={hostAlias}
            sessions={externalSessions}
            scanPhase={externalScanPhase}
            scanError={externalScanError}
            isOffline={isOffline}
            selectedExternalId={selectedExternalId}
            onRefreshScan={onRefreshExternalSessions}
            onCancelScan={onCancelExternalScan}
            onSelectSession={onSelectExternalSession}
            onReconnectHost={onReconnectHost}
          />
        ) : null}
      </div>

      <SidebarQuotaHealthBar
        quotas={quotas}
        effectiveSettings={effectiveSettings}
        isOffline={isOffline}
        onOpenQuotaSettings={onOpenQuotaSettings}
      />
    </aside>
  );
});
