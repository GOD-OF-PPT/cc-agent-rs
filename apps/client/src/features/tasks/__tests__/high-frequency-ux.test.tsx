import fs from 'node:fs';
import path from 'node:path';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  ProjectSummary,
  TaskDetail,
} from '../../../bridge/generated';
import type { ReactElement } from 'react';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import { Button, ComposerInput, OverlayStackProvider, QuietContactFooter, ThemeProvider } from '../../../design-system';

function renderWithProviders(ui: ReactElement) {
  const result = render(
    <ThemeProvider>
      <OverlayStackProvider>{ui}</OverlayStackProvider>
    </ThemeProvider>,
  );
  return {
    ...result,
    rerender: (nextUi: ReactElement) =>
      result.rerender(
        <ThemeProvider>
          <OverlayStackProvider>{nextUi}</OverlayStackProvider>
        </ThemeProvider>,
      ),
  };
}
import { ApprovalCard } from '../../approvals/ApprovalCard';
import { DiffInspectorPanel } from '../../diff/DiffInspectorPanel';
import { MobileSessionsRootView } from '../../inbox/MobileSessionsRootView';
import { MultiHostSwitcher } from '../../inbox/MultiHostSwitcher';
import { AddProjectOverlay } from '../../projects/AddProjectOverlay';
import { ProjectSidebar } from '../../projects/ProjectSidebar';
import { SidebarQuotaHealthBar } from '../../quota/SidebarQuotaHealthBar';
import { EngineeringStreamView } from '../../stream/EngineeringStreamView';
import { MarkdownMessage } from '../../stream/MarkdownMessage';
import type { ApprovalCardBlock } from '../../stream/streamReducer';
import { CreateTaskOverlay } from '../CreateTaskOverlay';
import { ProjectQuickStartComposer } from '../ProjectQuickStartComposer';
import { TaskWorkspaceHeader } from '../TaskWorkspaceHeader';
import { deriveTaskTitleFromPrompt } from '../taskValidation';

const HOST: HostSummary = {
  hostId: 'host-win-01',
  alias: 'Win11-Workstation',
  osKind: 'windows',
  online: true,
  rttMs: 2,
  routeTier: 'tier0_ipc',
  lastEventSeq: 12,
  authorizedDeviceCount: 1,
};

const HOST_2: HostSummary = {
  hostId: 'host-mac-02',
  alias: 'MacStudio-M4',
  osKind: 'macos',
  online: true,
  rttMs: 8,
  routeTier: 'tier1_lan_quic',
  lastEventSeq: 8,
  authorizedDeviceCount: 2,
};

const SNAPSHOT_LOCAL: HostConnectionSnapshot = {
  hostId: 'host-win-01',
  hostAlias: 'Win11-Workstation',
  routeTier: 'tier0_ipc',
  phase: 'ready',
  rttUs: 1200,
  clientProtocolMajor: 2,
  clientProtocolMinor: 0,
  relayReachable: true,
  lastEventSeq: 12,
  offlineQueuedCount: 0,
  offlineUsedBytes: 0,
  offlineQuotaBytes: 8 * 1024 * 1024,
  capabilities: {
    protocolMajor: 2,
    protocolMinor: 0,
    supportsTurnRollback: true,
    supportsRemoteClone: true,
    supportsRmcpTeam: true,
    supportsStr0mLan: true,
  },
  statusError: null,
};

const PROJECT: ProjectSummary = {
  projectId: 'proj-win-01',
  name: 'cc-agent-rs',
  repoPath: 'C:\\workspace\\cc-agent-rs',
  githubRepo: null,
  defaultBranch: 'master',
  safeCommands: [],
  deployCommand: null,
  maxConcurrent: 3,
  fallbackChain: [],
  createdAtMs: 1_760_000_000_000,
};

const SETTINGS: EffectiveSettings = {
  hostId: 'host-win-01',
  defaultTriple: {
    harness: 'claude',
    modelId: 'claude-sonnet-4-6',
    effort: 'high',
  },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: null,
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: null,
  dndEndHhmm: null,
  dndTimezone: null,
  equivalenceGroups: [],
  quotaWarningPct: 75,
};

function makeTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    taskId: 'task-hf-01',
    hostId: HOST.hostId,
    projectId: PROJECT.projectId,
    title: '优化高频工作流',
    status: 'paused_standby',
    workMode: 'worktree',
    worktreePath: 'C:\\workspace\\cc-agent-rs\\.worktrees\\task-hf-01',
    branchName: 'cc/hf-ux-01',
    baseBranch: 'master',
    defaultTriple: {
      harness: 'claude',
      modelId: 'claude-sonnet-4-6',
      effort: 'high',
    },
    channelId: 'default',
    permissionLevel: 'supervised',
    disposalPolicy: 'create_pr',
    lastTurnSeq: 0,
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_000_000,
    ...overrides,
  };
}

function makeApprovalBlock(overrides: Partial<ApprovalCardBlock> = {}): ApprovalCardBlock {
  return {
    kind: 'approval_card',
    id: 'appr-block-1',
    eventSeq: 22,
    turnSeq: 1,
    tsMs: 1_760_000_000_000,
    approvalId: 'appr-hf-01',
    toolName: 'Bash',
    inputJson: '{"command":"rm -rf dist"}',
    risk: 'high',
    supportsUpdatedInput: true,
    sessionTrustPrefix: null,
    status: 'pending',
    hibernated: false,
    decision: null,
    decidedBy: null,
    updatedInputJson: null,
    offlineQueuedCmdId: null,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  localStorage.clear();
});

describe('Windows WebView2 Scrollbar & Native Form Hygiene', () => {
  const clientSrcDir = path.resolve(__dirname, '../../..');

  it('defines semantic scrollbar tokens for dark and light themes without disabling webkit rounding', () => {
    const tokensCss = fs.readFileSync(path.join(clientSrcDir, 'design-system/tokens.css'), 'utf8');
    const baseCss = fs.readFileSync(path.join(clientSrcDir, 'design-system/base.css'), 'utf8');
    const termCss = fs.readFileSync(
      path.join(clientSrcDir, 'features/terminal/TerminalPane.css'),
      'utf8',
    );
    const primCss = fs.readFileSync(
      path.join(clientSrcDir, 'design-system/primitives.css'),
      'utf8',
    );

    expect(tokensCss).toContain('--scrollbar-thumb:');
    expect(tokensCss).toContain('--scrollbar-thumb-hover:');
    expect(tokensCss).toContain('--scrollbar-thumb-active:');
    expect(tokensCss).toContain('--scrollbar-track:');

    expect(baseCss).toContain('::-webkit-scrollbar');
    expect(baseCss).toContain('::-webkit-scrollbar-button');
    expect(baseCss).toContain('::-webkit-scrollbar-corner');
    expect(baseCss).toContain('::-webkit-resizer');
    expect(baseCss).toContain('var(--scrollbar-thumb)');
    expect(baseCss).not.toMatch(/scrollbar-width\s*:/);
    expect(baseCss).not.toMatch(/scrollbar-color\s*:/);

    expect(termCss).toMatch(/\.cc-pty-xterm-host\s+\.xterm-viewport[\s\S]*overflow-y:\s*auto;/);
    expect(primCss).toMatch(/\.cc-composer-textarea[\s\S]*resize:\s*none;/);
  });

  it('auto-grows ComposerInput textarea cleanly and resets inline height when cleared', () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <ComposerInput
        value=""
        onChange={onChange}
        onSubmit={vi.fn()}
        mode="idle"
        placeholder="输入指令…"
        data-testid="auto-grow-composer"
      />,
    );
    const textarea = screen.getByTestId('auto-grow-composer-textarea') as HTMLTextAreaElement;
    Object.defineProperty(textarea, 'scrollHeight', { configurable: true, value: 120 });

    rerender(
      <ComposerInput
        value={'第一行\n第二行\n第三行'}
        onChange={onChange}
        onSubmit={vi.fn()}
        mode="idle"
        placeholder="输入指令…"
        data-testid="auto-grow-composer"
      />,
    );
    expect(textarea.style.height).toBe('120px');

    rerender(
      <ComposerInput
        value=""
        onChange={onChange}
        onSubmit={vi.fn()}
        mode="idle"
        placeholder="输入指令…"
        data-testid="auto-grow-composer"
      />,
    );
    expect(textarea.style.height).toBe('');
  });
});

