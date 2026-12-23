import { useRef, useState } from 'react';
import type { AppError, HostDoctorReport, TaskDetail } from '../../bridge/generated';
import { Badge, Button, ErrorBanner, Kbd, MiddleTruncate } from '../../design-system';
import { SessionTrustOverlay } from '../approvals';
import {
  LAB_MOCK_ENABLED,
  MOCK_DEV_MODEL_ID,
  getPermissionLevelLabel,
  getTaskStatusMeta,
  getWorkModeLabel,
  isCancellableTaskStatus,
  parseHarnessDoctorReadiness,
} from './taskValidation';
import './Tasks.css';

export interface TaskWorkspaceHeaderProps {
  task: TaskDetail;
  hostAlias: string;
  doctorReport?: HostDoctorReport | null;
  cancelling: boolean;
  cancelError: AppError | null;
  onCancelTask: () => void;
  onRetryCancelTask: () => void;
  onOpenHostDoctor?: () => void;
  onRevokeSessionTrust?: (ruleId: string | null) => Promise<void>;
  isMobile?: boolean;
  mobileActivePane?: 'stream' | 'diff' | 'pty';
  onSelectMobilePane?: (pane: 'stream' | 'diff' | 'pty') => void;
  diffInspectorOpen?: boolean;
  onToggleDiffInspector?: () => void;
  diffChangedFileCount?: number;
  diffDraftCommentCount?: number;
  ptyActive?: boolean;
  onOpenDisposeTask?: () => void;
  disposeDisabledReason?: string;
}

