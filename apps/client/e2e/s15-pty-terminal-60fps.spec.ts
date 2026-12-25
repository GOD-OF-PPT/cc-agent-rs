import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S15_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S15PairingFixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  setTaskWorktreeCleaned(taskId: string, cleaned: boolean, hostId?: string): void;
}

interface S15StreamFixtureApi {
  seedScenario(scenarioId: string, options?: { taskId?: string }): void;
  startPtyFlood(taskId?: string, durationMs?: number): void;
  triggerConcurrentApprovalDuringPtyFlood(taskId?: string): void;
  simulatePtyExit(exitCode: number | null, taskId?: string): void;
  simulatePtySharedClientCount(count: number, taskId?: string): void;
  setNextPtySpawnFail(fail: boolean): void;
  setPtyStartLatencyMs(ms: number): void;
  setHostOffline(offline: boolean): void;
  getStats(): {
    openedExternalUrls: string[];
    ptyOpenCount: number;
    ptyCloseProcessCount: number;
    ptyResizeEvents: Array<{ taskId: string; cols: number; rows: number }>;
    ptyWrittenTexts: string[];
    ptyPausedEvents: boolean[];
  };
}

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

async function assertZeroFutureStubTabs(page: Page) {
  const forbiddenTexts = ['团队与监督', '审批待办', '额度条', '安全基线自检', '导入 v1', 'Face ID'];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

async function ensureProjectsVisible(page: Page, isMobile: boolean) {
  if (isMobile) {
    const drawer = page.getByTestId('mobile-projects-drawer');
    if (!(await drawer.isVisible())) {
      await page.getByTestId('topbar-projects-toggle').click();
      await expect(drawer).toBeVisible();
    }
  } else {
    await expect(page.getByTestId('project-sidebar')).toBeVisible();
  }
}

async function openPairedWorkspaceWithTask(
  page: Page,
  quadrant: Quadrant,
  taskTitle: string,
): Promise<string> {
  await page.addInitScript((theme: string) => {
    localStorage.clear();
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
  }, quadrant.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: S15PairingFixtureApi;
      __CC_STREAM_FIXTURE__?: S15StreamFixtureApi;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });

  await page.evaluate(() => {
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S15PairingFixtureApi };
    w.__CC_PAIRING_FIXTURE__.seedPairedState();
    w.__CC_PAIRING_FIXTURE__.resetProjectsForHost();
    w.__CC_PAIRING_FIXTURE__.seedVirtualHostFs([
      {
        path: '/Users/gordon/workspace/cc-agent-rs',
        exists: true,
        isGitRepo: true,
        branch: 'main',
      },
    ]);
  });

  await expect(page.getByTestId('topbar-projects-toggle')).toBeVisible();
  await ensureProjectsVisible(page, quadrant.isMobile);
  await page.getByTestId('sidebar-add-project-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeVisible();
  if (quadrant.isMobile) {
    await page.getByTestId('project-add-tab-local').click();
  }
  await page.getByTestId('project-local-path-input').fill('/Users/gordon/workspace/cc-agent-rs');
  await expect(page.getByTestId('project-preflight-git-ready')).toBeVisible();
  await page.getByTestId('project-register-submit-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeHidden();

  await ensureProjectsVisible(page, quadrant.isMobile);
  await page.locator('[data-testid^="project-new-task-btn-"]').first().click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-title-input').fill(taskTitle);
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await expect(page.getByTestId('task-header-title')).toHaveText(taskTitle);

  await ensureProjectsVisible(page, quadrant.isMobile);
  const taskRow = page.locator('[data-testid^="task-tree-item-"]', { hasText: taskTitle }).first();
  const testId = await taskRow.getAttribute('data-testid');
  if (quadrant.isMobile) {
    await taskRow.click();
    await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
  }
  return (testId || 'task-001').replace('task-tree-item-', '');
}

async function openPtyTab(page: Page, isMobile: boolean) {
  if (isMobile) {
    await page.getByTestId('mobile-pane-tab-pty').click();
  } else {
    await page.getByTestId('inspector-tab-pty').click();
  }
  await expect(page.getByTestId('terminal-pane')).toBeVisible();
}

fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });

for (const quadrant of QUADRANTS) {
  test.describe(`S-15 · portable-pty 拆线程应急终端与 60fps 洪流压测 · ${quadrant.name}`, () => {
    test.use({
      viewport: quadrant.viewport,
      deviceScaleFactor: 2,
      isMobile: quadrant.isMobile,
      hasTouch: quadrant.hasTouch,
      colorScheme: quadrant.theme,
    });

    test('scenario-15 interactive PTY, localhost link handoff, mobile 5-key bar & @2x screenshot', async ({
      page,
    }) => {
      const errors = attachErrorListeners(page);

      const taskId = await openPairedWorkspaceWithTask(page, quadrant, 'S-15 应急 PTY 终端演练');
      await page.evaluate((tid) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.seedScenario('scenario-15-pty-interactive-and-url-link', {
          taskId: tid,
        });
      }, taskId);

      // Verify lazy start: 0 PTY sessions opened before switching to PTY tab.
      const beforeOpenStats = await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        return w.__CC_STREAM_FIXTURE__.getStats();
      });
      expect(beforeOpenStats.ptyOpenCount).toBe(0);

      // Verify 2-tab Desktop inspector or 3-segment iOS switcher & zero future stub tabs.
      if (quadrant.isMobile) {
        await expect(page.getByTestId('mobile-pane-tab-stream')).toBeVisible();
        await expect(page.getByTestId('mobile-pane-tab-diff')).toBeVisible();
        await expect(page.getByTestId('mobile-pane-tab-pty')).toBeVisible();
        for (const tabId of ['mobile-pane-tab-stream', 'mobile-pane-tab-diff', 'mobile-pane-tab-pty']) {
          const box = await page.getByTestId(tabId).boundingBox();
          expect(box).not.toBeNull();
          expect(box!.height).toBeGreaterThanOrEqual(44);
        }
      } else {
        await expect(page.getByTestId('inspector-tab-diff')).toBeVisible();
        await expect(page.getByTestId('inspector-tab-pty')).toBeVisible();
      }
      await assertZeroFutureStubTabs(page);

      // Switch to PTY tab -> lazy open
      await openPtyTab(page, quadrant.isMobile);
      await expect(page.getByTestId('pty-status-badge')).toContainText('终端运行中');

      // Mobile zero-autoFocus check (`S-15` §4.1 row 2) + 5 auxiliary keys >= 44x44px + >= 16px helper font
      if (quadrant.isMobile) {
        const activeTag = await page.evaluate(() => document.activeElement?.tagName ?? '');
        expect(activeTag.toLowerCase()).not.toBe('textarea');

        await expect(page.getByTestId('pty-mobile-keybar')).toBeVisible();
        for (const keyId of ['pty-key-esc', 'pty-key-tab', 'pty-key-ctrl-c', 'pty-key-up', 'pty-key-down']) {
          const box = await page.getByTestId(keyId).boundingBox();
          expect(box).not.toBeNull();
          expect(box!.width).toBeGreaterThanOrEqual(44);
          expect(box!.height).toBeGreaterThanOrEqual(44);
          // Keybar must stay strictly inside the 844px iOS viewport without clipping!
          expect(box!.y + box!.height).toBeLessThanOrEqual(quadrant.viewport.height);
        }

        const helperFontPx = await page.evaluate(() => {
          const ta = document.querySelector<HTMLTextAreaElement>('.xterm-helper-textarea');
          return ta ? Number.parseFloat(getComputedStyle(ta).fontSize) : 16;
        });
        expect(helperFontPx).toBeGreaterThanOrEqual(16);

        // Tap Tab shortcut to auto-fill `pnpm dev`, then press Enter inside xterm
        await page.getByTestId('pty-key-tab').click();
        await page.locator('.xterm-helper-textarea').focus();
        await page.keyboard.press('Enter');
      } else {
        // Desktop: click xterm canvas, type `pnpm dev` + Enter
        await page.getByTestId('pty-xterm-container').click();
        await page.keyboard.type('pnpm dev');
        await page.keyboard.press('Enter');
      }

      // Detected localhost & LAN URLs appear with zero embedded iframes (`B-06`)
      await expect(page.getByTestId('pty-detected-urls')).toBeVisible();
      await expect(page.getByTestId('pty-url-link-0')).toContainText('http://localhost:5173/');
      expect(await page.locator('iframe').count()).toBe(0);

      // Simulate second paired device attaching -> `多端共享终端` badge appears
      await page.evaluate((tid) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.simulatePtySharedClientCount(2, tid);
      }, taskId);
      await expect(page.getByTestId('pty-shared-badge')).toContainText('多端共享终端');

      // Click detected localhost URL
      await page.getByTestId('pty-url-link-0').click();
      if (quadrant.isMobile) {
        await page.context().grantPermissions(['clipboard-read', 'clipboard-write']).catch(() => {});
        await expect(page.getByTestId('pty-mobile-url-sheet')).toBeVisible();
        const copyBox = await page.getByTestId('pty-url-copy-btn').boundingBox();
        const openBox = await page.getByTestId('pty-url-open-btn').boundingBox();
        expect(copyBox!.height).toBeGreaterThanOrEqual(44);
        expect(openBox!.height).toBeGreaterThanOrEqual(44);
        await page.getByTestId('pty-url-copy-btn').click();
        await expect(page.getByTestId('pty-mobile-url-sheet')).toBeHidden();
      } else {
        const urlStats = await page.evaluate(() => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
          return w.__CC_STREAM_FIXTURE__.getStats();
        });
        expect(urlStats.openedExternalUrls).toContain('http://localhost:5173/');
      }

      await assertZeroOverflow(page);
      if (quadrant.isMobile) {
        // Ensure 5-key VT100 bar remains completely visible inside 844px iOS viewport even with URL strip & shared badge!
        const keybarBox = await page.getByTestId('pty-mobile-keybar').boundingBox();
        expect(keybarBox).not.toBeNull();
        expect(keybarBox!.y + keybarBox!.height).toBeLessThanOrEqual(quadrant.viewport.height);
      }
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s15-pty-interactive-${quadrant.key}.png`),
      });

      // Verify live Dark <-> Light theme toggle updates BOTH `data-pty-theme` AND actual `.xterm-viewport` color!
      const beforeViewportBg = await page.evaluate(() => {
        const vp = document.querySelector<HTMLElement>('.xterm-viewport');
        return vp ? getComputedStyle(vp).backgroundColor : '';
      });
      expect(beforeViewportBg).not.toBe('');
      await page.getByTestId('topbar-theme-toggle').click();
      const toggledTheme = quadrant.theme === 'dark' ? 'light' : 'dark';
      await expect(page.getByTestId('terminal-pane')).toHaveAttribute('data-pty-theme', toggledTheme);
      await expect
        .poll(async () =>
          page.evaluate(() => {
            const vp = document.querySelector<HTMLElement>('.xterm-viewport');
            return vp ? getComputedStyle(vp).backgroundColor : '';
          }),
        )
        .not.toBe(beforeViewportBg);
      await page.getByTestId('topbar-theme-toggle').click();
      await expect(page.getByTestId('terminal-pane')).toHaveAttribute('data-pty-theme', quadrant.theme);
      await expect
        .poll(async () =>
          page.evaluate(() => {
            const vp = document.querySelector<HTMLElement>('.xterm-viewport');
            return vp ? getComputedStyle(vp).backgroundColor : '';
          }),
        )
        .toBe(beforeViewportBg);

      // Verify [清屏], [关闭终端] -> State 1 Empty -> State 2 Loading (`0-150ms` silent -> `> 150ms` hint) -> Ready, and [重启终端]
      await page.getByTestId('pty-clear-btn').click();
      await expect(page.getByTestId('pty-detected-urls')).toBeHidden();

      await page.getByTestId('pty-close-btn').click();
      await expect(page.getByTestId('pty-empty-state')).toBeVisible();
      await expect(page.getByTestId('pty-empty-state')).toContainText('工作区终端已关闭');

      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.setPtyStartLatencyMs(320);
      });
      await page.getByRole('button', { name: '启动工作区终端' }).click();
      await expect(page.getByTestId('pty-loading-indicator')).toBeHidden();
      await expect(page.getByTestId('pty-status-badge')).not.toContainText('终端运行中');
      await expect(page.getByTestId('pty-loading-indicator')).toContainText(
        '正在启动任务工作区终端…',
      );
      await expect(page.getByTestId('pty-status-badge')).toContainText('终端运行中');
      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.setPtyStartLatencyMs(0);
      });

      await page.getByTestId('pty-restart-btn').click();
      await expect(page.getByTestId('pty-status-badge')).toContainText('终端运行中');

      // Verify switching to a second task while `终端 PTY` is active never renders a blank panel/screen (`CS-03`/`CS-07`)
      const openCountBeforeTaskSwitch = await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        return w.__CC_STREAM_FIXTURE__.getStats().ptyOpenCount;
      });
      await ensureProjectsVisible(page, quadrant.isMobile);
      await page.locator('[data-testid^="project-new-task-btn-"]').first().click();
      await expect(page.getByTestId('create-task-overlay')).toBeVisible();
      await page.getByTestId('create-task-title-input').fill('S-15 切任务防空白回归');
      await page.getByTestId('create-task-submit-btn').click();
      await expect(page.getByTestId('create-task-overlay')).toBeHidden();
      await expect(page.getByTestId('task-header-title')).toHaveText('S-15 切任务防空白回归');
      if (quadrant.isMobile) {
        await expect(page.getByTestId('mobile-pane-tab-stream')).toHaveAttribute(
          'aria-selected',
          'true',
        );
        await expect(page.getByTestId('engineering-stream-workspace')).toBeVisible();
        await expect(page.getByTestId('stream-composer')).toBeVisible();
      } else {
        await expect(page.getByTestId('inspector-tab-diff')).toHaveAttribute(
          'aria-selected',
          'true',
        );
        await expect(page.getByTestId('diff-inspector-panel')).toBeVisible();
      }
      const openCountAfterTaskSwitch = await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        return w.__CC_STREAM_FIXTURE__.getStats().ptyOpenCount;
      });
      expect(openCountAfterTaskSwitch).toBe(openCountBeforeTaskSwitch);

      expect(errors).toEqual([]);
    });

    test('scenario-15 offline read-only, exit 130 / spawn failure recovery & guarded state', async ({
      page,
    }) => {
      const errors = attachErrorListeners(page);

      const taskId = await openPairedWorkspaceWithTask(page, quadrant, 'S-15 断网与退出恢复演练');
      await page.evaluate((tid) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.seedScenario('scenario-15-pty-offline-and-exit-recovery', {
          taskId: tid,
        });
      }, taskId);

      await openPtyTab(page, quadrant.isMobile);
      await expect(page.getByTestId('pty-status-badge')).toContainText('终端运行中');

      // 1. Non-zero exit 130 -> 3-element ErrorBanner + [重启终端]
      await page.evaluate((tid) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.simulatePtyExit(130, tid);
      }, taskId);
      await expect(page.getByTestId('pty-exit-error-banner')).toBeVisible();
      await expect(page.getByTestId('pty-exit-error-banner')).toContainText('终端会话已退出（exit 130）');

      await assertZeroOverflow(page);
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s15-pty-recovery-keybar-${quadrant.key}.png`),
      });

      // 2. Restart with simulated PTY_SPAWN_FAILED -> ErrorBanner -> retry succeeds
      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.setNextPtySpawnFail(true);
      });
      await page.getByTestId('pty-restart-btn').click();
      await expect(page.getByTestId('pty-error-banner')).toBeVisible();
      await expect(page.getByTestId('pty-error-banner')).toContainText(
        '工作区终端启动失败，请确认任务目录存在或重试',
      );
      await page.getByTestId('pty-error-banner').getByRole('button', { name: '重启终端' }).click();
      await expect(page.getByTestId('pty-status-badge')).toContainText('终端运行中');

      // 3. Host goes offline -> read-only buffer preserved + amber banner + [立即重连]
      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.setHostOffline(true);
      });
      await expect(page.getByTestId('pty-offline-banner')).toBeVisible();
      await expect(page.getByTestId('pty-offline-banner')).toContainText('宿主机当前离线');
      await expect(page.getByTestId('pty-stage')).toBeVisible();

      // Reconnect restores online status
      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.setHostOffline(false);
      });
      await expect(page.getByTestId('pty-offline-banner')).toBeHidden();

      // 4. Cleaned worktree -> State 7 Guarded
      await page.evaluate((tid) => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S15PairingFixtureApi };
        w.__CC_PAIRING_FIXTURE__.setTaskWorktreeCleaned(tid, true);
      }, taskId);
      await expect(page.getByTestId('pty-guarded-state')).toBeVisible();
      await expect(page.getByTestId('pty-guarded-state')).toContainText(
        '任务工作区已清理，无法启动终端',
      );

      await assertZeroOverflow(page);
      expect(errors).toEqual([]);
    });
  });
}

