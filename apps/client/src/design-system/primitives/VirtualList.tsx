import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Button } from './Button';

export interface VirtualListProps<T> {
  items: readonly T[];
  estimateItemHeight: number;
  height?: number;
  followBottom?: boolean;
  /** Distance from bottom below which streaming auto-follow remains locked (Q3 = 32 px). */
  stickyThresholdPx?: number;
  renderItem: (item: T, index: number) => ReactNode;
  getItemKey?: (item: T, index: number) => string | number;
  'data-testid'?: string;
}

const OVERSCAN = 6;

export function VirtualList<T>({
  items,
  estimateItemHeight,
  height = 320,
  followBottom = false,
  stickyThresholdPx = 32,
  renderItem,
  getItemKey,
  'data-testid': testId,
}: VirtualListProps<T>) {
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const rafRef = useRef<number | null>(null);
  const isStickyRef = useRef<boolean>(followBottom);
  const prevLengthRef = useRef<number>(items.length);

  const [scrollTop, setScrollTop] = useState(0);
  const [unreadCount, setUnreadCount] = useState(0);
  const [unlocked, setUnlocked] = useState(false);

  const totalHeight = items.length * estimateItemHeight;

  const scrollToBottom = useCallback(() => {
    const el = viewportRef.current;
    if (!el) return;
    const maxTop = Math.max(0, totalHeight - height);
    el.scrollTop = maxTop;
    setScrollTop(maxTop);
    isStickyRef.current = true;
    setUnlocked(false);
    setUnreadCount(0);
  }, [totalHeight, height]);

  // Initial stick-to-bottom when followBottom is enabled
  useEffect(() => {
    if (!followBottom) return;
    scrollToBottom();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Handle streaming item appends without yanking scroll when user scrolled up >= 32 px (Q3)
  useEffect(() => {
    const prevLen = prevLengthRef.current;
    prevLengthRef.current = items.length;
    const added = items.length - prevLen;
    if (added <= 0 || !followBottom) return;

    if (isStickyRef.current) {
      const rafId = window.requestAnimationFrame(() => {
        scrollToBottom();
      });
      return () => window.cancelAnimationFrame(rafId);
    }

    setUnreadCount((count) => count + added);
  }, [items.length, followBottom, scrollToBottom]);

  useEffect(() => {
    return () => {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
      }
    };
  }, []);

  const handleScroll = () => {
    if (rafRef.current !== null) return;
    rafRef.current = window.requestAnimationFrame(() => {
      rafRef.current = null;
      const el = viewportRef.current;
      if (!el) return;
      const nextTop = el.scrollTop;
      setScrollTop(nextTop);

      if (followBottom) {
        const distFromBottom = el.scrollHeight - nextTop - el.clientHeight;
        if (distFromBottom >= stickyThresholdPx) {
          isStickyRef.current = false;
          setUnlocked(true);
        } else {
          isStickyRef.current = true;
          setUnlocked(false);
          setUnreadCount(0);
        }
      }
    });
  };

  const startIndex = Math.max(0, Math.floor(scrollTop / estimateItemHeight) - OVERSCAN);
  const visibleCount = Math.ceil(height / estimateItemHeight) + OVERSCAN * 2;
  const endIndex = Math.min(items.length, startIndex + visibleCount);

  const visibleItems: ReactNode[] = [];
  for (let i = startIndex; i < endIndex; i += 1) {
    const item = items[i];
    if (item === undefined) continue;
    const key = getItemKey ? getItemKey(item, i) : i;
    visibleItems.push(
      <div
        key={key}
        className="cc-vlist-item"
        data-vlist-row="true"
        style={{
          height: `${estimateItemHeight}px`,
          transform: `translateY(${i * estimateItemHeight}px)`,
        }}
      >
        {renderItem(item, i)}
      </div>,
    );
  }

  return (
    <div className="cc-vlist-wrap" data-testid={testId}>
      <div
        ref={viewportRef}
        className="cc-vlist-viewport"
        style={{ height: `${height}px` }}
        data-testid={testId ? `${testId}-viewport` : undefined}
        onScroll={handleScroll}
      >
        <div className="cc-vlist-spacer" style={{ height: `${totalHeight}px` }}>
          {visibleItems}
        </div>
      </div>

      {followBottom && unlocked ? (
        <Button
          variant="primary"
          size="sm"
          className="cc-vlist-jump"
          data-testid={testId ? `${testId}-jump-bottom` : 'vlist-jump-bottom'}
          onClick={scrollToBottom}
        >
          {unreadCount > 0 ? `↓ 回到最新输出 · 新增 ${unreadCount} 条动作` : '↓ 回到最新输出'}
        </Button>
      ) : null}
    </div>
  );
}
