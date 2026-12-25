import { StrictMode } from 'react';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type {
  HostConnectionSnapshot,
  HostSummary,
  PendingApprovalSummary,
  SearchHit,
  UnifiedInboxItem,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { App } from '../../../App';
import {
  GlobalCommandPalette,
  buildMatchedSnippet,
  mergeHybridSearchHits,
  splitHighlightSegments,
} from '..';
import {
  QuickApprovalFloatingOverlay,
  filterQuickApprovalQueue,
  synthesizeNativeTrayBadgeState,
} from '../../native-shell';

const HOSTS: HostSummary[] = [
  {
    hostId: 'host-mac',
    alias: 'MacBook-Pro',
    osKind: 'macos',
    online: true,
    rttMs: 1,
    routeTier: 'tier0_ipc',
    lastEventSeq: 120,
    authorizedDeviceCount: 2,
  },
  {
    hostId: 'host-win11',
    alias: 'Win11-Workstation',
    osKind: 'windows',
    online: true,
    rttMs: 14,
    routeTier: 'tier2_p2p_quic',
    lastEventSeq: 88,
    authorizedDeviceCount: 2,
  },
];

function makeSnapshot(
  hostId: string,
  hostAlias: string,
  overrides: Partial<HostConnectionSnapshot> = {},
): HostConnectionSnapshot {
  return {
    hostId,
    hostAlias,
    phase: 'ready',
    routeTier: 'tier0_ipc',
    rttUs: 1000,
    relayReachable: true,
    lastEventSeq: 100,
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
    ...overrides,
  };
}

describe('S-31 Palette Model, Hybrid Search Merge & Native Tray Synthesis', () => {
  it('centers far keyword matches and splits XSS-safe highlight segments', () => {
    const longText = `${'普通上下文工程输出记录与状态日志 '.repeat(12)}目标符号 ProcessTreeGuard::kill_tree 回收成功`;
    const snippet = buildMatchedSnippet(longText, 'ProcessTreeGuard::kill_tree', 72);
    expect(snippet).toContain('ProcessTreeGuard::kill_tree');
    expect(snippet.startsWith('…')).toBe(true);

    const segments = splitHighlightSegments(snippet, 'ProcessTreeGuard::kill_tree');
    expect(segments.some((s) => s.matched && s.text === 'ProcessTreeGuard::kill_tree')).toBe(true);
  });

  it('deduplicates hybrid local+remote hits by (hostId, eventSeq) preferring remote metadata', () => {
    const local: SearchHit[] = [
      {
        hostId: 'host-mac',
        eventSeq: 42,
        projectId: 'p1',
        taskId: 't1',
        kind: 'message_completed',
        tsMs: 2000,
        snippet: 'local snippet',
        hostAlias: 'MacBook-Pro',
      },
    ];
    const remote: SearchHit[] = [
      {
        hostId: 'host-mac',
        eventSeq: 42,
        projectId: 'p1',
        taskId: 't1',
        kind: 'message_completed',
        tsMs: 2000,
        snippet: 'remote authoritative FTS5 snippet',
        taskTitle: '核心引擎任务',
        hostAlias: 'MacBook-Pro',
      },
      {
        hostId: 'host-win11',
        eventSeq: 99,
        projectId: 'p2',
        taskId: 't2',
        kind: 'tool_call_started',
        tsMs: 3000,
        snippet: 'Win11 hit',
        hostAlias: 'Win11-Workstation',
      },
    ];
    const merged = mergeHybridSearchHits(local, remote, 20);
    expect(merged).toHaveLength(2);
    expect(merged[0]?.eventSeq).toBe(99);
    expect(merged[1]?.snippet).toBe('remote authoritative FTS5 snippet');
    expect(merged[1]?.taskTitle).toBe('核心引擎任务');
  });

  it('synthesizes NativeTrayBadgeState excluding muted items and orders unmuted approvals first', () => {
    const snaps: Record<string, HostConnectionSnapshot> = {
      'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
      'host-win11': makeSnapshot('host-win11', 'Win11-Workstation', {
        phase: 'offline',
        routeTier: 'offline',
      }),
    };
    const items: UnifiedInboxItem[] = [
      {
        itemId: 'host-mac:approval:muted-1',
        hostId: 'host-mac',
        hostAlias: 'MacBook-Pro',
        projectId: 'p1',
        taskId: 't-muted',
        taskTitle: '静音任务',
        kind: 'approval',
        urgencyRank: 1,
        summary: 'cargo bench',
        muted: true,
        createdAtMs: 1000,
        approvalId: 'muted-1',
        planId: null,
        proposalId: null,
        assetBlake3Hex: null,
        escalationId: null,
      },
      {
        itemId: 'host-win11:approval:win-1',
        hostId: 'host-win11',
        hostAlias: 'Win11-Workstation',
        projectId: 'p2',
        taskId: 't-win',
        taskTitle: 'Win11 编译',
        kind: 'approval',
        urgencyRank: 1,
        summary: 'cargo build',
        muted: false,
        createdAtMs: 2000,
        approvalId: 'win-1',
        planId: null,
        proposalId: null,
        assetBlake3Hex: null,
        escalationId: null,
      },
      {
        itemId: 'host-mac:escalation:esc-1',
        hostId: 'host-mac',
        hostAlias: 'MacBook-Pro',
        projectId: 'p1',
        taskId: 't-mac',
        taskTitle: '主线任务',
        kind: 'supervisor_escalation',
        urgencyRank: 0,
        summary: '连续失败需人工介入',
        muted: false,
        createdAtMs: 1500,
        approvalId: null,
        planId: null,
        proposalId: null,
        assetBlake3Hex: null,
        escalationId: 'esc-1',
      },
    ];

    const tray = synthesizeNativeTrayBadgeState(HOSTS, snaps, items);
    expect(tray.pendingCount).toBe(2);
    expect(tray.urgentEscalationCount).toBe(1);
    expect(tray.onlineHostCount).toBe(1);
    expect(tray.totalHostCount).toBe(2);
    expect(tray.tooltip).toContain('待处理 2 项');
    expect(tray.tooltip).toContain('含 1 项监督升级');

    const queue = filterQuickApprovalQueue(items);
    expect(queue).toHaveLength(2);
    expect(queue[0]?.approvalId).toBe('win-1');
    expect(queue[1]?.approvalId).toBe('muted-1');
  });
});

describe('S-31 GlobalCommandPalette UI, IME Guard, Virtualization & Error Preservation', () => {
  it('blocks Enter during Chinese IME composition, highlights hits, preserves query on error, and copies contact email', async () => {
    const onClose = vi.fn();
    const onExecuteCommand = vi.fn();
    const onJumpToSearchHit = vi.fn().mockReturnValue(true);
    const onSearchGlobal = vi
      .fn()
      .mockResolvedValueOnce({
        hits: [
          {
            hostId: 'host-win11',
            eventSeq: 501,
            projectId: 'p-win',
            taskId: 't-win',
            kind: 'message_completed',
            tsMs: Date.now() - 10_000,
            snippet: 'Win11 孙进程回收与句柄隔离验证完成',
            taskTitle: 'Win11 JobObject 守护',
            hostAlias: 'Win11-Workstation',
          },
        ],
        offlinePartial: true,
      })
      .mockRejectedValueOnce({
        code: 'INTERNAL_ERROR',
        hostId: '全部宿主机',
        harness: null,
        summary: '历史检索暂时不可用，已保留输入关键词',
        recovery: { kind: 'retry_operation', label: '重试检索' },
      });

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <GlobalCommandPalette
            open
            onClose={onClose}
            hosts={HOSTS}
            activeHostId="host-mac"
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
              'host-win11': makeSnapshot('host-win11', 'Win11-Workstation', {
                phase: 'offline',
                routeTier: 'offline',
              }),
            }}
            desktopMainView="stream"
            isMobile={false}
            theme="dark"
            unmutedInboxCount={2}
            quickApprovalCount={1}
            onSearchGlobal={onSearchGlobal}
            onExecuteCommand={onExecuteCommand}
            onJumpToSearchHit={onJumpToSearchHit}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const input = screen.getByTestId('cmdk-search-input') as HTMLInputElement;

    // Dual Chinese IME guard: Enter while composing MUST NOT execute command or close palette
    fireEvent.compositionStart(input);
    fireEvent.keyDown(input, { key: 'Enter', keyCode: 229 });
    expect(onExecuteCommand).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.compositionEnd(input);

    // Search CJK query -> wait for debounced hit + offlinePartial banner + highlighted <mark>
    fireEvent.change(input, { target: { value: '孙进程回收' } });
    await waitFor(() => {
      expect(screen.getByTestId('cmdk-hit-row-host-win11-501')).toBeTruthy();
    });
    expect(screen.getByTestId('cmdk-offline-partial-banner').textContent).toContain(
      '宿主机离线 · 当前展示本机已缓存结果',
    );
    expect(screen.getByTestId('cmdk-hits-summary').textContent).toContain('本地 FTS5');
    const marks = document.querySelectorAll('mark.cc-cmdk-highlight');
    expect(marks.length).toBeGreaterThan(0);
    expect(marks[0]?.textContent).toBe('孙进程回收');

    // Contact email quiet footer & copy feedback
    expect(screen.getByTestId('cmdk-contact-mailto').getAttribute('href')).toBe(
      'mailto:gordonhu2025@gmail.com',
    );
    fireEvent.click(screen.getByTestId('cmdk-copy-contact-btn'));
    expect(screen.getByTestId('cmdk-copy-contact-btn').textContent).toContain('已复制');

    // Scope switch triggering rejected search -> preserves typed query, clears stale hits & stale offline banner, renders ErrorBanner
    fireEvent.click(screen.getByTestId('cmdk-scope-host-host-win11'));
    await waitFor(() => {
      expect(screen.getByTestId('cmdk-error-banner')).toBeTruthy();
    });
    expect(input.value).toBe('孙进程回收');
    expect(screen.queryByTestId('cmdk-hit-row-host-win11-501')).toBeNull();
    expect(screen.queryByTestId('cmdk-offline-partial-banner')).toBeNull();

    // Recover and jump on Enter
    onSearchGlobal.mockResolvedValueOnce({
      hits: [
        {
          hostId: 'host-win11',
          eventSeq: 501,
          projectId: 'p-win',
          taskId: 't-win',
          kind: 'message_completed',
          tsMs: Date.now() - 10_000,
          snippet: 'Win11 孙进程回收与句柄隔离验证完成',
          taskTitle: 'Win11 JobObject 守护',
          hostAlias: 'Win11-Workstation',
        },
      ],
      offlinePartial: false,
    });
    fireEvent.click(screen.getByRole('button', { name: '重试检索' }));
    await waitFor(() => {
      expect(screen.getByTestId('cmdk-hit-row-host-win11-501')).toBeTruthy();
    });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onJumpToSearchHit).toHaveBeenCalledWith(
      expect.objectContaining({ hostId: 'host-win11', eventSeq: 501 }),
    );
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('activates VirtualList for > 50 hits and never snaps back scope on hosts array ticks', async () => {
    const manyHits: SearchHit[] = Array.from({ length: 58 }, (_, i) => ({
      hostId: 'host-mac',
      eventSeq: 1000 + i,
      projectId: 'p-mac',
      taskId: 't-mac',
      kind: 'message_completed',
      tsMs: Date.now() - i * 1000,
      snippet: `FTS5 批量检索条目 #${i + 1}`,
      taskTitle: 'Mac FTS5 压测任务',
      hostAlias: 'MacBook-Pro',
    }));
    const onSearchGlobal = vi.fn().mockResolvedValue({ hits: manyHits, offlinePartial: false });
    const onJumpToSearchHit = vi.fn().mockReturnValue(false);

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <GlobalCommandPalette
            open
            onClose={vi.fn()}
            hosts={HOSTS}
            activeHostId="host-mac"
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
              'host-win11': makeSnapshot('host-win11', 'Win11-Workstation'),
            }}
            desktopMainView="stream"
            isMobile={false}
            theme="dark"
            unmutedInboxCount={0}
            quickApprovalCount={0}
            onSearchGlobal={onSearchGlobal}
            onExecuteCommand={vi.fn()}
            onJumpToSearchHit={onJumpToSearchHit}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('cmdk-scope-host-host-mac'));
    expect(screen.getByTestId('cmdk-scope-host-host-mac').getAttribute('aria-checked')).toBe('true');

    // Simulate live snapshot tick creating a new `hosts` array reference
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <GlobalCommandPalette
            open
            onClose={vi.fn()}
            hosts={HOSTS.map((h) => ({ ...h, lastEventSeq: h.lastEventSeq + 1 }))}
            activeHostId="host-mac"
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
              'host-win11': makeSnapshot('host-win11', 'Win11-Workstation'),
            }}
            desktopMainView="stream"
            isMobile={false}
            theme="dark"
            unmutedInboxCount={0}
            quickApprovalCount={0}
            onSearchGlobal={onSearchGlobal}
            onExecuteCommand={vi.fn()}
            onJumpToSearchHit={onJumpToSearchHit}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('cmdk-scope-host-host-mac').getAttribute('aria-checked')).toBe('true');

    fireEvent.change(screen.getByTestId('cmdk-search-input'), {
      target: { value: 'FTS5 批量检索' },
    });
    await waitFor(() => {
      expect(screen.getByTestId('cmdk-virtual-list')).toBeTruthy();
    });

    // Selecting a detached/unavailable hit renders gentle jump-unavailable notice
    fireEvent.keyDown(screen.getByTestId('cmdk-search-input'), { key: 'Enter' });
    expect(screen.getByTestId('cmdk-jump-unavailable-banner')).toBeTruthy();
  });

  it('suppresses EmptyState flash during 200ms debounce and triggers exactly one search on scope switch', async () => {
    const onSearchGlobal = vi.fn().mockResolvedValue({ hits: [], offlinePartial: false });

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <GlobalCommandPalette
            open
            onClose={vi.fn()}
            hosts={HOSTS}
            activeHostId="host-mac"
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
              'host-win11': makeSnapshot('host-win11', 'Win11-Workstation'),
            }}
            desktopMainView="stream"
            isMobile={false}
            theme="dark"
            unmutedInboxCount={0}
            quickApprovalCount={0}
            onSearchGlobal={onSearchGlobal}
            onExecuteCommand={vi.fn()}
            onJumpToSearchHit={vi.fn().mockReturnValue(true)}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const input = screen.getByTestId('cmdk-search-input');
    fireEvent.change(input, { target: { value: 'zzzz-unmatched-symbol-999' } });
    // Immediately inside the 200ms debounce window: EmptyState MUST NOT flash before search settles!
    expect(screen.queryByTestId('cmdk-empty-state')).toBeNull();

    await waitFor(() => {
      expect(screen.getByTestId('cmdk-empty-state')).toBeTruthy();
    });
    expect(onSearchGlobal).toHaveBeenCalledTimes(1);

    // Switching scope executes immediately ONCE and MUST NOT fire a duplicate debounced search 200ms later
    fireEvent.click(screen.getByTestId('cmdk-scope-host-host-win11'));
    await waitFor(() => {
      expect(onSearchGlobal).toHaveBeenCalledTimes(2);
    });
    await new Promise((r) => setTimeout(r, 260));
    expect(onSearchGlobal).toHaveBeenCalledTimes(2);
  });

  it('renders multiple project_title hits on the same host with distinct keys (zero React duplicate-key warning)', async () => {
    const consoleErrSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    const onSearchGlobal = vi.fn().mockResolvedValue({
      hits: [
        {
          hostId: 'host-mac',
          eventSeq: 0,
          projectId: 'proj-alpha',
          taskId: null,
          kind: 'project_title',
          tsMs: 1000,
          snippet: 'alpha-repo · /work/alpha-repo',
          taskTitle: 'alpha-repo',
          hostAlias: 'MacBook-Pro',
        },
        {
          hostId: 'host-mac',
          eventSeq: 0,
          projectId: 'proj-beta',
          taskId: null,
          kind: 'project_title',
          tsMs: 2000,
          snippet: 'beta-repo · /work/beta-repo',
          taskTitle: 'beta-repo',
          hostAlias: 'MacBook-Pro',
        },
      ],
      offlinePartial: false,
    });

    try {
      render(
        <ThemeProvider initialTheme="dark">
          <OverlayStackProvider>
            <GlobalCommandPalette
              open
              onClose={vi.fn()}
              hosts={HOSTS}
              activeHostId="host-mac"
              snapshotsByHost={{
                'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
              }}
              desktopMainView="stream"
              isMobile={false}
              theme="dark"
              unmutedInboxCount={0}
              quickApprovalCount={0}
              onSearchGlobal={onSearchGlobal}
              onExecuteCommand={vi.fn()}
              onJumpToSearchHit={vi.fn().mockReturnValue(true)}
            />
          </OverlayStackProvider>
        </ThemeProvider>,
      );

      fireEvent.change(screen.getByTestId('cmdk-search-input'), { target: { value: 'repo' } });
      await waitFor(() => {
        expect(screen.getAllByTestId('cmdk-hit-row-host-mac-0')).toHaveLength(2);
      });
      const dupKeyWarnings = consoleErrSpy.mock.calls.filter((args) =>
        String(args[0] ?? '').includes('same key'),
      );
      expect(dupKeyWarnings).toHaveLength(0);
    } finally {
      consoleErrSpy.mockRestore();
    }
  });

  it('navigates > 50 hits inside VirtualList via ArrowDown/ArrowUp under StrictMode with zero console.error warnings', async () => {
    const consoleErrSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    const manyHits: SearchHit[] = Array.from({ length: 60 }, (_, i) => ({
      hostId: 'host-mac',
      eventSeq: 2000 + i,
      projectId: 'p-mac',
      taskId: 't-mac',
      kind: 'message_completed',
      tsMs: Date.now() - i * 1000,
      snippet: `StrictMode 虚拟列表键盘导航 #${i + 1}`,
      taskTitle: 'Mac 虚拟列表测试',
      hostAlias: 'MacBook-Pro',
    }));
    const onSearchGlobal = vi.fn().mockResolvedValue({ hits: manyHits, offlinePartial: false });

    try {
      render(
        <StrictMode>
          <ThemeProvider initialTheme="dark">
            <OverlayStackProvider>
              <GlobalCommandPalette
                open
                onClose={vi.fn()}
                hosts={HOSTS}
                activeHostId="host-mac"
                snapshotsByHost={{
                  'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
                }}
                desktopMainView="stream"
                isMobile={false}
                theme="dark"
                unmutedInboxCount={0}
                quickApprovalCount={0}
                onSearchGlobal={onSearchGlobal}
                onExecuteCommand={vi.fn()}
                onJumpToSearchHit={vi.fn().mockReturnValue(true)}
              />
            </OverlayStackProvider>
          </ThemeProvider>
        </StrictMode>,
      );

      const input = screen.getByTestId('cmdk-search-input');
      fireEvent.change(input, { target: { value: 'StrictMode' } });
      await waitFor(() => {
        expect(screen.getByTestId('cmdk-virtual-list')).toBeTruthy();
      });

      fireEvent.keyDown(input, { key: 'ArrowDown' });
      fireEvent.keyDown(input, { key: 'ArrowDown' });
      fireEvent.keyDown(input, { key: 'ArrowUp' });

      expect(consoleErrSpy).not.toHaveBeenCalled();
    } finally {
      consoleErrSpy.mockRestore();
    }
  });
});

