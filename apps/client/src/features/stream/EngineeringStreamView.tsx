import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  DomainEvent,
  HarnessKind,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  TaskDetail,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  ComposerInput,
  EmptyState,
  ErrorBanner,
  Skeleton,
  VirtualList,
  useScopedDraft,
  type ComposerSubmissionPhase,
} from '../../design-system';
import { FileEditRow } from './FileEditRow';
import { MarkdownMessage } from './MarkdownMessage';
import { ReadOnlyToolGroupCapsule } from './ReadOnlyToolGroupCapsule';
import { ShellExecRow } from './ShellExecRow';
import { ThinkingBlock } from './ThinkingBlock';
import { LAB_MOCK_ENABLED, MOCK_DEV_MODEL_ID } from '../tasks/taskValidation';
import {
  appendOptimisticSteer,
  appendOptimisticUserPrompt,
  applyLiveEventBatch,
  applySavedBlockToggles,
  createEmptyStreamState,
  prependBackfillEvents,
  prunePreFailureShellToggles,
  reconcileOfflineQueuedPrompts,
  removeOfflineQueuedPrompt,
  toggleThinkingBlock,
  toggleToolBlock,
  type StreamBlock,
  type StreamTimelineState,
} from './streamReducer';
import './EngineeringStreamView.css';

const DEFAULT_TASK_ID = 'task-default';
const SCROLL_STORAGE_PREFIX = 'cc-agent-scroll:';
const INTERRUPT_TIMEOUT_MS = 5_000;
const COLD_LOAD_SKELETON_DELAY_MS = 150;

const STREAM_EVENT_KINDS: ReadonlySet<DomainEvent['kind']> = new Set([
  'turn_started',
  'turn_completed',
  'turn_failed',
  'turn_steered',
  'thinking_delta',
  'thinking_completed',
  'tool_call_started',
  'tool_call_output_delta',
  'tool_call_completed',
  'file_edited',
  'message_delta',
  'message_completed',
]);

const HARNESS_LABEL: Record<HarnessKind, string> = {
  codex: 'Codex',
  claude: 'Claude',
  droid: 'Droid',
  agy: 'AGY',
};

const CLOCK_TIME_FORMATTER = new Intl.DateTimeFormat('zh-CN', {
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hour12: false,
});

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function isCoarseOrMobile(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(max-width: 767px), (pointer: coarse)').matches;
}

function formatClockTime(tsMs: number): string {
  try {
    return CLOCK_TIME_FORMATTER.format(new Date(tsMs));
  } catch {
    return '--:--:--';
  }
}

function readSavedScrollOffset(scopeKey: string): number | undefined {
  try {
    const raw = localStorage.getItem(`${SCROLL_STORAGE_PREFIX}${scopeKey}`);
    if (raw === null) return undefined;
    const parsed = Number(raw);
    return Number.isFinite(parsed) && parsed >= 0 ? parsed : undefined;
  } catch {
    return undefined;
  }
}

function writeSavedScrollOffset(scopeKey: string, offsetPx: number): void {
  try {
    const clamped = Math.max(0, Math.round(offsetPx));
    localStorage.setItem(`${SCROLL_STORAGE_PREFIX}${scopeKey}`, String(clamped));
  } catch {
    // Ignore restricted storage mode
  }
}

function writeScopedDraftIfEmpty(scopeKey: string, text: string): void {
  if (!text) return;
  try {
    const key = `cc-agent-draft:${scopeKey}`;
    if (!localStorage.getItem(key)) {
      localStorage.setItem(key, text);
    }
  } catch {
    // Ignore restricted storage mode
  }
}

export interface StreamHostCache {
  timelines: Map<string, StreamTimelineState>;
  scrollOffsets: Map<string, number>;
  hydratedColdScopes: Set<string>;
  /** CS-07 / S-11 §4.1: `userToggled` expanded state persisted in memory per `hostId:taskId` -> `blockId`. */
  toggledBlocks: Map<string, Map<string, boolean>>;
}

export function createStreamHostCache(): StreamHostCache {
  return {
    timelines: new Map(),
    scrollOffsets: new Map(),
    hydratedColdScopes: new Set(),
    toggledBlocks: new Map(),
  };
}

export type InlineOfflineRevokeOutcome = 'removed' | 'already_consumed' | 'failed';

export interface RestoredDraftInjection {
  token: number;
  text: string;
  targetTaskId?: string;
}

export interface EngineeringStreamViewProps {
  host: HostSummary;
  snapshot: HostConnectionSnapshot | null;
  offlineQueue?: readonly OfflineQueueItem[];
  taskId?: string;
  task?: TaskDetail | null;
  hostCache?: StreamHostCache;
  restoredDraftInjection?: RestoredDraftInjection | null;
  onCopyDraftToNewTask?: (draftText: string) => void;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<InlineOfflineRevokeOutcome>;
  onReconnectHost?: () => Promise<void>;
  onOpenOfflineQueue?: () => void;
  onOpenHostDoctor?: () => void;
}

/**
 * Single-column centered bubble-less engineering stream (`S-06`):
 * - Desktop max reading width `860px`; Mobile `100%` width (`16px` horizontal padding via shell).
 * - Q2 3-tier async send envelope (`0-150ms` silent lock -> `150ms-5s` phase copy -> `>5s` dual escape hatch).
 * - Q3 `< 32px` sticky-bottom lock + unread pill + `userToggled = true` permanent manual-expand immunity.
 * - Q4 `hostId:taskId` scoped draft & scroll persistence + upward `fetchEventsBefore` zero-jump backfill.
 */
