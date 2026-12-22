import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SessionTrustRule } from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  applyLiveEventBatch,
  createEmptyStreamState,
  type ApprovalCardBlock,
} from '../../stream/streamReducer';
import {
  ApprovalCard,
  SessionTrustOverlay,
  StickyApprovalBanner,
  validateApprovalInputJson,
} from '../index';

function renderWrapped(ui: React.ReactElement) {
  return render(
    <ThemeProvider>
      <OverlayStackProvider>{ui}</OverlayStackProvider>
    </ThemeProvider>,
  );
}

function makeApprovalBlock(overrides: Partial<ApprovalCardBlock> = {}): ApprovalCardBlock {
  return {
    kind: 'approval_card',
    id: 'approval-appr-1',
    approvalId: 'appr-1',
    eventSeq: 10,
    turnSeq: 1,
    risk: 'medium',
    toolName: 'Bash',
    inputJson: JSON.stringify({ command: 'cargo nextest run -p cc-db --force', cwd: '.' }),
    supportsUpdatedInput: true,
    sessionTrustPrefix: 'cargo nextest',
    hibernated: false,
    status: 'pending',
    decision: null,
    decidedBy: null,
    updatedInputJson: null,
    offlineQueuedCmdId: null,
    tsMs: 1_760_000_000_000,
    ...overrides,
  };
}

describe('S-13 approvalValidation & streamReducer', () => {
  it('validates JSON syntax with line numbers and required command/file_path keys', () => {
    const ok = validateApprovalInputJson('Bash', '{"command":"cargo nextest run"}');
    expect(ok.valid).toBe(true);

    const broken = validateApprovalInputJson('Bash', '{\n  "command": "cargo nextest\n}');
    expect(broken.valid).toBe(false);
    expect(broken.errorLine).toBeGreaterThanOrEqual(2);
    expect(broken.message).toContain('语法错误');

    const missingCmd = validateApprovalInputJson('Bash', '{"cwd":"."}');
    expect(missingCmd.valid).toBe(false);
    expect(missingCmd.message).toContain('"command"');

    const missingPath = validateApprovalInputJson('Edit', '{"old_string":"a"}');
    expect(missingPath.valid).toBe(false);
    expect(missingPath.message).toContain('"file_path"');
  });

  it('keeps ApprovalCardBlock intact across approval_requested -> hibernated -> resolved without collapsing', () => {
    const state1 = applyLiveEventBatch(
      createEmptyStreamState(),
      [
        {
          hostId: 'host-1',
          eventSeq: 1,
          projectId: 'proj-1',
          taskId: 'task-1',
          sessionId: 'sess-1',
          tsMs: 1000,
          causalityCmdId: null,
          event: {
            kind: 'approval_requested',
            approval_id: 'appr-1',
            risk: 'high',
            tool_name: 'Bash',
            input_json: '{"command":"git push origin main"}',
            supports_updated_input: true,
            session_trust_prefix: null,
            hibernated: false,
          },
        },
        {
          hostId: 'host-1',
          eventSeq: 2,
          projectId: 'proj-1',
          taskId: 'task-1',
          sessionId: 'sess-1',
          tsMs: 2000,
          causalityCmdId: null,
          event: {
            kind: 'approval_hibernated',
            approval_id: 'appr-1',
          },
        },
      ],
      'MacBook-Pro-M4',
    );

    const card1 = state1.blocks[0] as ApprovalCardBlock;
    expect(card1.kind).toBe('approval_card');
    expect(card1.hibernated).toBe(true);
    expect(card1.status).toBe('pending');
    expect(card1.sessionTrustPrefix).toBeNull();

    const state2 = applyLiveEventBatch(
      state1,
      [
        {
          hostId: 'host-1',
          eventSeq: 3,
          projectId: 'proj-1',
          taskId: 'task-1',
          sessionId: 'sess-1',
          tsMs: 3000,
          causalityCmdId: null,
          event: {
            kind: 'approval_resolved',
            approval_id: 'appr-1',
            decision: 'allow_once',
            decided_by: 'Gordon 的 iPhone',
            updated_input_json: null,
          },
        },
      ],
      'MacBook-Pro-M4',
    );
    const card2 = state2.blocks[0] as ApprovalCardBlock;
    expect(card2.status).toBe('approved');
    expect(card2.decidedBy).toBe('Gordon 的 iPhone');
  });
});

