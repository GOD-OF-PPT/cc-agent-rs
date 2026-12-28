import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S08_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S08FixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  setNextPickedDirectory(dirPath: string | null): void;
  setCloneScenarioMode(mode: 'auto_complete' | 'pause_at_35' | 'fail_git_auth'): void;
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
  // S-13+ controls must stay completely hidden (`CS-02`)
  const forbiddenTexts = ['敬请期待', 'Coming soon'];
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
    const shortProjectRows: Array<{ id: string; h: number }> = [];
    for (const row of Array.from(document.querySelectorAll('[data-testid^="project-row-"]'))) {
      const rect = row.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 48) {
        shortProjectRows.push({
          id: row.getAttribute('data-testid') || 'row',
          h: Math.round(rect.height),
        });
      }
    }
    return { badButtons, smallInputs, shortProjectRows };
  });
  expect(violations.badButtons).toEqual([]);
  expect(violations.smallInputs).toEqual([]);
  expect(violations.shortProjectRows).toEqual([]);
}

async function preparePairedWorkspace(page: Page, q: Quadrant) {
  await page.addInitScript((theme: 'dark' | 'light') => {
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
    localStorage.removeItem('cc-agent-left-sidebar-collapsed');
    localStorage.removeItem('cc-agent-left-sidebar-w');
  }, q.theme);
  await page.goto('/', { waitUntil: 'networkidle' });
  await page.evaluate(() => {
    const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S08FixtureApi };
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
        path: '/Users/gordon/workspace/plain-new-app',
        exists: true,
        isGitRepo: false,
      },
    ]);
    win.__CC_PAIRING_FIXTURE__?.setNextPickedDirectory('/Users/gordon/workspace/cc-agent-rs');
  });
  await expect(page.getByTestId('topbar-projects-toggle')).toBeVisible();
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

