import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  GoalControlAction,
  GoalStateSnapshot,
  OfflineQueueItem,
  TaskDetail,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
} from '../../design-system';
import {
  countLockedCriteria,
  getGoalStatusMeta,
  isRatchetViolationReason,
} from './goalValidation';
import './Goal.css';

const INLINE_DELAY_MS = 150;
const STALLED_DELAY_MS = 5_000;

type HudActionKind = 'pause' | 'resume' | 'verify_now' | 'stop';

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function actionStageLabel(action: HudActionKind): string {
  switch (action) {
    case 'pause':
      return '正在挂起 Goal 2.0 自动续跑…';
    case 'resume':
      return '正在恢复 Goal 2.0 自主闭环…';
    case 'verify_now':
      return '正在宿主机独立运行 Verify Gate 验收命令…';
    case 'stop':
      return '正在终止 Goal 2.0 模式并保留普通会话…';
  }
}

export interface GoalRatchetHudProps {
  task: TaskDetail;
  hostAlias: string;
  isOffline: boolean;
  isMobile: boolean;
  isTurnRunning: boolean;
  offlineGoalQueueItems?: readonly OfflineQueueItem[];
  onControlGoal: (
    action: GoalControlAction,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
  onOpenEditContract: () => void;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<unknown>;
}

export function GoalRatchetHud({
  task,
  hostAlias,
  isOffline,
  isMobile,
  isTurnRunning,
  offlineGoalQueueItems = [],
  onControlGoal,
  onOpenEditContract,
  onRevokeOfflineCmd,
}: GoalRatchetHudProps) {
  const goalState: GoalStateSnapshot | null = task.goalState ?? null;
  const isTerminalTask = task.status === 'completed' || task.status === 'cancelled';

  const [expanded, setExpanded] = useState(false);
  const [userToggled, setUserToggled] = useState(false);
  const [actionState, setActionState] = useState<{
    kind: HudActionKind | null;
    phase: 'idle' | 'silent' | 'inline' | 'stalled';
  }>({ kind: null, phase: 'idle' });
  const [actionErrorState, setActionErrorState] = useState<{
    error: AppError;
    failedKind: HudActionKind;
  } | null>(null);
  const [revokingId, setRevokingId] = useState<string | null>(null);

  const hudTriggerRef = useRef<HTMLDivElement | null>(null);
  const actionSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);

  const clearTimers = useCallback(() => {
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
  }, []);

  // Reset per-task expansion and action envelopes on host/task switch (`CS-07`)
  useEffect(() => {
    actionSeqRef.current += 1;
    clearTimers();
    setExpanded(false);
    setUserToggled(false);
    setActionState({ kind: null, phase: 'idle' });
    setActionErrorState(null);
    setRevokingId(null);
  }, [task.hostId, task.taskId, clearTimers]);

  useEffect(
    () => () => {
      actionSeqRef.current += 1;
      clearTimers();
    },
    [clearTimers],
  );

  // Auto-surface expanded details on circuit breaker ONLY if user has not manually toggled (`CS-05`)
  useEffect(() => {
    if (!goalState || userToggled) return;
    if (goalState.status === 'circuit_broken' && !isMobile) {
      setExpanded(true);
    }
  }, [goalState, userToggled, isMobile]);

  const handleToggleExpanded = useCallback(() => {
    setUserToggled(true);
    setExpanded((prev) => !prev);
  }, []);

  const handleCloseMobileSheet = useCallback(() => {
    setUserToggled(true);
    setExpanded(false);
  }, []);

