import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { OverlayStackProvider } from '../../../design-system';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  LearningItemDto,
  LearningRevisionDto,
  MgmRoutingSuggestionDto,
  SelfEvolutionSnapshotDto,
} from '../../../bridge/generated';
import type { ClientBridge } from '../../../bridge/types';
import { MgmRoutingPill, SelfEvolutionMemoryOverlay } from '../index';

function makeHost(hostId = 'host-mac-studio', alias = 'Mac Studio'): HostSummary {
  return {
    hostId,
    alias,
    osKind: 'macos',
    online: true,
    rttMs: 2,
    routeTier: 'tier0_ipc',
    lastEventSeq: 1,
    authorizedDeviceCount: 1,
  };
}

function makeConnection(online = true): HostConnectionSnapshot {
  return {
    hostId: 'host-mac-studio',
    hostAlias: 'Mac Studio',
    phase: online ? 'ready' : 'offline',
    routeTier: online ? 'tier0_ipc' : 'offline',
    rttUs: online ? 2000 : null,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: true,
    },
    relayReachable: online,
    offlineQueuedCount: online ? 0 : 1,
    offlineUsedBytes: online ? 0 : 256,
    offlineQuotaBytes: 8 * 1024 * 1024,
    lastEventSeq: 1,
    statusError: null,
  };
}

function makeItem(overrides: Partial<LearningItemDto> = {}): LearningItemDto {
  return {
    itemId: 'mem-1',
    scope: 'global',
    projectId: null,
    category: 'persona_style',
    slug: 'concise-zh',
    title: '中文精简结论',
    content: '先给核心结论，再附验证命令与文件链接。',
    triggerGlobs: [],
    mountTier: 'core_turn1',
    positiveCount: 4,
    negativeCount: 0,
    bayesianUtility: 7 / 9,
    currentRevision: 2,
    sourceProjectIds: ['proj-1'],
    updatedAtMs: 1_760_700_000_000,
    ...overrides,
  };
}

function makeSnapshot(overrides: Partial<SelfEvolutionSnapshotDto> = {}): SelfEvolutionSnapshotDto {
  const items = overrides.items ?? [
    makeItem(),
    makeItem({
      itemId: 'mem-2',
      category: 'expression_defect',
      slug: 'short-confirm-1',
      title: '短句数字 1 确认',
      content: '用户输入数字 1 代表同意首选推荐方案。',
      currentRevision: 1,
    }),
    makeItem({
      itemId: 'mem-3',
      category: 'defect_guardrail',
      slug: 'export-ts-rs',
      title: '改协议必导 ts-rs',
      content: '修改 cc-protocol 类型后必须运行 export_bindings 防止前后端漂移。',
      currentRevision: 1,
    }),
  ];
  return {
    hostId: 'host-mac-studio',
    config: {
      enabled: true,
      primaryDistiller: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' },
      fallbackDistillers: [{ harness: 'codex', modelId: 'gpt-5.4', effort: 'medium' }],
      allowHostSparePool: true,
      cronExpr: '30 * * * *',
      idleTriggerSecs: 90,
      minPendingWeight: 5,
      autoSyncGlobalWhitelist: true,
      autoSyncProjectInstructions: true,
      updatedAtMs: 1_760_700_000_000,
    },
    turn1Bundle: {
      mountedItems: items,
      personaSlotsUsed: 1,
      expressionSlotsUsed: 1,
      guardrailSlotsUsed: 1,
      domainTriggeredCount: 0,
      totalChars: 248,
      proactiveTrigger: null,
      proactiveHint: null,
      preambleText: '',
    },
    items,
    recentEpisodes: [
      {
        episodeId: 'ep-1',
        projectId: 'proj-1',
        taskId: 'task-1',
        signal: 'turn_rollback',
        weight: 5,
        sanitizedText: '回滚原因：请勿漏跑 ts-rs 类型导出',
        status: 'pending',
        createdAtMs: 1_760_700_000_000,
      },
    ],
    pendingEpisodeCount: 1,
    pendingWeightSum: 5,
    distillationInFlight: false,
    lastDistillation: null,
    mgmSuggestion: null,
    ...overrides,
  };
}

