import fs from 'node:fs';
import path from 'node:path';
import { expect, test, type Page } from '@playwright/test';

const SCREENSHOT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';

interface Quadrant {
  name: string;
  fileSlug: string;
  theme: 'dark' | 'light';
  viewport: { width: number; height: number };
  isMobile: boolean;
  hasTouch: boolean;
}

const QUADRANTS: Quadrant[] = [
  {
    name: 'Desktop 1440x900 Dark',
    fileSlug: 'desktop-dark',
    theme: 'dark',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
  },
  {
    name: 'Desktop 1440x900 Light',
    fileSlug: 'desktop-light',
    theme: 'light',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
  },
  {
    name: 'iOS 390x844 Dark',
    fileSlug: 'ios-dark',
    theme: 'dark',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  },
  {
    name: 'iOS 390x844 Light',
    fileSlug: 'ios-light',
    theme: 'light',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  },
];

interface S28FixtureApi {
  seedPairedState: () => void;
  resetProjectsForHost: () => void;
  setTaskCreateLatencyMs: (ms: number) => void;
  setCronSaveLatencyMs: (ms: number) => void;
  seedVirtualHostFs: (
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
  ) => void;
  runScenarioTierSwitchAndOfflineVps: (step: 'tier0' | 'vps_stopped_on_tier0') => void;
  runScenarioS28CronCrudPreviewAndManualTrial: (hostId?: string) => void;
  runScenarioS28MissedWindowCoalesceZeroAvalanche: (opts?: {
    sleepHours?: number;
    hostId?: string;
  }) => void;
  runScenarioS28M3MilestoneExitAudit: (hostId?: string) => void;
}

async function assertZeroOverflow(page: Page) {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(hasOverflow).toBe(false);
}

async function assertM3MilestoneExitZeroFutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for M3 6/6 exit:
  // M4 Multi-Host Unified Inbox, 7-Column Global Kanban, Global Quota Dashboard,
  // Archive/Worktree GC Panel, and Cmd+K FTS5 palette MUST be 0% rendered!
  const forbiddenTexts = [
    '全局看板',
    '全局额度大盘',
    '统一收件箱',
    '统一待办收件箱',
    '归档与清理',
    'Worktree 清理',
    '全局检索',
  ];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
  // Verify Cmd/Ctrl+K does not open any M4 command palette stub
  await page.keyboard.press('Control+k');
  await page.keyboard.press('Meta+k');
  await expect(page.locator('[data-testid*="command-palette"]')).toHaveCount(0);
}

async function assertIosTouchAndInputSafety(page: Page, selector: string) {
  const result = await page.evaluate((sel) => {
    const root = document.querySelector(sel);
    if (!root) return { smallButtons: [] as string[], smallInputs: [] as string[] };
    const smallButtons: string[] = [];
    root.querySelectorAll('button').forEach((btn) => {
      const r = btn.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) return;
      if (r.height < 44 || r.width < 44) {
        smallButtons.push(
          `${btn.getAttribute('data-testid') || btn.textContent?.trim()}:${Math.round(r.width)}x${Math.round(r.height)}`,
        );
      }
    });
    const smallInputs: string[] = [];
    root.querySelectorAll('input, textarea').forEach((el) => {
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) return;
      const fs = Number.parseFloat(getComputedStyle(el).fontSize);
      if (fs < 16) {
        smallInputs.push(`${el.getAttribute('data-testid') || el.tagName}:${fs}px`);
      }
    });
    return { smallButtons, smallInputs };
  }, selector);
  expect(result.smallButtons, `iOS touch targets < 44px inside ${selector}`).toEqual([]);
  expect(result.smallInputs, `iOS input font-size < 16px inside ${selector}`).toEqual([]);
}

async function openCronOverlay(page: Page, isMobile: boolean) {
  if (isMobile) {
    const drawer = page.getByTestId('mobile-projects-drawer');
    if (!(await drawer.isVisible())) {
      await page.getByTestId('topbar-projects-toggle').click();
      await expect(drawer).toBeVisible();
    }
    const cronBtn = drawer.getByTestId('sidebar-cron-automation-btn');
    await expect(cronBtn).toBeVisible();
    await cronBtn.click();
  } else {
    const sidebar = page.getByTestId('project-sidebar');
    await expect(sidebar).toBeVisible();
    await sidebar.getByTestId('sidebar-cron-automation-btn').click();
  }
  await expect(page.getByTestId('cron-automation-overlay')).toBeVisible();
}

