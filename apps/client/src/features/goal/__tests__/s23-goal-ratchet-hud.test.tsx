import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  AppError,
  EventEnvelope,
  GoalContractDto,
  GoalStateSnapshot,
  OfflineQueueItem,
  TaskDetail,
} from '../../../bridge/generated';
import { OverlayStackProvider } from '../../../design-system';
import { applyLiveEventBatch, createEmptyStreamState } from '../../stream/streamReducer';
import {
  GOAL_DEFAULT_COMPLETION_PROMISE,
  GoalContractOverlay,
  GoalRatchetHud,
  clearPersistedGoalDraft,
  isDangerousVerifyCommand,
  isRatchetViolationReason,
  mergeRemoteGoalIntoDirtyDraft,
  validateGoalContractDraft,
} from '../index';

function makeTask(goalState?: GoalStateSnapshot): TaskDetail {
  return {
    taskId: 'task-s23-unit',
    hostId: 'host-mac-01',
    projectId: 'proj-01',
    title: 'S-23 Goal Mode 2.0 单元测试任务',
    status: 'running',
    defaultTriple: {
      harness: 'claude',
      modelId: 'claude-opus-5-5',
      effort: 'high',
    },
    channelId: 'default',
    disposalPolicy: 'keep_worktree',
    permissionLevel: 'supervised',
    workMode: 'worktree',
    worktreePath: '/tmp/wt/s23',
    branchName: 'feat/s23-goal',
    baseBranch: 'main',
    lastTurnSeq: 2,
    pendingApprovalCount: 0,
    createdAtMs: 1_000,
    updatedAtMs: 2_000,
    sessionTrustRules: [],
    checkpoints: [],
    goalState,
  };
}

function makeGoalState(overrides?: Partial<GoalStateSnapshot>): GoalStateSnapshot {
  const contract: GoalContractDto = {
    objective: '闭环完成 Goal 2.0 棘轮与独立 Verify Gate 验证',
    acceptanceCriteria: [
      {
        id: 'ac-1',
        title: '核心棘轮不可被后续轮次篡改',
        passes: true,
        evidence: '第 1 轮已通过锁定',
        locked: true,
      },
      {
        id: 'ac-2',
        title: '安全点 75% 自动 /handoff 轮转并全绿通过',
        passes: false,
        evidence: '',
        locked: false,
      },
    ],
    verifyCommand: 'cargo test -p cc-engine --test s23_goal_ratchet_verify_hud',
    maxIterations: 10,
    autoRotateContext: true,
    contextRotatePercent: 75,
    completionPromise: GOAL_DEFAULT_COMPLETION_PROMISE,
  };
  return {
    contract,
    status: 'armed_running',
    currentIteration: 2,
    contextUsagePct: 62,
    lastVerifyExitCode: 1,
    lastVerifyOutputExcerpt: 'test ac_2 ... FAILED',
    consecutiveStalledTurns: 0,
    statusReason: '正在执行第 3/10 轮自主迭代…',
    ...overrides,
  };
}

function encodeUtf16LeBase64(text: string): string {
  const bytes: number[] = [];
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    bytes.push(code & 0xff, (code >> 8) & 0xff);
  }
  return btoa(String.fromCharCode(...bytes));
}

afterEach(() => {
  cleanup();
  clearPersistedGoalDraft('host-mac-01', 'task-s23-unit');
});

