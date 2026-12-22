import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  HarnessKind,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  ComposerInput,
  EmptyState,
  ErrorBanner,
  VirtualList,
  useScopedDraft,
  type ComposerSubmissionPhase,
} from '../../design-system';
import { MarkdownMessage } from './MarkdownMessage';
import { ThinkingBlock } from './ThinkingBlock';
import {
  appendOptimisticSteer,
  appendOptimisticUserPrompt,
  applyLiveEventBatch,
  createEmptyStreamState,
  prependBackfillEvents,
  reconcileOfflineQueuedPrompts,
  removeOfflineQueuedPrompt,
  toggleThinkingBlock,
  type StreamBlock,
  type StreamTimelineState,
} from './streamReducer';
import './EngineeringStreamView.css';

const DEFAULT_TASK_ID = 'task-default';
const SCROLL_STORAGE_PREFIX = 'cc-agent-scroll:';
const INTERRUPT_TIMEOUT_MS = 5_000;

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
    if (!raw) return undefined;
    const parsed = Number(raw);
    return Number.isFinite(parsed) && parsed > 0 ? parsed : undefined;
  } catch {
    return undefined;
  }
}

function writeSavedScrollOffset(scopeKey: string, offsetPx: number): void {
  try {
    if (offsetPx <= 0) {
      localStorage.removeItem(`${SCROLL_STORAGE_PREFIX}${scopeKey}`);
    } else {
      localStorage.setItem(`${SCROLL_STORAGE_PREFIX}${scopeKey}`, String(Math.round(offsetPx)));
    }
  } catch {
    // Ignore restricted storage mode
  }
}

export type InlineOfflineRevokeOutcome = 'removed' | 'already_consumed' | 'failed';

export interface RestoredDraftInjection {
  token: number;
  text: string;
}

