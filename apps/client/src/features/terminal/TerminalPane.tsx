import { FitAddon } from '@xterm/addon-fit';
import { WebLinksAddon } from '@xterm/addon-web-links';
import { Terminal } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  TaskDetail,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import type { PtyLifecycleEvent, PtySessionHandle } from '../../bridge/types';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  resolveTerminalTheme,
  useTheme,
} from '../../design-system';
import { MobileTerminalKeybar } from './MobileTerminalKeybar';
import {
  XTERM_LOCAL_LAN_URL_REGEX,
  classifyAllowedDevServerUrl,
  findDevServerUrlsInText,
  normalizeUrlForNativeBrowser,
  type DetectedTerminalUrl,
} from './terminalUrlMatcher';
import './TerminalPane.css';

const LOADING_PHASE_DELAY_MS = 150;
const RESIZE_DEBOUNCE_MS = 50;
const STREAM_SETTLE_MS = 240;
const DROPPED_BADGE_FLUSH_MS = 250;
const MAX_FRAME_WRITE_BYTES = 4 * 1024;
const MAX_QUEUED_BYTES = 64 * 1024;
const MAX_HIDDEN_QUEUED_BYTES = 16 * 1024;
const MAX_SHADOW_CHARS = 65_536;

export interface TerminalPrefillCommand {
  token: number;
  text: string;
  targetTaskId: string;
}

export interface TerminalPaneProps {
  host: HostSummary;
  snapshot: HostConnectionSnapshot | null;
  task: TaskDetail;
  isMobile: boolean;
  /** Whether the terminal panel is currently visible (used to guard ResizeObserver & pause zero-size resizes). */
  visible: boolean;
  /** One-shot prefilled CLI command (e.g. `agy login` / `claude login`, strictly without trailing newline, `S-17` §三 row 4). */
  prefillCommand?: TerminalPrefillCommand | null;
  onReconnectHost: () => Promise<void> | void;
  onActiveStateChange?: (active: boolean) => void;
}

