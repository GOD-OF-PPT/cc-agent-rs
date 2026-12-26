import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { OverlayStackProvider } from '../../../design-system';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import type {
  HostConnectionSnapshot,
  HostSummary,
  OptimizationConsoleSnapshotDto,
  OptimizationDiffResultDto,
  OptimizationRunDto,
  PendingApprovalSummary,
  ProjectSummary,
  TaskDetail,
} from '../../../bridge/generated';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import type { ClientBridge } from '../../../bridge/types';
import { ProjectOptimizationOverlay } from '../ProjectOptimizationOverlay';
import { UnifiedInboxOverlay } from '../../inbox/UnifiedInboxOverlay';
import { EngineeringStreamView } from '../../stream/EngineeringStreamView';
import type { OptimizationInboxProposal } from '../optimizerModel';

const HOST: HostSummary = {
  hostId: 'host-s42-mac',
  alias: 'Mac Studio · S42',
  osKind: 'macos',
  online: true,
  rttMs: 2,
  routeTier: 'tier0_ipc',
  lastEventSeq: 10,
  authorizedDeviceCount: 2,
};

const PROJECTS: ProjectSummary[] = [
  {
    projectId: 'proj-s42',
    name: 'cc-agent-rs',
    repoPath: '/Users/gordon/githome/cc-agent-rs',
    githubRepo: 'GOD-OF-PPT/cc-agent-rs',
    defaultBranch: 'main',
    safeCommands: ['cargo test'],
    deployCommand: null,
    maxConcurrent: 3,
    fallbackChain: [],
    createdAtMs: 1_760_000_000_000,
  },
];

function makeConn(online = true): HostConnectionSnapshot {
  return {
    hostId: HOST.hostId,
    hostAlias: HOST.alias,
    phase: online ? 'ready' : 'offline',
    routeTier: online ? 'tier0_ipc' : 'offline',
    rttUs: online ? 800 : null,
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
    offlineUsedBytes: online ? 0 : 320,
    offlineQuotaBytes: 8 * 1024 * 1024,
    lastEventSeq: 10,
    statusError: null,
  };
}

