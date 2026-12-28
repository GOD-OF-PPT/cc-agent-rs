import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S01_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

interface Quadrant {
  name: string;
  theme: 'dark' | 'light';
  viewport: { width: number; height: number };
  isMobile: boolean;
  hasTouch: boolean;
  screenshotFile: string;
}

const QUADRANTS: readonly Quadrant[] = [
  {
    name: 'Desktop Dark (1440x900)',
    theme: 'dark',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
    screenshotFile: 's01-desktop-dark.png',
  },
  {
    name: 'Desktop Light (1440x900)',
    theme: 'light',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
    screenshotFile: 's01-desktop-light.png',
  },
  {
    name: 'iOS Dark (390x844)',
    theme: 'dark',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
    screenshotFile: 's01-ios-dark.png',
  },
  {
    name: 'iOS Light (390x844)',
    theme: 'light',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
    screenshotFile: 's01-ios-light.png',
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

test.describe('S-01 Production Zero-Stub & Zero-Leak Gate (Q1)', () => {
  test('production build renders only S-04 EmptyState CTA + quiet contact footer and no /__lab route', async ({
    browser,
  }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const errors = attachErrorListeners(page);

    await page.goto('http://127.0.0.1:4176/', { waitUntil: 'networkidle' });
    await expect(page.getByTestId('home-empty-state')).toBeVisible();
    await expect(page.getByRole('button', { name: '配对第一台宿主机' })).toHaveCount(1);
    await expect(page.getByTestId('contact-footer-copy-btn')).toHaveCount(1);
    await expect(page.locator('button')).toHaveCount(2);
    await expect(page.getByText('打开原语实验室')).toHaveCount(0);
    await expect(page.locator('a[href="mailto:gordonhu2025@gmail.com"]')).toBeVisible();

    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth > window.innerWidth,
    );
    expect(overflow).toBe(false);

    // Visiting /__lab on prod build must NOT render PrimitivesLab
    await page.goto('http://127.0.0.1:4176/__lab', { waitUntil: 'networkidle' });
    await expect(page.getByTestId('primitives-lab')).toHaveCount(0);
    await expect(page.getByTestId('home-empty-state')).toBeVisible();
    await expect(page.getByRole('button', { name: '配对第一台宿主机' })).toHaveCount(1);
    await expect(page.getByTestId('contact-footer-copy-btn')).toHaveCount(1);
    await expect(page.locator('button')).toHaveCount(2);

    expect(errors).toEqual([]);
    await context.close();
  });
});

for (const quad of QUADRANTS) {
  test.describe(`S-01 Four-Quadrant Primitives Lab: ${quad.name}`, () => {
    test(`verifies all 10 primitives, layout, theme, a11y, and captures @2x screenshot`, async ({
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

      // Seed desired initial theme before first paint
      await page.addInitScript((initialTheme) => {
        localStorage.setItem('cc-agent-theme', initialTheme);
      }, quad.theme);

      await page.goto('/__lab', { waitUntil: 'networkidle' });
      await expect(page.getByTestId('primitives-lab')).toBeVisible();

      // Capture clean @2x screenshot of the quadrant before mutating lab state
      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, quad.screenshotFile),
        fullPage: true,
        type: 'png',
      });

      // 1. Zero horizontal overflow
      const hasOverflow = await page.evaluate(
        () => document.documentElement.scrollWidth > window.innerWidth,
      );
      expect(hasOverflow).toBe(false);

      // 2. Theme sync check (<html data-theme>, color-scheme, <meta name="theme-color">)
      const beforeTheme = await page.evaluate(() => ({
        attr: document.documentElement.dataset.theme,
        scheme: getComputedStyle(document.documentElement).colorScheme,
        meta: document.querySelector('meta[name="theme-color"]')?.getAttribute('content'),
      }));
      expect(beforeTheme.attr).toBe(quad.theme);
      expect(beforeTheme.scheme).toContain(quad.theme);

      await page.getByTestId('lab-theme-toggle').click();
      const expectedToggled = quad.theme === 'dark' ? 'light' : 'dark';
      const afterTheme = await page.evaluate(() => ({
        attr: document.documentElement.dataset.theme,
        scheme: getComputedStyle(document.documentElement).colorScheme,
        meta: document.querySelector('meta[name="theme-color"]')?.getAttribute('content'),
      }));
      expect(afterTheme.attr).toBe(expectedToggled);
      expect(afterTheme.scheme).toContain(expectedToggled);
      expect(afterTheme.meta).not.toBe(beforeTheme.meta);

      // Toggle back to quadrant theme
      await page.getByTestId('lab-theme-toggle').click();

      // 3. Button: Arm-to-Confirm & 150ms anti-flicker lock
      const armBtn = page.getByTestId('lab-arm-delete');
      await armBtn.click();
      await expect(page.getByTestId('lab-arm-count')).toContainText('0');
      await expect(armBtn).toHaveAttribute('data-armed', 'true');
      await page.keyboard.press('Escape');
      await expect(armBtn).not.toHaveAttribute('data-armed', 'true');
      await armBtn.click();
      await armBtn.click();
      await expect(page.getByTestId('lab-arm-count')).toContainText('1');

      // Fast IPC (80ms < 150ms) -> 0 spinner elements while locked AND immediate double-click re-entry lock
      const fastBtn = page.getByTestId('lab-btn-fast');
      await fastBtn.click();
      await fastBtn.click({ force: true });
      await expect(fastBtn.locator('[data-spinner="true"]')).toHaveCount(0);
      await expect(fastBtn).toContainText('· 1)');
      await page.waitForTimeout(120);

      // Slow op (650ms > 150ms) -> spinner & phase copy appear after 150ms
      const slowBtn = page.getByTestId('lab-btn-slow');
      await slowBtn.click();
      await expect(slowBtn.locator('[data-spinner="true"]')).toBeVisible();
      await expect(slowBtn).toContainText('正在验证连接…');
      await expect(slowBtn.locator('[data-spinner="true"]')).toHaveCount(0, { timeout: 2_000 });

      // 4. iOS typography (>= 16px input) & touch hit targets (>= 44x44px)
      if (quad.isMobile) {
        const fontSizePx = await page
          .getByTestId('lab-composer-textarea')
          .evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
        expect(fontSizePx).toBeGreaterThanOrEqual(16);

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

      // 5. MiddleTruncate preserves trailing filename & translate="no"
      const mt = page.getByTestId('lab-mid-trunc');
      await expect(mt).toHaveAttribute('translate', 'no');
      await expect(mt.locator('[data-tail="true"]')).toHaveText('/manager.rs');

      // 6. ResponsiveOverlay: 2-layer Esc altitude stack + exact focus return + mobile Bottom Sheet + isDirty guard
      const openLayer1 = page.getByTestId('lab-open-layer1');
      await openLayer1.click();
      const overlay1 = page.getByTestId('lab-overlay-1');
      await expect(overlay1).toBeVisible();
      if (quad.isMobile) {
        await expect(overlay1).toHaveAttribute('data-overlay-variant', 'sheet');
        const overscroll = await overlay1
          .locator('[data-overlay-panel="true"]')
          .evaluate((el) => getComputedStyle(el).overscrollBehavior);
        expect(overscroll).toContain('contain');
      }

      // Armed Button inside Overlay: Esc ONLY disarms button, never closes overlay
      const nestedArm = page.getByTestId('lab-overlay-arm-btn');
      await nestedArm.click();
      await expect(nestedArm).toHaveAttribute('data-armed', 'true');
      await page.keyboard.press('Escape');
      await expect(nestedArm).not.toHaveAttribute('data-armed', 'true');
      await expect(overlay1).toBeVisible();

      await page.getByTestId('lab-open-layer2').click();
      const overlay2 = page.getByTestId('lab-overlay-2');
      await expect(overlay2).toBeVisible();
      if (quad.isMobile) {
        await expect(overlay2).toHaveAttribute('data-overlay-variant', 'sheet');
      } else {
        await expect(overlay2).toHaveAttribute('data-overlay-anchored', 'true');
      }

      // Esc #1 closes only Layer 2
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('lab-overlay-2')).toHaveCount(0);
      await expect(overlay1).toBeVisible();

      // Esc #2 closes Layer 1 and returns focus to trigger
      await page.keyboard.press('Escape');
      await expect(overlay1).toHaveCount(0);
      const activeTestId = await page.evaluate(
        () => document.activeElement?.getAttribute('data-testid') ?? null,
      );
      expect(activeTestId).toBe('lab-open-layer1');

      // isDirty dismissal guard test
      await page.getByTestId('lab-dirty-toggle').check();
      await openLayer1.click();
      await page.keyboard.press('Escape');
      await expect(overlay1).toBeVisible();
      await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
      await page.getByTestId('overlay-dirty-keep').click();
      await expect(page.getByTestId('overlay-dirty-guard')).toHaveCount(0);
      await expect(overlay1).toBeVisible();
      await page.getByTestId('lab-overlay-1-backdrop').click({ force: true, position: { x: 8, y: 8 } });
      await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
      await page.getByTestId('overlay-dirty-discard').click();
      await expect(overlay1).toHaveCount(0);

      // 7. SplitPane pointer drag (desktop), keyboard resize & double-click reset
      const sash = page.getByTestId('lab-split-sash');
      const primaryPane = page.getByTestId('lab-split-primary');
      await expect(primaryPane).toHaveAttribute('data-pane-size', '180');
      if (!quad.isMobile) {
        const box = await sash.boundingBox();
        expect(box).not.toBeNull();
        if (box) {
          const startX = box.x + box.width / 2;
          const startY = box.y + box.height / 2;
          await page.mouse.move(startX, startY);
          await page.mouse.down();
          await page.mouse.move(startX + 40, startY, { steps: 4 });
          await page.mouse.up();
          const draggedSize = Number(await primaryPane.getAttribute('data-pane-size'));
          expect(draggedSize).toBeGreaterThan(180);
          await sash.dblclick();
          await expect(primaryPane).toHaveAttribute('data-pane-size', '180');
        }
      }
      await sash.focus();
      await page.keyboard.press('ArrowRight');
      await expect(primaryPane).toHaveAttribute('data-pane-size', '196');
      await sash.dblclick();
      await expect(primaryPane).toHaveAttribute('data-pane-size', '180');

      // 8. VirtualList: 10,000 items mounts < 60 rows + >= 32px scroll unlock + unread pill
      const mountedRows = await page.locator('[data-vlist-row="true"]').count();
      expect(mountedRows).toBeGreaterThan(0);
      expect(mountedRows).toBeLessThan(60);

      const viewportEl = page.getByTestId('lab-vlist-viewport');
      await viewportEl.evaluate((el) => {
        el.scrollTop = 1000;
        el.dispatchEvent(new Event('scroll'));
      });
      await page.waitForTimeout(80);
      await page.getByTestId('lab-vlist-append').click();
      await page.waitForTimeout(80);

      const lockedScrollTop = await viewportEl.evaluate((el) => el.scrollTop);
      expect(lockedScrollTop).toBe(1000);
      const jumpBtn = page.getByTestId('lab-vlist-jump-bottom');
      await expect(jumpBtn).toContainText('↓ 回到最新输出 · 新增 5 条动作');
      await jumpBtn.click();
      await expect(jumpBtn).toHaveCount(0);

      // 9. ComposerInput: Chinese IME dual guard + task-a/task-b draft isolation + >5s escape verbatim restore
      const textarea = page.getByTestId('lab-composer-textarea');
      await textarea.fill('验证中文组字');
      await textarea.evaluate((el) => {
        el.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true, data: 'zhong' }));
        el.dispatchEvent(
          new KeyboardEvent('keydown', {
            key: 'Enter',
            keyCode: 229,
            bubbles: true,
            cancelable: true,
          }),
        );
        el.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true, data: '中文' }));
      });
      await expect(page.getByTestId('lab-submit-count')).toContainText('0');

      // Switch task-a -> task-b -> task-a verifies zero leakage and persistence
      await page.getByTestId('lab-switch-task-b').click();
      await expect(textarea).toHaveValue('');
      await textarea.fill('任务 B 独立草稿');
      await page.getByTestId('lab-switch-task-a').click();
      await expect(textarea).toHaveValue('验证中文组字');

      // >5s stalled escape hatch preserves draft verbatim on cancel
      await page.getByTestId('lab-trigger-stalled').click();
      await expect(page.getByTestId('lab-composer-escape')).toBeVisible();
      await page.getByTestId('composer-cancel-restore').click();
      await expect(textarea).toHaveValue('验证中文组字');

      // Regular Enter submits cleanly
      await textarea.focus();
      await page.keyboard.press('Enter');
      await expect(page.getByTestId('lab-submit-count')).toContainText('1');

      // 10. Quiet contact footer visible
      await expect(page.locator('a[href="mailto:gordonhu2025@gmail.com"]')).toBeVisible();

      expect(errors).toEqual([]);
      await context.close();
    });
  });
}
