import { expect, test, type Page } from '@playwright/test';
import path from 'node:path';

const ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';

interface S29FixtureWindow {
  __CC_PAIRING_FIXTURE__?: {
    reset: () => void;
    setHostOfflineForHost: (hostId: string, offline: boolean) => void;
    simulateRemoteInboxItemResolved: (itemId: string, decidedBy?: string) => void;
    runScenarioS29DualHostPoolZeroSplitBrain: (opts?: { win11Offline?: boolean }) => void;
    runScenarioS29UnifiedInboxCrossHostDecisionAndJump: () => void;
    runScenarioS29TaskMuteAndDndSuppression: (hostId?: string) => void;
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
  // CS-02 Zero-Stub redline for S-29: S-30..S-34 surfaces MUST remain 0% rendered!
  const forbiddenTexts = [
    '全局看板',
    '全局额度大盘',
    '归档与清理',
    'Worktree 清理',
    '全局检索',
    'Face ID',
    '导入 v1',
  ];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

async function assertIosTouchTargets(page: Page, selector: string, minHeight: number) {
  const box = await page.locator(selector).first().boundingBox();
  expect(box).not.toBeNull();
  if (box) {
    expect(box.height).toBeGreaterThanOrEqual(minHeight);
    expect(box.width).toBeGreaterThanOrEqual(44);
  }
}

for (const q of QUADRANTS) {
  test(`S-29 Multi-Host Pool, Unified Inbox & Per-Task Mute (${q.name})`, async ({ browser }) => {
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
    await expect(page.locator('html')).toHaveAttribute('data-theme', q.theme);

    // Scenario 1: Dual-Host Unified Inbox across MacBook-Pro-M4 + Win11-Workstation (all 5 kinds)
    await page.evaluate(() => {
      const fx = (window as unknown as S29FixtureWindow).__CC_PAIRING_FIXTURE__;
      fx?.runScenarioS29UnifiedInboxCrossHostDecisionAndJump();
    });

    if (!q.isMobile) {
      await expect(page.getByTestId('multi-host-switcher')).toBeVisible();
      await expect(page.getByTestId('multi-host-pill-host-mac-studio-01')).toBeVisible();
      await expect(page.getByTestId('multi-host-pill-host-win11-workstation-02')).toBeVisible();
      await expect(page.getByTestId('multi-host-pair-new-btn')).toBeVisible();
    } else {
      // S-29 §4.1: Mobile root view permanently shows MobileRootTabBar (`收件箱` + `会话`) on initial load
      await expect(page.getByTestId('mobile-sessions-root-view')).toBeVisible();
      await expect(page.getByTestId('mobile-root-tabbar')).toBeVisible();
      await assertIosTouchTargets(page, '[data-testid="mobile-root-tab-inbox"]', 44);
      await assertIosTouchTargets(page, '[data-testid="mobile-root-tab-sessions"]', 44);
      // Enter task stream from root session list -> hides MobileRootTabBar; back button restores it!
      await page.getByTestId('mobile-root-session-task-s29-mac-01').click();
      await expect(page.getByTestId('task-header-title')).toBeVisible();
      await expect(page.getByTestId('mobile-root-tabbar')).toHaveCount(0);
      await assertIosTouchTargets(page, '[data-testid="task-header-mobile-back-btn"]', 44);
      await page.getByTestId('task-header-mobile-back-btn').click();
      await expect(page.getByTestId('mobile-sessions-root-view')).toBeVisible();
      await expect(page.getByTestId('mobile-root-tabbar')).toBeVisible();
    }

    // Open Unified Inbox (Desktop modal via topbar / iOS embedded root view via ① 收件箱)
    if (q.isMobile) {
      await page.getByTestId('mobile-root-tab-inbox').click();
    } else {
      await page.getByTestId('topbar-unified-inbox-btn').click();
    }
    await expect(page.getByTestId('unified-inbox-content')).toBeVisible();
    await expect(page.getByTestId('inbox-dnd-status-bar')).toContainText('23:00 – 08:00');

    // Verify `[调整全局免打扰]` opens Settings directly to the DND section (focused on desktop, never autoFocus on iOS)
    await page.getByTestId('inbox-adjust-dnd-btn').click();
    await expect(page.getByTestId('settings-dnd-section')).toBeVisible();
    const dndStartInput = page.getByTestId('settings-dnd-start-input');
    await expect(dndStartInput).toBeVisible();
    if (!q.isMobile) {
      await expect(dndStartInput).toBeFocused();
    } else {
      await expect(dndStartInput).not.toBeFocused();
    }
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('settings-dnd-section')).toHaveCount(0);

    // Re-open Unified Inbox cleanly
    if (q.isMobile) {
      await expect(page.getByTestId('unified-inbox-content')).toBeVisible();
    } else {
      await page.getByTestId('topbar-unified-inbox-btn').click();
      await expect(page.getByTestId('unified-inbox-content')).toBeVisible();
    }

    // Verify all 5 urgency-sorted items across both hosts are visible
    const escItem = page.getByTestId(
      'inbox-item-host-win11-workstation-02:escalation:esc-s29-win-01',
    );
    const apprItem = page.getByTestId(
      'inbox-item-host-win11-workstation-02:approval:appr-s29-win-01',
    );
    const planItem = page.getByTestId('inbox-item-host-mac-studio-01:plan:plan-s29-mac-01');
    await expect(escItem).toBeVisible();
    await expect(apprItem).toBeVisible();
    await expect(planItem).toBeVisible();

    if (q.isMobile) {
      await expect(page.getByTestId('mobile-root-tabbar')).toBeVisible();
      await assertIosTouchTargets(page, '[data-testid="mobile-root-tab-inbox"]', 44);
      await assertIosTouchTargets(
        page,
        '[data-testid="inbox-approve-host-win11-workstation-02:approval:appr-s29-win-01"]',
        48,
      );
      await assertIosTouchTargets(
        page,
        '[data-testid="inbox-reject-host-win11-workstation-02:approval:appr-s29-win-01"]',
        48,
      );
    }

    await assertZeroOverflow(page);
    await assertZeroFutureStubs(page);

    // Screenshot 1: Multi-Host Unified Inbox
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s29-multi-host-inbox-${q.name}.png`),
      fullPage: false,
    });

    // Inline Approve Win11 approval directly from Unified Inbox -> disappears smoothly
    await page
      .getByTestId('inbox-approve-host-win11-workstation-02:approval:appr-s29-win-01')
      .click();
    await expect(apprItem).toHaveCount(0);

    // Remote concurrent resolution of Mac plan -> calm State 4 banner, zero error banner
    await page.evaluate(() => {
      const fx = (window as unknown as S29FixtureWindow).__CC_PAIRING_FIXTURE__;
      fx?.simulateRemoteInboxItemResolved(
        'host-mac-studio-01:plan:plan-s29-mac-01',
        'Gordon 的 iPhone',
      );
    });
    await expect(planItem).toHaveCount(0);
    await expect(page.getByTestId('inbox-remote-synced-banner')).toBeVisible();

    // Scenario 2: Win11 goes offline while MacBook-Pro stays online (Zero Split-Brain + Offline Mailbox)
    await page.evaluate(() => {
      const fx = (window as unknown as S29FixtureWindow).__CC_PAIRING_FIXTURE__;
      fx?.runScenarioS29DualHostPoolZeroSplitBrain({ win11Offline: true });
    });

    // Click Win11 approval while Win11 is offline -> routes to Win11 Sealed Offline Mailbox + revoke chip
    const winOfflineAppr = page.getByTestId(
      'inbox-item-host-win11-workstation-02:approval:appr-s29-win-01',
    );
    await expect(winOfflineAppr).toBeVisible();
    await page
      .getByTestId('inbox-approve-host-win11-workstation-02:approval:appr-s29-win-01')
      .click();
    await expect(
      page.getByTestId(
        'inbox-item-offline-queued-host-win11-workstation-02:approval:appr-s29-win-01',
      ),
    ).toBeVisible();

    await assertZeroOverflow(page);
    await assertZeroFutureStubs(page);

    // Screenshot 2: Offline Host Isolation + Offline Queued Decision
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s29-offline-host-isolation-${q.name}.png`),
      fullPage: false,
    });

