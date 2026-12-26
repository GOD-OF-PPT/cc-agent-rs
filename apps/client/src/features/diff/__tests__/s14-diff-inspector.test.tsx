import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import type {
  AppError,
  ChangedFileSummary,
  ClientCommand,
  DiffCommentItem,
  DiffViewport,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  TaskDetail,
} from '../../../bridge/generated';
import type { ClientBridge } from '../../../bridge/types';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  DiffInspectorPanel,
  diffCommentsScopeKey,
  readPinnedDiffComments,
  type DiffInspectorPanelProps,
} from '../index';

function makeHost(overrides: Partial<HostSummary> = {}): HostSummary {
  return {
    hostId: 'host-mac-studio',
    alias: 'Mac-Studio-Local',
    osKind: 'macos',
    online: true,
    rttMs: 0,
    routeTier: 'tier0_ipc',
    lastEventSeq: 120,
    authorizedDeviceCount: 2,
    ...overrides,
  };
}

function makeSnapshot(overrides: Partial<HostConnectionSnapshot> = {}): HostConnectionSnapshot {
  return {
    hostId: 'host-mac-studio',
    hostAlias: 'Mac-Studio-Local',
    phase: 'ready',
    routeTier: 'tier0_ipc',
    rttUs: 100,
    lastEventSeq: 120,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: 8 * 1024 * 1024,
    clientProtocolMajor: 1,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 1,
      protocolMinor: 0,
      supportsTurnRollback: false,
      supportsRemoteClone: true,
      supportsRmcpTeam: false,
      supportsStr0mLan: false,
    },
    relayReachable: true,
    statusError: null,
    ...overrides,
  };
}

function makeTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: 'host-mac-studio',
    taskId: 'task-s14',
    projectId: 'proj-cc-agent-rs',
    title: '两阶段万行 Diff 与行内批注返工',
    workMode: 'worktree',
    status: 'under_review',
    lastTurnSeq: 1,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'feat/s14-diff',
    baseBranch: 'main',
    worktreePath: '/Users/gordon/workspace/cc-agent-rs/.worktrees/s14',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_001_000,
    ...overrides,
  };
}

const SAMPLE_FILES: ChangedFileSummary[] = [
  {
    relPath: 'crates/cc-engine/src/workspace_inspector.rs',
    status: 'M',
    additions: 1428,
    deletions: 909,
    isBinary: false,
    collapsedByDefault: false,
    blake3Hex: '1'.repeat(64),
  },
  {
    relPath: 'Cargo.lock',
    status: 'M',
    additions: 164,
    deletions: 12,
    isBinary: false,
    collapsedByDefault: true,
    blake3Hex: '2'.repeat(64),
  },
  {
    relPath: '.agents/preview/diff-architecture.png',
    status: 'A',
    additions: 0,
    deletions: 0,
    isBinary: true,
    collapsedByDefault: true,
    blake3Hex: '3'.repeat(64),
  },
];

function makeSampleViewport(relPath: string): DiffViewport {
  const lines = [
    `@@ -1,4 +1,5 @@ ${relPath}`,
    ' pub struct WorkspaceInspector {',
    '-    cache_size: usize,',
    '+    cache_size: usize, // BLAKE3 dirty cache',
    '+    stage1_lines: usize,',
    ' }',
  ];
  const tokens = [
    [{ text: lines[0], token: 'comment' }],
    [
      { text: 'pub ', token: 'keyword' },
      { text: 'struct ', token: 'keyword' },
      { text: 'WorkspaceInspector', token: 'type' },
      { text: ' {', token: 'plain' },
    ],
    [{ text: '    cache_size: usize,', token: 'plain' }],
    [
      { text: '    cache_size: usize, ', token: 'plain' },
      { text: '// BLAKE3 dirty cache', token: 'comment' },
    ],
    [{ text: '    stage1_lines: usize,', token: 'plain' }],
    [{ text: '}', token: 'plain' }],
  ];
  return {
    relPath,
    totalLines: lines.length,
    startLine: 0,
    lines,
    oldLineNumbers: [null, 1, 2, null, null, 3],
    newLineNumbers: [null, 1, null, 2, 3, 4],
    isBinary: false,
    collapsedByDefault: false,
    highlightedTokensJson: JSON.stringify(tokens),
  };
}

interface MockBridgeOptions {
  mode?: 'desktop_tauri' | 'mobile_pwa';
  files?: ChangedFileSummary[];
  comments?: DiffCommentItem[];
  getDiffViewport?: ClientBridge['getDiffViewport'];
  sendCommand?: ClientBridge['sendCommand'];
  openInExternalIde?: ClientBridge['openInExternalIde'];
}

