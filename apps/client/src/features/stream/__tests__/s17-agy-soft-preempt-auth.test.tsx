import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import type {
  EffectiveSettings,
  EventEnvelope,
  HarnessModelDescriptor,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  ProjectSummary,
  TaskDetail,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { CreateTaskOverlay } from '../../tasks/CreateTaskOverlay';
import { TaskWorkspaceHeader } from '../../tasks/TaskWorkspaceHeader';
import { EngineeringStreamView } from '../EngineeringStreamView';
import { applyLiveEventBatch, createEmptyStreamState } from '../streamReducer';

const SAMPLE_HOST: HostSummary = {
  hostId: 'host-mac-studio-01',
  alias: 'MacBook-Pro-M4',
  osKind: 'macos',
  online: true,
  rttMs: 0,
  routeTier: 'tier0_ipc',
  lastEventSeq: 120,
  authorizedDeviceCount: 2,
};

const SAMPLE_SNAPSHOT: HostConnectionSnapshot = {
  hostId: SAMPLE_HOST.hostId,
  hostAlias: SAMPLE_HOST.alias,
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

const SAMPLE_PROJECT: ProjectSummary = {
  projectId: 'proj-001',
  name: 'cc-agent-rs',
  repoPath: '/Users/gordon/workspace/cc-agent-rs',
  githubRepo: 'GOD-OF-PPT/cc-agent-rs',
  defaultBranch: 'main',
  safeCommands: [],
  deployCommand: null,
  maxConcurrent: 3,
  fallbackChain: [],
  createdAtMs: 1_760_000_000_000,
};

const SAMPLE_SETTINGS: EffectiveSettings = {
  hostId: SAMPLE_HOST.hostId,
  defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: null,
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: null,
  dndEndHhmm: null,
  dndTimezone: null,
  equivalenceGroups: [],
  quotaWarningPct: 80,
};

const DYNAMIC_MODELS: HarnessModelDescriptor[] = [
  {
    harness: 'claude',
    canonicalId: 'claude-sonnet-4-6',
    displayName: 'Claude Sonnet 4.6',
    aliases: ['sonnet'],
    supportedEfforts: ['low', 'medium', 'high', 'max'],
    supportsImages: true,
  },
  {
    harness: 'agy',
    canonicalId: 'claude-opus-4-6',
    displayName: 'Antigravity · Claude Opus 4.6',
    aliases: ['opus', 'claude-4.6-opus'],
    supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
    supportsImages: true,
  },
  {
    harness: 'agy',
    canonicalId: 'gemini-3-pro-exp',
    displayName: 'Antigravity · Gemini 3 Pro Dynamic',
    aliases: ['gemini-next'],
    supportedEfforts: ['low', 'medium', 'high'],
    supportsImages: true,
  },
];

function makeDoctorReport(opts: {
  claudeReady?: boolean;
  agyInstalled?: boolean;
  agyReady?: boolean;
  models?: HarnessModelDescriptor[];
}): HostDoctorReport {
  return {
    hostId: SAMPLE_HOST.hostId,
    serviceActive: true,
    checkedAtMs: 1_760_000_000_000,
    discoveredModels: opts.models ?? DYNAMIC_MODELS,
    channels: [],
    toolsJson: JSON.stringify([
      {
        tool: 'claude',
        installed: opts.claudeReady ?? true,
        binaryPath: (opts.claudeReady ?? true) ? '/opt/homebrew/bin/claude' : null,
        version: (opts.claudeReady ?? true) ? '2.1.40' : null,
        authState: (opts.claudeReady ?? true) ? 'ready' : 'auth_required',
        installHint: null,
        authHint: 'claude login',
      },
      {
        tool: 'agy',
        installed: opts.agyInstalled ?? true,
        binaryPath: (opts.agyInstalled ?? true) ? '/usr/local/bin/agy' : null,
        version: (opts.agyInstalled ?? true) ? '1.8.2' : null,
        authState: (opts.agyReady ?? true) ? 'ready' : 'auth_required',
        installHint: (opts.agyInstalled ?? true) ? null : 'brew install --cask antigravity',
        authHint: (opts.agyReady ?? true) ? null : 'agy login',
      },
    ]),
  };
}

function makeAgyTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: SAMPLE_HOST.hostId,
    taskId: 'task-agy-17',
    projectId: SAMPLE_PROJECT.projectId,
    title: '接入 Antigravity ACP 生产适配器',
    workMode: 'worktree',
    status: 'queued',
    lastTurnSeq: 0,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'agy', modelId: 'claude-opus-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/agy-acp-0017',
    baseBranch: 'main',
    worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-001/task-agy-17',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_000_000,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('S-17 AGY ACP selector, SoftPreempt steering & auth recovery', () => {
  it('lists strictly Claude + AGY with dynamically discovered models, clamps efforts, handles desktop Popover Esc, and guards unready AGY', async () => {
    const onCreateTask = vi.fn().mockResolvedValue({ queuedOffline: false });
    const onOpenDoctor = vi.fn();
    const onClose = vi.fn();

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <CreateTaskOverlay
            open
            onClose={onClose}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            project={SAMPLE_PROJECT}
            effectiveSettings={SAMPLE_SETTINGS}
            doctorReport={makeDoctorReport({ agyInstalled: true, agyReady: true })}
            existingTasks={[]}
            onCreateTask={onCreateTask}
            onOpenOfflineQueue={vi.fn()}
            onOpenHostDoctor={onOpenDoctor}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const overlay = screen.getByTestId('create-task-overlay');
    expect(overlay.textContent).toContain('Claude Code');
    expect(overlay.textContent).toContain('Antigravity (AGY)');
    // S-19 unlocks all 4 production Harnesses while keeping S-20+ stubs hidden (`CS-02`)
    expect(overlay.textContent).toContain('Codex');
    expect(overlay.textContent).toContain('Factory Droid');
    expect(overlay.textContent).not.toContain('opus-5.5');
    expect(overlay.textContent).not.toContain('额度条');

    // Switch to Antigravity (AGY) -> dynamically discovered `gemini-3-pro-exp` appears!
    fireEvent.click(screen.getByTestId('create-task-executor-agy'));
    expect(screen.getByTestId('create-task-model-gemini-3-pro-exp')).toBeTruthy();
    // `claude-opus-4-6` supports `xhigh`
    expect(screen.getByTestId('create-task-effort-xhigh')).toBeTruthy();
    fireEvent.click(screen.getByTestId('create-task-effort-xhigh'));

    // Open desktop model catalog Popover & close with Escape -> parent CreateTaskOverlay stays open!
    fireEvent.click(screen.getByTestId('create-task-model-picker-trigger'));
    expect(screen.getByTestId('create-task-model-popover')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('create-task-model-popover')).toBeNull();
    });
    expect(onClose).not.toHaveBeenCalled();

    // Selecting `gemini-3-pro-exp` clamps effort (no `xhigh`/`max`)
    fireEvent.click(screen.getByTestId('create-task-model-gemini-3-pro-exp'));
    expect(screen.queryByTestId('create-task-effort-xhigh')).toBeNull();
    expect(screen.queryByTestId('create-task-effort-max')).toBeNull();

    // Fill title & submit -> submits `harness: 'agy'` with dynamically discovered model ID
    fireEvent.change(screen.getByTestId('create-task-title-input'), {
      target: { value: '验证 AGY 动态模型创建' },
    });
    fireEvent.click(screen.getByTestId('create-task-submit-btn'));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledTimes(1));
    expect(onCreateTask.mock.calls[0]?.[0]?.triple).toEqual({
      harness: 'agy',
      modelId: 'gemini-3-pro-exp',
      effort: 'high',
    });

    // Now render with AGY unready -> exact S-17 §二 row 1 copy & guarded submit
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <CreateTaskOverlay
            open
            onClose={onClose}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            project={SAMPLE_PROJECT}
            effectiveSettings={SAMPLE_SETTINGS}
            doctorReport={makeDoctorReport({ agyInstalled: true, agyReady: false })}
            existingTasks={[]}
            onCreateTask={onCreateTask}
            onOpenOfflineQueue={vi.fn()}
            onOpenHostDoctor={onOpenDoctor}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('create-task-executor-agy'));
    expect(screen.getByTestId('create-task-agy-guarded').textContent).toContain(
      '宿主机未检测到已登录的 AGY CLI，请先前往环境体检查看安装与登录命令',
    );
    expect((screen.getByTestId('create-task-submit-btn') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByTestId('create-task-open-doctor-btn'));
    expect(onOpenDoctor).toHaveBeenCalledTimes(1);
  });

  it('renders Antigravity badge and readiness guard in TaskWorkspaceHeader without any M2 handoff stub', () => {
    const onOpenDoctor = vi.fn();
    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={makeAgyTask()}
            hostAlias={SAMPLE_HOST.alias}
            doctorReport={makeDoctorReport({ agyInstalled: true, agyReady: false })}
            cancelling={false}
            cancelError={null}
            onCancelTask={vi.fn()}
            onRetryCancelTask={vi.fn()}
            onOpenHostDoctor={onOpenDoctor}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('task-header-executor-badge').textContent).toContain(
      'Antigravity · claude-opus-4-6',
    );
    expect(screen.getByTestId('task-header-open-doctor-btn')).toBeTruthy();
    expect(screen.getByTestId('task-workspace-header').textContent).not.toContain('Codex');
    expect(screen.getByTestId('task-workspace-header').textContent).not.toContain('Droid');
  });

  it('transitions SoftPreempt waiting bar in streamReducer cleanly across waiting -> force_preempt / settle', () => {
    const base = createEmptyStreamState();
    const events: EventEnvelope[] = [
      {
        hostId: SAMPLE_HOST.hostId,
        eventSeq: 1,
        projectId: SAMPLE_PROJECT.projectId,
        taskId: 'task-agy-17',
        sessionId: 'sess-17',
        tsMs: 1_760_000_000_000,
        causalityCmdId: 'cmd-1',
        event: {
          kind: 'turn_started',
          turn_seq: 1,
          role: 'implementer',
          triple: { harness: 'agy', modelId: 'claude-opus-4-6', effort: 'high' },
          prompt: '执行测试并验证 SoftPreempt',
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
        },
      },
      {
        hostId: SAMPLE_HOST.hostId,
        eventSeq: 2,
        projectId: SAMPLE_PROJECT.projectId,
        taskId: 'task-agy-17',
        sessionId: 'sess-17',
        tsMs: 1_760_000_000_200,
        causalityCmdId: null,
        event: {
          kind: 'tool_call_started',
          call_id: 'call-sh-1',
          category: 'shell_exec',
          title: 'Bash',
          summary: 'cargo test --workspace',
        },
      },
      {
        hostId: SAMPLE_HOST.hostId,
        eventSeq: 3,
        projectId: SAMPLE_PROJECT.projectId,
        taskId: 'task-agy-17',
        sessionId: 'sess-17',
        tsMs: 1_760_000_001_000,
        causalityCmdId: 'cmd-steer',
        event: {
          kind: 'turn_steered',
          turn_seq: 1,
          mode: 'soft_preempt',
          text: '改为只跑 cc-adapters 单元测试',
          waiting_tool_call_id: 'call-sh-1',
        },
      },
    ];

    const waitingState = applyLiveEventBatch(base, events, SAMPLE_HOST.alias);
    const waitingSteer = waitingState.blocks.find((b) => b.kind === 'steer');
    expect(waitingSteer?.kind === 'steer' && waitingSteer.waitingToolCallId).toBe('call-sh-1');

    // Follow-up `turn_steered` with `waiting_tool_call_id: null` updates in-place (zero duplicate steer anchors)
    const settledState = applyLiveEventBatch(
      waitingState,
      [
        {
          hostId: SAMPLE_HOST.hostId,
          eventSeq: 4,
          projectId: SAMPLE_PROJECT.projectId,
          taskId: 'task-agy-17',
          sessionId: 'sess-17',
          tsMs: 1_760_000_002_000,
          causalityCmdId: 'cmd-force',
          event: {
            kind: 'turn_steered',
            turn_seq: 1,
            mode: 'soft_preempt',
            text: '改为只跑 cc-adapters 单元测试',
            waiting_tool_call_id: null,
          },
        },
      ],
      SAMPLE_HOST.alias,
    );
    const steerBlocks = settledState.blocks.filter((b) => b.kind === 'steer');
    expect(steerBlocks).toHaveLength(1);
    expect(steerBlocks[0]?.kind === 'steer' && steerBlocks[0].waitingToolCallId).toBeNull();
  });

  it('exercises SoftPreempt 10s waiting bar + [立即强断并改向] and HARNESS_AUTH_EXPIRED PTY relogin -> premature guard -> resume', async () => {
    const bridge = createFixtureBridge();
    const pairingCtrl = (
      window as unknown as {
        __CC_PAIRING_FIXTURE__: {
          seedPairedState(): void;
          setHarnessAuthState(
            harness: 'claude' | 'agy',
            authState: 'ready' | 'auth_required',
            installed?: boolean,
          ): void;
        };
      }
    ).__CC_PAIRING_FIXTURE__;
    const streamCtrl = (
      window as unknown as {
        __CC_STREAM_FIXTURE__: {
          seedScenario(scenarioId: string, options?: { taskId?: string }): void;
          startAgyMutatingToolTurn(taskId?: string): void;
          triggerAgyBootTimeout(taskId?: string): void;
          getStats(): { forcePreemptCount: number; resumedTurnCount: number };
        };
      }
    ).__CC_STREAM_FIXTURE__;

    pairingCtrl.seedPairedState();
    const task = makeAgyTask();
    const onOpenTerminalRelogin = vi.fn();

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={SAMPLE_HOST}
              snapshot={SAMPLE_SNAPSHOT}
              taskId={task.taskId}
              task={task}
              onOpenTerminalRelogin={onOpenTerminalRelogin}
              onOpenHostDoctor={vi.fn()}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // 1. SoftPreempt mutating tool -> waiting bar with countdown -> [立即强断并改向]
    act(() => {
      streamCtrl.startAgyMutatingToolTurn(task.taskId);
    });

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '请立刻强断并改为精简回归验证' } });
    fireEvent.keyDown(textarea, { key: 'Enter', shiftKey: false });

    const waitingBar = await screen.findByTestId('stream-steer-waiting-bar');
    expect(waitingBar.textContent).toContain('⏳ 等待当前工具落定后注入引导（剩余');
    expect(screen.getByTestId('steer-force-preempt-btn')).toBeTruthy();

    fireEvent.click(screen.getByTestId('steer-force-preempt-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('stream-steer-waiting-bar')).toBeNull();
      expect(screen.getByTestId('stream-steer-anchor').textContent).toContain('⚡ 已改向并续跑');
    });
    expect(streamCtrl.getStats().forcePreemptCount).toBe(1);

    // 2. HARNESS_AUTH_EXPIRED -> desktop [打开内置终端重新登录] prefills `agy login` without newline
    act(() => {
      streamCtrl.seedScenario('scenario-17-auth-expired-pty-relogin-resume', {
        taskId: task.taskId,
      });
    });

    const authBanner = await screen.findByTestId('stream-turn-error-banner');
    expect(authBanner.textContent).toContain(
      '当前执行器订阅登录已过期，任务已安全挂起（MacBook-Pro-M4 · AGY）',
    );
    fireEvent.click(screen.getByTestId('auth-open-pty-relogin-btn'));
    expect(onOpenTerminalRelogin).toHaveBeenCalledWith('agy login');

    // Premature verify BEFORE `agy login` completes -> guarded notice & zero resume
    fireEvent.click(screen.getByTestId('auth-verify-resume-btn'));
    const guardNotice = await screen.findByTestId('auth-resume-guard-notice');
    expect(guardNotice.textContent).toContain(
      '仍未检测到有效 AGY 登录态，请确认终端中已完成 agy login',
    );
    expect(streamCtrl.getStats().resumedTurnCount).toBe(0);

    // Simulate `agy login` completed -> click [已登录，验证并恢复本轮] -> resumes cleanly!
    act(() => {
      pairingCtrl.setHarnessAuthState('agy', 'ready', true);
    });
    fireEvent.click(screen.getByTestId('auth-verify-resume-btn'));
    await waitFor(() => {
      expect(streamCtrl.getStats().resumedTurnCount).toBe(1);
      expect(screen.getByTestId('stream-auth-resumed-note')).toBeTruthy();
    });

    // 3. HARNESS_BOOT_TIMEOUT -> exact copy & [重试启动]
    act(() => {
      streamCtrl.triggerAgyBootTimeout(task.taskId);
    });
    const bootBtn = await screen.findByTestId('boot-timeout-retry-btn');
    expect(screen.getByTestId('stream-turn-error-banner').textContent).toContain(
      '执行器启动超时，本地工作区未受影响',
    );
    fireEvent.click(bootBtn);
    await waitFor(() => {
      expect(streamCtrl.getStats().resumedTurnCount).toBe(2);
    });
  });
});
