import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  EffectiveSettings,
  ExecutorTriple,
  HostDoctorReport,
  HostToolProbeItem,
  ProjectSummary,
  QuotaSnapshotDto,
  TaskDetail,
} from '../../../bridge/generated';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { TaskWorkspaceHeader } from '../../tasks/TaskWorkspaceHeader';
import {
  EngineeringStreamView,
  applyLiveEventBatch,
  createEmptyStreamState,
  toggleHandoffDividerBlock,
} from '../../stream';
import { ExecutorHandoffOverlay, HandoffDividerCard } from '../index';

function makeDoctorReport(installedHarnesses: Array<'claude' | 'agy' | 'droid' | 'codex'>): HostDoctorReport {
  const all: Array<'claude' | 'codex' | 'agy' | 'droid'> = ['claude', 'codex', 'agy', 'droid'];
  const tools: HostToolProbeItem[] = all.map((tool) => ({
    tool,
    installed: installedHarnesses.includes(tool),
    binaryPath: installedHarnesses.includes(tool) ? `/usr/local/bin/${tool}` : null,
    version: installedHarnesses.includes(tool) ? '2.1.40' : null,
    authState: installedHarnesses.includes(tool) ? 'ready' : 'unknown',
    installHint: installedHarnesses.includes(tool) ? null : `install ${tool}`,
    authHint: null,
  }));
  return {
    hostId: 'host-mac-01',
    serviceActive: true,
    toolsJson: JSON.stringify(tools),
    checkedAtMs: Date.now(),
    discoveredModels: [
      {
        harness: 'claude',
        canonicalId: 'claude-opus-5-5',
        displayName: 'Claude Opus 5.5',
        aliases: ['opus-5.5'],
        supportedEfforts: ['medium', 'high', 'max'],
        supportsImages: true,
      },
      {
        harness: 'agy',
        canonicalId: 'claude-opus-5-5-high',
        displayName: 'Antigravity Opus 5.5 High',
        aliases: ['opus-5.5'],
        supportedEfforts: ['medium', 'high'],
        supportsImages: true,
      },
      {
        harness: 'droid',
        canonicalId: 'claude-opus-5-5',
        displayName: 'Droid Opus 5.5',
        aliases: ['opus-5.5'],
        supportedEfforts: ['medium', 'high'],
        supportsImages: true,
      },
      {
        harness: 'codex',
        canonicalId: 'gpt-6.2-sol',
        displayName: 'Codex GPT 6.2 Sol',
        aliases: [],
        supportedEfforts: ['medium', 'high', 'xhigh'],
        supportsImages: true,
      },
    ],
    channels: [
      { harness: 'claude', channelId: 'default', displayName: 'Claude 默认订阅', isDefault: true },
      { harness: 'agy', channelId: 'default', displayName: 'AGY 默认订阅', isDefault: true },
      { harness: 'droid', channelId: 'default', displayName: 'Droid 默认订阅', isDefault: true },
      { harness: 'codex', channelId: 'default', displayName: 'Codex 默认订阅', isDefault: true },
    ],
  };
}

function makeTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: 'host-mac-01',
    taskId: 'task-s21-unit',
    projectId: 'proj-01',
    title: 'S-21 无损热切与安全点回切测试',
    workMode: 'worktree',
    status: 'paused_standby',
    lastTurnSeq: 1,
    permissionLevel: 'supervised',
    defaultTriple: {
      harness: 'claude',
      modelId: 'claude-opus-5-5',
      effort: 'high',
    },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s21-handoff',
    baseBranch: 'main',
    worktreePath: '/tmp/wt-s21',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_000_000,
    ...overrides,
  };
}

