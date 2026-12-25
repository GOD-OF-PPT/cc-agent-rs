import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S11_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S11PairingFixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  resetTasksForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  runScenarioS07DoctorPartialMissing(opts?: { allHarnessesMissing?: boolean }): void;
}

interface S11StreamFixtureApi {
  seedScenario(
    scenarioId: string,
    options?: { taskId?: string; gated?: boolean },
  ): void;
  advanceS11ToolScenario(taskId?: string): void;
  triggerClaudeAuthExpired(prompt?: string, taskId?: string): void;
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
  const forbiddenTexts = ['团队与监督', '审批待办', '额度条', '安全基线自检', '导入 v1', 'Face ID'];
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
    return { badButtons, smallInputs };
  });
  expect(violations.badButtons).toEqual([]);
  expect(violations.smallInputs).toEqual([]);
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

async function createWorkspaceTask(page: Page, isMobile: boolean, title: string): Promise<string> {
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
  return (testId || '').replace('task-tree-item-', '');
}

async function preparePairedWorkspace(page: Page, q: Quadrant) {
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
    const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S11PairingFixtureApi };
    win.__CC_PAIRING_FIXTURE__?.seedPairedState();
    win.__CC_PAIRING_FIXTURE__?.resetProjectsForHost();
    win.__CC_PAIRING_FIXTURE__?.seedVirtualHostFs([
      {
        path: '/Users/gordon/workspace/cc-agent-rs',
        exists: true,
        isGitRepo: true,
        branch: 'main',
      },
    ]);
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
}