  const dispatchHudAction = useCallback(
    async (kind: HudActionKind, preferOfflineMailbox = false) => {
      const seq = ++actionSeqRef.current;
      clearTimers();
      setActionErrorState(null);
      setActionState({ kind, phase: 'silent' });

      inlineTimerRef.current = window.setTimeout(() => {
        inlineTimerRef.current = null;
        if (actionSeqRef.current === seq) {
          setActionState({ kind, phase: 'inline' });
        }
      }, INLINE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        stalledTimerRef.current = null;
        if (actionSeqRef.current === seq) {
          setActionState({ kind, phase: 'stalled' });
        }
      }, STALLED_DELAY_MS);

      try {
        await onControlGoal({ action: kind }, { preferOfflineMailbox });
        if (actionSeqRef.current !== seq) return;
        clearTimers();
        setActionState({ kind: null, phase: 'idle' });
      } catch (err) {
        if (actionSeqRef.current !== seq) return;
        clearTimers();
        setActionState({ kind: null, phase: 'idle' });
        setActionErrorState({
          failedKind: kind,
          error: isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: task.defaultTriple.harness,
                summary: `执行 Goal 2.0 操作失败，原状态已保留，请重试`,
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        });
      }
    },
    [clearTimers, onControlGoal, hostAlias, task.defaultTriple.harness],
  );

  const handleCancelStalled = useCallback(() => {
    actionSeqRef.current += 1;
    clearTimers();
    setActionState({ kind: null, phase: 'idle' });
  }, [clearTimers]);

  const handleRevokeQueued = useCallback(
    async (clientCmdId: string) => {
      if (!onRevokeOfflineCmd) return;
      setRevokingId(clientCmdId);
      try {
        await onRevokeOfflineCmd(clientCmdId);
      } finally {
        setRevokingId(null);
      }
    },
    [onRevokeOfflineCmd],
  );

  const counts = useMemo(
    () =>
      goalState
        ? countLockedCriteria(goalState.contract)
        : { locked: 0, passed: 0, total: 0 },
    [goalState],
  );

  const firstQueuedOffline = offlineGoalQueueItems[0];

  // State 1 (`Empty`): occupy ZERO vertical height when task has no GoalContract & no queued Goal command (`S-23` §二)
  if (!goalState && !firstQueuedOffline) {
    return null;
  }

  // Offline-only queued Arm before Host ACK
  if (!goalState) {
    if (!firstQueuedOffline) return null;
    return (
      <section
        className="cc-goal-hud-shell cc-goal-hud-shell--warning"
        aria-label="Goal 2.0 离线排队状态"
        data-testid="goal-ratchet-hud"
        data-goal-status="offline_queued"
      >
        <div className="cc-goal-hud-bar">
          <div className="cc-goal-hud-trigger-inner">
            <Badge tone="warning" dot data-testid="goal-hud-offline-badge">
              离线排队中
            </Badge>
            <span className="cc-goal-hud-summary-line">
              宿主机离线，Goal 2.0 控制指令已加密暂存至离线信箱（{firstQueuedOffline.summaryLabel}）
            </span>
          </div>
          {onRevokeOfflineCmd ? (
            <div className="cc-goal-hud-right-slot">
              <Button
                variant="secondary"
                size="sm"
                loading={revokingId === firstQueuedOffline.clientCmdId}
                loadingDelayMs={INLINE_DELAY_MS}
                loadingLabel="正在撤回…"
                onClick={() => {
                  void handleRevokeQueued(firstQueuedOffline.clientCmdId);
                }}
                data-testid="goal-hud-offline-revoke-btn"
              >
                撤回
              </Button>
            </div>
          ) : null}
        </div>
      </section>
    );
  }

  const statusMeta = getGoalStatusMeta(goalState.status);
  const ctxPct = Math.max(0, Math.min(100, Math.round(goalState.contextUsagePct)));
  const rotateThreshold = goalState.contract.contextRotatePercent;
  const nearRotate =
    goalState.contract.autoRotateContext && ctxPct >= Math.max(50, rotateThreshold - 10);

  const verifyLabel =
    goalState.lastVerifyExitCode === null
      ? 'Verify 待检'
      : goalState.lastVerifyExitCode === 0
        ? 'Verify 通过'
        : `Verify 失败 (${goalState.lastVerifyExitCode})`;

  const ratchetViolatedNotice = isRatchetViolationReason(goalState.statusReason)
    ? goalState.statusReason
    : null;

  const isWarningTone =
    goalState.status === 'paused' ||
    Boolean(ratchetViolatedNotice) ||
    (goalState.lastVerifyExitCode !== null && goalState.lastVerifyExitCode !== 0);
  const isDangerTone = goalState.status === 'circuit_broken';
  const isSuccessTone = goalState.status === 'completed';

  const shellModifier = isDangerTone
    ? ' cc-goal-hud-shell--danger'
    : isSuccessTone
      ? ' cc-goal-hud-shell--success'
      : isWarningTone
        ? ' cc-goal-hud-shell--warning'
        : '';

  const fillModifier = isDangerTone
    ? ' cc-goal-hud-ctx-fill--danger'
    : isSuccessTone
      ? ' cc-goal-hud-ctx-fill--success'
      : nearRotate
        ? ' cc-goal-hud-ctx-fill--warning'
        : '';

  const activeIterDisplay = Math.min(
    goalState.currentIteration + 1,
    goalState.contract.maxIterations,
  );
  const liveStageText =
    actionState.phase === 'inline' && actionState.kind
      ? actionStageLabel(actionState.kind)
      : isTurnRunning && goalState.status === 'armed_running'
        ? `正在执行第 ${activeIterDisplay}/${goalState.contract.maxIterations} 轮自主迭代…`
        : null;

  const summaryText = liveStageText
    ? isMobile
      ? `${liveStageText} · AC ${counts.locked}/${counts.total}`
      : `Goal 2.0 · AC ${counts.locked}/${counts.total} 已锁定 · ${liveStageText} · 上下文 ${ctxPct}%/${rotateThreshold}%`
    : isMobile
      ? `Goal 2.0 · AC ${counts.locked}/${counts.total} · ${goalState.currentIteration}/${goalState.contract.maxIterations}轮 · ${ctxPct}%`
      : `Goal 2.0 · AC ${counts.locked}/${counts.total} 已锁定 · 第 ${goalState.currentIteration}/${goalState.contract.maxIterations} 轮 · 上下文 ${ctxPct}%/${rotateThreshold}% · ${verifyLabel}`;

  const actionBusy = actionState.phase !== 'idle';
  const verifyDisabledReason = isTerminalTask
    ? '当前任务已完结，不可再运行 Verify Gate'
    : isTurnRunning
      ? '当前轮次正在执行中，请等待本轮完成后再手动运行 Verify Gate'
      : actionBusy
        ? '正在处理上一项 Goal 2.0 指令…'
        : undefined;

  const statusAlertBanner =
    goalState.status === 'circuit_broken' ? (
      <ErrorBanner
        stacked
        tone="danger"
        hostLabel={hostAlias}
        harness={task.defaultTriple.harness}
        extraTags={
          goalState.lastVerifyExitCode !== null ? (
            <Badge tone="danger" numeric>
              {`退出码 ${goalState.lastVerifyExitCode}`}
            </Badge>
          ) : undefined
        }
        summary={
          goalState.statusReason ??
          '连续 3 轮无有效进展，Goal 2.0 已自动熔断暂停以防空烧额度'
        }
        recoveryLabel="调整契约并恢复"
        onRecover={onOpenEditContract}
        data-testid="goal-circuit-broken-banner"
      />
    ) : ratchetViolatedNotice ? (
      <ErrorBanner
        stacked
        tone="warning"
        hostLabel={hostAlias}
        harness={task.defaultTriple.harness}
        summary={ratchetViolatedNotice}
        recoveryLabel="立即运行 Verify Gate"
        onRecover={() => {
          void dispatchHudAction('verify_now', isOffline);
        }}
        data-testid="goal-ratchet-violation-banner"
        data-error-code="GOAL_RATCHET_VIOLATION"
      />
    ) : null;

  const actionErrorBanner = actionErrorState ? (
    <ErrorBanner
      stacked
      hostLabel={actionErrorState.error.hostId ?? hostAlias}
      harness={actionErrorState.error.harness ?? task.defaultTriple.harness}
      summary={actionErrorState.error.summary}
      recoveryLabel={
        actionErrorState.error.code === 'INVALID_GOAL_CONTRACT' ||
        actionErrorState.error.code === 'GOAL_RATCHET_VIOLATION'
          ? '调整契约'
          : actionErrorState.error.recovery.label || '重试操作'
      }
      onRecover={() => {
        const { error, failedKind } = actionErrorState;
        setActionErrorState(null);
        if (
          error.code === 'INVALID_GOAL_CONTRACT' ||
          error.code === 'GOAL_RATCHET_VIOLATION'
        ) {
          onOpenEditContract();
          return;
        }
        if (error.recovery.kind === 'dismiss') {
          return;
        }
        void dispatchHudAction(failedKind, isOffline);
      }}
      data-testid="goal-hud-action-error-banner"
      data-error-code={actionErrorState.error.code}
    />
  ) : null;

  const detailContent = (
    <div className="cc-goal-detail-section" data-testid="goal-hud-detail-content">
      {statusAlertBanner}
      {actionErrorBanner}

      <div className="cc-goal-detail-header">
        <p className="cc-goal-detail-objective" data-testid="goal-hud-objective">
          {goalState.contract.objective}
        </p>
        <Badge tone={statusMeta.tone} dot pulse={statusMeta.pulse} data-testid="goal-hud-status-badge">
          {statusMeta.label}
        </Badge>
      </div>

      <div className="cc-goal-meta-grid">
        <span className="cc-goal-path-chip" translate="no" data-testid="goal-hud-artifact-path">
          <MiddleTruncate text=".agents/task/goal.json" />
        </span>
        {goalState.contract.verifyCommand ? (
          <span className="cc-goal-path-chip" translate="no" data-testid="goal-hud-verify-cmd">
            <MiddleTruncate text={goalState.contract.verifyCommand} />
          </span>
        ) : (
          <Badge tone="neutral">未配置外部 Verify 命令</Badge>
        )}
        <Badge
          tone={
            goalState.lastVerifyExitCode === null
              ? 'neutral'
              : goalState.lastVerifyExitCode === 0
                ? 'success'
                : 'danger'
          }
          numeric
          data-testid="goal-hud-verify-badge"
        >
          {verifyLabel}
        </Badge>
      </div>

      <ul className="cc-goal-ac-list" data-testid="goal-hud-ac-list">
        {goalState.contract.acceptanceCriteria.map((ac) => (
          <li
            key={ac.id}
            className={`cc-goal-ac-item${ac.locked ? ' cc-goal-ac-item--locked' : ''}`}
            data-testid={`goal-hud-ac-${ac.id}`}
            data-locked={ac.locked ? 'true' : 'false'}
          >
            <div className="cc-goal-ac-copy">
              <p className="cc-goal-ac-title">{ac.title}</p>
              {ac.evidence ? <p className="cc-goal-ac-evidence">{ac.evidence}</p> : null}
            </div>
            <Badge tone={ac.locked ? 'success' : ac.passes ? 'accent' : 'neutral'} dot>
              {ac.locked ? '已锁定' : ac.passes ? '已通过' : '待完成'}
            </Badge>
          </li>
        ))}
      </ul>

      {goalState.lastVerifyOutputExcerpt ? (
        <pre className="cc-goal-verify-log" translate="no" data-testid="goal-hud-verify-log">
          {goalState.lastVerifyOutputExcerpt}
        </pre>
      ) : null}

      {actionState.phase === 'inline' && actionState.kind ? (
        <p className="cc-goal-hud-phase-inline" role="status" data-testid="goal-hud-action-inline">
          {actionStageLabel(actionState.kind)}
        </p>
      ) : null}

      {actionState.phase === 'stalled' && actionState.kind ? (
        <div
          className="cc-goal-hud-stalled-bar"
          role="alert"
          data-testid="goal-hud-action-stalled"
        >
          <span>{`${actionStageLabel(actionState.kind)}（响应已超过 5s）`}</span>
          <div className="cc-goal-hud-stalled-actions">
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                if (actionState.kind) {
                  void dispatchHudAction(actionState.kind, true);
                }
              }}
              data-testid="goal-hud-stalled-queue-offline-btn"
            >
              转入离线密文信箱排队
            </Button>
            <Button
              variant="ghost"
              size="sm"
              onClick={handleCancelStalled}
              data-testid="goal-hud-stalled-cancel-btn"
            >
              取消并恢复
            </Button>
          </div>
        </div>
      ) : null}

      <div className="cc-goal-hud-actions" data-testid="goal-hud-controls">
        {goalState.status === 'stopped' ? (
          <Button
            variant="primary"
            size={isMobile ? 'md' : 'sm'}
            disabled={isTerminalTask}
            disabledReason={isTerminalTask ? '终态任务不可重新启用 Goal 2.0' : undefined}
            onClick={onOpenEditContract}
            data-testid="goal-hud-rearm-btn"
          >
            重新启用 Goal 2.0
          </Button>
        ) : (
          <Button
            variant="secondary"
            size={isMobile ? 'md' : 'sm'}
            disabled={isTerminalTask}
            disabledReason={isTerminalTask ? '终态任务不可调整契约' : undefined}
            onClick={onOpenEditContract}
            data-testid="goal-hud-edit-btn"
          >
            调整契约
          </Button>
        )}

        {goalState.status === 'armed_running' ? (
          <Button
            variant="secondary"
            size={isMobile ? 'md' : 'sm'}
            loading={actionState.kind === 'pause' && actionState.phase !== 'idle'}
            loadingDelayMs={INLINE_DELAY_MS}
            loadingLabel={actionStageLabel('pause')}
            disabled={actionBusy || isTerminalTask}
            onClick={() => {
              void dispatchHudAction('pause', isOffline);
            }}
            data-testid="goal-hud-pause-btn"
          >
            暂停自动续跑
          </Button>
        ) : null}

        {goalState.status === 'paused' || goalState.status === 'circuit_broken' ? (
          <Button
            variant="primary"
            size={isMobile ? 'md' : 'sm'}
            loading={actionState.kind === 'resume' && actionState.phase !== 'idle'}
            loadingDelayMs={INLINE_DELAY_MS}
            loadingLabel={actionStageLabel('resume')}
            disabled={actionBusy || isTerminalTask}
            disabledReason={isTerminalTask ? '终态任务不可恢复续跑' : undefined}
            onClick={() => {
              void dispatchHudAction('resume', isOffline);
            }}
            data-testid="goal-hud-resume-btn"
          >
            恢复续跑
          </Button>
        ) : null}

        <Button
          variant="secondary"
          size={isMobile ? 'md' : 'sm'}
          loading={actionState.kind === 'verify_now' && actionState.phase !== 'idle'}
          loadingDelayMs={INLINE_DELAY_MS}
          loadingLabel={actionStageLabel('verify_now')}
          disabled={Boolean(verifyDisabledReason)}
          disabledReason={verifyDisabledReason}
          onClick={() => {
            void dispatchHudAction('verify_now', isOffline);
          }}
          data-testid="goal-hud-verify-now-btn"
        >
          立即运行 Verify Gate
        </Button>

        {goalState.status !== 'stopped' ? (
          <Button
            variant="danger"
            size={isMobile ? 'md' : 'sm'}
            armToConfirm={{
              armedLabel: '再次点击确认终止 Goal 模式',
              timeoutMs: 3000,
            }}
            loading={actionState.kind === 'stop' && actionState.phase !== 'idle'}
            loadingDelayMs={INLINE_DELAY_MS}
            loadingLabel={actionStageLabel('stop')}
            disabled={actionBusy || isTerminalTask}
            onClick={() => {
              void dispatchHudAction('stop', isOffline);
            }}
            data-testid="goal-hud-stop-btn"
          >
            终止 Goal 模式
          </Button>
        ) : null}
      </div>
    </div>
  );

  return (
    <section
      className={`cc-goal-hud-shell${shellModifier}`}
      aria-label="Goal 2.0 棘轮状态栏"
      data-testid="goal-ratchet-hud"
      data-goal-status={goalState.status}
    >
      <div className="cc-goal-hud-bar" ref={hudTriggerRef}>
        <Button
          variant="ghost"
          size="sm"
          className="cc-goal-hud-trigger"
          aria-expanded={expanded}
          onClick={handleToggleExpanded}
          data-testid="goal-hud-toggle-btn"
        >
          <span className="cc-goal-hud-trigger-inner">
            <Badge tone={statusMeta.tone} dot pulse={statusMeta.pulse}>
              {statusMeta.label}
            </Badge>
            <span className="cc-goal-hud-summary-line" data-testid="goal-hud-summary-text">
              {summaryText}
            </span>
            <span
              className="cc-goal-hud-ctx-track"
              aria-hidden="true"
              data-testid="goal-hud-ctx-bar"
            >
              <span
                className={`cc-goal-hud-ctx-fill${fillModifier}`}
                style={{ transform: `scaleX(${ctxPct / 100})` }}
              />
            </span>
            <span className="cc-goal-hud-chevron" aria-hidden="true">
              {expanded ? '▴' : '▾'}
            </span>
          </span>
        </Button>

        {firstQueuedOffline ? (
          <div className="cc-goal-hud-right-slot">
            <Badge tone="warning" dot numeric data-testid="goal-hud-offline-badge">
              {`离线排队 ${offlineGoalQueueItems.length}`}
            </Badge>
            {onRevokeOfflineCmd ? (
              <Button
                variant="secondary"
                size="sm"
                loading={revokingId === firstQueuedOffline.clientCmdId}
                loadingDelayMs={INLINE_DELAY_MS}
                loadingLabel="撤回中…"
                onClick={() => {
                  void handleRevokeQueued(firstQueuedOffline.clientCmdId);
                }}
                data-testid="goal-hud-offline-revoke-btn"
              >
                撤回
              </Button>
            ) : null}
          </div>
        ) : null}
      </div>

      {!expanded && actionState.phase === 'stalled' && actionState.kind ? (
        <div
          className="cc-goal-hud-stalled-bar"
          role="alert"
          data-testid="goal-hud-action-stalled"
        >
          <span>{`${actionStageLabel(actionState.kind)}（响应已超过 5s）`}</span>
          <div className="cc-goal-hud-stalled-actions">
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                if (actionState.kind) {
                  void dispatchHudAction(actionState.kind, true);
                }
              }}
              data-testid="goal-hud-stalled-queue-offline-btn"
            >
              转入离线密文信箱排队
            </Button>
            <Button
              variant="ghost"
              size="sm"
              onClick={handleCancelStalled}
              data-testid="goal-hud-stalled-cancel-btn"
            >
              取消并恢复
            </Button>
          </div>
        </div>
      ) : null}

      {!expanded && (statusAlertBanner || actionErrorBanner) ? (
        <div className="cc-goal-hud-collapsed-alerts" data-testid="goal-hud-collapsed-alerts">
          {statusAlertBanner}
          {actionErrorBanner}
        </div>
      ) : null}

      {!isMobile && expanded ? (
        <div className="cc-goal-hud-panel" data-testid="goal-hud-expanded-panel">
          {detailContent}
        </div>
      ) : null}

      {isMobile ? (
        <ResponsiveOverlay
          open={expanded}
          onClose={handleCloseMobileSheet}
          anchorRef={hudTriggerRef}
          title="Goal 2.0 验收棘轮与控制"
          altitude="overlay"
          desktopVariant="modal"
          data-testid="goal-hud-mobile-sheet"
        >
          {detailContent}
        </ResponsiveOverlay>
      ) : null}
    </section>
  );
}
