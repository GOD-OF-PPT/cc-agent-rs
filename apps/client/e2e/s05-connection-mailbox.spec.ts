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

test.describe('S-05 Production Zero-Fixture-Leak Gate (Q1)', () => {
  test('production preview never exposes fixture controller or S-05 scenario hooks', async ({
    browser,
  }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const errors = attachErrorListeners(page);

    await page.goto('http://127.0.0.1:4176/', { waitUntil: 'networkidle' });
    const leaked = await page.evaluate(() => '__CC_PAIRING_FIXTURE__' in window);
    expect(leaked).toBe(false);
    await expect(page.getByTestId('home-empty-state')).toBeVisible();
    await assertZeroOverflow(page);
    expect(errors).toEqual([]);
    await context.close();
  });
});

for (const quad of QUADRANTS) {
  test.describe(`S-05 Four-Quadrant Transport, Offline Mailbox & Version Skew: ${quad.name}`, () => {
    test('scenario-05-tier-switch-and-offline-vps + scenario-05-mailbox-queue-revoke-and-full + scenario-05-offline-skipped-and-version-skew + @2x screenshots', async ({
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

      // ------------------------------------------------------------------
      // 1. scenario-05-tier-switch-and-offline-vps
      // ------------------------------------------------------------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioTierSwitchAndOfflineVps(step: string): void;
            runScenarioOfflineSkippedAndSkew(step: string): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioTierSwitchAndOfflineVps('tier0');
      });

      const pill = page.getByTestId('host-connection-pill');
      await expect(pill).toContainText(
        quad.isMobile ? 'MacBook-Pro-M4 · IPC' : 'MacBook-Pro-M4 · 本机 IPC · 0.1 ms',
      );
      await assertZeroOverflow(page);

      // Switch to Tier-2 P2P -> Tier-3 WSS -> VPS stopped on Tier-0 IPC (0 interruption, 0 error banner)
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioTierSwitchAndOfflineVps(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioTierSwitchAndOfflineVps('tier2_p2p');
      });
      await expect(pill).toContainText(
        quad.isMobile ? 'MacBook-Pro-M4 · P2P' : 'MacBook-Pro-M4 · P2P 直连 · 18 ms',
      );

      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioTierSwitchAndOfflineVps(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioTierSwitchAndOfflineVps('tier3_wss');
      });
      await expect(pill).toContainText(
        quad.isMobile ? 'MacBook-Pro-M4 · WSS' : 'MacBook-Pro-M4 · 中继加密 · 46 ms',
      );

      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioTierSwitchAndOfflineVps(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioTierSwitchAndOfflineVps('vps_stopped_on_tier0');
      });
      await expect(pill).toContainText(
        quad.isMobile ? 'MacBook-Pro-M4 · IPC' : 'MacBook-Pro-M4 · 本机 IPC · 0.1 ms',
      );
      await expect(page.getByTestId('connection-status-error-banner')).toHaveCount(0);

      // Show minor-version lag notice inside Connection Diagnostics Popover / Bottom Sheet & capture @2x screenshot
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioOfflineSkippedAndSkew(step: string): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioOfflineSkippedAndSkew('minor_skew');
      });

      await page.getByTestId('host-switcher-btn').click();
      await expect(page.getByTestId('connection-diagnostics-body')).toBeVisible();
      await expect(page.getByTestId('diag-minor-skew-notice')).toContainText(
        '宿主机版本较旧（v2.0），部分新能力待升级后启用',
      );
      await assertZeroOverflow(page);
      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
      }

      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s05-diagnostics-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      await page.keyboard.press('Escape');
      await expect(page.getByTestId('connection-diagnostics-body')).toHaveCount(0);

      // ------------------------------------------------------------------
      // 2. scenario-05-mailbox-queue-revoke-and-full
      // ------------------------------------------------------------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioMailboxQueueAndFull(step: string): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioMailboxQueueAndFull('offline_2_items');
      });

      await expect(page.getByTestId('offline-queued-summary')).toContainText(
        'Win11-Workstation 当前离线 · 2 条指令已加密暂存信箱（0.4 / 8 MiB）',
      );
      await assertZeroOverflow(page);

      // Open Offline Mailbox Queue Overlay & capture @2x screenshot
      await page.getByTestId('offline-banner-open-queue-btn').click();
      await expect(page.getByTestId('offline-mailbox-overlay')).toBeVisible();
      await expect(page.getByTestId('mailbox-quota-ratio')).toHaveText('0.4 / 8 MiB');
      await assertZeroOverflow(page);
      if (quad.isMobile) {
        await assertMobileTouchTargets(page);
      }

      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s05-mailbox-${quad.key}.png`),
        fullPage: false,
        type: 'png',
      });

      // Revoke 1 item -> updates cleanly to 1 item; mark 2nd as ALREADY_CONSUMED -> calm non-error notice & EmptyState
      await page.getByTestId('mailbox-revoke-0501').click();
      await expect(page.getByTestId('mailbox-item-0501')).toHaveCount(0);
      await expect(page.getByTestId('mailbox-item-0502')).toBeVisible();

      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioMailboxQueueAndFull(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioMailboxQueueAndFull('mark_next_revoke_consumed');
      });
      await page.getByTestId('mailbox-revoke-0502').click();
      await expect(page.getByTestId('mailbox-consumed-notice')).toContainText('宿主机已上线接收执行');
      await expect(page.getByTestId('mailbox-empty-state')).toContainText(
        '当前没有等待宿主机上线的离线指令。',
      );
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('offline-mailbox-overlay')).toHaveCount(0);

      // 8 MiB Quota Full -> ErrorBanner + [管理离线队列] opens overlay & revoking clears error
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioMailboxQueueAndFull(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioMailboxQueueAndFull('quota_full_8mib');
      });
      const quotaBanner = page.getByTestId('connection-status-error-banner');
      await expect(quotaBanner).toContainText(
        '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
      );
      await quotaBanner.getByRole('button', { name: '管理离线队列' }).click();
      await expect(page.getByTestId('offline-mailbox-overlay')).toBeVisible();
      await page.getByTestId('mailbox-revoke-0509').click();
      await expect(page.getByTestId('mailbox-empty-state')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('connection-status-error-banner')).toHaveCount(0);

      // ------------------------------------------------------------------
      // 3. scenario-05-offline-skipped-and-version-skew
      // ------------------------------------------------------------------
      // Switch back to MacBook-Pro-M4 and trigger OfflineCommandSkipped + verbatim draft restore
      await page.getByTestId('host-switcher-btn').click();
      await page.getByTestId('host-option-host-mac-studio-01').click();

      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioOfflineSkippedAndSkew(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioOfflineSkippedAndSkew('skipped_with_draft');
      });
      await expect(page.getByTestId('offline-skipped-banner')).toBeVisible();
      await page.getByTestId('restore-skipped-draft-btn').click();

      const restoredInput = page.getByTestId('restored-draft-input');
      await expect(restoredInput).toHaveValue(
        '请重构 cc-transport 四级路由重连状态机并验证 20 次切网追平',
      );
      if (quad.isMobile) {
        const fontSizePx = await restoredInput.evaluate((el) =>
          parseFloat(getComputedStyle(el).fontSize),
        );
        expect(fontSizePx).toBeGreaterThanOrEqual(16);
        await assertMobileTouchTargets(page);
      } else {
        await expect(restoredInput).toBeFocused();
      }
      await page.getByTestId('restored-draft-clear-btn').click();
      await expect(page.getByTestId('restored-draft-slot')).toHaveCount(0);

      // Major version mismatch -> ErrorBanner + [查看升级指引] opens closed-loop upgrade modal
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: { runScenarioOfflineSkippedAndSkew(step: string): void };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioOfflineSkippedAndSkew('major_mismatch');
      });
      const majorBanner = page.getByTestId('connection-status-error-banner');
      await expect(majorBanner).toContainText('客户端 (v2.1) 与宿主机 (v1.0) 主版本不兼容');
      await majorBanner.getByRole('button', { name: '查看升级指引' }).click();
      await expect(page.getByTestId('upgrade-guide-overlay')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('upgrade-guide-overlay')).toHaveCount(0);

      await assertZeroOverflow(page);
      expect(errors).toEqual([]);
      await context.close();
    });
  });
}
