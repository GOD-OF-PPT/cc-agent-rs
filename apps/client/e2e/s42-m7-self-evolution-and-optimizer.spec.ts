import { test, expect, type Page } from '@playwright/test';
import * as fs from 'node:fs';
import * as path from 'node:path';

const SCREENSHOT_DIR = process.env.S01_SCREENSHOT_DIR || '';

async function setTheme(page: Page, theme: 'dark' | 'light') {
  await page.addInitScript((t) => {
    window.localStorage.setItem('cc-agent-theme', t);
    window.localStorage.setItem('cc-agent-theme-pref', t);
    if (document.documentElement) {
      document.documentElement.setAttribute('data-theme', t);
    }
  }, theme);
}

async function captureQuadrantScreenshot(page: Page, filename: string) {
  if (!SCREENSHOT_DIR) return;
  fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await page.screenshot({
    path: path.join(SCREENSHOT_DIR, filename),
    fullPage: false,
  });
}

async function assertNoHorizontalOverflow(page: Page) {
  const overflow = await page.evaluate(() => {
    const doc = document.documentElement;
    return doc.scrollWidth > doc.clientWidth + 1;
  });
  expect(overflow).toBe(false);
}

async function seedPairedM7Workspace(
  page: Page,
  opts?: { emptyFeatureTree?: boolean; withSandboxApproval?: boolean },
) {
  await page.evaluate((options) => {
    const ctrl = (
      window as unknown as {
        __CC_PAIRING_FIXTURE__?: {
          seedPairedState: () => void;
          runScenarioS42SeedFullM7Suite: (o?: {
            emptyFeatureTree?: boolean;
            withSandboxApproval?: boolean;
          }) => void;
        };
      }
    ).__CC_PAIRING_FIXTURE__;
    ctrl?.seedPairedState();
    ctrl?.runScenarioS42SeedFullM7Suite(options);
  }, opts);
}