test.describe('S-11 Claude Adapter & Structured Tool Timeline Capsules (4 Quadrants)', () => {
  for (const q of QUADRANTS) {
    test.describe(q.name, () => {
      test.use({
        viewport: q.viewport,
        deviceScaleFactor: 2,
        isMobile: q.isMobile,
        hasTouch: q.hasTouch,
        colorScheme: q.theme,
      });

      test('scenario-11-readonly-collapse-and-user-toggle: contiguous merge, userToggled immunity across streaming & task switch', async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        await preparePairedWorkspace(page, q);

        const task1Id = await createWorkspaceTask(page, q.isMobile, '接入 ClaudeAdapter 流式管道');
        const task2Id = await createWorkspaceTask(page, q.isMobile, '核对备用任务隔离状态');

        // Switch back to Task 1 and confirm Claude Code executor badge in TaskWorkspaceHeader
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId(`task-tree-item-${task1Id}`).click();
        if (q.isMobile) {
          await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
        }
        await expect(page.getByTestId('task-header-executor-badge')).toContainText(
          'Claude Code · claude-sonnet-4-6',
        );

        // Seed gated ReadOnly tool stream (first 3 ReadOnly calls)
        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S11StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-11-readonly-collapse-and-user-toggle', {
            taskId: tid,
            gated: true,
          });
        }, task1Id);

        const firstCapsule = page.getByTestId('readonly-tool-capsule').first();
        await expect(firstCapsule).toBeVisible();
        await expect(firstCapsule).toHaveAttribute('data-tool-state', 'streaming');
        await expect(firstCapsule).toContainText('正在探索代码（已查 3 处）');

        // Manually expand while streaming -> userToggled = true
        await firstCapsule.getByTestId('readonly-tool-toggle-btn').click();
        await expect(firstCapsule).toHaveAttribute('data-expanded', 'true');
        await expect(firstCapsule).toHaveAttribute('data-user-toggled', 'true');

        // Advance remaining 2 ReadOnly -> FileEdit -> 2 ReadOnly -> ShellExec(exit 0) -> MessageCompleted
        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S11StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.advanceS11ToolScenario(tid);
        }, task1Id);

        // Exact causal order: 5 ReadOnly (stays expanded!) -> FileEdit (+48 / -6) -> 2 ReadOnly (collapsed) -> ShellExec (exit 0)
        const capsules = page.getByTestId('readonly-tool-capsule');
        await expect(capsules).toHaveCount(2);
        await expect(capsules.nth(0)).toHaveAttribute('data-item-count', '5');
        await expect(capsules.nth(0)).toHaveAttribute('data-expanded', 'true');
        await expect(capsules.nth(0)).toHaveAttribute('data-user-toggled', 'true');
        await expect(capsules.nth(0)).toContainText('已探索 5 处代码');

        await expect(capsules.nth(1)).toHaveAttribute('data-item-count', '2');
        await expect(capsules.nth(1)).toHaveAttribute('data-expanded', 'false');
        await expect(capsules.nth(1)).toContainText('已探索 2 处代码');

        const fileEditRow = page.getByTestId('file-edit-row').first();
        await expect(fileEditRow).toBeVisible();
        await expect(fileEditRow.getByTestId('file-edit-stats')).toContainText('+48');
        await expect(fileEditRow.getByTestId('file-edit-stats')).toContainText('-6');

        const shellRow = page.getByTestId('shell-exec-row').first();
        await expect(shellRow).toBeVisible();
        await expect(shellRow).toHaveAttribute('data-shell-status', 'ok');
        await expect(shellRow.getByTestId('shell-exit-badge')).toContainText('exit 0');

        // Capture @2x screenshot of structured tool stream (5 ReadOnly expanded + FileEdit + 2 ReadOnly + ShellExec)
        fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s11-tool-stream-${q.key}.png`),
        });

        // Switch away to Task 2 and back to Task 1 -> userToggled expanded state MUST survive (`CS-07` / `S-11` §4.1)
        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId(`task-tree-item-${task2Id}`).click();
        if (q.isMobile) {
          await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
        }
        await expect(page.getByTestId('task-header-title')).toHaveText('核对备用任务隔离状态');

        await ensureProjectsVisible(page, q.isMobile);
        await page.getByTestId(`task-tree-item-${task1Id}`).click();
        if (q.isMobile) {
          await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
        }
        await expect(page.getByTestId('readonly-tool-capsule').first()).toHaveAttribute(
          'data-expanded',
          'true',
        );
        await expect(page.getByTestId('readonly-tool-capsule').first()).toHaveAttribute(
          'data-user-toggled',
          'true',
        );

        await assertZeroOverflow(page);
        await assertZeroFutureStubControls(page);
        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        expect(errors).toEqual([]);
      });

      test('scenario-11-shell-fail-and-truncated-output + scenario-11-native-steer-and-auth-expired + Claude Guarded', async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        await preparePairedWorkspace(page, q);

        const taskId = await createWorkspaceTask(page, q.isMobile, '排查命令报错与登录过期恢复');

        // 1. Shell fail (exit 101 auto-expanded, never collapses) + output_truncated badge
        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S11StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-11-shell-fail-and-truncated-output', {
            taskId: tid,
          });
        }, taskId);

        const shells = page.getByTestId('shell-exec-row');
        await expect(shells).toHaveCount(2);
        await expect(shells.nth(0)).toHaveAttribute('data-output-truncated', 'true');
        await expect(shells.nth(0).getByTestId('shell-output-truncated-badge')).toContainText(
          '已截断超长输出',
        );
        await expect(shells.nth(1)).toHaveAttribute('data-shell-status', 'failed');
        await expect(shells.nth(1)).toHaveAttribute('data-expanded', 'true');
        await expect(shells.nth(1).getByTestId('shell-exec-output')).toContainText('error[E0308]');

        // Copy output button instant feedback
        const copyBtn = shells.nth(1).getByTestId('shell-copy-output-btn');
        await copyBtn.click();
        await expect(copyBtn).toHaveText('已复制');

        // Trigger AuthExpired on the same timeline so screenshot showcases both exit-101 auto-expanded ShellExec & AuthExpired ErrorBanner
        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S11StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.triggerClaudeAuthExpired(
            '请执行 Claude Code 订阅鉴权过期恢复演练',
            tid,
          );
        }, taskId);

        const authBanner = page.getByTestId('stream-turn-error-banner').last();
        await expect(authBanner).toBeVisible();
        await expect(authBanner).toContainText('当前执行器订阅登录已过期，任务已安全挂起');
        await expect(authBanner).toContainText('Claude');
        await expect(authBanner).toContainText('打开环境体检');

        fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s11-shell-fail-auth-${q.key}.png`),
        });

        await assertZeroOverflow(page);
        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }

        // Clicking [打开环境体检] on AuthExpired banner genuinely opens Host Doctor overlay
        await authBanner.getByRole('button', { name: '打开环境体检' }).click();
        await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('doctor-settings-overlay')).toBeHidden();

        // 2. NativeLive mid-turn Steer while Claude tool stream is active
        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S11StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-11-native-steer-and-auth-expired', {
            taskId: tid,
          });
        }, taskId);

        const composerInput = page.getByTestId('stream-composer-textarea');
        await composerInput.fill('请优先只跑 cc-adapters 集成测试');
        await page.getByTestId('stream-composer-submit').click();
        await expect(page.getByTestId('stream-steer-anchor')).toContainText('⚡ 已实时注入引导');
        await expect(page.getByTestId('stream-steer-anchor')).toContainText('cc-adapters');

        // 3. State 7 (Guarded / Disabled): when Claude CLI is uninstalled/logged out in HostDoctor
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S11PairingFixtureApi };
          win.__CC_PAIRING_FIXTURE__?.runScenarioS07DoctorPartialMissing({
            allHarnessesMissing: true,
          });
        });

        await ensureProjectsVisible(page, q.isMobile);
        await page.locator('[data-testid^="project-new-task-btn-"]').first().click();
        await expect(page.getByTestId('create-task-overlay')).toBeVisible();
        await expect(page.getByTestId('create-task-claude-guarded')).toContainText(
          '宿主机未检测到已登录的 Claude Code，请先在环境体检中完成配置',
        );
        await expect(page.getByTestId('create-task-submit-btn')).toBeDisabled();
        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await page.getByTestId('create-task-open-doctor-btn').click();
        await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();

        await assertZeroOverflow(page);
        await assertZeroFutureStubControls(page);
        expect(errors).toEqual([]);
      });
    });
  }
});
