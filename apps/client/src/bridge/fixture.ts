import type {
  AppError,
  ClientCommand,
  DomainEvent,
  EventEnvelope,
  ExecutorTriple,
  HostConnectionSnapshot,
  OfflineQueueItem,
} from './generated';

export type S06ScenarioId =
  | 'scenario-06-happy-stream'
  | 'scenario-06-slow-5s-escape'
  | 'scenario-06-scroll-lock-and-manual-toggle'
  | 'scenario-06-ime-and-draft-persistence'
  | 'scenario-06-offline-mailbox-and-skip'
  | 'scenario-06-long-stream-backfill';

export interface StreamFixtureModeOptions {
  gated?: boolean;
  failNextTurn?: boolean;
  slowHang?: boolean;
  backfillDelayMs?: number;
}

export interface StreamFixtureStats {
  sentTurnCount: number;
  steeredCount: number;
  interruptCount: number;
  backfillCallCount: number;
  lastPrompt: string | null;
}

export interface StreamFixtureController {
  seedScenario(
    scenarioId: S06ScenarioId,
    options?: { loadFull10k?: boolean; backfillDelayMs?: number },
  ): void;
  setStreamMode(opts: StreamFixtureModeOptions): void;
  startThinkingStream(prompt?: string): void;
  burstMessageDeltas(count: number): void;
  completeActiveTurn(opts?: { includeCodeBlock?: boolean; tps?: number }): void;
  triggerTurnFailed(prompt?: string): void;
  triggerOfflineSkippedReconnect(restoredDraft: string): void;
  emitRemoteDeviceTurnStarted(prompt: string): void;
  getStats(): StreamFixtureStats;
  resetStream(): void;
}

export interface StreamTheatreHostHooks {
  defaultHostId: string;
  defaultHostAlias: string;
  defaultTaskId: string;
  ensureDefaultHostOnline(): void;
  setDefaultHostOffline(): void;
  getSnapshot(hostId: string): HostConnectionSnapshot | undefined;
  enqueueOfflineCommand(
    hostId: string,
    taskId: string,
    summaryLabel: string,
    payloadByteLen: number,
  ): { clientCmdId: string; item: OfflineQueueItem };
  emitOfflineSkippedNotice(hostId: string, restoredDraft: string): void;
  clearBufferedEvents(hostId?: string): void;
  emitEvents(hostId: string, batch: EventEnvelope[]): void;
  nextCmdId(): string;
}

const DEFAULT_TRIPLE: ExecutorTriple = {
  harness: 'codex',
  modelId: 'gpt-5.4',
  effort: 'high',
};

const THINKING_LINES: readonly string[] = [
  '1. 校验 L0 36B 线缆帧头与 ChaCha20-Poly1305 AEAD 会话密钥…\n',
  '2. 通过 cc-db 单写 WAL Actor 分配严格单调 event_seq 游标…\n',
  '3. 核对单栏无气泡工程流桌面 860px 最大正文宽与移动端 100% 满宽规范…\n',
  '4. 校验进行中 ThinkingBlock 5 行底部渐隐预览与 tabular-nums 实时秒表…\n',
  '5. 核验 < 32px 粘性追底锁、上滚未读胶囊与 userToggled = true 永久免疫…\n',
  '6. 检查中文 IME 双重组字守卫与 hostId + taskId 草稿持久化隔离…\n',
  '7. 准备结构化 Markdown 与带横向滚动的 Rust 代码块及实时 TPS 统计…\n',
  '8. 核对零未闭环假控件（Zero-Stub CS-02）与 44×44px 触控热区…\n',
];