test.describe('S-42 M7 Tier-3 Full Exit: System 1 Self-Evolution Memory + System 2 Self-Optimization Console (4 Quadrants)', () => {
  for (const theme of ['dark', 'light'] as const) {
    test(`Desktop 1440x900 (${theme}): System 1 memory + MGM pill, System 2 3-level tree, 6-role stepper, Findings, 3-tier Diff, inline approval, Unified Inbox proposal & /feedback`, async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: { width: 1440, height: 900 },
        deviceScaleFactor: 2,
      });
      const page = await context.newPage();
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => consoleErrors.push(err.message));

      await setTheme(page, theme);
      await page.goto('/');
      await expect(page.getByTestId('home-empty-state')).toBeVisible();
      await seedPairedM7Workspace(page);

      await expect(page.getByTestId('topbar-self-evolution-memory-btn')).toBeVisible();
      await expect(page.getByTestId('topbar-project-optimizer-btn')).toBeVisible();

      // 1. Verify System 1 (S-39): Memory Console (14-slot bar, all 5 categories, RSI rollback, 3-tier rotation chain)
      await page.getByTestId('topbar-self-evolution-memory-btn').click();
      await expect(page.getByTestId('self-evolution-memory-overlay')).toBeVisible();
      await expect(page.getByTestId('memory-budget-counter')).toContainText('14');
      await expect(page.getByTestId('memory-item-concise-chinese-first')).toBeVisible();

      // Switch across all 5 memory categories
      for (const tabId of [
        'expression_defect',
        'defect_guardrail',
        'portable_skill',
        'project_norm',
        'persona_style',
      ] as const) {
        await page.getByTestId(`memory-tab-${tabId}`).click();
        await expect(page.getByTestId('memory-items-list')).toBeVisible();
      }

      // RSI version tree & rollback (Arm-to-Confirm: 1st click arms, 2nd click confirms)
      await page.getByTestId('memory-revisions-toggle-concise-chinese-first').click();
      await expect(page.getByTestId('memory-revisions-list-concise-chinese-first')).toBeVisible();
      const rollbackBtn = page.getByTestId('memory-rollback-concise-chinese-first-v1');
      await rollbackBtn.click();
      await rollbackBtn.click();
      await expect(page.getByTestId('memory-item-concise-chinese-first')).toContainText('v3');

      // 3-tier distillation rotation chain editor
      await page.getByTestId('memory-toggle-rotation-btn').click();
      await expect(page.getByTestId('memory-rotation-editor')).toBeVisible();

      await assertNoHorizontalOverflow(page);
      if (theme === 'dark') {
        await captureQuadrantScreenshot(page, 's42-memory-bridge-desktop-dark.png');
      }
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('self-evolution-memory-overlay')).toBeHidden();

      // 1b. Verify Composer MGM routing pill + `/feedback` slash menu & unconditional submission
      const composer = page.getByTestId('stream-composer-textarea');
      if (!(await composer.isVisible())) {
        const firstTaskRow = page.locator('[data-testid^="task-row-"]').first();
        if (await firstTaskRow.isVisible()) {
          await firstTaskRow.click();
        }
      }
      await expect(composer).toBeVisible();
      await expect(page.getByTestId('mgm-routing-pill')).toBeVisible();
      await expect(page.getByTestId('mgm-routing-pill')).toContainText('Codex');
      await expect(page.getByTestId('mgm-routing-pill')).toContainText('92%');

      await composer.fill('/feed');
      await expect(page.getByTestId('slash-popover')).toBeVisible();
      await expect(page.getByTestId('slash-option-feedback')).toBeVisible();
      await composer.fill('/feedback 桌面端四重门禁根因摘录应默认高亮错误行');
      await page.getByTestId('stream-composer-submit').click();
      await expect(page.getByTestId('session-reset-banner')).toContainText(
        '已写入项目自优化问题池',
      );

      // 2. Verify System 2 (S-42): Project Optimization Console — Ready 2-column Desktop view
      await page.getByTestId('topbar-project-optimizer-btn').click();
      await expect(page.getByTestId('project-optimization-overlay')).toBeVisible();
      await expect(page.getByTestId('optimizer-foundation-bridge-pill')).toContainText(
        '已桥接 System 1 个人自进化记忆底座',
      );
      await expect(page.getByTestId('optimizer-feature-tree')).toBeVisible();
      await expect(page.getByTestId('optimizer-micro-spec-deck')).toBeVisible();
      await expect(page.locator('[data-testid^="optimizer-spec-card-"]').first()).toBeVisible();
      await page.getByTestId('optimizer-node-l3-inbox-merge-card').click();
      await expect(page.getByTestId('optimizer-spec-card-l3-inbox-merge-card')).toBeVisible();
      await expect(page.getByTestId('optimizer-six-role-stepper')).toBeVisible();
      await expect(page.getByTestId('optimizer-four-gates-grid')).toBeVisible();
      await assertNoHorizontalOverflow(page);
      await captureQuadrantScreenshot(page, `s42-optimizer-ready-desktop-${theme}.png`);

      // Switch through Findings Backlog -> verify user `/feedback` item & poison pill filter
      await page.getByTestId('optimizer-tab-findings').click();
      await expect(page.getByTestId('optimizer-findings-section')).toBeVisible();
      await expect(page.getByTestId('optimizer-findings-section')).toContainText(
        '桌面端四重门禁根因摘录应默认高亮错误行',
      );
      await page.getByTestId('optimizer-finding-filter-skipped_poison_pill').click();
      await expect(page.getByTestId('optimizer-findings-section')).toContainText('毒丸隔离');
      await page.getByTestId('optimizer-finding-filter-all').click();

      // Switch to 3-Tier Diff viewer & verify Tier 1 -> Tier 2 -> Tier 3 badges across runs
      await page.getByTestId('optimizer-tab-diff').click();
      await expect(page.getByTestId('optimizer-diff-tier-badge')).toContainText('Tier 1 实时');
      const runButtons = page.locator('[data-testid^="optimizer-run-pill-"]');
      await runButtons.nth(1).click();
      await expect(page.getByTestId('optimizer-diff-tier-badge')).toContainText('Tier 2 快照');
      await runButtons.nth(2).click();
      await expect(page.getByTestId('optimizer-diff-tier-badge')).toContainText('Tier 3 提交回填');
      await runButtons.nth(0).click();
      await expect(page.getByTestId('optimizer-diff-tier-badge')).toContainText('Tier 1 实时');

      // Open nested Role Override drawer -> verify BOTH Cancel button & Escape `isDirty` guard + Escape isolation
      await page.getByTestId('optimizer-open-config-btn').click();
      await expect(page.getByTestId('optimizer-config-drawer')).toBeVisible();
      await page.getByTestId('optimizer-cfg-cron-input').fill('30 4 * * *');
      await page.getByTestId('optimizer-cfg-cancel-btn').click();
      await expect(page.getByTestId('overlay-dirty-keep')).toBeVisible();
      await page.getByTestId('overlay-dirty-keep').click();
      await expect(page.getByTestId('optimizer-config-drawer')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('overlay-dirty-discard')).toBeVisible();
      await page.getByTestId('overlay-dirty-discard').click();
      await expect(page.getByTestId('optimizer-config-drawer')).toBeHidden();
      await expect(page.getByTestId('project-optimization-overlay')).toBeVisible();

      // Test Cooldown Guard + OPTIMIZER_NODE_IN_COOLDOWN & OPTIMIZER_GATE_FAILED ErrorBanner recovery
      await page.getByTestId('optimizer-tab-specs').click();
      await page.getByTestId('optimizer-node-l3-mailbox-revoke').click();
      await expect(page.getByTestId('optimizer-cooldown-guard')).toContainText('退避冷却期');
      await page.getByTestId('optimizer-guard-switch-cold-btn').click();

      await page.evaluate(() => {
        const ctrl = (
          window as unknown as {
            __CC_PAIRING_FIXTURE__?: {
              setOptimizerScenario: (mode: string) => void;
            };
          }
        ).__CC_PAIRING_FIXTURE__;
        ctrl?.setOptimizerScenario('cooldown');
      });
      await page.getByTestId('optimizer-auto-run-btn').click();
      await expect(page.getByTestId('optimizer-error-banner')).toHaveAttribute(
        'data-error-code',
        'OPTIMIZER_NODE_IN_COOLDOWN',
      );

      await page.evaluate(() => {
        const ctrl = (
          window as unknown as {
            __CC_PAIRING_FIXTURE__?: {
              setOptimizerScenario: (mode: string) => void;
            };
          }
        ).__CC_PAIRING_FIXTURE__;
        ctrl?.setOptimizerScenario('gate_failed');
      });
      await page.getByTestId('optimizer-auto-run-btn').click();
      await expect(page.getByTestId('optimizer-error-banner')).toHaveAttribute(
        'data-error-code',
        'OPTIMIZER_GATE_FAILED',
      );
      await page.getByTestId('optimizer-view-gate-diff-btn').click();
      await expect(page.getByTestId('optimizer-diff-section')).toBeVisible();

      await page.evaluate(() => {
        const ctrl = (
          window as unknown as {
            __CC_PAIRING_FIXTURE__?: {
              setOptimizerScenario: (mode: string) => void;
            };
          }
        ).__CC_PAIRING_FIXTURE__;
        ctrl?.setOptimizerScenario('ready');
      });

      // Close Optimizer Console cleanly via Escape
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('project-optimization-overlay')).toBeHidden();

      // 3. Verify Unified Inbox review_ready merge proposal card + inline Diff + peer settlement race
      await page.getByTestId('topbar-unified-inbox-btn').click();
      await expect(page.getByTestId('unified-inbox-overlay')).toBeVisible();
      await expect(page.getByTestId('inbox-optimization-proposals')).toBeVisible();
      const firstProposalCard = page.locator('[data-testid^="inbox-proposal-card-"]').first();
      await expect(firstProposalCard).toBeVisible();
      const proposalTestId = await firstProposalCard.getAttribute('data-testid');
      const runId = proposalTestId?.replace('inbox-proposal-card-', '') ?? '';
      await page.getByTestId(`inbox-proposal-diff-toggle-${runId}`).click();
      await expect(page.getByTestId(`inbox-proposal-diff-body-${runId}`)).toContainText('Tier 1');
      await assertNoHorizontalOverflow(page);
      await captureQuadrantScreenshot(page, `s42-inbox-proposal-desktop-${theme}.png`);

      // Simulate remote Mac Studio merging the proposal while Inbox is open -> calm settled banner, ZERO ErrorBanner!
      await page.evaluate((targetRunId) => {
        const ctrl = (
          window as unknown as {
            __CC_PAIRING_FIXTURE__?: {
              simulateRemoteOptimizationProposalSettled: (
                id: string,
                disposition: 'merged' | 'discarded',
                actor?: string,
              ) => void;
            };
          }
        ).__CC_PAIRING_FIXTURE__;
        ctrl?.simulateRemoteOptimizationProposalSettled(targetRunId, 'merged', 'Mac Studio');
      }, runId);
      await expect(page.getByTestId(`inbox-proposal-settled-${runId}`)).toContainText(
        '已由 Mac Studio 批准合入',
      );
      await expect(page.getByTestId('inbox-action-error-banner')).toHaveCount(0);

      await page.keyboard.press('Escape');

      // 4. Test Empty Feature Tree init
      await seedPairedM7Workspace(page, { emptyFeatureTree: true });
      await page.getByTestId('topbar-project-optimizer-btn').click();
      await expect(page.getByTestId('optimizer-empty-state')).toContainText(
        '当前项目尚未建立三级功能树',
      );
      await page.getByTestId('optimizer-init-builtin-btn').click();
      await expect(page.getByTestId('optimizer-feature-tree')).toBeVisible();
      await page.keyboard.press('Escape');

      expect(consoleErrors).toEqual([]);
      await context.close();
    });

    test(`iOS PWA 390x844 (${theme}): segmented 4-tab Optimizer console, >= 44px touch targets, >= 48px inline approval & Inbox proposal buttons & zero horizontal overflow`, async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: { width: 390, height: 844 },
        deviceScaleFactor: 2,
        hasTouch: true,
        isMobile: true,
      });
      const page = await context.newPage();
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => consoleErrors.push(err.message));

      await setTheme(page, theme);
      await page.goto('/');
      await expect(page.getByTestId('home-empty-state')).toBeVisible();
      await seedPairedM7Workspace(page, { withSandboxApproval: true });

      // Open Optimizer console on iOS 390x844
      await page.getByTestId('topbar-project-optimizer-btn').click();
      await expect(page.getByTestId('project-optimization-overlay')).toBeVisible();
      await expect(page.getByTestId('optimizer-mobile-tabs')).toBeVisible();
      await expect(page.getByTestId('optimizer-foundation-bridge-pill')).toContainText(
        '已桥接 System 1 个人自进化记忆底座',
      );
      await expect(page.getByTestId('optimizer-inline-approval-card')).toBeVisible();

      // Verify both inline sandbox approval buttons meet >= 48px iOS height (`CS-06`)
      const inlineRejectBox = await page.getByTestId('optimizer-inline-reject-btn').boundingBox();
      const inlineApproveBox = await page.getByTestId('optimizer-inline-approve-btn').boundingBox();
      expect(inlineRejectBox).not.toBeNull();
      expect(inlineApproveBox).not.toBeNull();
      expect(inlineRejectBox!.height).toBeGreaterThanOrEqual(48);
      expect(inlineApproveBox!.height).toBeGreaterThanOrEqual(48);

      // Verify all 4 segmented tabs meet >= 44px touch height
      for (const tabKey of ['tree', 'pipeline', 'findings', 'diff'] as const) {
        const btn = page.getByTestId(`optimizer-mobile-tab-${tabKey}`);
        const box = await btn.boundingBox();
        expect(box).not.toBeNull();
        expect(box!.height).toBeGreaterThanOrEqual(44);
      }

      await assertNoHorizontalOverflow(page);
      await captureQuadrantScreenshot(page, `s42-optimizer-ready-ios-${theme}.png`);

      // Approve inline sandbox tool approval while on Diff tab -> seamlessly reaches review_ready!
      await page.getByTestId('optimizer-mobile-tab-diff').click();
      await expect(page.getByTestId('optimizer-diff-scroll-container')).toBeVisible();
      await page.getByTestId('optimizer-inline-approve-btn').click();
      await expect(page.getByTestId('optimizer-inline-approval-card')).toBeHidden();
      await expect(page.getByTestId('optimizer-proposal-disposal-bar')).toBeVisible();
      await assertNoHorizontalOverflow(page);

      // Close Optimizer overlay
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('project-optimization-overlay')).toBeHidden();

      // Open iOS Memory console screenshot in light mode
      if (theme === 'light') {
        await page.getByTestId('topbar-self-evolution-memory-btn').click();
        await expect(page.getByTestId('self-evolution-memory-overlay')).toBeVisible();
        await assertNoHorizontalOverflow(page);
        await captureQuadrantScreenshot(page, 's42-memory-bridge-ios-light.png');
        await page.keyboard.press('Escape');
      }

      // Open iOS embedded Unified Inbox tab -> check review_ready proposal buttons >= 48px & Discard left / Approve right
      await page.getByTestId('mobile-root-tab-inbox').click();
      await expect(page.getByTestId('unified-inbox-embedded')).toBeVisible();
      const firstProposalCard = page.locator('[data-testid^="inbox-proposal-card-"]').first();
      await expect(firstProposalCard).toBeVisible();
      const proposalTestId = await firstProposalCard.getAttribute('data-testid');
      const runId = proposalTestId?.replace('inbox-proposal-card-', '') ?? '';

      const discardBtn = page.getByTestId(`inbox-proposal-discard-${runId}`);
      const approveBtn = page.getByTestId(`inbox-proposal-approve-${runId}`);
      const discardBox = await discardBtn.boundingBox();
      const approveBox = await approveBtn.boundingBox();
      expect(discardBox).not.toBeNull();
      expect(approveBox).not.toBeNull();
      expect(discardBox!.height).toBeGreaterThanOrEqual(48);
      expect(approveBox!.height).toBeGreaterThanOrEqual(48);
      expect(discardBox!.x).toBeLessThan(approveBox!.x);

      await assertNoHorizontalOverflow(page);
      await firstProposalCard.scrollIntoViewIfNeeded();
      await captureQuadrantScreenshot(page, `s42-inbox-proposal-ios-${theme}.png`);

      expect(consoleErrors).toEqual([]);
      await context.close();
    });
  }
});