function makeReadySnapshot(
  overrides: Partial<OptimizationConsoleSnapshotDto> = {},
): OptimizationConsoleSnapshotDto {
  const now = Date.now();
  return {
    projectId: 'proj-s42',
    config: {
      projectId: 'proj-s42',
      enabled: true,
      cronExpr: '0 3 * * *',
      autoMergeLowRisk: false,
      healthyCooldownHours: 24,
      failureCooldownHours: 72,
      maxReworkRounds: 2,
      roleOverrides: [
        {
          role: 'architect',
          triple: { harness: 'claude', modelId: 'claude-opus-4-6', effort: 'high' },
        },
      ],
      fallbackTriples: [],
      allowHostSparePool: true,
      updatedAtMs: now,
    },
    foundationBridge: {
      globalPersonaCount: 3,
      expressionDefectCount: 2,
      guardrailCount: 4,
      projectRuleCount: 2,
      projectFrictionWeight: 9,
      topGuardrailHints: ['iOS 触控热区 >= 44px', '严禁泄露密钥前缀'],
    },
    featureNodes: [
      {
        projectId: 'proj-s42',
        nodeKey: 'l1-ui',
        parentKey: null,
        level: 1,
        title: '双端控制台与交互',
        summary: '桌面与 iOS 双端交互闭环',
        surfaceKind: 'ui_ux',
        allowedPaths: ['apps/client/src/'],
        microSpecs: [],
        coverageRuns: 0,
        consecutiveLocalPatches: 0,
        consecutiveGateFailures: 0,
        failureBlacklist: [],
        healthyCooldownUntilMs: null,
        failureCooldownUntilMs: null,
        lastRunAtMs: null,
        updatedAtMs: now,
      },
      {
        projectId: 'proj-s42',
        nodeKey: 'l2-inbox',
        parentKey: 'l1-ui',
        level: 2,
        title: '统一收件箱与自优化联动',
        summary: '提案聚合与 Arm-to-Confirm',
        surfaceKind: 'ui_ux',
        allowedPaths: ['apps/client/src/features/inbox/'],
        microSpecs: [
          {
            cardId: 'spec-1',
            l3NodeKey: 'l3-cold-slice',
            title: '冷区合入提案卡片',
            surfaceKind: 'ui_ux',
            allowedPaths: ['apps/client/src/features/inbox/UnifiedInboxOverlay.tsx'],
            neighborInvariants: ['多端竞态零红框报错'],
            fastVerifyCommands: ['npm --prefix apps/client run typecheck'],
          },
          {
            cardId: 'spec-2',
            l3NodeKey: 'l3-cooldown-slice',
            title: '冷却退避切片',
            surfaceKind: 'backend_state',
            allowedPaths: ['crates/cc-engine/src/optimizer_scheduler.rs'],
            neighborInvariants: ['严格遵守 24h 健康冷却'],
            fastVerifyCommands: ['cargo test -p cc-engine --test s40_feature_tree_and_scheduler'],
          },
        ],
        coverageRuns: 0,
        consecutiveLocalPatches: 0,
        consecutiveGateFailures: 0,
        failureBlacklist: [],
        healthyCooldownUntilMs: null,
        failureCooldownUntilMs: null,
        lastRunAtMs: null,
        updatedAtMs: now,
      },
      {
        projectId: 'proj-s42',
        nodeKey: 'l3-cold-slice',
        parentKey: 'l2-inbox',
        level: 3,
        title: '冷区合入提案卡片',
        summary: '冷区待巡检切片',
        surfaceKind: 'ui_ux',
        allowedPaths: ['apps/client/src/features/inbox/UnifiedInboxOverlay.tsx'],
        microSpecs: [],
        coverageRuns: 0,
        consecutiveLocalPatches: 0,
        consecutiveGateFailures: 0,
        failureBlacklist: [],
        healthyCooldownUntilMs: null,
        failureCooldownUntilMs: null,
        lastRunAtMs: null,
        updatedAtMs: now,
      },
      {
        projectId: 'proj-s42',
        nodeKey: 'l3-cooldown-slice',
        parentKey: 'l2-inbox',
        level: 3,
        title: '冷却退避切片',
        summary: '近期已巡检冷却中',
        surfaceKind: 'backend_state',
        allowedPaths: ['crates/cc-engine/src/optimizer_scheduler.rs'],
        microSpecs: [],
        coverageRuns: 2,
        consecutiveLocalPatches: 0,
        consecutiveGateFailures: 0,
        failureBlacklist: [],
        healthyCooldownUntilMs: now + 12 * 3_600_000,
        failureCooldownUntilMs: null,
        lastRunAtMs: now - 3_600_000,
        updatedAtMs: now,
      },
    ],
    findings: [
      {
        findingId: 'find-open-1',
        projectId: 'proj-s42',
        nodeKey: 'l3-cold-slice',
        filePath: 'apps/client/src/features/inbox/UnifiedInboxOverlay.tsx',
        fingerprint: 'fp-1',
        severity: 'high',
        source: 'user_feedback',
        title: '移动端审批按钮高度需保持 48px',
        evidence: '用户反馈：iPhone 单手操作按钮容易误触',
        status: 'open',
        claimedByRunId: null,
        attemptCount: 0,
        createdAtMs: now - 3_600_000,
        updatedAtMs: now - 3_600_000,
      },
      {
        findingId: 'find-poison-2',
        projectId: 'proj-s42',
        nodeKey: 'l3-cooldown-slice',
        filePath: 'crates/cc-engine/src/optimizer_scheduler.rs',
        fingerprint: 'fp-2',
        severity: 'high',
        source: 'deferred_orthogonal',
        title: '连续三次验证超时的毒丸问题',
        evidence: '已触发 poison pill 隔离',
        status: 'skipped_poison_pill',
        claimedByRunId: null,
        attemptCount: 3,
        createdAtMs: now - 7_200_000,
        updatedAtMs: now - 3_600_000,
      },
    ],
    recentRuns: [
      {
        runId: 'run-review-1',
        projectId: 'proj-s42',
        nodeKey: 'l3-cold-slice',
        parentL2Key: 'l2-inbox',
        parentL1Key: 'l1-ui',
        surfaceKind: 'ui_ux',
        archConsolidation: false,
        baselineState: 'synced',
        baseCommitSha: 'aca0b0e',
        worktreeBranch: 'opt/s42-review',
        disposition: 'review_ready',
        currentRole: null,
        reworkRound: 0,
        claimedFindingIds: ['find-open-1'],
        touchedPaths: ['apps/client/src/features/inbox/UnifiedInboxOverlay.tsx'],
        roleReceipts: [
          {
            role: 'scanner',
            status: 'passed',
            triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' },
            tierUsed: 1,
            reworkRound: 0,
            incrementalHunksOnly: false,
            blake3Before: 'aaa',
            blake3After: 'aaa',
            outputBytes: 1200,
            summary: '只读扫描通过',
            startedAtMs: now - 10_000,
            completedAtMs: now - 9_000,
          },
        ],
        gateEvaluation: {
          allPassed: true,
          productionFilesChanged: 1,
          testFilesChanged: 1,
          frontendProdFilesChanged: 1,
          netProdLoc: 24,
          totalChangedLoc: 56,
          checks: [
            { gateNo: 1, gateName: 'Gate 1 · 路径白名单', passed: true, detail: '白名单通过' },
            { gateNo: 2, gateName: 'Gate 2 · 零密钥安全', passed: true, detail: '安全通过' },
            { gateNo: 3, gateName: 'Gate 3 · 体积上限', passed: true, detail: '体积通过' },
            { gateNo: 4, gateName: 'Gate 4 · 确定性快检', passed: true, detail: '快检绿灯' },
          ],
          rootCauseExcerpt: null,
        },
        hasDiffSnapshot: true,
        mergeCommitSha: null,
        pendingApprovalId: null,
        rootCauseExcerpt: null,
        errorCode: null,
        lastHeartbeatMs: now - 2_000,
        startedAtMs: now - 12_000,
        completedAtMs: now - 2_000,
      },
    ],
    nextCandidate: {
      projectId: 'proj-s42',
      nodeKey: 'l3-cold-slice',
      surfaceKind: 'ui_ux',
      baselineState: 'synced',
      baseCommitSha: 'aca0b0e',
      archConsolidation: false,
      score: 100,
      rationale: '冷区优先：冷区合入提案卡片',
      claimedFindingIds: ['find-open-1'],
      failureBlacklist: [],
      foundationBridge: {
        globalPersonaCount: 3,
        expressionDefectCount: 2,
        guardrailCount: 4,
        projectRuleCount: 2,
        projectFrictionWeight: 9,
        topGuardrailHints: ['iOS 触控热区 >= 44px'],
      },
    },
    runInFlight: false,
    ...overrides,
  };
}

