import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type {
  EffectiveSettings,
  HarnessChannelDescriptor,
  HarnessModelDescriptor,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  ProjectSummary,
  QuotaSnapshotDto,
  TaskDetail,
} from '../../../bridge/generated';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  SidebarQuotaHealthBar,
  cloneBuiltinEquivalenceGroups,
  cloneDefaultProjectFallbackChain,
  resolveQuotaRecoveryTarget,
} from '../index';
import { HostDoctorSettingsOverlay } from '../../settings';
import { ProjectSettingsOverlay } from '../../projects';
import { EngineeringStreamView, createStreamHostCache } from '../../stream';

const SAMPLE_HOST: HostSummary = {
  hostId: 'host-mac-studio-01',
  alias: 'MacBook-Pro-M4',
  osKind: 'macos',
  online: true,
  rttMs: 1,
  routeTier: 'tier0_ipc',
  lastEventSeq: 60,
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
    supportsStr0mLan: true,
  },
  relayReachable: true,
  offlineQueuedCount: 0,
  offlineUsedBytes: 0,
  offlineQuotaBytes: 8 * 1024 * 1024,
  lastEventSeq: 60,
  statusError: null,
};

const SAMPLE_SETTINGS: EffectiveSettings = {
  hostId: SAMPLE_HOST.hostId,
  defaultTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: 'wss://relay.cc-agent.local/ws/e2ee',
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: null,
  dndEndHhmm: null,
  dndTimezone: null,
  equivalenceGroups: cloneBuiltinEquivalenceGroups(),
  quotaWarningPct: 80,
};

const SAMPLE_PROJECT: ProjectSummary = {
  projectId: 'proj-001',
  name: 'cc-agent-rs',
  repoPath: '/Users/gordon/workspace/cc-agent-rs',
  githubRepo: 'GOD-OF-PPT/cc-agent-rs',
  defaultBranch: 'main',
  safeCommands: ['cargo test'],
  deployCommand: null,
  maxConcurrent: 3,
  fallbackChain: cloneDefaultProjectFallbackChain(),
  createdAtMs: 1_760_000_000_000,
};

