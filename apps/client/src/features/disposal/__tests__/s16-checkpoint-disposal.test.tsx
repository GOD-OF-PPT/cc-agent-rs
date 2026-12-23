import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import { createLiveClientBridge } from '../../../bridge/live-bridge';
import type {
  HostConnectionSnapshot,
  HostSummary,
  ProjectSummary,
  TaskDetail,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { EngineeringStreamView, createStreamHostCache } from '../../stream';
import { TaskDisposalOverlay } from '../TaskDisposalOverlay';
import type { StreamFixtureController } from '../../../bridge/fixture';

const HOST_ID = 'host-mac-studio-01';
const TASK_ID = 'task-s16-01';

function makeHost(online = true): HostSummary {
  return {
    hostId: HOST_ID,
    alias: 'MacBook-Pro-M4',
    osKind: 'macos',
    online,
    rttMs: online ? 0 : null,
    routeTier: online ? 'tier0_ipc' : 'offline',
    lastEventSeq: 120,
    authorizedDeviceCount: 2,
  };
}

function makeSnapshot(opts?: {
  online?: boolean;
  supportsTurnRollback?: boolean;
}): HostConnectionSnapshot {
  const online = opts?.online ?? true;
  return {
    hostId: HOST_ID,
    hostAlias: 'MacBook-Pro-M4',
    phase: online ? 'ready' : 'offline',
    routeTier: online ? 'tier0_ipc' : 'offline',
    rttUs: online ? 100 : null,
    relayReachable: true,
    lastEventSeq: 120,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: 8 * 1024 * 1024,
    clientProtocolMajor: 2,
    clientProtocolMinor: 1,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: opts?.supportsTurnRollback === false ? 0 : 1,
      supportsTurnRollback: opts?.supportsTurnRollback ?? true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: true,
    },
    statusError: null,
  };
}

function makeProject(deployCommand: string | null = 'pnpm run deploy:staging'): ProjectSummary {
  return {
    projectId: 'proj-cc-agent-rs',
    name: 'cc-agent-rs',
    repoPath: '/Users/gordon/workspace/cc-agent-rs',
    githubRepo: 'GOD-OF-PPT/cc-agent-rs',
    defaultBranch: 'main',
    safeCommands: ['cargo test'],
    deployCommand,
    maxConcurrent: 3,
    fallbackChain: [],
    createdAtMs: 1_760_000_000_000,
  };
}

function makeTask(overrides?: Partial<TaskDetail>): TaskDetail {
  return {
    hostId: HOST_ID,
    taskId: TASK_ID,
    projectId: 'proj-cc-agent-rs',
    title: '实现 Turn 检查点与 5 策略交付收尾',
    workMode: 'worktree',
    status: 'paused_standby',
    lastTurnSeq: 2,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s16-checkpoint-disposal',
    baseBranch: 'main',
    worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-cc-agent-rs/task-s16-01',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_000_000,
    ...overrides,
  };
}

function getStreamFixture(): StreamFixtureController {
  const ctrl = (window as unknown as { __CC_STREAM_FIXTURE__?: StreamFixtureController })
    .__CC_STREAM_FIXTURE__;
  if (!ctrl) throw new Error('Stream fixture controller not initialized');
  return ctrl;
}

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  cleanup();
});

