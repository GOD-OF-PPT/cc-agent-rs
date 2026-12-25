import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  AppError,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  PendingApprovalSummary,
  TaskAssetSummary,
  TaskDetail,
  UnifiedInboxItem,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  DEFAULT_PLAN_REJECT_FEEDBACK,
  MUTE_PERMANENT_SENTINEL,
  MobileRootTabBar,
  MultiHostSwitcher,
  TaskMuteControl,
  UnifiedInboxOverlay,
  buildInlineDecisionCommand,
  countUnmutedInboxItemsByHost,
  formatGlobalDndSummary,
  formatMuteBadgeLabel,
  isTaskMuteActive,
  synthesizeUnifiedInboxItems,
} from '..';

function makeHost(overrides: Partial<HostSummary> = {}): HostSummary {
  return {
    hostId: 'host-mac-studio-01',
    alias: 'MacBook-Pro-M4',
    osKind: 'macos',
    online: true,
    rttMs: 0,
    routeTier: 'tier0_ipc',
    lastEventSeq: 120,
    authorizedDeviceCount: 2,
    ...overrides,
  };
}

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
    rttUs: 100,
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
    relayReachable: true,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: 8 * 1024 * 1024,
    lastEventSeq: 120,
    statusError: null,
    ...overrides,
  };
}

function makeSettings(hostId: string, overrides: Partial<EffectiveSettings> = {}): EffectiveSettings {
  return {
    hostId,
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    permissionLevel: 'supervised',
    disposalPolicy: 'create_pr',
    relayUrl: null,
    managedCloneRoot: '~/.cc-agent-rs/repos',
    dndStartHhmm: '23:00',
    dndEndHhmm: '08:00',
    dndTimezone: 'Asia/Shanghai',
    equivalenceGroups: [],
    quotaWarningPct: 80,
    ...overrides,
  };
}

function makeTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: 'host-mac-studio-01',
    taskId: 'task-mac-1',
    projectId: 'proj-mac',
    title: '多宿主机连接池测试任务',
    workMode: 'worktree',
    status: 'running',
    lastTurnSeq: 2,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s29',
    baseBranch: 'main',
    worktreePath: '/tmp/wt/s29',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_010_000,
    ...overrides,
  };
}

