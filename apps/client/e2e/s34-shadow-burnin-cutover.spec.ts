import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';
const SCREENSHOT_DIR =
  process.env.S34_SCREENSHOT_DIR ||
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

async function assertZeroPlaceholders(page: Page) {
  const bodyText = await page.evaluate(() => document.body.innerText);
  const forbiddenTexts = ['敬请期待', 'Coming soon', 'TODO:'];
  for (const forbidden of forbiddenTexts) {
    expect(bodyText).not.toContain(forbidden);
  }
}

async function assertMobileTouchTargetsAndInputs(page: Page, primaryCtaTestIds: string[] = []) {
  const report = await page.evaluate((ctaIds) => {
    const smallButtons: Array<{ text: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      const cs = getComputedStyle(btn);
      if (cs.visibility === 'hidden' || cs.display === 'none' || parseFloat(cs.opacity) === 0) {
        continue;
      }
      if (rect.height < 44 || rect.width < 44) {
        smallButtons.push({
          text: (btn.textContent || btn.getAttribute('aria-label') || '').trim(),
          w: Math.round(rect.width),
          h: Math.round(rect.height),
        });
      }
    }

    const smallPrimaryCtas: Array<{ id: string; h: number }> = [];
    for (const id of ctaIds) {
      const el = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
      if (!el) continue;
      const rect = el.getBoundingClientRect();
      if (rect.height > 0 && rect.height < 48) {
        smallPrimaryCtas.push({ id, h: Math.round(rect.height) });
      }
    }

    const smallInputs: Array<{ tag: string; fontSize: number }> = [];
    for (const input of Array.from(document.querySelectorAll('input, textarea, select'))) {
      const el = input as HTMLInputElement;
      if (el.type === 'checkbox' || el.type === 'radio' || el.type === 'hidden') continue;
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      const cs = getComputedStyle(el);
      if (
        cs.visibility === 'hidden' ||
        cs.display === 'none' ||
        parseFloat(cs.opacity) === 0 ||
        el.classList.contains('xterm-helper-textarea')
      ) {
        continue;
      }
      const fsPx = parseFloat(cs.fontSize);
      if (fsPx < 16) {
        smallInputs.push({ tag: el.tagName.toLowerCase(), fontSize: fsPx });
      }
    }

    return { smallButtons, smallPrimaryCtas, smallInputs };
  }, primaryCtaTestIds);
  expect(report.smallButtons).toEqual([]);
  expect(report.smallPrimaryCtas).toEqual([]);
  expect(report.smallInputs).toEqual([]);
}