export function EngineeringStreamView({
  host,
  snapshot,
  offlineQueue = [],
  taskId = DEFAULT_TASK_ID,
  task = null,
  hostCache,
  restoredDraftInjection,
  onCopyDraftToNewTask,
  onRevokeOfflineCmd,
  onReconnectHost,
  onOpenOfflineQueue,
  onOpenHostDoctor,
}: EngineeringStreamViewProps) {
  const bridge = useClientBridge();
  const scopeKey = `${host.hostId}:${taskId}`;
  const [draft, setDraft] = useScopedDraft(scopeKey);

  const fallbackCacheRef = useRef<StreamHostCache | null>(null);
  if (!fallbackCacheRef.current) {
    fallbackCacheRef.current = createStreamHostCache();
  }
  const activeCache = hostCache ?? fallbackCacheRef.current;
  const streamCacheRef = useRef<Map<string, StreamTimelineState>>(activeCache.timelines);
  streamCacheRef.current = activeCache.timelines;
  const inMemoryScrollOffsetsRef = useRef<Map<string, number>>(activeCache.scrollOffsets);
  inMemoryScrollOffsetsRef.current = activeCache.scrollOffsets;
  const hydratedColdScopesRef = useRef<Set<string>>(activeCache.hydratedColdScopes);
  hydratedColdScopesRef.current = activeCache.hydratedColdScopes;
  const toggledBlocksRef = useRef<Map<string, Map<string, boolean>>>(activeCache.toggledBlocks);
  toggledBlocksRef.current = activeCache.toggledBlocks;

  const scrollSaveTimersRef = useRef<Map<string, number>>(new Map());
  const pendingScrollSavesRef = useRef<Map<string, number>>(new Map());
  const scopeKeyRef = useRef(scopeKey);
  scopeKeyRef.current = scopeKey;

  const [streamState, setStreamState] = useState<{
    scopeKey: string;
    timeline: StreamTimelineState;
  }>(() => ({
    scopeKey,
    timeline: streamCacheRef.current.get(scopeKey) ?? createEmptyStreamState(),
  }));
  // Zero-bleed synchronous `< 2 ms` task switch: serve cached target timeline on the very first render frame
  const stream: StreamTimelineState =
    streamState.scopeKey === scopeKey
      ? streamState.timeline
      : (streamCacheRef.current.get(scopeKey) ?? createEmptyStreamState());
  const [coldLoading, setColdLoading] = useState(false);
  const [submissionPhase, setSubmissionPhase] = useState<ComposerSubmissionPhase>('idle');
  const [phaseText, setPhaseText] = useState<string | undefined>(undefined);
  const [interrupting, setInterrupting] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [hasMoreHistory, setHasMoreHistory] = useState(true);
  const [streamActionError, setStreamActionError] = useState<AppError | null>(null);
  const [viewportHeight, setViewportHeight] = useState(460);

  const viewportHostRef = useRef<HTMLDivElement | null>(null);
  const composerTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const sendAttemptIdRef = useRef(0);
  const scopeGenRef = useRef(0);
  const inFlightDraftRef = useRef('');
  const lastFailedActionRef = useRef<{ kind: 'send_turn' | 'steer_turn'; text: string } | null>(
    null,
  );
  const phaseTimerRef = useRef<number | null>(null);
  const escapeTimerRef = useRef<number | null>(null);
  const interruptTimerRef = useRef<number | null>(null);
  const coldLoadTimerRef = useRef<number | null>(null);
  const loadingOlderRef = useRef(false);
  const hasMoreHistoryRef = useRef(true);
  const earliestSeqRef = useRef<number | null>(null);
  const hostAliasRef = useRef(host.alias);
  hostAliasRef.current = host.alias;

  earliestSeqRef.current = stream.earliestEventSeq;
  hasMoreHistoryRef.current = hasMoreHistory;

  const commitScopeStream = useCallback(
    (targetScope: string, updater: (prev: StreamTimelineState) => StreamTimelineState) => {
      const prev = streamCacheRef.current.get(targetScope) ?? createEmptyStreamState();
      const rawNext = updater(prev);
      const savedToggles = toggledBlocksRef.current.get(targetScope);
      if (savedToggles) {
        prunePreFailureShellToggles(prev, rawNext, savedToggles);
      }
      const next = savedToggles ? applySavedBlockToggles(rawNext, savedToggles) : rawNext;
      streamCacheRef.current.set(targetScope, next);
      if (scopeKeyRef.current === targetScope) {
        setStreamState({ scopeKey: targetScope, timeline: next });
      }
    },
    [],
  );

  const initialScrollTop = useMemo(
    () => inMemoryScrollOffsetsRef.current.get(scopeKey) ?? readSavedScrollOffset(scopeKey),
    [scopeKey],
  );

  const clearSendTimers = useCallback(() => {
    if (phaseTimerRef.current !== null) {
      window.clearTimeout(phaseTimerRef.current);
      phaseTimerRef.current = null;
    }
    if (escapeTimerRef.current !== null) {
      window.clearTimeout(escapeTimerRef.current);
      escapeTimerRef.current = null;
    }
  }, []);

  const clearInterruptTimer = useCallback(() => {
    if (interruptTimerRef.current !== null) {
      window.clearTimeout(interruptTimerRef.current);
      interruptTimerRef.current = null;
    }
  }, []);

  const flushAllPendingScrollOffsets = useCallback(() => {
    for (const timer of scrollSaveTimersRef.current.values()) {
      window.clearTimeout(timer);
    }
    scrollSaveTimersRef.current.clear();
    for (const [key, offsetPx] of pendingScrollSavesRef.current.entries()) {
      writeSavedScrollOffset(key, offsetPx);
    }
    pendingScrollSavesRef.current.clear();
  }, []);

  // Switch task stream synchronously (< 2 ms warm cache hit; cold tasks hydrate once via `fetchEventsBefore`)
  useEffect(() => {
    flushAllPendingScrollOffsets();
    clearSendTimers();
    clearInterruptTimer();
    if (coldLoadTimerRef.current !== null) {
      window.clearTimeout(coldLoadTimerRef.current);
      coldLoadTimerRef.current = null;
    }
    sendAttemptIdRef.current += 1;
    const gen = ++scopeGenRef.current;
    lastFailedActionRef.current = null;
    setSubmissionPhase('idle');
    setPhaseText(undefined);
    setInterrupting(false);
    setLoadingOlder(false);
    loadingOlderRef.current = false;
    setHasMoreHistory(true);
    setStreamActionError(null);

    const cached = streamCacheRef.current.get(scopeKey);
    if (cached) {
      setStreamState({ scopeKey, timeline: cached });
      setColdLoading(false);
    } else {
      setStreamState({ scopeKey, timeline: createEmptyStreamState() });
      setColdLoading(false);
    }

    if (hydratedColdScopesRef.current.has(scopeKey)) {
      return;
    }

    const beforeSeq = cached?.earliestEventSeq ?? Number.MAX_SAFE_INTEGER;
    if (!cached || cached.blocks.length === 0) {
      coldLoadTimerRef.current = window.setTimeout(() => {
        if (scopeGenRef.current === gen) {
          setColdLoading(true);
        }
      }, COLD_LOAD_SKELETON_DELAY_MS);
    }

    void bridge
      .fetchEventsBefore(host.hostId, taskId, beforeSeq, 100)
      .then((older) => {
        if (scopeGenRef.current !== gen) return;
        hydratedColdScopesRef.current.add(scopeKey);
        if (older.length > 0) {
          commitScopeStream(scopeKey, (prev) =>
            prependBackfillEvents(prev, older, hostAliasRef.current),
          );
        } else {
          if (!streamCacheRef.current.has(scopeKey)) {
            streamCacheRef.current.set(scopeKey, createEmptyStreamState());
          }
          setHasMoreHistory(false);
        }
      })
      .catch(() => {
        // Non-fatal cold fetch failure: allow retry on revisit
      })
      .finally(() => {
        if (coldLoadTimerRef.current !== null) {
          window.clearTimeout(coldLoadTimerRef.current);
          coldLoadTimerRef.current = null;
        }
        if (scopeGenRef.current === gen) {
          setColdLoading(false);
        }
      });

    return () => {
      scopeGenRef.current += 1;
      if (coldLoadTimerRef.current !== null) {
        window.clearTimeout(coldLoadTimerRef.current);
        coldLoadTimerRef.current = null;
      }
    };
  }, [
    scopeKey,
    host.hostId,
    taskId,
    bridge,
    commitScopeStream,
    flushAllPendingScrollOffsets,
    clearSendTimers,
    clearInterruptTimer,
  ]);

  // Reconcile offline-queued stream blocks across ALL cached task scopes on this host (`CS-07`)
  useEffect(() => {
    const activeIds = new Set(offlineQueue.map((item) => item.clientCmdId));
    for (const [cachedScope, cachedTimeline] of streamCacheRef.current.entries()) {
      const next = reconcileOfflineQueuedPrompts(cachedTimeline, activeIds);
      if (next !== cachedTimeline) {
        streamCacheRef.current.set(cachedScope, next);
        if (cachedScope === scopeKeyRef.current) {
          setStreamState({ scopeKey: cachedScope, timeline: next });
        }
      }
    }
  }, [offlineQueue]);

  // Apply externally injected restored draft (e.g. `OfflineSkippedBanner` -> `[恢复原草稿至输入框]` or `S-09` copy-draft)
  const lastInjectedTokenRef = useRef<number>(0);
  useEffect(() => {
    if (!restoredDraftInjection) return;
    if (restoredDraftInjection.targetTaskId && restoredDraftInjection.targetTaskId !== taskId) {
      return;
    }
    if (restoredDraftInjection.token === lastInjectedTokenRef.current) return;
    lastInjectedTokenRef.current = restoredDraftInjection.token;
    setDraft(restoredDraftInjection.text);
    if (!isCoarseOrMobile()) {
      window.requestAnimationFrame(() => {
        composerTextareaRef.current?.focus();
      });
    }
  }, [restoredDraftInjection, taskId, setDraft]);

  // Subscribe once per Host so live events hydrate active & background tasks and cancel clears running state
  useEffect(() => {
    const unsubscribe = bridge.subscribeEvents(host.hostId, (batch) => {
      const grouped = new Map<string, typeof batch>();
      const terminatedTaskIds = new Set<string>();
      for (const ev of batch) {
        if (
          ev.event.kind === 'task_status_changed' &&
          ev.taskId &&
          (ev.event.status === 'cancelled' || ev.event.status === 'completed')
        ) {
          terminatedTaskIds.add(ev.taskId);
          continue;
        }
        if (!STREAM_EVENT_KINDS.has(ev.event.kind)) continue;
        const targetTaskId = ev.taskId ?? DEFAULT_TASK_ID;
        const bucket = grouped.get(targetTaskId);
        if (bucket) {
          bucket.push(ev);
        } else {
          grouped.set(targetTaskId, [ev]);
        }
      }
      for (const [evTaskId, group] of grouped.entries()) {
        const targetScope = `${host.hostId}:${evTaskId}`;
        commitScopeStream(targetScope, (prev) =>
          applyLiveEventBatch(prev, group, hostAliasRef.current),
        );
      }
      for (const termTaskId of terminatedTaskIds) {
        const targetScope = `${host.hostId}:${termTaskId}`;
        const existing = streamCacheRef.current.get(targetScope);
        if (existing && existing.running) {
          commitScopeStream(targetScope, (prev) => ({
            ...prev,
            running: false,
            activeTurnSeq: null,
          }));
        }
      }
    });
    return unsubscribe;
  }, [bridge, host.hostId, commitScopeStream]);

  // Clear interrupting state & timeout as soon as host confirms task returned to idle
  useEffect(() => {
    if (!stream.running && interrupting) {
      clearInterruptTimer();
      setInterrupting(false);
    }
  }, [stream.running, interrupting, clearInterruptTimer]);

  // Measure available vertical stream container height responsively
  useEffect(() => {
    const el = viewportHostRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const syncHeight = () => {
      const next = Math.max(180, Math.floor(el.clientHeight));
      setViewportHeight((prev) => (Math.abs(prev - next) >= 2 ? next : prev));
    };
    syncHeight();
    const ro = new ResizeObserver(syncHeight);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    return () => {
      flushAllPendingScrollOffsets();
      clearSendTimers();
      clearInterruptTimer();
      if (coldLoadTimerRef.current !== null) {
        window.clearTimeout(coldLoadTimerRef.current);
        coldLoadTimerRef.current = null;
      }
    };
  }, [flushAllPendingScrollOffsets, clearSendTimers, clearInterruptTimer]);

  const handleSaveScrollOffset = useCallback(
    (nextScrollTop: number) => {
      const rounded = Math.max(0, Math.round(nextScrollTop));
      inMemoryScrollOffsetsRef.current.set(scopeKey, rounded);
      pendingScrollSavesRef.current.set(scopeKey, rounded);
      const prevTimer = scrollSaveTimersRef.current.get(scopeKey);
      if (prevTimer !== undefined) {
        window.clearTimeout(prevTimer);
      }
      const nextTimer = window.setTimeout(() => {
        scrollSaveTimersRef.current.delete(scopeKey);
        const pending = pendingScrollSavesRef.current.get(scopeKey);
        if (pending !== undefined) {
          pendingScrollSavesRef.current.delete(scopeKey);
          writeSavedScrollOffset(scopeKey, pending);
        }
      }, 150);
      scrollSaveTimersRef.current.set(scopeKey, nextTimer);
    },
    [scopeKey],
  );

  const handleLoadOlder = useCallback(() => {
    const earliest = earliestSeqRef.current;
    if (loadingOlderRef.current || !hasMoreHistoryRef.current || earliest === null || earliest <= 1) {
      return;
    }
    const gen = scopeGenRef.current;
    const targetScope = scopeKeyRef.current;
    loadingOlderRef.current = true;
    setLoadingOlder(true);
    void bridge
      .fetchEventsBefore(host.hostId, taskId, earliest, 100)
      .then((older) => {
        if (scopeGenRef.current !== gen) return;
        if (older.length === 0) {
          setHasMoreHistory(false);
          return;
        }
        commitScopeStream(targetScope, (prev) =>
          prependBackfillEvents(prev, older, hostAliasRef.current),
        );
      })
      .catch(() => {
        // Non-fatal pagination error: allow user to scroll up again to retry
      })
      .finally(() => {
        if (scopeGenRef.current === gen) {
          loadingOlderRef.current = false;
          setLoadingOlder(false);
        }
      });
  }, [bridge, host.hostId, taskId, commitScopeStream]);

  const dispatchTurnPrompt = useCallback(
    async (promptText: string, clearComposerOnAck: boolean) => {
      const trimmed = promptText.trim();
      if (trimmed.length === 0) return;

      const attemptId = ++sendAttemptIdRef.current;
      inFlightDraftRef.current = promptText;
      lastFailedActionRef.current = null;
      setStreamActionError(null);
      setSubmissionPhase('silent_lock');
      setPhaseText(undefined);
      clearSendTimers();

      // Q2 3-tier envelope: 0–150 ms silent lock -> 150 ms–5 s phase copy -> > 5 s dual escape hatch
      const activeHarness = task?.defaultTriple.harness ?? 'claude';
      const activeModelId = task?.defaultTriple.modelId ?? 'claude-sonnet-4-6';
      const isDevMockModel =
        LAB_MOCK_ENABLED && task?.defaultTriple.modelId === MOCK_DEV_MODEL_ID;
      const isInitialClaudeBoot =
        task !== null &&
        task.defaultTriple.harness === 'claude' &&
        !isDevMockModel &&
        stream.lastTurnSeq === 0;
      phaseTimerRef.current = window.setTimeout(() => {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('phase_progress');
        setPhaseText(isInitialClaudeBoot ? '正在启动 Claude Code 会话…' : '正在投递指令…');
      }, 150);

      escapeTimerRef.current = window.setTimeout(() => {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('stalled_escape');
        setPhaseText('响应较慢（已等待 5s）');
      }, 5_000);

      try {
        const ack = await bridge.sendCommand(host.hostId, {
          type: 'send_turn',
          task_id: taskId,
          prompt: promptText,
          mentions: [],
          asset_hashes: [],
          expected_last_turn_seq: stream.lastTurnSeq,
        });
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        if (clearComposerOnAck) {
          setDraft('');
        }
        commitScopeStream(scopeKeyRef.current, (prev) =>
          appendOptimisticUserPrompt(prev, {
            clientCmdId: ack.clientCmdId,
            prompt: promptText,
            hostAlias: host.alias,
            tsMs: Date.now(),
            offlineQueued: ack.queuedOffline,
            harness: activeHarness,
            modelId: activeModelId,
          }),
        );
      } catch (err) {
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        // Zero-loss draft restoration on any failure (Q2)
        setDraft(promptText);
        lastFailedActionRef.current = { kind: 'send_turn', text: promptText };
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_SEND_TIMEOUT',
                hostId: host.alias,
                harness: task?.defaultTriple.harness ?? 'claude',
                summary: '指令投递失败，原草稿已完整保留在输入框中',
                recovery: { kind: 'restore_draft', label: '恢复草稿' },
              },
        );
      }
    },
    [
      bridge,
      host.hostId,
      host.alias,
      taskId,
      task?.defaultTriple.harness,
      task?.defaultTriple.modelId,
      stream.lastTurnSeq,
      clearSendTimers,
      setDraft,
      commitScopeStream,
    ],
  );

  const dispatchSteer = useCallback(
    async (steerText: string) => {
      const trimmed = steerText.trim();
      if (trimmed.length === 0) return;

      const attemptId = ++sendAttemptIdRef.current;
      inFlightDraftRef.current = steerText;
      lastFailedActionRef.current = null;
      setStreamActionError(null);
      setSubmissionPhase('silent_lock');
      setPhaseText(undefined);
      clearSendTimers();

      phaseTimerRef.current = window.setTimeout(() => {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('phase_progress');
        setPhaseText('正在注入引导…');
      }, 150);

      try {
        const ack = await bridge.sendCommand(host.hostId, {
          type: 'steer_turn',
          task_id: taskId,
          text: steerText,
          force_preempt: false,
        });
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        setDraft('');
        commitScopeStream(scopeKeyRef.current, (prev) =>
          appendOptimisticSteer(prev, {
            clientCmdId: ack.clientCmdId,
            text: steerText,
            tsMs: Date.now(),
          }),
        );
      } catch (err) {
        if (sendAttemptIdRef.current !== attemptId) return;
        clearSendTimers();
        setSubmissionPhase('idle');
        setPhaseText(undefined);
        // Restore steer guidance verbatim on failure (`S-06` §3 row 2)
        setDraft(steerText);
        lastFailedActionRef.current = { kind: 'steer_turn', text: steerText };
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: task?.defaultTriple.harness ?? 'claude',
                summary: '插入引导失败，引导文本已退回输入框',
                recovery: { kind: 'retry_turn', label: '重试操作' },
              },
        );
      }
    },
    [
      bridge,
      host.hostId,
      host.alias,
      taskId,
      task?.defaultTriple.harness,
      clearSendTimers,
      setDraft,
      commitScopeStream,
    ],
  );

  const isTaskCancelled = task?.status === 'cancelled';

  const handleComposerSubmit = useCallback(
    (text: string) => {
      if (isTaskCancelled) return;
      if (stream.running) {
        void dispatchSteer(text);
      } else {
        void dispatchTurnPrompt(text, true);
      }
    },
    [isTaskCancelled, stream.running, dispatchSteer, dispatchTurnPrompt],
  );

  const handleCancelRestoreEscape = useCallback(() => {
    sendAttemptIdRef.current += 1;
    clearSendTimers();
    setSubmissionPhase('idle');
    setPhaseText(undefined);
    if (inFlightDraftRef.current.length > 0) {
      setDraft(inFlightDraftRef.current);
    }
    if (!isCoarseOrMobile()) {
      window.requestAnimationFrame(() => {
        composerTextareaRef.current?.focus();
      });
    }
  }, [clearSendTimers, setDraft]);

  /**
   * Routes stalled `> 5 s` send escape genuinely through `ClientBridge.sendCommand(..., { preferOfflineMailbox: true })`
   * so the command receives a real UUIDv7, persists in the Sealed Offline Mailbox, updates topbar/queue drawer,
   * and clears the Composer draft ONLY after durable enqueue acknowledgement (`CS-02` / `CS-03 Q2`).
   */
  const handleQueueStalledOffline = useCallback(async () => {
    const promptToQueue = inFlightDraftRef.current || draft;
    if (promptToQueue.trim().length === 0) return;

    const attemptId = ++sendAttemptIdRef.current;
    clearSendTimers();
    setStreamActionError(null);
    setSubmissionPhase('silent_lock');
    setPhaseText(undefined);

    try {
      const ack = await bridge.sendCommand(
        host.hostId,
        {
          type: 'send_turn',
          task_id: taskId,
          prompt: promptToQueue,
          mentions: [],
          asset_hashes: [],
          expected_last_turn_seq: stream.lastTurnSeq,
        },
        { preferOfflineMailbox: true },
      );
      if (sendAttemptIdRef.current !== attemptId) return;
      setSubmissionPhase('idle');
      setPhaseText(undefined);
      setDraft('');
      commitScopeStream(scopeKeyRef.current, (prev) =>
        appendOptimisticUserPrompt(prev, {
          clientCmdId: ack.clientCmdId,
          prompt: promptToQueue,
          hostAlias: host.alias,
          tsMs: Date.now(),
          offlineQueued: ack.queuedOffline,
          harness: task?.defaultTriple.harness ?? 'claude',
          modelId: task?.defaultTriple.modelId ?? 'claude-sonnet-4-6',
        }),
      );
    } catch (err) {
      if (sendAttemptIdRef.current !== attemptId) return;
      setSubmissionPhase('idle');
      setPhaseText(undefined);
      // Preserve draft verbatim if offline mailbox enqueue failed (e.g., 8 MiB quota full)
      setDraft(promptToQueue);
      lastFailedActionRef.current = { kind: 'send_turn', text: promptToQueue };
      setStreamActionError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'RELAY_UNREACHABLE',
              hostId: host.alias,
              harness: null,
              summary: '转入离线密文信箱失败，原草稿已完整保留在输入框中',
              recovery: { kind: 'reconnect_now', label: '立即重连' },
            },
      );
    }
  }, [bridge, host.hostId, host.alias, taskId, stream.lastTurnSeq, draft, clearSendTimers, setDraft]);

  const handleInterrupt = useCallback(async () => {
    if (!stream.running || interrupting) return;
    const gen = scopeGenRef.current;
    setInterrupting(true);
    setStreamActionError(null);
    clearInterruptTimer();

    // `S-06` §3 row 3: timeout prompts user to reconnect if host stop confirmation does not arrive
    interruptTimerRef.current = window.setTimeout(() => {
      if (scopeGenRef.current !== gen) return;
      interruptTimerRef.current = null;
      setInterrupting(false);
      setStreamActionError({
        code: 'TURN_SEND_TIMEOUT',
        hostId: host.alias,
        harness: task?.defaultTriple.harness ?? 'claude',
        summary: '中断任务响应超时，宿主机尚未确认停止，请重新连接宿主机同步状态',
        recovery: { kind: 'reconnect_now', label: '立即重连' },
      });
    }, INTERRUPT_TIMEOUT_MS);

    try {
      await bridge.sendCommand(host.hostId, {
        type: 'interrupt_task',
        task_id: taskId,
      });
    } catch (err) {
      if (scopeGenRef.current !== gen) return;
      clearInterruptTimer();
      setInterrupting(false);
      if (isStructuredAppError(err) && err.code === 'TASK_ALREADY_IDLE') {
        commitScopeStream(scopeKeyRef.current, (prev) => ({
          ...prev,
          running: false,
          activeTurnSeq: null,
        }));
      } else {
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: task?.defaultTriple.harness ?? 'claude',
                summary: '中断任务请求失败，请重新连接宿主机后重试',
                recovery: { kind: 'reconnect_now', label: '立即重连' },
              },
        );
      }
    }
  }, [
    bridge,
    host.hostId,
    host.alias,
    taskId,
    task?.defaultTriple.harness,
    stream.running,
    interrupting,
    clearInterruptTimer,
    commitScopeStream,
  ]);

  const handleRevokeInlineOffline = useCallback(
    async (clientCmdId: string, originalPrompt: string) => {
      const gen = scopeGenRef.current;
      const targetScope = scopeKeyRef.current;
      let outcome: InlineOfflineRevokeOutcome = 'failed';
      if (onRevokeOfflineCmd) {
        outcome = await onRevokeOfflineCmd(clientCmdId);
      } else {
        try {
          await bridge.sendCommand(host.hostId, {
            type: 'revoke_offline_command',
            target_cmd_id: clientCmdId,
          });
          outcome = 'removed';
        } catch (err) {
          if (isStructuredAppError(err) && err.code === 'OFFLINE_CMD_ALREADY_CONSUMED') {
            outcome = 'already_consumed';
          } else {
            outcome = 'failed';
            if (scopeGenRef.current === gen) {
              setStreamActionError(
                isStructuredAppError(err)
                  ? err
                  : {
                      code: 'RELAY_UNREACHABLE',
                      hostId: host.alias,
                      harness: null,
                      summary: '撤回离线指令失败，请检查与中继节点的连接后重试',
                      recovery: { kind: 'reconnect_now', label: '立即重连' },
                    },
              );
            }
          }
        }
      }

      if (outcome === 'removed') {
        commitScopeStream(targetScope, (prev) => removeOfflineQueuedPrompt(prev, clientCmdId));
        if (scopeGenRef.current === gen) {
          setDraft(originalPrompt);
          if (!isCoarseOrMobile()) {
            window.requestAnimationFrame(() => {
              composerTextareaRef.current?.focus();
            });
          }
        } else {
          // User already switched away: preserve restored draft in originating task's slot without clobbering active Composer
          writeScopedDraftIfEmpty(targetScope, originalPrompt);
        }
      } else if (outcome === 'already_consumed') {
        commitScopeStream(targetScope, (prev) => removeOfflineQueuedPrompt(prev, clientCmdId));
      }
    },
    [bridge, host.hostId, host.alias, onRevokeOfflineCmd, setDraft, commitScopeStream],
  );

  const handleRecoverStreamActionError = useCallback(() => {
    const err = streamActionError;
    if (!err) return;
    setStreamActionError(null);

    if (err.recovery.kind === 'reconnect_now') {
      if (onReconnectHost) {
        void onReconnectHost();
      } else {
        void bridge.reconnectHostNow(host.hostId);
      }
      return;
    }

    if (err.recovery.kind === 'manage_offline_queue' && onOpenOfflineQueue) {
      onOpenOfflineQueue();
      return;
    }

    if (err.recovery.kind === 'open_host_doctor' && onOpenHostDoctor) {
      onOpenHostDoctor();
      return;
    }

    if (err.recovery.kind === 'retry_turn' && lastFailedActionRef.current) {
      const pending = lastFailedActionRef.current;
      if (pending.kind === 'steer_turn') {
        void dispatchSteer(pending.text);
      } else {
        void dispatchTurnPrompt(pending.text, true);
      }
      return;
    }

    if (!isCoarseOrMobile()) {
      composerTextareaRef.current?.focus();
    }
  }, [
    streamActionError,
    onReconnectHost,
    onOpenOfflineQueue,
    onOpenHostDoctor,
    bridge,
    host.hostId,
    dispatchSteer,
    dispatchTurnPrompt,
  ]);

  const recordToggleAndCommit = useCallback(
    (blockId: string, updater: (prev: StreamTimelineState) => StreamTimelineState) => {
      const targetScope = scopeKeyRef.current;
      const prev = streamCacheRef.current.get(targetScope) ?? createEmptyStreamState();
      const next = updater(prev);
      const toggled = next.blocks.find((b) => b.id === blockId);
      if (
        toggled &&
        (toggled.kind === 'thinking' ||
          toggled.kind === 'readonly_tool_group' ||
          toggled.kind === 'file_edit_row' ||
          toggled.kind === 'shell_exec_row')
      ) {
        let scopeMap = toggledBlocksRef.current.get(targetScope);
        if (!scopeMap) {
          scopeMap = new Map<string, boolean>();
          toggledBlocksRef.current.set(targetScope, scopeMap);
        }
        scopeMap.set(blockId, toggled.expanded);
      }
      streamCacheRef.current.set(targetScope, next);
      if (scopeKeyRef.current === targetScope) {
        setStreamState({ scopeKey: targetScope, timeline: next });
      }
    },
    [],
  );

  const handleToggleThinking = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleThinkingBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const handleToggleToolBlock = useCallback(
    (blockId: string) => {
      recordToggleAndCommit(blockId, (prev) => toggleToolBlock(prev, blockId));
    },
    [recordToggleAndCommit],
  );

  const renderBlock = useCallback(
    (block: StreamBlock) => {
      if (block.kind === 'user_prompt') {
        return (
          <div className="cc-stream-row-pad">
            <article
              className={`cc-user-anchor${block.offlineQueued ? ' cc-user-anchor--offline' : ''}`}
              data-testid={block.offlineQueued ? 'stream-user-anchor-offline' : 'stream-user-anchor'}
              data-event-seq={block.eventSeq ?? undefined}
            >
              <div className="cc-user-anchor-head">
                <span className="cc-user-anchor-role">用户指令</span>
                <div className="cc-user-anchor-meta">
                  <span translate="no">{block.hostAlias}</span>
                  <Badge tone={block.harness} dot>
                    <span translate="no">{`${HARNESS_LABEL[block.harness]} · ${block.modelId}`}</span>
                  </Badge>
                  <span translate="no">{formatClockTime(block.tsMs)}</span>
                  {block.offlineQueued ? (
                    <Badge tone="warning" dot data-testid="stream-offline-badge">
                      已入离线信箱
                    </Badge>
                  ) : null}
                </div>
              </div>
              <div className="cc-user-anchor-body">{block.prompt}</div>
              {block.offlineQueued && block.clientCmdId ? (
                <div className="cc-user-anchor-offline-bar">
                  <span>宿主机离线，指令已加密暂存至离线信箱</span>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      void handleRevokeInlineOffline(block.clientCmdId as string, block.prompt);
                    }}
                    data-testid="stream-offline-revoke-btn"
                  >
                    撤回
                  </Button>
                </div>
              ) : null}
            </article>
          </div>
        );
      }

      if (block.kind === 'thinking') {
        return (
          <div className="cc-stream-row-pad">
            <ThinkingBlock block={block} onToggle={handleToggleThinking} />
          </div>
        );
      }

      if (block.kind === 'readonly_tool_group') {
        return (
          <div className="cc-stream-row-pad">
            <ReadOnlyToolGroupCapsule block={block} onToggle={handleToggleToolBlock} />
          </div>
        );
      }

      if (block.kind === 'file_edit_row') {
        return (
          <div className="cc-stream-row-pad">
            <FileEditRow block={block} onToggle={handleToggleToolBlock} />
          </div>
        );
      }

      if (block.kind === 'shell_exec_row') {
        return (
          <div className="cc-stream-row-pad">
            <ShellExecRow block={block} onToggle={handleToggleToolBlock} />
          </div>
        );
      }

      if (block.kind === 'steer') {
        const prefix = block.mode === 'native_live' ? '⚡ 已实时注入引导' : '⏳ 已排队引导';
        return (
          <div className="cc-stream-row-pad">
            <div className="cc-steer-row" role="status" data-testid="stream-steer-anchor">
              <span className="cc-steer-prefix">{prefix}</span>
              <span className="cc-steer-text">{block.text}</span>
            </div>
          </div>
        );
      }

      if (block.kind === 'assistant_message') {
        return (
          <div className="cc-stream-row-pad">
            <MarkdownMessage block={block} />
          </div>
        );
      }

      // State 6: Error-Recoverable (never auto-collapses, Q3 / S-06 & S-11 §2 row 6)
      const isDoctorRecovery = block.error.recovery.kind === 'open_host_doctor';
      const canRetryPrompt = block.retryable && block.prompt.trim().length > 0;
      const primaryLabel = isDoctorRecovery
        ? block.error.recovery.label || '打开环境体检'
        : canRetryPrompt
          ? '重试本轮'
          : '恢复草稿';
      const handlePrimaryRecover = () => {
        if (isDoctorRecovery) {
          onOpenHostDoctor?.();
          return;
        }
        if (canRetryPrompt) {
          void dispatchTurnPrompt(block.prompt, false);
          return;
        }
        setDraft(block.prompt);
      };
      const secondaryLabel = isDoctorRecovery
        ? canRetryPrompt
          ? '重试本轮'
          : '恢复草稿'
        : canRetryPrompt
          ? '恢复草稿'
          : undefined;
      const handleSecondaryRecover = () => {
        if (isDoctorRecovery && canRetryPrompt) {
          void dispatchTurnPrompt(block.prompt, false);
          return;
        }
        setDraft(block.prompt);
        if (!isCoarseOrMobile()) {
          window.requestAnimationFrame(() => {
            composerTextareaRef.current?.focus();
          });
        }
      };

      return (
        <div className="cc-stream-row-pad">
          <ErrorBanner
            summary={
              isDoctorRecovery ? block.error.summary : `本次执行中断：${block.error.summary}`
            }
            hostLabel={block.error.hostId ?? host.alias}
            harness={block.error.harness ?? task?.defaultTriple.harness ?? 'claude'}
            recoveryLabel={primaryLabel}
            onRecover={handlePrimaryRecover}
            secondaryLabel={secondaryLabel}
            onSecondary={secondaryLabel ? handleSecondaryRecover : undefined}
            data-testid="stream-turn-error-banner"
          />
        </div>
      );
    },
    [
      host.alias,
      task?.defaultTriple.harness,
      handleRevokeInlineOffline,
      handleToggleThinking,
      handleToggleToolBlock,
      onOpenHostDoctor,
      dispatchTurnPrompt,
      setDraft,
    ],
  );

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';
  const composerPlaceholder = isTaskCancelled
    ? '该任务已取消，草稿仍安全保留在此处，可点击上方按钮复制草稿新建任务…'
    : stream.running
      ? '运行中：输入补充引导并按 Enter 实时注入（Esc 不会中断任务）…'
      : isOffline
        ? `宿主机 ${host.alias} 离线：输入指令将加密暂存至离线信箱…`
        : `向 ${host.alias} 发送加密指令（Enter 发送，Shift+Enter 换行）…`;

  return (
    <section className="cc-stream-workspace" data-testid="engineering-stream-workspace">
      <div className="cc-stream-viewport-shell" ref={viewportHostRef}>
        {coldLoading && stream.blocks.length === 0 ? (
          <div className="cc-stream-empty-wrap">
            <Skeleton
              rows={3}
              rowHeight={72}
              label="正在载入任务历史…"
              data-testid="stream-cold-skeleton"
            />
          </div>
        ) : stream.blocks.length === 0 && !loadingOlder ? (
          <div className="cc-stream-empty-wrap">
            <EmptyState
              title={task ? `任务「${task.title}」已就绪` : `已连接 ${host.alias}`}
              description="在下方输入指令即可验证端到端加密流式对话。"
              data-testid="stream-empty-state"
            />
          </div>
        ) : (
          <VirtualList
            key={scopeKey}
            items={stream.blocks}
            estimateItemHeight={96}
            height={viewportHeight}
            followBottom
            stickyThresholdPx={32}
            dynamicRowHeight
            actionSeq={stream.actionSeq}
            onReachTop={handleLoadOlder}
            initialScrollTop={initialScrollTop}
            onScrollOffsetChange={handleSaveScrollOffset}
            className="cc-stream-vlist"
            topSlot={
              loadingOlder ? (
                <div
                  className="cc-stream-backfill-pill"
                  role="status"
                  data-testid="stream-backfill-loading"
                >
                  正在加载更早记录…
                </div>
              ) : null
            }
            getItemKey={(item) => item.id}
            renderItem={renderBlock}
            data-testid="stream-vlist"
          />
        )}
      </div>

      <div className="cc-stream-composer-dock">
        {isTaskCancelled ? (
          <div
            className="cc-task-cancelled-banner"
            role="status"
            data-testid="task-cancelled-draft-banner"
          >
            <div className="cc-task-cancelled-banner-copy">
              <Badge tone="neutral">已取消</Badge>
              <span>
                该任务已取消，无法继续发送指令
                {draft.trim().length > 0 ? '；未发草稿已完整保留在输入框中。' : '。'}
              </span>
            </div>
            {onCopyDraftToNewTask ? (
              <Button
                variant="secondary"
                size="sm"
                onClick={() => onCopyDraftToNewTask(draft)}
                data-testid="copy-draft-new-task-btn"
              >
                复制草稿新建任务
              </Button>
            ) : null}
          </div>
        ) : null}

        {streamActionError ? (
          <ErrorBanner
            summary={streamActionError.summary}
            hostLabel={streamActionError.hostId ?? host.alias}
            harness={streamActionError.harness ?? undefined}
            recoveryLabel={streamActionError.recovery.label}
            onRecover={handleRecoverStreamActionError}
            data-testid="stream-action-error-banner"
          />
        ) : null}

        <ComposerInput
          value={draft}
          onChange={setDraft}
          onSubmit={handleComposerSubmit}
          mode={stream.running && !isTaskCancelled ? 'running' : 'idle'}
          submissionPhase={submissionPhase}
          phaseText={phaseText}
          onQueueOffline={() => {
            void handleQueueStalledOffline();
          }}
          onCancelRestore={handleCancelRestoreEscape}
          onInterrupt={() => {
            void handleInterrupt();
          }}
          interrupting={interrupting}
          emptyDisabledReason="请输入指令内容"
          submitDisabledReason={
            isTaskCancelled ? '该任务已取消，请复制草稿新建任务' : undefined
          }
          draftScopeKey={scopeKey}
          placeholder={composerPlaceholder}
          textareaRef={composerTextareaRef}
          data-testid="stream-composer"
        />
      </div>
    </section>
  );
}
