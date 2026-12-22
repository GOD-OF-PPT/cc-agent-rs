import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  type ReactNode,
} from 'react';

export type OverlayAltitude = 'popover' | 'overlay' | 'palette' | 'armed' | 'tooltip';

// Ephemeral dismissibles (tooltip > armed) always consume Esc before any overlay underneath.
// Dialog/popover/palette overlays resolve Esc strictly in LIFO open order so a popover opened
// inside a modal closes before its parent modal.
const ESC_TIER: Record<OverlayAltitude, number> = {
  popover: 0,
  overlay: 0,
  palette: 0,
  armed: 1,
  tooltip: 2,
};

function isOverlayAltitude(altitude: OverlayAltitude): boolean {
  return altitude === 'popover' || altitude === 'overlay' || altitude === 'palette';
}

interface StackEntry {
  id: string;
  altitude: OverlayAltitude;
  order: number;
  onEscape: () => void;
}

interface OverlayStackContextValue {
  push: (id: string, onEscape: () => void, altitude?: OverlayAltitude) => void;
  update: (id: string, onEscape: () => void, altitude?: OverlayAltitude) => void;
  remove: (id: string) => void;
  isTop: (id: string) => boolean;
  isTopOverlay: (id: string) => boolean;
}

const OverlayStackContext = createContext<OverlayStackContextValue | null>(null);

function pickTopEntry(entries: readonly StackEntry[]): StackEntry | undefined {
  let best: StackEntry | undefined;
  for (const entry of entries) {
    if (!best) {
      best = entry;
      continue;
    }
    const bt = ESC_TIER[best.altitude];
    const et = ESC_TIER[entry.altitude];
    if (et > bt || (et === bt && entry.order > best.order)) {
      best = entry;
    }
  }
  return best;
}

function pickTopOverlayEntry(entries: readonly StackEntry[]): StackEntry | undefined {
  let best: StackEntry | undefined;
  for (const entry of entries) {
    if (!isOverlayAltitude(entry.altitude)) continue;
    if (!best || entry.order > best.order) {
      best = entry;
    }
  }
  return best;
}

export function OverlayStackProvider({ children }: { children: ReactNode }) {
  const stackRef = useRef<StackEntry[]>([]);
  const seqRef = useRef(0);

  const push = useCallback((id: string, onEscape: () => void, altitude: OverlayAltitude = 'overlay') => {
    seqRef.current += 1;
    const order = seqRef.current;
    stackRef.current = [
      ...stackRef.current.filter((item) => item.id !== id),
      { id, altitude, order, onEscape },
    ];
  }, []);

  const update = useCallback(
    (id: string, onEscape: () => void, altitude?: OverlayAltitude) => {
      stackRef.current = stackRef.current.map((item) =>
        item.id === id
          ? { ...item, onEscape, altitude: altitude ?? item.altitude }
          : item,
      );
    },
    [],
  );

  const remove = useCallback((id: string) => {
    stackRef.current = stackRef.current.filter((item) => item.id !== id);
  }, []);

  const isTop = useCallback((id: string) => {
    return pickTopEntry(stackRef.current)?.id === id;
  }, []);

  const isTopOverlay = useCallback((id: string) => {
    return pickTopOverlayEntry(stackRef.current)?.id === id;
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      // Dual Chinese IME guard (CS-06 / S-12): never intercept Esc during Pinyin composition
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key !== 'Escape') return;
      const top = pickTopEntry(stackRef.current);
      if (!top) return;
      event.preventDefault();
      event.stopPropagation();
      event.stopImmediatePropagation();
      top.onEscape();
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, []);

  const value = useMemo(
    () => ({ push, update, remove, isTop, isTopOverlay }),
    [push, update, remove, isTop, isTopOverlay],
  );

  return <OverlayStackContext.Provider value={value}>{children}</OverlayStackContext.Provider>;
}

export function useOptionalOverlayStack(): OverlayStackContextValue | null {
  return useContext(OverlayStackContext);
}

export function useOverlayStack(): OverlayStackContextValue {
  const ctx = useContext(OverlayStackContext);
  if (!ctx) {
    throw new Error('useOverlayStack must be used inside <OverlayStackProvider>');
  }
  return ctx;
}
