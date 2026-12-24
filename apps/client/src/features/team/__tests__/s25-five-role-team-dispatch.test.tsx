import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  AgentsMdSyncProposalDto,
  AppError,
  EventEnvelope,
  TaskDetail,
  TeamTemplateDto,
} from '../../../bridge/generated';
import {
  applyLiveEventBatch,
  createEmptyStreamState,
  markAgentsMdOfflineQueued,
  reconcileOfflineQueuedAgentsMd,
  toggleAgentsMdCardBlock,
  type AgentsMdSyncBlock,
} from '../../stream/streamReducer';
import {
  AgentsMdSyncCard,
  BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
  StickyAgentsMdBanner,
  TeamTemplatesSettingsPane,
  TeamTopologyPanel,
  cloneTeamTemplate,
  createBuiltinFlagshipTemplate,
  getTeamRoleBadgeTone,
  validateTeamTemplateDraft,
  writeTeamTemplateDraftStorage,
} from '../index';
import { formatOfflineSkipReason } from '../../connection/routeFormatting';

function makeTeamTask(overrides?: Partial<TaskDetail>): TaskDetail {
  return {
    hostId: 'host-mac-studio',
    taskId: 'task-s25-001',
    projectId: 'proj-1',
    title: 'S-25 五角色团队编排验证',
    workMode: 'worktree',
    status: 'running',
    lastTurnSeq: 2,
    permissionLevel: 'full_auto',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s25-team',
    baseBranch: 'main',
    worktreePath: '~/.cc-agent-rs/worktrees/proj-1/task-s25-001',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_001_000,
    teamTopology: {
      templateId: 'tpl-custom-1',
      templateName: '异构 5 角色攻坚模板',
      roles: [
        {
          role: 'orchestrator',
          resolvedTriple: { harness: 'claude', modelId: 'claude-opus-4-6', effort: 'high' },
          permissionLevel: 'supervised',
          activeProcess: false,
          waitingWriteLease: false,
          contextUsagePct: 16,
          updatedAtMs: 1_760_000_001_000,
        },
        {
          role: 'designer',
          resolvedTriple: { harness: 'agy', modelId: 'gemini-3.1-pro-preview', effort: 'high' },
          permissionLevel: 'supervised',
          activeProcess: false,
          waitingWriteLease: false,
          contextUsagePct: 8,
          updatedAtMs: 1_760_000_001_000,
        },
        {
          role: 'implementer',
          resolvedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'xhigh' },
          permissionLevel: 'full_auto',
          activeProcess: true,
          waitingWriteLease: true,
          contextUsagePct: 38,
          updatedAtMs: 1_760_000_001_000,
        },
        {
          role: 'reviewer',
          resolvedTriple: { harness: 'droid', modelId: 'droid-opus-4-6', effort: 'high' },
          permissionLevel: 'read_only',
          activeProcess: true,
          waitingWriteLease: false,
          contextUsagePct: 22,
          updatedAtMs: 1_760_000_001_000,
        },
        {
          role: 'supervisor',
          resolvedTriple: { harness: 'droid', modelId: 'droid-haiku-4-5', effort: 'low' },
          permissionLevel: 'read_only',
          activeProcess: false,
          waitingWriteLease: false,
          contextUsagePct: 5,
          updatedAtMs: 1_760_000_001_000,
        },
      ],
      subtasks: [
        {
          subtaskId: 'sub-2',
          stepNo: 2,
          role: 'implementer',
          resolvedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'xhigh' },
          leaseKind: 'exclusive_writer',
          status: 'running',
          reworkCount: 1,
          summary: '实现单 Worktree 写租约核心逻辑',
          updatedAtMs: 1_760_000_001_000,
        },
        {
          subtaskId: 'sub-3',
          stepNo: 3,
          role: 'implementer',
          resolvedTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'xhigh' },
          leaseKind: 'exclusive_writer',
          status: 'dispatched',
          reworkCount: 0,
          summary: '等待写租约释放后串行接力',
          updatedAtMs: 1_760_000_001_000,
        },
        {
          subtaskId: 'sub-4',
          stepNo: 4,
          role: 'reviewer',
          resolvedTriple: { harness: 'droid', modelId: 'droid-opus-4-6', effort: 'high' },
          leaseKind: 'shared_reader',
          status: 'running',
          reworkCount: 0,
          summary: '强制只读并行审查',
          updatedAtMs: 1_760_000_001_000,
        },
      ],
      agentsMdProposals: [],
    },
    ...overrides,
  };
}

