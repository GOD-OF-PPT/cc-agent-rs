import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type {
  CronJobSummary,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  ProjectSummary,
  TaskDetail,
} from '../../../bridge/generated';
import type { ClientBridge } from '../../../bridge/types';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  CronAutomationOverlay,
  evaluateLocalFiveFieldCronPreview,
  parseLocalRunAtInput,
  parseMaxRunsInput,
} from '../index';

function makeHost(): HostSummary {
  return {
    hostId: 'host-s28',
    alias: 'MacBook-Pro',
    osKind: 'macos',
    online: true,
    rttMs: 1,
    routeTier: 'tier0_ipc',
    lastEventSeq: 100,
    authorizedDeviceCount: 2,
  };
}

function makeSnapshot(online = true): HostConnectionSnapshot {
  return {
    hostId: 'host-s28',
    hostAlias: 'MacBook-Pro',
    phase: online ? 'ready' : 'offline',
    routeTier: online ? 'tier0_ipc' : 'offline',
    rttUs: online ? 300 : null,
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
    lastEventSeq: 100,
    statusError: null,
  };
}

function makeProject(id = 'proj-1', name = 'cc-agent-rs'): ProjectSummary {
  return {
    projectId: id,
    name,
    repoPath: `/Users/dev/${name}`,
    githubRepo: `GOD-OF-PPT/${name}`,
    defaultBranch: 'main',
    safeCommands: [],
    deployCommand: null,
    maxConcurrent: 3,
    fallbackChain: [],
    createdAtMs: 1_760_000_000_000,
  };
}

function makeCronJob(overrides: Partial<CronJobSummary> = {}): CronJobSummary {
  return {
    cronId: 'cron-daily',
    projectId: 'proj-1',
    scheduleExpr: '0 9 * * 1-5',
    runAtMs: null,
    missedPolicy: 'queue',
    maxRuns: 30,
    runCount: 4,
    enabled: true,
    payload: {
      title: '工作日每日构建健康检查',
      prompt: '运行 cargo test 并整理失败日志',
      workMode: 'worktree',
      triple: null,
      permissionLevel: 'supervised',
      teamTemplateId: null,
      graceWindowMs: null,
      recentRuns: [
        {
          runId: 'run-1',
          cronId: 'cron-daily',
          taskId: 'task-cron-run-1',
          triggerKind: 'missed_coalesced',
          coalescedMissedCount: 24,
          firedAtMs: 1_760_086_400_000,
        },
      ],
    },
    lastFiredAtMs: 1_760_086_400_000,
    nextFireAtMs: Date.now() + 3_600_000,
    ...overrides,
  };
}

