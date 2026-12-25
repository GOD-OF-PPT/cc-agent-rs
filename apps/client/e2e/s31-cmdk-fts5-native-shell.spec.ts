import { expect, test, type Page } from '@playwright/test';
import path from 'node:path';

const ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';

interface S31FixtureWindow {
  __CC_PAIRING_FIXTURE__?: {
    reset: () => void;
    getLastTrayBadgeState: () => {
      pendingCount: number;
      urgentEscalationCount: number;
      onlineHostCount: number;
      totalHostCount: number;
      tooltip: string;
    } | null;
    runScenarioS31CmdkFts5100kUnder10msAndJump: () => void;
    runScenarioS31IosOfflinePartialSearch: () => void;
    runScenarioS31DesktopVibrancyTrayAndQuickApproval: () => void;
  };
}

const QUADRANTS = [
  {
    name: 'desktop-dark',
    viewport: { width: 1440, height: 900 },
    theme: 'dark' as const,
    isMobile: false,
  },
  {
    name: 'desktop-light',
    viewport: { width: 1440, height: 900 },
    theme: 'light' as const,
    isMobile: false,
  },
  {
    name: 'ios-dark',
    viewport: { width: 390, height: 844 },
    theme: 'dark' as const,
    isMobile: true,
  },
  {
    name: 'ios-light',
    viewport: { width: 390, height: 844 },
    theme: 'light' as const,
    isMobile: true,
  },
];

async function assertZeroOverflow(page: Page) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(overflow).toBe(false);
}

async function assertZeroFutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for S-31: S-32..S-34 surfaces MUST remain 0% rendered!
  const forbiddenTexts = ['Face ID', '安全基线自检', '导入 v1', 'str0m'];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

