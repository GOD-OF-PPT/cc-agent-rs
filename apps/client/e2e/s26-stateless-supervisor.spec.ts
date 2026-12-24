import fs from 'node:fs';
import path from 'node:path';
import { expect, test, type Page } from '@playwright/test';

const SCREENSHOT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';

interface Quadrant {
  name: string;
  fileSlug: string;
  theme: 'dark' | 'light';
  viewport: { width: number; height: number };
  isMobile: boolean;
  hasTouch: boolean;
}

const QUADRANTS: Quadrant[] = [
  {
    name: 'Desktop 1440x900 Dark',
    fileSlug: 'desktop-dark',
    theme: 'dark',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
  },
  {
    name: 'Desktop 1440x900 Light',
    fileSlug: 'desktop-light',
    theme: 'light',
    viewport: { width: 1440, height: 900 },
    isMobile: false,
    hasTouch: false,
  },
  {
    name: 'iOS 390x844 Dark',
    fileSlug: 'ios-dark',
    theme: 'dark',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  },
  {
    name: 'iOS 390x844 Light',
    fileSlug: 'ios-light',
    theme: 'light',
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  },
];

interface S26FixtureApi {
  seedPairedState: () => void;
  resetProjectsForHost: () => void;
  setTaskCreateLatencyMs: (ms: number) => void;
  setSupervisorTriggerLatencyMs: (ms: number) => void;
  setFailNextSupervisorTrigger: (code: string | null) => void;
  setEscalationResolveLatencyMs: (ms: number) => void;
  setFailNextEscalationResolve: (code: string | null) => void;
  seedVirtualHostFs: (
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
  ) => void;
  runScenarioTierSwitchAndOfflineVps: (step: 'tier0' | 'vps_stopped_on_tier0') => void;
  runScenarioS26ThreeTriggersAndQuotaThrottle: (
    taskId?: string,
    hostId?: string,
    opts?: { noteCount?: number; sharedQuotaThrottled?: boolean },
  ) => void;
  runScenarioS26SingleFlightCoalesceAndStallEscalation: (
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollableTurns?: boolean; escalationId?: string; coalescedPending?: number },
  ) => void;
  runScenarioS26EmitNormalNote: (note: string, taskId?: string, hostId?: string) => void;
  runScenarioS26RemoteResolveEscalation: (
    escalationId?: string,
    opts?: { pauseTask?: boolean },
    taskId?: string,
    hostId?: string,
  ) => void;
}

async function assertZeroOverflow(page: Page) {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(hasOverflow).toBe(false);
}

async function assertZeroFutureStubs(page: Page) {
  // CS-02 Zero-Stub redline for S-26:
  // S-27 Design tab, S-28 Cron panel, and M4 Multi-Host Kanban / Inbox MUST be 0% rendered!
  const forbiddenTexts = [
    '设计稿',
    '定时自动化',
    '全局看板',
    '全局额度大盘',
  ];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

async function ensureProjectsVisible(page: Page, isMobile: boolean) {
  if (isMobile) {
    const drawer = page.getByTestId('mobile-projects-drawer');
    if (!(await drawer.isVisible())) {
      await page.getByTestId('topbar-projects-toggle').click();
      await expect(drawer).toBeVisible();
    }
  } else {
    await expect(page.getByTestId('project-sidebar')).toBeVisible();
  }
}

async function closeProjectsIfMobile(page: Page, isMobile: boolean) {
  if (isMobile) {
    const drawer = page.getByTestId('mobile-projects-drawer');
    if (await drawer.isVisible()) {
      await page.keyboard.press('Escape');
      await expect(drawer).toBeHidden();
    }
  }
}

async function openTeamTab(page: Page, isMobile: boolean) {
  if (isMobile) {
    await page.getByTestId('mobile-pane-tab-team').click();
  } else {
    await page.getByTestId('inspector-tab-team').click();
  }
  await expect(page.getByTestId('team-topology-panel')).toBeVisible();
}

async function openStreamTabIfMobile(page: Page, isMobile: boolean) {
  if (isMobile) {
    await page.getByTestId('mobile-pane-tab-stream').click();
    await expect(page.getByTestId('engineering-stream-workspace')).toBeVisible();
  }
}

async function bootstrapS26TeamTask(page: Page, q: Quadrant): Promise<string> {
  await page.addInitScript((theme: string) => {
    window.localStorage.clear();
    window.localStorage.setItem('cc-agent-theme', theme);
    window.localStorage.setItem('cc-agent-theme-pref', theme);
  }, q.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: S26FixtureApi;
      __CC_STREAM_FIXTURE__?: unknown;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });

  await page.evaluate(() => {
    const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S26FixtureApi }).__CC_PAIRING_FIXTURE__;
    api.seedPairedState();
    api.resetProjectsForHost();
    api.setTaskCreateLatencyMs(10);
    api.setSupervisorTriggerLatencyMs(20);
    api.setEscalationResolveLatencyMs(20);
    api.seedVirtualHostFs([
      {
        path: '/Users/gordon/workspace/cc-agent-rs',
        exists: true,
        isGitRepo: true,
        branch: 'main',
      },
    ]);
    api.runScenarioTierSwitchAndOfflineVps('vps_stopped_on_tier0');
  });

  // Register a repo & create a 5-role team task
  await expect(page.getByTestId('topbar-projects-toggle')).toBeVisible();
  await ensureProjectsVisible(page, q.isMobile);
  await page.getByTestId('sidebar-add-project-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeVisible();
  if (q.isMobile) {
    await page.getByTestId('project-add-tab-local').click();
  }
  await page.getByTestId('project-local-path-input').fill('/Users/gordon/workspace/cc-agent-rs');
  await expect(page.getByTestId('project-preflight-git-ready')).toBeVisible();
  await page.getByTestId('project-register-submit-btn').click();
  await expect(page.getByTestId('add-project-overlay')).toBeHidden();

  await ensureProjectsVisible(page, q.isMobile);
  await page.locator('[data-testid^="project-new-task-"]').first().click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-title-input').fill('S-26 无状态只读监督巡检');
  await page.getByTestId('create-task-team-template-select').selectOption('builtin-flagship-5-role');
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await closeProjectsIfMobile(page, q.isMobile);

  await expect(page.getByTestId('engineering-stream-workspace')).toBeVisible();
  const taskId = await page.evaluate(() => {
    const item = document.querySelector('[data-testid^="task-tree-item-"]');
    const tid = item?.getAttribute('data-testid') ?? '';
    return tid.replace('task-tree-item-', '');
  });
  return taskId;
}

