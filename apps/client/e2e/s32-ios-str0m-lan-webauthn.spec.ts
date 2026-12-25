import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';
const SCREENSHOT_DIR =
  process.env.S32_SCREENSHOT_DIR ||
  (fs.existsSync(DEFAULT_ARTIFACT_DIR)
    ? DEFAULT_ARTIFACT_DIR
    : path.resolve(CURRENT_DIR, '../test-results/screenshots'));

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

async function assertZeroM5FutureStubs(page: Page) {
  const bodyText = await page.evaluate(() => document.body.innerText);
  const forbiddenTexts = ['安全基线自检', '导入 v1', '7 天影子压测'];
  for (const forbidden of forbiddenTexts) {
    expect(bodyText).not.toContain(forbidden);
  }
}

async function assertMobileTouchTargets(page: Page) {
  const smallButtons = await page.evaluate(() => {
    const bad: Array<{ text: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 44 || rect.width < 44) {
        bad.push({
          text: (btn.textContent || btn.getAttribute('aria-label') || '').trim(),
          w: Math.round(rect.width),
          h: Math.round(rect.height),
        });
      }
    }
    return bad;
  });
  expect(smallButtons).toEqual([]);
}

async function waitForOverlayOpaque(page: Page, testId: string) {
  await expect
    .poll(async () => {
      return page.getByTestId(testId).evaluate((el) => {
        const surface = (el.closest('[role="dialog"]') as HTMLElement | null) ?? el;
        return parseFloat(getComputedStyle(surface).opacity);
      });
    })
    .toBeGreaterThanOrEqual(0.99);
}

test.describe('S-32 Production Zero-Fixture-Leak Gate (Q1)', () => {
  test('production preview never exposes fixture controller or WebAuthn mock hooks', async ({
    browser,
  }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const errors = attachErrorListeners(page);

    await page.goto('http://127.0.0.1:4176/', { waitUntil: 'networkidle' });
    const leaked = await page.evaluate(
      () => '__CC_PAIRING_FIXTURE__' in window || '__CC_WEBAUTHN_MOCK__' in window,
    );
    expect(leaked).toBe(false);
    await expect(page.getByTestId('home-empty-state')).toBeVisible();
    await assertZeroOverflow(page);
    await assertZeroM5FutureStubs(page);
    expect(errors).toEqual([]);
    await context.close();
  });
});