export interface EngineeringStreamViewProps {
  host: HostSummary;
  snapshot: HostConnectionSnapshot | null;
  offlineQueue?: readonly OfflineQueueItem[];
  taskId?: string;
  restoredDraftInjection?: RestoredDraftInjection | null;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<InlineOfflineRevokeOutcome>;
  onReconnectHost?: () => Promise<void>;
  onOpenOfflineQueue?: () => void;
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
  restoredDraftInjection,
  onRevokeOfflineCmd,
  onReconnectHost,
  onOpenOfflineQueue,
}: EngineeringStreamViewProps) {
  const bridge = useClientBridge();
  const scopeKey = `${host.hostId}:${taskId}`;
  const [draft, setDraft] = useScopedDraft(scopeKey);

  const [stream, setStream] = useState<StreamTimelineState>(createEmptyStreamState);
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
  const scrollSaveTimerRef = useRef<number | null>(null);
  const loadingOlderRef = useRef(false);
  const hasMoreHistoryRef = useRef(true);
  const earliestSeqRef = useRef<number | null>(null);
  const hostAliasRef = useRef(host.alias);
  hostAliasRef.current = host.alias;

  earliestSeqRef.current = stream.earliestEventSeq;
  hasMoreHistoryRef.current = hasMoreHistory;

  const initialScrollTop = useMemo(() => readSavedScrollOffset(scopeKey), [scopeKey]);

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

  // Reset timeline & invalidate in-flight async calls when switching Host or Task scope
  useEffect(() => {
    clearSendTimers();
    clearInterruptTimer();
    sendAttemptIdRef.current += 1;
    scopeGenRef.current += 1;
    lastFailedActionRef.current = null;
    setStream(createEmptyStreamState());
    setSubmissionPhase('idle');
    setPhaseText(undefined);
    setInterrupting(false);
    setLoadingOlder(false);
    loadingOlderRef.current = false;
    setHasMoreHistory(true);
    setStreamActionError(null);
  }, [scopeKey, clearSendTimers, clearInterruptTimer]);

  // Reconcile offline-queued stream blocks with authoritative host offline queue (external revoke / skip / drain)
  useEffect(() => {
    const activeIds = new Set(offlineQueue.map((item) => item.clientCmdId));
    setStream((prev) => reconcileOfflineQueuedPrompts(prev, activeIds));
  }, [offlineQueue]);

  // Apply externally injected restored draft (e.g. `OfflineSkippedBanner` -> `[恢复原草稿至输入框]`)
  const lastInjectedTokenRef = useRef<number>(0);
  useEffect(() => {
    if (!restoredDraftInjection) return;
    if (restoredDraftInjection.token === lastInjectedTokenRef.current) return;
    lastInjectedTokenRef.current = restoredDraftInjection.token;
    setDraft(restoredDraftInjection.text);
    if (!isCoarseOrMobile()) {
      window.requestAnimationFrame(() => {
        composerTextareaRef.current?.focus();
      });
    }
  }, [restoredDraftInjection, setDraft]);

  // Subscribe to live Host event stream
  useEffect(() => {
    const unsubscribe = bridge.subscribeEvents(host.hostId, (batch) => {
      const relevant = batch.filter((ev) => !ev.taskId || ev.taskId === taskId);
      if (relevant.length === 0) return;
      setStream((prev) => applyLiveEventBatch(prev, relevant, hostAliasRef.current));
    });
    return unsubscribe;
  }, [bridge, host.hostId, taskId]);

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
      clearSendTimers();
      clearInterruptTimer();
      if (scrollSaveTimerRef.current !== null) {
        window.clearTimeout(scrollSaveTimerRef.current);
      }
    };
  }, [clearSendTimers, clearInterruptTimer]);

  const handleSaveScrollOffset = useCallback(
    (nextScrollTop: number) => {
      if (scrollSaveTimerRef.current !== null) {
        window.clearTimeout(scrollSaveTimerRef.current);
      }
      scrollSaveTimerRef.current = window.setTimeout(() => {
        scrollSaveTimerRef.current = null;
        writeSavedScrollOffset(scopeKey, nextScrollTop);
      }, 150);
    },
    [scopeKey],
  );

  const handleLoadOlder = useCallback(() => {
    const earliest = earliestSeqRef.current;
    if (loadingOlderRef.current || !hasMoreHistoryRef.current || earliest === null || earliest <= 1) {
      return;
    }
    const gen = scopeGenRef.current;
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
        setStream((prev) => prependBackfillEvents(prev, older, hostAliasRef.current));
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
  }, [bridge, host.hostId, taskId]);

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
      phaseTimerRef.current = window.setTimeout(() => {
        if (sendAttemptIdRef.current !== attemptId) return;
        setSubmissionPhase('phase_progress');
        setPhaseText('正在投递指令…');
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
        setStream((prev) =>
          appendOptimisticUserPrompt(prev, {
            clientCmdId: ack.clientCmdId,
            prompt: promptText,
            hostAlias: host.alias,
            tsMs: Date.now(),
            offlineQueued: ack.queuedOffline,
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
                harness: 'codex',
                summary: '指令投递失败，原草稿已完整保留在输入框中',
                recovery: { kind: 'restore_draft', label: '恢复草稿' },
              },
        );
      }
    },
    [bridge, host.hostId, host.alias, taskId, stream.lastTurnSeq, clearSendTimers, setDraft],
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
        setStream((prev) =>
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
                harness: 'codex',
                summary: '插入引导失败，引导文本已退回输入框',
                recovery: { kind: 'retry_turn', label: '重试操作' },
              },
        );
      }
    },
    [bridge, host.hostId, host.alias, taskId, clearSendTimers, setDraft],
  );

  const handleComposerSubmit = useCallback(
    (text: string) => {
      if (stream.running) {
        void dispatchSteer(text);
      } else {
        void dispatchTurnPrompt(text, true);
      }
    },
    [stream.running, dispatchSteer, dispatchTurnPrompt],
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
      setStream((prev) =>
        appendOptimisticUserPrompt(prev, {
          clientCmdId: ack.clientCmdId,
          prompt: promptToQueue,
          hostAlias: host.alias,
          tsMs: Date.now(),
          offlineQueued: ack.queuedOffline,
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
        harness: 'codex',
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
        setStream((prev) => ({ ...prev, running: false, activeTurnSeq: null }));
      } else {
        setStreamActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'TURN_EXECUTION_FAILED',
                hostId: host.alias,
                harness: 'codex',
                summary: '中断任务请求失败，请重新连接宿主机后重试',
                recovery: { kind: 'reconnect_now', label: '立即重连' },
              },
        );
      }
    }
  }, [bridge, host.hostId, host.alias, taskId, stream.running, interrupting, clearInterruptTimer]);

  const handleRevokeInlineOffline = useCallback(
    async (clientCmdId: string, originalPrompt: string) => {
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

      if (outcome === 'removed') {
        setStream((prev) => removeOfflineQueuedPrompt(prev, clientCmdId));
        setDraft(originalPrompt);
        if (!isCoarseOrMobile()) {
          window.requestAnimationFrame(() => {
            composerTextareaRef.current?.focus();
          });
        }
      } else if (outcome === 'already_consumed') {
        // Host already consumed & executed the queued command: remove stale queued badge without clobbering draft
        setStream((prev) => removeOfflineQueuedPrompt(prev, clientCmdId));
      }
      // On 'failed': keep offline anchor intact since ciphertext remains queued on cc-relay
    },
    [bridge, host.hostId, host.alias, onRevokeOfflineCmd, setDraft],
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
    bridge,
    host.hostId,
    dispatchSteer,
    dispatchTurnPrompt,
  ]);

  const handleToggleThinking = useCallback((blockId: string) => {
    setStream((prev) => toggleThinkingBlock(prev, blockId));
  }, []);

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

      // State 6: Error-Recoverable (never auto-collapses, Q3 / S-06 §2 row 6)
      return (
        <div className="cc-stream-row-pad">
          <ErrorBanner
            summary={`本次执行中断：${block.error.summary}`}
            hostLabel={block.error.hostId ?? host.alias}
            harness={block.error.harness ?? 'codex'}
            recoveryLabel="重试本轮"
            onRecover={() => {
              if (block.prompt.trim().length > 0) {
                void dispatchTurnPrompt(block.prompt, false);
              }
            }}
            secondaryLabel="恢复草稿"
            onSecondary={() => {
              setDraft(block.prompt);
              if (!isCoarseOrMobile()) {
                window.requestAnimationFrame(() => {
                  composerTextareaRef.current?.focus();
                });
              }
            }}
            data-testid="stream-turn-error-banner"
          />
        </div>
      );
    },
    [host.alias, handleRevokeInlineOffline, handleToggleThinking, dispatchTurnPrompt, setDraft],
  );

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';
  const composerPlaceholder = stream.running
    ? '运行中：输入补充引导并按 Enter 实时注入（Esc 不会中断任务）…'
    : isOffline
      ? `宿主机 ${host.alias} 离线：输入指令将加密暂存至离线信箱…`
      : `向 ${host.alias} 发送加密指令（Enter 发送，Shift+Enter 换行）…`;

  return (
    <section className="cc-stream-workspace" data-testid="engineering-stream-workspace">
      <div className="cc-stream-viewport-shell" ref={viewportHostRef}>
        {stream.blocks.length === 0 && !loadingOlder ? (
          <div className="cc-stream-empty-wrap">
            <EmptyState
              title={`已连接 ${host.alias}`}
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
          mode={stream.running ? 'running' : 'idle'}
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
          draftScopeKey={scopeKey}
          placeholder={composerPlaceholder}
          textareaRef={composerTextareaRef}
          data-testid="stream-composer"
        />
      </div>
    </section>
  );
}
