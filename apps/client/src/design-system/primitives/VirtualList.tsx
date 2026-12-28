import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
  type ReactNode,
} from 'react';
import { Button } from './Button';

export interface VirtualListViewportRange {
  firstVisibleIndex: number;
  lastVisibleIndex: number;
}

export interface VirtualListProps<T> {
  items: readonly T[];
  estimateItemHeight: number;
  height?: number;
  followBottom?: boolean;
  /** Distance from bottom below which streaming auto-follow remains locked (Q3 = 32 px). */
  stickyThresholdPx?: number;
  /** Enables ResizeObserver dynamic row heights + zero-jump prepend anchor compensation (S-06). */
  dynamicRowHeight?: boolean;
  /** Monotonic streaming action tick so in-place delta bursts update unread pill N when unlocked. */
  actionSeq?: number;
  /** Invoked when user scrolls near the top (scrollTop <= 48 px) to trigger upward backfill. */
  onReachTop?: () => void;
  /** Non-layout-shifting top status indicator (e.g. `正在加载更早记录…` or sticky approval banner). */
  topSlot?: ReactNode;
  /** Optional restored scrollTop offset for per-(hostId, taskId) scroll persistence (Q4 / FD-1). */
  initialScrollTop?: number;
  /** Called inside rAF scroll handler with latest scrollTop for debounced persistence. */
  onScrollOffsetChange?: (scrollTop: number) => void;
  /** Reports true un-overscanned visible row index bounds `[firstVisibleIndex, lastVisibleIndex]` (`S-13`). */
  onViewportRangeChange?: (range: VirtualListViewportRange) => void;
  /** Imperative scroll-to-index hook exposed to parents (e.g. sticky approval banner jump, `S-13`). */
  scrollToIndexRef?: MutableRefObject<((index: number) => void) | null>;
  /** Imperative scroll-to-bottom hook for explicit user prompt/steer submissions (`S-17`). */
  scrollToBottomRef?: MutableRefObject<(() => void) | null>;
  className?: string;
  renderItem: (item: T, index: number) => ReactNode;
  getItemKey?: (item: T, index: number) => string | number;
  'data-testid'?: string;
}

const OVERSCAN = 6;

