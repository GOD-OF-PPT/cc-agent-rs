import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  AppError,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  ProjectSummary,
  TaskDetail,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { CreateTaskOverlay } from '../CreateTaskOverlay';
import { TaskWorkspaceHeader } from '../TaskWorkspaceHeader';
import {
  deriveBranchPreview,
  findActiveMainDirWriteTask,
  getTaskStatusMeta,
  validateTaskBaseBranch,
  validateTaskTitle,
} from '../taskValidation';

const MOCK_HOST: HostSummary = {
  hostId: 'host-mac-studio-01',
  alias: 'MacBook-Pro-M4',
  osKind: 'macos',
  online: true,
  rttMs: 0,
  routeTier: 'tier0_ipc',
  lastEventSeq: 120,
  authorizedDeviceCount: 2,
};

const MOCK_SNAPSHOT: HostConnectionSnapshot = {
  hostId: 'host-mac-studio-01',
  hostAlias: 'MacBook-Pro-M4',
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
};

const MOCK_PROJECT: ProjectSummary = {
  projectId: 'proj-001',
  name: 'cc-agent-rs',
  repoPath: '/Users/gordon/workspace/cc-agent-rs',
  githubRepo: 'GOD-OF-PPT/cc-agent-rs',
  defaultBranch: 'main',
  safeCommands: [],
  deployCommand: null,
  maxConcurrent: 3,
  fallbackChain: [],
  createdAtMs: 1_700_000_000_000,
};

const MOCK_SETTINGS: EffectiveSettings = {
  hostId: 'host-mac-studio-01',
  defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: 'wss://relay.cc-agent.local/ws/e2ee',
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: null,
  dndEndHhmm: null,
  dndTimezone: null,
  equivalenceGroups: [],
  quotaWarningPct: 80,
};

function makeTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: MOCK_HOST.hostId,
    taskId: 'task-001',
    projectId: MOCK_PROJECT.projectId,
    title: '修复构建流水线',
    workMode: 'main_dir',
    status: 'running',
    lastTurnSeq: 1,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'main',
    baseBranch: 'main',
    worktreePath: MOCK_PROJECT.repoPath,
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_700_000_000_000,
    updatedAtMs: 1_700_000_000_000,
    ...overrides,
  };
}

function renderWithProviders(ui: React.ReactElement) {
  return render(
    <ThemeProvider>
      <OverlayStackProvider>{ui}</OverlayStackProvider>
    </ThemeProvider>,
  );
}

describe('S-09 taskValidation & helpers', () => {
  it('validates task title, branch names, main_dir write mutex & all 9 task statuses', () => {
    expect(validateTaskTitle('   ')).toBe('请输入任务标题');
    expect(validateTaskTitle('a'.repeat(121))).toContain('120');
    expect(validateTaskTitle('实现 Worktree 写互斥')).toBeNull();

    expect(validateTaskBaseBranch('')).toBe('基线分支不能为空');
    expect(validateTaskBaseBranch('main')).toBeNull();
    expect(validateTaskBaseBranch('../bad')).not.toBeNull();

    expect(deriveBranchPreview('Fix Auth Mutex', 'ab12cd')).toBe('cc/fix-auth-mutex-ab12cd');
    expect(deriveBranchPreview('修复中文标题', 'ab12cd')).toBe('cc/task-ab12cd');

    const activeWrite = makeTask({ taskId: 't-write', workMode: 'main_dir', status: 'running' });
    const activeReadOnly = makeTask({
      taskId: 't-ro',
      workMode: 'main_dir',
      permissionLevel: 'read_only',
      status: 'running',
    });
    const completedWrite = makeTask({
      taskId: 't-done',
      workMode: 'main_dir',
      status: 'completed',
    });

    expect(findActiveMainDirWriteTask([activeReadOnly, completedWrite], 'proj-001')).toBeNull();
    expect(findActiveMainDirWriteTask([activeReadOnly, activeWrite], 'proj-001')?.taskId).toBe(
      't-write',
    );

    expect(getTaskStatusMeta('running')).toEqual({ label: '执行中', tone: 'accent', pulse: true });
    expect(getTaskStatusMeta('planning').label).toBe('规划中');
    expect(getTaskStatusMeta('awaiting_approval').label).toBe('等待审批');
    expect(getTaskStatusMeta('under_review').label).toBe('待审阅');
    expect(getTaskStatusMeta('cancelled')).toEqual({
      label: '已取消',
      tone: 'neutral',
      pulse: false,
    });
  });
});