function makeMockBridge(overrides: Partial<ClientBridge> = {}): ClientBridge {
  const defaultRevs: LearningRevisionDto[] = [
    {
      revisionId: 'rev-2',
      itemId: 'mem-1',
      revisionNo: 2,
      op: 'revise',
      prevContent: '旧版风格说明',
      nextContent: '先给核心结论，再附验证命令与文件链接。',
      reason: 'refined',
      createdAtMs: 1_760_700_000_000,
    },
    {
      revisionId: 'rev-1',
      itemId: 'mem-1',
      revisionNo: 1,
      op: 'create',
      prevContent: null,
      nextContent: '旧版风格说明',
      reason: 'initial',
      createdAtMs: 1_760_600_000_000,
    },
  ];
  return {
    mode: 'desktop_tauri',
    listHosts: vi.fn(async () => [makeHost()]),
    getHostDoctor: vi.fn(),
    getSecurityPosture: vi.fn(),
    previewV1ProjectImport: vi.fn(),
    getBurnInCutoverReport: vi.fn(),
    getSelfEvolutionSnapshot: vi.fn(async () => makeSnapshot()),
    listLearningRevisions: vi.fn(async () => defaultRevs),
    getOptimizationConsoleSnapshot: vi.fn(),
    initOptimizationFeatureTree: vi.fn(async () => ({ clientCmdId: 'cmd-opt-init', queuedOffline: false })),
    updateOptimizationConfig: vi.fn(async () => ({ clientCmdId: 'cmd-opt-cfg', queuedOffline: false })),
    startOptimizationRun: vi.fn(async () => ({ clientCmdId: 'cmd-opt-run', queuedOffline: false })),
    getOptimizationDiff: vi.fn(),
    approveOptimizationMerge: vi.fn(async () => ({ clientCmdId: 'cmd-opt-approve', queuedOffline: false })),
    discardOptimizationRun: vi.fn(async () => ({ clientCmdId: 'cmd-opt-discard', queuedOffline: false })),
    submitOptimizationFeedback: vi.fn(async () => ({ clientCmdId: 'cmd-opt-fb', queuedOffline: false })),
    getEffectiveSettings: vi.fn(),
    getTaskDetail: vi.fn(),
    listTasks: vi.fn(async () => []),
    listProjects: vi.fn(async () => []),
    listQuotas: vi.fn(async () => []),
    listTeamTemplates: vi.fn(async () => []),
    preflightProjectPath: vi.fn(),
    startPairingHandshake: vi.fn(),
    abortPairingHandshake: vi.fn(),
    listAuthorizedClients: vi.fn(async () => []),
    subscribePairingEvents: vi.fn(() => () => {}),
    getConnectionSnapshot: vi.fn(async () => makeConnection(true)),
    reconnectHostNow: vi.fn(async () => makeConnection(true)),
    listOfflineQueue: vi.fn(async () => []),
    subscribeConnectionEvents: vi.fn(() => () => {}),
    fetchEventsBefore: vi.fn(async () => []),
    sendCommand: vi.fn(async () => ({ clientCmdId: 'cmd-1', queuedOffline: false })),
    subscribeEvents: vi.fn(() => () => {}),
    searchWorkspaceFiles: vi.fn(async () => []),
    listSlashCommands: vi.fn(async () => []),
    uploadAsset: vi.fn(),
    listChangedFiles: vi.fn(async () => []),
    listDiffComments: vi.fn(async () => []),
    getDiffViewport: vi.fn(),
    resolveAssetUrl: vi.fn(),
    listTaskAssets: vi.fn(async () => []),
    listCronJobs: vi.fn(async () => []),
    previewCronSchedule: vi.fn(async (_hostId, expr) => ({
      valid: expr.trim().split(/\s+/).length === 5,
      errorReason: expr.trim().split(/\s+/).length === 5 ? null : 'Cron 表达式格式无效',
      nextFireTimesMs: [1_760_701_800_000],
    })),
    listPendingApprovals: vi.fn(async () => []),
    listUnifiedInbox: vi.fn(async () => []),
    readTaskArtifact: vi.fn(async () => ''),
    listExternalSessions: vi.fn(async () => []),
    previewExternalSession: vi.fn(),
    searchGlobal: vi.fn(async () => ({ hits: [], offlinePartial: false })),
    openInExternalIde: vi.fn(),
    previewWorktreeGc: vi.fn(async () => []),
    openPty: vi.fn(),
    ...overrides,
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe('S-39 System 1 Self-Evolution Memory Console & MGM Pill', () => {
  it('renders Empty state, Ready 14-slot/3200-char budget, 5 category views, and 0% System 2 DOM leakage', async () => {
    const emptyBridge = makeMockBridge({
      getSelfEvolutionSnapshot: vi.fn(async () =>
        makeSnapshot({
          items: [],
          turn1Bundle: {
            mountedItems: [],
            personaSlotsUsed: 0,
            expressionSlotsUsed: 0,
            guardrailSlotsUsed: 0,
            domainTriggeredCount: 0,
            totalChars: 0,
            proactiveTrigger: null,
            proactiveHint: null,
            preambleText: '',
          },
        }),
      ),
    });

    const { rerender } = render(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={vi.fn()}
          bridge={emptyBridge}
          host={makeHost()}
          pairedHosts={[makeHost()]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('memory-empty-state')).toBeTruthy();
    });
    expect(screen.getByText(/尚未沉淀个人自进化记忆/)).toBeTruthy();

    // Verify 0% System 2 self-optimization UI leakage (CS-02 Zero-Stub)
    expect(document.body.textContent).not.toContain('项目自优化');
    expect(document.body.textContent).not.toContain('三级功能树');
    expect(document.body.textContent).not.toContain('Findings Backlog');

    // Switch to Ready state with 3 items across categories
    const readyBridge = makeMockBridge();
    rerender(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={vi.fn()}
          bridge={readyBridge}
          host={makeHost('host-2', 'Win11 Workstation')}
          pairedHosts={[makeHost(), makeHost('host-2', 'Win11 Workstation')]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('memory-item-concise-zh')).toBeTruthy();
    });
    expect(screen.getByTestId('memory-budget-counter').textContent).toContain('3 / 14 槽');
    expect(screen.getByTestId('memory-budget-counter').textContent).toContain('248 / 3,200 字');
    expect(screen.getByTestId('memory-sync-hosts-btn')).toBeTruthy();

    // Switch across category tabs
    fireEvent.click(screen.getByTestId('memory-tab-expression_defect'));
    expect(screen.getByTestId('memory-item-short-confirm-1')).toBeTruthy();

    fireEvent.click(screen.getByTestId('memory-tab-defect_guardrail'));
    expect(screen.getByTestId('memory-item-export-ts-rs')).toBeTruthy();

    // Multi-host E2EE sync sends global items to peer host
    fireEvent.click(screen.getByTestId('memory-sync-hosts-btn'));
    await waitFor(() => {
      expect(readyBridge.sendCommand).toHaveBeenCalledWith(
        'host-mac-studio',
        expect.objectContaining({ type: 'sync_global_memory_bundle' }),
        expect.anything(),
      );
    });
  });

  it('enforces Loading >150ms skeleton and 0-150ms-5s 3-stage submit latency envelope with escape hatch', async () => {
    vi.useFakeTimers();

    let resolveSnap!: (v: SelfEvolutionSnapshotDto) => void;
    let resolveDistill!: (v: { clientCmdId: string; queuedOffline: boolean }) => void;

    const slowBridge = makeMockBridge({
      getSelfEvolutionSnapshot: vi.fn(
        () =>
          new Promise<SelfEvolutionSnapshotDto>((resolve) => {
            resolveSnap = resolve;
          }),
      ),
      sendCommand: vi.fn(
        () =>
          new Promise<{ clientCmdId: string; queuedOffline: boolean }>((resolve) => {
            resolveDistill = resolve;
          }),
      ),
    });

    render(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={vi.fn()}
          bridge={slowBridge}
          host={makeHost()}
          pairedHosts={[makeHost()]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );

    // < 150ms: no skeleton flicker
    expect(screen.queryByTestId('memory-loading-state')).toBeNull();
    await act(async () => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('memory-loading-state')).toBeTruthy();
    expect(screen.getByText('正在同步宿主机自进化记忆与槽位预算…')).toBeTruthy();

    // Resolve snapshot -> Ready
    await act(async () => {
      resolveSnap(makeSnapshot());
    });
    expect(screen.queryByTestId('memory-loading-state')).toBeNull();

    // Click [立即洗炼]: 0-150ms silent lock
    fireEvent.click(screen.getByTestId('memory-distill-now-btn'));
    expect(screen.queryByTestId('memory-submit-stage')).toBeNull();

    // 150ms-5s inline stage copy
    await act(async () => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('memory-submit-stage').textContent).toContain('正在异步洗炼待处理物料…');
    expect(screen.queryByTestId('memory-escape-offline-btn')).toBeNull();

    // > 5s dual escape hatch
    await act(async () => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('memory-escape-offline-btn')).toBeTruthy();
    expect(screen.getByTestId('memory-escape-cancel-btn')).toBeTruthy();

    // Cleanly settle pending promise
    await act(async () => {
      resolveDistill({ clientCmdId: 'cmd-done', queuedOffline: false });
    });
  });

  it('handles Offline-Queued revoke, DISTILLATION_ALL_MODELS_EXHAUSTED recovery, and Guarded single-flight / <=5 fallback limits', async () => {
    const exhaustedErr: AppError = {
      code: 'DISTILLATION_ALL_MODELS_EXHAUSTED',
      hostId: 'host-mac-studio',
      harness: null,
      summary: '自进化洗炼主备模型额度均已耗尽，待处理物料已无损保留',
      recovery: { kind: 'configure_distiller_chain', label: '配置轮转备选链' },
    };

    const sendMock = vi
      .fn()
      .mockRejectedValueOnce(exhaustedErr)
      .mockResolvedValueOnce({ clientCmdId: 'cmd-off-1', queuedOffline: true })
      .mockResolvedValueOnce({ clientCmdId: 'cmd-revoke-1', queuedOffline: false });

    const bridge = makeMockBridge({
      sendCommand: sendMock,
    });

    const { rerender } = render(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={makeHost()}
          pairedHosts={[makeHost()]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('memory-item-concise-zh')).toBeTruthy();
    });

    // 1. Trigger Error-Recoverable (DISTILLATION_ALL_MODELS_EXHAUSTED) -> clicking recovery opens rotation editor!
    fireEvent.click(screen.getByTestId('memory-distill-now-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('memory-error-banner')).toBeTruthy();
    });
    expect(screen.getByTestId('memory-error-banner').getAttribute('data-error-code')).toBe(
      'DISTILLATION_ALL_MODELS_EXHAUSTED',
    );
    fireEvent.click(within(screen.getByTestId('memory-error-banner')).getByText('配置轮转备选链'));
    expect(screen.getByTestId('memory-rotation-editor')).toBeTruthy();

    // 2. Guarded <= 5 fallback limit
    for (let i = 0; i < 4; i++) {
      fireEvent.click(screen.getByTestId('memory-add-fallback-btn'));
    }
    expect(screen.getByTestId('memory-fallback-limit-guard').textContent).toContain(
      '备选轮转链最多配置 5 个模型槽位',
    );
    expect((screen.getByTestId('memory-add-fallback-btn') as HTMLButtonElement).disabled).toBe(true);

    // 3. Offline-Queued banner + revoke
    fireEvent.click(screen.getByTestId('memory-distill-now-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('memory-offline-queued')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('memory-offline-revoke-btn'));
    await waitFor(() => {
      expect(sendMock).toHaveBeenCalledWith('host-mac-studio', {
        type: 'revoke_offline_command',
        target_cmd_id: 'cmd-off-1',
      });
    });

    // 4. Guarded single-flight in-flight lock
    const inFlightBridge = makeMockBridge({
      getSelfEvolutionSnapshot: vi.fn(async () =>
        makeSnapshot({ distillationInFlight: true }),
      ),
    });
    rerender(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={vi.fn()}
          bridge={inFlightBridge}
          host={makeHost('host-3', 'Busy Host')}
          pairedHosts={[makeHost('host-3', 'Busy Host')]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('memory-single-flight-guard')).toBeTruthy();
    });
    expect((screen.getByTestId('memory-distill-now-btn') as HTMLButtonElement).disabled).toBe(true);
  });

  it('requires Arm-to-Confirm for revision rollback & item deletion, and guards dirty close', async () => {
    const bridge = makeMockBridge();
    const onClose = vi.fn();
    render(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={onClose}
          bridge={bridge}
          host={makeHost()}
          pairedHosts={[makeHost()]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('memory-item-concise-zh')).toBeTruthy();
    });

    // Expand revision tree & click rollback twice (Arm-to-Confirm!)
    fireEvent.click(screen.getByTestId('memory-revisions-toggle-concise-zh'));
    await waitFor(() => {
      expect(screen.getByTestId('memory-rollback-concise-zh-v1')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('memory-rollback-concise-zh-v1'));
    expect(bridge.sendCommand).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('memory-rollback-concise-zh-v1'));
    await waitFor(() => {
      expect(bridge.sendCommand).toHaveBeenCalledWith(
        'host-mac-studio',
        expect.objectContaining({
          type: 'rollback_learning_revision',
          item_id: 'mem-1',
          target_revision_no: 1,
        }),
        expect.anything(),
      );
    });

    // Delete requires Arm-to-Confirm (two clicks)
    const beforeCalls = (bridge.sendCommand as ReturnType<typeof vi.fn>).mock.calls.length;
    fireEvent.click(screen.getByTestId('memory-delete-concise-zh'));
    expect((bridge.sendCommand as ReturnType<typeof vi.fn>).mock.calls.length).toBe(beforeCalls);
    fireEvent.click(screen.getByTestId('memory-delete-concise-zh'));
    await waitFor(() => {
      expect(bridge.sendCommand).toHaveBeenCalledWith(
        'host-mac-studio',
        { type: 'delete_learning_item', item_id: 'mem-1' },
        expect.anything(),
      );
    });

    // Dirty close guard on Esc
    fireEvent.click(screen.getByTestId('memory-toggle-rotation-btn'));
    fireEvent.click(screen.getByTestId('memory-cfg-spare-toggle'));
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText('继续编辑')).toBeTruthy();
    expect(screen.getByText('放弃修改')).toBeTruthy();
  });

  it('renders Composer MGM routing pill (>= 3 samples), switches executor or dismisses without clearing draft', () => {
    const suggestion: MgmRoutingSuggestionDto = {
      domainKey: 'rust',
      recommendedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
      winRatePct: 92,
      sampleCount: 5,
      rationale: '在 rust 域历史 5 次样本中胜率 92%',
    };
    const onApply = vi.fn();
    const onDismiss = vi.fn();

    const { rerender } = render(
      <MgmRoutingPill
        suggestion={suggestion}
        dismissed={false}
        onApply={onApply}
        onDismiss={onDismiss}
      />,
    );

    expect(screen.getByTestId('mgm-routing-pill').textContent).toContain('Codex · gpt-5.4');
    expect(screen.getByTestId('mgm-routing-pill').textContent).toContain('92%');
    fireEvent.click(screen.getByTestId('mgm-apply-btn'));
    expect(onApply).toHaveBeenCalledWith(suggestion.recommendedTriple);

    fireEvent.click(screen.getByTestId('mgm-dismiss-btn'));
    expect(onDismiss).toHaveBeenCalledTimes(1);

    // Sample count < 3 or dismissed stays completely hidden
    rerender(
      <MgmRoutingPill
        suggestion={{ ...suggestion, sampleCount: 2 }}
        dismissed={false}
        onApply={onApply}
        onDismiss={onDismiss}
      />,
    );
    expect(screen.queryByTestId('mgm-routing-pill')).toBeNull();

    // Switch failure renders recoverable ErrorBanner while keeping pill visible
    const switchErr: AppError = {
      code: 'RATE_LIMIT_EXHAUSTED',
      hostId: 'host-mac-studio',
      harness: 'codex',
      summary: '目标执行器额度不足，草稿已无损保留',
      recovery: { kind: 'retry_operation', label: '重试切换' },
    };
    rerender(
      <MgmRoutingPill
        suggestion={suggestion}
        dismissed={false}
        error={switchErr}
        hostLabel="Mac Studio"
        onApply={onApply}
        onDismiss={onDismiss}
      />,
    );
    expect(screen.getByTestId('mgm-switch-error-banner').textContent).toContain(
      '目标执行器额度不足，草稿已无损保留',
    );
  });

  it('preserves editor input & isDirty guard on failed save and reflects live distillation events', async () => {
    const whitelistErr: AppError = {
      code: 'LEARNING_PATH_OUTSIDE_WHITELIST',
      hostId: 'host-mac-studio',
      harness: null,
      summary: '目标路径越出受控学习目录白名单，已安全拦截写入',
      recovery: { kind: 'retry_operation', label: '查看允许路径' },
    };
    let subscribedCb: ((events: unknown[]) => void) | null = null;
    const bridge = makeMockBridge({
      getSelfEvolutionSnapshot: vi.fn(async () =>
        makeSnapshot({ items: [makeItem()], distillationInFlight: true }),
      ),
      sendCommand: vi.fn().mockRejectedValueOnce(whitelistErr),
      subscribeEvents: vi.fn().mockImplementation((_hostId: string, cb: (events: unknown[]) => void) => {
        subscribedCb = cb;
        return () => {
          subscribedCb = null;
        };
      }),
    });

    render(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={makeHost()}
          pairedHosts={[makeHost()]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('memory-item-concise-zh')).toBeTruthy();
    });

    // Live broadcast distillation started -> shows live stage text; completed -> unlocks button!
    expect((screen.getByTestId('memory-distill-now-btn') as HTMLButtonElement).disabled).toBe(true);
    act(() => {
      subscribedCb?.([
        {
          hostId: 'host-mac-studio',
          eventSeq: 91,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: Date.now(),
          causalityCmdId: null,
          event: {
            kind: 'memory_distillation_started',
            run_id: 'dist-1',
            trigger: 'cron_scheduled',
            pending_episodes: 4,
            selected_triple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'medium' },
            tier_used: 2,
          },
        },
      ]);
    });
    expect(screen.getByTestId('memory-live-distill-stage').textContent).toContain('备选槽位 #2');

    // Live broadcast completion ('completed') unlocks button & clears live stage
    (bridge.getSelfEvolutionSnapshot as ReturnType<typeof vi.fn>).mockResolvedValueOnce(
      makeSnapshot({ items: [makeItem()], distillationInFlight: false, pendingEpisodeCount: 0 }),
    );
    act(() => {
      subscribedCb?.([
        {
          hostId: 'host-mac-studio',
          eventSeq: 92,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: Date.now(),
          causalityCmdId: null,
          event: {
            kind: 'memory_distillation_completed',
            summary: {
              runId: 'dist-1',
              trigger: 'cron_scheduled',
              status: 'completed',
              selectedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'medium' },
              tierUsed: 2,
              carrierTaskId: null,
              carrierTurnCount: 1,
              rotatedHandoff: false,
              processedEpisodes: 4,
              upsertedItems: 1,
              pendingEpisodesRemaining: 0,
              stageLabel: '洗炼完成',
              errorCode: null,
              startedAtMs: Date.now() - 200,
              completedAtMs: Date.now(),
            },
          },
        },
      ]);
    });
    await waitFor(() => {
      expect((screen.getByTestId('memory-distill-now-btn') as HTMLButtonElement).disabled).toBe(false);
    });
    expect(screen.queryByTestId('memory-live-distill-stage')).toBeNull();

    // Live broadcast completion ('exhausted') MUST keep DISTILLATION_ALL_MODELS_EXHAUSTED banner visible after refresh!
    (bridge.getSelfEvolutionSnapshot as ReturnType<typeof vi.fn>).mockResolvedValueOnce(
      makeSnapshot({ items: [makeItem()], distillationInFlight: false, pendingEpisodeCount: 2 }),
    );
    act(() => {
      subscribedCb?.([
        {
          hostId: 'host-mac-studio',
          eventSeq: 93,
          projectId: null,
          taskId: null,
          sessionId: null,
          tsMs: Date.now(),
          causalityCmdId: null,
          event: {
            kind: 'memory_distillation_completed',
            summary: {
              runId: 'dist-2',
              trigger: 'cron_scheduled',
              status: 'exhausted',
              selectedTriple: null,
              tierUsed: 0,
              carrierTaskId: null,
              carrierTurnCount: 1,
              rotatedHandoff: false,
              processedEpisodes: 0,
              upsertedItems: 0,
              pendingEpisodesRemaining: 2,
              stageLabel: '额度均已耗尽',
              errorCode: 'DISTILLATION_ALL_MODELS_EXHAUSTED',
              startedAtMs: Date.now() - 200,
              completedAtMs: Date.now(),
            },
          },
        },
      ]);
    });
    await waitFor(() => {
      expect(screen.getByTestId('memory-error-banner').getAttribute('data-error-code')).toBe(
        'DISTILLATION_ALL_MODELS_EXHAUSTED',
      );
    });

    // Open editor, type inputs, submit fails -> editor MUST remain open with inputs intact!
    fireEvent.click(screen.getByTestId('memory-new-item-btn'));
    fireEvent.change(screen.getByTestId('memory-slug-input'), { target: { value: 'keep-me' } });
    fireEvent.change(screen.getByTestId('memory-title-input'), { target: { value: '保留未保存标题' } });
    fireEvent.change(screen.getByTestId('memory-content-input'), { target: { value: '失败后草稿不得丢失' } });
    fireEvent.click(screen.getByTestId('memory-save-item-btn'));

    await waitFor(() => {
      expect(screen.getByTestId('memory-error-banner').getAttribute('data-error-code')).toBe(
        'LEARNING_PATH_OUTSIDE_WHITELIST',
      );
    });
    expect(screen.getByTestId('memory-item-editor')).toBeTruthy();
    expect((screen.getByTestId('memory-title-input') as HTMLInputElement).value).toBe('保留未保存标题');
    fireEvent.click(within(screen.getByTestId('memory-error-banner')).getByText('查看允许路径'));
    expect(screen.getByTestId('memory-whitelist-guide').textContent).toContain('~/.agents/rules');
  });

  it('revokes offline-queued multi-host E2EE sync against the peer target hostId', async () => {
    const bridge = makeMockBridge({
      getSelfEvolutionSnapshot: vi.fn(async () => makeSnapshot({ items: [makeItem()] })),
      sendCommand: vi
        .fn()
        .mockResolvedValueOnce({ clientCmdId: 'cmd-peer-sync-1', queuedOffline: true })
        .mockResolvedValueOnce({ clientCmdId: 'cmd-revoke-1', queuedOffline: false }),
    });

    render(
      <OverlayStackProvider>
        <SelfEvolutionMemoryOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={makeHost('host-mac-studio', 'Mac Studio')}
          pairedHosts={[
            makeHost('host-mac-studio', 'Mac Studio'),
            makeHost('host-win-02', 'Win11 Workstation'),
          ]}
          connectionSnapshot={makeConnection(true)}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('memory-sync-hosts-btn')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('memory-sync-hosts-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('memory-offline-revoke-btn')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('memory-offline-revoke-btn'));
    await waitFor(() => {
      expect(bridge.sendCommand).toHaveBeenLastCalledWith('host-win-02', {
        type: 'revoke_offline_command',
        target_cmd_id: 'cmd-peer-sync-1',
      });
    });
  });
});