function makeMockBridge(overrides: Partial<ClientBridge> = {}): ClientBridge {
  return {
    mode: 'desktop_tauri',
    listHosts: vi.fn(async () => [makeHost()]),
    getHostDoctor: vi.fn(),
    getSecurityPosture: vi.fn(),
    previewV1ProjectImport: vi.fn(),
    getBurnInCutoverReport: vi.fn(),
    getSelfEvolutionSnapshot: vi.fn(),
    listLearningRevisions: vi.fn(async () => []),
    getOptimizationConsoleSnapshot: vi.fn(),
    initOptimizationFeatureTree: vi.fn(async () => ({ clientCmdId: 'cmd-opt-init', queuedOffline: false })),
    updateOptimizationConfig: vi.fn(async () => ({ clientCmdId: 'cmd-opt-cfg', queuedOffline: false })),
    startOptimizationRun: vi.fn(async () => ({ clientCmdId: 'cmd-opt-run', queuedOffline: false })),
    getOptimizationDiff: vi.fn(),
    approveOptimizationMerge: vi.fn(async () => ({ clientCmdId: 'cmd-opt-approve', queuedOffline: false })),
    discardOptimizationRun: vi.fn(async () => ({ clientCmdId: 'cmd-opt-discard', queuedOffline: false })),
    submitOptimizationFeedback: vi.fn(async () => ({ clientCmdId: 'cmd-opt-fb', queuedOffline: false })),
    getEffectiveSettings: vi.fn(),
    getTaskDetail: vi.fn(),
    listTasks: vi.fn(async () => []),
    listProjects: vi.fn(async () => [makeProject()]),
    listQuotas: vi.fn(async () => []),
    listTeamTemplates: vi.fn(async () => []),
    preflightProjectPath: vi.fn(),
    startPairingHandshake: vi.fn(),
    abortPairingHandshake: vi.fn(),
    listAuthorizedClients: vi.fn(async () => []),
    subscribePairingEvents: vi.fn(() => () => {}),
    getConnectionSnapshot: vi.fn(async () => makeSnapshot(true)),
    reconnectHostNow: vi.fn(async () => makeSnapshot(true)),
    listOfflineQueue: vi.fn(async () => []),
    subscribeConnectionEvents: vi.fn(() => () => {}),
    fetchEventsBefore: vi.fn(async () => []),
    sendCommand: vi.fn(async () => ({ clientCmdId: 'cmd-s28', queuedOffline: false })),
    subscribeEvents: vi.fn(() => () => {}),
    searchWorkspaceFiles: vi.fn(async () => []),
    listSlashCommands: vi.fn(async () => []),
    uploadAsset: vi.fn(),
    listChangedFiles: vi.fn(async () => []),
    listDiffComments: vi.fn(async () => []),
    getDiffViewport: vi.fn(),
    resolveAssetUrl: vi.fn(async () => ''),
    listTaskAssets: vi.fn(async () => []),
    listCronJobs: vi.fn(async () => []),
    listPendingApprovals: vi.fn(async () => []),
    listUnifiedInbox: vi.fn(async () => []),
    previewCronSchedule: vi.fn(async (_hostId, expr) => evaluateLocalFiveFieldCronPreview(expr)),
    readTaskArtifact: vi.fn(async () => ''),
    listExternalSessions: vi.fn(async () => []),
    previewExternalSession: vi.fn(),
    searchGlobal: vi.fn(async () => ({ hits: [], offlinePartial: false })),
    openInExternalIde: vi.fn(async () => {}),
    previewWorktreeGc: vi.fn(async () => []),
    openPty: vi.fn(),
    ...overrides,
  };
}

describe('S-28 local 5-field Cron validation & preview', () => {
  it('validates standard 5-field Cron expressions and rejects 6-field / alias / invalid values', () => {
    const baseMs = new Date(2026, 4, 1, 8, 30, 0, 0).getTime();
    const daily = evaluateLocalFiveFieldCronPreview('0 9 * * *', baseMs);
    expect(daily.valid).toBe(true);
    expect(daily.nextFireTimesMs).toHaveLength(3);
    expect(daily.nextFireTimesMs[0]).toBeGreaterThan(baseMs);
    expect(daily.nextFireTimesMs[1]).toBeGreaterThan(daily.nextFireTimesMs[0]!);
    expect(daily.nextFireTimesMs[2]).toBeGreaterThan(daily.nextFireTimesMs[1]!);

    expect(evaluateLocalFiveFieldCronPreview('0 0 9 * * *', baseMs).valid).toBe(false);
    expect(evaluateLocalFiveFieldCronPreview('@daily', baseMs).valid).toBe(false);
    expect(evaluateLocalFiveFieldCronPreview('75 9 * * *', baseMs).valid).toBe(false);
    expect(evaluateLocalFiveFieldCronPreview('0 9 * *', baseMs).valid).toBe(false);

    expect(parseLocalRunAtInput('2026-05-02 09:30')).not.toBeNull();
    expect(parseLocalRunAtInput('invalid-date')).toBeNull();
    expect(parseMaxRunsInput('').valid).toBe(true);
    expect(parseMaxRunsInput('0').valid).toBe(false);
    expect(parseMaxRunsInput('12').value).toBe(12);
  });
});

