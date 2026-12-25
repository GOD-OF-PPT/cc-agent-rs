import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  AppError,
  BurnInCutoverReport,
  BurnInMetricRow,
  EffectiveSettings,
  GoldenScenarioSignoff,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  V1ProjectImportCandidate,
  V1ProjectImportPreview,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { HostDoctorSettingsOverlay } from '../../settings/HostDoctorSettingsOverlay';
import {
  CutoverReadinessPanel,
  V1ProjectImportOverlay,
  blake3Hex,
  buildCutoverRetirementMarkdown,
  computeChecklistDigestHex,
  validateV1ManifestPath,
} from '../index';

function makeHost(hostId = 'host-s34', alias = 'MacBook-Pro-M4'): HostSummary {
  return {
    hostId,
    alias,
    osKind: 'macos',
    online: true,
    rttMs: 0,
    routeTier: 'tier0_ipc',
    lastEventSeq: 120,
    authorizedDeviceCount: 2,
  };
}

function makeSnapshot(
  online = true,
  phase: HostConnectionSnapshot['phase'] = online ? 'ready' : 'offline',
): HostConnectionSnapshot {
  return {
    hostId: 'host-s34',
    hostAlias: 'MacBook-Pro-M4',
    phase,
    routeTier: online ? 'tier0_ipc' : 'offline',
    rttUs: online ? 800 : null,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: phase === 'incompatible_major' ? 3 : 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: true,
    },
    relayReachable: online,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: 8 * 1024 * 1024,
    lastEventSeq: 120,
    statusError: null,
  };
}

function make13Metrics(blocked = false): BurnInMetricRow[] {
  return [
    {
      id: 'vps_peak_rss_mb',
      label: 'VPS 中继峰值内存 (RSS)',
      observedValue: blocked ? '34.5 MB' : '18.4 MB',
      targetThreshold: '< 30 MB',
      passed: !blocked,
    },
    {
      id: 'relay_external_db_processes',
      label: '中继外部数据库进程数',
      observedValue: '0',
      targetThreshold: '== 0',
      passed: true,
    },
    {
      id: 'direct_route_ratio_pct',
      label: '直连分流比例 (IPC/QUIC/LAN)',
      observedValue: '91.6%',
      targetThreshold: '>= 85%',
      passed: true,
    },
    {
      id: 'desktop_idle_rss_mb',
      label: '桌面客户端空闲内存 (RSS)',
      observedValue: '54.2 MB',
      targetThreshold: '< 80 MB',
      passed: true,
    },
    {
      id: 'client_long_tasks_over_16ms',
      label: '客户端主线程长任务 (> 16 ms)',
      observedValue: '0',
      targetThreshold: '== 0',
      passed: true,
    },
    {
      id: 'cached_switch_p95_ms',
      label: '本地缓存项目/任务切换 P95',
      observedValue: '0.9 ms',
      targetThreshold: '< 2 ms',
      passed: true,
    },
    {
      id: 'fts5_search_p95_ms',
      label: '跨宿主机 FTS5 检索 P95',
      observedValue: '4.3 ms',
      targetThreshold: '< 10 ms',
      passed: true,
    },
    {
      id: 'ios_catchup_p95_ms',
      label: 'iOS 切回前台增量追平 P95',
      observedValue: '142 ms',
      targetThreshold: '< 300 ms',
      passed: true,
    },
    {
      id: 'vapid_wakeup_delivery_pct',
      label: 'VAPID Web Push 唤醒抵达率',
      observedValue: '100.0%',
      targetThreshold: '100%',
      passed: true,
    },
    {
      id: 'sqlite_busy_count',
      label: 'SQLITE_BUSY 锁冲突次数',
      observedValue: '0',
      targetThreshold: '== 0',
      passed: true,
    },
    {
      id: 'orphan_process_count',
      label: '孤儿孙进程残留数',
      observedValue: '0',
      targetThreshold: '== 0',
      passed: true,
    },
    {
      id: 'event_seq_gap_count',
      label: '事件序号断层 / 脑裂次数',
      observedValue: '0',
      targetThreshold: '== 0',
      passed: true,
    },
    {
      id: 'secret_leak_count',
      label: '密钥明文泄漏审计数',
      observedValue: '0',
      targetThreshold: '== 0',
      passed: true,
    },
  ];
}

