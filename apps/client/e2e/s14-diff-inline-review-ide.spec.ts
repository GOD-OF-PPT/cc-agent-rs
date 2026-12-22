import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S14_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S14PairingFixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
}

interface S14StreamFixtureApi {
  seedScenario(scenarioId: string, options?: { taskId?: string }): void;
  simulateWorkspaceDiffUpdated(taskId?: string): void;
  setExternalIdeMissing(missing: boolean): void;
  getStats(): {
    sentTurnCount: number;
    lastPrompt: string | null;
    openedIdeRequests: Array<{ hostId: string; worktreePath: string; relPath?: string; lineNo?: number }>;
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
  const forbiddenTexts = ['终端 PTY', '团队与监督', '设计稿', '全局看板', '外部会话', '审批待办', '额度条'];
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

async function createTask(page: Page, isMobile: boolean, title: string): Promise<string> {
  await ensureProjectsVisible(page, isMobile);
  await page.locator('[data-testid^="project-new-task-btn-"]').first().click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-title-input').fill(title);
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await expect(page.getByTestId('task-header-title')).toHaveText(title);

  await ensureProjectsVisible(page, isMobile);
  const taskRow = page.locator('[data-testid^="task-tree-item-"]', { hasText: title }).first();
  const testId = await taskRow.getAttribute('data-testid');
  if (isMobile) {
    await taskRow.click();
    await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
  }
  return (testId || 'task-001').replace('task-tree-item-', '');
}

async function openPairedWorkspaceWithTwoTasks(
  page: Page,
  quadrant: Quadrant,
): Promise<{ primaryTaskId: string; secondaryTaskId: string }> {
  await page.addInitScript((theme: string) => {
    localStorage.clear();
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
  }, quadrant.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: S14PairingFixtureApi;
      __CC_STREAM_FIXTURE__?: S14StreamFixtureApi;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });

  await page.evaluate(() => {
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S14PairingFixtureApi };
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

  const secondaryTaskId = await createTask(page, quadrant.isMobile, '对照任务（草稿隔离）');
  const primaryTaskId = await createTask(page, quadrant.isMobile, 'S-14 万行 Diff 与行内批注审阅');

  return { primaryTaskId, secondaryTaskId };
}

async function selectFileInInspector(page: Page, isMobile: boolean, relPath: string) {
  if (isMobile) {
    await page.getByTestId('diff-mobile-file-picker-btn').click();
    await expect(page.getByTestId('diff-mobile-file-sheet')).toBeVisible();
    await waitForOverlayAnimations(page);
    await page.getByTestId(`diff-mobile-file-option-${relPath}`).click();
    await expect(page.getByTestId('diff-mobile-file-sheet')).toBeHidden();
  } else {
    await page.getByTestId(`diff-file-item-${relPath}`).click();
  }
}

async function addInlineCommentOnVisibleLine(
  page: Page,
  isMobile: boolean,
  lineNo: number,
  side: 'old' | 'new',
  body: string,
) {
  if (isMobile) {
    const mobileRowBtn = page.getByTestId(`diff-mobile-line-btn-${lineNo}-${side}`);
    await expect(mobileRowBtn).toBeVisible();
    const box = await mobileRowBtn.boundingBox();
    expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
    await mobileRowBtn.click();
    await expect(page.getByTestId('diff-mobile-comment-sheet')).toBeVisible();
    await waitForOverlayAnimations(page);
  } else {
    const addBtn = page.getByTestId(`diff-add-comment-btn-${lineNo}-${side}`);
    await expect(addBtn).toBeVisible();
    await addBtn.click();
  }

  const textarea = page.getByTestId('diff-comment-textarea');
  await expect(textarea).toBeVisible();
  await textarea.fill(body);
  await page.getByTestId('diff-comment-save-btn').click();
  await expect(page.getByTestId(`diff-comment-editor-${lineNo}-${side}`)).toBeHidden();
}

fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });

for (const quadrant of QUADRANTS) {
  test.describe(`S-14 Viewport Diff, Inline Review & External IDE · ${quadrant.name}`, () => {
    test.use({
      viewport: quadrant.viewport,
      deviceScaleFactor: 2,
      isMobile: quadrant.isMobile,
      hasTouch: quadrant.hasTouch,
    });

    test('10k-line Stage-1 <20ms, virtualized DOM <80, lockfile/binary collapse, FileEditRow jump & zero fake tabs', async ({
      page,
    }) => {
      const errors = attachErrorListeners(page);
      const { primaryTaskId } = await openPairedWorkspaceWithTwoTasks(page, quadrant);

      await page.evaluate((taskId) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S14StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.seedScenario('scenario-14-10k-line-diff-and-collapse', { taskId });
      }, primaryTaskId);

      // Stream shows FileEditRow with [查看 Diff] deep-link button
      const jumpButtons = page.getByTestId('file-edit-open-diff-btn');
      await expect(jumpButtons.first()).toBeVisible();

      if (quadrant.isMobile) {
        // Mobile segmented control (`会话流 | Diff 审阅`) has >= 44x44px touch targets
        const switcher = page.getByTestId('mobile-pane-switcher');
        await expect(switcher).toBeVisible();
        const streamTabBox = await page.getByTestId('mobile-pane-tab-stream').boundingBox();
        const diffTabBox = await page.getByTestId('mobile-pane-tab-diff').boundingBox();
        expect(streamTabBox?.height ?? 0).toBeGreaterThanOrEqual(44);
        expect(diffTabBox?.height ?? 0).toBeGreaterThanOrEqual(44);

        // Clicking FileEditRow [查看 Diff] switches to Diff 审阅 pane directly
        await jumpButtons.first().click();
      } else {
        // Desktop shows right SplitPane inspector alongside stream
        await expect(page.getByTestId('diff-inspector-panel')).toBeVisible();
        await jumpButtons.first().click();
      }

      const panel = page.getByTestId('diff-inspector-panel');
      await expect(panel).toBeVisible();
      await expect(page.getByTestId('diff-virtual-list')).toBeVisible();

      // SR-08: Stage-1 viewport latency < 20ms & DOM virtualized rows strictly < 80
      const stage1Attr = await panel.getAttribute('data-stage1-paint-ms');
      const stage1Ms = Number(stage1Attr);
      expect(Number.isFinite(stage1Ms)).toBe(true);
      expect(stage1Ms).toBeLessThan(20);

      const renderedRowCount = await page
        .getByTestId('diff-virtual-list')
        .locator('[data-testid^="diff-row-"]')
        .count();
      expect(renderedRowCount).toBeGreaterThan(0);
      expect(renderedRowCount).toBeLessThan(80);

      // Zero future unimplemented tabs (CS-02)
      await assertZeroFutureStubTabs(page);

      // B-01: Mobile iOS PWA must render STRICTLY 0 external IDE / Finder buttons
      if (quadrant.isMobile) {
        await expect(page.getByTestId('diff-desktop-ide-actions')).toHaveCount(0);
        await expect(page.getByTestId('diff-open-external-ide-btn')).toHaveCount(0);
        await expect(page.getByTestId('diff-reveal-in-finder-btn')).toHaveCount(0);
      } else {
        await expect(page.getByTestId('diff-open-external-ide-btn')).toHaveText('在 Zed 中打开');
        await expect(page.getByTestId('diff-reveal-in-finder-btn')).toHaveText('在 Finder 中显示');
      }

      await assertZeroOverflow(page);
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s14-10k-diff-inspector-${quadrant.key}.png`),
      });

      // Verify Cargo.lock and binary .png are collapsed by default, and Cargo.lock expands cleanly
      await selectFileInInspector(page, quadrant.isMobile, '.agents/preview/diff-architecture.png');
      await expect(page.getByText('二进制文件（已默认折叠）')).toBeVisible();

      await selectFileInInspector(page, quadrant.isMobile, 'Cargo.lock');
      await expect(page.getByTestId('diff-collapsed-notice-Cargo.lock')).toBeVisible();
      await page.getByTestId('diff-expand-collapsed-btn-Cargo.lock').click();
      await expect(page.getByTestId('diff-collapsed-notice-Cargo.lock')).toBeHidden();
      await expect(page.getByTestId('diff-virtual-list')).toBeVisible();

      await assertZeroOverflow(page);
      expect(errors).toEqual([]);
    });

    test('3 inline comments across 2 files persist across task switch, concurrent update notice, and batch rework', async ({
      page,
    }) => {
      const errors = attachErrorListeners(page);
      const { primaryTaskId, secondaryTaskId } = await openPairedWorkspaceWithTwoTasks(
        page,
        quadrant,
      );

      await page.evaluate((taskId) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S14StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.seedScenario('scenario-14-inline-comments-batch-rework', {
          taskId,
        });
      }, primaryTaskId);

      if (quadrant.isMobile) {
        await page.getByTestId('mobile-pane-tab-diff').click();
      }
      await expect(page.getByTestId('diff-virtual-list')).toBeVisible();

      // Add 2 inline comments in workspace_inspector.rs
      await addInlineCommentOnVisibleLine(
        page,
        quadrant.isMobile,
        2,
        'new',
        '请补充 Stage-1 80 行切片边界单元测试',
      );
      await addInlineCommentOnVisibleLine(
        page,
        quadrant.isMobile,
        3,
        'old',
        '确认 BLAKE3 缓存命中后跳过全量重算',
      );

      // Switch to second file (`syntax.rs`) and add 3rd inline comment
      await selectFileInInspector(page, quadrant.isMobile, 'crates/cc-client-core/src/syntax.rs');
      await expect(page.getByTestId('diff-virtual-list')).toBeVisible();
      await addInlineCommentOnVisibleLine(
        page,
        quadrant.isMobile,
        2,
        'new',
        '预热线程失败时需降级返回 Plain token 而非 panic',
      );

      await expect(page.getByTestId('diff-batch-rework-bar')).toBeVisible();
      await expect(page.getByTestId('diff-batch-count')).toHaveText('已批注 3 处');

      // Reset viewport scroll to top so hunk header, code lines, and inline comment card are cleanly framed
      await page.evaluate(() => {
        const vp = document.querySelector('[data-testid="diff-virtual-list"] .cc-vlist-viewport');
        if (vp) vp.scrollTop = 0;
      });
      await expect(page.locator('[data-testid^="diff-comment-card-"]').first()).toBeVisible();

      // Capture `@2x` screenshot with 3 inline comments + sticky batch rework bar visible
      await assertZeroOverflow(page);
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s14-inline-comments-rework-${quadrant.key}.png`),
      });

      // Switch to secondary task and back -> verify all 3 draft comments persist 100%
      await ensureProjectsVisible(page, quadrant.isMobile);
      await page.getByTestId(`task-tree-item-${secondaryTaskId}`).click();
      await expect(page.getByTestId('task-header-title')).toHaveText('对照任务（草稿隔离）');

      await ensureProjectsVisible(page, quadrant.isMobile);
      await page.getByTestId(`task-tree-item-${primaryTaskId}`).click();
      await expect(page.getByTestId('task-header-title')).toHaveText('S-14 万行 Diff 与行内批注审阅');
      if (quadrant.isMobile) {
        await page.getByTestId('mobile-pane-tab-diff').click();
      }
      await expect(page.getByTestId('diff-batch-count')).toHaveText('已批注 3 处');

      // Concurrent WorkspaceDiffUpdated while editing preserves draft text & shows non-disruptive notice
      if (!quadrant.isMobile) {
        await page.getByTestId('diff-add-comment-btn-4-new').click();
        await page.getByTestId('diff-comment-textarea').fill('并发编辑中的草稿不丢焦点');
        await page.evaluate((taskId) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S14StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.simulateWorkspaceDiffUpdated(taskId);
        }, primaryTaskId);
        await expect(page.getByTestId('diff-stale-file-strip')).toBeVisible();
        await expect(page.getByTestId('diff-comment-textarea')).toHaveValue(
          '并发编辑中的草稿不丢焦点',
        );
        await page.getByTestId('diff-comment-cancel-btn').click();
        await page.getByTestId('diff-comment-confirm-discard-btn').click();
        await page.getByTestId('diff-refresh-stale-btn').click();
        await expect(page.getByTestId('diff-stale-file-strip')).toBeHidden();
      }

      // Click [打包发给执行器返工] -> starts rework turn, transitions comments to submitted, clears bar
      await page.getByTestId('diff-batch-submit-btn').click();
      await expect(page.getByTestId('diff-batch-rework-bar')).toBeHidden();

      const stats = await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S14StreamFixtureApi };
        return w.__CC_STREAM_FIXTURE__.getStats();
      });
      expect(stats.sentTurnCount).toBeGreaterThanOrEqual(1);
      expect(stats.lastPrompt).toContain('请根据以下 3 条 Diff 行内审阅意见返工修复');

      await assertZeroOverflow(page);
      expect(errors).toEqual([]);
    });

    if (!quadrant.isMobile) {
      test('Desktop external IDE handoff, EXTERNAL_IDE_NOT_FOUND -> Settings, and <1100px narrow drawer', async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        const { primaryTaskId } = await openPairedWorkspaceWithTwoTasks(page, quadrant);

        await page.evaluate((taskId) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S14StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-14-external-ide-and-responsive', {
            taskId,
          });
        }, primaryTaskId);

        await expect(page.getByTestId('diff-open-external-ide-btn')).toBeVisible();
        await page.getByTestId('diff-open-external-ide-btn').click();

        const statsAfterOpen = await page.evaluate(() => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S14StreamFixtureApi };
          return w.__CC_STREAM_FIXTURE__.getStats();
        });
        expect(statsAfterOpen.openedIdeRequests.length).toBeGreaterThanOrEqual(1);

        // Simulate missing IDE binary -> EXTERNAL_IDE_NOT_FOUND ErrorBanner -> opens Settings
        await page.evaluate(() => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S14StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.setExternalIdeMissing(true);
        });
        await page.getByTestId('diff-open-external-ide-btn').click();
        await expect(page.getByTestId('diff-ide-error-banner')).toBeVisible();
        await page.getByRole('button', { name: '前往设置更换 IDE' }).click();
        await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('doctor-settings-overlay')).toBeHidden();

        // Resize below 1100px (`960x900`) -> side-by-side SplitPane degrades to right slide-out drawer
        await page.setViewportSize({ width: 960, height: 900 });
        await expect(page.getByTestId('diff-inspector-panel')).toBeHidden();
        await page.getByTestId('task-header-diff-toggle-btn').click();
        const drawer = page.getByTestId('narrow-diff-inspector-drawer');
        await expect(drawer).toBeVisible();
        await expect(drawer).toHaveAttribute('data-overlay-variant', 'drawer');
        await expect(page.getByTestId('diff-inspector-panel')).toBeVisible();

        // Dirty comment inside `< 1100px` drawer triggers overlay dirty guard on Escape instead of silent data loss
        await page.getByTestId('diff-add-comment-btn-2-new').click();
        await page.getByTestId('diff-comment-textarea').fill('抽屉内未保存批注');
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
        await page.getByTestId('overlay-dirty-keep').click();
        await expect(page.getByTestId('diff-comment-textarea')).toHaveValue('抽屉内未保存批注');
        await page.keyboard.press('Escape');
        await page.getByTestId('overlay-dirty-discard').click();
        await expect(drawer).toBeHidden();

        await assertZeroOverflow(page);
        expect(errors).toEqual([]);
      });
    }
  });
}
