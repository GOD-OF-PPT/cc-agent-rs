import { Badge, Button } from '../../design-system';
import { shortBlake3 } from './designValidation';
import './Design.css';

export type StickyDesignSubmitPhase = 'idle' | 'locking' | 'sending' | 'slow';

export interface StickyDesignBannerProps {
  blake3Hex: string;
  pendingCount: number;
  isTaskTerminal: boolean;
  isOfflineQueued: boolean;
  submitPhase: StickyDesignSubmitPhase;
  onJumpToDesign: () => void;
  onAdoptDesign: () => void;
  onQueueOffline: () => void;
  onCancelSlow: () => void;
}

/**
 * Sticky `--z-hud` pending design mockup adoption reminder above `ComposerInput`
 * whenever an undecided `DesignAssetStreamCard` scrolls out of view (`S-27` §二/§三).
 */
export function StickyDesignBanner({
  blake3Hex,
  pendingCount,
  isTaskTerminal,
  isOfflineQueued,
  submitPhase,
  onJumpToDesign,
  onAdoptDesign,
  onQueueOffline,
  onCancelSlow,
}: StickyDesignBannerProps) {
  if (pendingCount <= 0) return null;
  const isBusy = submitPhase !== 'idle';

  return (
    <div
      className="cc-sticky-design-banner"
      role="region"
      aria-label="待采用设计稿吸顶提醒"
      data-testid="sticky-design-banner"
      data-blake3={blake3Hex}
    >
      <div className="cc-sticky-design-main">
        <div className="cc-sticky-design-info">
          <Badge tone="warning" dot numeric>
            {`待审阅设计稿 · ${pendingCount}`}
          </Badge>
          <span className="cc-tabular">
            {pendingCount > 1 ? (
              `有 ${pendingCount} 张视觉设计稿待你审阅采用`
            ) : (
              <>
                {'视觉设计稿（'}
                <span translate="no">{shortBlake3(blake3Hex)}</span>
                {'）待你审阅采用'}
              </>
            )}
          </span>
        </div>

        <div className="cc-sticky-design-actions">
          <Button
            variant="secondary"
            size="sm"
            onClick={onJumpToDesign}
            data-testid="sticky-design-jump-btn"
          >
            跳转至待采用设计稿
          </Button>
          <Button
            variant="primary"
            size="sm"
            loading={isBusy}
            loadingDelayMs={150}
            loadingLabel="正在采用…"
            disabled={isTaskTerminal || isOfflineQueued || isBusy}
            disabledReason={
              isTaskTerminal
                ? '已完结任务不可操作历史设计稿'
                : isOfflineQueued
                  ? '该设计稿采用裁决已在离线信箱排队'
                  : undefined
            }
            onClick={onAdoptDesign}
            data-testid="sticky-design-adopt-btn"
          >
            采用此设计稿
          </Button>
        </div>
      </div>

      {submitPhase === 'sending' || submitPhase === 'slow' ? (
        <div
          className="cc-design-stage-row"
          role="status"
          data-testid="sticky-design-progress"
        >
          <span>正在标记设计稿为已采用并同步至下游实施上下文…</span>
          {submitPhase === 'slow' ? (
            <div className="cc-design-stage-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={onQueueOffline}
                data-testid="sticky-design-slow-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={onCancelSlow}
                data-testid="sticky-design-slow-cancel-btn"
              >
                取消并恢复
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