function makeMockBridge(overrides: Partial<ClientBridge> = {}): ClientBridge {
  const base = createFixtureBridge();
  return {
    ...base,
    getOptimizationConsoleSnapshot: vi.fn(async () => makeReadySnapshot()),
    initOptimizationFeatureTree: vi.fn(async () => ({
      clientCmdId: 'cmd-init-1',
      queuedOffline: false,
    })),
    updateOptimizationConfig: vi.fn(async () => ({
      clientCmdId: 'cmd-cfg-1',
      queuedOffline: false,
    })),
    startOptimizationRun: vi.fn(async () => ({
      clientCmdId: 'cmd-run-1',
      queuedOffline: false,
    })),
    getOptimizationDiff: vi.fn(
      async (_hostId: string, runId: string): Promise<OptimizationDiffResultDto> => ({
        runId,
        projectId: 'proj-s42',
        tier: 'live_worktree',
        truncated: false,
        byteLen: 140,
        unifiedDiff: Array.from({ length: 24 }, (_, i) => `+ line ${i} optimization diff`).join(
          '\n',
        ),
      }),
    ),
    approveOptimizationMerge: vi.fn(async () => ({
      clientCmdId: 'cmd-approve-1',
      queuedOffline: false,
    })),
    discardOptimizationRun: vi.fn(async () => ({
      clientCmdId: 'cmd-discard-1',
      queuedOffline: false,
    })),
    submitOptimizationFeedback: vi.fn(async () => ({
      clientCmdId: 'cmd-fb-1',
      queuedOffline: false,
    })),
    sendCommand: vi.fn(async () => ({ clientCmdId: 'cmd-send-1', queuedOffline: false })),
    subscribeEvents: vi.fn(() => () => {}),
    ...overrides,
  };
}

