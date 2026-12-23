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
  // CS-02 Zero-Stub redline for S-20:
  // S-21 manual topbar cross-harness `/handoff` Popover & `Safe-Point Switchback`,
  // S-22 external sessions, S-23 Goal 2.0 HUD, and S-30 global quota dashboard MUST NOT render.
  const forbiddenTexts = [
    '团队与监督',
    'Goal 2.0',
    '外部会话',
    'Safe-Point Switchback',
    '安全点回切',
    '全局额度大盘',
    '一键热切',
  ];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
  await expect(page.getByTestId('task-header-handoff-popover')).toHaveCount(0);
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

async function bootstrapPairedProjectAndTask(page: Page, quadrant: Quadrant) {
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

  // Create a task running Claude Opus 5.5 (member of built-in `opus-5.5` Equivalence Group)
  await ensureProjectsVisible(page, quadrant.isMobile);
  await page.getByTestId('project-new-task-btn-proj-001').click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-executor-claude').click();
  await page.getByTestId('create-task-model-claude-opus-5-5').click();
  await page.getByTestId('create-task-title-input').fill('S-20 等价模型组与额度守卫实机演练');
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
}

for (const q of QUADRANTS) {
  test.describe(`S-20 Quota Health, Equivalence Groups, Fallback Chain & Zero Mis-Switch (${q.name})`, () => {
    test.use({
      viewport: { width: q.width, height: q.height },
      deviceScaleFactor: 2,
      isMobile: q.isMobile,
      hasTouch: q.isMobile,
      colorScheme: q.theme,
    });

    test('Scenario 1: 3-level Quota Health Bar, Shared Quota Guard, Equivalence Groups & Project Fallback Chain settings', async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });

      await bootstrapPairedProjectAndTask(page, q);
      await ensureProjectsVisible(page, q.isMobile);

      // 1. Empty state -> Healthy (< 80%) -> Warning (85% Shared Quota Guard)
      await expect(page.getByTestId('sidebar-quota-empty-bar')).toBeVisible();

      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setQuotaSnapshots: (
              quotas: Array<{
                harness: 'claude' | 'droid' | 'agy' | 'codex';
                channelId: string;
                usagePct: number;
                health: 'healthy' | 'warning' | 'exhausted';
                resetsAtMs: number | null;
                updatedAtMs: number;
              }>,
            ) => void;
          };
        };
        const now = Date.now();
        win.__CC_PAIRING_FIXTURE__?.setQuotaSnapshots([
          {
            harness: 'claude',
            channelId: 'default',
            usagePct: 42,
            health: 'healthy',
            resetsAtMs: null,
            updatedAtMs: now,
          },
        ]);
      });

      await expect(page.getByTestId('sidebar-quota-dot')).toHaveAttribute('data-health', 'healthy');
      await expect(page.getByTestId('sidebar-quota-pct')).toHaveText('42%');
      const pctTabular = await page
        .getByTestId('sidebar-quota-pct')
        .evaluate((el) => window.getComputedStyle(el).fontVariantNumeric);
      expect(pctTabular).toContain('tabular-nums');

      // Transition to 85% Warning -> activates Shared Quota Guard
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setQuotaSnapshots: (
              quotas: Array<{
                harness: 'claude' | 'droid' | 'agy' | 'codex';
                channelId: string;
                usagePct: number;
                health: 'healthy' | 'warning' | 'exhausted';
                resetsAtMs: number | null;
                updatedAtMs: number;
              }>,
            ) => void;
          };
        };
        const now = Date.now();
        win.__CC_PAIRING_FIXTURE__?.setQuotaSnapshots([
          {
            harness: 'claude',
            channelId: 'default',
            usagePct: 85,
            health: 'warning',
            resetsAtMs: now + 1_120_000,
            updatedAtMs: now,
          },
          {
            harness: 'droid',
            channelId: 'default',
            usagePct: 44,
            health: 'healthy',
            resetsAtMs: null,
            updatedAtMs: now,
          },
          {
            harness: 'agy',
            channelId: 'default',
            usagePct: 18,
            health: 'healthy',
            resetsAtMs: null,
            updatedAtMs: now,
          },
        ]);
      });

      await expect(page.getByTestId('sidebar-quota-dot')).toHaveAttribute('data-health', 'warning');
      await expect(page.getByTestId('sidebar-quota-pct')).toHaveText('85%');
      await expect(page.getByTestId('sidebar-quota-shared-guard-badge')).toBeVisible();

      // Open detail Popover (desktop) / Bottom Sheet (iOS)
      await page.getByTestId('sidebar-quota-bar').click();
      await expect(page.getByTestId('quota-detail-overlay')).toBeVisible();
      await expect(page.getByTestId('quota-shared-guard-banner')).toBeVisible();
      await expect(page.getByTestId('quota-detail-row-claude-default')).toBeVisible();
      await expect(page.getByTestId('quota-detail-row-agy-default')).toBeVisible();

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      if (q.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s20-quota-bar-and-settings-${q.name}.png`,
        fullPage: false,
      });

      // Jump straight to Equivalence Groups & Threshold in unified Host Doctor & Settings
      await page.getByTestId('quota-detail-open-settings-btn').click();
      await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
      await expect(page.getByTestId('settings-eq-card-opus-5.5')).toBeVisible();
      await page.getByTestId('settings-quota-warning-pct-input').fill('75');
      await page.getByTestId('settings-eq-add-group-btn').click();
      await expect(page.getByTestId('settings-eq-card-custom-group-1')).toBeVisible();
      await page.getByTestId('settings-save-btn').click();
      await expect(page.getByTestId('settings-save-success-banner')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('doctor-settings-overlay')).toBeHidden();

      // Verify independent Project Fallback Chain editor in ProjectSettingsOverlay
      await ensureProjectsVisible(page, q.isMobile);
      await page.getByTestId('project-settings-btn-proj-001').click();
      await expect(page.getByTestId('project-settings-overlay')).toBeVisible();
      await expect(page.getByTestId('project-fallback-chain-section')).toBeVisible();
      await page.getByTestId('project-fallback-up-1').click();
      await page.getByTestId('project-settings-save-btn').click();
      await expect(page.getByTestId('project-settings-success-banner')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('project-settings-overlay')).toBeHidden();

      // Verify window reset rollback immediately clears Shared Quota Guard (`S-20` §4.2 row 2)
      await ensureProjectsVisible(page, q.isMobile);
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setQuotaSnapshots: (
              quotas: Array<{
                harness: 'claude' | 'droid' | 'agy' | 'codex';
                channelId: string;
                usagePct: number;
                health: 'healthy' | 'warning' | 'exhausted';
                resetsAtMs: number | null;
                updatedAtMs: number;
              }>,
            ) => void;
          };
        };
        win.__CC_PAIRING_FIXTURE__?.setQuotaSnapshots([
          {
            harness: 'claude',
            channelId: 'default',
            usagePct: 12,
            health: 'healthy',
            resetsAtMs: null,
            updatedAtMs: Date.now(),
          },
        ]);
      });
      await expect(page.getByTestId('sidebar-quota-dot')).toHaveAttribute('data-health', 'healthy');
      await expect(page.getByTestId('sidebar-quota-shared-guard-badge')).toHaveCount(0);

      expect(consoleErrors).toEqual([]);
    });

    test('Scenario 2 & 3: Transient 503 0% mis-switch, 3-tier recovery banner, one-click switch preserving draft & All-Exhausted countdown', async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });

      await bootstrapPairedProjectAndTask(page, q);
      await closeProjectsIfMobile(page, q.isMobile);

      // Scenario 2: TransientNetwork backoff retry -> calm inline notice, ZERO rate-limit banner, ZERO switch
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            triggerTransientNetworkRetry: (opts?: {
              taskId?: string;
              recoverAfterRetry?: boolean;
            }) => void;
          };
        };
        win.__CC_STREAM_FIXTURE__?.triggerTransientNetworkRetry({
          taskId: 'task-001',
          recoverAfterRetry: true,
        });
      });
      await expect(page.getByTestId('stream-transient-retry-notice')).toBeVisible();
      await expect(page.getByTestId('stream-transient-retry-notice')).toContainText(
        '网络瞬时波动，正在原位退避重试（第 1/2 次）…',
      );
      await expect(page.getByTestId('stream-turn-error-banner')).toHaveCount(0);
      await expect(page.getByTestId('engineering-stream-workspace')).toContainText(
        '瞬时网络波动已自动退避重试恢复，未触发限流切流。',
      );
      await expect(page.getByTestId('task-header-executor-badge')).toContainText(
        'Claude Code · claude-opus-5-5',
      );

      // Write an unsent Composer draft before rate-limit hits (`CS-07` draft preservation check)
      const composer = page.getByTestId('stream-composer-textarea');
      await composer.fill('切流后继续保留的未发草稿与排查要点');

      // Scenario 3a: Tier 2 Equivalence Group recommendation (Claude 100%, Droid 68%, AGY 18%)
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setQuotaSnapshots: (
              quotas: Array<{
                harness: 'claude' | 'droid' | 'agy' | 'codex';
                channelId: string;
                usagePct: number;
                health: 'healthy' | 'warning' | 'exhausted';
                resetsAtMs: number | null;
                updatedAtMs: number;
              }>,
            ) => void;
          };
          __CC_STREAM_FIXTURE__?: {
            triggerRateLimitExhausted: (
              harness: 'claude',
              opts?: { taskId?: string; resetsInMs?: number },
            ) => void;
          };
        };
        const now = Date.now();
        win.__CC_PAIRING_FIXTURE__?.setQuotaSnapshots([
          {
            harness: 'claude',
            channelId: 'default',
            usagePct: 100,
            health: 'exhausted',
            resetsAtMs: now + 1_120_000,
            updatedAtMs: now,
          },
          {
            harness: 'droid',
            channelId: 'default',
            usagePct: 68,
            health: 'healthy',
            resetsAtMs: null,
            updatedAtMs: now,
          },
          {
            harness: 'agy',
            channelId: 'default',
            usagePct: 18,
            health: 'healthy',
            resetsAtMs: null,
            updatedAtMs: now,
          },
        ]);
        win.__CC_STREAM_FIXTURE__?.triggerRateLimitExhausted('claude', {
          taskId: 'task-001',
          resetsInMs: 1_120_000,
        });
      });

      const rateBanner = page.getByTestId('stream-turn-error-banner');
      await expect(rateBanner).toBeVisible();
      await expect(rateBanner).toHaveAttribute('data-error-code', 'RATE_LIMIT_EXHAUSTED');
      const switchBtn = page.getByTestId('quota-switch-recommended-btn');
      await expect(switchBtn).toHaveAttribute('data-resolution-tier', 'equivalence_group');
      await expect(switchBtn).toContainText('一键切换同等价组执行器 · Antigravity');

      if (q.isMobile) {
        const btnHeight = await switchBtn.evaluate((el) => el.getBoundingClientRect().height);
        expect(btnHeight).toBeGreaterThanOrEqual(48);
        await assertMobileTouchTargetsAndInputs(page);
      }
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      // Capture `@2x` screenshot of the RATE_LIMIT_EXHAUSTED banner + one-click Equivalence Group CTA + sidebar Quota Health Bar
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s20-rate-limit-switch-recovery-${q.name}.png`,
        fullPage: false,
      });

      // Verify in-banner [查看额度明细] opens QuotaDetailOverlay (Bottom Sheet on iOS, Modal on Desktop)
      await page.getByTestId('banner-open-quota-detail-btn').click();
      await expect(page.getByTestId('quota-detail-overlay')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('quota-detail-overlay')).toBeHidden();

      // Click one-click switch -> smoothly updates header executor, collapses stale banner, preserves Composer draft 100%
      await switchBtn.click();
      await expect(page.getByTestId('stream-quota-switched-note')).toBeVisible();
      await expect(page.getByTestId('task-header-executor-badge')).toContainText(
        'Antigravity · claude-opus-5-5-high',
      );
      await expect(composer).toHaveValue('切流后继续保留的未发草稿与排查要点');

      // Scenario 3b: All-Exhausted tier -> displays live tabular-nums reset countdown (`同互通组与项目降级链配额均已耗尽`)
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setQuotaSnapshots: (
              quotas: Array<{
                harness: 'claude' | 'droid' | 'agy' | 'codex';
                channelId: string;
                usagePct: number;
                health: 'healthy' | 'warning' | 'exhausted';
                resetsAtMs: number | null;
                updatedAtMs: number;
              }>,
            ) => void;
          };
          __CC_STREAM_FIXTURE__?: {
            triggerRateLimitExhausted: (
              harness: 'agy',
              opts?: { taskId?: string; resetsInMs?: number },
            ) => void;
          };
        };
        const now = Date.now();
        win.__CC_PAIRING_FIXTURE__?.setQuotaSnapshots([
          { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 1_120_000, updatedAtMs: now },
          { harness: 'droid', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 1_500_000, updatedAtMs: now },
          { harness: 'agy', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 600_000, updatedAtMs: now },
          { harness: 'codex', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 1_800_000, updatedAtMs: now },
        ]);
        win.__CC_STREAM_FIXTURE__?.triggerRateLimitExhausted('agy', {
          taskId: 'task-001',
          resetsInMs: 600_000,
        });
      });

      const countdown = page.getByTestId('quota-all-exhausted-countdown');
      await expect(countdown).toBeVisible();
      await expect(countdown).toContainText('同互通组与项目降级链配额均已耗尽，预计');
      const countdownTabular = await countdown.evaluate(
        (el) => window.getComputedStyle(el).fontVariantNumeric,
      );
      expect(countdownTabular).toContain('tabular-nums');
      await expect(page.getByTestId('quota-switch-recommended-btn')).toHaveCount(0);

      expect(consoleErrors).toEqual([]);
    });
  });
}
