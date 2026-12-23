import type { AppError, RollbackStrategy } from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
} from '../../design-system';
import '../disposal/TaskDisposal.css';

export interface RollbackConfirmCardProps {
  targetTurnSeq: number;
  hostAlias: string;
  rollingBack: boolean;
  driftError: AppError | null;
  generalError: AppError | null;
  onConfirmStrategy: (strategy: RollbackStrategy) => void;
  onCancel: () => void;
}

/**
 * Inline Single-Turn Checkpoint Rollback Confirmation & External Drift Resolution Card
 * (`S-16` / `FD-4` §4.2 / `B-05`).
 *
 * - Always discloses `B-05` local-files-only boundary before destructive rollback.
 * - Requires `Arm-to-Confirm` on both initial rollback and `ForceOverwriteAll` (`S-16` §4.1 row 3).
 */
export function RollbackConfirmCard({
  targetTurnSeq,
  hostAlias,
  rollingBack,
  driftError,
  generalError,
  onConfirmStrategy,
  onCancel,
}: RollbackConfirmCardProps) {
  const driftedFiles = driftError?.driftConflict?.driftedFiles ?? [];

  if (driftError) {
    return (
      <ResponsiveOverlay
        open
        onClose={onCancel}
        title={`外部编辑器手改漂移（第 ${targetTurnSeq} 轮）`}
        altitude="overlay"
        desktopVariant="modal"
        data-testid="rollback-drift-overlay"
      >
        <section
          className="cc-rollback-card"
          aria-label="外部编辑器手改漂移处理"
          data-testid="rollback-drift-card"
        >
          <ErrorBanner
            summary={driftError.summary}
            hostLabel={driftError.hostId ?? hostAlias}
            recoveryLabel="仅回滚其余文件"
            onRecover={() => onConfirmStrategy('keep_external_edits')}
            data-testid="rollback-drift-banner"
          />
          {driftedFiles.length > 0 ? (
            <ul className="cc-disposal-file-list" data-testid="rollback-drifted-file-list">
              {driftedFiles.map((relPath) => (
                <li
                  key={relPath}
                  className="cc-disposal-file-item"
                  translate="no"
                  data-testid="rollback-drifted-file-item"
                >
                  <MiddleTruncate text={relPath} />
                </li>
              ))}
            </ul>
          ) : null}
          <p className="cc-rollback-b05-note" data-testid="rollback-b05-disclosure">
            边界说明（B-05）：回滚仅还原当前任务本地 Worktree 文件，不撤销外部网络请求、数据库写入或已推送至远端的副作用。
          </p>
          <div className="cc-rollback-card-actions">
            <Button
              variant="primary"
              size="sm"
              loading={rollingBack}
              loadingDelayMs={150}
              loadingLabel="正在还原工作区文件…"
              disabled={rollingBack}
              onClick={() => onConfirmStrategy('keep_external_edits')}
              data-testid="rollback-keep-external-btn"
            >
              仅回滚其余文件（保留我的手改）
            </Button>
            <Button
              variant="danger"
              size="sm"
              armToConfirm={{
                armedLabel: '再次点击确认强制全量回滚（放弃我的手改）',
                timeoutMs: 3000,
              }}
              loading={rollingBack}
              loadingDelayMs={150}
              loadingLabel="正在还原工作区文件…"
              disabled={rollingBack}
              onClick={() => onConfirmStrategy('force_overwrite_all')}
              data-testid="rollback-force-overwrite-btn"
            >
              强制全量回滚（放弃我的手改）
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={rollingBack}
              onClick={onCancel}
              data-testid="rollback-cancel-btn"
            >
              取消
            </Button>
          </div>
        </section>
      </ResponsiveOverlay>
    );
  }

  return (
    <ResponsiveOverlay
      open
      onClose={onCancel}
      title={`确认回滚至第 ${targetTurnSeq} 轮前`}
      altitude="overlay"
      desktopVariant="modal"
      data-testid="rollback-confirm-overlay"
    >
      <section
        className="cc-rollback-card"
        aria-label={`确认回滚至第 ${targetTurnSeq} 轮前`}
        data-testid="rollback-confirm-card"
      >
        <div className="cc-rollback-card-head">
          <h3 className="cc-rollback-card-title">{`回滚至第 ${targetTurnSeq} 轮执行前`}</h3>
          <Badge tone="warning">本地文件快照</Badge>
        </div>
        <p className="cc-rollback-b05-note" data-testid="rollback-b05-disclosure">
          边界说明（B-05）：仅还原当前任务本地 Worktree 文件至第 {targetTurnSeq} 轮执行前，不会撤销已发生的外部网络请求、数据库写入或已推送至远端分支的副作用；该轮原指令与附件将退回输入框。
        </p>
        {generalError ? (
          <ErrorBanner
            summary={generalError.summary}
            hostLabel={generalError.hostId ?? hostAlias}
            recoveryLabel={generalError.recovery.label || '重试回滚'}
            onRecover={() => {
              if (
                generalError.code === 'ROLLBACK_CHECKPOINT_EXPIRED' ||
                generalError.recovery.kind === 'view_available_checkpoints'
              ) {
                onCancel();
              } else {
                onConfirmStrategy('clean');
              }
            }}
            data-testid="rollback-error-banner"
          />
        ) : null}
        <div className="cc-rollback-card-actions">
          <Button
            variant="danger"
            size="sm"
            armToConfirm={{
              armedLabel: '再次点击确认回滚（仅还原工作区文件，不撤销外部网络/DB 副作用）',
              timeoutMs: 3000,
            }}
            loading={rollingBack}
            loadingDelayMs={150}
            loadingLabel="正在校验工作区文件一致性…"
            disabled={rollingBack}
            onClick={() => onConfirmStrategy('clean')}
            data-testid="rollback-confirm-btn"
          >
            确认回滚至此轮前
          </Button>
          <Button
            variant="ghost"
            size="sm"
            disabled={rollingBack}
            onClick={onCancel}
            data-testid="rollback-cancel-btn"
          >
            取消
          </Button>
        </div>
      </section>
    </ResponsiveOverlay>
  );
}
