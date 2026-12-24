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

interface S24PairingFixtureApi {
  seedPairedState: () => void;
  resetProjectsForHost: () => void;
  setTaskCreateLatencyMs: (ms: number) => void;
  seedVirtualHostFs: (
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
  ) => void;
  runScenarioTierSwitchAndOfflineVps: (step: 'tier0' | 'vps_stopped_on_tier0') => void;
  setPlanDecisionLatencyMs: (ms: number) => void;
  runScenarioS24SubmitPlan4StepDag: (
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollablePrecedingTurns?: boolean; planId?: string },
  ) => void;
  runScenarioS24RemoteIphoneApprovePlan: (
    planId?: string,
    taskId?: string,
    hostId?: string,
  ) => void;
  runScenarioS24OfflinePlanAlreadyDecided: (restoredDraft?: string, hostId?: string) => void;
}

async function assertZeroOverflow(page: Page) {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(hasOverflow).toBe(false);
}

async function assertZeroFutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for S-24:
  // S-25 Team Templates & Supervision tab, S-26 Supervisor alert bar,
  // S-27 Design Artifacts tab, S-28 Cron panel, and M4 Multi-Host Kanban MUST be 0% rendered!
  const forbiddenTexts = [
    '团队与监督',
    '团队模板',
    '设计稿',
    '定时自动化',
    '全局看板',
    '全局额度大盘',
  ];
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

async function closeProjectsIfMobile(page: Page, isMobile: boolean) {
  if (isMobile) {
    const drawer = page.getByTestId('mobile-projects-drawer');
    if (await drawer.isVisible()) {
      await page.keyboard.press('Escape');
      await expect(drawer).toBeHidden();
    }
  }
}

