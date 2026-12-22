import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S01_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

test.describe('S-04 Production Zero-Fixture-Leak Gate (Q1)', () => {
  test('production preview never exposes __CC_PAIRING_FIXTURE__ and renders structured unreachable error on submit', async ({
    browser,
  }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const errors = attachErrorListeners(page);

    await page.goto('http://127.0.0.1:4176/', { waitUntil: 'networkidle' });
    const hasFixture = await page.evaluate(() => '__CC_PAIRING_FIXTURE__' in window);
    expect(hasFixture).toBe(false);

    await page.getByTestId('empty-state-cta').click();
    await page.getByTestId('pairing-code-input').fill('4K9M-7P2X');
    await page.getByTestId('pairing-submit-btn').click();
    await expect(page.getByTestId('pairing-error-banner')).toContainText(
      '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
    );
    await assertZeroOverflow(page);
    expect(errors).toEqual([]);
    await context.close();
  });
});

for (const quad of QUADRANTS) {
  test.describe(`S-04 Four-Quadrant Device Pairing & Revocation: ${quad.name}`, () => {
    test('scenario-04-pair-happy + isDirty Esc guard + scenario-04-revoke-device + @2x screenshots', async ({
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
      }, quad.theme);

      await page.goto('/', { waitUntil: 'networkidle' });
      await expect(page.getByTestId('home-empty-state')).toBeVisible();
      await expect(page.getByRole('button', { name: '配对第一台宿主机' })).toBeVisible();
      await expect(page.locator('a[href="mailto:gordonhu2025@gmail.com"]')).toBeVisible();
      await assertZeroOverflow(page);

      // Open pairing wizard
      await page.getByTestId('empty-state-cta').click();
      const wizard = page.getByTestId('pairing-wizard-overlay');
      await expect(wizard).toBeVisible();
      if (quad.isMobile) {
        await expect(wizard).toHaveAttribute('data-overlay-variant', 'sheet');
        const fontSizePx = await page
          .getByTestId('pairing-code-input')
          .evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
        expect(fontSizePx).toBeGreaterThanOrEqual(16);
        await assertMobileTouchTargets(page);
      }

      // 200ms inline preflight on partial code keeps submit disabled with disabledReason
      const codeInput = page.getByTestId('pairing-code-input');
      await codeInput.fill('4K9M');
      await page.waitForTimeout(250);
      await expect(wizard.getByRole('alert')).toContainText(
        '请输入 8 位短配对码或完整 cc-agent://pair 链接',
      );
      await expect(page.getByTestId('pairing-submit-btn')).toBeDisabled();

      // Enter valid 8-char code -> loading phase -> 6-digit SAS 482 917 + 05:00/04:xx countdown
      await codeInput.fill('4K9M-7P2X');
      await page.getByTestId('pairing-submit-btn').click();
      await expect(page.getByTestId('pairing-sas-code')).toHaveText('482 917');
      await expect(page.getByTestId('pairing-sas-instruction')).toContainText(
        '请在宿主机终端确认相同指纹：482 917',
      );
      await expect(page.getByTestId('pairing-sas-countdown')).toHaveText(
        /剩余有效期 0[45]:[0-5][0-9]/,
      );
      await assertZeroOverflow(page);
      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
      }

      // Capture @2x SAS verification screenshot
      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s04-sas-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      // SAS waiting state Esc AND backdrop click trigger isDirty guard -> Keep Pairing keeps SAS open!
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
      await page.getByTestId('overlay-dirty-keep').click();
      await expect(page.getByTestId('overlay-dirty-guard')).toHaveCount(0);
      await expect(page.getByTestId('pairing-sas-code')).toHaveText('482 917');

      await page
        .getByTestId('pairing-wizard-overlay-backdrop')
        .click({ force: true, position: { x: 8, y: 8 } });
      await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
      await page.getByTestId('overlay-dirty-keep').click();
      await expect(page.getByTestId('pairing-sas-code')).toHaveText('482 917');

      // Simulate Host confirming matching SAS -> wizard closes & Paired Ready state renders
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { confirmHostSas(): void };
        };
        w.__CC_PAIRING_FIXTURE__?.confirmHostSas();
      });
      await expect(wizard).toHaveCount(0);
      await expect(page.getByTestId('paired-host-card')).toBeVisible();
      await expect(page.getByTestId('host-switcher-btn')).toContainText('MacBook-Pro-M4');
      await expect(page.getByTestId('workspace-device-revoke-current')).toBeDisabled();
      await expect(page.locator('a[href="mailto:gordonhu2025@gmail.com"]')).toBeVisible();
      await assertZeroOverflow(page);

      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
        const revokeHeight = await page
          .getByTestId('workspace-device-revoke-4b82e6c0')
          .evaluate((el) => el.getBoundingClientRect().height);
        expect(revokeHeight).toBeGreaterThanOrEqual(48);
      }

      // Capture @2x Paired Host & Authorized Devices screenshot
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s04-devices-${quad.key}.png`),
        fullPage: true,
        type: 'png',
      });

      // scenario-04-revoke-device: Arm-to-Confirm first click does NOT revoke, Esc resets, double click revokes
      const revokeBtn = page.getByTestId('workspace-device-revoke-4b82e6c0');
      await revokeBtn.click();
      await expect(revokeBtn).toHaveAttribute('data-armed', 'true');
      await expect(revokeBtn).toContainText('再次点击确认吊销');
      await page.keyboard.press('Escape');
      await expect(revokeBtn).not.toHaveAttribute('data-armed', 'true');
      await expect(page.getByTestId('workspace-device-row-4b82e6c0')).toBeVisible();

      await revokeBtn.click();
      await revokeBtn.click();
      await expect(page.getByTestId('workspace-device-row-4b82e6c0')).toHaveCount(0);
      await expect(page.getByTestId('open-devices-btn')).toContainText('（2）');

      // Open Authorized Devices Overlay drawer and verify clean close
      await page.getByTestId('open-devices-btn').click();
      await expect(page.getByTestId('authorized-devices-overlay')).toBeVisible();
      await expect(page.getByTestId('drawer-device-revoke-current')).toBeDisabled();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('authorized-devices-overlay')).toHaveCount(0);

      // Simulate current device being remotely revoked -> DEVICE_REVOKED banner + blocked subsequent commands + re-pair CTA
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { revokeCurrentDevice(): void };
        };
        w.__CC_PAIRING_FIXTURE__?.revokeCurrentDevice();
      });
      const revokedBanner = page.getByTestId('device-revoked-banner');
      await expect(revokedBanner).toContainText('此设备授权已被宿主机吊销，连接已断开');
      await expect(revokedBanner).toContainText('MacBook-Pro-M4');
      await expect(page.getByTestId('home-empty-state')).toBeVisible();

      // Verify subsequent commands targeting the revoked host are immediately blocked with DEVICE_REVOKED
      const blockedCode = await page.evaluate(async () => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { probeCommandAfterRevoke(): Promise<string> };
        };
        return w.__CC_PAIRING_FIXTURE__?.probeCommandAfterRevoke();
      });
      expect(blockedCode).toBe('DEVICE_REVOKED');

      // Clicking [重新配对宿主机] clears the banner and re-opens the pairing wizard cleanly
      await revokedBanner.getByRole('button', { name: '重新配对宿主机' }).click();
      await expect(page.getByTestId('pairing-wizard-overlay')).toBeVisible();
      await page.getByTestId('pairing-close-btn').click();
      await expect(page.getByTestId('pairing-wizard-overlay')).toHaveCount(0);

      expect(errors).toEqual([]);
      await context.close();
    });

    test('scenario-04-pair-expired-and-sas-reject preserves device alias and handles 3-strike lockout & SAS reject', async ({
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
      }, quad.theme);

      await page.goto('/', { waitUntil: 'networkidle' });
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { setLatencyMs(ms: number): void };
        };
        w.__CC_PAIRING_FIXTURE__?.setLatencyMs(20);
      });

      await page.getByTestId('empty-state-cta').click();
      const codeInput = page.getByTestId('pairing-code-input');
      const aliasInput = page.getByTestId('pairing-alias-input');
      await aliasInput.fill('Gordon-QA-Device');

      // 1. Expired code -> PAIRING_TOKEN_EXPIRED banner with 3 elements (summary + host badge + recovery), alias preserved
      await codeInput.fill('EXPRD008');
      await page.getByTestId('pairing-submit-btn').click();
      const errBanner = page.getByTestId('pairing-error-banner');
      await expect(errBanner).toContainText('配对码已失效');
      await expect(errBanner).toContainText('MacBook-Pro-M4');
      await expect(aliasInput).toHaveValue('Gordon-QA-Device');
      await expect(codeInput).toHaveValue('EXPRD008');
      await errBanner.getByRole('button', { name: '重新输入配对码' }).click();
      await expect(errBanner).toHaveCount(0);

      // 2. Host unreachable -> PAIRING_HOST_UNREACHABLE banner + retry button works
      await codeInput.fill('N0H0ST08');
      await page.getByTestId('pairing-submit-btn').click();
      await expect(errBanner).toContainText('无法联系目标宿主机');
      await expect(errBanner).toContainText('MacBook-Pro-M4');

      // 3a. Valid code -> Client clicks [指纹不一致，中止配对] -> PAIRING_SAS_MISMATCH banner, alias preserved
      await codeInput.fill('4K9M7P2X');
      await page.getByTestId('pairing-submit-btn').click();
      await expect(page.getByTestId('pairing-sas-code')).toHaveText('482 917');
      await page.getByTestId('pairing-sas-mismatch-btn').click();
      await expect(errBanner).toContainText('安全指纹不匹配');
      await expect(aliasInput).toHaveValue('Gordon-QA-Device');

      // 3b. Valid code -> Host rejects SAS -> PAIRING_SAS_MISMATCH banner, alias preserved
      await codeInput.fill('4K9M7P2X');
      await page.getByTestId('pairing-submit-btn').click();
      await expect(page.getByTestId('pairing-sas-code')).toHaveText('482 917');
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { rejectHostSas(): void };
        };
        w.__CC_PAIRING_FIXTURE__?.rejectHostSas();
      });
      await expect(errBanner).toContainText('安全指纹不匹配');
      await expect(aliasInput).toHaveValue('Gordon-QA-Device');

      // 4. 3 consecutive wrong codes burn the slot -> even genuine 4K9M7P2X is rejected!
      for (const badCode of ['BAD00001', 'BAD00002', 'BAD00003']) {
        await codeInput.fill(badCode);
        await page.getByTestId('pairing-submit-btn').click();
        await expect(page.getByTestId('pairing-error-banner')).toBeVisible();
      }
      await expect(page.getByTestId('pairing-error-banner')).toContainText('配对码已失效');
      await codeInput.fill('4K9M7P2X');
      await page.getByTestId('pairing-submit-btn').click();
      await expect(page.getByTestId('pairing-error-banner')).toContainText('配对码已失效');

      await assertZeroOverflow(page);
      expect(errors).toEqual([]);
      await context.close();
    });
  });
}
