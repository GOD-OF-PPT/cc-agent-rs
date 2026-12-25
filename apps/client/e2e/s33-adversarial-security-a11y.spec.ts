import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';
const SCREENSHOT_DIR =
  process.env.S33_SCREENSHOT_DIR ||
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

async function assertZeroS34FutureStubs(page: Page) {
  const bodyText = await page.evaluate(() => document.body.innerText);
  const forbiddenTexts = ['导入 v1', '导入 v1 项目清单', '7 天影子压测', '切流核对单'];
  for (const forbidden of forbiddenTexts) {
    expect(bodyText).not.toContain(forbidden);
  }
}

async function assertMobileTouchTargetsAndInputs(page: Page) {
  const report = await page.evaluate(() => {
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

    return { smallButtons, smallInputs };
  });
  expect(report.smallButtons).toEqual([]);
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
            root.querySelectorAll('h1, h2, h3, p, span, a, code, button'),
          );
          for (const el of textEls) {
            const htmlEl = el as HTMLElement;
            if (htmlEl.closest('[aria-disabled="true"], :disabled, [aria-hidden="true"]')) continue;
            const rect = htmlEl.getBoundingClientRect();
            if (rect.width === 0 || rect.height === 0) continue;
            // Only check leaf text nodes with meaningful content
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
      { timeout: 2000 },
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

test.describe('S-33 Production Zero-Fixture-Leak Gate (Q1)', () => {
  test('production preview exposes zero fixture or WebAuthn mock globals and zero S-34 stubs', async ({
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
    await assertZeroS34FutureStubs(page);
    expect(errors).toEqual([]);
    await context.close();
  });
});

for (const quad of QUADRANTS) {
  test.describe(`S-33 Four-Quadrant Security Posture & Full-Surface A11y Audit: ${quad.name}`, () => {
    test('scenario-33-security-posture-warn-and-tighten + scenario-33-full-surface-a11y-and-escape-isolation + @2x screenshots', async ({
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
        const win = window as unknown as {
          __CC_WEBAUTHN_MOCK__?: {
            isSupported: () => boolean;
            register: () => Promise<{ credentialId: string; authenticatorLabel: string }>;
            verify: (credId: string) => Promise<void>;
          };
        };
        win.__CC_WEBAUTHN_MOCK__ = {
          isSupported: () => true,
          register: async () => ({
            credentialId: 'cred-s33-a11y-passkey',
            authenticatorLabel: 'Face ID / Touch ID',
          }),
          verify: async () => {},
        };
      }, quad.theme);

      await page.goto('/', { waitUntil: 'networkidle' });
      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });

      // =====================================================================
      // Part 1: scenario-33-security-posture-warn-and-tighten
      // =====================================================================
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS33SecurityPostureWarnAndTighten(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS33SecurityPostureWarnAndTighten();
      });

      await expect(page.getByTestId('host-connection-pill')).toBeVisible();
      await assertZeroOverflow(page);
      await assertZeroS34FutureStubs(page);

      if (quad.isMobile) {
        const taskRow = page.getByTestId('mobile-root-session-task-s32-mac-01');
        if (await taskRow.isVisible()) {
          await taskRow.click();
        }
      }

      // Open Settings Overlay -> switch to Security Posture tab
      await page.getByTestId('topbar-doctor-settings-btn').click();
      await waitForOverlayOpaque(page, 'doctor-settings-overlay');
      await page.getByTestId('settings-tab-security').click();
      await expect(page.getByTestId('security-posture-section')).toBeVisible();

      // Verify keyboard ArrowLeft / ArrowRight roving tab navigation without triggering isDirty
      const securityTab = page.getByTestId('settings-tab-security');
      await securityTab.focus();
      await page.keyboard.press('ArrowLeft');
      await expect(securityTab).toHaveAttribute('aria-selected', 'false');
      await page.keyboard.press('ArrowRight');
      await expect(securityTab).toHaveAttribute('aria-selected', 'true');
      await expect(page.getByTestId('security-posture-section')).toBeVisible();

      // Verify 5/6 Warn state + tabular-nums + MiddleTruncate translate="no" + 0 S-34 stubs
      await expect(page.getByTestId('security-summary-badge')).toContainText('建议收紧权限');
      await expect(page.getByTestId('security-tighten-permissions-btn')).toBeVisible();
      await expect(page.getByTestId('security-device-counts')).toContainText('活跃设备 2 · 已吊销 1');
      await expect(
        page.getByTestId('security-data-dir-path').locator('.cc-mid-trunc[translate="no"]'),
      ).toBeVisible();
      await assertZeroOverflow(page);
      await assertZeroS34FutureStubs(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="doctor-settings-overlay"]');
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="security-posture-section"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }

      // Capture @2x Security Posture Warn screenshot
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s33-security-warn-${quad.key}.png`),
        fullPage: false,
      });

      // Inject DATA_DIR_CHMOD_FAILED once -> verify ErrorBanner + manual command + copy button
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setFailNextTightenWithChmod(fail: boolean): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.setFailNextTightenWithChmod(true);
      });
      await page.getByTestId('security-tighten-permissions-btn').click();
      await expect(page.getByTestId('security-error-banner')).toBeVisible();
      await expect(page.getByTestId('security-remediation-box')).toContainText('chmod 700');

      // Retry [一键收紧目录权限] -> converges smoothly to 6/6 Pass
      await page.getByTestId('security-tighten-permissions-btn').click();
      await expect(page.getByTestId('security-summary-badge')).toContainText('安全基线已通过 (6/6)');
      await expect(page.getByTestId('security-tighten-success-banner')).toContainText(
        '已将本地数据目录收紧为用户独占权限',
      );
      await expect(page.getByTestId('security-tighten-permissions-btn')).toHaveCount(0);

      // Live remote device revocation updates counts in real time
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            simulateRemoteDeviceRevokedForSecurity(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.simulateRemoteDeviceRevokedForSecurity();
      });
      await expect(page.getByTestId('security-device-counts')).toContainText('活跃设备 1 · 已吊销 2');
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="security-posture-section"]');

      // Capture @2x Security Posture Pass screenshot
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s33-security-pass-${quad.key}.png`),
        fullPage: false,
      });

      // Verify [管理已授权与已吊销设备] jumps cleanly to AuthorizedDevicesOverlay
      await page.getByTestId('security-open-devices-btn').click();
      await expect(page.getByTestId('authorized-devices-overlay')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('authorized-devices-overlay')).toHaveCount(0);

      // Verify Offline cached read-only Guarded state
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setHostOfflineForHost(hostId: string, offline: boolean): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.setHostOfflineForHost('host-mac-studio-01', true);
      });
      await page.getByTestId('topbar-doctor-settings-btn').click();
      await waitForOverlayOpaque(page, 'doctor-settings-overlay');
      await page.getByTestId('settings-tab-security').click();
      await expect(page.getByTestId('security-offline-banner')).toBeVisible();
      await expect(page.getByTestId('security-rerun-btn')).toBeDisabled();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('doctor-settings-overlay')).toHaveCount(0);
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setHostOfflineForHost(hostId: string, offline: boolean): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.setHostOfflineForHost('host-mac-studio-01', false);
      });

      // Sweep Pairing Wizard overlay (when trigger visible) & Face ID Lock Screen A11y (S-33 §1.3)
      const pairBtn = page.getByTestId('topbar-pair-new-btn');
      if (await pairBtn.isVisible()) {
        await pairBtn.click();
        await waitForOverlayOpaque(page, 'pairing-wizard-overlay');
        await assertZeroOverflow(page);
        await assertAccessibleNamesAndWcagContrast(page, '[data-testid="pairing-wizard-overlay"]');
        if (quad.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('pairing-wizard-overlay')).toHaveCount(0);
      }

      await page.getByTestId('topbar-doctor-settings-btn').click();
      await waitForOverlayOpaque(page, 'doctor-settings-overlay');
      await page.getByTestId('settings-tab-general').click();
      const enableBioBtn = page.getByTestId('biometric-enable-btn');
      await enableBioBtn.scrollIntoViewIfNeeded();
      await enableBioBtn.click();
      await expect(page.getByTestId('biometric-enabled-badge')).toBeVisible();
      const lockNowBtn = page.getByTestId('biometric-lock-now-btn');
      await lockNowBtn.scrollIntoViewIfNeeded();
      await lockNowBtn.click();
      await expect(page.getByTestId('biometric-lock-screen')).toBeVisible();
      await assertZeroOverflow(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="biometric-lock-screen"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }
      await page.getByTestId('biometric-unlock-btn').click();
      await expect(page.getByTestId('biometric-lock-screen')).toHaveCount(0);
      if (!(await page.getByTestId('doctor-settings-overlay').isVisible())) {
        await page.getByTestId('topbar-doctor-settings-btn').click();
        await waitForOverlayOpaque(page, 'doctor-settings-overlay');
      }
      await page.getByTestId('settings-tab-general').click();
      const disableBioBtn = page.getByTestId('biometric-disable-btn');
      await disableBioBtn.scrollIntoViewIfNeeded();
      await disableBioBtn.click();
      await expect(page.getByTestId('biometric-disabled-badge')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('doctor-settings-overlay')).toHaveCount(0);

      // =====================================================================
      // Part 2: scenario-33-full-surface-a11y-and-escape-isolation
      // =====================================================================
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS33FullSurfaceA11yAndEscapeIsolation(): void;
          };
        };
        w.__CC_PAIRING_FIXTURE__?.runScenarioS33FullSurfaceA11yAndEscapeIsolation();
      });

      await expect(page.getByTestId('pairing-workspace-shell')).toBeVisible();
      await assertZeroOverflow(page);
      await assertZeroS34FutureStubs(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="pairing-workspace-shell"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      } else {
        // Cycle Desktop right-pane Context Inspector tabs (Diff / PTY / Team / Design)
        for (const tabId of [
          'inspector-tab-diff',
          'inspector-tab-pty',
          'inspector-tab-team',
          'inspector-tab-design',
        ]) {
          const tab = page.getByTestId(tabId);
          if (await tab.isVisible()) {
            await tab.click();
            await assertZeroOverflow(page);
            await assertAccessibleNamesAndWcagContrast(
              page,
              '[data-testid="pairing-workspace-shell"]',
            );
          }
        }
      }

      // Start an active streaming task so we can prove Escape LIFO NEVER interrupts a running task!
      await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: {
            startSmoothTurnScenario?: () => void;
          };
        };
        w.__CC_STREAM_FIXTURE__?.startSmoothTurnScenario?.();
      });

      // Open Cmd/Ctrl+K Command Palette over the running workspace -> verify WCAG AA + Escape LIFO close
      if (quad.isMobile) {
        const cmdkBtn = page.getByTestId('topbar-cmdk-trigger-btn');
        if (await cmdkBtn.isVisible()) {
          await cmdkBtn.click();
        } else {
          await page.keyboard.press('Meta+k');
        }
      } else {
        await page.keyboard.press('Control+k');
      }
      await expect(page.getByTestId('global-command-palette')).toBeVisible();
      await assertZeroOverflow(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="global-command-palette"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }

      // Press Escape -> MUST pop ONLY Command Palette and 0% interrupt running task
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('global-command-palette')).toHaveCount(0);
      const interruptCountAfterEsc = await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { getStats(): { interruptCount: number } };
        };
        return w.__CC_STREAM_FIXTURE__?.getStats().interruptCount ?? 0;
      });
      expect(interruptCountAfterEsc).toBe(0);

      // Open Cron Automation overlay via Cmd+K -> audit WCAG AA + Escape LIFO close (0% interrupt)
      if (quad.isMobile) {
        const cmdkBtn = page.getByTestId('topbar-cmdk-trigger-btn');
        if (await cmdkBtn.isVisible()) {
          await cmdkBtn.click();
        } else {
          await page.keyboard.press('Meta+k');
        }
      } else {
        await page.keyboard.press('Control+k');
      }
      await expect(page.getByTestId('global-command-palette')).toBeVisible();
      await page.getByTestId('cmdk-command-row-cmd-open-cron').click();
      await waitForOverlayOpaque(page, 'cron-automation-overlay');
      await assertZeroOverflow(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="cron-automation-overlay"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('cron-automation-overlay')).toHaveCount(0);
      const interruptCountAfterCronEsc = await page.evaluate(() => {
        const w = window as unknown as {
          __CC_STREAM_FIXTURE__?: { getStats(): { interruptCount: number } };
        };
        return w.__CC_STREAM_FIXTURE__?.getStats().interruptCount ?? 0;
      });
      expect(interruptCountAfterCronEsc).toBe(0);

      // Keyboard Tab focus-visible verification on desktop
      if (!quad.isMobile) {
        await page.keyboard.press('Tab');
        const hasVisibleFocus = await page.evaluate(() => {
          const active = document.activeElement as HTMLElement | null;
          if (!active || active === document.body) return false;
          const cs = getComputedStyle(active);
          return (
            (cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) > 0) ||
            (cs.boxShadow !== 'none' && cs.boxShadow.length > 0)
          );
        });
        expect(hasVisibleFocus).toBe(true);
      }

      // Chinese IME composition guard on composer (`compositionstart` + `Enter` -> 0 premature send)
      if (quad.isMobile) {
        const taskRow = page.getByTestId('mobile-root-session-task-s31-mac-appr');
        if (await taskRow.isVisible()) {
          await taskRow.click();
        }
      }
      const composer = page.getByTestId('stream-composer-textarea');
      if (await composer.isVisible()) {
        const sentBefore = await page.evaluate(() => {
          const w = window as unknown as {
            __CC_STREAM_FIXTURE__?: { getStats(): { sentTurnCount: number } };
          };
          return w.__CC_STREAM_FIXTURE__?.getStats().sentTurnCount ?? 0;
        });
        await composer.click();
        await composer.evaluate((el) => {
          el.dispatchEvent(new CompositionEvent('compositionstart', { data: 'anquan' }));
          el.dispatchEvent(
            new KeyboardEvent('keydown', {
              key: 'Enter',
              isComposing: true,
              bubbles: true,
              cancelable: true,
            }),
          );
        });
        const sentDuringIme = await page.evaluate(() => {
          const w = window as unknown as {
            __CC_STREAM_FIXTURE__?: { getStats(): { sentTurnCount: number } };
          };
          return w.__CC_STREAM_FIXTURE__?.getStats().sentTurnCount ?? 0;
        });
        expect(sentDuringIme).toBe(sentBefore);
        if (quad.isMobile) {
          const backBtn = page.getByTestId('task-header-mobile-back-btn');
          if (await backBtn.isVisible()) {
            await backBtn.click();
          }
        }
      }

      // Open Unified Inbox & verify A11y + zero overflow + Escape close
      if (quad.isMobile) {
        await page.getByTestId('mobile-root-tab-inbox').click();
      } else {
        await page.getByTestId('topbar-unified-inbox-btn').click();
      }
      await expect(page.getByTestId('unified-inbox-content')).toBeVisible();
      await assertZeroOverflow(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="unified-inbox-content"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      } else {
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('unified-inbox-content')).toHaveCount(0);
      }

      // Sweep 7-column Global Kanban (Desktop) / Mobile Kanban tab & capture @2x A11y sweep screenshot
      if (quad.isMobile) {
        await page.getByTestId('mobile-root-tab-kanban').click();
      } else {
        await page.getByTestId('topbar-view-kanban-btn').click();
      }
      await expect(page.getByTestId('global-kanban-view')).toBeVisible();
      await assertZeroOverflow(page);
      await assertZeroS34FutureStubs(page);
      await assertAccessibleNamesAndWcagContrast(page, '[data-testid="global-kanban-view"]');
      if (quad.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }

      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s33-a11y-sweep-${quad.key}.png`),
        fullPage: false,
      });

      expect(errors).toEqual([]);
      await context.close();
    });
  });
}