const SAMPLE_RUST_RESPONSE = [
  '已完成端到端加密流式对话与粘性追底锁校验，核心判定函数如下：\n\n',
  '```rust\n',
  'pub fn is_sticky_bottom_engaged(scroll_height_px: f64, scroll_top_px: f64, viewport_height_px: f64) -> bool {\n',
  '    let distance_from_bottom_px = (scroll_height_px - scroll_top_px - viewport_height_px).max(0.0);\n',
  '    distance_from_bottom_px < 32.0\n',
  '}\n',
  '```\n\n',
  '全链路经 36B AEAD 密文帧直达 `cc-daemon`，断外网停 VPS 后同机与局域网直连 100% 照常工作。',
].join('');

function makeAppError(
  code: AppError['code'],
  summary: string,
  kind: string,
  label: string,
  hostId: string,
  harness: AppError['harness'] = 'codex',
): AppError {
  return {
    code,
    hostId,
    harness,
    summary,
    recovery: { kind, label },
  };
}

/**
 * Deterministic `S-06` 6-scenario playback theatre used inside `PlaywrightFixtureBridge`.
 * Tree-shaken to 0 bytes in production builds (`!import.meta.env.DEV && VITE_CC_LAB !== '1'`).
 */
export class S06StreamScenarioEngine {
  private readonly hooks: StreamTheatreHostHooks;
  private eventSeq = 100;
  private turnSeq = 0;
  private activeTurnSeq: number | null = null;
  private activeTurnThinkingOpen = false;
  private activeTurnPrompt = '';
  private activeTimers: number[] = [];

  private gated = false;
  private failNextTurn = false;
  private slowHang = false;
  private backfillDelayMs = 40;

  private sentTurnCount = 0;
  private steeredCount = 0;
  private interruptCount = 0;
  private backfillCallCount = 0;
  private lastPrompt: string | null = null;

  /** Full archived history for `fetchEventsBefore` (indexed ascending by `eventSeq`). */
  private historyByTask = new Map<string, EventEnvelope[]>();

  constructor(hooks: StreamTheatreHostHooks) {
    this.hooks = hooks;
  }

  private clearActiveTimers(): void {
    for (const id of this.activeTimers) {
      window.clearTimeout(id);
    }
    this.activeTimers = [];
  }

  private schedule(ms: number, fn: () => void): void {
    const id = window.setTimeout(() => {
      this.activeTimers = this.activeTimers.filter((t) => t !== id);
      fn();
    }, ms);
    this.activeTimers.push(id);
  }

  private makeEnvelope(
    hostId: string,
    taskId: string,
    event: DomainEvent,
    causalityCmdId: string | null = null,
    tsMs: number = Date.now(),
  ): EventEnvelope {
    this.eventSeq += 1;
    return {
      hostId,
      eventSeq: this.eventSeq,
      projectId: 'proj-cc-agent-rs',
      taskId,
      sessionId: `sess-${taskId}`,
      tsMs,
      causalityCmdId,
      event,
    };
  }

  private emitSingle(
    hostId: string,
    taskId: string,
    event: DomainEvent,
    causalityCmdId: string | null = null,
  ): EventEnvelope {
    const env = this.makeEnvelope(hostId, taskId, event, causalityCmdId);
    this.hooks.emitEvents(hostId, [env]);
    return env;
  }