for (const q of QUADRANTS) {
  test.describe(`S-26 Stateless Supervisor (${q.name})`, () => {
    test.use({
      viewport: q.viewport,
      deviceScaleFactor: 2,
      isMobile: q.isMobile,
      hasTouch: q.hasTouch,
    });

    test(`3-trigger status, 45m/Low quota guard, Single-Flight coalescing, top escalation banner steer/pause/dismiss & draft safety — ${q.name}`, async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => pageErrors.push(err.message));

      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      const taskId = await bootstrapS26TeamTask(page, q);

      // 1) Scenario 1: Idle 0 resident processes, Shared Quota Guard 45m/Low badge, countdowns & manual wakeup
      await page.evaluate((tid: string) => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S26FixtureApi }).__CC_PAIRING_FIXTURE__;
        api.runScenarioS26ThreeTriggersAndQuotaThrottle(tid || undefined, undefined, {
          noteCount: 3,
          sharedQuotaThrottled: true,
        });
      }, taskId);

      await openTeamTab(page, q.isMobile);
      await expect(page.getByTestId('supervisor-section')).toBeVisible();
      await expect(page.getByTestId('supervisor-process-state-badge')).toContainText(
        '空闲 · 0 驻留进程',
      );
      await expect(page.getByTestId('supervisor-quota-throttle-badge')).toContainText(
        '共享额度保护 · 已自动降频至 45m / Low',
      );
      await expect(page.getByTestId('supervisor-watermark-summary')).toContainText('事件 #142');
      await expect(page.getByTestId('supervisor-periodic-countdown')).toBeVisible();
      await expect(page.getByTestId('supervisor-stall-countdown')).toBeVisible();
      await expect(page.getByTestId('supervisor-notes-list')).toBeVisible();

      // Trigger manual wakeup -> verifies clean cycle back to idle 0 resident processes
      await page.getByTestId('supervisor-trigger-now-btn').click();
      await expect(page.getByTestId('supervisor-process-state-badge')).toContainText(
        '空闲 · 0 驻留进程',
      );
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      // Capture Screenshot 1: Right-pane / Mobile Team tab Stateless Supervisor telemetry & notes
      await page.getByTestId('supervisor-section').evaluate((el) => {
        el.scrollIntoView({ block: 'start' });
      });
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s26-supervisor-panel-${q.fileSlug}.png`),
      });

      // 2) Scenario 2 + 3: Scrollable timeline + Single-Flight coalescing + 20m Stall Escalation Banner
      await openStreamTabIfMobile(page, q.isMobile);

      // Write an unsent user draft into Composer BEFORE adopting supervisor suggestion (`CS-07`)
      const draftSentinel = '保留草稿：完成 S-26 回归后继续检查 S-27 规格卡';
      const textarea = page.getByTestId('stream-composer-textarea');
      await textarea.fill(draftSentinel);

      await page.evaluate((tid: string) => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S26FixtureApi }).__CC_PAIRING_FIXTURE__;
        api.runScenarioS26SingleFlightCoalesceAndStallEscalation(tid || undefined, undefined, {
          seedScrollableTurns: true,
          escalationId: 'esc-s26-stall-1',
          coalescedPending: 2,
        });
      }, taskId);

      // Verify sticky top `--z-hud` SupervisorEscalationBanner & CS-05 never-collapse escalated pill
      await expect(page.getByTestId('supervisor-escalation-banner')).toBeVisible();
      const bannerBox = await page.getByTestId('supervisor-escalation-banner').boundingBox();
      expect(bannerBox).not.toBeNull();
      expect(bannerBox!.height).toBeGreaterThanOrEqual(120);
      await expect(page.getByTestId('supervisor-escalation-summary')).toContainText(
        '监督者升级告警（20 分钟无进展）：检测到构建持续卡在依赖锁',
      );
      await expect(page.getByTestId('supervisor-escalation-suggestion')).toContainText(
        '清理 Cargo 锁文件并切换备用执行器继续编译',
      );

      // Verify left-rail task row escalation badge (desktop immediately visible; mobile in drawer)
      if (!q.isMobile) {
        await expect(
          page.locator('[data-testid^="task-escalation-badge-"]').first(),
        ).toContainText('升级告警');
      }

      // Verify mobile touch targets >= 44x44px (primary CTA >= 48px height on iOS)
      if (q.isMobile) {
        const primaryBox = await page
          .getByTestId('supervisor-escalation-adopt-steer-btn')
          .boundingBox();
        expect(primaryBox).not.toBeNull();
        expect(primaryBox!.height).toBeGreaterThanOrEqual(48);
        const pauseBox = await page
          .getByTestId('supervisor-escalation-pause-task-btn')
          .boundingBox();
        expect(pauseBox).not.toBeNull();
        expect(pauseBox!.height).toBeGreaterThanOrEqual(44);
      }

      // Escape key inside escalation banner MUST NOT dismiss it (`S-26` §4.1)
      await page.getByTestId('supervisor-escalation-adopt-steer-btn').focus();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('supervisor-escalation-banner')).toBeVisible();

      // Verify upward scroll >= 32px is NOT yanked when new SupervisorNoted arrives (`S-26` §二 Row 4)
      const viewport = page.getByTestId('stream-vlist-viewport');
      await viewport.evaluate((el) => {
        el.scrollTop = 0;
        el.dispatchEvent(new Event('scroll'));
      });
      await page.waitForTimeout(80);
      const scrollTopBefore = await viewport.evaluate((el) => el.scrollTop);
      await page.evaluate((tid: string) => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S26FixtureApi }).__CC_PAIRING_FIXTURE__;
        api.runScenarioS26EmitNormalNote(
          '上滚阅读期间到达的新巡检摘要：不应强拽视口回底，点击展开标记 userToggled。',
          tid || undefined,
        );
      }, taskId);
      await page.waitForTimeout(80);
      const scrollTopAfter = await viewport.evaluate((el) => el.scrollTop);
      expect(Math.abs(scrollTopAfter - scrollTopBefore)).toBeLessThanOrEqual(4);

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      // Capture Screenshot 2: Sticky top SupervisorEscalationBanner + Left-Rail Escalation Badge + Unsent Draft
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s26-escalation-banner-${q.fileSlug}.png`),
      });

      // Click `[采纳建议注入引导]` -> banner dismisses cleanly AND unsent Composer draft stays 100% intact!
      await page.getByTestId('supervisor-escalation-adopt-steer-btn').click();
      await expect(page.getByTestId('supervisor-escalation-banner')).toBeHidden();
      await expect(textarea).toHaveValue(draftSentinel);

      // Verify dual-device remote pause resolution smoothly dismisses a 2nd escalation with zero error
      await page.evaluate((tid: string) => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S26FixtureApi }).__CC_PAIRING_FIXTURE__;
        api.runScenarioS26SingleFlightCoalesceAndStallEscalation(tid || undefined, undefined, {
          seedScrollableTurns: false,
          escalationId: 'esc-s26-race-2',
          coalescedPending: 0,
        });
      }, taskId);
      await expect(page.getByTestId('supervisor-escalation-banner')).toBeVisible();

      await page.evaluate((tid: string) => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S26FixtureApi }).__CC_PAIRING_FIXTURE__;
        api.runScenarioS26RemoteResolveEscalation(
          'esc-s26-race-2',
          { pauseTask: true },
          tid || undefined,
        );
      }, taskId);
      await expect(page.getByTestId('supervisor-escalation-banner')).toBeHidden();
      await expect(textarea).toHaveValue(draftSentinel);

      // Scroll down to verify normal SupervisorNoted capsule `userToggled = true` & escalated pill never-collapse
      await viewport.evaluate((el) => {
        el.scrollTop = el.scrollHeight;
        el.dispatchEvent(new Event('scroll'));
      });
      const normalToggle = page.locator('[data-testid^="supervisor-note-toggle-"]').last();
      await expect(normalToggle).toBeVisible();
      await normalToggle.click();
      const parentNormalPill = page
        .locator('[data-testid^="supervisor-note-pill-"][data-escalated="false"]')
        .last();
      await expect(parentNormalPill).toHaveAttribute('data-expanded', 'true');
      await expect(parentNormalPill).toHaveAttribute('data-user-toggled', 'true');

      // Escalated pill stays expanded (`CS-05`)
      const escalatedPill = page
        .locator('[data-testid^="supervisor-note-pill-"][data-escalated="true"]')
        .last();
      await expect(escalatedPill).toHaveAttribute('data-expanded', 'true');

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      expect(consoleErrors).toEqual([]);
      expect(pageErrors).toEqual([]);
    });
  });
}
