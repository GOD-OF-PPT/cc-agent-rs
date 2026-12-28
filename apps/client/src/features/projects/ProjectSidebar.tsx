import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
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
  QuietContactFooter,
  Skeleton,
} from '../../design-system';
import { ExternalSessionsRailSection } from '../external-sessions';
import { SidebarQuotaHealthBar } from '../quota';
import { getHarnessShortTag, getTaskStatusMeta } from '../tasks/taskValidation';
import './Projects.css';

const SIDEBAR_ICON_INBOX = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M2.25 9.25L3.75 3.75H12.25L13.75 9.25V12.25C13.75 12.8 13.3 13.25 12.75 13.25H3.25C2.7 13.25 2.25 12.8 2.25 12.25V9.25Z"
      stroke="currentColor"
      strokeWidth="1.3"
      strokeLinejoin="round"
    />
    <path
      d="M2.25 9.25H5.5L6.5 10.75H9.5L10.5 9.25H13.75"
      stroke="currentColor"
      strokeWidth="1.3"
      strokeLinejoin="round"
    />
  </svg>
);
const SIDEBAR_ICON_KANBAN = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <rect x="2.25" y="2.75" width="3" height="10.5" rx="0.75" stroke="currentColor" strokeWidth="1.3" />
    <rect x="6.5" y="2.75" width="3" height="7.5" rx="0.75" stroke="currentColor" strokeWidth="1.3" />
    <rect x="10.75" y="2.75" width="3" height="9" rx="0.75" stroke="currentColor" strokeWidth="1.3" />
  </svg>
);
const SIDEBAR_ICON_PLUS = (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path d="M8 3.25V12.75M3.25 8H12.75" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
  </svg>
);
const SIDEBAR_ICON_SLIDERS = (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M2.75 4.75H6.25M9.75 4.75H13.25M2.75 11.25H8.25M11.75 11.25H13.25"
      stroke="currentColor"
      strokeWidth="1.3"
      strokeLinecap="round"
    />
    <circle cx="8" cy="4.75" r="1.5" stroke="currentColor" strokeWidth="1.3" />
    <circle cx="10" cy="11.25" r="1.5" stroke="currentColor" strokeWidth="1.3" />
  </svg>
);
const SIDEBAR_ICON_CLOCK = (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <circle cx="8" cy="8" r="5.5" stroke="currentColor" strokeWidth="1.25" />
    <path d="M8 5V8L10 9.5" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
  </svg>
);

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
  onOpenGlobalQuotaDashboard?: () => void;
  onArchiveTask?: (
    taskId: string,
    archive: boolean,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineArchive?: (clientCmdId: string) => Promise<void>;
  onOpenOfflineQueue?: () => void;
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
  /** Desktop OS Vibrancy/Mica optical translucency flag (`S-31` §四 4.1). */
  desktopVibrancy?: boolean;
  /** Optional desktop primary navigation rail entries matching Boards 02 & 03. */
  unmutedInboxCount?: number;
  totalKanbanTasksCount?: number;
  desktopMainView?: 'stream' | 'kanban';
  onOpenUnifiedInbox?: () => void;
  onSelectMainView?: (view: 'stream' | 'kanban') => void;
  /** Renders the compact `QuietContactFooter` anchored at the bottom of the desktop sidebar. */
  showContactFooter?: boolean;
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
  onOpenGlobalQuotaDashboard,
  onArchiveTask,
  onRevokeOfflineArchive,
  onOpenOfflineQueue,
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
  desktopVibrancy = false,
  unmutedInboxCount = 0,
  totalKanbanTasksCount = 0,
  desktopMainView = 'stream',
  onOpenUnifiedInbox,
  onSelectMainView,
  showContactFooter = false,
}: ProjectSidebarProps) {
  const [showArchived, setShowArchived] = useState(false);
  const [pendingArchive, setPendingArchive] = useState<{
    taskId: string;
    archive: boolean;
    phase: 'silent' | 'inline' | 'stalled';
  } | null>(null);
  const [offlineArchiveNotice, setOfflineArchiveNotice] = useState<{
    taskId: string;
    clientCmdId: string;
  } | null>(null);
  const [revokingArchiveCmdId, setRevokingArchiveCmdId] = useState<string | null>(null);
  const [archiveError, setArchiveError] = useState<AppError | null>(null);

  const archiveSeqRef = useRef(0);
  const archiveRevokeSeqRef = useRef(0);
  const unmountedRef = useRef(false);
  const archiveInlineTimerRef = useRef<number | null>(null);
  const archiveStalledTimerRef = useRef<number | null>(null);

  const clearArchiveTimers = useCallback(() => {
    if (archiveInlineTimerRef.current !== null) {
      window.clearTimeout(archiveInlineTimerRef.current);
      archiveInlineTimerRef.current = null;
    }
    if (archiveStalledTimerRef.current !== null) {
      window.clearTimeout(archiveStalledTimerRef.current);
      archiveStalledTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      archiveSeqRef.current += 1;
      archiveRevokeSeqRef.current += 1;
      clearArchiveTimers();
    };
  }, [clearArchiveTimers]);

  useEffect(() => {
    archiveSeqRef.current += 1;
    archiveRevokeSeqRef.current += 1;
    clearArchiveTimers();
    setPendingArchive(null);
    setOfflineArchiveNotice(null);
    setRevokingArchiveCmdId(null);
    setArchiveError(null);
  }, [hostId, clearArchiveTimers]);

  const executeSidebarArchive = useCallback(
    async (taskId: string, archive: boolean, preferOfflineMailbox = false) => {
      if (!onArchiveTask) return;
      const seq = ++archiveSeqRef.current;
      clearArchiveTimers();
      setArchiveError(null);
      setPendingArchive({ taskId, archive, phase: 'silent' });

      archiveInlineTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && archiveSeqRef.current === seq) {
          setPendingArchive((prev) => (prev ? { ...prev, phase: 'inline' } : null));
        }
      }, 150);
      archiveStalledTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && archiveSeqRef.current === seq) {
          setPendingArchive((prev) => (prev ? { ...prev, phase: 'stalled' } : null));
        }
      }, 5_000);

      try {
        const res = await onArchiveTask(taskId, archive, { preferOfflineMailbox });
        if (unmountedRef.current || archiveSeqRef.current !== seq) return;
        clearArchiveTimers();
        setPendingArchive(null);
        if (res.queuedOffline) {
          setOfflineArchiveNotice({ taskId, clientCmdId: res.clientCmdId });
        } else {
          setOfflineArchiveNotice(null);
        }
      } catch (err) {
        if (unmountedRef.current || archiveSeqRef.current !== seq) return;
        clearArchiveTimers();
        setPendingArchive(null);
        const appErr: AppError =
          typeof err === 'object' &&
          err !== null &&
          'code' in err &&
          'summary' in err &&
          'recovery' in err
            ? (err as AppError)
            : {
                code: 'INTERNAL_ERROR',
                summary: '更新任务归档状态失败，请稍后重试',
                hostId: hostAlias,
                harness: null,
                recovery: { kind: 'retry_operation', label: '关闭提示' },
              };
        setArchiveError(appErr);
      }
    },
    [clearArchiveTimers, hostAlias, onArchiveTask],
  );

  const handleCancelStalledSidebarArchive = useCallback(() => {
    archiveSeqRef.current += 1;
    clearArchiveTimers();
    setPendingArchive(null);
  }, [clearArchiveTimers]);

  const handleRevokeSidebarArchive = useCallback(async () => {
    if (!offlineArchiveNotice || !onRevokeOfflineArchive) return;
    const cmdId = offlineArchiveNotice.clientCmdId;
    const seq = ++archiveRevokeSeqRef.current;
    setRevokingArchiveCmdId(cmdId);
    setArchiveError(null);
    try {
      await onRevokeOfflineArchive(cmdId);
      if (unmountedRef.current || archiveRevokeSeqRef.current !== seq) return;
      setOfflineArchiveNotice(null);
    } catch (err) {
      if (unmountedRef.current || archiveRevokeSeqRef.current !== seq) return;
      const appErr: AppError =
        typeof err === 'object' &&
        err !== null &&
        'code' in err &&
        'summary' in err &&
        'recovery' in err
          ? (err as AppError)
          : {
              code: 'INTERNAL_ERROR',
              summary: '撤回离线归档指令失败，请刷新离线队列确认',
              hostId: hostAlias,
              harness: null,
              recovery: { kind: 'manage_offline_queue', label: '管理离线队列' },
            };
      setArchiveError(appErr);
    } finally {
      if (!unmountedRef.current && archiveRevokeSeqRef.current === seq) {
        setRevokingArchiveCmdId(null);
      }
    }
  }, [hostAlias, offlineArchiveNotice, onRevokeOfflineArchive]);

  const archivedTasksCount = useMemo(
    () => tasks.filter((t) => Boolean(t.archivedAtMs)).length,
    [tasks],
  );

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

  const projectsTreeBodyNode = useMemo(
    () => (
      <>
        {projectsError ? (
          <ErrorBanner
            summary={projectsError.summary}
            hostLabel={projectsError.hostId ?? hostAlias}
            recoveryLabel={projectsError.recovery.label || '重试读取'}
            onRecover={onRetryLoadProjects}
            data-testid="projects-load-error-banner"
          />
        ) : null}

        {pendingArchive?.phase === 'stalled' ? (
          <div
            className="cc-sidebar-archive-notice"
            role="alert"
            data-testid="sidebar-archive-stalled-banner"
          >
            <span>正在更新任务归档状态（已超过 5 s），可转入离线信箱或取消等待</span>
            <div className="cc-sidebar-archive-notice-actions">
              <Button
                variant="primary"
                size="sm"
                onClick={() => {
                  void executeSidebarArchive(pendingArchive.taskId, pendingArchive.archive, true);
                }}
                data-testid="sidebar-archive-stalled-queue-offline"
              >
                转入离线信箱
              </Button>
              <Button
                variant="secondary"
                size="sm"
                onClick={handleCancelStalledSidebarArchive}
                data-testid="sidebar-archive-stalled-cancel"
              >
                取消等待
              </Button>
            </div>
          </div>
        ) : null}

        {offlineArchiveNotice ? (
          <div
            className="cc-sidebar-archive-notice"
            role="status"
            data-testid="sidebar-archive-offline-queued-banner"
          >
            <span>{`${hostAlias} 当前离线，任务归档指令已加密暂存至离线信箱`}</span>
            {onRevokeOfflineArchive ? (
              <div className="cc-sidebar-archive-notice-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  loading={revokingArchiveCmdId === offlineArchiveNotice.clientCmdId}
                  loadingDelayMs={150}
                  loadingLabel="正在撤回…"
                  disabled={revokingArchiveCmdId !== null}
                  onClick={() => {
                    void handleRevokeSidebarArchive();
                  }}
                  data-testid="sidebar-archive-offline-revoke-btn"
                >
                  撤回
                </Button>
              </div>
            ) : null}
          </div>
        ) : null}

        {archiveError ? (
          <ErrorBanner
            stacked
            summary={archiveError.summary}
            hostLabel={archiveError.hostId ?? hostAlias}
            recoveryLabel={
              archiveError.code === 'MAILBOX_QUOTA_EXCEEDED'
                ? '管理离线队列'
                : archiveError.recovery.label || '关闭提示'
            }
            onRecover={() => {
              if (archiveError.code === 'MAILBOX_QUOTA_EXCEEDED' && onOpenOfflineQueue) {
                onOpenOfflineQueue();
              }
              setArchiveError(null);
            }}
            data-testid="sidebar-archive-error-banner"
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
              const projectTasks = tasks.filter(
                (t) => t.projectId === project.projectId && (showArchived || !t.archivedAtMs),
              );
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
                      title={`${project.name} · ${project.defaultBranch} (${project.repoPath})`}
                      aria-current={isSelected && !activeTaskId ? 'true' : undefined}
                      onClick={() => onSelectProject(project.projectId)}
                      data-testid={`project-item-${project.projectId}`}
                    >
                      <span className="cc-project-select-inner">
                        <span className="cc-project-name-line">
                          <svg
                            className={`cc-project-folder-icon${isSelected ? ' cc-project-folder-icon--active' : ''}`}
                            width="13"
                            height="13"
                            viewBox="0 0 16 16"
                            fill="none"
                            aria-hidden="true"
                          >
                            <path
                              d="M2.25 4.25C2.25 3.7 2.7 3.25 3.25 3.25H6.15L7.4 4.75H12.75C13.3 4.75 13.75 5.2 13.75 5.75V11.75C13.75 12.3 13.3 12.75 12.75 12.75H3.25C2.7 12.75 2.25 12.3 2.25 11.75V4.25Z"
                              stroke="currentColor"
                              strokeWidth="1.25"
                              strokeLinejoin="round"
                            />
                          </svg>
                          <span className="cc-project-name">{project.name}</span>
                          <span className="cc-project-branch-inline" translate="no">
                            <MiddleTruncate text={project.defaultBranch} />
                          </span>
                        </span>
                        {isSelected ? (
                          <span className="cc-project-path" translate="no">
                            <MiddleTruncate text={project.repoPath} />
                          </span>
                        ) : null}
                      </span>
                    </Button>
                    <div className="cc-project-row-actions">
                      {onOpenCreateTask ? (
                        <IconButton
                          ariaLabel={`在 ${project.name} 下新建任务`}
                          onClick={() => onOpenCreateTask(project.projectId)}
                          data-testid={`project-new-task-btn-${project.projectId}`}
                        >
                          {SIDEBAR_ICON_PLUS}
                        </IconButton>
                      ) : null}
                      <IconButton
                        ariaLabel={`项目设置 ${project.name}`}
                        onClick={() => onOpenProjectSettings(project.projectId)}
                        data-testid={`project-settings-btn-${project.projectId}`}
                      >
                        {SIDEBAR_ICON_SLIDERS}
                      </IconButton>
                    </div>
                  </div>

                  <div
                    className="cc-project-task-tree"
                    data-testid={`project-task-tree-${project.projectId}`}
                  >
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
                          const isArchived = Boolean(task.archivedAtMs);
                          const isConcluded =
                            task.status === 'completed' ||
                            task.status === 'failed' ||
                            task.status === 'cancelled';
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
                                        dotPulse ? ' cc-task-status-dot--pulse cc-task-status-dot--halo' : ''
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
                                    <span
                                      className={`cc-task-tree-title${
                                        isTaskSelected ? ' cc-task-tree-title--active' : ''
                                      }`}
                                    >
                                      {task.title}
                                    </span>
                                    {activeEscalation ? (
                                      <Badge
                                        tone="danger"
                                        data-testid={`task-escalation-badge-${task.taskId}`}
                                      >
                                        升级告警
                                      </Badge>
                                    ) : task.pendingApprovalCount > 0 ? (
                                      <Badge tone="warning" numeric>
                                        {`待审批 ${task.pendingApprovalCount}`}
                                      </Badge>
                                    ) : null}
                                  </span>
                                  <span className="cc-task-tree-bottom">
                                    <span className="cc-task-tree-meta-left">
                                      <span
                                        className={`cc-task-harness-tag cc-task-harness-tag--${task.defaultTriple.harness}`}
                                        translate="no"
                                      >
                                        {getHarnessShortTag(task.defaultTriple.harness)}
                                      </span>
                                      <span className="cc-task-meta-dot" aria-hidden="true">
                                        ·
                                      </span>
                                      <span className="cc-task-tree-branch" translate="no">
                                        <MiddleTruncate text={branchText} />
                                      </span>
                                    </span>
                                    <span
                                      className={`cc-task-tree-status-caption cc-task-tree-status-caption--${
                                        isArchived
                                          ? 'muted'
                                          : task.status === 'completed'
                                            ? 'success'
                                            : task.status === 'failed'
                                              ? 'danger'
                                              : task.status === 'running' || task.status === 'planning'
                                                ? 'accent'
                                                : 'muted'
                                      }`}
                                    >
                                      {isArchived
                                        ? '已归档'
                                        : task.status === 'completed'
                                          ? '✓ 已完成'
                                          : statusMeta.label}
                                    </span>
                                  </span>
                                </span>
                              </Button>
                              {onArchiveTask && isConcluded ? (
                                <Button
                                  variant="ghost"
                                  size="sm"
                                  className="cc-task-tree-archive-btn"
                                  loading={
                                    pendingArchive?.taskId === task.taskId &&
                                    pendingArchive.phase !== 'stalled'
                                  }
                                  loadingDelayMs={150}
                                  loadingLabel="正在更新任务归档状态…"
                                  disabled={pendingArchive !== null}
                                  onClick={() => {
                                    void executeSidebarArchive(task.taskId, !isArchived, false);
                                  }}
                                  data-testid={`sidebar-task-archive-btn-${task.taskId}`}
                                >
                                  {isArchived ? '取消归档' : '归档'}
                                </Button>
                              ) : null}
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

        {archivedTasksCount > 0 ? (
          <div className="cc-project-archive-toggle-wrap">
            <Button
              variant={showArchived ? 'secondary' : 'ghost'}
              size="sm"
              role="switch"
              aria-checked={showArchived}
              className="cc-project-archive-toggle-btn cc-tabular"
              onClick={() => setShowArchived((prev) => !prev)}
              data-testid="sidebar-toggle-show-archived"
            >
              {`显示已归档（${archivedTasksCount}）`}
            </Button>
          </div>
        ) : null}
      </>
    ),
    [
      projectsError,
      hostAlias,
      onRetryLoadProjects,
      pendingArchive,
      executeSidebarArchive,
      handleCancelStalledSidebarArchive,
      offlineArchiveNotice,
      onRevokeOfflineArchive,
      revokingArchiveCmdId,
      handleRevokeSidebarArchive,
      archiveError,
      onOpenOfflineQueue,
      cloneJobs,
      onOpenHostDoctor,
      onDismissFailedClone,
      onRetryClone,
      onCancelClone,
      projectsLoading,
      projects,
      onOpenAddProject,
      handleTreeKeyDown,
      activeProjectId,
      tasks,
      showArchived,
      pendingOfflineTasks,
      activeTaskId,
      onSelectProject,
      onOpenCreateTask,
      onOpenProjectSettings,
      revokingOfflineIds,
      onRevokeOfflineTask,
      onSelectTask,
      onArchiveTask,
      archivedTasksCount,
    ],
  );

  const cronSectionNode = useMemo(
    () =>
      onOpenCronAutomation ? (
        <div className="cc-project-cron-entry" data-testid="sidebar-cron-entry">
          <Button
            variant="ghost"
            size="sm"
            className="cc-project-cron-btn"
            onClick={onOpenCronAutomation}
            data-testid="sidebar-cron-automation-btn"
          >
            <span className="cc-project-cron-btn-inner">
              <span className="cc-sidebar-nav-item-left">
                {SIDEBAR_ICON_CLOCK}
                <span>定时自动化</span>
              </span>
              {cronJobs.filter((j) => j.enabled).length > 0 ? (
                <Badge tone="accent" numeric data-testid="sidebar-cron-enabled-count">
                  {cronJobs.filter((j) => j.enabled).length}
                </Badge>
              ) : null}
            </span>
          </Button>
        </div>
      ) : null,
    [onOpenCronAutomation, cronJobs],
  );

  const externalSessionsSectionNode = useMemo(
    () =>
      onRefreshExternalSessions && onCancelExternalScan && onSelectExternalSession ? (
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
      ) : null,
    [
      onRefreshExternalSessions,
      onCancelExternalScan,
      onSelectExternalSession,
      hostId,
      hostAlias,
      externalSessions,
      externalScanPhase,
      externalScanError,
      isOffline,
      selectedExternalId,
      onReconnectHost,
    ],
  );

  const quotaHealthBarNode = useMemo(
    () => (
      <SidebarQuotaHealthBar
        quotas={quotas}
        effectiveSettings={effectiveSettings}
        isOffline={isOffline}
        onOpenQuotaSettings={onOpenQuotaSettings}
        onOpenGlobalQuotaDashboard={onOpenGlobalQuotaDashboard}
      />
    ),
    [quotas, effectiveSettings, isOffline, onOpenQuotaSettings, onOpenGlobalQuotaDashboard],
  );

  const contactFooterNode = useMemo(
    () =>
      showContactFooter ? (
        <div className="cc-project-sidebar-footer">
          <QuietContactFooter compact />
        </div>
      ) : null,
    [showContactFooter],
  );

  return (
    <aside
      className="cc-project-sidebar cc-native-vibrancy-sidebar"
      aria-label="项目与任务列表"
      data-vibrancy={desktopVibrancy ? 'active' : 'solid-fallback'}
      data-testid="project-sidebar"
    >
      {onOpenUnifiedInbox || onSelectMainView ? (
        <nav className="cc-sidebar-primary-nav" aria-label="工作区快捷导航">
          {onOpenUnifiedInbox ? (
            <Button
              variant="ghost"
              size="sm"
              className="cc-sidebar-nav-item"
              onClick={onOpenUnifiedInbox}
              data-testid="sidebar-nav-inbox-btn"
            >
              <span className="cc-sidebar-nav-item-inner">
                <span className="cc-sidebar-nav-item-left">
                  {SIDEBAR_ICON_INBOX}
                  <span>待办收件箱</span>
                </span>
                {unmutedInboxCount > 0 ? (
                  <Badge tone="danger" numeric>
                    {unmutedInboxCount}
                  </Badge>
                ) : null}
              </span>
            </Button>
          ) : null}
          {onSelectMainView ? (
            <Button
              variant="ghost"
              size="sm"
              className={`cc-sidebar-nav-item${desktopMainView === 'kanban' ? ' cc-sidebar-nav-item--active' : ''}`}
              onClick={() => onSelectMainView(desktopMainView === 'kanban' ? 'stream' : 'kanban')}
              data-testid="sidebar-nav-kanban-btn"
            >
              <span className="cc-sidebar-nav-item-inner">
                <span className="cc-sidebar-nav-item-left">
                  {SIDEBAR_ICON_KANBAN}
                  <span>全局多机看板</span>
                </span>
                {totalKanbanTasksCount > 0 ? (
                  <Badge tone="neutral" numeric>
                    {totalKanbanTasksCount}
                  </Badge>
                ) : null}
              </span>
            </Button>
          ) : null}
        </nav>
      ) : null}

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
          variant="ghost"
          size="sm"
          className="cc-project-add-btn"
          onClick={onOpenAddProject}
          data-testid="sidebar-add-project-btn"
        >
          + 添加项目
        </Button>
      </div>

      <div className="cc-project-sidebar-body">
        {projectsTreeBodyNode}
        {cronSectionNode}
        {externalSessionsSectionNode}
      </div>

      {quotaHealthBarNode}
      {contactFooterNode}
    </aside>
  );
});
