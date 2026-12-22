import { Button } from '../../design-system';
import './Approvals.css';

export interface StickyApprovalBannerProps {
  pendingCount: number;
  onJumpToApproval: () => void;
}

/**
 * Sticky top-of-stream reminder rendered inside `VirtualList` `topSlot` whenever
 * at least one pending `ApprovalCard` has scrolled out of the visible viewport (`S-13` §15).
 */
export function StickyApprovalBanner({
  pendingCount,
  onJumpToApproval,
}: StickyApprovalBannerProps) {
  if (pendingCount <= 0) return null;

  return (
    <Button
      variant="secondary"
      size="sm"
      className="cc-sticky-approval-banner"
      onClick={onJumpToApproval}
      data-testid="sticky-approval-banner"
    >
      <span className="cc-sticky-approval-inner">
        <span aria-hidden="true">⚠</span>
        <span>{`有 ${pendingCount} 项操作待你审批 · 点击定位`}</span>
      </span>
    </Button>
  );
}
