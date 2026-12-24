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

interface S25FixtureApi {
  seedPairedState: () => void;
  resetProjectsForHost: () => void;
  setTaskCreateLatencyMs: (ms: number) => void;
  setTeamTemplateLatencyMs: (ms: number) => void;
  setAgentsMdDecisionLatencyMs: (ms: number) => void;
  setFailNextAgentsMdDecision: (code: string | null) => void;
  seedVirtualHostFs: (
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
  ) => void;
  runScenarioTierSwitchAndOfflineVps: (step: 'tier0' | 'vps_stopped_on_tier0') => void;
  runScenarioS25FiveRoleDispatchAndLease: (
    taskId?: string,
    hostId?: string,
    opts?: { subtaskCount?: number },
  ) => void;
  runScenarioS25ProposeAgentsMdSync: (
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollablePrecedingTurns?: boolean; proposalId?: string },
  ) => void;
  runScenarioS25RemoteIphoneApproveAgentsMd: (
    proposalId?: string,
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
  // CS-02 Zero-Stub redline for S-25:
  // S-26 supervisor 3-trigger countdown / escalate_to_user, S-27 Design tab,
  // S-28 Cron panel, and M4 Multi-Host Kanban MUST be 0% rendered!
  const forbiddenTexts = [
    '设计稿',
    '定时自动化',
    '全局看板',
    '全局额度大盘',
    '自动监督倒计时',
    '升级人工介入',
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

async function bootstrapWorkspace(page: Page, q: Quadrant) {
  await page.addInitScript((theme: string) => {
    window.localStorage.clear();
    window.localStorage.setItem('cc-agent-theme', theme);
    window.localStorage.setItem('cc-agent-theme-pref', theme);
  }, q.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: unknown;
      __CC_STREAM_FIXTURE__?: unknown;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });
  await page.evaluate(() => {
    const w = window as unknown as { __CC_PAIRING_FIXTURE__: S25FixtureApi };
    w.__CC_PAIRING_FIXTURE__.seedPairedState();
    w.__CC_PAIRING_FIXTURE__.resetProjectsForHost();
    w.__CC_PAIRING_FIXTURE__.setTaskCreateLatencyMs(10);
    w.__CC_PAIRING_FIXTURE__.setTeamTemplateLatencyMs(10);
    w.__CC_PAIRING_FIXTURE__.setAgentsMdDecisionLatencyMs(15);
    w.__CC_PAIRING_FIXTURE__.seedVirtualHostFs([
      { path: '/Users/gordon/workspace/cc-agent-rs', exists: true, isGitRepo: true, branch: 'main' },
    ]);
    w.__CC_PAIRING_FIXTURE__.runScenarioTierSwitchAndOfflineVps('vps_stopped_on_tier0');
  });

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
  await closeProjectsIfMobile(page, q.isMobile);
}

for (const q of QUADRANTS) {
  test.describe(`S-25 Five-Role Team Dispatch (${q.name})`, () => {
    test.use({
      viewport: q.viewport,
      deviceScaleFactor: 2,
      isMobile: q.isMobile,
      hasTouch: q.hasTouch,
    });

    test(`Team templates settings, 5-role topology & AGENTS.md Diff confirmation card (${q.name})`, async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => pageErrors.push(String(err)));

      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await bootstrapWorkspace(page, q);

      // 1. Open Host Doctor & Settings -> Team Templates tab
      await page.getByTestId('topbar-doctor-settings-btn').click();
      await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
      await page.getByTestId('settings-tab-team-templates').click();
      await expect(page.getByTestId('team-templates-settings-pane')).toBeVisible();

      // Built-in template delete is guarded/disabled
      await expect(
        page.getByTestId('team-template-delete-builtin-flagship-5-role'),
      ).toBeDisabled();

      // Duplicate built-in into a custom template & inspect Reviewer/Supervisor forced read-only locks
      await page.getByTestId('team-template-duplicate-builtin-flagship-5-role').click();
      await expect(page.getByTestId('team-template-editor')).toBeVisible();
      await expect(page.getByTestId('team-role-readonly-badge-reviewer')).toHaveText('强制只读');
      await expect(page.getByTestId('team-role-readonly-badge-supervisor')).toHaveText('强制只读');
      await expect(page.getByTestId('team-role-perm-locked-reviewer')).toBeDisabled();

      await page
        .getByTestId('team-template-name-input')
        .fill('S25 异构多角色协同模板');
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);

      // Save custom template and verify list renders both builtin & custom templates
      await page.getByTestId('team-template-save-btn').click();
      await expect(page.getByTestId('team-template-editor')).toBeHidden();
      await expect(page.getByTestId('team-templates-list')).toContainText(
        'S25 异构多角色协同模板',
      );
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s25-team-templates-settings-${q.fileSlug}.png`),
      });

      // Close settings overlay
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('doctor-settings-overlay')).toBeHidden();

      // 2. Create a new team task selecting the newly created 5-role Team Template
      await ensureProjectsVisible(page, q.isMobile);
      await page.locator('[data-testid^="project-new-task-"]').first().click();
      await expect(page.getByTestId('create-task-overlay')).toBeVisible();
      await page.getByTestId('create-task-title-input').fill('S25 多角色协同验证任务');
      const tplSelect = page.getByTestId('create-task-team-template-select');
      const customOptVal = await tplSelect.evaluate((el) => {
        const select = el as HTMLSelectElement;
        const found = Array.from(select.options).find((o) =>
          o.textContent?.includes('S25 异构多角色协同模板'),
        );
        return found?.value ?? '';
      });
      expect(customOptVal).toBeTruthy();
      await tplSelect.selectOption(customOptVal);
      await expect(page.getByTestId('create-task-team-template-preview')).toBeVisible();
      await page.getByTestId('create-task-submit-btn').click();
      await expect(page.getByTestId('create-task-overlay')).toBeHidden();
      await closeProjectsIfMobile(page, q.isMobile);

      // Trigger deterministic S-25 5-role dispatch + WaitingWriteLease + review.md fixture state
      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S25FixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS25FiveRoleDispatchAndLease();
      });

      // Switch to Team & Supervision tab (Desktop right-pane tab / iOS mobile segmented tab)
      if (q.isMobile) {
        const mobileTeamTab = page.getByTestId('mobile-pane-tab-team');
        await expect(mobileTeamTab).toBeVisible();
        const tabBox = await mobileTeamTab.boundingBox();
        expect(tabBox).not.toBeNull();
        expect(tabBox!.height).toBeGreaterThanOrEqual(44);
        await mobileTeamTab.click();
      } else {
        await page.getByTestId('inspector-tab-team').click();
      }

      await expect(page.getByTestId('team-topology-panel')).toBeVisible();
      await expect(page.getByTestId('team-role-card-orchestrator')).toContainText(
        '空闲 · 0 驻留进程',
      );
      await expect(page.getByTestId('team-role-card-reviewer')).toContainText('强制只读');
      await expect(page.getByTestId('team-subtask-row-sub-s25-step-3')).toContainText(
        '等待写租约（队列第 2 位）',
      );
      await expect(page.getByTestId('team-subtask-rework-sub-s25-step-2')).toContainText(
        '已打回返工 1 次',
      );

      // Expand .agents/task/review.md redacted conclusion
      await page.getByTestId('team-review-toggle-btn').click();
      await expect(page.getByTestId('team-review-markdown')).toContainText('[REDACTED]');
      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s25-team-topology-and-review-${q.fileSlug}.png`),
      });

      // 3. Propose AGENTS.md Unified Diff card with scrollable history -> verify floating --z-hud
      // StickyAgentsMdBanner when scrolled away, jump CTA back to card, CS-06 button geometry
      // (Reject LEFT, Approve RIGHT >= 48px), baseline conflict recovery, and approval convergence!
      if (q.isMobile) {
        await page.getByTestId('mobile-pane-tab-stream').click();
      }
      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S25FixtureApi };
        w.__CC_PAIRING_FIXTURE__.runScenarioS25ProposeAgentsMdSync(undefined, undefined, {
          seedScrollablePrecedingTurns: true,
          proposalId: 'amd-s25-v1',
        });
      });

      const amdCard = page.getByTestId('agents-md-card-amd-s25-v1');
      await expect(amdCard).toBeVisible();

      // Scroll stream viewport to top so the pending AGENTS.md card moves out of view -> StickyAgentsMdBanner MUST float visibly in-viewport
      const streamViewport = page.getByTestId('stream-vlist-viewport');
      await streamViewport.evaluate((el) => {
        el.scrollTop = 0;
        el.dispatchEvent(new Event('scroll'));
      });
      const stickyAmdBanner = page.getByTestId('sticky-agents-md-banner');
      await expect(stickyAmdBanner).toBeVisible();
      const stickyBox = await stickyAmdBanner.boundingBox();
      expect(stickyBox).not.toBeNull();
      expect(stickyBox!.y).toBeGreaterThanOrEqual(0);
      expect(stickyBox!.y + stickyBox!.height).toBeLessThanOrEqual(q.viewport.height);

      // Jump back to pending AGENTS.md card via sticky banner CTA
      await page.getByTestId('sticky-agents-md-jump-btn').click();
      await expect(amdCard).toBeVisible();
      await expect(page.getByTestId('agents-md-diff-amd-s25-v1')).toContainText(
        'Enforce single-worktree 1 ExclusiveWriter + N SharedReader lease discipline.',
      );

      const rejectBtn = page.getByTestId('agents-md-reject-amd-s25-v1');
      const approveBtn = page.getByTestId('agents-md-approve-amd-s25-v1');
      const rejectBox = await rejectBtn.boundingBox();
      const approveBox = await approveBtn.boundingBox();
      expect(rejectBox).not.toBeNull();
      expect(approveBox).not.toBeNull();
      // CS-06: Reject LEFT, Approve RIGHT, >= 48px height
      expect(rejectBox!.x).toBeLessThan(approveBox!.x);
      expect(rejectBox!.height).toBeGreaterThanOrEqual(48);
      expect(approveBox!.height).toBeGreaterThanOrEqual(48);

      await assertZeroOverflow(page);
      await assertZeroFutureStubs(page);
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s25-agents-md-diff-card-${q.fileSlug}.png`),
      });

      // Trigger AGENTS_MD_BASELINE_CONFLICT -> stacked ErrorBanner, card stays pending
      await page.evaluate(() => {
        const w = window as unknown as { __CC_PAIRING_FIXTURE__: S25FixtureApi };
        w.__CC_PAIRING_FIXTURE__.setFailNextAgentsMdDecision('AGENTS_MD_BASELINE_CONFLICT');
      });
      await approveBtn.click();
      await expect(page.getByTestId('agents-md-error-amd-s25-v1')).toContainText(
        '仓库根 AGENTS.md 在审批期间已被修改',
      );

      // Clear fault and approve -> smooth resolved summary
      await approveBtn.click();
      await expect(page.getByTestId('agents-md-resolved-copy-amd-s25-v1')).toContainText(
        '已由 桌面端 批准写入 AGENTS.md',
      );
      await expect(page.getByTestId('agents-md-error-amd-s25-v1')).toHaveCount(0);

      expect(consoleErrors).toEqual([]);
      expect(pageErrors).toEqual([]);
    });
  });
}
