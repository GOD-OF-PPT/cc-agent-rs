import type { CSSProperties } from 'react';

export interface SkeletonProps {
  rows?: number;
  rowHeight?: number;
  label?: string;
  'data-testid'?: string;
}

/**
 * Controlled loading placeholder primitive (`S-07` §二 State 2 & `CS-04` token-only styling).
 */
export function Skeleton({
  rows = 6,
  rowHeight = 44,
  label = '正在加载…',
  'data-testid': testId,
}: SkeletonProps) {
  const count = Math.max(1, Math.min(20, rows));
  const rowStyle: CSSProperties = { height: `${rowHeight}px` };

  return (
    <div
      className="cc-skeleton-list"
      role="status"
      aria-busy="true"
      aria-label={label}
      data-testid={testId}
    >
      {Array.from({ length: count }, (_, idx) => (
        <div key={idx} className="cc-skeleton-row" style={rowStyle} aria-hidden="true" />
      ))}
    </div>
  );
}
