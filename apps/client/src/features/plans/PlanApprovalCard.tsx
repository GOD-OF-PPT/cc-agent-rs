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
  TextField,
} from '../../design-system';
import type { PlanApprovalBlock } from '../stream/streamReducer';
import {
  PLAN_FEEDBACK_MAX_CHARS,
  clearSavedPlanDraft,
  formatPlanDecisionHeading,
  formatRoleSlotLabel,
  getRoleBadgeTone,
  readSavedPlanDraft,
  validatePlanFeedback,
  writeSavedPlanDraft,
  type PlanFeedbackValidation,
} from './planValidation';
import './Plans.css';

const VALIDATION_DEBOUNCE_MS = 200;
const OPTIMISTIC_PHASE_DELAY_MS = 150;
const SLOW_ESCAPE_DELAY_MS = 5_000;
const RACE_DRAFT_HIGHLIGHT_MS = 5_000;

export interface PlanDecisionSubmitRequest {
  planId: string;
  approved: boolean;
  feedback: string | null;
  forceOfflineMailbox?: boolean;
}

export interface PlanApprovalCardProps {
  hostId: string;
  hostAlias: string;
  taskId: string;
  block: PlanApprovalBlock;
  isTaskTerminal: boolean;
  isOffline: boolean;
  isMobile: boolean;
  highlighted?: boolean;
  onToggleExpand: (blockId: string) => void;
  onSubmitDecision: (
    req: PlanDecisionSubmitRequest,
  ) => Promise<{ queuedOffline?: boolean } | void>;
  onRevokeOfflineDecision?: (clientCmdId: string) => Promise<void>;
  onSyncLatestState?: () => void;
}

/**
 * In-stream 4-step DAG execution plan approval & revision card (`S-24`).
 *
 * - Strictly follows `CS-05` (never auto-collapses while `pending_approval`; honors `userToggled` once decided).
 * - Strictly follows `CS-06` (Reject LEFT, Approve RIGHT; mobile `>= 48px` targets & `>= 16px` textarea;
 *   `Esc` inside feedback editor collapses editor without discarding draft and returns focus to revise toggle).
 * - Strictly follows `CS-07` (`hostId + taskId + planId` persistent draft isolation + 5s copyable race draft).
 */