type TerminalPhase = 'starting' | 'ready' | 'closed' | 'exited' | 'error';

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function concatChunksUpTo(
  queue: Uint8Array[],
  maxBytes: number,
): { merged: Uint8Array; consumedCount: number } {
  let total = 0;
  let count = 0;
  for (const chunk of queue) {
    if (count > 0 && total + chunk.byteLength > maxBytes) {
      break;
    }
    total += chunk.byteLength;
    count += 1;
    if (total >= maxBytes) break;
  }
  const merged = new Uint8Array(total);
  let offset = 0;
  for (let i = 0; i < count; i += 1) {
    const chunk = queue[i]!;
    merged.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return { merged, consumedCount: count };
}

/**
 * Isolated-Worktree Emergency PTY Terminal (`S-15` / `UC-07` / `B-01` / `B-06` / `SR-10`).
 *
 * Uses `@xterm/xterm` synchronized with Layer-2 semantic tokens (`resolveTerminalTheme`),
 * `16 ms` `requestAnimationFrame` coalesced writes capped at `4 KiB`/frame, `50 ms` debounced
 * `ResizeObserver` (`cols >= 10 && rows >= 4`), zero-iframe OS native browser handoff for
 * `localhost`/LAN URLs, and mobile-only 5-key VT100 bar + `visibilitychange` stream pause.
 */
function TerminalPaneInner({
  host,
  snapshot,
  task,
  isMobile,
  visible,
  prefillCommand = null,
  onReconnectHost,
  onActiveStateChange,
}: TerminalPaneProps) {
  const bridge = useClientBridge();
  const { theme } = useTheme();

  const isOffline =
    snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline' || !host.online;
  const isWorkspaceCleaned =
    (task.workMode === 'worktree' && !task.worktreePath) ||
    (task.status === 'cancelled' && !task.worktreePath);

  const [phase, setPhase] = useState<TerminalPhase>('starting');
  const [showLoadingHint, setShowLoadingHint] = useState(false);
  const [streaming, setStreaming] = useState(false);
  const [droppedBytesTotal, setDroppedBytesTotal] = useState(0);
  const [sharedClientCount, setSharedClientCount] = useState(1);
  const [cwdDisplay, setCwdDisplay] = useState<string>(
    task.worktreePath ?? task.branchName ?? task.taskId,
  );
  const [ptyError, setPtyError] = useState<AppError | null>(null);
  const [exitCode, setExitCode] = useState<number | null>(null);
  const [detectedUrls, setDetectedUrls] = useState<DetectedTerminalUrl[]>([]);
  const [urlFeedback, setUrlFeedback] = useState<{ message: string; isWarn: boolean } | null>(null);
  const [mobileUrlSheetTarget, setMobileUrlSheetTarget] = useState<DetectedTerminalUrl | null>(
    null,
  );
  const [hasBufferOutput, setHasBufferOutput] = useState(false);
  const [shadowPreview, setShadowPreview] = useState('');
  const [xtermReady, setXtermReady] = useState(false);

  const scopeVersionRef = useRef(0);
  const phaseRef = useRef<TerminalPhase>(phase);
  phaseRef.current = phase;
  const hostAliasRef = useRef(host.alias);
  hostAliasRef.current = host.alias;
  const isMobileRef = useRef(isMobile);
  isMobileRef.current = isMobile;
  const isOfflineRef = useRef(isOffline);
  isOfflineRef.current = isOffline;
  const visibleRef = useRef(visible);
  visibleRef.current = visible;
  const onActiveStateChangeRef = useRef(onActiveStateChange);
  onActiveStateChangeRef.current = onActiveStateChange;
  const userClosedRef = useRef(false);
  const lastSizeRef = useRef<{ cols: number; rows: number }>({ cols: 80, rows: 24 });
  const lastContainerPxRef = useRef<{ w: number; h: number }>({ w: 0, h: 0 });

  const xtermHostRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const ptyHandleRef = useRef<PtySessionHandle | null>(null);
  const decoderRef = useRef<TextDecoder | null>(null);
  const encoderRef = useRef<TextEncoder | null>(null);

  const pendingChunksRef = useRef<Uint8Array[]>([]);
  const pendingQueuedBytesRef = useRef(0);
  const rafIdRef = useRef<number | null>(null);
  const loadingTimerRef = useRef<number | null>(null);
  const streamIdleTimerRef = useRef<number | null>(null);
  const droppedFlushTimerRef = useRef<number | null>(null);
  const pendingDroppedBytesRef = useRef(0);
  const hasBufferOutputRef = useRef(false);
  const streamingRef = useRef(false);
  const resizeTimerRef = useRef<number | null>(null);
  const urlFeedbackTimerRef = useRef<number | null>(null);
  const shadowTextRef = useRef('');
  const lastPrefillTokenRef = useRef<number>(0);
  const lastPrefillAutoStartTokenRef = useRef<number>(0);

  const getEncoder = useCallback(() => {
    if (!encoderRef.current) {
      encoderRef.current = new TextEncoder();
    }
    return encoderRef.current;
  }, []);

  const getDecoder = useCallback(() => {
    if (!decoderRef.current) {
      decoderRef.current = new TextDecoder('utf-8', { fatal: false });
    }
    return decoderRef.current;
  }, []);

  const showTransientUrlFeedback = useCallback((message: string, isWarn = false) => {
    setUrlFeedback({ message, isWarn });
    if (urlFeedbackTimerRef.current !== null) {
      window.clearTimeout(urlFeedbackTimerRef.current);
    }
    urlFeedbackTimerRef.current = window.setTimeout(() => {
      urlFeedbackTimerRef.current = null;
      setUrlFeedback(null);
    }, 2400);
  }, []);

  const copyUrlToClipboard = useCallback(
    async (url: string) => {
      try {
        if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
          await navigator.clipboard.writeText(url);
          showTransientUrlFeedback('已复制链接至剪贴板', false);
          return;
        }
        showTransientUrlFeedback('当前环境不支持自动复制，请长按链接复制', true);
      } catch {
        showTransientUrlFeedback('复制受限，请长按或选中终端链接复制', true);
      }
    },
    [showTransientUrlFeedback],
  );

  const openUrlInNativeBrowser = useCallback(
    async (rawUrl: string) => {
      const normalized = normalizeUrlForNativeBrowser(rawUrl);
      try {
        if (bridge.openExternalUrl) {
          await bridge.openExternalUrl(normalized);
          showTransientUrlFeedback('已在系统浏览器打开');
          return;
        }
        if (typeof window !== 'undefined' && typeof window.open === 'function') {
          const opened = window.open(normalized, '_blank', 'noopener,noreferrer');
          if (opened) {
            showTransientUrlFeedback('已在系统浏览器打开');
            return;
          }
        }
        await copyUrlToClipboard(rawUrl);
      } catch {
        await copyUrlToClipboard(rawUrl);
      }
    },
    [bridge, copyUrlToClipboard, showTransientUrlFeedback],
  );

  const handleTerminalUrlActivate = useCallback(
    (rawUrl: string) => {
      const scope = classifyAllowedDevServerUrl(rawUrl);
      if (!scope) return;
      if (isMobileRef.current || bridge.mode === 'mobile_pwa') {
        setMobileUrlSheetTarget({
          url: rawUrl,
          scope,
          startIndex: 0,
          endIndex: rawUrl.length,
        });
        return;
      }
      void openUrlInNativeBrowser(rawUrl);
    },
    [bridge.mode, openUrlInNativeBrowser],
  );

  const handleTerminalUrlActivateRef = useRef(handleTerminalUrlActivate);
  handleTerminalUrlActivateRef.current = handleTerminalUrlActivate;

  const sendRawInputBytes = useCallback((bytes: Uint8Array) => {
    if (isOfflineRef.current || !ptyHandleRef.current || bytes.byteLength === 0) return;
    ptyHandleRef.current.write(bytes);
  }, []);

  const clearTimers = useCallback(() => {
    if (loadingTimerRef.current !== null) {
      window.clearTimeout(loadingTimerRef.current);
      loadingTimerRef.current = null;
    }
    if (streamIdleTimerRef.current !== null) {
      window.clearTimeout(streamIdleTimerRef.current);
      streamIdleTimerRef.current = null;
    }
    if (droppedFlushTimerRef.current !== null) {
      window.clearTimeout(droppedFlushTimerRef.current);
      droppedFlushTimerRef.current = null;
    }
    pendingDroppedBytesRef.current = 0;
    if (resizeTimerRef.current !== null) {
      window.clearTimeout(resizeTimerRef.current);
      resizeTimerRef.current = null;
    }
    if (rafIdRef.current !== null) {
      window.cancelAnimationFrame(rafIdRef.current);
      rafIdRef.current = null;
    }
  }, []);

  const queueDroppedBytesReport = useCallback((delta: number) => {
    if (delta <= 0) return;
    pendingDroppedBytesRef.current += delta;
    if (!visibleRef.current) return;
    if (droppedFlushTimerRef.current !== null) return;
    droppedFlushTimerRef.current = window.setTimeout(() => {
      droppedFlushTimerRef.current = null;
      const toAdd = pendingDroppedBytesRef.current;
      pendingDroppedBytesRef.current = 0;
      if (toAdd > 0) {
        setDroppedBytesTotal((prev) => prev + toAdd);
      }
    }, DROPPED_BADGE_FLUSH_MS);
  }, []);

  const flushCoalescedOutput = useCallback(() => {
    rafIdRef.current = null;
    if (!visibleRef.current) return;
    const queue = pendingChunksRef.current;
    if (queue.length === 0) return;

    const { merged, consumedCount } = concatChunksUpTo(queue, MAX_FRAME_WRITE_BYTES);
    queue.splice(0, consumedCount);
    pendingQueuedBytesRef.current = Math.max(0, pendingQueuedBytesRef.current - merged.byteLength);

    if (merged.byteLength > 0) {
      let flushStart = 0;
      if (import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1') {
        flushStart = typeof performance !== 'undefined' ? performance.now() : 0;
      }
      if (!hasBufferOutputRef.current) {
        hasBufferOutputRef.current = true;
        setHasBufferOutput(true);
      }
      try {
        termRef.current?.write(merged);
      } catch {
        // Keep shadow preview resilient in headless JSDOM test environments
      }
      if (import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1') {
        if (typeof window !== 'undefined' && typeof performance !== 'undefined') {
          const elapsed = performance.now() - flushStart;
          const win = window as unknown as {
            __CC_PTY_FLUSH_STATS__?: { count: number; maxMs: number; over16MsCount: number };
          };
          if (!win.__CC_PTY_FLUSH_STATS__) {
            win.__CC_PTY_FLUSH_STATS__ = { count: 0, maxMs: 0, over16MsCount: 0 };
          }
          win.__CC_PTY_FLUSH_STATS__.count += 1;
          if (elapsed > win.__CC_PTY_FLUSH_STATS__.maxMs) {
            win.__CC_PTY_FLUSH_STATS__.maxMs = elapsed;
          }
          if (elapsed > 16) {
            win.__CC_PTY_FLUSH_STATS__.over16MsCount += 1;
          }
        }
      }

      const decoded = getDecoder().decode(merged, { stream: true });
      if (decoded.length > 0) {
        const nextShadow = (shadowTextRef.current + decoded).slice(-MAX_SHADOW_CHARS);
        shadowTextRef.current = nextShadow;
        if (!termRef.current) {
          setShadowPreview(nextShadow);
        }
        if (decoded.includes('http://') || decoded.includes('https://')) {
          const found = findDevServerUrlsInText(decoded);
          if (found.length > 0) {
            setDetectedUrls((prev) => {
              const byUrl = new Map<string, DetectedTerminalUrl>();
              for (const item of prev) byUrl.set(item.url, item);
              for (const item of found) byUrl.set(item.url, item);
              return Array.from(byUrl.values()).slice(-3);
            });
          }
        }
      }
    }

    if (!streamingRef.current) {
      streamingRef.current = true;
      setStreaming(true);
    }
    if (streamIdleTimerRef.current !== null) {
      window.clearTimeout(streamIdleTimerRef.current);
    }
    streamIdleTimerRef.current = window.setTimeout(() => {
      streamIdleTimerRef.current = null;
      streamingRef.current = false;
      setStreaming(false);
    }, STREAM_SETTLE_MS);

    if (pendingChunksRef.current.length > 0 && rafIdRef.current === null) {
      rafIdRef.current = window.requestAnimationFrame(flushCoalescedOutput);
    }
  }, [getDecoder]);

  const enqueueIncomingBytes = useCallback(
    (bytes: Uint8Array) => {
      if (bytes.byteLength === 0) return;
      const queue = pendingChunksRef.current;
      queue.push(bytes);
      pendingQueuedBytesRef.current += bytes.byteLength;

      // Client-side backpressure drop: cap queued backlog so a single 60fps frame never exceeds 16 ms.
      // While the terminal tab is hidden (`display: none`), keep a compact 16 KiB tail in memory
      // and skip hidden-DOM xterm writes so scrolling `Diff 审阅` suffers zero layout contention.
      const cap = visibleRef.current ? MAX_QUEUED_BYTES : MAX_HIDDEN_QUEUED_BYTES;
      let droppedHere = 0;
      while (pendingQueuedBytesRef.current > cap && queue.length > 1) {
        const evicted = queue.shift();
        if (evicted) {
          pendingQueuedBytesRef.current -= evicted.byteLength;
          droppedHere += evicted.byteLength;
        }
      }
      if (droppedHere > 0) {
        queueDroppedBytesReport(droppedHere);
      }

      if (visibleRef.current && rafIdRef.current === null) {
        rafIdRef.current = window.requestAnimationFrame(flushCoalescedOutput);
      }
    },
    [flushCoalescedOutput, queueDroppedBytesReport],
  );

  // Mount and configure `@xterm/xterm` once per mounted pane instance (zero autoFocus on mobile).
  // Deferred by 0 ms so React `<StrictMode>` synthetic mount->cleanup skips phantom `open()+dispose()`
  // races inside `@xterm/xterm` v5.5's internal Viewport `syncScrollArea` callback.
  useEffect(() => {
    const container = xtermHostRef.current;
    if (!container) return;

    let disposed = false;
    let terminal: Terminal | null = null;
    let fitAddon: FitAddon | null = null;
    let dataDisposable: { dispose(): void } | null = null;
    let observer: ResizeObserver | null = null;

    const initTimer = window.setTimeout(() => {
      if (disposed || !container.isConnected) return;
      try {
        terminal = new Terminal({
          fontFamily:
            "'JetBrains Mono', 'SF Mono', 'Cascadia Mono', Menlo, Monaco, Consolas, 'PingFang SC', monospace",
          fontSize: isMobileRef.current ? 13 : 12,
          lineHeight: 1.35,
          cursorBlink: true,
          scrollback: 5000,
          convertEol: false,
          disableStdin: isOfflineRef.current,
          theme: resolveTerminalTheme(theme),
        });

        fitAddon = new FitAddon();
        terminal.loadAddon(fitAddon);
        const linksAddon = new WebLinksAddon(
          (event, uri) => {
            event.preventDefault();
            handleTerminalUrlActivateRef.current(uri);
          },
          { urlRegex: XTERM_LOCAL_LAN_URL_REGEX },
        );
        terminal.loadAddon(linksAddon);

        terminal.attachCustomKeyEventHandler((ev: KeyboardEvent) => {
          if (ev.type !== 'keydown') return true;
          const mod = ev.metaKey || ev.ctrlKey;
          // Always let global workspace shortcuts (Cmd/Ctrl+\, Cmd/Ctrl+B, Cmd/Ctrl+,) bubble.
          if (mod && !ev.altKey && !ev.shiftKey) {
            const lower = ev.key.toLowerCase();
            if (ev.key === '\\' || lower === 'b' || ev.key === ',') {
              return false;
            }
            // Desktop Cmd/Ctrl+C: copy selection when active; otherwise let Ctrl+C send SIGINT (\x03).
            if (lower === 'c') {
              if (terminal?.hasSelection()) {
                const selected = terminal.getSelection();
                if (selected && typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
                  void navigator.clipboard.writeText(selected).catch(() => {});
                }
                return false;
              }
              // macOS Cmd+C without selection should not send stray character
              if (ev.metaKey && !ev.ctrlKey) {
                return false;
              }
            }
          }
          return true;
        });

        container.replaceChildren();
        terminal.open(container);
        dataDisposable = terminal.onData((text) => {
          if (isOfflineRef.current) return;
          const encoded = getEncoder().encode(text);
          ptyHandleRef.current?.write(encoded);
        });

        termRef.current = terminal;
        fitAddonRef.current = fitAddon;
        setXtermReady(true);

        // Replay any early welcome output that arrived during the 0 ms mount tick.
        if (shadowTextRef.current.length > 0) {
          terminal.write(shadowTextRef.current);
        }

        const syncDimensions = () => {
          if (disposed || !visibleRef.current || !fitAddon || !terminal) return;
          try {
            const cw = container.clientWidth;
            const ch = container.clientHeight;
            if (cw > 0 && ch > 0) {
              lastContainerPxRef.current = { w: cw, h: ch };
            }
            const dims = fitAddon.proposeDimensions();
            if (!dims) return;
            const cols = Math.floor(dims.cols);
            const rows = Math.floor(dims.rows);
            if (cols < 10 || rows < 4) return;
            if (cols !== lastSizeRef.current.cols || rows !== lastSizeRef.current.rows) {
              lastSizeRef.current = { cols, rows };
              terminal.resize(cols, rows);
              ptyHandleRef.current?.resize(cols, rows);
            }
          } catch {
            // Ignore layout measurements during hidden/unmounted transitions
          }
        };

        syncDimensions();
        if (typeof ResizeObserver !== 'undefined') {
          observer = new ResizeObserver(() => {
            if (resizeTimerRef.current !== null) {
              window.clearTimeout(resizeTimerRef.current);
            }
            resizeTimerRef.current = window.setTimeout(() => {
              resizeTimerRef.current = null;
              syncDimensions();
            }, RESIZE_DEBOUNCE_MS);
          });
          observer.observe(container);
        }
      } catch {
        // Headless JSDOM environments without full Canvas/DOM metrics fall back to shadow buffer cleanly
        termRef.current = null;
        fitAddonRef.current = null;
        setXtermReady(false);
      }
    }, 0);

    return () => {
      disposed = true;
      window.clearTimeout(initTimer);
      observer?.disconnect();
      dataDisposable?.dispose();
      const termToDispose = terminal;
      termRef.current = null;
      fitAddonRef.current = null;
      setXtermReady(false);
      if (termToDispose) {
        // Defer dispose past any pending xterm internal animation frame to avoid Viewport dimensions race.
        window.requestAnimationFrame(() => {
          try {
            termToDispose.dispose();
          } catch {
            // Ignore teardown noise
          }
        });
      }
    };
    // Mount xterm container once per TerminalPane lifecycle; theme & offline update dynamically below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Live Dark / Light semantic theme sync (`S-15` §14).
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.theme = resolveTerminalTheme(theme);
  }, [theme, xtermReady]);

  // Synchronize read-only stdin lock when Host goes offline or workspace is cleaned.
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.disableStdin = isOffline || isWorkspaceCleaned || phase !== 'ready';
  }, [isOffline, isWorkspaceCleaned, phase, xtermReady]);

  // Re-fit terminal dimensions & resume buffered tail flush when switching back from `Diff 审阅`.
  useEffect(() => {
    if (!visible) return;
    if (pendingDroppedBytesRef.current > 0) {
      const toAdd = pendingDroppedBytesRef.current;
      pendingDroppedBytesRef.current = 0;
      setDroppedBytesTotal((prev) => prev + toAdd);
    }
    let flushResumeTimer: number | null = null;
    if (pendingChunksRef.current.length > 0 && rafIdRef.current === null) {
      // Defer buffered chunk flush by one frame so unhiding `.cc-inspector-tabpanel` paints smoothly.
      flushResumeTimer = window.setTimeout(() => {
        flushResumeTimer = null;
        if (visibleRef.current && pendingChunksRef.current.length > 0 && rafIdRef.current === null) {
          rafIdRef.current = window.requestAnimationFrame(flushCoalescedOutput);
        }
      }, 16);
    }
    const timer = window.setTimeout(() => {
      const fitAddon = fitAddonRef.current;
      const term = termRef.current;
      if (!fitAddon || !term) return;
      try {
        const hostEl = xtermHostRef.current;
        if (
          hostEl &&
          hostEl.clientWidth > 0 &&
          hostEl.clientHeight > 0 &&
          hostEl.clientWidth === lastContainerPxRef.current.w &&
          hostEl.clientHeight === lastContainerPxRef.current.h
        ) {
          return;
        }
        if (hostEl && hostEl.clientWidth > 0 && hostEl.clientHeight > 0) {
          lastContainerPxRef.current = { w: hostEl.clientWidth, h: hostEl.clientHeight };
        }
        const dims = fitAddon.proposeDimensions();
        if (!dims) return;
        const cols = Math.floor(dims.cols);
        const rows = Math.floor(dims.rows);
        if (
          cols >= 10 &&
          rows >= 4 &&
          (cols !== lastSizeRef.current.cols || rows !== lastSizeRef.current.rows)
        ) {
          lastSizeRef.current = { cols, rows };
          term.resize(cols, rows);
          ptyHandleRef.current?.resize(cols, rows);
        }
      } catch {
        // Ignore fit measurement errors while transitioning visibility
      }
    }, RESIZE_DEBOUNCE_MS);
    return () => {
      if (flushResumeTimer !== null) {
        window.clearTimeout(flushResumeTimer);
      }
      window.clearTimeout(timer);
    };
  }, [visible, flushCoalescedOutput]);

  // iOS PWA / background tab stream suspension (`visibilitychange` -> `setPaused`, `S-15` §4.1).
  useEffect(() => {
    if (typeof document === 'undefined') return;
    const onVisibilityChange = () => {
      const hidden = document.visibilityState === 'hidden';
      ptyHandleRef.current?.setPaused?.(hidden);
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => document.removeEventListener('visibilitychange', onVisibilityChange);
  }, []);

  const startSession = useCallback(
    async (restart: boolean, isReattach = false) => {
      const version = ++scopeVersionRef.current;
      userClosedRef.current = false;
      let terminalEndedDuringOpen = false;

      if (ptyHandleRef.current) {
        ptyHandleRef.current.close({ terminateProcess: restart });
        ptyHandleRef.current = null;
      }

      if (restart) {
        try {
          termRef.current?.reset();
        } catch {
          // Ignore in JSDOM
        }
        shadowTextRef.current = '';
        hasBufferOutputRef.current = false;
        streamingRef.current = false;
        setShadowPreview('');
        setDetectedUrls([]);
        setHasBufferOutput(false);
        setStreaming(false);
        setDroppedBytesTotal(0);
      }

      setPtyError(null);
      setExitCode(null);
      phaseRef.current = 'starting';
      setPhase('starting');
      setShowLoadingHint(false);

      if (loadingTimerRef.current !== null) {
        window.clearTimeout(loadingTimerRef.current);
      }
      loadingTimerRef.current = window.setTimeout(() => {
        if (scopeVersionRef.current === version) {
          setShowLoadingHint(true);
        }
      }, LOADING_PHASE_DELAY_MS);

      const cols = Math.max(10, lastSizeRef.current.cols);
      const rows = Math.max(4, lastSizeRef.current.rows);

      try {
        const handle = await bridge.openPty(
          host.hostId,
          task.taskId,
          (bytes) => {
            if (scopeVersionRef.current !== version) return;
            if (phaseRef.current === 'starting') {
              if (loadingTimerRef.current !== null) {
                window.clearTimeout(loadingTimerRef.current);
                loadingTimerRef.current = null;
              }
              phaseRef.current = 'ready';
              setShowLoadingHint(false);
              setPhase('ready');
            }
            enqueueIncomingBytes(bytes);
          },
          {
            cols,
            rows,
            restart,
            onControl: (ev: PtyLifecycleEvent) => {
              if (scopeVersionRef.current !== version) return;
              if (ev.type === 'ready') {
                if (loadingTimerRef.current !== null) {
                  window.clearTimeout(loadingTimerRef.current);
                  loadingTimerRef.current = null;
                }
                if (isReattach && ev.replayedBytes > 0) {
                  // Clear stale pre-offline scrollback only once the Host confirms ring-buffer replay,
                  // preventing duplicate lines while keeping the buffer intact if re-attach fails.
                  pendingChunksRef.current = [];
                  pendingQueuedBytesRef.current = 0;
                  shadowTextRef.current = '';
                  if (!termRef.current) {
                    setShadowPreview('');
                  }
                  try {
                    termRef.current?.reset();
                  } catch {
                    // Ignore in JSDOM
                  }
                }
                setShowLoadingHint(false);
                setPhase('ready');
                if (ev.cwd) setCwdDisplay(ev.cwd);
                setSharedClientCount(Math.max(1, ev.sharedClientCount));
                onActiveStateChangeRef.current?.(true);
              } else if (ev.type === 'shared_clients') {
                setSharedClientCount(Math.max(1, ev.count));
              } else if (ev.type === 'backpressure') {
                if (ev.droppedBytes > 0) {
                  queueDroppedBytesReport(ev.droppedBytes);
                }
                if (streamingRef.current !== ev.active) {
                  streamingRef.current = ev.active;
                  setStreaming(ev.active);
                }
              } else if (ev.type === 'exited') {
                terminalEndedDuringOpen = true;
                setExitCode(ev.exitCode);
                streamingRef.current = false;
                setStreaming(false);
                setPhase('exited');
                onActiveStateChangeRef.current?.(false);
              } else if (ev.type === 'error') {
                terminalEndedDuringOpen = true;
                if (loadingTimerRef.current !== null) {
                  window.clearTimeout(loadingTimerRef.current);
                  loadingTimerRef.current = null;
                }
                setShowLoadingHint(false);
                streamingRef.current = false;
                setStreaming(false);
                setPtyError(ev.error);
                setPhase('error');
                onActiveStateChangeRef.current?.(false);
              }
            },
          },
        );

        if (scopeVersionRef.current !== version) {
          handle.close({ terminateProcess: false });
          return;
        }
        ptyHandleRef.current = handle;
        // Always forward measured container `(cols, rows)` once `openPty` resolves so remote PTY
        // never stays stuck at fallback `80x24` when startup latency exceeds the initial fit tick.
        try {
          const measured = fitAddonRef.current?.proposeDimensions();
          if (measured) {
            const mCols = Math.floor(measured.cols);
            const mRows = Math.floor(measured.rows);
            if (mCols >= 10 && mRows >= 4) {
              lastSizeRef.current = { cols: mCols, rows: mRows };
              termRef.current?.resize(mCols, mRows);
            }
          }
        } catch {
          // Retain last known safe dimensions if fit probe throws during transition
        }
        handle.resize(lastSizeRef.current.cols, lastSizeRef.current.rows);
        if (loadingTimerRef.current !== null) {
          window.clearTimeout(loadingTimerRef.current);
          loadingTimerRef.current = null;
        }
        setShowLoadingHint(false);
        if (!terminalEndedDuringOpen) {
          setPhase((prev) => (prev === 'starting' ? 'ready' : prev));
          onActiveStateChangeRef.current?.(true);
        }
      } catch (err: unknown) {
        if (scopeVersionRef.current !== version) return;
        if (loadingTimerRef.current !== null) {
          window.clearTimeout(loadingTimerRef.current);
          loadingTimerRef.current = null;
        }
        setShowLoadingHint(false);
        const mapped: AppError = isStructuredAppError(err)
          ? err
          : {
              code: 'PTY_SPAWN_FAILED',
              hostId: hostAliasRef.current,
              harness: null,
              summary: '工作区终端启动失败，请确认任务目录存在或重试',
              recovery: { kind: 'restart_pty', label: '重启终端' },
            };
        setPtyError(mapped);
        setPhase('error');
        onActiveStateChangeRef.current?.(false);
      }
    },
    [bridge, enqueueIncomingBytes, host.hostId, queueDroppedBytesReport, task.taskId],
  );

  const prevOfflineRef = useRef(isOffline);

  // Scoped lifecycle reset strictly keyed on `(bridge, host.hostId, task.taskId)` (`S-14` race hygiene).
  useEffect(() => {
    scopeVersionRef.current += 1;
    userClosedRef.current = false;
    prevOfflineRef.current = isOfflineRef.current;
    clearTimers();
    pendingChunksRef.current = [];
    pendingQueuedBytesRef.current = 0;
    shadowTextRef.current = '';
    setShadowPreview('');
    setDetectedUrls([]);
    setUrlFeedback(null);
    setMobileUrlSheetTarget(null);
    hasBufferOutputRef.current = false;
    setHasBufferOutput(false);
    setDroppedBytesTotal(0);
    setSharedClientCount(1);
    setPtyError(null);
    setExitCode(null);
    streamingRef.current = false;
    setStreaming(false);
    setShowLoadingHint(false);
    setCwdDisplay(task.worktreePath ?? task.branchName ?? task.taskId);

    try {
      termRef.current?.reset();
    } catch {
      // Ignore in JSDOM
    }

    if (isWorkspaceCleaned) {
      setPhase('closed');
      onActiveStateChangeRef.current?.(false);
    } else if (!isOfflineRef.current) {
      void startSession(false);
    } else {
      setPhase('closed');
    }

    return () => {
      // Unconditionally invalidate any in-flight `openPty` promises/callbacks on scope change or unmount.
      scopeVersionRef.current += 1;
      clearTimers();
      if (urlFeedbackTimerRef.current !== null) {
        window.clearTimeout(urlFeedbackTimerRef.current);
        urlFeedbackTimerRef.current = null;
      }
      // Detach on task switch without terminating the Host PTY (`10 min` keepalive, `S-15` §4.1).
      if (ptyHandleRef.current) {
        ptyHandleRef.current.close({ terminateProcess: false });
        ptyHandleRef.current = null;
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [bridge, host.hostId, task.taskId]);

  // Auto-reconnect PTY when Host transitions back online (unless user manually closed or workspace cleaned).
  useEffect(() => {
    const wasOffline = prevOfflineRef.current;
    prevOfflineRef.current = isOffline;
    if (wasOffline && !isOffline && !isWorkspaceCleaned && !userClosedRef.current) {
      void startSession(false, true);
    }
  }, [isOffline, isWorkspaceCleaned, startSession]);

  // One-shot command prefill for `HARNESS_AUTH_EXPIRED` desktop relogin (`S-17` §三 row 4):
  // auto-starts PTY if closed/exited, writes command WITHOUT trailing `\r`/`\n`, and focuses xterm on desktop.
  useEffect(() => {
    if (!prefillCommand) return;
    if (prefillCommand.targetTaskId !== task.taskId) return;
    if (prefillCommand.token === lastPrefillTokenRef.current) return;
    if (isOffline || isWorkspaceCleaned) return;

    if (phase === 'closed' || phase === 'exited' || phase === 'error') {
      if (lastPrefillAutoStartTokenRef.current === prefillCommand.token) {
        return;
      }
      lastPrefillAutoStartTokenRef.current = prefillCommand.token;
      void startSession(false);
      return;
    }

    if (phase !== 'ready' || !ptyHandleRef.current) {
      return;
    }

    const sanitized = prefillCommand.text.replace(/[\r\n]+/g, '').trim();
    if (!sanitized) {
      lastPrefillTokenRef.current = prefillCommand.token;
      return;
    }

    lastPrefillTokenRef.current = prefillCommand.token;
    ptyHandleRef.current.write(getEncoder().encode(sanitized));
    let focusRafId: number | null = null;
    if (!isMobileRef.current) {
      focusRafId = window.requestAnimationFrame(() => {
        focusRafId = null;
        try {
          termRef.current?.focus();
        } catch {
          // Ignore focus errors in headless environments
        }
      });
    }
    return () => {
      if (focusRafId !== null) {
        window.cancelAnimationFrame(focusRafId);
      }
    };
  }, [prefillCommand, task.taskId, phase, isOffline, isWorkspaceCleaned, startSession, getEncoder]);

  // If workspace becomes cleaned while mounted, invalidate in-flight open & tear down immediately.
  useEffect(() => {
    if (!isWorkspaceCleaned) return;
    scopeVersionRef.current += 1;
    clearTimers();
    if (ptyHandleRef.current) {
      ptyHandleRef.current.close({ terminateProcess: true });
      ptyHandleRef.current = null;
    }
    setShowLoadingHint(false);
    setPtyError(null);
    setExitCode(null);
    setPhase('closed');
    streamingRef.current = false;
    setStreaming(false);
    onActiveStateChangeRef.current?.(false);
  }, [isWorkspaceCleaned, clearTimers]);

  const handleClearScreen = useCallback(() => {
    try {
      termRef.current?.clear();
    } catch {
      // Ignore in JSDOM
    }
    shadowTextRef.current = '';
    setShadowPreview('');
    setDetectedUrls([]);
  }, []);

  const handleCloseTerminal = useCallback(() => {
    userClosedRef.current = true;
    scopeVersionRef.current += 1;
    clearTimers();
    if (ptyHandleRef.current) {
      ptyHandleRef.current.close({ terminateProcess: true });
      ptyHandleRef.current = null;
    }
    streamingRef.current = false;
    setStreaming(false);
    setShowLoadingHint(false);
    setPtyError(null);
    setExitCode(null);
    setPhase('closed');
    onActiveStateChangeRef.current?.(false);
  }, [clearTimers]);

  const handleRestartTerminal = useCallback(() => {
    if (isOffline || isWorkspaceCleaned) return;
    void startSession(true);
  }, [isOffline, isWorkspaceCleaned, startSession]);

  const restartDisabledReason = useMemo(() => {
    if (isWorkspaceCleaned) return '任务工作区已清理，无法启动终端';
    if (isOffline) return '宿主机离线，暂不可交互输入';
    return undefined;
  }, [isOffline, isWorkspaceCleaned]);

  const statusBadge = useMemo(() => {
    if (isWorkspaceCleaned) {
      return (
        <Badge tone="neutral" data-testid="pty-status-badge">
          工作区已清理
        </Badge>
      );
    }
    if (isOffline) {
      return (
        <Badge tone="warning" dot data-testid="pty-status-badge">
          宿主机离线
        </Badge>
      );
    }
    if (phase === 'error' || (phase === 'exited' && exitCode !== null && exitCode !== 0)) {
      return (
        <Badge tone="danger" dot data-testid="pty-status-badge">
          终端异常
        </Badge>
      );
    }
    if (phase === 'closed' || phase === 'exited') {
      return (
        <Badge tone="neutral" data-testid="pty-status-badge">
          终端已关闭
        </Badge>
      );
    }
    if (phase === 'starting') {
      return (
        <Badge tone={showLoadingHint ? 'accent' : 'neutral'} dot={showLoadingHint} pulse={showLoadingHint} data-testid="pty-status-badge">
          {showLoadingHint ? '正在启动…' : '终端连接中'}
        </Badge>
      );
    }
    if (streaming) {
      return (
        <Badge tone="accent" dot pulse data-testid="pty-status-badge">
          正在输出…
        </Badge>
      );
    }
    return (
      <Badge tone="success" dot data-testid="pty-status-badge">
        终端运行中
      </Badge>
    );
  }, [exitCode, isOffline, isWorkspaceCleaned, phase, showLoadingHint, streaming]);

  const showClosedEmptyState = !isWorkspaceCleaned && !isOffline && phase === 'closed';
  const showOfflineNeverStartedGuard = isOffline && !hasBufferOutput && !isWorkspaceCleaned;
  const showXtermStage =
    !isWorkspaceCleaned && !showClosedEmptyState && !showOfflineNeverStartedGuard;

  return (
    <section
      className="cc-pty-pane"
      aria-label="任务工作区应急终端"
      data-testid="terminal-pane"
      data-pty-phase={phase}
      data-pty-theme={theme}
    >
      {/* Toolbar: status badge, shared-client notice, worktree path, [清屏] [重启终端] [关闭终端] */}
      <div className="cc-pty-toolbar" data-testid="pty-toolbar">
        <div className="cc-pty-toolbar-meta">
          {statusBadge}
          {sharedClientCount >= 2 && !isOffline && !isWorkspaceCleaned ? (
            <Badge tone="neutral" data-testid="pty-shared-badge">
              多端共享终端
            </Badge>
          ) : null}
          {droppedBytesTotal > 0 ? (
            <span className="cc-pty-backpressure-meta" data-testid="pty-backpressure-meta">
              {`已限流跳过 ${Math.max(1, Math.round(droppedBytesTotal / 1024))} KiB`}
            </span>
          ) : null}
          <span className="cc-pty-cwd" translate="no" data-testid="pty-cwd-path">
            <MiddleTruncate text={cwdDisplay} />
          </span>
        </div>

        <div className="cc-pty-toolbar-actions">
          <Button
            variant="ghost"
            size="sm"
            onClick={handleClearScreen}
            disabled={!showXtermStage}
            data-testid="pty-clear-btn"
          >
            清屏
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={handleRestartTerminal}
            disabled={isOffline || isWorkspaceCleaned || phase === 'starting'}
            disabledReason={restartDisabledReason}
            data-testid="pty-restart-btn"
          >
            重启终端
          </Button>
          {phase === 'ready' && !isOffline && !isWorkspaceCleaned ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={handleCloseTerminal}
              data-testid="pty-close-btn"
            >
              关闭终端
            </Button>
          ) : null}
        </div>
      </div>

      {/* State 5: Offline Read-Only Buffer Strip (`S-15` §二 row 5) */}
      {isOffline && !isWorkspaceCleaned ? (
        <div className="cc-pty-offline-strip" role="status" data-testid="pty-offline-banner">
          <span className="cc-pty-offline-copy">
            宿主机当前离线 · 交互式终端需要实时连接，恢复在线后可点击重连
          </span>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              void onReconnectHost();
            }}
            data-testid="pty-reconnect-btn"
          >
            立即重连
          </Button>
        </div>
      ) : null}

      {/* State 6a: Spawn Failure ErrorBanner (`PTY_SPAWN_FAILED`, `S-15` §二 row 6 & §五) */}
      {ptyError && !isOffline && !isWorkspaceCleaned ? (
        <div className="cc-pty-banner-slot">
          <ErrorBanner
            summary={ptyError.summary}
            hostLabel={ptyError.hostId ?? host.alias}
            recoveryLabel={ptyError.recovery.label || '重启终端'}
            onRecover={handleRestartTerminal}
            data-testid="pty-error-banner"
          />
        </div>
      ) : null}

      {/* State 6b: Non-Zero Exit ErrorBanner (`exit 130`, `S-15` §二 row 6) */}
      {phase === 'exited' && exitCode !== null && exitCode !== 0 && !isOffline && !isWorkspaceCleaned ? (
        <div className="cc-pty-banner-slot">
          <ErrorBanner
            summary={`终端会话已退出（exit ${exitCode}）`}
            hostLabel={host.alias}
            recoveryLabel="重启终端"
            onRecover={handleRestartTerminal}
            data-testid="pty-exit-error-banner"
          />
        </div>
      ) : null}

      {/* Clean Exit (exit 0) calm prompt */}
      {phase === 'exited' &&
      (exitCode === 0 || exitCode === null) &&
      !ptyError &&
      !isOffline &&
      !isWorkspaceCleaned ? (
        <div className="cc-pty-offline-strip" role="status" data-testid="pty-clean-exit-banner">
          <span className="cc-pty-offline-copy">终端会话已正常退出（exit 0）</span>
          <Button
            variant="secondary"
            size="sm"
            onClick={handleRestartTerminal}
            disabled={isOffline || isWorkspaceCleaned}
            disabledReason={restartDisabledReason}
            data-testid="pty-clean-exit-restart-btn"
          >
            重启终端
          </Button>
        </div>
      ) : null}

      {/* Detected localhost / LAN dev-server links (B-06 zero iframe, keyboard + touch accessible) */}
      {detectedUrls.length > 0 && showXtermStage ? (
        <div className="cc-pty-url-bar" data-testid="pty-detected-urls">
          <span className="cc-pty-url-label">检测到开发服地址</span>
          <div className="cc-pty-url-chips">
            {detectedUrls.map((entry, idx) => (
              <Button
                key={entry.url}
                variant="ghost"
                size="sm"
                className="cc-pty-url-chip"
                onClick={() => handleTerminalUrlActivate(entry.url)}
                aria-label={
                  isMobile
                    ? `操作开发服链接 ${entry.url}`
                    : `在系统原生浏览器打开 ${entry.url}`
                }
                data-testid={`pty-url-link-${idx}`}
              >
                <span translate="no">{entry.url}</span>
              </Button>
            ))}
          </div>
          {urlFeedback ? (
            <span
              className={`cc-pty-url-feedback${urlFeedback.isWarn ? ' cc-pty-url-feedback--warn' : ''}`}
              role="status"
              data-testid="pty-url-feedback"
            >
              {urlFeedback.message}
            </span>
          ) : null}
        </div>
      ) : null}

      {/* State 7: Guarded / Disabled (Workspace Cleaned or Offline Never-Started) */}
      {isWorkspaceCleaned ? (
        <div className="cc-pty-center-state" data-testid="pty-guarded-state">
          <div className="cc-pty-guarded-card">
            <h3 className="cc-pty-guarded-title">任务工作区已清理，无法启动终端</h3>
            <p className="cc-pty-guarded-desc">
              当前任务的隔离 Worktree 目录已回收，请切换至其他活跃任务后使用应急终端。
            </p>
          </div>
        </div>
      ) : showOfflineNeverStartedGuard ? (
        <div className="cc-pty-center-state" data-testid="pty-offline-guarded-state">
          <div className="cc-pty-guarded-card">
            <h3 className="cc-pty-guarded-title">宿主机离线，暂不可交互输入</h3>
            <p className="cc-pty-guarded-desc">
              交互式终端需要与宿主机建立实时加密通道，不会进入离线密文信箱。
            </p>
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                void onReconnectHost();
              }}
              data-testid="pty-offline-guard-reconnect-btn"
            >
              立即重连
            </Button>
          </div>
        </div>
      ) : showClosedEmptyState ? (
        /* State 1: Empty (Explicitly Closed) */
        <div className="cc-pty-center-state">
          <EmptyState
            title="工作区终端已关闭"
            description="将在当前任务 Worktree 根目录启动隔离 Shell，关闭时自动清理全部子进程。"
            actionLabel="启动工作区终端"
            onAction={() => {
              void startSession(false);
            }}
            data-testid="pty-empty-state"
          />
        </div>
      ) : null}

      {/* Terminal Canvas Stage (always kept mounted so xterm preserves scrollback buffer offline) */}
      <div
        className={`cc-pty-stage${showXtermStage ? '' : ' cc-pty-xterm-host--hidden'}`}
        data-testid="pty-stage"
      >
        {/* State 2: Loading (> 150 ms anti-flicker window, CS-03 Q2) */}
        {phase === 'starting' && showLoadingHint ? (
          <div
            className="cc-pty-loading-overlay"
            role="status"
            data-testid="pty-loading-indicator"
          >
            正在启动任务工作区终端…
          </div>
        ) : null}

        <div
          ref={xtermHostRef}
          className="cc-pty-xterm-host"
          data-testid="pty-xterm-container"
        />

        {!xtermReady && shadowPreview ? (
          <pre className="cc-pty-cwd" data-testid="pty-shadow-fallback">
            {shadowPreview}
          </pre>
        ) : null}
      </div>

      {/* Mobile-only 5-key VT100 auxiliary shortcut bar (`>= 44x44px`, `visualViewport` docked) */}
      {isMobile && showXtermStage ? (
        <MobileTerminalKeybar
          disabled={isOffline || isWorkspaceCleaned || phase !== 'ready'}
          onSendBytes={sendRawInputBytes}
        />
      ) : null}

      {/* Mobile URL Action Bottom Sheet (`B-06` zero iframe; copy or try native browser) */}
      <ResponsiveOverlay
        open={mobileUrlSheetTarget !== null}
        onClose={() => setMobileUrlSheetTarget(null)}
        title="开发服预览链接"
        altitude="overlay"
        desktopVariant="modal"
        data-testid="pty-mobile-url-sheet"
      >
        {mobileUrlSheetTarget ? (
          <div className="cc-pty-mobile-url-sheet">
            <div className="cc-pty-mobile-url-preview" translate="no">
              {mobileUrlSheetTarget.url}
            </div>
            <div className="cc-pty-mobile-url-actions">
              <Button
                variant="primary"
                size="md"
                onClick={() => {
                  const target = mobileUrlSheetTarget.url;
                  setMobileUrlSheetTarget(null);
                  void copyUrlToClipboard(target);
                }}
                data-testid="pty-url-copy-btn"
              >
                复制链接
              </Button>
              <Button
                variant="secondary"
                size="md"
                onClick={() => {
                  const target = mobileUrlSheetTarget.url;
                  setMobileUrlSheetTarget(null);
                  void openUrlInNativeBrowser(target);
                }}
                data-testid="pty-url-open-btn"
              >
                浏览器打开
              </Button>
            </div>
          </div>
        ) : null}
      </ResponsiveOverlay>
    </section>
  );
}

