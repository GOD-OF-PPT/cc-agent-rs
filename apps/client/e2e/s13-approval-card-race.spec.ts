import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S13_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S13PairingFixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
}

interface S13StreamFixtureApi {
  seedScenario(scenarioId: string, options?: { taskId?: string }): void;
  simulateRemoteApprovalResolved(
    approvalId: string,
    decision?: 'allow_once' | 'allow_session' | 'reject',
    decidedBy?: string,
    updatedInputJson?: string | null,
  ): void;
  triggerOfflineApprovalAlreadyResolved(
    approvalId: string,
    decidedBy?: string,
    restoredDraft?: string | null,
  ): void;
  setHostOffline(offline: boolean): void;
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

async function openPairedTaskWorkspace(page: Page, quadrant: Quadrant): Promise<string> {
  await page.addInitScript((theme: string) => {
    localStorage.clear();
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
  }, quadrant.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: S13PairingFixtureApi;
      __CC_STREAM_FIXTURE__?: S13StreamFixtureApi;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });

  await page.evaluate(() => {
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S13PairingFixtureApi };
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

  // Create a dedicated Supervised task so header `已临时信任 N 项 ▾` and sidebar pending dot are live
  await ensureProjectsVisible(page, quadrant.isMobile);
  await page.locator('[data-testid^="project-new-task-btn-"]').first().click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-title-input').fill('S-13 审批决策与并发抢批验证');
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await expect(page.getByTestId('task-header-title')).toHaveText('S-13 审批决策与并发抢批验证');

  await ensureProjectsVisible(page, quadrant.isMobile);
  const taskRow = page
    .locator('[data-testid^="task-tree-item-"]', { hasText: 'S-13 审批决策与并发抢批验证' })
    .first();
  const testId = await taskRow.getAttribute('data-testid');
  if (quadrant.isMobile) {
    await taskRow.click();
    await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
  }
  return (testId || 'task-001').replace('task-tree-item-', '');
}

fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });

for (const quadrant of QUADRANTS) {
  test.describe(`S-13 Approvals, Rewrite, Trust & Race — ${quadrant.name}`, () => {
    test.use({
      viewport: quadrant.viewport,
      deviceScaleFactor: 2,
      isMobile: quadrant.isMobile,
      hasTouch: quadrant.hasTouch,
    });

    test('Scenario 1: 3-second approval card, 200ms JSON rewrite, Layer-0 error recovery, high-risk zero trust & top-bar trust revoke', async ({
      page,
    }) => {
      const errors = attachErrorListeners(page);
      const taskId = await openPairedTaskWorkspace(page, quadrant);

      await page.evaluate((tid: string) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S13StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.seedScenario('scenario-13-approval-rewrite-and-trust', {
          taskId: tid,
        });
      }, taskId);

      const nextestCard = page.getByTestId('approval-card-appr-s13-nextest');
      const pushCard = page.getByTestId('approval-card-appr-s13-git-push');
      await expect(nextestCard).toBeVisible();
      await expect(pushCard).toBeVisible();

      // High-risk `git push` MUST render 0 `本会话信任` buttons in DOM (`FD-3` §3.2)
      await expect(page.getByTestId('approval-allow-session-btn-appr-s13-nextest')).toBeVisible();
      await expect(page.getByTestId('approval-allow-session-btn-appr-s13-git-push')).toHaveCount(0);
      await expect(pushCard).not.toContainText('本会话信任');

      // Mobile ergonomics: Reject strictly on LEFT, Allow strictly on RIGHT, both >= 44x48px
      if (quadrant.isMobile) {
        const rejectBox = await page
          .getByTestId('approval-reject-btn-appr-s13-nextest')
          .boundingBox();
        const allowBox = await page
          .getByTestId('approval-allow-once-btn-appr-s13-nextest')
          .boundingBox();
        expect(rejectBox).not.toBeNull();
        expect(allowBox).not.toBeNull();
        expect(rejectBox!.x).toBeLessThan(allowBox!.x);
        expect(rejectBox!.width).toBeGreaterThanOrEqual(44);
        expect(rejectBox!.height).toBeGreaterThanOrEqual(48);
        expect(allowBox!.width).toBeGreaterThanOrEqual(44);
        expect(allowBox!.height).toBeGreaterThanOrEqual(48);
      } else {
        // Desktop sidebar shows amber pending-approval dot
        await expect(page.getByTestId(`task-pending-approval-dot-${taskId}`)).toBeVisible();
      }

      // Open `修改参数` (Desktop inline editor / iOS Bottom Sheet)
      await page.getByTestId('approval-rewrite-btn-appr-s13-nextest').click();
      if (quadrant.isMobile) {
        await waitForOverlayAnimations(page);
      }
      const editor = quadrant.isMobile
        ? page.getByTestId('approval-sheet-editor-appr-s13-nextest')
        : page.getByTestId('approval-json-editor-appr-s13-nextest');
      await expect(editor).toBeVisible();

      if (quadrant.isMobile) {
        const fontSize = await editor.evaluate((el) =>
          Number.parseFloat(getComputedStyle(el).fontSize),
        );
        expect(fontSize).toBeGreaterThanOrEqual(16);
      }

      // 200ms invalid JSON preflight blocks Allow with line-number message
      await editor.fill('{\n  "command": "cargo nextest\n}');
      await page.waitForTimeout(260);
      const allowBtn = quadrant.isMobile
        ? page.getByTestId('approval-sheet-submit-appr-s13-nextest')
        : page.getByTestId('approval-allow-once-btn-appr-s13-nextest');
      await expect(allowBtn).toBeDisabled();
      await expect(page.getByRole('alert').first()).toContainText('语法错误');

      // Layer-0 dangerous command rewrite triggers ErrorBanner and preserves editor draft
      await editor.fill('{"command":"rm -rf /","cwd":"."}');
      await page.waitForTimeout(260);
      await expect(allowBtn).not.toBeDisabled();
      await allowBtn.click();
      if (quadrant.isMobile) {
        await waitForOverlayAnimations(page);
      }
      await expect(page.getByTestId('approval-error-banner-appr-s13-nextest')).toContainText(
        '修改后的命令命中系统安全护栏，不可执行',
      );
      await expect(editor).toHaveValue('{"command":"rm -rf /","cwd":"."}');

      // Fix to safe rewritten command (remove `--force`), then grant `本会话信任 "cargo nextest"`
      await editor.fill('{"command":"cargo nextest run -p cc-db","cwd":"."}');
      await page.waitForTimeout(260);
      if (quadrant.isMobile) {
        // Close sheet preserving dirty draft, then tap `本会话信任` on the card
        await page.keyboard.press('Escape');
        await waitForOverlayAnimations(page);
      }
      await page.getByTestId('approval-allow-session-btn-appr-s13-nextest').click();

      // Resolved card stays visible (never auto-collapses) and header shows `已临时信任 1 项 ▾`
      await expect(page.getByTestId('approval-resolved-badge-appr-s13-nextest')).toBeVisible();
      await expect(page.getByTestId('approval-preview-appr-s13-nextest')).toContainText(
        'cargo nextest run -p cc-db',
      );
      const trustTrigger = page.getByTestId('task-header-trust-trigger');
      await expect(trustTrigger).toBeVisible();
      await expect(trustTrigger).toContainText('已临时信任 1 项 ▾');

      if (quadrant.isMobile) {
        const jumpBtn = page.getByTestId('stream-vlist-jump-bottom');
        if (await jumpBtn.isVisible()) {
          await jumpBtn.click();
        }
      }

      await assertZeroOverflow(page);
      await assertZeroFutureStubControls(page);

      // Capture Screenshot #1: resolved trusted card + pending high-risk `git push` (0 trust btn) + `已临时信任 1 项 ▾`
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s13-approval-rewrite-trust-${quadrant.key}.png`),
      });

      // Open trust overlay and revoke rule -> EmptyState -> close -> top-bar trigger disappears
      await trustTrigger.click();
      await waitForOverlayAnimations(page);
      await expect(page.getByTestId('session-trust-overlay')).toBeVisible();
      await page.locator('[data-testid^="session-trust-revoke-trust-"]').first().click();
      await expect(page.getByTestId('session-trust-empty')).toContainText(
        '当前任务没有临时信任规则。',
      );
      await page.keyboard.press('Escape');
      await waitForOverlayAnimations(page);
      await expect(trustTrigger).toHaveCount(0);

      expect(errors).toEqual([]);
    });

    test('Scenario 2 & 3: Sticky banner jump, dual-device iPhone race preserving unsaved draft, hibernated wakeup & offline approval convergence', async ({
      page,
    }) => {
      const errors = attachErrorListeners(page);
      const taskId = await openPairedTaskWorkspace(page, quadrant);

      await page.evaluate((tid: string) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S13StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.seedScenario('scenario-13-dual-device-race-and-sticky-banner', {
          taskId: tid,
        });
      }, taskId);

      // Scroll up to top of stream so bottom `appr-s13-race` leaves viewport -> sticky banner appears
      const viewport = page.getByTestId('stream-vlist-viewport');
      await expect(viewport).toBeVisible();
      await viewport.evaluate((el) => {
        el.scrollTop = 0;
        el.dispatchEvent(new Event('scroll'));
      });
      const stickyBanner = page.getByTestId('sticky-approval-banner');
      await expect(stickyBanner).toBeVisible();
      await expect(stickyBanner).toContainText('有 1 项操作待你审批 · 点击定位');

      // Click sticky banner -> jumps smoothly right back to `appr-s13-race`
      await stickyBanner.click();
      const raceCard = page.getByTestId('approval-card-appr-s13-race');
      await expect(raceCard).toBeVisible();

      // Start editing `updatedInput` locally, then simulate Gordon's iPhone approving first
      await page.getByTestId('approval-rewrite-btn-appr-s13-race').click();
      if (quadrant.isMobile) {
        await waitForOverlayAnimations(page);
      }
      const raceEditor = quadrant.isMobile
        ? page.getByTestId('approval-sheet-editor-appr-s13-race')
        : page.getByTestId('approval-json-editor-appr-s13-race');
      await raceEditor.fill('{"command":"cargo nextest run -p cc-engine --no-fail-fast"}');

      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S13StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.simulateRemoteApprovalResolved(
          'appr-s13-race',
          'allow_once',
          'Gordon 的 iPhone',
        );
      });

      await expect(page.getByTestId('approval-heading-appr-s13-race')).toContainText(
        '已由 Gordon 的 iPhone 批准并执行',
      );
      await expect(page.getByTestId('approval-error-banner-appr-s13-race')).toHaveCount(0);
      await expect(page.getByTestId('approval-race-draft-appr-s13-race')).toContainText(
        '已保留你的未提交修改草稿（5s 内可复制）',
      );
      await expect(page.getByTestId('approval-race-draft-appr-s13-race')).toContainText(
        '--no-fail-fast',
      );

      await assertZeroOverflow(page);

      // Capture Screenshot #2: calm remote-resolved card + preserved draft strip
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s13-sticky-race-hibernated-${quadrant.key}.png`),
      });

      // Scenario 3: Hibernated card wakeup + offline approval mailbox & stale convergence
      await page.evaluate((tid: string) => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S13StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.seedScenario('scenario-13-hibernated-and-offline-approval', {
          taskId: tid,
        });
      }, taskId);

      await expect(page.getByTestId('approval-hibernated-badge-appr-s13-hibernated')).toHaveText(
        '休眠待命',
      );
      await page.getByTestId('approval-allow-once-btn-appr-s13-hibernated').click();
      await expect(page.getByTestId('approval-resolved-badge-appr-s13-hibernated')).toBeVisible();

      // Switch host offline -> click Allow on `appr-s13-offline` -> queued badge + revoke -> requeue -> stale converge
      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S13StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.setHostOffline(true);
      });
      await page.getByTestId('approval-allow-once-btn-appr-s13-offline').click();
      await expect(page.getByTestId('approval-offline-badge-appr-s13-offline')).toHaveText(
        '审批已入离线信箱',
      );
      await page.getByTestId('approval-revoke-offline-appr-s13-offline').click();
      await expect(page.getByTestId('approval-offline-badge-appr-s13-offline')).toHaveCount(0);

      await page.getByTestId('approval-allow-once-btn-appr-s13-offline').click();
      await expect(page.getByTestId('approval-offline-badge-appr-s13-offline')).toBeVisible();
      await page.evaluate(() => {
        const w = window as unknown as { __CC_STREAM_FIXTURE__: S13StreamFixtureApi };
        w.__CC_STREAM_FIXTURE__.triggerOfflineApprovalAlreadyResolved(
          'appr-s13-offline',
          'Gordon 的 iPhone',
        );
      });
      await expect(page.getByTestId('approval-heading-appr-s13-offline')).toContainText(
        '已由 Gordon 的 iPhone 批准并执行',
      );
      await expect(page.getByTestId('approval-error-banner-appr-s13-offline')).toHaveCount(0);

      await assertZeroOverflow(page);
      expect(errors).toEqual([]);
    });
  });
}