function makeInboxItem(overrides: Partial<UnifiedInboxItem> = {}): UnifiedInboxItem {
  return {
    itemId: 'host-win11:approval:appr-1',
    hostId: 'host-win11',
    hostAlias: 'Win11-Workstation',
    projectId: 'proj-win',
    taskId: 'task-win-1',
    taskTitle: 'Win11 CUDA 回归测试',
    kind: 'approval',
    urgencyRank: 1,
    summary: 'Bash · cargo test --workspace',
    muted: false,
    createdAtMs: Date.now() - 120_000,
    approvalId: 'appr-1',
    planId: null,
    proposalId: null,
    assetBlake3Hex: null,
    escalationId: null,
    ...overrides,
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe('S-29 inboxModel pure logic', () => {
  it('evaluates mute activation, formatting, DND summary, and inline decision commands accurately', () => {
    const now = 1_760_000_000_000;
    expect(isTaskMuteActive(null, now)).toBe(false);
    expect(isTaskMuteActive(undefined, now)).toBe(false);
    expect(isTaskMuteActive(now - 1, now)).toBe(false);
    expect(isTaskMuteActive(now + 1_800_000, now)).toBe(true);
    expect(isTaskMuteActive(MUTE_PERMANENT_SENTINEL, now)).toBe(true);
    expect(formatMuteBadgeLabel(MUTE_PERMANENT_SENTINEL, now)).toBe('已永久静音');
    expect(formatMuteBadgeLabel(now + 1_800_000, now)).toContain('30m');
    expect(formatGlobalDndSummary(makeSettings('host-mac'))).toContain('23:00 – 08:00');
    expect(
      formatGlobalDndSummary(makeSettings('host-mac', { dndStartHhmm: null, dndEndHhmm: null })),
    ).toBe('全局免打扰：未启用');

    const planItem = makeInboxItem({
      kind: 'plan',
      urgencyRank: 2,
      approvalId: null,
      planId: 'plan-1',
    });
    const rejectPlanCmd = buildInlineDecisionCommand(planItem, 'reject');
    expect(rejectPlanCmd).toEqual({
      type: 'decide_plan',
      plan_id: 'plan-1',
      approved: false,
      feedback: DEFAULT_PLAN_REJECT_FEEDBACK,
    });
  });

  it('synthesizes all 5 inbox kinds in strict urgency + timestamp order across multiple hosts', () => {
    const now = 1_760_000_500_000;
    const macHost = makeHost({ hostId: 'host-mac', alias: 'MacBook-Pro' });
    const winHost = makeHost({ hostId: 'host-win', alias: 'Win11-Workstation', osKind: 'windows' });

    const macTask = makeTask({
      hostId: 'host-mac',
      taskId: 't-mac',
      projectId: 'p-mac',
      mutedUntilMs: MUTE_PERMANENT_SENTINEL,
      activePlan: {
        planId: 'plan-mac',
        taskId: 't-mac',
        summary: '4 步计划',
        steps: [],
        status: 'pending_approval',
        feedback: null,
        decidedBy: null,
        createdAtMs: now - 10_000,
        decidedAtMs: null,
      },
    });
    const winTask = makeTask({
      hostId: 'host-win',
      taskId: 't-win',
      projectId: 'p-win',
      teamTopology: {
        templateId: 'builtin',
        templateName: '旗舰团队',
        roles: [],
        subtasks: [],
        agentsMdProposals: [
          {
            proposalId: 'prop-win',
            taskId: 't-win',
            proposedBy: 'orchestrator',
            rationale: '补充 AGENTS.md 规则',
            baselineBlake3: 'a'.repeat(64),
            unifiedDiff: '+rule',
            proposedContent: 'rule',
            status: 'pending_approval',
            decidedBy: null,
            createdAtMs: now - 5_000,
          },
        ],
        supervisor: {
          activeFlight: false,
          zeroResidentProcess: true,
          lastInspectedEventSeq: 10,
          lastWakeupAtMs: now - 30_000,
          nextPeriodicCheckAtMs: null,
          stallDeadlineAtMs: null,
          sharedQuotaThrottled: false,
          coalescedPendingTriggers: 0,
          activeEscalation: {
            escalationId: 'esc-win',
            taskId: 't-win',
            raisedBy: 'supervisor',
            trigger: 'stall20m',
            severity: 'critical',
            summary: '停滞 20 分钟升级告警',
            suggestedAction: null,
            acknowledged: false,
            createdAtMs: now - 20_000,
          },
          recentNotes: [],
        },
      },
    });
    const approvals: Record<string, PendingApprovalSummary[]> = {
      'host-win': [
        {
          approvalId: 'appr-win',
          taskId: 't-win',
          sessionId: 'sess-1',
          risk: 'medium',
          toolName: 'Bash',
          inputJson: '{"command":"cargo test"}',
          supportsUpdatedInput: true,
          sessionTrustPrefix: 'cargo test',
          hibernated: false,
          createdAtMs: now - 15_000,
        },
      ],
    };
    const assets: Record<string, TaskAssetSummary[]> = {
      'host-mac:t-mac': [
        {
          taskId: 't-mac',
          blake3Hex: 'b'.repeat(64),
          kind: 'design_mockup',
          mime: 'image/png',
          relPath: '.agents/task/assets/b.png',
          byteLen: 1000,
          width: 1440,
          height: 900,
          role: 'designer',
          state: 'pending',
          prompt: '设计稿待采用',
          createdAtMs: now - 2_000,
        },
      ],
    };

    const items = synthesizeUnifiedInboxItems({
      hosts: [macHost, winHost],
      tasksByHost: { 'host-mac': [macTask], 'host-win': [winTask] },
      pendingApprovalsByHost: approvals,
      taskAssetsByScope: assets,
      nowMs: now,
    });

    expect(items.map((i) => i.kind)).toEqual([
      'supervisor_escalation',
      'approval',
      'plan',
      'agents_md_sync',
      'design_asset',
    ]);
    // Muted task items remain synthesized (`B-07`), excluded only from unmuted badge counts
    const counts = countUnmutedInboxItemsByHost(items);
    expect(counts['host-win']).toBe(3);
    expect(counts['host-mac'] ?? 0).toBe(0);
  });
});

describe('S-29 MultiHostSwitcher & MobileRootTabBar', () => {
  it('renders paired hosts with offline isolation dimming, badges, host switch & pair CTA', () => {
    const onSelectHost = vi.fn();
    const onOpenDiagnostics = vi.fn();
    const onPairNewHost = vi.fn();
    const mac = makeHost({ hostId: 'host-mac', alias: 'MacBook-Pro-M4', online: true });
    const win = makeHost({
      hostId: 'host-win',
      alias: 'Win11-Workstation',
      osKind: 'windows',
      online: false,
      rttMs: null,
      routeTier: null,
    });

    render(
      <ThemeProvider>
        <MultiHostSwitcher
          hosts={[mac, win]}
          activeHostId="host-mac"
          snapshotsByHost={{
            'host-mac': makeSnapshot('host-mac', 'MacBook-Pro-M4'),
            'host-win': makeSnapshot('host-win', 'Win11-Workstation', {
              phase: 'offline',
              routeTier: 'offline',
              rttUs: null,
            }),
          }}
          unmutedCountByHost={{ 'host-mac': 1, 'host-win': 3 }}
          onSelectHost={onSelectHost}
          onOpenDiagnostics={onOpenDiagnostics}
          onPairNewHost={onPairNewHost}
        />
      </ThemeProvider>,
    );

    expect(screen.getByTestId('multi-host-pill-host-mac').className).not.toContain(
      'cc-multi-host-pill--offline',
    );
    expect(screen.getByTestId('multi-host-pill-host-win').className).toContain(
      'cc-multi-host-pill--offline',
    );
    expect(screen.getByTestId('multi-host-pill-host-win').textContent).toContain('离线');
    expect(screen.getByTestId('multi-host-pill-badge-host-win').textContent).toBe('3');

    fireEvent.click(screen.getByTestId('multi-host-pill-host-win'));
    expect(onSelectHost).toHaveBeenCalledWith('host-win');

    fireEvent.click(screen.getByTestId('multi-host-pill-host-mac'));
    expect(onOpenDiagnostics).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId('multi-host-pair-new-btn'));
    expect(onPairNewHost).toHaveBeenCalledTimes(1);
  });

  it('MobileRootTabBar exposes all 4 closed-loop M4 tabs (收件箱 + 会话 + 看板与主机 + 额度与设置) with zero S-31..S-34 stubs', () => {
    const onSelectTab = vi.fn();
    render(
      <ThemeProvider>
        <MobileRootTabBar activeTab="sessions" unmutedInboxCount={4} onSelectTab={onSelectTab} />
      </ThemeProvider>,
    );

    expect(screen.getAllByRole('tab')).toHaveLength(4);
    expect(screen.getByTestId('mobile-root-tab-inbox-badge').textContent).toBe('4');
    const text = document.body.textContent ?? '';
    expect(text).not.toContain('全局检索');
    expect(text).not.toContain('Face ID');
    expect(text).not.toContain('导入 v1');

    fireEvent.click(screen.getByTestId('mobile-root-tab-inbox'));
    expect(onSelectTab).toHaveBeenCalledWith('inbox');
  });
});

describe('S-29 UnifiedInboxOverlay 7-state UI matrix', () => {
  it('renders Empty, muted-only Empty CTA, filters, Reject-left/Approve-right, Cmd+Enter, and >50 VirtualList', async () => {
    const mac = makeHost({ hostId: 'host-mac', alias: 'MacBook-Pro-M4' });
    const win = makeHost({ hostId: 'host-win', alias: 'Win11-Workstation', osKind: 'windows' });
    const onDecide = vi.fn(async () => ({ clientCmdId: 'cmd-1', queuedOffline: false }));
    const onJump = vi.fn();
    const onOpenDnd = vi.fn();

    const mutedOnlyItem = makeInboxItem({
      itemId: 'host-mac:plan:p1',
      hostId: 'host-mac',
      hostAlias: 'MacBook-Pro-M4',
      kind: 'plan',
      urgencyRank: 2,
      muted: true,
      approvalId: null,
      planId: 'p1',
    });

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <UnifiedInboxOverlay
            open
            mode="modal"
            onClose={vi.fn()}
            hosts={[mac, win]}
            activeHostId="host-mac"
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro-M4'),
              'host-win': makeSnapshot('host-win', 'Win11-Workstation'),
            }}
            settingsByHost={{ 'host-mac': makeSettings('host-mac') }}
            items={[mutedOnlyItem]}
            tasksByHost={{}}
            offlineQueueByHost={{}}
            onRefreshInbox={vi.fn(async () => {})}
            onDecideItem={onDecide}
            onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'cmd-m', queuedOffline: false }))}
            onRevokeOfflineCommand={vi.fn(async () => {})}
            onJumpToTask={onJump}
            onOpenDndSettings={onOpenDnd}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // State 1 muted-only Empty CTA reveals muted item
    expect(screen.getByTestId('inbox-empty-muted-only')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: '显示 1 条已静音待办' }));
    expect(screen.getByTestId('inbox-item-host-mac:plan:p1')).toBeTruthy();
    expect(screen.getByTestId('inbox-item-muted-badge-host-mac:plan:p1')).toBeTruthy();

    // Global DND shortcut opens host DND settings
    fireEvent.click(screen.getByTestId('inbox-adjust-dnd-btn'));
    expect(onOpenDnd).toHaveBeenCalledWith('host-mac');

    // Reject-left / Approve-right DOM order & Cmd+Enter approve shortcut
    const rejectBtn = screen.getByTestId('inbox-reject-host-mac:plan:p1');
    const approveBtn = screen.getByTestId('inbox-approve-host-mac:plan:p1');
    expect(rejectBtn.compareDocumentPosition(approveBtn) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    fireEvent.keyDown(screen.getByTestId('inbox-item-host-mac:plan:p1'), {
      key: 'Enter',
      metaKey: true,
    });
    await waitFor(() => {
      expect(onDecide).toHaveBeenCalledWith(mutedOnlyItem, 'approve', {
        preferOfflineMailbox: false,
      });
    });

    // Cross-host jump
    fireEvent.click(screen.getByTestId('inbox-jump-host-mac:plan:p1'));
    expect(onJump).toHaveBeenCalledWith('host-mac', 'proj-win', 'task-win-1');

    // > 50 items switches automatically to <VirtualList />
    const manyItems = Array.from({ length: 55 }, (_, i) =>
      makeInboxItem({
        itemId: `host-win:approval:appr-${i}`,
        hostId: 'host-win',
        approvalId: `appr-${i}`,
        muted: false,
      }),
    );
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <UnifiedInboxOverlay
            open
            mode="modal"
            onClose={vi.fn()}
            hosts={[mac, win]}
            activeHostId="host-mac"
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro-M4'),
              'host-win': makeSnapshot('host-win', 'Win11-Workstation'),
            }}
            settingsByHost={{ 'host-mac': makeSettings('host-mac') }}
            items={manyItems}
            tasksByHost={{}}
            offlineQueueByHost={{}}
            onRefreshInbox={vi.fn(async () => {})}
            onDecideItem={onDecide}
            onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'cmd-m', queuedOffline: false }))}
            onRevokeOfflineCommand={vi.fn(async () => {})}
            onJumpToTask={onJump}
            onOpenDndSettings={onOpenDnd}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('inbox-virtual-list')).toBeTruthy();
  });

  it('covers 3-stage latency + 5s escape hatches, offline queue + revoke, remote dismissal, and ALREADY_RESOLVED error banner', async () => {
    vi.useFakeTimers();
    const win = makeHost({ hostId: 'host-win', alias: 'Win11-Workstation', osKind: 'windows' });
    const item = makeInboxItem({
      itemId: 'host-win:approval:appr-slow',
      hostId: 'host-win',
      approvalId: 'appr-slow',
    });

    const pendingResolvers: Array<(v: { clientCmdId: string; queuedOffline: boolean }) => void> =
      [];
    const onDecide = vi.fn(
      (_it: UnifiedInboxItem, _act: 'approve' | 'reject', opts?: { preferOfflineMailbox?: boolean }) => {
        if (opts?.preferOfflineMailbox) {
          return Promise.resolve({ clientCmdId: 'cmd-off-1', queuedOffline: true });
        }
        return new Promise<{ clientCmdId: string; queuedOffline: boolean }>((resolve) => {
          pendingResolvers.push(resolve);
        });
      },
    );
    const onRevoke = vi.fn(async () => {});
    const onRefresh = vi.fn(async () => {});

    const offlineQueueItem: OfflineQueueItem = {
      clientCmdId: 'cmd-off-1',
      hostId: 'host-win',
      summaryLabel: 'Win11-Workstation · 审批批准',
      byteLen: 512,
      createdAtMs: Date.now(),
      expiresAtMs: Date.now() + 86_400_000,
      taskId: 'task-win-1',
    };

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <UnifiedInboxOverlay
            open
            mode="modal"
            onClose={vi.fn()}
            hosts={[win]}
            activeHostId="host-win"
            snapshotsByHost={{ 'host-win': makeSnapshot('host-win', 'Win11-Workstation') }}
            settingsByHost={{}}
            items={[item]}
            tasksByHost={{}}
            offlineQueueByHost={{ 'host-win': [offlineQueueItem] }}
            onRefreshInbox={onRefresh}
            onDecideItem={onDecide}
            onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'm', queuedOffline: false }))}
            onRevokeOfflineCommand={onRevoke}
            onJumpToTask={vi.fn()}
            onOpenDndSettings={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('inbox-approve-host-win:approval:appr-slow'));
    // 0-150ms silent lock
    expect(screen.queryByTestId('inbox-item-inline-host-win:approval:appr-slow')).toBeNull();

    // 150ms -> inline status
    act(() => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('inbox-item-inline-host-win:approval:appr-slow')).toBeTruthy();

    // >5s -> dual escape hatches
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('inbox-item-stalled-host-win:approval:appr-slow')).toBeTruthy();

    // Escape hatch 1: queue offline -> shows State 5 offline chip + revoke
    await act(async () => {
      fireEvent.click(screen.getByTestId('inbox-item-stalled-queue-host-win:approval:appr-slow'));
    });
    expect(screen.getByTestId('inbox-item-offline-queued-host-win:approval:appr-slow')).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByTestId('inbox-item-offline-revoke-host-win:approval:appr-slow'));
    });
    expect(onRevoke).toHaveBeenCalledWith('host-win', 'cmd-off-1');

    // Resolve dangling promise cleanly
    for (const r of pendingResolvers) {
      r({ clientCmdId: 'cmd-stale', queuedOffline: false });
    }

    // State 4 remote dismissal: item disappears externally -> calm sync banner, zero error banner
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <UnifiedInboxOverlay
            open
            mode="modal"
            onClose={vi.fn()}
            hosts={[win]}
            activeHostId="host-win"
            snapshotsByHost={{ 'host-win': makeSnapshot('host-win', 'Win11-Workstation') }}
            settingsByHost={{}}
            items={[]}
            tasksByHost={{}}
            offlineQueueByHost={{}}
            onRefreshInbox={onRefresh}
            onDecideItem={onDecide}
            onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'm', queuedOffline: false }))}
            onRevokeOfflineCommand={onRevoke}
            onJumpToTask={vi.fn()}
            onOpenDndSettings={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('inbox-remote-synced-banner')).toBeTruthy();
    expect(screen.queryByTestId('inbox-action-error-banner')).toBeNull();

    // State 6 recoverable ALREADY_RESOLVED error banner
    const failingDecide = vi.fn(async () => {
      const err: AppError = {
        code: 'APPROVAL_ALREADY_RESOLVED',
        hostId: 'Win11-Workstation',
        harness: null,
        summary: '该审批已由其他设备处理，收件箱将自动刷新最新状态',
        recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
      };
      throw err;
    });
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <UnifiedInboxOverlay
            open
            mode="modal"
            onClose={vi.fn()}
            hosts={[win]}
            activeHostId="host-win"
            snapshotsByHost={{ 'host-win': makeSnapshot('host-win', 'Win11-Workstation') }}
            settingsByHost={{}}
            items={[item]}
            tasksByHost={{}}
            offlineQueueByHost={{}}
            onRefreshInbox={onRefresh}
            onDecideItem={failingDecide}
            onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'm', queuedOffline: false }))}
            onRevokeOfflineCommand={onRevoke}
            onJumpToTask={vi.fn()}
            onOpenDndSettings={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    await act(async () => {
      fireEvent.click(screen.getByTestId('inbox-approve-host-win:approval:appr-slow'));
    });
    expect(screen.getByTestId('inbox-action-error-banner').textContent).toContain(
      'Win11-Workstation',
    );
    fireEvent.click(screen.getByRole('button', { name: '同步最新状态' }));
    expect(onRefresh).toHaveBeenCalled();
  });
});

