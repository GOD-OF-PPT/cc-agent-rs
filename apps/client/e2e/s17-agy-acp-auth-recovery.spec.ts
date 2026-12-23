import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S17_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S17PairingFixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  setHarnessAuthState(
    harness: 'claude' | 'agy',
    authState: 'ready' | 'auth_required',
    installed?: boolean,
  ): void;
}

interface S17StreamFixtureApi {
  seedScenario(scenarioId: string, options?: { taskId?: string }): void;
  startAgyMutatingToolTurn(taskId?: string): void;
  triggerAgyBootTimeout(taskId?: string): void;
  getStats(): {
    steeredCount: number;
    forcePreemptCount: number;
    resumedTurnCount: number;
    ptyWrittenTexts: string[];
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

async function assertZeroM2FutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for M1 completion (`S-17` §19):
  // Zero Codex/Droid options, zero quota bar, zero /handoff switcher, zero Goal 2.0 HUD.
  const forbiddenTexts = [
    '团队与监督',
    '设计稿',
    '全局看板',
    '外部会话',
    '审批待办',
    '额度条',
    'opus-5.5',
    '一键热切',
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

async function openPairedWorkspaceWithAgyTask(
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
      __CC_PAIRING_FIXTURE__?: S17PairingFixtureApi;
      __CC_STREAM_FIXTURE__?: S17StreamFixtureApi;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });

  await page.evaluate(() => {
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S17PairingFixtureApi };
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
  await page.getByTestId('project-new-task-btn-proj-001').click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();

  // Zero-Stub CS-02 assertion (updated for S-19 full 4-Harness unlock): all 4 Harnesses visible, zero S-20+ stubs
  const overlayText = await page.getByTestId('create-task-overlay').innerText();
  expect(overlayText).toContain('Claude Code');
  expect(overlayText).toContain('Antigravity (AGY)');
  expect(overlayText).toContain('Codex');
  expect(overlayText).toContain('Factory Droid');
  expect(overlayText).not.toContain('opus-5.5');
  expect(overlayText).not.toContain('额度条');

  // Switch executor to Antigravity (AGY) and verify dynamic model catalog (Popover on Desktop / Sheet on Mobile)
  await page.getByTestId('create-task-executor-agy').click();
  await expect(page.getByTestId('create-task-model-claude-opus-4-6')).toBeVisible();
  await expect(page.getByTestId('create-task-model-gemini-2.5-pro')).toBeVisible();

  await page.getByTestId('create-task-model-picker-trigger').click();
  if (quadrant.isMobile) {
    await expect(page.getByTestId('create-task-model-sheet')).toBeVisible();
    const optHeight = await page
      .getByTestId('create-task-model-sheet-opt-claude-opus-4-6')
      .evaluate((el) => el.getBoundingClientRect().height);
    expect(optHeight).toBeGreaterThanOrEqual(48);
    await page.getByTestId('create-task-model-sheet-opt-claude-opus-4-6').click();
    await expect(page.getByTestId('create-task-model-sheet')).toBeHidden();
  } else {
    await expect(page.getByTestId('create-task-model-popover')).toBeVisible();
    // Esc closes ONLY the model Popover, keeping CreateTaskOverlay intact & restoring focus (`S-17` §四 4.1)
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('create-task-model-popover')).toBeHidden();
    await expect(page.getByTestId('create-task-overlay')).toBeVisible();
    // Re-open and click an option to prove desktop Popover stacks above parent modal cleanly
    await page.getByTestId('create-task-model-picker-trigger').click();
    await expect(page.getByTestId('create-task-model-popover')).toBeVisible();
    await page.getByTestId('create-task-model-popover-opt-claude-opus-4-6').click();
    await expect(page.getByTestId('create-task-model-popover')).toBeHidden();
  }

  await page.getByTestId('create-task-title-input').fill(taskTitle);
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await expect(page.getByTestId('task-header-title')).toHaveText(taskTitle);
  await expect(page.getByTestId('task-header-executor-badge')).toContainText(
    'Antigravity · claude-opus-4-6',
  );

  return 'task-001';
}

test.describe('S-17 AGY ACP Adapter, SoftPreempt & Auth Recovery + M1 Exit Audit (4 Quadrants)', () => {
  test.beforeAll(() => {
    fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
  });

  for (const q of QUADRANTS) {
    test.describe(q.name, () => {
      test.use({
        viewport: q.viewport,
        deviceScaleFactor: 2,
        isMobile: q.isMobile,
        hasTouch: q.hasTouch,
      });

      test('scenario-17-agy-acp-happy-and-image + scenario-17-soft-preempt-wait-and-force + M1 Exit Audit', async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        const taskId = await openPairedWorkspaceWithAgyTask(
          page,
          q,
          '验证 AGY ACP 读图、审批与 SoftPreempt 改向',
        );

        // Verify scoped `/` slash command isolation for AGY (`.agy/commands` only, zero `.claude/commands`)
        const composer = page.getByTestId('stream-composer-textarea');
        await composer.fill('/');
        await expect(page.getByTestId('slash-popover')).toBeVisible();
        const slashText = await page.getByTestId('slash-popover').innerText();
        expect(slashText).toContain('/agy-plan-audit');
        expect(slashText).toContain('/undo');
        expect(slashText).toContain('/handoff');
        expect(slashText).not.toContain('/claude-compact-audit');
        expect(slashText).not.toContain('/goal');
        await composer.fill('');

        // Scenario 1: AGY ACP happy path + native image attachment + ReadOnly micro-capsule + ApprovalCard
        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S17StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-17-agy-acp-happy-and-image', {
            taskId: tid,
          });
        }, taskId);

        await expect(page.getByTestId('stream-user-asset-thumb')).toBeVisible();
        await expect(page.getByTestId('readonly-tool-capsule')).toBeVisible();
        await expect(page.getByTestId('approval-card-appr-s17-acp-perm')).toBeVisible();
        await page.getByTestId('approval-allow-once-btn-appr-s17-acp-perm').click();
        await expect(page.getByTestId('engineering-stream-workspace')).toContainText(
          'Antigravity ACP 1.26 原生读图与反向',
        );

        // Scenario 2a: Pure thinking state -> instant SoftPreempt (`⚡ 已改向并续跑`)
        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S17StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-17-soft-preempt-wait-and-force', {
            taskId: tid,
          });
        }, taskId);
        await expect(page.getByTestId('thinking-block')).toBeVisible();
        await composer.fill('先跳过基准压测，优先补齐权限回调单测');
        await composer.press('Enter');
        await expect(page.getByTestId('stream-steer-anchor')).toContainText('⚡ 已改向并续跑');

        // Scenario 2b: Mutating ShellExec in flight -> 10s SoftPreempt waiting bar + [立即强断并改向]
        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S17StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.startAgyMutatingToolTurn(tid);
        }, taskId);
        await expect(
          page.locator('[data-testid="shell-exec-row"][data-shell-status="running"]'),
        ).toBeVisible();
        await composer.fill('强断全量测试，先只跑 s17_agy_acp_adapter');
        await composer.press('Enter');

        const waitingBar = page.getByTestId('stream-steer-waiting-bar');
        await expect(waitingBar).toBeVisible();
        await expect(waitingBar).toContainText('⏳ 等待当前工具落定后注入引导（剩余');
        const forceBtn = page.getByTestId('steer-force-preempt-btn');
        await expect(forceBtn).toBeVisible();
        if (q.isMobile) {
          const rect = await forceBtn.evaluate((el) => el.getBoundingClientRect());
          expect(rect.height).toBeGreaterThanOrEqual(44);
          expect(rect.width).toBeGreaterThanOrEqual(44);
        }

        await assertZeroOverflow(page);
        await assertZeroM2FutureStubs(page);

        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s17-agy-soft-preempt-${q.key}.png`),
          fullPage: false,
        });

        await forceBtn.click();
        await expect(waitingBar).toBeHidden();
        await expect(page.getByTestId('stream-steer-anchor').last()).toContainText(
          '⚡ 已改向并续跑',
        );
        await expect(page.getByTestId('engineering-stream-workspace')).toContainText(
          'ProcessTreeGuard 强断在途工具',
        );

        // M1 Exit Audit: Task header rollback & disposal controls remain wired and ready once idle
        await expect(page.getByTestId('task-header-dispose-btn')).toBeEnabled();
        await assertZeroOverflow(page);
        expect(errors).toEqual([]);
      });

      test('scenario-17-auth-expired-pty-relogin-resume (Desktop PTY prefill vs Mobile recovery)', async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        const taskId = await openPairedWorkspaceWithAgyTask(
          page,
          q,
          '验证 AGY 登录过期挂起与终端重登恢复',
        );

        await page.evaluate((tid) => {
          const w = window as unknown as { __CC_STREAM_FIXTURE__: S17StreamFixtureApi };
          w.__CC_STREAM_FIXTURE__.seedScenario('scenario-17-auth-expired-pty-relogin-resume', {
            taskId: tid,
          });
        }, taskId);

        const authBanner = page.getByTestId('stream-turn-error-banner');
        await expect(authBanner).toBeVisible();
        await expect(authBanner).toContainText(
          '当前执行器订阅登录已过期，任务已安全挂起（MacBook-Pro-M4 · AGY）',
        );
        // Task enters safe PausedStandby (never Failed or wiped)
        await expect(page.getByTestId('task-header-status-badge')).toHaveText('空闲就绪');

        // Premature click before relogin -> guarded copy, zero data loss
        const verifyBtn = page.getByTestId('auth-verify-resume-btn');
        if (q.isMobile) {
          await expect(page.getByTestId('auth-open-pty-relogin-btn')).toHaveCount(0);
          await expect(page.getByTestId('auth-mobile-relogin-hint')).toBeVisible();
          const btnRect = await verifyBtn.evaluate((el) => el.getBoundingClientRect());
          expect(btnRect.height).toBeGreaterThanOrEqual(48);
        }
        await verifyBtn.click();
        await expect(page.getByTestId('auth-resume-guard-notice')).toContainText(
          '仍未检测到有效 AGY 登录态，请确认终端中已完成 agy login',
        );

        if (!q.isMobile) {
          // Desktop: click [打开内置终端重新登录] -> expands right pane to PTY & prefills `agy login` without newline!
          await page.getByTestId('auth-open-pty-relogin-btn').click();
          await expect(page.getByTestId('terminal-pane')).toBeVisible();
          await expect
            .poll(async () => {
              const texts = await page.evaluate(() => {
                const w = window as unknown as { __CC_STREAM_FIXTURE__: S17StreamFixtureApi };
                return w.__CC_STREAM_FIXTURE__.getStats().ptyWrittenTexts;
              });
              return texts.join('');
            })
            .toContain('agy login');

          // Confirm zero blind Enter was sent automatically!
          const writtenBeforeEnter = await page.evaluate(() => {
            const w = window as unknown as { __CC_STREAM_FIXTURE__: S17StreamFixtureApi };
            return w.__CC_STREAM_FIXTURE__.getStats().ptyWrittenTexts.join('');
          });
          expect(writtenBeforeEnter).toBe('agy login');
        }

        await assertZeroOverflow(page);
        await assertZeroM2FutureStubs(page);

        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s17-auth-relogin-recovery-${q.key}.png`),
          fullPage: false,
        });

        if (!q.isMobile) {
          // User confirms Enter in built-in PTY -> simulated `agy login` flips host auth state to Ready
          await page.getByTestId('pty-xterm-container').click();
          await page.keyboard.press('Enter');
        } else {
          // Mobile: user completed `agy login` on Host terminal
          await page.evaluate(() => {
            const w = window as unknown as { __CC_PAIRING_FIXTURE__: S17PairingFixtureApi };
            w.__CC_PAIRING_FIXTURE__.setHarnessAuthState('agy', 'ready', true);
          });
        }

        // Click verify & resume -> resumes in-place via ACP `session/load`
        await page.getByTestId('auth-verify-resume-btn').click();
        await expect(page.getByTestId('stream-auth-resumed-note')).toBeVisible();
        await expect(page.getByTestId('engineering-stream-workspace')).toContainText(
          '原位恢复挂起会话并完整保留上下文与附件',
        );

        await assertZeroOverflow(page);
        expect(errors).toEqual([]);
      });
    });
  }
});
