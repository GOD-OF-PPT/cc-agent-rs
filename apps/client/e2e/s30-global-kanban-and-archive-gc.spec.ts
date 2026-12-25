import { expect, test, type Page } from '@playwright/test';
import path from 'node:path';

const ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';

interface S30FixtureWindow {
  __CC_PAIRING_FIXTURE__?: {
    reset: () => void;
    setHostOfflineForHost: (hostId: string, offline: boolean) => void;
    markWorktreeDirtyToctou: (hostId: string, taskId: string, reason?: string) => void;
    runScenarioS30GlobalKanban7ColumnsAndQuotaOverview: (opts?: { win11Offline?: boolean }) => void;
    runScenarioS30ArchiveTaskAndReversibleFilter: () => void;
    runScenarioS30WorktreeGcDirtyProtectionAndToctou: () => void;
  };
}

const QUADRANTS = [
  {
    name: 'desktop-dark',
    viewport: { width: 1440, height: 900 },
    theme: 'dark' as const,
    isMobile: false,
  },
  {
    name: 'desktop-light',
    viewport: { width: 1440, height: 900 },
    theme: 'light' as const,
    isMobile: false,
  },
  {
    name: 'ios-dark',
    viewport: { width: 390, height: 844 },
    theme: 'dark' as const,
    isMobile: true,
  },
  {
    name: 'ios-light',
    viewport: { width: 390, height: 844 },
    theme: 'light' as const,
    isMobile: true,
  },
];

async function assertZeroOverflow(page: Page) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(overflow).toBe(false);
}

async function assertZeroFutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for S-30: S-31..S-34 surfaces MUST remain 0% rendered!
  const forbiddenTexts = ['全局检索', 'Face ID', '安全基线自检', '导入 v1'];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

async function assertIosTouchTargets(page: Page, selector: string, minHeight: number) {
  const box = await page.locator(selector).first().boundingBox();
  expect(box).not.toBeNull();
  if (box) {
    expect(box.height).toBeGreaterThanOrEqual(minHeight);
    expect(box.width).toBeGreaterThanOrEqual(44);
  }
}

