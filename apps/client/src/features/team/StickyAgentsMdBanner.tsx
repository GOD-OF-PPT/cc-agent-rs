import { Badge, Button, MiddleTruncate } from '../../design-system';
import './Team.css';

export type StickyAgentsMdSubmitPhase = 'idle' | 'locking' | 'sending' | 'slow';

export interface StickyAgentsMdBannerProps {
  proposalId: string;
  pendingCount: number;
  isTaskTerminal: boolean;
  isOfflineQueued: boolean;
  submitPhase: StickyAgentsMdSubmitPhase;
  onJumpToProposal: () => void;
  onApproveProposal: () => void;
  onQueueOffline: () => void;
  onCancelSlow: () => void;
}

/**
 * Sticky `--z-hud` pending `AGENTS.md` sync reminder floating above `ComposerInput`
 * whenever an undecided `AgentsMdSyncCard` scrolls out of view (`S-25` §二/§三).
 */
export function StickyAgentsMdBanner({
  proposalId,
  pendingCount,
  isTaskTerminal,
  isOfflineQueued,
  submitPhase,
  onJumpToProposal,
  onApproveProposal,
  onQueueOffline,
  onCancelSlow,
}: StickyAgentsMdBannerProps) {
  if (pendingCount <= 0) return null;
  const isBusy = submitPhase !== 'idle';

  return (
    <div
      className="cc-sticky-amd-banner"
      role="region"
      aria-label="待确认 AGENTS.md 规则同步吸顶提醒"
      data-testid="sticky-agents-md-banner"
      data-proposal-id={proposalId}
    >
      <div className="cc-sticky-amd-main">
        <div className="cc-sticky-amd-info">
          <Badge tone="accent" dot numeric>
            {pendingCount > 1 ? `待确认规则 · ${pendingCount}` : '待确认规则'}
          </Badge>
          <span className="cc-sticky-amd-copy">
            待确认仓库根 <span translate="no"><MiddleTruncate text="AGENTS.md" /></span> 规则同步
          </span>
        </div>

        <div className="cc-sticky-amd-actions">
          <Button
            variant="secondary"
            size="sm"
            onClick={onJumpToProposal}
            data-testid="sticky-agents-md-jump-btn"
          >
            定位查看
          </Button>
          <Button
            variant="primary"
            size="sm"
            disabled={isTaskTerminal || isOfflineQueued || isBusy}
            disabledReason={
              isTaskTerminal
                ? '已完结任务不可操作历史提案'
                : isOfflineQueued
                  ? '该规则同步裁决已在离线信箱排队'
                  : undefined
            }
            onClick={onApproveProposal}
            data-testid="sticky-agents-md-approve-btn"
          >
            批准写入 AGENTS.md
          </Button>
        </div>
      </div>

      {submitPhase === 'sending' || submitPhase === 'slow' ? (
        <div
          className="cc-team-status-bar"
          role="status"
          data-testid="sticky-agents-md-progress"
        >
          <span>正在校验基线并写入 AGENTS.md…</span>
          {submitPhase === 'slow' ? (
            <div className="cc-team-remote-notice-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={onQueueOffline}
                data-testid="sticky-agents-md-slow-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={onCancelSlow}
                data-testid="sticky-agents-md-slow-cancel-btn"
              >
                取消并恢复草稿
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