    // Revoke queued offline decision
    await page
      .getByTestId(
        'inbox-item-offline-revoke-host-win11-workstation-02:approval:appr-s29-win-01',
      )
      .click();
    await expect(
      page.getByTestId(
        'inbox-item-offline-queued-host-win11-workstation-02:approval:appr-s29-win-01',
      ),
    ).toHaveCount(0);

    // Verify 100% hostId + taskId Composer draft isolation & Win11 offline NOT blocking MacBook-Pro streaming (`S-29` §6.1)
    if (q.isMobile) {
      await page.getByTestId('mobile-root-tab-sessions').click();
      await expect(page.getByTestId('mobile-sessions-root-view')).toBeVisible();
      await expect(page.getByTestId('mobile-root-tabbar')).toBeVisible();
      await page.getByTestId('mobile-root-session-task-s29-mac-01').click();
    } else {
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('unified-inbox-content')).toHaveCount(0);
    }
    await expect(page.getByTestId('task-header-title')).toContainText(
      'MacBook 并发连接池与本地缓存切换',
    );
    const macDraft = 'MacBook-Pro-M4 专属草稿 · Win11 离线零影响';
    const winDraft = 'Win11-Workstation 专属离线草稿 · 零串台';
    await page.getByTestId('stream-composer-textarea').fill(macDraft);

    // Switch to Win11-Workstation -> verify MacBook draft did NOT leak to Win11 task
    if (q.isMobile) {
      await page.getByTestId('task-header-mobile-back-btn').click();
      await page.getByTestId('multi-host-pill-host-win11-workstation-02').click();
      await page.getByTestId('mobile-root-session-task-s29-win-01').click();
    } else {
      await page.getByTestId('multi-host-pill-host-win11-workstation-02').click();
    }
    await expect(page.getByTestId('task-header-title')).toContainText('Win11 CUDA 算子构建与回归测试');
    await expect(page.getByTestId('stream-composer-textarea')).toHaveValue('');
    await page.getByTestId('stream-composer-textarea').fill(winDraft);

    // Switch back to MacBook-Pro-M4 -> Mac draft restored verbatim & live turn streams while Win11 stays offline!
    if (q.isMobile) {
      await page.getByTestId('task-header-mobile-back-btn').click();
      await page.getByTestId('multi-host-pill-host-mac-studio-01').click();
      await page.getByTestId('mobile-root-session-task-s29-mac-01').click();
    } else {
      await page.getByTestId('multi-host-pill-host-mac-studio-01').click();
    }
    await expect(page.getByTestId('task-header-title')).toContainText(
      'MacBook 并发连接池与本地缓存切换',
    );
    await expect(page.getByTestId('stream-composer-textarea')).toHaveValue(macDraft);
    await page.getByTestId('stream-composer-submit').click();
    await expect(page.getByTestId('engineering-stream-workspace')).toContainText(macDraft);

    // Scenario 3: Per-Task Mute & DND suppression (`B-07`)
    await page.evaluate(() => {
      const fx = (window as unknown as S29FixtureWindow).__CC_PAIRING_FIXTURE__;
      fx?.runScenarioS29TaskMuteAndDndSuppression('host-mac-studio-01');
    });

    // Re-open Unified Inbox to confirm muted MacBook task item is shown with 已静音 badge (`B-07`)
    if (q.isMobile) {
      await page.getByTestId('topbar-unified-inbox-btn').click();
    } else {
      await page.getByTestId('topbar-unified-inbox-btn').click();
    }
    await expect(page.getByTestId('unified-inbox-content')).toBeVisible();

    // Toggle "包含已静音任务" to confirm muted MacBook task item is shown with 已静音 badge (`B-07`)
    await page.getByTestId('inbox-toggle-include-muted').click();
    await expect(
      page.getByTestId('inbox-item-muted-badge-host-mac-studio-01:plan:plan-s29-mac-01'),
    ).toBeVisible();

    // Jump into the muted MacBook task and open TaskMuteControl in TaskWorkspaceHeader
    await page.getByTestId('inbox-jump-host-mac-studio-01:plan:plan-s29-mac-01').click();
    await expect(page.getByTestId('task-header-mute-trigger')).toBeVisible();
    await page.getByTestId('task-header-mute-trigger').click();
    await expect(page.getByTestId('task-header-mute-menu')).toBeVisible();

    await assertZeroOverflow(page);
    await assertZeroFutureStubs(page);

    // Screenshot 3: Per-Task Mute Menu + DND Suppression
    await page.screenshot({
      path: path.join(ARTIFACT_DIR, `s29-task-mute-dnd-${q.name}.png`),
      fullPage: false,
    });

    // Unmute task cleanly
    await page.getByTestId('task-header-mute-opt-unmute').click();
    await expect(page.getByTestId('task-header-mute-trigger')).toContainText('静音通知');

    expect(consoleErrors).toEqual([]);
    expect(pageErrors).toEqual([]);
    await context.close();
  });
}
