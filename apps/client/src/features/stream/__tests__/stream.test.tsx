import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import type { StreamFixtureController } from '../../../bridge/fixture';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import type { EventEnvelope } from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { PairingWorkspaceView } from '../../pairing/PairingWorkspaceView';
import { MarkdownMessage } from '../MarkdownMessage';
import { parseInlineTokens, parseStreamMarkdown } from '../markdownParser';
import {
  applyLiveEventBatch,
  createEmptyStreamState,
  prependBackfillEvents,
  toggleThinkingBlock,
} from '../streamReducer';

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

function getStreamFixture(): StreamFixtureController {
  const ctrl = (window as unknown as { __CC_STREAM_FIXTURE__?: StreamFixtureController })
    .__CC_STREAM_FIXTURE__;
  if (!ctrl) throw new Error('missing __CC_STREAM_FIXTURE__');
  return ctrl;
}

function makeEnv(seq: number, event: EventEnvelope['event'], tsMs = 1_760_000_000_000 + seq * 100): EventEnvelope {
  return {
    hostId: 'host-mac-studio-01',
    eventSeq: seq,
    projectId: 'proj-1',
    taskId: 'task-default',
    sessionId: 'sess-1',
    tsMs,
    causalityCmdId: null,
    event,
  };
}

describe('S-06 Markdown Parser & Stream Reducer', () => {
  it('parses headings, inline code, lists, and both closed and streaming unclosed code fences', () => {
    const md = [
      '## 架构校验',
      '使用 `ChaCha20-Poly1305` 与 **36B 路由头**。',
      '',
      '- 项目一',
      '- 项目二',
      '',
      '```rust',
      'fn sticky(dist: f64) -> bool { dist < 32.0 }',
      '```',
      '',
      '```ts',
      'const streamingInFlight = true;',
    ].join('\n');

    const segments = parseStreamMarkdown(md);
    expect(segments.map((s) => s.type)).toEqual([
      'heading',
      'paragraph',
      'list',
      'code_block',
      'code_block',
    ]);
    const closedBlock = segments[3];
    const openBlock = segments[4];
    expect(closedBlock && closedBlock.type === 'code_block' && closedBlock.closed).toBe(true);
    expect(openBlock && openBlock.type === 'code_block' && openBlock.closed).toBe(false);
  });

  it('v2.1: parses GFM tables, blockquotes, checklists, h4, hr, italic/strike, and safe vs neutralized links', () => {
    const md = [
      '#### 四级子标题 *斜体* ~~删除~~',
      '> 重要提示：严禁绕过 `Layer-0` 护栏。',
      '',
      '---',
      '',
      '| 模块 | 状态 | 耗时 |',
      '| :--- | :---: | ---: |',
      '| `cc-db` | **通过** | 12ms |',
      '| `cc-ui` | [文档](https://example.com/docs) | [恶意](javascript:alert(1)) |',
      '',
      '- [x] 完成侧边栏四级层次',
      '- [ ] 补充视觉回归截图',
    ].join('\n');

    const segments = parseStreamMarkdown(md);
    // Regression guard: spaced math/globs like `2 * 3 * 4` must not become italic `<em>`
    const mathTokens = parseInlineTokens('表达式 2 * 3 * 4 与 *斜体* 以及 *x*');
    expect(mathTokens.some((t) => t.type === 'em' && t.value.includes('3'))).toBe(false);
    expect(mathTokens.filter((t) => t.type === 'em').map((t) => t.value)).toEqual(['斜体', 'x']);

    // Multi-block turn follow-up answer (`showHeader={false}`) still provides 1-click copy,
    // and turn header (`showHeader={true}`) copies full-turn `copyText` override (`MS-02`).
    const writeTextSpy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: writeTextSpy },
      configurable: true,
    });
    render(
      <MarkdownMessage
        block={{
          kind: 'assistant_message',
          id: 'msg-preamble',
          eventSeq: 1,
          turnSeq: 1,
          text: '先读取核心源码…',
          streaming: false,
          tps: null,
          startedAtMs: 1_760_000_000_000,
        }}
        harness="claude"
        modelId="claude-sonnet-4-6"
        showHeader={true}
        copyText={'先读取核心源码…\n\n最终收口结论与验证数据'}
        copyStreaming={false}
      />,
    );
    fireEvent.click(screen.getByTestId('stream-assistant-copy-btn'));
    expect(writeTextSpy).toHaveBeenCalledWith('先读取核心源码…\n\n最终收口结论与验证数据');
    cleanup();

    render(
      <MarkdownMessage
        block={{
          kind: 'assistant_message',
          id: 'msg-final',
          eventSeq: 2,
          turnSeq: 1,
          text: '最终收口结论与验证数据',
          streaming: false,
          tps: 88.4,
          startedAtMs: 1_760_000_000_000,
        }}
        harness="claude"
        modelId="claude-sonnet-4-6"
        showHeader={false}
      />,
    );
    const followUpCopyBtn = screen.getByTestId('stream-assistant-copy-btn');
    expect(followUpCopyBtn.textContent).toContain('复制');
    fireEvent.click(followUpCopyBtn);
    expect(writeTextSpy).toHaveBeenLastCalledWith('最终收口结论与验证数据');
    cleanup();
    expect(segments.map((s) => s.type)).toEqual([
      'heading',
      'blockquote',
      'hr',
      'table',
      'list',
    ]);

    const h4 = segments[0];
    expect(h4?.type === 'heading' && h4.level).toBe(4);
    expect(h4?.type === 'heading' && h4.tokens.some((t) => t.type === 'em' && t.value === '斜体')).toBe(true);
    expect(h4?.type === 'heading' && h4.tokens.some((t) => t.type === 'del' && t.value === '删除')).toBe(true);

    const tbl = segments[3];
    expect(tbl?.type).toBe('table');
    if (tbl?.type === 'table') {
      expect(tbl.alignments).toEqual(['left', 'center', 'right']);
      expect(tbl.rows.length).toBe(2);
      const safeLinkCell = tbl.rows[1]?.[1] ?? [];
      expect(safeLinkCell.some((t) => t.type === 'link' && t.href === 'https://example.com/docs')).toBe(true);
      const xssCell = tbl.rows[1]?.[2] ?? [];
      expect(xssCell.some((t) => t.type === 'link')).toBe(false);
    }

    const list = segments[4];
    expect(list?.type === 'list' && list.checks).toEqual([true, false]);
  });

  it('auto-collapses thinking block on completion UNLESS userToggled = true (Q3 permanent immunity)', () => {
    let state = createEmptyStreamState();
    state = applyLiveEventBatch(
      state,
      [
        makeEnv(1, {
          kind: 'turn_started',
          turn_seq: 1,
          role: 'implementer',
          triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          prompt: '验证思考块折叠策略',
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
        }),
        makeEnv(2, { kind: 'thinking_delta', text: '行 1\n行 2\n行 3\n' }),
      ],
      'MacBook-Pro-M4',
    );

    const thinkingAuto = state.blocks.find((b) => b.kind === 'thinking');
    expect(thinkingAuto).toBeTruthy();

    // Case A: never manually toggled -> ThinkingCompleted auto-collapses it
    const autoDone = applyLiveEventBatch(
      state,
      [makeEnv(3, { kind: 'thinking_completed', summary_lines: 18, duration_ms: 3200 })],
      'MacBook-Pro-M4',
    );
    const collapsed = autoDone.blocks.find((b) => b.kind === 'thinking');
    expect(collapsed?.kind === 'thinking' && collapsed.completed).toBe(true);
    expect(collapsed?.kind === 'thinking' && collapsed.expanded).toBe(false);
    expect(collapsed?.kind === 'thinking' && collapsed.userToggled).toBe(false);

    // Case B: user manually expands mid-thinking -> userToggled = true -> stays expanded forever!
    const manuallyExpanded = toggleThinkingBlock(state, thinkingAuto!.id);
    const afterComplete = applyLiveEventBatch(
      manuallyExpanded,
      [
        makeEnv(3, { kind: 'thinking_completed', summary_lines: 18, duration_ms: 3200 }),
        makeEnv(4, {
          kind: 'turn_completed',
          turn_seq: 1,
          token_in: 100,
          token_out: 50,
          context_usage_pct: 10,
          duration_ms: 4000,
        }),
      ],
      'MacBook-Pro-M4',
    );
    const stillExpanded = afterComplete.blocks.find((b) => b.kind === 'thinking');
    expect(stillExpanded?.kind === 'thinking' && stillExpanded.userToggled).toBe(true);
    expect(stillExpanded?.kind === 'thinking' && stillExpanded.expanded).toBe(true);
  });

  it('prepends descending cc-db backfill batches in chronological order without touching actionSeq', () => {
    let state = applyLiveEventBatch(
      createEmptyStreamState(),
      [
        makeEnv(201, {
          kind: 'turn_started',
          turn_seq: 101,
          role: 'implementer',
          triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          prompt: '最新指令',
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
        }),
      ],
      'MacBook-Pro-M4',
    );
    const actionBefore = state.actionSeq;
    expect(state.earliestEventSeq).toBe(201);

    // Simulate descending SQLite fetchEventsBefore rows (200, 199)
    state = prependBackfillEvents(
      state,
      [
        makeEnv(200, { kind: 'message_completed', full_text: '较早回复', tps: 65.0 }),
        makeEnv(199, {
          kind: 'turn_started',
          turn_seq: 100,
          role: 'implementer',
          triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          prompt: '较早指令',
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
        }),
      ],
      'MacBook-Pro-M4',
    );
    expect(state.actionSeq).toBe(actionBefore);
    expect(state.earliestEventSeq).toBe(199);
    expect(state.blocks.map((b) => b.kind)).toEqual([
      'user_prompt',
      'assistant_message',
      'user_prompt',
    ]);

    // Backfilled turn_started + turn_failed preserves original prompt for retry/restore draft
    const withFailedBackfill = prependBackfillEvents(
      state,
      [
        makeEnv(198, {
          kind: 'turn_failed',
          turn_seq: 99,
          category: 'transient_network',
          error: {
            code: 'TURN_EXECUTION_FAILED',
            hostId: 'MacBook-Pro-M4',
            harness: 'codex',
            summary: '模拟网络波动',
            recovery: { kind: 'retry_turn', label: '重试本轮' },
          },
          retryable: true,
        }),
        makeEnv(197, {
          kind: 'turn_started',
          turn_seq: 99,
          role: 'implementer',
          triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
          prompt: '历史失败轮次的原始指令',
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
        }),
      ],
      'MacBook-Pro-M4',
    );
    const errBlock = withFailedBackfill.blocks.find((b) => b.kind === 'turn_error');
    expect(errBlock?.kind === 'turn_error' && errBlock.prompt).toBe('历史失败轮次的原始指令');
  });
});

