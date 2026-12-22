import { useRef, useState } from 'react';
import type { AppError, HostDoctorReport, TaskDetail } from '../../bridge/generated';
import { Badge, Button, ErrorBanner, MiddleTruncate } from '../../design-system';
import { SessionTrustOverlay } from '../approvals';
import {
  LAB_MOCK_ENABLED,
  MOCK_DEV_MODEL_ID,
  getPermissionLevelLabel,
  getTaskStatusMeta,
  getWorkModeLabel,
  isCancellableTaskStatus,
  parseClaudeDoctorReadiness,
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
}: TaskWorkspaceHeaderProps) {
  const [trustOpen, setTrustOpen] = useState(false);
  const trustAnchorRef = useRef<HTMLDivElement | null>(null);
  const statusMeta = getTaskStatusMeta(task.status);
  const canCancel = isCancellableTaskStatus(task.status);
  const branchText = task.branchName ?? task.baseBranch ?? 'main';
  const claudeReadiness = parseClaudeDoctorReadiness(doctorReport);
  const isMockTask = LAB_MOCK_ENABLED && task.defaultTriple.modelId === MOCK_DEV_MODEL_ID;
  const showClaudeGuard =
    !isMockTask && task.defaultTriple.harness === 'claude' && !claudeReadiness.ready;
  const executorBadgeLabel = isMockTask
    ? 'Mock'
    : `Claude Code · ${task.defaultTriple.modelId}`;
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
              tone={isMockTask ? 'neutral' : showClaudeGuard ? 'warning' : 'claude'}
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
          {showClaudeGuard && onOpenHostDoctor ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={onOpenHostDoctor}
              data-testid="task-header-open-doctor-btn"
            >
              打开环境体检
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
