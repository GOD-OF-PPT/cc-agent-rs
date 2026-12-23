import { expect, test, type Page } from '@playwright/test';

const ARTIFACT_DIR =
  '/Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f';

interface Quadrant {
  name: string;
  width: number;
  height: number;
  theme: 'dark' | 'light';
  isMobile: boolean;
}

const QUADRANTS: readonly Quadrant[] = [
  { name: 'desktop-dark', width: 1440, height: 900, theme: 'dark', isMobile: false },
  { name: 'desktop-light', width: 1440, height: 900, theme: 'light', isMobile: false },
  { name: 'ios-dark', width: 390, height: 844, theme: 'dark', isMobile: true },
  { name: 'ios-light', width: 390, height: 844, theme: 'light', isMobile: true },
];

async function waitForOverlayAnimations(page: Page) {
  await page.evaluate(async () => {
    const overlays = document.querySelectorAll('.cc-overlay-panel, .cc-overlay-backdrop');
    const animations = Array.from(overlays).flatMap((el) => el.getAnimations());
    await Promise.all(animations.map((a) => a.finished.catch(() => {})));
  });
}

async function assertMobileTouchTargetsAndInputs(page: Page) {
  await waitForOverlayAnimations(page);
  const violations = await page.evaluate(() => {
    const badButtons: Array<{ text: string; testid: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 44 || rect.width < 44) {
        badButtons.push({
          text: (btn.textContent || '').trim().slice(0, 24),
          testid: btn.getAttribute('data-testid') || '',
          w: Math.round(rect.width),
          h: Math.round(rect.height),
        });
      }
    }
    const badInputs: Array<{ tag: string; fontSize: number }> = [];
    for (const input of Array.from(document.querySelectorAll('input, textarea'))) {
      const rect = input.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      const fs = parseFloat(window.getComputedStyle(input).fontSize || '0');
      if (fs < 16) {
        badInputs.push({ tag: input.tagName, fontSize: fs });
      }
    }
    return { badButtons, badInputs };
  });
  expect(violations.badButtons).toEqual([]);
  expect(violations.badInputs).toEqual([]);
}

async function assertZeroOverflow(page: Page) {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > window.innerWidth,
  );
  expect(hasOverflow).toBe(false);
}