function binarySearchStart(offsets: Float64Array, targetPx: number): number {
  let lo = 0;
  let hi = Math.max(0, offsets.length - 2);
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if ((offsets[mid + 1] ?? 0) <= targetPx) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

function binarySearchEnd(offsets: Float64Array, targetPx: number): number {
  const count = Math.max(0, offsets.length - 1);
  let lo = 0;
  let hi = count;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if ((offsets[mid] ?? 0) < targetPx) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

export function VirtualList<T>({
  items,
  estimateItemHeight,
  height = 320,
  followBottom = false,
  stickyThresholdPx = 32,
  dynamicRowHeight = false,
  actionSeq,
  onReachTop,
  topSlot,
  initialScrollTop,
  onScrollOffsetChange,
  onViewportRangeChange,
  scrollToIndexRef,
  scrollToBottomRef,
  className,
  renderItem,
  getItemKey,
  'data-testid': testId,
}: VirtualListProps<T>) {
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const rafRef = useRef<number | null>(null);
  const followRafRef = useRef<number | null>(null);
  const measureRafRef = useRef<number | null>(null);
  const isStickyRef = useRef<boolean>(followBottom && initialScrollTop === undefined);
  const prevLengthRef = useRef<number>(items.length);
  const estimateItemHeightRef = useRef<number>(estimateItemHeight);
  estimateItemHeightRef.current = estimateItemHeight;
  const prevActionSeqRef = useRef<number>(actionSeq ?? 0);
  const prevFirstKeyRef = useRef<string | number | undefined>(
    items.length > 0 ? (getItemKey ? getItemKey(items[0] as T, 0) : 0) : undefined,
  );
  const reachedTopRef = useRef<boolean>(false);

  const heightCacheRef = useRef<Map<string | number, number>>(new Map());
  const rowElementsRef = useRef<Map<string | number, HTMLDivElement>>(new Map());
  const rowKeyByElRef = useRef<WeakMap<HTMLDivElement, string | number>>(new WeakMap());
  const rowRefCallbacksRef = useRef<Map<string | number, (node: HTMLDivElement | null) => void>>(
    new Map(),
  );
  const resizeObserverRef = useRef<ResizeObserver | null>(null);

  const [scrollTop, setScrollTop] = useState(initialScrollTop ?? 0);
  const [unreadCount, setUnreadCount] = useState(0);
  const [unlocked, setUnlocked] = useState(false);
  const [layoutRev, setLayoutRev] = useState(0);
  const [measuredViewportHeight, setMeasuredViewportHeight] = useState<number>(height);
  const lastReportedRangeRef = useRef<{ first: number; last: number } | null>(null);

  const keyFor = useCallback(
    (item: T, index: number): string | number => (getItemKey ? getItemKey(item, index) : index),
    [getItemKey],
  );

  // Prefix-sum offsets for dynamic mode (O(N) Float64Array build with zero string allocations)
  const dynamicOffsets = useMemo(() => {
    if (!dynamicRowHeight) return null;
    const offsets = new Float64Array(items.length + 1);
    const cache = heightCacheRef.current;
    if (cache.size === 0) {
      for (let i = 0; i <= items.length; i += 1) {
        offsets[i] = i * estimateItemHeight;
      }
      return offsets;
    }
    let acc = 0;
    for (let i = 0; i < items.length; i += 1) {
      offsets[i] = acc;
      const item = items[i] as T;
      const k = keyFor(item, i);
      acc += cache.get(k) ?? estimateItemHeight;
    }
    offsets[items.length] = acc;
    return offsets;
    // layoutRev intentionally invalidates memo when ResizeObserver records a height delta
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dynamicRowHeight, items, estimateItemHeight, keyFor, layoutRev]);

  const totalHeight = dynamicOffsets
    ? (dynamicOffsets[items.length] ?? 0)
    : items.length * estimateItemHeight;

  // Async viewport height observation (ResizeObserver + rAF; zero sync clientHeight reads during render)
  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    let vpRaf: number | null = null;
    const syncViewportHeight = (candidate: number) => {
      if (candidate <= 0) return;
      setMeasuredViewportHeight((prev) => (Math.abs(prev - candidate) >= 1 ? candidate : prev));
    };
    vpRaf = window.requestAnimationFrame(() => {
      vpRaf = null;
      const node = viewportRef.current;
      if (node && node.clientHeight > 0) {
        syncViewportHeight(node.clientHeight);
      }
    });
    if (typeof ResizeObserver === 'undefined') {
      return () => {
        if (vpRaf !== null) window.cancelAnimationFrame(vpRaf);
      };
    }
    const vpObserver = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      const nextH = Math.ceil(entry.contentRect.height);
      if (nextH <= 0) return;
      if (vpRaf !== null) window.cancelAnimationFrame(vpRaf);
      vpRaf = window.requestAnimationFrame(() => {
        vpRaf = null;
        syncViewportHeight(nextH);
      });
    });
    vpObserver.observe(el);
    return () => {
      vpObserver.disconnect();
      if (vpRaf !== null) window.cancelAnimationFrame(vpRaf);
    };
  }, [height]);

  // Shared ResizeObserver for dynamic row measurements (zero sync reflow inside render)
  useEffect(() => {
    if (!dynamicRowHeight || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver((entries) => {
      let changed = false;
      for (const entry of entries) {
        const el = entry.target as HTMLDivElement;
        const rowKey = rowKeyByElRef.current.get(el) ?? el.dataset.vlistKey;
        if (rowKey === undefined) continue;
        const nextH = Math.ceil(entry.borderBoxSize?.[0]?.blockSize ?? entry.contentRect.height);
        if (nextH <= 0) continue;
        const prevH = heightCacheRef.current.get(rowKey);
        const baseH = estimateItemHeightRef.current;
        const effectivePrevH = prevH ?? baseH;
        if (Math.abs(effectivePrevH - nextH) >= 1) {
          if (Math.abs(nextH - baseH) < 1) {
            heightCacheRef.current.delete(rowKey);
          } else {
            heightCacheRef.current.set(rowKey, nextH);
          }
          changed = true;
        }
      }
      if (changed && measureRafRef.current === null) {
        measureRafRef.current = window.requestAnimationFrame(() => {
          measureRafRef.current = null;
          setLayoutRev((rev) => rev + 1);
        });
      }
    });
    resizeObserverRef.current = ro;
    for (const el of rowElementsRef.current.values()) {
      ro.observe(el);
    }
    return () => {
      ro.disconnect();
      resizeObserverRef.current = null;
      if (measureRafRef.current !== null) {
        window.cancelAnimationFrame(measureRafRef.current);
        measureRafRef.current = null;
      }
    };
  }, [dynamicRowHeight]);

  const getRowRefCallback = useCallback(
    (key: string | number): ((node: HTMLDivElement | null) => void) => {
      const existing = rowRefCallbacksRef.current.get(key);
      if (existing) return existing;
      const cb = (node: HTMLDivElement | null) => {
        const prev = rowElementsRef.current.get(key);
        if (prev && prev !== node) {
          resizeObserverRef.current?.unobserve(prev);
          rowElementsRef.current.delete(key);
        }
        if (node) {
          node.dataset.vlistKey = String(key);
          rowKeyByElRef.current.set(node, key);
          rowElementsRef.current.set(key, node);
          resizeObserverRef.current?.observe(node);
        } else {
          rowRefCallbacksRef.current.delete(key);
        }
      };
      rowRefCallbacksRef.current.set(key, cb);
      return cb;
    },
    [],
  );

  const scrollToBottom = useCallback(() => {
    const el = viewportRef.current;
    if (!el) return;
    const maxTop = Math.max(0, Math.max(el.scrollHeight, totalHeight) - el.clientHeight);
    el.scrollTop = maxTop;
    setScrollTop(maxTop);
    isStickyRef.current = true;
    setUnlocked(false);
    setUnreadCount(0);
    onScrollOffsetChange?.(maxTop);
  }, [totalHeight, onScrollOffsetChange]);

  const scrollToIndex = useCallback(
    (index: number) => {
      const el = viewportRef.current;
      if (!el || items.length === 0) return;
      const clampedIndex = Math.max(0, Math.min(items.length - 1, index));
      const rawTop = dynamicOffsets
        ? (dynamicOffsets[clampedIndex] ?? clampedIndex * estimateItemHeight)
        : clampedIndex * estimateItemHeight;
      const targetTop = Math.max(0, rawTop - 16);
      const maxTop = Math.max(0, Math.max(el.scrollHeight, totalHeight) - el.clientHeight);
      const clampedTop = Math.min(maxTop, targetTop);
      el.scrollTop = clampedTop;
      setScrollTop(clampedTop);
      if (followBottom) {
        const distFromBottom = Math.max(el.scrollHeight, totalHeight) - clampedTop - el.clientHeight;
        if (distFromBottom >= stickyThresholdPx) {
          isStickyRef.current = false;
          setUnlocked(true);
        } else {
          isStickyRef.current = true;
          setUnlocked(false);
          setUnreadCount(0);
        }
      }
      onScrollOffsetChange?.(clampedTop);
    },
    [
      items.length,
      dynamicOffsets,
      estimateItemHeight,
      totalHeight,
      followBottom,
      stickyThresholdPx,
      onScrollOffsetChange,
    ],
  );

  useEffect(() => {
    if (!scrollToIndexRef) return;
    scrollToIndexRef.current = scrollToIndex;
    return () => {
      scrollToIndexRef.current = null;
    };
  }, [scrollToIndexRef, scrollToIndex]);

  useEffect(() => {
    if (!scrollToBottomRef) return;
    scrollToBottomRef.current = scrollToBottom;
    return () => {
      scrollToBottomRef.current = null;
    };
  }, [scrollToBottomRef, scrollToBottom]);

  const cancelPendingFollow = useCallback(() => {
    if (followRafRef.current !== null) {
      window.cancelAnimationFrame(followRafRef.current);
      followRafRef.current = null;
    }
  }, []);

  const scheduleFollowBottom = useCallback(() => {
    if (!isStickyRef.current) return;
    cancelPendingFollow();
    followRafRef.current = window.requestAnimationFrame(() => {
      followRafRef.current = null;
      if (isStickyRef.current) {
        scrollToBottom();
      }
    });
  }, [cancelPendingFollow, scrollToBottom]);

  // Initial scroll positioning (restored offset including explicit 0px top, or stick-to-bottom)
  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    if (initialScrollTop !== undefined && initialScrollTop >= 0) {
      el.scrollTop = initialScrollTop;
      setScrollTop(initialScrollTop);
      const dist = Math.max(el.scrollHeight, totalHeight) - initialScrollTop - height;
      if (followBottom && dist >= stickyThresholdPx) {
        isStickyRef.current = false;
        setUnlocked(true);
      } else {
        isStickyRef.current = followBottom;
        setUnlocked(false);
      }
      return;
    }
    if (followBottom) {
      scrollToBottom();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Zero-jump prepend compensation when older items are backfilled at index 0 (`fetchEventsBefore`)
  useLayoutEffect(() => {
    const prevFirstKey = prevFirstKeyRef.current;
    const prevLen = prevLengthRef.current;
    const nextFirstKey =
      items.length > 0 ? keyFor(items[0] as T, 0) : undefined;

    let wasPrepend = false;
    if (
      prevFirstKey !== undefined &&
      nextFirstKey !== undefined &&
      prevFirstKey !== nextFirstKey &&
      items.length > prevLen
    ) {
      let shiftedIndex = -1;
      for (let i = 1; i < items.length; i += 1) {
        if (keyFor(items[i] as T, i) === prevFirstKey) {
          shiftedIndex = i;
          break;
        }
      }
      if (shiftedIndex > 0) {
        wasPrepend = true;
        const addedTopPx = dynamicOffsets
          ? (dynamicOffsets[shiftedIndex] ?? shiftedIndex * estimateItemHeight)
          : shiftedIndex * estimateItemHeight;
        const el = viewportRef.current;
        if (el && addedTopPx > 0) {
          const compensatedTop = el.scrollTop + addedTopPx;
          el.scrollTop = compensatedTop;
          setScrollTop(compensatedTop);
          reachedTopRef.current = false;
          onScrollOffsetChange?.(compensatedTop);
        }
      }
    }

    prevFirstKeyRef.current = nextFirstKey;
    prevLengthRef.current = items.length;

    if (wasPrepend || !followBottom) return;

    const addedTail = items.length - prevLen;
    if (addedTail <= 0) return;

    if (isStickyRef.current) {
      scheduleFollowBottom();
      return;
    }

    if (actionSeq === undefined) {
      setUnreadCount((count) => count + addedTail);
    }
  }, [
    items,
    keyFor,
    dynamicOffsets,
    estimateItemHeight,
    followBottom,
    actionSeq,
    scheduleFollowBottom,
    onScrollOffsetChange,
  ]);

  // Handle streaming action ticks (e.g. 60 rapid MessageDelta updates on same active block)
  useEffect(() => {
    if (actionSeq === undefined) return;
    const prevTick = prevActionSeqRef.current;
    prevActionSeqRef.current = actionSeq;
    const delta = actionSeq - prevTick;
    if (delta <= 0 || !followBottom) return;

    if (isStickyRef.current) {
      scheduleFollowBottom();
      return;
    }

    setUnreadCount((count) => count + delta);
  }, [actionSeq, followBottom, scheduleFollowBottom]);

  // Keep pinned to bottom when measured dynamic heights grow while sticky lock is engaged
  useEffect(() => {
    if (!dynamicRowHeight || !followBottom || !isStickyRef.current) return;
    scheduleFollowBottom();
  }, [dynamicRowHeight, followBottom, totalHeight, scheduleFollowBottom]);

  useEffect(() => {
    return () => {
      cancelPendingFollow();
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
      }
    };
  }, [cancelPendingFollow]);

  const handleScroll = () => {
    // Synchronously detach sticky lock, record latest offset & cancel queued follow-bottom rAF
    const immediateEl = viewportRef.current;
    if (immediateEl) {
      onScrollOffsetChange?.(immediateEl.scrollTop);
      if (followBottom) {
        const immediateDist =
          immediateEl.scrollHeight - immediateEl.scrollTop - immediateEl.clientHeight;
        if (immediateDist >= stickyThresholdPx) {
          isStickyRef.current = false;
          cancelPendingFollow();
        }
      }
    }

    if (rafRef.current !== null) return;
    rafRef.current = window.requestAnimationFrame(() => {
      rafRef.current = null;
      const el = viewportRef.current;
      if (!el) return;
      const nextTop = el.scrollTop;
      setScrollTop(nextTop);

      if (onReachTop) {
        const isScrollable = el.scrollHeight > el.clientHeight + 48;
        if (isScrollable && nextTop <= 48) {
          if (!reachedTopRef.current) {
            reachedTopRef.current = true;
            onReachTop();
          }
        } else {
          reachedTopRef.current = false;
        }
      }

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

  let startIndex: number;
  let endIndex: number;
  let firstVisibleIndex: number;
  let lastVisibleIndex: number;
  const effectiveHeight = measuredViewportHeight > 0 ? measuredViewportHeight : height;
  if (items.length === 0) {
    startIndex = 0;
    endIndex = 0;
    firstVisibleIndex = 0;
    lastVisibleIndex = -1;
  } else if (dynamicOffsets) {
    const rawFirst = binarySearchStart(dynamicOffsets, scrollTop);
    const rawEnd = binarySearchEnd(dynamicOffsets, scrollTop + effectiveHeight);
    firstVisibleIndex = Math.min(items.length - 1, rawFirst);
    lastVisibleIndex = Math.max(firstVisibleIndex, Math.min(items.length - 1, rawEnd - 1));
    startIndex = Math.max(0, rawFirst - OVERSCAN);
    endIndex = Math.min(items.length, rawEnd + OVERSCAN);
  } else {
    const rawFirst = Math.floor(scrollTop / estimateItemHeight);
    const rawEnd = Math.ceil((scrollTop + effectiveHeight) / estimateItemHeight);
    firstVisibleIndex = Math.min(items.length - 1, rawFirst);
    lastVisibleIndex = Math.max(firstVisibleIndex, Math.min(items.length - 1, rawEnd - 1));
    startIndex = Math.max(0, rawFirst - OVERSCAN);
    const visibleCount = Math.ceil(effectiveHeight / estimateItemHeight) + OVERSCAN * 2;
    endIndex = Math.min(items.length, startIndex + visibleCount);
  }

  useEffect(() => {
    if (!onViewportRangeChange) return;
    const prev = lastReportedRangeRef.current;
    if (prev && prev.first === firstVisibleIndex && prev.last === lastVisibleIndex) {
      return;
    }
    lastReportedRangeRef.current = { first: firstVisibleIndex, last: lastVisibleIndex };
    onViewportRangeChange({ firstVisibleIndex, lastVisibleIndex });
  }, [onViewportRangeChange, firstVisibleIndex, lastVisibleIndex]);

  const visibleItems: ReactNode[] = [];
  for (let i = startIndex; i < endIndex; i += 1) {
    const item = items[i];
    if (item === undefined) continue;
    const key = keyFor(item, i);
    const yOffset = dynamicOffsets ? (dynamicOffsets[i] ?? 0) : i * estimateItemHeight;
    visibleItems.push(
      <div
        key={key}
        ref={dynamicRowHeight ? getRowRefCallback(key) : undefined}
        className="cc-vlist-item"
        data-vlist-row="true"
        style={
          dynamicRowHeight
            ? { transform: `translateY(${yOffset}px)` }
            : {
                height: `${estimateItemHeight}px`,
                transform: `translateY(${yOffset}px)`,
              }
        }
      >
        {renderItem(item, i)}
      </div>,
    );
  }

  return (
    <div className={`cc-vlist-wrap${className ? ` ${className}` : ''}`} data-testid={testId}>
      {topSlot ? <div className="cc-vlist-top-slot">{topSlot}</div> : null}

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
