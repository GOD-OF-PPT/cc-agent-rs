import { hitsLayer0DangerGuard } from '../features/projects/projectValidation';
import { validateApprovalInputJson } from '../features/approvals/approvalValidation';
import type {
  AppError,
  ApprovalResolution,
  ChangedFileSummary,
  ClientCommand,
  ContextMention,
  DiffCommentItem,
  DiffSyntaxSpan,
  DiffViewport,
  DomainEvent,
  EventEnvelope,
  ExecutorTriple,
  HarnessChannelDescriptor,
  HarnessKind,
  HostConnectionSnapshot,
  OfflineQueueItem,
  SessionTrustRule,
} from './generated';
import type { OpenPtyOptions, PtyLifecycleEvent, PtySessionHandle } from './types';

export type S06ScenarioId =
  | 'scenario-06-happy-stream'
  | 'scenario-06-slow-5s-escape'
  | 'scenario-06-scroll-lock-and-manual-toggle'
  | 'scenario-06-ime-and-draft-persistence'
  | 'scenario-06-offline-mailbox-and-skip'
  | 'scenario-06-long-stream-backfill'
  | 'scenario-11-readonly-collapse-and-user-toggle'
  | 'scenario-11-shell-fail-and-truncated-output'
  | 'scenario-11-native-steer-and-auth-expired'
  | 'scenario-12-at-mentions-and-slash-scope'
  | 'scenario-12-image-chunk-upload-and-preview'
  | 'scenario-12-ime-harmony-and-offline'
  | 'scenario-13-approval-rewrite-and-trust'
  | 'scenario-13-dual-device-race-and-sticky-banner'
  | 'scenario-13-hibernated-and-offline-approval'
  | 'scenario-14-10k-line-diff-and-collapse'
  | 'scenario-14-inline-comments-batch-rework'
  | 'scenario-14-external-ide-and-responsive'
  | 'scenario-15-pty-interactive-and-url-link'
  | 'scenario-15-pty-60fps-flood-no-jank'
  | 'scenario-15-pty-offline-and-exit-recovery'
  | 'scenario-16-rollback-clean-and-external-drift'
  | 'scenario-16-create-pr-and-compare-fallback'
  | 'scenario-16-merge-conflict-auto-resolve'
  | 'scenario-17-agy-acp-happy-and-image'
  | 'scenario-17-soft-preempt-wait-and-force'
  | 'scenario-17-auth-expired-pty-relogin-resume'
  | 'scenario-19-droid-slow-boot-and-four-harnesses'
  | 'scenario-19-dual-channel-zero-handoff-switch'
  | 'scenario-19-droid-boot-timeout-and-codex-auth-recovery'
  | 'scenario-20-quota-tiers-and-shared-guard'
  | 'scenario-20-false-rate-limit-zero-switch'
  | 'scenario-20-three-tier-resolution-and-settings'
  | 'scenario-21-gas02-opus-handoff-and-switchback'
  | 'scenario-21-multi-hop-lineage-and-slash-handoff'
  | 'scenario-21-handoff-failure-rollback'
  | 'scenario-23-gas01-offline-goal-ratchet-and-rotation'
  | 'scenario-23-ratchet-tamper-and-stall-breaker'
  | 'scenario-23-six-controls-and-offline-queue'
  | 'scenario-24-submit-plan-4step-dag-approve-and-revise'
  | 'scenario-24-dual-device-plan-race-and-offline-skip';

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
  resetSessionCount: number;
  backfillCallCount: number;
  lastPrompt: string | null;
  lastMentions: ContextMention[];
  lastAssetHashes: string[];
  openedIdeRequests: Array<{ worktreePath: string; relPath?: string; lineNo?: number }>;
  openedExternalUrls: string[];
  ptyOpenCount: number;
  ptyCloseProcessCount: number;
  ptyResizeEvents: Array<{ taskId: string; cols: number; rows: number }>;
  ptyWrittenTexts: string[];
  ptyPausedEvents: boolean[];
  forcePreemptCount: number;
  resumedTurnCount: number;
}

export interface StreamFixtureController {
  seedScenario(
    scenarioId: S06ScenarioId,
    options?: {
      loadFull10k?: boolean;
      backfillDelayMs?: number;
      taskId?: string;
      gated?: boolean;
    },
  ): void;
  setStreamMode(opts: StreamFixtureModeOptions): void;
  startThinkingStream(prompt?: string, taskId?: string): void;
  burstMessageDeltas(count: number, taskId?: string): void;
  completeActiveTurn(opts?: { includeCodeBlock?: boolean; tps?: number; taskId?: string }): void;
  advanceS11ToolScenario(taskId?: string): void;
  triggerClaudeAuthExpired(prompt?: string, taskId?: string): void;
  triggerTurnFailed(prompt?: string): void;
  triggerOfflineSkippedReconnect(restoredDraft: string): void;
  emitRemoteDeviceTurnStarted(prompt: string): void;
  simulateRemoteApprovalResolved(
    approvalId: string,
    decision?: ApprovalResolution,
    decidedBy?: string,
    updatedInputJson?: string | null,
  ): void;
  triggerOfflineApprovalAlreadyResolved(
    approvalId: string,
    decidedBy?: string,
    restoredDraft?: string | null,
  ): void;
  simulateWorkspaceDiffUpdated(taskId?: string): void;
  setExternalIdeMissing(missing: boolean): void;
  setHostOffline(offline: boolean): void;
  startPtyFlood(taskId?: string, durationMs?: number): void;
  triggerConcurrentApprovalDuringPtyFlood(taskId?: string): void;
  simulatePtyExit(exitCode: number | null, taskId?: string): void;
  simulatePtySharedClientCount(count: number, taskId?: string): void;
  setNextPtySpawnFail(fail: boolean): void;
  setPtyStartLatencyMs(ms: number): void;
  setFailNextExternalUrlOpen(fail: boolean): void;
  setExternalDriftFiles(files: string[], taskId?: string): void;
  setGhAuthAvailable(available: boolean): void;
  setNextMergeConflictFiles(files: string[], taskId?: string): void;
  setNextDisposalError(code: 'GIT_AUTH_FAILED' | 'DISPOSAL_DEPLOY_FAILED' | null): void;
  startAgyMutatingToolTurn(taskId?: string, prompt?: string): void;
  triggerAgyBootTimeout(taskId?: string, prompt?: string): void;
  completeActiveMutatingTool(taskId?: string): void;
  setDroidColdBootDelayMs(ms: number): void;
  triggerHarnessBootTimeout(harness: HarnessKind, taskId?: string, prompt?: string): void;
  triggerHarnessAuthExpired(harness: HarnessKind, prompt?: string, taskId?: string): void;
  triggerRateLimitExhausted(
    harness: HarnessKind,
    opts?: { taskId?: string; prompt?: string; channelId?: string; resetsInMs?: number | null },
  ): void;
  triggerTransientNetworkRetry(opts?: {
    taskId?: string;
    prompt?: string;
    recoverAfterRetry?: boolean;
  }): void;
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
  emitOfflineSkippedNotice(
    hostId: string,
    restoredDraft: string,
    reason?: import('./generated').OfflineSkipReason,
  ): void;
  clearBufferedEvents(hostId?: string): void;
  emitEvents(hostId: string, batch: EventEnvelope[]): void;
  nextCmdId(): string;
  getTaskMeta?(
    hostId: string,
    taskId: string,
  ): {
    title: string;
    branchName: string;
    baseBranch: string;
    repoSlug: string;
    deployCommand: string | null;
  } | null;
  markTaskCompleted?(hostId: string, taskId: string): void;
  getTaskTriple?(hostId: string, taskId: string): ExecutorTriple | null;
  isHarnessAuthReady?(hostId: string, harness: HarnessKind): boolean;
  setHarnessAuthState?(
    hostId: string,
    harness: HarnessKind,
    authState: import('./generated').HostToolAuthState,
    installed?: boolean,
  ): void;
  setHarnessChannels?(
    hostId: string,
    harness: HarnessKind,
    channels: HarnessChannelDescriptor[],
  ): void;
}

const AGY_TRIPLE: ExecutorTriple = {
  harness: 'agy',
  modelId: 'claude-opus-4-6',
  effort: 'high',
};

const CODEX_TRIPLE: ExecutorTriple = {
  harness: 'codex',
  modelId: 'gpt-6.2-sol',
  effort: 'xhigh',
};

const DROID_TRIPLE: ExecutorTriple = {
  harness: 'droid',
  modelId: 'claude-opus-5-5',
  effort: 'high',
};

