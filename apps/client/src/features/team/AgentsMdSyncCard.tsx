import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
import type { AppError } from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  Kbd,
  MiddleTruncate,
} from '../../design-system';
import type { AgentsMdSyncBlock } from '../stream/streamReducer';
import {
  formatTeamRoleShort,
  getTeamRoleBadgeTone,
  isStructuredAppError,
} from './teamValidation';
import './Team.css';

const OPTIMISTIC_PHASE_DELAY_MS = 150;
const SLOW_ESCAPE_DELAY_MS = 5_000;

export interface AgentsMdDecisionSubmitRequest {
  proposalId: string;
  approved: boolean;
  forceOfflineMailbox?: boolean;
}

export interface AgentsMdSyncCardProps {
  hostAlias: string;
  block: AgentsMdSyncBlock;
  isTaskTerminal: boolean;
  isOffline: boolean;
  isMobile: boolean;
  highlighted?: boolean;
  onToggleExpand: (blockId: string) => void;
  onSubmitDecision: (
    req: AgentsMdDecisionSubmitRequest,
  ) => Promise<{ queuedOffline?: boolean } | void>;
  onRevokeOfflineDecision?: (clientCmdId: string) => Promise<void>;
  onSyncLatestState?: () => void;
}

/**
 * In-stream `AGENTS.md` Unified Diff confirmation card (`S-25` §二/§三).
 *
 * - Strictly upholds `CS-05`: pending proposal NEVER auto-collapses; honors `userToggled` once decided.
 * - Strictly upholds `CS-06`: Reject LEFT (`[拒绝更改]`), Approve RIGHT (`[批准写入 AGENTS.md]`, `>= 48px` mobile);
 *   `⌘↵` approves and `Esc` rejects/collapses ONLY when focused inside this card (never interrupts active turns).
 * - Dual-device concurrency (`S-25` §4.2 row 2): smoothly converges to `已由…批准写入 AGENTS.md` with zero red error banner.
 */
