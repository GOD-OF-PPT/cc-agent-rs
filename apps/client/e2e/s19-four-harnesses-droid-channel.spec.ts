import { expect, test, type Page } from '@playwright/test';

const ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';

interface Quadrant {
  name: string;
  width: number;
  height: number;
  theme: 'dark' | 'light';
  isMobile: boolean;
}

const QUADRANTS: readonly Quadrant[] = [
  { name: 'desktop-dark', width: 1440, height: 900, theme: 'dark', isMobile: false },
  { name: 'desktop-light', width: 1440, height: 900, theme: 'light', isMobile: false },
  { name: 'ios-dark', width: 390, height: 844, theme: 'dark', isMobile: true },
  { name: 'ios-light', width: 390, height: 844, theme: 'light', isMobile: true },
];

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
    const badButtons: Array<{ text: string; testid: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 44 || rect.width < 44) {
        badButtons.push({
          text: (btn.textContent || '').trim().slice(0, 24),
          testid: btn.getAttribute('data-testid') || '',
          w: Math.round(rect.width),
          h: Math.round(rect.height),
        });
      }
    }
    const badInputs: Array<{ tag: string; fontSize: number }> = [];
    for (const input of Array.from(document.querySelectorAll('input, textarea'))) {
      const rect = input.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      const fs = parseFloat(window.getComputedStyle(input).fontSize || '0');
      if (fs < 16) {
        badInputs.push({ tag: input.tagName, fontSize: fs });
      }
    }
    return { badButtons, badInputs };
  });
  expect(violations.badButtons).toEqual([]);
  expect(violations.badInputs).toEqual([]);
}

async function assertZeroOverflow(page: Page) {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(hasOverflow).toBe(false);
}

async function assertZeroFutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for S-19: S-20 quota bar & `opus-5.5` equivalence group,
  // S-21 cross-harness `/handoff` hot-switch, S-22 external sessions, S-23 Goal 2.0 HUD MUST NOT render.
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

