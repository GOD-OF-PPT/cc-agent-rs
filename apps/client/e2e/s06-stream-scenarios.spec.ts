import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S01_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

interface Quadrant {
  name: string;
  key: 'desktop-dark' | 'desktop-light' | 'ios-dark' | 'ios-light';
  theme: 'dark' | 'light';
  viewport: { width: number; height: number };
  isMobile: boolean;
  hasTouch: boolean;
}

const QUADRANTS: readonly Quadrant[] = [
  {
    name: 'Desktop Dark (1440x900)',
    key: 'desktop-dark',
    theme: 'dark',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
  },
  {
    name: 'Desktop Light (1440x900)',
    key: 'desktop-light',
    theme: 'light',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
  },
  {
    name: 'iOS Dark (390x844)',
    key: 'ios-dark',
    theme: 'dark',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  },
  {
    name: 'iOS Light (390x844)',
    key: 'ios-light',
    theme: 'light',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  },
];

function attachErrorListeners(page: Page): string[] {
  const errors: string[] = [];
  page.on('console', (msg) => {
    if (msg.type() === 'error') errors.push(`console.error: ${msg.text()}`);
  });
  page.on('pageerror', (err) => {
    errors.push(`pageerror: ${err.message}`);
  });
  return errors;
}

async function assertZeroOverflow(page: Page) {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(hasOverflow).toBe(false);
}

async function assertMobileTouchTargets(page: Page) {
  const smallButtons = await page.evaluate(() => {
    const bad: Array<{ text: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 44 || rect.width < 44) {
        bad.push({
          text: (btn.textContent || btn.getAttribute('aria-label') || '').trim(),
          w: Math.round(rect.width),
          h: Math.round(rect.height),
        });
      }
    }
    return bad;
  });
  expect(smallButtons).toEqual([]);
}

