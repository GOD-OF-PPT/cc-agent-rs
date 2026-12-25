import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  AppError,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  SecurityPostureReport,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  HostDoctorSettingsOverlay,
  SecurityPostureSection,
} from '..';

const HOST: HostSummary = {
  hostId: 'host-mac-s33',
  alias: 'MacBook-Pro-M4',
  osKind: 'macos',
  online: true,
  rttMs: 1,
  routeTier: 'tier0_ipc',
  lastEventSeq: 120,
  authorizedDeviceCount: 2,
};

const READY_SNAPSHOT: HostConnectionSnapshot = {
  hostId: 'host-mac-s33',
  hostAlias: 'MacBook-Pro-M4',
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
  lastEventSeq: 120,
  statusError: null,
};

const OFFLINE_SNAPSHOT: HostConnectionSnapshot = {
  ...READY_SNAPSHOT,
  phase: 'offline',
  routeTier: 'offline',
  rttUs: null,
};

const INCOMPATIBLE_SNAPSHOT: HostConnectionSnapshot = {
  ...READY_SNAPSHOT,
  phase: 'incompatible_major',
  capabilities: {
    ...READY_SNAPSHOT.capabilities,
    protocolMajor: 3,
  },
};

function makeReport(tight: boolean, active = 2, revoked = 1): SecurityPostureReport {
  return {
    hostId: 'host-mac-s33',
    checkedAtMs: 1_760_000_100_000,
    passedCount: tight ? 6 : 5,
    totalCount: 6,
    dataDirPath: '/Users/gordon/.cc-agent-rs',
    dataDirPermissionsTight: tight,
    activeDeviceCount: active,
    revokedDeviceCount: revoked,
    checks: [
      {
        id: 'layer0_command_guard',
        title: '第 0 层高危命令护栏',
        status: 'pass',
        detail: '30+ 条宿主机硬护栏规则强制生效，不可关闭',
        remediationCmd: null,
      },
      {
        id: 'secret_redactor_engine',
        title: '敏感凭据脱敏引擎',
        status: 'pass',
        detail: 'SecretRedactor 自检通过',
        remediationCmd: null,
      },
      {
        id: 'data_dir_permissions',
        title: '本地数据目录与密钥文件权限',
        status: tight ? 'pass' : 'warn',
        detail: tight
          ? '本地数据目录与密钥/数据库文件已锁定为用户独占（0700 / 0600）'
          : '目录权限过宽（当前 0755），建议一键收紧为 0700/0600 用户独占',
        remediationCmd: tight
          ? null
          : 'chmod 700 "/Users/gordon/.cc-agent-rs" && chmod 600 "/Users/gordon/.cc-agent-rs"/*',
      },
      {
        id: 'e2ee_zero_knowledge_relay',
        title: 'E2EE 零知识中继验证态',
        status: 'pass',
        detail: 'ChaCha20-Poly1305 与 36B AAD 校验通过',
        remediationCmd: null,
      },
      {
        id: 'authorized_devices_audit',
        title: '已授权与已吊销设备审计',
        status: 'pass',
        detail: `当前活跃授权设备 ${active} 台 · 历史已吊销设备 ${revoked} 台`,
        remediationCmd: null,
      },
      {
        id: 'rmcp_and_worktree_isolation',
        title: 'rmcp 任务作用域与 Worktree 路径隔离守卫',
        status: 'pass',
        detail: '路径穿越与符号链接逃逸守卫均已生效',
        remediationCmd: null,
      },
    ],
  };
}

const SAMPLE_DOCTOR: HostDoctorReport = {
  hostId: 'host-mac-s33',
  serviceActive: true,
  toolsJson: '[]',
  checkedAtMs: 1_760_000_000_000,
  discoveredModels: [],
  channels: [],
};

const SAMPLE_SETTINGS: EffectiveSettings = {
  hostId: 'host-mac-s33',
  defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: 'wss://relay.cc-agent.local/ws/e2ee',
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: '23:00',
  dndEndHhmm: '08:00',
  dndTimezone: 'Asia/Shanghai',
  equivalenceGroups: [],
  quotaWarningPct: 80,
};