for (const quadrant of QUADRANTS) {
  test.describe(`S-28 4-Quadrant E2E (${quadrant.name})`, () => {
    test.use({
      viewport: quadrant.viewport,
      deviceScaleFactor: 2,
      isMobile: quadrant.isMobile,
      hasTouch: quadrant.hasTouch,
    });

    test(`UC-15 local Cron CRUD, 200ms preview, manual trial jump, 24h zero-avalanche & M3 6/6 exit (${quadrant.name})`, async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => {
        pageErrors.push(err.message);
      });

      await page.addInitScript((theme: 'dark' | 'light') => {
        localStorage.clear();
        localStorage.setItem('cc-agent-theme', theme);
        localStorage.setItem('cc-agent-theme-pref', theme);
      }, quadrant.theme);

      await page.goto('/');
      await page.waitForFunction(
        () => Boolean((window as unknown as { __CC_PAIRING_FIXTURE__?: S28FixtureApi }).__CC_PAIRING_FIXTURE__),
      );

      // Seed paired host & register 1 local project repository
      await page.evaluate(() => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S28FixtureApi })
          .__CC_PAIRING_FIXTURE__;
        api.seedPairedState();
        api.runScenarioTierSwitchAndOfflineVps('tier0');
        api.setTaskCreateLatencyMs(15);
        api.setCronSaveLatencyMs(15);
        api.seedVirtualHostFs([
          { path: '/Users/dev/cc-agent-rs', exists: true, isGitRepo: true, branch: 'main' },
        ]);
        api.runScenarioS28CronCrudPreviewAndManualTrial();
      });

      // Open project sidebar / mobile drawer and verify registered project + Cron entry button
      if (quadrant.isMobile) {
        await page.getByTestId('topbar-projects-toggle').click();
        await expect(page.getByTestId('mobile-projects-drawer')).toBeVisible();
        await expect(
          page.getByTestId('mobile-projects-drawer').getByTestId('sidebar-cron-automation-btn'),
        ).toBeVisible();
        // Verify mobile topbar is NOT crowded with Cron entry
        await expect(page.getByTestId('pairing-topbar')).not.toContainText('定时自动化');
      } else {
        await expect(page.getByTestId('project-sidebar')).toBeVisible();
      }

      // Register a project if none exists
      const sidebarRoot = quadrant.isMobile
        ? page.getByTestId('mobile-projects-drawer')
        : page.getByTestId('project-sidebar');
      if ((await sidebarRoot.locator('[data-testid^="project-item-"]').count()) === 0) {
        await sidebarRoot.getByTestId('sidebar-add-project-btn').click();
        await expect(page.getByTestId('add-project-overlay')).toBeVisible();
        if (quadrant.isMobile) {
          await page.getByTestId('project-add-tab-local').click();
        }
        await page.getByTestId('project-local-path-input').fill('/Users/dev/cc-agent-rs');
        await expect(page.getByTestId('project-preflight-git-ready')).toBeVisible();
        await page.getByTestId('project-register-submit-btn').click();
        await expect(page.getByTestId('add-project-overlay')).toBeHidden();
      }

      await assertM3MilestoneExitZeroFutureStubs(page);
      await assertZeroOverflow(page);

      // 1. Open Cron Automation Panel -> Empty state with single primary CTA
      await openCronOverlay(page, quadrant.isMobile);
      await expect(page.getByTestId('cron-empty-state')).toBeVisible();
      await assertZeroOverflow(page);

      // Verify exact 640px desktop modal width (`S-28` §4.1)
      if (!quadrant.isMobile) {
        const panelWidth = await page
          .locator('[data-testid="cron-automation-overlay"] [data-overlay-panel="true"]')
          .evaluate((el) => Number.parseFloat(getComputedStyle(el).width));
        expect(Math.round(panelWidth)).toBe(640);
      }

      // 2. Open Create Editor -> verify one-shot run_at validation + 5-field Cron invalid preflight
      await page.getByTestId('cron-empty-state').getByRole('button', { name: '新建定时任务' }).click();
      await expect(page.getByTestId('cron-job-editor-overlay')).toBeVisible();

      await page.getByTestId('cron-title-input').fill('工作日 09:00 回归测试巡检');
      await page.getByTestId('cron-prompt-input').fill('运行全量单元测试并汇总失败日志');

      // Check one-shot run_at past-date guard before switching back to standard 5-field Cron
      await page.getByTestId('cron-mode-run-at').click();
      await page.getByTestId('cron-run-at-input').fill('2020-01-01 08:00');
      await expect(page.getByTestId('cron-save-btn')).toBeDisabled();
      await expect(page.getByTestId('cron-job-editor-overlay')).toContainText(
        '一次性定时执行时间必须晚于当前时间',
      );
      await page.getByTestId('cron-mode-cron').click();

      await page.getByTestId('cron-expr-input').fill('invalid 6 * * * *');
      await page.waitForTimeout(260);
      await expect(page.getByTestId('cron-save-btn')).toBeDisabled();
      await expect(page.getByTestId('cron-job-editor-overlay')).toContainText(
        'Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）',
      );

      // Click `每日 09:00` quick preset -> future 3 fire times rendered in tabular-nums
      await page.getByTestId('cron-preset-daily-9am').click();
      await page.waitForTimeout(260);
      const previewItems = page.locator('[data-testid="cron-preview-times"] li');
      await expect(previewItems).toHaveCount(3);
      await expect(page.getByTestId('cron-save-btn')).toBeEnabled();

      // Verify iOS touch target >= 44px (primary Save >= 48px) and input font-size >= 16px on editor
      if (quadrant.isMobile) {
        await assertIosTouchAndInputSafety(page, '[data-testid="cron-job-editor-overlay"]');
        const saveHeight = await page
          .getByTestId('cron-save-btn')
          .evaluate((el) => Math.round(el.getBoundingClientRect().height));
        expect(saveHeight).toBeGreaterThanOrEqual(48);
      }
      await assertZeroOverflow(page);

      // Capture @2x screenshot of Cron Editor with 3 upcoming fire times
      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s28-cron-editor-${quadrant.fileSlug}.png`),
      });

      // Verify isDirty Escape guard -> keep editing -> Save CronJob
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
      await page.getByTestId('overlay-dirty-keep').click();
      await expect(page.getByTestId('overlay-dirty-guard')).toBeHidden();

      await page.getByTestId('cron-save-btn').click();
      await expect(page.getByTestId('cron-job-editor-overlay')).toBeHidden();
      await expect(page.getByTestId('cron-job-list')).toBeVisible();
      await expect(page.getByTestId('cron-automation-overlay')).toContainText(
        '工作日 09:00 回归测试巡检',
      );

      // Capture @2x screenshot of Cron Panel Ready list
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s28-cron-panel-${quadrant.fileSlug}.png`),
      });

      // Verify enable/disable toggle switch (`cron-toggle-*`) works cleanly off -> on
      const firstRow = page.locator('[data-testid^="cron-job-row-"]').first();
      const firstRowTestId = await firstRow.getAttribute('data-testid');
      const createdCronId = (firstRowTestId ?? '').replace('cron-job-row-', '');
      const toggleSwitch = page.getByTestId(`cron-toggle-${createdCronId}`);
      await toggleSwitch.click();
      await expect(toggleSwitch).toHaveAttribute('aria-checked', 'false');
      await toggleSwitch.click();
      await expect(toggleSwitch).toHaveAttribute('aria-checked', 'true');

      // 3. Trigger manual trial (`立即试跑`) -> history entry + `[跳转任务会话]` jumps directly into Task stream
      await page.getByTestId(`cron-trigger-now-${createdCronId}`).click();
      await expect(page.getByTestId('cron-trial-success-banner')).toBeVisible();
      await expect(page.getByTestId(`cron-history-list-${createdCronId}`)).toBeVisible();

      // Jump directly to created task session
      await page.getByTestId('cron-trial-jump-btn').click();
      await expect(page.getByTestId('cron-automation-overlay')).toBeHidden();
      await expect(page.getByTestId('stream-vlist')).toBeVisible();
      await expect(page.getByTestId('stream-vlist')).toContainText(
        '本地 Cron 立即试跑已派生独立 Worktree 任务并开始执行',
      );

      // 4. Scenario 28-2 & 28-3: 24h sleep zero-avalanche missed-window coalescing + M3 6/6 exit audit
      await page.evaluate(() => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S28FixtureApi })
          .__CC_PAIRING_FIXTURE__;
        api.runScenarioS28M3MilestoneExitAudit();
      });

      await openCronOverlay(page, quadrant.isMobile);
      await expect(page.getByTestId('cron-coalesced-badge-cron-hourly-queue')).toContainText(
        '开机合并补偿（错过 24 次已合并为 1 次）',
      );
      // Verify skip job has 0 runs and run_once job auto-disabled after 1 run
      await expect(page.getByTestId('cron-job-row-cron-hourly-skip')).toContainText('已运行 0 次');
      await expect(page.getByTestId('cron-job-row-cron-once-grace')).toContainText('已停用');

      // Expand coalesced history row and verify trigger badge
      await page.getByTestId('cron-history-toggle-cron-hourly-queue').click();
      await expect(page.getByTestId('cron-history-list-cron-hourly-queue')).toContainText(
        '开机合并补偿 · 错过 24 次合并为 1 次',
      );

      if (quadrant.isMobile) {
        await assertIosTouchAndInputSafety(page, '[data-testid="cron-automation-overlay"]');
      }
      await assertM3MilestoneExitZeroFutureStubs(page);
      await assertZeroOverflow(page);

      // Capture @2x screenshot of 24h Missed-Window Coalesced History
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s28-cron-coalesced-history-${quadrant.fileSlug}.png`),
      });

      // Verify Arm-to-Confirm delete on cron-hourly-skip
      const deleteBtn = page.getByTestId('cron-delete-cron-hourly-skip');
      await deleteBtn.click();
      await expect(deleteBtn).toContainText('确认删除（保留历史任务）');
      await deleteBtn.click();
      await expect(page.getByTestId('cron-job-row-cron-hourly-skip')).toHaveCount(0);

      // Jump into the coalesced task seeded by `runScenarioS28M3MilestoneExitAudit` and verify
      // ALL M3 (S-23..S-28) milestone exit surfaces are live & closed while M4 remains 0% rendered!
      await page
        .getByTestId('cron-history-list-cron-hourly-queue')
        .locator('[data-testid^="cron-jump-task-"]')
        .first()
        .click();
      await expect(page.getByTestId('cron-automation-overlay')).toBeHidden();
      await expect(page.getByTestId('stream-vlist')).toBeVisible();
      await expect(page.getByTestId('goal-hud-toggle-btn')).toBeVisible();
      await expect(page.getByTestId('plan-approval-card-plan-s24-v1')).toBeVisible();
      await expect(page.getByTestId('design-stream-state-badge').first()).toBeVisible();

      if (quadrant.isMobile) {
        await page.getByTestId('mobile-pane-tab-team').click();
      } else {
        await page.getByTestId('inspector-tab-team').click();
      }
      await expect(page.getByTestId('team-topology-panel')).toBeVisible();
      await expect(page.getByTestId('supervisor-section')).toBeVisible();

      if (quadrant.isMobile) {
        await page.getByTestId('mobile-pane-tab-design').click();
      } else {
        await page.getByTestId('inspector-tab-design').click();
      }
      await expect(page.getByTestId('design-gallery-panel')).toBeVisible();

      await assertM3MilestoneExitZeroFutureStubs(page);
      await assertZeroOverflow(page);

      expect(consoleErrors, 'Zero console.error allowed').toEqual([]);
      expect(pageErrors, 'Zero uncaught pageerror allowed').toEqual([]);
    });
  });
}