export function TaskWorkspaceHeader({
  task,
  hostAlias,
  doctorReport = null,
  cancelling,
  cancelError,
  onCancelTask,
  onRetryCancelTask,
  onOpenHostDoctor,
  onRevokeSessionTrust,
  isMobile = false,
  mobileActivePane = 'stream',
  onSelectMobilePane,
  diffInspectorOpen = false,
  onToggleDiffInspector,
  diffChangedFileCount = 0,
  diffDraftCommentCount = 0,
  ptyActive = false,
  onOpenDisposeTask,
  disposeDisabledReason,
}: TaskWorkspaceHeaderProps) {
  const [trustOpen, setTrustOpen] = useState(false);
  const trustAnchorRef = useRef<HTMLDivElement | null>(null);
  const statusMeta = getTaskStatusMeta(task.status);
  const canCancel = isCancellableTaskStatus(task.status);
  const branchText = task.branchName ?? task.baseBranch ?? 'main';
  const activeHarness = task.defaultTriple.harness === 'agy' ? 'agy' : 'claude';
  const harnessReadiness = parseHarnessDoctorReadiness(doctorReport, activeHarness);
  const isMockTask = LAB_MOCK_ENABLED && task.defaultTriple.modelId === MOCK_DEV_MODEL_ID;
  const showHarnessGuard =
    !isMockTask &&
    (task.defaultTriple.harness === 'claude' || task.defaultTriple.harness === 'agy') &&
    !harnessReadiness.ready;
  const executorBadgeLabel = isMockTask
    ? 'Mock'
    : task.defaultTriple.harness === 'agy'
      ? `Antigravity · ${task.defaultTriple.modelId}`
      : `Claude Code · ${task.defaultTriple.modelId}`;
  const executorBadgeTone = isMockTask
    ? 'neutral'
    : showHarnessGuard
      ? 'warning'
      : task.defaultTriple.harness === 'agy'
        ? 'agy'
        : 'claude';
  const trustRules = task.sessionTrustRules ?? [];

  return (
    <header className="cc-task-header" data-testid="task-workspace-header">
      <div className="cc-task-header-main">
        <div className="cc-task-header-info">
          <div className="cc-task-header-title-row">
            <h1 className="cc-task-header-title" data-testid="task-header-title">
              {task.title}
            </h1>
            <Badge
              tone={statusMeta.tone}
              dot
              pulse={statusMeta.pulse}
              data-testid="task-header-status-badge"
            >
              {statusMeta.label}
            </Badge>
          </div>
          <div className="cc-task-header-meta">
            <Badge
              tone={executorBadgeTone}
              dot
              data-testid="task-header-executor-badge"
            >
              <span translate="no">{executorBadgeLabel}</span>
            </Badge>
            <Badge
              tone={task.workMode === 'worktree' ? 'success' : 'neutral'}
              data-testid="task-header-work-mode"
            >
              {getWorkModeLabel(task.workMode)}
            </Badge>
            <span className="cc-task-header-branch" translate="no" data-testid="task-header-branch">
              <MiddleTruncate text={branchText} />
            </span>
            <Badge tone="neutral" data-testid="task-header-permission">
              {getPermissionLevelLabel(task.permissionLevel)}
            </Badge>
            {trustRules.length >= 1 && onRevokeSessionTrust ? (
              <div ref={trustAnchorRef}>
                <Button
                  variant="secondary"
                  size="sm"
                  className="cc-task-trust-trigger"
                  onClick={() => setTrustOpen((prev) => !prev)}
                  data-testid="task-header-trust-trigger"
                >
                  {`已临时信任 ${trustRules.length} 项 ▾`}
                </Button>
              </div>
            ) : null}
          </div>
        </div>

        <div className="cc-task-header-actions">
          {!isMobile && onToggleDiffInspector ? (
            <Button
              variant={diffInspectorOpen ? 'secondary' : 'ghost'}
              size="sm"
              onClick={onToggleDiffInspector}
              aria-pressed={diffInspectorOpen}
              data-testid="task-header-diff-toggle-btn"
            >
              <span className="cc-task-diff-toggle-inner">
                <span>{diffInspectorOpen ? '收起 Diff' : 'Diff 审阅'}</span>
                {diffChangedFileCount > 0 ? (
                  <Badge tone="neutral" numeric>
                    {diffChangedFileCount}
                  </Badge>
                ) : null}
                {diffDraftCommentCount > 0 ? (
                  <Badge tone="warning" numeric>
                    {diffDraftCommentCount}
                  </Badge>
                ) : null}
                <Kbd keys={['Mod', '\\']} />
              </span>
            </Button>
          ) : null}
          {showHarnessGuard && onOpenHostDoctor ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={onOpenHostDoctor}
              data-testid="task-header-open-doctor-btn"
            >
              打开环境体检
            </Button>
          ) : null}
          {task.status !== 'cancelled' && onOpenDisposeTask ? (
            <Button
              variant="primary"
              size="sm"
              disabled={Boolean(disposeDisabledReason)}
              disabledReason={disposeDisabledReason}
              onClick={onOpenDisposeTask}
              data-testid="task-header-dispose-btn"
            >
              交付收尾
            </Button>
          ) : null}
          {canCancel ? (
            <Button
              variant="danger"
              size="sm"
              armToConfirm={{
                armedLabel: '再次点击确认取消任务',
                timeoutMs: 3000,
              }}
              loading={cancelling}
              loadingDelayMs={150}
              loadingLabel="正在取消任务…"
              disabled={cancelling}
              onClick={onCancelTask}
              data-testid="task-header-cancel-btn"
            >
              取消任务
            </Button>
          ) : null}
        </div>
      </div>

      {isMobile && onSelectMobilePane ? (
        <div
          className="cc-mobile-pane-switcher"
          role="tablist"
          aria-label="任务视图切换"
          data-testid="mobile-pane-switcher"
        >
          <Button
            variant={mobileActivePane === 'stream' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'stream'}
            role="tab"
            onClick={() => onSelectMobilePane('stream')}
            data-testid="mobile-pane-tab-stream"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>会话流</span>
            </span>
          </Button>
          <Button
            variant={mobileActivePane === 'diff' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'diff'}
            role="tab"
            onClick={() => onSelectMobilePane('diff')}
            data-testid="mobile-pane-tab-diff"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>Diff 审阅</span>
              {diffChangedFileCount > 0 ? (
                <Badge tone="neutral" numeric>
                  {diffChangedFileCount}
                </Badge>
              ) : null}
              {diffDraftCommentCount > 0 ? (
                <Badge tone="warning" numeric>
                  {diffDraftCommentCount}
                </Badge>
              ) : null}
            </span>
          </Button>
          <Button
            variant={mobileActivePane === 'pty' ? 'secondary' : 'ghost'}
            size="sm"
            className="cc-mobile-pane-tab"
            aria-selected={mobileActivePane === 'pty'}
            role="tab"
            onClick={() => onSelectMobilePane('pty')}
            data-testid="mobile-pane-tab-pty"
          >
            <span className="cc-mobile-pane-tab-inner">
              <span>终端</span>
              {ptyActive ? (
                <span
                  className="cc-pty-tab-live-dot"
                  aria-label="终端运行中"
                  data-testid="pty-tab-live-dot"
                />
              ) : null}
            </span>
          </Button>
        </div>
      ) : null}

      {cancelError ? (
        <ErrorBanner
          summary={cancelError.summary}
          hostLabel={cancelError.hostId ?? hostAlias}
          recoveryLabel={cancelError.recovery.label || '重试取消'}
          onRecover={onRetryCancelTask}
          data-testid="task-cancel-error-banner"
        />
      ) : null}

      {onRevokeSessionTrust ? (
        <SessionTrustOverlay
          open={trustOpen}
          onClose={() => setTrustOpen(false)}
          anchorRef={trustAnchorRef}
          hostAlias={hostAlias}
          rules={trustRules}
          onRevokeRule={onRevokeSessionTrust}
        />
      ) : null}
    </header>
  );
}