async function bootstrapPairedProject(page: Page, quadrant: Quadrant) {
  await page.addInitScript((theme: string) => {
    localStorage.clear();
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
  }, quadrant.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: unknown;
      __CC_STREAM_FIXTURE__?: unknown;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });
  await page.evaluate(() => {
    const win = window as unknown as {
      __CC_PAIRING_FIXTURE__?: {
        seedPairedState: () => void;
        resetProjectsForHost: () => void;
        setTaskCreateLatencyMs: (ms: number) => void;
        seedVirtualHostFs: (
          entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
        ) => void;
      };
      __CC_STREAM_FIXTURE__?: { resetStream: () => void };
    };
    win.__CC_PAIRING_FIXTURE__?.seedPairedState();
    win.__CC_PAIRING_FIXTURE__?.resetProjectsForHost();
    win.__CC_PAIRING_FIXTURE__?.setTaskCreateLatencyMs(20);
    win.__CC_PAIRING_FIXTURE__?.seedVirtualHostFs([
      {
        path: '/Users/gordon/workspace/cc-agent-rs',
        exists: true,
        isGitRepo: true,
        branch: 'main',
      },
    ]);
    win.__CC_STREAM_FIXTURE__?.resetStream();
  });

  await expect(page.getByTestId('topbar-projects-toggle')).toBeVisible();
  await ensureProjectsVisible(page, quadrant.isMobile);
  await page.getByTestId('sidebar-add-project-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeVisible();
  if (quadrant.isMobile) {
    await page.getByTestId('project-add-tab-local').click();
  }
  await page
    .getByTestId('project-local-path-input')
    .fill('/Users/gordon/workspace/cc-agent-rs');
  await expect(page.getByTestId('project-preflight-git-ready')).toBeVisible();
  await page.getByTestId('project-register-submit-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeHidden();
}

for (const q of QUADRANTS) {
  test.describe(`S-19 Four Harnesses, Droid Slow Boot & Dual Channel (${q.name})`, () => {
    test.use({
      viewport: { width: q.width, height: q.height },
      deviceScaleFactor: 2,
      isMobile: q.isMobile,
      hasTouch: q.isMobile,
      colorScheme: q.theme,
    });

    test('Scenario 1: all 4 Harnesses unlocked, Codex xhigh clamp, single-channel zero noise & Droid non-blocking slow cold-boot stage', async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });

      await bootstrapPairedProject(page, q);
      await ensureProjectsVisible(page, q.isMobile);
      await page.getByTestId('project-new-task-btn-proj-001').click();
      await expect(page.getByTestId('create-task-overlay')).toBeVisible();

      // 1. All 4 production Harnesses visible; single-channel mode hides channel picker (zero noise)
      await expect(page.getByTestId('create-task-executor-claude')).toBeVisible();
      await expect(page.getByTestId('create-task-executor-agy')).toBeVisible();
      await expect(page.getByTestId('create-task-executor-codex')).toBeVisible();
      await expect(page.getByTestId('create-task-executor-droid')).toBeVisible();
      await expect(page.getByTestId('create-task-channel-group')).toHaveCount(0);
      await assertZeroFutureStubs(page);

      // 2. Dirty title preserved across executor switches + Codex effort clamping (`max` -> `xhigh`)
      await page.getByTestId('create-task-title-input').fill('核验四执行器与 Droid 15s 冷启动');
      await page.getByTestId('create-task-effort-max').click();
      await page.getByTestId('create-task-executor-codex').click();
      await expect(page.getByTestId('create-task-title-input')).toHaveValue(
        '核验四执行器与 Droid 15s 冷启动',
      );
      await expect(page.getByTestId('create-task-model-gpt-6.2-sol')).toBeVisible();
      await expect(page.getByTestId('create-task-effort-max')).toHaveCount(0);
      await expect(page.getByTestId('create-task-effort-xhigh')).toHaveAttribute(
        'aria-checked',
        'true',
      );
      await expect(page.getByTestId('create-task-effort-clamped-hint')).toContainText(
        '当前模型最高支持 xhigh 推理档位，已自动对齐',
      );

      // 3. Switch to Factory Droid (`claude-opus-5-5 · high`) and submit
      await page.getByTestId('create-task-executor-droid').click();
      await expect(page.getByTestId('create-task-model-claude-opus-5-5')).toBeVisible();
      await page.getByTestId('create-task-effort-high').click();
      await page.getByTestId('create-task-submit-btn').click();
      await expect(page.getByTestId('create-task-overlay')).toBeHidden();

      // Read-only header badge shows exact `Factory Droid · claude-opus-5-5 · high`; zero channel trigger on single channel
      await expect(page.getByTestId('task-header-executor-badge')).toContainText(
        'Factory Droid · claude-opus-5-5 · high',
      );
      await expect(page.getByTestId('task-header-channel-trigger')).toHaveCount(0);

      // 4. Trigger Droid slow cold-boot stage (`150ms–15s` non-blocking inline row, zero full-screen backdrop)
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            seedScenario: (id: string, opts?: { taskId?: string; gated?: boolean }) => void;
          };
        };
        win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-19-droid-slow-boot-and-four-harnesses', {
          taskId: 'task-001',
          gated: true,
        });
      });

      await expect(page.getByTestId('stream-droid-cold-boot-stage')).toBeVisible();
      await expect(page.getByTestId('stream-droid-cold-boot-stage')).toContainText(
        '正在启动 Factory Droid ACP 会话（冷启动约 6–8s）…',
      );
      await expect(page.getByTestId('stream-droid-cold-boot-interrupt-btn')).toBeVisible();
      // Zero full-screen backdrop locks the UI during cold boot!
      expect(await page.locator('.cc-overlay-backdrop').count()).toBe(0);
      if (!q.isMobile) {
        await expect(page.getByTestId('project-sidebar')).toBeVisible();
      }

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      if (q.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s19-four-harnesses-droid-boot-${q.name}.png`,
        fullPage: false,
      });

      // 5. Complete turn -> cold-boot stage disappears and stream finishes cleanly
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: { completeActiveTurn: () => void };
        };
        win.__CC_STREAM_FIXTURE__?.completeActiveTurn();
      });
      await expect(page.getByTestId('stream-droid-cold-boot-stage')).toHaveCount(0);
      await expect(page.getByTestId('engineering-stream-workspace')).toContainText(
        'is_sticky_bottom_engaged',
      );
      expect(consoleErrors).toEqual([]);
    });

    test('Scenario 2 & 3: dual-channel zero-handoff switch, Droid 15s boot timeout retry & Codex PTY relogin recovery', async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });

      await bootstrapPairedProject(page, q);

      // 1. Configure dual Factory Droid channels (`default` + `sub-b`)
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setHarnessChannels: (
              harness: 'droid',
              channels: Array<{
                harness: 'droid';
                channelId: string;
                displayName: string;
                isDefault: boolean;
              }>,
            ) => void;
          };
        };
        win.__CC_PAIRING_FIXTURE__?.setHarnessChannels('droid', [
          {
            harness: 'droid',
            channelId: 'default',
            displayName: '默认订阅 (default)',
            isDefault: true,
          },
          {
            harness: 'droid',
            channelId: 'sub-b',
            displayName: '备用订阅 (sub-b)',
            isDefault: false,
          },
        ]);
      });

      // Create Droid task with channel selector visible in CreateTaskOverlay
      await ensureProjectsVisible(page, q.isMobile);
      await page.getByTestId('project-new-task-btn-proj-001').click();
      await expect(page.getByTestId('create-task-overlay')).toBeVisible();
      await page.getByTestId('create-task-executor-droid').click();
      await expect(page.getByTestId('create-task-channel-group')).toBeVisible();
      await expect(page.getByTestId('create-task-channel-default')).toBeVisible();
      await expect(page.getByTestId('create-task-channel-sub-b')).toBeVisible();
      await page.getByTestId('create-task-title-input').fill('双订阅池内零交接直切与重登验证');
      await page.getByTestId('create-task-submit-btn').click();
      await expect(page.getByTestId('create-task-overlay')).toBeHidden();

      // 2. Seed dual-channel completed turn and switch channel in-pool via header trigger (`default` -> `sub-b`)
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            seedScenario: (id: string, opts?: { taskId?: string }) => void;
          };
        };
        win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-19-dual-channel-zero-handoff-switch', {
          taskId: 'task-001',
        });
      });
      await expect(page.getByTestId('task-header-channel-trigger')).toContainText('default');
      await page.getByTestId('task-header-channel-trigger').click();

      if (q.isMobile) {
        await expect(page.getByTestId('task-header-channel-sheet')).toBeVisible();
        const optHeight = await page
          .getByTestId('task-header-channel-sheet-opt-sub-b')
          .evaluate((el) => el.getBoundingClientRect().height);
        expect(optHeight).toBeGreaterThanOrEqual(48);
        await page.getByTestId('task-header-channel-sheet-opt-sub-b').click();
        await expect(page.getByTestId('task-header-channel-sheet')).toBeHidden();
      } else {
        await expect(page.getByTestId('task-header-channel-popover')).toBeVisible();
        await page.getByTestId('task-header-channel-popover-opt-sub-b').click();
        await expect(page.getByTestId('task-header-channel-popover')).toBeHidden();
      }
      await expect(page.getByTestId('task-header-channel-trigger')).toContainText('sub-b');

      // 3. Trigger Droid 15s `HARNESS_BOOT_TIMEOUT` and capture `@2x` visual check screenshot!
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            triggerHarnessBootTimeout: (harness: 'droid', taskId?: string) => void;
          };
        };
        win.__CC_STREAM_FIXTURE__?.triggerHarnessBootTimeout('droid', 'task-001');
      });
      const bootBanner = page.locator(
        '[data-testid="stream-turn-error-banner"][data-error-code="HARNESS_BOOT_TIMEOUT"]',
      );
      await expect(bootBanner).toBeVisible();
      await expect(bootBanner).toContainText(
        '执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响',
      );
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      if (q.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s19-dual-channel-recovery-${q.name}.png`,
        fullPage: false,
      });

      // Retry boot timeout cleanly
      await page.getByTestId('boot-timeout-retry-btn').click();
      await expect(page.getByTestId('engineering-stream-workspace')).toContainText(
        '已重新启动',
      );

      // 4. Codex `HARNESS_AUTH_EXPIRED` -> desktop PTY prefill `codex login` (no newline!) -> verify & resume
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            seedScenario: (id: string, opts?: { taskId?: string }) => void;
          };
        };
        win.__CC_STREAM_FIXTURE__?.seedScenario(
          'scenario-19-droid-boot-timeout-and-codex-auth-recovery',
          { taskId: 'task-001' },
        );
      });
      const authBanner = page.locator(
        '[data-testid="stream-turn-error-banner"][data-error-code="HARNESS_AUTH_EXPIRED"]',
      );
      await expect(authBanner).toBeVisible();

      if (!q.isMobile) {
        await page.getByTestId('auth-open-pty-relogin-btn').click();
        await expect(page.getByTestId('terminal-pane')).toBeVisible();
        await expect
          .poll(async () =>
            page.evaluate(() => {
              const win = window as unknown as {
                __CC_STREAM_FIXTURE__?: { getStats: () => { ptyWrittenTexts: string[] } };
              };
              return (win.__CC_STREAM_FIXTURE__?.getStats().ptyWrittenTexts ?? []).join('');
            }),
          )
          .toContain('codex login');
        // Never blind-submitted with Enter before user confirmation
        const preWrites = await page.evaluate(() => {
          const win = window as unknown as {
            __CC_STREAM_FIXTURE__?: { getStats: () => { ptyWrittenTexts: string[] } };
          };
          return (win.__CC_STREAM_FIXTURE__?.getStats().ptyWrittenTexts ?? []).join('');
        });
        expect(preWrites).toBe('codex login');
        // Simulate user pressing Enter in PTY to execute `codex login`
        await page.getByTestId('pty-xterm-container').click();
        await page.keyboard.press('Enter');
      } else {
        // Mobile: simulate host-side `codex login` completion before clicking verify & resume
        await page.evaluate(() => {
          const win = window as unknown as {
            __CC_PAIRING_FIXTURE__?: {
              setHarnessAuthState: (harness: 'codex', state: 'ready', installed?: boolean) => void;
            };
          };
          win.__CC_PAIRING_FIXTURE__?.setHarnessAuthState('codex', 'ready', true);
        });
      }

      await page.getByTestId('auth-verify-resume-btn').click();
      await expect(page.getByTestId('stream-auth-resumed-note')).toBeVisible();
      await expect(page.getByTestId('engineering-stream-workspace')).toContainText(
        'thread/resume',
      );
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      expect(consoleErrors).toEqual([]);
    });
  });
}
