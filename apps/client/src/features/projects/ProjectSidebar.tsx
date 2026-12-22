import type { AppError, ProjectSummary } from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  MiddleTruncate,
  Skeleton,
} from '../../design-system';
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

export interface ProjectSidebarProps {
  hostAlias: string;
  projects: ProjectSummary[];
  projectsLoading: boolean;
  projectsError: AppError | null;
  activeProjectId: string | null;
  cloneJobs: ActiveCloneJobView[];
  onSelectProject: (projectId: string) => void;
  onOpenAddProject: () => void;
  onOpenProjectSettings: (projectId: string) => void;
  onCancelClone: (cloneJobId: string) => void;
  onRetryClone: (job: ActiveCloneJobView) => void;
  onDismissFailedClone: (cloneJobId: string) => void;
  onOpenHostDoctor: () => void;
  onRetryLoadProjects: () => void;
}

export function ProjectSidebar({
  hostAlias,
  projects,
  projectsLoading,
  projectsError,
  activeProjectId,
  cloneJobs,
  onSelectProject,
  onOpenAddProject,
  onOpenProjectSettings,
  onCancelClone,
  onRetryClone,
  onDismissFailedClone,
  onOpenHostDoctor,
  onRetryLoadProjects,
}: ProjectSidebarProps) {
  return (
    <aside className="cc-project-sidebar" aria-label="项目列表" data-testid="project-sidebar">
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
          <div className="cc-project-list" role="list" data-testid="project-list">
            {projects.map((project) => {
              const isSelected = project.projectId === activeProjectId;
              return (
                <div
                  key={project.projectId}
                  role="listitem"
                  className={`cc-project-row${isSelected ? ' cc-project-row--active' : ''}`}
                  data-testid={`project-row-${project.projectId}`}
                >
                  <Button
                    variant="ghost"
                    size="md"
                    className="cc-project-select-btn"
                    aria-current={isSelected ? 'true' : undefined}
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
              );
            })}
          </div>
        )}
      </div>
    </aside>
  );
}
