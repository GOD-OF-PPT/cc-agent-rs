import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { OverlayStackProvider } from '../../../design-system';
import type { ClientBridge } from '../../../bridge/types';
import type {
  AppError,
  EventEnvelope,
  HostConnectionSnapshot,
  OfflineQueueItem,
  TaskAssetSummary,
  TaskDetail,
} from '../../../bridge/generated';
import {
  applyLiveEventBatch,
  createEmptyStreamState,
  toggleDesignAssetCardBlock,
  type DesignAssetBlock,
} from '../../stream/streamReducer';
import {
  CODEX_UNAVAILABLE_FALLBACK_COPY,
  DesignAssetStreamCard,
  DesignGalleryPanel,
  DesignPreviewOverlay,
  GenerateDesignOverlay,
  StickyDesignBanner,
  readDesignPromptDraft,
  validateDesignPrompt,
  validateDesignUploadFile,
  writeDesignPromptDraft,
} from '..';

function makeTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: 'host-mac',
    taskId: 'task-s27-001',
    projectId: 'proj-1',
    title: 'GAS-03 零 Key 多模态设计稿闭环',
    workMode: 'worktree',
    status: 'running',
    lastTurnSeq: 2,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s27-design',
    baseBranch: 'main',
    worktreePath: '/tmp/wt/s27',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_005_000,
    ...overrides,
  };
}

function makeAsset(overrides: Partial<TaskAssetSummary> = {}): TaskAssetSummary {
  return {
    taskId: 'task-s27-001',
    blake3Hex: 'a9c4e7b201f6835d2a9e4c7018b3f56a9d2e4c8017b5f3a6d9c2e80417a5b3f6',
    kind: 'design_mockup',
    mime: 'image/png',
    relPath:
      '.agents/task/assets/a9c4e7b201f6835d2a9e4c7018b3f56a9d2e4c8017b5f3a6d9c2e80417a5b3f6.png',
    byteLen: 162_840,
    width: 1440,
    height: 900,
    role: 'designer',
    state: 'pending',
    prompt: '极简线性工坊风深色双栏控制台界面',
    createdAtMs: 1_760_000_010_000,
    ...overrides,
  };
}

function makeHealthySnapshot(): HostConnectionSnapshot {
  return {
    hostId: 'host-mac',
    hostAlias: 'Mac Studio',
    phase: 'ready',
    routeTier: 'tier0_ipc',
    rttUs: 120,
    relayReachable: true,
    lastEventSeq: 1,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: 8 * 1024 * 1024,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: false,
    },
    statusError: null,
  };
}

