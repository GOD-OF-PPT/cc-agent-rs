import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import type {
  AppError,
  GoalControlAction,
  GoalStateSnapshot,
  TaskDetail,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  ResponsiveOverlay,
  TextField,
} from '../../design-system';
import {
  GOAL_DEFAULT_COMPLETION_PROMISE,
  GOAL_DEFAULT_MAX_ITERATIONS,
  GOAL_DEFAULT_ROTATE_PERCENT,
  GOAL_MAX_ITERATIONS,
  GOAL_MAX_ROTATE_PERCENT,
  GOAL_MIN_ITERATIONS,
  GOAL_MIN_ROTATE_PERCENT,
  clearPersistedGoalDraft,
  createEmptyGoalDraft,
  draftToGoalContractDto,
  formatGoalDraftSummary,
  goalContractDtoToDraft,
  mergeRemoteGoalIntoDirtyDraft,
  nextCriterionId,
  readPersistedGoalDraft,
  validateGoalContractDraft,
  writePersistedGoalDraft,
  type GoalContractDraft,
  type GoalFieldKey,
} from './goalValidation';
import './Goal.css';

const PREFLIGHT_DEBOUNCE_MS = 200;
const INLINE_DELAY_MS = 150;
const STALLED_DELAY_MS = 5_000;

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export interface GoalContractOverlayProps {
  open: boolean;
  onClose: () => void;
  anchorRef?: RefObject<HTMLElement | null>;
  task: TaskDetail;
  hostAlias: string;
  isOffline: boolean;
  isMobile: boolean;
  /** Optional external draft JSON injected when an offline `ControlGoal` is skipped on a terminal task. */
  restoredDraftJson?: string | null;
  onConsumeRestoredDraft?: () => void;
  onSubmitAction: (
    action: GoalControlAction,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
}

function serializeDraftForDirtyCompare(d: GoalContractDraft): string {
  return JSON.stringify({
    o: d.objective,
    ac: d.acceptanceCriteria.map((a) => [a.id, a.title, a.passes, a.locked]),
    vc: d.verifyCommand,
    mi: d.maxIterations,
    ar: d.autoRotateContext,
    rp: d.contextRotatePercent,
    cp: d.completionPromise,
  });
}

export function GoalContractOverlay({
  open,
  onClose,
  anchorRef,
  task,
  hostAlias,
  isOffline,
  isMobile,
  restoredDraftJson = null,
  onConsumeRestoredDraft,
  onSubmitAction,
}: GoalContractOverlayProps) {
  const existingGoal: GoalStateSnapshot | null = task.goalState ?? null;
  const isUpdateMode = existingGoal !== null && existingGoal.status !== 'stopped';
  const isTerminalTask = task.status === 'completed' || task.status === 'cancelled';

  const baselineDraft = useMemo<GoalContractDraft>(
    () => (existingGoal ? goalContractDtoToDraft(existingGoal.contract) : createEmptyGoalDraft()),
    [existingGoal],
  );

  const currentScopeKey = `${task.hostId}:${task.taskId}`;
  const baselineSig = useMemo(() => serializeDraftForDirtyCompare(baselineDraft), [baselineDraft]);
  const [draft, setDraft] = useState<GoalContractDraft>(baselineDraft);
  const [draftScopeKey, setDraftScopeKey] = useState<string>(currentScopeKey);
  const [cleanBaselineSig, setCleanBaselineSig] = useState<string>(baselineSig);
  const [debouncedDraft, setDebouncedDraft] = useState<GoalContractDraft>(baselineDraft);
  const [submitPhase, setSubmitPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [remoteChangeNotice, setRemoteChangeNotice] = useState<string | null>(null);
  const [draftSummaryCopied, setDraftSummaryCopied] = useState(false);
  const [showCancelDiscardGuard, setShowCancelDiscardGuard] = useState(false);

  const objectiveTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const verifyInputRef = useRef<HTMLInputElement | null>(null);
  const maxIterInputRef = useRef<HTMLInputElement | null>(null);
  const rotatePctInputRef = useRef<HTMLInputElement | null>(null);
  const acSectionRef = useRef<HTMLDivElement | null>(null);

  const submitSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);
  const copySummaryTimerRef = useRef<number | null>(null);
  const wasOpenRef = useRef(false);
  const lastRemoteSigRef = useRef<string>('');
  const draftRef = useRef<GoalContractDraft>(draft);
  draftRef.current = draft;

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

  const draftSig = useMemo(() => serializeDraftForDirtyCompare(draft), [draft]);
  // Compare against the snapped clean baseline (`cleanBaselineSig`) so an untouched open form
  // NEVER falsely flips to `isDirty = true` when a remote contract update arrives (`S-23` §4.2).
  const isDirty = open && draftScopeKey === currentScopeKey && draftSig !== cleanBaselineSig;

  // Hydrate scoped `hostId + taskId` draft when overlay opens or scope changes (`CS-07`)
  useEffect(() => {
    if (open && (!wasOpenRef.current || draftScopeKey !== currentScopeKey)) {
      let initial = baselineDraft;
      if (restoredDraftJson) {
        try {
          const parsed = JSON.parse(restoredDraftJson) as GoalStateSnapshot['contract'];
          if (parsed && typeof parsed.objective === 'string') {
            initial = goalContractDtoToDraft(parsed);
          }
        } catch {
          // Keep baseline if restored JSON is malformed
        }
        onConsumeRestoredDraft?.();
      } else {
        const persisted = readPersistedGoalDraft(task.hostId, task.taskId);
        if (persisted) {
          initial = existingGoal
            ? mergeRemoteGoalIntoDirtyDraft(persisted, existingGoal).merged
            : persisted;
        }
      }
      draftRef.current = initial;
      setDraft(initial);
      setDraftScopeKey(currentScopeKey);
      setCleanBaselineSig(baselineSig);
      setDebouncedDraft(initial);
      setSubmitError(null);
      setRemoteChangeNotice(null);
      setShowCancelDiscardGuard(false);
      setSubmitPhase('idle');
      lastRemoteSigRef.current = existingGoal ? JSON.stringify(existingGoal) : '__NONE__';
    }
    wasOpenRef.current = open;
  }, [
    open,
    draftScopeKey,
    currentScopeKey,
    baselineDraft,
    baselineSig,
    existingGoal,
    task.hostId,
    task.taskId,
    restoredDraftJson,
    onConsumeRestoredDraft,
  ]);

  // Reset overlay transient submission state when switching host/task (`CS-07`)
  useEffect(() => {
    submitSeqRef.current += 1;
    clearTimers();
    setSubmitPhase('idle');
    setSubmitError(null);
    setRemoteChangeNotice(null);
    setShowCancelDiscardGuard(false);
  }, [task.hostId, task.taskId, clearTimers]);

  useEffect(() => {
    if (!isDirty && showCancelDiscardGuard) {
      setShowCancelDiscardGuard(false);
    }
  }, [isDirty, showCancelDiscardGuard]);

  useEffect(
    () => () => {
      submitSeqRef.current += 1;
      clearTimers();
      if (copySummaryTimerRef.current !== null) {
        window.clearTimeout(copySummaryTimerRef.current);
      }
    },
    [clearTimers],
  );

  // Remote concurrent update protection (`S-23` §4.2 row 5): sync clean forms silently,
  // and NEVER clobber unsaved edits on dirty forms (pure top-level state updates for React 19).
  useEffect(() => {
    if (!open || !existingGoal || draftScopeKey !== currentScopeKey) return;
    const nextRemoteSig = JSON.stringify(existingGoal);
    if (!lastRemoteSigRef.current) {
      lastRemoteSigRef.current = nextRemoteSig;
      return;
    }
    if (nextRemoteSig === lastRemoteSigRef.current) return;
    lastRemoteSigRef.current = nextRemoteSig;

    const remoteDraft = goalContractDtoToDraft(existingGoal.contract);
    const nextCleanSig = serializeDraftForDirtyCompare(remoteDraft);

    if (!isDirty) {
      draftRef.current = remoteDraft;
      setDraft(remoteDraft);
      setDebouncedDraft(remoteDraft);
      setCleanBaselineSig(nextCleanSig);
      return;
    }

    const { merged, newlyLockedIds } = mergeRemoteGoalIntoDirtyDraft(
      draftRef.current,
      existingGoal,
    );
    draftRef.current = merged;
    setDraft(merged);
    setCleanBaselineSig(nextCleanSig);
    setRemoteChangeNotice(
      newlyLockedIds.length > 0
        ? `远端已新锁定 ${newlyLockedIds.length} 条验收标准，已自动置为只读并保留你未保存的草稿编辑。`
        : '另一端或本轮结算已更新 Goal 2.0 状态，你的未保存草稿已完整保留，可继续合并保存或复制备份。',
    );
  }, [open, existingGoal, isDirty, draftScopeKey, currentScopeKey]);

  // Persist scoped dirty draft into `hostId + taskId` localStorage (`CS-07`)
  useEffect(() => {
    if (!open || draftScopeKey !== currentScopeKey) return;
    if (draftSig !== cleanBaselineSig) {
      writePersistedGoalDraft(task.hostId, task.taskId, draft);
    } else {
      clearPersistedGoalDraft(task.hostId, task.taskId);
    }
  }, [open, draftScopeKey, currentScopeKey, draft, draftSig, cleanBaselineSig, task.hostId, task.taskId]);

  // `200 ms` inline preflight validation debounce (`S-23` §三)
  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => {
      setDebouncedDraft(draft);
    }, PREFLIGHT_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [open, draft]);

  const liveValidation = useMemo(
    () => validateGoalContractDraft(draft, existingGoal?.contract ?? null),
    [draft, existingGoal],
  );
  const preflightValidation = useMemo(
    () => validateGoalContractDraft(debouncedDraft, existingGoal?.contract ?? null),
    [debouncedDraft, existingGoal],
  );

  const focusField = useCallback((field: GoalFieldKey | null) => {
    if (field === 'objective') {
      objectiveTextareaRef.current?.focus();
    } else if (field === 'verifyCommand') {
      verifyInputRef.current?.focus();
    } else if (field === 'maxIterations') {
      maxIterInputRef.current?.focus();
    } else if (field === 'contextRotatePercent') {
      rotatePctInputRef.current?.focus();
    } else if (field === 'acceptanceCriteria') {
      acSectionRef.current?.scrollIntoView?.({ block: 'nearest' });
    }
  }, []);

  const handleAddCriterion = useCallback(() => {
    setDraft((prev) => ({
      ...prev,
      acceptanceCriteria: [
        ...prev.acceptanceCriteria,
        {
          id: nextCriterionId(prev.acceptanceCriteria),
          title: '',
          passes: false,
          evidence: '',
          locked: false,
        },
      ],
    }));
  }, []);

  const handleUpdateCriterionTitle = useCallback((id: string, title: string) => {
    setDraft((prev) => ({
      ...prev,
      acceptanceCriteria: prev.acceptanceCriteria.map((ac) =>
        ac.id === id && !ac.locked ? { ...ac, title } : ac,
      ),
    }));
  }, []);

  const handleRemoveCriterion = useCallback((id: string) => {
    setDraft((prev) => ({
      ...prev,
      acceptanceCriteria: prev.acceptanceCriteria.filter((ac) => ac.id !== id || ac.locked),
    }));
  }, []);

  const handleDiscardAndClose = useCallback(() => {
    clearPersistedGoalDraft(task.hostId, task.taskId);
    draftRef.current = baselineDraft;
    setDraft(baselineDraft);
    setDebouncedDraft(baselineDraft);
    setCleanBaselineSig(baselineSig);
    setRemoteChangeNotice(null);
    setSubmitError(null);
    setShowCancelDiscardGuard(false);
    onClose();
  }, [task.hostId, task.taskId, baselineDraft, baselineSig, onClose]);

  const handleCancelClick = useCallback(() => {
    if (isDirty) {
      setShowCancelDiscardGuard(true);
      return;
    }
    handleDiscardAndClose();
  }, [isDirty, handleDiscardAndClose]);

  const handleCopyDraftSummary = useCallback(async () => {
    const summary = formatGoalDraftSummary(draft);
    if (copySummaryTimerRef.current !== null) {
      window.clearTimeout(copySummaryTimerRef.current);
    }
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(summary);
      }
    } catch {
      // Clipboard fallback silently handled
    }
    setDraftSummaryCopied(true);
    copySummaryTimerRef.current = window.setTimeout(() => {
      copySummaryTimerRef.current = null;
      setDraftSummaryCopied(false);
    }, 5_000);
  }, [draft]);

  const handleReloadRemote = useCallback(() => {
    clearPersistedGoalDraft(task.hostId, task.taskId);
    draftRef.current = baselineDraft;
    setDraft(baselineDraft);
    setDebouncedDraft(baselineDraft);
    setCleanBaselineSig(baselineSig);
    setRemoteChangeNotice(null);
    setShowCancelDiscardGuard(false);
  }, [task.hostId, task.taskId, baselineDraft, baselineSig]);

  const dispatchSubmit = useCallback(
    async (preferOfflineMailbox = false) => {
      if (isTerminalTask) return;
      const check = validateGoalContractDraft(draft, existingGoal?.contract ?? null);
      setDebouncedDraft(draft);
      if (!check.valid) {
        focusField(check.firstErrorField);
        return;
      }

      const dto = draftToGoalContractDto(draft);
      const contractJson = JSON.stringify(dto);
      const action: GoalControlAction = isUpdateMode
        ? { action: 'update', contract_json: contractJson }
        : { action: 'arm', contract_json: contractJson };

      const seq = ++submitSeqRef.current;
      clearTimers();
      setSubmitError(null);
      setSubmitPhase('silent');

      inlineTimerRef.current = window.setTimeout(() => {
        inlineTimerRef.current = null;
        if (submitSeqRef.current === seq) setSubmitPhase('inline');
      }, INLINE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        stalledTimerRef.current = null;
        if (submitSeqRef.current === seq) setSubmitPhase('stalled');
      }, STALLED_DELAY_MS);

      try {
        await onSubmitAction(action, { preferOfflineMailbox });
        if (submitSeqRef.current !== seq) return;
        clearTimers();
        setSubmitPhase('idle');
        clearPersistedGoalDraft(task.hostId, task.taskId);
        setRemoteChangeNotice(null);
        onClose();
      } catch (err) {
        if (submitSeqRef.current !== seq) return;
        clearTimers();
        setSubmitPhase('idle');
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INVALID_GOAL_CONTRACT',
                hostId: hostAlias,
                harness: task.defaultTriple.harness,
                summary: '提交 Goal 2.0 契约失败，所有未保存草稿已完整保留，请检查后重试',
                recovery: { kind: 'focus_invalid_field', label: '定位错误字段' },
              },
        );
      }
    },
    [
      isTerminalTask,
      draft,
      existingGoal,
      isUpdateMode,
      focusField,
      clearTimers,
      onSubmitAction,
      task.hostId,
      task.taskId,
      task.defaultTriple.harness,
      hostAlias,
      onClose,
    ],
  );

  const handleCancelStalled = useCallback(() => {
    submitSeqRef.current += 1;
    clearTimers();
    setSubmitPhase('idle');
  }, [clearTimers]);

  const submitDisabledReason = isTerminalTask
    ? '当前任务已处于终态，不可启用或修改 Goal 2.0 契约'
    : !liveValidation.valid
      ? (liveValidation.summaryReason ?? '请检查标注字段后再提交')
      : submitPhase !== 'idle'
        ? isUpdateMode
          ? '正在更新 Goal 2.0 契约并同步 goal.json…'
          : '正在武装 Goal 2.0 棘轮契约…'
        : undefined;

  const primaryLabel = isUpdateMode
    ? '保存契约调整'
    : existingGoal?.status === 'stopped'
      ? '重新启用 Goal 2.0'
      : '启用 Goal 2.0';

  const inlineStageLabel = isUpdateMode
    ? '正在更新 Goal 2.0 契约并同步 goal.json…'
    : '正在武装 Goal 2.0 棘轮契约…';

  const errorRecoveryLabel =
    submitError?.code === 'GOAL_RATCHET_VIOLATION'
      ? '查看锁定清单'
      : (submitError?.recovery.label || '定位错误字段');

  return (
    <ResponsiveOverlay
      open={open}
      onClose={handleDiscardAndClose}
      anchorRef={anchorRef}
      title={isUpdateMode ? '调整 Goal 2.0 棘轮契约' : '启用 Goal Mode 2.0 自主闭环'}
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      isDirty={isDirty}
      dirtyConfirm={{
        message: 'Goal 2.0 契约存在未保存的草稿修改，确认放弃这些编辑吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      data-testid="goal-contract-overlay"
    >
      <div className="cc-goal-overlay-body">
        {remoteChangeNotice ? (
          <div
            className="cc-goal-remote-notice"
            role="status"
            data-testid="goal-remote-change-notice"
          >
            <span>{remoteChangeNotice}</span>
            <div className="cc-goal-remote-notice-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  void handleCopyDraftSummary();
                }}
                data-testid="goal-copy-draft-summary-btn"
              >
                {draftSummaryCopied ? '已复制草稿摘要（5s）' : '复制草稿摘要'}
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleReloadRemote}
                data-testid="goal-reload-remote-btn"
              >
                放弃草稿并重读远端
              </Button>
            </div>
          </div>
        ) : null}

        {submitError ? (
          <ErrorBanner
            stacked
            hostLabel={submitError.hostId ?? hostAlias}
            harness={submitError.harness ?? task.defaultTriple.harness}
            summary={submitError.summary}
            recoveryLabel={errorRecoveryLabel}
            onRecover={() => {
              const err = submitError;
              setSubmitError(null);
              if (err.recovery.kind.startsWith('retry_')) {
                void dispatchSubmit(isOffline);
                return;
              }
              if (err.code === 'GOAL_RATCHET_VIOLATION') {
                focusField('acceptanceCriteria');
                return;
              }
              if (
                err.code === 'INVALID_GOAL_CONTRACT' &&
                (err.summary.includes('验证命令') || err.summary.includes('安全护栏'))
              ) {
                focusField('verifyCommand');
                return;
              }
              focusField(liveValidation.firstErrorField ?? 'objective');
            }}
            data-testid="goal-contract-error-banner"
            data-error-code={submitError.code}
          />
        ) : null}

        {preflightValidation.fieldErrors.ratchet ? (
          <ErrorBanner
            stacked
            tone="warning"
            hostLabel={hostAlias}
            harness={task.defaultTriple.harness}
            summary={preflightValidation.fieldErrors.ratchet}
            recoveryLabel="查看锁定清单"
            onRecover={() => focusField('acceptanceCriteria')}
            data-testid="goal-ratchet-preflight-banner"
            data-error-code="GOAL_RATCHET_VIOLATION"
          />
        ) : null}

        <TextField
          label="最终目标（Objective）"
          value={draft.objective}
          onChange={(nextValue) => setDraft((prev) => ({ ...prev, objective: nextValue }))}
          placeholder="例如：在无外网环境下闭环实现 Goal 2.0 棘轮并通过全部单元测试…"
          helperText="支持中文输入法安全组合；每轮自主迭代均以此目标与 .agents/task/goal.json 为准"
          error={preflightValidation.fieldErrors.objective ?? null}
          multiline
          rows={3}
          autoFocusDesktop={!isMobile}
          disabled={isTerminalTask}
          textareaRef={objectiveTextareaRef}
          data-testid="goal-objective-input"
        />

        <div className="cc-goal-detail-section" ref={acSectionRef} data-testid="goal-ac-section">
          <div className="cc-goal-ac-section-head">
            <span className="cc-goal-section-label">
              验收标准清单（Acceptance Ratchet ·{' '}
              <span className="cc-goal-tabular">{draft.acceptanceCriteria.length}</span> 项）
            </span>
            <Button
              variant="secondary"
              size="sm"
              disabled={isTerminalTask}
              disabledReason={isTerminalTask ? '终态任务不可添加验收标准' : undefined}
              onClick={handleAddCriterion}
              data-testid="goal-add-ac-btn"
            >
              添加验收标准
            </Button>
          </div>

          {draft.acceptanceCriteria.length === 0 ? (
            <EmptyState
              title="尚未挂载验收标准"
              description="尚未为本任务挂载 Goal 2.0 自主闭环契约，定义验收标准与独立验证命令即可自动推进"
              actionLabel="添加首条验收标准"
              onAction={handleAddCriterion}
              data-testid="goal-ac-empty-state"
            />
          ) : (
            <div className="cc-goal-ac-editor-list" data-testid="goal-ac-editor-list">
              {draft.acceptanceCriteria.map((ac, idx) => (
                <div
                  key={ac.id}
                  className={`cc-goal-ac-editor-row${ac.locked ? ' cc-goal-ac-editor-row--locked' : ''}`}
                  data-testid={`goal-ac-editor-row-${ac.id}`}
                  data-locked={ac.locked ? 'true' : 'false'}
                >
                  <div className="cc-goal-ac-editor-field">
                    <TextField
                      label={`验收标准 #${idx + 1}（${ac.id}）`}
                      value={ac.title}
                      onChange={(val) => handleUpdateCriterionTitle(ac.id, val)}
                      placeholder="输入客观可验证的验收标准，例如：cargo test --workspace 100% 通过"
                      readOnly={ac.locked}
                      disabled={isTerminalTask}
                      error={preflightValidation.fieldErrors.criterionById[ac.id] ?? null}
                      data-testid={`goal-ac-input-${ac.id}`}
                    />
                  </div>
                  <div className="cc-goal-ac-editor-meta">
                    {ac.locked ? (
                      <Badge tone="success" dot data-testid={`goal-ac-locked-badge-${ac.id}`}>
                        已锁定·禁删改
                      </Badge>
                    ) : (
                      <Badge tone="neutral">待验收</Badge>
                    )}
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={ac.locked || isTerminalTask}
                      disabledReason={
                        ac.locked
                          ? '该 AC 已由前序轮次验收锁定，棘轮保护禁止删改'
                          : isTerminalTask
                            ? '终态任务不可删改'
                            : undefined
                      }
                      onClick={() => handleRemoveCriterion(ac.id)}
                      data-testid={`goal-ac-remove-${ac.id}`}
                    >
                      删除验收标准
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}

          {preflightValidation.fieldErrors.acceptanceCriteria ? (
            <p className="cc-goal-field-error" role="alert">
              {preflightValidation.fieldErrors.acceptanceCriteria}
            </p>
          ) : null}
        </div>

        <TextField
          label="宿主机独立 Verify Gate 验证命令（可选）"
          value={draft.verifyCommand}
          onChange={(val) => setDraft((prev) => ({ ...prev, verifyCommand: val }))}
          placeholder="例如：cargo test -p cc-engine && npm --prefix apps/client run typecheck"
          helperText="由宿主机在 Worktree 内独立执行并经第 0 层高危命令护栏与进程树回收保护；仅凭 Agent 文本输出绝不放行完结"
          error={preflightValidation.fieldErrors.verifyCommand ?? null}
          monospace
          spellCheck={false}
          disabled={isTerminalTask}
          inputRef={verifyInputRef}
          data-testid="goal-verify-command-input"
        />

        <div className="cc-goal-params-grid">
          <TextField
            label={`最大迭代轮次（${GOAL_MIN_ITERATIONS}–${GOAL_MAX_ITERATIONS}）`}
            value={draft.maxIterations}
            onChange={(val) => setDraft((prev) => ({ ...prev, maxIterations: val }))}
            placeholder={String(GOAL_DEFAULT_MAX_ITERATIONS)}
            error={preflightValidation.fieldErrors.maxIterations ?? null}
            inputMode="numeric"
            monospace
            disabled={isTerminalTask}
            inputRef={maxIterInputRef}
            data-testid="goal-max-iterations-input"
          />

          <TextField
            label="完成哨兵标记（Completion Promise）"
            value={draft.completionPromise}
            onChange={(val) => setDraft((prev) => ({ ...prev, completionPromise: val }))}
            placeholder={GOAL_DEFAULT_COMPLETION_PROMISE}
            helperText="仅作自检提示；最终放行以宿主机 Verify Gate 与 AC 棘轮为准"
            monospace
            spellCheck={false}
            disabled={isTerminalTask}
            data-testid="goal-completion-promise-input"
          />
        </div>

        <div className="cc-goal-toggle-row" data-testid="goal-auto-rotate-row">
          <div className="cc-goal-toggle-copy">
            <span className="cc-goal-toggle-title">安全点自动 /handoff 上下文轮转</span>
            <span className="cc-goal-toggle-desc">
              单轮结算安全点达阈值时自动开启干净上下文窗口并保留全部已锁定 AC 与代码改动
            </span>
          </div>
          <Button
            variant={draft.autoRotateContext ? 'primary' : 'secondary'}
            size="sm"
            role="switch"
            aria-checked={draft.autoRotateContext}
            disabled={isTerminalTask}
            onClick={() =>
              setDraft((prev) => ({
                ...prev,
                autoRotateContext: !prev.autoRotateContext,
              }))
            }
            data-testid="goal-auto-rotate-toggle"
          >
            {draft.autoRotateContext ? '已开启轮转' : '已关闭轮转'}
          </Button>
        </div>

        {draft.autoRotateContext ? (
          <TextField
            label={`上下文自动轮转阈值（${GOAL_MIN_ROTATE_PERCENT}%–${GOAL_MAX_ROTATE_PERCENT}%）`}
            value={draft.contextRotatePercent}
            onChange={(val) => setDraft((prev) => ({ ...prev, contextRotatePercent: val }))}
            placeholder={String(GOAL_DEFAULT_ROTATE_PERCENT)}
            error={preflightValidation.fieldErrors.contextRotatePercent ?? null}
            inputMode="numeric"
            monospace
            disabled={isTerminalTask}
            inputRef={rotatePctInputRef}
            data-testid="goal-rotate-percent-input"
          />
        ) : null}

        {submitPhase === 'inline' ? (
          <p className="cc-goal-hud-phase-inline" role="status" data-testid="goal-submit-inline-phase">
            {inlineStageLabel}
          </p>
        ) : null}

        {submitPhase === 'stalled' ? (
          <div
            className="cc-goal-hud-stalled-bar"
            role="alert"
            data-testid="goal-submit-stalled-escape"
          >
            <span>提交 Goal 2.0 契约响应较慢（已等待 5s）</span>
            <div className="cc-goal-hud-stalled-actions">
              <Button
                variant="primary"
                size="sm"
                onClick={() => {
                  void dispatchSubmit(true);
                }}
                data-testid="goal-submit-queue-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelStalled}
                data-testid="goal-submit-cancel-stalled-btn"
              >
                取消并恢复草稿
              </Button>
            </div>
          </div>
        ) : null}

        {showCancelDiscardGuard && isDirty ? (
          <div
            className="cc-goal-hud-stalled-bar"
            role="alert"
            data-testid="goal-overlay-cancel-discard-guard"
          >
            <span>Goal 2.0 契约存在未保存的草稿修改，确认放弃这些编辑吗？</span>
            <div className="cc-goal-hud-stalled-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => setShowCancelDiscardGuard(false)}
                data-testid="goal-overlay-keep-editing-btn"
              >
                继续编辑
              </Button>
              <Button
                variant="danger"
                size="sm"
                onClick={handleDiscardAndClose}
                data-testid="goal-overlay-confirm-discard-btn"
              >
                放弃修改
              </Button>
            </div>
          </div>
        ) : null}

        <div className="cc-goal-overlay-footer">
          <Button
            variant="ghost"
            size="sm"
            onClick={handleCancelClick}
            data-testid="goal-overlay-cancel-btn"
          >
            取消
          </Button>
          <Button
            variant="primary"
            size="md"
            loading={submitPhase !== 'idle'}
            loadingDelayMs={INLINE_DELAY_MS}
            loadingLabel={inlineStageLabel}
            disabled={Boolean(submitDisabledReason)}
            disabledReason={submitDisabledReason}
            onClick={() => {
              void dispatchSubmit(isOffline);
            }}
            data-testid="goal-overlay-submit-btn"
          >
            {isOffline ? `${primaryLabel}（离线入队）` : primaryLabel}
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
