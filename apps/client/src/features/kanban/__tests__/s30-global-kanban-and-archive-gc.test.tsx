import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  AppError,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  ProjectSummary,
  QuotaSnapshotDto,
  TaskDetail,
  TaskStatus,
  WorktreeGcCandidate,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { MobileRootTabBar } from '../../inbox';
import { ProjectSidebar } from '../../projects';
import { GlobalQuotaDashboard } from '../../quota';
import { WorktreeGcOverlay } from '../../gc';
import {
  GLOBAL_KANBAN_COLUMNS,
  GlobalKanbanView,
  isArchivableTerminalStatus,
  mapTaskStatusToKanbanColumn,
  projectGlobalKanbanColumns,
} from '..';

function makeHost(overrides: Partial<HostSummary> = {}): HostSummary {
  return {
    hostId: 'host-mac-01',
    alias: 'MacBook-Pro-M4',
    osKind: 'macos',
    online: true,
    rttMs: 0,
    routeTier: 'tier0_ipc',
    lastEventSeq: 200,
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
    lastEventSeq: 200,
    statusError: null,
    ...overrides,
  };
}

function makeProject(hostTag: string, projectId: string, name: string): ProjectSummary {
  return {
    projectId,
    name,
    repoPath: `/Users/gordon/${hostTag}/${name}`,
    githubRepo: null,
    defaultBranch: 'main',
    safeCommands: [],
    deployCommand: null,
    maxConcurrent: 3,
    fallbackChain: [],
    createdAtMs: 1_760_000_000_000,
  };
}

function makeTask(
  hostId: string,
  projectId: string,
  taskId: string,
  status: TaskStatus,
  overrides: Partial<TaskDetail> = {},
): TaskDetail {
  return {
    hostId,
    taskId,
    projectId,
    title: `Task ${taskId}`,
    workMode: 'worktree',
    status,
    lastTurnSeq: 2,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: `cc/${taskId}`,
    baseBranch: 'main',
    worktreePath: `/Users/gordon/.cc-agent-rs/worktrees/${projectId}/${taskId}`,
    pendingApprovalCount: status === 'awaiting_approval' ? 1 : 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_100_000,
    ...overrides,
  };
}