async function bootstrapS24Task(page: Page, q: Quadrant) {
  await page.addInitScript((theme: string) => {
    window.localStorage.clear();
    window.localStorage.setItem('cc-agent-theme', theme);
    window.localStorage.setItem('cc-agent-theme-pref', theme);
  }, q.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: unknown;
      __CC_STREAM_FIXTURE__?: unknown;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });
  await page.evaluate(() => {
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S24PairingFixtureApi };
    w.__CC_PAIRING_FIXTURE__.seedPairedState();
    w.__CC_PAIRING_FIXTURE__.resetProjectsForHost();
    w.__CC_PAIRING_FIXTURE__.setTaskCreateLatencyMs(10);
    w.__CC_PAIRING_FIXTURE__.setPlanDecisionLatencyMs(15);
    w.__CC_PAIRING_FIXTURE__.seedVirtualHostFs([
      { path: '/Users/gordon/workspace/cc-agent-rs', exists: true, isGitRepo: true, branch: 'main' },
    ]);
    w.__CC_PAIRING_FIXTURE__.runScenarioTierSwitchAndOfflineVps('vps_stopped_on_tier0');
  });

  await expect(page.getByTestId('topbar-projects-toggle')).toBeVisible();
  await ensureProjectsVisible(page, q.isMobile);
  await page.getByTestId('sidebar-add-project-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeVisible();
  if (q.isMobile) {
    await page.getByTestId('project-add-tab-local').click();
  }
  await page.getByTestId('project-local-path-input').fill('/Users/gordon/workspace/cc-agent-rs');
  await expect(page.getByTestId('project-preflight-git-ready')).toBeVisible();
  await page.getByTestId('project-register-submit-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeHidden();

  await ensureProjectsVisible(page, q.isMobile);
  await page.getByTestId('project-new-task-btn-proj-001').click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-executor-claude').click();
  await page
    .getByTestId('create-task-title-input')
    .fill('S-24 本地 rmcp 隔离服务与 4 步 DAG 计划确认');
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await closeProjectsIfMobile(page, q.isMobile);
  await expect(page.getByTestId('engineering-stream-workspace')).toBeVisible();
}

for (const q of QUADRANTS) {
  test.describe(`S-24 Local rmcp & 4-Step DAG PlanApprovalCard · ${q.name}`, () => {
    test.use({
      viewport: q.viewport,
      deviceScaleFactor: 2,
      isMobile: q.isMobile,
      hasTouch: q.hasTouch,
    });

    test('renders 4-step DAG card, CS-06 button geometry, IME/Esc editor, sticky HUD banner, iPhone race convergence & offline skip', async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => pageErrors.push(String(err)));

      await bootstrapS24Task(page, q);
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      // 1. Orchestrator submits 4-step DAG plan (`plan-s24-v1`) with scrollable preceding history
      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S24PairingFixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS24SubmitPlan4StepDag(undefined, undefined, {
          seedScrollablePrecedingTurns: true,
          planId: 'plan-s24-v1',
        });
      });

      const v1Card = page.getByTestId('plan-approval-card-plan-s24-v1');
      await expect(v1Card).toBeVisible();
      await expect(page.getByTestId('plan-step-plan-s24-v1-1')).toBeVisible();
      await expect(page.getByTestId('plan-step-plan-s24-v1-4')).toBeVisible();
      await expect(page.getByTestId('plan-step-deps-plan-s24-v1-3')).toContainText('前置 #1, #2');
      await expect(page.getByTestId('plan-step-artifact-plan-s24-v1-2')).toContainText(
        'art-hero-blake3-9f2c8a1d4e7b',
      );

      // Verify CS-06 Reject LEFT, Approve RIGHT geometry & mobile >= 48px target height
      const reviseToggle = page.getByTestId('plan-revise-toggle-btn-plan-s24-v1');
      const approveBtn = page.getByTestId('plan-approve-btn-plan-s24-v1');
      const reviseBox = await reviseToggle.boundingBox();
      const approveBox = await approveBtn.boundingBox();
      expect(reviseBox).not.toBeNull();
      expect(approveBox).not.toBeNull();
      if (reviseBox && approveBox) {
        expect(reviseBox.x).toBeLessThan(approveBox.x);
        if (q.isMobile) {
          expect(reviseBox.height).toBeGreaterThanOrEqual(48);
          expect(approveBox.height).toBeGreaterThanOrEqual(48);
        }
      }

      // 2. Open revision feedback editor, verify empty guard, mobile >= 16px font, IME guard & Esc draft preservation
      await reviseToggle.click();
      const feedbackInput = page.getByTestId('plan-feedback-input-plan-s24-v1');
      await expect(feedbackInput).toBeVisible();
      await expect(page.getByTestId('plan-submit-revise-btn-plan-s24-v1')).toBeDisabled();

      if (q.isMobile) {
        const fontSizePx = await feedbackInput.evaluate((el) =>
          Number.parseFloat(getComputedStyle(el).fontSize),
        );
        expect(fontSizePx).toBeGreaterThanOrEqual(16);
      }

      // Type valid Chinese revision feedback & verify scoped localStorage persistence
      await feedbackInput.fill('请在第 3 步补充跨任务越权与符号链接逃逸回归测试');
      await expect(page.getByTestId('plan-submit-revise-btn-plan-s24-v1')).toBeEnabled();

      // IME composition guard: Enter/Meta+Enter during composition MUST NOT submit
      await feedbackInput.dispatchEvent('compositionstart');
      await feedbackInput.press('ControlOrMeta+Enter');
      await feedbackInput.dispatchEvent('compositionend');
      await expect(v1Card).toHaveAttribute('data-plan-status', 'pending_approval');

      // Esc collapses editor WITHOUT losing draft and restores focus to revise toggle
      await feedbackInput.press('Escape');
      await expect(page.getByTestId('plan-feedback-editor-plan-s24-v1')).toBeHidden();
      if (!q.isMobile) {
        const activeTestId = await page.evaluate(() =>
          document.activeElement?.getAttribute('data-testid'),
        );
        expect(activeTestId).toBe('plan-revise-toggle-btn-plan-s24-v1');
      }

      // Re-open editor (draft restored verbatim), scroll card action bar cleanly into view, and capture @2x Screenshot 1
      await reviseToggle.click();
      await expect(feedbackInput).toHaveValue('请在第 3 步补充跨任务越权与符号链接逃逸回归测试');
      await page.getByTestId('stream-vlist-viewport').evaluate((el) => {
        el.scrollTop = el.scrollHeight;
        el.dispatchEvent(new Event('scroll'));
      });
      await expect(approveBtn).toBeVisible();
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s24-plan-dag-card-and-feedback-${q.fileSlug}.png`),
      });

      // 3. Submit revision -> v1 converges to `revision_requested`, orchestrator submits revised `plan-s24-rev2`
      await page.getByTestId('plan-submit-revise-btn-plan-s24-v1').click();
      await expect(v1Card).toHaveAttribute('data-plan-status', 'revision_requested');
      const rev2Card = page.getByTestId('plan-approval-card-plan-s24-rev2');
      await expect(rev2Card).toBeVisible();

      // 4. Dual-device race: user opens rev2 feedback editor & types unsent draft while iPhone 16 Pro approves rev2
      await page.getByTestId('plan-revise-toggle-btn-plan-s24-rev2').click();
      await page
        .getByTestId('plan-feedback-input-plan-s24-rev2')
        .fill('待提交补充：验证 Windows 本地管道回环令牌');

      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S24PairingFixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS24RemoteIphoneApprovePlan('plan-s24-rev2');
      });

      // Smooth convergence: resolved bar + 5s copyable draft + ZERO red ErrorBanner
      await expect(rev2Card).toHaveAttribute('data-plan-status', 'approved');
      await expect(page.getByTestId('plan-heading-plan-s24-rev2')).toContainText(
        '已由 iPhone 16 Pro 批准计划并继续执行',
      );
      await expect(page.getByTestId('plan-error-banner-plan-s24-rev2')).toHaveCount(0);
      await expect(page.getByTestId('plan-race-draft-plan-s24-rev2')).toBeVisible();
      await expect(page.getByTestId('plan-race-draft-plan-s24-rev2')).toContainText(
        '待提交补充：验证 Windows 本地管道回环令牌',
      );

      // Verify resolved card expand/collapse toggle (`userToggled` immunity)
      await page.getByTestId('plan-toggle-details-btn-plan-s24-rev2').click();
      await expect(page.getByTestId('plan-step-list-plan-s24-rev2')).toBeVisible();

      // 5. Submit `plan-s24-v3`, scroll up so `plan-s24-v3` is out of viewport while `plan-s24-rev2` race-resolved bar stays visible
      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S24PairingFixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS24SubmitPlan4StepDag(undefined, undefined, {
          seedScrollablePrecedingTurns: false,
          planId: 'plan-s24-v3',
        });
      });
      await expect(page.getByTestId('plan-approval-card-plan-s24-v3')).toBeVisible();

      // Scroll viewport up so `plan-s24-v3` exits viewport -> StickyPlanBanner appears above Composer (`--z-hud`)
      const viewportEl = page.getByTestId('stream-vlist-viewport');
      await viewportEl.evaluate((el) => {
        el.scrollTop = 0;
        el.dispatchEvent(new Event('scroll'));
      });
      const stickyBanner = page.getByTestId('sticky-plan-banner');
      await expect(stickyBanner).toBeVisible();
      await expect(page.getByTestId('sticky-plan-jump-btn')).toBeVisible();
      await expect(page.getByTestId('sticky-plan-approve-btn')).toBeVisible();

      // Scroll down slightly until `plan-s24-rev2` race card is visible while `plan-s24-v3` remains below viewport
      await page.evaluate(() => {
        const vp = document.querySelector<HTMLElement>('[data-testid="stream-vlist-viewport"]');
        if (!vp) return;
        const rev2 = document.querySelector<HTMLElement>(
          '[data-testid="plan-approval-card-plan-s24-rev2"]',
        );
        if (rev2) {
          const vpRect = vp.getBoundingClientRect();
          const rev2Rect = rev2.getBoundingClientRect();
          const targetTop = Math.max(0, vp.scrollTop + (rev2Rect.top - vpRect.top) - 24);
          vp.scrollTop = targetTop;
          vp.dispatchEvent(new Event('scroll'));
        }
      });

      // Ensure sticky banner stays visible (if viewport was tall enough to show v3, scroll up to 0 so sticky banner is guaranteed)
      if (!(await stickyBanner.isVisible())) {
        await viewportEl.evaluate((el) => {
          el.scrollTop = 0;
          el.dispatchEvent(new Event('scroll'));
        });
        await expect(stickyBanner).toBeVisible();
      }

      // Assert StickyPlanBanner and both action buttons are 100% unclipped inside the viewport (especially on iOS 390x844)
      const stickyBox = await stickyBanner.boundingBox();
      const stickyJumpBox = await page.getByTestId('sticky-plan-jump-btn').boundingBox();
      const stickyApproveBox = await page.getByTestId('sticky-plan-approve-btn').boundingBox();
      expect(stickyBox).not.toBeNull();
      expect(stickyJumpBox).not.toBeNull();
      expect(stickyApproveBox).not.toBeNull();
      if (stickyBox && stickyJumpBox && stickyApproveBox) {
        expect(stickyBox.y + stickyBox.height).toBeLessThanOrEqual(q.viewport.height);
        expect(stickyJumpBox.y + stickyJumpBox.height).toBeLessThanOrEqual(q.viewport.height);
        expect(stickyApproveBox.y + stickyApproveBox.height).toBeLessThanOrEqual(q.viewport.height);
        if (q.isMobile) {
          expect(stickyJumpBox.height).toBeGreaterThanOrEqual(48);
          expect(stickyApproveBox.height).toBeGreaterThanOrEqual(48);
        }
      }

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      // Capture @2x Screenshot 2: Sticky Plan Banner (--z-hud) & Race-Resolved State
      await page.screenshot({
        path: path.join(
          SCREENSHOT_DIR,
          `s24-sticky-plan-banner-and-race-resolved-${q.fileSlug}.png`,
        ),
      });

      // 6. Click `[定位查看]` on StickyPlanBanner -> jumps smoothly to `plan-s24-v3`
      await page.getByTestId('sticky-plan-jump-btn').click();
      await expect(page.getByTestId('plan-approval-card-plan-s24-v3')).toBeVisible();

      // 7. Offline mailbox queue + `PlanAlreadyDecided` stale-skip draft restore
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__: { setHostOffline: (offline: boolean) => void };
        };
        w.__CC_STREAM_FIXTURE__.setHostOffline(true);
      });
      await page.getByTestId('plan-approve-btn-plan-s24-v3').click();
      await expect(page.getByTestId('plan-offline-bar-plan-s24-v3')).toBeVisible();

      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S24PairingFixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS24OfflinePlanAlreadyDecided(
          '离线草稿回填验证：保留第 3 步安全校验批注',
        );
      });
      await expect(page.getByTestId('offline-skipped-banner')).toBeVisible();
      await expect(page.getByTestId('offline-skipped-banner')).toContainText(
        '离线期间该执行计划已完成确认或修改',
      );
      await page.getByTestId('restore-skipped-draft-btn').click();
      await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
        '离线草稿回填验证：保留第 3 步安全校验批注',
      );

      // 8. Approve `plan-s24-v3` online to complete clean roundtrip
      await page.getByTestId('plan-approve-btn-plan-s24-v3').click();
      await expect(page.getByTestId('plan-approval-card-plan-s24-v3')).toHaveAttribute(
        'data-plan-status',
        'approved',
      );

      expect(consoleErrors).toEqual([]);
      expect(pageErrors).toEqual([]);
    });
  });
}
