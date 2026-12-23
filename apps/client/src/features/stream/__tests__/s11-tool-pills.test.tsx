import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { EventEnvelope, HostDoctorReport, ProjectSummary, TaskDetail } from '../../../bridge/generated';
import { OverlayStackProvider } from '../../../design-system';
import { CreateTaskOverlay } from '../../tasks/CreateTaskOverlay';
import { TaskWorkspaceHeader } from '../../tasks/TaskWorkspaceHeader';
import { FileEditRow } from '../FileEditRow';
import { ReadOnlyToolGroupCapsule } from '../ReadOnlyToolGroupCapsule';
import { ShellExecRow } from '../ShellExecRow';
import {
  applyLiveEventBatch,
  applySavedBlockToggles,
  createEmptyStreamState,
  prunePreFailureShellToggles,
  toggleToolBlock,
  type FileEditRowBlock,
  type ReadOnlyToolGroupBlock,
  type ShellExecRowBlock,
} from '../streamReducer';

afterEach(() => {
  cleanup();
});

function makeEnv(seq: number, event: EventEnvelope['event']): EventEnvelope {
  return {
    hostId: 'host-mac-01',
    eventSeq: seq,
    projectId: 'proj-01',
    taskId: 'task-s11',
    sessionId: 'sess-s11',
    tsMs: 1_760_000_000_000 + seq * 100,
    causalityCmdId: null,
    event,
  };
}

