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
  // CS-02 Zero-Stub redline for S-21:
  // S-22 external sessions, S-23 Goal 2.0 HUD, S-25 team/supervisor, and S-30 global quota dashboard MUST NOT render.
  const forbiddenTexts = ['Goal 2.0', '团队与监督', '全局额度大盘'];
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

async function bootstrapTaskOnClaudeOpus(page: Page, quadrant: Quadrant) {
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
        setHandoffSwitchLatencyMs: (ms: number) => void;
        seedVirtualHostFs: (
          entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
        ) => void;
      };
    };
    win.__CC_PAIRING_FIXTURE__?.seedPairedState();
    win.__CC_PAIRING_FIXTURE__?.resetProjectsForHost();
    win.__CC_PAIRING_FIXTURE__?.setTaskCreateLatencyMs(10);
    win.__CC_PAIRING_FIXTURE__?.setHandoffSwitchLatencyMs(20);
    win.__CC_PAIRING_FIXTURE__?.seedVirtualHostFs([
      { path: '/Users/gordon/workspace/cc-agent-rs', exists: true, isGitRepo: true, branch: 'main' },
    ]);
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

  await ensureProjectsVisible(page, quadrant.isMobile);
  await page.getByTestId('project-new-task-btn-proj-001').click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-executor-claude').click();
  await page.getByTestId('create-task-model-claude-opus-5-5').click();
  await page.getByTestId('create-task-title-input').fill('GAS-02 跨执行器无损热切与安全点回切');
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await closeProjectsIfMobile(page, quadrant.isMobile);
  await expect(page.getByTestId('task-workspace-header')).toBeVisible();

  return 'task-001';
}

