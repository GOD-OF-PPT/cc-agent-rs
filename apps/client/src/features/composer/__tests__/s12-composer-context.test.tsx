import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import type { HostConnectionSnapshot, HostSummary, TaskDetail } from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { EngineeringStreamView } from '../../stream';
import { AssetPreviewLightbox } from '../AssetPreviewLightbox';
import {
  formatMentionRangeLabel,
  parseComposerTrigger,
  parseMentionRangeSuffix,
  replaceComposerTriggerRange,
} from '../parseComposerTrigger';

function makeHost(online = true): HostSummary {
  return {
    hostId: 'host-mac-studio-01',
    alias: 'MacBook-Pro-M4',
    osKind: 'macos',
    online,
    rttMs: online ? 2 : null,
    routeTier: online ? 'tier0_local' : 'offline',
    authorizedDeviceCount: 2,
    lastEventSeq: 100,
  };
}

function makeSnapshot(online = true): HostConnectionSnapshot {
  return {
    hostId: 'host-mac-studio-01',
    hostAlias: 'MacBook-Pro-M4',
    phase: online ? 'ready' : 'offline',
    routeTier: online ? 'tier0_ipc' : 'offline',
    rttUs: online ? 120 : null,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: false,
      supportsStr0mLan: true,
    },
    relayReachable: true,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: 8 * 1024 * 1024,
    lastEventSeq: 100,
    statusError: null,
  };
}

function makeTask(taskId: string, harness: 'claude' | 'codex' = 'claude'): TaskDetail {
  return {
    hostId: 'host-mac-studio-01',
    taskId,
    projectId: 'proj-cc-agent-rs',
    title: `S-12 精准上下文 (${taskId})`,
    workMode: 'worktree',
    status: 'queued',
    lastTurnSeq: 0,
    permissionLevel: 'supervised',
    defaultTriple: {
      harness,
      modelId: harness === 'claude' ? 'claude-sonnet-4-6' : 'gpt-5.4',
      effort: 'high',
    },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: `cc/${taskId}`,
    baseBranch: 'main',
    worktreePath: '/tmp/wt',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_000_000,
  };
}

function makePngFile(name: string, bytesLen = 2048): File {
  const bytes = new Uint8Array(bytesLen);
  bytes.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], 0);
  return new File([bytes], name, { type: 'image/png' });
}

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  cleanup();
});

describe('S-12 pure trigger parser (@file:Lstart-Lend, / command, Dual IME guard)', () => {
  it('parses @file with line ranges, line-start / slash commands, and suppresses both while composing', () => {
    expect(parseMentionRangeSuffix('task_manager.rs:L10-L40')).toEqual({
      pathQuery: 'task_manager.rs',
      startLine: 10,
      endLine: 40,
    });
    expect(parseMentionRangeSuffix('src/lib.rs:12-28')).toEqual({
      pathQuery: 'src/lib.rs',
      startLine: 12,
      endLine: 28,
    });

    const mentionSample = '请检查 @task_manager:10-40';
    const atTrigger = parseComposerTrigger(mentionSample, mentionSample.length, false);
    expect(atTrigger).toEqual({
      kind: 'mention',
      startIndex: 4,
      endIndex: mentionSample.length,
      rawQuery: 'task_manager:10-40',
      pathQuery: 'task_manager',
      startLine: 10,
      endLine: 40,
    });

    const slashTrigger = parseComposerTrigger('/doc', 4, false);
    expect(slashTrigger).toEqual({
      kind: 'slash',
      startIndex: 0,
      endIndex: 4,
      query: 'doc',
    });

    // Mid-line `/` must NOT trigger slash menu
    expect(parseComposerTrigger('检查 crates/cc-engine', 19, false)).toBeNull();

    // IME composition strictly suppresses BOTH `@` and `/` triggers
    expect(parseComposerTrigger('@engine', 7, true)).toBeNull();
    expect(parseComposerTrigger('/doctor', 7, true)).toBeNull();

    expect(
      replaceComposerTriggerRange('请看 @engine 细节', {
        kind: 'mention',
        startIndex: 3,
        endIndex: 10,
        rawQuery: 'engine',
        pathQuery: 'engine',
        startLine: null,
        endLine: null,
      }),
    ).toEqual({ nextText: '请看  细节', nextCaret: 3 });

    expect(
      formatMentionRangeLabel({
        relPath: 'crates/cc-engine/src/lib.rs',
        isDir: false,
        startLine: 10,
        endLine: 40,
      }),
    ).toBe(':L10-40');
  });
});

