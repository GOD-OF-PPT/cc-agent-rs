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

interface S23PairingFixtureApi {
  seedPairedState: () => void;
  resetProjectsForHost: () => void;
  setTaskCreateLatencyMs: (ms: number) => void;
  seedVirtualHostFs: (
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
  ) => void;
  runScenarioTierSwitchAndOfflineVps: (step: 'tier0' | 'vps_stopped_on_tier0') => void;
  runScenarioMailboxQueueAndFull: (step: 'offline_2_items') => void;
  runScenarioS23Gas01Cycle: (taskId?: string, hostId?: string) => void;
  runScenarioS23RatchetTamperAndStall: (taskId?: string, hostId?: string) => void;
}

async function assertZeroOverflow(page: Page) {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(hasOverflow).toBe(false);
}

async function assertZeroFutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for S-23:
  // S-24 DAG plan confirmation card, S-25 Team Templates & Supervision tab, S-26 Supervisor alert bar,
  // S-27 Design Artifacts tab, S-28 Cron panel, and M4 Multi-Host Kanban / Global Quota Dashboard MUST be 0% rendered!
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

async function assertIosGoalTouchAndInputSafety(page: Page, selectorPrefix: string) {
  const result = await page.evaluate((sel) => {
    const root = document.querySelector(sel);
    if (!root) return { smallButtons: [] as string[], smallInputs: [] as string[] };
    const smallButtons: string[] = [];
    root.querySelectorAll('button').forEach((btn) => {
      const r = btn.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) return;
      if (r.height < 44 || r.width < 44) {
        smallButtons.push(`${btn.getAttribute('data-testid') || btn.textContent?.trim()}:${Math.round(r.width)}x${Math.round(r.height)}`);
      }
    });
    const smallInputs: string[] = [];
    root.querySelectorAll('input, textarea').forEach((el) => {
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) return;
      const fs = Number.parseFloat(getComputedStyle(el).fontSize);
      if (Number.isFinite(fs) && fs < 16) {
        smallInputs.push(`${el.getAttribute('data-testid') || el.tagName}:${fs}px`);
      }
    });
    return { smallButtons, smallInputs };
  }, selectorPrefix);
  expect(result.smallButtons).toEqual([]);
  expect(result.smallInputs).toEqual([]);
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

async function bootstrapS23GoalTask(page: Page, q: Quadrant) {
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
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S23PairingFixtureApi };
    w.__CC_PAIRING_FIXTURE__.seedPairedState();
    w.__CC_PAIRING_FIXTURE__.resetProjectsForHost();
    w.__CC_PAIRING_FIXTURE__.setTaskCreateLatencyMs(10);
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
  await page.getByTestId('create-task-model-claude-opus-5-5').click();
  await page.getByTestId('create-task-title-input').fill('GAS-01 离线 Goal 2.0 自主闭环');
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await closeProjectsIfMobile(page, q.isMobile);
}