for (const q of QUADRANTS) {
  test(`S-30 Global 7-Col Kanban, Global Quota Dashboard & Dirty-Protected Worktree GC (${q.name})`, async ({
    browser,
  }) => {
    const context = await browser.newContext({
      viewport: q.viewport,
      deviceScaleFactor: 2,
      hasTouch: q.isMobile,
      isMobile: q.isMobile,
    });
    const page = await context.newPage();
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => pageErrors.push(String(err)));

    await page.addInitScript((theme: string) => {
      try {
        localStorage.setItem('cc-agent-theme', theme);
        localStorage.setItem('cc-agent-theme-pref', theme);
      } catch {
        // Ignore storage errors
      }
    }, q.theme);

    await page.goto('/?fixture=1');
    await expect(page.locator('html')).toHaveAttribute('data-theme', q.theme);

    // Seed Scenario 1: Dual-Host 7-Column Global Kanban + Multi-Host Quotas (Win11 offline cache stamp)
    await page.evaluate(() => {
      const fx = (window as unknown as S30FixtureWindow).__CC_PAIRING_FIXTURE__;
      fx?.runScenarioS30GlobalKanban7ColumnsAndQuotaOverview({ win11Offline: true });
    });

    // Verify Composer draft preservation across Kanban <-> Stream switches (`CS-07` / `S-30` §4.1)
    const draftText = 'S-30 看板与会话流切换草稿零丢失验证';
    if (q.isMobile) {
      await expect(page.getByTestId('mobile-root-tabbar')).toBeVisible();
      await assertIosTouchTargets(page, '[data-testid="mobile-root-tab-inbox"]', 44);
      await assertIosTouchTargets(page, '[data-testid="mobile-root-tab-sessions"]', 44);
      await assertIosTouchTargets(page, '[data-testid="mobile-root-tab-kanban"]', 44);
      await assertIosTouchTargets(page, '[data-testid="mobile-root-tab-quota"]', 44);
      await page.getByTestId('mobile-root-session-task-s30-mac-running').click();
      await page.getByTestId('stream-composer-textarea').fill(draftText);
      await page.getByTestId('task-header-mobile-back-btn').click();
      await page.getByTestId('mobile-root-tab-kanban').click();
    } else {
      await page.getByTestId('task-tree-item-task-s30-mac-running').click();
      await page.getByTestId('stream-composer-textarea').fill(draftText);
      await page.getByTestId('topbar-view-kanban-btn').click();
    }

    await expect(page.getByTestId('global-kanban-view')).toBeVisible();

    if (!q.isMobile) {
      // Desktop: all 7 columns visible & populated across MacBook-Pro + Win11-Workstation
      for (const colKey of [
        'queued',
        'planning',
        'awaiting_approval',
        'running',
        'paused_standby',
        'under_review',
        'concluded',
      ]) {
        await expect(page.getByTestId(`kanban-col-${colKey}`)).toBeVisible();
      }
      await expect(
        page.getByTestId('kanban-card-host-mac-studio-01-task-s30-mac-running'),
      ).toBeVisible();
      await expect(
        page.getByTestId('kanban-card-host-win11-workstation-02-task-s30-win-approval'),
      ).toBeVisible();
    } else {
      // Mobile iOS ③: host cards + 7 status pills (`>= 44px`), zero horizontal overflow
      await expect(page.getByTestId('kanban-mobile-hosts-strip')).toBeVisible();
      await expect(page.getByTestId('kanban-mobile-status-strip')).toBeVisible();
      await assertIosTouchTargets(page, '[data-testid="kanban-mobile-status-pill-running"]', 44);
      await expect(
        page.getByTestId('kanban-card-host-mac-studio-01-task-s30-mac-running'),
      ).toBeVisible();
    }

    await assertZeroOverflow(page);
    await assertZeroFutureStubs(page);

    // Screenshot 1: Cross-Host 7-Column Global Kanban
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s30-global-kanban-${q.name}.png`),
      fullPage: false,
    });

    // Verify jump back from Kanban to task stream preserves Composer draft verbatim (`< 16 ms`)
    await page.getByTestId('kanban-card-jump-host-mac-studio-01-task-s30-mac-running').click();
    await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(draftText);

    // Return to Kanban for Global Quota Dashboard, ArchiveTask & Worktree GC checks
    if (q.isMobile) {
      await page.getByTestId('task-header-mobile-back-btn').click();
      await page.getByTestId('mobile-root-tab-quota').click();
    } else {
      await page.getByTestId('topbar-view-kanban-btn').click();
      await page.getByTestId('kanban-open-quota-dashboard-btn').click();
    }

    await expect(page.getByTestId('global-quota-dashboard-content')).toBeVisible();
    await expect(page.getByTestId('global-quota-shared-guard-banner')).toBeVisible();
    await expect(page.getByTestId('global-quota-eq-opus-5.5')).toBeVisible();
    await expect(
      page.getByTestId('global-quota-offline-stamp-host-win11-workstation-02'),
    ).toBeVisible();

    await assertZeroOverflow(page);
    await assertZeroFutureStubs(page);

    // Screenshot 2: Global Quota Dashboard (Multi-Host + Offline Cache Stamp + Shared Guard)
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s30-global-quota-${q.name}.png`),
      fullPage: false,
    });

    // Navigate to Kanban to verify Scenario 2: ArchiveTask reversible filter
    if (q.isMobile) {
      await page.getByTestId('mobile-root-tab-kanban').click();
      await page.getByTestId('kanban-mobile-status-pill-concluded').click();
    } else {
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('global-quota-dashboard-content')).toHaveCount(0);
    }

    // Archived task is hidden by default; archive `task-s30-mac-done` -> disappears until toggled
    await expect(
      page.getByTestId('kanban-card-host-mac-studio-01-task-s30-mac-archived'),
    ).toHaveCount(0);
    await expect(
      page.getByTestId('kanban-card-host-mac-studio-01-task-s30-mac-done'),
    ).toBeVisible();
    await page.getByTestId('kanban-card-archive-host-mac-studio-01-task-s30-mac-done').click();
    await expect(
      page.getByTestId('kanban-card-host-mac-studio-01-task-s30-mac-done'),
    ).toHaveCount(0);

    // Toggle `[显示已归档]` -> shows both archived tasks -> unarchive `task-s30-mac-done`
    await page.getByTestId('kanban-toggle-show-archived').click();
    await expect(
      page.getByTestId('kanban-card-archived-badge-task-s30-mac-done'),
    ).toBeVisible();
    await page.getByTestId('kanban-card-archive-host-mac-studio-01-task-s30-mac-done').click();
    await expect(
      page.getByTestId('kanban-card-archived-badge-task-s30-mac-done'),
    ).toHaveCount(0);

    // Scenario 3: Dirty-Protected Worktree GC + TOCTOU + 3s Arm-to-Confirm Force Clean
    await page.evaluate(() => {
      const fx = (window as unknown as S30FixtureWindow).__CC_PAIRING_FIXTURE__;
      fx?.runScenarioS30WorktreeGcDirtyProtectionAndToctou();
    });
    await page.getByTestId('kanban-open-worktree-gc-btn').click();
    await expect(page.getByTestId('worktree-gc-content')).toBeVisible();
    await expect(page.getByTestId('gc-badge-safe-task-s30-mac-done')).toBeVisible();
    await expect(page.getByTestId('gc-badge-safe-task-s30-mac-archived')).toBeVisible();
    await expect(
      page.getByTestId('gc-badge-dirty-task-s30-mac-dirty-uncommitted'),
    ).toBeVisible();
    await expect(page.getByTestId('gc-badge-dirty-task-s30-mac-dirty-unpushed')).toBeVisible();

    if (q.isMobile) {
      await assertIosTouchTargets(page, '[data-testid="gc-batch-clean-safe-btn"]', 48);
    }

    await assertZeroOverflow(page);
    await assertZeroFutureStubs(page);

    // Screenshot 3: Archive & Space Governance (Dirty-Protected Worktree GC Overlay)
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s30-worktree-gc-${q.name}.png`),
      fullPage: false,
    });

    // Simulate live TOCTOU edit on `task-s30-mac-done` AFTER scan & BEFORE clicking clean ->
    // batch clean cleans only the still-clean `task-s30-mac-archived` and preserves the TOCTOU-dirty worktree!
    await page.evaluate(() => {
      const fx = (window as unknown as S30FixtureWindow).__CC_PAIRING_FIXTURE__;
      fx?.markWorktreeDirtyToctou(
        'host-mac-studio-01',
        'task-s30-mac-done',
        '外部 IDE 刚写入未提交代码改动（TOCTOU 实时脏检拦截）',
      );
    });

    // Batch safe clean (`force_dirty: false`) cleans ONLY truly clean worktree, skips TOCTOU-dirty + dirty rows!
    await page.getByTestId('gc-batch-clean-safe-btn').click();
    await expect(page.getByTestId('gc-execution-summary-banner')).toBeVisible();
    await expect(page.getByTestId('gc-row-task-s30-mac-archived')).toHaveCount(0);
    // TOCTOU-turned-dirty worktree is automatically promoted to amber dirty-protected and preserved intact!
    await expect(page.getByTestId('gc-badge-dirty-task-s30-mac-done')).toBeVisible();
    await expect(page.getByTestId('gc-row-task-s30-mac-dirty-uncommitted')).toBeVisible();
    await expect(page.getByTestId('gc-row-task-s30-mac-dirty-unpushed')).toBeVisible();

    // Explicit 2-step Arm-to-Confirm single-row force clean on dirty uncommitted worktree
    const forceBtn = page.getByTestId('gc-force-clean-task-s30-mac-dirty-uncommitted');
    await forceBtn.click();
    await expect(forceBtn).toContainText('再次点击确认永久删除脏目录');
    await expect(page.getByTestId('gc-row-task-s30-mac-dirty-uncommitted')).toBeVisible();
    await forceBtn.click();
    await expect(page.getByTestId('gc-row-task-s30-mac-dirty-uncommitted')).toHaveCount(0);
    // Remaining unpushed dirty worktree still untouched
    await expect(page.getByTestId('gc-row-task-s30-mac-dirty-unpushed')).toBeVisible();

    expect(consoleErrors).toEqual([]);
    expect(pageErrors).toEqual([]);
    await context.close();
  });
}
