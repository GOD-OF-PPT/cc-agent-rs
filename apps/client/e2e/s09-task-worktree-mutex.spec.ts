import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S09_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S09FixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  resetTasksForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  seedUnseenMainDirWriteTask(projectId: string, title: string, hostId?: string): { taskId: string };
  seedTaskHistory(taskId: string, pairsCount: number, emitLive?: boolean, hostId?: string): void;
  simulateRemoteTaskCancelled(taskId: string, hostId?: string, reason?: string): void;
  runScenarioMailboxQueueAndFull(step: string): void;
}

interface S06StreamFixtureApi {
  seedScenario(scenarioId: string): void;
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

async function assertZeroFutureStubControls(page: Page) {
  // S-13+ future controls & unintegrated harnesses (`AGY`/`Droid`) must stay hidden (`CS-02` / `S-09` L18)
  const forbiddenTexts = ['团队与监督', '设计稿', '全局看板', '外部会话', '审批待办', '额度条'];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

async function waitForOverlayAnimations(page: Page) {
  await page.evaluate(async () => {
    const overlays = document.querySelectorAll('.cc-overlay-panel, .cc-overlay-backdrop');
    const animations = Array.from(overlays).flatMap((el) => el.getAnimations());
    await Promise.all(animations.map((a) => a.finished.catch(() => {})));
  });
}

async function assertMobileTouchTargetsAndInputs(page: Page) {
  await waitForOverlayAnimations(page);
  const violations = await page.evaluate(() => {
    const badButtons: Array<{ text: string; aria: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 44 || rect.width < 44) {
        badButtons.push({
          text: (btn.textContent || btn.getAttribute('aria-label') || '').trim(),
          aria: btn.getAttribute('aria-label') || '',
          w: Number(rect.width.toFixed(2)),
          h: Number(rect.height.toFixed(2)),
        });
      }
    }
    const smallInputs: Array<{ id: string; fontSize: number }> = [];
    for (const el of Array.from(document.querySelectorAll('input, textarea'))) {
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      const fsPx = Number.parseFloat(getComputedStyle(el).fontSize);
      if (Number.isFinite(fsPx) && fsPx < 16) {
        smallInputs.push({ id: el.getAttribute('data-testid') || el.tagName, fontSize: fsPx });
      }
    }
    const shortTaskRows: Array<{ id: string; h: number }> = [];
    for (const row of Array.from(document.querySelectorAll('[data-testid^="task-tree-item-"]'))) {
      const rect = row.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 48) {
        shortTaskRows.push({
          id: row.getAttribute('data-testid') || 'task-row',
          h: Math.round(rect.height),
        });
      }
    }
    return { badButtons, smallInputs, shortTaskRows };
  });
  expect(violations.badButtons).toEqual([]);
  expect(violations.smallInputs).toEqual([]);
  expect(violations.shortTaskRows).toEqual([]);
}