const ALL_MODELS: HarnessModelDescriptor[] = [
  {
    harness: 'claude',
    canonicalId: 'claude-opus-5-5',
    displayName: 'Claude Opus 5.5',
    aliases: ['claude-opus-5'],
    supportedEfforts: ['low', 'medium', 'high', 'max'],
    supportsImages: true,
  },
  {
    harness: 'droid',
    canonicalId: 'claude-opus-5-5',
    displayName: 'Factory Droid Opus 5.5',
    aliases: ['claude-opus'],
    supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
    supportsImages: true,
  },
  {
    harness: 'agy',
    canonicalId: 'claude-opus-5-5-high',
    displayName: 'Antigravity Opus 5.5 High',
    aliases: ['claude-opus-5'],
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
];

function makeDoctorReport(opts?: {
  channels?: HarnessChannelDescriptor[];
  unreadyHarnesses?: readonly string[];
}): HostDoctorReport {
  const unready = new Set(opts?.unreadyHarnesses ?? []);
  return {
    hostId: SAMPLE_HOST.hostId,
    serviceActive: true,
    checkedAtMs: 1_760_000_000_000,
    discoveredModels: ALL_MODELS,
    channels: opts?.channels ?? [
      { harness: 'claude', channelId: 'default', displayName: '默认订阅', isDefault: true },
      { harness: 'droid', channelId: 'default', displayName: '默认订阅', isDefault: true },
      { harness: 'agy', channelId: 'default', displayName: '默认订阅', isDefault: true },
      { harness: 'codex', channelId: 'default', displayName: '默认订阅', isDefault: true },
    ],
    toolsJson: JSON.stringify(
      (['claude', 'droid', 'agy', 'codex'] as const).map((tool) => ({
        tool,
        installed: true,
        binaryPath: `/usr/local/bin/${tool}`,
        version: '2.0.0',
        authState: unready.has(tool) ? 'auth_required' : 'ready',
        installHint: null,
        authHint: unready.has(tool) ? `${tool} login` : null,
      })),
    ),
  };
}

function makeTask(overrides?: Partial<TaskDetail>): TaskDetail {
  return {
    hostId: SAMPLE_HOST.hostId,
    taskId: 'task-s20-main',
    projectId: SAMPLE_PROJECT.projectId,
    title: '验证 S-20 等价模型组与额度守卫',
    workMode: 'worktree',
    status: 'paused_standby',
    lastTurnSeq: 1,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s20-quota-guard',
    baseBranch: 'main',
    worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-001/task-s20-main',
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

describe('S-20 Quota Health Bar, Shared Quota Guard & 3-Tier Deterministic Resolution', () => {
  it('renders Empty -> Healthy -> Warning (Shared Quota Guard) -> Reset Recovery -> Exhausted countdown + offline stamp', () => {
    const now = Date.now();
    const onOpenQuotaSettings = vi.fn();

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <SidebarQuotaHealthBar
            quotas={[]}
            effectiveSettings={SAMPLE_SETTINGS}
            onOpenQuotaSettings={onOpenQuotaSettings}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // State 1: Empty placeholder -> clicking opens overlay with exact EmptyState copy
    expect(screen.getByTestId('sidebar-quota-empty-bar')).toBeTruthy();
    fireEvent.click(screen.getByTestId('sidebar-quota-bar'));
    expect(screen.getByTestId('quota-detail-empty').textContent).toContain(
      '暂未采集到订阅额度数据，发起对话或运行环境体检后自动更新',
    );
    fireEvent.keyDown(window, { key: 'Escape' });

    // State 3: Ready (< 80% Healthy)
    const healthyQuotas: QuotaSnapshotDto[] = [
      {
        harness: 'claude',
        channelId: 'default',
        usagePct: 42,
        health: 'healthy',
        resetsAtMs: null,
        updatedAtMs: now,
      },
    ];
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <SidebarQuotaHealthBar
            quotas={healthyQuotas}
            effectiveSettings={SAMPLE_SETTINGS}
            onOpenQuotaSettings={onOpenQuotaSettings}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('sidebar-quota-dot').getAttribute('data-health')).toBe('healthy');
    expect(screen.getByTestId('sidebar-quota-pct').textContent).toBe('42%');
    expect(screen.queryByTestId('sidebar-quota-shared-guard-badge')).toBeNull();

    // State 4: Warning (>= 80%) activates Shared Quota Guard
    const warningQuotas: QuotaSnapshotDto[] = [
      {
        harness: 'claude',
        channelId: 'default',
        usagePct: 84,
        health: 'warning',
        resetsAtMs: now + 900_000,
        updatedAtMs: now,
      },
      {
        harness: 'agy',
        channelId: 'default',
        usagePct: 18,
        health: 'healthy',
        resetsAtMs: null,
        updatedAtMs: now,
      },
    ];
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <SidebarQuotaHealthBar
            quotas={warningQuotas}
            effectiveSettings={SAMPLE_SETTINGS}
            onOpenQuotaSettings={onOpenQuotaSettings}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('sidebar-quota-dot').getAttribute('data-health')).toBe('warning');
    expect(screen.getByTestId('sidebar-quota-pct').textContent).toBe('84%');
    expect(screen.getByTestId('sidebar-quota-shared-guard-badge').textContent).toContain(
      '共享额度保护已开启',
    );
    fireEvent.click(screen.getByTestId('sidebar-quota-bar'));
    expect(screen.getByTestId('quota-shared-guard-banner').textContent).toContain(
      '共享额度保护已激活',
    );
    expect(screen.getByTestId('quota-detail-row-claude-default')).toBeTruthy();
    expect(screen.getByTestId('quota-detail-row-agy-default')).toBeTruthy();

    // Race rule §4.2 row 2: reset back to 10% immediately clears Shared Quota Guard without restart
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <SidebarQuotaHealthBar
            quotas={[
              {
                harness: 'claude',
                channelId: 'default',
                usagePct: 10,
                health: 'healthy',
                resetsAtMs: null,
                updatedAtMs: now + 5_000,
              },
            ]}
            effectiveSettings={SAMPLE_SETTINGS}
            onOpenQuotaSettings={onOpenQuotaSettings}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('sidebar-quota-dot').getAttribute('data-health')).toBe('healthy');
    expect(screen.queryByTestId('sidebar-quota-shared-guard-badge')).toBeNull();
    expect(screen.queryByTestId('quota-shared-guard-banner')).toBeNull();

    // State 6: Exhausted 100% + offline sync stamp + countdown
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <SidebarQuotaHealthBar
            quotas={[
              {
                harness: 'claude',
                channelId: 'default',
                usagePct: 100,
                health: 'exhausted',
                resetsAtMs: now + 1_120_000,
                updatedAtMs: now,
              },
            ]}
            effectiveSettings={SAMPLE_SETTINGS}
            isOffline
            onOpenQuotaSettings={onOpenQuotaSettings}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('sidebar-quota-dot').getAttribute('data-health')).toBe('exhausted');
    expect(screen.getByTestId('sidebar-quota-reset-countdown')).toBeTruthy();
    expect(screen.getByTestId('quota-detail-offline-stamp').textContent).toContain('宿主机离线');
  });

  it('resolves recovery targets strictly across Tier 1 -> Tier 2 -> Tier 3 -> Tier 4', () => {
    const now = 1_760_000_000_000;
    const currentTriple = {
      harness: 'claude' as const,
      modelId: 'claude-opus-5-5',
      effort: 'high' as const,
    };

    // Tier 1: Healthy standby channel on same Harness beats Equivalence Group
    const tier1 = resolveQuotaRecoveryTarget({
      currentTriple,
      currentChannelId: 'default',
      trigger: 'rate_limit_exhausted',
      doctorReport: makeDoctorReport({
        channels: [
          { harness: 'claude', channelId: 'default', displayName: '默认订阅', isDefault: true },
          { harness: 'claude', channelId: 'sub-b', displayName: '备用订阅', isDefault: false },
          { harness: 'agy', channelId: 'default', displayName: '默认订阅', isDefault: true },
        ],
      }),
      quotas: [
        { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 600_000, updatedAtMs: now },
        { harness: 'claude', channelId: 'sub-b', usagePct: 22, health: 'healthy', resetsAtMs: null, updatedAtMs: now },
        { harness: 'agy', channelId: 'default', usagePct: 10, health: 'healthy', resetsAtMs: null, updatedAtMs: now },
      ],
      effectiveSettings: SAMPLE_SETTINGS,
      projectFallbackChain: SAMPLE_PROJECT.fallbackChain,
      nowMs: now,
    });
    expect(tier1).toMatchObject({
      kind: 'switch_target',
      tier: { kind: 'standby_channel' },
      target: { harness: 'claude', modelId: 'claude-opus-5-5' },
      channelId: 'sub-b',
    });

    // Tier 2: Same `opus-5.5` Equivalence Group picks healthiest ready Harness (`agy` 18% beats `droid` 64%)
    const tier2 = resolveQuotaRecoveryTarget({
      currentTriple,
      currentChannelId: 'default',
      trigger: 'rate_limit_exhausted',
      doctorReport: makeDoctorReport(),
      quotas: [
        { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 900_000, updatedAtMs: now },
        { harness: 'droid', channelId: 'default', usagePct: 64, health: 'healthy', resetsAtMs: null, updatedAtMs: now },
        { harness: 'agy', channelId: 'default', usagePct: 18, health: 'healthy', resetsAtMs: null, updatedAtMs: now },
      ],
      effectiveSettings: SAMPLE_SETTINGS,
      projectFallbackChain: SAMPLE_PROJECT.fallbackChain,
      nowMs: now,
    });
    expect(tier2).toMatchObject({
      kind: 'switch_target',
      tier: { kind: 'equivalence_group', groupId: 'opus-5.5' },
      target: { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' },
      channelId: 'default',
    });

    // Tier 3: All Equivalence Group members exhausted -> falls back to Project Fallback Chain in order (clamping Codex max -> xhigh)
    const tier3 = resolveQuotaRecoveryTarget({
      currentTriple,
      currentChannelId: 'default',
      trigger: 'rate_limit_exhausted',
      doctorReport: makeDoctorReport(),
      quotas: [
        { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 900_000, updatedAtMs: now },
        { harness: 'droid', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 1_200_000, updatedAtMs: now },
        { harness: 'agy', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 800_000, updatedAtMs: now },
        { harness: 'codex', channelId: 'default', usagePct: 30, health: 'healthy', resetsAtMs: null, updatedAtMs: now },
      ],
      effectiveSettings: SAMPLE_SETTINGS,
      projectFallbackChain: [
        { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'max' },
        { harness: 'agy', modelId: 'gemini-4-carbon', effort: 'high' },
      ],
      nowMs: now,
    });
    expect(tier3).toMatchObject({
      kind: 'switch_target',
      tier: { kind: 'project_fallback_chain', stepIndex: 0 },
      target: { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' },
    });

    // Tier 4: All exhausted -> returns earliest future `resetsAtMs`
    const tier4 = resolveQuotaRecoveryTarget({
      currentTriple,
      currentChannelId: 'default',
      trigger: 'rate_limit_exhausted',
      doctorReport: makeDoctorReport(),
      quotas: [
        { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 900_000, updatedAtMs: now },
        { harness: 'droid', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 1_200_000, updatedAtMs: now },
        { harness: 'agy', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 600_000, updatedAtMs: now },
        { harness: 'codex', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 1_500_000, updatedAtMs: now },
      ],
      effectiveSettings: SAMPLE_SETTINGS,
      projectFallbackChain: SAMPLE_PROJECT.fallbackChain,
      nowMs: now,
    });
    expect(tier4).toEqual({
      kind: 'all_exhausted',
      earliestResetAtMs: now + 600_000,
    });
  });

  it('edits Equivalence Groups & warning threshold in HostDoctorSettingsOverlay with 200ms validation & Arm-to-Confirm delete', async () => {
    vi.useFakeTimers();
    const onSave = vi.fn().mockResolvedValue({ queuedOffline: false });

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={vi.fn()}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            doctorReport={makeDoctorReport()}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={SAMPLE_SETTINGS}
            settingsLoading={false}
            settingsLoadError={null}
            initialTab="settings"
            onRunDoctor={vi.fn().mockResolvedValue(undefined)}
            onSaveHostSettings={onSave}
            onOpenOfflineQueue={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('settings-eq-card-opus-5.5')).toBeTruthy();
    expect(screen.getByTestId('settings-eq-reset-opus-btn')).toBeTruthy();

    // Invalid warning threshold (`30`) rejected after 200ms debounce
    fireEvent.change(screen.getByTestId('settings-quota-warning-pct-input'), {
      target: { value: '30' },
    });
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect((screen.getByTestId('settings-save-btn') as HTMLButtonElement).disabled).toBe(true);

    // Fix threshold to 75% and add a custom Equivalence Group
    fireEvent.change(screen.getByTestId('settings-quota-warning-pct-input'), {
      target: { value: '75' },
    });
    fireEvent.click(screen.getByTestId('settings-eq-add-group-btn'));
    expect(screen.getByTestId('settings-eq-card-custom-group-1')).toBeTruthy();

    // Duplicate ID check triggers exact S-20 §二 State 7 copy
    fireEvent.change(screen.getByTestId('settings-eq-id-input-1'), {
      target: { value: 'opus-5.5' },
    });
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect(screen.getByTestId('settings-eq-validation-error').textContent).toContain(
      '等价组至少需要 2 个不同执行器成员，且组标识不可重复',
    );
    expect((screen.getByTestId('settings-save-btn') as HTMLButtonElement).disabled).toBe(true);

    // Restore valid unique custom group ID & save
    fireEvent.change(screen.getByTestId('settings-eq-id-input-1'), {
      target: { value: 'sonnet-fast' },
    });
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect((screen.getByTestId('settings-save-btn') as HTMLButtonElement).disabled).toBe(false);

    await act(async () => {
      fireEvent.click(screen.getByTestId('settings-save-btn'));
      await Promise.resolve();
    });
    expect(onSave).toHaveBeenCalledTimes(1);
    const savedPatch = JSON.parse(onSave.mock.calls[0]?.[0] as string) as {
      quotaWarningPct: number;
      equivalenceGroups: unknown[];
    };
    expect(savedPatch).toMatchObject({
      quotaWarningPct: 75,
    });
    expect(savedPatch.equivalenceGroups).toHaveLength(2);

    // Controlled `<Button armToConfirm />` delete on custom group: 1st click arms (3s timer & Escape-isolated), 2nd click deletes
    const deleteBtn = screen.getByTestId('settings-eq-delete-sonnet-fast');
    fireEvent.click(deleteBtn);
    expect(deleteBtn.getAttribute('data-armed')).toBe('true');
    expect(deleteBtn.textContent).toContain('再次点击确认删除');
    // Esc while armed disarms WITHOUT closing the overlay (`CS-06` / `CS-07`)
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(deleteBtn.getAttribute('data-armed')).toBeNull();
    expect(screen.getByTestId('settings-eq-card-sonnet-fast')).toBeTruthy();
    // Arm again and confirm deletion
    fireEvent.click(deleteBtn);
    expect(deleteBtn.getAttribute('data-armed')).toBe('true');
    fireEvent.click(deleteBtn);
    expect(screen.queryByTestId('settings-eq-card-sonnet-fast')).toBeNull();
  });

  it('guards against setting uninstalled executors as the sole target on edit without locking out single-CLI hosts (S-20 State 7)', () => {
    vi.useFakeTimers();
    const claudeOnlyDoctor: HostDoctorReport = {
      hostId: SAMPLE_HOST.hostId,
      serviceActive: true,
      checkedAtMs: 1_760_000_000_000,
      discoveredModels: ALL_MODELS,
      channels: [],
      toolsJson: JSON.stringify([
        { tool: 'claude', installed: true, binaryPath: '/usr/local/bin/claude', version: '2.0', authState: 'ready', installHint: null, authHint: null },
        { tool: 'droid', installed: false, binaryPath: null, version: null, authState: 'auth_required', installHint: 'install droid', authHint: null },
        { tool: 'codex', installed: false, binaryPath: null, version: null, authState: 'auth_required', installHint: 'install codex', authHint: null },
        { tool: 'agy', installed: false, binaryPath: null, version: null, authState: 'auth_required', installHint: 'install agy', authHint: null },
      ]),
    };

    // 1. Claude-only host: untouched default fallbackChain `[codex, agy]` MUST NOT block editing `defaultBranch`
    const { unmount } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <ProjectSettingsOverlay
            open
            onClose={vi.fn()}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            effectiveSettings={SAMPLE_SETTINGS}
            doctorReport={claudeOnlyDoctor}
            project={SAMPLE_PROJECT}
            onSaveProjectSettings={vi.fn().mockResolvedValue({ queuedOffline: false })}
            onOpenOfflineQueue={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.queryByTestId('project-fallback-validation-error')).toBeNull();
    fireEvent.change(screen.getByTestId('project-settings-branch-input'), {
      target: { value: 'release/v1' },
    });
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect((screen.getByTestId('project-settings-save-btn') as HTMLButtonElement).disabled).toBe(
      false,
    );

    // Actively editing fallbackChain to leave ONLY uninstalled targets MUST block saving after 200ms
    fireEvent.click(screen.getByTestId('project-fallback-remove-1'));
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect(screen.getByTestId('project-fallback-validation-error').textContent).toContain(
      '不可将未安装的执行器设为唯一降级目标',
    );
    expect((screen.getByTestId('project-settings-save-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );
    unmount();

    // 2. Codex-only host: untouched built-in `opus-5.5` MUST NOT block saving `relayUrl`,
    //    while switching default Harness to uninstalled `droid` MUST block with exact uninstalled disabledReason!
    const codexOnlyDoctor: HostDoctorReport = {
      ...claudeOnlyDoctor,
      toolsJson: JSON.stringify([
        { tool: 'claude', installed: false, binaryPath: null, version: null, authState: 'auth_required', installHint: 'install claude', authHint: null },
        { tool: 'droid', installed: false, binaryPath: null, version: null, authState: 'auth_required', installHint: 'install droid', authHint: null },
        { tool: 'codex', installed: true, binaryPath: '/usr/local/bin/codex', version: '0.171', authState: 'ready', installHint: null, authHint: null },
        { tool: 'agy', installed: false, binaryPath: null, version: null, authState: 'auth_required', installHint: 'install agy', authHint: null },
      ]),
    };

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={vi.fn()}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            doctorReport={codexOnlyDoctor}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={{
              ...SAMPLE_SETTINGS,
              defaultTriple: { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' },
            }}
            settingsLoading={false}
            settingsLoadError={null}
            initialTab="settings"
            onRunDoctor={vi.fn().mockResolvedValue(undefined)}
            onSaveHostSettings={vi.fn().mockResolvedValue({ queuedOffline: false })}
            onOpenOfflineQueue={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.change(screen.getByTestId('settings-relay-url-input'), {
      target: { value: 'wss://relay.codex-only.example/ws/e2ee' },
    });
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect(screen.queryByTestId('settings-eq-validation-error')).toBeNull();
    expect((screen.getByTestId('settings-save-btn') as HTMLButtonElement).disabled).toBe(false);

    // Switching default Harness to uninstalled `droid` surfaces the real uninstalled disabledReason (NOT "默认模型 ID 不能为空")
    fireEvent.click(screen.getByTestId('settings-harness-droid'));
    act(() => {
      vi.advanceTimersByTime(220);
    });
    const saveBtn = screen.getByTestId('settings-save-btn') as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    const describedById = saveBtn.getAttribute('aria-describedby');
    expect(describedById).toBeTruthy();
    const reasonEl = document.getElementById(describedById!);
    expect(reasonEl?.textContent).toContain('不可将未安装的执行器设为默认唯一目标');
    expect(reasonEl?.textContent).not.toContain('默认模型 ID 不能为空');
  });

  it('edits Project Fallback Chain independently in ProjectSettingsOverlay with reorder, Codex clamp & duplicate guard', async () => {
    vi.useFakeTimers();
    const onSave = vi.fn().mockResolvedValue({ queuedOffline: false });

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <ProjectSettingsOverlay
            open
            onClose={vi.fn()}
            host={SAMPLE_HOST}
            snapshot={SAMPLE_SNAPSHOT}
            effectiveSettings={SAMPLE_SETTINGS}
            project={SAMPLE_PROJECT}
            onSaveProjectSettings={onSave}
            onOpenOfflineQueue={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('project-fallback-chain-section')).toBeTruthy();
    expect(screen.getByTestId('project-fallback-step-0').textContent).toContain('gpt-6.2-sol');
    expect(screen.getByTestId('project-fallback-step-1').textContent).toContain('gemini-4-carbon');

    // Reorder: move step 1 up to step 0
    fireEvent.click(screen.getByTestId('project-fallback-up-1'));
    expect(screen.getByTestId('project-fallback-step-0').textContent).toContain('gemini-4-carbon');

    // Adding a duplicate step triggers 200ms inline validation error & blocks save
    fireEvent.click(screen.getByTestId('project-fallback-new-harness-codex'));
    fireEvent.change(screen.getByTestId('project-fallback-model-input'), {
      target: { value: 'gpt-6.2-sol' },
    });
    fireEvent.click(screen.getByTestId('project-fallback-new-effort-xhigh'));
    fireEvent.click(screen.getByTestId('project-fallback-add-btn'));
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect(screen.getByTestId('project-fallback-validation-error').textContent).toContain('不可包含重复');
    expect((screen.getByTestId('project-settings-save-btn') as HTMLButtonElement).disabled).toBe(
      true,
    );

    // Remove the duplicate and save valid reordered fallback chain
    fireEvent.click(screen.getByTestId('project-fallback-remove-2'));
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect((screen.getByTestId('project-settings-save-btn') as HTMLButtonElement).disabled).toBe(
      false,
    );

    await act(async () => {
      fireEvent.click(screen.getByTestId('project-settings-save-btn'));
      await Promise.resolve();
    });
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onSave.mock.calls[0]?.[0]).toBe(SAMPLE_PROJECT.projectId);
    expect(onSave.mock.calls[0]?.[1].fallback_chain).toEqual([
      { harness: 'agy', modelId: 'gemini-4-carbon', effort: 'high' },
      { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' },
    ]);
  });

  it('handles TransientNetwork zero-switch retry, RATE_LIMIT_EXHAUSTED 3-tier switch preserving draft, and sibling banner collapse', async () => {
    const bridge = createFixtureBridge();
    const win = window as unknown as {
      __CC_PAIRING_FIXTURE__: {
        seedPairedState: () => void;
        setQuotaSnapshots: (q: QuotaSnapshotDto[]) => void;
      };
      __CC_STREAM_FIXTURE__: {
        triggerTransientNetworkRetry: (opts?: {
          taskId?: string;
          recoverAfterRetry?: boolean;
        }) => void;
        triggerRateLimitExhausted: (
          harness: 'claude',
          opts?: { taskId?: string; resetsInMs?: number },
        ) => void;
      };
    };
    win.__CC_PAIRING_FIXTURE__.seedPairedState();

    const cache = createStreamHostCache();
    const task = makeTask();
    const sendCmdSpy = vi.spyOn(bridge, 'sendCommand');
    const now = Date.now();
    const quotasTier2: QuotaSnapshotDto[] = [
      { harness: 'claude', channelId: 'default', usagePct: 100, health: 'exhausted', resetsAtMs: now + 1_120_000, updatedAtMs: now },
      { harness: 'droid', channelId: 'default', usagePct: 70, health: 'healthy', resetsAtMs: null, updatedAtMs: now },
      { harness: 'agy', channelId: 'default', usagePct: 18, health: 'healthy', resetsAtMs: null, updatedAtMs: now },
    ];

    render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={SAMPLE_HOST}
              snapshot={SAMPLE_SNAPSHOT}
              taskId={task.taskId}
              task={task}
              hostCache={cache}
              quotas={quotasTier2}
              doctorReport={makeDoctorReport()}
              effectiveSettings={SAMPLE_SETTINGS}
              project={SAMPLE_PROJECT}
              onOpenQuotaSettings={vi.fn()}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // 1. False rate-limit 0% mis-switch: TransientNetwork retry renders calm inline notice & 0 error banner
    act(() => {
      win.__CC_STREAM_FIXTURE__.triggerTransientNetworkRetry({
        taskId: task.taskId,
        recoverAfterRetry: false,
      });
    });
    expect(screen.getByTestId('stream-transient-retry-notice').textContent).toContain(
      '网络瞬时波动，正在原位退避重试（第 1/2 次）…',
    );
    expect(screen.queryByTestId('stream-turn-error-banner')).toBeNull();
    expect(sendCmdSpy).not.toHaveBeenCalled();

    // Put an unsent Composer draft in place to prove CS-07 draft preservation across rate-limit switch
    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '切换后千万别丢我的未发补充说明' } });

    // 2. Genuine RATE_LIMIT_EXHAUSTED -> recommends Tier 2 Antigravity in opus-5.5
    act(() => {
      win.__CC_STREAM_FIXTURE__.triggerRateLimitExhausted('claude', {
        taskId: task.taskId,
        resetsInMs: 1_120_000,
      });
    });

    const banner = await screen.findByTestId('stream-turn-error-banner');
    expect(banner.getAttribute('data-error-code')).toBe('RATE_LIMIT_EXHAUSTED');
    expect(banner.textContent).toContain('当前执行器订阅配额已耗尽，任务已安全挂起');
    const switchBtn = screen.getByTestId('quota-switch-recommended-btn');
    expect(switchBtn.getAttribute('data-resolution-tier')).toBe('equivalence_group');
    expect(switchBtn.textContent).toContain('一键切换同等价组执行器 · Antigravity');

    // Click switch CTA -> sends switch_executor & preserves Composer draft 100%
    // Seed matching task in fixture bridge first so switch_executor emits executor_switched
    await bridge.sendCommand(SAMPLE_HOST.hostId, {
      type: 'register_project',
      repo_path: '/Users/gordon/workspace/cc-agent-rs',
      name: 'cc-agent-rs',
      default_branch: 'main',
      init_if_missing: false,
    });
    // Directly verify clicking CTA invokes `switch_executor` with exact Antigravity triple
    sendCmdSpy.mockClear();
    sendCmdSpy.mockResolvedValueOnce({ clientCmdId: 'cmd-switch-s20', queuedOffline: false });
    fireEvent.click(switchBtn);
    await waitFor(() => expect(sendCmdSpy).toHaveBeenCalledTimes(1));
    // S-21 (GAS-02): cross-harness RATE_LIMIT_EXHAUSTED recovery CTA arms Safe-Point Switchback
    expect(sendCmdSpy.mock.calls[0]?.[1]).toEqual({
      type: 'switch_executor',
      task_id: task.taskId,
      target: { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' },
      channel_id: 'default',
      enable_safe_switchback: true,
    });
    expect(textarea.value).toBe('切换后千万别丢我的未发补充说明');

    // Verify in-banner [查看额度明细] opens QuotaDetailOverlay directly from the banner (`S-20` §4.1)
    fireEvent.click(screen.getByTestId('banner-open-quota-detail-btn'));
    expect(screen.getByTestId('quota-detail-overlay')).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });
  });
});