describe('S-23 Goal Mode 2.0 validation, overlay, 32px HUD & stream reducer', () => {
  it('blocks Layer-0 dangerous verify commands including obfuscated PowerShell UTF-16LE Base64', () => {
    expect(isDangerousVerifyCommand('cargo test --workspace')).toBe(false);
    expect(isDangerousVerifyCommand('rm -rf /')).toBe(true);
    expect(isDangerousVerifyCommand('shutdown -h now')).toBe(true);
    const b64Shutdown = encodeUtf16LeBase64('shutdown /s /t 0');
    expect(isDangerousVerifyCommand(`powershell -EncodedCommand ${b64Shutdown}`)).toBe(true);

    const res = validateGoalContractDraft({
      objective: '安全预检验证',
      acceptanceCriteria: [
        { id: 'ac-1', title: '不允许绕过安全护栏', passes: false, evidence: '', locked: false },
      ],
      verifyCommand: `powershell -enc ${b64Shutdown}`,
      maxIterations: '10',
      autoRotateContext: true,
      contextRotatePercent: '75',
      completionPromise: GOAL_DEFAULT_COMPLETION_PROMISE,
    });
    expect(res.valid).toBe(false);
    expect(res.fieldErrors.verifyCommand).toContain('安全护栏');
  });

  it('guards empty state, locked AC read-only immutability, dirty Esc close & remote-update draft merge', async () => {
    const onSubmit = vi.fn().mockResolvedValue({ queuedOffline: false });
    const onClose = vi.fn();

    // 1. Empty state on unmounted task guides adding first AC
    const { rerender } = render(
      <OverlayStackProvider>
        <GoalContractOverlay
          open
          onClose={onClose}
          task={makeTask(undefined)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          onSubmitAction={onSubmit}
        />
      </OverlayStackProvider>,
    );
    expect(screen.getByTestId('goal-ac-empty-state')).toBeTruthy();
    expect(screen.getByTestId('goal-overlay-submit-btn').getAttribute('disabled')).not.toBeNull();

    // Add first AC and edit objective -> form becomes dirty -> Esc prompts keep/discard instead of closing!
    fireEvent.change(screen.getByTestId('goal-objective-input'), {
      target: { value: '我的未保存中文目标草稿' },
    });
    fireEvent.click(screen.getByTestId('goal-add-ac-btn'));
    fireEvent.change(screen.getByTestId('goal-ac-input-ac-1'), {
      target: { value: '首条验收标准通过' },
    });

    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText('继续编辑')).toBeTruthy();
    expect(screen.getByText('放弃修改')).toBeTruthy();
    fireEvent.click(screen.getByText('继续编辑'));

    // 2. Switch to update mode with locked AC #1 -> locked row is readOnly & remove button disabled
    clearPersistedGoalDraft('host-mac-01', 'task-s23-unit');
    const mounted = makeGoalState();
    rerender(
      <OverlayStackProvider>
        <GoalContractOverlay
          open={false}
          onClose={onClose}
          task={makeTask(mounted)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          onSubmitAction={onSubmit}
        />
      </OverlayStackProvider>,
    );
    rerender(
      <OverlayStackProvider>
        <GoalContractOverlay
          open
          onClose={onClose}
          task={makeTask(mounted)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          onSubmitAction={onSubmit}
        />
      </OverlayStackProvider>,
    );

    const ac1Input = screen.getByTestId('goal-ac-input-ac-1') as HTMLInputElement;
    expect(ac1Input.readOnly).toBe(true);
    expect(screen.getByTestId('goal-ac-locked-badge-ac-1').textContent).toContain('已锁定');
    expect(screen.getByTestId('goal-ac-remove-ac-1').getAttribute('disabled')).not.toBeNull();

    // 3. Edit draft (making it dirty) while remote locks ac-2 -> preserves user draft & auto-locks ac-2!
    fireEvent.change(screen.getByTestId('goal-objective-input'), {
      target: { value: '用户正在编辑的未保存目标文本' },
    });
    const remoteUpdated = makeGoalState({
      currentIteration: 3,
      contract: {
        ...mounted.contract,
        acceptanceCriteria: mounted.contract.acceptanceCriteria.map((ac) => ({
          ...ac,
          passes: true,
          locked: true,
        })),
      },
    });
    rerender(
      <OverlayStackProvider>
        <GoalContractOverlay
          open
          onClose={onClose}
          task={makeTask(remoteUpdated)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          onSubmitAction={onSubmit}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('goal-remote-change-notice')).toBeTruthy();
    });
    expect((screen.getByTestId('goal-objective-input') as HTMLTextAreaElement).value).toBe(
      '用户正在编辑的未保存目标文本',
    );
    expect((screen.getByTestId('goal-ac-input-ac-2') as HTMLInputElement).readOnly).toBe(true);
  });

  it('keeps pure mergeRemoteGoalIntoDirtyDraft non-destructive when user deleted an AC before remote locked it', () => {
    const remote = makeGoalState();
    const { merged, newlyLockedIds } = mergeRemoteGoalIntoDirtyDraft(
      {
        objective: '保留本地编辑',
        acceptanceCriteria: [
          { id: 'ac-2', title: '本地改写的第二项', passes: false, evidence: '', locked: false },
        ],
        verifyCommand: 'cargo test',
        maxIterations: '12',
        autoRotateContext: true,
        contextRotatePercent: '80',
        completionPromise: GOAL_DEFAULT_COMPLETION_PROMISE,
      },
      remote,
    );
    expect(newlyLockedIds).toContain('ac-1');
    expect(merged.objective).toBe('保留本地编辑');
    expect(merged.acceptanceCriteria.some((a) => a.id === 'ac-1' && a.locked)).toBe(true);
    expect(merged.acceptanceCriteria.some((a) => a.id === 'ac-2' && a.title === '本地改写的第二项')).toBe(
      true,
    );
  });

  it('renders 0px when unmounted, enforces userToggled immunity, Arm-to-Confirm on stop & circuit-breaker ErrorBanner', async () => {
    const onControlGoal = vi.fn().mockResolvedValue({ queuedOffline: false });
    const onEdit = vi.fn();

    const { container, rerender } = render(
      <OverlayStackProvider>
        <GoalRatchetHud
          task={makeTask(undefined)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          isTurnRunning={false}
          onControlGoal={onControlGoal}
          onOpenEditContract={onEdit}
        />
      </OverlayStackProvider>,
    );
    expect(container.querySelector('[data-testid="goal-ratchet-hud"]')).toBeNull();

    // Mount active Goal 2.0 HUD
    const activeGoal = makeGoalState();
    rerender(
      <OverlayStackProvider>
        <GoalRatchetHud
          task={makeTask(activeGoal)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          isTurnRunning={false}
          onControlGoal={onControlGoal}
          onOpenEditContract={onEdit}
        />
      </OverlayStackProvider>,
    );
    expect(screen.getByTestId('goal-hud-summary-text').textContent).toContain('AC 1/2 已锁定');
    expect(screen.getByTestId('goal-hud-summary-text').textContent).toContain('第 2/10 轮');
    expect(screen.getByTestId('goal-hud-summary-text').textContent).toContain('上下文 62%/75%');

    // Expand HUD -> userToggled = true -> streaming update NEVER collapses it
    fireEvent.click(screen.getByTestId('goal-hud-toggle-btn'));
    expect(screen.getByTestId('goal-hud-expanded-panel')).toBeTruthy();

    rerender(
      <OverlayStackProvider>
        <GoalRatchetHud
          task={makeTask(makeGoalState({ currentIteration: 3, contextUsagePct: 71 }))}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          isTurnRunning={true}
          onControlGoal={onControlGoal}
          onOpenEditContract={onEdit}
        />
      </OverlayStackProvider>,
    );
    expect(screen.getByTestId('goal-hud-expanded-panel')).toBeTruthy();

    // Stop button requires Arm-to-Confirm (1st click arms, 2nd click dispatches stop)
    const stopBtn = screen.getByTestId('goal-hud-stop-btn');
    fireEvent.click(stopBtn);
    expect(onControlGoal).not.toHaveBeenCalled();
    expect(stopBtn.textContent).toContain('再次点击确认终止');
    fireEvent.click(stopBtn);
    await waitFor(() => {
      expect(onControlGoal).toHaveBeenCalledWith({ action: 'stop' }, { preferOfflineMailbox: false });
    });

    // Circuit-broken state renders stacked <ErrorBanner /> with actionable recovery button
    rerender(
      <OverlayStackProvider>
        <GoalRatchetHud
          task={makeTask(
            makeGoalState({
              status: 'circuit_broken',
              consecutiveStalledTurns: 3,
              statusReason: '连续 3 轮无有效进展，Goal 2.0 已自动熔断暂停以防空烧额度',
            }),
          )}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          isTurnRunning={false}
          onControlGoal={onControlGoal}
          onOpenEditContract={onEdit}
        />
      </OverlayStackProvider>,
    );
    const breakerBanner = screen.getByTestId('goal-circuit-broken-banner');
    expect(breakerBanner.textContent).toContain('连续 3 轮无有效进展');
    expect(breakerBanner.textContent).toContain('MacBook-Pro-M4');
    fireEvent.click(screen.getByText('调整契约并恢复'));
    expect(onEdit).toHaveBeenCalledTimes(1);
  });

  it('surfaces offline queued Goal badge with revoke action & projects goal_iterated into streamReducer', async () => {
    const onRevoke = vi.fn().mockResolvedValue('removed');
    const queued: OfflineQueueItem = {
      clientCmdId: 'cmd-goal-offline-1',
      hostId: 'host-mac-01',
      summaryLabel: '启用 Goal 2.0 自主闭环契约',
      byteLen: 768,
      createdAtMs: 1_000,
      expiresAtMs: 9_000,
      taskId: 'task-s23-unit',
    };
    render(
      <OverlayStackProvider>
        <GoalRatchetHud
          task={makeTask(undefined)}
          hostAlias="MacBook-Pro-M4"
          isOffline
          isMobile={false}
          isTurnRunning={false}
          offlineGoalQueueItems={[queued]}
          onControlGoal={vi.fn()}
          onOpenEditContract={vi.fn()}
          onRevokeOfflineCmd={onRevoke}
        />
      </OverlayStackProvider>,
    );
    expect(screen.getByTestId('goal-hud-offline-badge')).toBeTruthy();
    fireEvent.click(screen.getByTestId('goal-hud-offline-revoke-btn'));
    await waitFor(() => {
      expect(onRevoke).toHaveBeenCalledWith('cmd-goal-offline-1');
    });

    // Stream reducer projects `goal_iterated` into milestone block with rotation & circuit-breaker flags
    const env: EventEnvelope = {
      hostId: 'host-mac-01',
      eventSeq: 77,
      projectId: 'proj-01',
      taskId: 'task-s23-unit',
      sessionId: 'sess-1',
      tsMs: 5_000,
      causalityCmdId: null,
      event: {
        kind: 'goal_iterated',
        iteration: 2,
        verify_exit_code: 1,
        locked_ac_count: 2,
        total_ac_count: 3,
        rotated: true,
        verify_output_excerpt: '78% -> rotated',
        goal_state: makeGoalState({ currentIteration: 2 }),
        circuit_broken: false,
      },
    };
    const next = applyLiveEventBatch(createEmptyStreamState(), [env], 'MacBook-Pro-M4');
    expect(next.blocks).toHaveLength(1);
    const block = next.blocks[0];
    expect(block?.kind).toBe('goal_iteration');
    if (block?.kind === 'goal_iteration') {
      expect(block.iteration).toBe(2);
      expect(block.lockedAcCount).toBe(2);
      expect(block.totalAcCount).toBe(3);
      expect(block.rotated).toBe(true);
      expect(block.circuitBroken).toBe(false);
    }

    // Verify structured AppError keeps overlay open and shows recovery action
    const ratchetErr: AppError = {
      code: 'GOAL_RATCHET_VIOLATION',
      hostId: 'MacBook-Pro-M4',
      harness: 'claude',
      summary: '检测到已锁定验收项被尝试篡改，棘轮保护已拦截并维持原锁定标准',
      recovery: { kind: 'view_locked_ratchet', label: '查看锁定清单' },
    };
    const failSubmit = vi.fn().mockRejectedValue(ratchetErr);
    const onClose = vi.fn();
    render(
      <OverlayStackProvider>
        <GoalContractOverlay
          open
          onClose={onClose}
          task={makeTask(makeGoalState())}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          onSubmitAction={failSubmit}
        />
      </OverlayStackProvider>,
    );
    fireEvent.click(screen.getByTestId('goal-overlay-submit-btn'));
    const errBanner = await screen.findByTestId('goal-contract-error-banner');
    expect(errBanner.getAttribute('data-error-code')).toBe('GOAL_RATCHET_VIOLATION');
    expect(onClose).not.toHaveBeenCalled();
  });

  it('retries exact failed HUD action on ErrorBanner recover, sanitizes hidden rotate pct, and surfaces collapsed streaming/stalled states', async () => {
    // 1. Hidden out-of-range contextRotatePercent when autoRotateContext=false sanitizes to safe default
    const sanitized = validateGoalContractDraft({
      objective: '禁用自动轮转但曾填越界数字',
      acceptanceCriteria: [
        { id: 'ac-1', title: '有效验收标准', passes: false, evidence: '', locked: false },
      ],
      verifyCommand: 'cargo test',
      maxIterations: '10',
      autoRotateContext: false,
      contextRotatePercent: '999',
      completionPromise: GOAL_DEFAULT_COMPLETION_PROMISE,
    });
    expect(sanitized.valid).toBe(true);

    // 2. HUD Pause failure -> ErrorBanner recovery retries exact 'pause' action (NOT 'verify_now'!)
    const onControlGoal = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'TURN_EXECUTION_FAILED',
        hostId: 'MacBook-Pro-M4',
        harness: 'claude',
        summary: '挂起失败，请重试',
        recovery: { kind: 'retry_operation', label: '重试暂停' },
      } satisfies AppError)
      .mockResolvedValueOnce({ queuedOffline: false });
    const onEdit = vi.fn();

    render(
      <OverlayStackProvider>
        <GoalRatchetHud
          task={makeTask(makeGoalState())}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          isTurnRunning
          onControlGoal={onControlGoal}
          onOpenEditContract={onEdit}
        />
      </OverlayStackProvider>,
    );

    // State 4 streaming copy visible directly in collapsed 32px HUD
    expect(screen.getByTestId('goal-hud-summary-text').textContent).toContain(
      '正在执行第 3/10 轮自主迭代…',
    );
    // Compositor-only transform: scaleX(...) on context fill bar
    expect(screen.getByTestId('goal-hud-ctx-bar').firstElementChild?.getAttribute('style')).toContain(
      'scaleX(',
    );

    fireEvent.click(screen.getByTestId('goal-hud-toggle-btn'));
    fireEvent.click(screen.getByTestId('goal-hud-pause-btn'));
    const hudErr = await screen.findByTestId('goal-hud-action-error-banner');
    expect(hudErr.textContent).toContain('挂起失败');
    fireEvent.click(screen.getByText('重试暂停'));
    await waitFor(() => {
      expect(onControlGoal).toHaveBeenNthCalledWith(
        2,
        { action: 'pause' },
        { preferOfflineMailbox: false },
      );
    });
  });

  it('keeps clean overlay synced on remote updates without phantom dirty prompt, guards dirty Cancel button, and surfaces collapsed HUD ErrorBanner', async () => {
    expect(
      isRatchetViolationReason('已启用 Goal 2.0 自主闭环，正在按棘轮契约推进首轮迭代'),
    ).toBe(false);
    expect(
      isRatchetViolationReason('检测到已锁定 AC（ac-1）被尝试篡改，棘轮锁已拦截并恢复原验收项'),
    ).toBe(true);

    const onClose = vi.fn();
    const onSubmit = vi.fn().mockResolvedValue({ queuedOffline: false });
    const initialGoal = makeGoalState();

    // 1. Clean open form syncs silently on remote contract update (zero phantom dirty notice!)
    const { rerender, unmount } = render(
      <OverlayStackProvider>
        <GoalContractOverlay
          open
          onClose={onClose}
          task={makeTask(initialGoal)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          onSubmitAction={onSubmit}
        />
      </OverlayStackProvider>,
    );

    const updatedRemoteGoal = makeGoalState({
      contract: {
        ...initialGoal.contract,
        objective: '远端设备同步更新后的新目标描述',
        maxIterations: 15,
      },
    });
    rerender(
      <OverlayStackProvider>
        <GoalContractOverlay
          open
          onClose={onClose}
          task={makeTask(updatedRemoteGoal)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile={false}
          onSubmitAction={onSubmit}
        />
      </OverlayStackProvider>,
    );

    await waitFor(() => {
      expect((screen.getByTestId('goal-objective-input') as HTMLTextAreaElement).value).toBe(
        '远端设备同步更新后的新目标描述',
      );
    });
    expect(screen.queryByTestId('goal-remote-change-notice')).toBeNull();

    // 2. Dirty footer Cancel button shows [继续编辑] / [放弃修改] guard instead of silently wiping edits
    fireEvent.change(screen.getByTestId('goal-objective-input'), {
      target: { value: '本地尚未保存的新编辑' },
    });
    fireEvent.click(screen.getByTestId('goal-overlay-cancel-btn'));
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByTestId('goal-overlay-cancel-discard-guard')).toBeTruthy();

    // Keep editing preserves edits
    fireEvent.click(screen.getByTestId('goal-overlay-keep-editing-btn'));
    expect(screen.queryByTestId('goal-overlay-cancel-discard-guard')).toBeNull();
    expect((screen.getByTestId('goal-objective-input') as HTMLTextAreaElement).value).toBe(
      '本地尚未保存的新编辑',
    );

    // Confirm discard clears draft & closes
    fireEvent.click(screen.getByTestId('goal-overlay-cancel-btn'));
    fireEvent.click(screen.getByTestId('goal-overlay-confirm-discard-btn'));
    expect(onClose).toHaveBeenCalledTimes(1);
    unmount();

    // 3. Collapsed HUD still renders <ErrorBanner stacked /> on mobile circuit_broken (never hidden)
    const brokenGoal = makeGoalState({
      status: 'circuit_broken',
      lastVerifyExitCode: 7,
      statusReason: '连续 3 轮无有效进展，Goal 2.0 已自动熔断暂停以防空烧额度',
    });
    const onEdit = vi.fn();
    render(
      <OverlayStackProvider>
        <GoalRatchetHud
          task={makeTask(brokenGoal)}
          hostAlias="MacBook-Pro-M4"
          isOffline={false}
          isMobile
          isTurnRunning={false}
          onControlGoal={vi.fn().mockResolvedValue({ queuedOffline: false })}
          onOpenEditContract={onEdit}
        />
      </OverlayStackProvider>,
    );

    expect(screen.getByTestId('goal-hud-collapsed-alerts')).toBeTruthy();
    const collapsedBanner = screen.getByTestId('goal-circuit-broken-banner');
    expect(collapsedBanner.textContent).toContain('连续 3 轮无有效进展');
    fireEvent.click(within(collapsedBanner).getByRole('button', { name: '调整契约并恢复' }));
    expect(onEdit).toHaveBeenCalledTimes(1);
  });
});