const SAMPLE_SETTINGS: EffectiveSettings = {
  hostId: 'host-mac-01',
  defaultTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: null,
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: null,
  dndEndHhmm: null,
  dndTimezone: null,
  quotaWarningPct: 80,
  equivalenceGroups: [
    {
      id: 'opus-5.5',
      displayName: 'Opus 5.5 旗舰互通组',
      builtin: true,
      members: [
        { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
        { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
        { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' },
      ],
    },
  ],
};

const SAMPLE_PROJECT: ProjectSummary = {
  projectId: 'proj-01',
  name: 'cc-agent-rs',
  repoPath: '/Users/gordon/workspace/cc-agent-rs',
  githubRepo: 'GOD-OF-PPT/cc-agent-rs',
  defaultBranch: 'main',
  safeCommands: [],
  deployCommand: null,
  maxConcurrent: 3,
  fallbackChain: [{ harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' }],
  createdAtMs: 1_760_000_000_000,
};

const SAMPLE_QUOTAS: QuotaSnapshotDto[] = [
  { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: null, updatedAtMs: Date.now() },
  { harness: 'agy', channelId: 'default', usagePct: 18, health: 'healthy', resetsAtMs: null, updatedAtMs: Date.now() },
  { harness: 'droid', channelId: 'default', usagePct: 70, health: 'healthy', resetsAtMs: null, updatedAtMs: Date.now() },
  { harness: 'codex', channelId: 'default', usagePct: 26, health: 'healthy', resetsAtMs: null, updatedAtMs: Date.now() },
];

describe('S-21 Lossless Handoff Overlay, Divider Card & Safe-Point Switchback (7-State Matrix)', () => {
  afterEach(() => {
    vi.useRealTimers();
    localStorage.clear();
  });

  it('State 1 (Empty): renders EmptyState with Host Doctor action when only 1 CLI is installed', () => {
    const onOpenDoctor = vi.fn();
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExecutorHandoffOverlay
            open
            onClose={vi.fn()}
            task={makeTask()}
            hostAlias="MacBook-Pro-M4"
            doctorReport={makeDoctorReport(['claude'])}
            quotas={SAMPLE_QUOTAS}
            effectiveSettings={SAMPLE_SETTINGS}
            project={SAMPLE_PROJECT}
            isOffline={false}
            isMobile={false}
            onOpenHostDoctor={onOpenDoctor}
            onConfirmSwitch={vi.fn(async () => ({ queuedOffline: false }))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const empty = screen.getByTestId('handoff-empty-state');
    expect(empty.textContent).toContain('当前宿主机仅检测到 1 个可用执行器');
    fireEvent.click(screen.getByRole('button', { name: '打开环境体检' }));
    expect(onOpenDoctor).toHaveBeenCalledTimes(1);
  });

  it('State 2 (Loading 3-tier 150ms/5s), boundary disclosure & State 6 (HANDOFF_ARTIFACT_FAILED rollback)', async () => {
    vi.useFakeTimers();
    let rejectFirst!: (err: unknown) => void;
    const onConfirmSwitch = vi.fn(
      () =>
        new Promise<{ queuedOffline: boolean }>((_resolve, reject) => {
          rejectFirst = reject;
        }),
    );

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExecutorHandoffOverlay
            open
            onClose={vi.fn()}
            task={makeTask()}
            hostAlias="MacBook-Pro-M4"
            doctorReport={makeDoctorReport(['claude', 'agy', 'droid', 'codex'])}
            quotas={SAMPLE_QUOTAS}
            effectiveSettings={SAMPLE_SETTINGS}
            project={SAMPLE_PROJECT}
            isOffline={false}
            isMobile={false}
            onConfirmSwitch={onConfirmSwitch}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Mandatory boundary disclosure copy
    expect(screen.getByTestId('handoff-boundary-disclosure').textContent).toContain(
      '原 CLI 私有内部思维链/缓存不迁移，工作区源码、交接摘要与技能血统 100% 保留',
    );
    // Safe-Point Switchback switch defaults ON
    const sbToggle = screen.getByTestId('handoff-safe-switchback-checkbox');
    expect(sbToggle.getAttribute('aria-checked')).toBe('true');

    fireEvent.click(screen.getByTestId('handoff-confirm-btn'));
    expect(onConfirmSwitch).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('handoff-loading-inline')).toBeNull();

    // 150ms -> inline progress copy
    act(() => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('handoff-loading-inline').textContent).toContain(
      '正在提取权威 /handoff 交接包并校验工作区文件…',
    );

    // > 5s -> dual escape hatch
    act(() => {
      vi.advanceTimersByTime(4_900);
    });
    expect(screen.getByTestId('handoff-loading-stalled')).toBeTruthy();

    // Inject HANDOFF_ARTIFACT_FAILED error -> ErrorBanner with retry CTA
    await act(async () => {
      rejectFirst({
        code: 'HANDOFF_ARTIFACT_FAILED',
        hostId: 'MacBook-Pro-M4',
        harness: 'claude',
        summary: '跨执行器交接包生成失败，已安全保持原执行器会话不变',
        recovery: { kind: 'retry_handoff_switch', label: '重试切换' },
      });
      await Promise.resolve();
    });

    const errBanner = screen.getByTestId('handoff-submit-error-banner');
    expect(errBanner.getAttribute('data-error-code')).toBe('HANDOFF_ARTIFACT_FAILED');
    expect(errBanner.textContent).toContain('跨执行器交接包生成失败，已安全保持原执行器会话不变');
  });

  it('State 5 (Offline-Queued) & State 7 (Guarded pending approval & terminal task)', async () => {
    const pendingTask = makeTask({ pendingApprovalCount: 2 });
    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExecutorHandoffOverlay
            open
            onClose={vi.fn()}
            task={pendingTask}
            hostAlias="MacBook-Pro-M4"
            doctorReport={makeDoctorReport(['claude', 'agy'])}
            quotas={SAMPLE_QUOTAS}
            effectiveSettings={SAMPLE_SETTINGS}
            project={SAMPLE_PROJECT}
            isOffline={false}
            isMobile={false}
            onConfirmSwitch={vi.fn(async () => ({ queuedOffline: false }))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const confirmPending = screen.getByTestId('handoff-confirm-btn') as HTMLButtonElement;
    expect(confirmPending.disabled).toBe(true);
    const pendingReasonId = confirmPending.getAttribute('aria-describedby');
    expect(pendingReasonId).toBeTruthy();
    expect(document.getElementById(pendingReasonId!)?.textContent).toContain(
      '请先处理当前待决权限审批',
    );

    // Terminal task guard
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExecutorHandoffOverlay
            open
            onClose={vi.fn()}
            task={makeTask({ status: 'completed' })}
            hostAlias="MacBook-Pro-M4"
            doctorReport={makeDoctorReport(['claude', 'agy'])}
            quotas={SAMPLE_QUOTAS}
            effectiveSettings={SAMPLE_SETTINGS}
            project={SAMPLE_PROJECT}
            isOffline={false}
            isMobile={false}
            onConfirmSwitch={vi.fn(async () => ({ queuedOffline: false }))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    const confirmTerminal = screen.getByTestId('handoff-confirm-btn') as HTMLButtonElement;
    expect(confirmTerminal.disabled).toBe(true);
    const terminalReasonId = confirmTerminal.getAttribute('aria-describedby');
    expect(terminalReasonId).toBeTruthy();
    expect(document.getElementById(terminalReasonId!)?.textContent).toContain(
      '已完结任务不可切换执行器',
    );

    // Offline queued state
    const onOfflineSwitch = vi.fn(async () => ({ queuedOffline: true }));
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExecutorHandoffOverlay
            open
            onClose={vi.fn()}
            task={makeTask()}
            hostAlias="MacBook-Pro-M4"
            doctorReport={makeDoctorReport(['claude', 'agy'])}
            quotas={SAMPLE_QUOTAS}
            effectiveSettings={SAMPLE_SETTINGS}
            project={SAMPLE_PROJECT}
            isOffline
            isMobile={false}
            onOpenOfflineQueue={vi.fn()}
            onConfirmSwitch={onOfflineSwitch}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    fireEvent.click(screen.getByTestId('handoff-confirm-btn'));
    const queuedNotice = await screen.findByTestId('handoff-offline-queued-notice');
    expect(queuedNotice.textContent).toContain('宿主机离线，切换执行器指令已加密暂存至离线信箱');
  });

  it('State 3 (Ready): HandoffDividerCard renders authoritative/fallback badges, Lineage count, userToggled immunity & readTaskArtifact', async () => {
    const claudeTriple: ExecutorTriple = { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' };
    const agyTriple: ExecutorTriple = { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' };

    // Reducer pairing + userToggled immunity across streaming bursts
    let timeline = createEmptyStreamState();
    timeline = applyLiveEventBatch(
      timeline,
      [
        {
          hostId: 'h1',
          eventSeq: 10,
          projectId: 'p1',
          taskId: 't1',
          sessionId: 's1',
          tsMs: 1000,
          causalityCmdId: null,
          event: {
            kind: 'handoff_prepared',
            from: claudeTriple,
            authoritative_verbatim: true,
            artifact_path: '.agents/task/handoff-1.md',
            preview_markdown: '# Verbatim Preview',
          },
        },
        {
          hostId: 'h1',
          eventSeq: 11,
          projectId: 'p1',
          taskId: 't1',
          sessionId: 's2',
          tsMs: 1001,
          causalityCmdId: null,
          event: {
            kind: 'executor_switched',
            from_session_id: 's1',
            to_session_id: 's2',
            to: agyTriple,
            channel_id: 'default',
            lineage_count: 5,
          },
        },
      ],
      'MacBook-Pro-M4',
    );
    expect(timeline.blocks).toHaveLength(1);
    const divider = timeline.blocks[0]!;
    expect(divider.kind).toBe('handoff_divider');
    if (divider.kind === 'handoff_divider') {
      expect(divider.lineageCount).toBe(5);
      expect(divider.authoritativeVerbatim).toBe(true);
      expect(divider.expanded).toBe(false);
    }

    timeline = toggleHandoffDividerBlock(timeline, divider.id);
    // Subsequent streaming delta NEVER collapses user-expanded divider!
    timeline = applyLiveEventBatch(
      timeline,
      [
        {
          hostId: 'h1',
          eventSeq: 12,
          projectId: 'p1',
          taskId: 't1',
          sessionId: 's2',
          tsMs: 1002,
          causalityCmdId: null,
          event: { kind: 'message_delta', text: 'continuing work...' },
        },
      ],
      'MacBook-Pro-M4',
    );
    const afterStream = timeline.blocks[0]!;
    expect(afterStream.kind === 'handoff_divider' && afterStream.expanded && afterStream.userToggled).toBe(true);

    // Component rendering + on-demand full artifact read
    const readFull = vi.fn(async () => '# Full Authoritative Markdown\nComplete untruncated body.');
    const onToggle = vi.fn();
    render(
      <ThemeProvider>
        <HandoffDividerCard
          blockId="handoff-seq-10"
          from={claudeTriple}
          to={agyTriple}
          channelId="default"
          authoritativeVerbatim
          artifactPath=".agents/task/handoff-1.md"
          previewMarkdown="# Verbatim Preview"
          lineageCount={5}
          expanded
          onToggleExpand={onToggle}
          onReadFullArtifact={readFull}
        />
      </ThemeProvider>,
    );

    expect(screen.getByTestId('handoff-divider-source-badge').textContent).toContain('权威 /handoff 原文交接');
    expect(screen.getByTestId('handoff-divider-lineage').textContent).toContain('已继承 5 项');
    expect(screen.getByTestId('handoff-divider-markdown').textContent).toContain('# Verbatim Preview');

    fireEvent.click(screen.getByTestId('handoff-divider-load-full-btn'));
    await waitFor(() => {
      expect(readFull).toHaveBeenCalledWith('.agents/task/handoff-1.md');
      expect(screen.getByTestId('handoff-divider-markdown').textContent).toContain('Complete untruncated body.');
    });
  });

  it('State 4 (Optimistic/Streaming): TaskWorkspaceHeader renders pending switchback pill & dispatches non-interrupting CancelSafeSwitchback', async () => {
    const onCancelSb = vi.fn(async () => ({ queuedOffline: false }));
    const taskPendingSb = makeTask({
      status: 'running',
      defaultTriple: { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' },
      safeSwitchback: {
        preferredTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
        preferredChannelId: 'default',
        pendingSafePoint: true,
      },
    });

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={taskPendingSb}
            hostAlias="MacBook-Pro-M4"
            doctorReport={makeDoctorReport(['claude', 'agy'])}
            quotas={SAMPLE_QUOTAS}
            effectiveSettings={SAMPLE_SETTINGS}
            project={SAMPLE_PROJECT}
            cancelling={false}
            cancelError={null}
            onCancelTask={vi.fn()}
            onRetryCancelTask={vi.fn()}
            isTurnRunning
            onSwitchExecutor={vi.fn(async () => ({ queuedOffline: false }))}
            onCancelSafeSwitchback={onCancelSb}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const pill = screen.getByTestId('task-header-safe-switchback-pill');
    expect(pill.getAttribute('data-pending-safe-point')).toBe('true');
    expect(pill.textContent).toContain('首选 Claude Code 额度已恢复 · 将在本轮落定后自动切回');

    fireEvent.click(screen.getByTestId('cancel-safe-switchback-btn'));
    await waitFor(() => {
      expect(onCancelSb).toHaveBeenCalledTimes(1);
    });
  });

  it('Composer `/handoff` slash command opens handoff switcher while preserving surrounding draft text', async () => {
    const bridge = createFixtureBridge();
    const onOpenHandoff = vi.fn();
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={{
                hostId: 'host-mac-studio-01',
                alias: 'MacBook-Pro-M4',
                osKind: 'macos',
                online: true,
                rttMs: 1,
                routeTier: 'tier0_ipc',
                lastEventSeq: 1,
                authorizedDeviceCount: 1,
              }}
              snapshot={null}
              taskId="task-s21-slash"
              task={makeTask({ taskId: 'task-s21-slash' })}
              onOpenHandoffSwitcher={onOpenHandoff}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, {
      target: { value: '/handoff', selectionStart: 8 },
    });
    const handoffOpt = await screen.findByTestId('slash-option-handoff');
    fireEvent.click(handoffOpt);
    expect(onOpenHandoff).toHaveBeenCalledTimes(1);
    expect(textarea.value).toBe('');
  });
});