describe('S-28 CronAutomationOverlay & CronJobEditorOverlay UI states', () => {
  it('renders Empty state with single primary CTA when projects exist, and Guarded state when 0 projects', () => {
    const bridge = makeMockBridge();
    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => {}}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('cron-empty-state')).toBeTruthy();
    expect(screen.getAllByRole('button', { name: '新建定时任务' })).toHaveLength(1);

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => {}}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const createBtn = screen.getByTestId('cron-open-create-btn') as HTMLButtonElement;
    expect(createBtn.disabled).toBe(true);
    expect(screen.getByText('请先在左栏注册至少 1 个本地项目仓库')).toBeTruthy();
  });

  it('keeps user-expanded history open across CronJobsUpdated refreshes, supports jump and Arm-to-Confirm delete', async () => {
    const sendCommand = vi.fn(async () => ({ clientCmdId: 'cmd-del', queuedOffline: false }));
    const onJumpToTask = vi.fn(() => true);
    const bridge = makeMockBridge({ sendCommand });
    const job1 = makeCronJob();

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[] as TaskDetail[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[job1]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => {}}
              onJumpToTask={onJumpToTask}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('cron-coalesced-badge-cron-daily').textContent).toContain(
      '开机合并补偿（错过 24 次已合并为 1 次）',
    );

    // User expands execution history (`userToggled = true`)
    fireEvent.click(screen.getByTestId('cron-history-toggle-cron-daily'));
    expect(screen.getByTestId('cron-history-list-cron-daily')).toBeTruthy();

    // Simulate incoming CronJobsUpdated refresh -> expanded state MUST remain open!
    const updatedJob = makeCronJob({ runCount: 5 });
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[updatedJob]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => {}}
              onJumpToTask={onJumpToTask}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('cron-history-list-cron-daily')).toBeTruthy();

    // Jump to task session
    fireEvent.click(screen.getByTestId('cron-jump-task-run-1'));
    expect(onJumpToTask).toHaveBeenCalledWith('proj-1', 'task-cron-run-1');

    // Arm-to-Confirm delete requires 2 clicks
    const deleteBtn = screen.getByTestId('cron-delete-cron-daily');
    fireEvent.click(deleteBtn);
    expect(deleteBtn.textContent).toContain('确认删除（保留历史任务）');
    expect(sendCommand).not.toHaveBeenCalled();

    fireEvent.click(deleteBtn);
    await waitFor(() => {
      expect(sendCommand).toHaveBeenCalledWith(
        'host-s28',
        { type: 'delete_cron_job', cron_id: 'cron-daily' },
        undefined,
      );
    });
  });

  it('guards dirty editor close via footer Cancel, shows remote conflict banner without wiping draft, and validates 200ms preview', async () => {
    const bridge = makeMockBridge();
    const job1 = makeCronJob();

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[job1]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => {}}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('cron-edit-cron-daily'));
    expect(screen.getByTestId('cron-job-editor-overlay')).toBeTruthy();

    // Mutate title + enter invalid Cron -> 200ms preview error + Save disabled
    const titleInput = screen.getByTestId('cron-title-input');
    fireEvent.change(titleInput, { target: { value: '本地正在编辑的草稿标题' } });
    fireEvent.change(screen.getByTestId('cron-expr-input'), { target: { value: 'invalid cron' } });

    await waitFor(
      () => {
        expect((screen.getByTestId('cron-save-btn') as HTMLButtonElement).disabled).toBe(true);
      },
      { timeout: 1000 },
    );

    // Clicking footer Cancel on dirty editor triggers inline dirty guard
    fireEvent.click(screen.getByTestId('cron-editor-cancel-btn'));
    expect(screen.getByTestId('overlay-dirty-guard')).toBeTruthy();
    fireEvent.click(screen.getByTestId('overlay-dirty-keep'));
    expect(screen.queryByTestId('overlay-dirty-guard')).toBeNull();

    // Remote device modifies the same cron_id while isDirty -> preserve draft & show conflict banner
    const remoteMutated = makeCronJob({
      payload: {
        ...job1.payload,
        title: 'iPhone 远端修改的新标题',
      },
    });
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[remoteMutated]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => {}}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('cron-remote-conflict-banner')).toBeTruthy();
    expect((screen.getByTestId('cron-title-input') as HTMLInputElement).value).toBe(
      '本地正在编辑的草稿标题',
    );
  });

  it('activates VirtualList above 50 items, renders Offline-Queued banner, and replays exact failed action on ErrorBanner recovery', async () => {
    const manyJobs: CronJobSummary[] = Array.from({ length: 55 }, (_, i) =>
      makeCronJob({
        cronId: `cron-v-${i}`,
        payload: {
          ...makeCronJob().payload,
          title: `批量定时任务 #${i + 1}`,
          recentRuns: [],
        },
      }),
    );
    const sendCommand = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'INTERNAL_ERROR',
        hostId: 'MacBook-Pro',
        harness: null,
        summary: '试跑暂时失败',
        recovery: { kind: 'retry_operation', label: '重试操作' },
      })
      .mockResolvedValueOnce({ clientCmdId: 'cmd-ok', queuedOffline: false });
    const bridge = makeMockBridge({ sendCommand });

    const offlineItems: OfflineQueueItem[] = [
      {
        clientCmdId: 'offline-cron-1',
        hostId: 'host-s28',
        summaryLabel: '保存本地定时任务：每日构建',
        byteLen: 640,
        createdAtMs: Date.now(),
        expiresAtMs: Date.now() + 86_400_000,
        taskId: null,
      },
    ];
    const onRevokeOffline = vi.fn(async () => {});

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(false)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={manyJobs}
              cronJobsLoading={false}
              offlineQueueItems={offlineItems}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={onRevokeOffline}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('cron-virtual-list-wrap')).toBeTruthy();
    expect(screen.getByTestId('cron-offline-queued-banner')).toBeTruthy();

    // Revoke offline command
    await act(async () => {
      fireEvent.click(screen.getByTestId('cron-offline-revoke-offline-cron-1'));
    });
    expect(onRevokeOffline).toHaveBeenCalledWith('offline-cron-1');

    // Trigger first visible job -> fails -> click ErrorBanner recovery replays exact trigger_cron_now
    const firstTriggerBtn = screen.getByTestId('cron-trigger-now-cron-v-0');
    fireEvent.click(firstTriggerBtn);
    await waitFor(() => {
      expect(screen.getByTestId('cron-panel-error-banner')).toBeTruthy();
    });
    const retryBtn = screen.getByRole('button', { name: '重试操作' });
    fireEvent.click(retryBtn);
    await waitFor(() => {
      expect(sendCommand).toHaveBeenCalledTimes(2);
    });
  });

  it('covers toggle switch, one-shot run_at validation, discard clearing localStorage, offline edit revoke preserving cronId, stale trial run guard, and editor retry recovery', async () => {
    localStorage.clear();
    const sendCommand = vi
      .fn()
      // 1. Toggle switch off
      .mockResolvedValueOnce({ clientCmdId: 'cmd-toggle-off', queuedOffline: false })
      // 2. Editor save fails with non-structured error -> ErrorBanner retries -> succeeds offline!
      .mockRejectedValueOnce(new Error('network blip'))
      .mockResolvedValueOnce({ clientCmdId: 'cmd-offline-edit-1', queuedOffline: true })
      // 3. Re-submit revoked offline edit -> must keep existing cronId!
      .mockResolvedValueOnce({ clientCmdId: 'cmd-edit-resubmit', queuedOffline: false })
      // 4. Subsequent manual trial on a job with existing recentRuns[0]
      .mockResolvedValueOnce({ clientCmdId: 'cmd-trial-2', queuedOffline: false });

    const bridge = makeMockBridge({ sendCommand });
    const existingJob = makeCronJob({
      cronId: 'cron-existing-99',
      missedPolicy: 'run_once',
      payload: {
        ...makeCronJob().payload,
        title: '已有历史与自定义配额的任务',
        triple: {
          harness: 'codex',
          modelId: 'gpt-5.4',
          effort: 'xhigh',
        },
        graceWindowMs: 7_200_000,
      },
    });
    const onRefreshCronJobs = vi
      .fn()
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error('refresh boom'));
    const onRevokeOffline = vi.fn(async () => 'removed' as const);

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[existingJob]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={onRefreshCronJobs}
              onRevokeOfflineCommand={onRevokeOffline}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // 1. Toggle enabled switch off
    fireEvent.click(screen.getByTestId('cron-toggle-cron-existing-99'));
    await waitFor(() => {
      expect(sendCommand).toHaveBeenCalledWith(
        'host-s28',
        { type: 'set_cron_job_enabled', cron_id: 'cron-existing-99', enabled: false },
        undefined,
      );
    });

    // 2. Open Create editor -> switch to one-shot run_at -> verify past time blocked, dirty discard clears localStorage
    fireEvent.click(screen.getByTestId('cron-open-create-btn'));
    expect(screen.getByTestId('cron-job-editor-overlay')).toBeTruthy();
    fireEvent.click(screen.getByTestId('cron-mode-run-at'));
    fireEvent.change(screen.getByTestId('cron-title-input'), { target: { value: '临时一次性草稿' } });
    fireEvent.change(screen.getByTestId('cron-prompt-input'), { target: { value: '检查发布产物' } });
    fireEvent.change(screen.getByTestId('cron-run-at-input'), {
      target: { value: '2020-01-01 08:00' },
    });
    expect((screen.getByTestId('cron-save-btn') as HTMLButtonElement).disabled).toBe(true);
    expect(
      screen.getAllByText('一次性定时执行时间必须晚于当前时间').length,
    ).toBeGreaterThanOrEqual(1);

    // Dirty draft was persisted to localStorage -> clicking Cancel -> Discard MUST clear it!
    expect(localStorage.getItem('cc-agent-cron-editor-draft-v1:host-s28:new')).not.toBeNull();
    fireEvent.click(screen.getByTestId('cron-editor-cancel-btn'));
    expect(screen.getByTestId('overlay-dirty-guard')).toBeTruthy();
    fireEvent.click(screen.getByTestId('overlay-dirty-discard'));
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });
    expect(localStorage.getItem('cc-agent-cron-editor-draft-v1:host-s28:new')).toBeNull();

    // Reopen Create editor -> must be clean untouched form (empty title, no dirty guard on Cancel)
    fireEvent.click(screen.getByTestId('cron-open-create-btn'));
    expect((screen.getByTestId('cron-title-input') as HTMLInputElement).value).toBe('');
    fireEvent.click(screen.getByTestId('cron-editor-cancel-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });

    // 3. Edit existing job -> verify custom triple.{modelId,effort} & graceWindowMs preserved,
    // non-structured submit error shows retry_operation and retries cleanly into offline queue
    fireEvent.click(screen.getByTestId('cron-edit-cron-existing-99'));
    fireEvent.change(screen.getByTestId('cron-title-input'), {
      target: { value: '编辑后离线排队标题' },
    });
    fireEvent.click(screen.getByTestId('cron-save-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('cron-editor-error-banner')).toBeTruthy();
    });
    const editorRetryBtn = screen
      .getByTestId('cron-editor-error-banner')
      .querySelector('button');
    expect(editorRetryBtn?.textContent).toContain('重试操作');
    fireEvent.click(editorRetryBtn!);
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });

    // Inspect payload sent by retry -> preserved custom modelId/effort/graceWindowMs & cronId
    const secondUpsertCall = sendCommand.mock.calls[2];
    const parsedSavedJob = JSON.parse(
      (secondUpsertCall?.[1] as { job_json: string }).job_json,
    ) as CronJobSummary;
    expect(parsedSavedJob.cronId).toBe('cron-existing-99');
    expect(parsedSavedJob.payload.triple).toEqual({
      harness: 'codex',
      modelId: 'gpt-5.4',
      effort: 'xhigh',
    });
    expect(parsedSavedJob.payload.graceWindowMs).toBe(7_200_000);

    // 4. Rerender with offline queue item -> revoke it -> editor MUST reopen with targetCronId='cron-existing-99'
    const offlineEditItem: OfflineQueueItem = {
      clientCmdId: 'cmd-offline-edit-1',
      hostId: 'host-s28',
      summaryLabel: '保存本地定时任务：编辑后离线排队标题',
      byteLen: 512,
      createdAtMs: Date.now(),
      expiresAtMs: Date.now() + 86_400_000,
      taskId: null,
    };
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[existingJob]}
              cronJobsLoading={false}
              offlineQueueItems={[offlineEditItem]}
              onRefreshCronJobs={onRefreshCronJobs}
              onRevokeOfflineCommand={onRevokeOffline}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    await act(async () => {
      fireEvent.click(screen.getByTestId('cron-offline-revoke-cmd-offline-edit-1'));
    });
    expect(screen.getByTestId('cron-job-editor-overlay')).toBeTruthy();
    expect(screen.getByText('编辑本地定时任务')).toBeTruthy();
    fireEvent.click(screen.getByTestId('cron-save-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });
    const resubmitJob = JSON.parse(
      (sendCommand.mock.calls[3]?.[1] as { job_json: string }).job_json,
    ) as CronJobSummary;
    expect(resubmitJob.cronId).toBe('cron-existing-99');

    // 5. Subsequent manual trial MUST NOT match stale recentRuns[0] ('run-1') when unrelated refresh arrives
    fireEvent.click(screen.getByTestId('cron-trigger-now-cron-existing-99'));
    await waitFor(() => {
      expect(sendCommand).toHaveBeenCalledTimes(5);
    });
    // Unrelated update with SAME recentRuns[0].runId ('run-1') must NOT trigger trial banner
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[{ ...existingJob, runCount: existingJob.runCount }]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={onRefreshCronJobs}
              onRevokeOfflineCommand={onRevokeOffline}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.queryByTestId('cron-trial-success-banner')).toBeNull();

    // New run arrives ('run-2') -> NOW trial banner shows with taskId 'task-cron-run-2'
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[
                {
                  ...existingJob,
                  runCount: existingJob.runCount + 1,
                  payload: {
                    ...existingJob.payload,
                    recentRuns: [
                      {
                        runId: 'run-2',
                        cronId: 'cron-existing-99',
                        taskId: 'task-cron-run-2',
                        triggerKind: 'manual_trial',
                        coalescedMissedCount: 0,
                        firedAtMs: Date.now(),
                      },
                      ...existingJob.payload.recentRuns,
                    ],
                  },
                },
              ]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={onRefreshCronJobs}
              onRevokeOfflineCommand={onRevokeOffline}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('cron-trial-success-banner')).toBeTruthy();
  });

  it('recovers non-retryable row errors (INVALID_CRON_SCHEDULE / WORKSPACE_MAIN_DIR_BUSY) by opening editor, and clears old cronId draft on save-as-new conflict resolution', async () => {
    localStorage.clear();
    const sendCommand = vi
      .fn()
      // 1. Toggle exhausted job ON -> INVALID_CRON_SCHEDULE
      .mockRejectedValueOnce({
        code: 'INVALID_CRON_SCHEDULE',
        hostId: 'MacBook-Pro',
        harness: null,
        summary: '该定时任务已达到最大执行次数上限，请编辑调高或清空最大次数后再启用',
        recovery: { kind: 'focus_invalid_field', label: '定位错误字段' },
      })
      // 2. Trigger MainDir job while busy -> WORKSPACE_MAIN_DIR_BUSY
      .mockRejectedValueOnce({
        code: 'WORKSPACE_MAIN_DIR_BUSY',
        hostId: 'MacBook-Pro',
        harness: null,
        summary: '当前主目录已有活跃写任务，请切换隔离 Worktree 启动',
        recovery: { kind: 'switch_to_worktree', label: '改为隔离 Worktree 启动' },
      })
      // 3. Save-as-new after remote conflict succeeds
      .mockResolvedValueOnce({ clientCmdId: 'cmd-save-as-new', queuedOffline: false });

    const bridge = makeMockBridge({ sendCommand });
    const exhaustedJob = makeCronJob({
      cronId: 'cron-exhausted',
      enabled: false,
      maxRuns: 2,
      runCount: 2,
      payload: {
        ...makeCronJob().payload,
        title: '达到上限的规则',
        workMode: 'main_dir',
        recentRuns: [],
      },
    });

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[exhaustedJob]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => 'removed'}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // 1. INVALID_CRON_SCHEDULE on toggle -> recovery opens editor with exhausted max_runs highlighted (no repeat toggle RPC)
    fireEvent.click(screen.getByTestId('cron-toggle-cron-exhausted'));
    await waitFor(() => {
      expect(screen.getByTestId('cron-panel-error-banner')).toBeTruthy();
    });
    const invalidRecoverBtn = screen
      .getByTestId('cron-panel-error-banner')
      .querySelector('button');
    fireEvent.click(invalidRecoverBtn!);
    expect(screen.getByTestId('cron-job-editor-overlay')).toBeTruthy();
    expect(sendCommand).toHaveBeenCalledTimes(1);
    expect(
      screen.getAllByText(/已运行 2 次，启用前请将最大执行次数调至/).length,
    ).toBeGreaterThanOrEqual(1);

    // Discard editor cleanly
    fireEvent.click(screen.getByTestId('cron-editor-cancel-btn'));
    fireEvent.click(screen.getByTestId('overlay-dirty-discard'));
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });

    // 2. WORKSPACE_MAIN_DIR_BUSY on trigger -> recovery opens editor pre-switched to workMode='worktree' (no repeat trigger RPC)
    fireEvent.click(screen.getByTestId('cron-trigger-now-cron-exhausted'));
    await waitFor(() => {
      expect(screen.getByTestId('cron-panel-error-banner')).toBeTruthy();
    });
    const busyRecoverBtn = screen
      .getByTestId('cron-panel-error-banner')
      .querySelector('button');
    fireEvent.click(busyRecoverBtn!);
    expect(screen.getByTestId('cron-job-editor-overlay')).toBeTruthy();
    expect(sendCommand).toHaveBeenCalledTimes(2);
    expect(
      screen.getByTestId('cron-workmode-worktree').getAttribute('aria-checked'),
    ).toBe('true');

    // Discard editor cleanly
    fireEvent.click(screen.getByTestId('cron-editor-cancel-btn'));
    fireEvent.click(screen.getByTestId('overlay-dirty-discard'));
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });

    // 3. Edit cron-exhausted -> make dirty -> remote updates it -> click [另存为新定时任务] ->
    // old localStorage draft key MUST be removed, migrated to :new, and cleared on save!
    fireEvent.click(screen.getByTestId('cron-edit-cron-exhausted'));
    fireEvent.change(screen.getByTestId('cron-title-input'), {
      target: { value: '本地冲突草稿标题' },
    });
    fireEvent.change(screen.getByTestId('cron-max-runs-input'), {
      target: { value: '' },
    });
    expect(
      localStorage.getItem('cc-agent-cron-editor-draft-v1:host-s28:cron-exhausted'),
    ).not.toBeNull();

    const remoteUpdated = {
      ...exhaustedJob,
      payload: {
        ...exhaustedJob.payload,
        title: '远端已更新权威标题',
      },
    };
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <CronAutomationOverlay
              open
              onClose={() => {}}
              host={makeHost()}
              snapshot={makeSnapshot(true)}
              projects={[makeProject()]}
              tasks={[]}
              teamTemplates={[]}
              effectiveSettings={null}
              doctorReport={null}
              cronJobs={[remoteUpdated]}
              cronJobsLoading={false}
              offlineQueueItems={[]}
              onRefreshCronJobs={async () => {}}
              onRevokeOfflineCommand={async () => 'removed'}
              onJumpToTask={() => true}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('cron-remote-conflict-banner')).toBeTruthy();
    fireEvent.click(screen.getByTestId('cron-conflict-save-as-new-btn'));
    expect(
      localStorage.getItem('cc-agent-cron-editor-draft-v1:host-s28:cron-exhausted'),
    ).toBeNull();
    expect(
      localStorage.getItem('cc-agent-cron-editor-draft-v1:host-s28:new'),
    ).not.toBeNull();

    fireEvent.click(screen.getByTestId('cron-save-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });
    const newJobPayload = JSON.parse(
      (sendCommand.mock.calls[2]?.[1] as { job_json: string }).job_json,
    ) as CronJobSummary;
    expect(newJobPayload.cronId).toBe('');
    expect(newJobPayload.runCount).toBe(0);
    expect(localStorage.getItem('cc-agent-cron-editor-draft-v1:host-s28:new')).toBeNull();
    expect(
      localStorage.getItem('cc-agent-cron-editor-draft-v1:host-s28:cron-exhausted'),
    ).toBeNull();

    // Reopen edit on cron-exhausted -> must load authoritative remote title cleanly with isDirty === false
    fireEvent.click(screen.getByTestId('cron-edit-cron-exhausted'));
    expect((screen.getByTestId('cron-title-input') as HTMLInputElement).value).toBe(
      '远端已更新权威标题',
    );
    fireEvent.click(screen.getByTestId('cron-editor-cancel-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('cron-job-editor-overlay')).toBeNull();
    });
  });
});
