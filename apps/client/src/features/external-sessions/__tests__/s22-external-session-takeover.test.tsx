import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge, type PairingFixtureController } from '../../../bridge/fixture-bridge';
import { createLiveClientBridge } from '../../../bridge/live-bridge';
import type {
  ExternalSessionSummary,
  TaskDetail,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  applyLiveEventBatch,
  createEmptyStreamState,
  EngineeringStreamView,
} from '../../stream';
import { TaskWorkspaceHeader } from '../../tasks';
import {
  ExternalSessionPreviewOverlay,
  ExternalSessionsRailSection,
} from '../index';

function getFixture(): PairingFixtureController {
  return (
    window as unknown as {
      __CC_PAIRING_FIXTURE__: PairingFixtureController;
    }
  ).__CC_PAIRING_FIXTURE__;
}

function makeTask(overrides?: Partial<TaskDetail>): TaskDetail {
  return {
    hostId: 'host-mac-studio-01',
    taskId: 'task-ext-001',
    projectId: 'proj-01',
    title: '接管外部会话 · codex-ext-77',
    workMode: 'main_dir',
    status: 'paused_standby',
    lastTurnSeq: 0,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'keep_worktree',
    branchName: 'feat/auth-refresh',
    baseBranch: 'feat/auth-refresh',
    worktreePath: '/Users/gordon/workspace/cc-agent-rs',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    externalTakeover: {
      externalId: 'codex-ext-77',
      harness: 'codex',
      released: false,
      resumeCommand: 'codex resume codex-ext-77',
      syncedCursorBytes: 4096,
    },
    createdAtMs: Date.now() - 10_000,
    updatedAtMs: Date.now(),
    ...overrides,
  };
}