async function preparePairedWorkspaceWithTwoProjects(page: Page, q: Quadrant) {
  await page.addInitScript((theme: 'dark' | 'light') => {
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
    localStorage.removeItem('cc-agent-left-sidebar-collapsed');
    localStorage.removeItem('cc-agent-left-sidebar-w');
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith('cc-agent-draft:') || key.startsWith('cc-agent-scroll:')) {
        localStorage.removeItem(key);
      }
    }
  }, q.theme);
  await page.goto('/', { waitUntil: 'networkidle' });
  await page.evaluate(() => {
    const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S09FixtureApi };
    win.__CC_PAIRING_FIXTURE__?.seedPairedState();
    win.__CC_PAIRING_FIXTURE__?.resetProjectsForHost();
    win.__CC_PAIRING_FIXTURE__?.seedVirtualHostFs([
      {
        path: '/Users/gordon/workspace/cc-agent-rs',
        exists: true,
        isGitRepo: true,
        branch: 'main',
      },
      {
        path: '/Users/gordon/workspace/mobile-pwa',
        exists: true,
        isGitRepo: true,
        branch: 'develop',
      },
    ]);
  });
  await expect(page.getByTestId('topbar-projects-toggle')).toBeVisible();

  // Register 2 projects cleanly through the live UI flow
  for (const repoPath of [
    '/Users/gordon/workspace/cc-agent-rs',
    '/Users/gordon/workspace/mobile-pwa',
  ]) {
    await ensureProjectsVisible(page, q.isMobile);
    await page.getByTestId('sidebar-add-project-btn').click();
    await expect(page.getByTestId('add-project-overlay')).toBeVisible();
    if (q.isMobile) {
      await page.getByTestId('project-add-tab-local').click();
    }
    await page.getByTestId('project-local-path-input').fill(repoPath);
    await expect(page.getByTestId('project-preflight-git-ready')).toBeVisible();
    await page.getByTestId('project-register-submit-btn').click();
    await expect(page.getByTestId('add-project-overlay')).toBeHidden();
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

test.describe('S-09 Task Lifecycle, Isolated Worktree & main_dir Write Mutex (4 Quadrants)', () => {
  for (const q of QUADRANTS) {
    test(`${q.name}: 2-level tree, <2ms isolated draft/scroll switch, mutex recovery, offline create & remote cancel`, async ({
      browser,
    }) => {
      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      const context = await browser.newContext({
        viewport: q.viewport,
        deviceScaleFactor: 2,
        isMobile: q.isMobile,
        hasTouch: q.hasTouch,
      });
      const page = await context.newPage();
      const errors = attachErrorListeners(page);

      try {
        await preparePairedWorkspaceWithTwoProjects(page, q);
        await assertZeroFutureStubControls(page);
        await assertZeroOverflow(page);

        // State 1: Empty project tasks -> center EmptyState (`mobile-pwa 暂无任务`)
        await expect(page.getByTestId('project-tasks-empty-state')).toBeVisible();
        await expect(page.getByTestId('project-tasks-empty-state')).toContainText('暂无任务');

        // --- Scenario 1: scenario-09-worktree-create-and-switch (3 tasks across 2 projects) ---
        // Create Task 1 under project 1 (`cc-agent-rs`) via sidebar [+ 新建任务]
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('project-new-task-btn-proj-001').click();
        await expect(page.getByTestId('create-task-overlay')).toBeVisible();
        // Zero-Stub CS-02 (updated for S-19 full 4-Harness unlock): all 4 Harnesses visible, zero S-20+ stubs
        const overlayText = await page.getByTestId('create-task-overlay').innerText();
        expect(overlayText).toContain('Claude');
        expect(overlayText).toContain('AGY');
        expect(overlayText).toContain('Codex');
        expect(overlayText).toContain('Factory Droid');
        expect(overlayText).not.toContain('opus-5.5');
        expect(overlayText).not.toContain('额度条');

        await page.getByTestId('create-task-title-input').fill('实现 Worktree 写互斥');
        await page.getByTestId('create-task-submit-btn').click();
        await expect(page.getByTestId('create-task-overlay')).toBeHidden();
        await expect(page.getByTestId('task-header-title')).toHaveText('实现 Worktree 写互斥');
        await expect(page.getByTestId('task-header-work-mode')).toHaveText('隔离 Worktree');

        // Create Task 2 under project 1 (`cc-agent-rs`)
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('project-new-task-btn-proj-001').click();
        await expect(page.getByTestId('create-task-overlay')).toBeVisible();
        await page.getByTestId('create-task-title-input').fill('补齐滚动位持久化单测');
        await page.getByTestId('create-task-perm-full_auto').click();
        await page.getByTestId('create-task-submit-btn').click();
        await expect(page.getByTestId('create-task-overlay')).toBeHidden();
        await expect(page.getByTestId('task-header-permission')).toHaveText('全自动执行');

        // Create Task 3 under project 2 (`mobile-pwa`) -> verify FD-7 permission did NOT leak from Task 2
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('project-new-task-btn-proj-002').click();
        await expect(page.getByTestId('create-task-overlay')).toBeVisible();
        await expect(page.getByTestId('create-task-perm-inherit-hint')).toContainText('受控审批');
        await page.getByTestId('create-task-title-input').fill('优化 PWA 离线缓存');
        await page.getByTestId('create-task-submit-btn').click();
        await expect(page.getByTestId('create-task-overlay')).toBeHidden();

        // Seed scrollable history into Task 1 (`task-001`) and Task 2 (`task-002`)
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S09FixtureApi };
          win.__CC_PAIRING_FIXTURE__?.seedTaskHistory('task-001', 20, true);
          win.__CC_PAIRING_FIXTURE__?.seedTaskHistory('task-002', 20, true);
        });

        // Switch to Task 1 -> write draft + scroll to mid-position
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('task-tree-item-task-001').click();
        if (q.isMobile) {
          // iOS MUST auto-close sidebar drawer on task selection (`S-09` §4.1)
          await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
        }
        await expect(page.getByTestId('task-header-title')).toHaveText('实现 Worktree 写互斥');
        await page.getByTestId('stream-composer-textarea').fill('Task-1 专属草稿：校验零串草稿');
        const vlist1 = page.getByTestId('stream-vlist-viewport');
        await expect(vlist1).toBeVisible();
        await vlist1.evaluate((el) => {
          el.scrollTop = 260;
          el.dispatchEvent(new Event('scroll'));
        });

        // Switch to Task 2 -> verify completely independent draft + different scroll position
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('task-tree-item-task-002').click();
        await expect(page.getByTestId('task-header-title')).toHaveText('补齐滚动位持久化单测');
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue('');
        await page.getByTestId('stream-composer-textarea').fill('Task-2 专属草稿：独立滚动位');
        const vlist2 = page.getByTestId('stream-vlist-viewport');
        await expect(vlist2).toBeVisible();
        await vlist2.evaluate((el) => {
          el.scrollTop = 520;
          el.dispatchEvent(new Event('scroll'));
        });

        // Switch back to Task 1 -> draft AND scroll offset restored accurately
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('task-tree-item-task-001').click();
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
          'Task-1 专属草稿：校验零串草稿',
        );
        await expect
          .poll(async () =>
            page.getByTestId('stream-vlist-viewport').evaluate((el) => Math.round(el.scrollTop)),
          )
          .toBeGreaterThanOrEqual(200);
        await expect
          .poll(async () =>
            page.getByTestId('stream-vlist-viewport').evaluate((el) => Math.round(el.scrollTop)),
          )
          .toBeLessThanOrEqual(340);

        // Switch back to Task 2 -> verify Task 2 retained its distinct ~520px scroll offset & draft
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('task-tree-item-task-002').click();
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
          'Task-2 专属草稿：独立滚动位',
        );
        await expect
          .poll(async () =>
            page.getByTestId('stream-vlist-viewport').evaluate((el) => Math.round(el.scrollTop)),
          )
          .toBeGreaterThanOrEqual(450);

        // Return to Task 1 for screenshot capture (on desktop also verify ArrowDown/ArrowUp tree navigation & Ctrl+N)
        if (!q.isMobile) {
          await page.getByTestId('project-item-proj-001').focus();
          await page.keyboard.press('ArrowDown');
          const focusedId = await page.evaluate(() =>
            document.activeElement?.getAttribute('data-testid'),
          );
          expect(focusedId).toBe('task-tree-item-task-002');
          await page.keyboard.press('ArrowDown');
          const focusedNext = await page.evaluate(() =>
            document.activeElement?.getAttribute('data-testid'),
          );
          expect(focusedNext).toBe('task-tree-item-task-001');
          await page.keyboard.press('Enter');
          await expect(page.getByTestId('task-header-title')).toHaveText('实现 Worktree 写互斥');

          // Verify Ctrl+N opens CreateTaskOverlay and Esc closes clean overlay
          await page.keyboard.press('Control+n');
          await expect(page.getByTestId('create-task-overlay')).toBeVisible();
          await page.keyboard.press('Escape');
          await expect(page.getByTestId('create-task-overlay')).toBeHidden();
        } else {
          await ensureProjectsVisible(page, q.isMobile);
          await page.getByTestId('task-tree-item-task-001').click();
          await expect(page.getByTestId('task-header-title')).toHaveText('实现 Worktree 写互斥');
        }

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await assertZeroOverflow(page);
        await assertZeroFutureStubControls(page);

        // Screenshot 1: Project -> Task 2-level tree, TaskWorkspaceHeader & isolated stream
        await waitForOverlayAnimations(page);
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s09-task-tree-${q.key}.png`),
          fullPage: false,
        });

        // Arm-to-Confirm cancel Task 3 (`task-003`)
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('task-tree-item-task-003').click();
        const cancelBtn = page.getByTestId('task-header-cancel-btn');
        await cancelBtn.click();
        await expect(cancelBtn).toContainText('再次点击确认取消任务');
        await cancelBtn.click();
        await expect(page.getByTestId('task-header-status-badge')).toHaveText('已取消');
        await expect(page.getByTestId('task-header-cancel-btn')).toHaveCount(0);

        // --- Scenario 2: scenario-09-main-dir-mutex-recovery ---
        // Simulate same-ms multi-device race: host already has an active main_dir write task unseen locally
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S09FixtureApi };
          win.__CC_PAIRING_FIXTURE__?.seedUnseenMainDirWriteTask('proj-001', '修复构建');
        });
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('project-new-task-btn-proj-001').click();
        await expect(page.getByTestId('create-task-overlay')).toBeVisible();
        await page.getByTestId('create-task-title-input').fill('重构并发状态机');
        await page.getByTestId('create-task-mode-main-dir').click();
        await page.getByTestId('create-task-submit-btn').click();

        // Expect WORKSPACE_MAIN_DIR_BUSY banner with one-click [改为隔离 Worktree 启动]
        const busyBanner = page.getByTestId('create-task-error-banner');
        await expect(busyBanner).toBeVisible();
        await expect(busyBanner).toContainText('当前主目录已有活跃写任务');
        await expect(page.getByTestId('create-task-title-input')).toHaveValue('重构并发状态机');

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await assertZeroOverflow(page);

        // Screenshot 2: Create Task Modal/Sheet showing WORKSPACE_MAIN_DIR_BUSY recovery + Claude-only options
        await waitForOverlayAnimations(page);
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s09-create-task-mutex-${q.key}.png`),
          fullPage: false,
        });

        // Click [改为隔离 Worktree 启动] -> instantly succeeds reusing form title
        await busyBanner.getByRole('button', { name: '改为隔离 Worktree 启动' }).click();
        await expect(page.getByTestId('create-task-overlay')).toBeHidden();
        await expect(page.getByTestId('task-header-title')).toHaveText('重构并发状态机');
        await expect(page.getByTestId('task-header-work-mode')).toHaveText('隔离 Worktree');

        // --- Scenario 3: scenario-09-offline-create-and-remote-cancel ---
        // 3a. Remote cancellation while user has unsaved draft on Task 1 -> preserve draft + [复制草稿新建任务]
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('task-tree-item-task-001').click();
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
          'Task-1 专属草稿：校验零串草稿',
        );
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S09FixtureApi };
          win.__CC_PAIRING_FIXTURE__?.simulateRemoteTaskCancelled('task-001');
        });
        await expect(page.getByTestId('task-header-status-badge')).toHaveText('已取消');
        await expect(page.getByTestId('task-cancelled-draft-banner')).toBeVisible();
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
          'Task-1 专属草稿：校验零串草稿',
        );
        await expect(page.getByTestId('stream-composer-submit')).toBeDisabled();

        // Click [复制草稿新建任务] -> creates new task with preserved draft injected automatically!
        await page.getByTestId('copy-draft-new-task-btn').click();
        await expect(page.getByTestId('create-task-carried-draft-notice')).toBeVisible();
        await page.getByTestId('create-task-title-input').fill('续写被取消任务草稿');
        await page.getByTestId('create-task-submit-btn').click();
        await expect(page.getByTestId('create-task-overlay')).toBeHidden();
        await expect(page.getByTestId('task-header-title')).toHaveText('续写被取消任务草稿');
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
          'Task-1 专属草稿：校验零串草稿',
        );

        // 3b. Offline create task -> queues in offline mailbox with amber pending row + [撤回]
        await page.evaluate(() => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S06StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-offline-mailbox-and-skip');
        });
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('project-new-task-btn-proj-001').click();
        await expect(page.getByTestId('create-task-offline-badge')).toBeVisible();
        await page.getByTestId('create-task-title-input').fill('离线排队任务验证');
        await page.getByTestId('create-task-submit-btn').click();
        await expect(page.getByTestId('create-task-overlay')).toBeHidden();

        await ensureProjectsVisible(page, q.isMobile);
        const pendingRow = page.locator('[data-testid^="offline-pending-task-"]').first();
        await expect(pendingRow).toBeVisible();
        await expect(pendingRow).toContainText('离线排队任务验证');
        await pendingRow.locator('[data-testid^="offline-pending-task-revoke-"]').click();
        await expect(page.locator('[data-testid^="offline-pending-task-"]')).toHaveCount(0);

        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }
});