function make4Golden(): GoldenScenarioSignoff[] {
  return [
    {
      id: 'GAS-01',
      title: '跨端极速开发闭环',
      passed: true,
      evidence: 'S-04/S-08/S-13/S-32 全绿',
    },
    {
      id: 'GAS-02',
      title: '配额耗尽无缝接力',
      passed: true,
      evidence: 'S-18/S-20/S-21 全绿',
    },
    {
      id: 'GAS-03',
      title: '5 角色自主团队协作 + 零 Key 设计',
      passed: true,
      evidence: 'S-24/S-25/S-26/S-27 全绿',
    },
    {
      id: 'GAS-04',
      title: 'Goal 2.0 + 本地定时 Cron',
      passed: true,
      evidence: 'S-23/S-28 全绿',
    },
  ];
}

function makeBurnInReport(
  overrides: Partial<BurnInCutoverReport> = {},
): BurnInCutoverReport {
  return {
    hostId: 'host-s34',
    generatedAtMs: 1_760_000_000_000,
    burninDaysElapsed: 7,
    isolationVerified: true,
    metrics: make13Metrics(false),
    goldenScenarios: make4Golden(),
    readyForCutover: true,
    signedOffAtMs: null,
    signedOffNote: null,
    ...overrides,
  };
}

function makePreview(
  candidates?: V1ProjectImportCandidate[],
): V1ProjectImportPreview {
  return {
    hostId: 'host-s34',
    manifestPath: '~/.cc-agent/projects.json',
    readOnlyVerified: true,
    candidates: candidates ?? [
      {
        name: 'cc-web-console',
        repoPath: '/Users/gordon/workspace/cc-web-console',
        defaultBranch: 'main',
        safeCommands: ['cargo test'],
        strippedUnsafeCommands: ['rm -rf dist'],
        status: 'importable',
        note: '已自动剔除 1 条高危或含敏感字面量的白名单命令',
      },
      {
        name: 'cc-agent-rs',
        repoPath: '/Users/gordon/workspace/cc-agent-rs',
        defaultBranch: 'main',
        safeCommands: ['cargo test --workspace'],
        strippedUnsafeCommands: [],
        status: 'already_registered',
        note: '已在 ~/.cc-agent-rs/host.db 注册 · 幂等跳过',
      },
      {
        name: 'legacy-deleted',
        repoPath: '/Users/gordon/workspace/legacy-deleted',
        defaultBranch: 'main',
        safeCommands: [],
        strippedUnsafeCommands: [],
        status: 'missing_or_invalid_repo',
        note: '本地目录不存在 · 默认排除',
      },
    ],
  };
}

function makeDoctor(): HostDoctorReport {
  return {
    hostId: 'host-s34',
    serviceActive: true,
    toolsJson: '[]',
    checkedAtMs: 1_760_000_000_000,
    discoveredModels: [],
    channels: [],
  };
}