function makeSettings(hostId: string, warningPct = 80): EffectiveSettings {
  return {
    hostId,
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    permissionLevel: 'supervised',
    disposalPolicy: 'create_pr',
    relayUrl: null,
    managedCloneRoot: '~/.cc-agent-rs/repos',
    dndStartHhmm: null,
    dndEndHhmm: null,
    dndTimezone: null,
    equivalenceGroups: [
      {
        id: 'opus-5.5',
        displayName: 'Opus 5.5 旗舰互通组',
        builtin: true,
        members: [
          { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
          { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
          { harness: 'agy', modelId: 'claude-opus-4-6', effort: 'high' },
        ],
      },
    ],
    quotaWarningPct: warningPct,
  };
}

function renderWithProviders(ui: React.ReactElement) {
  return render(
    <ThemeProvider>
      <OverlayStackProvider>{ui}</OverlayStackProvider>
    </ThemeProvider>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe('S-30 Global Kanban, Global Quota Dashboard & Dirty-Protected Worktree GC', () => {
  it('deterministically maps all 9 TaskStatus values into 7 columns, filters archived, and auto-falls back detached host filter', () => {
    expect(GLOBAL_KANBAN_COLUMNS).toHaveLength(7);
    const statuses: TaskStatus[] = [
      'queued',
      'planning',
      'awaiting_approval',
      'running',
      'paused_standby',
      'under_review',
      'completed',
      'failed',
      'cancelled',
    ];
    expect(statuses.map(mapTaskStatusToKanbanColumn)).toEqual([
      'queued',
      'planning',
      'awaiting_approval',
      'running',
      'paused_standby',
      'under_review',
      'concluded',
      'concluded',
      'concluded',
    ]);
    expect(isArchivableTerminalStatus('completed')).toBe(true);
    expect(isArchivableTerminalStatus('failed')).toBe(true);
    expect(isArchivableTerminalStatus('cancelled')).toBe(true);
    expect(isArchivableTerminalStatus('running')).toBe(false);
    expect(isArchivableTerminalStatus('awaiting_approval')).toBe(false);

    const mac = makeHost();
    const win = makeHost({
      hostId: 'host-win-02',
      alias: 'Win11-Workstation',
      osKind: 'windows',
      online: false,
      routeTier: 'offline',
    });
    const tasksByHost: Record<string, TaskDetail[]> = {
      [mac.hostId]: [
        makeTask(mac.hostId, 'p-mac', 't-queued', 'queued'),
        makeTask(mac.hostId, 'p-mac', 't-running', 'running'),
        makeTask(mac.hostId, 'p-mac', 't-done', 'completed'),
        makeTask(mac.hostId, 'p-mac', 't-archived', 'completed', {
          archivedAtMs: 1_760_000_200_000,
        }),
      ],
      [win.hostId]: [
        makeTask(win.hostId, 'p-win', 't-failed', 'failed', {
          defaultTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
        }),
      ],
    };

    const hiddenArchived = projectGlobalKanbanColumns({
      hosts: [mac, win],
      snapshotsByHost: {
        [mac.hostId]: makeSnapshot(mac.hostId, mac.alias),
        [win.hostId]: makeSnapshot(win.hostId, win.alias, {
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
        }),
      },
      projectsByHost: {
        [mac.hostId]: [makeProject('mac', 'p-mac', 'cc-agent-rs')],
        [win.hostId]: [makeProject('win', 'p-win', 'gpu-kernel')],
      },
      tasksByHost,
      filter: {
        hostId: 'host-removed-999', // detached host falls back to 'all'
        projectKey: 'all',
        harness: 'all',
        showArchived: false,
      },
    });
    expect(hiddenArchived.totalVisibleCards).toBe(4);
    expect(hiddenArchived.totalArchivedCount).toBe(1);
    const concludedCol = hiddenArchived.columns.find((c) => c.def.key === 'concluded');
    expect(concludedCol?.cards.map((c) => c.task.taskId).sort()).toEqual(['t-done', 't-failed']);

    const shownArchived = projectGlobalKanbanColumns({
      hosts: [mac, win],
      snapshotsByHost: {},
      projectsByHost: {},
      tasksByHost,
      filter: {
        hostId: 'all',
        projectKey: 'all',
        harness: 'all',
        showArchived: true,
      },
    });
    expect(shownArchived.totalVisibleCards).toBe(5);
  });

  it('activates VirtualList when a column exceeds 50 cards and supports inline archive, offline queue revoke & error banner', async () => {
    const mac = makeHost();
    const bulkTasks: TaskDetail[] = [];
    for (let i = 0; i < 55; i += 1) {
      bulkTasks.push(makeTask(mac.hostId, 'p-mac', `t-done-${i}`, 'completed'));
    }
    const onJumpToTask = vi.fn();
    const onArchiveTask = vi
      .fn()
      .mockResolvedValueOnce({ clientCmdId: 'cmd-off-01', queuedOffline: true })
      .mockRejectedValueOnce({
        code: 'TASK_NOT_TERMINAL_FOR_ARCHIVE',
        summary: '任务尚未完结，请先完成或取消后再归档与清理',
        hostId: mac.alias,
        harness: null,
        recovery: { kind: 'retry_operation', label: '跳转任务会话' },
      } satisfies AppError);
    const onRevokeOfflineCommand = vi.fn().mockResolvedValue(undefined);

    renderWithProviders(
      <GlobalKanbanView
        hosts={[mac]}
        snapshotsByHost={{ [mac.hostId]: makeSnapshot(mac.hostId, mac.alias) }}
        projectsByHost={{ [mac.hostId]: [makeProject('mac', 'p-mac', 'cc-agent-rs')] }}
        tasksByHost={{ [mac.hostId]: bulkTasks }}
        onJumpToTask={onJumpToTask}
        onArchiveTask={onArchiveTask}
        onRevokeOfflineCommand={onRevokeOfflineCommand}
        onOpenGlobalQuotaDashboard={vi.fn()}
        onOpenWorktreeGc={vi.fn()}
      />,
    );

    expect(screen.getByTestId('kanban-col-virtual-concluded')).toBeTruthy();

    // First archive -> offline queued + revoke
    const firstArchiveBtn = screen.getByTestId('kanban-card-archive-host-mac-01-t-done-0');
    await act(async () => {
      fireEvent.click(firstArchiveBtn);
    });
    await waitFor(() => {
      expect(screen.getByTestId('kanban-archive-offline-queued-banner')).toBeTruthy();
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId('kanban-archive-offline-revoke-btn'));
    });
    expect(onRevokeOfflineCommand).toHaveBeenCalledWith(mac.hostId, 'cmd-off-01');

    // Second archive -> structured TASK_NOT_TERMINAL_FOR_ARCHIVE error banner
    await act(async () => {
      fireEvent.click(screen.getByTestId('kanban-card-archive-host-mac-01-t-done-0'));
    });
    await waitFor(() => {
      expect(screen.getByTestId('kanban-action-error-banner')).toBeTruthy();
    });

    // Jump to task
    fireEvent.click(screen.getByTestId('kanban-card-jump-host-mac-01-t-done-0'));
    expect(onJumpToTask).toHaveBeenCalledWith(mac.hostId, 'p-mac', 't-done-0');
  });

  it('renders GlobalQuotaDashboard with SVG progress bars (zero inline style), shared guard, countdown & offline host stamp', () => {
    const mac = makeHost();
    const win = makeHost({
      hostId: 'host-win-02',
      alias: 'Win11-Workstation',
      osKind: 'windows',
      online: false,
      routeTier: 'offline',
    });
    const now = Date.now();
    const quotasByHost: Record<string, QuotaSnapshotDto[]> = {
      [mac.hostId]: [
        {
          harness: 'claude',
          channelId: 'default',
          usagePct: 86,
          resetsAtMs: now + 3_600_000,
          health: 'warning',
          updatedAtMs: now - 10_000,
        },
        {
          harness: 'agy',
          channelId: 'default',
          usagePct: 100,
          resetsAtMs: now + 1_800_000,
          health: 'exhausted',
          updatedAtMs: now - 5_000,
        },
      ],
      [win.hostId]: [
        {
          harness: 'codex',
          channelId: 'default',
          usagePct: 45,
          resetsAtMs: now + 7_200_000,
          health: 'healthy',
          updatedAtMs: now - 120_000,
        },
      ],
    };

    const { container } = renderWithProviders(
      <GlobalQuotaDashboard
        open
        mode="embedded"
        onClose={vi.fn()}
        hosts={[mac, win]}
        snapshotsByHost={{
          [mac.hostId]: makeSnapshot(mac.hostId, mac.alias),
          [win.hostId]: makeSnapshot(win.hostId, win.alias, {
            phase: 'offline',
            routeTier: 'offline',
            rttUs: null,
          }),
        }}
        quotasByHost={quotasByHost}
        settingsByHost={{
          [mac.hostId]: makeSettings(mac.hostId, 80),
          [win.hostId]: makeSettings(win.hostId, 80),
        }}
        onOpenHostSettings={vi.fn()}
        onOpenWorktreeGc={vi.fn()}
      />,
    );

    expect(screen.getByTestId('global-quota-shared-guard-banner')).toBeTruthy();
    expect(screen.getByTestId('global-quota-eq-opus-5.5')).toBeTruthy();
    expect(screen.getByTestId('global-quota-offline-stamp-host-win-02')).toBeTruthy();

    // Verify SVG progress bars render with ZERO inline style attribute (`CS-04`)
    const progressBars = container.querySelectorAll('svg[role="progressbar"]');
    expect(progressBars.length).toBe(3);
    expect(container.querySelectorAll('[style]').length).toBe(0);
  });

  it('enforces dirty protection, batch safe clean (force_dirty: false), TOCTOU error recovery & 3s Arm-to-Confirm force clean in WorktreeGcOverlay', async () => {
    const mac = makeHost();
    const candidates: WorktreeGcCandidate[] = [
      {
        taskId: 'wt-safe-1',
        branchName: 'cc/safe-1',
        worktreePath: '/tmp/wt/safe-1',
        dirtyProtected: false,
        approxBytes: 120_000_000,
        taskTitle: 'Clean Worktree 1',
        dirtyReason: null,
        archived: true,
        assetBytes: 20_000_000,
      },
      {
        taskId: 'wt-dirty-1',
        branchName: 'cc/dirty-1',
        worktreePath: '/tmp/wt/dirty-1',
        dirtyProtected: true,
        approxBytes: 85_000_000,
        taskTitle: 'Dirty Worktree 1',
        dirtyReason: '含 2 项未提交的本地代码改动',
        archived: false,
        assetBytes: 0,
      },
    ];

    const onPreviewWorktreeGc = vi.fn().mockResolvedValue(candidates);
    const onExecuteWorktreeGc = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'WORKTREE_DIRTY_PROTECTED',
        summary: '该 Worktree 含未合并或未推送改动，已默认保护防止代码丢失',
        hostId: mac.alias,
        harness: null,
        recovery: { kind: 'retry_operation', label: '重新扫描' },
      } satisfies AppError)
      .mockResolvedValue({ clientCmdId: 'cmd-gc-ok', queuedOffline: false });

    renderWithProviders(
      <WorktreeGcOverlay
        open
        onClose={vi.fn()}
        hosts={[mac]}
        initialHostId={mac.hostId}
        snapshotsByHost={{ [mac.hostId]: makeSnapshot(mac.hostId, mac.alias) }}
        onPreviewWorktreeGc={onPreviewWorktreeGc}
        onExecuteWorktreeGc={onExecuteWorktreeGc}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('gc-row-wt-safe-1')).toBeTruthy();
      expect(screen.getByTestId('gc-row-wt-dirty-1')).toBeTruthy();
    });

    // Dirty row has NO batch checkbox; safe row IS checked by default
    expect(screen.queryByTestId('gc-safe-checkbox-wt-dirty-1')).toBeNull();
    expect(screen.getByTestId('gc-safe-checkbox-wt-safe-1').getAttribute('aria-checked')).toBe(
      'true',
    );

    // 1. Batch safe clean sends ONLY safe IDs with `forceDirty = false`, and handles TOCTOU rejection
    await act(async () => {
      fireEvent.click(screen.getByTestId('gc-batch-clean-safe-btn'));
    });
    expect(onExecuteWorktreeGc).toHaveBeenNthCalledWith(1, mac.hostId, ['wt-safe-1'], false);
    await waitFor(() => {
      expect(screen.getByTestId('gc-exec-error-banner')).toBeTruthy();
    });

    // 2. Dirty force clean requires 2-step Arm-to-Confirm (`forceDirty = true`)
    const forceBtn = screen.getByTestId('gc-force-clean-wt-dirty-1');
    fireEvent.click(forceBtn);
    expect(onExecuteWorktreeGc).toHaveBeenCalledTimes(1); // armed only, NOT executed yet!
    await act(async () => {
      fireEvent.click(forceBtn);
    });
    expect(onExecuteWorktreeGc).toHaveBeenNthCalledWith(2, mac.hostId, ['wt-dirty-1'], true);
  });

  it('unlocks all 4 root tabs in MobileRootTabBar', () => {
    const onSelectTab = vi.fn();
    renderWithProviders(
      <MobileRootTabBar activeTab="sessions" unmutedInboxCount={3} onSelectTab={onSelectTab} />,
    );
    fireEvent.click(screen.getByTestId('mobile-root-tab-inbox'));
    fireEvent.click(screen.getByTestId('mobile-root-tab-kanban'));
    fireEvent.click(screen.getByTestId('mobile-root-tab-quota'));
    expect(onSelectTab).toHaveBeenNthCalledWith(1, 'inbox');
    expect(onSelectTab).toHaveBeenNthCalledWith(2, 'kanban');
    expect(onSelectTab).toHaveBeenNthCalledWith(3, 'quota');
  });

  it('isolates WorktreeGcOverlay candidates across host switches, avoids snapback on host ticks, and surfaces ProjectSidebar archive errors & unavailable Kanban jumps', async () => {
    const mac = makeHost();
    const win = makeHost({
      hostId: 'host-win-02',
      alias: 'Win11-Workstation',
      osKind: 'windows',
      online: false,
      routeTier: 'offline',
    });
    const macCandidates: WorktreeGcCandidate[] = [
      {
        taskId: 'wt-mac-safe',
        branchName: 'cc/mac-safe',
        worktreePath: '/tmp/wt/mac-safe',
        dirtyProtected: false,
        approxBytes: 100_000_000,
        taskTitle: 'Mac Safe Worktree',
        dirtyReason: null,
        archived: false,
        assetBytes: 0,
      },
    ];
    const onPreviewWorktreeGc = vi.fn().mockResolvedValue(macCandidates);
    const { rerender } = renderWithProviders(
      <WorktreeGcOverlay
        open
        onClose={vi.fn()}
        hosts={[mac, win]}
        initialHostId={mac.hostId}
        snapshotsByHost={{
          [mac.hostId]: makeSnapshot(mac.hostId, mac.alias),
          [win.hostId]: makeSnapshot(win.hostId, win.alias, {
            phase: 'offline',
            routeTier: 'offline',
            rttUs: null,
          }),
        }}
        lastExecutionSummaryByHost={{
          [mac.hostId]: { cleanedCount: 1, skippedDirtyCount: 0, freedBytes: 1024 },
          [win.hostId]: null,
        }}
        onPreviewWorktreeGc={onPreviewWorktreeGc}
        onExecuteWorktreeGc={vi.fn().mockResolvedValue({ clientCmdId: 'c1', queuedOffline: false })}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId('gc-row-wt-mac-safe')).toBeTruthy();
      expect(screen.getByTestId('gc-execution-summary-banner')).toBeTruthy();
    });

    // Switch to offline Win11 host -> Mac candidates & Mac summary banner MUST clear immediately
    fireEvent.click(screen.getByTestId('gc-host-pill-host-win-02'));
    await waitFor(() => {
      expect(screen.getByTestId('gc-offline-guarded-banner')).toBeTruthy();
      expect(screen.queryByTestId('gc-row-wt-mac-safe')).toBeNull();
      expect(screen.queryByTestId('gc-execution-summary-banner')).toBeNull();
    });

    // Rerender with fresh `hosts` array ref (simulating `snapshot_updated` tick) -> stays on Win11 (no snapback!)
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <WorktreeGcOverlay
            open
            onClose={vi.fn()}
            hosts={[{ ...mac, lastEventSeq: 201 }, { ...win }]}
            initialHostId={mac.hostId}
            snapshotsByHost={{
              [mac.hostId]: makeSnapshot(mac.hostId, mac.alias, { lastEventSeq: 201 }),
              [win.hostId]: makeSnapshot(win.hostId, win.alias, {
                phase: 'offline',
                routeTier: 'offline',
                rttUs: null,
              }),
            }}
            onPreviewWorktreeGc={onPreviewWorktreeGc}
            onExecuteWorktreeGc={vi
              .fn()
              .mockResolvedValue({ clientCmdId: 'c1', queuedOffline: false })}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('gc-host-pill-host-win-02').getAttribute('aria-checked')).toBe('true');

    // GlobalKanbanView unavailable jump target shows calm notice instead of silently no-oping
    const onJumpUnavailable = vi.fn().mockReturnValue(false);
    renderWithProviders(
      <GlobalKanbanView
        hosts={[mac]}
        snapshotsByHost={{ [mac.hostId]: makeSnapshot(mac.hostId, mac.alias) }}
        projectsByHost={{ [mac.hostId]: [makeProject('mac', 'p-mac', 'cc-agent-rs')] }}
        tasksByHost={{ [mac.hostId]: [makeTask(mac.hostId, 'p-mac', 't-gone', 'running')] }}
        onJumpToTask={onJumpUnavailable}
        onArchiveTask={vi.fn().mockResolvedValue({ clientCmdId: 'c2', queuedOffline: false })}
        onRevokeOfflineCommand={vi.fn().mockResolvedValue(undefined)}
        onOpenGlobalQuotaDashboard={vi.fn()}
        onOpenWorktreeGc={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByTestId('kanban-card-jump-host-mac-01-t-gone'));
    expect(screen.getByTestId('kanban-jump-unavailable-banner')).toBeTruthy();

    // ProjectSidebar archive offline queued + revoke & error banner (zero silent swallowing)
    const onSidebarArchive = vi
      .fn()
      .mockResolvedValueOnce({ clientCmdId: 'cmd-sb-off', queuedOffline: true })
      .mockRejectedValueOnce({
        code: 'TASK_NOT_TERMINAL_FOR_ARCHIVE',
        summary: '任务尚未完结，请先完成或取消后再归档与清理',
        hostId: mac.alias,
        harness: null,
        recovery: { kind: 'retry_operation', label: '关闭提示' },
      } satisfies AppError);
    const onSidebarRevoke = vi.fn().mockResolvedValue(undefined);
    renderWithProviders(
      <ProjectSidebar
        hostId={mac.hostId}
        hostAlias={mac.alias}
        projects={[makeProject('mac', 'p-mac', 'cc-agent-rs')]}
        projectsLoading={false}
        projectsError={null}
        activeProjectId="p-mac"
        tasks={[makeTask(mac.hostId, 'p-mac', 't-sb-done', 'completed')]}
        cloneJobs={[]}
        onSelectProject={vi.fn()}
        onOpenAddProject={vi.fn()}
        onOpenProjectSettings={vi.fn()}
        onCancelClone={vi.fn()}
        onRetryClone={vi.fn()}
        onDismissFailedClone={vi.fn()}
        onOpenHostDoctor={vi.fn()}
        onRetryLoadProjects={vi.fn()}
        onArchiveTask={onSidebarArchive}
        onRevokeOfflineArchive={onSidebarRevoke}
      />,
    );
    await act(async () => {
      fireEvent.click(screen.getByTestId('sidebar-task-archive-btn-t-sb-done'));
    });
    await waitFor(() => {
      expect(screen.getByTestId('sidebar-archive-offline-queued-banner')).toBeTruthy();
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId('sidebar-archive-offline-revoke-btn'));
    });
    expect(onSidebarRevoke).toHaveBeenCalledWith('cmd-sb-off');

    await act(async () => {
      fireEvent.click(screen.getByTestId('sidebar-task-archive-btn-t-sb-done'));
    });
    await waitFor(() => {
      expect(screen.getByTestId('sidebar-archive-error-banner')).toBeTruthy();
    });
  });
});