for (const q of QUADRANTS) {
  test.describe(`S-23 Goal Mode 2.0 Ratchet, Verify Gate & 32px HUD · ${q.name}`, () => {
    test.use({
      viewport: q.viewport,
      isMobile: q.isMobile,
      hasTouch: q.hasTouch,
      deviceScaleFactor: 2,
      colorScheme: q.theme,
    });

    test('GAS-01 offline closed-loop, 6 controls, ratchet tamper lock & stall circuit breaker', async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => pageErrors.push(err.message));

      await bootstrapS23GoalTask(page, q);

      await expect(page.getByTestId('task-workspace-header')).toBeVisible();
      await expect(page.getByTestId('task-header-goal-btn')).toBeVisible();
      await expect(page.getByTestId('goal-ratchet-hud')).toHaveCount(0);
      await assertZeroFutureStubs(page);

      // 1. Unlock `/goal` in Composer `/` menu & open GoalContractOverlay
      const composer = page.getByTestId('stream-composer-textarea');
      await composer.fill('/');
      await expect(page.getByTestId('slash-popover')).toBeVisible();
      await expect(page.getByTestId('slash-option-goal')).toBeVisible();
      await page.getByTestId('slash-option-goal').click();

      const overlay = page.getByTestId('goal-contract-overlay');
      await expect(overlay).toBeVisible();
      await expect(page.getByTestId('goal-ac-empty-state')).toBeVisible();
      await expect(page.getByTestId('goal-overlay-submit-btn')).toBeDisabled();

      if (q.isMobile) {
        await assertIosGoalTouchAndInputSafety(page, '[data-testid="goal-contract-overlay"]');
      }

      // 2. Test 200ms inline Layer-0 dangerous verify_command preflight & isDirty Esc close guard
      await page.getByTestId('goal-objective-input').fill('离线零中继全本地闭环完成 Goal 2.0 棘轮与独立验证');
      await page.getByTestId('goal-add-ac-btn').click();
      await page.getByTestId('goal-ac-input-ac-1').fill('核心棘轮锁严禁被后续轮次篡改或解锁');
      await page.getByTestId('goal-add-ac-btn').click();
      await page.getByTestId('goal-ac-input-ac-2').fill('宿主机独立 Verify Gate 绑定进程树回收');
      await page.getByTestId('goal-add-ac-btn').click();
      await page.getByTestId('goal-ac-input-ac-3').fill('安全点 75% 自动 /handoff 轮转并全部通过');

      await page.getByTestId('goal-verify-command-input').fill('rm -rf /');
      await expect(overlay).toContainText('安全护栏');
      await expect(page.getByTestId('goal-overlay-submit-btn')).toBeDisabled();

      // Fix verify command -> unlock submit; press Esc -> dirty guard asks keep/discard!
      await page
        .getByTestId('goal-verify-command-input')
        .fill('cargo test -p cc-engine --test s23_goal_ratchet_verify_hud');
      await expect(page.getByTestId('goal-overlay-submit-btn')).toBeEnabled();

      await page.keyboard.press('Escape');
      await expect(overlay).toBeVisible();
      await expect(overlay.getByRole('button', { name: '继续编辑' })).toBeVisible();
      await overlay.getByRole('button', { name: '继续编辑' }).click();

      // 3. Submit `arm` -> 32px sticky HUD mounts immediately
      await page.getByTestId('goal-overlay-submit-btn').click();
      await expect(overlay).toBeHidden();

      const hud = page.getByTestId('goal-ratchet-hud');
      await expect(hud).toBeVisible();
      await expect(page.getByTestId('goal-hud-summary-text')).toContainText('Goal 2.0');
      await expect(page.getByTestId('goal-hud-summary-text')).toContainText('AC 0/3');

      // Expand HUD (Desktop inline panel / iOS Bottom Sheet) and exercise Pause, Resume, VerifyNow, Stop (Arm-to-Confirm)
      await page.getByTestId('goal-hud-toggle-btn').click();
      const detailRootSelector = q.isMobile
        ? '[data-testid="goal-hud-mobile-sheet"]'
        : '[data-testid="goal-hud-expanded-panel"]';
      await expect(page.locator(detailRootSelector)).toBeVisible();
      await expect(page.getByTestId('goal-hud-artifact-path')).toContainText('.agents/task/goal.json');

      if (q.isMobile) {
        await assertIosGoalTouchAndInputSafety(page, detailRootSelector);
        // Verify primary action buttons in mobile sheet are >= 48px
        const minControlHeight = await page.evaluate(() => {
          const btns = Array.from(
            document.querySelectorAll('[data-testid="goal-hud-controls"] button'),
          );
          return Math.min(...btns.map((b) => Math.round(b.getBoundingClientRect().height)));
        });
        expect(minControlHeight).toBeGreaterThanOrEqual(48);
      }

      // Pause -> Resume -> VerifyNow
      await page.getByTestId('goal-hud-pause-btn').click();
      await expect(hud).toHaveAttribute('data-goal-status', 'paused');
      await expect(page.getByTestId('goal-hud-resume-btn')).toBeVisible();

      await page.getByTestId('goal-hud-resume-btn').click();
      await expect(hud).toHaveAttribute('data-goal-status', 'armed_running');

      await page.getByTestId('goal-hud-verify-now-btn').click();
      await expect(page.getByTestId('goal-hud-verify-badge')).toContainText('Verify 失败 (1)');

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s23-goal-contract-and-ratchet-hud-${q.fileSlug}.png`),
      });

      // Test Arm-to-Confirm on Stop -> Stopped -> Re-arm button appears
      const stopBtn = page.getByTestId('goal-hud-stop-btn');
      await stopBtn.click();
      await expect(stopBtn).toContainText('再次点击确认终止');
      await expect(hud).toHaveAttribute('data-goal-status', 'armed_running');
      await stopBtn.click();
      await expect(hud).toHaveAttribute('data-goal-status', 'stopped');
      await expect(page.getByTestId('goal-hud-rearm-btn')).toBeVisible();

      // Close mobile sheet before triggering GAS-01 + circuit breaker sequence
      if (q.isMobile) {
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('goal-hud-mobile-sheet')).toBeHidden();
      }

      // 4. Scenario 1 (`GAS-01` offline 3-turn cycle with 78% -> 75% auto `/handoff` rotation -> UnderReview)
      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S23PairingFixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS23Gas01Cycle();
      });

      await expect(hud).toHaveAttribute('data-goal-status', 'completed');
      await expect(page.getByTestId('task-header-status-badge')).toContainText('待审阅');
      await expect(page.getByTestId('stream-goal-rotated-badge')).toBeVisible();
      await expect(page.getByTestId('stream-handoff-divider').first()).toBeVisible();

      // 5. Scenario 2 (`scenario-23-ratchet-tamper-and-stall-breaker`: locked AC tamper guard + 3-turn circuit breaker)
      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S23PairingFixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS23RatchetTamperAndStall();
      });

      await expect(hud).toHaveAttribute('data-goal-status', 'circuit_broken');
      await expect(page.getByTestId('stream-goal-circuit-broken-badge')).toBeVisible();
      await expect(page.getByTestId('stream-goal-circuit-broken-banner')).toBeVisible();

      if (q.isMobile) {
        // Error banner is visible even BEFORE expanding mobile HUD (`INDEX.md` Q3)
        await expect(page.getByTestId('goal-hud-collapsed-alerts')).toBeVisible();
        await expect(page.getByTestId('goal-circuit-broken-banner')).toBeVisible();
        await page.getByTestId('goal-hud-toggle-btn').click();
        await expect(page.getByTestId('goal-hud-mobile-sheet')).toBeVisible();
      } else {
        const panel = page.getByTestId('goal-hud-expanded-panel');
        if (!(await panel.isVisible())) {
          await page.getByTestId('goal-hud-toggle-btn').click();
        }
        await expect(panel).toBeVisible();
      }
      await expect(page.getByTestId('goal-circuit-broken-banner')).toBeVisible();
      await expect(page.getByTestId('goal-circuit-broken-banner')).toContainText('连续 3 轮无有效进展');

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      await page.screenshot({
        path: path.join(
          SCREENSHOT_DIR,
          `s23-gas01-rotation-and-circuit-breaker-${q.fileSlug}.png`,
        ),
      });

      // Click recovery `[调整契约并恢复]` -> opens edit overlay with AC-1 read-only locked!
      await page
        .getByTestId('goal-circuit-broken-banner')
        .getByRole('button', { name: '调整契约并恢复' })
        .click();
      await expect(overlay).toBeVisible();
      await expect(page.getByTestId('goal-ac-locked-badge-ac-1')).toBeVisible();
      await expect(page.getByTestId('goal-ac-remove-ac-1')).toBeDisabled();
      await page.getByTestId('goal-overlay-cancel-btn').click();
      await expect(overlay).toBeHidden();

      expect(consoleErrors).toEqual([]);
      expect(pageErrors).toEqual([]);
    });
  });
}