describe('S-09 CreateTaskOverlay (Zero-Stub, main_dir mutex guard, WORKSPACE_MAIN_DIR_BUSY recovery, Q2 envelope)', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('exposes all 4 unlocked production harnesses (zero S-20+ stubs) and guards occupied main_dir with ReadOnly exemption', () => {
    const onCreateTask = vi.fn().mockResolvedValue({ queuedOffline: false });
    const occupied = makeTask({ title: '修复构建', workMode: 'main_dir', status: 'running' });

    renderWithProviders(
      <CreateTaskOverlay
        open
        onClose={vi.fn()}
        host={MOCK_HOST}
        snapshot={MOCK_SNAPSHOT}
        project={MOCK_PROJECT}
        effectiveSettings={MOCK_SETTINGS}
        existingTasks={[occupied]}
        onCreateTask={onCreateTask}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    const overlay = screen.getByTestId('create-task-overlay');
    // Zero-Stub CS-02 redline (updated for S-19 full 4-Harness unlock): all 4 production Harnesses visible, zero S-20+ stubs
    expect(overlay.textContent).toContain('Claude');
    expect(overlay.textContent).toContain('AGY');
    expect(overlay.textContent).toContain('Codex');
    expect(overlay.textContent).toContain('Factory Droid');
    expect(overlay.textContent).not.toContain('opus-5.5');
    expect(overlay.textContent).not.toContain('额度条');
    // ARIA radiogroup contract for model selector
    expect(screen.getByTestId('create-task-model-radios').getAttribute('role')).toBe('radiogroup');

    fireEvent.change(screen.getByTestId('create-task-title-input'), {
      target: { value: '实现单测覆盖' },
    });
    fireEvent.click(screen.getByTestId('create-task-mode-main-dir'));

    expect(screen.getByTestId('create-task-main-dir-guard').textContent).toContain(
      '主目录正被「修复构建」占用，请切换隔离 Worktree',
    );
    expect((screen.getByTestId('create-task-submit-btn') as HTMLButtonElement).disabled).toBe(true);

    // ReadOnly permission is exempt from write mutex
    fireEvent.click(screen.getByTestId('create-task-perm-read_only'));
    expect(screen.queryByTestId('create-task-main-dir-guard')).toBeNull();
    expect((screen.getByTestId('create-task-submit-btn') as HTMLButtonElement).disabled).toBe(false);

    // Switch back to supervised -> guarded again -> inline [切换为隔离 Worktree] unblocks
    fireEvent.click(screen.getByTestId('create-task-perm-supervised'));
    expect(screen.getByTestId('create-task-main-dir-guard')).toBeTruthy();
    fireEvent.click(screen.getByTestId('create-task-inline-switch-worktree'));
    expect((screen.getByTestId('create-task-submit-btn') as HTMLButtonElement).disabled).toBe(false);
  });

  it('recovers WORKSPACE_MAIN_DIR_BUSY via one-click [改为隔离 Worktree 启动] reusing form fields & FD-7 permission override', async () => {
    const busyErr: AppError = {
      code: 'WORKSPACE_MAIN_DIR_BUSY',
      hostId: 'MacBook-Pro-M4',
      harness: null,
      summary: '当前主目录已有活跃写任务，为防文件踩踏已阻断启动',
      recovery: { kind: 'switch_to_worktree', label: '改为隔离 Worktree 启动' },
    };
    const onCreateTask = vi
      .fn()
      .mockRejectedValueOnce(busyErr)
      .mockResolvedValueOnce({ queuedOffline: false });
    const onClose = vi.fn();

    renderWithProviders(
      <CreateTaskOverlay
        open
        onClose={onClose}
        host={MOCK_HOST}
        snapshot={MOCK_SNAPSHOT}
        project={MOCK_PROJECT}
        effectiveSettings={MOCK_SETTINGS}
        existingTasks={[]}
        onCreateTask={onCreateTask}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    fireEvent.change(screen.getByTestId('create-task-title-input'), {
      target: { value: '主目录并发竞态验证' },
    });
    fireEvent.click(screen.getByTestId('create-task-mode-main-dir'));
    fireEvent.click(screen.getByTestId('create-task-perm-full_auto'));
    fireEvent.click(screen.getByTestId('create-task-submit-btn'));

    const banner = await screen.findByTestId('create-task-error-banner');
    expect(banner.textContent).toContain('当前主目录已有活跃写任务');
    // Form title preserved verbatim on error
    expect((screen.getByTestId('create-task-title-input') as HTMLInputElement).value).toBe(
      '主目录并发竞态验证',
    );

    fireEvent.click(screen.getByRole('button', { name: '改为隔离 Worktree 启动' }));

    await waitFor(() => expect(onCreateTask).toHaveBeenCalledTimes(2));
    expect(onCreateTask.mock.calls[1]?.[0]).toMatchObject({
      projectId: 'proj-001',
      title: '主目录并发竞态验证',
      workMode: 'worktree',
      baseBranch: 'main',
      permissionLevel: 'full_auto',
      triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it('implements Q2 3-tier envelope (silent <150ms -> inline phase 150ms-5s -> stalled escape >5s)', async () => {
    vi.useFakeTimers();
    const onCreateTask = vi.fn().mockImplementation(
      () =>
        new Promise<{ queuedOffline: boolean }>(() => {
          // Intentionally unresolved to exercise > 5 s dual escape hatch
        }),
    );

    renderWithProviders(
      <CreateTaskOverlay
        open
        onClose={vi.fn()}
        host={MOCK_HOST}
        snapshot={MOCK_SNAPSHOT}
        project={MOCK_PROJECT}
        effectiveSettings={MOCK_SETTINGS}
        existingTasks={[]}
        onCreateTask={onCreateTask}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    fireEvent.change(screen.getByTestId('create-task-title-input'), {
      target: { value: '验证三段延迟包络' },
    });
    fireEvent.click(screen.getByTestId('create-task-submit-btn'));

    // < 150 ms: silent lock without phase copy
    await act(async () => {
      vi.advanceTimersByTime(100);
    });
    expect(screen.getByTestId('create-task-submit-btn').getAttribute('data-loading-phase')).toBe(
      'silent',
    );

    // 150 ms–5 s: inline phase copy
    await act(async () => {
      vi.advanceTimersByTime(100);
    });
    expect(screen.getByTestId('create-task-phase-status').textContent).toContain(
      '正在准备隔离 Worktree 与任务分支…',
    );

    // > 5 s: dual escape hatch
    await act(async () => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('create-task-stalled-escape')).toBeTruthy();

    // Click [取消并恢复草稿] preserves title and unlocks form
    fireEvent.click(screen.getByTestId('create-task-stalled-cancel-restore'));
    expect(screen.queryByTestId('create-task-stalled-escape')).toBeNull();
    expect((screen.getByTestId('create-task-title-input') as HTMLInputElement).value).toBe(
      '验证三段延迟包络',
    );
    expect((screen.getByTestId('create-task-submit-btn') as HTMLButtonElement).disabled).toBe(false);
  });
});

describe('S-09 TaskWorkspaceHeader (Arm-to-Confirm cancel & status badges)', () => {
  afterEach(() => {
    cleanup();
  });

  it('requires two-step Arm-to-Confirm to cancel active tasks and hides cancel button for terminal tasks', () => {
    const onCancel = vi.fn();
    const runningTask = makeTask({
      workMode: 'worktree',
      branchName: 'cc/fix-mutex-001',
      status: 'running',
    });

    const { rerender } = renderWithProviders(
      <TaskWorkspaceHeader
        task={runningTask}
        hostAlias="MacBook-Pro-M4"
        cancelling={false}
        cancelError={null}
        onCancelTask={onCancel}
        onRetryCancelTask={vi.fn()}
      />,
    );

    expect(screen.getByTestId('task-header-status-badge').textContent).toContain('执行中');
    expect(screen.getByTestId('task-header-work-mode').textContent).toContain('隔离 Worktree');
    expect(screen.getByTestId('task-header-branch').getAttribute('translate')).toBe('no');

    const cancelBtn = screen.getByTestId('task-header-cancel-btn');
    fireEvent.click(cancelBtn);
    expect(onCancel).not.toHaveBeenCalled();
    expect(cancelBtn.textContent).toContain('再次点击确认取消任务');

    fireEvent.click(cancelBtn);
    expect(onCancel).toHaveBeenCalledTimes(1);

    // Failed tasks remain cancellable per S-09 §三 row 5 (only Completed | Cancelled hide cancel)
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={{ ...runningTask, status: 'failed' }}
            hostAlias="MacBook-Pro-M4"
            cancelling={false}
            cancelError={null}
            onCancelTask={onCancel}
            onRetryCancelTask={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('task-header-status-badge').textContent).toContain('执行失败');
    expect(screen.getByTestId('task-header-cancel-btn')).toBeTruthy();

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={{ ...runningTask, status: 'cancelled' }}
            hostAlias="MacBook-Pro-M4"
            cancelling={false}
            cancelError={null}
            onCancelTask={onCancel}
            onRetryCancelTask={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('task-header-status-badge').textContent).toContain('已取消');
    expect(screen.queryByTestId('task-header-cancel-btn')).toBeNull();
  });
});