describe('S-06 Engineering Stream UI: Q2 3-Tier Envelope, Dual IME Guard & Offline Recovery', () => {
  it('traverses 0-150ms silent lock -> 150ms-5s phase copy -> >5s escape hatch with verbatim draft restore', async () => {
    vi.useFakeTimers();
    const bridge = createFixtureBridge();
    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const streamCtrl = getStreamFixture();
    await act(async () => {
      streamCtrl.seedScenario('scenario-06-slow-5s-escape');
      await Promise.resolve();
    });

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    const submitBtn = screen.getByTestId('stream-composer-submit') as HTMLButtonElement;
    const draftText = '请验证 5 秒超时逃生舱与原草稿逐字无损保留 `cc-engine`';

    // Empty input starts guarded with reason `请输入指令内容`
    expect(submitBtn.disabled).toBe(true);
    expect(screen.getByText('请输入指令内容')).toBeTruthy();

    fireEvent.change(textarea, { target: { value: draftText } });
    fireEvent.click(submitBtn);

    // 0-150ms silent lock: zero spinner, draft preserved while unacknowledged
    act(() => {
      vi.advanceTimersByTime(80);
    });
    expect(screen.getByTestId('stream-composer').getAttribute('data-submission-phase')).toBe(
      'silent_lock',
    );
    expect(submitBtn.querySelector('[data-spinner="true"]')).toBeNull();
    expect(textarea.value).toBe(draftText);

    // 150ms-5s phase copy
    act(() => {
      vi.advanceTimersByTime(100);
    });
    expect(screen.getByTestId('stream-composer').getAttribute('data-submission-phase')).toBe(
      'phase_progress',
    );
    expect(screen.getByTestId('stream-composer').textContent).toContain('正在投递指令…');

    // > 5s dual escape hatch: submit button is genuinely disabled (`State 7`)
    act(() => {
      vi.advanceTimersByTime(4900);
    });
    expect(screen.getByTestId('stream-composer').getAttribute('data-submission-phase')).toBe(
      'stalled_escape',
    );
    expect(submitBtn.disabled).toBe(true);
    expect(screen.getByTestId('stream-composer-escape').textContent).toContain('响应较慢（已等待 5s）');
    expect(screen.getByTestId('composer-queue-offline')).toBeTruthy();
    expect(screen.getByTestId('composer-cancel-restore')).toBeTruthy();

    // Cancel & restore preserves verbatim draft
    fireEvent.click(screen.getByTestId('composer-cancel-restore'));
    expect(screen.getByTestId('stream-composer').getAttribute('data-submission-phase')).toBe('idle');
    expect(textarea.value).toBe(draftText);

    // Re-trigger >5s and click [转入离线密文信箱排队] -> genuinely enqueues via ClientBridge into OfflineMailbox!
    fireEvent.click(submitBtn);
    act(() => {
      vi.advanceTimersByTime(5100);
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId('composer-queue-offline'));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(textarea.value).toBe('');
    expect(screen.getByTestId('offline-queued-summary').textContent).toContain(
      '1 条指令已加密暂存信箱',
    );
  });

  it('keeps interrupt button spinner-free in 0-150ms and triggers reconnect recovery on 5s interrupt timeout', async () => {
    vi.useFakeTimers();
    const bridge = createFixtureBridge();
    const reconnectSpy = vi.spyOn(bridge, 'reconnectHostNow');
    const origSend = bridge.sendCommand.bind(bridge);
    vi.spyOn(bridge, 'sendCommand').mockImplementation((hostId, command, opts) => {
      if (command.type === 'interrupt_task') {
        return new Promise(() => {
          // Simulate hung interrupt confirmation
        });
      }
      return origSend(hostId, command, opts);
    });

    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const streamCtrl = getStreamFixture();
    await act(async () => {
      streamCtrl.seedScenario('scenario-06-scroll-lock-and-manual-toggle');
      streamCtrl.startThinkingStream('测试中断超时重连');
      await Promise.resolve();
    });

    const interruptBtn = screen.getByTestId('stream-composer-interrupt') as HTMLButtonElement;
    fireEvent.click(interruptBtn);

    // 0-150ms: immediate label change `正在中断…`, ZERO spinner element (Q2)
    act(() => {
      vi.advanceTimersByTime(80);
    });
    expect(interruptBtn.textContent).toContain('正在中断…');
    expect(interruptBtn.querySelector('[data-spinner="true"]')).toBeNull();

    // > 5s interrupt timeout -> surfaces reconnect ErrorBanner whose recovery button genuinely invokes reconnectHostNow
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    const actionErr = screen.getByTestId('stream-action-error-banner');
    expect(actionErr.textContent).toContain('中断任务响应超时');
    const callsBefore = reconnectSpy.mock.calls.length;
    await act(async () => {
      fireEvent.click(actionErr.querySelector('button') as HTMLButtonElement);
      await Promise.resolve();
    });
    expect(reconnectSpy.mock.calls.length).toBe(callsBefore + 1);
  });

  it('blocks Enter submission during Chinese IME composition and persists draft by hostId:taskId', async () => {
    const bridge = createFixtureBridge();
    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const streamCtrl = getStreamFixture();
    await act(async () => {
      streamCtrl.seedScenario('scenario-06-ime-and-draft-persistence');
      await Promise.resolve();
    });

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '中文输入法组字测试' } });
    fireEvent.compositionStart(textarea);
    fireEvent.keyDown(textarea, { key: 'Enter', keyCode: 229 });
    fireEvent.compositionEnd(textarea);

    expect(streamCtrl.getStats().sentTurnCount).toBe(0);
    expect(textarea.value).toBe('中文输入法组字测试');
    expect(localStorage.getItem('cc-agent-draft:host-mac-studio-01:task-default')).toBe(
      '中文输入法组字测试',
    );
  });
});