describe('HF-01 & HF-02: MultiHostSwitcher cues and local folder picker resilience', () => {
  it('distinguishes active host diagnostics cue from inactive host switching cue', () => {
    const onSelectHost = vi.fn();
    const onOpenDiagnostics = vi.fn();
    render(
      <MultiHostSwitcher
        hosts={[HOST, HOST_2]}
        activeHostId={HOST.hostId}
        snapshotsByHost={{ [HOST.hostId]: SNAPSHOT_LOCAL }}
        unmutedCountByHost={{}}
        onSelectHost={onSelectHost}
        onOpenDiagnostics={onOpenDiagnostics}
        onPairNewHost={vi.fn()}
      />,
    );

    const activePill = screen.getByTestId(`multi-host-pill-${HOST.hostId}`);
    const inactivePill = screen.getByTestId(`multi-host-pill-${HOST_2.hostId}`);
    expect(activePill.getAttribute('title')).toContain('连接与路由诊断');
    expect(inactivePill.getAttribute('title')).toContain(HOST_2.alias);

    fireEvent.click(activePill);
    expect(onOpenDiagnostics).toHaveBeenCalledTimes(1);
    fireEvent.click(inactivePill);
    expect(onSelectHost).toHaveBeenCalledWith(HOST_2.hostId);
  });

  it('shows local folder picker button on first frame when host.routeTier is tier0_ipc before snapshot hydrates', () => {
    renderWithProviders(
      <AddProjectOverlay
        open
        onClose={vi.fn()}
        host={HOST}
        snapshot={null}
        effectiveSettings={SETTINGS}
        existingProjects={[]}
        onPreflightPath={vi.fn().mockResolvedValue({
          normalizedPath: PROJECT.repoPath,
          exists: true,
          isGitRepo: true,
          detectedBranch: 'master',
          existingProjectId: null,
          suggestedName: 'cc-agent-rs',
        })}
        onPickLocalDirectory={vi.fn().mockResolvedValue('C:\\workspace\\demo')}
        onRegisterProject={vi.fn().mockResolvedValue({ queuedOffline: false })}
        onStartClone={vi.fn().mockResolvedValue(undefined)}
        onJumpToExistingProject={vi.fn()}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    expect(screen.getByTestId('project-pick-dir-btn')).toBeTruthy();
  });
});

describe('HF-03: Zero-Modal ProjectQuickStartComposer & CreateTaskOverlay initialPrompt', () => {
  it('derives clean titles from markdown or long CJK prompts', () => {
    expect(deriveTaskTitleFromPrompt('  ### 修复 Windows 下滚动条样式  \n补充说明')).toBe(
      '修复 Windows 下滚动条样式',
    );
    const longPrompt = '这是一个超过四十八个汉字长度的复杂工程任务描述用来验证自动标题推导会在恰当码点处安全截断并追加标准省略号不乱码';
    const derived = deriveTaskTitleFromPrompt(longPrompt);
    expect(derived.endsWith('…')).toBe(true);
    expect(Array.from(derived).length).toBeLessThanOrEqual(48);
    expect(deriveTaskTitleFromPrompt('   \n  ')).toBe('新编码任务');
  });

  it('creates task with auto-derived title + initialPrompt directly from ProjectQuickStartComposer and guards IME 229', async () => {
    const onQuickCreateTask = vi.fn().mockResolvedValue({ queuedOffline: false });
    renderWithProviders(
      <ProjectQuickStartComposer
        host={HOST}
        snapshot={SNAPSHOT_LOCAL}
        project={PROJECT}
        effectiveSettings={SETTINGS}
        existingTasks={[]}
        onQuickCreateTask={onQuickCreateTask}
        onOpenAdvancedCreate={vi.fn()}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    const textarea = screen.getByTestId('project-quick-start-composer-textarea');
    fireEvent.change(textarea, {
      target: { value: '修复 Windows 滚动条样式并补充回归单测' },
    });

    // IME keyCode 229 must NEVER submit
    fireEvent.keyDown(textarea, { key: 'Enter', keyCode: 229 });
    expect(onQuickCreateTask).not.toHaveBeenCalled();

    // Real Enter submits immediately with derived title and initialPrompt
    fireEvent.keyDown(textarea, { key: 'Enter' });
    await waitFor(() => expect(onQuickCreateTask).toHaveBeenCalledTimes(1));

    expect(onQuickCreateTask).toHaveBeenCalledWith(
      expect.objectContaining({
        projectId: PROJECT.projectId,
        title: '修复 Windows 滚动条样式并补充回归单测',
        workMode: 'worktree',
        baseBranch: 'master',
        initialPrompt: '修复 Windows 滚动条样式并补充回归单测',
      }),
      { preferOfflineMailbox: false },
    );
    await waitFor(() =>
      expect((textarea as HTMLTextAreaElement).value).toBe(''),
    );
  });

  it('preserves quick-start draft verbatim on WORKSPACE_MAIN_DIR_BUSY error and offers 1-click worktree retry', async () => {
    const onQuickCreateTask = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'WORKSPACE_MAIN_DIR_BUSY',
        hostId: HOST.alias,
        harness: null,
        summary: '主目录已被占用',
        recovery: { kind: 'switch_worktree', label: '改用隔离 Worktree 重试' },
      })
      .mockResolvedValueOnce({ queuedOffline: false });

    renderWithProviders(
      <ProjectQuickStartComposer
        host={HOST}
        snapshot={SNAPSHOT_LOCAL}
        project={PROJECT}
        effectiveSettings={SETTINGS}
        existingTasks={[]}
        onQuickCreateTask={onQuickCreateTask}
        onOpenAdvancedCreate={vi.fn()}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByTestId('quickstart-workmode-toggle'));
    const textarea = screen.getByTestId('project-quick-start-composer-textarea');
    fireEvent.change(textarea, { target: { value: '重构审批附言提交流程' } });
    fireEvent.click(screen.getByTestId('project-quick-start-composer-submit'));

    await waitFor(() => expect(screen.getByTestId('quickstart-error-banner')).toBeTruthy());
    expect((textarea as HTMLTextAreaElement).value).toBe('重构审批附言提交流程');

    fireEvent.click(screen.getByText('改用隔离 Worktree 重试'));
    await waitFor(() => expect(onQuickCreateTask).toHaveBeenCalledTimes(2));
    expect(onQuickCreateTask.mock.calls[1]![0].workMode).toBe('worktree');
  });

  it('allows CreateTaskOverlay to auto-derive title from optional initialPrompt', async () => {
    const onCreateTask = vi.fn().mockResolvedValue({ queuedOffline: false });
    renderWithProviders(
      <CreateTaskOverlay
        open
        onClose={vi.fn()}
        host={HOST}
        snapshot={SNAPSHOT_LOCAL}
        project={PROJECT}
        effectiveSettings={SETTINGS}
        existingTasks={[]}
        onCreateTask={onCreateTask}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    expect(
      (screen.getByTestId('create-task-submit-btn') as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.change(screen.getByTestId('create-task-initial-prompt-input'), {
      target: { value: '为 Diff 审阅补齐真实统一差异视口' },
    });

    const liveSubmitBtn = screen.getByTestId('create-task-submit-btn') as HTMLButtonElement;
    expect(liveSubmitBtn.disabled).toBe(false);
    expect(liveSubmitBtn.textContent).toContain('创建并立即发送');

    fireEvent.click(liveSubmitBtn);
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledTimes(1));
    expect(onCreateTask).toHaveBeenCalledWith(
      expect.objectContaining({
        title: '为 Diff 审阅补齐真实统一差异视口',
        initialPrompt: '为 Diff 审阅补齐真实统一差异视口',
      }),
      { preferOfflineMailbox: false },
    );
  });
});

describe('HF-05 & HF-06: ApprovalCard reject-with-note and TaskWorkspaceHeader lifecycle emphasis', () => {
  it('supports inline reject-with-note with Escape isolation alongside 1-click reject', async () => {
    const onSubmitDecision = vi.fn().mockResolvedValue(undefined);
    const outerKeyDown = vi.fn();
    const block = makeApprovalBlock();

    const { rerender } = renderWithProviders(
      <div onKeyDown={outerKeyDown}>
        <ApprovalCard
          hostId={HOST.hostId}
          hostAlias={HOST.alias}
          taskId="task-hf-01"
          block={block}
          isOffline={false}
          onSubmitDecision={onSubmitDecision}
        />
      </div>,
    );

    fireEvent.click(screen.getByTestId(`approval-reject-note-toggle-${block.approvalId}`));
    const notePanel = screen.getByTestId(`approval-reject-note-panel-${block.approvalId}`);
    const noteInput = screen.getByTestId(`approval-reject-note-input-${block.approvalId}`);
    const confirmNoteBtn = screen.getByTestId(
      `approval-reject-with-note-submit-${block.approvalId}`,
    ) as HTMLButtonElement;
    expect(confirmNoteBtn.disabled).toBe(true);

    // Escape closes note panel without leaking to outer modal
    fireEvent.keyDown(noteInput, { key: 'Escape' });
    expect(screen.queryByTestId(`approval-reject-note-panel-${block.approvalId}`)).toBeNull();
    expect(outerKeyDown).not.toHaveBeenCalled();

    // Re-open, verify Alt+Enter does NOT bubble to card-level allow_session, then type guidance and submit
    fireEvent.click(screen.getByTestId(`approval-reject-note-toggle-${block.approvalId}`));
    fireEvent.keyDown(screen.getByTestId(`approval-reject-note-input-${block.approvalId}`), {
      key: 'Enter',
      altKey: true,
    });
    expect(onSubmitDecision).not.toHaveBeenCalled();
    fireEvent.change(screen.getByTestId(`approval-reject-note-input-${block.approvalId}`), {
      target: { value: '请改用 cargo check，不要删 dist' },
    });
    expect(notePanel).toBeTruthy();
    fireEvent.click(
      screen.getByTestId(`approval-reject-with-note-submit-${block.approvalId}`),
    );

    await waitFor(() => expect(onSubmitDecision).toHaveBeenCalledTimes(1));
    expect(onSubmitDecision).toHaveBeenCalledWith({
      approvalId: block.approvalId,
      decision: 'reject',
      updatedInputJson: '请改用 cargo check，不要删 dist',
      trustPrefix: null,
      forceOfflineMailbox: false,
    });

    // Settled rejected card calmly shows submitted note
    rerender(
      <div onKeyDown={outerKeyDown}>
        <ApprovalCard
          hostId={HOST.hostId}
          hostAlias={HOST.alias}
          taskId="task-hf-01"
          block={{ ...block, status: 'rejected', decision: 'reject', decidedBy: 'Desktop' }}
          isOffline={false}
          onSubmitDecision={onSubmitDecision}
        />
      </div>,
    );
    expect(
      screen.getByTestId(`approval-reject-note-settled-${block.approvalId}`).textContent,
    ).toContain('请改用 cargo check，不要删 dist');
  });

  it('demotes 交付收尾 on empty tasks and elevates it to primary CTA when changes exist', () => {
    const emptyTask = makeTask({ lastTurnSeq: 0 });
    const { rerender } = render(
      <TaskWorkspaceHeader
        task={emptyTask}
        hostAlias={HOST.alias}
        cancelling={false}
        cancelError={null}
        onCancelTask={vi.fn()}
        onRetryCancelTask={vi.fn()}
        onOpenDisposeTask={vi.fn()}
        diffChangedFileCount={0}
      />,
    );

    const disposeEmpty = screen.getByTestId('task-header-dispose-btn');
    const cancelBtn = screen.getByTestId('task-header-cancel-btn');
    expect(disposeEmpty.getAttribute('data-delivery-ready')).toBe('false');
    expect(disposeEmpty.className).toContain('cc-btn--secondary');
    expect(cancelBtn.className).toContain('cc-task-cancel-quiet-btn');

    rerender(
      <TaskWorkspaceHeader
        task={makeTask({ lastTurnSeq: 2 })}
        hostAlias={HOST.alias}
        cancelling={false}
        cancelError={null}
        onCancelTask={vi.fn()}
        onRetryCancelTask={vi.fn()}
        onOpenDisposeTask={vi.fn()}
        diffChangedFileCount={3}
      />,
    );

    const disposeReady = screen.getByTestId('task-header-dispose-btn');
    expect(disposeReady.getAttribute('data-delivery-ready')).toBe('true');
    expect(disposeReady.className).toContain('cc-btn--primary');
    expect(disposeReady.textContent).toContain('3');
  });

  it('HF-04: renders clickable composer executor switch button alongside workmode and permission badges', () => {
    const onOpenHandoffSwitcher = vi.fn();
    const bridge = createFixtureBridge();
    renderWithProviders(
      <BridgeProvider bridge={bridge}>
        <EngineeringStreamView
          host={HOST}
          snapshot={SNAPSHOT_LOCAL}
          taskId="task-hf-01"
          task={makeTask()}
          onOpenHandoffSwitcher={onOpenHandoffSwitcher}
        />
      </BridgeProvider>,
    );

    const switchBtn = screen.getByTestId('composer-executor-switch-btn');
    expect(switchBtn.textContent).toContain('Claude');
    expect(switchBtn.textContent).toContain('claude-sonnet-4-6');
    expect(screen.getByTestId('composer-workmode-badge').textContent).toBe('隔离 Worktree');
    expect(screen.getByTestId('composer-permission-badge').textContent).toBe('受控审批');

    fireEvent.click(switchBtn);
    expect(onOpenHandoffSwitcher).toHaveBeenCalledTimes(1);
  });

  it('v2.0: Button auto-forwards disabledReason to native title and preserves explicit title', () => {
    render(
      <>
        <Button
          variant="primary"
          disabled
          disabledReason="宿主机离线，暂不可执行"
          data-testid="btn-auto-title"
        >
          发送
        </Button>
        <Button
          variant="secondary"
          disabled
          disabledReason="默认禁用提示"
          title="自定义提示"
          data-testid="btn-explicit-title"
        >
          自定义
        </Button>
      </>,
    );
    expect(screen.getByTestId('btn-auto-title').getAttribute('title')).toBe(
      '宿主机离线，暂不可执行',
    );
    expect(screen.getByTestId('btn-explicit-title').getAttribute('title')).toBe('自定义提示');
  });

  it('v2.0: QuietContactFooter compact mode renders untruncated email and crisp icon copy trigger', () => {
    render(<QuietContactFooter compact />);
    expect(screen.getByText('gordonhu2025@gmail.com')).toBeTruthy();
    const copyBtn = screen.getByTestId('contact-footer-copy-btn');
    expect(copyBtn.getAttribute('aria-label')).toContain('复制');
    expect(copyBtn.textContent?.trim()).toBe('');
  });

  it('v2.0: EngineeringStreamView zero-project 3-step onboarding and requireProjectForSend guard', () => {
    const onOpenAddProjectMode = vi.fn();
    const bridge = createFixtureBridge();
    renderWithProviders(
      <BridgeProvider bridge={bridge}>
        <EngineeringStreamView
          host={HOST}
          snapshot={SNAPSHOT_LOCAL}
          project={null}
          task={null}
          onOpenAddProjectMode={onOpenAddProjectMode}
          requireProjectForSend
        />
      </BridgeProvider>,
    );

    expect(screen.getByTestId('stream-empty-state')).toBeTruthy();
    fireEvent.click(screen.getByTestId('stream-empty-add-project-btn'));
    expect(onOpenAddProjectMode).toHaveBeenCalledWith('local');
    fireEvent.click(screen.getByTestId('stream-empty-clone-project-btn'));
    expect(onOpenAddProjectMode).toHaveBeenCalledWith('clone');

    const textarea = screen.getByTestId('stream-composer-textarea');
    fireEvent.change(textarea, { target: { value: '测试无项目拦截' } });
    const submitBtn = screen.getByTestId('stream-composer-submit') as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);
    expect(submitBtn.getAttribute('title')).toContain('添加本地项目');
  });

  it('v2.0: TaskWorkspaceHeader quickstart trigger and DiffInspectorPanel desktop/mobile PR delivery buttons', async () => {
    const onOpenQuickStart = vi.fn();
    const onOpenDisposeTask = vi.fn();
    render(
      <TaskWorkspaceHeader
        task={makeTask({ lastTurnSeq: 1 })}
        hostAlias={HOST.alias}
        cancelling={false}
        cancelError={null}
        onCancelTask={vi.fn()}
        onRetryCancelTask={vi.fn()}
        onOpenQuickStart={onOpenQuickStart}
        onOpenDisposeTask={onOpenDisposeTask}
        diffChangedFileCount={2}
      />,
    );
    fireEvent.click(screen.getByTestId('task-header-quickstart-btn'));
    expect(onOpenQuickStart).toHaveBeenCalledTimes(1);

    const bridge = createFixtureBridge();
    const origListChangedFiles = bridge.listChangedFiles.bind(bridge);
    bridge.listChangedFiles = async () => [
      {
        relPath: 'src/main.rs',
        status: 'M',
        additions: 12,
        deletions: 3,
        isBinary: false,
        collapsedByDefault: false,
        blake3Hex: 'a'.repeat(64),
      },
    ];
    const origGetDiffViewport = bridge.getDiffViewport.bind(bridge);
    bridge.getDiffViewport = async () => ({
      relPath: 'src/main.rs',
      startLine: 0,
      totalLines: 1,
      lines: ['+fn main() {}'],
      oldLineNumbers: [null],
      newLineNumbers: [1],
      isBinary: false,
      collapsedByDefault: false,
      highlightedTokensJson: null,
    });

    const { rerender } = renderWithProviders(
      <BridgeProvider bridge={bridge}>
        <DiffInspectorPanel
          host={HOST}
          snapshot={SNAPSHOT_LOCAL}
          task={makeTask({ lastTurnSeq: 1 })}
          isMobile={false}
          embeddedInTabs
          onOpenIdeSettings={vi.fn()}
          onOpenDisposeTask={onOpenDisposeTask}
        />
      </BridgeProvider>,
    );

    await waitFor(() => expect(screen.getByTestId('diff-open-dispose-btn')).toBeTruthy());
    fireEvent.click(screen.getByTestId('diff-open-dispose-btn'));
    expect(onOpenDisposeTask).toHaveBeenCalledTimes(1);

    rerender(
      <BridgeProvider bridge={bridge}>
        <DiffInspectorPanel
          host={HOST}
          snapshot={SNAPSHOT_LOCAL}
          task={makeTask({ lastTurnSeq: 1 })}
          isMobile
          embeddedInTabs={false}
          onOpenIdeSettings={vi.fn()}
          onOpenDisposeTask={onOpenDisposeTask}
        />
      </BridgeProvider>,
    );
    await waitFor(() => expect(screen.getByTestId('diff-mobile-dispose-btn')).toBeTruthy());
    fireEvent.click(screen.getByTestId('diff-mobile-dispose-btn'));
    expect(onOpenDisposeTask).toHaveBeenCalledTimes(2);

    bridge.listChangedFiles = origListChangedFiles;
    bridge.getDiffViewport = origGetDiffViewport;
  });

  it('v2.1: renders MarkdownMessage assistant header with copy feedback, GFM table, SidebarQuotaHealthBar meter, and MobileSessionsRootView hierarchy', () => {
    const onOpenCreateTask = vi.fn();
    renderWithProviders(
      <>
        <MarkdownMessage
          harness="claude"
          modelId="claude-sonnet-4-6"
          tsMs={1_760_000_000_000}
          showHeader
          block={{
            kind: 'assistant_message',
            id: 'msg-v21',
            eventSeq: 10,
            turnSeq: 1,
            text: '## 结果汇总\n\n| 项 | 状态 |\n| --- | --- |\n| 侧边栏 | 通过 |\n\n> 提示：已验证安全外链。',
            streaming: false,
            startedAtMs: 1_760_000_000_000,
            tps: 62.4,
          }}
        />
        <SidebarQuotaHealthBar
          quotas={[
            {
              harness: 'claude',
              channelId: 'default',
              usagePct: 78,
              health: 'warning',
              resetsAtMs: null,
              updatedAtMs: 1_760_000_000_000,
            },
          ]}
          effectiveSettings={SETTINGS}
        />
        <ProjectSidebar
          hostId={HOST.hostId}
          hostAlias={HOST.alias}
          projects={[PROJECT]}
          projectsLoading={false}
          projectsError={null}
          activeProjectId={PROJECT.projectId}
          tasks={[makeTask({ pendingApprovalCount: 2 })]}
          activeTaskId="task-hf-01"
          cloneJobs={[]}
          onSelectProject={vi.fn()}
          onSelectTask={vi.fn()}
          onOpenCreateTask={onOpenCreateTask}
          onOpenAddProject={vi.fn()}
          onOpenProjectSettings={vi.fn()}
          onCancelClone={vi.fn()}
          onRetryClone={vi.fn()}
          onDismissFailedClone={vi.fn()}
          onOpenHostDoctor={vi.fn()}
          onRetryLoadProjects={vi.fn()}
        />
        <MobileSessionsRootView
          hosts={[HOST]}
          activeHost={HOST}
          snapshotsByHost={{ [HOST.hostId]: SNAPSHOT_LOCAL }}
          unmutedCountByHost={{}}
          projects={[PROJECT]}
          tasks={[makeTask({ pendingApprovalCount: 1 })]}
          activeProjectId={PROJECT.projectId}
          activeTaskId="task-hf-01"
          onSelectHost={vi.fn()}
          onOpenDiagnostics={vi.fn()}
          onPairNewHost={vi.fn()}
          onSelectTask={vi.fn()}
          onOpenProjectsDrawer={vi.fn()}
          onOpenCreateTask={vi.fn()}
        />
      </>,
    );

    expect(screen.getByTestId('stream-assistant-head').textContent).toContain('Claude Code');
    expect(screen.getByTestId('stream-tps-value').textContent).toBe('62.4 tok/s');
    expect(screen.getByTestId('stream-markdown-table')).toBeTruthy();
    const copyMsgBtn = screen.getByTestId('stream-assistant-copy-btn');
    fireEvent.click(copyMsgBtn);
    expect(copyMsgBtn.textContent).toContain('已复制');

    const meter = screen.getByTestId('sidebar-quota-meter');
    expect(meter.getAttribute('aria-valuenow')).toBe('78');

    fireEvent.click(screen.getByTestId(`project-new-task-btn-${PROJECT.projectId}`));
    expect(onOpenCreateTask).toHaveBeenCalledWith(PROJECT.projectId);

    const mobileSession = screen.getByTestId('mobile-root-session-task-hf-01');
    expect(mobileSession.textContent).toContain('待审批 1');
    expect(mobileSession.textContent).toContain('Claude');
  });
});