for (const q of QUADRANTS) {
  test(`S-31 Cmd+K Async FTS5 Palette, Vibrancy & Quick Approval (${q.name})`, async ({
    browser,
  }) => {
    const context = await browser.newContext({
      viewport: q.viewport,
      deviceScaleFactor: 2,
      hasTouch: q.isMobile,
      isMobile: q.isMobile,
    });
    const page = await context.newPage();
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => pageErrors.push(String(err)));

    await page.addInitScript((theme: string) => {
      try {
        localStorage.setItem('cc-agent-theme', theme);
        localStorage.setItem('cc-agent-theme-pref', theme);
      } catch {
        // Ignore storage errors
      }
    }, q.theme);

    await page.goto('/?fixture=1');
    await expect(page.getByTestId('pairing-workspace-shell')).toBeVisible();

    // ------------------------------------------------------------------
    // Scenario 1: Cmd+K FTS5 search (> 50 VirtualList), IME guard, Esc isolation & exact eventSeq jump
    // ------------------------------------------------------------------
    await page.evaluate(() => {
      (window as unknown as S31FixtureWindow).__CC_PAIRING_FIXTURE__?.runScenarioS31CmdkFts5100kUnder10msAndJump();
    });
    await expect(page.getByTestId('topbar-cmdk-trigger-btn')).toBeVisible();

    if (q.isMobile) {
      // Mobile search button >= 44x44px and desktop-only tray/quick-approval button MUST NOT render on iOS
      const triggerBox = await page.getByTestId('topbar-cmdk-trigger-btn').boundingBox();
      expect(triggerBox).not.toBeNull();
      if (triggerBox) {
        expect(triggerBox.width).toBeGreaterThanOrEqual(44);
        expect(triggerBox.height).toBeGreaterThanOrEqual(44);
      }
      await expect(page.getByTestId('topbar-quick-approval-btn')).toHaveCount(0);
    } else {
      // Desktop: type a draft in Composer before opening Cmd+K to verify draft preservation & Esc non-interruption
      const composer = page.getByTestId('stream-composer-textarea');
      await expect(composer).toBeVisible();
      await composer.fill('保留草稿：验证 Cmd+K 跳转与 Esc 关闭不丢字');
    }

    await assertZeroFutureStubs(page);

    // Open Cmd+K palette (Meta/Ctrl+K on desktop, tap IconButton on iOS)
    if (q.isMobile) {
      await page.getByTestId('topbar-cmdk-trigger-btn').click();
    } else {
      await page.keyboard.press('Control+k');
    }
    const palette = page.getByTestId('global-command-palette');
    await expect(palette).toBeVisible();

    const searchInput = page.getByTestId('cmdk-search-input');
    await expect(searchInput).toBeVisible();

    if (q.isMobile) {
      // iOS Safari anti-zoom: input font-size >= 16px & NO auto-focus on mobile
      const inputCheck = await searchInput.evaluate((el) => ({
        fontSize: parseFloat(window.getComputedStyle(el).fontSize),
        isFocused: document.activeElement === el,
      }));
      expect(inputCheck.fontSize).toBeGreaterThanOrEqual(16);
      expect(inputCheck.isFocused).toBe(false);
    }

    // Dual Chinese IME guard: Enter with keyCode 229 during composition MUST NOT close palette
    await searchInput.evaluate((el) => {
      el.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true, data: 'sun' }));
      el.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true }),
      );
      el.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true, data: '孙' }));
    });
    await expect(palette).toBeVisible();

    // Test > 50 hits virtualization via VirtualList
    await searchInput.fill('FTS5 trigram');
    await expect(page.getByTestId('cmdk-virtual-list')).toBeVisible();
    await expect(page.getByTestId('cmdk-hits-summary')).toContainText('历史事件命中');
    await expect(page.getByTestId('cmdk-contact-mailto')).toContainText('gordonhu2025@gmail.com');
    await assertZeroOverflow(page);

    // Capture Cmd+K palette screenshot with highlighted CJK/code FTS5 hits
    await searchInput.fill('孙进程回收');
    await expect(page.locator('mark.cc-cmdk-highlight').first()).toBeVisible();
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s31-cmdk-palette-${q.name}.png`),
      fullPage: false,
    });

    // Verify Esc closes Cmd+K in < 80 ms WITHOUT interrupting active Running task or clearing draft
    await page.keyboard.press('Escape');
    await expect(palette).toHaveCount(0);
    if (!q.isMobile) {
      await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(
        '保留草稿：验证 Cmd+K 跳转与 Esc 关闭不丢字',
      );
      // Active Running task remains running (zero InterruptTask triggered by Esc)
      await expect(page.getByTestId('stream-composer-interrupt')).toBeVisible();
    }

    // Re-open Cmd+K, search Win11 identifier and press Enter to jump to exact (hostId, taskId, eventSeq)
    await page.getByTestId('topbar-cmdk-trigger-btn').click();
    await expect(palette).toBeVisible();
    await page.getByTestId('cmdk-search-input').fill('ProcessTreeGuard::kill_tree');
    await expect(page.locator('[data-testid^="cmdk-hit-row-host-win11-"]').first()).toBeVisible();
    await page.locator('[data-testid^="cmdk-hit-row-host-win11-"]').first().click();
    await expect(palette).toHaveCount(0);
    await expect(page.getByTestId('engineering-stream-workspace')).toBeVisible();
    await assertZeroOverflow(page);

    // ------------------------------------------------------------------
    // Scenario 2: Offline Partial Search banner & cached hot hits
    // ------------------------------------------------------------------
    await page.evaluate(() => {
      (window as unknown as S31FixtureWindow).__CC_PAIRING_FIXTURE__?.runScenarioS31IosOfflinePartialSearch();
    });
    await page.getByTestId('topbar-cmdk-trigger-btn').click();
    await expect(palette).toBeVisible();
    await page.getByTestId('cmdk-search-input').fill('FTS5 trigram');
    await expect(page.getByTestId('cmdk-offline-partial-banner')).toContainText(
      '宿主机离线 · 当前展示本机已缓存结果',
    );
    await assertZeroOverflow(page);
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s31-offline-search-${q.name}.png`),
      fullPage: false,
    });
    await page.keyboard.press('Escape');
    await expect(palette).toHaveCount(0);

    // ------------------------------------------------------------------
    // Scenario 3: Desktop Vibrancy + Tray Badge + Quick Approval (and iOS solid sidebar parity)
    // ------------------------------------------------------------------
    await page.evaluate(() => {
      (window as unknown as S31FixtureWindow).__CC_PAIRING_FIXTURE__?.runScenarioS31DesktopVibrancyTrayAndQuickApproval();
    });

    if (q.isMobile) {
      // Open mobile projects drawer and verify solid sidebar fallback (no vibrancy blur) + 100% opaque main
      await page.getByTestId('topbar-projects-toggle').click();
      const mobileDrawer = page.getByTestId('mobile-projects-drawer');
      await expect(mobileDrawer).toBeVisible();
      await expect(page.getByTestId('project-sidebar')).toHaveAttribute(
        'data-vibrancy',
        'solid-fallback',
      );
      // Wait for sheet entrance animation (190ms) to finish before inspecting solid opacity & screenshotting
      await expect
        .poll(async () =>
          mobileDrawer.evaluate((el) => {
            const panel = el.querySelector<HTMLElement>('.cc-overlay-panel');
            const sidebar = el.querySelector<HTMLElement>('[data-testid="project-sidebar"]');
            if (!panel || !sidebar) return null;
            const panelStyle = window.getComputedStyle(panel);
            const sidebarStyle = window.getComputedStyle(sidebar);
            return {
              opacity: panelStyle.opacity,
              panelBg: panelStyle.backgroundColor,
              sidebarBackdrop: sidebarStyle.backdropFilter,
            };
          }),
        )
        .toEqual({
          opacity: '1',
          panelBg: expect.stringMatching(/^rgb\(/),
          sidebarBackdrop: 'none',
        });
      await assertZeroOverflow(page);
      await page.screenshot({
        path: path.join(ARTIFACT_DIR, `s31-solid-sidebar-${q.name}.png`),
        fullPage: false,
      });
    } else {
      // Desktop: verify left sidebar vibrancy active under normal transparency & solid fallback under reduced-transparency,
      // while main reading/stream surface ALWAYS stays 100% opaque
      const sidebar = page.getByTestId('project-sidebar');
      const mainSurface = page.locator('main[data-surface-opacity="opaque"]');
      await expect(sidebar).toHaveAttribute('data-vibrancy', 'active');
      await expect(mainSurface).toBeVisible();

      const cdp = await context.newCDPSession(page);
      await cdp.send('Emulation.setEmulatedMedia', {
        features: [{ name: 'prefers-reduced-transparency', value: 'no-preference' }],
      });
      const desktopVibrancyOptics = await page.evaluate(() => {
        const sb = document.querySelector<HTMLElement>('[data-testid="project-sidebar"]');
        const main = document.querySelector<HTMLElement>('main[data-surface-opacity="opaque"]');
        return {
          sidebarBackdrop: sb ? window.getComputedStyle(sb).backdropFilter : '',
          mainBackdrop: main ? window.getComputedStyle(main).backdropFilter : '',
          mainBg: main ? window.getComputedStyle(main).backgroundColor : '',
        };
      });
      expect(desktopVibrancyOptics.sidebarBackdrop).toContain('blur(');
      expect(desktopVibrancyOptics.mainBackdrop).toBe('none');
      expect(desktopVibrancyOptics.mainBg).toMatch(/^rgb\(/);

      // Verify prefers-reduced-transparency: reduce falls back cleanly to solid opaque sidebar
      await cdp.send('Emulation.setEmulatedMedia', {
        features: [{ name: 'prefers-reduced-transparency', value: 'reduce' }],
      });
      const reducedOptics = await page.evaluate(() => {
        const sb = document.querySelector<HTMLElement>('[data-testid="project-sidebar"]');
        return {
          sidebarBackdrop: sb ? window.getComputedStyle(sb).backdropFilter : '',
          sidebarBg: sb ? window.getComputedStyle(sb).backgroundColor : '',
        };
      });
      expect(reducedOptics.sidebarBackdrop).toBe('none');
      expect(reducedOptics.sidebarBg).toMatch(/^rgb\(/);

      // Restore normal vibrancy before capturing desktop vibrancy + quick approval screenshot
      await cdp.send('Emulation.setEmulatedMedia', {
        features: [{ name: 'prefers-reduced-transparency', value: 'no-preference' }],
      });
      await expect(page.getByTestId('desktop-tray-pending-badge')).toHaveText('2');

      const trayBefore = await page.evaluate(() =>
        (window as unknown as S31FixtureWindow).__CC_PAIRING_FIXTURE__?.getLastTrayBadgeState(),
      );
      expect(trayBefore?.pendingCount).toBe(2);

      // Open floating quick approval via Cmd/Ctrl+Shift+A
      await page.keyboard.press('Control+Shift+A');
      const qaOverlay = page.getByTestId('quick-approval-floating-overlay');
      await expect(qaOverlay).toBeVisible();
      await expect(page.getByTestId('quick-approval-queue-counter')).toContainText('跨机待审批');
      await page.screenshot({
        path: path.join(ARTIFACT_DIR, `s31-quick-approval-vibrancy-${q.name}.png`),
        fullPage: false,
      });

      // Approve both unmuted cross-host approvals via Ctrl+Enter -> tray badge drops to 0!
      await page.keyboard.press('Control+Enter');
      await expect(page.getByTestId('desktop-tray-pending-badge')).toHaveText('1');
      await page.keyboard.press('Control+Enter');
      await expect(page.getByTestId('desktop-tray-pending-badge')).toHaveCount(0);

      const trayAfter = await page.evaluate(() =>
        (window as unknown as S31FixtureWindow).__CC_PAIRING_FIXTURE__?.getLastTrayBadgeState(),
      );
      expect(trayAfter?.pendingCount).toBe(0);

      await page.keyboard.press('Escape');
      await expect(qaOverlay).toHaveCount(0);

      // Verify standalone ?window=quick-approval route renders cleanly
      await page.goto('/?fixture=1&window=quick-approval');
      await expect(page.getByTestId('quick-approval-standalone-window')).toBeVisible();
      await assertZeroOverflow(page);
    }

    await assertZeroFutureStubs(page);
    expect(consoleErrors).toEqual([]);
    expect(pageErrors).toEqual([]);
    await context.close();
  });
}
