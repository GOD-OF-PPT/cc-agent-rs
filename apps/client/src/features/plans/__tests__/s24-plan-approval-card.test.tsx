import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AppError, EventEnvelope, PlanDagSnapshot } from '../../../bridge/generated';
import {
  applyLiveEventBatch,
  createEmptyStreamState,
  markPlanOfflineQueued,
  reconcileOfflineQueuedPlans,
  togglePlanCardBlock,
  type PlanApprovalBlock,
} from '../../stream/streamReducer';
import {
  PlanApprovalCard,
  StickyPlanBanner,
  clearSavedPlanDraft,
  formatRoleSlotLabel,
  getRoleBadgeTone,
  readSavedPlanDraft,
  validatePlanFeedback,
} from '../index';

function makeFourStepPlan(overrides?: Partial<PlanDagSnapshot>): PlanDagSnapshot {
  return {
    planId: 'plan-s24-unit-v1',
    taskId: 'task-s24-unit',
    summary: '4 步有向无环图（DAG）本地编排实施计划',
    steps: [
      {
        stepNo: 1,
        title: '锁定 rmcp 作用域协议',
        role: 'orchestrator',
        goal: '强绑定 (task_id, role_slot) 隔离通道',
        dependsOn: [],
        designArtifactId: null,
        status: 'pending',
      },
      {
        stepNo: 2,
        title: '产出双端 DAG 确认卡设计稿',
        role: 'designer',
        goal: '明确拒绝居左、放行居右与 48px 移动端热区',
        dependsOn: [1],
        designArtifactId: 'art-hero-blake3-9f2c8a1d4e7b',
        status: 'pending',
      },
      {
        stepNo: 3,
        title: '落地宿主机 rmcp Server 与前端卡片',
        role: 'implementer',
        goal: '完成 Kahn 拓扑防环与双端确认交互',
        dependsOn: [1, 2],
        designArtifactId: null,
        status: 'pending',
      },
      {
        stepNo: 4,
        title: '执行 SR-09 压测与双端回归审查',
        role: 'reviewer',
        goal: '验证 P99 < 3ms 与 50 次越权 100% 拦截',
        dependsOn: [3],
        designArtifactId: null,
        status: 'pending',
      },
    ],
    status: 'pending_approval',
    feedback: null,
    decidedBy: null,
    createdAtMs: 1_000,
    decidedAtMs: null,
    ...overrides,
  };
}

function makePlanBlock(overrides?: Partial<PlanApprovalBlock>): PlanApprovalBlock {
  const plan = overrides?.plan ?? makeFourStepPlan();
  return {
    kind: 'plan_card',
    id: `plan-${plan.planId}`,
    planId: plan.planId,
    eventSeq: 42,
    turnSeq: null,
    plan,
    offlineQueuedCmdId: null,
    expanded: plan.status === 'pending_approval',
    userToggled: false,
    tsMs: 1_000,
    ...overrides,
  };
}

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  clearSavedPlanDraft('host-mac-01', 'task-s24-unit', 'plan-s24-unit-v1');
});

