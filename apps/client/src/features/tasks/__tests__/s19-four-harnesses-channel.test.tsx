import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type {
  EffectiveSettings,
  HarnessChannelDescriptor,
  HarnessModelDescriptor,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  ProjectSummary,
  TaskDetail,
} from '../../../bridge/generated';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { CreateTaskOverlay } from '../CreateTaskOverlay';
import { TaskWorkspaceHeader } from '../TaskWorkspaceHeader';
import { EngineeringStreamView, createStreamHostCache } from '../../stream';

const SAMPLE_HOST: HostSummary = {
  hostId: 'host-s19-mac',
  alias: 'MacBook-Pro-M4',
  osKind: 'macos',
  online: true,
  rttMs: 1,
  routeTier: 'tier0_ipc',
  lastEventSeq: 12,
  authorizedDeviceCount: 2,
};

const SAMPLE_SNAPSHOT: HostConnectionSnapshot = {
  hostId: SAMPLE_HOST.hostId,
  hostAlias: SAMPLE_HOST.alias,
  phase: 'ready',
  routeTier: 'tier0_ipc',
  rttUs: 120,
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
  lastEventSeq: 12,
  statusError: null,
};

const SAMPLE_PROJECT: ProjectSummary = {
  projectId: 'proj-s19',
  name: 'cc-agent-rs',
  repoPath: '/Users/gordon/workspace/cc-agent-rs',
  githubRepo: null,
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

const ALL_FOUR_MODELS: HarnessModelDescriptor[] = [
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
    aliases: ['opus'],
    supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
    supportsImages: true,
  },
  {
    harness: 'codex',
    canonicalId: 'gpt-6.2-sol',
    displayName: 'GPT-6.2 Sol',
    aliases: ['gpt-6-2-sol'],
    supportedEfforts: ['low', 'medium', 'high', 'xhigh'],
    supportsImages: true,
  },
  {
    harness: 'droid',
    canonicalId: 'claude-opus-5-5',
    displayName: 'Opus 5.5',
    aliases: ['opus-5.5', 'claude-opus'],
    supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
    supportsImages: true,
  },
];

function makeDoctorReport(opts: {
  droidReady?: boolean;
  codexReady?: boolean;
  channels?: HarnessChannelDescriptor[];
} = {}): HostDoctorReport {
  return {
    hostId: SAMPLE_HOST.hostId,
    serviceActive: true,
    checkedAtMs: 1_760_000_000_000,
    discoveredModels: ALL_FOUR_MODELS,
    channels: opts.channels ?? [
      { harness: 'claude', channelId: 'default', displayName: '默认订阅 (default)', isDefault: true },
      { harness: 'agy', channelId: 'default', displayName: '默认订阅 (default)', isDefault: true },
      { harness: 'codex', channelId: 'default', displayName: '默认订阅 (default)', isDefault: true },
      { harness: 'droid', channelId: 'default', displayName: '默认订阅 (default)', isDefault: true },
    ],
    toolsJson: JSON.stringify([
      {
        tool: 'claude',
        installed: true,
        binaryPath: '/opt/homebrew/bin/claude',
        version: '2.1.40',
        authState: 'ready',
        installHint: null,
        authHint: null,
      },
      {
        tool: 'agy',
        installed: true,
        binaryPath: '/usr/local/bin/agy',
        version: '1.8.2',
        authState: 'ready',
        installHint: null,
        authHint: null,
      },
      {
        tool: 'codex',
        installed: true,
        binaryPath: '/opt/homebrew/bin/codex',
        version: '0.171.0',
        authState: opts.codexReady === false ? 'auth_required' : 'ready',
        installHint: null,
        authHint: opts.codexReady === false ? 'codex login' : null,
      },
      {
        tool: 'droid',
        installed: true,
        binaryPath: '/Users/gordon/.local/bin/droid',
        version: '0.228.0',
        authState: opts.droidReady === false ? 'auth_required' : 'ready',
        installHint: null,
        authHint: opts.droidReady === false ? 'droid login' : null,
      },
    ]),
  };
}

function makeDroidTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: SAMPLE_HOST.hostId,
    taskId: 'task-s19-droid',
    projectId: SAMPLE_PROJECT.projectId,
    title: '验证 Factory Droid ACP 与双通道池',
    workMode: 'worktree',
    status: 'paused_standby',
    lastTurnSeq: 1,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s19-droid-0001',
    baseBranch: 'main',
    worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-s19/task-s19-droid',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_000_000,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('S-19 Four Production Harnesses, Effort Clamping, Dual Channel Pool & Droid Cold Boot', () => {
  it('unlocks all 4 Harnesses in CreateTaskOverlay, clamps Codex effort, hides single-channel noise, and shows dual-channel picker', async () => {
    const onCreateTask = vi.fn().mockResolvedValue({ queuedOffline: false });
    const onOpenDoctor = vi.fn();

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <CreateTaskOverlay
            open
            onClose={vi.fn()}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            project={SAMPLE_PROJECT}
            effectiveSettings={SAMPLE_SETTINGS}
            doctorReport={makeDoctorReport()}
            existingTasks={[]}
            onCreateTask={onCreateTask}
            onOpenOfflineQueue={vi.fn()}
            onOpenHostDoctor={onOpenDoctor}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // All 4 production Harnesses present & keyboard arrow-key traversal works across radiogroup
    expect(screen.getByTestId('create-task-executor-claude')).toBeTruthy();
    expect(screen.getByTestId('create-task-executor-agy')).toBeTruthy();
    expect(screen.getByTestId('create-task-executor-codex')).toBeTruthy();
    expect(screen.getByTestId('create-task-executor-droid')).toBeTruthy();
    fireEvent.keyDown(screen.getByTestId('create-task-executor-radios'), { key: 'ArrowRight' });
    expect(screen.getByTestId('create-task-executor-agy').getAttribute('aria-checked')).toBe('true');
    fireEvent.keyDown(screen.getByTestId('create-task-executor-radios'), { key: 'ArrowLeft' });
    expect(screen.getByTestId('create-task-executor-claude').getAttribute('aria-checked')).toBe('true');

    // Dirty title preserved when switching across harnesses (`CS-07`)
    fireEvent.change(screen.getByTestId('create-task-title-input'), {
      target: { value: '核验 Codex 档位钳制与 Droid 通道' },
    });

    // Select max effort on Claude, then switch to Codex -> clamps cleanly to xhigh + shows inline hint
    fireEvent.click(screen.getByTestId('create-task-effort-max'));
    fireEvent.click(screen.getByTestId('create-task-executor-codex'));
    expect((screen.getByTestId('create-task-title-input') as HTMLInputElement).value).toBe(
      '核验 Codex 档位钳制与 Droid 通道',
    );
    expect(screen.queryByTestId('create-task-effort-max')).toBeNull();
    expect(screen.getByTestId('create-task-effort-xhigh').getAttribute('aria-checked')).toBe('true');
    expect(screen.getByTestId('create-task-effort-clamped-hint').textContent).toContain(
      '当前模型最高支持 xhigh 推理档位，已自动对齐',
    );

    // Single channel -> zero extra channel picker DOM noise
    fireEvent.click(screen.getByTestId('create-task-executor-droid'));
    expect(screen.queryByTestId('create-task-channel-group')).toBeNull();
    // Sanitized aliases never leak literal `opus-5.5` into DOM even when model popover opens
    fireEvent.click(screen.getByTestId('create-task-model-picker-trigger'));
    expect(screen.getByTestId('create-task-model-popover').textContent).not.toContain('opus-5.5');
    fireEvent.keyDown(window, { key: 'Escape' });

    // Dual channels on Droid -> channel selector renders & submits `channelId: 'sub-b'`
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <CreateTaskOverlay
            open
            onClose={vi.fn()}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            project={SAMPLE_PROJECT}
            effectiveSettings={SAMPLE_SETTINGS}
            doctorReport={makeDoctorReport({
              channels: [
                {
                  harness: 'droid',
                  channelId: 'default',
                  displayName: '默认订阅 (default)',
                  isDefault: true,
                },
                {
                  harness: 'droid',
                  channelId: 'sub-b',
                  displayName: '备用订阅 (sub-b)',
                  isDefault: false,
                },
              ],
            })}
            existingTasks={[]}
            onCreateTask={onCreateTask}
            onOpenOfflineQueue={vi.fn()}
            onOpenHostDoctor={onOpenDoctor}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('create-task-channel-group')).toBeTruthy();
    fireEvent.click(screen.getByTestId('create-task-channel-sub-b'));
    fireEvent.click(screen.getByTestId('create-task-submit-btn'));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledTimes(1));
    expect(onCreateTask.mock.calls[0]?.[0]).toMatchObject({
      triple: { harness: 'droid', modelId: 'claude-opus-5-5' },
      channelId: 'sub-b',
    });

    // Unready Droid guard renders exact S-19 §二 State 1 copy & disables submit
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <CreateTaskOverlay
            open
            onClose={vi.fn()}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            project={SAMPLE_PROJECT}
            effectiveSettings={SAMPLE_SETTINGS}
            doctorReport={makeDoctorReport({ droidReady: false })}
            existingTasks={[]}
            onCreateTask={onCreateTask}
            onOpenOfflineQueue={vi.fn()}
            onOpenHostDoctor={onOpenDoctor}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    fireEvent.click(screen.getByTestId('create-task-executor-droid'));
    expect(screen.getByTestId('create-task-droid-guarded').textContent).toContain(
      '宿主机未检测到已登录的 Factory Droid CLI，请前往环境体检查看官方安装与登录命令',
    );
    expect((screen.getByTestId('create-task-submit-btn') as HTMLButtonElement).disabled).toBe(true);
  });

  it('hides header Channel switcher for single channel, handles dual-channel switch Q2 feedback, busy guard, and failure rollback', async () => {
    const dualReport = makeDoctorReport({
      channels: [
        {
          harness: 'droid',
          channelId: 'default',
          displayName: '默认订阅 (default)',
          isDefault: true,
        },
        {
          harness: 'droid',
          channelId: 'sub-b',
          displayName: '备用订阅 (sub-b)',
          isDefault: false,
        },
      ],
    });

    // Single channel -> hidden
    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={makeDroidTask()}
            hostAlias={SAMPLE_HOST.alias}
            doctorReport={makeDoctorReport()}
            cancelling={false}
            cancelError={null}
            onCancelTask={vi.fn()}
            onRetryCancelTask={vi.fn()}
            onSwitchChannel={vi.fn().mockResolvedValue({ queuedOffline: false })}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('task-header-executor-badge').textContent).toBe(
      'Factory Droid · claude-opus-5-5 · high',
    );
    expect(screen.queryByTestId('task-header-channel-trigger')).toBeNull();

    // Dual channel + busy turn -> trigger disabled with disabledReason
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={makeDroidTask({ status: 'running' })}
            hostAlias={SAMPLE_HOST.alias}
            doctorReport={dualReport}
            cancelling={false}
            cancelError={null}
            onCancelTask={vi.fn()}
            onRetryCancelTask={vi.fn()}
            isTurnRunning
            onSwitchChannel={vi.fn().mockResolvedValue({ queuedOffline: false })}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    const busyTrigger = screen.getByTestId('task-header-channel-trigger') as HTMLButtonElement;
    expect(busyTrigger.disabled).toBe(true);

    // Dual channel idle + failing switch -> rolls back to `default` & displays ErrorBanner
    const failingSwitch = vi.fn().mockRejectedValue({
      code: 'TURN_EXECUTION_FAILED',
      hostId: SAMPLE_HOST.alias,
      harness: 'droid',
      summary: '切换至订阅通道 sub-b 失败，已恢复原通道',
      recovery: { kind: 'retry_operation', label: '重试切换' },
    });
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={makeDroidTask()}
            hostAlias={SAMPLE_HOST.alias}
            doctorReport={dualReport}
            cancelling={false}
            cancelError={null}
            onCancelTask={vi.fn()}
            onRetryCancelTask={vi.fn()}
            isTurnRunning={false}
            onSwitchChannel={failingSwitch}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('task-header-channel-trigger'));
    fireEvent.click(screen.getByTestId('task-header-channel-popover-opt-sub-b'));
    await waitFor(() => expect(screen.getByTestId('task-channel-switch-error')).toBeTruthy());
    expect(screen.getByTestId('task-header-channel-trigger').textContent).toContain('default');
  });

  it('shows non-blocking Droid cold-boot stage after 150ms, renders 15s boot timeout banner, and prefills codex/droid login without newline', async () => {
    const bridge = createFixtureBridge();
    const pairingCtrl = (window as unknown as {
      __CC_PAIRING_FIXTURE__: { seedPairedState: () => void };
    }).__CC_PAIRING_FIXTURE__;
    const streamCtrl = (window as unknown as {
      __CC_STREAM_FIXTURE__: {
        seedScenario: (id: string, opts?: Record<string, unknown>) => void;
        triggerHarnessBootTimeout: (harness: string, taskId?: string) => void;
        triggerHarnessAuthExpired: (harness: string, prompt?: string, taskId?: string) => void;
        completeActiveTurn: () => void;
      };
    }).__CC_STREAM_FIXTURE__;
    pairingCtrl.seedPairedState();
    const liveHosts = await bridge.listHosts();
    const pairedHost = liveHosts[0]!;

    const onOpenRelogin = vi.fn();
    const cache = createStreamHostCache();
    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={pairedHost}
              snapshot={{ ...SAMPLE_SNAPSHOT, hostId: pairedHost.hostId, hostAlias: pairedHost.alias }}
              offlineQueue={[]}
              taskId="task-s19-droid"
              task={makeDroidTask({ hostId: pairedHost.hostId })}
              hostCache={cache}
              onRevokeOfflineCmd={vi.fn()}
              onReconnectHost={vi.fn()}
              onOpenOfflineQueue={vi.fn()}
              onOpenTerminalRelogin={onOpenRelogin}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // 1. Trigger Droid slow cold boot (gated) -> 0-150ms silent, then >= 150ms inline stage row
    streamCtrl.seedScenario('scenario-19-droid-slow-boot-and-four-harnesses', {
      taskId: 'task-s19-droid',
      gated: true,
    });
    expect(screen.queryByTestId('stream-droid-cold-boot-stage')).toBeNull();
    await waitFor(
      () => {
        expect(screen.getByTestId('stream-droid-cold-boot-stage').textContent).toContain(
          '正在启动 Factory Droid ACP 会话（冷启动约 6–8s）…',
        );
      },
      { timeout: 1000 },
    );
    expect(screen.getByTestId('stream-droid-cold-boot-interrupt-btn')).toBeTruthy();
    // Complete turn -> stage row disappears cleanly
    streamCtrl.completeActiveTurn();
    await waitFor(() => {
      expect(screen.queryByTestId('stream-droid-cold-boot-stage')).toBeNull();
    });

    // 2. Droid 15s HARNESS_BOOT_TIMEOUT shows exact S-19 §二 State 6 summary
    streamCtrl.triggerHarnessBootTimeout('droid', 'task-s19-droid');
    await waitFor(() => {
      expect(screen.getByTestId('stream-turn-error-banner').textContent).toContain(
        '执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响',
      );
    });

    // 3. Codex HARNESS_AUTH_EXPIRED prefills `codex login` (no newline!)
    streamCtrl.triggerHarnessAuthExpired('codex', 'Codex 重登验证', 'task-s19-droid');
    await waitFor(() => {
      expect(screen.getAllByTestId('auth-open-pty-relogin-btn').length).toBeGreaterThan(0);
    });
    const reloginBtns = screen.getAllByTestId('auth-open-pty-relogin-btn');
    fireEvent.click(reloginBtns[reloginBtns.length - 1]!);
    expect(onOpenRelogin).toHaveBeenCalledWith('codex login');
  });

  it('queues resume_suspended_turn via preferOfflineMailbox and shows calm inline confirmation notice when stalled escape is triggered', async () => {
    const bridge = createFixtureBridge();
    const pairingCtrl = (window as unknown as {
      __CC_PAIRING_FIXTURE__: { seedPairedState: () => void };
    }).__CC_PAIRING_FIXTURE__;
    const streamCtrl = (window as unknown as {
      __CC_STREAM_FIXTURE__: {
        triggerHarnessBootTimeout: (harness: string, taskId?: string) => void;
      };
    }).__CC_STREAM_FIXTURE__;
    pairingCtrl.seedPairedState();
    const liveHosts = await bridge.listHosts();
    const pairedHost = liveHosts[0]!;

    // Verify fixture bridge honors `preferOfflineMailbox: true` on `resume_suspended_turn`
    const offlineAck = await bridge.sendCommand(
      pairedHost.hostId,
      { type: 'resume_suspended_turn', task_id: 'task-s19-droid' },
      { preferOfflineMailbox: true },
    );
    expect(offlineAck.queuedOffline).toBe(true);
    const queued = await bridge.listOfflineQueue(pairedHost.hostId);
    expect(queued.some((q) => q.clientCmdId === offlineAck.clientCmdId && q.summaryLabel === '恢复挂起轮次')).toBe(true);

    // Intercept online resume call so it stalls > 5s and verify stalled escape -> offline queue confirmation
    const origSendCommand = bridge.sendCommand.bind(bridge);
    const sendSpy = vi.spyOn(bridge, 'sendCommand').mockImplementation((hostId, cmd, opts) => {
      if (cmd.type === 'resume_suspended_turn' && !opts?.preferOfflineMailbox) {
        return new Promise(() => {
          // Intentionally unresolved to exercise the 5s stalled escape path
        });
      }
      return origSendCommand(hostId, cmd, opts);
    });

    const cache = createStreamHostCache();
    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={pairedHost}
              snapshot={{ ...SAMPLE_SNAPSHOT, hostId: pairedHost.hostId, hostAlias: pairedHost.alias }}
              offlineQueue={[]}
              taskId="task-s19-droid"
              task={makeDroidTask({ hostId: pairedHost.hostId })}
              hostCache={cache}
              onRevokeOfflineCmd={vi.fn()}
              onReconnectHost={vi.fn()}
              onOpenOfflineQueue={vi.fn()}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    streamCtrl.triggerHarnessBootTimeout('droid', 'task-s19-droid');
    await waitFor(() => {
      expect(screen.getByTestId('boot-timeout-retry-btn')).toBeTruthy();
    });

    vi.useFakeTimers();
    fireEvent.click(screen.getByTestId('boot-timeout-retry-btn'));
    vi.advanceTimersByTime(5_100);
    vi.useRealTimers();

    await waitFor(() => {
      expect(screen.getByTestId('boot-retry-stalled-queue-offline')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('boot-retry-stalled-queue-offline'));

    await waitFor(() => {
      expect(screen.getByTestId('boot-retry-guard-notice').textContent).toContain(
        '已加密暂存至离线信箱',
      );
    });
    expect(sendSpy).toHaveBeenCalledWith(
      pairedHost.hostId,
      { type: 'resume_suspended_turn', task_id: 'task-s19-droid' },
      { preferOfflineMailbox: true },
    );
  });
});