describe('S-33 SecurityPostureSection 7-state matrix & HostDoctorSettingsOverlay integration', () => {
  beforeEach(() => {
    vi.useRealTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('State 1 (Empty) & State 2 (Loading Skeleton) render canonical guidance and trigger initial audit', async () => {
    const onRunAudit = vi.fn(async () => makeReport(true));
    const { rerender } = render(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={READY_SNAPSHOT}
          report={null}
          loading={true}
          error={null}
          onRunAudit={onRunAudit}
          onTightenPermissions={vi.fn(async () => undefined)}
        />
      </ThemeProvider>,
    );
    expect(screen.getByTestId('security-loading-skeleton')).toBeTruthy();

    rerender(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={READY_SNAPSHOT}
          report={null}
          loading={false}
          error={null}
          onRunAudit={onRunAudit}
          onTightenPermissions={vi.fn(async () => undefined)}
        />
      </ThemeProvider>,
    );
    expect(screen.getByTestId('security-empty-state')).toBeTruthy();
    expect(screen.getByText(/点击立即核验宿主机安全护栏/)).toBeTruthy();

    fireEvent.click(screen.getByTestId('security-run-initial-btn'));
    await waitFor(() => expect(onRunAudit).toHaveBeenCalledTimes(1));
  });

  it('State 2 (3-stage delay envelope): 0-150ms silent -> 150ms-5s inline -> >5s stalled escape hatch', async () => {
    vi.useFakeTimers();
    const resolvers: Array<() => void> = [];
    const onRunAudit = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolvers.push(resolve);
        }),
    );

    render(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={READY_SNAPSHOT}
          report={makeReport(false)}
          loading={false}
          error={null}
          onRunAudit={onRunAudit}
          onTightenPermissions={vi.fn(async () => undefined)}
        />
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('security-rerun-btn'));
    // 0-150ms: silent lock, no phase banner
    expect(screen.queryByTestId('security-inline-phase')).toBeNull();
    expect(screen.queryByTestId('security-stalled-escape')).toBeNull();

    // > 150ms: inline phase text appears
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(screen.getByTestId('security-inline-phase').textContent).toContain(
      '正在核验宿主机安全基线与文件权限…',
    );

    // > 5,000ms: stalled escape hatch appears
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('security-stalled-escape')).toBeTruthy();
    expect(screen.getByTestId('security-cancel-wait-btn')).toBeTruthy();

    // Clicking [重试自检] must cancel the stalled wait AND immediately trigger a second onRunAudit call
    fireEvent.click(screen.getByTestId('security-retry-audit-btn'));
    expect(onRunAudit).toHaveBeenCalledTimes(2);
    expect(screen.queryByTestId('security-stalled-escape')).toBeNull();

    // Advance > 5,000ms again and verify [取消并保留上次核验缓存] restores idle cleanly
    act(() => {
      vi.advanceTimersByTime(5_200);
    });
    expect(screen.getByTestId('security-stalled-escape')).toBeTruthy();
    fireEvent.click(screen.getByTestId('security-cancel-wait-btn'));
    expect(screen.queryByTestId('security-stalled-escape')).toBeNull();
    expect(screen.getByTestId('security-checks-list')).toBeTruthy();
    for (const r of resolvers) r();
  });

  it('State 3 (Warn 5/6) -> State 4 (Tighten convergence to 6/6 Pass) & device management jump', async () => {
    const onOpenDevices = vi.fn();
    let currentReport = makeReport(false, 2, 1);
    const onTighten = vi.fn(async () => {
      currentReport = makeReport(true, 2, 1);
      return currentReport;
    });

    const { rerender } = render(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={READY_SNAPSHOT}
          report={currentReport}
          loading={false}
          error={null}
          onRunAudit={vi.fn(async () => currentReport)}
          onTightenPermissions={onTighten}
          onOpenAuthorizedDevices={onOpenDevices}
        />
      </ThemeProvider>,
    );

    expect(screen.getByTestId('security-summary-badge').textContent).toContain('建议收紧权限');
    expect(screen.getByTestId('security-device-counts').textContent).toContain('活跃设备 2 · 已吊销 1');
    const pathEl = screen.getByTestId('security-data-dir-path').querySelector('[translate="no"]');
    expect(pathEl).toBeTruthy();

    fireEvent.click(screen.getByTestId('security-open-devices-btn'));
    expect(onOpenDevices).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId('security-tighten-permissions-btn'));
    await waitFor(() => expect(onTighten).toHaveBeenCalledTimes(1));

    rerender(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={READY_SNAPSHOT}
          report={currentReport}
          loading={false}
          error={null}
          onRunAudit={vi.fn(async () => currentReport)}
          onTightenPermissions={onTighten}
          onOpenAuthorizedDevices={onOpenDevices}
        />
      </ThemeProvider>,
    );

    expect(screen.getByTestId('security-summary-badge').textContent).toContain('安全基线已通过 (6/6)');
    expect(screen.getByTestId('security-tighten-success-banner').textContent).toContain(
      '已将本地数据目录收紧为用户独占权限',
    );
    expect(screen.queryByTestId('security-tighten-permissions-btn')).toBeNull();
  });

  it('State 5 (Offline cached Guarded), State 6 (DATA_DIR_CHMOD_FAILED + copy), and State 7 (IncompatibleMajor)', async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    });

    const chmodErr: AppError = {
      code: 'DATA_DIR_CHMOD_FAILED',
      hostId: 'MacBook-Pro-M4',
      harness: null,
      summary: '无法自动收紧本地数据目录权限，请在宿主机手动调整',
      recovery: { kind: 'copy_remediation_command', label: '复制修正命令' },
    };

    const { rerender } = render(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={READY_SNAPSHOT}
          report={makeReport(false)}
          loading={false}
          error={null}
          onRunAudit={vi.fn(async () => undefined)}
          onTightenPermissions={vi.fn(async () => {
            throw chmodErr;
          })}
        />
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('security-tighten-permissions-btn'));
    await waitFor(() => expect(screen.getByTestId('security-error-banner')).toBeTruthy());
    expect(screen.getByTestId('security-remediation-box').textContent).toContain('chmod 700');

    // Click recovery button to copy remediation command
    const recoverBtn = screen.getByTestId('security-error-banner').querySelector('button');
    expect(recoverBtn).toBeTruthy();
    fireEvent.click(recoverBtn!);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(expect.stringContaining('chmod 700')));

    // State 5: Offline read-only cache
    rerender(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={OFFLINE_SNAPSHOT}
          report={makeReport(false)}
          loading={false}
          error={null}
          onRunAudit={vi.fn(async () => undefined)}
          onTightenPermissions={vi.fn(async () => undefined)}
        />
      </ThemeProvider>,
    );
    expect(screen.getByTestId('security-offline-banner')).toBeTruthy();
    expect((screen.getByTestId('security-rerun-btn') as HTMLButtonElement).disabled).toBe(true);
    expect(
      (screen.getByTestId('security-tighten-permissions-btn') as HTMLButtonElement).disabled,
    ).toBe(true);

    // State 7: IncompatibleMajor with [查看升级指引]
    const onOpenUpgrade = vi.fn();
    rerender(
      <ThemeProvider>
        <SecurityPostureSection
          host={HOST}
          snapshot={INCOMPATIBLE_SNAPSHOT}
          report={makeReport(false)}
          loading={false}
          error={null}
          onRunAudit={vi.fn(async () => undefined)}
          onTightenPermissions={vi.fn(async () => undefined)}
          onOpenUpgradeGuide={onOpenUpgrade}
        />
      </ThemeProvider>,
    );
    expect(screen.getByTestId('security-incompatible-banner')).toBeTruthy();
    fireEvent.click(screen.getByTestId('security-open-upgrade-guide-btn'));
    expect(onOpenUpgrade).toHaveBeenCalledTimes(1);
    expect((screen.getByTestId('security-rerun-btn') as HTMLButtonElement).disabled).toBe(true);
  });

  it('HostDoctorSettingsOverlay security tab preserves dirty settings draft without side effects (CS-07)', async () => {
    const onRunSecurityAudit = vi.fn(async () => makeReport(true));
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open={true}
            onClose={vi.fn()}
            host={HOST}
            snapshot={READY_SNAPSHOT}
            doctorReport={SAMPLE_DOCTOR}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={SAMPLE_SETTINGS}
            settingsLoading={false}
            onRunDoctor={vi.fn(async () => {})}
            onSaveHostSettings={vi.fn(async () => ({ queuedOffline: false }))}
            onOpenOfflineQueue={vi.fn()}
            securityReport={makeReport(false)}
            onRunSecurityAudit={onRunSecurityAudit}
            onTightenDataDirPermissions={vi.fn(async () => makeReport(true))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Dirty a field in general settings tab
    fireEvent.click(screen.getByTestId('settings-tab-general'));
    const cloneRootInput = screen.getByTestId('settings-clone-root-input') as HTMLInputElement;
    fireEvent.change(cloneRootInput, { target: { value: '/Users/gordon/custom-repos' } });

    // Switch to security tab via tab click, run audit, and switch back -> dirty draft MUST remain intact!
    fireEvent.click(screen.getByTestId('settings-tab-security'));
    expect(screen.getByTestId('security-tabpanel')).toBeTruthy();
    fireEvent.click(screen.getByTestId('security-rerun-btn'));
    await waitFor(() => expect(onRunSecurityAudit).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByTestId('settings-tab-general'));
    expect((screen.getByTestId('settings-clone-root-input') as HTMLInputElement).value).toBe(
      '/Users/gordon/custom-repos',
    );
  });
});
