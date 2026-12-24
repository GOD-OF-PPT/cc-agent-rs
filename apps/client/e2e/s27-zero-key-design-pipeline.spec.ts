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

interface S27FixtureApi {
  seedPairedState: () => void;
  resetProjectsForHost: () => void;
  setTaskCreateLatencyMs: (ms: number) => void;
  setDesignGenerateLatencyMs: (ms: number) => void;
  setFailNextDesignGenerate: (code: string | null) => void;
  setDesignAdoptLatencyMs: (ms: number) => void;
  setFailNextDesignAdopt: (code: string | null) => void;
  seedVirtualHostFs: (
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
  ) => void;
  runScenarioTierSwitchAndOfflineVps: (step: 'tier0' | 'vps_stopped_on_tier0') => void;
  runScenarioS27Gas03FiveRoleCodexImageAdoptAgyPr: (
    taskId?: string,
    hostId?: string,
    opts?: { seedScrollableTurns?: boolean },
  ) => void;
  runScenarioS27CodexUnavailableFallbackLocalMockup: (taskId?: string, hostId?: string) => void;
  runScenarioS27DualDeviceAdoptRace: (
    blake3Hex?: string,
    adopt?: boolean,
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

async function assertZeroFutureStubsAndZeroApiKey(page: Page) {
  // CS-02 Zero-Stub redline for M3: M4 Kanban/Quota Dashboard/Inbox MUST be 0% rendered!
  const forbiddenTexts = ['全局看板', '全局额度大盘', '统一收件箱', '归档与清理'];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
  // B-03 Zero API Key redline
  const passwordInputs = await page.locator('input[type="password"]').count();
  expect(passwordInputs).toBe(0);
  expect(bodyText).not.toMatch(/OpenAI\s+API\s+Key/i);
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

async function openDesignTab(page: Page, isMobile: boolean) {
  if (isMobile) {
    await page.getByTestId('mobile-pane-tab-design').click();
  } else {
    await page.getByTestId('inspector-tab-design').click();
  }
  await expect(page.getByTestId('design-gallery-panel')).toBeVisible();
}

async function openStreamTabIfMobile(page: Page, isMobile: boolean) {
  if (isMobile) {
    await page.getByTestId('mobile-pane-tab-stream').click();
    await expect(page.getByTestId('engineering-stream-workspace')).toBeVisible();
  }
}

async function bootstrapS27Task(page: Page, q: Quadrant): Promise<string> {
  await page.addInitScript((theme: string) => {
    window.localStorage.clear();
    window.localStorage.setItem('cc-agent-theme', theme);
    window.localStorage.setItem('cc-agent-theme-pref', theme);
  }, q.theme);

  await page.goto('/', { waitUntil: 'networkidle' });
  await page.waitForFunction(() => {
    const w = window as unknown as {
      __CC_PAIRING_FIXTURE__?: S27FixtureApi;
      __CC_STREAM_FIXTURE__?: unknown;
    };
    return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
  });

  await page.evaluate(() => {
    const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S27FixtureApi })
      .__CC_PAIRING_FIXTURE__;
    api.seedPairedState();
    api.resetProjectsForHost();
    api.setTaskCreateLatencyMs(10);
    api.setDesignGenerateLatencyMs(20);
    api.setDesignAdoptLatencyMs(20);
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
  await page.getByTestId('create-task-title-input').fill('GAS-03 零 Key 设计稿闭环');
  await page.getByTestId('create-task-team-template-select').selectOption('builtin-flagship-5-role');
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await closeProjectsIfMobile(page, q.isMobile);

  await expect(page.getByTestId('engineering-stream-workspace')).toBeVisible();
  return page.evaluate(() => {
    const item = document.querySelector('[data-testid^="task-tree-item-"]');
    return (item?.getAttribute('data-testid') ?? '').replace('task-tree-item-', '');
  });
}

for (const q of QUADRANTS) {
  test.describe(`S-27 Zero-Key Design Pipeline (${q.name})`, () => {
    test.use({
      viewport: q.viewport,
      deviceScaleFactor: 2,
      isMobile: q.isMobile,
      hasTouch: q.hasTouch,
    });

    test(`GAS-03 gallery, zero-Key generate overlay, Codex fallback, high-res compare preview, CS-06 adopt/reject & stream card — ${q.name}`, async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => pageErrors.push(err.message));

      fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
      const taskId = await bootstrapS27Task(page, q);

      // 1) Seed GAS-03 scenario: 1 Pending Designer mockup + 1 Adopted Orchestrator mockup
      await page.evaluate((tid: string) => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S27FixtureApi })
          .__CC_PAIRING_FIXTURE__;
        api.runScenarioS27Gas03FiveRoleCodexImageAdoptAgyPr(tid || undefined, undefined, {
          seedScrollableTurns: true,
        });
      }, taskId);

      // Verify in-stream DesignAssetStreamCard (Pending card visible, zero CLS explicit width/height)
      await openStreamTabIfMobile(page, q.isMobile);
      const pendingStreamCard = page
        .locator('[data-testid="design-asset-stream-card"][data-state="pending"]')
        .first();
      await expect(pendingStreamCard).toBeVisible();
      const thumbImg = pendingStreamCard.getByTestId('design-stream-thumb');
      await expect(thumbImg).toHaveAttribute('width', '1440');
      await expect(thumbImg).toHaveAttribute('height', '900');

      // Verify CS-06: [高清查看] on left, [采用此设计稿] on right; iOS primary CTA >= 48px
      const viewBtnBox = await pendingStreamCard
        .getByTestId('design-stream-preview-btn')
        .boundingBox();
      const adoptBtnBox = await pendingStreamCard
        .getByTestId('design-stream-adopt-btn')
        .boundingBox();
      expect(viewBtnBox).not.toBeNull();
      expect(adoptBtnBox).not.toBeNull();
      expect(viewBtnBox!.x).toBeLessThan(adoptBtnBox!.x);
      if (q.isMobile) {
        expect(adoptBtnBox!.height).toBeGreaterThanOrEqual(48);
        expect(viewBtnBox!.height).toBeGreaterThanOrEqual(44);
      }

      await assertZeroOverflow(page);
      await assertZeroFutureStubsAndZeroApiKey(page);

      // Capture Screenshot 1: In-Stream DesignAssetStreamCard (`s27-design-stream-card-*`)
      await pendingStreamCard.scrollIntoViewIfNeeded();
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s27-design-stream-card-${q.fileSlug}.png`),
      });

      // 2) Switch to right-pane / mobile 「设计稿」Tab and audit gallery
      await openDesignTab(page, q.isMobile);
      await expect(page.getByTestId('design-gallery-summary')).toContainText('共 2 张设计稿');
      const firstGalleryImg = page.locator('[data-testid^="design-gallery-img-"]').first();
      await expect(firstGalleryImg).toHaveAttribute('width', '1440');
      await expect(firstGalleryImg).toHaveAttribute('height', '900');

      await assertZeroOverflow(page);
      await assertZeroFutureStubsAndZeroApiKey(page);

      // Capture Screenshot 2: Design Gallery Tab (`s27-design-gallery-*`)
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s27-design-gallery-${q.fileSlug}.png`),
      });

      // 3) Open Generate Design Overlay: verify zero API Key input, >=16px mobile prompt font-size, and Codex unavailable fallback
      await page.evaluate((tid: string) => {
        const api = (window as unknown as { __CC_PAIRING_FIXTURE__: S27FixtureApi })
          .__CC_PAIRING_FIXTURE__;
        api.runScenarioS27CodexUnavailableFallbackLocalMockup(tid || undefined, undefined);
      }, taskId);
      await page.getByTestId('design-open-generate-btn').click();
      await expect(page.getByTestId('generate-design-overlay')).toBeVisible();
      await assertZeroFutureStubsAndZeroApiKey(page);

      const promptInput = page.getByTestId('generate-design-prompt-input');
      if (q.isMobile) {
        const fontSize = await promptInput.evaluate((el) =>
          parseFloat(window.getComputedStyle(el).fontSize),
        );
        expect(fontSize).toBeGreaterThanOrEqual(16);
      }
      await promptInput.fill('工业风多模态设计稿画廊，暗色背景搭配高对比状态徽标');
      await page.getByTestId('generate-design-confirm-btn').click();
      await expect(page.getByTestId('generate-design-error-banner')).toContainText(
        '宿主机 Codex 订阅未登录或生图配额已耗尽，可直接上传本地参考设计稿继续下游实施',
      );
      // Close overlay cleanly (dirty guard -> discard)
      await page.getByTestId('generate-design-close-btn').click();
      const discardBtn = page.getByRole('button', { name: '放弃修改' });
      if (await discardBtn.isVisible()) {
        await discardBtn.click();
      }
      await expect(page.getByTestId('generate-design-overlay')).toBeHidden();

      // 4) Open High-Res Preview & Adopt Overlay (`s27-design-preview-adopt-*`)
      await page.locator('[data-testid^="design-card-preview-btn-"]').first().click();
      await expect(page.getByTestId('design-preview-overlay')).toBeVisible();
      await expect(page.getByTestId('design-preview-img')).toBeVisible();

      // CS-06: Reject left, Adopt right; iOS primary CTA >= 48px
      const rejectBox = await page.getByTestId('design-preview-reject-btn').boundingBox();
      const previewAdoptBox = await page.getByTestId('design-preview-adopt-btn').boundingBox();
      expect(rejectBox).not.toBeNull();
      expect(previewAdoptBox).not.toBeNull();
      expect(rejectBox!.x).toBeLessThan(previewAdoptBox!.x);
      if (q.isMobile) {
        expect(previewAdoptBox!.height).toBeGreaterThanOrEqual(48);
        expect(rejectBox!.height).toBeGreaterThanOrEqual(44);
      }

      await assertZeroOverflow(page);
      await assertZeroFutureStubsAndZeroApiKey(page);

      // Capture Screenshot 3: High-Res Preview & Adopt Overlay (`s27-design-preview-adopt-*`)
      await page.screenshot({
        path: path.join(SCREENSHOT_DIR, `s27-design-preview-adopt-${q.fileSlug}.png`),
      });

      // Adopt the Pending mockup and confirm real-time badge update
      await page.getByTestId('design-preview-adopt-btn').click();
      await expect(page.getByTestId('design-preview-state-badge')).toContainText('已采用');
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('design-preview-overlay')).toBeHidden();

      await expect(page.getByTestId('design-gallery-summary')).toContainText('已采用 2');
      expect(consoleErrors).toEqual([]);
      expect(pageErrors).toEqual([]);
    });
  });
}