describe('S-22 External CLI Session Discovery, Lock Guard, Takeover/Release & Delta Sync', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('State 1 (Empty) & State 2/4 (Scan loading & >5s cancel-only escape without offline mailbox)', () => {
    const onRefresh = vi.fn();
    const onCancel = vi.fn();
    const onSelect = vi.fn();

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExternalSessionsRailSection
            hostId="host-a"
            hostAlias="MacBook-Pro-M4"
            sessions={[]}
            scanPhase="idle"
            scanError={null}
            isOffline={false}
            onRefreshScan={onRefresh}
            onCancelScan={onCancel}
            onSelectSession={onSelect}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Collapsed by default when empty (S-22 §二 State 1: expands on click to show EmptyState + online CTA)
    expect(screen.queryByTestId('external-sessions-empty')).toBeNull();
    fireEvent.click(screen.getByTestId('external-sessions-toggle'));
    expect(screen.getByTestId('external-sessions-empty').textContent).toContain(
      '暂未发现本机外部终端会话，在终端启动 Codex / Claude / Droid / AGY 后点击刷新即可接管',
    );
    fireEvent.click(screen.getByTestId('empty-state-cta'));
    expect(onRefresh).toHaveBeenCalledTimes(1);

    // CS-07 cross-host reset: switching hostId resets userToggled & expanded cleanly
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExternalSessionsRailSection
            hostId="host-b"
            hostAlias="Win11-Workstation"
            sessions={[]}
            scanPhase="idle"
            scanError={null}
            isOffline={false}
            onRefreshScan={onRefresh}
            onCancelScan={onCancel}
            onSelectSession={onSelect}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.queryByTestId('external-sessions-empty')).toBeNull();
    fireEvent.click(screen.getByTestId('external-sessions-toggle'));

    // Loading inline stage (150ms–5s)
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExternalSessionsRailSection
            hostId="host-b"
            hostAlias="Win11-Workstation"
            sessions={[]}
            scanPhase="inline"
            scanError={null}
            isOffline={false}
            onRefreshScan={onRefresh}
            onCancelScan={onCancel}
            onSelectSession={onSelect}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('external-sessions-scan-inline').textContent).toContain(
      '正在零拷贝扫描并脱敏外部会话日志…',
    );

    // Stalled (>5s): cancel-only escape hatch, NEVER queues offline
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExternalSessionsRailSection
            hostId="host-b"
            hostAlias="Win11-Workstation"
            sessions={[]}
            scanPhase="stalled"
            scanError={null}
            isOffline={false}
            onRefreshScan={onRefresh}
            onCancelScan={onCancel}
            onSelectSession={onSelect}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    const stalled = screen.getByTestId('external-sessions-scan-stalled');
    expect(stalled.textContent).toContain('取消并恢复');
    expect(stalled.textContent).not.toContain('离线信箱');
    fireEvent.click(screen.getByTestId('external-sessions-scan-cancel-btn'));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it('State 3 (Ready), State 6 (EXTERNAL_SESSION_LOCKED readonly preview + refresh unlock), & TOCTOU race lock guard', async () => {
    const bridge = createFixtureBridge();
    const fixture = getFixture();
    fixture.seedPairedState();
    fixture.setExternalScanLatencyMs(0);
    fixture.setExternalActionLatencyMs(0);

    const fakeSecret = `${'sk-' + 'ant-'}api03-UnitPreviewSecret998877`;
    const lockedSummary: ExternalSessionSummary = {
      externalId: 'claude-ext-locked',
      harness: 'claude',
      repoPath: '/Users/gordon/workspace/cc-agent-rs',
      branchName: 'feat/auth-refresh',
      title: '修复 JWT refresh 锁竞态',
      messageCount: 18,
      byteLen: 14_336,
      updatedAtMs: Date.now() - 180_000,
      lockedByExternal: true,
      takenOverTaskId: null,
    };

    fixture.seedExternalSessions([
      {
        summary: lockedSummary,
        entries: [
          { role: 'user', text: `请排查 token=${fakeSecret}`, tsMs: Date.now() - 200_000 },
          { role: 'assistant', text: '已定位并发锁问题，建议引入单飞行锁。', tsMs: Date.now() - 180_000 },
        ],
      },
    ]);

    const onLockUpdated = vi.fn();
    const onTakeover = vi.fn();
    const onClose = vi.fn();

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <ExternalSessionPreviewOverlay
              open
              hostId="host-mac-studio-01"
              hostAlias="MacBook-Pro-M4"
              session={lockedSummary}
              isOffline={false}
              onClose={onClose}
              onLockStateUpdated={onLockUpdated}
              onTakeoverSucceeded={onTakeover}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Redacted readonly preview + EXTERNAL_SESSION_LOCKED banner + guarded primary CTA
    await waitFor(() => {
      expect(screen.getByTestId('external-preview-entries').textContent).toContain('[REDACTED]');
    });
    expect(screen.getByTestId('external-preview-entries').textContent).not.toContain(fakeSecret);
    expect(screen.getByTestId('external-preview-locked-banner').textContent).toContain(
      '原终端仍在使用该会话，已切换为只读预览以防冲突',
    );
    const takeoverBtn = screen.getByTestId('external-preview-takeover-btn') as HTMLButtonElement;
    expect(takeoverBtn.disabled).toBe(true);

    // Release external terminal lock -> click [刷新锁状态] -> unlocks!
    fixture.setExternalSessionLocked('claude-ext-locked', false);
    const refreshBtn = screen.getByRole('button', { name: '刷新锁状态' });
    fireEvent.click(refreshBtn);

    await waitFor(() => {
      expect(screen.queryByTestId('external-preview-locked-banner')).toBeNull();
      expect((screen.getByTestId('external-preview-takeover-btn') as HTMLButtonElement).disabled).toBe(
        false,
      );
    });

    // TOCTOU race: original terminal re-acquires lock right as takeover fires -> immediately returns EXTERNAL_SESSION_LOCKED!
    fixture.setForceRaceLockOnNextTakeover('claude-ext-locked');
    fireEvent.click(screen.getByTestId('external-preview-takeover-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('external-preview-locked-banner').textContent).toContain(
        '原终端仍在使用该会话，已切换为只读预览以防冲突',
      );
    });
    expect(onTakeover).not.toHaveBeenCalled();

    // Clear lock and succeed!
    fixture.setExternalSessionLocked('claude-ext-locked', false);
    fireEvent.click(screen.getByRole('button', { name: '刷新锁状态' }));
    await waitFor(() => {
      expect((screen.getByTestId('external-preview-takeover-btn') as HTMLButtonElement).disabled).toBe(
        false,
      );
    });
    fireEvent.click(screen.getByTestId('external-preview-takeover-btn'));
    await waitFor(() => {
      expect(onTakeover).toHaveBeenCalledTimes(1);
    });
  });

  it('State 5 & 7 (Offline Guard): takeover_external_session NEVER queues in offline mailbox in live-bridge or UI', async () => {
    const live = createLiveClientBridge();
    await expect(
      live.sendCommand(
        'host-offline-01',
        {
          type: 'takeover_external_session',
          external_id: 'codex-offline-1',
          harness: 'codex',
        },
        { preferOfflineMailbox: true },
      ),
    ).rejects.toMatchObject({
      code: 'PAIRING_HOST_UNREACHABLE',
      summary: '宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管',
    });

    const summary: ExternalSessionSummary = {
      externalId: 'codex-offline-1',
      harness: 'codex',
      repoPath: '/Users/gordon/workspace/cc-agent-rs',
      branchName: 'main',
      title: 'Offline test',
      messageCount: 4,
      byteLen: 2048,
      updatedAtMs: Date.now() - 60_000,
      lockedByExternal: false,
      takenOverTaskId: null,
    };

    const previewSpy = vi.spyOn(live, 'previewExternalSession');
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={live}>
            <ExternalSessionPreviewOverlay
              open
              hostId="host-offline-01"
              hostAlias="MacBook-Pro-M4"
              session={summary}
              isOffline
              onClose={() => {}}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('external-preview-offline-banner').textContent).toContain(
      '宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管',
    );
    // Must NOT fire a doomed preview fetch or render a duplicate load-error banner while offline!
    expect(previewSpy).not.toHaveBeenCalled();
    expect(screen.queryByTestId('external-preview-load-error')).toBeNull();
    const btn = screen.getByTestId('external-preview-takeover-btn') as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
  });

  it('TaskWorkspaceHeader release control, released resume card copy/PTY prefill, and running-turn guard', async () => {
    const onRelease = vi.fn(async () => ({ queuedOffline: false }));
    const onSync = vi.fn(async () => ({ queuedOffline: false }));
    const onOpenPty = vi.fn();

    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    });

    const runningTask = makeTask({ status: 'running' });
    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={runningTask}
            hostAlias="MacBook-Pro-M4"
            cancelling={false}
            cancelError={null}
            onCancelTask={() => {}}
            onRetryCancelTask={() => {}}
            isTurnRunning
            onReleaseExternalSession={onRelease}
            onSyncExternalSessionDelta={onSync}
            onOpenTerminalRelogin={onOpenPty}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Running turn guards [释放回本地终端 CLI]
    expect(
      (screen.getByTestId('task-header-release-external-btn') as HTMLButtonElement).disabled,
    ).toBe(true);

    // Idle turn allows release
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={makeTask({ status: 'paused_standby' })}
            hostAlias="MacBook-Pro-M4"
            cancelling={false}
            cancelError={null}
            onCancelTask={() => {}}
            onRetryCancelTask={() => {}}
            isTurnRunning={false}
            onReleaseExternalSession={onRelease}
            onSyncExternalSessionDelta={onSync}
            onOpenTerminalRelogin={onOpenPty}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    fireEvent.click(screen.getByTestId('task-header-release-external-btn'));
    await waitFor(() => expect(onRelease).toHaveBeenCalledTimes(1));

    // Released state shows resume command card + copy feedback + Desktop [在内置终端打开] + [同步外部增量]
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <TaskWorkspaceHeader
            task={makeTask({
              externalTakeover: {
                externalId: 'codex-ext-77',
                harness: 'codex',
                released: true,
                resumeCommand: 'codex resume codex-ext-77',
                syncedCursorBytes: 4096,
              },
            })}
            hostAlias="MacBook-Pro-M4"
            cancelling={false}
            cancelError={null}
            onCancelTask={() => {}}
            onRetryCancelTask={() => {}}
            isTurnRunning={false}
            isMobile={false}
            onReleaseExternalSession={onRelease}
            onSyncExternalSessionDelta={onSync}
            onOpenTerminalRelogin={onOpenPty}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('external-resume-command-text').textContent).toContain(
      'codex resume codex-ext-77',
    );
    expect(
      screen.getByTestId('external-resume-command-text').getAttribute('translate'),
    ).toBe('no');

    fireEvent.click(screen.getByTestId('external-copy-resume-btn'));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith('codex resume codex-ext-77');
      expect(screen.getByTestId('external-copy-resume-btn').textContent).toContain('已复制');
    });

    fireEvent.click(screen.getByTestId('external-open-in-pty-btn'));
    expect(onOpenPty).toHaveBeenCalledWith('codex resume codex-ext-77');

    fireEvent.click(screen.getByTestId('external-released-sync-delta-btn'));
    await waitFor(() => expect(onSync).toHaveBeenCalledTimes(1));
  });

  it('streamReducer & EngineeringStreamView render external_session_synced delta entries with 0 duplicates on replay', async () => {
    const base = createEmptyStreamState();
    const env = {
      hostId: 'host-mac-studio-01',
      eventSeq: 901,
      projectId: 'proj-01',
      taskId: 'task-ext-001',
      sessionId: 'sess-ext-001',
      tsMs: Date.now(),
      causalityCmdId: 'cmd-sync-1',
      event: {
        kind: 'external_session_synced' as const,
        external_id: 'codex-ext-77',
        harness: 'codex' as const,
        locked_by_external: false,
        delta_items: 2,
        released: false,
        resume_command: 'codex resume codex-ext-77',
        appended_entries: [
          { role: 'user', text: '外部终端第 1 轮追加问题', tsMs: null },
          { role: 'assistant', text: '外部终端第 1 轮脱敏回答', tsMs: null },
        ],
      },
    };
    const afterOnce = applyLiveEventBatch(base, [env], 'MacBook-Pro-M4');
    const afterReplay = applyLiveEventBatch(afterOnce, [env], 'MacBook-Pro-M4');
    expect(afterReplay.blocks).toHaveLength(1);
    const block = afterReplay.blocks[0];
    expect(block?.kind).toBe('external_sync_banner');
    if (block?.kind === 'external_sync_banner') {
      expect(block.deltaItems).toBe(2);
      expect(block.appendedEntries).toHaveLength(2);
    }

    // Verify end-to-end rendering in EngineeringStreamView
    const bridge = createFixtureBridge();
    const fixture = getFixture();
    fixture.seedPairedState();
    fixture.setExternalScanLatencyMs(0);
    fixture.setExternalActionLatencyMs(0);
    fixture.seedExternalSessions([
      {
        summary: {
          externalId: 'codex-ext-88',
          harness: 'codex',
          repoPath: '/Users/gordon/workspace/cc-agent-rs',
          branchName: 'feat/delta',
          title: '差量追平验证',
          messageCount: 2,
          byteLen: 2048,
          updatedAtMs: Date.now(),
          lockedByExternal: false,
        },
        entries: [
          { role: 'user', text: '初始问题', tsMs: null },
          { role: 'assistant', text: '初始回复', tsMs: null },
        ],
      },
    ]);

    await bridge.sendCommand('host-mac-studio-01', {
      type: 'takeover_external_session',
      external_id: 'codex-ext-88',
      harness: 'codex',
    });
    const tasks = await bridge.listTasks('host-mac-studio-01');
    const takenTask = tasks[0]!;
    const hosts = await bridge.listHosts();
    const snap = await bridge.getConnectionSnapshot('host-mac-studio-01');

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={hosts[0]!}
              snapshot={snap}
              taskId={takenTask.taskId}
              task={takenTask}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Append 2 new entries externally and trigger sync_external_session_delta
    fixture.appendExternalSessionEntries('codex-ext-88', [
      { role: 'user', text: '回到原终端新增的第 1 句', tsMs: null },
      { role: 'assistant', text: '回到原终端新增的第 1 条回答', tsMs: null },
    ]);

    await act(async () => {
      await bridge.sendCommand('host-mac-studio-01', {
        type: 'sync_external_session_delta',
        task_id: takenTask.taskId,
      });
    });

    await waitFor(() => {
      const banners = screen.getAllByTestId('stream-external-sync-banner');
      expect(
        banners.some((el) =>
          el.textContent?.includes('已从原终端差量追平 2 条新增对话，无消息断层'),
        ),
      ).toBe(true);
    });
    expect(screen.getByText('回到原终端新增的第 1 句')).toBeTruthy();
    expect(screen.getByText('回到原终端新增的第 1 条回答')).toBeTruthy();
  });

  it('Virtualizes >50 external sessions with VirtualList (ui-design-spec §7.2) and wires reconnect_now on scanError', () => {
    const manySessions: ExternalSessionSummary[] = Array.from({ length: 65 }, (_, idx) => ({
      externalId: `codex-many-${idx}`,
      harness: 'codex',
      repoPath: `/Users/gordon/workspace/repo-${idx}`,
      branchName: `feat/batch-${idx}`,
      title: `外部会话 #${idx}`,
      messageCount: idx + 1,
      byteLen: 4096,
      updatedAtMs: Date.now() - idx * 1000,
      lockedByExternal: false,
      takenOverTaskId: null,
    }));
    const onReconnect = vi.fn();

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ExternalSessionsRailSection
            hostId="host-many"
            hostAlias="MacBook-Pro-M4"
            sessions={manySessions}
            scanPhase="idle"
            scanError={{
              code: 'PAIRING_HOST_UNREACHABLE',
              hostId: 'MacBook-Pro-M4',
              harness: null,
              summary: '宿主机离线，需待宿主机恢复在线后扫描',
              recovery: { kind: 'reconnect_now', label: '立即重连' },
            }}
            isOffline
            onRefreshScan={() => {}}
            onCancelScan={() => {}}
            onSelectSession={() => {}}
            onReconnectHost={onReconnect}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('external-sessions-count-badge').textContent).toBe('65');
    // VirtualList renders only a bounded viewport slice (< 65 DOM rows mounted!)
    const renderedRows = screen.getAllByTestId(/^external-session-item-/);
    expect(renderedRows.length).toBeGreaterThan(0);
    expect(renderedRows.length).toBeLessThan(65);

    // scanError with reconnect_now invokes onReconnectHost cleanly
    fireEvent.click(screen.getByRole('button', { name: '立即重连' }));
    expect(onReconnect).toHaveBeenCalledTimes(1);
  });
});