function areTerminalPanePropsEqual(prev: TerminalPaneProps, next: TerminalPaneProps): boolean {
  return (
    prev.host.hostId === next.host.hostId &&
    prev.host.alias === next.host.alias &&
    prev.host.online === next.host.online &&
    (prev.snapshot?.phase ?? null) === (next.snapshot?.phase ?? null) &&
    (prev.snapshot?.routeTier ?? null) === (next.snapshot?.routeTier ?? null) &&
    prev.task.taskId === next.task.taskId &&
    prev.task.workMode === next.task.workMode &&
    prev.task.worktreePath === next.task.worktreePath &&
    prev.task.branchName === next.task.branchName &&
    prev.task.status === next.task.status &&
    prev.isMobile === next.isMobile &&
    prev.visible === next.visible &&
    (prev.prefillCommand?.token ?? null) === (next.prefillCommand?.token ?? null) &&
    (prev.prefillCommand?.text ?? null) === (next.prefillCommand?.text ?? null) &&
    (prev.prefillCommand?.targetTaskId ?? null) === (next.prefillCommand?.targetTaskId ?? null) &&
    prev.onReconnectHost === next.onReconnectHost &&
    prev.onActiveStateChange === next.onActiveStateChange
  );
}

export const TerminalPane = memo(TerminalPaneInner, areTerminalPanePropsEqual);
