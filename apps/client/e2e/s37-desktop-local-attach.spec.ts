import { test, expect, type Page } from '@playwright/test';
import * as fs from 'node:fs';
import * as path from 'node:path';

const SCREENSHOT_DIR = process.env.S01_SCREENSHOT_DIR || '';

async function setTheme(page: Page, theme: 'dark' | 'light') {
  await page.addInitScript((t) => {
    window.localStorage.setItem('cc-agent-theme', t);
    window.localStorage.setItem('cc-agent-theme-pref', t);
    if (document.documentElement) {
      document.documentElement.setAttribute('data-theme', t);
    }
  }, theme);
}

async function captureQuadrantScreenshot(page: Page, filename: string) {
  if (!SCREENSHOT_DIR) return;
  fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await page.screenshot({
    path: path.join(SCREENSHOT_DIR, filename),
    fullPage: false,
  });
}

async function assertNoHorizontalOverflow(page: Page) {
  const overflow = await page.evaluate(() => {
    const doc = document.documentElement;
    return doc.scrollWidth > doc.clientWidth + 1;
  });
  expect(overflow).toBe(false);
}

test.describe('S-37 Desktop Tier-0 Local Attach & 4-Quadrant M6 Tier-3 Exit', () => {
  for (const theme of ['dark', 'light'] as const) {
    test(`Desktop (${theme}) detects local cc-daemon, attaches via Tier-0 IPC, and handles DAEMON_IPC_UNREACHABLE`, async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: { width: 1440, height: 900 },
        deviceScaleFactor: 2,
      });
      const page = await context.newPage();
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => consoleErrors.push(err.message));

      await setTheme(page, theme);

      // 1. Desktop Empty state with local cc-daemon detected
      await page.goto('/?s37_local_daemon=ready&s37_attach_delay_ms=40');
      await expect(page.getByTestId('local-daemon-attach-btn')).toBeVisible();
      await expect(page.getByTestId('local-daemon-attach-btn')).toContainText(
        '一键直连本机 cc-daemon（Tier-0 IPC）',
      );
      await expect(page.getByTestId('empty-state-cta')).toContainText('扫码或输入配对码');
      await assertNoHorizontalOverflow(page);
      await captureQuadrantScreenshot(page, `s37-empty-local-attach-desktop-${theme}.png`);

      // 2. Click 1-click attach -> enters Ready workspace with Tier-0 IPC badge
      await page.getByTestId('local-daemon-attach-btn').click();
      await expect(page.getByTestId('host-connection-pill')).toBeVisible();
      await expect(page.getByTestId('host-connection-pill')).toContainText('Mac Studio · 本机守护');
      await expect(page.getByTestId('host-connection-pill')).toContainText('本机 IPC');
      await assertNoHorizontalOverflow(page);
      await captureQuadrantScreenshot(page, `s37-ready-tier0-desktop-${theme}.png`);

      // 3. DAEMON_IPC_UNREACHABLE ErrorBanner + copy start cmd + retry recovery
      await page.goto('/?s37_local_daemon=unreachable&s37_attach_delay_ms=20');
      await expect(page.getByTestId('local-daemon-attach-btn')).toBeVisible();
      await page.getByTestId('local-daemon-attach-btn').click();
      const banner = page.getByTestId('local-daemon-error-banner');
      await expect(banner).toBeVisible();
      await expect(banner).toHaveAttribute('data-error-code', 'DAEMON_IPC_UNREACHABLE');
      await expect(banner).toContainText('未连接到本机 cc-daemon 守护服务，请启动服务后重试');
      await expect(page.getByTestId('local-daemon-copy-cmd-btn')).toBeVisible();
      await expect(page.getByTestId('local-daemon-retry-btn')).toBeVisible();
      await page.getByTestId('local-daemon-copy-cmd-btn').click();
      await expect(page.getByTestId('local-daemon-copy-cmd-btn')).toContainText('已复制启动命令');
      await assertNoHorizontalOverflow(page);

      expect(consoleErrors).toEqual([]);
      await context.close();
    });

    test(`iOS PWA (${theme}) renders 0% local daemon attach DOM with >= 44px touch targets`, async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: { width: 390, height: 844 },
        deviceScaleFactor: 2,
        hasTouch: true,
        isMobile: true,
      });
      const page = await context.newPage();
      const consoleErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => consoleErrors.push(err.message));

      await setTheme(page, theme);
      await page.goto('/?s37_local_daemon=ready');
      await expect(page.getByTestId('home-empty-state')).toBeVisible();

      // Zero-Stub CS-02: iOS MUST render 0% desktop local daemon attach controls
      await expect(page.getByTestId('local-daemon-attach-btn')).toHaveCount(0);
      await expect(page.getByTestId('local-daemon-error-banner')).toHaveCount(0);

      // Primary CTA touch target >= 44px height
      const ctaBox = await page.getByTestId('empty-state-cta').boundingBox();
      expect(ctaBox).not.toBeNull();
      expect(ctaBox!.height).toBeGreaterThanOrEqual(44);

      await assertNoHorizontalOverflow(page);
      await captureQuadrantScreenshot(page, `s37-empty-ios-${theme}.png`);
      expect(consoleErrors).toEqual([]);
      await context.close();
    });
  }
});