beforeEach(() => {
  vi.useRealTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('S-42 System 2 ProjectOptimizationOverlay, Unified Inbox Merge Proposals & Composer /feedback', () => {
  it('covers Empty state copy and triggers initOptimizationFeatureTree on click', async () => {
    const emptySnap = makeReadySnapshot({ featureNodes: [], recentRuns: [], findings: [] });
    const bridge = makeMockBridge({
      getOptimizationConsoleSnapshot: vi.fn(async () => emptySnap),
    });

    render(
      <OverlayStackProvider>
        <ProjectOptimizationOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={HOST}
          projects={PROJECTS}
          initialProjectId="proj-s42"
          connectionSnapshot={makeConn(true)}
        />
      </OverlayStackProvider>,
    );

    const emptyEl = await screen.findByTestId('optimizer-empty-state');
    expect(emptyEl.textContent).toContain(
      '当前项目尚未建立三级功能树，一键初始化即可开启 6 角色隔离沙箱自优化。',
    );
    expect(screen.getByTestId('optimizer-foundation-bridge-pill').textContent).toContain(
      '已桥接 System 1 个人自进化记忆底座',
    );

    fireEvent.click(screen.getByTestId('optimizer-init-builtin-btn'));
    await waitFor(() => {
      expect(bridge.initOptimizationFeatureTree).toHaveBeenCalledWith(
        HOST.hostId,
        'proj-s42',
        undefined,
      );
    });
  });

  it('shows Loading stage copy after 150ms and 3-stage latency envelope (>150ms stage & >5s escape hatch)', async () => {
    vi.useFakeTimers();
    let resolveLoad: ((s: OptimizationConsoleSnapshotDto) => void) | null = null;
    const resolveRunRef: {
      fn: ((r: { clientCmdId: string; queuedOffline: boolean }) => void) | null;
    } = { fn: null };
    const bridge = makeMockBridge({
      getOptimizationConsoleSnapshot: vi.fn(
        () =>
          new Promise<OptimizationConsoleSnapshotDto>((resolve) => {
            resolveLoad = resolve;
          }),
      ),
      startOptimizationRun: vi.fn(
        () =>
          new Promise<{ clientCmdId: string; queuedOffline: boolean }>((resolve) => {
            resolveRunRef.fn = resolve;
          }),
      ),
    });

    render(
      <OverlayStackProvider>
        <ProjectOptimizationOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={HOST}
          projects={PROJECTS}
          initialProjectId="proj-s42"
          connectionSnapshot={makeConn(true)}
        />
      </OverlayStackProvider>,
    );

    expect(screen.queryByTestId('optimizer-loading-stage')).toBeNull();
    await act(async () => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('optimizer-loading-stage').textContent).toContain(
      '正在加载三级功能树与问题池状态…',
    );

    await act(async () => {
      resolveLoad?.(makeReadySnapshot());
      await Promise.resolve();
      await Promise.resolve();
    });

    // Click Auto Cold-Zone Run and verify 3-stage envelope (0-150ms silent -> >150ms stage -> >5s escape)
    fireEvent.click(screen.getByTestId('optimizer-auto-run-btn'));
    expect(screen.queryByTestId('optimizer-stage-bar')).toBeNull();

    await act(async () => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('optimizer-stage-bar').textContent).toContain(
      '正在隔离 Worktree 中执行「Scanner」阶段…',
    );
    expect(screen.queryByTestId('optimizer-escape-offline-btn')).toBeNull();

    await act(async () => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('optimizer-escape-offline-btn')).toBeTruthy();
    fireEvent.click(screen.getByTestId('optimizer-escape-cancel-btn'));
    expect(screen.queryByTestId('optimizer-stage-bar')).toBeNull();
    resolveRunRef.fn?.({ clientCmdId: 'stale', queuedOffline: false });
  });

  it('handles Offline-Queued, Cooldown Guard, OPTIMIZER_GATE_FAILED, and inline sandbox approval preserving Diff scrollTop', async () => {
    const approval: PendingApprovalSummary = {
      approvalId: 'appr-sandbox-42',
      taskId: 'task-opt-1',
      sessionId: 'sess-opt-1',
      risk: 'medium',
      toolName: 'Bash(cargo test -p cc-engine --lib)',
      inputJson: '{"command":"cargo test -p cc-engine --lib"}',
      supportsUpdatedInput: false,
      sessionTrustPrefix: 'cargo test',
      hibernated: false,
      createdAtMs: Date.now(),
    };
    const runningRun: OptimizationRunDto = {
      ...makeReadySnapshot().recentRuns[0]!,
      runId: 'run-inline-appr',
      disposition: 'running',
      currentRole: 'implementer',
      pendingApprovalId: approval.approvalId,
    };
    const gateFailedRun: OptimizationRunDto = {
      ...makeReadySnapshot().recentRuns[0]!,
      runId: 'run-gate-fail',
      disposition: 'gate_failed',
      errorCode: 'OPTIMIZER_GATE_FAILED',
      rootCauseExcerpt: 'Gate 4 确定性快检未通过：error[E0308] mismatched types',
    };
    const snap = makeReadySnapshot({
      recentRuns: [runningRun, gateFailedRun],
      runInFlight: true,
    });
    const onRevoke = vi.fn(async () => {});
    const bridge = makeMockBridge({
      getOptimizationConsoleSnapshot: vi.fn(async () => snap),
    });

    render(
      <OverlayStackProvider>
        <ProjectOptimizationOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={HOST}
          projects={PROJECTS}
          initialProjectId="proj-s42"
          connectionSnapshot={makeConn(false)}
          pendingApprovals={[approval]}
          offlineQueueItems={[
            {
              clientCmdId: 'cmd-off-1',
              hostId: HOST.hostId,
              summaryLabel: '批准合入自优化提案',
              byteLen: 256,
              createdAtMs: Date.now(),
              expiresAtMs: Date.now() + 3_600_000,
              taskId: null,
            },
          ]}
          onRevokeOfflineCommand={onRevoke}
        />
      </OverlayStackProvider>,
    );

    // Offline queued bar + revoke
    const offBar = await screen.findByTestId('optimizer-offline-bar');
    expect(offBar.textContent).toContain('宿主机离线，自优化指令已入离线队列等待重连');
    fireEvent.click(screen.getByTestId('optimizer-offline-revoke-btn'));
    expect(onRevoke).toHaveBeenCalledWith('cmd-off-1');

    // Switch to Diff tab, set scrollTop, resolve inline sandbox approval -> scrollTop MUST be preserved!
    fireEvent.click(screen.getByTestId('optimizer-tab-diff'));
    const diffContainer = await screen.findByTestId('optimizer-diff-scroll-container');
    diffContainer.scrollTop = 180;
    expect(screen.getByTestId('optimizer-inline-approval-card')).toBeTruthy();

    fireEvent.click(screen.getByTestId('optimizer-inline-approve-btn'));
    await waitFor(() => {
      expect(bridge.sendCommand).toHaveBeenCalledWith(
        HOST.hostId,
        expect.objectContaining({
          type: 'resolve_approval',
          approval_id: approval.approvalId,
          decision: 'allow_once',
        }),
      );
    });
    expect(screen.getByTestId('optimizer-diff-scroll-container').scrollTop).toBe(180);

    // Switch to cooldown L3 node -> guarded banner with remaining hours
    fireEvent.click(screen.getByTestId('optimizer-tab-specs'));
    fireEvent.click(screen.getByTestId('optimizer-node-l3-cooldown-slice'));
    expect(screen.getByTestId('optimizer-cooldown-guard').textContent).toContain(
      '该功能切片当前处于退避冷却期',
    );
    expect((screen.getByTestId('optimizer-run-slice-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );

    // Select gate_failed run -> OPTIMIZER_GATE_FAILED ErrorBanner + root cause
    fireEvent.click(screen.getByTestId('optimizer-run-pill-run-gate-fail'));
    const errBanner = await screen.findByTestId('optimizer-error-banner');
    expect(errBanner.getAttribute('data-error-code')).toBe('OPTIMIZER_GATE_FAILED');
    expect(errBanner.textContent).toContain('error[E0308]');
  });

  it('enforces isDirty Escape isolation on nested Role Override drawer without closing parent modal', async () => {
    const onCloseParent = vi.fn();
    const bridge = makeMockBridge({
      updateOptimizationConfig: vi.fn().mockRejectedValueOnce({
        code: 'INTERNAL_ERROR',
        hostId: HOST.alias,
        harness: null,
        summary: '保存配置失败，已保留编辑内容',
        recovery: { kind: 'retry_operation', label: '重试' },
      }),
    });

    render(
      <OverlayStackProvider>
        <ProjectOptimizationOverlay
          open
          onClose={onCloseParent}
          bridge={bridge}
          host={HOST}
          projects={PROJECTS}
          initialProjectId="proj-s42"
          connectionSnapshot={makeConn(true)}
        />
      </OverlayStackProvider>,
    );

    await screen.findByTestId('optimizer-feature-tree');
    fireEvent.click(screen.getByTestId('optimizer-open-config-btn'));
    await screen.findByTestId('optimizer-config-drawer');

    // Make config dirty
    const cronInput = screen.getByTestId('optimizer-cfg-cron-input') as HTMLInputElement;
    fireEvent.change(cronInput, { target: { value: '15 4 * * *' } });

    // Press Escape -> nested drawer shows inline dirty confirmation, parent stays open!
    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.getByText('继续编辑')).toBeTruthy();
    });
    expect(onCloseParent).not.toHaveBeenCalled();

    // Keep editing preserves modified Cron & failed save also preserves modified Cron!
    fireEvent.click(screen.getByText('继续编辑'));
    expect((screen.getByTestId('optimizer-cfg-cron-input') as HTMLInputElement).value).toBe(
      '15 4 * * *',
    );
    fireEvent.click(screen.getByTestId('optimizer-cfg-save-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('optimizer-drawer-error-banner')).toBeTruthy();
    });
    expect((screen.getByTestId('optimizer-cfg-cron-input') as HTMLInputElement).value).toBe(
      '15 4 * * *',
    );
  });

  it('renders Unified Inbox review_ready proposal card with Arm-to-Confirm, iOS button order, and zero-error peer settlement', async () => {
    const run = makeReadySnapshot().recentRuns[0]!;
    const proposal: OptimizationInboxProposal = {
      hostId: HOST.hostId,
      hostAlias: HOST.alias,
      projectId: 'proj-s42',
      projectName: 'cc-agent-rs',
      run,
    };
    const onApprove = vi.fn(async () => ({ clientCmdId: 'cmd-m1', queuedOffline: false }));
    const onDiscard = vi.fn(async () => ({ clientCmdId: 'cmd-d1', queuedOffline: false }));
    const onLoadDiff = vi.fn(
      async (): Promise<OptimizationDiffResultDto> => ({
        runId: run.runId,
        projectId: 'proj-s42',
        tier: 'live_worktree',
        truncated: false,
        byteLen: 96,
        unifiedDiff: '+ unified inbox preview diff',
      }),
    );

    const { rerender } = render(
      <OverlayStackProvider>
        <UnifiedInboxOverlay
          open
          mode="embedded"
          onClose={vi.fn()}
          hosts={[HOST]}
          activeHostId={HOST.hostId}
          snapshotsByHost={{ [HOST.hostId]: makeConn(true) }}
          settingsByHost={{}}
          items={[]}
          tasksByHost={{}}
          offlineQueueByHost={{}}
          onRefreshInbox={vi.fn(async () => {})}
          onDecideItem={vi.fn(async () => ({ clientCmdId: 'c', queuedOffline: false }))}
          onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'c', queuedOffline: false }))}
          onRevokeOfflineCommand={vi.fn(async () => {})}
          onJumpToTask={vi.fn()}
          onOpenDndSettings={vi.fn()}
          optimizationProposals={[proposal]}
          onApproveOptimizationProposal={onApprove}
          onDiscardOptimizationProposal={onDiscard}
          onLoadOptimizationDiff={onLoadDiff}
          isMobile
        />
      </OverlayStackProvider>,
    );

    // Verify iOS order: Discard on left, Approve on right (`S-42` §4.1)
    const ctaRow = screen.getByTestId(`inbox-proposal-actions-${run.runId}`);
    const buttons = ctaRow.querySelectorAll('button');
    expect(buttons[0]?.textContent).toContain('丢弃并写负向反馈');
    expect(buttons[1]?.textContent).toContain('一键批准合入');

    // Expand inline 3-tier Diff preview
    fireEvent.click(screen.getByTestId(`inbox-proposal-diff-toggle-${run.runId}`));
    await waitFor(() => {
      expect(screen.getByTestId(`inbox-proposal-diff-body-${run.runId}`).textContent).toContain(
        'Tier 1 实时',
      );
    });

    // Simulate multi-device peer settlement: proposal removed externally without local click -> calm settled banner, ZERO ErrorBanner!
    rerender(
      <OverlayStackProvider>
        <UnifiedInboxOverlay
          open
          mode="embedded"
          onClose={vi.fn()}
          hosts={[HOST]}
          activeHostId={HOST.hostId}
          snapshotsByHost={{ [HOST.hostId]: makeConn(true) }}
          settingsByHost={{}}
          items={[]}
          tasksByHost={{}}
          offlineQueueByHost={{}}
          onRefreshInbox={vi.fn(async () => {})}
          onDecideItem={vi.fn(async () => ({ clientCmdId: 'c', queuedOffline: false }))}
          onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'c', queuedOffline: false }))}
          onRevokeOfflineCommand={vi.fn(async () => {})}
          onJumpToTask={vi.fn()}
          onOpenDndSettings={vi.fn()}
          optimizationProposals={[]}
          settledOptimizationNotices={[
            {
              runId: run.runId,
              hostId: HOST.hostId,
              hostAlias: HOST.alias,
              projectName: 'cc-agent-rs',
              nodeKey: run.nodeKey,
              disposition: 'merged',
              actorLabel: 'Mac Studio',
              settledAtMs: Date.now(),
            },
          ]}
          onApproveOptimizationProposal={onApprove}
          onDiscardOptimizationProposal={onDiscard}
          onLoadOptimizationDiff={onLoadDiff}
          isMobile
        />
      </OverlayStackProvider>,
    );

    const settled = await screen.findByTestId(`inbox-proposal-settled-${run.runId}`);
    expect(settled.textContent).toContain('已由 Mac Studio 批准合入');
    expect(screen.queryByTestId('inbox-action-error-banner')).toBeNull();
  });

  it('intercepts Composer /feedback and restores exact draft verbatim on submission error', async () => {
    const task: TaskDetail = {
      hostId: HOST.hostId,
      taskId: 'task-s42-fb',
      projectId: 'proj-s42',
      title: '测试 /feedback 草稿回滚',
      workMode: 'worktree',
      status: 'running',
      lastTurnSeq: 0,
      permissionLevel: 'supervised',
      defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
      channelId: null,
      disposalPolicy: 'create_pr',
      branchName: 'feat/s42-fb',
      baseBranch: 'main',
      worktreePath: '/tmp/wt-s42',
      pendingApprovalCount: 0,
      sessionTrustRules: [],
      createdAtMs: Date.now(),
      updatedAtMs: Date.now(),
    };
    const submitFb = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'INTERNAL_ERROR',
        hostId: HOST.alias,
        harness: null,
        summary: '写入问题池暂时失败',
        recovery: { kind: 'restore_draft', label: '重试' },
      })
      .mockResolvedValueOnce({ clientCmdId: 'cmd-fb-ok', queuedOffline: false });

    const bridge = makeMockBridge({
      submitOptimizationFeedback: submitFb,
      listSlashCommands: vi.fn(async () => [
        {
          name: '/feedback',
          description: '写入项目自优化问题池',
          scope: 'builtin',
          template: '/feedback ',
        },
      ]),
    });

    render(
      <BridgeProvider bridge={bridge}>
        <OverlayStackProvider>
          <EngineeringStreamView
            host={HOST}
            snapshot={makeConn(true)}
            task={task}
          />
        </OverlayStackProvider>
      </BridgeProvider>,
    );

    const textarea = (await screen.findByTestId('stream-composer-textarea')) as HTMLTextAreaElement;
    const exactDraft = '/feedback iOS 端收件箱提案滚动后应保持展开状态';
    fireEvent.change(textarea, { target: { value: exactDraft } });
    fireEvent.click(screen.getByTestId('stream-composer-submit'));

    // First submit fails -> exact draft restored verbatim!
    await waitFor(() => {
      expect(submitFb).toHaveBeenCalledTimes(1);
      expect(textarea.value).toBe(exactDraft);
    });

    // Retry succeeds -> clears Composer & displays confirmation notice
    fireEvent.click(screen.getByTestId('stream-composer-submit'));
    await waitFor(() => {
      expect(submitFb).toHaveBeenCalledTimes(2);
      expect(textarea.value).toBe('');
      expect(screen.getByTestId('session-reset-banner').textContent).toContain(
        '已写入项目自优化问题池',
      );
    });
  });

  it('routes /feedback >5s stalled escape hatch to submitOptimizationFeedback (never send_turn)', async () => {
    vi.useFakeTimers();
    const task: TaskDetail = {
      hostId: HOST.hostId,
      taskId: 'task-s42-fb-escape',
      projectId: 'proj-s42',
      title: '测试 /feedback 5s 逃生舱',
      workMode: 'worktree',
      status: 'running',
      lastTurnSeq: 0,
      permissionLevel: 'supervised',
      defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
      channelId: null,
      disposalPolicy: 'create_pr',
      branchName: 'feat/s42-fb-escape',
      baseBranch: 'main',
      worktreePath: '/tmp/wt-s42-escape',
      pendingApprovalCount: 0,
      sessionTrustRules: [],
      createdAtMs: Date.now(),
      updatedAtMs: Date.now(),
    };
    const submitFb = vi
      .fn()
      .mockImplementationOnce(() => new Promise(() => {}))
      .mockResolvedValueOnce({ clientCmdId: 'cmd-fb-offline-1', queuedOffline: true });
    const sendCmd = vi.fn(async () => ({ clientCmdId: 'cmd-turn', queuedOffline: false }));
    const bridge = makeMockBridge({
      submitOptimizationFeedback: submitFb,
      sendCommand: sendCmd,
    });

    render(
      <BridgeProvider bridge={bridge}>
        <OverlayStackProvider>
          <EngineeringStreamView host={HOST} snapshot={makeConn(true)} task={task} />
        </OverlayStackProvider>
      </BridgeProvider>,
    );

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, {
      target: { value: '/feedback 慢网环境下应转入离线问题池排队' },
    });
    fireEvent.click(screen.getByTestId('stream-composer-submit'));

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_100);
    });

    const queueOfflineBtn = screen.getByTestId('composer-queue-offline');
    fireEvent.click(queueOfflineBtn);

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(sendCmd).not.toHaveBeenCalled();
    expect(submitFb).toHaveBeenCalledTimes(2);
    expect(submitFb).toHaveBeenLastCalledWith(
      HOST.hostId,
      'proj-s42',
      '慢网环境下应转入离线问题池排队',
      { preferOfflineMailbox: true },
    );
    vi.useRealTimers();
  });

  it('guards config drawer Cancel button when isDirty and virtualizes Diffs above 50 lines', async () => {
    const largeDiff = Array.from(
      { length: 120 },
      (_, i) => `+ line ${i + 1}: virtualized diff payload`,
    ).join('\n');
    const bridge = makeMockBridge({
      getOptimizationDiff: vi.fn(async (_h: string, runId: string) => ({
        runId,
        projectId: 'proj-s42',
        tier: 'live_worktree' as const,
        truncated: false,
        byteLen: largeDiff.length,
        unifiedDiff: largeDiff,
      })),
    });

    render(
      <OverlayStackProvider>
        <ProjectOptimizationOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={HOST}
          projects={PROJECTS}
          initialProjectId="proj-s42"
          connectionSnapshot={makeConn(true)}
        />
      </OverlayStackProvider>,
    );

    await screen.findByTestId('optimizer-feature-tree');

    // Switch to Diff tab and verify VirtualList mounts instead of 120 raw DOM rows
    fireEvent.click(screen.getByTestId('optimizer-tab-diff'));
    const virtualList = await screen.findByTestId('optimizer-diff-virtual-list');
    expect(virtualList).toBeTruthy();

    // Open config drawer, dirty cron field, click Cancel -> triggers isDirty inline confirm!
    fireEvent.click(screen.getByTestId('optimizer-open-config-btn'));
    const cronInput = await screen.findByTestId('optimizer-cfg-cron-input');
    fireEvent.change(cronInput, { target: { value: '15 4 * * *' } });
    fireEvent.click(screen.getByTestId('optimizer-cfg-cancel-btn'));

    expect(await screen.findByTestId('overlay-dirty-keep')).toBeTruthy();
    fireEvent.click(screen.getByTestId('overlay-dirty-discard'));
    await waitFor(() => {
      expect(screen.queryByTestId('optimizer-config-drawer')).toBeNull();
    });
  });

  it('provides 3-stage latency envelope and offline-queued revoke on Unified Inbox proposals', async () => {
    vi.useFakeTimers();
    const snap = makeReadySnapshot();
    const run = snap.recentRuns[0]!;
    const proposal: OptimizationInboxProposal = {
      hostId: HOST.hostId,
      hostAlias: HOST.alias,
      projectId: 'proj-s42',
      projectName: 'cc-agent-rs',
      run,
    };
    const onApprove = vi
      .fn()
      .mockImplementationOnce(() => new Promise(() => {}))
      .mockResolvedValueOnce({ clientCmdId: 'cmd-prop-offline-1', queuedOffline: true });
    const onRevoke = vi.fn(async () => {});

    render(
      <OverlayStackProvider>
        <UnifiedInboxOverlay
          open
          mode="embedded"
          onClose={vi.fn()}
          hosts={[HOST]}
          activeHostId={HOST.hostId}
          snapshotsByHost={{ [HOST.hostId]: makeConn(true) }}
          settingsByHost={{}}
          items={[]}
          tasksByHost={{}}
          offlineQueueByHost={{
            [HOST.hostId]: [
              {
                clientCmdId: 'cmd-prop-offline-1',
                hostId: HOST.hostId,
                taskId: null,
                summaryLabel: '批准合入自优化提案',
                byteLen: 128,
                createdAtMs: Date.now(),
                expiresAtMs: Date.now() + 86_400_000,
              },
            ],
          }}
          onRefreshInbox={vi.fn(async () => {})}
          onDecideItem={vi.fn(async () => ({ clientCmdId: 'c', queuedOffline: false }))}
          onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'c', queuedOffline: false }))}
          onRevokeOfflineCommand={onRevoke}
          onJumpToTask={vi.fn()}
          onOpenDndSettings={vi.fn()}
          optimizationProposals={[proposal]}
          onApproveOptimizationProposal={onApprove}
          onDiscardOptimizationProposal={vi.fn(async () => ({
            clientCmdId: 'd',
            queuedOffline: false,
          }))}
          isMobile
        />
      </OverlayStackProvider>,
    );

    // Arm-to-Confirm approve click twice
    const approveBtn = screen.getByTestId(`inbox-proposal-approve-${run.runId}`);
    fireEvent.click(approveBtn);
    fireEvent.click(approveBtn);

    // > 150ms inline phase
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(screen.getByTestId(`inbox-proposal-inline-${run.runId}`)).toBeTruthy();

    // > 5s stalled escape hatch
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    const queueBtn = screen.getByTestId(`inbox-proposal-stalled-queue-${run.runId}`);
    fireEvent.click(queueBtn);

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(onApprove).toHaveBeenLastCalledWith(HOST.hostId, 'proj-s42', run.runId, {
      preferOfflineMailbox: true,
    });
    expect(screen.getByTestId(`inbox-proposal-offline-queued-${run.runId}`)).toBeTruthy();

    // Click `[撤回]` -> calls onRevokeOfflineCommand
    fireEvent.click(screen.getByTestId(`inbox-proposal-offline-revoke-${run.runId}`));
    await act(async () => {
      await Promise.resolve();
    });
    expect(onRevoke).toHaveBeenCalledWith(HOST.hostId, 'cmd-prop-offline-1');
    vi.useRealTimers();
  });

  it('unlocks inline sandbox approval buttons immediately when cancelling >5s hung RPC escape hatch', async () => {
    vi.useFakeTimers();
    const baseSnap = makeReadySnapshot();
    const waitingRun: OptimizationRunDto = {
      ...baseSnap.recentRuns[0]!,
      disposition: 'running',
      currentRole: 'implementer',
      pendingApprovalId: 'appr-hung-42',
    };
    const snapWithApproval: OptimizationConsoleSnapshotDto = {
      ...baseSnap,
      recentRuns: [waitingRun],
      runInFlight: true,
    };
    const pendingApprovals: PendingApprovalSummary[] = [
      {
        approvalId: 'appr-hung-42',
        taskId: 'task-opt-hung',
        sessionId: 'sess-opt-hung',
        risk: 'medium',
        toolName: 'Bash(cargo test)',
        inputJson: '{"command":"cargo test"}',
        supportsUpdatedInput: false,
        sessionTrustPrefix: 'cargo test',
        hibernated: false,
        createdAtMs: Date.now(),
      },
    ];
    const bridge = makeMockBridge({
      getOptimizationConsoleSnapshot: vi.fn(async () => snapWithApproval),
      sendCommand: vi.fn(
        () => new Promise<{ clientCmdId: string; queuedOffline: boolean }>(() => {}),
      ),
    });

    render(
      <OverlayStackProvider>
        <ProjectOptimizationOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={HOST}
          projects={PROJECTS}
          initialProjectId="proj-s42"
          initialSnapshot={snapWithApproval}
          connectionSnapshot={makeConn(true)}
          pendingApprovals={pendingApprovals}
        />
      </OverlayStackProvider>,
    );

    const approveBtn = screen.getByTestId('optimizer-inline-approve-btn') as HTMLButtonElement;
    expect(approveBtn.disabled).toBe(false);
    fireEvent.click(approveBtn);
    expect(approveBtn.disabled).toBe(true);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_100);
    });

    const cancelEscapeBtn = screen.getByTestId('optimizer-escape-cancel-btn');
    fireEvent.click(cancelEscapeBtn);

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect((screen.getByTestId('optimizer-inline-approve-btn') as HTMLButtonElement).disabled).toBe(
      false,
    );
    vi.useRealTimers();
  });

  it('exposes header tree init, validates role modelId inline without poisoning cronError, and exposes >5s escape inside config drawer', async () => {
    vi.useFakeTimers();
    const initTree = vi.fn(async () => ({ clientCmdId: 'cmd-init-hdr', queuedOffline: false }));
    const updateCfg = vi.fn(
      () => new Promise<{ clientCmdId: string; queuedOffline: boolean }>(() => {}),
    );
    const bridge = makeMockBridge({
      initOptimizationFeatureTree: initTree,
      updateOptimizationConfig: updateCfg,
    });

    render(
      <OverlayStackProvider>
        <ProjectOptimizationOverlay
          open
          onClose={vi.fn()}
          bridge={bridge}
          host={HOST}
          projects={PROJECTS}
          initialProjectId="proj-s42"
          initialSnapshot={makeReadySnapshot()}
          connectionSnapshot={makeConn(true)}
        />
      </OverlayStackProvider>,
    );

    // 1. Header `[加载/推导三级功能树]` triggers initOptimizationFeatureTree
    fireEvent.click(screen.getByTestId('optimizer-header-init-tree-btn'));
    await act(async () => {
      await Promise.resolve();
    });
    expect(initTree).toHaveBeenCalledWith(HOST.hostId, 'proj-s42', undefined);

    // 2. Open config drawer, clear architect modelId -> inline validation disables Save, typing valid ID re-enables immediately
    fireEvent.click(screen.getByTestId('optimizer-open-config-btn'));
    const modelInput = screen.getByTestId('optimizer-role-model-architect') as HTMLInputElement;
    const saveBtn = screen.getByTestId('optimizer-cfg-save-btn') as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(false);

    fireEvent.change(modelInput, { target: { value: '   ' } });
    expect(saveBtn.disabled).toBe(true);
    expect(screen.getByTestId('optimizer-config-drawer').textContent).toContain(
      '请填写有效的模型 ID',
    );

    fireEvent.change(modelInput, { target: { value: 'claude-opus-4-6' } });
    expect(saveBtn.disabled).toBe(false);

    // 3. Hung >5s updateOptimizationConfig exposes escape bar INSIDE z-palette drawer and cancelling unlocks Cancel button
    fireEvent.click(saveBtn);
    expect((screen.getByTestId('optimizer-cfg-cancel-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_100);
    });

    const drawerCancelEscape = screen.getByTestId('optimizer-drawer-escape-cancel-btn');
    fireEvent.click(drawerCancelEscape);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect((screen.getByTestId('optimizer-cfg-cancel-btn') as HTMLButtonElement).disabled).toBe(
      false,
    );
    vi.useRealTimers();
  });
});
