import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S07_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

async function assertMobileTouchTargetsAndInputs(page: Page) {
  const violations = await page.evaluate(() => {
    const badButtons: Array<{ text: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 44 || rect.width < 44) {
        badButtons.push({
          text: (btn.textContent || btn.getAttribute('aria-label') || '').trim(),
          w: Math.round(rect.width),
          h: Math.round(rect.height),
        });
      }
    }
    const smallInputs: Array<{ id: string; fontSize: number }> = [];
    for (const el of Array.from(document.querySelectorAll('input, textarea'))) {
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      const fsPx = Number.parseFloat(getComputedStyle(el).fontSize);
      if (Number.isFinite(fsPx) && fsPx < 16) {
        smallInputs.push({ id: el.getAttribute('data-testid') || el.tagName, fontSize: fsPx });
      }
    }
    return { badButtons, smallInputs };
  });
  expect(violations.badButtons).toEqual([]);
  expect(violations.smallInputs).toEqual([]);
}

async function prepareContext(page: Page, q: Quadrant) {
  await page.addInitScript((theme: 'dark' | 'light') => {
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
  }, q.theme);
  await page.goto('/', { waitUntil: 'networkidle' });
  await page.evaluate(() => {
    const win = window as unknown as {
      __CC_PAIRING_FIXTURE__?: {
        seedPairedState(): void;
        runScenarioS07DoctorPartialMissing(opts?: { allHarnessesMissing?: boolean }): void;
      };
    };
    win.__CC_PAIRING_FIXTURE__?.seedPairedState();
  });
  await expect(page.getByTestId('topbar-doctor-settings-btn')).toBeVisible();
}