const CLAUDE_TRIPLE: ExecutorTriple = {
  harness: 'claude',
  modelId: 'claude-sonnet-4-6',
  effort: 'high',
};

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
  private activeTurnTaskId: string | null = null;
  private activeTurnThinkingOpen = false;
  private activeTurnPrompt = '';
  private activeTurnHarness: HarnessKind = 'claude';
  private activeMutatingToolCallId: string | null = null;
  private droidColdBootDelayMs = 0;
  private activeTimers: number[] = [];
  private forcePreemptCount = 0;
  private resumedTurnCount = 0;
  private suspendedTurnsByTask = new Map<
    string,
    {
      turnSeq: number;
      prompt: string;
      mentions: ContextMention[];
      assetHashes: string[];
      harness: HarnessKind;
      modelId: string;
      reason: 'auth_expired' | 'boot_timeout';
    }
  >();

  private gated = false;
  private failNextTurn = false;
  private slowHang = false;
  private backfillDelayMs = 40;

  private sentTurnCount = 0;
  private steeredCount = 0;
  private interruptCount = 0;
  private resetSessionCount = 0;
  private backfillCallCount = 0;
  private lastPrompt: string | null = null;
  private lastMentions: ContextMention[] = [];
  private lastAssetHashes: string[] = [];

  /** Full archived history for `fetchEventsBefore` (indexed ascending by `eventSeq`). */
  private historyByTask = new Map<string, EventEnvelope[]>();

  /** S-13 active approvals & per-task session trust rules tracked in fixture theatre. */
  private approvalsById = new Map<
    string,
    {
      approvalId: string;
      hostId: string;
      taskId: string;
      toolName: string;
      inputJson: string;
      sessionTrustPrefix: string | null;
      hibernated: boolean;
      status: 'pending' | 'approved' | 'rejected';
      decidedBy: string | null;
    }
  >();
  private trustRulesByTask = new Map<string, SessionTrustRule[]>();
  private trustRuleCounter = 1;

  /** S-14 per-task changed files, virtualized diff datasets, inline comments & external IDE mock state. */
  private diffFilesByTask = new Map<string, ChangedFileSummary[]>();
  private diffCommentsByTask = new Map<string, DiffCommentItem[]>();
  private diffCustomDocByTaskFile = new Map<
    string,
    {
      lines: string[];
      oldLineNumbers: Array<number | null>;
      newLineNumbers: Array<number | null>;
      spans: DiffSyntaxSpan[][];
      isBinary: boolean;
      collapsedByDefault: boolean;
    }
  >();
  private diffCommentCounter = 1;
  private simulateIdeMissing = false;

  /** S-16 per-task turn checkpoints, external drift mock state & 5-policy disposal controls. */
  private checkpointsByTask = new Map<
    string,
    Array<{
      turnSeq: number;
      prompt: string;
      mentions: ContextMention[];
      assetHashes: string[];
      modifiedFiles: string[];
    }>
  >();
  private externalDriftByTask = new Map<string, string[]>();
  private ghAuthAvailable = true;
  private nextMergeConflictByTask = new Map<string, string[]>();
  private nextDisposalError: 'GIT_AUTH_FAILED' | 'DISPOSAL_DEPLOY_FAILED' | null = null;
  private openedIdeRequests: Array<{ worktreePath: string; relPath?: string; lineNo?: number }> = [];

  /** S-15 deterministic per-task PTY sessions, 64 KiB replay ring buffer & flood controls. */
  private ptySessionsByTask = new Map<
    string,
    {
      taskId: string;
      cwd: string;
      ringText: string;
      lineBuffer: string;
      sharedClientCount: number;
      exited: boolean;
      exitCode: number | null;
      subscribers: Set<{
        onData: (bytes: Uint8Array) => void;
        onControl?: (ev: PtyLifecycleEvent) => void;
        paused: boolean;
      }>;
    }
  >();
  private ptyStartLatencyMs = 20;
  private failNextPtySpawn = false;
  private failNextExternalUrlOpen = false;
  private openedExternalUrls: string[] = [];
  private ptyOpenCount = 0;
  private ptyCloseProcessCount = 0;
  private ptyResizeEvents: Array<{ taskId: string; cols: number; rows: number }> = [];
  private ptyWrittenTexts: string[] = [];
  private ptyPausedEvents: boolean[] = [];
  private ptyFloodIntervals: number[] = [];
  private readonly ptyTextEncoder = new TextEncoder();
  private readonly ptyTextDecoder = new TextDecoder('utf-8', { fatal: false });

  private buildTenThousandLineRustViewport(
    relPath: string,
    startLine: number,
    count: number,
  ): DiffViewport {
    const TOTAL = 10_000;
    const start = Math.max(0, Math.min(TOTAL, startLine));
    const end = Math.max(start, Math.min(TOTAL, start + Math.max(1, count)));
    const lines: string[] = [];
    const oldLineNumbers: Array<number | null> = [];
    const newLineNumbers: Array<number | null> = [];
    const spans: DiffSyntaxSpan[][] = [];

    for (let i = start; i < end; i += 1) {
      if (i % 40 === 0) {
        const hdr = `@@ -${i + 1},38 +${i + 1},40 @@ pub fn inspect_viewport_chunk_${String(i).padStart(5, '0')}()`;
        lines.push(hdr);
        oldLineNumbers.push(null);
        newLineNumbers.push(null);
        spans.push([{ text: hdr, token: 'comment' }]);
      } else if (i % 7 === 1) {
        const fnName = `process_dirty_path_${String(i).padStart(5, '0')}`;
        const raw = `+pub fn ${fnName}(seq: u64) -> usize { let hash_len = ${i + 32}; /* SR-08 */ hash_len }`;
        lines.push(raw);
        oldLineNumbers.push(null);
        newLineNumbers.push(i + 1);
        spans.push([
          { text: 'pub fn ', token: 'keyword' },
          { text: fnName, token: 'function' },
          { text: '(seq: ', token: 'plain' },
          { text: 'u64', token: 'type' },
          { text: ') -> ', token: 'plain' },
          { text: 'usize', token: 'type' },
          { text: ' { ', token: 'plain' },
          { text: 'let ', token: 'keyword' },
          { text: 'hash_len = ', token: 'plain' },
          { text: String(i + 32), token: 'number' },
          { text: '; ', token: 'plain' },
          { text: '/* SR-08 */', token: 'comment' },
          { text: ' hash_len }', token: 'plain' },
        ]);
      } else if (i % 11 === 2) {
        const raw = `-    let legacy_scan = "slow_full_git_status"; // removed line ${i + 1}`;
        lines.push(raw);
        oldLineNumbers.push(i + 1);
        newLineNumbers.push(null);
        spans.push([
          { text: '    ', token: 'plain' },
          { text: 'let ', token: 'keyword' },
          { text: 'legacy_scan = ', token: 'plain' },
          { text: '"slow_full_git_status"', token: 'string' },
          { text: '; ', token: 'plain' },
          { text: `// removed line ${i + 1}`, token: 'comment' },
        ]);
      } else {
        const raw = `     let cached_entry = cache.get_or_update(${i + 1});`;
        lines.push(raw);
        oldLineNumbers.push(i + 1);
        newLineNumbers.push(i + 1);
        spans.push([
          { text: '    ', token: 'plain' },
          { text: 'let ', token: 'keyword' },
          { text: 'cached_entry = cache.', token: 'plain' },
          { text: 'get_or_update', token: 'function' },
          { text: '(', token: 'plain' },
          { text: String(i + 1), token: 'number' },
          { text: ');', token: 'plain' },
        ]);
      }
    }

    return {
      relPath,
      startLine: start,
      totalLines: TOTAL,
      lines,
      oldLineNumbers,
      newLineNumbers,
      isBinary: false,
      collapsedByDefault: false,
      highlightedTokensJson: JSON.stringify(spans),
    };
  }

  public listChangedFiles(_hostId: string, taskId: string): ChangedFileSummary[] {
    return [...(this.diffFilesByTask.get(taskId) ?? [])];
  }

  public listDiffComments(_hostId: string, taskId: string): DiffCommentItem[] {
    return [...(this.diffCommentsByTask.get(taskId) ?? [])];
  }

  public getDiffViewport(
    _hostId: string,
    taskId: string,
    relPath: string,
    startLine: number,
    count: number,
  ): DiffViewport {
    const custom = this.diffCustomDocByTaskFile.get(`${taskId}:${relPath}`);
    if (custom) {
      const start = Math.max(0, Math.min(custom.lines.length, startLine));
      const end = Math.max(start, Math.min(custom.lines.length, start + Math.max(1, count)));
      return {
        relPath,
        startLine: start,
        totalLines: custom.lines.length,
        lines: custom.lines.slice(start, end),
        oldLineNumbers: custom.oldLineNumbers.slice(start, end),
        newLineNumbers: custom.newLineNumbers.slice(start, end),
        isBinary: custom.isBinary,
        collapsedByDefault: custom.collapsedByDefault,
        highlightedTokensJson: custom.isBinary ? null : JSON.stringify(custom.spans.slice(start, end)),
      };
    }

    const files = this.diffFilesByTask.get(taskId) ?? [];
    const file = files.find((f) => f.relPath === relPath);
    if (!file) {
      return {
        relPath,
        startLine: 0,
        totalLines: 0,
        lines: [],
        oldLineNumbers: [],
        newLineNumbers: [],
        isBinary: false,
        collapsedByDefault: false,
        highlightedTokensJson: null,
      };
    }
    if (file.isBinary) {
      return {
        relPath,
        startLine: 0,
        totalLines: 0,
        lines: [],
        oldLineNumbers: [],
        newLineNumbers: [],
        isBinary: true,
        collapsedByDefault: true,
        highlightedTokensJson: null,
      };
    }
    if (relPath === 'Cargo.lock') {
      const lockLines = [
        '@@ -120,4 +120,9 @@ [[package]]',
        ' name = "imara-diff"',
        '+version = "0.2.0"',
        '+[[package]]',
        '+name = "notify"',
        '+version = "8.2.2"',
      ];
      return {
        relPath,
        startLine: 0,
        totalLines: lockLines.length,
        lines: lockLines,
        oldLineNumbers: [null, 120, null, null, null, null],
        newLineNumbers: [null, 120, 121, 122, 123, 124],
        isBinary: false,
        collapsedByDefault: true,
        highlightedTokensJson: JSON.stringify(
          lockLines.map((l) => [{ text: l.startsWith('@@') ? l : l.slice(1), token: l.startsWith('@@') ? 'comment' : 'plain' }]),
        ),
      };
    }
    return this.buildTenThousandLineRustViewport(relPath, startLine, count);
  }

  public openInExternalIde(
    hostId: string,
    worktreePath: string,
    relPath?: string,
    lineNo?: number,
  ): void {
    const isReveal = worktreePath.startsWith('reveal:');
    if (this.simulateIdeMissing && !isReveal) {
      throw makeAppError(
        'EXTERNAL_IDE_NOT_FOUND',
        '未在本机找到已配置的 Zed，请检查安装路径或更换默认编辑器',
        'open_ide_settings',
        '前往设置更换 IDE',
        this.hooks.defaultHostAlias,
        null,
      );
    }
    this.openedIdeRequests.push({ worktreePath, relPath, lineNo });
    void hostId;
  }

  public openExternalUrl(url: string): void {
    if (this.failNextExternalUrlOpen) {
      this.failNextExternalUrlOpen = false;
      throw new Error('Simulated native browser launch failure');
    }
    this.openedExternalUrls.push(url);
  }

  private appendPtyOutput(
    taskId: string,
    text: string,
    opts?: { droppedBytes?: number; activeBackpressure?: boolean },
  ): void {
    const sess = this.ptySessionsByTask.get(taskId);
    if (!sess || sess.exited) return;
    sess.ringText = (sess.ringText + text).slice(-65_536);
    const bytes = this.ptyTextEncoder.encode(text);
    for (const sub of sess.subscribers) {
      if (sub.paused) continue;
      if (opts?.droppedBytes || opts?.activeBackpressure) {
        sub.onControl?.({
          type: 'backpressure',
          droppedBytes: opts.droppedBytes ?? 0,
          active: Boolean(opts.activeBackpressure),
        });
      }
      sub.onData(bytes);
    }
  }

  private handlePtyCommandLine(taskId: string, commandLine: string): void {
    const trimmed = commandLine.trim();
    const sess = this.ptySessionsByTask.get(taskId);
    if (!sess || sess.exited) return;
    const prompt = `\x1b[32mcc-agent-rs\x1b[0m \x1b[36m(${taskId})\x1b[0m % `;

    if (!trimmed) {
      this.appendPtyOutput(taskId, `\r\n${prompt}`);
      return;
    }

    if (trimmed === 'pnpm dev' || trimmed === 'npm run dev') {
      this.appendPtyOutput(
        taskId,
        `\r\n\x1b[32m  VITE v6.4.6\x1b[0m  ready in 142 ms\r\n` +
          `  ➜  Local:   \x1b[36mhttp://localhost:5173/\x1b[0m\r\n` +
          `  ➜  Network: \x1b[36mhttp://192.168.1.42:5173/\x1b[0m\r\n${prompt}`,
      );
      return;
    }

    if (trimmed === 'agy login') {
      this.hooks.setHarnessAuthState?.(this.hooks.defaultHostId, 'agy', 'ready', true);
      this.appendPtyOutput(
        taskId,
        `\r\n\x1b[32m✓ Antigravity (AGY) 订阅 OAuth 登录成功，凭据已写入本机受保护存储\x1b[0m\r\n${prompt}`,
      );
      return;
    }

    if (trimmed === 'claude login') {
      this.hooks.setHarnessAuthState?.(this.hooks.defaultHostId, 'claude', 'ready', true);
      this.appendPtyOutput(
        taskId,
        `\r\n\x1b[32m✓ Claude Code 订阅 OAuth 登录成功，凭据已写入本机受保护存储\x1b[0m\r\n${prompt}`,
      );
      return;
    }

    if (trimmed === 'codex login') {
      this.hooks.setHarnessAuthState?.(this.hooks.defaultHostId, 'codex', 'ready', true);
      this.appendPtyOutput(
        taskId,
        `\r\n\x1b[32m✓ Codex 订阅 OAuth 登录成功，凭据已写入本机受保护存储\x1b[0m\r\n${prompt}`,
      );
      return;
    }

    if (trimmed === 'droid login') {
      this.hooks.setHarnessAuthState?.(this.hooks.defaultHostId, 'droid', 'ready', true);
      this.appendPtyOutput(
        taskId,
        `\r\n\x1b[32m✓ Factory Droid 订阅 OAuth 登录成功，凭据已写入本机受保护存储\x1b[0m\r\n${prompt}`,
      );
      return;
    }

    if (trimmed === 'pwd') {
      this.appendPtyOutput(taskId, `\r\n${sess.cwd}\r\n${prompt}`);
      return;
    }

    const exitMatch = /^exit(?:\s+(-?\d+))?$/.exec(trimmed);
    if (exitMatch) {
      const code = exitMatch[1] ? Number(exitMatch[1]) : 0;
      this.emitPtyExit(taskId, code);
      return;
    }

    this.appendPtyOutput(taskId, `\r\n${trimmed}\r\n${prompt}`);
  }

  public isTurnRunning(): boolean {
    return this.activeTurnSeq !== null;
  }

  public emitPtyExit(taskId: string, exitCode: number | null): void {
    const sess = this.ptySessionsByTask.get(taskId);
    if (!sess) return;
    sess.exited = true;
    sess.exitCode = exitCode;
    for (const sub of sess.subscribers) {
      sub.onControl?.({ type: 'exited', exitCode });
    }
  }

  public terminateTaskPty(taskId: string): void {
    const sess = this.ptySessionsByTask.get(taskId);
    if (!sess) return;
    this.ptyCloseProcessCount += 1;
    sess.exited = true;
    sess.subscribers.clear();
    this.ptySessionsByTask.delete(taskId);
  }

  public async openPty(
    hostId: string,
    taskId: string,
    onData: (bytes: Uint8Array) => void,
    options?: OpenPtyOptions,
    cwdFallback = '/Users/gordon/.cc-agent-rs/worktrees/proj-01/task-001',
  ): Promise<PtySessionHandle> {
    this.ptyOpenCount += 1;
    const delay = Math.max(0, this.ptyStartLatencyMs);
    if (delay > 0) {
      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, delay);
      });
    }

    if (this.failNextPtySpawn) {
      this.failNextPtySpawn = false;
      throw makeAppError(
        'PTY_SPAWN_FAILED',
        '工作区终端启动失败，请确认任务目录存在或重试',
        'restart_pty',
        '重启终端',
        this.hooks.defaultHostAlias,
        null,
      );
    }

    if (options?.restart) {
      this.terminateTaskPty(taskId);
    }

    let sess = this.ptySessionsByTask.get(taskId);
    let isFresh = false;
    if (!sess || sess.exited) {
      isFresh = true;
      const welcome =
        `\x1b[32mcc-agent-rs\x1b[0m 隔离 Worktree 应急终端已就绪 (${cwdFallback})\r\n` +
        `\x1b[32mcc-agent-rs\x1b[0m \x1b[36m(${taskId})\x1b[0m % `;
      sess = {
        taskId,
        cwd: cwdFallback,
        ringText: welcome,
        lineBuffer: '',
        sharedClientCount: 1,
        exited: false,
        exitCode: null,
        subscribers: new Set(),
      };
      this.ptySessionsByTask.set(taskId, sess);
    }

    const sub = {
      onData,
      onControl: options?.onControl,
      paused: false,
    };
    sess.subscribers.add(sub);
    const effectiveShared = Math.max(sess.sharedClientCount, sess.subscribers.size);

    const replayBytes = this.ptyTextEncoder.encode(sess.ringText);
    options?.onControl?.({
      type: 'ready',
      cwd: sess.cwd,
      sharedClientCount: effectiveShared,
      replayedBytes: isFresh ? 0 : replayBytes.byteLength,
    });
    if (replayBytes.byteLength > 0) {
      onData(replayBytes);
    }

    const activeSess = sess;
    void hostId;

    return {
      write: (data: Uint8Array) => {
        if (activeSess.exited) return;
        const text = this.ptyTextDecoder.decode(data);
        this.ptyWrittenTexts.push(text);
        if (text === '\x03') {
          activeSess.lineBuffer = '';
          this.appendPtyOutput(
            taskId,
            `^C\r\n\x1b[32mcc-agent-rs\x1b[0m \x1b[36m(${taskId})\x1b[0m % `,
          );
          return;
        }
        if (text === '\x1b') {
          this.appendPtyOutput(taskId, '^[ ');
          return;
        }
        if (text === '\t') {
          this.appendPtyOutput(taskId, 'pnpm dev');
          activeSess.lineBuffer += 'pnpm dev';
          return;
        }
        if (text === '\x1b[A') {
          this.appendPtyOutput(taskId, 'pnpm dev');
          activeSess.lineBuffer = 'pnpm dev';
          return;
        }
        if (text === '\x1b[B') {
          activeSess.lineBuffer = '';
          return;
        }

        for (const ch of text) {
          if (ch === '\r' || ch === '\n') {
            const cmd = activeSess.lineBuffer;
            activeSess.lineBuffer = '';
            this.handlePtyCommandLine(taskId, cmd);
          } else if (ch === '\x7f' || ch === '\b') {
            if (activeSess.lineBuffer.length > 0) {
              activeSess.lineBuffer = activeSess.lineBuffer.slice(0, -1);
              this.appendPtyOutput(taskId, '\b \b');
            }
          } else {
            activeSess.lineBuffer += ch;
            this.appendPtyOutput(taskId, ch);
          }
        }
      },
      resize: (cols: number, rows: number) => {
        if (cols < 10 || rows < 4) return;
        this.ptyResizeEvents.push({ taskId, cols, rows });
      },
      setPaused: (paused: boolean) => {
        sub.paused = paused;
        this.ptyPausedEvents.push(paused);
        if (!paused && !activeSess.exited) {
          const replay = this.ptyTextEncoder.encode(activeSess.ringText);
          if (replay.byteLength > 0) {
            sub.onData(replay);
          }
        }
      },
      close: (closeOpts?: { terminateProcess?: boolean }) => {
        activeSess.subscribers.delete(sub);
        if (closeOpts?.terminateProcess) {
          this.terminateTaskPty(taskId);
        }
      },
    };
  }

  private clearPtyFloodIntervals(): void {
    for (const id of this.ptyFloodIntervals) {
      window.clearInterval(id);
    }
    this.ptyFloodIntervals = [];
  }

  constructor(hooks: StreamTheatreHostHooks) {
    this.hooks = hooks;
  }

  private clearActiveTimers(): void {
    for (const id of this.activeTimers) {
      window.clearTimeout(id);
    }
    this.activeTimers = [];
    this.clearPtyFloodIntervals();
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
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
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

      if (command.mentions.length > 10 || command.asset_hashes.length > 4) {
        throw makeAppError(
          'MENTION_LIMIT_EXCEEDED',
          '单条消息最多附加 10 个文件引用与 4 张图片',
          'trim_attachments',
          '精简已选附件',
          this.hooks.defaultHostAlias,
          'claude',
        );
      }

      if (isOffline) {
        this.sentTurnCount += 1;
        this.lastPrompt = prompt;
        this.lastMentions = [...command.mentions];
        this.lastAssetHashes = [...command.asset_hashes];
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
      this.lastMentions = [...command.mentions];
      this.lastAssetHashes = [...command.asset_hashes];
      const clientCmdId = this.hooks.nextCmdId();

      // Fast local IPC (< 150 ms)
      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, 25);
      });

      // Resolving a conflict turn clears any simulated merge conflict for subsequent retry
      this.nextMergeConflictByTask.delete(taskId);

      this.startTurnExecution(
        hostId,
        taskId,
        prompt,
        clientCmdId,
        command.mentions,
        command.asset_hashes,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'reset_task_session') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      if (snap?.routeTier === 'offline' || snap?.phase === 'offline') {
        throw makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线时暂无法重置远端会话，请待重连后再试',
          'reconnect_now',
          '立即重连',
          this.hooks.defaultHostAlias,
        );
      }
      if (this.activeTurnSeq !== null) {
        throw makeAppError(
          'TURN_EXECUTION_FAILED',
          '当前任务正在执行中，请先中断当前轮次再开启新会话',
          'retry_operation',
          '我知道了',
          this.hooks.defaultHostAlias,
          'claude',
        );
      }
      this.resetSessionCount += 1;
      const clientCmdId = this.hooks.nextCmdId();
      this.emitSingle(
        hostId,
        taskId,
        {
          kind: 'task_status_changed',
          status: 'queued',
          reason: '已在当前工作区开启新会话',
        },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'resolve_approval') {
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      const appr = this.approvalsById.get(command.approval_id);
      if (!appr) {
        throw makeAppError(
          'APPROVAL_ALREADY_RESOLVED',
          '该操作已由其他设备完成裁决，已同步最新状态',
          'sync_latest_events',
          '同步最新状态',
          this.hooks.defaultHostAlias,
          'claude',
        );
      }

      if (command.updated_input_json !== null && command.updated_input_json !== undefined) {
        const check = validateApprovalInputJson(appr.toolName, command.updated_input_json);
        if (!check.valid) {
          throw makeAppError(
            'INVALID_APPROVAL_INPUT_JSON',
            '修改后的参数格式无效，请检查语法后重试',
            'restore_approval_input',
            '还原原参数',
            this.hooks.defaultHostAlias,
            'claude',
          );
        }
        try {
          const parsed = JSON.parse(command.updated_input_json) as Record<string, unknown>;
          const cmd =
            typeof parsed.command === 'string'
              ? parsed.command
              : typeof parsed.cmd === 'string'
                ? parsed.cmd
                : '';
          if (cmd && hitsLayer0DangerGuard(cmd)) {
            throw makeAppError(
              'COMMAND_BLOCKED_BY_HOST_GUARD',
              '修改后的命令命中系统安全护栏，不可执行',
              'restore_approval_input',
              '还原原参数',
              this.hooks.defaultHostAlias,
              'claude',
            );
          }
        } catch (err) {
          if (typeof err === 'object' && err !== null && 'code' in err) {
            throw err;
          }
        }
      }

      if (isOffline) {
        const label =
          command.decision === 'reject'
            ? `审批拒绝：${appr.toolName}`
            : `审批放行：${appr.toolName}`;
        const payloadText = command.updated_input_json ?? appr.inputJson;
        const byteLen = Math.max(512, new TextEncoder().encode(payloadText).byteLength * 2 + 256);
        const queued = this.hooks.enqueueOfflineCommand(hostId, appr.taskId, label, byteLen);
        return { clientCmdId: queued.clientCmdId, queuedOffline: true };
      }

      if (appr.status !== 'pending') {
        throw makeAppError(
          'APPROVAL_ALREADY_RESOLVED',
          '该操作已由其他设备完成裁决，已同步最新状态',
          'sync_latest_events',
          '同步最新状态',
          this.hooks.defaultHostAlias,
          'claude',
        );
      }

      // Hibernated approval wakeup shows `> 150 ms` `正在唤醒已休眠会话并执行批准操作…` state
      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, appr.hibernated ? 220 : 25);
      });

      const clientCmdId = this.hooks.nextCmdId();
      appr.status = command.decision === 'reject' ? 'rejected' : 'approved';
      appr.decidedBy = 'MacBook-Pro-M4 · 当前设备';

      const batch: EventEnvelope[] = [
        this.makeEnvelope(
          hostId,
          appr.taskId,
          {
            kind: 'approval_resolved',
            approval_id: appr.approvalId,
            decision: command.decision,
            decided_by: appr.decidedBy,
            updated_input_json: command.updated_input_json,
          },
          clientCmdId,
        ),
      ];

      if (command.decision === 'allow_session' && appr.sessionTrustPrefix !== null) {
        const existing = this.trustRulesByTask.get(appr.taskId) ?? [];
        if (!existing.some((r) => r.pattern === appr.sessionTrustPrefix)) {
          const nextRules: SessionTrustRule[] = [
            ...existing,
            {
              ruleId: `trust-s13-${String(this.trustRuleCounter++).padStart(3, '0')}`,
              kind: 'shell_prefix',
              pattern: appr.sessionTrustPrefix,
              createdAtMs: Date.now(),
            },
          ];
          this.trustRulesByTask.set(appr.taskId, nextRules);
          batch.push(
            this.makeEnvelope(
              hostId,
              appr.taskId,
              {
                kind: 'session_trust_updated',
                rules: nextRules,
              },
              clientCmdId,
            ),
          );
        }
      }

      if (appr.hibernated && command.decision !== 'reject') {
        batch.push(
          this.makeEnvelope(
            hostId,
            appr.taskId,
            {
              kind: 'message_completed',
              full_text: '已通过 `--resume` 无感唤醒休眠会话并继续完成 `pnpm test --filter client`。',
              tps: 69.2,
            },
            clientCmdId,
          ),
        );
        batch.push(
          this.makeEnvelope(
            hostId,
            appr.taskId,
            {
              kind: 'turn_completed',
              turn_seq: Math.max(1, this.turnSeq),
              token_in: 410,
              token_out: 132,
              context_usage_pct: 14.1,
              duration_ms: 920,
            },
            clientCmdId,
          ),
        );
        this.activeTurnSeq = null;
      } else if (appr.approvalId === 'appr-s17-acp-perm' && command.decision !== 'reject') {
        batch.push(
          this.makeEnvelope(
            hostId,
            appr.taskId,
            {
              kind: 'tool_call_started',
              call_id: 's17-acp-sh-1',
              category: 'shell_exec',
              title: 'Bash',
              summary: 'cargo test -p cc-adapters --test s17_agy_acp_adapter',
            },
            clientCmdId,
          ),
        );
        batch.push(
          this.makeEnvelope(
            hostId,
            appr.taskId,
            {
              kind: 'tool_call_output_delta',
              call_id: 's17-acp-sh-1',
              chunk: 'running 4 tests\ntest result: ok. 4 passed; 0 failed\n',
            },
            clientCmdId,
          ),
        );
        batch.push(
          this.makeEnvelope(
            hostId,
            appr.taskId,
            {
              kind: 'tool_call_completed',
              call_id: 's17-acp-sh-1',
              ok: true,
              duration_ms: 680,
              exit_code: 0,
              output_truncated: false,
            },
            clientCmdId,
          ),
        );
        batch.push(
          this.makeEnvelope(
            hostId,
            appr.taskId,
            {
              kind: 'message_completed',
              full_text:
                '已通过 Antigravity ACP 1.26 原生读图与反向 `session/request_permission` 审批闭环执行测试，`4/4` 全部通过。',
              tps: 88.6,
            },
            clientCmdId,
          ),
        );
        batch.push(
          this.makeEnvelope(
            hostId,
            appr.taskId,
            {
              kind: 'turn_completed',
              turn_seq: Math.max(1, this.turnSeq),
              token_in: 520,
              token_out: 215,
              context_usage_pct: 11.8,
              duration_ms: 1420,
            },
            clientCmdId,
          ),
        );
        this.activeTurnSeq = null;
      }

      this.hooks.emitEvents(hostId, batch);
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'revoke_session_trust') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, 25);
      });
      const existing = this.trustRulesByTask.get(taskId) ?? [];
      const nextRules =
        command.rule_id === null
          ? []
          : existing.filter((rule) => rule.ruleId !== command.rule_id);
      this.trustRulesByTask.set(taskId, nextRules);
      const clientCmdId = this.hooks.nextCmdId();
      this.emitSingle(
        hostId,
        taskId,
        {
          kind: 'session_trust_updated',
          rules: nextRules,
        },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'add_diff_comment') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      if (isOffline) {
        const queued = this.hooks.enqueueOfflineCommand(
          hostId,
          taskId,
          `保存 Diff 行内批注（${command.rel_path}:${command.line_no}）`,
          Math.max(512, command.body.length * 2 + 256),
        );
        return { clientCmdId: queued.clientCmdId, queuedOffline: true };
      }
      const clientCmdId = this.hooks.nextCmdId();
      const commentId = `cmt-${clientCmdId || this.diffCommentCounter++}`;
      const existing = this.diffCommentsByTask.get(taskId) ?? [];
      const nextItem: DiffCommentItem = {
        commentId,
        taskId,
        relPath: command.rel_path,
        lineNo: command.line_no,
        side: command.side,
        body: command.body.trim(),
        status: 'draft',
        createdAtMs: Date.now(),
      };
      const nextList = [...existing, nextItem];
      this.diffCommentsByTask.set(taskId, nextList);
      this.emitSingle(
        hostId,
        taskId,
        { kind: 'diff_comments_updated', comments: nextList },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'update_diff_comment') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      if (isOffline) {
        const queued = this.hooks.enqueueOfflineCommand(
          hostId,
          taskId,
          '修改 Diff 草稿批注',
          Math.max(512, command.body.length * 2 + 256),
        );
        return { clientCmdId: queued.clientCmdId, queuedOffline: true };
      }
      const clientCmdId = this.hooks.nextCmdId();
      const existing = this.diffCommentsByTask.get(taskId) ?? [];
      const nextList = existing.map((c) =>
        c.commentId === command.comment_id && c.status === 'draft'
          ? { ...c, body: command.body.trim() }
          : c,
      );
      this.diffCommentsByTask.set(taskId, nextList);
      this.emitSingle(
        hostId,
        taskId,
        { kind: 'diff_comments_updated', comments: nextList },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'delete_diff_comment') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      if (isOffline) {
        const queued = this.hooks.enqueueOfflineCommand(
          hostId,
          taskId,
          '删除 Diff 草稿批注',
          256,
        );
        return { clientCmdId: queued.clientCmdId, queuedOffline: true };
      }
      const clientCmdId = this.hooks.nextCmdId();
      const existing = this.diffCommentsByTask.get(taskId) ?? [];
      const nextList = existing.filter(
        (c) => !(c.commentId === command.comment_id && c.status === 'draft'),
      );
      this.diffCommentsByTask.set(taskId, nextList);
      this.emitSingle(
        hostId,
        taskId,
        { kind: 'diff_comments_updated', comments: nextList },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'submit_diff_comments_batch') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      if (isOffline) {
        const queued = this.hooks.enqueueOfflineCommand(
          hostId,
          taskId,
          `打包发送 ${command.comment_ids.length} 条审阅意见返工`,
          Math.max(512, command.comment_ids.length * 128 + 256),
        );
        return { clientCmdId: queued.clientCmdId, queuedOffline: true };
      }

      const clientCmdId = this.hooks.nextCmdId();
      const existing = this.diffCommentsByTask.get(taskId) ?? [];
      const idSet = new Set(command.comment_ids);
      const selected = existing.filter(
        (c) => c.status === 'draft' && idSet.has(c.commentId),
      );
      if (selected.length === 0) {
        this.emitSingle(
          hostId,
          taskId,
          { kind: 'diff_comments_updated', comments: existing },
          clientCmdId,
        );
        return { clientCmdId, queuedOffline: false };
      }
      const nextList = existing.map((c) =>
        selected.some((s) => s.commentId === c.commentId) ? { ...c, status: 'submitted' } : c,
      );
      this.diffCommentsByTask.set(taskId, nextList);

      this.turnSeq += 1;
      const reworkTurnSeq = this.turnSeq;
      const summaryLines = selected
        .map((c) => `- ${c.relPath}:${c.lineNo} (${c.side}): ${c.body}`)
        .join('\n');
      const reworkPrompt = `请根据以下 ${selected.length} 条 Diff 行内审阅意见返工修复：\n${summaryLines}`;
      this.sentTurnCount += 1;
      this.lastPrompt = reworkPrompt;

      this.hooks.emitEvents(hostId, [
        this.makeEnvelope(
          hostId,
          taskId,
          { kind: 'diff_comments_updated', comments: nextList },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'turn_started',
            turn_seq: reworkTurnSeq,
            role: 'implementer',
            triple: CLAUDE_TRIPLE,
            prompt: reworkPrompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'message_completed',
            full_text: `已按 ${selected.length} 条行内审阅批注完成定向返工并运行单元测试校验通过。`,
            tps: 78.2,
          },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'turn_completed',
            turn_seq: reworkTurnSeq,
            token_in: 420,
            token_out: 136,
            context_usage_pct: 15.2,
            duration_ms: 840,
          },
          clientCmdId,
        ),
      ]);
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'steer_turn') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      if (this.activeTurnSeq === null) {
        if (command.force_preempt) {
          // Settle-vs-click race deduplication (`S-17` §4.2): silently accept redundant force_preempt
          return { clientCmdId: this.hooks.nextCmdId(), queuedOffline: false };
        }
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
      const activeTurn = this.activeTurnSeq;
      const isAgy =
        this.activeTurnHarness === 'agy' ||
        this.activeTurnHarness === 'droid' ||
        this.hooks.getTaskTriple?.(hostId, taskId)?.harness === 'agy' ||
        this.hooks.getTaskTriple?.(hostId, taskId)?.harness === 'droid';

      if (command.force_preempt) {
        if (this.activeMutatingToolCallId === null) {
          return { clientCmdId, queuedOffline: false };
        }
        this.forcePreemptCount += 1;
        const killedCallId = this.activeMutatingToolCallId;
        this.activeMutatingToolCallId = null;
        this.clearActiveTimers();
        this.activeTurnSeq = null;
        this.activeTurnThinkingOpen = false;
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'tool_call_completed',
              call_id: killedCallId,
              ok: false,
              duration_ms: 320,
              exit_code: 130,
              output_truncated: false,
            },
            clientCmdId,
          ),
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'turn_steered',
              turn_seq: activeTurn,
              mode: 'soft_preempt',
              text: command.text,
              waiting_tool_call_id: null,
            },
            clientCmdId,
          ),
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'message_completed',
              full_text: `已通过 ProcessTreeGuard 强断在途工具并立即按新引导「${command.text}」完成续跑。`,
              tps: 86.2,
            },
            clientCmdId,
          ),
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'turn_completed',
              turn_seq: activeTurn,
              token_in: 480,
              token_out: 188,
              context_usage_pct: 12.6,
              duration_ms: 940,
            },
            clientCmdId,
          ),
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (isAgy) {
        if (this.activeMutatingToolCallId !== null) {
          const waitingCallId = this.activeMutatingToolCallId;
          this.emitSingle(
            hostId,
            taskId,
            {
              kind: 'turn_steered',
              turn_seq: activeTurn,
              mode: 'soft_preempt',
              text: command.text,
              waiting_tool_call_id: waitingCallId,
            },
            clientCmdId,
          );
          return { clientCmdId, queuedOffline: false };
        }

        // Pure thinking / text state: instant `< 200 ms` SoftPreempt continuation (`S-17` §二 row 4)
        this.clearActiveTimers();
        const batch: EventEnvelope[] = [];
        if (this.activeTurnThinkingOpen) {
          this.activeTurnThinkingOpen = false;
          batch.push(
            this.makeEnvelope(
              hostId,
              taskId,
              {
                kind: 'thinking_completed',
                summary_lines: 6,
                duration_ms: 420,
              },
              clientCmdId,
            ),
          );
        }
        batch.push(
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'turn_steered',
              turn_seq: activeTurn,
              mode: 'soft_preempt',
              text: command.text,
              waiting_tool_call_id: null,
            },
            clientCmdId,
          ),
        );
        batch.push(
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'message_completed',
              full_text: `已在纯思考态瞬间软停并按引导「${command.text}」无缝续跑完成。`,
              tps: 84.5,
            },
            clientCmdId,
          ),
        );
        batch.push(
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'turn_completed',
              turn_seq: activeTurn,
              token_in: 360,
              token_out: 148,
              context_usage_pct: 10.2,
              duration_ms: 680,
            },
            clientCmdId,
          ),
        );
        this.activeTurnSeq = null;
        this.hooks.emitEvents(hostId, batch);
        return { clientCmdId, queuedOffline: false };
      }

      this.emitSingle(
        hostId,
        taskId,
        {
          kind: 'turn_steered',
          turn_seq: activeTurn,
          mode: 'native_live',
          text: command.text,
          waiting_tool_call_id: null,
        },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'resume_suspended_turn') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      if (isOffline) {
        const queued = this.hooks.enqueueOfflineCommand(
          hostId,
          taskId,
          '恢复挂起轮次',
          512,
        );
        return { clientCmdId: queued.clientCmdId, queuedOffline: true };
      }
      if (this.activeTurnSeq !== null) {
        return { clientCmdId: this.hooks.nextCmdId(), queuedOffline: false };
      }
      const suspended = this.suspendedTurnsByTask.get(taskId);
      if (!suspended) {
        throw makeAppError(
          'TASK_ALREADY_IDLE',
          '当前任务没有处于挂起等待恢复的轮次',
          'sync_latest_events',
          '同步最新状态',
          this.hooks.defaultHostAlias,
          null,
        );
      }
      if (
        suspended.reason === 'auth_expired' &&
        this.hooks.isHarnessAuthReady &&
        !this.hooks.isHarnessAuthReady(hostId, suspended.harness)
      ) {
        const notReadyMsg =
          suspended.harness === 'agy'
            ? '仍未检测到有效 AGY 登录态，请确认终端中已完成 agy login'
            : suspended.harness === 'codex'
              ? '仍未检测到有效 Codex 登录态，请确认终端中已完成 codex login'
              : suspended.harness === 'droid'
                ? '仍未检测到有效 Factory Droid 登录态，请确认终端中已完成 droid login'
                : '仍未检测到有效 Claude Code 登录态，请确认终端中已完成 claude login';
        throw makeAppError(
          'HARNESS_AUTH_EXPIRED',
          notReadyMsg,
          'open_host_doctor',
          '打开环境体检',
          this.hooks.defaultHostAlias,
          suspended.harness,
        );
      }

      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, 60);
      });

      this.suspendedTurnsByTask.delete(taskId);
      this.resumedTurnCount += 1;
      const clientCmdId = this.hooks.nextCmdId();
      this.turnSeq += 1;
      const resumedTurnSeq = this.turnSeq;
      const triple: ExecutorTriple = {
        harness: suspended.harness,
        modelId: suspended.modelId,
        effort: suspended.harness === 'codex' ? 'xhigh' : 'high',
      };
      this.activeTurnSeq = null;
      this.activeTurnHarness = suspended.harness;
      const resumeThinkingCopy =
        suspended.harness === 'agy'
          ? '已检测到本机有效 AGY 登录态，正在通过 ACP session/load 恢复挂起会话…\n'
          : suspended.harness === 'droid'
            ? '已检测到本机有效 Factory Droid 登录态，正在通过 ACP session/load 恢复挂起会话…\n'
            : suspended.harness === 'codex'
              ? '已检测到本机有效 Codex 登录态，正在通过 thread/resume 恢复挂起会话…\n'
              : '已检测到本机有效 Claude Code 登录态，正在通过 --resume 恢复挂起会话…\n';
      const resumeCompletedCopy =
        suspended.harness === 'agy' || suspended.harness === 'droid'
          ? '已通过 `session/load` 原位恢复挂起会话并完整保留上下文与附件，本轮任务已顺利完成。'
          : suspended.harness === 'codex'
            ? '已通过 `thread/resume` 原位恢复 Codex 挂起会话并完成本轮任务。'
            : '已通过 `--resume` 原位恢复挂起会话并完成本轮任务。';
      this.hooks.emitEvents(hostId, [
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'turn_started',
            turn_seq: resumedTurnSeq,
            role: 'implementer',
            triple,
            prompt: suspended.prompt,
            mentions: suspended.mentions,
            asset_hashes: suspended.assetHashes,
            missing_mentions: [],
          },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'thinking_delta',
            text: resumeThinkingCopy,
          },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'thinking_completed',
            summary_lines: 3,
            duration_ms: 340,
          },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'message_completed',
            full_text: resumeCompletedCopy,
            tps: 82.1,
          },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'turn_completed',
            turn_seq: resumedTurnSeq,
            token_in: 440,
            token_out: 162,
            context_usage_pct: 12.8,
            duration_ms: 910,
          },
          clientCmdId,
        ),
      ]);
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

    if (command.type === 'rollback_turn') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      if (isOffline) {
        throw makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付',
          'reconnect_now',
          '立即重连',
          this.hooks.defaultHostAlias,
          null,
        );
      }
      if (this.activeTurnSeq !== null) {
        throw makeAppError(
          'TURN_EXECUTION_FAILED',
          '任务正在执行中，请先中断后再回滚或交付',
          'retry_operation',
          '我知道了',
          this.hooks.defaultHostAlias,
          null,
        );
      }

      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, 25);
      });

      const list = this.checkpointsByTask.get(taskId) ?? [];
      const windowList = list.slice(-10);
      const target = windowList.find((c) => c.turnSeq === command.target_turn_seq);
      if (!target) {
        throw makeAppError(
          'ROLLBACK_CHECKPOINT_EXPIRED',
          '仅保留最近 10 轮文件快照，该轮检查点已过期',
          'view_available_checkpoints',
          '查看可用检查点',
          this.hooks.defaultHostAlias,
          null,
        );
      }

      const driftedFiles = this.externalDriftByTask.get(taskId) ?? [];
      if (command.strategy === 'clean' && driftedFiles.length > 0) {
        const driftErr: AppError = {
          code: 'ROLLBACK_EXTERNAL_DRIFT',
          hostId: this.hooks.defaultHostAlias,
          harness: null,
          summary: `检测到你在外部编辑器修改了 ${driftedFiles.length} 个文件，已暂停自动覆盖`,
          recovery: { kind: 'choose_rollback_strategy', label: '选择回滚策略' },
          driftConflict: {
            targetTurnSeq: command.target_turn_seq,
            driftedFiles: [...driftedFiles],
          },
        };
        throw driftErr;
      }

      const keptExternalFiles =
        command.strategy === 'keep_external_edits' ? [...driftedFiles] : [];
      const allTouched = new Set<string>();
      for (const item of list) {
        if (item.turnSeq >= command.target_turn_seq) {
          for (const f of item.modifiedFiles) allTouched.add(f);
        }
      }
      const restoredFiles = Array.from(allTouched).filter(
        (f) => !keptExternalFiles.includes(f),
      );
      if (restoredFiles.length === 0) {
        restoredFiles.push('crates/cc-engine/src/checkpoint.rs');
      }

      this.checkpointsByTask.set(
        taskId,
        list.filter((c) => c.turnSeq < command.target_turn_seq),
      );
      this.externalDriftByTask.delete(taskId);
      this.turnSeq = Math.max(this.turnSeq, command.target_turn_seq) + 1;

      const clientCmdId = this.hooks.nextCmdId();
      this.emitSingle(
        hostId,
        taskId,
        {
          kind: 'turn_rolled_back',
          target_turn_seq: command.target_turn_seq,
          strategy: command.strategy,
          restored_files: restoredFiles.length,
          kept_external_files: keptExternalFiles.length,
          restored_prompt: target.prompt,
          restored_mentions: [...target.mentions],
          restored_asset_hashes: [...target.assetHashes],
        },
        clientCmdId,
      );
      return { clientCmdId, queuedOffline: false };
    }

    if (command.type === 'dispose_task') {
      const taskId = command.task_id || this.hooks.defaultTaskId;
      const snap = this.hooks.getSnapshot(hostId);
      const isOffline =
        Boolean(options?.preferOfflineMailbox) ||
        snap?.routeTier === 'offline' ||
        snap?.phase === 'offline';
      if (isOffline) {
        throw makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付',
          'reconnect_now',
          '立即重连',
          this.hooks.defaultHostAlias,
          null,
        );
      }
      if (this.activeTurnSeq !== null) {
        throw makeAppError(
          'TURN_EXECUTION_FAILED',
          '任务正在执行中，请先中断后再回滚或交付',
          'retry_operation',
          '我知道了',
          this.hooks.defaultHostAlias,
          null,
        );
      }

      await new Promise<void>((resolve) => {
        window.setTimeout(resolve, 35);
      });

      const clientCmdId = this.hooks.nextCmdId();
      const meta = this.hooks.getTaskMeta?.(hostId, taskId) ?? {
        title: '实现 Turn 私有快照回滚与 5 策略交付收尾',
        branchName: `cc/s16-${taskId}`,
        baseBranch: 'main',
        repoSlug: 'GOD-OF-PPT/cc-agent-rs',
        deployCommand: 'pnpm run deploy:staging',
      };

      if (this.nextDisposalError === 'GIT_AUTH_FAILED') {
        this.nextDisposalError = null;
        throw makeAppError(
          'GIT_AUTH_FAILED',
          '推送分支鉴权失败，请检查本机 Git 凭证或 SSH 密钥配置',
          'open_host_doctor',
          '打开环境体检',
          this.hooks.defaultHostAlias,
          null,
        );
      }

      if (
        this.nextDisposalError === 'DISPOSAL_DEPLOY_FAILED' &&
        command.policy === 'merge_push_deploy'
      ) {
        this.nextDisposalError = null;
        const deployCmd = meta.deployCommand ?? 'pnpm run deploy';
        const callId = `deploy-${clientCmdId}`;
        this.emitSingle(
          hostId,
          taskId,
          {
            kind: 'tool_call_started',
            call_id: callId,
            category: 'shell_exec',
            title: 'Deploy',
            summary: deployCmd,
          },
          clientCmdId,
        );
        this.emitSingle(
          hostId,
          taskId,
          {
            kind: 'tool_call_output_delta',
            call_id: callId,
            chunk: `$ ${deployCmd}\nerror: remote healthcheck returned HTTP 503 (exit 1)\n`,
          },
          clientCmdId,
        );
        this.emitSingle(
          hostId,
          taskId,
          {
            kind: 'tool_call_completed',
            call_id: callId,
            ok: false,
            duration_ms: 420,
            exit_code: 1,
            output_truncated: false,
          },
          clientCmdId,
        );
        const deployErr = makeAppError(
          'DISPOSAL_DEPLOY_FAILED',
          '代码已合并并推送，但部署命令执行失败，请查看输出日志',
          'retry_deploy_command',
          '重试部署命令',
          this.hooks.defaultHostAlias,
          null,
        );
        this.emitSingle(
          hostId,
          taskId,
          {
            kind: 'task_disposed',
            policy: command.policy,
            pr_url: null,
            compare_url: null,
            conflict_files: [],
            deploy_output: `$ ${deployCmd}\nerror: remote healthcheck returned HTTP 503 (exit 1)`,
            error: deployErr,
          },
          clientCmdId,
        );
        throw deployErr;
      }

      if (command.policy === 'create_pr') {
        const prUrl = this.ghAuthAvailable
          ? `https://github.com/${meta.repoSlug}/pull/116`
          : null;
        const compareUrl = this.ghAuthAvailable
          ? null
          : `https://github.com/${meta.repoSlug}/compare/${encodeURIComponent(meta.baseBranch)}...${encodeURIComponent(meta.branchName)}?expand=1&title=${encodeURIComponent(meta.title)}`;
        this.hooks.markTaskCompleted?.(hostId, taskId);
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'task_disposed',
              policy: command.policy,
              pr_url: prUrl,
              compare_url: compareUrl,
              conflict_files: [],
              deploy_output: null,
              error: null,
            },
            clientCmdId,
          ),
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'task_status_changed',
              status: 'completed',
              reason: prUrl ? 'Pull Request 已创建' : '分支已推送，可一键打开预填 Compare PR 页',
            },
            clientCmdId,
          ),
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      if (
        command.policy === 'merge' ||
        command.policy === 'merge_and_push' ||
        command.policy === 'merge_push_deploy'
      ) {
        const conflicts = this.nextMergeConflictByTask.get(taskId) ?? [];
        if (conflicts.length > 0) {
          const conflictErr: AppError = {
            code: 'DISPOSAL_MERGE_CONFLICT',
            hostId: this.hooks.defaultHostAlias,
            harness: null,
            summary: `合并至 ${meta.baseBranch} 存在冲突，已安全中止合并保持工作区干净`,
            recovery: {
              kind: 'resolve_merge_conflict',
              label: '派当前执行器自动解冲突并跑测试',
            },
            conflictFiles: [...conflicts],
          };
          this.emitSingle(
            hostId,
            taskId,
            {
              kind: 'task_disposed',
              policy: command.policy,
              pr_url: null,
              compare_url: null,
              conflict_files: [...conflicts],
              deploy_output: null,
              error: conflictErr,
            },
            clientCmdId,
          );
          throw conflictErr;
        }

        const deployOutput =
          command.policy === 'merge_push_deploy'
            ? `$ ${meta.deployCommand ?? 'pnpm run deploy'}\n✓ 构建与部署健康检查全部通过（exit 0）`
            : null;
        if (command.policy === 'merge_push_deploy') {
          const deployCallId = `deploy-${clientCmdId}`;
          const cmdText = meta.deployCommand ?? 'pnpm run deploy';
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(
              hostId,
              taskId,
              {
                kind: 'tool_call_started',
                call_id: deployCallId,
                category: 'shell_exec',
                title: 'Deploy',
                summary: cmdText,
              },
              clientCmdId,
            ),
            this.makeEnvelope(
              hostId,
              taskId,
              {
                kind: 'tool_call_output_delta',
                call_id: deployCallId,
                chunk: `$ ${cmdText}\n`,
              },
              clientCmdId,
            ),
            this.makeEnvelope(
              hostId,
              taskId,
              {
                kind: 'tool_call_output_delta',
                call_id: deployCallId,
                chunk: '✓ 构建与部署健康检查全部通过（exit 0）\n',
              },
              clientCmdId,
            ),
            this.makeEnvelope(
              hostId,
              taskId,
              {
                kind: 'tool_call_completed',
                call_id: deployCallId,
                ok: true,
                duration_ms: 420,
                exit_code: 0,
                output_truncated: false,
              },
              clientCmdId,
            ),
          ]);
        }
        this.hooks.markTaskCompleted?.(hostId, taskId);
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'task_disposed',
              policy: command.policy,
              pr_url: null,
              compare_url: null,
              conflict_files: [],
              deploy_output: deployOutput,
              error: null,
            },
            clientCmdId,
          ),
          this.makeEnvelope(
            hostId,
            taskId,
            {
              kind: 'task_status_changed',
              status: 'completed',
              reason: `已完成 ${command.policy} 交付收尾`,
            },
            clientCmdId,
          ),
        ]);
        return { clientCmdId, queuedOffline: false };
      }

      // keep_worktree
      this.hooks.markTaskCompleted?.(hostId, taskId);
      this.hooks.emitEvents(hostId, [
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'task_disposed',
            policy: command.policy,
            pr_url: null,
            compare_url: null,
            conflict_files: [],
            deploy_output: null,
            error: null,
          },
          clientCmdId,
        ),
        this.makeEnvelope(
          hostId,
          taskId,
          {
            kind: 'task_status_changed',
            status: 'completed',
            reason: '任务已完成，保留独立 Worktree 供手工验证',
          },
          clientCmdId,
        ),
      ]);
      return { clientCmdId, queuedOffline: false };
    }

    return null;
  }

  private startTurnExecution(
    hostId: string,
    taskId: string,
    prompt: string,
    clientCmdId: string | null,
    mentions: ContextMention[] = [],
    assetHashes: string[] = [],
  ): void {
    this.clearActiveTimers();
    this.turnSeq += 1;
    const turnSeq = this.turnSeq;
    this.activeTurnSeq = turnSeq;
    this.activeTurnTaskId = taskId;
    this.activeTurnThinkingOpen = true;
    this.activeTurnPrompt = prompt;

    const prevCkpts = this.checkpointsByTask.get(taskId) ?? [];
    this.checkpointsByTask.set(taskId, [
      ...prevCkpts,
      {
        turnSeq,
        prompt,
        mentions: [...mentions],
        assetHashes: [...assetHashes],
        modifiedFiles: ['crates/cc-engine/src/checkpoint.rs', 'crates/cc-engine/src/disposal.rs'],
      },
    ]);

    const missingMentions = mentions
      .map((m) => m.relPath)
      .filter((rel) => rel.includes('ghost.rs') || rel.includes('deleted_'));

    const taskTriple = this.hooks.getTaskTriple?.(hostId, taskId);
    const resolvedTriple =
      taskTriple ??
      (mentions.length > 0 || assetHashes.length > 0 ? CLAUDE_TRIPLE : DEFAULT_TRIPLE);
    this.activeTurnHarness = resolvedTriple.harness;
    this.activeMutatingToolCallId = null;

    this.emitSingle(
      hostId,
      taskId,
      {
        kind: 'turn_started',
        turn_seq: turnSeq,
        role: 'implementer',
        triple: resolvedTriple,
        prompt,
        mentions,
        asset_hashes: assetHashes,
        missing_mentions: missingMentions,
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

    const bootOffsetMs =
      resolvedTriple.harness === 'droid' && this.droidColdBootDelayMs > 0
        ? this.droidColdBootDelayMs
        : 0;

    // Stream 8 lines of thinking (> 5 lines so 5-line fade preview activates immediately)
    THINKING_LINES.forEach((line, idx) => {
      this.schedule(bootOffsetMs + 15 + idx * 18, () => {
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
    this.schedule(bootOffsetMs + 240, () => {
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
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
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
        options?: {
          loadFull10k?: boolean;
          backfillDelayMs?: number;
          taskId?: string;
          gated?: boolean;
        },
      ) => {
        const preservedSeq = this.eventSeq;
        this.reset();
        this.eventSeq = Math.max(this.eventSeq, preservedSeq);
        this.hooks.clearBufferedEvents();
        const hostId = this.hooks.defaultHostId;
        const taskId = options?.taskId || this.hooks.defaultTaskId;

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
          return;
        }

        if (scenarioId === 'scenario-11-readonly-collapse-and-user-toggle') {
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = turnSeq;
          this.activeTurnPrompt = '分析 crates/cc-adapters 结构、接入 ClaudeAdapter 并运行单测';
          const initialBatch: EventEnvelope[] = [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: this.activeTurnPrompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's11-ro-1',
              category: 'read_only',
              title: 'Read',
              summary: '读取 crates/cc-adapters/src/lib.rs',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's11-ro-1',
              ok: true,
              duration_ms: 220,
              exit_code: null,
              output_truncated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's11-ro-2',
              category: 'read_only',
              title: 'Grep',
              summary: '搜索 CommandSafetyGuard (crates/cc-adapters/src)',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's11-ro-2',
              ok: true,
              duration_ms: 280,
              exit_code: null,
              output_truncated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's11-ro-3',
              category: 'read_only',
              title: 'Glob',
              summary: '匹配 crates/cc-adapters/src/**/*.rs',
            }),
          ];
          this.hooks.emitEvents(hostId, initialBatch);
          if (!options?.gated) {
            this.emitS11ReadonlyTail(hostId, taskId, turnSeq);
          }
          return;
        }

        if (scenarioId === 'scenario-11-shell-fail-and-truncated-output') {
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = null;
          this.activeTurnPrompt = '运行全量工作区测试并检查超长输出与编译报错';
          const batch: EventEnvelope[] = [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: this.activeTurnPrompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's11-sh-trunc',
              category: 'shell_exec',
              title: 'Bash',
              summary: 'cargo test --workspace -- --nocapture',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_output_delta',
              call_id: 's11-sh-trunc',
              chunk:
                'running 128 tests\ntest claude::tests::bounded_line_reader ... ok\n[内容超过 4 MiB 已截断]',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's11-sh-trunc',
              ok: true,
              duration_ms: 2400,
              exit_code: 0,
              output_truncated: true,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's11-sh-fail',
              category: 'shell_exec',
              title: 'Bash',
              summary: 'cargo nextest run -p cc-adapters',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_output_delta',
              call_id: 's11-sh-fail',
              chunk:
                'error[E0308]: mismatched types\n  --> crates/cc-adapters/src/claude.rs:118:14\n   |\n118|     let code: i32 = "101";\n   |               ^^^ expected `i32`, found `&str`\n',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's11-sh-fail',
              ok: false,
              duration_ms: 1120,
              exit_code: 101,
              output_truncated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text:
                '检测到 `cargo nextest run -p cc-adapters` 以非零退出码 `101` 结束，失败命令日志保持自动展开供排查。',
              tps: 64.8,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: turnSeq,
              token_in: 640,
              token_out: 210,
              context_usage_pct: 18.4,
              duration_ms: 3650,
            }),
          ];
          this.hooks.emitEvents(hostId, batch);
          return;
        }

        if (scenarioId === 'scenario-11-native-steer-and-auth-expired') {
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = turnSeq;
          this.activeTurnPrompt = '在隔离 Worktree 内使用 Claude Code 运行流式重构任务';
          this.gated = true;
          const batch: EventEnvelope[] = [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: this.activeTurnPrompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's11-steer-ro-1',
              category: 'read_only',
              title: 'Read',
              summary: '读取 crates/cc-engine/src/stream_pump.rs',
            }),
          ];
          this.hooks.emitEvents(hostId, batch);
          return;
        }

        if (scenarioId === 'scenario-12-at-mentions-and-slash-scope') {
          this.hooks.ensureDefaultHostOnline();
          return;
        }

        if (scenarioId === 'scenario-12-image-chunk-upload-and-preview') {
          this.hooks.ensureDefaultHostOnline();
          return;
        }

        if (scenarioId === 'scenario-12-ime-harmony-and-offline') {
          this.hooks.setDefaultHostOffline();
          return;
        }

        if (scenarioId === 'scenario-13-approval-rewrite-and-trust') {
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = turnSeq;
          const nextestInput = JSON.stringify({
            command: 'cargo nextest run -p cc-db --force',
            cwd: '.',
          });
          const pushInput = JSON.stringify({
            command: 'git push origin main',
            cwd: '.',
          });
          this.approvalsById.set('appr-s13-nextest', {
            approvalId: 'appr-s13-nextest',
            hostId,
            taskId,
            toolName: 'Bash',
            inputJson: nextestInput,
            sessionTrustPrefix: 'cargo nextest',
            hibernated: false,
            status: 'pending',
            decidedBy: null,
          });
          this.approvalsById.set('appr-s13-git-push', {
            approvalId: 'appr-s13-git-push',
            hostId,
            taskId,
            toolName: 'Bash',
            inputJson: pushInput,
            sessionTrustPrefix: null,
            hibernated: false,
            status: 'pending',
            decidedBy: null,
          });
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '运行数据库集成测试并推送当前分支',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'approval_requested',
              approval_id: 'appr-s13-nextest',
              risk: 'medium',
              tool_name: 'Bash',
              input_json: nextestInput,
              supports_updated_input: true,
              session_trust_prefix: 'cargo nextest',
              hibernated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'approval_requested',
              approval_id: 'appr-s13-git-push',
              risk: 'high',
              tool_name: 'Bash',
              input_json: pushInput,
              supports_updated_input: true,
              session_trust_prefix: null,
              hibernated: false,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-13-dual-device-race-and-sticky-banner') {
          const filler: EventEnvelope[] = [];
          const baseTs = Date.now() - 16 * 5_000;
          for (let i = 1; i <= 14; i += 1) {
            this.turnSeq += 1;
            const seqNum = this.turnSeq;
            filler.push(
              this.makeEnvelope(
                hostId,
                taskId,
                {
                  kind: 'turn_started',
                  turn_seq: seqNum,
                  role: 'implementer',
                  triple: CLAUDE_TRIPLE,
                  prompt: `历史验证轮次 #${i}：检查多端抢批与上滚吸顶待审批提醒横幅定位`,
                  mentions: [],
                  asset_hashes: [],
                  missing_mentions: [],
                },
                null,
                baseTs + i * 5_000,
              ),
            );
            filler.push(
              this.makeEnvelope(
                hostId,
                taskId,
                {
                  kind: 'message_completed',
                  full_text: `历史回复 #${i}：已完成当前模块静态检查与单元测试，待下方审批确认后执行后续回归命令。`,
                  tps: 70.5,
                },
                null,
                baseTs + i * 5_000 + 800,
              ),
            );
            filler.push(
              this.makeEnvelope(
                hostId,
                taskId,
                {
                  kind: 'turn_completed',
                  turn_seq: seqNum,
                  token_in: 180,
                  token_out: 96,
                  context_usage_pct: 12.1,
                  duration_ms: 800,
                },
                null,
                baseTs + i * 5_000 + 900,
              ),
            );
          }
          this.turnSeq += 1;
          const activeSeq = this.turnSeq;
          this.activeTurnSeq = activeSeq;
          const raceInput = JSON.stringify({
            command: 'cargo nextest run -p cc-engine --all-targets',
            cwd: '.',
          });
          this.approvalsById.set('appr-s13-race', {
            approvalId: 'appr-s13-race',
            hostId,
            taskId,
            toolName: 'Bash',
            inputJson: raceInput,
            sessionTrustPrefix: 'cargo nextest',
            hibernated: false,
            status: 'pending',
            decidedBy: null,
          });
          filler.push(
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: activeSeq,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '运行 cc-engine 审批流并发测试',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'approval_requested',
              approval_id: 'appr-s13-race',
              risk: 'medium',
              tool_name: 'Bash',
              input_json: raceInput,
              supports_updated_input: true,
              session_trust_prefix: 'cargo nextest',
              hibernated: false,
            }),
          );
          this.hooks.emitEvents(hostId, filler);
          return;
        }

        if (scenarioId === 'scenario-13-hibernated-and-offline-approval') {
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = turnSeq;
          const hibInput = JSON.stringify({
            command: 'pnpm test --filter client',
            cwd: '.',
          });
          const offlineInput = JSON.stringify({
            command: 'cargo clippy --workspace --all-targets',
            cwd: '.',
          });
          this.approvalsById.set('appr-s13-hibernated', {
            approvalId: 'appr-s13-hibernated',
            hostId,
            taskId,
            toolName: 'Bash',
            inputJson: hibInput,
            sessionTrustPrefix: 'pnpm test',
            hibernated: true,
            status: 'pending',
            decidedBy: null,
          });
          this.approvalsById.set('appr-s13-offline', {
            approvalId: 'appr-s13-offline',
            hostId,
            taskId,
            toolName: 'Bash',
            inputJson: offlineInput,
            sessionTrustPrefix: 'cargo clippy',
            hibernated: false,
            status: 'pending',
            decidedBy: null,
          });
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '运行前端测试并等待休眠唤醒演练',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'approval_requested',
              approval_id: 'appr-s13-hibernated',
              risk: 'medium',
              tool_name: 'Bash',
              input_json: hibInput,
              supports_updated_input: true,
              session_trust_prefix: 'pnpm test',
              hibernated: true,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'approval_requested',
              approval_id: 'appr-s13-offline',
              risk: 'medium',
              tool_name: 'Bash',
              input_json: offlineInput,
              supports_updated_input: true,
              session_trust_prefix: 'cargo clippy',
              hibernated: false,
            }),
          ]);
          return;
        }

        if (
          scenarioId === 'scenario-14-10k-line-diff-and-collapse' ||
          scenarioId === 'scenario-14-inline-comments-batch-rework' ||
          scenarioId === 'scenario-14-external-ide-and-responsive'
        ) {
          const files: ChangedFileSummary[] = [
            {
              relPath: 'crates/cc-engine/src/workspace_inspector.rs',
              status: 'M',
              additions: 1428,
              deletions: 909,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: '1'.repeat(64),
            },
            {
              relPath: 'crates/cc-client-core/src/syntax.rs',
              status: 'A',
              additions: 248,
              deletions: 0,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: '2'.repeat(64),
            },
            {
              relPath: 'Cargo.lock',
              status: 'M',
              additions: 164,
              deletions: 12,
              isBinary: false,
              collapsedByDefault: true,
              blake3Hex: '3'.repeat(64),
            },
            {
              relPath: '.agents/preview/diff-architecture.png',
              status: 'A',
              additions: 0,
              deletions: 0,
              isBinary: true,
              collapsedByDefault: true,
              blake3Hex: '4'.repeat(64),
            },
          ];
          this.diffFilesByTask.set(taskId, files);
          this.diffCommentsByTask.set(taskId, []);

          // Custom concise 18-line diff for `syntax.rs` so multi-file inline comment review is crisp
          const syntaxLines = [
            '@@ -0,0 +1,12 @@ crates/cc-client-core/src/syntax.rs',
            '+pub struct WarmedSyntaxHighlighter {',
            '+    syntax_set: Arc<OnceLock<SyntaxSet>>,',
            '+}',
            '+impl WarmedSyntaxHighlighter {',
            '+    pub fn spawn_background_warmup() -> Self {',
            '+        let cell = Arc::new(OnceLock::new()); // zero first-open spike',
            '+        Self { syntax_set: cell }',
            '+    }',
            '+}',
          ];
          this.diffCustomDocByTaskFile.set(`${taskId}:crates/cc-client-core/src/syntax.rs`, {
            lines: syntaxLines,
            oldLineNumbers: syntaxLines.map(() => null),
            newLineNumbers: syntaxLines.map((_, idx) => (idx === 0 ? null : idx)),
            spans: syntaxLines.map((line) =>
              line.startsWith('@@')
                ? [{ text: line, token: 'comment' }]
                : [{ text: line.slice(1), token: line.includes('pub ') ? 'keyword' : 'plain' }],
            ),
            isBinary: false,
            collapsedByDefault: false,
          });

          this.turnSeq = 1;
          this.activeTurnSeq = null;
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: 1,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '实现两阶段视口万行 Diff、行内批注返工与外部 IDE 跳转',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's14-edit-inspector',
              category: 'file_edit',
              title: 'Edit',
              summary: 'crates/cc-engine/src/workspace_inspector.rs',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'file_edited',
              rel_path: 'crates/cc-engine/src/workspace_inspector.rs',
              additions: 1428,
              deletions: 909,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's14-edit-inspector',
              ok: true,
              duration_ms: 310,
              exit_code: null,
              output_truncated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's14-edit-syntax',
              category: 'file_edit',
              title: 'Write',
              summary: 'crates/cc-client-core/src/syntax.rs',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'file_edited',
              rel_path: 'crates/cc-client-core/src/syntax.rs',
              additions: 248,
              deletions: 0,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's14-edit-syntax',
              ok: true,
              duration_ms: 210,
              exit_code: null,
              output_truncated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'workspace_diff_updated',
              changed_files: files,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text:
                '已完成 `WorkspaceInspector` 与后台预热 `syntect` 实现，请点击右侧检查器或文件行审阅 10,000 行 Diff 差异并添加行内批注。',
              tps: 82.4,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: 1,
              token_in: 680,
              token_out: 214,
              context_usage_pct: 13.8,
              duration_ms: 1480,
            }),
          ]);
          return;
        }

        if (
          scenarioId === 'scenario-15-pty-interactive-and-url-link' ||
          scenarioId === 'scenario-15-pty-60fps-flood-no-jank' ||
          scenarioId === 'scenario-15-pty-offline-and-exit-recovery'
        ) {
          const files: ChangedFileSummary[] = [
            {
              relPath: 'crates/cc-adapters/src/pty.rs',
              status: 'A',
              additions: 520,
              deletions: 0,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: '5'.repeat(64),
            },
            {
              relPath: 'apps/client/src/features/terminal/TerminalPane.tsx',
              status: 'A',
              additions: 410,
              deletions: 0,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: '6'.repeat(64),
            },
          ];
          this.diffFilesByTask.set(taskId, files);
          this.diffCommentsByTask.set(taskId, []);
          this.turnSeq = 1;
          this.activeTurnSeq = null;
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: 1,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '接入 portable-pty 拆线程应急终端与 60fps 背压通道',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'file_edited',
              rel_path: 'crates/cc-adapters/src/pty.rs',
              additions: 520,
              deletions: 0,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'workspace_diff_updated',
              changed_files: files,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text:
                '已完成 `portable-pty` 拆线程引擎与 `终端 PTY` 面板接入。可切换至右栏 `终端 PTY`（移动端顶部分段 `终端`）运行 `pnpm dev` 验证本地开发服链接外跳与 60fps 洪流背压。',
              tps: 84.2,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: 1,
              token_in: 540,
              token_out: 196,
              context_usage_pct: 12.1,
              duration_ms: 1120,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-16-rollback-clean-and-external-drift') {
          const files: ChangedFileSummary[] = [
            {
              relPath: 'crates/cc-engine/src/checkpoint.rs',
              status: 'A',
              additions: 180,
              deletions: 0,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: '7'.repeat(64),
            },
            {
              relPath: 'crates/cc-engine/src/disposal.rs',
              status: 'A',
              additions: 240,
              deletions: 12,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: '8'.repeat(64),
            },
          ];
          const turn1Mentions: ContextMention[] = [
            {
              relPath: 'crates/cc-engine/src/checkpoint.rs',
              isDir: false,
              startLine: 1,
              endLine: 40,
            },
          ];
          const turn2Mentions: ContextMention[] = [
            {
              relPath: 'crates/cc-engine/src/disposal.rs',
              isDir: false,
              startLine: 1,
              endLine: 60,
            },
          ];
          const turn2AssetHash = 'b'.repeat(64);
          this.diffFilesByTask.set(taskId, files);
          this.diffCommentsByTask.set(taskId, []);
          this.checkpointsByTask.set(taskId, [
            {
              turnSeq: 1,
              prompt: '初始化私有 Git Tree 检查点模块并落盘元数据',
              mentions: turn1Mentions,
              assetHashes: [],
              modifiedFiles: ['crates/cc-engine/src/checkpoint.rs'],
            },
            {
              turnSeq: 2,
              prompt: '补齐 External Drift Guard 与 5 策略交付收尾逻辑',
              mentions: turn2Mentions,
              assetHashes: [turn2AssetHash],
              modifiedFiles: [
                'crates/cc-engine/src/disposal.rs',
                'apps/client/src/features/disposal/TaskDisposalOverlay.tsx',
              ],
            },
          ]);
          this.externalDriftByTask.delete(taskId);
          this.turnSeq = 2;
          this.activeTurnSeq = null;
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: 1,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '初始化私有 Git Tree 检查点模块并落盘元数据',
              mentions: turn1Mentions,
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'file_edited',
              rel_path: 'crates/cc-engine/src/checkpoint.rs',
              additions: 180,
              deletions: 0,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text: '已完成第 1 轮私有 Git Tree 检查点建树与 10 轮滑动窗口裁剪实现。',
              tps: 76.4,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: 1,
              token_in: 420,
              token_out: 165,
              context_usage_pct: 10.4,
              duration_ms: 920,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: 2,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '补齐 External Drift Guard 与 5 策略交付收尾逻辑',
              mentions: turn2Mentions,
              asset_hashes: [turn2AssetHash],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'file_edited',
              rel_path: 'crates/cc-engine/src/disposal.rs',
              additions: 240,
              deletions: 12,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'workspace_diff_updated',
              changed_files: files,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text:
                '已完成第 2 轮 BLAKE3 外部漂移检测与 5 策略交付收尾逻辑，可随时点击单轮回滚或顶栏交付收尾验证。',
              tps: 81.2,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: 2,
              token_in: 510,
              token_out: 192,
              context_usage_pct: 13.6,
              duration_ms: 1180,
            }),
          ]);
          return;
        }

        if (
          scenarioId === 'scenario-16-create-pr-and-compare-fallback' ||
          scenarioId === 'scenario-16-merge-conflict-auto-resolve'
        ) {
          const files: ChangedFileSummary[] = [
            {
              relPath: 'crates/cc-engine/src/stream_pump.rs',
              status: 'M',
              additions: 145,
              deletions: 18,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: '9'.repeat(64),
            },
            {
              relPath: 'apps/client/src/features/stream/EngineeringStreamView.tsx',
              status: 'M',
              additions: 132,
              deletions: 9,
              isBinary: false,
              collapsedByDefault: false,
              blake3Hex: 'a'.repeat(64),
            },
          ];
          this.diffFilesByTask.set(taskId, files);
          this.diffCommentsByTask.set(taskId, []);
          this.checkpointsByTask.set(taskId, [
            {
              turnSeq: 1,
              prompt: '完成单轮检查点与 5 策略交付收尾闭环',
              mentions: [],
              assetHashes: [],
              modifiedFiles: files.map((f) => f.relPath),
            },
          ]);
          this.ghAuthAvailable = true;
          if (scenarioId === 'scenario-16-merge-conflict-auto-resolve') {
            this.nextMergeConflictByTask.set(taskId, [
              'crates/cc-engine/src/stream_pump.rs',
              'apps/client/src/features/stream/EngineeringStreamView.tsx',
            ]);
          } else {
            this.nextMergeConflictByTask.delete(taskId);
          }
          this.turnSeq = 1;
          this.activeTurnSeq = null;
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: 1,
              role: 'implementer',
              triple: CLAUDE_TRIPLE,
              prompt: '完成单轮检查点与 5 策略交付收尾闭环',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'file_edited',
              rel_path: 'crates/cc-engine/src/stream_pump.rs',
              additions: 145,
              deletions: 18,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'workspace_diff_updated',
              changed_files: files,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text:
                '已完成本任务核心改动并全量通过单测，点击任务顶栏「交付收尾」即可创建 PR 或合并回基线分支。',
              tps: 83.0,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: 1,
              token_in: 480,
              token_out: 175,
              context_usage_pct: 12.2,
              duration_ms: 980,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-17-agy-acp-happy-and-image') {
          this.hooks.setHarnessAuthState?.(hostId, 'agy', 'ready', true);
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = turnSeq;
          this.activeTurnHarness = 'agy';
          this.activeMutatingToolCallId = null;
          const imageHash = 'c'.repeat(64);
          const permInput = JSON.stringify({
            command: 'cargo test -p cc-adapters --test s17_agy_acp_adapter',
            cwd: '.',
          });
          this.approvalsById.set('appr-s17-acp-perm', {
            approvalId: 'appr-s17-acp-perm',
            hostId,
            taskId,
            toolName: 'Bash',
            inputJson: permInput,
            sessionTrustPrefix: 'cargo test',
            hibernated: false,
            status: 'pending',
            decidedBy: null,
          });
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: AGY_TRIPLE,
              prompt: '结合截图定位 AGY ACP 权限回调问题并验证单测',
              mentions: [],
              asset_hashes: [imageHash],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's17-ro-1',
              category: 'read_only',
              title: 'Read',
              summary: '读取 crates/cc-adapters/src/agy_acp.rs',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's17-ro-1',
              ok: true,
              duration_ms: 190,
              exit_code: null,
              output_truncated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_started',
              call_id: 's17-ro-2',
              category: 'read_only',
              title: 'Grep',
              summary: '检索 session/request_permission (crates/cc-adapters/src)',
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'tool_call_completed',
              call_id: 's17-ro-2',
              ok: true,
              duration_ms: 210,
              exit_code: null,
              output_truncated: false,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'approval_requested',
              approval_id: 'appr-s17-acp-perm',
              risk: 'medium',
              tool_name: 'Bash',
              input_json: permInput,
              supports_updated_input: false,
              session_trust_prefix: 'cargo test',
              hibernated: false,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-17-soft-preempt-wait-and-force') {
          this.hooks.setHarnessAuthState?.(hostId, 'agy', 'ready', true);
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = turnSeq;
          this.activeTurnHarness = 'agy';
          this.activeTurnThinkingOpen = true;
          this.activeMutatingToolCallId = null;
          this.gated = true;
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: AGY_TRIPLE,
              prompt: '使用 Antigravity ACP 分析流式改向与工具落定保护策略',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'thinking_delta',
              text: '1. 正在分析 AGY ACP 单飞 session/prompt 生命周期…\n2. 评估纯思考态即时 session/cancel 与变更型工具 10s 保护窗口…\n',
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-17-auth-expired-pty-relogin-resume') {
          this.hooks.setHarnessAuthState?.(hostId, 'agy', 'auth_required', true);
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = null;
          this.activeTurnHarness = 'agy';
          this.activeMutatingToolCallId = null;
          const originalPrompt = '使用 Antigravity ACP 补齐 SoftPreempt 端到端单测并验证覆盖率';
          const originalAssetHash = 'd'.repeat(64);
          this.suspendedTurnsByTask.set(taskId, {
            turnSeq,
            prompt: originalPrompt,
            mentions: [],
            assetHashes: [originalAssetHash],
            harness: 'agy',
            modelId: AGY_TRIPLE.modelId,
            reason: 'auth_expired',
          });
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: AGY_TRIPLE,
              prompt: originalPrompt,
              mentions: [],
              asset_hashes: [originalAssetHash],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_failed',
              turn_seq: turnSeq,
              category: 'auth_expired',
              error: makeAppError(
                'HARNESS_AUTH_EXPIRED',
                `当前执行器订阅登录已过期，任务已安全挂起（${this.hooks.defaultHostAlias} · AGY）`,
                'open_host_doctor',
                '打开环境体检',
                this.hooks.defaultHostAlias,
                'agy',
              ),
              retryable: true,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-19-droid-slow-boot-and-four-harnesses') {
          this.hooks.setHarnessAuthState?.(hostId, 'claude', 'ready', true);
          this.hooks.setHarnessAuthState?.(hostId, 'agy', 'ready', true);
          this.hooks.setHarnessAuthState?.(hostId, 'codex', 'ready', true);
          this.hooks.setHarnessAuthState?.(hostId, 'droid', 'ready', true);
          this.droidColdBootDelayMs = 450;
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = turnSeq;
          this.activeTurnTaskId = taskId;
          this.activeTurnHarness = 'droid';
          this.activeTurnThinkingOpen = false;
          this.activeMutatingToolCallId = null;
          this.gated = Boolean(options?.gated);
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: DROID_TRIPLE,
              prompt: '使用 Factory Droid ACP 核验 15s 冷启动预算与非阻塞流式渲染',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
          ]);
          if (!this.gated) {
            this.schedule(this.droidColdBootDelayMs, () => {
              if (this.activeTurnSeq !== turnSeq) return;
              this.activeTurnThinkingOpen = true;
              this.emitSingle(hostId, taskId, {
                kind: 'thinking_delta',
                text: 'Factory Droid ACP 会话冷启动完成，开始流式输出…\n',
              });
            });
            this.schedule(this.droidColdBootDelayMs + 140, () => {
              if (this.activeTurnSeq !== turnSeq) return;
              this.finishActiveTurn(hostId, taskId, turnSeq, {
                includeCodeBlock: true,
                tps: 84.2,
              });
            });
          }
          return;
        }

        if (scenarioId === 'scenario-19-dual-channel-zero-handoff-switch') {
          this.hooks.setHarnessAuthState?.(hostId, 'droid', 'ready', true);
          this.hooks.setHarnessChannels?.(hostId, 'droid', [
            {
              harness: 'droid',
              channelId: 'default',
              displayName: '默认订阅 (default)',
              isDefault: true,
            },
            {
              harness: 'droid',
              channelId: 'sub-b',
              displayName: '备用订阅 (sub-b)',
              isDefault: false,
            },
          ]);
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = null;
          this.activeTurnHarness = 'droid';
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: DROID_TRIPLE,
              prompt: '验证同执行器双订阅 Channel 池独立配额与池内零交接直切',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'droid',
              channel_id: 'default',
              usage_pct: 76.0,
              health: 'healthy',
              resets_at_ms: Date.now() + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text: '当前已在 `default` 订阅通道完成首轮执行，可在顶栏零交接直切至 `sub-b`。',
              tps: 82.4,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: turnSeq,
              token_in: 340,
              token_out: 118,
              context_usage_pct: 9.8,
              duration_ms: 520,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-19-droid-boot-timeout-and-codex-auth-recovery') {
          this.hooks.setHarnessAuthState?.(hostId, 'codex', 'auth_required', true);
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          this.activeTurnSeq = null;
          this.activeTurnHarness = 'codex';
          this.activeMutatingToolCallId = null;
          const originalPrompt = '使用 Codex gpt-6.2-sol 核验登录过期后 PTY 重登原位恢复';
          this.suspendedTurnsByTask.set(taskId, {
            turnSeq,
            prompt: originalPrompt,
            mentions: [],
            assetHashes: [],
            harness: 'codex',
            modelId: CODEX_TRIPLE.modelId,
            reason: 'auth_expired',
          });
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: CODEX_TRIPLE,
              prompt: originalPrompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_failed',
              turn_seq: turnSeq,
              category: 'auth_expired',
              error: makeAppError(
                'HARNESS_AUTH_EXPIRED',
                `当前执行器订阅登录已过期，任务已安全挂起（${this.hooks.defaultHostAlias} · Codex）`,
                'open_host_doctor',
                '打开环境体检',
                this.hooks.defaultHostAlias,
                'codex',
              ),
              retryable: true,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-20-quota-tiers-and-shared-guard') {
          const now = Date.now();
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'claude',
              channel_id: 'default',
              usage_pct: 42,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'droid',
              channel_id: 'default',
              usage_pct: 28,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
          ]);
          const t1 = window.setTimeout(() => {
            this.hooks.emitEvents(hostId, [
              this.makeEnvelope(hostId, taskId, {
                kind: 'quota_updated',
                harness: 'claude',
                channel_id: 'default',
                usage_pct: 85,
                health: 'warning',
                resets_at_ms: Date.now() + 2_400_000,
              }),
            ]);
          }, options?.gated ? 260 : 80);
          const t2 = window.setTimeout(() => {
            this.hooks.emitEvents(hostId, [
              this.makeEnvelope(hostId, taskId, {
                kind: 'quota_updated',
                harness: 'claude',
                channel_id: 'default',
                usage_pct: 100,
                health: 'exhausted',
                resets_at_ms: Date.now() + 1_800_000,
              }),
            ]);
          }, options?.gated ? 640 : 180);
          this.activeTimers.push(t1, t2);
          return;
        }

        if (scenarioId === 'scenario-20-false-rate-limit-zero-switch') {
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          const prompt = '验证上游 503 与代理瞬时抖动仅退避重试、0 假限流误切换';
          this.activeTurnSeq = turnSeq;
          this.activeTurnHarness = 'claude';
          const triple: ExecutorTriple = {
            harness: 'claude',
            modelId: 'claude-opus-5-5',
            effort: 'high',
          };
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple,
              prompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'task_status_changed',
              status: 'running',
              reason: '网络瞬时波动，正在原位退避重试（第 1/2 次）…',
            }),
          ]);
          if (!options?.gated) {
            const tDone = window.setTimeout(() => {
              this.activeTurnSeq = null;
              this.hooks.emitEvents(hostId, [
                this.makeEnvelope(hostId, taskId, {
                  kind: 'message_completed',
                  full_text:
                    '上游 HTTP 503 瞬时抖动经第 1/2 次指数退避重试后已自动恢复，零 `RATE_LIMIT_EXHAUSTED` 告警、零执行器误切换。',
                  tps: 86.4,
                }),
                this.makeEnvelope(hostId, taskId, {
                  kind: 'turn_completed',
                  turn_seq: turnSeq,
                  token_in: 310,
                  token_out: 112,
                  context_usage_pct: 9.1,
                  duration_ms: 1420,
                }),
              ]);
            }, 220);
            this.activeTimers.push(tDone);
          }
          return;
        }

        if (scenarioId === 'scenario-20-three-tier-resolution-and-settings') {
          const now = Date.now();
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          const prompt = '继续推进 opus-5.5 架构优化并补齐验证测试';
          const claudeOpus: ExecutorTriple = {
            harness: 'claude',
            modelId: 'claude-opus-5-5',
            effort: 'high',
          };
          this.activeTurnSeq = null;
          this.activeTurnHarness = 'claude';
          this.suspendedTurnsByTask.set(taskId, {
            turnSeq,
            prompt,
            mentions: [],
            assetHashes: [],
            harness: 'claude',
            modelId: 'claude-opus-5-5',
            reason: 'auth_expired',
          });
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'claude',
              channel_id: 'default',
              usage_pct: 100,
              health: 'exhausted',
              resets_at_ms: now + 1_120_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'droid',
              channel_id: 'default',
              usage_pct: 74,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'agy',
              channel_id: 'default',
              usage_pct: 16,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'codex',
              channel_id: 'default',
              usage_pct: 29,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: claudeOpus,
              prompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_failed',
              turn_seq: turnSeq,
              category: 'rate_limit_exhausted',
              error: makeAppError(
                'RATE_LIMIT_EXHAUSTED',
                `当前执行器订阅配额已耗尽，任务已安全挂起（${this.hooks.defaultHostAlias} · Claude）`,
                'open_host_doctor',
                '打开环境体检',
                this.hooks.defaultHostAlias,
                'claude',
              ),
              retryable: false,
            }),
          ]);
          return;
        }

        if (scenarioId === 'scenario-21-gas02-opus-handoff-and-switchback') {
          const now = Date.now();
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          const prompt = '实现 GAS-02 Opus 5.5 限流无损热切与安全点自动回切';
          const claudeOpus: ExecutorTriple = {
            harness: 'claude',
            modelId: 'claude-opus-5-5',
            effort: 'high',
          };
          this.activeTurnSeq = null;
          this.activeTurnHarness = 'claude';
          this.suspendedTurnsByTask.set(taskId, {
            turnSeq,
            prompt,
            mentions: [],
            assetHashes: [],
            harness: 'claude',
            modelId: 'claude-opus-5-5',
            reason: 'auth_expired',
          });
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'claude',
              channel_id: 'default',
              usage_pct: 100,
              health: 'exhausted',
              resets_at_ms: now + 900_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'agy',
              channel_id: 'default',
              usage_pct: 18,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'droid',
              channel_id: 'default',
              usage_pct: 62,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'codex',
              channel_id: 'default',
              usage_pct: 24,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple: claudeOpus,
              prompt,
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_failed',
              turn_seq: turnSeq,
              category: 'rate_limit_exhausted',
              error: makeAppError(
                'RATE_LIMIT_EXHAUSTED',
                `当前执行器订阅配额已耗尽，任务已安全挂起（${this.hooks.defaultHostAlias} · Claude）`,
                'open_host_doctor',
                '打开环境体检',
                this.hooks.defaultHostAlias,
                'claude',
              ),
              retryable: false,
            }),
          ]);
          return;
        }

        if (
          scenarioId === 'scenario-21-multi-hop-lineage-and-slash-handoff' ||
          scenarioId === 'scenario-21-handoff-failure-rollback'
        ) {
          const now = Date.now();
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          const triple = this.hooks.getTaskTriple?.(hostId, taskId) ?? {
            harness: 'codex',
            modelId: 'gpt-6.2-sol',
            effort: 'xhigh',
          };
          this.activeTurnSeq = null;
          this.activeTurnHarness = triple.harness;
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'claude',
              channel_id: 'default',
              usage_pct: 22,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'agy',
              channel_id: 'default',
              usage_pct: 16,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'codex',
              channel_id: 'default',
              usage_pct: 30,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'quota_updated',
              harness: 'droid',
              channel_id: 'default',
              usage_pct: 40,
              health: 'healthy',
              resets_at_ms: now + 3_600_000,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple,
              prompt: '验证工作区脏文件 BLAKE3 预检与跨跳 Lineage Bridge 传承',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text: '已在当前隔离 Worktree 完成阶段实现，可随时通过 `/handoff` 或顶栏热切至其他执行器继续。',
              tps: 84.2,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: turnSeq,
              token_in: 412,
              token_out: 186,
              context_usage_pct: 21.4,
              duration_ms: 820,
            }),
          ]);
          return;
        }

        if (
          scenarioId === 'scenario-23-gas01-offline-goal-ratchet-and-rotation' ||
          scenarioId === 'scenario-23-ratchet-tamper-and-stall-breaker' ||
          scenarioId === 'scenario-23-six-controls-and-offline-queue'
        ) {
          this.turnSeq += 1;
          const turnSeq = this.turnSeq;
          const triple = this.hooks.getTaskTriple?.(hostId, taskId) ?? {
            harness: 'claude',
            modelId: 'claude-opus-5-5',
            effort: 'high',
          };
          this.activeTurnSeq = null;
          this.activeTurnHarness = triple.harness;
          this.hooks.emitEvents(hostId, [
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_started',
              turn_seq: turnSeq,
              role: 'implementer',
              triple,
              prompt: '验证 Goal Mode 2.0 自主闭环、棘轮锁与宿主机独立 Verify Gate',
              mentions: [],
              asset_hashes: [],
              missing_mentions: [],
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'message_completed',
              full_text:
                '当前本地宿主机已就绪（离线 / 局域网纯本地闭环模式），输入 `/goal` 或点击顶栏 `[Goal 2.0]` 即可配置自主验收契约。',
              tps: 90.4,
            }),
            this.makeEnvelope(hostId, taskId, {
              kind: 'turn_completed',
              turn_seq: turnSeq,
              token_in: 240,
              token_out: 96,
              context_usage_pct: 14.0,
              duration_ms: 420,
            }),
          ]);
          return;
        }
      },

      advanceS11ToolScenario: (taskId?: string) => {
        if (this.activeTurnSeq === null) return;
        this.emitS11ReadonlyTail(
          this.hooks.defaultHostId,
          taskId || this.hooks.defaultTaskId,
          this.activeTurnSeq,
        );
      },

      triggerClaudeAuthExpired: (
        prompt = '请执行 Claude Code 订阅鉴权过期恢复演练',
        taskId?: string,
      ) => {
        this.hooks.ensureDefaultHostOnline();
        this.clearActiveTimers();
        this.turnSeq += 1;
        const turnSeq = this.turnSeq;
        this.activeTurnSeq = null;
        this.activeTurnPrompt = prompt;
        const hostId = this.hooks.defaultHostId;
        const targetTask = taskId || this.hooks.defaultTaskId;
        const batch: EventEnvelope[] = [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_started',
            turn_seq: turnSeq,
            role: 'implementer',
            triple: CLAUDE_TRIPLE,
            prompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_failed',
            turn_seq: turnSeq,
            category: 'auth_expired',
            error: makeAppError(
              'HARNESS_AUTH_EXPIRED',
              `Claude Code 订阅登录已过期，请在本机重新登录（${this.hooks.defaultHostAlias} · Claude）`,
              'open_host_doctor',
              '打开环境体检',
              this.hooks.defaultHostAlias,
              'claude',
            ),
            retryable: true,
          }),
        ];
        this.hooks.emitEvents(hostId, batch);
      },

      setStreamMode: (opts: StreamFixtureModeOptions) => {
        if (opts.gated !== undefined) this.gated = opts.gated;
        if (opts.failNextTurn !== undefined) this.failNextTurn = opts.failNextTurn;
        if (opts.slowHang !== undefined) this.slowHang = opts.slowHang;
        if (opts.backfillDelayMs !== undefined) this.backfillDelayMs = Math.max(0, opts.backfillDelayMs);
      },

      startThinkingStream: (
        prompt = '验证流式 5 行渐隐思考块、粘性追底锁与手动展开永久免疫',
        taskId?: string,
      ) => {
        this.hooks.ensureDefaultHostOnline();
        this.gated = true;
        this.startTurnExecution(
          this.hooks.defaultHostId,
          taskId ?? this.hooks.defaultTaskId,
          prompt,
          null,
        );
      },

      burstMessageDeltas: (count: number, taskId?: string) => {
        this.clearActiveTimers();
        const hostId = this.hooks.defaultHostId;
        const targetTaskId = taskId ?? this.activeTurnTaskId ?? this.hooks.defaultTaskId;
        for (let i = 1; i <= count; i += 1) {
          this.emitSingle(hostId, targetTaskId, {
            kind: 'message_delta',
            text: `高频流式输出增量 #${String(i).padStart(2, '0')} · 校验阅读位置纹丝不动。\n`,
          });
        }
      },

      completeActiveTurn: (opts?: { includeCodeBlock?: boolean; tps?: number; taskId?: string }) => {
        if (this.activeTurnSeq === null) return;
        this.finishActiveTurn(
          this.hooks.defaultHostId,
          opts?.taskId ?? this.activeTurnTaskId ?? this.hooks.defaultTaskId,
          this.activeTurnSeq,
          {
            includeCodeBlock: opts?.includeCodeBlock ?? true,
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

      simulateRemoteApprovalResolved: (
        approvalId: string,
        decision: ApprovalResolution = 'allow_once',
        decidedBy = 'Gordon 的 iPhone',
        updatedInputJson: string | null = null,
      ) => {
        const appr = this.approvalsById.get(approvalId);
        if (!appr || appr.status !== 'pending') return;
        appr.status = decision === 'reject' ? 'rejected' : 'approved';
        appr.decidedBy = decidedBy;
        this.emitSingle(appr.hostId, appr.taskId, {
          kind: 'approval_resolved',
          approval_id: appr.approvalId,
          decision,
          decided_by: decidedBy,
          updated_input_json: updatedInputJson,
        });
      },

      triggerOfflineApprovalAlreadyResolved: (
        approvalId: string,
        decidedBy = 'Gordon 的 iPhone',
        restoredDraft: string | null = null,
      ) => {
        this.hooks.ensureDefaultHostOnline();
        const appr = this.approvalsById.get(approvalId);
        if (appr && appr.status === 'pending') {
          appr.status = 'approved';
          appr.decidedBy = decidedBy;
          this.emitSingle(appr.hostId, appr.taskId, {
            kind: 'approval_resolved',
            approval_id: appr.approvalId,
            decision: 'allow_once',
            decided_by: decidedBy,
            updated_input_json: null,
          });
        }
        this.hooks.emitOfflineSkippedNotice(
          this.hooks.defaultHostId,
          restoredDraft ?? '',
          'approval_already_resolved',
        );
      },

      simulateWorkspaceDiffUpdated: (taskId?: string) => {
        const targetTask = taskId || this.hooks.defaultTaskId;
        const files = this.diffFilesByTask.get(targetTask) ?? [];
        const bumped = files.map((f, idx) =>
          idx === 0
            ? { ...f, additions: f.additions + 1, blake3Hex: 'f'.repeat(64) }
            : f,
        );
        this.diffFilesByTask.set(targetTask, bumped);
        this.emitSingle(this.hooks.defaultHostId, targetTask, {
          kind: 'workspace_diff_updated',
          changed_files: bumped,
        });
      },

      setExternalIdeMissing: (missing: boolean) => {
        this.simulateIdeMissing = missing;
      },

      setHostOffline: (offline: boolean) => {
        if (offline) {
          this.hooks.setDefaultHostOffline();
        } else {
          this.hooks.ensureDefaultHostOnline();
        }
      },

      startPtyFlood: (taskId?: string, durationMs = 3000) => {
        const targetTask = taskId || this.hooks.defaultTaskId;
        this.clearPtyFloodIntervals();
        const startedAt = Date.now();
        let tick = 0;
        const id = window.setInterval(() => {
          tick += 1;
          const elapsed = Date.now() - startedAt;
          const batchLines = Array.from(
            { length: 24 },
            (_, idx) =>
              `[60fps-flood #${String(tick).padStart(3, '0')}.${String(idx).padStart(2, '0')}] Compiling cc-adapters v0.1.0 (stream_kind=3 backpressure ok)\r\n`,
          ).join('');
          this.appendPtyOutput(targetTask, batchLines, {
            droppedBytes: tick % 3 === 0 ? 16_384 : 0,
            activeBackpressure: true,
          });
          if (elapsed >= durationMs) {
            window.clearInterval(id);
            this.ptyFloodIntervals = this.ptyFloodIntervals.filter((x) => x !== id);
            this.appendPtyOutput(
              targetTask,
              `\x1b[32m✓ 60fps flood complete (ticks=${tick})\x1b[0m\r\n` +
                `\x1b[32mcc-agent-rs\x1b[0m \x1b[36m(${targetTask})\x1b[0m % `,
              { droppedBytes: 0, activeBackpressure: false },
            );
          }
        }, 16);
        this.ptyFloodIntervals.push(id);
      },

      triggerConcurrentApprovalDuringPtyFlood: (taskId?: string) => {
        const hostId = this.hooks.defaultHostId;
        const targetTask = taskId || this.hooks.defaultTaskId;
        const apprId = 'appr-s15-during-flood';
        const inputJson = JSON.stringify({
          command: 'cargo test -p cc-adapters pty',
          cwd: '/Users/gordon/.cc-agent-rs/worktrees/proj-01/task-001',
        });
        this.approvalsById.set(apprId, {
          approvalId: apprId,
          hostId,
          taskId: targetTask,
          toolName: 'Bash',
          inputJson,
          sessionTrustPrefix: 'cargo test',
          hibernated: false,
          status: 'pending',
          decidedBy: null,
        });
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'approval_requested',
            approval_id: apprId,
            risk: 'medium',
            tool_name: 'Bash',
            input_json: inputJson,
            supports_updated_input: true,
            session_trust_prefix: 'cargo test',
            hibernated: false,
          }),
        ]);
      },

      simulatePtyExit: (exitCode: number | null, taskId?: string) => {
        const targetTask = taskId || this.hooks.defaultTaskId;
        this.emitPtyExit(targetTask, exitCode);
      },

      simulatePtySharedClientCount: (count: number, taskId?: string) => {
        const targetTask = taskId || this.hooks.defaultTaskId;
        const sess = this.ptySessionsByTask.get(targetTask);
        if (!sess) return;
        sess.sharedClientCount = Math.max(1, count);
        for (const sub of sess.subscribers) {
          sub.onControl?.({ type: 'shared_clients', count: sess.sharedClientCount });
        }
      },

      setNextPtySpawnFail: (fail: boolean) => {
        this.failNextPtySpawn = fail;
      },

      setPtyStartLatencyMs: (ms: number) => {
        this.ptyStartLatencyMs = Math.max(0, ms);
      },

      setFailNextExternalUrlOpen: (fail: boolean) => {
        this.failNextExternalUrlOpen = fail;
      },

      setExternalDriftFiles: (files: string[], taskId?: string) => {
        const targetTask = taskId || this.hooks.defaultTaskId;
        if (files.length === 0) {
          this.externalDriftByTask.delete(targetTask);
        } else {
          this.externalDriftByTask.set(targetTask, [...files]);
        }
      },

      setGhAuthAvailable: (available: boolean) => {
        this.ghAuthAvailable = available;
      },

      setNextMergeConflictFiles: (files: string[], taskId?: string) => {
        const targetTask = taskId || this.hooks.defaultTaskId;
        if (files.length === 0) {
          this.nextMergeConflictByTask.delete(targetTask);
        } else {
          this.nextMergeConflictByTask.set(targetTask, [...files]);
        }
      },

      setNextDisposalError: (code: 'GIT_AUTH_FAILED' | 'DISPOSAL_DEPLOY_FAILED' | null) => {
        this.nextDisposalError = code;
      },

      startAgyMutatingToolTurn: (
        taskId?: string,
        prompt = '运行全量工作区测试并验证变更型工具在途时的 SoftPreempt 等待条',
      ) => {
        const hostId = this.hooks.defaultHostId;
        const targetTask = taskId || this.hooks.defaultTaskId;
        this.clearActiveTimers();
        this.turnSeq += 1;
        const turnSeq = this.turnSeq;
        this.activeTurnSeq = turnSeq;
        this.activeTurnHarness = 'agy';
        this.activeTurnThinkingOpen = false;
        this.activeMutatingToolCallId = 's17-mutating-sh-1';
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_started',
            turn_seq: turnSeq,
            role: 'implementer',
            triple: AGY_TRIPLE,
            prompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'tool_call_started',
            call_id: 's17-mutating-sh-1',
            category: 'shell_exec',
            title: 'Bash',
            summary: 'cargo test --workspace --all-targets',
          }),
        ]);
      },

      completeActiveMutatingTool: (taskId?: string) => {
        if (!this.activeMutatingToolCallId || this.activeTurnSeq === null) return;
        const hostId = this.hooks.defaultHostId;
        const targetTask = taskId || this.hooks.defaultTaskId;
        const callId = this.activeMutatingToolCallId;
        const turnSeq = this.activeTurnSeq;
        this.activeMutatingToolCallId = null;
        this.activeTurnSeq = null;
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'tool_call_completed',
            call_id: callId,
            ok: true,
            duration_ms: 1200,
            exit_code: 0,
            output_truncated: false,
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'message_completed',
            full_text: '在途工具已自行落定，后续引导已自动接续完成。',
            tps: 80.2,
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_completed',
            turn_seq: turnSeq,
            token_in: 390,
            token_out: 140,
            context_usage_pct: 11.1,
            duration_ms: 1450,
          }),
        ]);
      },

      triggerAgyBootTimeout: (
        taskId?: string,
        prompt = '冷启动 Antigravity ACP 握手超时恢复演练',
      ) => {
        const hostId = this.hooks.defaultHostId;
        const targetTask = taskId || this.hooks.defaultTaskId;
        this.clearActiveTimers();
        this.turnSeq += 1;
        const turnSeq = this.turnSeq;
        this.activeTurnSeq = null;
        this.activeTurnHarness = 'agy';
        this.activeMutatingToolCallId = null;
        this.suspendedTurnsByTask.set(targetTask, {
          turnSeq,
          prompt,
          mentions: [],
          assetHashes: [],
          harness: 'agy',
          modelId: AGY_TRIPLE.modelId,
          reason: 'boot_timeout',
        });
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_started',
            turn_seq: turnSeq,
            role: 'implementer',
            triple: AGY_TRIPLE,
            prompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_failed',
            turn_seq: turnSeq,
            category: 'boot_timeout',
            error: makeAppError(
              'HARNESS_BOOT_TIMEOUT',
              '执行器启动超时，本地工作区未受影响',
              'retry_turn',
              '重试启动',
              this.hooks.defaultHostAlias,
              'agy',
            ),
            retryable: true,
          }),
        ]);
      },

      setDroidColdBootDelayMs: (ms: number) => {
        this.droidColdBootDelayMs = Math.max(0, ms);
      },

      triggerHarnessBootTimeout: (
        harness: HarnessKind,
        taskId?: string,
        prompt = '冷启动执行器握手超时恢复演练',
      ) => {
        const hostId = this.hooks.defaultHostId;
        const targetTask = taskId || this.hooks.defaultTaskId;
        this.clearActiveTimers();
        this.turnSeq += 1;
        const turnSeq = this.turnSeq;
        this.activeTurnSeq = null;
        this.activeTurnHarness = harness;
        this.activeMutatingToolCallId = null;
        const triple: ExecutorTriple =
          harness === 'droid'
            ? DROID_TRIPLE
            : harness === 'codex'
              ? CODEX_TRIPLE
              : harness === 'agy'
                ? AGY_TRIPLE
                : CLAUDE_TRIPLE;
        this.suspendedTurnsByTask.set(targetTask, {
          turnSeq,
          prompt,
          mentions: [],
          assetHashes: [],
          harness,
          modelId: triple.modelId,
          reason: 'boot_timeout',
        });
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_started',
            turn_seq: turnSeq,
            role: 'implementer',
            triple,
            prompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_failed',
            turn_seq: turnSeq,
            category: 'boot_timeout',
            error: makeAppError(
              'HARNESS_BOOT_TIMEOUT',
              harness === 'droid'
                ? '执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响'
                : '执行器启动超时，本地工作区未受影响',
              'retry_turn',
              '重试启动',
              this.hooks.defaultHostAlias,
              harness,
            ),
            retryable: true,
          }),
        ]);
      },

      triggerHarnessAuthExpired: (
        harness: HarnessKind,
        prompt = '执行器订阅登录过期恢复演练',
        taskId?: string,
      ) => {
        const hostId = this.hooks.defaultHostId;
        const targetTask = taskId || this.hooks.defaultTaskId;
        this.hooks.setHarnessAuthState?.(hostId, harness, 'auth_required', true);
        this.clearActiveTimers();
        this.turnSeq += 1;
        const turnSeq = this.turnSeq;
        this.activeTurnSeq = null;
        this.activeTurnHarness = harness;
        this.activeMutatingToolCallId = null;
        const triple: ExecutorTriple =
          harness === 'droid'
            ? DROID_TRIPLE
            : harness === 'codex'
              ? CODEX_TRIPLE
              : harness === 'agy'
                ? AGY_TRIPLE
                : CLAUDE_TRIPLE;
        const tag =
          harness === 'droid'
            ? 'Droid'
            : harness === 'codex'
              ? 'Codex'
              : harness === 'agy'
                ? 'AGY'
                : 'Claude';
        this.suspendedTurnsByTask.set(targetTask, {
          turnSeq,
          prompt,
          mentions: [],
          assetHashes: [],
          harness,
          modelId: triple.modelId,
          reason: 'auth_expired',
        });
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_started',
            turn_seq: turnSeq,
            role: 'implementer',
            triple,
            prompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_failed',
            turn_seq: turnSeq,
            category: 'auth_expired',
            error: makeAppError(
              'HARNESS_AUTH_EXPIRED',
              `当前执行器订阅登录已过期，任务已安全挂起（${this.hooks.defaultHostAlias} · ${tag}）`,
              'open_host_doctor',
              '打开环境体检',
              this.hooks.defaultHostAlias,
              harness,
            ),
            retryable: true,
          }),
        ]);
      },

      triggerRateLimitExhausted: (
        harness: HarnessKind,
        opts?: { taskId?: string; prompt?: string; channelId?: string; resetsInMs?: number | null },
      ) => {
        this.hooks.ensureDefaultHostOnline();
        this.clearActiveTimers();
        const hostId = this.hooks.defaultHostId;
        const targetTask = opts?.taskId || this.hooks.defaultTaskId;
        const channelId = opts?.channelId?.trim() || 'default';
        const prompt = opts?.prompt || '真实配额耗尽触发三级目标解析演练';
        const tag =
          harness === 'agy'
            ? 'AGY'
            : harness === 'codex'
              ? 'Codex'
              : harness === 'droid'
                ? 'Droid'
                : 'Claude';
        const triple: ExecutorTriple =
          harness === 'agy'
            ? { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' }
            : harness === 'codex'
              ? CODEX_TRIPLE
              : harness === 'droid'
                ? DROID_TRIPLE
                : { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' };
        this.turnSeq += 1;
        const turnSeq = this.turnSeq;
        this.activeTurnSeq = null;
        this.activeTurnHarness = harness;
        this.suspendedTurnsByTask.set(targetTask, {
          turnSeq,
          prompt,
          mentions: [],
          assetHashes: [],
          harness,
          modelId: triple.modelId,
          reason: 'auth_expired',
        });
        const resetsAtMs =
          opts?.resetsInMs === null ? null : Date.now() + (opts?.resetsInMs ?? 1_120_000);
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'quota_updated',
            harness,
            channel_id: channelId,
            usage_pct: 100,
            health: 'exhausted',
            resets_at_ms: resetsAtMs,
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_started',
            turn_seq: turnSeq,
            role: 'implementer',
            triple,
            prompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_failed',
            turn_seq: turnSeq,
            category: 'rate_limit_exhausted',
            error: makeAppError(
              'RATE_LIMIT_EXHAUSTED',
              `当前执行器订阅配额已耗尽，任务已安全挂起（${this.hooks.defaultHostAlias} · ${tag}）`,
              'open_host_doctor',
              '打开环境体检',
              this.hooks.defaultHostAlias,
              harness,
            ),
            retryable: false,
          }),
        ]);
      },

      triggerTransientNetworkRetry: (opts?: {
        taskId?: string;
        prompt?: string;
        recoverAfterRetry?: boolean;
      }) => {
        this.hooks.ensureDefaultHostOnline();
        this.clearActiveTimers();
        const hostId = this.hooks.defaultHostId;
        const targetTask = opts?.taskId || this.hooks.defaultTaskId;
        const prompt = opts?.prompt || '瞬时网络抖动原位退避重试演练';
        this.turnSeq += 1;
        const turnSeq = this.turnSeq;
        this.activeTurnSeq = turnSeq;
        this.activeTurnHarness = 'claude';
        this.hooks.emitEvents(hostId, [
          this.makeEnvelope(hostId, targetTask, {
            kind: 'turn_started',
            turn_seq: turnSeq,
            role: 'implementer',
            triple: CLAUDE_TRIPLE,
            prompt,
            mentions: [],
            asset_hashes: [],
            missing_mentions: [],
          }),
          this.makeEnvelope(hostId, targetTask, {
            kind: 'task_status_changed',
            status: 'running',
            reason: '网络瞬时波动，正在原位退避重试（第 1/2 次）…',
          }),
        ]);
        if (opts?.recoverAfterRetry) {
          const t = window.setTimeout(() => {
            this.activeTurnSeq = null;
            this.hooks.emitEvents(hostId, [
              this.makeEnvelope(hostId, targetTask, {
                kind: 'message_completed',
                full_text: '瞬时网络波动已自动退避重试恢复，未触发限流切流。',
                tps: 84.0,
              }),
              this.makeEnvelope(hostId, targetTask, {
                kind: 'turn_completed',
                turn_seq: turnSeq,
                token_in: 220,
                token_out: 80,
                context_usage_pct: 8.2,
                duration_ms: 950,
              }),
            ]);
          }, 180);
          this.activeTimers.push(t);
        }
      },

      getStats: (): StreamFixtureStats => ({
        sentTurnCount: this.sentTurnCount,
        steeredCount: this.steeredCount,
        interruptCount: this.interruptCount,
        resetSessionCount: this.resetSessionCount,
        backfillCallCount: this.backfillCallCount,
        lastPrompt: this.lastPrompt,
        lastMentions: [...this.lastMentions],
        lastAssetHashes: [...this.lastAssetHashes],
        openedIdeRequests: [...this.openedIdeRequests],
        openedExternalUrls: [...this.openedExternalUrls],
        ptyOpenCount: this.ptyOpenCount,
        ptyCloseProcessCount: this.ptyCloseProcessCount,
        ptyResizeEvents: [...this.ptyResizeEvents],
        ptyWrittenTexts: [...this.ptyWrittenTexts],
        ptyPausedEvents: [...this.ptyPausedEvents],
        forcePreemptCount: this.forcePreemptCount,
        resumedTurnCount: this.resumedTurnCount,
      }),

      resetStream: () => {
        this.reset();
      },
    };
  }

  private emitS11ReadonlyTail(hostId: string, taskId: string, turnSeq: number): void {
    const tail: EventEnvelope[] = [
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_completed',
        call_id: 's11-ro-3',
        ok: true,
        duration_ms: 190,
        exit_code: null,
        output_truncated: false,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_started',
        call_id: 's11-ro-4',
        category: 'read_only',
        title: 'Read',
        summary: '读取 crates/cc-adapters/src/process_guard.rs',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_completed',
        call_id: 's11-ro-4',
        ok: true,
        duration_ms: 260,
        exit_code: null,
        output_truncated: false,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_started',
        call_id: 's11-ro-5',
        category: 'read_only',
        title: 'LS',
        summary: '列出 crates/cc-engine/src',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_completed',
        call_id: 's11-ro-5',
        ok: true,
        duration_ms: 150,
        exit_code: null,
        output_truncated: false,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_started',
        call_id: 's11-edit-1',
        category: 'file_edit',
        title: 'Edit',
        summary: 'crates/cc-adapters/src/claude.rs',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_output_delta',
        call_id: 's11-edit-1',
        chunk: '已新增 BoundedLineReader (4 MiB 上限) 与 CommandSafetyGuard 硬护栏检查。',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'file_edited',
        rel_path: 'crates/cc-adapters/src/claude.rs',
        additions: 48,
        deletions: 6,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_completed',
        call_id: 's11-edit-1',
        ok: true,
        duration_ms: 340,
        exit_code: null,
        output_truncated: false,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_started',
        call_id: 's11-ro-6',
        category: 'read_only',
        title: 'Read',
        summary: '读取 crates/cc-engine/src/stream_pump.rs',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_completed',
        call_id: 's11-ro-6',
        ok: true,
        duration_ms: 210,
        exit_code: null,
        output_truncated: false,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_started',
        call_id: 's11-ro-7',
        category: 'read_only',
        title: 'Grep',
        summary: '搜索 external_thread_id (crates/cc-db/src)',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_completed',
        call_id: 's11-ro-7',
        ok: true,
        duration_ms: 190,
        exit_code: null,
        output_truncated: false,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_started',
        call_id: 's11-sh-ok',
        category: 'shell_exec',
        title: 'Bash',
        summary: 'cargo test -p cc-adapters',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_output_delta',
        call_id: 's11-sh-ok',
        chunk: 'running 22 tests\ntest result: ok. 22 passed; 0 failed; 0 ignored\n',
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'tool_call_completed',
        call_id: 's11-sh-ok',
        ok: true,
        duration_ms: 2400,
        exit_code: 0,
        output_truncated: false,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'message_completed',
        full_text:
          '已完成 `ClaudeAdapter` 实现与全量回归：连续只读探索按严格相邻分段归并（5 处 → 文件修改 → 2 处），单测 `exit 0` 通过。',
        tps: 71.4,
      }),
      this.makeEnvelope(hostId, taskId, {
        kind: 'turn_completed',
        turn_seq: turnSeq,
        token_in: 780,
        token_out: 290,
        context_usage_pct: 16.8,
        duration_ms: 4240,
      }),
    ];
    this.activeTurnSeq = null;
    this.hooks.emitEvents(hostId, tail);
  }

  public reset(): void {
    this.clearActiveTimers();
    this.eventSeq = 100;
    this.turnSeq = 0;
    this.activeTurnSeq = null;
    this.activeTurnThinkingOpen = false;
    this.activeTurnPrompt = '';
    this.activeTurnHarness = 'claude';
    this.activeMutatingToolCallId = null;
    this.forcePreemptCount = 0;
    this.resumedTurnCount = 0;
    this.suspendedTurnsByTask.clear();
    this.gated = false;
    this.failNextTurn = false;
    this.slowHang = false;
    this.backfillDelayMs = 40;
    this.sentTurnCount = 0;
    this.steeredCount = 0;
    this.interruptCount = 0;
    this.resetSessionCount = 0;
    this.backfillCallCount = 0;
    this.lastPrompt = null;
    this.lastMentions = [];
    this.lastAssetHashes = [];
    this.historyByTask.clear();
    this.approvalsById.clear();
    this.trustRulesByTask.clear();
    this.trustRuleCounter = 1;
    this.diffFilesByTask.clear();
    this.diffCommentsByTask.clear();
    this.diffCustomDocByTaskFile.clear();
    this.diffCommentCounter = 1;
    this.simulateIdeMissing = false;
    this.openedIdeRequests = [];
    this.clearPtyFloodIntervals();
    this.ptySessionsByTask.clear();
    this.ptyStartLatencyMs = 20;
    this.failNextPtySpawn = false;
    this.failNextExternalUrlOpen = false;
    this.openedExternalUrls = [];
    this.ptyOpenCount = 0;
    this.ptyCloseProcessCount = 0;
    this.ptyResizeEvents = [];
    this.ptyWrittenTexts = [];
    this.ptyPausedEvents = [];
    this.checkpointsByTask.clear();
    this.externalDriftByTask.clear();
    this.ghAuthAvailable = true;
    this.nextMergeConflictByTask.clear();
    this.nextDisposalError = null;
  }
}