test.describe('S-15 · SR-10 60fps 洪流背压与审批零阻塞压测 · Desktop Dark', () => {
  const quadrant = QUADRANTS[0]!;
  test.use({
    viewport: quadrant.viewport,
    deviceScaleFactor: 2,
    colorScheme: 'dark',
  });

  test('scenario-15-pty-60fps-flood-no-jank keeps ApprovalCard responsive with 0 long-task stalls', async ({
    page,
  }) => {
    const errors = attachErrorListeners(page);

    const taskId = await openPairedWorkspaceWithTask(page, quadrant, 'S-15 60fps 洪流压测');
    await page.evaluate((tid) => {
      const w = window as unknown as { __CC_STREAM_FIXTURE__: S15StreamFixtureApi };
      w.__CC_STREAM_FIXTURE__.seedScenario('scenario-15-pty-60fps-flood-no-jank', { taskId: tid });
    }, taskId);

    await openPtyTab(page, false);
    await expect(page.getByTestId('pty-status-badge')).toContainText('终端运行中');

    // Start PerformanceObserver for longtask stalls + reset per-frame flush stats + launch full 3s 60fps PTY flood
    await page.evaluate((tid) => {
      const w = window as unknown as {
        __CC_STREAM_FIXTURE__: S15StreamFixtureApi;
        __CC_LONG_TASKS__?: number[];
        __CC_PTY_FLUSH_STATS__?: { count: number; maxMs: number; over16MsCount: number };
      };
      w.__CC_LONG_TASKS__ = [];
      w.__CC_PTY_FLUSH_STATS__ = { count: 0, maxMs: 0, over16MsCount: 0 };
      if (typeof PerformanceObserver !== 'undefined') {
        try {
          const obs = new PerformanceObserver((list) => {
            for (const entry of list.getEntries()) {
              w.__CC_LONG_TASKS__!.push(entry.duration);
            }
          });
          obs.observe({ entryTypes: ['longtask'] });
        } catch {
          // Ignore unsupported observer environments
        }
      }
      w.__CC_STREAM_FIXTURE__.startPtyFlood(tid, 3000);
      window.setTimeout(() => {
        w.__CC_STREAM_FIXTURE__.triggerConcurrentApprovalDuringPtyFlood(tid);
      }, 64);
    }, taskId);

    // Backpressure indicator & live ApprovalCard in center stream must appear immediately without blocking!
    await expect(page.getByTestId('pty-status-badge')).toContainText('正在输出…');
    const approvalCard = page.getByTestId('approval-card-appr-s15-during-flood');
    await expect(approvalCard).toBeVisible({ timeout: 2000 });

    const t0 = Date.now();
    await approvalCard.getByTestId('approval-allow-once-btn-appr-s15-during-flood').click();
    await expect(approvalCard).toContainText('已批准', { timeout: 2000 });
    const approvalResponseMs = Date.now() - t0;
    expect(approvalResponseMs).toBeLessThan(1500);

    // Concurrent 10,000-line Diff scrolling on the real `.cc-vlist-viewport` scroller while the 3s PTY flood runs (`SR-10`)
    await page.getByTestId('inspector-tab-diff').click();
    await expect(page.getByTestId('diff-inspector-panel')).toBeVisible();
    const diffViewport = page.getByTestId('diff-virtual-list-viewport');
    await expect(diffViewport).toBeVisible();
    let maxObservedRowIndex = 0;
    let maxObservedScrollTop = 0;
    for (const targetScrollTop of [36_000, 110_000, 185_000, 0]) {
      await diffViewport.evaluate((el, y) => {
        el.scrollTop = y;
        el.dispatchEvent(new Event('scroll'));
      }, targetScrollTop);
      await page.waitForTimeout(100);
      const scrollSnapshot = await diffViewport.evaluate((el) => {
        const rows = Array.from(el.querySelectorAll<HTMLElement>('[data-testid^="diff-row-"]'));
        const maxIdx = rows.reduce((best, node) => {
          const idx = Number((node.getAttribute('data-testid') || '').replace('diff-row-', ''));
          return Number.isFinite(idx) ? Math.max(best, idx) : best;
        }, 0);
        return { scrollTop: el.scrollTop, maxIdx, rowCount: rows.length };
      });
      maxObservedScrollTop = Math.max(maxObservedScrollTop, scrollSnapshot.scrollTop);
      maxObservedRowIndex = Math.max(maxObservedRowIndex, scrollSnapshot.maxIdx);
      expect(scrollSnapshot.rowCount).toBeGreaterThan(0);
      expect(scrollSnapshot.rowCount).toBeLessThan(80);
    }
    expect(maxObservedScrollTop).toBeGreaterThan(100_000);
    expect(maxObservedRowIndex).toBeGreaterThan(1_000);

    // Return to PTY tab and wait for full 3-second flood completion -> smooth idle `终端运行中`
    await page.getByTestId('inspector-tab-pty').click();
    await expect(page.getByTestId('pty-status-badge')).toContainText('终端运行中', {
      timeout: 6000,
    });

    const perfMetrics = await page.evaluate(() => {
      const w = window as unknown as {
        __CC_LONG_TASKS__?: number[];
        __CC_PTY_FLUSH_STATS__?: { count: number; maxMs: number; over16MsCount: number };
      };
      return {
        longTasks: w.__CC_LONG_TASKS__ ?? [],
        flushStats: w.__CC_PTY_FLUSH_STATS__ ?? { count: 0, maxMs: 0, over16MsCount: 0 },
      };
    });
    expect(perfMetrics.longTasks).toEqual([]);
    expect(perfMetrics.flushStats.count).toBeGreaterThan(20);
    expect(perfMetrics.flushStats.over16MsCount).toBe(0);
    await assertZeroOverflow(page);
    expect(errors).toEqual([]);
  });
});