for (const quadrant of QUADRANTS) {
  test.describe(`S-21 4-Quadrant E2E (${quadrant.name})`, () => {
    test.use({
      viewport: { width: quadrant.width, height: quadrant.height },
      deviceScaleFactor: 2,
      isMobile: quadrant.isMobile,
      hasTouch: quadrant.isMobile,
    });

    test(`GAS-02 lossless /handoff overlay, divider userToggled, multi-hop Lineage, Safe-Point Switchback & failure rollback (${quadrant.name})`, async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') {
          consoleErrors.push(msg.text());
        }
      });

      const taskId = await bootstrapTaskOnClaudeOpus(page, quadrant);

      // 1. Seed GAS-02 rate-limit exhausted scenario on Claude Opus 5.5
      await page.evaluate((tid) => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            triggerRateLimitExhausted: (
              harness: 'claude',
              opts?: { taskId?: string; resetsInMs?: number },
            ) => void;
          };
          __CC_PAIRING_FIXTURE__?: {
            setQuotaSnapshots: (items: Array<Record<string, unknown>>) => void;
          };
        };
        const now = Date.now();
        win.__CC_PAIRING_FIXTURE__?.setQuotaSnapshots([
          { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 900_000, updatedAtMs: now },
          { harness: 'agy', channelId: 'default', usagePct: 18, health: 'healthy', resetsAtMs: now + 3_600_000, updatedAtMs: now },
          { harness: 'droid', channelId: 'default', usagePct: 62, health: 'healthy', resetsAtMs: now + 3_600_000, updatedAtMs: now },
          { harness: 'codex', channelId: 'default', usagePct: 24, health: 'healthy', resetsAtMs: now + 3_600_000, updatedAtMs: now },
        ]);
        win.__CC_STREAM_FIXTURE__?.triggerRateLimitExhausted('claude', {
          taskId: tid,
          resetsInMs: 900_000,
        });
      }, taskId);

      await expect(page.getByTestId('stream-turn-error-banner')).toBeVisible();

      // 2. Preserve unsent Composer draft AND open Handoff Overlay via `/handoff` slash command
      const composer = page.getByTestId('stream-composer-textarea');
      await composer.fill('保留草稿：继续补齐 S-21 验证测试');
      await expect(composer).toHaveValue('保留草稿：继续补齐 S-21 验证测试');

      // Open topbar cross-harness handoff overlay (Popover on Desktop / Bottom Sheet on iOS)
      await page.getByTestId('task-header-handoff-trigger').click();
      const overlay = page.getByTestId(
        quadrant.isMobile ? 'task-header-handoff-sheet' : 'task-header-handoff-popover',
      );
      await expect(overlay).toBeVisible();
      await expect(page.getByTestId('handoff-boundary-disclosure')).toContainText(
        '原 CLI 私有内部思维链/缓存不迁移，工作区源码、交接摘要与技能血统 100% 保留',
      );
      await expect(page.getByTestId('handoff-safe-switchback-checkbox')).toHaveAttribute(
        'aria-checked',
        'true',
      );
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      if (quadrant.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }

      // Capture Screenshot #1: Handoff Popover/Bottom Sheet open with boundary disclosure + Safe-Point Switchback
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s21-handoff-overlay-and-divider-${quadrant.name}.png`,
        fullPage: false,
      });

      // 3. Inject HANDOFF_ARTIFACT_FAILED once -> assert error banner + original Claude preserved -> retry succeeds!
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { setFailNextHandoffSwitch: (v: boolean) => void };
        };
        win.__CC_PAIRING_FIXTURE__?.setFailNextHandoffSwitch(true);
      });
      await page.getByTestId('handoff-confirm-btn').click();
      const failBanner = page.getByTestId('handoff-submit-error-banner');
      await expect(failBanner).toBeVisible();
      await expect(failBanner).toHaveAttribute('data-error-code', 'HANDOFF_ARTIFACT_FAILED');
      await expect(page.getByTestId('task-header-executor-badge')).toContainText('Claude');

      // Retry -> switches cleanly to Antigravity (`opus-5.5`) with Safe-Point Switchback armed!
      await page.getByTestId('handoff-confirm-btn').click();
      await expect(overlay).toBeHidden();
      await expect(page.getByTestId('task-header-executor-badge')).toContainText('Antigravity');
      await expect(composer).toHaveValue('保留草稿：继续补齐 S-21 验证测试');

      // Verify Handoff Divider Card renders fallback synthesis badge, Lineage count & userToggled full-text expand
      const divider = page.getByTestId('stream-handoff-divider').first();
      await expect(divider).toBeVisible();
      await expect(divider.getByTestId('handoff-divider-source-badge')).toContainText(
        '本地事件流与 Diff 兜底合成',
      );
      await expect(divider.getByTestId('handoff-divider-lineage')).toContainText('已继承 4 项');
      await divider.getByTestId('handoff-divider-toggle-btn').click();
      await expect(divider.getByTestId('handoff-divider-preview')).toBeVisible();
      await divider.getByTestId('handoff-divider-load-full-btn').click();
      await expect(divider.getByTestId('handoff-divider-preview')).toContainText(
        '已加载完整脱敏原文',
      );

      // 4. GAS-02 Safe-Point Switchback: start a gated running turn on AGY, reset Claude quota mid-turn ->
      //    MUST NOT interrupt AGY turn, renders pending switchback pill -> turn completes -> auto-switches back to Claude!
      await page.evaluate((tid) => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            setStreamMode: (opts: { gated?: boolean }) => void;
            startThinkingStream: (prompt?: string, taskId?: string) => void;
            burstMessageDeltas: (count: number, taskId?: string) => void;
          };
          __CC_PAIRING_FIXTURE__?: {
            emitQuotaUpdated: (snap: Record<string, unknown>) => void;
          };
        };
        win.__CC_STREAM_FIXTURE__?.setStreamMode({ gated: true });
        win.__CC_STREAM_FIXTURE__?.startThinkingStream(
          '在 Antigravity 持续实施，等待安全点回切',
          tid,
        );
        win.__CC_STREAM_FIXTURE__?.burstMessageDeltas(3, tid);
        // Claude quota resets while AGY turn is actively streaming!
        win.__CC_PAIRING_FIXTURE__?.emitQuotaUpdated({
          harness: 'claude',
          channelId: 'default',
          usagePct: 12,
          health: 'healthy',
          resetsAtMs: Date.now() + 3_600_000,
        });
      }, taskId);

      // Divider stayed expanded (`userToggled = true` immunity against MessageDelta bursts!)
      await expect(divider.getByTestId('handoff-divider-preview')).toBeVisible();
      // Header stayed on Antigravity (zero mid-turn interruption) and shows Pending Safe-Point pill!
      await expect(page.getByTestId('task-header-executor-badge')).toContainText('Antigravity');
      const sbPill = page.getByTestId('task-header-safe-switchback-pill');
      await expect(sbPill).toBeVisible();
      await expect(sbPill).toHaveAttribute('data-pending-safe-point', 'true');
      await expect(sbPill).toContainText('首选 Claude Code 额度已恢复 · 将在本轮落定后自动切回');

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      if (quadrant.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }

      // Capture Screenshot #2: GAS-02 Handoff Divider expanded + Pending Safe-Point Switchback pill during active turn
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s21-gas02-safe-point-switchback-${quadrant.name}.png`,
        fullPage: false,
      });

      // Complete AGY turn -> at exact safe point, automatic reverse `/handoff` switches back to Claude!
      await page.evaluate((tid) => {
        const win = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            completeActiveTurn: (opts?: { taskId?: string }) => void;
          };
        };
        win.__CC_STREAM_FIXTURE__?.completeActiveTurn({ taskId: tid });
      }, taskId);

      await expect(page.getByTestId('task-header-executor-badge')).toContainText('Claude');
      await expect(page.getByTestId('task-header-safe-switchback-pill')).toHaveCount(0);
      await expect(page.getByTestId('stream-handoff-divider')).toHaveCount(2);
      // Reverse hop from healthy AGY used authoritative Verbatim `/handoff`!
      await expect(
        page.getByTestId('stream-handoff-divider').nth(1).getByTestId('handoff-divider-source-badge'),
      ).toContainText('权威 /handoff 原文交接');

      // 5. Scenario 2 (`scenario-21-multi-hop-lineage-and-slash-handoff`):
      //    Invoke `/handoff` from Composer `/` (confirm `/goal` absent), perform two-hop relay
      //    `Claude -> Codex -> Factory Droid`, verify monotonically non-decreasing Lineage Bridge
      //    counts (`4 -> 5`), armed Safe-Point Switchback inspection, and unsent draft preservation!
      await composer.fill('/');
      await expect(page.getByTestId('slash-popover')).toBeVisible();
      await expect(page.getByTestId('slash-option-handoff')).toBeVisible();
      expect(await page.getByTestId('slash-popover').innerText()).not.toContain('/goal');
      await page.getByTestId('slash-option-handoff').click();
      await expect(overlay).toBeVisible();

      // Hop 1: Claude -> Codex via `/handoff` overlay
      await page.getByTestId('handoff-harness-opt-codex').click();
      await page.getByTestId('handoff-confirm-btn').click();
      await expect(overlay).toBeHidden();
      await expect(page.getByTestId('task-header-executor-badge')).toContainText('Codex');
      await expect(page.getByTestId('stream-handoff-divider')).toHaveCount(3);
      await expect(
        page.getByTestId('stream-handoff-divider').nth(2).getByTestId('handoff-divider-lineage'),
      ).toContainText('已继承 4 项');

      const armedAfterHop1 = await page.evaluate((tid) => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            getTaskSafeSwitchback: (
              hostId: string,
              taskId: string,
            ) => { preferredTriple: { harness: string } } | null;
            addTaskLineageItems: (taskId: string, items: string[]) => void;
          };
        };
        const sb = win.__CC_PAIRING_FIXTURE__?.getTaskSafeSwitchback('host-mac-studio-01', tid) ?? null;
        // Add a new skill anchor in the worktree before Hop 2 so Lineage Bridge strictly grows (`4 -> 5`)
        win.__CC_PAIRING_FIXTURE__?.addTaskLineageItems(tid, ['/review-audit']);
        return sb;
      }, taskId);
      expect(armedAfterHop1?.preferredTriple.harness).toBe('claude');

      // Preserve unsent draft across Hop 2 (`Codex -> Factory Droid`)
      await composer.fill('多跳接力仍保留的草稿：验证 Lineage 单调递增');
      await page.getByTestId('task-header-handoff-trigger').click();
      await expect(overlay).toBeVisible();
      await page.getByTestId('handoff-harness-opt-droid').click();
      await page.getByTestId('handoff-confirm-btn').click();
      await expect(overlay).toBeHidden();

      await expect(page.getByTestId('task-header-executor-badge')).toContainText('Factory Droid');
      const jumpBottom = page.getByTestId('stream-vlist-jump-bottom');
      if (await jumpBottom.isVisible()) {
        await jumpBottom.click();
      }
      await expect(
        page.getByTestId('stream-handoff-divider').last().getByTestId('handoff-divider-lineage'),
      ).toContainText('已继承 5 项');
      await expect(composer).toHaveValue('多跳接力仍保留的草稿：验证 Lineage 单调递增');

      // Escape isolation sanity check on reopened overlay
      await page.getByTestId('task-header-handoff-trigger').click();
      await expect(overlay).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(overlay).toBeHidden();

      expect(consoleErrors).toEqual([]);
    });
  });
}
