import { Badge, Button } from '../../design-system';
import './Plans.css';

export type StickyPlanSubmitPhase = 'idle' | 'locking' | 'sending' | 'slow';

export interface StickyPlanBannerProps {
  planId: string;
  stepCount: number;
  pendingCount: number;
  isTaskTerminal: boolean;
  isOfflineQueued: boolean;
  submitPhase: StickyPlanSubmitPhase;
  onJumpToPlan: () => void;
  onApprovePlan: () => void;
  onQueueOffline: () => void;
  onCancelSlow: () => void;
}

/**
 * Sticky `--z-hud` pending DAG execution plan reminder floating at the bottom of the
 * stream viewport directly above `ComposerInput` whenever an undecided `PlanApprovalCard`
 * scrolls out of view (`S-24` §三 Row 1: 3-tier latency envelope + CS-06 >= 48px mobile CTA).
 */
export function StickyPlanBanner({
  planId,
  stepCount,
  pendingCount,
  isTaskTerminal,
  isOfflineQueued,
  submitPhase,
  onJumpToPlan,
  onApprovePlan,
  onQueueOffline,
  onCancelSlow,
}: StickyPlanBannerProps) {
  if (pendingCount <= 0) return null;
  const isBusy = submitPhase !== 'idle';

  return (
    <div
      className="cc-sticky-plan-banner"
      role="region"
      aria-label="待确认执行计划吸顶提醒"
      data-testid="sticky-plan-banner"
      data-plan-id={planId}
    >
      <div className="cc-sticky-plan-main">
        <div className="cc-sticky-plan-info">
          <Badge tone="accent" dot numeric>
            {`待确认计划 · ${stepCount} 步`}
          </Badge>
          <span className="cc-sticky-plan-copy">
            {pendingCount > 1
              ? `有 ${pendingCount} 份执行计划待确认`
              : `执行计划（共 ${stepCount} 步）待你确认`}
          </span>
        </div>

        <div className="cc-sticky-plan-actions">
          <Button
            variant="secondary"
            size="sm"
            onClick={onJumpToPlan}
            data-testid="sticky-plan-jump-btn"
          >
            定位查看
          </Button>
          <Button
            variant="primary"
            size="sm"
            disabled={isTaskTerminal || isOfflineQueued || isBusy}
            disabledReason={
              isTaskTerminal
                ? '已完结任务不可操作历史计划'
                : isOfflineQueued
                  ? '该计划裁决已在离线信箱排队'
                  : undefined
            }
            onClick={onApprovePlan}
            data-testid="sticky-plan-approve-btn"
          >
            批准计划并执行
          </Button>
        </div>
      </div>

      {submitPhase === 'sending' || submitPhase === 'slow' ? (
        <div
          className="cc-sticky-plan-progress"
          role="status"
          data-testid="sticky-plan-progress"
        >
          <span>正在提交计划裁决并唤醒编排者…</span>
          {submitPhase === 'slow' ? (
            <div className="cc-sticky-plan-escape-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={onQueueOffline}
                data-testid="sticky-plan-slow-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={onCancelSlow}
                data-testid="sticky-plan-slow-cancel-btn"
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