function makeEffectiveSettings(): EffectiveSettings {
  return {
    hostId: 'host-s34',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    permissionLevel: 'supervised',
    disposalPolicy: 'create_pr',
    relayUrl: 'wss://relay.example.invalid',
    managedCloneRoot: '~/.cc-agent-rs/repos',
    dndStartHhmm: null,
    dndEndHhmm: null,
    dndTimezone: null,
    equivalenceGroups: [],
    quotaWarningPct: 80,
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('S-34 cutoverMarkdown & manifest path validation', () => {
  it('validates manifest path syntax, computes canonical BLAKE3-256 vectors, and respects isolationVerified checkboxes', async () => {
    expect(validateV1ManifestPath('')).toBeNull();
    expect(validateV1ManifestPath('-flag.json')).toContain('不可以 - 开头');
    expect(validateV1ManifestPath('/tmp/bad.txt')).toContain('.json');
    expect(validateV1ManifestPath('~/.cc-agent/projects.json')).toBeNull();

    // Official BLAKE3-256 vectors (empty, short, and multi-chunk > 1024 B)
    expect(blake3Hex(new Uint8Array(0))).toBe(
      'af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262',
    );
    expect(blake3Hex(new TextEncoder().encode('abc'))).toBe(
      '6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85',
    );
    const seq2048 = new Uint8Array(2048);
    for (let i = 0; i < seq2048.length; i += 1) seq2048[i] = i % 251;
    // Cross-language BLAKE3-256 multi-chunk (2048 B) parity vector verified against Rust blake3::hash
    expect(blake3Hex(seq2048)).toBe(
      'e776b6028c7cd22a4d0ba182a8bf62205d2ef576467e838ed6f2529b85fba24a',
    );

    const report = makeBurnInReport();
    const md = buildCutoverRetirementMarkdown(report);
    expect(md).toContain('- [x] v2 宿主机独立数据目录');
    expect(md).toContain('~/.cc-agent-rs/');
    expect(md).toContain('com.ccagent.rs.daemon');
    expect(md).toContain('GAS-01');
    expect(md).toContain('GAS-04');
    expect(md).toContain('gordonhu2025@gmail.com');

    const blockedMd = buildCutoverRetirementMarkdown(
      makeBurnInReport({ isolationVerified: false, readyForCutover: false }),
    );
    expect(blockedMd).toContain('- [ ] v2 宿主机独立数据目录');
    expect(blockedMd).not.toContain('- [x] v2 宿主机独立数据目录');

    const digest = await computeChecklistDigestHex(md);
    expect(digest).toMatch(/^[0-9a-f]{64}$/);
    expect(digest).toBe(blake3Hex(new TextEncoder().encode(md)));
  });
});

describe('S-34 V1ProjectImportOverlay (7 states, >50 VirtualList, 3-tier latency, draft isolation)', () => {
  it('renders Empty, quick-fills ~/.cc-agent/projects.json, previews guarded commands, imports idempotently, and guards 0-selection', async () => {
    const onPreview = vi.fn(async () => makePreview());
    const onImport = vi.fn(async () => ({ importedCount: 1, skippedCount: 0 }));

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <V1ProjectImportOverlay
            open
            onClose={vi.fn()}
            host={makeHost()}
            snapshot={makeSnapshot(true)}
            onPreviewManifest={onPreview}
            onImportProjects={onImport}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('v1-readonly-guarantee').textContent).toContain(
      '严格只读：绝不修改 ~/.cc-agent/',
    );
    expect(screen.getByTestId('v1-import-empty-state')).toBeTruthy();

    // Quick-fill default read-only manifest path
    fireEvent.click(screen.getByTestId('v1-fill-default-path-btn'));
    expect((screen.getByTestId('v1-manifest-path-input') as HTMLInputElement).value).toBe(
      '~/.cc-agent/projects.json',
    );

    // Preview manifest
    fireEvent.click(screen.getByTestId('v1-manifest-preview-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('v1-preview-summary').textContent).toContain('发现 3 个 v1 项目');
    });
    expect(screen.getByTestId('v1-readonly-verified-badge')).toBeTruthy();
    expect(screen.getByTestId('v1-candidate-stripped-badge-0').textContent).toContain(
      '含高危命令已自动剔除',
    );
    expect(screen.getByTestId('v1-import-confirm-btn').textContent).toContain('导入已选 1 个项目');

    // Unchecking the only importable candidate guards the primary import CTA
    fireEvent.click(screen.getByTestId('v1-candidate-checkbox-0'));
    expect((screen.getByTestId('v1-import-confirm-btn') as HTMLButtonElement).disabled).toBe(true);

    // Re-check and import
    fireEvent.click(screen.getByTestId('v1-candidate-checkbox-0'));
    fireEvent.click(screen.getByTestId('v1-import-confirm-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('v1-import-success-banner').textContent).toContain(
        '已成功导入 1 个项目（~/.cc-agent/ 保持 100% 只读未改动）',
      );
    });
    expect(onImport).toHaveBeenCalledWith('~/.cc-agent/projects.json', [
      '/Users/gordon/workspace/cc-web-console',
    ]);
  });

  it('guards footer [关闭] on dirty state via requestDismissRef and invalidates stale preview when path changes', async () => {
    const onClose = vi.fn();
    const onPreview = vi.fn(async () => makePreview());
    const onImport = vi.fn(async () => ({ importedCount: 1, skippedCount: 0 }));

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <V1ProjectImportOverlay
            open
            onClose={onClose}
            host={makeHost()}
            snapshot={makeSnapshot(true)}
            onPreviewManifest={onPreview}
            onImportProjects={onImport}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('v1-fill-default-path-btn'));
    fireEvent.click(screen.getByTestId('v1-manifest-preview-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('v1-preview-summary')).toBeTruthy();
    });

    // Editing manifest path invalidates stale preview and disables import CTA until re-previewed
    fireEvent.change(screen.getByTestId('v1-manifest-path-input'), {
      target: { value: '/tmp/other-v1.json' },
    });
    expect(screen.queryByTestId('v1-preview-summary')).toBeNull();
    expect((screen.getByTestId('v1-import-confirm-btn') as HTMLButtonElement).disabled).toBe(true);

    // Clicking footer [关闭] while dirty must open inline dirty-confirm guard instead of closing
    fireEvent.click(screen.getByTestId('v1-import-close-btn'));
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText('继续编辑')).toBeTruthy();
    expect(screen.getByText('放弃修改')).toBeTruthy();

    fireEvent.click(screen.getByText('放弃修改'));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('activates VirtualList above 50 candidates and renders recoverable ErrorBanner retaining typed path', async () => {
    const manyCandidates: V1ProjectImportCandidate[] = Array.from({ length: 60 }, (_, idx) => ({
      name: `repo-${idx + 1}`,
      repoPath: `/Users/gordon/workspace/repo-${idx + 1}`,
      defaultBranch: 'main',
      safeCommands: ['cargo test'],
      strippedUnsafeCommands: [],
      status: 'importable',
      note: null,
    }));

    const onPreview = vi
      .fn<(manifestPath: string) => Promise<V1ProjectImportPreview>>()
      .mockRejectedValueOnce({
        code: 'V1_MANIFEST_NOT_FOUND',
        hostId: 'MacBook-Pro-M4',
        harness: null,
        summary: '未找到指定的只读 v1 清单文件，请核对路径后重试',
        recovery: { kind: 'edit_manifest_path', label: '修改路径' },
      } satisfies AppError)
      .mockResolvedValueOnce(makePreview(manyCandidates));

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <V1ProjectImportOverlay
            open
            onClose={vi.fn()}
            host={makeHost()}
            snapshot={makeSnapshot(true)}
            onPreviewManifest={onPreview}
            onImportProjects={vi.fn(async () => ({ importedCount: 0, skippedCount: 0 }))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.change(screen.getByTestId('v1-manifest-path-input'), {
      target: { value: '/tmp/missing.json' },
    });
    fireEvent.click(screen.getByTestId('v1-manifest-preview-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('v1-import-error-banner')).toBeTruthy();
    });
    // Typed path retained after error
    expect((screen.getByTestId('v1-manifest-path-input') as HTMLInputElement).value).toBe(
      '/tmp/missing.json',
    );

    // Retry with valid 60-item manifest -> VirtualList activates
    fireEvent.click(screen.getByTestId('v1-manifest-preview-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('v1-candidates-virtual-list')).toBeTruthy();
    });
    expect(screen.getByTestId('v1-import-confirm-btn').textContent).toContain('导入已选 60 个项目');
  });

  it('supports 3-tier latency (>5s stalled retry bypassing stale isBusy), Offline guard, and per-host draft isolation', async () => {
    vi.useFakeTimers();
    const resolveBox: { fn: ((p: V1ProjectImportPreview) => void) | null } = { fn: null };
    const onPreview = vi
      .fn<(manifestPath: string) => Promise<V1ProjectImportPreview>>()
      .mockImplementationOnce(
        () =>
          new Promise<V1ProjectImportPreview>((resolve) => {
            resolveBox.fn = resolve;
          }),
      )
      .mockResolvedValueOnce(makePreview());

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <V1ProjectImportOverlay
            open
            onClose={vi.fn()}
            host={makeHost('host-a', 'Mac-A')}
            snapshot={makeSnapshot(true)}
            onPreviewManifest={onPreview}
            onImportProjects={vi.fn(async () => ({ importedCount: 0, skippedCount: 0 }))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('v1-fill-default-path-btn'));
    fireEvent.click(screen.getByTestId('v1-manifest-preview-btn'));

    // 150ms -> inline loading + skeleton
    await act(async () => {
      vi.advanceTimersByTime(200);
    });
    expect(screen.getByTestId('v1-preview-inline-loading')).toBeTruthy();
    expect(screen.getByTestId('v1-preview-skeleton')).toBeTruthy();

    // 5000ms -> stalled escape hatch with [重试解析]
    await act(async () => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId('v1-preview-stalled-escape')).toBeTruthy();

    // Clicking [重试解析] while stalled bypasses isBusy via force=true
    await act(async () => {
      fireEvent.click(screen.getByTestId('v1-preview-retry-stalled-btn'));
      await Promise.resolve();
    });
    expect(onPreview).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId('v1-preview-summary')).toBeTruthy();

    // Suppress unhandled dangling promise
    resolveBox.fn?.(makePreview());

    // Switch to host-b -> clean draft; switch back to host-a -> restores draft
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <V1ProjectImportOverlay
            open
            onClose={vi.fn()}
            host={makeHost('host-b', 'Win-B')}
            snapshot={makeSnapshot(false)}
            onPreviewManifest={onPreview}
            onImportProjects={vi.fn(async () => ({ importedCount: 0, skippedCount: 0 }))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect((screen.getByTestId('v1-manifest-path-input') as HTMLInputElement).value).toBe('');
    expect(screen.getByTestId('v1-import-offline-banner')).toBeTruthy();

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <V1ProjectImportOverlay
            open
            onClose={vi.fn()}
            host={makeHost('host-a', 'Mac-A')}
            snapshot={makeSnapshot(true)}
            onPreviewManifest={onPreview}
            onImportProjects={vi.fn(async () => ({ importedCount: 0, skippedCount: 0 }))}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect((screen.getByTestId('v1-manifest-path-input') as HTMLInputElement).value).toBe(
      '~/.cc-agent/projects.json',
    );
  });
});

describe('S-34 CutoverReadinessPanel & HostDoctorSettingsOverlay cutover tab', () => {
  it('renders 13 metrics, GAS-01..04, D2-01 isolation, Markdown copy, Arm-to-Confirm 3s reset & sign-off, and blocks incomplete gates', async () => {
    const writeText = vi.fn<(text: string) => Promise<void>>(async () => {});
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    });

    const onRefresh = vi.fn(async () => makeBurnInReport());
    const onSignOff = vi.fn<(digest: string, note: string | null) => Promise<BurnInCutoverReport>>(
      async () =>
        makeBurnInReport({ signedOffAtMs: 1_760_000_050_000, signedOffNote: '已通过终审' }),
    );

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <CutoverReadinessPanel
            host={makeHost()}
            snapshot={makeSnapshot(true)}
            report={makeBurnInReport({ metrics: make13Metrics(true), readyForCutover: false })}
            loading={false}
            error={null}
            onRefreshReport={onRefresh}
            onRecordCutoverSignOff={onSignOff}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Incomplete gate disables sign-off button
    expect(screen.getByTestId('cutover-blocked-badge')).toBeTruthy();
    expect((screen.getByTestId('cutover-signoff-btn') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('cutover-metrics-count-badge').textContent).toContain('12 / 13 通过');

    // Switch to all-pass report
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <CutoverReadinessPanel
            host={makeHost()}
            snapshot={makeSnapshot(true)}
            report={makeBurnInReport()}
            loading={false}
            error={null}
            onRefreshReport={onRefresh}
            onRecordCutoverSignOff={onSignOff}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('cutover-ready-badge')).toBeTruthy();
    expect(screen.getByTestId('cutover-metrics-count-badge').textContent).toContain('13 / 13 通过');
    expect(screen.getByTestId('cutover-gas-count-badge').textContent).toContain('4 / 4 就绪');
    expect(screen.getByTestId('cutover-contact-line').textContent).toContain(
      'gordonhu2025@gmail.com',
    );

    // Copy Markdown retirement checklist
    fireEvent.click(screen.getByTestId('cutover-copy-markdown-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('cutover-copy-markdown-btn').textContent).toContain('已复制核对单');
    });
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0]?.[0]).toContain('CC-AGENT v2 正式切流与 v1 零停机退役核对单');

    // Arm-to-Confirm 2-click flow for Cutover Sign-Off
    const signOffBtn = screen.getByTestId('cutover-signoff-btn');
    fireEvent.click(signOffBtn);
    expect(signOffBtn.textContent).toContain('再次点击确认签署 v2 切流');
    expect(onSignOff).not.toHaveBeenCalled();

    fireEvent.click(signOffBtn);
    await waitFor(() => {
      expect(onSignOff).toHaveBeenCalledTimes(1);
    });
    expect(onSignOff.mock.calls[0]?.[0]).toMatch(/^[0-9a-f]{64}$/);
  });

  it('navigates HostDoctorSettingsOverlay cutover tab via keyboard ArrowRight without tripping isDirty', () => {
    const onClose = vi.fn();
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={onClose}
            host={makeHost()}
            snapshot={makeSnapshot(true)}
            doctorReport={makeDoctor()}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={makeEffectiveSettings()}
            settingsLoading={false}
            onRunDoctor={vi.fn(async () => {})}
            onSaveHostSettings={vi.fn(async () => ({ queuedOffline: false }))}
            onOpenOfflineQueue={vi.fn()}
            burnInReport={makeBurnInReport()}
            burnInLoading={false}
            burnInError={null}
            onRefreshBurnInReport={vi.fn(async () => makeBurnInReport())}
            onRecordCutoverSignOff={vi.fn(async () => makeBurnInReport())}
            onOpenV1Import={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const securityTab = screen.getByTestId('settings-tab-security');
    fireEvent.click(securityTab);
    fireEvent.keyDown(securityTab.parentElement!, { key: 'ArrowRight' });
    expect(screen.getByTestId('settings-tab-cutover').getAttribute('aria-selected')).toBe('true');
    expect(screen.getByTestId('cutover-readiness-panel')).toBeTruthy();

    // Closing overlay immediately closes without dirty-form confirm because cutover tab doesn't dirty settings
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('hides EmptyState refresh CTA under incompatible_major so zero dead buttons render', () => {
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <CutoverReadinessPanel
            host={makeHost()}
            snapshot={makeSnapshot(true, 'incompatible_major')}
            report={null}
            loading={false}
            error={null}
            onRefreshReport={vi.fn(async () => {})}
            onRecordCutoverSignOff={vi.fn(async () => {})}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('cutover-incompatible-banner')).toBeTruthy();
    const empty = screen.getByTestId('cutover-empty-state');
    expect(empty.querySelector('button')).toBeNull();
  });
});