  public async fetchEventsBefore(
    hostId: string,
    taskId: string,
    beforeSeq: number,
    limit: number,
  ): Promise<EventEnvelope[]> {
    this.backfillCallCount += 1;
    if (this.backfillDelayMs > 0) {
      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, this.backfillDelayMs);
      });
    }
    const key = `${hostId}:${taskId}`;
    const list = this.historyByTask.get(key) ?? [];
    const matched: EventEnvelope[] = [];
    // Mirror `cc-db` `ORDER BY event_seq DESC LIMIT ?`
    for (let i = list.length - 1; i >= 0 && matched.length < limit; i -= 1) {
      const ev = list[i];
      if (ev && ev.eventSeq < beforeSeq) {
        matched.push(ev);
      }
    }
    return matched;
  }

  public seedTaskHistory(hostId: string, taskId: string, pairsCount: number): EventEnvelope[] {
    const out: EventEnvelope[] = [];
    const baseTs = Date.now() - pairsCount * 6_000;
    for (let i = 1; i <= pairsCount; i += 1) {
      out.push(
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'turn_started',
            turn_seq: i,
            role: 'implementer',
            triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
            prompt: `[${taskId}] 轮次 #${i}：校验多任务工作树隔离与独立滚动位`,
          },
          null,
          baseTs + i * 6_000,
        ),
      );
      out.push(
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'message_completed',
            full_text: `[${taskId}] 回复 #${i}：当前隔离 Worktree 事件流独立持久化，切换任务时零白闪、零串草稿且滚动位完整保留。`,
            tps: 71.2,
          },
          null,
          baseTs + i * 6_000 + 800,
        ),
      );
      out.push(
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'turn_completed',
            turn_seq: i,
            token_in: 180,
            token_out: 140,
            context_usage_pct: 14.5,
            duration_ms: 800,
          },
          null,
          baseTs + i * 6_000 + 900,
        ),
      );
    }
    this.historyByTask.set(`${hostId}:${taskId}`, out);
    return out;
  }

  public async handleStreamCommand(
    hostId: string,
    command: ClientCommand,
    options?: { preferOfflineMailbox?: boolean },
  ): Promise<{ clientCmdId: string; queuedOffline: boolean } | null> {
    if (command.type === 'send_turn') {
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      const prompt = command.prompt;
      const taskId = command.task_id || this.hooks.defaultTaskId;

      if (isOffline) {
        this.sentTurnCount += 1;
        this.lastPrompt = prompt;
        const summary = `发送指令：${prompt.length > 36 ? `${prompt.slice(0, 36)}…` : prompt}`;
        const byteLen = Math.max(512, new TextEncoder().encode(prompt).byteLength * 2 + 256);
        const queued = this.hooks.enqueueOfflineCommand(hostId, taskId, summary, byteLen);
        return { clientCmdId: queued.clientCmdId, queuedOffline: true };
      }

      if (this.slowHang) {
        // Hold unacknowledged to exercise Q2 `0-150ms` -> `150ms-5s` -> `>5s` escape hatch
        return new Promise<{ clientCmdId: string; queuedOffline: boolean }>(() => {
          // Intentionally unresolved until user clicks [转入离线密文信箱排队] or [取消并恢复草稿]
        });
      }

      this.sentTurnCount += 1;
      this.lastPrompt = prompt;
      const clientCmdId = this.hooks.nextCmdId();

      // Fast local IPC (< 150 ms)
      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, 25);
      });

      this.startTurnExecution(hostId, taskId, prompt, clientCmdId);
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'steer_turn') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      if (this.activeTurnSeq === null) {
        throw makeAppError(
          'TASK_ALREADY_IDLE',
          '当前任务已处于空闲就绪态，无需插入引导',
          'sync_latest_events',
          '同步最新状态',
          this.hooks.defaultHostAlias,
        );
      }
      this.steeredCount += 1;
      const clientCmdId = this.hooks.nextCmdId();
      this.emitSingle(
        hostId,
        taskId,
        {
          kind: 'turn_steered',
          turn_seq: this.activeTurnSeq,
          mode: 'native_live',
          text: command.text,
        },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'interrupt_task') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      if (this.activeTurnSeq === null) {
        throw makeAppError(
          'TASK_ALREADY_IDLE',
          '当前任务已处于空闲就绪态，无需重复中断',
          'sync_latest_events',
          '同步最新状态',
          this.hooks.defaultHostAlias,
        );
      }
      this.interruptCount += 1;
      const stoppingTurnSeq = this.activeTurnSeq;
      const clientCmdId = this.hooks.nextCmdId();
      this.clearActiveTimers();
      this.activeTurnSeq = null;
      this.activeTurnThinkingOpen = false;

      // Brief deterministic host stop confirmation
      this.schedule(40, () => {
        this.emitSingle(
          hostId,
          taskId,
          {
            kind: 'turn_completed',
            turn_seq: stoppingTurnSeq,
            token_in: 128,
            token_out: 48,
            context_usage_pct: 12.0,
            duration_ms: 420,
          },
          clientCmdId,
        );
      });
      return { clientCmdId, queuedOffline: false };
    }

    return null;
  }

  private startTurnExecution(
    hostId: string,
    taskId: string,
    prompt: string,
    clientCmdId: string | null,
  ): void {
    this.clearActiveTimers();
    this.turnSeq += 1;
    const turnSeq = this.turnSeq;
    this.activeTurnSeq = turnSeq;
    this.activeTurnThinkingOpen = true;
    this.activeTurnPrompt = prompt;

    this.emitSingle(
      hostId,
      taskId,
      {
        kind: 'turn_started',
        turn_seq: turnSeq,
        role: 'implementer',
        triple: DEFAULT_TRIPLE,
        prompt,
      },
      clientCmdId,
    );

    if (this.failNextTurn || prompt.includes('[MOCK_FAIL]')) {
      this.failNextTurn = false;
      this.schedule(35, () => {
        if (this.activeTurnSeq !== turnSeq) return;
        this.emitSingle(hostId, taskId, {
          kind: 'thinking_delta',
          text: '探测宿主机流式通道…\n检测到模拟网络波动，尝试重试失败。\n',
        });
      });
      this.schedule(85, () => {
        if (this.activeTurnSeq !== turnSeq) return;
        this.activeTurnSeq = null;
        this.activeTurnThinkingOpen = false;
        this.emitSingle(hostId, taskId, {
          kind: 'turn_failed',
          turn_seq: turnSeq,
          category: 'transient_network',
          error: makeAppError(
            'TURN_EXECUTION_FAILED',
            `模拟网络波动（${this.hooks.defaultHostAlias} · Mock）`,
            'retry_turn',
            '重试本轮',
            this.hooks.defaultHostAlias,
            'codex',
          ),
          retryable: true,
        });
      });
      return;
    }

    // Stream 8 lines of thinking (> 5 lines so 5-line fade preview activates immediately)
    THINKING_LINES.forEach((line, idx) => {
      this.schedule(15 + idx * 18, () => {
        if (this.activeTurnSeq !== turnSeq) return;
        this.emitSingle(hostId, taskId, {
          kind: 'thinking_delta',
          text: line,
        });
      });
    });

    if (this.gated) {
      // Wait for explicit controller calls (completeActiveTurn / burstMessageDeltas / InterruptTask)
      return;
    }

    // Auto completion path for happy-stream
    this.schedule(240, () => {
      if (this.activeTurnSeq !== turnSeq) return;
      this.finishActiveTurn(hostId, taskId, turnSeq, { includeCodeBlock: true, tps: 74.6 });
    });
  }

  private finishActiveTurn(
    hostId: string,
    taskId: string,
    turnSeq: number,
    opts: { includeCodeBlock: boolean; tps: number },
  ): void {
    if (this.activeTurnThinkingOpen) {
      this.activeTurnThinkingOpen = false;
      this.emitSingle(hostId, taskId, {
        kind: 'thinking_completed',
        summary_lines: 18,
        duration_ms: 3200,
      });
    }

    const fullText = opts.includeCodeBlock
      ? SAMPLE_RUST_RESPONSE
      : `已完成「${this.activeTurnPrompt}」的流式输出校验，共写入 60 条高频增量段落。`;

    if (opts.includeCodeBlock) {
      const midpoint = Math.floor(fullText.length / 2);
      this.emitSingle(hostId, taskId, {
        kind: 'message_delta',
        text: fullText.slice(0, midpoint),
      });
      this.schedule(35, () => {
        if (this.activeTurnSeq !== turnSeq) return;
        this.emitSingle(hostId, taskId, {
          kind: 'message_delta',
          text: fullText.slice(midpoint),
        });
        this.emitSingle(hostId, taskId, {
          kind: 'message_completed',
          full_text: fullText,
          tps: opts.tps,
        });
        this.activeTurnSeq = null;
        this.emitSingle(hostId, taskId, {
          kind: 'turn_completed',
          turn_seq: turnSeq,
          token_in: 412,
          token_out: 238,
          context_usage_pct: 15.4,
          duration_ms: 4350,
        });
      });
      return;
    }

    this.emitSingle(hostId, taskId, {
      kind: 'message_completed',
      full_text: fullText,
      tps: opts.tps,
    });
    this.activeTurnSeq = null;
    this.emitSingle(hostId, taskId, {
      kind: 'turn_completed',
      turn_seq: turnSeq,
      token_in: 520,
      token_out: 640,
      context_usage_pct: 21.8,
      duration_ms: 5100,
    });
  }

  private build10kHistory(hostId: string, taskId: string): EventEnvelope[] {
    // 4,999 completed 2-event pairs + 1 final completed turn (turn_started + turn_completed) = 10,000 events
    const totalPairs = 5_000;
    const out: EventEnvelope[] = [];
    const baseTs = Date.now() - totalPairs * 5_000;
    let seq = 0;
    for (let i = 1; i <= totalPairs; i += 1) {
      seq += 1;
      out.push({
        hostId,
        eventSeq: seq,
        projectId: 'proj-cc-agent-rs',
        taskId,
        sessionId: `sess-${taskId}`,
        tsMs: baseTs + i * 5_000,
        causalityCmdId: null,
        event: {
          kind: 'turn_started',
          turn_seq: i,
          role: 'implementer',
          triple: DEFAULT_TRIPLE,
          prompt: `历史记录 #${i}：检查单调 event_seq 与虚拟列表渲染窗口`,
        },
      });
      seq += 1;
      if (i === totalPairs) {
        out.push({
          hostId,
          eventSeq: seq,
          projectId: 'proj-cc-agent-rs',
          taskId,
          sessionId: `sess-${taskId}`,
          tsMs: baseTs + i * 5_000 + 800,
          causalityCmdId: null,
          event: {
            kind: 'turn_completed',
            turn_seq: i,
            token_in: 120,
            token_out: 96,
            context_usage_pct: 18.2,
            duration_ms: 800,
          },
        });
      } else {
        out.push({
          hostId,
          eventSeq: seq,
          projectId: 'proj-cc-agent-rs',
          taskId,
          sessionId: `sess-${taskId}`,
          tsMs: baseTs + i * 5_000 + 800,
          causalityCmdId: null,
          event: {
            kind: 'message_completed',
            full_text: `历史回复 #${i}：事件 #${seq} 已通过单写 WAL 持久化，支持零跳屏向上翻页。`,
            tps: 68.4,
          },
        });
      }
    }
    this.eventSeq = Math.max(this.eventSeq, seq);
    this.turnSeq = Math.max(this.turnSeq, totalPairs);
    return out;
  }

  public createController(): StreamFixtureController {
    return {
      seedScenario: (
        scenarioId: S06ScenarioId,
        options?: { loadFull10k?: boolean; backfillDelayMs?: number },
      ) => {
        this.reset();
        this.hooks.clearBufferedEvents();
        const hostId = this.hooks.defaultHostId;
        const taskId = this.hooks.defaultTaskId;

        if (scenarioId === 'scenario-06-offline-mailbox-and-skip') {
          this.hooks.ensureDefaultHostOnline();
          this.hooks.setDefaultHostOffline();
          return;
        }

        this.hooks.ensureDefaultHostOnline();

        if (scenarioId === 'scenario-06-slow-5s-escape') {
          this.slowHang = true;
          return;
        }

        if (scenarioId === 'scenario-06-scroll-lock-and-manual-toggle') {
          this.gated = true;
          return;
        }

        if (scenarioId === 'scenario-06-long-stream-backfill') {
          this.backfillDelayMs = options?.backfillDelayMs ?? 60;
          const all10k = this.build10kHistory(hostId, taskId);
          this.historyByTask.set(`${hostId}:${taskId}`, all10k);
          const initialSlice = options?.loadFull10k ? all10k : all10k.slice(-200);
          this.hooks.emitEvents(hostId, initialSlice);
        }
      },

      setStreamMode: (opts: StreamFixtureModeOptions) => {
        if (opts.gated !== undefined) this.gated = opts.gated;
        if (opts.failNextTurn !== undefined) this.failNextTurn = opts.failNextTurn;
        if (opts.slowHang !== undefined) this.slowHang = opts.slowHang;
        if (opts.backfillDelayMs !== undefined) this.backfillDelayMs = Math.max(0, opts.backfillDelayMs);
      },

      startThinkingStream: (prompt = '验证流式 5 行渐隐思考块、粘性追底锁与手动展开永久免疫') => {
        this.hooks.ensureDefaultHostOnline();
        this.gated = true;
        this.startTurnExecution(this.hooks.defaultHostId, this.hooks.defaultTaskId, prompt, null);
      },

      burstMessageDeltas: (count: number) => {
        this.clearActiveTimers();
        const hostId = this.hooks.defaultHostId;
        const taskId = this.hooks.defaultTaskId;
        for (let i = 1; i <= count; i += 1) {
          this.emitSingle(hostId, taskId, {
            kind: 'message_delta',
            text: `高频流式输出增量 #${String(i).padStart(2, '0')} · 校验阅读位置纹丝不动。\n`,
          });
        }
      },

      completeActiveTurn: (opts?: { includeCodeBlock?: boolean; tps?: number }) => {
        if (this.activeTurnSeq === null) return;
        this.finishActiveTurn(
          this.hooks.defaultHostId,
          this.hooks.defaultTaskId,
          this.activeTurnSeq,
          {
            includeCodeBlock: opts?.includeCodeBlock ?? false,
            tps: opts?.tps ?? 74.6,
          },
        );
      },

      triggerTurnFailed: (prompt = '验证网络波动可恢复报错与原草稿恢复') => {
        this.hooks.ensureDefaultHostOnline();
        this.failNextTurn = true;
        this.startTurnExecution(this.hooks.defaultHostId, this.hooks.defaultTaskId, prompt, null);
      },

      triggerOfflineSkippedReconnect: (restoredDraft: string) => {
        this.hooks.ensureDefaultHostOnline();
        this.hooks.emitOfflineSkippedNotice(this.hooks.defaultHostId, restoredDraft);
      },

      emitRemoteDeviceTurnStarted: (prompt: string) => {
        this.hooks.ensureDefaultHostOnline();
        this.gated = true;
        this.startTurnExecution(this.hooks.defaultHostId, this.hooks.defaultTaskId, prompt, null);
      },

      getStats: (): StreamFixtureStats => ({
        sentTurnCount: this.sentTurnCount,
        steeredCount: this.steeredCount,
        interruptCount: this.interruptCount,
        backfillCallCount: this.backfillCallCount,
        lastPrompt: this.lastPrompt,
      }),

      resetStream: () => {
        this.reset();
      },
    };
  }

  public reset(): void {
    this.clearActiveTimers();
    this.eventSeq = 100;
    this.turnSeq = 0;
    this.activeTurnSeq = null;
    this.activeTurnThinkingOpen = false;
    this.activeTurnPrompt = '';
    this.gated = false;
    this.failNextTurn = false;
    this.slowHang = false;
    this.backfillDelayMs = 40;
    this.sentTurnCount = 0;
    this.steeredCount = 0;
    this.interruptCount = 0;
    this.backfillCallCount = 0;
    this.lastPrompt = null;
    this.historyByTask.clear();
  }
}