async function assertZeroFutureStubControls(page: Page) {
  // S-07 (`环境体检与设置`) & S-08 (`添加项目`) are now live & 100% closed-loop; S-09+ controls remain strictly hidden (`CS-02`)
  const forbiddenTexts = ['新建任务', 'Diff 审阅', '终端 PTY', '全局看板'];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

test.describe('S-06 Production Zero-Fixture-Leak & Zero-Stub Gate (Q1 / CS-02)', () => {
  test('production preview never exposes S-06 fixture globals or future unimplemented controls', async ({
    browser,
  }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const errors = attachErrorListeners(page);

    await page.goto('http://127.0.0.1:4176/', { waitUntil: 'networkidle' });
    const leaked = await page.evaluate(
      () => '__CC_STREAM_FIXTURE__' in window || '__CC_PAIRING_FIXTURE__' in window,
    );
    expect(leaked).toBe(false);
    await expect(page.getByTestId('home-empty-state')).toBeVisible();
    await assertZeroFutureStubControls(page);
    await assertZeroOverflow(page);
    expect(errors).toEqual([]);
    await context.close();
  });
});

for (const quad of QUADRANTS) {
  test.describe(`S-06 Four-Quadrant Scenario Replay & Bubble-Less Stream: ${quad.name}`, () => {
    test('scenario-06-happy-stream + scenario-06-scroll-lock-and-manual-toggle + scenario-06-offline-mailbox-and-skip + @2x screenshots', async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: quad.viewport,
        deviceScaleFactor: 2,
        isMobile: quad.isMobile,
        hasTouch: quad.hasTouch,
      });
      const page = await context.newPage();
      const errors = attachErrorListeners(page);

      await page.addInitScript((initialTheme) => {
        localStorage.setItem('cc-agent-theme', initialTheme);
      }, quad.theme);

      await page.goto('/', { waitUntil: 'networkidle' });
      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });

      // ------------------------------------------------------------------
      // 1. scenario-06-happy-stream (Empty -> Thinking 5-line fade -> Steer -> Auto-collapse -> Code Copy + TPS -> Interrupt -> TurnFailed)
      // ------------------------------------------------------------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            seedScenario(id: string): void;
            setStreamMode(opts: { gated?: boolean }): void;
          };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-happy-stream');
        w.__CC_STREAM_FIXTURE__?.setStreamMode({ gated: true });
      });

      // State 1 (Empty) & State 7 (Guarded empty input)
      await expect(page.getByTestId('stream-empty-state')).toContainText('已连接 MacBook-Pro-M4');
      await expect(page.getByTestId('stream-empty-state')).toContainText(
        '在下方输入指令即可验证端到端加密流式对话。',
      );
      await expect(page.getByTestId('stream-composer-submit')).toBeDisabled();
      await expect(page.getByTestId('stream-composer')).toContainText('请输入指令内容');
      await expect(page.locator('a[href="mailto:gordonhu2025@gmail.com"]')).toBeVisible();
      await assertZeroFutureStubControls(page);
      await assertZeroOverflow(page);

      const textarea = page.getByTestId('stream-composer-textarea');
      if (quad.isMobile) {
        const fontSizePx = await textarea.evaluate((el) =>
          parseFloat(getComputedStyle(el).fontSize),
        );
        expect(fontSizePx).toBeGreaterThanOrEqual(16);
        await expect(textarea).not.toBeFocused();
        await assertMobileTouchTargets(page);
      }

      // Send Turn 1 -> Streaming 5-line fade ThinkingBlock + running Composer (插入引导 + 中断)
      await textarea.fill('验证无气泡结构化工程流、思考块折叠与实时 TPS 统计');
      await page.getByTestId('stream-composer-submit').click();

      await expect(page.getByTestId('stream-user-anchor')).toContainText(
        '验证无气泡结构化工程流、思考块折叠与实时 TPS 统计',
      );
      await expect(page.getByTestId('thinking-block')).toHaveAttribute(
        'data-thinking-state',
        'streaming',
      );
      await expect(page.getByTestId('thinking-preview-fade')).toBeVisible();
      await expect(page.getByTestId('stream-composer-submit')).toContainText('插入引导');
      await expect(page.getByTestId('stream-composer-interrupt')).toBeVisible();

      // Esc while running MUST NOT interrupt the running Agent (`S-06` §4.1)
      await textarea.focus();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('stream-composer-interrupt')).toBeVisible();

      // Mid-turn Steer (`插入引导`) -> immediate lightweight steer row
      await textarea.fill('同时展示粘性追底锁 Rust 判定函数');
      await page.getByTestId('stream-composer-submit').click();
      await expect(page.getByTestId('stream-steer-anchor')).toContainText('⚡ 已实时注入引导');
      await expect(page.getByTestId('stream-steer-anchor')).toContainText(
        '同时展示粘性追底锁 Rust 判定函数',
      );

      // Capture @2x Streaming screenshot (active 5-line thinking fade + steer + running Composer)
      await assertZeroOverflow(page);
      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
      }
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s06-streaming-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      // Complete Turn 1 -> ThinkingBlock auto-collapses to `思考了 3.2s · 18 行 ▸`, Rust code block + TPS rendered
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            completeActiveTurn(opts?: { includeCodeBlock?: boolean; tps?: number }): void;
          };
        };
        w.__CC_STREAM_FIXTURE__?.completeActiveTurn({ includeCodeBlock: true, tps: 74.6 });
      });

      await expect(page.getByTestId('thinking-block')).toHaveAttribute('data-expanded', 'false');
      await expect(page.getByTestId('thinking-toggle-btn')).toContainText('思考了 3.2s · 18 行 ▸');
      await expect(page.getByTestId('stream-code-block')).toBeVisible();
      await expect(page.getByTestId('stream-tps-value')).toHaveText('74.6 tok/s');
      await expect(page.getByTestId('stream-composer-submit')).toContainText('发送');

      // Code copy button toggles to `已复制` immediately (< 16ms) without horizontal page overflow
      const copyBtn = page.getByTestId('stream-code-copy-btn');
      await expect(copyBtn).toHaveText('复制代码');
      await copyBtn.click();
      await expect(copyBtn).toHaveText('已复制');
      await assertZeroOverflow(page);

      // Capture @2x Completed screenshot (auto-collapsed Thinking + Markdown/Rust code + TPS + idle Composer)
      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
      }
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s06-completed-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      // Interrupt test: start gated Turn 2 -> click red `中断` -> settles back to idle
      await textarea.fill('验证运行中点击中断按钮');
      await page.getByTestId('stream-composer-submit').click();
      await expect(page.getByTestId('stream-composer-interrupt')).toBeVisible();
      await page.getByTestId('stream-composer-interrupt').click();
      await expect(page.getByTestId('stream-composer-submit')).toContainText('发送');
      await expect(page.getByTestId('stream-composer-interrupt')).toHaveCount(0);

      // State 6 (`Error-Recoverable`): TurnFailed renders 3-element ErrorBanner that never auto-collapses
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { triggerTurnFailed(prompt?: string): void };
        };
        w.__CC_STREAM_FIXTURE__?.triggerTurnFailed('验证失败恢复原草稿指令');
      });
      const turnErr = page.getByTestId('stream-turn-error-banner');
      await expect(turnErr).toContainText('本次执行中断：模拟网络波动（MacBook-Pro-M4 · Mock）');
      await turnErr.getByRole('button', { name: '恢复草稿' }).click();
      await expect(textarea).toHaveValue('验证失败恢复原草稿指令');
      await textarea.fill('');

      // ------------------------------------------------------------------
      // 2. scenario-06-scroll-lock-and-manual-toggle + multi-device running sync
      // ------------------------------------------------------------------
      await page.goto('/', { waitUntil: 'networkidle' });
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            seedScenario(id: string): void;
            startThinkingStream(prompt?: string): void;
          };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-scroll-lock-and-manual-toggle');
        w.__CC_STREAM_FIXTURE__?.startThinkingStream('验证手动展开思考块免疫与 60 条高频流式增量锁位');
      });

      // Wait until thinking preview is visible, then manually expand (`userToggled = true`)
      await expect(page.getByTestId('thinking-preview-fade')).toBeVisible();
      await page.getByTestId('thinking-toggle-btn').click();
      await expect(page.getByTestId('thinking-block')).toHaveAttribute('data-user-toggled', 'true');
      await expect(page.getByTestId('thinking-block')).toHaveAttribute('data-expanded', 'true');
      await expect(page.getByTestId('thinking-full-body')).toBeVisible();

      // Burst initial content so viewport is scrollable, sync to bottom once (unread=0), then scroll up >= 32px
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { burstMessageDeltas(n: number): void };
        };
        w.__CC_STREAM_FIXTURE__?.burstMessageDeltas(24);
      });
      await page.waitForTimeout(80);

      const viewport = page.getByTestId('stream-vlist-viewport');
      await viewport.evaluate((el) => {
        el.scrollTop = el.scrollHeight;
        el.dispatchEvent(new Event('scroll'));
      });
      await page.waitForTimeout(60);
      await viewport.evaluate((el) => {
        el.scrollTop = 0;
        el.dispatchEvent(new Event('scroll'));
      });
      await page.waitForTimeout(80);

      // Burst 60 rapid MessageDelta events while scrolled up -> scrollTop stays 0 and unread pill shows exact 60
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { burstMessageDeltas(n: number): void };
        };
        w.__CC_STREAM_FIXTURE__?.burstMessageDeltas(60);
      });
      await page.waitForTimeout(100);

      const lockedTop = await viewport.evaluate((el) => el.scrollTop);
      expect(lockedTop).toBe(0);
      const jumpPill = page.getByTestId('stream-vlist-jump-bottom');
      await expect(jumpPill).toBeVisible();
      await expect(jumpPill).toContainText('↓ 回到最新输出 · 新增 60 条动作');

      // Complete turn -> manually toggled ThinkingBlock MUST STILL BE EXPANDED (`userToggled = true`)!
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { completeActiveTurn(): void };
        };
        w.__CC_STREAM_FIXTURE__?.completeActiveTurn();
      });
      await expect(page.getByTestId('thinking-block')).toHaveAttribute('data-thinking-state', 'completed');
      await expect(page.getByTestId('thinking-block')).toHaveAttribute('data-expanded', 'true');
      await expect(page.getByTestId('thinking-block')).toHaveAttribute('data-user-toggled', 'true');

      // Clicking jump pill scrolls smoothly back to bottom and clears pill
      await jumpPill.click();
      await expect(jumpPill).toHaveCount(0);

      // Multi-device live sync (`S-06` §4.2 row 3): remote device starts turn -> local client switches Composer to running
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { emitRemoteDeviceTurnStarted(p: string): void };
        };
        w.__CC_STREAM_FIXTURE__?.emitRemoteDeviceTurnStarted('桌面端刚发出的并发指令');
      });
      await expect(page.getByTestId('stream-composer-submit')).toContainText('插入引导');
      await expect(page.getByTestId('stream-composer-interrupt')).toBeVisible();

      // ------------------------------------------------------------------
      // 3. scenario-06-offline-mailbox-and-skip
      // ------------------------------------------------------------------
      await page.goto('/', { waitUntil: 'networkidle' });
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { seedScenario(id: string): void };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-offline-mailbox-and-skip');
      });

      const offlineTextarea = page.getByTestId('stream-composer-textarea');
      const offlinePrompt = '离线状态下提交的加密任务指令：检查重连同步';
      await offlineTextarea.fill(offlinePrompt);
      await page.getByTestId('stream-composer-submit').click();

      await expect(page.getByTestId('stream-user-anchor-offline')).toBeVisible();
      await expect(page.getByTestId('stream-offline-badge')).toHaveText('已入离线信箱');
      await expect(page.getByTestId('offline-queued-summary')).toContainText('1 条指令已加密暂存信箱');

      // Inline revoke removes offline anchor & restores exact prompt back into Composer
      await page.getByTestId('stream-offline-revoke-btn').click();
      await expect(page.getByTestId('stream-user-anchor-offline')).toHaveCount(0);
      await expect(offlineTextarea).toHaveValue(offlinePrompt);

      // Re-submit offline then simulate host reconnect with OfflineCommandSkipped (`turn_seq_stale`)
      await page.getByTestId('stream-composer-submit').click();
      await expect(page.getByTestId('stream-user-anchor-offline')).toBeVisible();
      await page.evaluate((draft) => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { triggerOfflineSkippedReconnect(d: string): void };
        };
        w.__CC_STREAM_FIXTURE__?.triggerOfflineSkippedReconnect(draft);
      }, offlinePrompt);
      await expect(page.getByTestId('offline-skipped-banner')).toBeVisible();
      await expect(page.getByTestId('stream-user-anchor-offline')).toHaveCount(0);
      await page.getByTestId('restore-skipped-draft-btn').click();
      await expect(offlineTextarea).toHaveValue(offlinePrompt);

      await assertZeroOverflow(page);
      expect(errors).toEqual([]);
      await context.close();
    });

    test('scenario-06-slow-5s-escape + scenario-06-ime-and-draft-persistence + scenario-06-long-stream-backfill', async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: quad.viewport,
        deviceScaleFactor: 2,
        isMobile: quad.isMobile,
        hasTouch: quad.hasTouch,
      });
      const page = await context.newPage();
      const errors = attachErrorListeners(page);

      await page.addInitScript((initialTheme) => {
        localStorage.setItem('cc-agent-theme', initialTheme);
      }, quad.theme);

      // Install fake clock and pause cleanly right before submit to assert exact 80ms / 200ms / 5100ms boundaries
      await page.clock.install();
      await page.goto('/', { waitUntil: 'domcontentloaded' });

      // ------------------------------------------------------------------
      // 4. scenario-06-slow-5s-escape
      // ------------------------------------------------------------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { seedScenario(id: string): void };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-slow-5s-escape');
      });

      const textarea = page.getByTestId('stream-composer-textarea');
      const submitBtn = page.getByTestId('stream-composer-submit');
      const slowDraft = '验证 0-150ms 无转圈 -> 150ms-5s 行内文案 -> >5s 双逃生舱零丢字';

      await textarea.fill(slowDraft);
      const pauseAnchorMs = await page.evaluate(() => Date.now() + 100);
      await page.clock.pauseAt(pauseAnchorMs);
      await submitBtn.click();

      // 0-150ms: silent lock, 0 spinner elements (clock paused -> advances exact 80ms!)
      await page.clock.runFor(80);
      await expect(page.getByTestId('stream-composer')).toHaveAttribute(
        'data-submission-phase',
        'silent_lock',
      );
      await expect(submitBtn.locator('[data-spinner="true"]')).toHaveCount(0);

      // 150ms-5s: inline phase copy (total 200ms)
      await page.clock.runFor(120);
      await expect(page.getByTestId('stream-composer')).toHaveAttribute(
        'data-submission-phase',
        'phase_progress',
      );
      await expect(page.getByTestId('stream-composer')).toContainText('正在投递指令…');

      // >5s: dual escape hatch appears & submit button is guarded/disabled (`State 7`)
      await page.clock.runFor(4_900);
      await expect(page.getByTestId('stream-composer')).toHaveAttribute(
        'data-submission-phase',
        'stalled_escape',
      );
      await expect(submitBtn).toBeDisabled();
      await expect(page.getByTestId('stream-composer-escape')).toContainText('响应较慢（已等待 5s）');
      await expect(page.getByTestId('composer-queue-offline')).toBeVisible();
      await expect(page.getByTestId('composer-cancel-restore')).toBeVisible();

      // Click [取消并恢复草稿] -> verbatim draft preserved!
      await page.getByTestId('composer-cancel-restore').click();
      await expect(textarea).toHaveValue(slowDraft);
      await expect(page.getByTestId('stream-composer')).toHaveAttribute(
        'data-submission-phase',
        'idle',
      );

      // Trigger >5s again and click [转入离线密文信箱排队] -> genuinely enqueues in offline mailbox & shows State 5 anchor!
      await submitBtn.click();
      await page.clock.runFor(5_100);
      await page.getByTestId('composer-queue-offline').click();
      await expect(page.getByTestId('stream-user-anchor-offline')).toContainText(slowDraft);
      await expect(page.getByTestId('offline-queued-summary')).toContainText(
        '1 条指令已加密暂存信箱',
      );
      await expect(textarea).toHaveValue('');

      await context.close();

      // Fresh real-clock context for IME + reload persistence + 10k VirtualList backfill
      const liveCtx = await browser.newContext({
        viewport: quad.viewport,
        deviceScaleFactor: 2,
        isMobile: quad.isMobile,
        hasTouch: quad.hasTouch,
      });
      const livePage = await liveCtx.newPage();
      const liveErrors = attachErrorListeners(livePage);
      await livePage.addInitScript((initialTheme) => {
        localStorage.setItem('cc-agent-theme', initialTheme);
      }, quad.theme);

      await livePage.goto('/', { waitUntil: 'networkidle' });

      // ------------------------------------------------------------------
      // 5. scenario-06-ime-and-draft-persistence (IME 0 mis-submit + reload restore)
      // ------------------------------------------------------------------
      await livePage.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { seedScenario(id: string): void };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-ime-and-draft-persistence');
      });

      const liveTextarea = livePage.getByTestId('stream-composer-textarea');
      const persistedDraft = '中文输入法防误发 + 刷新后 hostId:taskId 原地恢复草稿';
      await liveTextarea.fill(persistedDraft);
      await liveTextarea.evaluate((el) => {
        el.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true, data: 'zhongwen' }));
        el.dispatchEvent(
          new KeyboardEvent('keydown', {
            key: 'Enter',
            keyCode: 229,
            bubbles: true,
            cancelable: true,
          }),
        );
        el.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true, data: '中文' }));
      });

      const sentAfterIme = await livePage.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { getStats(): { sentTurnCount: number } };
        };
        return w.__CC_STREAM_FIXTURE__?.getStats().sentTurnCount ?? -1;
      });
      expect(sentAfterIme).toBe(0);
      await expect(liveTextarea).toHaveValue(persistedDraft);

      // Full page reload -> re-bind same hostId + taskId -> draft 100% restored in place!
      await livePage.reload({ waitUntil: 'networkidle' });
      await livePage.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { seedScenario(id: string): void };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-ime-and-draft-persistence');
      });
      await expect(livePage.getByTestId('stream-composer-textarea')).toHaveValue(persistedDraft);

      // ------------------------------------------------------------------
      // 6. scenario-06-long-stream-backfill (10,000 history mounts < 60 rows + zero-jump upward fetchEventsBefore)
      // ------------------------------------------------------------------
      // 6a. Direct 10,000-event virtualization DOM budget check (< 60 mounted rows)
      await livePage.goto('/', { waitUntil: 'networkidle' });
      await livePage.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            seedScenario(id: string, opts?: { loadFull10k?: boolean }): void;
          };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-long-stream-backfill', {
          loadFull10k: true,
        });
      });
      await expect(livePage.getByTestId('stream-vlist-viewport')).toBeVisible();
      await livePage.waitForTimeout(80);
      const mountedRows10k = await livePage.locator('[data-vlist-row="true"]').count();
      expect(mountedRows10k).toBeGreaterThan(0);
      expect(mountedRows10k).toBeLessThan(60);

      // 6b. Windowed 200-event hot slice + scroll to top triggers fetchEventsBefore without scroll jump
      await livePage.goto('/', { waitUntil: 'networkidle' });
      await livePage.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            seedScenario(id: string, opts?: { loadFull10k?: boolean; backfillDelayMs?: number }): void;
          };
        };
        w.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-long-stream-backfill', {
          loadFull10k: false,
          backfillDelayMs: 60,
        });
      });
      const vlistViewport = livePage.getByTestId('stream-vlist-viewport');
      await expect(vlistViewport).toBeVisible();
      await livePage.waitForTimeout(60);

      // Scroll to top -> triggers `正在加载更早记录…` -> prepends 100 older events & compensates scrollTop so reading row stays stationary
      await vlistViewport.evaluate((el) => {
        el.scrollTop = 0;
        el.dispatchEvent(new Event('scroll'));
      });
      await expect(livePage.getByTestId('stream-backfill-loading')).toContainText(
        '正在加载更早记录…',
      );
      await expect(livePage.getByTestId('stream-backfill-loading')).toHaveCount(0, {
        timeout: 3_000,
      });

      const afterBackfillStats = await livePage.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { getStats(): { backfillCallCount: number } };
        };
        return w.__CC_STREAM_FIXTURE__?.getStats().backfillCallCount ?? 0;
      });
      expect(afterBackfillStats).toBeGreaterThanOrEqual(1);

      // ScrollTop must have been compensated downward (> 0) by the prepended older blocks instead of jumping back to 0!
      const compensatedScrollTop = await vlistViewport.evaluate((el) => el.scrollTop);
      expect(compensatedScrollTop).toBeGreaterThan(500);

      await assertZeroOverflow(livePage);
      expect(errors).toEqual([]);
      expect(liveErrors).toEqual([]);
      await liveCtx.close();
    });
  });
}