async function assertM2MilestoneExitZeroFutureStubs(page: Page) {
  // CS-02 / S-22 §6.2 M2 Milestone Exit Audit:
  // M3 Goal 2.0 HUD, /goal, DAG Plan card, Team & Supervisor, Design Artifacts, Cron,
  // and M4 Multi-Host Kanban / Global Quota Dashboard MUST be 0% rendered!
  const forbiddenTexts = [
    'Goal 2.0',
    '/goal',
    '团队与监督',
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

for (const quadrant of QUADRANTS) {
  test.describe(`S-22 4-Quadrant E2E (${quadrant.name})`, () => {
    test.use({
      viewport: { width: quadrant.width, height: quadrant.height },
      deviceScaleFactor: 2,
      isMobile: quadrant.isMobile,
      hasTouch: quadrant.isMobile,
    });

    test(`UC-11 external discovery, redacted lock guard, takeover, release, PTY prefill & delta catch-up (${quadrant.name})`, async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      page.on('console', (msg) => {
        if (msg.type() === 'error') {
          consoleErrors.push(msg.text());
        }
      });
      page.on('pageerror', (err) => {
        pageErrors.push(err.message);
      });

      const fakeSecret = `${'sk-' + 'ant-'}api03-E2eRedactionSecret445566`;

      await page.addInitScript((theme: string) => {
        localStorage.clear();
        localStorage.setItem('cc-agent-theme', theme);
        localStorage.setItem('cc-agent-theme-pref', theme);
      }, quadrant.theme);

      await page.goto('/', { waitUntil: 'networkidle' });
      await page.waitForFunction(() => {
        const w = window as unknown as {
          __CC_PAIRING_FIXTURE__?: unknown;
          __CC_STREAM_FIXTURE__?: unknown;
        };
        return Boolean(w.__CC_PAIRING_FIXTURE__ && w.__CC_STREAM_FIXTURE__);
      });

      // Bootstrap paired host + seed 2 external sessions across Claude (locked) and Codex (unlocked)
      await page.evaluate((secretVal: string) => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            seedPairedState: () => void;
            resetProjectsForHost: () => void;
            setExternalScanLatencyMs: (ms: number) => void;
            setExternalActionLatencyMs: (ms: number) => void;
            seedExternalSessions: (
              sessions: Array<{
                summary: Record<string, unknown>;
                entries: Array<{ role: string; text: string; tsMs: number | null }>;
              }>,
            ) => void;
          };
        };
        const f = win.__CC_PAIRING_FIXTURE__;
        f?.seedPairedState();
        f?.resetProjectsForHost();
        f?.setExternalScanLatencyMs(10);
        f?.setExternalActionLatencyMs(15);
        const now = Date.now();
        f?.seedExternalSessions([
          {
            summary: {
              externalId: 'claude-ext-locked',
              harness: 'claude',
              repoPath: '/Users/gordon/workspace/cc-agent-rs',
              branchName: 'feat/auth-refresh',
              title: '修复 JWT refresh 并发锁竞态',
              messageCount: 18,
              byteLen: 18_432,
              updatedAtMs: now - 180_000,
              lockedByExternal: true,
            },
            entries: [
              {
                role: 'user',
                text: `排查并发 refresh token 刷新失败，临时 token=${secretVal}`,
                tsMs: now - 200_000,
              },
              {
                role: 'assistant',
                text: '已定位到单飞行锁重入点，已将高敏凭证脱敏并准备修复补丁。',
                tsMs: now - 180_000,
              },
            ],
          },
          {
            summary: {
              externalId: 'codex-ext-free',
              harness: 'codex',
              repoPath: '/Users/gordon/workspace/cc-agent-rs',
              branchName: 'feat/s22-delta',
              title: '零拷贝日志扫描器与游标差量追平',
              messageCount: 12,
              byteLen: 12_288,
              updatedAtMs: now - 60_000,
              lockedByExternal: false,
            },
            entries: [
              {
                role: 'user',
                text: '实现 64 KiB BufReader + Cow 零拷贝扫描器',
                tsMs: now - 90_000,
              },
              {
                role: 'assistant',
                text: '5 MiB 日志零拷贝脱敏耗时已降至 40 ms 以内，0 serde_json::Value。',
                tsMs: now - 60_000,
              },
            ],
          },
        ]);
      }, fakeSecret);

      // 1. Open left-rail 「外部会话」 section & refresh scan
      await expect(page.getByTestId('topbar-projects-toggle')).toBeVisible();
      await ensureProjectsVisible(page, quadrant.isMobile);
      await page.getByTestId('external-sessions-refresh-btn').click();
      await expect(page.getByTestId('external-sessions-list')).toBeVisible();
      await expect(page.getByTestId('external-session-lock-badge-claude-ext-locked')).toHaveText(
        '活跃占用中',
      );
      await expect(page.getByTestId('external-session-lock-badge-codex-ext-free')).toHaveText(
        '可接管',
      );

      // 2. Scenario 1: Open locked Claude session -> EXTERNAL_SESSION_LOCKED readonly redacted preview
      await page.getByTestId('external-session-item-claude-ext-locked').click();
      const previewOverlay = page.getByTestId('external-session-preview-overlay');
      await expect(previewOverlay).toBeVisible();
      await expect(page.getByTestId('external-preview-locked-banner')).toContainText(
        '原终端仍在使用该会话，已切换为只读预览以防冲突',
      );
      const entriesBox = page.getByTestId('external-preview-entries');
      await expect(entriesBox).toContainText('[REDACTED]');
      expect(await entriesBox.innerText()).not.toContain(fakeSecret);

      const takeoverBtn = page.getByTestId('external-preview-takeover-btn');
      await expect(takeoverBtn).toBeDisabled();
      await assertZeroOverflow(page);
      await assertM2MilestoneExitZeroFutureStubs(page);
      if (quadrant.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
        const btnBox = await takeoverBtn.boundingBox();
        expect(btnBox?.height ?? 0).toBeGreaterThanOrEqual(48);
      }

      // Capture Screenshot #1: Redacted readonly preview + EXTERNAL_SESSION_LOCKED guard
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s22-external-preview-lock-guard-${quadrant.name}.png`,
        fullPage: false,
      });

      // 3. Unlock in external terminal -> click [刷新锁状态] -> unlocks primary CTA!
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            setExternalSessionLocked: (externalId: string, locked: boolean) => void;
          };
        };
        win.__CC_PAIRING_FIXTURE__?.setExternalSessionLocked('claude-ext-locked', false);
      });
      await page
        .getByTestId('external-preview-locked-banner')
        .getByRole('button', { name: '刷新锁状态' })
        .click();
      await expect(page.getByTestId('external-preview-locked-banner')).toBeHidden();
      await expect(takeoverBtn).toBeEnabled();

      // 4. Scenario 2: One-click takeover -> creates managed task -> release -> official resume cmd -> delta sync!
      await takeoverBtn.click();
      await expect(previewOverlay).toBeHidden();
      await expect(page.getByTestId('task-workspace-header')).toBeVisible();
      await expect(page.getByTestId('task-header-external-badge')).toHaveText('外部接管');
      await expect(page.getByTestId('stream-external-sync-banner')).toBeVisible();

      // Release back to local CLI
      await page.getByTestId('task-header-release-external-btn').click();
      await expect(page.getByTestId('task-external-released-card')).toBeVisible();
      await expect(page.getByTestId('external-resume-command-text')).toHaveText(
        'claude --resume claude-ext-locked',
      );
      await expect(page.getByTestId('external-resume-command-text')).toHaveAttribute(
        'translate',
        'no',
      );

      // Desktop-only: click [在内置终端打开] -> opens right-rail PTY with command prefilled (no Enter)
      if (!quadrant.isMobile) {
        await page.getByTestId('external-open-in-pty-btn').click();
        await expect(page.getByTestId('inspector-panel-pty')).toBeVisible();
      } else {
        await expect(page.getByTestId('external-open-in-pty-btn')).toHaveCount(0);
        const copyBtn = page.getByTestId('external-copy-resume-btn');
        await expect(copyBtn).toContainText('复制终端续跑命令');
        const copyBox = await copyBtn.boundingBox();
        expect(copyBox?.height ?? 0).toBeGreaterThanOrEqual(48);
      }

      // Simulate user continuing 3 new messages in original terminal -> click [同步外部增量]
      await page.evaluate(() => {
        const win = window as unknown as {
          __CC_PAIRING_FIXTURE__?: {
            appendExternalSessionEntries: (
              externalId: string,
              entries: Array<{ role: string; text: string; tsMs: number | null }>,
              deltaBytes?: number,
            ) => void;
          };
        };
        const now = Date.now();
        win.__CC_PAIRING_FIXTURE__?.appendExternalSessionEntries(
          'claude-ext-locked',
          [
            { role: 'user', text: '回到原终端追加：请补充单元测试覆盖并发锁', tsMs: now },
            { role: 'assistant', text: '原终端回复：已添加单飞行锁并发回归测试并全部通过。', tsMs: now + 100 },
            { role: 'user', text: '再顺手检查一下字节游标幂等性。', tsMs: now + 200 },
          ],
          4096,
        );
      });

      await page.getByTestId('external-released-sync-delta-btn').click();
      const syncBanners = page.getByTestId('stream-external-sync-banner');
      await expect(
        syncBanners.filter({ hasText: '已从原终端差量追平 3 条新增对话，无消息断层' }),
      ).toHaveCount(1);
      await expect(
        page.getByText('回到原终端追加：请补充单元测试覆盖并发锁'),
      ).toBeVisible();
      await expect(
        page.getByText('再顺手检查一下字节游标幂等性。'),
      ).toBeVisible();

      // Re-clicking sync with no new terminal messages -> 0 duplicates!
      await page.getByTestId('external-released-sync-delta-btn').click();
      await expect(
        page.getByText('回到原终端追加：请补充单元测试覆盖并发锁'),
      ).toHaveCount(1);

      await assertZeroOverflow(page);
      await assertM2MilestoneExitZeroFutureStubs(page);
      if (quadrant.isMobile) {
        await assertMobileTouchTargetsAndInputs(page);
      }

      // Capture Screenshot #2: Released external task card + PTY prefill (desktop) + delta catch-up timeline
      await page.screenshot({
        path: `${ARTIFACT_DIR}/s22-takeover-release-delta-sync-${quadrant.name}.png`,
        fullPage: false,
      });

      expect(consoleErrors).toEqual([]);
      expect(pageErrors).toEqual([]);
    });
  });
}