describe('S-13 ApprovalCard, StickyApprovalBanner & SessionTrustOverlay', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    localStorage.clear();
  });

  afterEach(() => {
    vi.useRealTimers();
    localStorage.clear();
  });

  it('strictly omits session trust button when sessionTrustPrefix is null (27 high-risk families)', () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    renderWrapped(
      <ApprovalCard
        hostId="host-1"
        hostAlias="MacBook-Pro-M4"
        taskId="task-1"
        block={makeApprovalBlock({
          approvalId: 'appr-high',
          risk: 'high',
          inputJson: '{"command":"git push origin main"}',
          sessionTrustPrefix: null,
        })}
        isOffline={false}
        onSubmitDecision={onSubmit}
      />,
    );

    expect(screen.getByTestId('approval-allow-once-btn-appr-high')).toBeTruthy();
    expect(screen.getByTestId('approval-reject-btn-appr-high')).toBeTruthy();
    expect(screen.queryByTestId('approval-allow-session-btn-appr-high')).toBeNull();
    expect(screen.queryByText(/本会话信任/)).toBeNull();
  });

  it('debounces JSON preflight at 200ms, disables Allow on invalid JSON, and supports Cmd+Enter & Alt+Enter', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    renderWrapped(
      <ApprovalCard
        hostId="host-1"
        hostAlias="MacBook-Pro-M4"
        taskId="task-1"
        block={makeApprovalBlock()}
        isOffline={false}
        onSubmitDecision={onSubmit}
      />,
    );

    fireEvent.click(screen.getByTestId('approval-rewrite-btn-appr-1'));
    const editor = screen.getByTestId('approval-json-editor-appr-1');

    fireEvent.change(editor, { target: { value: '{\n  "command": "unclosed\n}' } });
    act(() => {
      vi.advanceTimersByTime(220);
    });

    expect(screen.getByRole('alert').textContent).toContain('语法错误');
    expect(
      (screen.getByTestId('approval-allow-once-btn-appr-1') as HTMLButtonElement).disabled,
    ).toBe(true);

    // Fix JSON and trigger Alt+Enter (`AllowSession`)
    fireEvent.change(editor, {
      target: { value: '{"command":"cargo nextest run -p cc-db","cwd":"."}' },
    });
    act(() => {
      vi.advanceTimersByTime(220);
    });
    expect(
      (screen.getByTestId('approval-allow-once-btn-appr-1') as HTMLButtonElement).disabled,
    ).toBe(false);

    const card = screen.getByTestId('approval-card-appr-1');
    await act(async () => {
      fireEvent.keyDown(card, { key: 'Enter', altKey: true });
    });

    expect(onSubmit).toHaveBeenCalledWith(
      expect.objectContaining({
        approvalId: 'appr-1',
        decision: 'allow_session',
        trustPrefix: 'cargo nextest',
        updatedInputJson: '{"command":"cargo nextest run -p cc-db","cwd":"."}',
      }),
    );
  });

  it('preserves unsaved rewrite draft calmly when another device resolves the approval first', () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    const block = makeApprovalBlock({ approvalId: 'appr-race' });
    const { rerender } = renderWrapped(
      <ApprovalCard
        hostId="host-1"
        hostAlias="MacBook-Pro-M4"
        taskId="task-1"
        block={block}
        isOffline={false}
        onSubmitDecision={onSubmit}
      />,
    );

    fireEvent.click(screen.getByTestId('approval-rewrite-btn-appr-race'));
    fireEvent.change(screen.getByTestId('approval-json-editor-appr-race'), {
      target: { value: '{"command":"cargo nextest run --no-fail-fast"}' },
    });

    // Simulate remote iPhone approval convergence
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <ApprovalCard
            hostId="host-1"
            hostAlias="MacBook-Pro-M4"
            taskId="task-1"
            block={{
              ...block,
              status: 'approved',
              decision: 'allow_once',
              decidedBy: 'Gordon 的 iPhone',
            }}
            isOffline={false}
            onSubmitDecision={onSubmit}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('approval-heading-appr-race').textContent).toContain(
      '已由 Gordon 的 iPhone 批准并执行',
    );
    expect(screen.queryByTestId('approval-error-banner-appr-race')).toBeNull();
    expect(screen.getByTestId('approval-race-draft-appr-race').textContent).toContain(
      '已保留你的未提交修改草稿（5s 内可复制）',
    );
    expect(screen.getByTestId('approval-race-draft-appr-race').textContent).toContain(
      '--no-fail-fast',
    );
  });

  it('renders StickyApprovalBanner and SessionTrustOverlay revoke & empty states', async () => {
    const onJump = vi.fn();
    renderWrapped(<StickyApprovalBanner pendingCount={2} onJumpToApproval={onJump} />);
    const banner = screen.getByTestId('sticky-approval-banner');
    expect(banner.textContent).toContain('有 2 项操作待你审批 · 点击定位');
    fireEvent.click(banner);
    expect(onJump).toHaveBeenCalledTimes(1);

    const rules: SessionTrustRule[] = [
      {
        ruleId: 'trust-1',
        kind: 'shell_prefix',
        pattern: 'cargo nextest',
        createdAtMs: 1_760_000_000_000,
      },
    ];
    const onRevoke = vi.fn().mockResolvedValue(undefined);
    const { rerender } = renderWrapped(
      <SessionTrustOverlay
        open
        onClose={vi.fn()}
        hostAlias="MacBook-Pro-M4"
        rules={rules}
        onRevokeRule={onRevoke}
      />,
    );

    expect(screen.getByTestId('session-trust-rule-trust-1').textContent).toContain('cargo nextest');
    await act(async () => {
      fireEvent.click(screen.getByTestId('session-trust-revoke-trust-1'));
    });
    expect(onRevoke).toHaveBeenCalledWith('trust-1');

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <SessionTrustOverlay
            open
            onClose={vi.fn()}
            hostAlias="MacBook-Pro-M4"
            rules={[]}
            onRevokeRule={onRevoke}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('session-trust-empty').textContent).toContain(
      '当前任务没有临时信任规则。',
    );
  });

  it('keeps Approve guarded when collapsing an invalid dirty draft, guards IME composition, and shows >150ms single-row revoke copy', async () => {
    vi.useFakeTimers();
    try {
      const onSubmit = vi.fn().mockResolvedValue(undefined);
      const block = makeApprovalBlock({ approvalId: 'appr-collapse-guard' });
      renderWrapped(
        <ApprovalCard
          hostId="host-1"
          hostAlias="MacBook-Pro-M4"
          taskId="task-1"
          block={block}
          isOffline={false}
          onSubmitDecision={onSubmit}
        />,
      );

      // Open editor, enter invalid JSON, wait 200ms, then collapse editor
      fireEvent.click(screen.getByTestId('approval-rewrite-btn-appr-collapse-guard'));
      fireEvent.change(screen.getByTestId('approval-json-editor-appr-collapse-guard'), {
        target: { value: '{"command": "cargo test"' },
      });
      act(() => {
        vi.advanceTimersByTime(220);
      });
      fireEvent.click(screen.getByTestId('approval-close-editor-btn-appr-collapse-guard'));

      // Even after collapsing the editor, invalid dirty draft MUST keep Approve disabled!
      const allowBtn = screen.getByTestId(
        'approval-allow-once-btn-appr-collapse-guard',
      ) as HTMLButtonElement;
      expect(allowBtn.disabled).toBe(true);
      fireEvent.click(allowBtn);
      expect(onSubmit).not.toHaveBeenCalled();

      // Restore valid JSON and verify IME composition guards Cmd+Enter
      fireEvent.click(screen.getByTestId('approval-rewrite-btn-appr-collapse-guard'));
      fireEvent.click(screen.getByTestId('approval-restore-btn-appr-collapse-guard'));
      act(() => {
        vi.advanceTimersByTime(220);
      });
      const card = screen.getByTestId('approval-card-appr-collapse-guard');
      fireEvent.compositionStart(card);
      fireEvent.keyDown(card, { key: 'Enter', metaKey: true });
      expect(onSubmit).not.toHaveBeenCalled();
      fireEvent.compositionEnd(card);

      // Single-row `×` revoke > 150ms shows explicit `正在撤销临时信任…` phase copy
      let finishRevoke!: () => void;
      const slowRevoke = vi.fn(
        () =>
          new Promise<void>((resolve) => {
            finishRevoke = resolve;
          }),
      );
      const rules: SessionTrustRule[] = [
        {
          ruleId: 'trust-slow',
          kind: 'shell_prefix',
          pattern: 'cargo nextest',
          createdAtMs: 1_760_000_000_000,
        },
      ];
      renderWrapped(
        <SessionTrustOverlay
          open
          onClose={vi.fn()}
          hostAlias="MacBook-Pro-M4"
          rules={rules}
          onRevokeRule={slowRevoke}
        />,
      );
      fireEvent.click(screen.getByTestId('session-trust-revoke-trust-slow'));
      expect(screen.queryByTestId('session-trust-revoking-status')).toBeNull();
      act(() => {
        vi.advanceTimersByTime(160);
      });
      expect(screen.getByTestId('session-trust-revoking-status').textContent).toContain(
        '正在撤销临时信任…',
      );
      await act(async () => {
        finishRevoke();
        await Promise.resolve();
      });
    } finally {
      vi.useRealTimers();
    }
  });
});
