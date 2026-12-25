import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SCREENSHOT_DIR =
  process.env.S12_SCREENSHOT_DIR || path.resolve(CURRENT_DIR, '../test-results/screenshots');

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

interface S12PairingFixtureApi {
  seedPairedState(): void;
  resetProjectsForHost(hostId?: string): void;
  seedVirtualHostFs(
    entries: Array<{ path: string; exists: boolean; isGitRepo: boolean; branch?: string }>,
    hostId?: string,
  ): void;
  setAssetUploadChunkDelayMs(ms: number): void;
  setFailNextAssetUpload(fail: boolean): void;
}

interface S12StreamFixtureApi {
  seedScenario(scenarioId: string, options?: { taskId?: string }): void;
  getStats(): {
    sentTurnCount: number;
    resetSessionCount: number;
    lastMentions: Array<{ relPath: string; isDir: boolean; startLine: number | null; endLine: number | null }>;
    lastAssetHashes: string[];
  };
}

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

async function assertZeroFutureStubControls(page: Page) {
  const forbiddenTexts = ['团队与监督', '审批待办', '额度条', '安全基线自检', '导入 v1', 'Face ID'];
  const bodyText = await page.locator('body').innerText();
  for (const label of forbiddenTexts) {
    expect(bodyText).not.toContain(label);
  }
}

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
    const badButtons: Array<{ text: string; aria: string; w: number; h: number }> = [];
    for (const btn of Array.from(document.querySelectorAll('button'))) {
      const rect = btn.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) continue;
      if (rect.height < 44 || rect.width < 44) {
        badButtons.push({
          text: (btn.textContent || btn.getAttribute('aria-label') || '').trim(),
          aria: btn.getAttribute('aria-label') || '',
          w: Number(rect.width.toFixed(2)),
          h: Number(rect.height.toFixed(2)),
        });
      }
    }
    const smallInputs: Array<{ id: string; fontSize: number }> = [];
    for (const el of Array.from(document.querySelectorAll('input, textarea'))) {
      if (el.getAttribute('aria-hidden') === 'true') continue;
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

async function createWorkspaceTask(page: Page, isMobile: boolean, title: string): Promise<string> {
  await ensureProjectsVisible(page, isMobile);
  await page.locator('[data-testid^="project-new-task-btn-"]').first().click();
  await expect(page.getByTestId('create-task-overlay')).toBeVisible();
  await page.getByTestId('create-task-title-input').fill(title);
  await page.getByTestId('create-task-submit-btn').click();
  await expect(page.getByTestId('create-task-overlay')).toBeHidden();
  await expect(page.getByTestId('task-header-title')).toHaveText(title);

  await ensureProjectsVisible(page, isMobile);
  const taskRow = page.locator('[data-testid^="task-tree-item-"]', { hasText: title }).first();
  const testId = await taskRow.getAttribute('data-testid');
  if (isMobile) {
    await taskRow.click();
    await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
  }
  return (testId || '').replace('task-tree-item-', '');
}

async function switchWorkspaceTask(page: Page, isMobile: boolean, title: string) {
  await ensureProjectsVisible(page, isMobile);
  const taskRow = page.locator('[data-testid^="task-tree-item-"]', { hasText: title }).first();
  await taskRow.click();
  if (isMobile) {
    await expect(page.getByTestId('mobile-projects-drawer')).toBeHidden();
  }
  await expect(page.getByTestId('task-header-title')).toHaveText(title);
}

async function preparePairedWorkspace(page: Page, q: Quadrant) {
  await page.addInitScript((theme: 'dark' | 'light') => {
    localStorage.setItem('cc-agent-theme', theme);
    localStorage.setItem('cc-agent-theme-pref', theme);
    localStorage.removeItem('cc-agent-left-sidebar-collapsed');
    localStorage.removeItem('cc-agent-left-sidebar-w');
    for (const key of Object.keys(localStorage)) {
      if (
        key.startsWith('cc-agent-draft:') ||
        key.startsWith('cc-agent-draft-meta:') ||
        key.startsWith('cc-agent-scroll:')
      ) {
        localStorage.removeItem(key);
      }
    }
  }, q.theme);
  await page.goto('/', { waitUntil: 'networkidle' });
  await page.evaluate(() => {
    const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S12PairingFixtureApi };
    win.__CC_PAIRING_FIXTURE__?.seedPairedState();
    win.__CC_PAIRING_FIXTURE__?.resetProjectsForHost();
    win.__CC_PAIRING_FIXTURE__?.setAssetUploadChunkDelayMs(25);
    win.__CC_PAIRING_FIXTURE__?.seedVirtualHostFs([
      {
        path: '/Users/gordon/workspace/cc-agent-rs',
        exists: true,
        isGitRepo: true,
        branch: 'main',
      },
    ]);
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
}

function pngCrc32(buf: Buffer): number {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    crc ^= buf[i] ?? 0;
    for (let k = 0; k < 8; k += 1) {
      crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, data: Buffer): Buffer {
  const typeBuf = Buffer.from(type, 'ascii');
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(pngCrc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function buildValidPngBuffer(minBytes: number): Buffer {
  // Genuine 320x180 diagnostic mock screenshot PNG (dark slate + indigo frame + error/code accent bars)
  const width = 320;
  const height = 180;
  const stride = 1 + width * 3;
  const raw = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y += 1) {
    const rowOff = y * stride;
    raw[rowOff] = 0; // filter None
    for (let x = 0; x < width; x += 1) {
      let r = 18;
      let g = 21;
      let b = 28;
      const isBorder = x < 3 || x >= width - 3 || y < 3 || y >= height - 3;
      if (isBorder) {
        r = 94;
        g = 106;
        b = 210;
      } else if (y >= 16 && y < 34 && x >= 16 && x < width - 16) {
        // Header bar
        r = 30;
        g = 36;
        b = 49;
      } else if (y >= 54 && y < 70 && x >= 24 && x < 240) {
        // Red error highlight band
        r = 229;
        g = 72;
        b = 77;
      } else if (y >= 88 && y < 100 && x >= 24 && x < 280) {
        // Code line 1
        r = 96;
        g = 165;
        b = 250;
      } else if (y >= 112 && y < 124 && x >= 24 && x < 210) {
        // Code line 2 (emerald)
        r = 52;
        g = 211;
        b = 153;
      } else if (y >= 136 && y < 148 && x >= 24 && x < 255) {
        // Code line 3 (slate)
        r = 148;
        g = 163;
        b = 184;
      }
      const px = rowOff + 1 + x * 3;
      raw[px] = r;
      raw[px + 1] = g;
      raw[px + 2] = b;
    }
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // RGB
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const sig = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdrChunk = pngChunk('IHDR', ihdr);
  const idatChunk = pngChunk('IDAT', zlib.deflateSync(raw));
  const iendChunk = pngChunk('IEND', Buffer.alloc(0));
  const baseLen = sig.length + ihdrChunk.length + idatChunk.length + iendChunk.length;
  if (minBytes <= baseLen) {
    return Buffer.concat([sig, ihdrChunk, idatChunk, iendChunk]);
  }
  const padPayload = Buffer.concat([
    Buffer.from('Comment\0', 'ascii'),
    Buffer.alloc(Math.max(1, minBytes - baseLen), 0x41),
  ]);
  return Buffer.concat([sig, ihdrChunk, idatChunk, pngChunk('tEXt', padPayload), iendChunk]);
}

test.describe('S-12 Composer @Mentions, Scoped Slash Menu & 256 KiB Image Uploads (4 Quadrants)', () => {
  for (const q of QUADRANTS) {
    test.describe(q.name, () => {
      test.use({
        viewport: q.viewport,
        deviceScaleFactor: 2,
        isMobile: q.isMobile,
        hasTouch: q.hasTouch,
        colorScheme: q.theme,
      });

      test('scenario-12-at-mentions-and-slash-scope: @file:L10-40, @dir, 10-chip cap, scoped / menu (/doctor & /new)', async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        await preparePairedWorkspace(page, q);
        const taskId = await createWorkspaceTask(page, q.isMobile, '精准上下文与斜杠菜单');

        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S12StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-12-at-mentions-and-slash-scope', {
            taskId: tid,
          });
        }, taskId);

        const textarea = page.getByTestId('stream-composer-textarea');

        // 1. `@task_manager:10-40` fuzzy completion & `:L10-40` chip
        await textarea.fill('@task_manager:10-40');
        await expect(page.getByTestId('mention-popover')).toBeVisible();
        await page.getByTestId('mention-popover-option').first().click();
        await expect(page.getByTestId('composer-mention-chip').first()).toContainText(
          'task_manager.rs',
        );
        await expect(page.getByTestId('composer-mention-chip').first()).toContainText(':L10-40');

        // 2. `@crates/cc-engine` directory mention chip (`目录`)
        await textarea.fill('@crates/cc-engine');
        await expect(page.getByTestId('mention-popover')).toBeVisible();
        const dirOpt = page
          .getByTestId('mention-popover-option')
          .filter({ hasText: '目录' })
          .first();
        await dirOpt.click();
        await expect(page.getByTestId('composer-mention-chip')).toHaveCount(2);

        // 3. `/` two-group strictly scoped slash menu (/undo unlocked in S-16, /handoff in S-21; 0 /goal, /codex-*)
        await textarea.fill('/');
        const slashPopover = page.getByTestId('slash-popover');
        await expect(slashPopover).toBeVisible();
        await expect(page.getByTestId('slash-group-builtin')).toBeVisible();
        await expect(page.getByTestId('slash-group-scoped')).toBeVisible();
        await expect(page.getByTestId('slash-option-doctor')).toBeVisible();
        await expect(page.getByTestId('slash-option-new')).toBeVisible();
        await expect(page.getByTestId('slash-option-undo')).toBeVisible();
        await expect(page.getByTestId('slash-option-handoff')).toBeVisible();
        await expect(page.getByTestId('slash-option-goal')).toBeVisible();
        await expect(page.getByTestId('slash-option-claude-compact-audit')).toBeVisible();

        const slashText = await slashPopover.innerText();
        for (const forbidden of ['/codex-patch-check']) {
          expect(slashText).not.toContain(forbidden);
        }

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await assertZeroOverflow(page);
        await assertZeroFutureStubControls(page);

        fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s12-mentions-slash-${q.key}.png`),
          fullPage: false,
        });

        // 4. Execute `/doctor` -> opens Host Doctor overlay, then close
        await page.getByTestId('slash-option-doctor').click();
        await expect(page.getByTestId('doctor-settings-overlay')).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('doctor-settings-overlay')).toBeHidden();

        // 5. Execute `/new` -> displays calm new session banner
        await textarea.fill('/new');
        await page.getByTestId('slash-option-new').click();
        await expect(page.getByTestId('session-reset-banner')).toContainText('开启新会话');

        // 6. Enforce 10-mention cap (`MENTION_LIMIT_EXCEEDED`)
        const extraQueries = [
          'stream_pump',
          'file_index',
          'asset_store',
          'slash_catalog',
          'claude.rs',
          'safety_guard',
          'process_guard',
          'doctor.rs',
        ];
        for (const query of extraQueries) {
          await textarea.fill(`@${query}`);
          await expect(page.getByTestId('mention-popover')).toBeVisible();
          await page.getByTestId('mention-popover-option').first().click();
        }
        await expect(page.getByTestId('composer-mention-chip')).toHaveCount(10);

        // 11th mention triggers recoverable banner without losing existing chips
        await textarea.fill('@envelope.rs');
        await expect(page.getByTestId('mention-popover')).toBeVisible();
        await page.getByTestId('mention-popover-option').first().click();
        await expect(page.getByTestId('stream-action-error-banner')).toContainText(
          '单条消息最多附加 10 个文件引用与 4 张图片',
        );
        await expect(page.getByTestId('composer-mention-chip')).toHaveCount(10);

        expect(errors).toEqual([]);
      });

      test('scenario-12-image-chunk-upload-and-preview + scenario-12-ime-harmony-and-offline', async ({
        page,
      }) => {
        const errors = attachErrorListeners(page);
        await preparePairedWorkspace(page, q);
        const taskAId = await createWorkspaceTask(page, q.isMobile, '截图附件与双轨预览');
        await createWorkspaceTask(page, q.isMobile, '备用对照任务');
        await switchWorkspaceTask(page, q.isMobile, '截图附件与双轨预览');

        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S12StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-12-image-chunk-upload-and-preview', {
            taskId: tid,
          });
        }, taskAId);

        const textarea = page.getByTestId('stream-composer-textarea');
        const fileInput = page.getByTestId('composer-file-input');

        // 1. Add one `@` chip + trigger `ASSET_TOO_LARGE` (> 10 MiB) check
        await textarea.fill('@asset_store');
        await page.getByTestId('mention-popover-option').first().click();
        await expect(page.getByTestId('composer-mention-chip')).toHaveCount(1);

        // Synthesize > 10 MiB oversize rejection in page context
        await page.evaluate(() => {
          const input = document.querySelector(
            '[data-testid="composer-file-input"]',
          ) as HTMLInputElement | null;
          if (!input) return;
          const file = new File([new Uint8Array(128)], 'oversized-4k.png', { type: 'image/png' });
          Object.defineProperty(file, 'size', { value: 10 * 1024 * 1024 + 1024 });
          const dt = new DataTransfer();
          dt.items.add(file);
          Object.defineProperty(input, 'files', { value: dt.files, configurable: true });
          try {
            input.dispatchEvent(new Event('change', { bubbles: true }));
          } finally {
            delete (input as unknown as { files?: FileList }).files;
          }
        });
        await expect(page.getByTestId('stream-action-error-banner')).toContainText(
          '单个附件超过 10 MiB 体积上限',
        );

        // 2. Upload valid 300 KiB (> 256 KiB multi-chunk) PNG with scripted chunk drop -> [重试上传] -> ready 100%
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S12PairingFixtureApi };
          win.__CC_PAIRING_FIXTURE__?.setAssetUploadChunkDelayMs(90);
          win.__CC_PAIRING_FIXTURE__?.setFailNextAssetUpload(true);
        });
        const pngBuffer = buildValidPngBuffer(300 * 1024);
        await fileInput.setInputFiles({
          name: 'rust-compile-error.png',
          mimeType: 'image/png',
          buffer: pngBuffer,
        });
        const imgChip = page.getByTestId('composer-image-chip').first();
        await expect(imgChip).toBeVisible();
        await expect(page.getByTestId('composer-phase-status')).toContainText(
          '正在等待图片上传完成…',
        );
        // Chunk failure surfaces both chip retry & ErrorBanner recovery CTA
        await expect(imgChip).toHaveAttribute('data-upload-status', 'error');
        await expect(page.getByTestId('composer-image-retry-btn')).toBeVisible();
        await page.evaluate(() => {
          const win = window as unknown as { __CC_PAIRING_FIXTURE__?: S12PairingFixtureApi };
          win.__CC_PAIRING_FIXTURE__?.setAssetUploadChunkDelayMs(25);
        });
        await page.getByTestId('stream-action-error-banner').locator('button').first().click();
        await expect(imgChip).toHaveAttribute('data-upload-status', 'ready');

        // 2b. 4-image cap check (`MENTION_LIMIT_EXCEEDED`): picking 4 more images preserves error banner & keeps 4
        const tinyPng = buildValidPngBuffer(4096);
        await fileInput.setInputFiles([
          { name: 'cap-2.png', mimeType: 'image/png', buffer: tinyPng },
          { name: 'cap-3.png', mimeType: 'image/png', buffer: tinyPng },
          { name: 'cap-4.png', mimeType: 'image/png', buffer: tinyPng },
          { name: 'cap-5-over.png', mimeType: 'image/png', buffer: tinyPng },
        ]);
        await expect(page.getByTestId('stream-action-error-banner')).toContainText(
          '单条消息最多附加 4 张图片',
        );
        await expect(page.getByTestId('composer-image-chip')).toHaveCount(4);
        // Trim back to the primary diagnostic screenshot so the remaining isolation/lightbox assertions stay crisp
        for (let r = 0; r < 3; r += 1) {
          await page.getByTestId('composer-image-remove-btn').last().click();
        }
        await expect(page.getByTestId('composer-image-chip')).toHaveCount(1);
        await expect(imgChip).toHaveAttribute('data-upload-status', 'ready');

        // 3. Cross-task chip isolation: Task B has 0 chips; switching back to Task A restores 100%
        await textarea.fill('请结合截图定位 E0308 类型不匹配问题');
        await switchWorkspaceTask(page, q.isMobile, '备用对照任务');
        await expect(page.getByTestId('composer-mention-chip')).toHaveCount(0);
        await expect(page.getByTestId('composer-image-chip')).toHaveCount(0);
        await switchWorkspaceTask(page, q.isMobile, '截图附件与双轨预览');
        await expect(page.getByTestId('composer-mention-chip')).toHaveCount(1);
        await expect(page.getByTestId('composer-image-chip')).toHaveCount(1);
        await expect(textarea).toHaveValue('请结合截图定位 E0308 类型不匹配问题');

        // 4. Send turn carrying `@` chip + uploaded image -> renders on user anchor + clickable lightbox
        await page.getByTestId('stream-composer-submit').click();
        await expect(page.getByTestId('stream-user-mention-pill').first()).toContainText(
          'asset_store.rs',
        );
        const userThumb = page.getByTestId('stream-user-asset-thumb').first();
        await expect(userThumb).toBeVisible();

        await userThumb.click();
        await expect(page.getByTestId('asset-preview-lightbox')).toBeVisible();
        await expect(page.getByTestId('asset-lightbox-image')).toBeVisible();

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await assertZeroOverflow(page);

        fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await page.screenshot({
          path: path.join(SCREENSHOT_DIR, `s12-attachments-lightbox-${q.key}.png`),
          fullPage: false,
        });

        await page.getByTestId('asset-lightbox-close-btn').click();
        await expect(page.getByTestId('asset-preview-lightbox')).toBeHidden();

        // 5. Chinese IME `compositionstart` -> `@` / `Enter (keyCode 229)` -> zero misfire during composition
        const turnsBeforeIme = await page.evaluate(() => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S12StreamFixtureApi };
          return win.__CC_STREAM_FIXTURE__?.getStats().sentTurnCount ?? 0;
        });
        await textarea.evaluate((el: HTMLTextAreaElement) => {
          el.focus();
          el.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true, data: '@' }));
          const setter = Object.getOwnPropertyDescriptor(
            window.HTMLTextAreaElement.prototype,
            'value',
          )?.set;
          setter?.call(el, '@engine');
          el.dispatchEvent(new Event('input', { bubbles: true }));
          const enterEvt = new KeyboardEvent('keydown', {
            key: 'Enter',
            bubbles: true,
            cancelable: true,
          });
          Object.defineProperty(enterEvt, 'keyCode', { value: 229 });
          el.dispatchEvent(enterEvt);
        });
        // While composing, `@` popover must remain hidden and `Enter (229)` must NOT submit
        await expect(page.getByTestId('mention-popover')).toBeHidden();
        const turnsAfterIme = await page.evaluate(() => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S12StreamFixtureApi };
          return win.__CC_STREAM_FIXTURE__?.getStats().sentTurnCount ?? 0;
        });
        expect(turnsAfterIme).toBe(turnsBeforeIme);
        // Once composition commits `@engine`, popover cleanly opens without triggering a turn
        await textarea.evaluate((el: HTMLTextAreaElement) => {
          el.dispatchEvent(
            new CompositionEvent('compositionend', { bubbles: true, data: '@engine' }),
          );
        });
        await expect(page.getByTestId('mention-popover')).toBeVisible();
        const turnsAfterCompositionEnd = await page.evaluate(() => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S12StreamFixtureApi };
          return win.__CC_STREAM_FIXTURE__?.getStats().sentTurnCount ?? 0;
        });
        expect(turnsAfterCompositionEnd).toBe(turnsBeforeIme);

        // 5b. Chinese IME composition with `/` + `ArrowDown (229)` + `Escape (229)` suppresses slash menu too
        await textarea.evaluate((el: HTMLTextAreaElement) => {
          el.focus();
          el.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true, data: '/' }));
          const setter = Object.getOwnPropertyDescriptor(
            window.HTMLTextAreaElement.prototype,
            'value',
          )?.set;
          setter?.call(el, '/doc');
          el.dispatchEvent(new Event('input', { bubbles: true }));
          for (const key of ['ArrowDown', 'Escape']) {
            const ev = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
            Object.defineProperty(ev, 'keyCode', { value: 229 });
            el.dispatchEvent(ev);
          }
        });
        await expect(page.getByTestId('slash-popover')).toBeHidden();
        await textarea.evaluate((el: HTMLTextAreaElement) => {
          el.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true, data: '/doc' }));
        });
        await expect(page.getByTestId('slash-popover')).toBeVisible();

        // 6. Offline Guarded state disables image attach button with exact reason
        await page.evaluate((tid: string) => {
          const win = window as unknown as { __CC_STREAM_FIXTURE__?: S12StreamFixtureApi };
          win.__CC_STREAM_FIXTURE__?.seedScenario('scenario-12-ime-harmony-and-offline', {
            taskId: tid,
          });
        }, taskAId);
        const attachBtn = page.getByTestId('composer-attach-image-btn');
        await expect(attachBtn).toBeDisabled();
        await expect(page.getByText('宿主机离线时暂不支持上传图片附件')).toBeVisible();

        if (q.isMobile) {
          await assertMobileTouchTargetsAndInputs(page);
        }
        await assertZeroOverflow(page);
        expect(errors).toEqual([]);
      });
    });
  }
});