async function assertAccessibleNamesAndWcagContrast(page: Page, rootSelector: string) {
  await expect
    .poll(
      async () =>
        page.evaluate((selector) => {
          const root = document.querySelector(selector) ?? document.body;

          function parseRgba(cssColor: string): [number, number, number, number] | null {
            const m = cssColor.match(
              /rgba?\(\s*([\d.]+)\s*[,\s]\s*([\d.]+)\s*[,\s]\s*([\d.]+)(?:\s*[,/]\s*([\d.]+))?\s*\)/i,
            );
            if (!m) return null;
            return [
              Number(m[1]),
              Number(m[2]),
              Number(m[3]),
              m[4] !== undefined ? Number(m[4]) : 1,
            ];
          }

          function compositeOver(
            fg: [number, number, number, number],
            bg: [number, number, number],
          ): [number, number, number] {
            const a = fg[3];
            return [
              fg[0] * a + bg[0] * (1 - a),
              fg[1] * a + bg[1] * (1 - a),
              fg[2] * a + bg[2] * (1 - a),
            ];
          }

          function relLuminance([r, g, b]: [number, number, number]): number {
            const lin = [r, g, b].map((c) => {
              const s = c / 255;
              return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
            });
            return 0.2126 * lin[0]! + 0.7152 * lin[1]! + 0.0722 * lin[2]!;
          }

          function contrastRatio(
            c1: [number, number, number],
            c2: [number, number, number],
          ): number {
            const l1 = relLuminance(c1);
            const l2 = relLuminance(c2);
            const hi = Math.max(l1, l2);
            const lo = Math.min(l1, l2);
            return (hi + 0.05) / (lo + 0.05);
          }

          function resolveEffectiveBg(el: Element): [number, number, number] {
            const layers: Array<[number, number, number, number]> = [];
            let cur: Element | null = el;
            while (cur) {
              const bg = parseRgba(getComputedStyle(cur).backgroundColor);
              if (bg && bg[3] > 0) layers.push(bg);
              cur = cur.parentElement;
            }
            const theme = document.documentElement.getAttribute('data-theme');
            let acc: [number, number, number] = theme === 'light' ? [246, 247, 249] : [13, 14, 17];
            for (let i = layers.length - 1; i >= 0; i -= 1) {
              acc = compositeOver(layers[i]!, acc);
            }
            return acc;
          }

          const unnamedControls: string[] = [];
          const controls = Array.from(
            root.querySelectorAll('button, [role="tab"], input, textarea, select'),
          );
          for (const ctrl of controls) {
            const el = ctrl as HTMLElement;
            if (el.closest('[aria-hidden="true"]')) continue;
            const rect = el.getBoundingClientRect();
            if (rect.width === 0 && rect.height === 0) continue;
            const cs = getComputedStyle(el);
            if (
              cs.visibility === 'hidden' ||
              cs.display === 'none' ||
              parseFloat(cs.opacity) === 0
            ) {
              continue;
            }
            const ariaLabel = el.getAttribute('aria-label')?.trim() ?? '';
            const ariaLabelledBy = el.getAttribute('aria-labelledby')?.trim() ?? '';
            const placeholder = el.getAttribute('placeholder')?.trim() ?? '';
            const text = (el.innerText || el.textContent || '').trim();
            const id = el.getAttribute('id');
            const hasForLabel = id ? Boolean(document.querySelector(`label[for="${id}"]`)) : false;
            const hasWrappingLabel = Boolean(el.closest('label'));
            if (
              !ariaLabel &&
              !ariaLabelledBy &&
              !text &&
              !placeholder &&
              !hasForLabel &&
              !hasWrappingLabel
            ) {
              unnamedControls.push(
                `${el.tagName.toLowerCase()}[data-testid="${el.getAttribute('data-testid') ?? ''}"]`,
              );
            }
          }

          const lowContrast: Array<{ text: string; ratio: number }> = [];
          const textEls = Array.from(
            root.querySelectorAll('h1, h2, h3, h4, p, span, a, code, button'),
          );
          for (const el of textEls) {
            const htmlEl = el as HTMLElement;
            if (htmlEl.closest('[aria-disabled="true"], :disabled, [aria-hidden="true"]')) continue;
            const rect = htmlEl.getBoundingClientRect();
            if (rect.width === 0 || rect.height === 0) continue;
            const directText = Array.from(htmlEl.childNodes)
              .filter((n) => n.nodeType === Node.TEXT_NODE)
              .map((n) => n.textContent?.trim() ?? '')
              .join('')
              .trim();
            if (directText.length < 2) continue;
            const cs = getComputedStyle(htmlEl);
            if (
              cs.visibility === 'hidden' ||
              cs.display === 'none' ||
              parseFloat(cs.opacity) < 0.85
            ) {
              continue;
            }
            const fg = parseRgba(cs.color);
            if (!fg) continue;
            const bg = resolveEffectiveBg(htmlEl);
            const effectiveFg = compositeOver(fg, bg);
            const ratio = contrastRatio(effectiveFg, bg);
            const fontSize = parseFloat(cs.fontSize);
            const fontWeight = parseInt(cs.fontWeight, 10) || 400;
            const isLargeText = fontSize >= 18 || (fontSize >= 14 && fontWeight >= 700);
            const minRatio = isLargeText ? 3.0 : 4.5;
            if (ratio < minRatio) {
              lowContrast.push({
                text: directText.slice(0, 32),
                ratio: Math.round(ratio * 100) / 100,
              });
            }
          }

          return { unnamedControls, lowContrast };
        }, rootSelector),
      { timeout: 2500 },
    )
    .toEqual({ unnamedControls: [], lowContrast: [] });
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

test.describe('S-34 Production Zero-Fixture-Leak Gate (Q1 · 34/34 Final Exit)', () => {
  test('production preview exposes zero fixture globals and zero placeholder stubs', async ({
    browser,
  }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const errors = attachErrorListeners(page);

    await page.goto('http://127.0.0.1:4176/', { waitUntil: 'networkidle' });
    const leaked = await page.evaluate(
      () =>
        '__CC_PAIRING_FIXTURE__' in window ||
        '__CC_STREAM_FIXTURE__' in window ||
        '__CC_WEBAUTHN_MOCK__' in window,
    );
    expect(leaked).toBe(false);
    await assertZeroOverflow(page);
    await assertZeroPlaceholders(page);
    await expect(page.locator('a[href="mailto:gordonhu2025@gmail.com"]').first()).toBeVisible();
    expect(errors).toEqual([]);
    await context.close();
  });
});

for (const quad of QUADRANTS) {
  test.describe(`S-34 Four-Quadrant Shadow Burn-In, Read-Only v1 Import & 34/34 Exit: ${quad.name}`, () => {
    test('scenario-34-v1-readonly-import + scenario-34-burnin-telemetry-cutover-signoff + scenario-34-final-project-exit-34-of-34 + @2x screenshots', async ({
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
        localStorage.setItem('cc-agent-theme-pref', initialTheme);
      }, quad.theme);

      await page.goto('http://127.0.0.1:4175/', { waitUntil: 'networkidle' });

      // ---------------- Part 1: Read-Only v1 Project Manifest Import ----------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS34V1ReadonlyImportAndGuardStrip(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS34V1ReadonlyImportAndGuardStrip();
      });

      await expect(page.getByTestId('topbar-doctor-settings-btn')).toBeVisible();

      if (quad.isMobile) {
        // On mobile, open via Host Doctor & Settings -> Cutover tab -> [只读导入 v1 项目清单]
        await page.getByTestId('topbar-doctor-settings-btn').click();
        await waitForOverlayOpaque(page, 'doctor-settings-overlay');
        await page.getByTestId('settings-tab-cutover').click();
        await expect(page.getByTestId('cutover-open-v1-import-btn')).toBeVisible();
        await page.getByTestId('cutover-open-v1-import-btn').click();
      } else {
        // On desktop, verify AddProjectOverlay topbar entry opens V1ProjectImportOverlay
        await page.getByTestId('sidebar-add-project-btn').click();
        await waitForOverlayOpaque(page, 'add-project-overlay');
        await expect(page.getByTestId('open-v1-import-btn')).toBeVisible();
        await page.getByTestId('open-v1-import-btn').click();
      }

      await waitForOverlayOpaque(page, 'v1-import-overlay');
      await expect(page.getByTestId('v1-readonly-guarantee')).toContainText(
        '严格只读：绝不修改 ~/.cc-agent/',
      );
      await expect(page.getByTestId('v1-import-empty-state')).toBeVisible();

      // Quick-fill default path & preview
      await page.getByTestId('v1-fill-default-path-btn').click();
      await expect(page.getByTestId('v1-manifest-path-input')).toHaveValue(
        '~/.cc-agent/projects.json',
      );
      await page.getByTestId('v1-manifest-preview-btn').click();

      await expect(page.getByTestId('v1-preview-summary')).toContainText('发现 4 个 v1 项目');
      await expect(page.getByTestId('v1-readonly-verified-badge')).toBeVisible();
      await expect(page.getByTestId('v1-candidate-stripped-badge-1')).toContainText(
        '含高危命令已自动剔除',
      );
      await expect(page.getByTestId('v1-import-confirm-btn')).toContainText('导入已选 2 个项目');
      await assertZeroOverflow(page);
      await assertZeroPlaceholders(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="v1-import-overlay"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page, ['v1-import-confirm-btn']);
      }

      // Capture @2x V1 Read-Only Import Preview screenshot
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s34-v1-import-${quad.key}.png`),
        fullPage: false,
      });

      // Execute idempotent import
      await page.getByTestId('v1-import-confirm-btn').click();
      await expect(page.getByTestId('v1-import-success-banner')).toContainText(
        '已成功导入 2 个项目（~/.cc-agent/ 保持 100% 只读未改动）',
      );
      await page.getByTestId('v1-import-close-btn').click();
      await expect(page.getByTestId('v1-import-overlay')).toHaveCount(0);

      // ---------------- Part 2: 7-Day Shadow Burn-In, GAS-01..04 & Cutover Sign-Off ----------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS34BurninTelemetryGas0104AndCutoverSignoff(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS34BurninTelemetryGas0104AndCutoverSignoff();
      });

      await page.getByTestId('topbar-doctor-settings-btn').click();
      await waitForOverlayOpaque(page, 'doctor-settings-overlay');
      await page.getByTestId('settings-tab-cutover').click();
      await expect(page.getByTestId('cutover-readiness-panel')).toBeVisible();

      // Verify D2-01 isolation, 13/13 metrics, GAS-01..GAS-04, and contact reachability
      await expect(page.getByTestId('cutover-isolation-card')).toContainText('~/.cc-agent-rs/');
      await expect(page.getByTestId('cutover-isolation-card')).toContainText(
        'com.ccagent.rs.daemon',
      );
      await expect(page.getByTestId('cutover-metrics-count-badge')).toContainText('13 / 13 通过');
      await expect(page.getByTestId('cutover-gas-count-badge')).toContainText('4 / 4 就绪');
      await expect(page.getByTestId('cutover-contact-line')).toContainText(
        'gordonhu2025@gmail.com',
      );

      // Copy Markdown retirement checklist
      await page.getByTestId('cutover-copy-markdown-btn').click();

      // Arm-to-Confirm 2-click cutover sign-off
      const signOffBtn = page.getByTestId('cutover-signoff-btn');
      await signOffBtn.scrollIntoViewIfNeeded();
      await signOffBtn.click();
      await expect(signOffBtn).toContainText('再次点击确认签署 v2 切流');
      await signOffBtn.click();
      await expect(page.getByTestId('cutover-signed-banner')).toContainText(
        'v2 切流核对单已签署归档',
      );

      await assertZeroOverflow(page);
      await assertZeroPlaceholders(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="cutover-readiness-panel"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page, ['cutover-signoff-btn']);
      }

      // Capture @2x Cutover Telemetry & Sign-Off Panel screenshot
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s34-cutover-panel-${quad.key}.png`),
        fullPage: false,
      });

      // Close settings cleanly with Escape (zero dirty form trap)
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('doctor-settings-overlay')).toHaveCount(0);

      // ---------------- Part 3: Final 34/34 Project Exit Sweep & Contact Reachability ----------------
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS34FinalProjectExit34Of34(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS34FinalProjectExit34Of34();
      });

      await expect(page.getByTestId('pairing-workspace-shell')).toBeVisible();
      await expect(page.locator('a[href="mailto:gordonhu2025@gmail.com"]').first()).toBeVisible();

      if (!quad.isMobile) {
        // Verify Cmd+K command palette also exposes contact & global search cleanly
        await page.keyboard.press('Meta+k');
        await expect(page.getByTestId('global-command-palette')).toBeVisible();
        await expect(page.getByTestId('global-command-palette')).toContainText(
          'gordonhu2025@gmail.com',
        );
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('global-command-palette')).toHaveCount(0);
      }

      await assertZeroOverflow(page);
      await assertZeroPlaceholders(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="pairing-workspace-shell"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }

      // Capture @2x Final 34/34 Workspace Exit screenshot
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s34-final-34of34-${quad.key}.png`),
        fullPage: false,
      });

      expect(errors).toEqual([]);
      await context.close();
    });
  });
}