describe('S-29 TaskMuteControl', () => {
  it('supports 1h / 24h / permanent / unmute presets and guards terminal & IncompatibleMajor states', async () => {
    const onSetMute = vi.fn(async () => ({ clientCmdId: 'cmd-mute', queuedOffline: false }));

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskMuteControl
            hostId="host-mac"
            hostAlias="MacBook-Pro-M4"
            taskId="task-1"
            taskStatus="running"
            mutedUntilMs={null}
            onSetTaskMute={onSetMute}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('task-mute-trigger'));
    fireEvent.click(screen.getByTestId('task-mute-opt-permanent'));
    await waitFor(() => {
      expect(onSetMute).toHaveBeenCalledWith('host-mac', 'task-1', MUTE_PERMANENT_SENTINEL, {
        preferOfflineMailbox: false,
      });
    });

    // Terminal task guard (State 7)
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskMuteControl
            hostId="host-mac"
            hostAlias="MacBook-Pro-M4"
            taskId="task-1"
            taskStatus="completed"
            mutedUntilMs={null}
            onSetTaskMute={onSetMute}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    const termBtn = screen.getByTestId('task-mute-trigger') as HTMLButtonElement;
    expect(termBtn.disabled).toBe(true);
    expect(screen.getByText('已完结任务无需设置通知静音')).toBeTruthy();

    // IncompatibleMajor guard (State 7)
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskMuteControl
            hostId="host-mac"
            hostAlias="MacBook-Pro-M4"
            taskId="task-1"
            taskStatus="running"
            mutedUntilMs={null}
            isIncompatibleMajor
            onSetTaskMute={onSetMute}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    const incompatBtn = screen.getByTestId('task-mute-trigger') as HTMLButtonElement;
    expect(incompatBtn.disabled).toBe(true);
    expect(screen.getByText('宿主机主版本不兼容，请升级后再操作')).toBeTruthy();

    // Retryable `failed` task MUST remain mutable (`domain-spec.md` §1.3 / `FD-6.2`)
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskMuteControl
            hostId="host-mac"
            hostAlias="MacBook-Pro-M4"
            taskId="task-1"
            taskStatus="failed"
            mutedUntilMs={null}
            onSetTaskMute={onSetMute}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    const failedBtn = screen.getByTestId('task-mute-trigger') as HTMLButtonElement;
    expect(failedBtn.disabled).toBe(false);
  });

  it('catches offline revoke rejection in TaskMuteControl and UnifiedInboxOverlay into recoverable ErrorBanner', async () => {
    const now = Date.now();
    const queueItem: OfflineQueueItem = {
      clientCmdId: 'cmd-offline-revoke-fail',
      hostId: 'host-win',
      taskId: 'task-1',
      summaryLabel: '设置任务静音',
      byteLen: 128,
      createdAtMs: now - 10_000,
      expiresAtMs: now + 3_600_000,
    };
    const onSetMute = vi.fn(async () => ({
      clientCmdId: 'cmd-offline-revoke-fail',
      queuedOffline: true,
    }));
    const failingRevoke = vi.fn(async () => {
      throw {
        code: 'RELAY_UNREACHABLE',
        hostId: 'Win11-Workstation',
        harness: null,
        summary: '撤回离线指令失败，中继节点暂时不可达',
        recovery: { kind: 'reconnect_now', label: '立即重连' },
      } satisfies AppError;
    });

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskMuteControl
            hostId="host-win"
            hostAlias="Win11-Workstation"
            taskId="task-1"
            taskStatus="running"
            mutedUntilMs={null}
            isOffline
            offlineQueueItems={[queueItem]}
            onSetTaskMute={onSetMute}
            onRevokeOfflineCommand={failingRevoke}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('task-mute-trigger'));
    await act(async () => {
      fireEvent.click(screen.getByTestId('task-mute-opt-permanent'));
    });
    expect(screen.getByTestId('task-mute-offline-queued')).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByTestId('task-mute-offline-revoke'));
    });
    expect(failingRevoke).toHaveBeenCalledWith('host-win', 'cmd-offline-revoke-fail');
    expect(screen.getByTestId('task-mute-error-banner').textContent).toContain(
      '撤回离线指令失败',
    );
  });

  it('routes cross-host MAILBOX_QUOTA_EXCEEDED to failing item host, guards unavailable task jump, and resets detached hostFilter', async () => {
    const mac = makeHost({ hostId: 'host-mac', alias: 'MacBook-Pro-M4' });
    const win = makeHost({ hostId: 'host-win', alias: 'Win11-Workstation', osKind: 'windows' });
    const winItem = makeInboxItem({
      itemId: 'host-win:approval:appr-quota',
      hostId: 'host-win',
      hostAlias: 'Win11-Workstation',
      projectId: 'proj-win',
      taskId: 'task-win-1',
    });
    const macItem = makeInboxItem({
      itemId: 'host-mac:plan:plan-mac-1',
      hostId: 'host-mac',
      hostAlias: 'MacBook-Pro-M4',
      projectId: '',
      taskId: 'task-orphaned',
      kind: 'plan',
      urgencyRank: 2,
      approvalId: null,
      planId: 'plan-mac-1',
    });
    const onOpenOfflineQueue = vi.fn();
    const onClose = vi.fn();
    const onJumpToTask = vi.fn(() => false);
    const quotaFailDecide = vi.fn(async () => {
      throw {
        code: 'MAILBOX_QUOTA_EXCEEDED',
        hostId: 'Win11-Workstation',
        harness: null,
        summary: 'Win11-Workstation 离线密文信箱已满（8 MiB）',
        recovery: { kind: 'manage_offline_queue', label: '管理离线队列' },
      } satisfies AppError;
    });

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <UnifiedInboxOverlay
            open
            mode="modal"
            onClose={onClose}
            hosts={[mac, win]}
            activeHostId="host-mac"
            snapshotsByHost={{
              'host-mac': makeSnapshot('host-mac', 'MacBook-Pro-M4'),
              'host-win': makeSnapshot('host-win', 'Win11-Workstation'),
            }}
            settingsByHost={{}}
            items={[winItem, macItem]}
            tasksByHost={{}}
            offlineQueueByHost={{}}
            onRefreshInbox={vi.fn(async () => {})}
            onDecideItem={quotaFailDecide}
            onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'm', queuedOffline: false }))}
            onRevokeOfflineCommand={vi.fn(async () => {})}
            onJumpToTask={onJumpToTask}
            onOpenDndSettings={vi.fn()}
            onOpenOfflineQueue={onOpenOfflineQueue}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // 1. Cross-host MAILBOX_QUOTA_EXCEEDED opens Win11's offline queue (NOT activeHostId host-mac!)
    await act(async () => {
      fireEvent.click(screen.getByTestId('inbox-approve-host-win:approval:appr-quota'));
    });
    expect(screen.getByTestId('inbox-action-error-banner').textContent).toContain('Win11-Workstation');
    fireEvent.click(screen.getByRole('button', { name: '管理离线队列' }));
    expect(onOpenOfflineQueue).toHaveBeenCalledWith('host-win');

    // 2. Unavailable / orphaned task jump keeps inbox open and renders gentle prompt
    fireEvent.click(screen.getByTestId('inbox-jump-host-mac:plan:plan-mac-1'));
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByTestId('inbox-action-error-banner').textContent).toContain(
      '目标任务当前不可用或已被移除',
    );

    // 3. Filtering to host-win and then detaching host-win falls back cleanly to all remaining hosts
    fireEvent.click(screen.getByTestId('inbox-filter-host-host-win'));
    expect(screen.queryByTestId('inbox-item-host-mac:plan:plan-mac-1')).toBeNull();
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <UnifiedInboxOverlay
            open
            mode="modal"
            onClose={onClose}
            hosts={[mac]}
            activeHostId="host-mac"
            snapshotsByHost={{ 'host-mac': makeSnapshot('host-mac', 'MacBook-Pro-M4') }}
            settingsByHost={{}}
            items={[macItem]}
            tasksByHost={{}}
            offlineQueueByHost={{}}
            onRefreshInbox={vi.fn(async () => {})}
            onDecideItem={quotaFailDecide}
            onSetTaskMute={vi.fn(async () => ({ clientCmdId: 'm', queuedOffline: false }))}
            onRevokeOfflineCommand={vi.fn(async () => {})}
            onJumpToTask={onJumpToTask}
            onOpenDndSettings={vi.fn()}
            onOpenOfflineQueue={onOpenOfflineQueue}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('inbox-item-host-mac:plan:plan-mac-1')).toBeTruthy();
  });
});
