import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S16_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S16PairingFixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  runScenarioOfflineSkippedAndSkew(step: 'skipped_with_draft' | 'major_mismatch' | 'minor_skew'): void;
}

interface S16StreamFixtureApi {
  seedScenario(scenarioId: string, options?: { taskId?: string }): void;
  setExternalDriftFiles(files: string[], taskId?: string): void;
  setGhAuthAvailable(available: boolean): void;
  setNextMergeConflictFiles(files: string[], taskId?: string): void;
  setHostOffline(offline: boolean): void;
  getStats(): {
    sentTurnCount: number;
    lastPrompt: string | null;
    openedExternalUrls: string[];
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
      __CC_PAIRING_FIXTURE__?: S16PairingFixtureApi;
      __CC_STREAM_FIXTURE__?: S16StreamFixtureApi;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });

  await page.evaluate(() => {
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S16PairingFixtureApi };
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

test.describe('S-16 Turn Private Checkpoint Rollback & 5-Policy Task Disposal (4 Quadrants)', () => {
  for (const q of QUADRANTS) {
    test.describe(q.name, () => {
      test.use({
        viewport: q.viewport,
        deviceScaleFactor: 2,
        isMobile: q.isMobile,
        hasTouch: q.hasTouch,
      });

      test(`Scenario 16.1 + Capability Skew: Clean Rollback, External Drift Guard & supports_turn_rollback == false (${q.key})`, async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        const taskId = await openPairedWorkspaceWithTask(page, q, 'S16 回滚与外部漂移守卫');

        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S16StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-16-rollback-clean-and-external-drift', {
            taskId: tid,
          });
        }, taskId);

        // 1. Clean Arm-to-Confirm rollback on Turn 2 with explicit B-05 disclosure
        const rbTurn2 = page.getByTestId('turn-rollback-btn-2');
        await expect(rbTurn2).toBeVisible();
        await rbTurn2.click();

        const confirmCard = page.getByTestId('rollback-confirm-card');
        await expect(confirmCard).toBeVisible();
        await expect(page.getByTestId('rollback-b05-disclosure')).toContainText('B-05');

        const confirmBtn = page.getByTestId('rollback-confirm-btn');
        if (q.isMobile) {
          const box = await confirmBtn.boundingBox();
          expect(box).not.toBeNull();
          expect(box!.height).toBeGreaterThanOrEqual(48);
          expect(box!.width).toBeGreaterThanOrEqual(44);
        }
        await confirmBtn.click();
        await expect(confirmBtn).toContainText('再次点击确认回滚');
        await confirmBtn.click();

        // Rolled-back attempt collapses & original prompt + @mention + image restore into Composer
        const toggle2 = page.getByTestId('rolled-back-attempt-toggle-2');
        await expect(toggle2).toBeVisible();
        await expect(toggle2).toContainText('已回滚的尝试（点击展开原记录）');
        await expect(page.getByTestId('rollback-restored-banner')).toContainText('已回滚至第 2 轮前');
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
          '补齐 External Drift Guard 与 5 策略交付收尾逻辑',
        );
        await expect(page.getByTestId('composer-mention-chip')).toContainText('disposal.rs');
        await expect(page.getByTestId('composer-image-chip')).toHaveCount(1);

        // Expand collapsed history read-only
        await toggle2.click();
        await expect(page.getByTestId('rolled-back-attempt-body-2')).toBeVisible();

        // 2. Simulate external IDE drift on Turn 1 -> ROLLBACK_EXTERNAL_DRIFT dual-strategy card
        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S16StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.setExternalDriftFiles(
            ['crates/cc-engine/src/checkpoint.rs', 'crates/cc-engine/src/disposal.rs'],
            tid,
          );
        }, taskId);

        const rbTurn1 = page.getByTestId('turn-rollback-btn-1');
        await expect(rbTurn1).toBeVisible();
        await rbTurn1.click();
        await page.getByTestId('rollback-confirm-btn').click();
        await page.getByTestId('rollback-confirm-btn').click();

        const driftCard = page.getByTestId('rollback-drift-card');
        await expect(driftCard).toBeVisible();
        await expect(page.getByTestId('rollback-drifted-file-item')).toHaveCount(2);
        const keepBtn = page.getByTestId('rollback-keep-external-btn');
        const forceBtn = page.getByTestId('rollback-force-overwrite-btn');
        await expect(keepBtn).toBeVisible();
        await expect(forceBtn).toBeVisible();

        if (q.isMobile) {
          const keepBox = await keepBtn.boundingBox();
          const forceBox = await forceBtn.boundingBox();
          expect(keepBox!.height).toBeGreaterThanOrEqual(48);
          expect(forceBox!.height).toBeGreaterThanOrEqual(48);
        }

        await assertZeroOverflow(page);
        await assertZeroFutureStubTabs(page);

        fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s16-rollback-drift-${q.key}.png`),
          fullPage: false,
        });

        // Choose safe [仅回滚其余文件（保留我的手改）] -> dirty-draft guard protects restored Turn 2 draft!
        await keepBtn.click();
        await expect(page.getByTestId('rolled-back-attempt-toggle-1')).toContainText('保留 2 个手改');
        await expect(page.getByTestId('rollback-dirty-draft-guard')).toBeVisible();
        await page.getByTestId('rollback-draft-overwrite-btn').click();
        await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
          '初始化私有 Git Tree 检查点模块并落盘元数据',
        );

        // 3. Capability Skew (`FD-6` §6.3): supports_turn_rollback == false hides rollback entry & `/undo`
        await page.evaluate((tid) => {
          const w = window as unknown as {
            __CC_PAIRING_FIXTURE__: S16PairingFixtureApi;
            __CC_STREAM_FIXTURE__: S16StreamFixtureApi;
          };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-16-rollback-clean-and-external-drift', {
            taskId: tid,
          });
          w.__CC_PAIRING_FIXTURE__.runScenarioOfflineSkippedAndSkew('minor_skew');
        }, taskId);

        await expect(page.getByTestId('turn-rollback-btn-2')).toHaveCount(0);
        await expect(page.getByTestId('turn-rollback-btn-1')).toHaveCount(0);

        const textarea = page.getByTestId('stream-composer-textarea');
        await textarea.fill('/');
        await expect(page.getByTestId('slash-popover')).toBeVisible();
        await expect(page.getByTestId('slash-option-undo')).toHaveCount(0);
        await expect(page.getByTestId('slash-option-doctor')).toBeVisible();

        expect(errors).toEqual([]);
      });

      test(`Scenario 16.2 + 16.3: create_pr, gh-less Compare PR Fallback & Merge Conflict Auto-Resolve (${q.key})`, async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        const taskId = await openPairedWorkspaceWithTask(page, q, 'S16 交付收尾与冲突消解');

        // 1. `create_pr` with `gh` available -> `pr_url`
        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S16StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-16-create-pr-and-compare-fallback', {
            taskId: tid,
          });
        }, taskId);

        await page.getByTestId('task-header-dispose-btn').click();
        await expect(page.getByTestId('task-disposal-overlay')).toBeVisible();
        await expect(page.getByTestId('disposal-inheritance-note')).toContainText('create_pr');
        await page.getByTestId('disposal-confirm-btn').click();
        await expect(page.getByTestId('disposal-open-pr-btn')).toBeVisible();
        await expect(page.getByTestId('disposal-result-url')).toContainText('/pull/116');
        await page.getByTestId('disposal-close-btn').click();
        await expect(page.getByTestId('task-disposal-overlay')).toBeHidden();

        // 2. `create_pr` without `gh` -> deterministic Compare PR URL fallback
        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S16StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-16-create-pr-and-compare-fallback', {
            taskId: tid,
          });
          w.__CC_STREAM_FIXTURE__.setGhAuthAvailable(false);
        }, taskId);

        await page.getByTestId('task-header-dispose-btn').click();
        await page.getByTestId('disposal-confirm-btn').click();
        await expect(page.getByTestId('disposal-compare-badge')).toContainText('已推送分支');
        await expect(page.getByTestId('disposal-open-compare-btn')).toContainText(
          '一键打开预填 Compare PR 页面',
        );
        await expect(page.getByTestId('disposal-result-url')).toContainText('/compare/');
        await page.getByTestId('disposal-close-btn').click();

        // 3. `merge` conflict -> `git merge --abort` + `DISPOSAL_MERGE_CONFLICT` recovery card
        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S16StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-16-merge-conflict-auto-resolve', {
            taskId: tid,
          });
        }, taskId);

        await page.getByTestId('task-header-dispose-btn').click();
        await expect(page.getByTestId('task-disposal-overlay')).toBeVisible();
        await page.getByTestId('disposal-policy-merge').click();
        await page.getByTestId('disposal-confirm-btn').click();

        await expect(page.getByTestId('disposal-conflict-banner')).toBeVisible();
        await expect(page.getByTestId('disposal-conflict-file-item')).toHaveCount(2);

        const autoResolveBtn = page.getByTestId('disposal-auto-resolve-btn');
        await expect(autoResolveBtn).toBeVisible();

        if (q.isMobile) {
          // B-01: Mobile conflict recovery MUST hide external IDE button (`count() === 0`)
          await expect(page.getByTestId('disposal-open-ide-btn')).toHaveCount(0);
          const btnBox = await autoResolveBtn.boundingBox();
          expect(btnBox).not.toBeNull();
          expect(btnBox!.height).toBeGreaterThanOrEqual(48);
          expect(btnBox!.width).toBeGreaterThanOrEqual(44);
        } else {
          await expect(page.getByTestId('disposal-open-ide-btn')).toBeVisible();
        }

        await assertZeroOverflow(page);
        await assertZeroFutureStubTabs(page);

        fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s16-disposal-conflict-${q.key}.png`),
          fullPage: false,
        });

        // Click `[派当前执行器自动解冲突并跑测试]` -> closes modal and dispatches rebase prompt turn
        await autoResolveBtn.click();
        await expect(page.getByTestId('task-disposal-overlay')).toBeHidden();
        await expect
          .poll(async () => {
            return page.evaluate(() => {
              const w = window as unknown as { __CC_STREAM_FIXTURE__: S16StreamFixtureApi };
              return w.__CC_STREAM_FIXTURE__.getStats().lastPrompt ?? '';
            });
          })
          .toContain('git rebase main');

        expect(errors).toEqual([]);
      });
    });
  }
});