function makeProposal(overrides?: Partial<AgentsMdSyncProposalDto>): AgentsMdSyncProposalDto {
  return {
    proposalId: 'amd-test-1',
    taskId: 'task-s25-001',
    proposedBy: 'orchestrator',
    rationale: '将写租约与强制只读边界沉淀至仓库根 AGENTS.md',
    baselineBlake3: 'abc123',
    unifiedDiff:
      '--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -1,2 +1,3 @@\n # Rules\n+- Keep Reviewer ReadOnly.\n',
    proposedContent: '# Rules\n- Keep Reviewer ReadOnly.\n',
    status: 'pending_approval',
    decidedBy: null,
    createdAtMs: 1_760_000_002_000,
    ...overrides,
  };
}

describe('S-25 Five-Role Team Templates, Topology Panel & AGENTS.md Sync Card', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('validates 5-role template boundaries, non-harness role badge tones, and offline skip reason copy', () => {
    const builtin = createBuiltinFlagshipTemplate();
    expect(BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID).toBe('builtin-flagship-5-role');
    expect(builtin.templateId).toBe('builtin-flagship-5-role');
    expect(validateTeamTemplateDraft(builtin).valid).toBe(true);

    const bad = cloneTeamTemplate(builtin, { templateId: 'tpl-bad', name: 'X', isBuiltin: false });
    const rev = bad.bindings.find((b) => b.role === 'reviewer')!;
    rev.permissionLevel = 'full_auto';
    const check = validateTeamTemplateDraft(bad);
    expect(check.valid).toBe(false);
    expect(check.nameError).toContain('2');
    expect(check.roleErrors.reviewer).toContain('强制只读');

    // Non-harness badge tone rule (`docs/ui-design-spec.md` §1.1/§2.2)
    for (const role of ['orchestrator', 'designer', 'implementer', 'reviewer', 'supervisor'] as const) {
      const tone = getTeamRoleBadgeTone(role);
      expect(['accent', 'neutral', 'success', 'warning']).toContain(tone);
      expect(['codex', 'claude', 'droid', 'agy']).not.toContain(tone);
    }

    expect(formatOfflineSkipReason('agents_md_sync_already_decided')).toContain('AGENTS.md');

    // CS-07: restoring an unsaved new template draft on initial mount reports dirty = true
    // and MUST NOT trigger a false "deleted by remote" conflict warning
    const restoredDraft = cloneTeamTemplate(builtin, {
      templateId: 'tpl-restored-new',
      name: '已恢复草稿模板',
      isBuiltin: false,
    });
    writeTeamTemplateDraftStorage('host-restore-check', restoredDraft, {
      isNew: true,
      sourceUpdatedAtMs: null,
    });
    const onDirtyChange = vi.fn();
    render(
      <TeamTemplatesSettingsPane
        hostId="host-restore-check"
        hostAlias="Mac Studio"
        isOffline={false}
        templates={[builtin]}
        loading={false}
        onUpsertTemplate={vi.fn(async () => ({ queuedOffline: false }))}
        onDeleteTemplate={vi.fn(async () => ({ queuedOffline: false }))}
        onOpenOfflineQueue={vi.fn()}
        onDirtyChange={onDirtyChange}
      />,
    );
    expect(onDirtyChange).toHaveBeenCalledWith(true);
    expect(screen.queryByTestId('team-template-remote-conflict')).toBeNull();
    cleanup();
    writeTeamTemplateDraftStorage('host-restore-check', null);
  });

  it('TeamTemplatesSettingsPane enforces Reviewer/Supervisor readonly lock, Arm-to-Confirm delete, >50 VirtualList & remote conflict draft preservation', async () => {
    const builtin = createBuiltinFlagshipTemplate();
    const custom = cloneTeamTemplate(builtin, {
      templateId: 'tpl-custom-alpha',
      name: 'Rust 攻坚团队',
      isBuiltin: false,
    });
    custom.updatedAtMs = 1000;

    const onUpsert = vi.fn(async (tpl: TeamTemplateDto) => ({
      queuedOffline: false,
      templates: [builtin, tpl],
    }));
    const onDelete = vi.fn(async () => ({
      queuedOffline: false,
      templates: [builtin],
    }));

    const { rerender } = render(
      <TeamTemplatesSettingsPane
        hostId="host-mac"
        hostAlias="Mac Studio"
        isOffline={false}
        templates={[builtin, custom]}
        loading={false}
        onUpsertTemplate={onUpsert}
        onDeleteTemplate={onDelete}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    // Built-in delete button is guarded/disabled
    const builtinDeleteBtn = screen.getByTestId(
      `team-template-delete-${builtin.templateId}`,
    ) as HTMLButtonElement;
    expect(builtinDeleteBtn.disabled).toBe(true);

    // Custom delete requires Arm-to-Confirm (two clicks)
    const customDeleteBtn = screen.getByTestId(`team-template-delete-${custom.templateId}`);
    fireEvent.click(customDeleteBtn);
    expect(onDelete).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(customDeleteBtn);
    });
    expect(onDelete).toHaveBeenCalledWith(custom.templateId, { preferOfflineMailbox: false });

    // Edit custom template -> Reviewer & Supervisor rows show 强制只读 badge & locked button
    fireEvent.click(screen.getByTestId(`team-template-edit-${custom.templateId}`));
    expect(screen.getByTestId('team-role-readonly-badge-reviewer').textContent).toContain(
      '强制只读',
    );
    expect(screen.getByTestId('team-role-readonly-badge-supervisor').textContent).toContain(
      '强制只读',
    );
    expect(
      (screen.getByTestId('team-role-perm-locked-reviewer') as HTMLButtonElement).disabled,
    ).toBe(true);

    // Make draft dirty, then simulate remote deletion -> unsaved draft MUST be preserved (`CS-07`)
    const nameInput = screen.getByTestId('team-template-name-input');
    fireEvent.change(nameInput, { target: { value: '未保存的新名称草稿' } });
    rerender(
      <TeamTemplatesSettingsPane
        hostId="host-mac"
        hostAlias="Mac Studio"
        isOffline={false}
        templates={[builtin]}
        loading={false}
        onUpsertTemplate={onUpsert}
        onDeleteTemplate={onDelete}
        onOpenOfflineQueue={vi.fn()}
      />,
    );
    expect(screen.getByTestId('team-template-remote-conflict')).toBeTruthy();
    expect((screen.getByTestId('team-template-name-input') as HTMLInputElement).value).toBe(
      '未保存的新名称草稿',
    );

    // Exit editor and test > 50 templates auto-switching to <VirtualList />
    fireEvent.click(screen.getByTestId('team-template-editor-cancel-btn'));
    const manyTemplates: TeamTemplateDto[] = [builtin];
    for (let i = 1; i <= 55; i += 1) {
      manyTemplates.push(
        cloneTeamTemplate(builtin, {
          templateId: `tpl-many-${i}`,
          name: `批量模板 ${i}`,
          isBuiltin: false,
        }),
      );
    }
    rerender(
      <TeamTemplatesSettingsPane
        hostId="host-mac"
        hostAlias="Mac Studio"
        isOffline={false}
        templates={manyTemplates}
        loading={false}
        onUpsertTemplate={onUpsert}
        onDeleteTemplate={onDelete}
        onOpenOfflineQueue={vi.fn()}
      />,
    );
    expect(screen.getByTestId('team-templates-virtual-list')).toBeTruthy();
  });

  it('TeamTopologyPanel renders 1v1 EmptyState, 5-role matrix, WaitingWriteLease queue, >50 VirtualList & review.md userToggled disclosure', async () => {
    const onManage = vi.fn();
    const onReadArtifact = vi.fn(async () => '# Review Findings\n1. 修复写租约边界');

    // State 1: Empty (1v1 single-executor mode)
    const { rerender } = render(
      <TeamTopologyPanel
        hostId="host-mac"
        task={makeTeamTask({ teamTopology: undefined })}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
      />,
    );
    expect(screen.getByTestId('team-topology-empty').textContent).toContain(
      '当前任务运行在 1v1 单执行器模式，新建任务时选择 5 角色团队模板即可启用多角色协作',
    );
    fireEvent.click(screen.getByTestId('empty-state-cta'));
    expect(onManage).toHaveBeenCalledTimes(1);

    // State 3/4: Ready & streaming multi-role matrix + WaitingWriteLease + reworkCount + review.md
    const teamTask = makeTeamTask();
    rerender(
      <TeamTopologyPanel
        hostId="host-mac"
        task={teamTask}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
      />,
    );
    expect(screen.getByTestId('team-role-card-orchestrator').textContent).toContain(
      '空闲 · 0 驻留进程',
    );
    expect(screen.getByTestId('team-role-card-reviewer').textContent).toContain('强制只读');
    expect(screen.getByTestId('team-subtask-row-sub-3').textContent).toContain(
      '等待写租约（队列第 2 位）',
    );
    expect(screen.getByTestId('team-subtask-rework-sub-2').textContent).toContain('已打回返工 1 次');

    // Expand .agents/task/review.md -> marks userToggled=true and stays open across topology re-renders
    fireEvent.click(screen.getByTestId('team-review-toggle-btn'));
    expect(onReadArtifact).toHaveBeenCalledWith('.agents/task/review.md');
    expect((await screen.findByTestId('team-review-markdown')).textContent).toContain(
      '修复写租约边界',
    );
    expect(screen.getByTestId('team-review-artifact-box').getAttribute('data-user-toggled')).toBe(
      'true',
    );

    // > 50 subtasks auto-switches to <VirtualList />
    const manySubtasks = Array.from({ length: 55 }, (_, i) => ({
      subtaskId: `sub-bulk-${i}`,
      stepNo: i + 1,
      role: 'implementer' as const,
      resolvedTriple: { harness: 'codex' as const, modelId: 'gpt-5.4', effort: 'high' as const },
      leaseKind: 'exclusive_writer',
      status: 'completed' as const,
      reworkCount: 0,
      summary: `子任务 ${i + 1}`,
      updatedAtMs: 1_760_000_001_000,
    }));
    rerender(
      <TeamTopologyPanel
        hostId="host-mac"
        task={makeTeamTask({
          teamTopology: {
            ...teamTask.teamTopology!,
            subtasks: manySubtasks,
          },
        })}
        onManageTeamTemplates={onManage}
        onReadTaskArtifact={onReadArtifact}
      />,
    );
    expect(screen.getByTestId('team-subtasks-virtual-list')).toBeTruthy();
    // review.md remains expanded due to userToggled immunity
    expect(screen.getByTestId('team-review-markdown')).toBeTruthy();
  });

  it('AgentsMdSyncCard, StickyAgentsMdBanner & streamReducer handle 3-tier latency, baseline conflict, dual-device calm convergence & CS-05 never-collapse', async () => {
    vi.useFakeTimers();
    const proposal = makeProposal();
    const evProposed: EventEnvelope = {
      hostId: 'host-mac',
      eventSeq: 10,
      projectId: 'proj-1',
      taskId: 'task-s25-001',
      sessionId: 'sess-orch',
      tsMs: 1_760_000_002_000,
      causalityCmdId: null,
      event: {
        kind: 'agents_md_sync_proposed',
        proposal,
      },
    };

    let state = createEmptyStreamState();
    state = applyLiveEventBatch(state, [evProposed], 'Mac Studio');
    const block = state.blocks.find((b): b is AgentsMdSyncBlock => b.kind === 'agents_md_sync')!;
    expect(block.expanded).toBe(true);

    // CS-05: pending card NEVER collapses on toggle
    const afterTogglePending = toggleAgentsMdCardBlock(state, block.id);
    expect((afterTogglePending.blocks[0] as AgentsMdSyncBlock).expanded).toBe(true);

    // Offline queue mark & reconcile
    const queuedState = markAgentsMdOfflineQueued(state, proposal.proposalId, 'cmd-offline-1');
    expect((queuedState.blocks[0] as AgentsMdSyncBlock).offlineQueuedCmdId).toBe('cmd-offline-1');
    const reconciled = reconcileOfflineQueuedAgentsMd(queuedState, new Set());
    expect((reconciled.blocks[0] as AgentsMdSyncBlock).offlineQueuedCmdId).toBeNull();

    // 3-tier latency envelope (`150ms-5s` inline phase copy & `>5s` dual escape hatch)
    let resolveSlow!: () => void;
    const slowSubmit = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveSlow = resolve;
        }),
    );

    const { rerender } = render(
      <>
        <AgentsMdSyncCard
          hostAlias="Mac Studio"
          block={block}
          isTaskTerminal={false}
          isOffline={false}
          isMobile={false}
          onToggleExpand={vi.fn()}
          onSubmitDecision={slowSubmit}
        />
        <StickyAgentsMdBanner
          proposalId={proposal.proposalId}
          pendingCount={1}
          isTaskTerminal={false}
          isOfflineQueued={false}
          submitPhase="slow"
          onJumpToProposal={vi.fn()}
          onApproveProposal={vi.fn()}
          onQueueOffline={vi.fn()}
          onCancelSlow={vi.fn()}
        />
      </>,
    );

    expect(screen.getByTestId('sticky-agents-md-banner')).toBeTruthy();
    expect(screen.getByTestId('sticky-agents-md-slow-offline-btn')).toBeTruthy();

    fireEvent.click(screen.getByTestId(`agents-md-approve-${proposal.proposalId}`));
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(screen.getByTestId(`agents-md-progress-${proposal.proposalId}`).textContent).toContain(
      '正在校验基线并写入 AGENTS.md…',
    );
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByTestId(`agents-md-slow-offline-${proposal.proposalId}`)).toBeTruthy();
    await act(async () => {
      resolveSlow();
    });

    // AGENTS_MD_BASELINE_CONFLICT renders stacked ErrorBanner with recovery CTA
    const conflictErr: AppError = {
      code: 'AGENTS_MD_BASELINE_CONFLICT',
      hostId: 'Mac Studio',
      harness: null,
      summary: '仓库根 AGENTS.md 在审批期间已被修改，已中止覆写以防丢失改动',
      recovery: { kind: 'sync_latest_state', label: '同步最新状态' },
    };
    const conflictSubmit = vi.fn(async () => {
      throw conflictErr;
    });
    const onSync = vi.fn();
    rerender(
      <AgentsMdSyncCard
        hostAlias="Mac Studio"
        block={block}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={conflictSubmit}
        onSyncLatestState={onSync}
      />,
    );
    await act(async () => {
      fireEvent.click(screen.getByTestId(`agents-md-approve-${proposal.proposalId}`));
    });
    expect(screen.getByTestId(`agents-md-error-${proposal.proposalId}`).textContent).toContain(
      '仓库根 AGENTS.md 在审批期间已被修改',
    );

    // Remote iPhone approval converges smoothly with zero red error banner
    const evDecided: EventEnvelope = {
      hostId: 'host-mac',
      eventSeq: 11,
      projectId: 'proj-1',
      taskId: 'task-s25-001',
      sessionId: 'sess-orch',
      tsMs: 1_760_000_005_000,
      causalityCmdId: null,
      event: {
        kind: 'agents_md_sync_decided',
        proposal_id: proposal.proposalId,
        approved: true,
        decided_by: 'iPhone 16 Pro',
      },
    };
    const decidedState = applyLiveEventBatch(state, [evDecided], 'Mac Studio');
    const decidedBlock = decidedState.blocks[0] as AgentsMdSyncBlock;
    expect(decidedBlock.proposal.status).toBe('approved');
    expect(decidedBlock.expanded).toBe(false);

    rerender(
      <AgentsMdSyncCard
        hostAlias="Mac Studio"
        block={decidedBlock}
        isTaskTerminal={false}
        isOffline={false}
        isMobile={false}
        onToggleExpand={vi.fn()}
        onSubmitDecision={conflictSubmit}
      />,
    );
    expect(
      screen.getByTestId(`agents-md-resolved-copy-${proposal.proposalId}`).textContent,
    ).toContain('已由 iPhone 16 Pro 批准写入 AGENTS.md');
    expect(screen.queryByTestId(`agents-md-error-${proposal.proposalId}`)).toBeNull();
  });
});