for (const quad of QUADRANTS) {
  test.describe(`S-32 Four-Quadrant str0m LAN Direct, WebAuthn Face ID & M4 Exit: ${quad.name}`, () => {
    test('scenario-32-str0m-lan-direct-upgrade-and-5g-fallback + scenario-32-webauthn-faceid-lock-and-draft-preservation + scenario-32-m4-milestone-exit-audit + @2x screenshots', async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: quad.viewport,
        deviceScaleFactor: 2,
        isMobile: quad.isMobile,
        hasTouch: quad.hasTouch,
      });
      const page = await context.newPage();
      const errors = attachErrorListeners(page);

      await page.addInitScript((initialTheme) => {
        localStorage.setItem('cc-agent-theme', initialTheme);
        let failNextVerify = false;
        const win = window as unknown as {
          __S32_FAIL_NEXT_WEBAUTHN__?: (fail: boolean) => void;
          __CC_WEBAUTHN_MOCK__?: {
            isSupported: () => boolean;
            register: () => Promise<{ credentialId: string; authenticatorLabel: string }>;
            verify: (credId: string) => Promise<void>;
          };
        };
        win.__S32_FAIL_NEXT_WEBAUTHN__ = (fail: boolean) => {
          failNextVerify = fail;
        };
        win.__CC_WEBAUTHN_MOCK__ = {
          isSupported: () => true,
          register: async () => ({
            credentialId: 'cred-s32-e2e-passkey',
            authenticatorLabel: 'Face ID / Touch ID',
          }),
          verify: async () => {
            if (failNextVerify) {
              failNextVerify = false;
              throw new Error('user cancelled biometric verification');
            }
          },
        };
      }, quad.theme);

      await page.goto('/', { waitUntil: 'networkidle' });
      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });

      // ------------------------------------------------------------------
      // 1. scenario-32-str0m-lan-direct-upgrade-and-5g-fallback
      // ------------------------------------------------------------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS32Str0mLanDirectUpgradeAnd5gFallback(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      });

      const pill = page.getByTestId('host-connection-pill');
      await expect(pill).toContainText(quad.isMobile ? 'WSS' : '中继加密 · 46 ms');
      await assertZeroOverflow(page);
      await assertZeroM5FutureStubs(page);

      // Open Connection Diagnostics & trigger [重新探测局域网直连] -> upgrades to str0m WebRTC LAN direct
      await page.getByTestId('host-switcher-btn').click();
      await expect(page.getByTestId('connection-diagnostics-body')).toBeVisible();
      await expect(page.getByTestId('diag-relay-mode-notice')).toContainText(
        '当前经中继通道加密连接',
      );
      await page.getByTestId('diag-probe-lan-btn').click();

      await expect(page.getByTestId('diag-str0m-active-banner')).toContainText(
        '局域网直连已生效（str0m WebRTC），当前实时数据流不经 VPS 中继',
      );
      await expect(page.getByTestId('diag-relay-offloaded')).toContainText('100%');
      await expect(page.getByTestId('diag-capabilities-list')).toContainText(
        'str0m WebRTC 局域网直连',
      );
      await expect(pill).toContainText(
        quad.isMobile ? '局域网直连 · 1.4 ms' : '局域网直连 (str0m · 1.4 ms)',
      );
      await waitForOverlayOpaque(page, 'connection-diagnostics-body');
      await assertZeroOverflow(page);
      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
      }

      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s32-str0m-lan-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      // Simulate Wi-Fi -> 5G handover -> silent WSS fallback, zero error banner
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { transitionS32LanState(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.transitionS32LanState('fallback_5g_wss');
      });
      await expect(pill).toContainText(quad.isMobile ? 'WSS' : '中继加密 · 44 ms');
      await expect(page.getByTestId('connection-status-error-banner')).toHaveCount(0);

      // Legacy host without supportsStr0mLan -> hides probe button & shows upgrade hint
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { transitionS32LanState(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.transitionS32LanState('legacy_no_str0m');
      });
      await expect(page.getByTestId('diag-probe-lan-btn')).toHaveCount(0);
      await expect(page.getByTestId('diag-str0m-legacy-notice')).toContainText(
        '当前宿主机版本暂不支持 str0m 局域网直连',
      );

      await page.keyboard.press('Escape');
      await expect(page.getByTestId('connection-diagnostics-body')).toHaveCount(0);

      // ------------------------------------------------------------------
      // 2. scenario-32-webauthn-faceid-lock-and-draft-preservation
      // ------------------------------------------------------------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS32WebauthnFaceIdLockAndDraftPreservation(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS32WebauthnFaceIdLockAndDraftPreservation();
      });

      // On mobile, enter the task detail pane so Composer is visible
      if (quad.isMobile) {
        const taskRow = page.getByTestId('mobile-root-session-task-s32-mac-01');
        if (await taskRow.isVisible()) {
          await taskRow.click();
        }
      }

      const composer = page.getByTestId('stream-composer-textarea');
      await expect(composer).toBeVisible();
      const draftText = 'S-32 本地 Face ID 锁屏草稿保留验证（未提交）';
      await composer.fill(draftText);
      if (quad.isMobile) {
        const fontSizePx = await composer.evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
        expect(fontSizePx).toBeGreaterThanOrEqual(16);
      }

      // Open Settings -> General -> enable Client-Local Biometric Lock
      await page.getByTestId('topbar-doctor-settings-btn').click();
      await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
      await page.getByTestId('settings-tab-general').click();

      const bioSection = page.getByTestId('settings-section-biometric-lock');
      await expect(bioSection).toBeVisible();
      await bioSection.scrollIntoViewIfNeeded();
      await expect(bioSection).toContainText('仅对当前设备生效，不同步至宿主机');
      await page.getByTestId('biometric-enable-btn').click();
      await expect(page.getByTestId('biometric-enabled-badge')).toBeVisible();
      await page.getByTestId('biometric-timeout-0').click();
      await expect(page.getByTestId('settings-save-btn')).toBeDisabled();
      await page.getByTestId('biometric-lock-now-btn').scrollIntoViewIfNeeded();

      await waitForOverlayOpaque(page, 'settings-section-biometric-lock');
      await assertZeroOverflow(page);
      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
      }

      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s32-biometric-settings-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      // Trigger immediate lock -> full-screen privacy shield unmounts sensitive workspace DOM
      await page.getByTestId('biometric-lock-now-btn').click();
      const lockScreen = page.getByTestId('biometric-lock-screen');
      await expect(lockScreen).toBeVisible();
      await expect(lockScreen).toContainText('应用已锁定 · 请验证身份后查看');
      await expect(page.getByTestId('stream-composer-textarea')).toHaveCount(0);

      const lockText = await lockScreen.innerText();
      expect(lockText).not.toContain('MacBook-Pro-M4');
      expect(lockText).not.toContain('S-32 本地 Face ID 锁屏草稿保留验证');

      // Block global shortcut Cmd/Ctrl+K while locked
      await page.keyboard.press('Meta+k');
      await page.keyboard.press('Control+k');
      await expect(page.getByTestId('global-command-palette')).toHaveCount(0);

      await assertZeroOverflow(page);
      if (quad.isMobile) {
        const unlockHeight = await page
          .getByTestId('biometric-unlock-btn')
          .evaluate((el) => Math.round(el.getBoundingClientRect().height));
        expect(unlockHeight).toBeGreaterThanOrEqual(48);
        await assertMobileTouchTargets(page);
      }

      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s32-lock-screen-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      // Simulate WebAuthn failure -> ErrorBanner -> then retry & unlock cleanly
      await page.evaluate(() => {
        (window as unknown as { __S32_FAIL_NEXT_WEBAUTHN__?: (f: boolean) => void })
          .__S32_FAIL_NEXT_WEBAUTHN__?.(true);
      });
      await page.getByTestId('biometric-unlock-btn').click();
      await expect(page.getByTestId('biometric-lock-error-banner')).toBeVisible();

      await page.getByTestId('biometric-unlock-btn').click();
      await expect(lockScreen).toHaveCount(0);

      // Draft preserved verbatim after lock/unlock cycle
      if (quad.isMobile) {
        const taskRow = page.getByTestId('mobile-root-session-task-s32-mac-01');
        if (await taskRow.isVisible()) {
          await taskRow.click();
        }
      }
      await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(draftText);

      // Verify Arm-to-Confirm zero-dead-end reset escape hatch
      await page.getByTestId('topbar-lock-now-btn').click();
      await expect(lockScreen).toBeVisible();
      const resetBtn = page.getByTestId('biometric-reset-vault-btn');
      await resetBtn.click();
      await expect(resetBtn).toContainText('再次点击确认清除本机缓存并重新配对');
      await resetBtn.click();
      await expect(lockScreen).toHaveCount(0);
      await expect(page.getByTestId('home-empty-state')).toBeVisible();

      // ------------------------------------------------------------------
      // 3. scenario-32-m4-milestone-exit-audit (M4 4/4 closed loop, 0% M5 UI)
      // ------------------------------------------------------------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioS32M4MilestoneExitAudit(): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS32M4MilestoneExitAudit();
      });

      await expect(page.getByTestId('topbar-unified-inbox-btn')).toBeVisible();
      await expect(page.getByTestId('topbar-cmdk-trigger-btn')).toBeVisible();
      if (!quad.isMobile) {
        await expect(page.getByTestId('topbar-quick-approval-btn')).toBeVisible();
        await expect(page.getByTestId('topbar-view-kanban-btn')).toBeVisible();
        await expect(page.getByTestId('multi-host-pill-host-mac-studio-01')).toContainText(
          '局域网直连 (str0m)',
        );
      }
      await assertZeroOverflow(page);
      await assertZeroM5FutureStubs(page);
      expect(errors).toEqual([]);
      await context.close();
    });
  });
}