export function AgentsMdSyncCard({
  hostAlias,
  block,
  isTaskTerminal,
  isOffline,
  isMobile,
  highlighted = false,
  onToggleExpand,
  onSubmitDecision,
  onRevokeOfflineDecision,
  onSyncLatestState,
}: AgentsMdSyncCardProps) {
  const { proposal } = block;
  const isPending = proposal.status === 'pending_approval';
  const isOfflineQueued = isPending && block.offlineQueuedCmdId !== null;

  const [submitPhase, setSubmitPhase] = useState<'idle' | 'locking' | 'sending' | 'slow'>('idle');
  const [pendingApproved, setPendingApproved] = useState<boolean | null>(null);
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [revokingOffline, setRevokingOffline] = useState(false);

  const submitGenRef = useRef(0);
  const phaseTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);

  const clearSubmitTimers = useCallback(() => {
    if (phaseTimerRef.current !== null) {
      window.clearTimeout(phaseTimerRef.current);
      phaseTimerRef.current = null;
    }
    if (slowTimerRef.current !== null) {
      window.clearTimeout(slowTimerRef.current);
      slowTimerRef.current = null;
    }
  }, []);

  useEffect(() => () => clearSubmitTimers(), [clearSubmitTimers]);

  // Reset latency state cleanly when switching proposals or once decided by another device (`S-25` §4.2)
  useEffect(() => {
    submitGenRef.current += 1;
    clearSubmitTimers();
    setSubmitPhase('idle');
    setPendingApproved(null);
    if (!isPending) {
      setSubmitError(null);
    }
  }, [clearSubmitTimers, isPending, proposal.proposalId]);

  const handleSubmit = useCallback(
    async (approved: boolean, forceOfflineMailbox = false) => {
      if (!isPending || isTaskTerminal) return;
      clearSubmitTimers();
      submitGenRef.current += 1;
      const gen = submitGenRef.current;
      setPendingApproved(approved);
      setSubmitPhase('locking');
      setSubmitError(null);

      phaseTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) setSubmitPhase('sending');
      }, OPTIMISTIC_PHASE_DELAY_MS);
      slowTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) setSubmitPhase('slow');
      }, SLOW_ESCAPE_DELAY_MS);

      try {
        await onSubmitDecision({
          proposalId: proposal.proposalId,
          approved,
          forceOfflineMailbox,
        });
        if (submitGenRef.current !== gen) return;
        clearSubmitTimers();
        setSubmitPhase('idle');
        setPendingApproved(null);
      } catch (err: unknown) {
        if (submitGenRef.current !== gen) return;
        clearSubmitTimers();
        setSubmitPhase('idle');
        setPendingApproved(null);
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '提交 AGENTS.md 规则同步裁决失败，请同步最新状态后重试',
                recovery: { kind: 'sync_latest_state', label: '同步最新状态' },
              },
        );
      }
    },
    [
      clearSubmitTimers,
      hostAlias,
      isPending,
      isTaskTerminal,
      onSubmitDecision,
      proposal.proposalId,
    ],
  );

  const handleCancelSlow = useCallback(() => {
    submitGenRef.current += 1;
    clearSubmitTimers();
    setSubmitPhase('idle');
    setPendingApproved(null);
  }, [clearSubmitTimers]);

  const handleRevokeOffline = useCallback(async () => {
    if (!block.offlineQueuedCmdId || !onRevokeOfflineDecision || revokingOffline) return;
    setRevokingOffline(true);
    try {
      await onRevokeOfflineDecision(block.offlineQueuedCmdId);
    } finally {
      setRevokingOffline(false);
    }
  }, [block.offlineQueuedCmdId, onRevokeOfflineDecision, revokingOffline]);

  const handleCardKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLElement>) => {
      if (!isPending || isTaskTerminal || isOfflineQueued || submitPhase !== 'idle') {
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
        e.preventDefault();
        e.stopPropagation();
        void handleSubmit(true, false);
      } else if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        void handleSubmit(false, false);
      }
    },
    [handleSubmit, isOfflineQueued, isPending, isTaskTerminal, submitPhase],
  );

  const diffLines = useMemo(
    () => proposal.unifiedDiff.split('\n'),
    [proposal.unifiedDiff],
  );

  const isBusy = submitPhase !== 'idle';
  const decidedActor = proposal.decidedBy ?? '其他终端';
  const statusHeading =
    proposal.status === 'approved'
      ? `已由 ${decidedActor} 批准写入 AGENTS.md`
      : proposal.status === 'revision_requested'
        ? `已由 ${decidedActor} 拒绝更改 AGENTS.md`
        : '待确认仓库根 AGENTS.md 规则同步';

  if (!isPending && !block.expanded) {
    return (
      <article
        className="cc-agents-md-card"
        data-testid={`agents-md-card-${proposal.proposalId}`}
        data-status={proposal.status}
      >
        <div className="cc-agents-md-resolved-bar">
          <div className="cc-agents-md-head-left">
            <Badge tone={proposal.status === 'approved' ? 'success' : 'neutral'}>
              {proposal.status === 'approved' ? '已写入' : '已拒绝'}
            </Badge>
            <span className="cc-agents-md-path" translate="no">
              <MiddleTruncate text="AGENTS.md" />
            </span>
            <span data-testid={`agents-md-resolved-copy-${proposal.proposalId}`}>
              {statusHeading}
            </span>
          </div>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => onToggleExpand(block.id)}
            data-testid={`agents-md-toggle-${proposal.proposalId}`}
          >
            展开 Diff
          </Button>
        </div>
      </article>
    );
  }

  return (
    <article
      className={`cc-agents-md-card${isPending ? ' cc-agents-md-card--pending' : ''}${highlighted ? ' cc-agents-md-card--highlighted' : ''}`}
      tabIndex={isPending ? 0 : -1}
      aria-label="仓库根 AGENTS.md 规则同步 Diff 确认卡"
      onKeyDown={handleCardKeyDown}
      data-testid={`agents-md-card-${proposal.proposalId}`}
      data-status={proposal.status}
    >
      <div className="cc-agents-md-head">
        <div className="cc-agents-md-head-left">
          <Badge tone={isPending ? 'accent' : proposal.status === 'approved' ? 'success' : 'neutral'}>
            {statusHeading}
          </Badge>
          <span className="cc-agents-md-path" translate="no">
            <MiddleTruncate text="AGENTS.md" />
          </span>
          <Badge tone={getTeamRoleBadgeTone(proposal.proposedBy)}>
            {`提议：${formatTeamRoleShort(proposal.proposedBy)}`}
          </Badge>
        </div>
        {!isPending ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={() => onToggleExpand(block.id)}
            data-testid={`agents-md-toggle-${proposal.proposalId}`}
          >
            收起
          </Button>
        ) : isOffline ? (
          <Badge tone="warning">宿主机离线</Badge>
        ) : null}
      </div>

      <p className="cc-agents-md-rationale">{proposal.rationale}</p>

      <div className="cc-agents-md-diff-wrap">
        <pre
          className="cc-agents-md-diff-pre"
          translate="no"
          data-testid={`agents-md-diff-${proposal.proposalId}`}
        >
          {diffLines.map((line, idx) => {
            const cls =
              line.startsWith('+') && !line.startsWith('+++')
                ? 'cc-agents-md-diff-line--add'
                : line.startsWith('-') && !line.startsWith('---')
                  ? 'cc-agents-md-diff-line--del'
                  : line.startsWith('@@')
                    ? 'cc-agents-md-diff-line--hunk'
                    : 'cc-agents-md-diff-line--ctx';
            return (
              <span key={idx} className={cls}>
                {line || ' '}
              </span>
            );
          })}
        </pre>
      </div>

      {submitError ? (
        <ErrorBanner
          stacked
          summary={submitError.summary}
          hostLabel={hostAlias}
          recoveryLabel={submitError.recovery.label}
          onRecover={onSyncLatestState}
          data-testid={`agents-md-error-${proposal.proposalId}`}
        />
      ) : null}

      {isOfflineQueued ? (
        <div
          className="cc-team-status-bar"
          role="status"
          data-testid={`agents-md-offline-queued-${proposal.proposalId}`}
        >
          <span>
            <Badge tone="warning">离线排队</Badge> 宿主机离线，AGENTS.md 变更指令已加密暂存至离线信箱
          </span>
          {onRevokeOfflineDecision && block.offlineQueuedCmdId ? (
            <Button
              variant="secondary"
              size="sm"
              loading={revokingOffline}
              onClick={() => {
                void handleRevokeOffline();
              }}
              data-testid={`agents-md-offline-revoke-${proposal.proposalId}`}
            >
              撤回
            </Button>
          ) : null}
        </div>
      ) : null}

      {submitPhase === 'sending' || submitPhase === 'slow' ? (
        <div
          className="cc-team-status-bar"
          role="status"
          data-testid={`agents-md-progress-${proposal.proposalId}`}
        >
          <span>
            {pendingApproved === false
              ? '正在提交拒绝决定…'
              : '正在校验基线并写入 AGENTS.md…'}
          </span>
          {submitPhase === 'slow' ? (
            <div className="cc-team-remote-notice-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  void handleSubmit(pendingApproved ?? true, true);
                }}
                data-testid={`agents-md-slow-offline-${proposal.proposalId}`}
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelSlow}
                data-testid={`agents-md-slow-cancel-${proposal.proposalId}`}
              >
                取消并恢复草稿
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}

      {isPending ? (
        <div
          className="cc-agents-md-actions"
          data-testid={`agents-md-actions-${proposal.proposalId}`}
        >
          {/* CS-06: Reject LEFT, Approve RIGHT, >= 48px mobile hit targets */}
          <Button
            variant="secondary"
            size="md"
            className="cc-agents-md-btn"
            disabled={isTaskTerminal || isOfflineQueued || isBusy}
            disabledReason={
              isTaskTerminal
                ? '已完结任务不可操作历史提案'
                : isOfflineQueued
                  ? '该规则同步裁决已在离线信箱排队'
                  : undefined
            }
            onClick={() => {
              void handleSubmit(false, false);
            }}
            data-testid={`agents-md-reject-${proposal.proposalId}`}
          >
            <span>拒绝更改</span>
            {!isMobile ? <Kbd keys={['Esc']} /> : null}
          </Button>
          <Button
            variant="primary"
            size="md"
            className="cc-agents-md-btn"
            loading={isBusy && pendingApproved === true}
            disabled={isTaskTerminal || isOfflineQueued || isBusy}
            disabledReason={
              isTaskTerminal
                ? '已完结任务不可操作历史提案'
                : isOfflineQueued
                  ? '该规则同步裁决已在离线信箱排队'
                  : undefined
            }
            onClick={() => {
              void handleSubmit(true, false);
            }}
            data-testid={`agents-md-approve-${proposal.proposalId}`}
          >
            <span>批准写入 AGENTS.md</span>
            {!isMobile ? <Kbd keys={['Mod', 'Enter']} /> : null}
          </Button>
        </div>
      ) : null}
    </article>
  );
}