test.describe('S-08 Project Registry, Streaming Remote Clone & Project Settings (4 Quadrants)', () => {
  for (const q of QUADRANTS) {
    test(`${q.name}: register/init/dedup, streaming clone/cancel/auth-fail, SplitPane & Project Settings`, async ({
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
        await preparePairedWorkspace(page, q);
        await assertZeroFutureStubControls(page);
        await assertZeroOverflow(page);

        // --- Scenario 1: scenario-08-register-local-and-init ---
        await ensureProjectsVisible(page, q.isMobile);
        await expect(page.getByTestId('projects-empty-state')).toBeVisible();

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }

        await page.getByTestId('sidebar-add-project-btn').click();
        await expect(page.getByTestId('add-project-overlay')).toBeVisible();

        if (q.isMobile) {
          // Mobile defaults to remote clone tab & strictly hides host OS native directory picker (0 DOM nodes)
          await expect(page.getByTestId('project-add-tab-clone')).toHaveAttribute(
            'aria-selected',
            'true',
          );
          await page.getByTestId('project-add-tab-local').click();
          await expect(page.getByTestId('project-pick-dir-btn')).toHaveCount(0);
          await page
            .getByTestId('project-local-path-input')
            .fill('/Users/gordon/workspace/cc-agent-rs');
        } else {
          // Desktop local host exposes OS native directory picker
          await expect(page.getByTestId('project-pick-dir-btn')).toBeVisible();
          await page.getByTestId('project-pick-dir-btn').click();
        }

        await expect(page.getByTestId('project-preflight-git-ready')).toBeVisible();
        await expect(page.getByTestId('project-preflight-git-ready')).toContainText('cc-agent-rs');
        await expect(page.getByTestId('project-preflight-git-ready')).toContainText('默认分支：main');
        await page.getByTestId('project-register-submit-btn').click();
        await expect(page.getByTestId('add-project-overlay')).toBeHidden();

        await ensureProjectsVisible(page, q.isMobile);
        await expect(page.getByTestId('project-list')).toContainText('cc-agent-rs');

        // Non-git directory -> 200ms preflight -> [在此目录执行 git init 并注册]
        await page.getByTestId('sidebar-add-project-btn').click();
        await expect(page.getByTestId('add-project-overlay')).toBeVisible();
        if (q.isMobile) {
          await page.getByTestId('project-add-tab-local').click();
        }
        await page
          .getByTestId('project-local-path-input')
          .fill('/Users/gordon/workspace/plain-new-app');
        await expect(page.getByTestId('project-preflight-not-git')).toBeVisible();
        await page.getByTestId('project-init-and-register-btn').click();
        await expect(page.getByTestId('add-project-overlay')).toBeHidden();

        await ensureProjectsVisible(page, q.isMobile);
        await expect(page.getByTestId('project-list')).toContainText('plain-new-app');

        // Duplicate normalized path -> PROJECT_PATH_ALREADY_EXISTS + [跳转至已有项目]
        await page.getByTestId('sidebar-add-project-btn').click();
        if (q.isMobile) {
          await page.getByTestId('project-add-tab-local').click();
        }
        await page
          .getByTestId('project-local-path-input')
          .fill('/Users/gordon/workspace/cc-agent-rs///');
        await expect(page.getByTestId('project-already-exists-banner')).toBeVisible();
        await page.getByRole('button', { name: '跳转至已有项目' }).click();
        await expect(page.getByTestId('add-project-overlay')).toBeHidden();
        if (q.isMobile) {
          await expect(page.getByTestId('project-tasks-empty-state')).toContainText('cc-agent-rs');
        } else {
          await expect(page.getByTestId('topbar-active-project-badge')).toContainText('cc-agent-rs');
        }

        // --- Scenario 2: scenario-08-remote-clone-stream-and-cancel ---
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S08FixtureApi };
          win.__CC_PAIRING_FIXTURE__?.setCloneScenarioMode('pause_at_35');
        });
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('sidebar-add-project-btn').click();
        await page.getByTestId('project-add-tab-clone').click();

        // Guard invalid protocol (file://)
        await page.getByTestId('project-clone-url-input').fill('file:///etc/passwd');
        await expect(page.getByTestId('project-start-clone-btn')).toBeDisabled();

        // Enter valid HTTPS Git URL -> start streaming clone (pauses at 35%)
        await page
          .getByTestId('project-clone-url-input')
          .fill('https://github.com/GOD-OF-PPT/remote-worker.git');
        await expect(page.getByTestId('project-start-clone-btn')).toBeEnabled();
        await page.getByTestId('project-start-clone-btn').click();
        await expect(page.getByTestId('add-project-overlay')).toBeHidden();

        await ensureProjectsVisible(page, q.isMobile);
        const cloneCard = page.locator('[data-testid^="clone-job-card-"]').first();
        await expect(cloneCard).toBeVisible();
        await expect(cloneCard).toContainText('35%');

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await assertZeroOverflow(page);
        await assertZeroFutureStubControls(page);

        // Screenshot 1: Sidebar / Mobile Projects Drawer with registered repos + live 35% streaming clone card
        await waitForOverlayAnimations(page);
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s08-sidebar-${q.key}.png`),
          fullPage: false,
        });

        // Click [取消并清理] -> card removed atomically
        await page.locator('[data-testid^="clone-cancel-"]').first().click();
        await expect(page.locator('[data-testid^="clone-job-card-"]')).toHaveCount(0);

        // Complete clone 0% -> 45% -> 100% auto-registers project
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S08FixtureApi };
          win.__CC_PAIRING_FIXTURE__?.setCloneScenarioMode('auto_complete');
        });
        await page.getByTestId('sidebar-add-project-btn').click();
        await page.getByTestId('project-add-tab-clone').click();
        await page
          .getByTestId('project-clone-url-input')
          .fill('https://github.com/GOD-OF-PPT/demo-service.git');
        await page.getByTestId('project-start-clone-btn').click();

        await ensureProjectsVisible(page, q.isMobile);
        await expect(page.getByTestId('project-list')).toContainText('demo-service', {
          timeout: 5000,
        });

        // --- Scenario 3: scenario-08-clone-auth-fail-and-settings ---
        if (!q.isMobile) {
          // Verify Cmd/Ctrl+B toggles SplitPane collapse + width persists in localStorage
          const split = page.getByTestId('workspace-left-split');
          await expect(split).toHaveAttribute('data-collapsed', 'false');
          await page.keyboard.press('Control+b');
          await expect(split).toHaveAttribute('data-collapsed', 'true');
          await page.keyboard.press('Control+b');
          await expect(split).toHaveAttribute('data-collapsed', 'false');

          const sash = page.getByTestId('workspace-left-split-sash');
          await sash.focus();
          await page.keyboard.press('ArrowRight');
          const storedW = await page.evaluate(() => localStorage.getItem('cc-agent-left-sidebar-w'));
          expect(Number(storedW)).toBeGreaterThan(240);
        }

        // Simulate GIT_AUTH_FAILED -> click [打开环境体检] -> jumps to S-07 Host Doctor
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S08FixtureApi };
          win.__CC_PAIRING_FIXTURE__?.setCloneScenarioMode('fail_git_auth');
        });
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId('sidebar-add-project-btn').click();
        await page.getByTestId('project-add-tab-clone').click();
        await page
          .getByTestId('project-clone-url-input')
          .fill('git@github.com:org/private-repo.git');
        await page.getByTestId('project-start-clone-btn').click();

        await ensureProjectsVisible(page, q.isMobile);
        const cloneErrBanner = page.locator('[data-testid^="clone-error-banner-"]').first();
        await expect(cloneErrBanner).toBeVisible();
        await expect(page.locator('[data-testid^="clone-retry-"]').first()).toBeVisible();
        await cloneErrBanner.getByRole('button', { name: '打开环境体检' }).click();
        await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('doctor-settings-overlay')).toBeHidden();

        // Dismiss failed clone banner cleanly
        await ensureProjectsVisible(page, q.isMobile);
        await page.locator('[data-testid^="clone-dismiss-"]').first().click();

        // Open Project Settings for first project -> verify Host SSoT inheritance, Layer-0 block, isDirty guard & save
        await page.locator('[data-testid^="project-settings-btn-"]').first().click();
        await expect(page.getByTestId('project-settings-overlay')).toBeVisible();
        await expect(page.getByTestId('project-inherited-host-defaults')).toContainText(
          'Host SSoT',
        );

        // Layer-0 high-risk command must be blocked from safe_commands
        await page.getByTestId('project-safe-cmd-input').fill('rm -rf /');
        await expect(page.getByTestId('project-safe-cmd-add-btn')).toBeDisabled();

        // Add legitimate safe command + deploy command
        await page.getByTestId('project-safe-cmd-input').fill('cargo test');
        await expect(page.getByTestId('project-safe-cmd-add-btn')).toBeEnabled();
        await page.getByTestId('project-safe-cmd-add-btn').click();
        await expect(page.getByTestId('project-safe-cmd-list')).toContainText('cargo test');

        await page.getByTestId('project-settings-deploy-input').fill('pnpm build && pnpm deploy');

        // Verify isDirty Escape guard + [继续编辑]
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
        await page.getByTestId('overlay-dirty-keep').click();
        await expect(page.getByTestId('project-settings-overlay')).toBeVisible();

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await assertZeroOverflow(page);

        // Screenshot 2: Project Settings Drawer with Host SSoT inheritance, safe_commands & deploy_command
        await waitForOverlayAnimations(page);
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s08-project-settings-${q.key}.png`),
          fullPage: false,
        });

        // Save Project Settings
        await expect(page.getByTestId('project-settings-save-btn')).toBeEnabled();
        await page.getByTestId('project-settings-save-btn').click();
        await expect(page.getByTestId('project-settings-success-banner')).toBeVisible();

        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }
});
