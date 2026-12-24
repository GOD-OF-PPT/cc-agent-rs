import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  AppError,
  EventEnvelope,
  OfflineQueueItem,
  SupervisorEscalationDto,
  SupervisorNoteEntry,
  SupervisorStatusSnapshot,
  TaskDetail,
} from '../../../bridge/generated';
import { formatOfflineSkipReason } from '../../connection/routeFormatting';
import {
  applyLiveEventBatch,
  createEmptyStreamState,
  toggleSupervisorNoteBlock,
  type SupervisorNoteBlock,
} from '../../stream/streamReducer';
import {
  BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
  SupervisorEscalationBanner,
  SupervisorNotePill,
  TeamTopologyPanel,
} from '..';

function makeSupervisorSnapshot(
  overrides: Partial<SupervisorStatusSnapshot> = {},
): SupervisorStatusSnapshot {
  const now = Date.now();
  return {
    activeFlight: false,
    zeroResidentProcess: true,
    lastInspectedEventSeq: 142,
    lastWakeupAtMs: now - 30_000,
    nextPeriodicCheckAtMs: now + 15 * 60 * 1000,
    stallDeadlineAtMs: now + 20 * 60 * 1000,
    sharedQuotaThrottled: false,
    coalescedPendingTriggers: 0,
    activeEscalation: null,
    recentNotes: [],
    ...overrides,
  };
}

function makeEscalation(
  overrides: Partial<SupervisorEscalationDto> = {},
): SupervisorEscalationDto {
  return {
    escalationId: 'esc-s26-001',
    taskId: 'task-s26-001',
    raisedBy: 'supervisor',
    trigger: 'stall20m',
    severity: 'critical',
    summary: '检测到构建持续卡在依赖锁，建议暂停并切换执行器',
    suggestedAction: '清理 Cargo 锁文件并切换备用执行器继续编译',
    acknowledged: false,
    createdAtMs: 1_760_000_120_000,
    ...overrides,
  };
}

function makeTeamTask(
  supervisor: SupervisorStatusSnapshot | undefined,
  overrides: Partial<TaskDetail> = {},
): TaskDetail {
  return {
    hostId: 'host-mac',
    taskId: 'task-s26-001',
    projectId: 'proj-1',
    title: 'S-26 无状态监督测试任务',
    workMode: 'worktree',
    status: 'running',
    lastTurnSeq: 4,
    permissionLevel: 'full_auto',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s26-supervisor',
    baseBranch: 'main',
    worktreePath: '/tmp/wt/s26',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_005_000,
    teamTopology: {
      templateId: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
      templateName: '旗舰 5 角色团队',
      roles: [
        {
          role: 'implementer',
          resolvedTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
          permissionLevel: 'supervised',
          activeProcess: true,
          waitingWriteLease: false,
          contextUsagePct: 32,
          updatedAtMs: 1_760_000_005_000,
        },
        {
          role: 'supervisor',
          resolvedTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'low' },
          permissionLevel: 'read_only',
          activeProcess: false,
          waitingWriteLease: false,
          contextUsagePct: 8,
          updatedAtMs: 1_760_000_005_000,
        },
      ],
      subtasks: [],
      agentsMdProposals: [],
      supervisor,
    },
    ...overrides,
  };
}