export function PlanApprovalCard({
  hostId,
  hostAlias,
  taskId,
  block,
  isTaskTerminal,
  isOffline,
  isMobile,
  highlighted = false,
  onToggleExpand,
  onSubmitDecision,
  onRevokeOfflineDecision,
  onSyncLatestState,
}: PlanApprovalCardProps) {
  const { plan } = block;
  const isPending = plan.status === 'pending_approval';
  const isOfflineQueued = isPending && block.offlineQueuedCmdId !== null;

  const [reviseOpen, setReviseOpen] = useState<boolean>(() => {
    if (!isPending) return false;
    return readSavedPlanDraft(hostId, taskId, block.planId).trim().length > 0;
  });
  const [feedbackDraft, setFeedbackDraft] = useState<string>(() =>
    readSavedPlanDraft(hostId, taskId, block.planId),
  );
  const [debouncedValidation, setDebouncedValidation] = useState<PlanFeedbackValidation>(() =>
    validatePlanFeedback(readSavedPlanDraft(hostId, taskId, block.planId)),
  );
  const [hasInteractedWithFeedback, setHasInteractedWithFeedback] = useState<boolean>(false);

  const [submitPhase, setSubmitPhase] = useState<'idle' | 'locking' | 'sending' | 'slow'>('idle');
  const [pendingAction, setPendingAction] = useState<'approve' | 'revise' | null>(null);
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [revokingOffline, setRevokingOffline] = useState(false);

  // Dual-device race protection: preserve unsent local revision draft calmly for 5s without red error banner (`CS-07`)
  const [preservedRaceDraft, setPreservedRaceDraft] = useState<string | null>(null);
  const [raceDraftCopied, setRaceDraftCopied] = useState(false);
  const [raceDraftFresh, setRaceDraftFresh] = useState(false);

  const cardRef = useRef<HTMLElement | null>(null);
  const prevStatusRef = useRef(plan.status);
  const isComposingRef = useRef(false);
  const feedbackDraftRef = useRef(feedbackDraft);
  feedbackDraftRef.current = feedbackDraft;
  const ownRevisionCommittedRef = useRef(false);
  const submitGenRef = useRef(0);
  const phaseTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);
  const raceTimerRef = useRef<number | null>(null);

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

  useEffect(() => {
    return () => {
      clearSubmitTimers();
      if (raceTimerRef.current !== null) {
        window.clearTimeout(raceTimerRef.current);
      }
    };
  }, [clearSubmitTimers]);

  // Persist feedback draft strictly scoped by `(hostId, taskId, planId)` while pending (`CS-07`)
  useEffect(() => {
    if (!isPending) return;
    writeSavedPlanDraft(hostId, taskId, block.planId, feedbackDraft);
  }, [isPending, hostId, taskId, block.planId, feedbackDraft]);

  // Reset online-commit marker whenever offline queue state changes (covers external OfflineMailboxOverlay revokes)
  useEffect(() => {
    ownRevisionCommittedRef.current = false;
  }, [isOfflineQueued]);

  // `200 ms` debounced validation for revision feedback (`S-24` §二 State 7 & §三)
  useEffect(() => {
    if (!isPending || !reviseOpen) return;
    const timer = window.setTimeout(() => {
      setDebouncedValidation(validatePlanFeedback(feedbackDraft));
    }, VALIDATION_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [isPending, reviseOpen, feedbackDraft]);

  // Smooth `< 100 ms` dual-device race convergence (`pending_approval` -> `approved` | `revision_requested`)
  useEffect(() => {
    const prev = prevStatusRef.current;
    prevStatusRef.current = plan.status;
    if (prev === 'pending_approval' && plan.status !== 'pending_approval') {
      submitGenRef.current += 1;
      clearSubmitTimers();
      setSubmitPhase('idle');
      setPendingAction(null);
      setSubmitError(null);
      setReviseOpen(false);
      clearSavedPlanDraft(hostId, taskId, block.planId);

      const localTrimmed = feedbackDraftRef.current.trim();
      const winningFeedback = (plan.feedback ?? '').trim();
      const ownRevisionCommitted = ownRevisionCommittedRef.current;
      ownRevisionCommittedRef.current = false;
      const ownRedactedRevisionWon =
        ownRevisionCommitted &&
        plan.status === 'revision_requested' &&
        winningFeedback.includes('[REDACTED');
      if (localTrimmed.length > 0 && localTrimmed !== winningFeedback && !ownRedactedRevisionWon) {
        setPreservedRaceDraft(feedbackDraftRef.current);
        setRaceDraftFresh(true);
        if (raceTimerRef.current !== null) {
          window.clearTimeout(raceTimerRef.current);
        }
        raceTimerRef.current = window.setTimeout(() => {
          raceTimerRef.current = null;
          setRaceDraftFresh(false);
        }, RACE_DRAFT_HIGHLIGHT_MS);
      }
    }
  }, [plan.status, plan.feedback, clearSubmitTimers, hostId, taskId, block.planId]);

  const syncValidation = useMemo(() => validatePlanFeedback(feedbackDraft), [feedbackDraft]);

  const canActOnPlan = isPending && !isTaskTerminal && submitPhase === 'idle' && !isOfflineQueued;
  const terminalDisabledReason = isTaskTerminal ? '已完结任务不可操作历史计划' : undefined;
  const canSubmitRevision = canActOnPlan && syncValidation.valid && debouncedValidation.valid;
  const submitRevisionDisabledReason = isTaskTerminal
    ? '已完结任务不可操作历史计划'
    : !syncValidation.valid || !debouncedValidation.valid
      ? (debouncedValidation.message ?? syncValidation.message ?? '请填写至少一句具体修改意见后再退回重排')
      : undefined;

  const focusReviseToggleButton = useCallback(() => {
    window.requestAnimationFrame(() => {
      const btn = cardRef.current?.querySelector<HTMLButtonElement>(
        `[data-testid="plan-revise-toggle-btn-${block.planId}"]`,
      );
      btn?.focus();
    });
  }, [block.planId]);

  const handleCloseReviseEditor = useCallback(() => {
    setReviseOpen(false);
    focusReviseToggleButton();
  }, [focusReviseToggleButton]);

  const executeDecision = useCallback(
    async (approved: boolean, forceOfflineMailbox = false) => {
      if (!isPending || isTaskTerminal) return;
      let outgoingFeedback: string | null = null;
      if (!approved) {
        const immediateCheck = validatePlanFeedback(feedbackDraftRef.current);
        setDebouncedValidation(immediateCheck);
        setHasInteractedWithFeedback(true);
        if (!immediateCheck.valid) return;
        outgoingFeedback = feedbackDraftRef.current.trim();
      }
      ownRevisionCommittedRef.current = false;

      const gen = ++submitGenRef.current;
      clearSubmitTimers();
      setSubmitError(null);
      setPendingAction(approved ? 'approve' : 'revise');
      setSubmitPhase('locking');

      phaseTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) {
          setSubmitPhase('sending');
        }
      }, OPTIMISTIC_PHASE_DELAY_MS);

      slowTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) {
          setSubmitPhase('slow');
        }
      }, SLOW_ESCAPE_DELAY_MS);

      try {
        const outcome = await onSubmitDecision({
          planId: block.planId,
          approved,
          feedback: outgoingFeedback,
          forceOfflineMailbox,
        });
        if (submitGenRef.current !== gen) return;
        if (!approved && !forceOfflineMailbox && !isOffline && !outcome?.queuedOffline) {
          ownRevisionCommittedRef.current = true;
        }
        clearSubmitTimers();
        setSubmitPhase('idle');
        setPendingAction(null);
      } catch (err) {
        if (submitGenRef.current !== gen) return;
        ownRevisionCommittedRef.current = false;
        clearSubmitTimers();
        setSubmitPhase('idle');
        setPendingAction(null);
        const appErr: AppError =
          typeof err === 'object' && err !== null && 'code' in err && 'summary' in err
            ? (err as AppError)
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '提交计划裁决失败，原修改意见草稿已完整保留',
                recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
              };
        if (appErr.code === 'PLAN_ALREADY_DECIDED' && prevStatusRef.current !== 'pending_approval') {
          return;
        }
        setSubmitError(appErr);
      }
    },
    [
      block.planId,
      clearSubmitTimers,
      hostAlias,
      isOffline,
      isPending,
      isTaskTerminal,
      onSubmitDecision,
    ],
  );

  const handleCancelSlowSubmit = useCallback(() => {
    submitGenRef.current += 1;
    ownRevisionCommittedRef.current = false;
    clearSubmitTimers();
    setSubmitPhase('idle');
    setPendingAction(null);
  }, [clearSubmitTimers]);

  const handleCardKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLElement>) => {
      if (!canActOnPlan) return;
      const native = event.nativeEvent as globalThis.KeyboardEvent & { keyCode?: number };
      if (isComposingRef.current || native.isComposing || native.keyCode === 229) return;

      if (event.key === 'Escape' && reviseOpen) {
        event.preventDefault();
        event.stopPropagation();
        handleCloseReviseEditor();
        return;
      }

      if (event.key === 'Enter' && (event.metaKey || event.ctrlKey) && !reviseOpen) {
        event.preventDefault();
        void executeDecision(true);
      }
    },
    [canActOnPlan, executeDecision, handleCloseReviseEditor, reviseOpen],
  );

  const handleFeedbackKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      const native = event.nativeEvent as globalThis.KeyboardEvent & { keyCode?: number };
      if (isComposingRef.current || native.isComposing || native.keyCode === 229) return;

      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        handleCloseReviseEditor();
        return;
      }

      if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        if (canSubmitRevision) {
          void executeDecision(false);
        }
      }
    },
    [canSubmitRevision, executeDecision, handleCloseReviseEditor],
  );

  const handleRevokeOffline = useCallback(async () => {
    if (!block.offlineQueuedCmdId || !onRevokeOfflineDecision || revokingOffline) return;
    ownRevisionCommittedRef.current = false;
    setRevokingOffline(true);
    try {
      await onRevokeOfflineDecision(block.offlineQueuedCmdId);
    } finally {
      setRevokingOffline(false);
    }
  }, [block.offlineQueuedCmdId, onRevokeOfflineDecision, revokingOffline]);

  const handleCopyRaceDraft = useCallback(() => {
    if (!preservedRaceDraft) return;
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(preservedRaceDraft).catch(() => {});
    }
    setRaceDraftCopied(true);
    window.setTimeout(() => setRaceDraftCopied(false), 1800);
  }, [preservedRaceDraft]);

  const headingCopy = formatPlanDecisionHeading(
    plan.status,
    plan.decidedBy,
    plan.steps.length,
  );
  const showStepsBody = isPending || block.expanded;
  const sendingCopy =
    pendingAction === 'revise'
      ? '正在发送修订意见并要求编排者重排…'
      : '正在提交计划裁决并唤醒编排者…';

  const cardClassName = [
    'cc-plan-card',
    isPending ? 'cc-plan-card--pending' : 'cc-plan-card--resolved',
    highlighted ? 'cc-plan-card--highlighted' : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <section
      ref={cardRef}
      className={cardClassName}
      tabIndex={isPending ? 0 : undefined}
      onCompositionStart={() => {
        isComposingRef.current = true;
      }}
      onCompositionEnd={() => {
        isComposingRef.current = false;
      }}
      onKeyDown={handleCardKeyDown}
      aria-label={isPending ? '待确认执行计划卡片' : '已裁决执行计划摘要'}
      data-testid={`plan-approval-card-${block.planId}`}
      data-plan-status={plan.status}
      data-plan-steps={plan.steps.length}
    >
      <div className="cc-plan-head">
        <div className="cc-plan-title-group">
          <span className="cc-plan-heading" data-testid={`plan-heading-${block.planId}`}>
            {headingCopy}
          </span>
          {isPending ? (
            <Badge tone="accent" dot numeric data-testid={`plan-status-badge-${block.planId}`}>
              {`DAG · ${plan.steps.length} 步`}
            </Badge>
          ) : (
            <Badge
              tone={plan.status === 'approved' ? 'success' : 'warning'}
              dot
              data-testid={`plan-status-badge-${block.planId}`}
            >
              {plan.status === 'approved' ? '已批准' : '已退回重排'}
            </Badge>
          )}
          {isOfflineQueued ? (
            <Badge tone="warning" dot data-testid={`plan-offline-badge-${block.planId}`}>
              已入离线信箱
            </Badge>
          ) : null}
        </div>

        {!isPending ? (
          <Button
            variant="ghost"
            size="sm"
            aria-expanded={block.expanded}
            onClick={() => onToggleExpand(block.id)}
            data-testid={`plan-toggle-details-btn-${block.planId}`}
          >
            {block.expanded ? '收起计划详情' : `展开 ${plan.steps.length} 步计划详情`}
          </Button>
        ) : null}
      </div>

      {plan.summary ? (
        <p className="cc-plan-summary" data-testid={`plan-summary-${block.planId}`}>
          {plan.summary}
        </p>
      ) : null}

      {!isPending && plan.status === 'revision_requested' && plan.feedback ? (
        <div
          className="cc-plan-resolved-feedback"
          data-testid={`plan-resolved-feedback-${block.planId}`}
        >
          <span className="cc-plan-resolved-feedback-label">退回修订意见：</span>
          <span>{plan.feedback}</span>
        </div>
      ) : null}

      {showStepsBody ? (
        <ol className="cc-plan-step-list" data-testid={`plan-step-list-${block.planId}`}>
          {plan.steps.map((step) => (
            <li
              key={`${block.planId}-step-${step.stepNo}`}
              className="cc-plan-step-row"
              data-testid={`plan-step-${block.planId}-${step.stepNo}`}
            >
              <div className="cc-plan-step-top">
                <span className="cc-plan-step-no" translate="no">
                  {`#${step.stepNo}`}
                </span>
                <span className="cc-plan-step-title">{step.title}</span>
                <div className="cc-plan-step-badges">
                  <Badge
                    tone={getRoleBadgeTone(step.role)}
                    data-testid={`plan-step-role-${block.planId}-${step.stepNo}`}
                  >
                    {formatRoleSlotLabel(step.role)}
                  </Badge>
                  {step.dependsOn.length > 0 ? (
                    <Badge
                      tone="neutral"
                      numeric
                      data-testid={`plan-step-deps-${block.planId}-${step.stepNo}`}
                    >
                      {`前置 ${step.dependsOn.map((dep) => `#${dep}`).join(', ')}`}
                    </Badge>
                  ) : null}
                </div>
              </div>
              <p className="cc-plan-step-goal">{step.goal}</p>
              {step.designArtifactId ? (
                <div
                  className="cc-plan-step-artifact"
                  data-testid={`plan-step-artifact-${block.planId}-${step.stepNo}`}
                >
                  <span className="cc-plan-step-artifact-label">关联产物：</span>
                  <span className="cc-plan-step-artifact-id" translate="no">
                    <MiddleTruncate text={step.designArtifactId} />
                  </span>
                </div>
              ) : null}
            </li>
          ))}
        </ol>
      ) : null}

      {/* State 5: Offline-Queued bar with revoke button */}
      {isOfflineQueued ? (
        <div
          className="cc-plan-offline-bar"
          role="status"
          data-testid={`plan-offline-bar-${block.planId}`}
        >
          <span>宿主机离线，计划裁决已加密暂存至离线信箱</span>
          {onRevokeOfflineDecision ? (
            <Button
              variant="secondary"
              size="sm"
              loading={revokingOffline}
              loadingDelayMs={150}
              loadingLabel="正在撤回…"
              disabled={revokingOffline}
              onClick={() => {
                void handleRevokeOffline();
              }}
              data-testid={`plan-revoke-offline-btn-${block.planId}`}
            >
              撤回
            </Button>
          ) : null}
        </div>
      ) : null}

      {/* Revision feedback editor (IME dual-guarded, scoped draft, Esc restores focus without interrupting turn) */}
      {isPending && reviseOpen && !isOfflineQueued ? (
        <div
          className="cc-plan-feedback-editor"
          data-testid={`plan-feedback-editor-${block.planId}`}
        >
          <TextField
            label="修订意见（将退回编排者重排 DAG 计划）"
            value={feedbackDraft}
            onChange={(nextVal) => {
              setHasInteractedWithFeedback(true);
              setFeedbackDraft(nextVal);
            }}
            onKeyDown={handleFeedbackKeyDown}
            multiline
            rows={3}
            maxLength={PLAN_FEEDBACK_MAX_CHARS}
            autoFocusDesktop={!isMobile}
            placeholder="请具体说明需增删或调整依赖的步骤，例如：请将第 3 步拆分出单独的安全回归验证子步…"
            error={
              hasInteractedWithFeedback && !debouncedValidation.valid
                ? debouncedValidation.message
                : null
            }
            helperText={
              isOffline
                ? '宿主机离线：提交后修订意见将加密暂存至离线信箱；草稿已按任务与计划自动持久保存。'
                : '支持中文输入法安全组字；按 Esc 可收起输入区（保留草稿且不中断后台任务）。'
            }
            data-testid={`plan-feedback-input-${block.planId}`}
          />
          <div className="cc-plan-feedback-actions">
            <Button
              variant="ghost"
              size="sm"
              onClick={handleCloseReviseEditor}
              data-testid={`plan-feedback-collapse-btn-${block.planId}`}
            >
              <span className="cc-plan-btn-label">
                <span>收起意见区</span>
                {!isMobile ? (
                  <span className="cc-plan-kbd-desktop">
                    <Kbd keys={['Esc']} />
                  </span>
                ) : null}
              </span>
            </Button>
            <Button
              variant="secondary"
              size="md"
              disabled={!canSubmitRevision}
              disabledReason={submitRevisionDisabledReason}
              onClick={() => {
                void executeDecision(false);
              }}
              data-testid={`plan-submit-revise-btn-${block.planId}`}
            >
              提交退回意见
            </Button>
          </div>
        </div>
      ) : null}

      {/* State 6: Error-Recoverable stacked ErrorBanner preserving unsent feedback draft */}
      {isPending && submitError ? (
        <ErrorBanner
          stacked
          summary={submitError.summary}
          hostLabel={submitError.hostId ?? hostAlias}
          recoveryLabel={submitError.recovery.label || '同步最新状态'}
          onRecover={() => {
            setSubmitError(null);
            onSyncLatestState?.();
          }}
          data-testid={`plan-error-banner-${block.planId}`}
        />
      ) : null}

      {/* State 4: 150ms-5s phase copy & >5s dual escape hatch */}
      {isPending && (submitPhase === 'sending' || submitPhase === 'slow') ? (
        <div
          className="cc-plan-progress"
          role="status"
          data-testid={`plan-progress-${block.planId}`}
        >
          <span>{sendingCopy}</span>
          {submitPhase === 'slow' ? (
            <div className="cc-plan-escape-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  void executeDecision(pendingAction !== 'revise', true);
                }}
                data-testid={`plan-slow-offline-btn-${block.planId}`}
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelSlowSubmit}
                data-testid={`plan-slow-cancel-btn-${block.planId}`}
              >
                取消并恢复草稿
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}

      {/* Primary Action Bar: CS-06 STRICT Reject LEFT, Approve RIGHT (Desktop & Mobile >= 48px) */}
      {isPending && !isOfflineQueued ? (
        <div className="cc-plan-actions" data-testid={`plan-actions-${block.planId}`}>
          <Button
            variant="secondary"
            size="md"
            className="cc-plan-btn-revise"
            disabled={isTaskTerminal || submitPhase !== 'idle'}
            disabledReason={terminalDisabledReason}
            aria-expanded={reviseOpen}
            onClick={() => {
              setSubmitError(null);
              setReviseOpen((prev) => !prev);
            }}
            data-testid={`plan-revise-toggle-btn-${block.planId}`}
          >
            {isMobile
              ? reviseOpen
                ? '收起意见'
                : '退回重排'
              : reviseOpen
                ? '收起修改意见'
                : '附修改意见退回重排'}
          </Button>

          <Button
            variant="primary"
            size="md"
            className="cc-plan-btn-approve"
            disabled={!canActOnPlan}
            disabledReason={terminalDisabledReason}
            onClick={() => {
              void executeDecision(true);
            }}
            data-testid={`plan-approve-btn-${block.planId}`}
          >
            <span className="cc-plan-btn-label">
              <span>批准计划并执行</span>
              {!isMobile ? (
                <span className="cc-plan-kbd-desktop">
                  <Kbd keys={['Mod', 'Enter']} />
                </span>
              ) : null}
            </span>
          </Button>
        </div>
      ) : null}

      {/* Dual-device race calm preserved draft strip (5s highlight + copyable, zero error banner) */}
      {!isPending && preservedRaceDraft !== null ? (
        <div
          className={`cc-plan-race-draft${raceDraftFresh ? ' cc-plan-race-draft--fresh' : ''}`}
          role="status"
          data-testid={`plan-race-draft-${block.planId}`}
        >
          <div className="cc-plan-race-draft-head">
            <span>已保留你的未提交修改意见草稿（5s 内可复制）</span>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCopyRaceDraft}
              data-testid={`plan-race-copy-btn-${block.planId}`}
            >
              {raceDraftCopied ? '已复制草稿' : '复制草稿'}
            </Button>
          </div>
          <p className="cc-plan-race-draft-text">{preservedRaceDraft}</p>
        </div>
      ) : null}
    </section>
  );
}
