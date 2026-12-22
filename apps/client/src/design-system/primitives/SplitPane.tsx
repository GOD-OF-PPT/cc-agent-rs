import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react';

export interface SplitPaneProps {
  storageKey: string;
  defaultSize: number;
  minSize: number;
  maxSize: number;
  side: 'left' | 'right';
  collapsed?: boolean;
  variant?: 'framed' | 'workspace';
  primary: ReactNode;
  secondary: ReactNode;
  'data-testid'?: string;
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, Math.round(value)));
}

function readStoredSize(storageKey: string, defaultSize: number, minSize: number, maxSize: number): number {
  try {
    const raw = localStorage.getItem(storageKey);
    if (raw !== null) {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) {
        return clamp(parsed, minSize, maxSize);
      }
    }
  } catch {
    // Ignore storage access failure
  }
  return clamp(defaultSize, minSize, maxSize);
}

export function SplitPane({
  storageKey,
  defaultSize,
  minSize,
  maxSize,
  side,
  collapsed = false,
  variant = 'framed',
  primary,
  secondary,
  'data-testid': testId,
}: SplitPaneProps) {
  const [size, setSize] = useState<number>(() =>
    readStoredSize(storageKey, defaultSize, minSize, maxSize),
  );
  const [dragging, setDragging] = useState(false);
  const startXRef = useRef<number>(0);
  const startSizeRef = useRef<number>(size);

  const persistSize = useCallback(
    (next: number) => {
      const clamped = clamp(next, minSize, maxSize);
      setSize(clamped);
      try {
        localStorage.setItem(storageKey, String(clamped));
      } catch {
        // Ignore storage write failure
      }
    },
    [storageKey, minSize, maxSize],
  );

  useEffect(() => {
    if (!dragging) return;
    const prevSelect = document.body.style.userSelect;
    const prevCursor = document.body.style.cursor;
    document.body.style.userSelect = 'none';
    document.body.style.cursor = 'col-resize';

    const onPointerMove = (event: PointerEvent) => {
      const dx = event.clientX - startXRef.current;
      const delta = side === 'left' ? dx : -dx;
      persistSize(startSizeRef.current + delta);
    };

    const onPointerUp = () => {
      setDragging(false);
    };

    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', onPointerUp);

    return () => {
      document.body.style.userSelect = prevSelect;
      document.body.style.cursor = prevCursor;
      window.removeEventListener('pointermove', onPointerMove);
      window.removeEventListener('pointerup', onPointerUp);
    };
  }, [dragging, side, persistSize]);

  const handlePointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    startXRef.current = event.clientX;
    startSizeRef.current = size;
    setDragging(true);
  };

  const handleDoubleClick = () => {
    persistSize(defaultSize);
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const step = 16;
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      persistSize(size + (side === 'left' ? -step : step));
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      persistSize(size + (side === 'left' ? step : -step));
    } else if (event.key === 'Home') {
      event.preventDefault();
      persistSize(defaultSize);
    }
  };

  const fixedPane = (
    <div
      className="cc-split-pane"
      style={{ flex: `0 0 ${size}px`, width: `${size}px` }}
      data-testid={testId ? `${testId}-primary` : undefined}
      data-pane-size={size}
      data-split-primary="true"
      data-split-side={side}
    >
      {primary}
    </div>
  );

  const flexPane = <div className="cc-split-pane cc-split-pane--flex">{secondary}</div>;

  const sash = (
    <div
      role="separator"
      tabIndex={0}
      aria-label="调整分栏宽度"
      aria-orientation="vertical"
      aria-valuenow={size}
      aria-valuemin={minSize}
      aria-valuemax={maxSize}
      className={`cc-split-sash${dragging ? ' cc-split-sash--dragging' : ''}`}
      data-testid={testId ? `${testId}-sash` : undefined}
      onPointerDown={handlePointerDown}
      onDoubleClick={handleDoubleClick}
      onKeyDown={handleKeyDown}
    />
  );

  return (
    <div
      className={`cc-split${variant === 'workspace' ? ' cc-split--workspace' : ''}`}
      data-testid={testId}
      data-collapsed={collapsed ? 'true' : 'false'}
    >
      {collapsed ? (
        flexPane
      ) : side === 'left' ? (
        <>
          {fixedPane}
          {sash}
          {flexPane}
        </>
      ) : (
        <>
          {flexPane}
          {sash}
          {fixedPane}
        </>
      )}
    </div>
  );
}