describe('S-16 Single-Turn Private Checkpoint Rollback & 5-Policy Task Disposal', () => {
  it('executes clean Arm-to-Confirm rollback with B-05 disclosure, collapses attempt, and restores prompt + @mentions + images', async () => {
    const bridge = createFixtureBridge();
    const ctrl = getStreamFixture();
    const hostCache = createStreamHostCache();

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot({ online: true, supportsTurnRollback: true })}
              taskId={TASK_ID}
              task={makeTask()}
              hostCache={hostCache}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    ctrl.seedScenario('scenario-16-rollback-clean-and-external-drift', { taskId: TASK_ID });

    const rollbackBtn = await screen.findByTestId('turn-rollback-btn-2');
    fireEvent.click(rollbackBtn);

    // B-05 local-files-only disclosure is explicitly rendered before confirmation
    const confirmCard = await screen.findByTestId('rollback-confirm-card');
    expect(confirmCard.textContent).toContain('B-05');
    expect(confirmCard.textContent).toContain('不会撤销');

    // Arm-to-Confirm requires two clicks
    const confirmBtn = screen.getByTestId('rollback-confirm-btn');
    fireEvent.click(confirmBtn);
    expect(confirmBtn.textContent).toContain('再次点击确认回滚');

    // Second click executes rollback
    fireEvent.click(confirmBtn);

    const rolledGroupToggle = await screen.findByTestId('rolled-back-attempt-toggle-2');
    expect(rolledGroupToggle.textContent).toContain('已回滚的尝试（点击展开原记录）');

    // Calm restored banner + original prompt, @mention, and image attachment restored into Composer
    const restoredBanner = await screen.findByTestId('rollback-restored-banner');
    expect(restoredBanner.textContent).toContain('已回滚至第 2 轮前');
    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    expect(textarea.value).toBe('补齐 External Drift Guard 与 5 策略交付收尾逻辑');
    expect(screen.getByTestId('composer-mention-chip').textContent).toContain('disposal.rs');
    expect(screen.getAllByTestId('composer-image-chip').length).toBe(1);

    // Expand collapsed rolled-back attempt read-only (< 16 ms) and verify nested child toggle is genuinely interactive (CS-02 V-1)
    fireEvent.click(rolledGroupToggle);
    const body = await screen.findByTestId('rolled-back-attempt-body-2');
    expect(body.textContent).toContain('补齐 External Drift Guard 与 5 策略交付收尾逻辑');
    const nestedEditToggle = body.querySelector<HTMLButtonElement>('[data-testid="file-edit-toggle-btn"]');
    expect(nestedEditToggle).toBeTruthy();
    expect(nestedEditToggle?.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(nestedEditToggle!);
    expect(nestedEditToggle?.getAttribute('aria-expanded')).toBe('true');

    // Sequential rollback of Turn 1 wraps Turn 2's rolled_back_group inside Turn 1 without dropping history (Spec R2 #2)
    fireEvent.click(screen.getByTestId('turn-rollback-btn-1'));
    const confirmCard1 = await screen.findByTestId('rollback-confirm-card');
    expect(confirmCard1.textContent).toContain('第 1 轮');
    const confirmBtn1 = screen.getByTestId('rollback-confirm-btn');
    fireEvent.click(confirmBtn1);
    fireEvent.click(confirmBtn1);
    const rolledGroup1Toggle = await screen.findByTestId('rolled-back-attempt-toggle-1');
    fireEvent.click(rolledGroup1Toggle);
    const body1 = await screen.findByTestId('rolled-back-attempt-body-1');
    const nestedTurn2Toggle = body1.querySelector<HTMLButtonElement>(
      '[data-testid="rolled-back-attempt-toggle-2"]',
    );
    expect(nestedTurn2Toggle).toBeTruthy();
    // Turn 2 was previously expanded (`aria-expanded="true"`), so toggling collapses then re-expands cleanly
    expect(nestedTurn2Toggle?.getAttribute('aria-expanded')).toBe('true');
    expect(body1.textContent).toContain('补齐 External Drift Guard 与 5 策略交付收尾逻辑');
    fireEvent.click(nestedTurn2Toggle!);
    expect(nestedTurn2Toggle?.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(nestedTurn2Toggle!);
    expect(nestedTurn2Toggle?.getAttribute('aria-expanded')).toBe('true');
    expect(body1.textContent).toContain('补齐 External Drift Guard 与 5 策略交付收尾逻辑');
  });

  it('protects unsent Composer draft on rollback with [覆盖输入框] and [追加到当前草稿后] choices (CS-07)', async () => {
    const bridge = createFixtureBridge();
    const ctrl = getStreamFixture();

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot({ online: true })}
              taskId={TASK_ID}
              task={makeTask()}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    ctrl.seedScenario('scenario-16-rollback-clean-and-external-drift', { taskId: TASK_ID });
    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '我正在起草的新需求说明' } });

    const rollbackBtn = await screen.findByTestId('turn-rollback-btn-2');
    fireEvent.click(rollbackBtn);
    const confirmBtn = await screen.findByTestId('rollback-confirm-btn');
    fireEvent.click(confirmBtn);
    fireEvent.click(confirmBtn);

    const guardBar = await screen.findByTestId('rollback-dirty-draft-guard');
    expect(guardBar.textContent).toContain('未发新草稿');
    // Unsent draft must NOT have been clobbered yet
    expect(textarea.value).toBe('我正在起草的新需求说明');

    // Choose [追加到当前草稿后]
    fireEvent.click(screen.getByTestId('rollback-draft-append-btn'));
    await waitFor(() => {
      expect(textarea.value).toContain('我正在起草的新需求说明');
      expect(textarea.value).toContain('补齐 External Drift Guard 与 5 策略交付收尾逻辑');
    });
  });

  it('handles ROLLBACK_EXTERNAL_DRIFT with drifted file list and [仅回滚其余文件（保留我的手改）]', async () => {
    const bridge = createFixtureBridge();
    const ctrl = getStreamFixture();

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot({ online: true })}
              taskId={TASK_ID}
              task={makeTask()}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    ctrl.seedScenario('scenario-16-rollback-clean-and-external-drift', { taskId: TASK_ID });
    ctrl.setExternalDriftFiles(
      ['crates/cc-engine/src/checkpoint.rs', 'crates/cc-engine/src/disposal.rs'],
      TASK_ID,
    );

    // Trigger via `/undo` slash command in Group 1
    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '/undo', selectionStart: 5 } });
    const undoOption = await screen.findByTestId('slash-option-undo');
    fireEvent.click(undoOption);

    const confirmBtn = await screen.findByTestId('rollback-confirm-btn');
    fireEvent.click(confirmBtn);
    fireEvent.click(confirmBtn);

    // External Drift Guard triggers cleanly with both files listed and dual strategy buttons
    const driftCard = await screen.findByTestId('rollback-drift-card');
    expect(driftCard.textContent).toContain('检测到你在外部编辑器修改了 2 个文件');
    const items = screen.getAllByTestId('rollback-drifted-file-item');
    expect(items.length).toBe(2);

    // ForceOverwriteAll requires Arm-to-Confirm
    const forceBtn = screen.getByTestId('rollback-force-overwrite-btn');
    fireEvent.click(forceBtn);
    expect(forceBtn.textContent).toContain('再次点击确认强制全量回滚');

    // Choose safe KeepExternalEdits
    fireEvent.click(screen.getByTestId('rollback-keep-external-btn'));
    const rolledToggle = await screen.findByTestId('rolled-back-attempt-toggle-2');
    expect(rolledToggle.textContent).toContain('保留 2 个手改');
  });

  it('hides rollback buttons and /undo when supportsTurnRollback is false (FD-6 §6.3) and disables >10-turn expired checkpoints', async () => {
    const bridge = createFixtureBridge();
    const ctrl = getStreamFixture();

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot({ online: true, supportsTurnRollback: false })}
              taskId={TASK_ID}
              task={makeTask()}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    ctrl.seedScenario('scenario-16-rollback-clean-and-external-drift', { taskId: TASK_ID });

    await screen.findAllByTestId('stream-user-anchor');
    expect(screen.queryByTestId('turn-rollback-btn-2')).toBeNull();
    expect(screen.queryByTestId('turn-rollback-btn-1')).toBeNull();

    const textarea = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '/', selectionStart: 1 } });
    const popover = await screen.findByTestId('slash-popover');
    expect(popover.textContent).not.toContain('/undo');

    // When Host supports rollback but Turn 1 checkpoint is explicitly expired (`available: false`), disable with exact reason
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <EngineeringStreamView
              host={makeHost(true)}
              snapshot={makeSnapshot({ online: true, supportsTurnRollback: true })}
              taskId={TASK_ID}
              task={makeTask({
                checkpoints: [
                  { turnSeq: 1, available: false, oversizedSkippedCount: 0, createdAtMs: 1_760_000_000_000 },
                  { turnSeq: 2, available: true, oversizedSkippedCount: 0, createdAtMs: 1_760_000_001_000 },
                ],
              })}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const expiredBtn = await screen.findByTestId('turn-rollback-btn-1');
    expect((expiredBtn as HTMLButtonElement).disabled).toBe(true);
    const descId = expiredBtn.getAttribute('aria-describedby');
    expect(descId).toBeTruthy();
    expect(document.getElementById(descId as string)?.textContent).toContain('仅保留最近 10 轮文件快照');
  });

  it('never enqueues rollback_turn or dispose_task into Sealed Offline Mailbox on live-bridge (State 5 Guarded)', async () => {
    const live = createLiveClientBridge();
    await expect(
      live.sendCommand(
        'host-offline-01',
        { type: 'rollback_turn', task_id: TASK_ID, target_turn_seq: 1, strategy: 'clean' },
        { preferOfflineMailbox: true },
      ),
    ).rejects.toMatchObject({
      code: 'PAIRING_HOST_UNREACHABLE',
      summary: '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付',
    });

    await expect(
      live.sendCommand(
        'host-offline-01',
        { type: 'dispose_task', task_id: TASK_ID, policy: 'create_pr' },
        { preferOfflineMailbox: true },
      ),
    ).rejects.toMatchObject({
      code: 'PAIRING_HOST_UNREACHABLE',
      summary: '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付',
    });
  });

  it('TaskDisposalOverlay supports pr_url, gh-less compare_url fallback, merge conflict auto-resolve, and hides IDE button on mobile (B-01)', async () => {
    const bridge = createFixtureBridge();
    const ctrl = getStreamFixture();
    const onClose = vi.fn();
    const onDispatchConflict = vi.fn();
    const onOpenDoctor = vi.fn();

    ctrl.seedScenario('scenario-16-create-pr-and-compare-fallback', { taskId: TASK_ID });

    // 1. `create_pr` with `gh` available -> returns `pr_url`
    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <TaskDisposalOverlay
              open
              onClose={onClose}
              hostId={HOST_ID}
              hostAlias="MacBook-Pro-M4"
              project={makeProject()}
              task={makeTask()}
              isOffline={false}
              isMobile={false}
              streamRunning={false}
              diffChangedFileCount={2}
              onOpenHostDoctor={onOpenDoctor}
              onDispatchConflictResolutionTurn={onDispatchConflict}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('disposal-inheritance-note').textContent).toContain('create_pr');
    fireEvent.click(screen.getByTestId('disposal-confirm-btn'));
    const prBtn = await screen.findByTestId('disposal-open-pr-btn');
    expect(prBtn.textContent).toContain('打开 PR 页面');
    expect(screen.getByTestId('disposal-result-url').textContent).toContain('/pull/116');

    // 2. Re-open with `gh` unavailable -> deterministic Compare PR URL fallback
    ctrl.setGhAuthAvailable(false);
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <TaskDisposalOverlay
              open={false}
              onClose={onClose}
              hostId={HOST_ID}
              hostAlias="MacBook-Pro-M4"
              project={makeProject()}
              task={makeTask()}
              isOffline={false}
              isMobile={false}
              streamRunning={false}
              diffChangedFileCount={2}
              onOpenHostDoctor={onOpenDoctor}
              onDispatchConflictResolutionTurn={onDispatchConflict}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <TaskDisposalOverlay
              open
              onClose={onClose}
              hostId={HOST_ID}
              hostAlias="MacBook-Pro-M4"
              project={makeProject()}
              task={makeTask()}
              isOffline={false}
              isMobile={false}
              streamRunning={false}
              diffChangedFileCount={2}
              onOpenHostDoctor={onOpenDoctor}
              onDispatchConflictResolutionTurn={onDispatchConflict}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('disposal-confirm-btn'));
    const compareBtn = await screen.findByTestId('disposal-open-compare-btn');
    expect(compareBtn.textContent).toContain('一键打开预填 Compare PR 页面');
    expect(screen.getByTestId('disposal-result-url').textContent).toContain('/compare/');

    // 3. Mobile merge conflict hides `[在外部 IDE 中打开处理]` (`B-01`) and dispatches rebase prompt
    ctrl.setNextMergeConflictFiles(
      ['crates/cc-engine/src/stream_pump.rs', 'apps/client/src/features/stream/EngineeringStreamView.tsx'],
      TASK_ID,
    );
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <TaskDisposalOverlay
              open={false}
              onClose={onClose}
              hostId={HOST_ID}
              hostAlias="MacBook-Pro-M4"
              project={makeProject()}
              task={makeTask()}
              isOffline={false}
              isMobile
              streamRunning={false}
              diffChangedFileCount={2}
              onOpenHostDoctor={onOpenDoctor}
              onDispatchConflictResolutionTurn={onDispatchConflict}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <BridgeProvider bridge={bridge}>
            <TaskDisposalOverlay
              open
              onClose={onClose}
              hostId={HOST_ID}
              hostAlias="MacBook-Pro-M4"
              project={makeProject()}
              task={makeTask()}
              isOffline={false}
              isMobile
              streamRunning={false}
              diffChangedFileCount={2}
              onOpenHostDoctor={onOpenDoctor}
              onDispatchConflictResolutionTurn={onDispatchConflict}
            />
          </BridgeProvider>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('disposal-policy-merge'));
    fireEvent.click(screen.getByTestId('disposal-confirm-btn'));

    await screen.findByTestId('disposal-conflict-banner');
    expect(screen.getAllByTestId('disposal-conflict-file-item').length).toBe(2);
    expect(screen.queryByTestId('disposal-open-ide-btn')).toBeNull();

    fireEvent.click(screen.getByTestId('disposal-auto-resolve-btn'));
    expect(onDispatchConflict).toHaveBeenCalledTimes(1);
    expect(onDispatchConflict.mock.calls[0]?.[0]).toContain('git rebase main');
    expect(onDispatchConflict.mock.calls[0]?.[0]).toContain('crates/cc-engine/src/stream_pump.rs');
  });
});