function makeMockBridge(opts: MockBridgeOptions = {}): {
  bridge: ClientBridge;
  sentCommands: ClientCommand[];
  openedIdeCalls: Array<{ hostId: string; worktreePath: string; relPath?: string; lineNo?: number }>;
} {
  const sentCommands: ClientCommand[] = [];
  const openedIdeCalls: Array<{
    hostId: string;
    worktreePath: string;
    relPath?: string;
    lineNo?: number;
  }> = [];
  let cmdSeq = 1;

  const bridge: ClientBridge = {
    mode: opts.mode ?? 'desktop_tauri',
    listHosts: vi.fn(async () => [makeHost()]),
    getHostDoctor: vi.fn(async () => ({
      hostId: 'host-mac-studio',
      serviceActive: true,
      toolsJson: '[]',
      checkedAtMs: Date.now(),
      discoveredModels: [],
      channels: [],
    })),
    getSecurityPosture: vi.fn(async () => ({
      hostId: 'host-mac-studio',
      checkedAtMs: Date.now(),
      passedCount: 6,
      totalCount: 6,
      dataDirPath: '~/.cc-agent-rs',
      dataDirPermissionsTight: true,
      activeDeviceCount: 1,
      revokedDeviceCount: 0,
      checks: [],
    })),
    previewV1ProjectImport: vi.fn(async (hostId, manifestPath) => ({
      hostId,
      manifestPath,
      readOnlyVerified: true,
      candidates: [],
    })),
    getBurnInCutoverReport: vi.fn(async (hostId) => ({
      hostId,
      generatedAtMs: Date.now(),
      burninDaysElapsed: 7,
      isolationVerified: true,
      metrics: [],
      goldenScenarios: [],
      readyForCutover: false,
      signedOffAtMs: null,
      signedOffNote: null,
    })),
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
    getEffectiveSettings: vi.fn(
      async (): Promise<EffectiveSettings> => ({
        hostId: 'host-mac-studio',
        defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
        permissionLevel: 'supervised',
        disposalPolicy: 'create_pr',
        relayUrl: 'wss://relay.example.invalid',
        managedCloneRoot: '~/cc-agent-repos',
        dndStartHhmm: null,
        dndEndHhmm: null,
        dndTimezone: null,
        equivalenceGroups: [],
        quotaWarningPct: 80,
      }),
    ),
    listQuotas: vi.fn(async () => []),
    listTeamTemplates: vi.fn(async () => []),
    getTaskDetail: vi.fn(async () => makeTask()),
    listTasks: vi.fn(async () => [makeTask()]),
    listProjects: vi.fn(async () => []),
    preflightProjectPath: vi.fn(async () => ({
      normalizedPath: '.',
      exists: true,
      isGitRepo: true,
      detectedBranch: 'main',
      existingProjectId: null,
      suggestedName: 'repo',
    })),
    pickHostLocalDirectory: vi.fn(async () => null),
    startPairingHandshake: vi.fn(async () => {
      throw new Error('unused');
    }),
    abortPairingHandshake: vi.fn(async () => {}),
    listAuthorizedClients: vi.fn(async () => []),
    subscribePairingEvents: vi.fn(() => () => {}),
    getConnectionSnapshot: vi.fn(async () => makeSnapshot()),
    reconnectHostNow: vi.fn(async () => makeSnapshot()),
    listOfflineQueue: vi.fn(async () => []),
    subscribeConnectionEvents: vi.fn(() => () => {}),
    fetchEventsBefore: vi.fn(async () => []),
    sendCommand: vi.fn(async (hostId, command, options) => {
      sentCommands.push(command);
      if (opts.sendCommand) {
        return opts.sendCommand(hostId, command, options);
      }
      return {
        clientCmdId: `cmd-${cmdSeq++}`,
        queuedOffline: Boolean(options?.preferOfflineMailbox),
      };
    }),
    subscribeEvents: vi.fn(() => () => {}),
    searchWorkspaceFiles: vi.fn(async () => []),
    listSlashCommands: vi.fn(async () => []),
    uploadAsset: vi.fn(async () => ({ blake3Hex: '0'.repeat(64), relPath: '.agents/assets/a.png' })),
    listChangedFiles: vi.fn(async () => opts.files ?? SAMPLE_FILES),
    listDiffComments: vi.fn(async () => opts.comments ?? []),
    getDiffViewport: vi.fn(async (hostId, taskId, relPath, startLine, count) => {
      if (opts.getDiffViewport) {
        return opts.getDiffViewport(hostId, taskId, relPath, startLine, count);
      }
      return makeSampleViewport(relPath);
    }),
    resolveAssetUrl: vi.fn(async () => ''),
    listTaskAssets: vi.fn(async () => []),
    listCronJobs: vi.fn(async () => []),
    listPendingApprovals: vi.fn(async () => []),
    listUnifiedInbox: vi.fn(async () => []),
    previewCronSchedule: vi.fn(async () => ({
      valid: true,
      errorReason: null,
      nextFireTimesMs: [],
    })),
    readTaskArtifact: vi.fn(async () => '# Handoff'),
    listExternalSessions: vi.fn(async () => []),
    previewExternalSession: vi.fn(async () => {
      throw new Error('unused');
    }),
    searchGlobal: vi.fn(async () => ({ hits: [], offlinePartial: false })),
    openInExternalIde: vi.fn(async (hostId, worktreePath, relPath, lineNo) => {
      openedIdeCalls.push({ hostId, worktreePath, relPath, lineNo });
      if (opts.openInExternalIde) {
        return opts.openInExternalIde(hostId, worktreePath, relPath, lineNo);
      }
    }),
    previewWorktreeGc: vi.fn(async () => []),
    openPty: vi.fn(async () => ({ write() {}, resize() {}, close() {} })),
  };

  return { bridge, sentCommands, openedIdeCalls };
}