describe('S-31 QuickApprovalFloatingWindow & Standalone ?window=quick-approval Route', () => {
  const sampleInbox: UnifiedInboxItem[] = [
    {
      itemId: 'host-mac:approval:appr-1',
      hostId: 'host-mac',
      hostAlias: 'MacBook-Pro',
      projectId: 'p-mac',
      taskId: 't-mac',
      taskTitle: 'Mac 发布构建',
      kind: 'approval',
      urgencyRank: 1,
      summary: 'cargo test --workspace',
      muted: false,
      createdAtMs: 1000,
      approvalId: 'appr-1',
      planId: null,
      proposalId: null,
      assetBlake3Hex: null,
      escalationId: null,
    },
  ];
  const sampleDetails: Record<string, PendingApprovalSummary[]> = {
    'host-mac': [
      {
        approvalId: 'appr-1',
        taskId: 't-mac',
        sessionId: 'sess-1',
        risk: 'high',
        toolName: 'Bash',
        inputJson: JSON.stringify({ command: 'cargo test --workspace', cwd: '/repo/cc-agent-rs' }),
        supportsUpdatedInput: true,
        sessionTrustPrefix: 'cargo test',
        hibernated: false,
        createdAtMs: 1000,
      },
    ],
  };

  it('approves head item via Cmd+Enter, supports offline queue revoke, and guards IncompatibleMajor', async () => {
    const onSubmitApproval = vi
      .fn()
      .mockResolvedValueOnce({ clientCmdId: 'cmd-1', queuedOffline: true });
    const onRevokeOfflineCommand = vi.fn().mockResolvedValue(undefined);
    const onOpenUpgradeGuide = vi.fn();

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <QuickApprovalFloatingOverlay
            open
            onClose={vi.fn()}
            hosts={HOSTS}
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro', {
                phase: 'offline',
                routeTier: 'offline',
              }),
            }}
            inboxItems={sampleInbox}
            pendingApprovalsByHost={sampleDetails}
            onSubmitApproval={onSubmitApproval}
            onRevokeOfflineCommand={onRevokeOfflineCommand}
            onOpenUpgradeGuide={onOpenUpgradeGuide}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('quick-approval-queue-counter').textContent).toContain(
      '剩余 1 项跨机待审批 · ⌘↵ 批准并执行',
    );
    fireEvent.keyDown(window, { key: 'Enter', metaKey: true });
    await waitFor(() => {
      expect(onSubmitApproval).toHaveBeenCalledWith('host-mac', 'appr-1', 'allow_once', {
        preferOfflineMailbox: true,
      });
    });
    expect(screen.getByTestId('quick-approval-offline-queued-banner')).toBeTruthy();
    // Duplicate offline enqueue MUST be blocked while head item is already queued
    expect((screen.getByTestId('quick-approval-approve-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId('quick-approval-deny-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.click(screen.getByTestId('quick-approval-offline-revoke-btn'));
    await waitFor(() => {
      expect(onRevokeOfflineCommand).toHaveBeenCalledWith('host-mac', 'cmd-1');
    });

    // IncompatibleMajor disables writes and surfaces upgrade guide button
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <QuickApprovalFloatingOverlay
            open
            onClose={vi.fn()}
            hosts={HOSTS}
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro', {
                phase: 'incompatible_major',
                capabilities: {
                  protocolMajor: 3,
                  protocolMinor: 0,
                  supportsTurnRollback: true,
                  supportsRemoteClone: true,
                  supportsRmcpTeam: true,
                  supportsStr0mLan: false,
                },
              }),
            }}
            inboxItems={sampleInbox}
            pendingApprovalsByHost={sampleDetails}
            onSubmitApproval={onSubmitApproval}
            onRevokeOfflineCommand={onRevokeOfflineCommand}
            onOpenUpgradeGuide={onOpenUpgradeGuide}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('quick-approval-incompatible-banner')).toBeTruthy();
    expect((screen.getByTestId('quick-approval-approve-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.click(screen.getByTestId('quick-approval-upgrade-btn'));
    expect(onOpenUpgradeGuide).toHaveBeenCalledWith('host-mac');
  });

  it('replays exact failed deny or revoke action on ErrorBanner recovery (NEVER allow_once) and handles APPROVAL_ALREADY_RESOLVED gracefully', async () => {
    const onSubmitApproval = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'INTERNAL_ERROR',
        hostId: 'MacBook-Pro',
        harness: null,
        summary: '拒绝提交失败',
        recovery: { kind: 'retry_operation', label: '重试拒绝' },
      })
      .mockResolvedValueOnce({ clientCmdId: 'cmd-deny-queued', queuedOffline: true })
      .mockRejectedValueOnce({
        code: 'APPROVAL_ALREADY_RESOLVED',
        hostId: 'MacBook-Pro',
        harness: null,
        summary: '该审批已被其他设备处理',
        recovery: { kind: 'retry_operation', label: '知道了' },
      });
    const onRevokeOfflineCommand = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'INTERNAL_ERROR',
        hostId: 'MacBook-Pro',
        harness: null,
        summary: '撤回失败',
        recovery: { kind: 'retry_operation', label: '重试撤回' },
      })
      .mockResolvedValueOnce(undefined);

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <QuickApprovalFloatingOverlay
            open
            onClose={vi.fn()}
            hosts={HOSTS}
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
            }}
            inboxItems={sampleInbox}
            pendingApprovalsByHost={sampleDetails}
            onSubmitApproval={onSubmitApproval}
            onRevokeOfflineCommand={onRevokeOfflineCommand}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // 1. Click DENY -> fails -> clicking ErrorBanner retry MUST retry DENY, NEVER allow_once!
    fireEvent.click(screen.getByTestId('quick-approval-deny-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('quick-approval-error-banner')).toBeTruthy();
    });
    const retryDenyBtn = screen.getByRole('button', { name: '重试拒绝' });
    fireEvent.click(retryDenyBtn);
    await waitFor(() => {
      expect(onSubmitApproval).toHaveBeenCalledTimes(2);
    });
    expect(onSubmitApproval).toHaveBeenNthCalledWith(1, 'host-mac', 'appr-1', 'deny', {
      preferOfflineMailbox: false,
    });
    expect(onSubmitApproval).toHaveBeenNthCalledWith(2, 'host-mac', 'appr-1', 'deny', {
      preferOfflineMailbox: false,
    });

    // 2. Retry succeeded with queuedOffline: true -> click revoke -> fails -> clicking retry MUST call revoke, NOT allow_once!
    await waitFor(() => {
      expect(screen.getByTestId('quick-approval-offline-revoke-btn')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('quick-approval-offline-revoke-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('quick-approval-error-banner')).toBeTruthy();
    });
    fireEvent.click(screen.getByRole('button', { name: '重试撤回' }));
    await waitFor(() => {
      expect(onRevokeOfflineCommand).toHaveBeenCalledTimes(2);
    });
    expect(onSubmitApproval).toHaveBeenCalledTimes(2);

    // 3. Concurrent APPROVAL_ALREADY_RESOLVED clears busy cleanly without showing a red error banner
    fireEvent.click(screen.getByTestId('quick-approval-approve-btn'));
    await waitFor(() => {
      expect(onSubmitApproval).toHaveBeenCalledTimes(3);
    });
    expect(screen.queryByTestId('quick-approval-error-banner')).toBeNull();
  });

  it('clears stale offlineQueuedNotice banner automatically when the queued approval resolves and leaves queue', async () => {
    const onSubmitApproval = vi
      .fn()
      .mockResolvedValueOnce({ clientCmdId: 'cmd-offline-9', queuedOffline: true });

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <QuickApprovalFloatingOverlay
            open
            onClose={vi.fn()}
            hosts={HOSTS}
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro', {
                phase: 'offline',
                routeTier: 'offline',
              }),
            }}
            inboxItems={sampleInbox}
            pendingApprovalsByHost={sampleDetails}
            onSubmitApproval={onSubmitApproval}
            onRevokeOfflineCommand={vi.fn().mockResolvedValue(undefined)}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('quick-approval-approve-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('quick-approval-offline-queued-banner')).toBeTruthy();
    });

    // Host reconnects & consumes the queued approval -> queue becomes empty -> stale banner MUST clear!
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <QuickApprovalFloatingOverlay
            open
            onClose={vi.fn()}
            hosts={HOSTS}
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro'),
            }}
            inboxItems={[]}
            pendingApprovalsByHost={{ 'host-mac': [] }}
            onSubmitApproval={onSubmitApproval}
            onRevokeOfflineCommand={vi.fn().mockResolvedValue(undefined)}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.queryByTestId('quick-approval-offline-queued-banner')).toBeNull();
    });
    expect(screen.getByTestId('quick-approval-empty-state')).toBeTruthy();
  });

  it('renders QuickApprovalStandaloneWindow on ?window=quick-approval route', async () => {
    const prevSearch = window.location.search;
    window.history.pushState({}, '', '/?window=quick-approval');
    try {
      render(<App />);
      await waitFor(() => {
        expect(screen.getByTestId('quick-approval-standalone-window')).toBeTruthy();
      });
      await act(async () => {
        fireEvent.keyDown(window, { key: 'Escape' });
      });
      expect(screen.getByTestId('quick-approval-standalone-hidden-state')).toBeTruthy();
    } finally {
      window.history.pushState({}, '', `/${prevSearch}`);
    }
  });
});