function makeMockBridge(overrides: Partial<ClientBridge> = {}): ClientBridge {
  return {
    mode: 'desktop_tauri',
    listHosts: vi.fn(async () => []),
    listAuthorizedClients: vi.fn(async () => []),
    getConnectionSnapshot: vi.fn(async () => makeHealthySnapshot()),
    reconnectHostNow: vi.fn(async () => makeHealthySnapshot()),
    listOfflineQueue: vi.fn(async () => []),
    startPairingHandshake: vi.fn(),
    abortPairingHandshake: vi.fn(),
    getHostDoctor: vi.fn(),
    getSecurityPosture: vi.fn(),
    previewV1ProjectImport: vi.fn(),
    getBurnInCutoverReport: vi.fn(),
    getSelfEvolutionSnapshot: vi.fn(),
    listLearningRevisions: vi.fn(async () => []),
    getOptimizationConsoleSnapshot: vi.fn(),
    initOptimizationFeatureTree: vi.fn(async () => ({ clientCmdId: 'cmd-opt-init', queuedOffline: false })),
    updateOptimizationConfig: vi.fn(async () => ({ clientCmdId: 'cmd-opt-cfg', queuedOffline: false })),
    startOptimizationRun: vi.fn(async () => ({ clientCmdId: 'cmd-opt-run', queuedOffline: false })),
    getOptimizationDiff: vi.fn(),
    approveOptimizationMerge: vi.fn(async () => ({ clientCmdId: 'cmd-opt-approve', queuedOffline: false })),
    discardOptimizationRun: vi.fn(async () => ({ clientCmdId: 'cmd-opt-discard', queuedOffline: false })),
    submitOptimizationFeedback: vi.fn(async () => ({ clientCmdId: 'cmd-opt-fb', queuedOffline: false })),
    getEffectiveSettings: vi.fn(),
    getTaskDetail: vi.fn(async () => makeTask()),
    listQuotas: vi.fn(async () => []),
    listTeamTemplates: vi.fn(async () => []),
    listExternalSessions: vi.fn(async () => []),
    previewExternalSession: vi.fn(),
    listProjects: vi.fn(async () => []),
    preflightProjectPath: vi.fn(),
    listTasks: vi.fn(async () => []),
    listTaskAssets: vi.fn(async () => []),
    listCronJobs: vi.fn(async () => []),
    listPendingApprovals: vi.fn(async () => []),
    listUnifiedInbox: vi.fn(async () => []),
    previewCronSchedule: vi.fn(async () => ({
      valid: true,
      errorReason: null,
      nextFireTimesMs: [],
    })),
    sendCommand: vi.fn(async () => ({ clientCmdId: 'cmd-1', queuedOffline: false })),
    subscribeEvents: vi.fn(() => () => {}),
    subscribePairingEvents: vi.fn(() => () => {}),
    subscribeConnectionEvents: vi.fn(() => () => {}),
    fetchEventsBefore: vi.fn(async () => []),
    searchWorkspaceFiles: vi.fn(async () => []),
    listSlashCommands: vi.fn(async () => []),
    uploadAsset: vi.fn(async () => ({
      blake3Hex: '11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff',
      relPath:
        '.agents/task/assets/input-11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff.png',
    })),
    listChangedFiles: vi.fn(async () => []),
    listDiffComments: vi.fn(async () => []),
    getDiffViewport: vi.fn(),
    resolveAssetUrl: vi.fn(async () => 'data:image/png;base64,iVBORw0KGgo='),
    readTaskArtifact: vi.fn(async () => ''),
    searchGlobal: vi.fn(async () => ({ hits: [], offlinePartial: false })),
    openInExternalIde: vi.fn(async () => {}),
    previewWorktreeGc: vi.fn(async () => []),
    openPty: vi.fn(),
    ...overrides,
  };
}