describe('S-26 Stateless Read-Only Supervisor UI & Stream Reducer', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('formats escalation_already_resolved skip reason cleanly', () => {
    const copy = formatOfflineSkipReason('escalation_already_resolved');
    expect(copy).toContain('监督升级告警');
    expect(copy).toContain('跳过');
  });

  it('TeamTopologyPanel renders Empty, Ready, Shared Quota Guard 45m/Low, Single-Flight coalescing, >50 VirtualList, 3-tier trigger latency, offline guard & error recovery', async () => {
    vi.useFakeTimers();
    const onManage = vi.fn();
    const onReadArtifact = vi.fn(async () => '');

    let resolveTrigger!: (res: { clientCmdId: string; queuedOffline: boolean }) => void;
    const slowTrigger = vi.fn(
      () =>
        new Promise<{ clientCmdId: string; queuedOffline: boolean }>((resolve) => {
          resolveTrigger = resolve;
        }),
    );

    // State 1: Empty (0 notes, idle 0 resident processes)
    const { rerender } = render(
      <TeamTopologyPanel
        hostId="host-mac"
        hostAlias="Mac Studio"
        task={makeTeamTask(makeSupervisorSnapshot({ recentNotes: [] }))}
        isOffline={false}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
        onTriggerSupervisorNow={slowTrigger}
      />,
    );
    expect(screen.getByTestId('supervisor-process-state-badge').textContent).toContain(
      '空闲 · 0 驻留进程',
    );
    expect(screen.getByTestId('supervisor-notes-empty').textContent).toContain(
      '监督者当前处于空闲零进程待命状态，将在关键事件、15 分钟新进展或 20 分钟无进展时自动唤醒',
    );

    // State 2: Trigger wakeup 3-tier latency envelope (0-150ms silent -> 150ms-5s inline -> >5s slow escape)
    fireEvent.click(screen.getByTestId('supervisor-trigger-now-btn'));
    // Within 0-150ms silent window: ZERO badge/telemetry flicker, button silently locked
    act(() => {
      vi.advanceTimersByTime(50);
    });
    expect(screen.getByTestId('supervisor-process-state-badge').textContent).toContain(
      '空闲 · 0 驻留进程',
    );
    expect(screen.queryByTestId('supervisor-wakeup-inline-progress')).toBeNull();
    act(() => {
      vi.advanceTimersByTime(130);
    });
    expect(screen.getByTestId('supervisor-process-state-badge').textContent).toContain(
      '正在无状态巡检…',
    );
    expect(screen.getByTestId('supervisor-trigger-now-btn').getAttribute('aria-busy')).toBe('true');
    expect(screen.getByTestId('supervisor-wakeup-inline-progress').textContent).toContain(
      '正在以只读权限无状态唤醒监督者巡检进度…',
    );
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('supervisor-wakeup-slow-escape')).toBeTruthy();
    await act(async () => {
      resolveTrigger({ clientCmdId: 'cmd-1', queuedOffline: false });
    });

    // Derived Shared Quota Guard triggers when Orchestrator + Supervisor share Claude even if Implementer/defaultTriple is AGY
    const orchSharedTask = makeTeamTask(
      makeSupervisorSnapshot({ sharedQuotaThrottled: false }),
      {
        defaultTriple: { harness: 'agy', modelId: 'gemini-2.5-pro', effort: 'high' },
      },
    );
    orchSharedTask.teamTopology!.roles = [
      {
        role: 'orchestrator',
        resolvedTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
        permissionLevel: 'supervised',
        activeProcess: true,
        waitingWriteLease: false,
        contextUsagePct: 24,
        updatedAtMs: 1_760_000_005_000,
      },
      {
        role: 'implementer',
        resolvedTriple: { harness: 'agy', modelId: 'gemini-2.5-pro', effort: 'high' },
        permissionLevel: 'supervised',
        activeProcess: true,
        waitingWriteLease: false,
        contextUsagePct: 30,
        updatedAtMs: 1_760_000_005_000,
      },
      {
        role: 'supervisor',
        resolvedTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'low' },
        permissionLevel: 'read_only',
        activeProcess: false,
        waitingWriteLease: false,
        contextUsagePct: 8,
        updatedAtMs: 1_760_000_005_000,
      },
    ];
    rerender(
      <TeamTopologyPanel
        hostId="host-mac"
        hostAlias="Mac Studio"
        task={orchSharedTask}
        isOffline={false}
        quotas={[
          {
            harness: 'claude',
            channelId: 'default',
            usagePct: 84,
            health: 'warning',
            resetsAtMs: null,
            updatedAtMs: 1_760_000_005_000,
          },
        ]}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
        onTriggerSupervisorNow={slowTrigger}
      />,
    );
    expect(screen.getByTestId('supervisor-quota-throttle-badge').textContent).toContain(
      '共享额度保护 · 已自动降频至 45m / Low',
    );

    // State 4: Shared Quota Guard 45m/Low badge + Single-Flight coalescing + reverse-chronological notes
    const notes: SupervisorNoteEntry[] = [
      {
        noteId: 'sn-old',
        trigger: 'event',
        summary: '较早巡检笔记',
        escalated: false,
        createdAtMs: 1_760_000_001_000,
      },
      {
        noteId: 'sn-new',
        trigger: 'periodic15m',
        summary: '最新 15m 增量巡检笔记',
        escalated: false,
        createdAtMs: 1_760_000_099_000,
      },
    ];
    rerender(
      <TeamTopologyPanel
        hostId="host-mac"
        hostAlias="Mac Studio"
        task={makeTeamTask(
          makeSupervisorSnapshot({
            activeFlight: true,
            zeroResidentProcess: false,
            sharedQuotaThrottled: true,
            coalescedPendingTriggers: 2,
            recentNotes: notes,
          }),
        )}
        isOffline={false}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
        onTriggerSupervisorNow={slowTrigger}
      />,
    );
    expect(screen.getByTestId('supervisor-quota-throttle-badge').textContent).toContain(
      '共享额度保护 · 已自动降频至 45m / Low',
    );
    expect(screen.getByTestId('supervisor-coalesced-bar').textContent).toContain(
      '已合并 2 条待巡检事件（Single-Flight 防并发冲突）',
    );
    // Reverse-chronological order: sn-new precedes sn-old
    const listEl = screen.getByTestId('supervisor-notes-list');
    const items = listEl.querySelectorAll('[data-testid^="supervisor-panel-note-"]');
    expect(items[0]?.getAttribute('data-testid')).toBe('supervisor-panel-note-sn-new');
    expect(items[1]?.getAttribute('data-testid')).toBe('supervisor-panel-note-sn-old');
    // Active flight guards trigger button
    expect((screen.getByTestId('supervisor-trigger-now-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );

    // State 7: Offline host guards `[立即唤醒监督巡检]`
    rerender(
      <TeamTopologyPanel
        hostId="host-mac"
        hostAlias="Mac Studio"
        task={makeTeamTask(makeSupervisorSnapshot({ recentNotes: notes }))}
        isOffline
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
        onTriggerSupervisorNow={slowTrigger}
      />,
    );
    const offlineBtn = screen.getByTestId('supervisor-trigger-now-btn') as HTMLButtonElement;
    expect(offlineBtn.disabled).toBe(true);
    const descId = offlineBtn.getAttribute('aria-describedby');
    expect(descId).toBeTruthy();
    expect(document.getElementById(descId!)?.textContent).toContain('宿主机离线');

    // State 6: Recoverable error banner on trigger failure
    const failingTrigger = vi.fn(async () => {
      throw new Error('network glitch');
    });
    rerender(
      <TeamTopologyPanel
        hostId="host-mac"
        hostAlias="Mac Studio"
        task={makeTeamTask(makeSupervisorSnapshot({ recentNotes: notes }))}
        isOffline={false}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
        onTriggerSupervisorNow={failingTrigger}
      />,
    );
    await act(async () => {
      fireEvent.click(screen.getByTestId('supervisor-trigger-now-btn'));
    });
    expect(screen.getByTestId('supervisor-wakeup-error-banner').textContent).toContain(
      '唤醒监督者失败，已保留原任务态',
    );

    // > 50 notes switches automatically to <VirtualList />
    const manyNotes: SupervisorNoteEntry[] = Array.from({ length: 55 }, (_, idx) => ({
      noteId: `sn-bulk-${idx}`,
      trigger: idx % 2 === 0 ? 'event' : 'periodic15m',
      summary: `第 ${idx + 1} 条只读巡检记录`,
      escalated: false,
      createdAtMs: 1_760_000_000_000 + idx * 1_000,
    }));
    rerender(
      <TeamTopologyPanel
        hostId="host-mac"
        hostAlias="Mac Studio"
        task={makeTeamTask(makeSupervisorSnapshot({ recentNotes: manyNotes }))}
        isOffline={false}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
        onTriggerSupervisorNow={slowTrigger}
      />,
    );
    expect(screen.getByTestId('supervisor-notes-virtual-list')).toBeTruthy();
  });

  it('streamReducer + SupervisorNotePill enforce userToggled immunity for normal notes and CS-05 never-collapse for escalated alerts', () => {
    const evNormal: EventEnvelope = {
      hostId: 'host-mac',
      eventSeq: 20,
      projectId: 'proj-1',
      taskId: 'task-s26-001',
      sessionId: 'sess-sup',
      tsMs: 1_760_000_020_000,
      causalityCmdId: null,
      event: {
        kind: 'supervisor_noted',
        trigger: 'periodic15m',
        note: '15m 增量巡检正常，所有子任务健康推进。',
        escalated: false,
      },
    };
    const esc = makeEscalation();
    const evEscalated: EventEnvelope = {
      hostId: 'host-mac',
      eventSeq: 21,
      projectId: 'proj-1',
      taskId: 'task-s26-001',
      sessionId: 'sess-sup',
      tsMs: 1_760_000_025_000,
      causalityCmdId: null,
      event: {
        kind: 'supervisor_noted',
        trigger: 'stall20m',
        note: esc.summary,
        escalated: true,
        escalation: esc,
      },
    };

    let state = createEmptyStreamState();
    state = applyLiveEventBatch(state, [evNormal, evEscalated], 'Mac Studio');
    const normalBlock = state.blocks[0] as SupervisorNoteBlock;
    const escalatedBlock = state.blocks[1] as SupervisorNoteBlock;
    expect(normalBlock.expanded).toBe(false);
    expect(escalatedBlock.expanded).toBe(true);

    // Toggling normal note marks userToggled=true and stays expanded
    state = toggleSupervisorNoteBlock(state, normalBlock.id);
    expect((state.blocks[0] as SupervisorNoteBlock).expanded).toBe(true);
    expect((state.blocks[0] as SupervisorNoteBlock).userToggled).toBe(true);

    // CS-05: Toggling escalated note NEVER collapses it
    state = toggleSupervisorNoteBlock(state, escalatedBlock.id);
    expect((state.blocks[1] as SupervisorNoteBlock).expanded).toBe(true);

    const onToggle = vi.fn();
    render(
      <>
        <SupervisorNotePill block={state.blocks[0] as SupervisorNoteBlock} onToggleExpand={onToggle} />
        <SupervisorNotePill block={state.blocks[1] as SupervisorNoteBlock} onToggleExpand={onToggle} />
      </>,
    );
    expect(screen.getByTestId('supervisor-note-body-20').textContent).toContain('15m 增量巡检正常');
    expect(screen.getByTestId('supervisor-note-body-21').textContent).toContain('依赖锁');
    expect(screen.getByTestId('supervisor-note-pill-21').getAttribute('data-escalated')).toBe('true');
    expect(screen.queryByTestId('supervisor-note-toggle-21')).toBeNull();
  });

  it('SupervisorEscalationBanner handles 3-tier latency, Offline-Queued revoke, error recovery, Escape isolation & all 3 actions', async () => {
    vi.useFakeTimers();
    const esc = makeEscalation();
    let resolveFn!: (v: { clientCmdId: string; queuedOffline: boolean }) => void;
    const slowResolve = vi.fn(
      () =>
        new Promise<{ clientCmdId: string; queuedOffline: boolean }>((resolve) => {
          resolveFn = resolve;
        }),
    );

    const { rerender } = render(
      <SupervisorEscalationBanner
        hostId="host-mac"
        hostAlias="Mac Studio"
        taskId="task-s26-001"
        harness="claude"
        escalation={esc}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        offlineQueueItem={null}
        onResolve={slowResolve}
      />,
    );

    expect(screen.getByTestId('supervisor-escalation-summary').textContent).toContain(
      '监督者升级告警（20 分钟无进展）：检测到构建持续卡在依赖锁',
    );
    // Canonical Harness label (`Claude`, never raw lowercase `claude`)
    expect(screen.getByTestId('supervisor-escalation-banner').textContent).toContain('Claude');
    expect(screen.getByTestId('supervisor-escalation-banner').textContent).not.toContain('claude');
    // Escape key inside banner MUST NOT dismiss it (`S-26` §4.1)
    fireEvent.keyDown(screen.getByTestId('supervisor-escalation-banner'), { key: 'Escape' });
    expect(screen.getByTestId('supervisor-escalation-banner')).toBeTruthy();

    // Adopt suggestion -> 3-tier latency envelope + aria-busy after 150ms
    fireEvent.click(screen.getByTestId('supervisor-escalation-adopt-steer-btn'));
    expect(slowResolve).toHaveBeenCalledWith(
      expect.objectContaining({
        escalationId: 'esc-s26-001',
        steerPrompt: esc.suggestedAction,
        pauseTask: false,
        actionKind: 'steer',
      }),
    );
    act(() => {
      vi.advanceTimersByTime(180);
    });
    expect(
      screen.getByTestId('supervisor-escalation-adopt-steer-btn').getAttribute('aria-busy'),
    ).toBe('true');
    expect(screen.getByTestId('supervisor-escalation-progress-inline').textContent).toContain(
      '正在采纳建议并注入执行引导…',
    );
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('supervisor-escalation-slow-offline-btn')).toBeTruthy();
    await act(async () => {
      resolveFn({ clientCmdId: 'cmd-steer', queuedOffline: false });
    });

    // Offline-Queued state renders badge + `[撤回]`
    const offlineItem: OfflineQueueItem = {
      clientCmdId: 'cmd-off-esc-1',
      hostId: 'host-mac',
      summaryLabel: '响应监督升级告警并暂停任务（esc-s26-001）',
      byteLen: 512,
      createdAtMs: 1_760_000_200_000,
      expiresAtMs: 1_760_600_200_000,
      taskId: 'task-s26-001',
    };
    const onRevoke = vi.fn();
    rerender(
      <SupervisorEscalationBanner
        hostId="host-mac"
        hostAlias="Mac Studio"
        taskId="task-s26-001"
        harness="claude"
        escalation={esc}
        isTaskTerminal={false}
        isOffline
        isMobile={false}
        offlineQueueItem={offlineItem}
        onResolve={slowResolve}
        onRevokeOfflineCmd={onRevoke}
      />,
    );
    expect(screen.getByTestId('supervisor-escalation-offline-queued').textContent).toContain(
      '宿主机离线，告警处置指令已加密暂存至离线信箱',
    );
    // Guard reason appears once (not triplicated across all 3 buttons)
    const bannerEl = screen.getByTestId('supervisor-escalation-banner');
    expect(bannerEl.querySelectorAll('.cc-btn-reason').length).toBe(1);
    await act(async () => {
      fireEvent.click(screen.getByTestId('supervisor-escalation-offline-revoke-btn'));
    });
    expect(onRevoke).toHaveBeenCalledWith('cmd-off-esc-1');

    // Recoverable AppError renders stacked ErrorBanner
    const failErr: AppError = {
      code: 'INTERNAL_ERROR',
      hostId: 'Mac Studio',
      harness: 'claude',
      summary: '处置监督升级告警失败，已保留告警条与原任务态',
      recovery: { kind: 'retry_operation', label: '重试操作' },
    };
    const failingResolve = vi.fn(async () => {
      throw failErr;
    });
    rerender(
      <SupervisorEscalationBanner
        hostId="host-mac"
        hostAlias="Mac Studio"
        taskId="task-s26-001"
        harness="claude"
        escalation={esc}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        offlineQueueItem={null}
        onResolve={failingResolve}
      />,
    );
    await act(async () => {
      fireEvent.click(screen.getByTestId('supervisor-escalation-ack-btn'));
    });
    expect(screen.getByTestId('supervisor-escalation-error-banner').textContent).toContain(
      '处置监督升级告警失败',
    );
  });
});