test.describe('S-07 Host Doctor & Unified Settings Center (4 Quadrants)', () => {
  for (const q of QUADRANTS) {
    test(`${q.name}: scenario-07-doctor-partial-missing + settings split + dirty guard + @2x screenshots`, async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: q.viewport,
        deviceScaleFactor: 2,
        isMobile: q.isMobile,
        hasTouch: q.hasTouch,
        permissions: ['clipboard-read', 'clipboard-write'],
      });
      const page = await context.newPage();
      const errors = attachErrorListeners(page);

      try {
        await prepareContext(page, q);

        // 1. Trigger scenario-07-doctor-partial-missing with all harnesses unready -> topbar warning dot lights up
        await page.evaluate(() => {
          const win = window as unknown as {
            __CC_PAIRING_FIXTURE__?: {
              runScenarioS07DoctorPartialMissing(opts?: { allHarnessesMissing?: boolean }): void;
            };
          };
          win.__CC_PAIRING_FIXTURE__?.runScenarioS07DoctorPartialMissing({
            allHarnessesMissing: true,
          });
        });
        await expect(page.getByTestId('topbar-doctor-warning-dot')).toBeVisible();

        // Switch to partial missing (git & claude ready, gh unlogged, codex/agy/droid uninstalled)
        await page.evaluate(() => {
          const win = window as unknown as {
            __CC_PAIRING_FIXTURE__?: {
              runScenarioS07DoctorPartialMissing(opts?: { allHarnessesMissing?: boolean }): void;
            };
          };
          win.__CC_PAIRING_FIXTURE__?.runScenarioS07DoctorPartialMissing({
            allHarnessesMissing: false,
          });
        });

        await page.getByTestId('topbar-doctor-settings-btn').click();
        await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
        await expect(page.getByTestId('doctor-status-claude')).toContainText('已就绪');
        await expect(page.getByTestId('doctor-status-gh')).toContainText('未登录');
        await expect(page.getByTestId('doctor-status-codex')).toContainText('未安装');
        await assertZeroOverflow(page);
        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }

        // Capture @2x Host Doctor screenshot
        fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s07-doctor-${q.key}.png`),
        });

        // Copy install command & verify instant feedback
        await page.getByTestId('doctor-copy-codex').click();
        await expect(page.getByTestId('doctor-copy-codex')).toContainText('已复制');

        // Re-check transitions all 6 tools to ready
        await page.getByTestId('doctor-recheck-btn').click();
        await expect(page.getByTestId('doctor-status-codex')).toContainText('已就绪');
        await expect(page.getByTestId('doctor-status-gh')).toContainText('已就绪');
        await expect(page.getByTestId('topbar-doctor-warning-dot')).toHaveCount(0);

        // 2. Switch to Unified Settings Tab (Client-Local vs Host SSoT)
        await page.getByTestId('settings-tab-general').click();
        await expect(page.getByTestId('settings-tabpanel')).toBeVisible();

        // Desktop shows External IDE selector; iOS MUST have 0 external IDE controls in DOM (`CS-02` & `FD-7` §7.1)
        if (q.isMobile) {
          await expect(page.getByTestId('pref-external-ide-group')).toHaveCount(0);
        } else {
          await expect(page.getByTestId('pref-external-ide-group')).toBeVisible();
          await page.getByTestId('pref-ide-cursor').click();
          await expect(page.getByTestId('pref-ide-cursor')).toHaveAttribute('aria-checked', 'true');
        }

        // Code ligatures defaults to `off` (`D2-11` §3.1) and toggles immediately without marking Host SSoT dirty
        const initialLigatureAttr = await page.evaluate(
          () => document.documentElement.dataset.codeLigatures,
        );
        expect(initialLigatureAttr).toBe('off');
        await page.getByTestId('pref-ligatures-on').click();
        const enabledLigatureAttr = await page.evaluate(
          () => document.documentElement.dataset.codeLigatures,
        );
        expect(enabledLigatureAttr).toBe('on');
        await page.getByTestId('pref-ligatures-off').click();
        const disabledLigatureAttr = await page.evaluate(
          () => document.documentElement.dataset.codeLigatures,
        );
        expect(disabledLigatureAttr).toBe('off');
        await expect(page.getByTestId('settings-save-btn')).toBeDisabled();

        // Capture @2x Unified Settings screenshot
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s07-settings-${q.key}.png`),
        });
        await assertZeroOverflow(page);
        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }

        // 3. Invalid Relay URL -> 200ms inline preflight guards submit + Esc triggers dirty guard
        const relayInput = page.getByTestId('settings-relay-url-input');
        await relayInput.fill('http://bad-relay.example.com');
        await expect(page.getByTestId('settings-save-btn')).toBeDisabled();
        await expect(page.getByText('中继地址格式无效', { exact: false }).first()).toBeVisible();

        await page.keyboard.press('Escape');
        await expect(page.getByTestId('overlay-dirty-guard')).toBeVisible();
        await page.getByTestId('overlay-dirty-keep').click();
        await expect(page.getByTestId('overlay-dirty-guard')).toHaveCount(0);
        // `[继续编辑]` focuses the first modified field (`M-03`)
        if (!q.isMobile) {
          await expect(relayInput).toBeFocused();
        }

        // Fix Relay URL to valid wss:// and save cleanly
        await relayInput.fill('wss://relay.s07.cc-agent.dev/ws/e2ee');
        await expect(page.getByTestId('settings-save-btn')).toBeEnabled();
        await page.getByTestId('settings-save-btn').click();
        await expect(page.getByTestId('settings-save-success-banner')).toBeVisible();

        // Clean close restores focus to trigger button on Desktop
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('doctor-settings-overlay')).toHaveCount(0);
        if (!q.isMobile) {
          await expect(page.getByTestId('topbar-doctor-settings-btn')).toBeFocused();
        }

        expect(errors).toEqual([]);
      } finally {
        await context.close();
      }
    });
  }

  test('scenario-07-offline-settings-queue-and-race + empty + doctor timeout + >5s save escape hatch', async ({
    browser,
  }) => {
    const context = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      deviceScaleFactor: 2,
    });
    const page = await context.newPage();
    const errors = attachErrorListeners(page);

    try {
      await prepareContext(page, QUADRANTS[0]!);

      // 1. Empty doctor state + doctor timeout recovery
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            runScenarioS07DoctorEmpty(): void;
            runScenarioS07DoctorTimeout(failNext: boolean): void;
          };
        };
        win.__CC_PAIRING_FIXTURE__?.runScenarioS07DoctorEmpty();
        win.__CC_PAIRING_FIXTURE__?.runScenarioS07DoctorTimeout(true);
      });

      // Open via Cmd/Ctrl+, shortcut
      await page.keyboard.press('Control+,');
      await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
      await expect(page.getByTestId('doctor-empty-state')).toBeVisible();

      // Trigger first check -> simulated timeout error banner -> retry succeeds
      await page.getByRole('button', { name: '立即运行环境体检' }).click();
      await expect(page.getByTestId('doctor-error-banner')).toBeVisible();
      await page.getByRole('button', { name: '重试体检' }).click();
      await expect(page.getByTestId('doctor-tool-list')).toBeVisible();

      // 2. Multi-device concurrent settings race while user has dirty draft
      await page.getByTestId('settings-tab-general').click();
      const relayInput = page.getByTestId('settings-relay-url-input');
      await relayInput.fill('wss://my-unsaved-draft.example.com/ws');

      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            simulateRemoteHostSettingsUpdated(patch: Record<string, unknown>): void;
          };
        };
        win.__CC_PAIRING_FIXTURE__?.simulateRemoteHostSettingsUpdated({
          relayUrl: 'wss://iphone-peer-updated.example.com/ws',
          permissionLevel: 'full_auto',
        });
      });

      await expect(page.getByTestId('settings-remote-conflict-banner')).toBeVisible();
      await expect(relayInput).toHaveValue('wss://my-unsaved-draft.example.com/ws');

      // Keep local draft -> adopts sibling untouched `permissionLevel: full_auto` while keeping our `relayUrl` (`I-02` #2)
      await page.getByTestId('settings-conflict-keep-draft').click();
      await expect(page.getByTestId('settings-remote-conflict-banner')).toHaveCount(0);
      await expect(relayInput).toHaveValue('wss://my-unsaved-draft.example.com/ws');
      await expect(page.getByTestId('settings-perm-full_auto')).toHaveAttribute(
        'aria-checked',
        'true',
      );

      // 3. > 5s slow save escape hatch: cancel restores draft verbatim
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setSettingsSaveLatencyMs(ms: number): void;
          };
        };
        win.__CC_PAIRING_FIXTURE__?.setSettingsSaveLatencyMs(7_000);
      });
      await page.getByTestId('settings-save-btn').click();
      await expect(page.getByTestId('settings-save-phase')).toContainText('正在保存宿主机设置…');
      await expect(page.getByTestId('settings-save-stalled-escape')).toBeVisible({ timeout: 7_000 });
      await page.getByTestId('settings-stalled-cancel-restore').click();
      await expect(page.getByTestId('settings-save-stalled-escape')).toHaveCount(0);
      await expect(relayInput).toHaveValue('wss://my-unsaved-draft.example.com/ws');

      // 4. Offline state: doctor recheck guarded, Host SSoT settings save queues into offline mailbox
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setSettingsSaveLatencyMs(ms: number): void;
          };
          __CC_STREAM_FIXTURE__?: {
            seedScenario(id: string): void;
          };
        };
        win.__CC_PAIRING_FIXTURE__?.setSettingsSaveLatencyMs(40);
        win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-06-offline-mailbox-and-skip');
      });

      await page.getByTestId('settings-tab-doctor').click();
      await expect(page.getByTestId('doctor-recheck-btn')).toBeDisabled();
      await expect(page.getByText('宿主机离线，暂无法实时探测本机环境')).toBeVisible();

      await page.getByTestId('settings-tab-general').click();
      await expect(page.getByTestId('settings-footer-offline-badge')).toBeVisible();
      await page.getByTestId('settings-save-btn').click();
      await expect(page.getByTestId('settings-offline-queued-banner')).toBeVisible();
      await expect(page.getByTestId('settings-view-offline-queue-btn')).toBeVisible();

      expect(errors).toEqual([]);
    } finally {
      await context.close();
    }
  });
});