describe('S-27 Zero-Key Multimodal Design Pipeline (GAS-03)', () => {
  afterEach(() => {
    vi.useRealTimers();
    localStorage.clear();
  });

  it('validates prompt min length and upload MIME / 10 MiB hard caps', () => {
    expect(validateDesignPrompt('   ')).toBe('请描述需要生成的界面布局与交互要素');
    expect(validateDesignPrompt('abc')).toBe('请描述需要生成的界面布局与交互要素');
    expect(validateDesignPrompt('极简暗色双栏面板')).toBeNull();

    const okPng = validateDesignUploadFile({ name: 'ui.png', type: 'image/png', size: 1024 });
    expect(okPng).toEqual({ ok: true, mime: 'image/png' });

    const badMime = validateDesignUploadFile({
      name: 'doc.pdf',
      type: 'application/pdf',
      size: 1024,
    });
    expect(badMime.ok).toBe(false);
    if (!badMime.ok) expect(badMime.code).toBe('UNSUPPORTED_ASSET_MIME');

    const tooBig = validateDesignUploadFile({
      name: 'huge.webp',
      type: 'image/webp',
      size: 10 * 1024 * 1024 + 1,
    });
    expect(tooBig.ok).toBe(false);
    if (!tooBig.ok) expect(tooBig.code).toBe('ASSET_TOO_LARGE');
  });

  it('GenerateDesignOverlay enforces ZERO API Key inputs, 200ms preflight, hostId:taskId draft isolation, >5s cancel-restore & Codex unavailable fallback', async () => {
    vi.useFakeTimers();
    const onSwitchToUpload = vi.fn();
    const onOpenDoctor = vi.fn();
    let rejectGen: ((err: AppError) => void) | null = null;
    const onGenerate = vi.fn(
      () =>
        new Promise<void>((_res, rej) => {
          rejectGen = rej;
        }),
    );

    const { container } = render(
      <OverlayStackProvider>
        <GenerateDesignOverlay
          open
          onClose={vi.fn()}
          hostId="host-mac"
          hostAlias="Mac Studio"
          taskId="task-s27-001"
          isOffline={false}
          isTaskTerminal={false}
          existingAssets={[]}
          resolvedUrls={{}}
          onGenerate={onGenerate}
          onSwitchToUploadReference={onSwitchToUpload}
          onOpenHostDoctor={onOpenDoctor}
        />
      </OverlayStackProvider>,
    );

    // B-03 strict check: ZERO password or API Key input fields
    expect(container.querySelectorAll('input[type="password"]')).toHaveLength(0);
    expect(screen.queryByText(/OpenAI API Key/i)).toBeNull();
    expect(screen.getByTestId('design-zero-key-note').textContent).toContain('零 API Key');

    // 200ms debounced preflight on short prompt
    const promptInput = screen.getByTestId('generate-design-prompt-input') as HTMLTextAreaElement;
    fireEvent.change(promptInput, { target: { value: '短' } });
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect(screen.getByRole('alert').textContent).toContain('请描述需要生成的界面布局与交互要素');

    // Valid prompt persists scoped draft
    const validPrompt = '工业暗色双栏工作台，包含右栏高清设计稿画廊与底部操作栏';
    fireEvent.change(promptInput, { target: { value: validPrompt } });
    expect(readDesignPromptDraft('host-mac', 'task-s27-001')).toBe(validPrompt);

    // Submit -> 0-150ms silent lock -> 150ms inline copy -> >5s cancel & restore draft
    fireEvent.click(screen.getByTestId('generate-design-confirm-btn'));
    expect(screen.queryByTestId('generate-design-stage-row')).toBeNull();
    act(() => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('generate-design-stage-row').textContent).toContain(
      '正在通过宿主机 Codex 订阅零 Key 生成设计稿…',
    );
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('generate-design-cancel-restore-btn')).toBeTruthy();
    fireEvent.click(screen.getByTestId('generate-design-cancel-restore-btn'));
    expect(promptInput.value).toBe(validPrompt);

    // Re-submit & fail with HARNESS_AUTH_EXPIRED -> zero-Key fallback banner to local upload
    fireEvent.click(screen.getByTestId('generate-design-confirm-btn'));
    await act(async () => {
      rejectGen?.({
        code: 'HARNESS_AUTH_EXPIRED',
        hostId: 'Mac Studio',
        harness: 'codex',
        summary: CODEX_UNAVAILABLE_FALLBACK_COPY,
        recovery: { kind: 'upload_reference_mockup', label: '上传参考设计稿' },
      });
    });
    expect(screen.getByTestId('generate-design-error-banner').textContent).toContain(
      CODEX_UNAVAILABLE_FALLBACK_COPY,
    );
    expect(promptInput.value).toBe(validPrompt);
    fireEvent.click(screen.getByRole('button', { name: '上传参考设计稿' }));
    expect(onSwitchToUpload).toHaveBeenCalledTimes(1);

    writeDesignPromptDraft('host-mac', 'task-s27-001', '');
  });

  it('DesignGalleryPanel renders Empty, VirtualList at >50 assets, and rejects invalid upload MIME with 0 backend calls', async () => {
    const bridge = makeMockBridge();
    const task = makeTask();
    const onRegisterMockup = vi.fn(async () => {});

    const { rerender } = render(
      <OverlayStackProvider>
        <BridgeProvider bridge={bridge}>
          <DesignGalleryPanel
            hostId="host-mac"
            hostAlias="Mac Studio"
            task={task}
            assets={[]}
            loading={false}
            loadError={null}
            isOffline={false}
            offlineQueue={[]}
            onRetryLoad={vi.fn()}
            onGenerateDesign={vi.fn(async () => {})}
            onRegisterMockup={onRegisterMockup}
            onAdoptAsset={vi.fn(async () => ({ clientCmdId: 'c1', queuedOffline: false }))}
          />
        </BridgeProvider>
      </OverlayStackProvider>,
    );

    expect(screen.getByTestId('design-gallery-empty').textContent).toContain(
      '当前任务暂无视觉设计稿，可通过宿主机 Codex 订阅零 Key 生成或直接上传参考图',
    );

    // Uploading invalid MIME is rejected immediately in UI with 0 bridge calls
    const fileInput = screen.getByTestId('design-upload-file-input');
    const badFile = new File(['hello'], 'notes.txt', { type: 'text/plain' });
    fireEvent.change(fileInput, { target: { files: [badFile] } });
    expect(screen.getByTestId('design-panel-error-banner').textContent).toContain('仅支持上传 PNG');
    expect(bridge.uploadAsset).not.toHaveBeenCalled();

    // > 50 design mockups automatically switches to <VirtualList />
    const manyAssets: TaskAssetSummary[] = Array.from({ length: 55 }, (_, i) => {
      const h = `${i.toString(16).padStart(4, '0')}`.repeat(16);
      return makeAsset({
        blake3Hex: h,
        relPath: `.agents/task/assets/${h}.png`,
        state: i === 0 ? 'adopted' : 'pending',
        prompt: `设计稿方案 #${i + 1}`,
      });
    });

    rerender(
      <OverlayStackProvider>
        <BridgeProvider bridge={bridge}>
          <DesignGalleryPanel
            hostId="host-mac"
            hostAlias="Mac Studio"
            task={task}
            assets={manyAssets}
            loading={false}
            loadError={null}
            isOffline={false}
            offlineQueue={[]}
            onRetryLoad={vi.fn()}
            onGenerateDesign={vi.fn(async () => {})}
            onRegisterMockup={onRegisterMockup}
            onAdoptAsset={vi.fn(async () => ({ clientCmdId: 'c1', queuedOffline: false }))}
          />
        </BridgeProvider>
      </OverlayStackProvider>,
    );
    expect(screen.getByTestId('design-gallery-virtual-list')).toBeTruthy();
  });

  it('streamReducer enforces CS-05 never-collapse on Pending design cards and converges calmly when adopted from another device', () => {
    const hash = makeAsset().blake3Hex;
    const pendingEv: EventEnvelope = {
      hostId: 'host-mac',
      eventSeq: 10,
      projectId: 'proj-1',
      taskId: 'task-s27-001',
      sessionId: 'sess-des',
      tsMs: 1_760_000_010_000,
      causalityCmdId: null,
      event: {
        kind: 'asset_produced',
        blake3_hex: hash,
        role: 'designer',
        mime: 'image/png',
        rel_path: `.agents/task/assets/${hash}.png`,
        byte_len: 162_840,
        width: 1440,
        height: 900,
        state: 'pending',
        prompt: '暗色双栏设计稿',
      },
    };

    let state = applyLiveEventBatch(createEmptyStreamState(), [pendingEv], 'Mac Studio');
    expect(state.blocks).toHaveLength(1);
    const block = state.blocks[0] as DesignAssetBlock;
    expect(block.kind).toBe('design_asset');
    expect(block.state).toBe('pending');
    expect(block.expanded).toBe(true);

    // CS-05: Attempting to collapse a Pending design card MUST keep expanded === true
    state = toggleDesignAssetCardBlock(state, block.id);
    expect((state.blocks[0] as DesignAssetBlock).expanded).toBe(true);

    // Remote iPhone adopts the same asset -> updates in-place calmly to Adopted
    const adoptedEv: EventEnvelope = {
      hostId: 'host-mac',
      eventSeq: 11,
      projectId: 'proj-1',
      taskId: 'task-s27-001',
      sessionId: 'sess-des',
      tsMs: 1_760_000_020_000,
      causalityCmdId: null,
      event: {
        kind: 'asset_produced',
        blake3_hex: hash,
        role: 'designer',
        mime: 'image/png',
        rel_path: `.agents/task/assets/${hash}.png`,
        byte_len: 162_840,
        width: 1440,
        height: 900,
        state: 'adopted',
        prompt: '暗色双栏设计稿',
      },
    };
    state = applyLiveEventBatch(state, [adoptedEv], 'Mac Studio');
    expect(state.blocks).toHaveLength(1);
    const adoptedBlock = state.blocks[0] as DesignAssetBlock;
    expect(adoptedBlock.state).toBe('adopted');

    // Once resolved (Adopted), manual toggle works and honors userToggled = true
    state = toggleDesignAssetCardBlock(state, adoptedBlock.id);
    expect((state.blocks[0] as DesignAssetBlock).expanded).toBe(false);
    expect((state.blocks[0] as DesignAssetBlock).userToggled).toBe(true);
  });

  it('DesignAssetStreamCard, DesignPreviewOverlay & StickyDesignBanner enforce Reject/View-left Adopt-right and Offline-Queued revoke', () => {
    const asset = makeAsset();
    const queuedItem: OfflineQueueItem = {
      clientCmdId: 'cmd-off-1',
      hostId: 'host-mac',
      taskId: 'task-s27-001',
      summaryLabel: `采用设计稿（${asset.blake3Hex.slice(0, 10)}）`,
      byteLen: 512,
      createdAtMs: 1_760_000_030_000,
      expiresAtMs: 1_760_000_090_000,
    };
    const onRevoke = vi.fn();

    render(
      <OverlayStackProvider>
        <DesignAssetStreamCard
          hostAlias="Mac Studio"
          blake3Hex={asset.blake3Hex}
          relPath={asset.relPath}
          mime={asset.mime}
          byteLen={asset.byteLen}
          width={asset.width}
          height={asset.height}
          role={asset.role}
          state="pending"
          prompt={asset.prompt}
          resolvedUrl="data:image/png;base64,iVBORw0KGgo="
          expanded={false}
          highlighted={false}
          isTaskTerminal={false}
          isOffline
          offlineQueueItem={queuedItem}
          onToggleExpand={vi.fn()}
          onOpenPreview={vi.fn()}
          onAdopt={vi.fn(async () => ({ clientCmdId: 'cmd-off-1', queuedOffline: true }))}
          onRevokeOfflineCmd={onRevoke}
        />
        <DesignPreviewOverlay
          open
          onClose={vi.fn()}
          hostAlias="Mac Studio"
          asset={asset}
          resolvedUrl="data:image/png;base64,iVBORw0KGgo="
          urlLoading={false}
          urlError={null}
          onRetryResolveUrl={vi.fn()}
          isTaskTerminal={false}
          isOffline={false}
          offlineQueueItem={null}
          onAdoptDecision={vi.fn(async () => ({ clientCmdId: 'c2', queuedOffline: false }))}
        />
        <StickyDesignBanner
          blake3Hex={asset.blake3Hex}
          pendingCount={1}
          isTaskTerminal={false}
          isOfflineQueued={false}
          submitPhase="idle"
          onJumpToDesign={vi.fn()}
          onAdoptDesign={vi.fn()}
          onQueueOffline={vi.fn()}
          onCancelSlow={vi.fn()}
        />
      </OverlayStackProvider>,
    );

    // Pending stream card ignores expanded={false} (CS-05) & shows offline revoke bar
    expect(screen.getByTestId('design-stream-offline-queued').textContent).toContain(
      '宿主机离线，设计稿采用裁决已加密暂存至离线信箱',
    );
    fireEvent.click(screen.getByTestId('design-stream-offline-revoke-btn'));
    expect(onRevoke).toHaveBeenCalledWith('cmd-off-1');

    // Explicit width/height on preview image (zero CLS)
    const previewImg = screen.getByTestId('design-preview-img');
    expect(previewImg.getAttribute('width')).toBe('1440');
    expect(previewImg.getAttribute('height')).toBe('900');

    // Sticky banner renders jump & adopt controls
    expect(screen.getByTestId('sticky-design-jump-btn')).toBeTruthy();
    expect(screen.getByTestId('sticky-design-adopt-btn')).toBeTruthy();
  });

  it('recognizes backend local_reference mockups, filters Composer user_input_image out of gallery, and guards footer cancel when dirty', () => {
    const bridge = makeMockBridge();
    const task = makeTask();
    const composerScreenshot = makeAsset({
      blake3Hex: 'c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0',
      kind: 'user_input_image',
      relPath: '.agents/task/assets/input-c0c0.png',
      state: 'ready',
    });
    const localMockup = makeAsset({
      blake3Hex: 'd1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1',
      kind: 'design_mockup',
      relPath: '.agents/task/assets/d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1.png',
      role: { custom: 'local_reference' },
      state: 'pending',
    });

    const { rerender } = render(
      <OverlayStackProvider>
        <BridgeProvider bridge={bridge}>
          <DesignGalleryPanel
            hostId="host-mac"
            hostAlias="Mac Studio"
            task={task}
            assets={[composerScreenshot]}
            loading={false}
            loadError={null}
            isOffline={false}
            offlineQueue={[]}
            onRetryLoad={vi.fn()}
            onGenerateDesign={vi.fn(async () => {})}
            onRegisterMockup={vi.fn(async () => {})}
            onAdoptAsset={vi.fn(async () => ({ clientCmdId: 'c1', queuedOffline: false }))}
          />
        </BridgeProvider>
      </OverlayStackProvider>,
    );
    // Composer screenshot alone MUST still show EmptyState for design mockups
    expect(screen.getByTestId('design-gallery-empty')).toBeTruthy();

    rerender(
      <OverlayStackProvider>
        <BridgeProvider bridge={bridge}>
          <DesignGalleryPanel
            hostId="host-mac"
            hostAlias="Mac Studio"
            task={task}
            assets={[composerScreenshot, localMockup]}
            loading={false}
            loadError={null}
            isOffline={false}
            offlineQueue={[]}
            onRetryLoad={vi.fn()}
            onGenerateDesign={vi.fn(async () => {})}
            onRegisterMockup={vi.fn(async () => {})}
            onAdoptAsset={vi.fn(async () => ({ clientCmdId: 'c1', queuedOffline: false }))}
          />
        </BridgeProvider>
      </OverlayStackProvider>,
    );
    expect(screen.getByTestId('design-gallery-summary').textContent).toContain('共 1 张设计稿');
    expect(screen.getByTestId('design-gallery-card-d1d1d1d1d1').textContent).toContain('本地参考图');

    // Footer [取消] button triggers isDirty confirmation guard instead of silently closing
    const onClose = vi.fn();
    render(
      <OverlayStackProvider>
        <GenerateDesignOverlay
          open
          onClose={onClose}
          hostId="host-mac"
          hostAlias="Mac Studio"
          taskId="task-s27-001"
          isOffline={false}
          isTaskTerminal={false}
          existingAssets={[composerScreenshot, localMockup]}
          resolvedUrls={{}}
          onGenerate={vi.fn(async () => {})}
          onSwitchToUploadReference={vi.fn()}
        />
      </OverlayStackProvider>,
    );
    fireEvent.change(screen.getByTestId('generate-design-prompt-input'), {
      target: { value: '未提交的脏草稿描述' },
    });
    fireEvent.click(screen.getByTestId('generate-design-close-btn'));
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: '放弃修改' })).toBeTruthy();
  });

  it('DesignPreviewOverlay retries the exact failed Reject action (never inverting to Adopt) and falls back on img onError', async () => {
    const asset = makeAsset();
    const onAdoptDecision = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'INTERNAL_ERROR',
        hostId: 'Mac Studio',
        harness: null,
        summary: '模拟淘汰失败',
        recovery: { kind: 'retry_operation', label: '重试操作' },
      })
      .mockResolvedValueOnce({ clientCmdId: 'c-retry', queuedOffline: false });
    const onRetryUrl = vi.fn();

    render(
      <OverlayStackProvider>
        <DesignPreviewOverlay
          open
          onClose={vi.fn()}
          hostAlias="Mac Studio"
          asset={asset}
          resolvedUrl="cc-asset://broken"
          urlLoading={false}
          urlError={null}
          onRetryResolveUrl={onRetryUrl}
          isTaskTerminal={false}
          isOffline={false}
          offlineQueueItem={null}
          onAdoptDecision={onAdoptDecision}
        />
      </OverlayStackProvider>,
    );

    // 1) Simulate <img onError> -> shows retryable placeholder
    fireEvent.error(screen.getByTestId('design-preview-img'));
    expect(screen.getByTestId('design-preview-url-error')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '重试加载原图' }));
    expect(onRetryUrl).toHaveBeenCalledTimes(1);

    // 2) Failed Reject -> clicking Retry replays adopt: false (NOT adopt: true!)
    await act(async () => {
      fireEvent.click(screen.getByTestId('design-preview-reject-btn'));
    });
    expect(onAdoptDecision).toHaveBeenNthCalledWith(1, asset.blake3Hex, false, {
      preferOfflineMailbox: false,
    });
    expect(screen.getByTestId('design-preview-error-banner')).toBeTruthy();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '重试操作' }));
    });
    expect(onAdoptDecision).toHaveBeenNthCalledWith(2, asset.blake3Hex, false, {
      preferOfflineMailbox: false,
    });
  });
});