function renderPanel(
  bridge: ClientBridge,
  props: Partial<DiffInspectorPanelProps> = {},
) {
  const onOpenIdeSettings = props.onOpenIdeSettings ?? vi.fn();
  const onReworkSubmitted = props.onReworkSubmitted ?? vi.fn();
  const fullProps: DiffInspectorPanelProps = {
    host: makeHost(),
    snapshot: makeSnapshot(),
    task: makeTask(),
    isMobile: false,
    onOpenIdeSettings,
    onReworkSubmitted,
    ...props,
  };
  const result = render(
    <ThemeProvider>
      <OverlayStackProvider>
        <BridgeProvider bridge={bridge}>
          <DiffInspectorPanel {...fullProps} />
        </BridgeProvider>
      </OverlayStackProvider>
    </ThemeProvider>,
  );
  return { ...result, onOpenIdeSettings, onReworkSubmitted, fullProps };
}

describe('S-14 DiffInspectorPanel 7-state matrix, inline comments & B-01 IDE guard', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  afterEach(() => {
    vi.useRealTimers();
    localStorage.clear();
  });

  it('renders Empty state with zero fake future tabs when worktree has no changed files', async () => {
    const { bridge } = makeMockBridge({ files: [] });
    renderPanel(bridge);

    await waitFor(() => {
      expect(screen.getByTestId('diff-empty-state')).toBeTruthy();
    });
    expect(screen.getByText('当前工作区暂无代码变更')).toBeTruthy();
    expect(
      screen.getByText('执行器修改文件或你在外部编辑器保存后，差异将实时呈现在此处。'),
    ).toBeTruthy();

    // CS-02 Zero-Stub: strictly zero future right-pane tabs
    expect(screen.queryByText('终端 PTY')).toBeNull();
    expect(screen.queryByText('团队与监督')).toBeNull();
    expect(screen.queryByText('设计稿')).toBeNull();
  });

  it('renders Loading skeleton after 150ms delay and transitions to semantic-highlighted Stage-1 viewport', async () => {
    vi.useFakeTimers();
    let resolveVp: ((vp: DiffViewport) => void) | null = null;
    const { bridge } = makeMockBridge({
      getDiffViewport: () =>
        new Promise<DiffViewport>((resolve) => {
          resolveVp = resolve;
        }),
    });

    renderPanel(bridge);

    // Flush listChangedFiles / listDiffComments microtasks
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    // Advance past 150ms threshold so Loading skeleton appears
    await act(async () => {
      vi.advanceTimersByTime(180);
    });
    expect(screen.getByTestId('diff-loading-skeleton')).toBeTruthy();
    expect(screen.getByText('正在计算文件差异…')).toBeTruthy();

    // Resolve Stage-1 viewport
    await act(async () => {
      resolveVp?.(makeSampleViewport('crates/cc-engine/src/workspace_inspector.rs'));
      await Promise.resolve();
    });

    expect(screen.queryByTestId('diff-loading-skeleton')).toBeNull();
    const list = screen.getByTestId('diff-virtual-list');
    // Semantic CSS token class rendered without inline hex styles
    const kwSpan = list.querySelector('.cc-syn-kw');
    expect(kwSpan).toBeTruthy();
    expect(kwSpan?.getAttribute('style')).toBeNull();
  });

  it('collapses Cargo.lock and binary .png by default and loads Cargo.lock on clicking 展开查看差异', async () => {
    const { bridge } = makeMockBridge();
    renderPanel(bridge);

    await waitFor(() => {
      expect(screen.getByTestId('diff-file-item-Cargo.lock')).toBeTruthy();
    });

    // Switch to binary file
    fireEvent.click(screen.getByTestId('diff-file-item-.agents/preview/diff-architecture.png'));
    expect(screen.getByText('二进制文件（已默认折叠）')).toBeTruthy();

    // Switch to Cargo.lock (collapsed by default with expand button)
    fireEvent.click(screen.getByTestId('diff-file-item-Cargo.lock'));
    expect(screen.getByTestId('diff-collapsed-notice-Cargo.lock')).toBeTruthy();
    const expandBtn = screen.getByTestId('diff-expand-collapsed-btn-Cargo.lock');
    expect(expandBtn.textContent).toContain('展开查看差异');

    fireEvent.click(expandBtn);
    await waitFor(() => {
      expect(screen.queryByTestId('diff-collapsed-notice-Cargo.lock')).toBeNull();
      expect(screen.getByTestId('diff-virtual-list')).toBeTruthy();
    });
  });

  it('enforces empty disabledReason, Escape isDirty guard, PinnedDraft persistence, delete, and batch rework', async () => {
    const { bridge, sentCommands } = makeMockBridge();
    const onReworkSubmitted = vi.fn();
    renderPanel(bridge, { onReworkSubmitted });

    await waitFor(() => {
      expect(screen.getByTestId('diff-add-comment-btn-2-new')).toBeTruthy();
    });

    // Open inline comment editor on new line 2
    fireEvent.click(screen.getByTestId('diff-add-comment-btn-2-new'));
    const saveBtn = screen.getByTestId('diff-comment-save-btn') as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    const saveReasonId = saveBtn.getAttribute('aria-describedby');
    expect(saveReasonId).toBeTruthy();
    expect(document.getElementById(saveReasonId!)?.textContent).toBe('请输入审阅意见内容');

    const textarea = screen.getByTestId('diff-comment-textarea');
    fireEvent.change(textarea, { target: { value: '请补充 BLAKE3 命中率测试' } });
    expect((screen.getByTestId('diff-comment-save-btn') as HTMLButtonElement).disabled).toBe(false);

    // Press Escape while dirty -> isDirty discard confirmation bar appears without destroying text
    fireEvent.keyDown(textarea, { key: 'Escape' });
    expect(screen.getByTestId('diff-comment-discard-confirm')).toBeTruthy();
    expect(screen.getByText('当前批注尚未保存，确认放弃？')).toBeTruthy();

    // Keep editing preserves draft body
    fireEvent.click(screen.getByTestId('diff-comment-keep-editing-btn'));
    expect((screen.getByTestId('diff-comment-textarea') as HTMLTextAreaElement).value).toBe(
      '请补充 BLAKE3 命中率测试',
    );

    // Save comment -> optimistic card, sticky bottom rework bar, PinnedDraft storage
    fireEvent.click(screen.getByTestId('diff-comment-save-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-batch-rework-bar')).toBeTruthy();
    });
    expect(screen.getByTestId('diff-batch-count').textContent).toBe('已批注 1 处');

    const stored = readPinnedDiffComments('host-mac-studio', 'task-s14');
    expect(stored).toHaveLength(1);
    expect(stored[0]?.body).toBe('请补充 BLAKE3 命中率测试');
    expect(localStorage.getItem(`cc-agent-diff-comments-v1:${diffCommentsScopeKey('host-mac-studio', 'task-s14')}`)).toContain(
      'inlineCommentsJson',
    );

    // Add a second comment and delete it
    fireEvent.click(screen.getByTestId('diff-add-comment-btn-3-new'));
    fireEvent.change(screen.getByTestId('diff-comment-textarea'), {
      target: { value: '临时备注（稍后删除）' },
    });
    fireEvent.click(screen.getByTestId('diff-comment-save-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-batch-count').textContent).toBe('已批注 2 处');
    });

    const deleteBtns = screen.getAllByRole('button', { name: '删除' });
    fireEvent.click(deleteBtns[1]!);
    await waitFor(() => {
      expect(screen.getByTestId('diff-batch-count').textContent).toBe('已批注 1 处');
    });
    expect(sentCommands.some((c) => c.type === 'delete_diff_comment')).toBe(true);

    // Batch rework submission
    fireEvent.click(screen.getByTestId('diff-batch-submit-btn'));
    await waitFor(() => {
      expect(onReworkSubmitted).toHaveBeenCalledTimes(1);
    });
    expect(sentCommands.some((c) => c.type === 'submit_diff_comments_batch')).toBe(true);
    expect(screen.queryByTestId('diff-batch-rework-bar')).toBeNull();
  });

  it('preserves open inline comment editor on concurrent WorkspaceDiffUpdated and shows non-disruptive refresh bar', async () => {
    const { bridge } = makeMockBridge();
    const { rerender, fullProps } = renderPanel(bridge, { workspaceDiffRev: 0 });

    await waitFor(() => {
      expect(screen.getByTestId('diff-add-comment-btn-2-new')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('diff-add-comment-btn-2-new'));
    const textarea = screen.getByTestId('diff-comment-textarea');
    fireEvent.change(textarea, { target: { value: '正在编辑中的关键审阅意见' } });

    // Trigger concurrent WorkspaceDiffUpdated while comment input is active
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <DiffInspectorPanel {...fullProps} workspaceDiffRev={1} />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('diff-stale-file-strip')).toBeTruthy();
    expect(screen.getByText('文件内容已更新')).toBeTruthy();
    expect((screen.getByTestId('diff-comment-textarea') as HTMLTextAreaElement).value).toBe(
      '正在编辑中的关键审阅意见',
    );

    fireEvent.click(screen.getByTestId('diff-refresh-stale-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('diff-stale-file-strip')).toBeNull();
    });
  });

  it('renders Offline-Queued banner and routes batch rework into offline mailbox when host is offline', async () => {
    const { bridge } = makeMockBridge({
      comments: [
        {
          commentId: 'cmt-offline-1',
          taskId: 'task-s14',
          relPath: 'crates/cc-engine/src/workspace_inspector.rs',
          lineNo: 2,
          side: 'new',
          body: '离线批注待打包',
          status: 'draft',
          createdAtMs: 1_760_000_000_000,
        },
      ],
      sendCommand: async () => ({ clientCmdId: 'offline-cmd-1', queuedOffline: true }),
    });

    renderPanel(bridge, {
      host: makeHost({ online: false, routeTier: 'offline' }),
      snapshot: makeSnapshot({ phase: 'offline', routeTier: 'offline' }),
    });

    await waitFor(() => {
      expect(screen.getByTestId('diff-offline-strip')).toBeTruthy();
    });
    expect(
      screen.getByText('宿主机离线 · 已展示上次同步快照，审阅意见可在上线后打包提交'),
    ).toBeTruthy();

    fireEvent.click(screen.getByTestId('diff-batch-submit-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-batch-offline-queued')).toBeTruthy();
    });
  });

  it('handles Desktop EXTERNAL_IDE_NOT_FOUND recovery, remote-host Guarded IDE button, and 0 IDE buttons on Mobile PWA (B-01)', async () => {
    const missingErr: AppError = {
      code: 'EXTERNAL_IDE_NOT_FOUND',
      hostId: 'Mac-Studio-Local',
      harness: null,
      summary: '未在本机找到已配置的 Zed，请检查安装路径或更换默认编辑器',
      recovery: { kind: 'open_ide_settings', label: '前往设置更换 IDE' },
    };
    const { bridge } = makeMockBridge({
      openInExternalIde: async () => {
        throw missingErr;
      },
    });
    const onOpenIdeSettings = vi.fn();
    const { unmount } = renderPanel(bridge, { onOpenIdeSettings });

    await waitFor(() => {
      expect(screen.getByTestId('diff-open-external-ide-btn')).toBeTruthy();
    });
    expect(screen.getByTestId('diff-open-external-ide-btn').textContent).toBe('在 Zed 中打开');
    expect(screen.getByTestId('diff-reveal-in-finder-btn').textContent).toBe('在 Finder 中显示');

    // Trigger EXTERNAL_IDE_NOT_FOUND -> ErrorBanner -> both [前往设置更换 IDE] and [在 Finder 中显示]
    let revealCount = 0;
    const { bridge: ideFallbackBridge, openedIdeCalls } = makeMockBridge({
      openInExternalIde: async (_hostId, worktreePath) => {
        if (!worktreePath.startsWith('reveal:')) {
          throw missingErr;
        }
        revealCount += 1;
      },
    });
    unmount();
    const fallbackView = renderPanel(ideFallbackBridge, { onOpenIdeSettings });
    await waitFor(() => {
      expect(screen.getByTestId('diff-open-external-ide-btn')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('diff-open-external-ide-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-ide-error-banner')).toBeTruthy();
    });
    const banner = screen.getByTestId('diff-ide-error-banner');
    const secondaryBtn = within(banner).getByRole('button', { name: '在 Finder 中显示' });
    fireEvent.click(secondaryBtn);
    await waitFor(() => {
      expect(revealCount).toBe(1);
    });
    expect(openedIdeCalls.some((c) => c.worktreePath.startsWith('reveal:'))).toBe(true);

    // Re-trigger error and verify primary recovery opens Settings
    fireEvent.click(screen.getByTestId('diff-open-external-ide-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-ide-error-banner')).toBeTruthy();
    });
    fireEvent.click(screen.getByRole('button', { name: '前往设置更换 IDE' }));
    expect(onOpenIdeSettings).toHaveBeenCalledTimes(1);
    fallbackView.unmount();

    // Remote host on Desktop -> Guarded disabledReason
    const remoteMock = makeMockBridge();
    const remoteView = renderPanel(remoteMock.bridge, {
      host: makeHost({
        hostId: 'host-win11-remote',
        alias: 'Win11-Workstation',
        osKind: 'windows',
        routeTier: 'tier2_p2p_quic',
      }),
      snapshot: makeSnapshot({
        hostId: 'host-win11-remote',
        hostAlias: 'Win11-Workstation',
        routeTier: 'tier2_p2p_quic',
      }),
    });
    await waitFor(() => {
      expect(screen.getByTestId('diff-open-external-ide-btn')).toBeTruthy();
    });
    const remoteBtn = screen.getByTestId('diff-open-external-ide-btn') as HTMLButtonElement;
    expect(remoteBtn.disabled).toBe(true);
    const remoteReasonId = remoteBtn.getAttribute('aria-describedby');
    expect(remoteReasonId).toBeTruthy();
    expect(document.getElementById(remoteReasonId!)?.textContent).toContain('Win11-Workstation');
    remoteView.unmount();

    // Mobile iOS PWA -> STRICTLY 0 IDE / Finder buttons in DOM (`B-01`)
    const mobileMock = makeMockBridge({ mode: 'mobile_pwa' });
    renderPanel(mobileMock.bridge, { isMobile: true });
    await waitFor(() => {
      expect(screen.getByTestId('diff-inspector-panel')).toBeTruthy();
    });
    expect(screen.queryByTestId('diff-desktop-ide-actions')).toBeNull();
    expect(screen.queryByTestId('diff-open-external-ide-btn')).toBeNull();
    expect(screen.queryByTestId('diff-reveal-in-finder-btn')).toBeNull();
    expect(screen.queryByText(/在 Zed 中打开|在 Finder 中显示/)).toBeNull();
  });

  it('supports editing an existing draft comment and enforces 3-phase batch rework timing envelope', async () => {
    vi.useFakeTimers();
    const batchResolver: {
      resolve: ((ack: { clientCmdId: string; queuedOffline: boolean }) => void) | null;
    } = { resolve: null };
    const { bridge, sentCommands } = makeMockBridge({
      comments: [
        {
          commentId: 'cmt-existing-1',
          taskId: 'task-s14',
          relPath: 'crates/cc-engine/src/workspace_inspector.rs',
          lineNo: 2,
          side: 'new',
          body: '初始批注内容',
          status: 'draft',
          createdAtMs: 1_760_000_000_000,
        },
      ],
      sendCommand: async (_hostId, cmd) => {
        if (cmd.type === 'submit_diff_comments_batch') {
          return new Promise((resolve) => {
            batchResolver.resolve = resolve;
          });
        }
        return { clientCmdId: 'cmd-edit-1', queuedOffline: false };
      },
    });

    renderPanel(bridge);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    // Click [编辑] on existing draft comment and update its body
    fireEvent.click(screen.getByTestId('diff-comment-edit-btn-cmt-existing-1'));
    const editor = screen.getByTestId('diff-comment-textarea') as HTMLTextAreaElement;
    expect(editor.value).toBe('初始批注内容');
    fireEvent.change(editor, { target: { value: '编辑后的精确批注' } });
    fireEvent.click(screen.getByTestId('diff-comment-save-btn'));
    await act(async () => {
      await Promise.resolve();
    });
    expect(sentCommands.some((c) => c.type === 'update_diff_comment')).toBe(true);
    expect(screen.getByText('编辑后的精确批注')).toBeTruthy();

    // Trigger batch rework -> 0-150ms silent lock (disabled button, zero spinner/status text)
    fireEvent.click(screen.getByTestId('diff-batch-submit-btn'));
    expect((screen.getByTestId('diff-batch-submit-btn') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByTestId('diff-batch-phase')).toBeNull();

    // 150ms–5s phase -> inline progress copy
    await act(async () => {
      vi.advanceTimersByTime(180);
    });
    expect(screen.getByTestId('diff-batch-phase').textContent).toBe(
      '正在打包 1 条审阅意见发给执行器…',
    );

    // >5s slow phase -> dual escape hatch buttons
    await act(async () => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('diff-batch-slow-offline-btn').textContent).toBe(
      '转入离线密文信箱排队',
    );
    expect(screen.getByTestId('diff-batch-slow-cancel-btn').textContent).toBe('取消并保留批注');

    // Cancel preserves all draft comments
    fireEvent.click(screen.getByTestId('diff-batch-slow-cancel-btn'));
    expect(screen.getByTestId('diff-batch-count').textContent).toBe('已批注 1 处');
    batchResolver.resolve?.({ clientCmdId: 'stale', queuedOffline: false });
  });

  it('converges multi-device DiffCommentsUpdated, preserves cached diff & draft across offline toggle, and handles reverted file', async () => {
    let returnEmptyViewport = false;
    const { bridge } = makeMockBridge({
      comments: [
        {
          commentId: 'cmt-sync-1',
          taskId: 'task-s14',
          relPath: 'crates/cc-engine/src/workspace_inspector.rs',
          lineNo: 2,
          side: 'new',
          body: '跨端同步的批注',
          status: 'draft',
          createdAtMs: 1_760_000_000_000,
        },
      ],
      getDiffViewport: async (_h, _t, relPath) => {
        if (returnEmptyViewport) {
          return {
            relPath,
            startLine: 0,
            totalLines: 0,
            lines: [],
            oldLineNumbers: [],
            newLineNumbers: [],
            isBinary: false,
            collapsedByDefault: false,
            highlightedTokensJson: null,
          };
        }
        return makeSampleViewport(relPath);
      },
    });

    const { rerender, fullProps } = renderPanel(bridge);
    await waitFor(() => {
      expect(screen.getByTestId('diff-batch-count').textContent).toBe('已批注 1 处');
      expect(screen.getByTestId('diff-add-comment-btn-3-new')).toBeTruthy();
    });

    // Open inline editor with unsaved text, then toggle host offline -> MUST keep cached diff & draft!
    fireEvent.click(screen.getByTestId('diff-add-comment-btn-3-new'));
    fireEvent.change(screen.getByTestId('diff-comment-textarea'), {
      target: { value: '断网瞬间不能丢失的草稿' },
    });

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <DiffInspectorPanel
              {...fullProps}
              host={makeHost({ online: false, routeTier: 'offline' })}
              snapshot={makeSnapshot({ phase: 'offline', routeTier: 'offline' })}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('diff-offline-strip')).toBeTruthy();
    expect(screen.getByTestId('diff-virtual-list')).toBeTruthy();
    expect((screen.getByTestId('diff-comment-textarea') as HTMLTextAreaElement).value).toBe(
      '断网瞬间不能丢失的草稿',
    );

    // Multi-device liveComments convergence -> remote device submitted `cmt-sync-1` -> pending bar clears!
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <DiffInspectorPanel
              {...fullProps}
              liveComments={[
                {
                  commentId: 'cmt-sync-1',
                  taskId: 'task-s14',
                  relPath: 'crates/cc-engine/src/workspace_inspector.rs',
                  lineNo: 2,
                  side: 'new',
                  body: '跨端同步的批注',
                  status: 'submitted',
                  createdAtMs: 1_760_000_000_000,
                },
              ]}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.queryByTestId('diff-batch-rework-bar')).toBeNull();
    });

    // Reverted file returning 0 diff lines renders EmptyState instead of sticking on Loading
    returnEmptyViewport = true;
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <DiffInspectorPanel {...fullProps} task={makeTask({ taskId: 'task-reverted' })} />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('diff-file-empty-state')).toBeTruthy();
    });
    expect(screen.queryByText('正在计算文件差异…')).toBeNull();
  });

  it('deduplicates replayed offline drafts, clears viewport error on cached switch, surfaces delete error, and guards Mobile cancel & task-switch locks', async () => {
    // 1. Offline draft `cmt-offline-<cmdId>` -> deduplicated when Host replays `cmt-<cmdId>`
    const { bridge: offlineSyncBridge } = makeMockBridge({
      sendCommand: async (_h, cmd) => {
        if (cmd.type === 'add_diff_comment') {
          return { clientCmdId: 'cmd-off-42', queuedOffline: true };
        }
        return { clientCmdId: 'cmd-other', queuedOffline: false };
      },
    });
    const offlineView = renderPanel(offlineSyncBridge, {
      host: makeHost({ online: false, routeTier: 'offline' }),
      snapshot: makeSnapshot({ phase: 'offline', routeTier: 'offline' }),
    });
    await waitFor(() => {
      expect(screen.getByTestId('diff-add-comment-btn-2-new')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('diff-add-comment-btn-2-new'));
    fireEvent.change(screen.getByTestId('diff-comment-textarea'), {
      target: { value: '离线编写的批注' },
    });
    fireEvent.click(screen.getByTestId('diff-comment-save-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-batch-count').textContent).toBe('已批注 1 处');
    });
    expect(readPinnedDiffComments('host-mac-studio', 'task-s14')[0]?.commentId).toBe(
      'cmt-offline-cmd-off-42',
    );

    // Host reconnects & broadcasts synced `cmt-cmd-off-42` -> must collapse to 1 comment (0 ghost dup)
    offlineView.rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={offlineSyncBridge}>
            <DiffInspectorPanel
              {...offlineView.fullProps}
              host={makeHost({ online: true, routeTier: 'tier0_ipc' })}
              snapshot={makeSnapshot({ phase: 'ready', routeTier: 'tier0_ipc' })}
              liveComments={[
                {
                  commentId: 'cmt-cmd-off-42',
                  taskId: 'task-s14',
                  relPath: 'crates/cc-engine/src/workspace_inspector.rs',
                  lineNo: 2,
                  side: 'new',
                  body: '离线编写的批注',
                  status: 'draft',
                  createdAtMs: 1_760_000_000_000,
                },
              ]}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('diff-batch-count').textContent).toBe('已批注 1 处');
    });
    expect(readPinnedDiffComments('host-mac-studio', 'task-s14')).toHaveLength(1);
    expect(readPinnedDiffComments('host-mac-studio', 'task-s14')[0]?.commentId).toBe(
      'cmt-cmd-off-42',
    );
    offlineView.unmount();

    // 2. Viewport error on File B -> retry recovery AND clearing error when switching back to cached File A
    let failFileB = true;
    const twoTextFiles: ChangedFileSummary[] = [
      SAMPLE_FILES[0]!,
      {
        relPath: 'crates/cc-client-core/src/syntax.rs',
        status: 'A',
        additions: 12,
        deletions: 0,
        isBinary: false,
        collapsedByDefault: false,
        blake3Hex: '9'.repeat(64),
      },
    ];
    const { bridge: errBridge } = makeMockBridge({
      files: twoTextFiles,
      comments: [
        {
          commentId: 'cmt-del-err',
          taskId: 'task-s14',
          relPath: 'crates/cc-engine/src/workspace_inspector.rs',
          lineNo: 2,
          side: 'new',
          body: '删除失败应展示报错横幅',
          status: 'draft',
          createdAtMs: 1_760_000_000_000,
        },
      ],
      getDiffViewport: async (_h, _t, relPath) => {
        if (relPath === 'crates/cc-client-core/src/syntax.rs' && failFileB) {
          throw new Error('simulated viewport timeout');
        }
        return makeSampleViewport(relPath);
      },
      sendCommand: async (_h, cmd) => {
        if (cmd.type === 'delete_diff_comment') {
          throw new Error('simulated delete error');
        }
        return { clientCmdId: 'ok-1', queuedOffline: false };
      },
    });
    const errView = renderPanel(errBridge);
    await waitFor(() => {
      expect(screen.getByTestId('diff-virtual-list')).toBeTruthy();
    });

    // Delete failure surfaces ErrorBanner and restores comment
    fireEvent.click(screen.getByTestId('diff-comment-delete-btn-cmt-del-err'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-delete-error-banner')).toBeTruthy();
    });
    expect(screen.getByText('删除失败应展示报错横幅')).toBeTruthy();

    // Switch to File B (fails -> ErrorBanner) then switch back to cached File A -> error clears!
    fireEvent.click(screen.getByTestId('diff-file-item-crates/cc-client-core/src/syntax.rs'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-viewport-error-banner')).toBeTruthy();
    });
    fireEvent.click(
      screen.getByTestId('diff-file-item-crates/cc-engine/src/workspace_inspector.rs'),
    );
    await waitFor(() => {
      expect(screen.queryByTestId('diff-viewport-error-banner')).toBeNull();
      expect(screen.getByTestId('diff-virtual-list')).toBeTruthy();
    });

    // Retry on File B succeeds
    fireEvent.click(screen.getByTestId('diff-file-item-crates/cc-client-core/src/syntax.rs'));
    await waitFor(() => {
      expect(screen.getByTestId('diff-viewport-error-banner')).toBeTruthy();
    });
    failFileB = false;
    fireEvent.click(screen.getByRole('button', { name: '重试加载差异' }));
    await waitFor(() => {
      expect(screen.queryByTestId('diff-viewport-error-banner')).toBeNull();
      expect(screen.getByTestId('diff-virtual-list')).toBeTruthy();
    });
    errView.unmount();

    // 3. Reverted focusedTarget on empty file list displays reverted-file notice
    const { bridge: emptyFocusBridge } = makeMockBridge({ files: [] });
    const emptyFocusView = renderPanel(emptyFocusBridge, {
      focusedTarget: { relPath: 'src/reverted_file.rs', seq: 1 },
    });
    await waitFor(() => {
      expect(screen.getByTestId('diff-reverted-file-strip')).toBeTruthy();
    });
    emptyFocusView.unmount();

    // 4. Mobile InlineCommentEditor 取消 button enforces isDirty discard confirmation
    const { bridge: mobileCancelBridge } = makeMockBridge({ mode: 'mobile_pwa' });
    const mobileView = renderPanel(mobileCancelBridge, { isMobile: true });
    await waitFor(() => {
      expect(screen.getByTestId('diff-mobile-line-btn-2-new')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('diff-mobile-line-btn-2-new'));
    fireEvent.change(screen.getByTestId('diff-comment-textarea'), {
      target: { value: '移动端未保存草稿' },
    });
    fireEvent.click(screen.getByTestId('diff-comment-cancel-btn'));
    expect(screen.getByTestId('diff-comment-discard-confirm')).toBeTruthy();
    mobileView.unmount();

    // 5. Task switch while comment save is in flight resets savingComment (no permanent lock)
    const { bridge: hangingSaveBridge } = makeMockBridge({
      sendCommand: () => new Promise(() => {}),
    });
    const lockView = renderPanel(hangingSaveBridge);
    await waitFor(() => {
      expect(screen.getByTestId('diff-add-comment-btn-2-new')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('diff-add-comment-btn-2-new'));
    fireEvent.change(screen.getByTestId('diff-comment-textarea'), {
      target: { value: '挂起中的保存' },
    });
    fireEvent.click(screen.getByTestId('diff-comment-save-btn'));

    // Switch to Task B -> savingComment must reset so Task B can open & save comments freely
    lockView.rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={hangingSaveBridge}>
            <DiffInspectorPanel {...lockView.fullProps} task={makeTask({ taskId: 'task-s14-b' })} />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('diff-add-comment-btn-2-new')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('diff-add-comment-btn-2-new'));
    fireEvent.change(screen.getByTestId('diff-comment-textarea'), {
      target: { value: '新任务可正常输入保存' },
    });
    expect((screen.getByTestId('diff-comment-save-btn') as HTMLButtonElement).disabled).toBe(false);
    lockView.unmount();
  });
});