describe('S-24 PlanApprovalCard, StickyPlanBanner, validation & streamReducer', () => {
  it('formats all RoleSlot variants (including custom) and validates revision feedback bounds', () => {
    expect(formatRoleSlotLabel('orchestrator')).toBe('编排者');
    expect(formatRoleSlotLabel('designer')).toBe('设计师');
    expect(formatRoleSlotLabel('implementer')).toBe('开发者');
    expect(formatRoleSlotLabel('reviewer')).toBe('审查者');
    expect(formatRoleSlotLabel('supervisor')).toBe('监督者');
    expect(formatRoleSlotLabel({ custom: '安全审计员' })).toBe('安全审计员');
    expect(formatRoleSlotLabel({ custom: '   ' })).toBe('自定义角色');

    expect(getRoleBadgeTone('orchestrator')).toBe('accent');
    expect(getRoleBadgeTone('designer')).toBe('neutral');
    expect(getRoleBadgeTone('implementer')).toBe('success');
    expect(getRoleBadgeTone('reviewer')).toBe('warning');
    expect(getRoleBadgeTone('supervisor')).toBe('neutral');
    expect(getRoleBadgeTone({ custom: 'QA' })).toBe('neutral');

    expect(validatePlanFeedback(' ').valid).toBe(false);
    expect(validatePlanFeedback('a').valid).toBe(false);
    expect(validatePlanFeedback('请拆分第 3 步并补充回归测试').valid).toBe(true);
    expect(validatePlanFeedback('x'.repeat(4001)).valid).toBe(false);
  });

  it('renders 4-step DAG details, enforces CS-06 button order, IME guard, Esc focus return & scoped draft persistence', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    const onToggle = vi.fn();

    render(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock()}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={onToggle}
        onSubmitDecision={onSubmit}
      />,
    );

    expect(screen.getByTestId('plan-heading-plan-s24-unit-v1').textContent).toContain(
      '待确认执行计划 · 共 4 个步骤',
    );
    expect(screen.getByTestId('plan-step-deps-plan-s24-unit-v1-3').textContent).toContain(
      '前置 #1, #2',
    );
    const artifactWrap = screen.getByTestId('plan-step-artifact-plan-s24-unit-v1-2');
    expect(artifactWrap.innerHTML).toContain('translate="no"');
    expect(artifactWrap.textContent).toContain('art-hero-blake3-9f2c8a1d4e7b');

    // CS-06 order in DOM: Reject/Revise LEFT (first), Approve RIGHT (second)
    const actionsEl = screen.getByTestId('plan-actions-plan-s24-unit-v1');
    const actionButtons = Array.from(actionsEl.querySelectorAll('button'));
    expect(actionButtons.length).toBe(2);
    expect(actionButtons[0]?.getAttribute('data-testid')).toBe(
      'plan-revise-toggle-btn-plan-s24-unit-v1',
    );
    expect(actionButtons[1]?.getAttribute('data-testid')).toBe(
      'plan-approve-btn-plan-s24-unit-v1',
    );

    // Open revision feedback editor -> empty submit button is disabled with disabledReason
    const reviseToggle = screen.getByTestId('plan-revise-toggle-btn-plan-s24-unit-v1');
    fireEvent.click(reviseToggle);
    const submitReviseBtn = screen.getByTestId('plan-submit-revise-btn-plan-s24-unit-v1');
    expect(submitReviseBtn.getAttribute('disabled')).not.toBeNull();
    expect(screen.getByText('请填写至少一句具体修改意见后再退回重排')).toBeTruthy();

    const textarea = screen.getByTestId('plan-feedback-input-plan-s24-unit-v1');
    fireEvent.change(textarea, { target: { value: '请将第 3 步拆分出安全验证子步' } });

    // Persisted under hostId + taskId + planId
    expect(readSavedPlanDraft('host-mac-01', 'task-s24-unit', 'plan-s24-unit-v1')).toBe(
      '请将第 3 步拆分出安全验证子步',
    );

    // Wait 200ms debounced validation to clear error and enable submit
    await waitFor(() => {
      expect(
        screen.getByTestId('plan-submit-revise-btn-plan-s24-unit-v1').getAttribute('disabled'),
      ).toBeNull();
    });

    // Dual Chinese IME guard: Cmd+Enter while composing MUST NOT submit
    fireEvent.compositionStart(textarea);
    fireEvent.keyDown(textarea, { key: 'Enter', metaKey: true, keyCode: 229 });
    expect(onSubmit).not.toHaveBeenCalled();
    fireEvent.compositionEnd(textarea);

    // Esc inside feedback editor closes editor WITHOUT discarding draft & restores focus to revise toggle
    fireEvent.keyDown(textarea, { key: 'Escape' });
    expect(screen.queryByTestId('plan-feedback-editor-plan-s24-unit-v1')).toBeNull();
    expect(readSavedPlanDraft('host-mac-01', 'task-s24-unit', 'plan-s24-unit-v1')).toBe(
      '请将第 3 步拆分出安全验证子步',
    );
    await waitFor(() => {
      expect(document.activeElement).toBe(reviseToggle);
    });
  });

  it('executes 3-tier latency envelope (0-150ms silent -> 150ms-5s phase -> >5s dual escape hatch)', async () => {
    vi.useFakeTimers();
    const pendingResolvers: Array<() => void> = [];
    const onSubmit = vi.fn().mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          pendingResolvers.push(resolve);
        }),
    );

    render(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock()}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={onSubmit}
      />,
    );

    fireEvent.click(screen.getByTestId('plan-approve-btn-plan-s24-unit-v1'));
    // 0-150ms silent lock: no progress strip yet, button locked
    expect(screen.queryByTestId('plan-progress-plan-s24-unit-v1')).toBeNull();

    // >= 150ms: inline phase copy appears
    act(() => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('plan-progress-plan-s24-unit-v1').textContent).toContain(
      '正在提交计划裁决并唤醒编排者…',
    );

    // >= 5000ms: dual escape hatch appears
    act(() => {
      vi.advanceTimersByTime(4_900);
    });
    expect(screen.getByTestId('plan-slow-offline-btn-plan-s24-unit-v1')).toBeTruthy();
    expect(screen.getByTestId('plan-slow-cancel-btn-plan-s24-unit-v1')).toBeTruthy();

    // Clicking cancel recovers cleanly to idle without throwing
    fireEvent.click(screen.getByTestId('plan-slow-cancel-btn-plan-s24-unit-v1'));
    expect(screen.queryByTestId('plan-progress-plan-s24-unit-v1')).toBeNull();

    // Clean up unresolved promise
    for (const resolveFn of pendingResolvers) {
      resolveFn();
    }
  });

  it('converges calmly on dual-device race (zero red error banner + 5s copyable preserved draft) and handles ErrorBanner & offline queue', async () => {
    const syncSpy = vi.fn();
    const raceErr: AppError = {
      code: 'PLAN_ALREADY_DECIDED',
      hostId: 'MacBook-Pro-M4',
      harness: null,
      summary: '该计划已由其他设备完成裁决，已同步最新状态',
      recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
    };
    const failingSubmit = vi.fn().mockRejectedValue(raceErr);

    const { rerender } = render(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock()}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={failingSubmit}
        onSyncLatestState={syncSpy}
      />,
    );

    // User writes an unsent revision draft
    fireEvent.click(screen.getByTestId('plan-revise-toggle-btn-plan-s24-unit-v1'));
    fireEvent.change(screen.getByTestId('plan-feedback-input-plan-s24-unit-v1'), {
      target: { value: '请补充 iOS 断网重连校验步骤' },
    });
    await waitFor(() => {
      expect(
        screen.getByTestId('plan-submit-revise-btn-plan-s24-unit-v1').getAttribute('disabled'),
      ).toBeNull();
    });

    // If sendCommand fails with PLAN_ALREADY_DECIDED before event arrives -> stacked ErrorBanner preserves draft
    fireEvent.click(screen.getByTestId('plan-submit-revise-btn-plan-s24-unit-v1'));
    await waitFor(() => {
      expect(screen.getByTestId('plan-error-banner-plan-s24-unit-v1')).toBeTruthy();
    });
    expect(
      (screen.getByTestId('plan-feedback-input-plan-s24-unit-v1') as HTMLTextAreaElement).value,
    ).toBe('请补充 iOS 断网重连校验步骤');

    // Simultaneous-click loser race: immediately after PLAN_ALREADY_DECIDED (WITHOUT editing again!),
    // remote iPhone 16 Pro `plan_decided` arrives -> smooth convergence, ZERO red error banner,
    // AND exact original submitted-but-lost draft is preserved in the 5s copyable strip (`CS-07`)!
    const resolvedBlock = makePlanBlock({
      plan: makeFourStepPlan({
        status: 'approved',
        decidedBy: 'iPhone 16 Pro',
        decidedAtMs: 2_000,
      }),
      expanded: false,
    });
    rerender(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={resolvedBlock}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={failingSubmit}
        onSyncLatestState={syncSpy}
      />,
    );

    expect(screen.queryByTestId('plan-error-banner-plan-s24-unit-v1')).toBeNull();
    expect(screen.getByTestId('plan-heading-plan-s24-unit-v1').textContent).toContain(
      '已由 iPhone 16 Pro 批准计划并继续执行',
    );
    expect(screen.getByTestId('plan-race-draft-plan-s24-unit-v1').textContent).toContain(
      '请补充 iOS 断网重连校验步骤',
    );

    // Offline queued bar + revoke
    const revokeSpy = vi.fn().mockResolvedValue(undefined);
    rerender(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock({ offlineQueuedCmdId: 'cmd-offline-plan-1' })}
        isTaskTerminal={false}
        isOffline
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={vi.fn()}
        onRevokeOfflineDecision={revokeSpy}
      />,
    );
    expect(screen.getByTestId('plan-offline-bar-plan-s24-unit-v1').textContent).toContain(
      '宿主机离线，计划裁决已加密暂存至离线信箱',
    );
    fireEvent.click(screen.getByTestId('plan-revoke-offline-btn-plan-s24-unit-v1'));
    await waitFor(() => {
      expect(revokeSpy).toHaveBeenCalledWith('cmd-offline-plan-1');
    });
  });

  it('preserves local draft on simultaneous reject-vs-reject loser race with zero red error banner', async () => {
    const rejectors: Array<(err: AppError) => void> = [];
    const deferredSubmit = vi.fn().mockImplementation(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectors.push(reject);
        }),
    );

    const { rerender } = render(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock({ planId: 'plan-s24-rr', plan: makeFourStepPlan({ planId: 'plan-s24-rr' }) })}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={deferredSubmit}
      />,
    );

    fireEvent.click(screen.getByTestId('plan-revise-toggle-btn-plan-s24-rr'));
    fireEvent.change(screen.getByTestId('plan-feedback-input-plan-s24-rr'), {
      target: { value: '桌面端并发退回意见 A' },
    });
    await waitFor(() => {
      expect(
        screen.getByTestId('plan-submit-revise-btn-plan-s24-rr').getAttribute('disabled'),
      ).toBeNull();
    });

    // Desktop clicks submit (RPC stays in flight)
    fireEvent.click(screen.getByTestId('plan-submit-revise-btn-plan-s24-rr'));
    expect(deferredSubmit).toHaveBeenCalledTimes(1);

    // Remote iPhone wins with DIFFERENT revision feedback B BEFORE Desktop RPC rejects!
    rerender(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock({
          planId: 'plan-s24-rr',
          plan: makeFourStepPlan({
            planId: 'plan-s24-rr',
            status: 'revision_requested',
            feedback: 'iPhone 抢先提交的退回意见 B',
            decidedBy: 'iPhone 16 Pro',
            decidedAtMs: 3_000,
          }),
          expanded: false,
        })}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={deferredSubmit}
      />,
    );

    // Even after the losing RPC rejects with PLAN_ALREADY_DECIDED, ZERO red error banner appears
    // AND Desktop's losing draft A is preserved in the 5s copyable summary strip!
    await act(async () => {
      for (const rejectFn of rejectors) {
        rejectFn({
          code: 'PLAN_ALREADY_DECIDED',
          hostId: 'MacBook-Pro-M4',
          harness: null,
          summary: '该计划已由其他设备完成裁决，已同步最新状态',
          recovery: { kind: 'sync_latest_state', label: '同步最新状态' },
        });
      }
    });

    expect(screen.queryByTestId('plan-error-banner-plan-s24-rr')).toBeNull();
    expect(screen.getByTestId('plan-race-draft-plan-s24-rr').textContent).toContain(
      '桌面端并发退回意见 A',
    );
  });

  it('preserves local draft when offline-queued revision loses to remote redacted revision_requested', async () => {
    const offlineQueueSubmit = vi.fn().mockResolvedValue({ queuedOffline: true });
    const { rerender } = render(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock({
          planId: 'plan-s24-off-rr',
          plan: makeFourStepPlan({ planId: 'plan-s24-off-rr' }),
        })}
        isTaskTerminal={false}
        isOffline
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={offlineQueueSubmit}
      />,
    );

    fireEvent.click(screen.getByTestId('plan-revise-toggle-btn-plan-s24-off-rr'));
    fireEvent.change(screen.getByTestId('plan-feedback-input-plan-s24-off-rr'), {
      target: { value: '宿主机离线时提交的本地退回意见' },
    });
    await waitFor(() => {
      expect(
        screen.getByTestId('plan-submit-revise-btn-plan-s24-off-rr').getAttribute('disabled'),
      ).toBeNull();
    });

    // Submitting while offline auto-routes into Sealed Offline Mailbox (`queuedOffline: true`)
    fireEvent.click(screen.getByTestId('plan-submit-revise-btn-plan-s24-off-rr'));
    await waitFor(() => {
      expect(offlineQueueSubmit).toHaveBeenCalledTimes(1);
    });

    // Reconnect delivers remote iPhone revision containing `[REDACTED:TOKEN]` -> local draft MUST still be preserved!
    rerender(
      <PlanApprovalCard
        hostId="host-mac-01"
        hostAlias="MacBook-Pro-M4"
        taskId="task-s24-unit"
        block={makePlanBlock({
          planId: 'plan-s24-off-rr',
          plan: makeFourStepPlan({
            planId: 'plan-s24-off-rr',
            status: 'revision_requested',
            feedback: 'iPhone 远程退回意见（已脱敏 [REDACTED:API_KEY]）',
            decidedBy: 'iPhone 16 Pro',
            decidedAtMs: 4_000,
          }),
          expanded: false,
        })}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={offlineQueueSubmit}
      />,
    );

    expect(screen.queryByTestId('plan-error-banner-plan-s24-off-rr')).toBeNull();
    expect(screen.getByTestId('plan-race-draft-plan-s24-off-rr').textContent).toContain(
      '宿主机离线时提交的本地退回意见',
    );
  });

  it('guards terminal tasks, exercises StickyPlanBanner 3-tier latency envelope, and preserves userToggled immunity in streamReducer', () => {
    const jumpSpy = vi.fn();
    const approveSpy = vi.fn();
    const queueOfflineSpy = vi.fn();
    const cancelSlowSpy = vi.fn();

    const { rerender } = render(
      <>
        <PlanApprovalCard
          hostId="host-mac-01"
          hostAlias="MacBook-Pro-M4"
          taskId="task-s24-unit"
          block={makePlanBlock()}
          isTaskTerminal
          isOffline={false}
          isMobile={false}
          onToggleExpand={vi.fn()}
          onSubmitDecision={vi.fn()}
        />
        <StickyPlanBanner
          planId="plan-s24-unit-v1"
          stepCount={4}
          pendingCount={1}
          isTaskTerminal={false}
          isOfflineQueued={false}
          submitPhase="idle"
          onJumpToPlan={jumpSpy}
          onApprovePlan={approveSpy}
          onQueueOffline={queueOfflineSpy}
          onCancelSlow={cancelSlowSpy}
        />
      </>,
    );

    expect(
      screen.getByTestId('plan-approve-btn-plan-s24-unit-v1').getAttribute('disabled'),
    ).not.toBeNull();
    expect(screen.getAllByText('已完结任务不可操作历史计划').length).toBeGreaterThanOrEqual(1);

    fireEvent.click(screen.getByTestId('sticky-plan-jump-btn'));
    fireEvent.click(screen.getByTestId('sticky-plan-approve-btn'));
    expect(jumpSpy).toHaveBeenCalledTimes(1);
    expect(approveSpy).toHaveBeenCalledTimes(1);

    // StickyPlanBanner 150ms-5s phase copy & >5s dual escape hatch (`S-24` §三 Row 1)
    rerender(
      <StickyPlanBanner
        planId="plan-s24-unit-v1"
        stepCount={4}
        pendingCount={1}
        isTaskTerminal={false}
        isOfflineQueued={false}
        submitPhase="slow"
        onJumpToPlan={jumpSpy}
        onApprovePlan={approveSpy}
        onQueueOffline={queueOfflineSpy}
        onCancelSlow={cancelSlowSpy}
      />,
    );
    expect(screen.getByTestId('sticky-plan-progress').textContent).toContain(
      '正在提交计划裁决并唤醒编排者…',
    );
    fireEvent.click(screen.getByTestId('sticky-plan-slow-offline-btn'));
    fireEvent.click(screen.getByTestId('sticky-plan-slow-cancel-btn'));
    expect(queueOfflineSpy).toHaveBeenCalledTimes(1);
    expect(cancelSlowSpy).toHaveBeenCalledTimes(1);

    // Stream reducer projection & CS-05 userToggled immunity
    const plan = makeFourStepPlan();
    const events: EventEnvelope[] = [
      {
        hostId: 'host-mac-01',
        eventSeq: 10,
        projectId: 'proj-01',
        taskId: 'task-s24-unit',
        sessionId: null,
        tsMs: 1_000,
        causalityCmdId: null,
        event: {
          kind: 'plan_submitted',
          plan_id: plan.planId,
          steps_json: JSON.stringify(plan.steps),
          summary: plan.summary,
          plan,
        },
      },
    ];
    let state = applyLiveEventBatch(createEmptyStreamState(), events, 'MacBook-Pro-M4');
    expect(state.blocks.length).toBe(1);
    const pendingBlock = state.blocks[0];
    expect(pendingBlock?.kind).toBe('plan_card');
    if (pendingBlock?.kind === 'plan_card') {
      expect(pendingBlock.expanded).toBe(true);
      // Pending card NEVER collapses even if toggled
      state = togglePlanCardBlock(state, pendingBlock.id);
      const stillPending = state.blocks[0];
      expect(stillPending?.kind === 'plan_card' ? stillPending.expanded : false).toBe(true);

      // Mark offline queued & reconcile
      state = markPlanOfflineQueued(state, plan.planId, 'cmd-off-1');
      const queuedBlock = state.blocks[0];
      expect(queuedBlock?.kind === 'plan_card' ? queuedBlock.offlineQueuedCmdId : null).toBe(
        'cmd-off-1',
      );
      state = reconcileOfflineQueuedPlans(state, new Set());
      const clearedBlock = state.blocks[0];
      expect(clearedBlock?.kind === 'plan_card' ? clearedBlock.offlineQueuedCmdId : 'x').toBeNull();

      // Decide plan -> collapses smoothly by default
      state = applyLiveEventBatch(
        state,
        [
          {
            hostId: 'host-mac-01',
            eventSeq: 11,
            projectId: 'proj-01',
            taskId: 'task-s24-unit',
            sessionId: null,
            tsMs: 2_000,
            causalityCmdId: null,
            event: {
              kind: 'plan_decided',
              plan_id: plan.planId,
              approved: true,
              feedback: null,
              decided_by: 'iPhone 16 Pro',
            },
          },
        ],
        'MacBook-Pro-M4',
      );
      const resolved = state.blocks[0];
      expect(resolved?.kind === 'plan_card' ? resolved.expanded : true).toBe(false);
      // Manual expand sets userToggled = true
      state = togglePlanCardBlock(state, pendingBlock.id);
      const manuallyExpanded = state.blocks[0];
      expect(
        manuallyExpanded?.kind === 'plan_card'
          ? manuallyExpanded.expanded && manuallyExpanded.userToggled
          : false,
      ).toBe(true);
    }
  });
});