describe('S-11 streamReducer contiguous ReadOnly grouping, userToggled immunity, and ShellExec auto-expand', () => {
  it('merges strictly contiguous ReadOnly tools around FileEdit and preserves userToggled = true across streaming updates', () => {
    let state = createEmptyStreamState();

    // Start turn + 3 contiguous ReadOnly calls
    state = applyLiveEventBatch(
      state,
      [
        makeEnv(1, {
          kind: 'turn_started',
          turn_seq: 1,
          role: 'implementer',
          triple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
          prompt: '检查工具归并',
          mentions: [],
          asset_hashes: [],
          missing_mentions: [],
        }),
        makeEnv(2, {
          kind: 'tool_call_started',
          call_id: 'ro-1',
          category: 'read_only',
          title: 'Read',
          summary: '读取 crates/cc-adapters/src/lib.rs',
        }),
        makeEnv(3, {
          kind: 'tool_call_completed',
          call_id: 'ro-1',
          ok: true,
          duration_ms: 200,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(4, {
          kind: 'tool_call_started',
          call_id: 'ro-2',
          category: 'read_only',
          title: 'Grep',
          summary: '搜索 CommandSafetyGuard',
        }),
        makeEnv(5, {
          kind: 'tool_call_started',
          call_id: 'ro-3',
          category: 'read_only',
          title: 'Glob',
          summary: '匹配 **/*.rs',
        }),
      ],
      'MacBook-Pro-M4',
    );

    const firstGroup = state.blocks.find(
      (b): b is ReadOnlyToolGroupBlock => b.kind === 'readonly_tool_group',
    );
    expect(firstGroup).toBeDefined();
    expect(firstGroup!.items).toHaveLength(3);
    expect(firstGroup!.expanded).toBe(false);

    // User manually expands while streaming -> sets userToggled = true
    state = toggleToolBlock(state, firstGroup!.id);
    const expandedGroup = state.blocks.find(
      (b): b is ReadOnlyToolGroupBlock => b.id === firstGroup!.id,
    )!;
    expect(expandedGroup.expanded).toBe(true);
    expect(expandedGroup.userToggled).toBe(true);

    // Stream 2 more contiguous ReadOnly calls, then FileEdit, then 2 more ReadOnly calls, then turn_completed
    state = applyLiveEventBatch(
      state,
      [
        makeEnv(6, {
          kind: 'tool_call_completed',
          call_id: 'ro-2',
          ok: true,
          duration_ms: 150,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(7, {
          kind: 'tool_call_completed',
          call_id: 'ro-3',
          ok: true,
          duration_ms: 150,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(8, {
          kind: 'tool_call_started',
          call_id: 'ro-4',
          category: 'read_only',
          title: 'Read',
          summary: '读取 crates/cc-adapters/src/claude.rs',
        }),
        makeEnv(9, {
          kind: 'tool_call_completed',
          call_id: 'ro-4',
          ok: true,
          duration_ms: 300,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(10, {
          kind: 'tool_call_started',
          call_id: 'ro-5',
          category: 'read_only',
          title: 'LS',
          summary: '列出 crates/',
        }),
        makeEnv(11, {
          kind: 'tool_call_completed',
          call_id: 'ro-5',
          ok: true,
          duration_ms: 100,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(12, {
          kind: 'tool_call_started',
          call_id: 'edit-1',
          category: 'file_edit',
          title: 'Edit',
          summary: 'crates/cc-adapters/src/claude.rs',
        }),
        makeEnv(13, {
          kind: 'file_edited',
          rel_path: 'crates/cc-adapters/src/claude.rs',
          additions: 48,
          deletions: 6,
        }),
        makeEnv(14, {
          kind: 'tool_call_completed',
          call_id: 'edit-1',
          ok: true,
          duration_ms: 250,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(15, {
          kind: 'tool_call_started',
          call_id: 'ro-6',
          category: 'read_only',
          title: 'Read',
          summary: '读取 crates/cc-engine/src/stream_pump.rs',
        }),
        makeEnv(16, {
          kind: 'tool_call_completed',
          call_id: 'ro-6',
          ok: true,
          duration_ms: 120,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(17, {
          kind: 'tool_call_started',
          call_id: 'ro-7',
          category: 'read_only',
          title: 'Grep',
          summary: '搜索 external_thread_id',
        }),
        makeEnv(18, {
          kind: 'tool_call_completed',
          call_id: 'ro-7',
          ok: true,
          duration_ms: 130,
          exit_code: null,
          output_truncated: false,
        }),
        makeEnv(19, {
          kind: 'turn_completed',
          turn_seq: 1,
          token_in: 500,
          token_out: 200,
          context_usage_pct: 12.0,
          duration_ms: 1400,
        }),
      ],
      'MacBook-Pro-M4',
    );

    const groups = state.blocks.filter(
      (b): b is ReadOnlyToolGroupBlock => b.kind === 'readonly_tool_group',
    );
    const edits = state.blocks.filter(
      (b): b is FileEditRowBlock => b.kind === 'file_edit_row',
    );

    // Exact causal order: 5 ReadOnly -> 1 FileEdit -> 2 ReadOnly
    expect(groups).toHaveLength(2);
    expect(groups[0]!.items).toHaveLength(5);
    expect(groups[1]!.items).toHaveLength(2);
    expect(edits).toHaveLength(1);
    expect(edits[0]!.additions).toBe(48);
    expect(edits[0]!.deletions).toBe(6);

    // CS-05 invariant: first group stays expanded because userToggled === true; second stays collapsed
    expect(groups[0]!.expanded).toBe(true);
    expect(groups[0]!.userToggled).toBe(true);
    expect(groups[1]!.expanded).toBe(false);

    // Re-applying saved toggle map (simulating task switch / backfill) preserves expanded state
    const reapplied = applySavedBlockToggles(state, new Map([[groups[0]!.id, true]]));
    expect(
      (reapplied.blocks.find((b) => b.id === groups[0]!.id) as ReadOnlyToolGroupBlock).expanded,
    ).toBe(true);
  });

  it('auto-expands failed ShellExec (exit 101) and preserves outputTruncated micro-badge', () => {
    let state = createEmptyStreamState();
    state = applyLiveEventBatch(
      state,
      [
        makeEnv(1, {
          kind: 'tool_call_started',
          call_id: 'sh-trunc',
          category: 'shell_exec',
          title: 'Bash',
          summary: 'cargo test --workspace',
        }),
        makeEnv(2, {
          kind: 'tool_call_output_delta',
          call_id: 'sh-trunc',
          chunk: 'output…\n[内容超过 4 MiB 已截断]',
        }),
        makeEnv(3, {
          kind: 'tool_call_completed',
          call_id: 'sh-trunc',
          ok: true,
          duration_ms: 1800,
          exit_code: 0,
          output_truncated: true,
        }),
        makeEnv(4, {
          kind: 'tool_call_started',
          call_id: 'sh-fail',
          category: 'shell_exec',
          title: 'Bash',
          summary: 'cargo nextest run -p cc-adapters',
        }),
        makeEnv(5, {
          kind: 'tool_call_output_delta',
          call_id: 'sh-fail',
          chunk: 'error[E0308]: mismatched types\n',
        }),
        makeEnv(6, {
          kind: 'tool_call_completed',
          call_id: 'sh-fail',
          ok: false,
          duration_ms: 950,
          exit_code: 101,
          output_truncated: false,
        }),
        makeEnv(7, {
          kind: 'message_completed',
          full_text: '请修复编译报错。',
          tps: 55.0,
        }),
      ],
      'MacBook-Pro-M4',
    );

    const shells = state.blocks.filter(
      (b): b is ShellExecRowBlock => b.kind === 'shell_exec_row',
    );
    expect(shells).toHaveLength(2);
    expect(shells[0]!.outputTruncated).toBe(true);
    expect(shells[0]!.expanded).toBe(false);
    expect(shells[1]!.exitCode).toBe(101);
    expect(shells[1]!.ok).toBe(false);
    expect(shells[1]!.expanded).toBe(true);

    // Verify rendered components
    const onToggle = vi.fn();
    render(
      <>
        <ShellExecRow block={shells[0]!} onToggle={onToggle} />
        <ShellExecRow block={shells[1]!} onToggle={onToggle} />
      </>,
    );
    expect(screen.getByTestId('shell-output-truncated-badge').textContent).toContain(
      '已截断超长输出',
    );
    expect(screen.getByTestId('shell-exec-output').textContent).toContain('error[E0308]');
    expect(screen.getByTestId('shell-copy-output-btn')).toBeTruthy();

    const toggleBtns = screen.getAllByTestId('shell-exec-toggle-btn');
    expect(toggleBtns[0]!.getAttribute('aria-expanded')).toBe('false');
    expect(toggleBtns[1]!.getAttribute('aria-expanded')).toBe('true');
  });

  it('forces failed ShellExecRow to auto-expand even if collapsed while still running', () => {
    let state = createEmptyStreamState();
    const savedToggles = new Map<string, boolean>();

    // Start running command
    state = applyLiveEventBatch(
      state,
      [
        makeEnv(1, {
          kind: 'tool_call_started',
          call_id: 'sh-running-fail',
          category: 'shell_exec',
          title: 'Bash',
          summary: 'cargo test -p cc-adapters',
        }),
      ],
      'MacBook-Pro-M4',
    );
    const runningBlock = state.blocks.find(
      (b): b is ShellExecRowBlock => b.kind === 'shell_exec_row',
    )!;
    // Simulate user collapsing it while still running (stored as false in savedToggles)
    savedToggles.set(runningBlock.id, false);
    state = applySavedBlockToggles(state, savedToggles);

    // Now command completes with exit_code 101; prunePreFailureShellToggles clears pre-failure toggle
    const rawFailed = applyLiveEventBatch(
      state,
      [
        makeEnv(2, {
          kind: 'tool_call_output_delta',
          call_id: 'sh-running-fail',
          chunk: 'test failed\n',
        }),
        makeEnv(3, {
          kind: 'tool_call_completed',
          call_id: 'sh-running-fail',
          ok: false,
          duration_ms: 420,
          exit_code: 101,
          output_truncated: false,
        }),
      ],
      'MacBook-Pro-M4',
    );
    prunePreFailureShellToggles(state, rawFailed, savedToggles);
    const reconciled = applySavedBlockToggles(rawFailed, savedToggles);
    const failedBlock = reconciled.blocks.find(
      (b): b is ShellExecRowBlock => b.kind === 'shell_exec_row',
    )!;
    expect(savedToggles.has(runningBlock.id)).toBe(false);
    expect(failedBlock.expanded).toBe(true);
    expect(failedBlock.userToggled).toBe(false);

    // Subsequent manual collapse AFTER failure persists across future updates
    savedToggles.set(failedBlock.id, false);
    const afterNextMsg = applyLiveEventBatch(
      reconciled,
      [makeEnv(4, { kind: 'message_delta', text: '排查建议…' })],
      'MacBook-Pro-M4',
    );
    prunePreFailureShellToggles(reconciled, afterNextMsg, savedToggles);
    const persistedCollapsed = applySavedBlockToggles(afterNextMsg, savedToggles);
    expect(
      (persistedCollapsed.blocks.find((b) => b.id === failedBlock.id) as ShellExecRowBlock)
        .expanded,
    ).toBe(false);
  });

  it('renders ReadOnlyToolGroupCapsule and FileEditRow without stub buttons', () => {
    const roBlock: ReadOnlyToolGroupBlock = {
      kind: 'readonly_tool_group',
      id: 'ro-1',
      eventSeq: 10,
      turnSeq: 1,
      items: [
        {
          callId: 'c1',
          eventSeq: 10,
          title: 'Read',
          summary: '读取 crates/cc-adapters/src/claude.rs',
          output: 'pub struct ClaudeAdapter',
          completed: true,
          ok: true,
          durationMs: 1200,
          outputTruncated: false,
        },
      ],
      startedAtMs: 1_760_000_000_000,
      totalDurationMs: 1200,
      streaming: false,
      expanded: false,
      userToggled: false,
    };
    const editBlock: FileEditRowBlock = {
      kind: 'file_edit_row',
      id: 'fe-1',
      callId: 'c2',
      eventSeq: 11,
      turnSeq: 1,
      relPath: 'crates/cc-adapters/src/claude.rs',
      title: 'Edit',
      summary: 'crates/cc-adapters/src/claude.rs',
      output: '新增 BoundedLineReader',
      additions: 24,
      deletions: 8,
      completed: true,
      ok: true,
      durationMs: 300,
      outputTruncated: false,
      expanded: true,
      userToggled: true,
    };

    render(
      <>
        <ReadOnlyToolGroupCapsule block={roBlock} onToggle={vi.fn()} />
        <FileEditRow block={editBlock} onToggle={vi.fn()} />
      </>,
    );
    const roBtn = screen.getByTestId('readonly-tool-toggle-btn');
    const feBtn = screen.getByTestId('file-edit-toggle-btn');
    expect(roBtn.textContent).toContain('已探索 1 处代码 · 1.2s');
    expect(roBtn.getAttribute('aria-expanded')).toBe('false');
    expect(feBtn.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByTestId('file-edit-stats').textContent).toContain('+24');
    expect(screen.getByTestId('file-edit-stats').textContent).toContain('-8');
    expect(screen.getByTestId('file-edit-detail').textContent).toContain('BoundedLineReader');
  });
});

describe('S-11 Claude Code readiness guard in CreateTaskOverlay & TaskWorkspaceHeader', () => {
  const sampleHost = {
    hostId: 'host-mac-01',
    alias: 'MacBook-Pro-M4',
    osKind: 'macos',
    online: true,
    rttMs: 4,
    routeTier: 'tier0_local' as const,
    authorizedDeviceCount: 2,
    lastEventSeq: 10,
  };
  const sampleProject: ProjectSummary = {
    projectId: 'proj-01',
    name: 'cc-agent-rs',
    repoPath: '/Users/gordon/githome/cc-agent-rs',
    githubRepo: 'GOD-OF-PPT/cc-agent-rs',
    defaultBranch: 'main',
    safeCommands: [],
    deployCommand: null,
    maxConcurrent: 3,
    fallbackChain: [],
    createdAtMs: 1_760_000_000_000,
  };
  const missingClaudeReport: HostDoctorReport = {
    hostId: 'host-mac-01',
    serviceActive: true,
    checkedAtMs: 1_760_000_000_000,
    discoveredModels: [],
    channels: [],
    toolsJson: JSON.stringify([
      {
        tool: 'claude',
        installed: false,
        binaryPath: null,
        version: null,
        authState: 'auth_required',
        installHint: 'npm install -g @anthropic-ai/claude-code',
        authHint: 'claude login',
      },
    ]),
  };

  it('guards CreateTaskOverlay when claude CLI is missing or unauthenticated and routes to Host Doctor', () => {
    const onOpenDoctor = vi.fn();
    const onClose = vi.fn();
    render(
      <OverlayStackProvider>
        <CreateTaskOverlay
          open
          onClose={onClose}
          host={sampleHost}
          snapshot={null}
          project={sampleProject}
          effectiveSettings={null}
          doctorReport={missingClaudeReport}
          existingTasks={[]}
          onCreateTask={vi.fn(async () => ({ queuedOffline: false }))}
          onOpenOfflineQueue={vi.fn()}
          onOpenHostDoctor={onOpenDoctor}
        />
      </OverlayStackProvider>,
    );

    expect(screen.getByTestId('create-task-claude-guarded').textContent).toContain(
      '宿主机未检测到已登录的 Claude Code，请先在环境体检中完成配置',
    );
    const submitBtn = screen.getByTestId('create-task-submit-btn') as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    fireEvent.click(screen.getByTestId('create-task-open-doctor-btn'));
    expect(onOpenDoctor).toHaveBeenCalledTimes(1);
  });

  it('displays Claude Code badge and inline Host Doctor action in TaskWorkspaceHeader when auth missing', () => {
    const onOpenDoctor = vi.fn();
    const task: TaskDetail = {
      hostId: 'host-mac-01',
      taskId: 'task-01',
      projectId: 'proj-01',
      title: '验证 Claude 顶栏状态',
      workMode: 'worktree',
      status: 'running',
      lastTurnSeq: 1,
      permissionLevel: 'supervised',
      defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
      channelId: 'default',
      disposalPolicy: 'create_pr',
      branchName: 'cc/s11-check',
      baseBranch: 'main',
      worktreePath: '/tmp/wt',
      pendingApprovalCount: 0,
      sessionTrustRules: [],
      createdAtMs: 1_760_000_000_000,
      updatedAtMs: 1_760_000_000_000,
    };

    render(
      <TaskWorkspaceHeader
        task={task}
        hostAlias="MacBook-Pro-M4"
        doctorReport={missingClaudeReport}
        cancelling={false}
        cancelError={null}
        onCancelTask={vi.fn()}
        onRetryCancelTask={vi.fn()}
        onOpenHostDoctor={onOpenDoctor}
      />,
    );

    expect(screen.getByTestId('task-header-executor-badge').textContent).toContain(
      'Claude Code · claude-sonnet-4-6',
    );
    fireEvent.click(screen.getByTestId('task-header-open-doctor-btn'));
    expect(onOpenDoctor).toHaveBeenCalledTimes(1);
  });
});