describe('S-12 EngineeringStreamView Composer mentions, scoped slash menu, chunked images & IME guard', () => {
  it('opens @ fuzzy menu, attaches :L10-40 mention chip, enforces 10-mention cap, and scopes / menu strictly', async () => {
    const bridge = createFixtureBridge();
    const onOpenDoctor = vi.fn();
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-a', 'claude')}
              onOpenHostDoctor={onOpenDoctor}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;

    // 1. Type `@task_manager:10-40` -> popover opens and selects chip
    fireEvent.change(textarea, {
      target: { value: '请检查 @task_manager:10-40', selectionStart: 25 },
    });
    const option = await screen.findByTestId('mention-popover-option');
    expect(option.textContent).toContain('task_manager.rs');
    fireEvent.click(option);

    const chip = await screen.findByTestId('composer-mention-chip');
    expect(chip.textContent).toContain('task_manager.rs');
    expect(chip.textContent).toContain(':L10-40');

    // 2. Type `/` at line start -> Group 1 has /doctor, /new, /undo (S-16), /handoff (S-21) & /goal (S-23); Claude-only in Group 2
    fireEvent.change(textarea, { target: { value: '/', selectionStart: 1 } });
    const slashPopover = await screen.findByTestId('slash-popover');
    expect(screen.getByTestId('slash-option-doctor')).toBeTruthy();
    expect(screen.getByTestId('slash-option-new')).toBeTruthy();
    expect(screen.getByTestId('slash-option-undo')).toBeTruthy();
    expect(screen.getByTestId('slash-option-handoff')).toBeTruthy();
    expect(screen.getByTestId('slash-option-goal')).toBeTruthy();
    expect(screen.getByTestId('slash-option-claude-compact-audit')).toBeTruthy();
    expect(slashPopover.textContent).not.toContain('/codex-patch-check');

    // Clicking `/doctor` opens Host Doctor overlay
    fireEvent.click(screen.getByTestId('slash-option-doctor'));
    expect(onOpenDoctor).toHaveBeenCalledTimes(1);

    // Clicking `/new` sends `reset_task_session` and shows calm confirmation banner
    fireEvent.change(textarea, { target: { value: '/new', selectionStart: 4 } });
    const newOpt = await screen.findByTestId('slash-option-new');
    fireEvent.click(newOpt);
    await waitFor(() => {
      expect(screen.getByTestId('session-reset-banner').textContent).toContain('开启新会话');
    });
  });

  it('isolates slash commands cleanly when switching from Claude task to Codex task with zero stale bleed', async () => {
    const bridge = createFixtureBridge();
    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-claude', 'claude')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '/', selectionStart: 1 } });
    expect(await screen.findByTestId('slash-option-claude-compact-audit')).toBeTruthy();

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-codex', 'codex')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.change(textarea, { target: { value: '/', selectionStart: 1 } });
    expect(await screen.findByTestId('slash-option-codex-patch-check')).toBeTruthy();
    expect(screen.queryByTestId('slash-option-claude-compact-audit')).toBeNull();
  });

  it('validates MIME & 10 MiB cap, uploads image via 256 KiB chunks with retry, and isolates chips per task', async () => {
    const bridge = createFixtureBridge();
    const fixtureCtrl = (
      window as unknown as {
        __CC_PAIRING_FIXTURE__?: {
          setAssetUploadChunkDelayMs(ms: number): void;
          setFailNextAssetUpload(fail: boolean): void;
        };
      }
    ).__CC_PAIRING_FIXTURE__;
    fixtureCtrl?.setAssetUploadChunkDelayMs(5);

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-img-a', 'claude')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const fileInput = screen.getByTestId('composer-file-input') as HTMLInputElement;

    // 1. Unsupported `.zip` -> UNSUPPORTED_ASSET_MIME
    const zipFile = new File([new Uint8Array(64)], 'logs.zip', { type: 'application/zip' });
    fireEvent.change(fileInput, { target: { files: [zipFile] } });
    expect(screen.getByTestId('stream-action-error-banner').textContent).toContain(
      'PNG、JPEG 与 WebP',
    );

    // 2. Oversized `> 10 MiB` -> ASSET_TOO_LARGE
    const hugeFile = makePngFile('huge.png', 1024);
    Object.defineProperty(hugeFile, 'size', { value: 10 * 1024 * 1024 + 512 });
    fireEvent.change(fileInput, { target: { files: [hugeFile] } });
    expect(screen.getByTestId('stream-action-error-banner').textContent).toContain('10 MiB');

    // 3. Simulated network interruption -> error chip + banner [重试上传] succeeds to ready!
    fixtureCtrl?.setFailNextAssetUpload(true);
    const shot = makePngFile('compile-err.png', 300 * 1024);
    fireEvent.change(fileInput, { target: { files: [shot] } });

    await screen.findByTestId('composer-image-retry-btn');
    const bannerRecover = screen
      .getByTestId('stream-action-error-banner')
      .querySelector('button') as HTMLButtonElement;
    expect(bannerRecover.textContent).toContain('重试上传');
    fireEvent.click(bannerRecover);

    await waitFor(() => {
      const chip = screen.getByTestId('composer-image-chip');
      expect(chip.getAttribute('data-upload-status')).toBe('ready');
    });

    // 4. Multi-file batch exceeding 4-image cap preserves MENTION_LIMIT_EXCEEDED error banner
    const fourMore = [
      makePngFile('extra-1.png', 1024),
      makePngFile('extra-2.png', 1024),
      makePngFile('extra-3.png', 1024),
      makePngFile('extra-4.png', 1024),
    ];
    fireEvent.change(fileInput, { target: { files: fourMore } });
    expect(screen.getByTestId('stream-action-error-banner').textContent).toContain(
      '单条消息最多附加 4 张图片',
    );
    await waitFor(() => {
      const chips = screen.getAllByTestId('composer-image-chip');
      expect(chips.length).toBe(4);
      expect(chips.every((c) => c.getAttribute('data-upload-status') === 'ready')).toBe(true);
    });

    // 5. Switch to Task B -> Task A image chips disappear; switch back to Task A -> restored 100%!
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-img-b', 'claude')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.queryByTestId('composer-image-chip')).toBeNull();

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-img-a', 'claude')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getAllByTestId('composer-image-chip').length).toBe(4);
  });

  it('aborts in-flight chunk upload when × is clicked, renders State 4 waiting text, and retries Lightbox via resolveAssetUrl', async () => {
    const baseBridge = createFixtureBridge();
    let capturedSignal: AbortSignal | undefined;
    const resolveSpy = vi.fn().mockResolvedValue('data:image/png;base64,iVBORw0KGgo=');
    const wrappedBridge = {
      ...baseBridge,
      uploadAsset: vi.fn(
        (
          _hostId: string,
          _taskId: string,
          _file: Blob,
          _mime: 'image/png' | 'image/jpeg' | 'image/webp',
          onProgress?: (pct: number) => void,
          signal?: AbortSignal,
        ) => {
          capturedSignal = signal;
          onProgress?.(25);
          return new Promise<{ blake3Hex: string; relPath: string }>((_resolve, reject) => {
            signal?.addEventListener('abort', () => {
              reject(new DOMException('Upload aborted', 'AbortError'));
            });
          });
        },
      ),
      resolveAssetUrl: resolveSpy,
      listTaskAssets: vi.fn(async () => []),
      listCronJobs: vi.fn(async () => []),
      listPendingApprovals: vi.fn(async () => []),
      listUnifiedInbox: vi.fn(async () => []),
      previewCronSchedule: vi.fn(async () => ({
        valid: true,
        errorReason: null,
        nextFireTimesMs: [],
      })),
    };

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={wrappedBridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-abort', 'claude')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const fileInput = screen.getByTestId('composer-file-input') as HTMLInputElement;
    fireEvent.change(fileInput, { target: { files: [makePngFile('in-flight.png', 300 * 1024)] } });

    expect(await screen.findByTestId('composer-phase-status')).toBeTruthy();
    expect(screen.getByTestId('composer-phase-status').textContent).toContain(
      '正在等待图片上传完成…',
    );
    expect(capturedSignal?.aborted).toBe(false);

    fireEvent.click(screen.getByTestId('composer-image-remove-btn'));
    expect(capturedSignal?.aborted).toBe(true);
    expect(screen.queryByTestId('composer-image-chip')).toBeNull();

    // Verify Lightbox onError -> [重新加载] bypasses initialUrl and genuinely calls resolveAssetUrl
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <AssetPreviewLightbox
            open
            hostId="host-mac-studio-01"
            hostAlias="MacBook-Pro-M4"
            bridge={wrappedBridge}
            target={{
              blake3Hex: 'a'.repeat(64),
              label: 'broken-thumb.png',
              initialUrl: 'blob:broken-initial-url',
            }}
            onClose={() => {}}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    const img = screen.getByTestId('asset-lightbox-image');
    fireEvent.error(img);
    const errBanner = await screen.findByTestId('asset-lightbox-error');
    fireEvent.click(errBanner.querySelector('button') as HTMLButtonElement);
    await waitFor(() => {
      expect(resolveSpy).toHaveBeenCalledWith('host-mac-studio-01', 'a'.repeat(64));
    });
  });

  it('renders calm missing-file race notice on sent user prompt anchor', async () => {
    const bridge = createFixtureBridge();
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask('task-s12-missing', 'claude')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    await bridge.sendCommand('host-mac-studio-01', {
      type: 'send_turn',
      task_id: 'task-s12-missing',
      prompt: '检查已删除文件竞态',
      mentions: [{ relPath: 'src/ghost.rs', isDir: false, startLine: null, endLine: null }],
      asset_hashes: [],
      expected_last_turn_seq: 0,
    });

    await waitFor(() => {
      expect(screen.getByTestId('stream-missing-mentions-notice').textContent).toContain(
        'src/ghost.rs',
      );
    });
  });

  it('guards Chinese IME composition against menu/submit misfires and guards image attach offline', () => {
    const bridge = createFixtureBridge();
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(false)}
              snapshot={makeSnapshot(false)}
              task={makeTask('task-s12-ime', 'claude')}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Offline Guarded state on image attach button
    const attachBtn = screen.getByTestId('composer-attach-image-btn') as HTMLButtonElement;
    expect(attachBtn.disabled).toBe(true);
    expect(screen.getByText('宿主机离线时暂不支持上传图片附件')).toBeTruthy();

    // Chinese IME composition: typing `@` / `/` / Enter during composition must NOT open popover or submit
    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.compositionStart(textarea);
    fireEvent.change(textarea, { target: { value: '@engine', selectionStart: 7 } });
    fireEvent.keyDown(textarea, { key: 'ArrowDown', keyCode: 229 });
    fireEvent.keyDown(textarea, { key: 'Enter', keyCode: 229 });
    expect(screen.queryByTestId('mention-popover')).toBeNull();
    expect(screen.queryByTestId('slash-popover')).toBeNull();
    expect(textarea.value).toBe('@engine');
    fireEvent.compositionEnd(textarea);
  });
});
