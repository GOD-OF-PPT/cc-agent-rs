import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
import type { AppError, ApprovalResolution } from '../../bridge/generated';
import { Badge, Button, ErrorBanner, Kbd, ResponsiveOverlay, TextField } from '../../design-system';
import type { ApprovalCardBlock } from '../stream/streamReducer';
import {
  buildApprovalPreview,
  formatResolvedSummary,
  getRiskBadgeMeta,
  prettyFormatInputJson,
  validateApprovalInputJson,
  type ApprovalJsonValidation,
} from './approvalValidation';
import './Approvals.css';

const APPROVAL_DRAFT_STORAGE_PREFIX = 'cc-agent-approval-draft:';
const VALIDATION_DEBOUNCE_MS = 200;
const OPTIMISTIC_PHASE_DELAY_MS = 150;
const SLOW_ESCAPE_DELAY_MS = 5_000;
const RACE_DRAFT_HIGHLIGHT_MS = 5_000;

function readSavedApprovalDraft(draftKey: string): string | null {
  try {
    return localStorage.getItem(`${APPROVAL_DRAFT_STORAGE_PREFIX}${draftKey}`);
  } catch {
    return null;
  }
}

function writeSavedApprovalDraft(draftKey: string, value: string | null): void {
  try {
    const key = `${APPROVAL_DRAFT_STORAGE_PREFIX}${draftKey}`;
    if (value === null) {
      localStorage.removeItem(key);
    } else {
      localStorage.setItem(key, value);
    }
  } catch {
    // Ignore storage quota / private mode
  }
}

function isMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(max-width: 767px), (pointer: coarse)').matches;
}

export interface ApprovalSubmitRequest {
  approvalId: string;
  decision: ApprovalResolution;
  updatedInputJson: string | null;
  trustPrefix: string | null;
  forceOfflineMailbox?: boolean;
}

export interface ApprovalCardProps {
  hostId: string;
  hostAlias: string;
  taskId: string;
  block: ApprovalCardBlock;
  isOffline: boolean;
  highlighted?: boolean;
  onSubmitDecision: (req: ApprovalSubmitRequest) => Promise<void>;
  onRevokeOfflineDecision?: (clientCmdId: string) => Promise<void>;
  onSyncLatestState?: () => void;
}

export function ApprovalCard({
  hostId,
  hostAlias,
  taskId,
  block,
  isOffline,
  highlighted = false,
  onSubmitDecision,
  onRevokeOfflineDecision,
  onSyncLatestState,
}: ApprovalCardProps) {
  const draftKey = `${hostId}:${taskId}:${block.approvalId}`;
  const formattedOriginal = useMemo(
    () => prettyFormatInputJson(block.inputJson),
    [block.inputJson],
  );
  const preview = useMemo(
    () => buildApprovalPreview(block.toolName, block.updatedInputJson ?? block.inputJson),
    [block.toolName, block.inputJson, block.updatedInputJson],
  );
  const riskMeta = useMemo(() => getRiskBadgeMeta(block.risk), [block.risk]);

  const [editOpen, setEditOpen] = useState(false);
  const [mobileSheetOpen, setMobileSheetOpen] = useState(false);
  const rejectNoteDraftKey = `reject-note:${draftKey}`;
  const [rejectNoteOpen, setRejectNoteOpen] = useState(false);
  const [rejectNoteText, setRejectNoteText] = useState<string>(
    () => readSavedApprovalDraft(rejectNoteDraftKey) ?? '',
  );
  const [submittedRejectNote, setSubmittedRejectNote] = useState<string | null>(null);
  const [draftText, setDraftText] = useState<string>(
    () => readSavedApprovalDraft(draftKey) ?? formattedOriginal,
  );
  const [validation, setValidation] = useState<ApprovalJsonValidation>({
    valid: true,
    errorLine: null,
    message: null,
  });

  const [submitPhase, setSubmitPhase] = useState<'idle' | 'locking' | 'sending' | 'slow'>('idle');
  const [pendingDecision, setPendingDecision] = useState<ApprovalResolution | null>(null);
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [revokingOffline, setRevokingOffline] = useState(false);

  // Dual-device race protection: preserve local dirty rewrite draft when remotely resolved (`CS-07`)
  const [preservedRaceDraft, setPreservedRaceDraft] = useState<string | null>(null);
  const [raceDraftCopied, setRaceDraftCopied] = useState(false);
  const [raceDraftFresh, setRaceDraftFresh] = useState(false);

  const prevStatusRef = useRef(block.status);
  const isComposingRef = useRef(false);
  const isDirty = draftText.trim() !== formattedOriginal.trim();
  const isDirtyRef = useRef(isDirty);
  isDirtyRef.current = isDirty;
  const draftTextRef = useRef(draftText);
  draftTextRef.current = draftText;
  const submitGenRef = useRef(0);
  const pendingRejectNoteRef = useRef<string | null>(null);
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

  // Persist dirty rewrite draft per `(hostId, taskId, approvalId)`
  useEffect(() => {
    if (block.status !== 'pending') return;
    if (isDirty) {
      writeSavedApprovalDraft(draftKey, draftText);
    } else {
      writeSavedApprovalDraft(draftKey, null);
    }
  }, [block.status, draftKey, draftText, isDirty]);

  // Persist pending rejection guidance note per `(hostId, taskId, approvalId)` (`HF-05`)
  useEffect(() => {
    if (block.status !== 'pending') return;
    if (rejectNoteText.trim().length > 0) {
      writeSavedApprovalDraft(rejectNoteDraftKey, rejectNoteText);
    } else {
      writeSavedApprovalDraft(rejectNoteDraftKey, null);
    }
  }, [block.status, rejectNoteDraftKey, rejectNoteText]);

  const isEditorOpen = editOpen || mobileSheetOpen;
  const shouldValidateDraft = isEditorOpen || isDirty;

  // `200 ms` debounced JSON syntax + required-field preflight validation (`S-13` §二 State 7 & §三)
  // Stays active whenever the editor is open OR a dirty draft exists (even after collapsing editor).
  useEffect(() => {
    if (!shouldValidateDraft) {
      setValidation({ valid: true, errorLine: null, message: null });
      return;
    }
    const timer = window.setTimeout(() => {
      setValidation(validateApprovalInputJson(block.toolName, draftText));
    }, VALIDATION_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [shouldValidateDraft, block.toolName, draftText]);

  // Detect external/remote convergence (`pending` -> `approved` | `rejected`) cleanly (`< 100 ms`)
  useEffect(() => {
    const prev = prevStatusRef.current;
    prevStatusRef.current = block.status;
    if (prev === 'pending' && block.status !== 'pending') {
      clearSubmitTimers();
      setSubmitPhase('idle');
      setPendingDecision(null);
      setSubmitError(null);
      setEditOpen(false);
      setMobileSheetOpen(false);
      setRejectNoteOpen(false);
      writeSavedApprovalDraft(draftKey, null);
      writeSavedApprovalDraft(rejectNoteDraftKey, null);

      // If user had unsaved local modifications that differ from the winning payload (covers BOTH
      // idle-editing remote races AND simultaneous-click loser races), preserve the draft calmly (`CS-07`).
      const winningJson = (block.updatedInputJson ?? '').trim();
      const localDraft = draftTextRef.current.trim();
      if (isDirtyRef.current && localDraft.length > 0 && winningJson !== localDraft) {
        setPreservedRaceDraft(draftTextRef.current);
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
  }, [block.status, block.updatedInputJson, clearSubmitTimers, draftKey, rejectNoteDraftKey]);

  const syncValidation = useMemo(
    () =>
      shouldValidateDraft
        ? validateApprovalInputJson(block.toolName, draftText)
        : { valid: true, errorLine: null, message: null },
    [shouldValidateDraft, block.toolName, draftText],
  );
  const canApprove =
    block.status === 'pending' &&
    submitPhase === 'idle' &&
    (!shouldValidateDraft || (validation.valid && syncValidation.valid));

  const approveDisabledReason =
    shouldValidateDraft && (!validation.valid || !syncValidation.valid)
      ? '参数 JSON 语法错误，请修正'
      : undefined;

  const handleRestoreOriginal = useCallback(() => {
    setDraftText(formattedOriginal);
    setValidation({ valid: true, errorLine: null, message: null });
    setSubmitError(null);
    writeSavedApprovalDraft(draftKey, null);
  }, [draftKey, formattedOriginal]);

  const handleOpenRewrite = useCallback(() => {
    setSubmitError(null);
    if (isMobileViewport()) {
      setMobileSheetOpen(true);
    } else {
      setEditOpen((prev) => !prev);
    }
  }, []);

  const executeDecision = useCallback(
    async (
      decision: ApprovalResolution,
      forceOfflineMailbox = false,
      rejectNoteOverride?: string | null,
    ) => {
      if (block.status !== 'pending') return;
      if (decision !== 'reject' && shouldValidateDraft) {
        const immediateCheck = validateApprovalInputJson(block.toolName, draftText);
        setValidation(immediateCheck);
        if (!immediateCheck.valid) return;
      }

      const trimmedRejectNote =
        decision === 'reject' ? (rejectNoteOverride ?? '').trim() : '';
      const effectiveUpdatedJson =
        decision === 'reject'
          ? trimmedRejectNote.length > 0
            ? trimmedRejectNote
            : null
          : isDirty
            ? draftText.trim()
            : null;
      const effectiveTrustPrefix =
        decision === 'allow_session' ? block.sessionTrustPrefix : null;

      const gen = ++submitGenRef.current;
      pendingRejectNoteRef.current =
        decision === 'reject' && trimmedRejectNote.length > 0 ? trimmedRejectNote : null;
      clearSubmitTimers();
      setSubmitError(null);
      setPendingDecision(decision);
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
        await onSubmitDecision({
          approvalId: block.approvalId,
          decision,
          updatedInputJson: effectiveUpdatedJson,
          trustPrefix: effectiveTrustPrefix,
          forceOfflineMailbox,
        });
        if (submitGenRef.current !== gen) return;
        clearSubmitTimers();
        setSubmitPhase('idle');
        setPendingDecision(null);
        pendingRejectNoteRef.current = null;
        setMobileSheetOpen(false);
        if (decision === 'reject') {
          if (trimmedRejectNote.length > 0) {
            setSubmittedRejectNote(trimmedRejectNote);
            setRejectNoteOpen(false);
            if (!isOffline && !forceOfflineMailbox) {
              setRejectNoteText('');
              writeSavedApprovalDraft(rejectNoteDraftKey, null);
            }
          } else {
            setSubmittedRejectNote(null);
          }
        }
      } catch (err) {
        if (submitGenRef.current !== gen) return;
        clearSubmitTimers();
        setSubmitPhase('idle');
        setPendingDecision(null);
        pendingRejectNoteRef.current = null;
        const appErr: AppError =
          typeof err === 'object' && err !== null && 'code' in err && 'summary' in err
            ? (err as AppError)
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '提交审批裁决失败，原参数草稿已完整保留',
                recovery: { kind: 'retry_operation', label: '重试提交' },
              };
        if (appErr.code === 'APPROVAL_ALREADY_RESOLVED') {
          // Calmly converge without red error banner (`S-13` §4.2)
          setSubmitError(null);
          onSyncLatestState?.();
          return;
        }
        setSubmitError(appErr);
      }
    },
    [
      block.approvalId,
      block.sessionTrustPrefix,
      block.status,
      block.toolName,
      clearSubmitTimers,
      draftText,
      hostAlias,
      isDirty,
      isOffline,
      rejectNoteDraftKey,
      shouldValidateDraft,
      onSubmitDecision,
      onSyncLatestState,
    ],
  );

  const handleCancelSlowSubmit = useCallback(() => {
    submitGenRef.current += 1;
    pendingRejectNoteRef.current = null;
    clearSubmitTimers();
    setSubmitPhase('idle');
    setPendingDecision(null);
  }, [clearSubmitTimers]);

  const handleRejectNoteKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLDivElement>) => {
      const native = event.nativeEvent as globalThis.KeyboardEvent & { keyCode?: number };
      if (isComposingRef.current || native.isComposing || native.keyCode === 229) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        setRejectNoteOpen(false);
        return;
      }
      if (event.key === 'Enter' && event.altKey) {
        // Strictly block Alt+Enter from bubbling to card-level `allow_session` shortcut while editing rejection note (`HF-05`)
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        event.stopPropagation();
        if (submitPhase === 'idle' && rejectNoteText.trim().length > 0) {
          void executeDecision('reject', false, rejectNoteText);
        }
      }
    },
    [executeDecision, rejectNoteText, submitPhase],
  );

  const handleCardKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLElement>) => {
      if (block.status !== 'pending' || submitPhase !== 'idle') return;
      if (event.key !== 'Enter') return;
      const native = event.nativeEvent as globalThis.KeyboardEvent & { keyCode?: number };
      if (isComposingRef.current || native.isComposing || native.keyCode === 229) return;

      if (event.metaKey || event.ctrlKey) {
        event.preventDefault();
        if (canApprove) {
          void executeDecision('allow_once');
        }
        return;
      }
      if (event.altKey && block.sessionTrustPrefix !== null) {
        event.preventDefault();
        if (canApprove) {
          void executeDecision('allow_session');
        }
      }
    },
    [block.sessionTrustPrefix, block.status, canApprove, executeDecision, submitPhase],
  );

  const handleCopyRaceDraft = useCallback(() => {
    if (!preservedRaceDraft) return;
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(preservedRaceDraft).catch(() => {});
    }
    setRaceDraftCopied(true);
    window.setTimeout(() => setRaceDraftCopied(false), 1800);
  }, [preservedRaceDraft]);

  const handleRevokeOffline = useCallback(async () => {
    if (!block.offlineQueuedCmdId || !onRevokeOfflineDecision || revokingOffline) return;
    setRevokingOffline(true);
    try {
      await onRevokeOfflineDecision(block.offlineQueuedCmdId);
      setSubmittedRejectNote(null);
    } finally {
      setRevokingOffline(false);
    }
  }, [block.offlineQueuedCmdId, onRevokeOfflineDecision, revokingOffline]);

  const isResolved = block.status !== 'pending';
  const isOfflineQueued = block.status === 'pending' && block.offlineQueuedCmdId !== null;
  const sendingCopy =
    block.hibernated && pendingDecision !== 'reject'
      ? '正在唤醒已休眠会话并执行批准操作…'
      : '正在发送审批裁决…';

  const cardClassName = [
    'cc-approval-card',
    isResolved
      ? 'cc-approval-card--resolved'
      : riskMeta.borderKind === 'danger'
        ? 'cc-approval-card--danger'
        : 'cc-approval-card--warning',
    highlighted ? 'cc-approval-card--highlighted' : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <section
      className={cardClassName}
      tabIndex={isResolved ? undefined : 0}
      onCompositionStart={() => {
        isComposingRef.current = true;
      }}
      onCompositionEnd={() => {
        isComposingRef.current = false;
      }}
      onKeyDown={handleCardKeyDown}
      aria-label={isResolved ? '已完成审批卡片' : preview.heading}
      data-testid={`approval-card-${block.approvalId}`}
      data-approval-status={block.status}
      data-approval-risk={block.risk}
      data-approval-hibernated={block.hibernated ? 'true' : 'false'}
    >
      <div className="cc-approval-head">
        <div className="cc-approval-title-group">
          {!isResolved ? (
            <Badge
              tone={riskMeta.tone}
              dot
              data-testid={`approval-risk-badge-${block.approvalId}`}
            >
              {riskMeta.label}
            </Badge>
          ) : (
            <Badge
              tone={block.status === 'rejected' ? 'neutral' : 'success'}
              data-testid={`approval-resolved-badge-${block.approvalId}`}
            >
              {block.status === 'rejected' ? '已拒绝' : '已批准'}
            </Badge>
          )}
          <span className="cc-approval-heading" data-testid={`approval-heading-${block.approvalId}`}>
            {isResolved
              ? formatResolvedSummary(block.decision, block.decidedBy)
              : preview.heading}
          </span>
          {!isResolved && block.hibernated ? (
            <Badge tone="neutral" data-testid={`approval-hibernated-badge-${block.approvalId}`}>
              休眠待命
            </Badge>
          ) : null}
          {isOfflineQueued ? (
            <Badge tone="warning" data-testid={`approval-offline-badge-${block.approvalId}`}>
              审批已入离线信箱
            </Badge>
          ) : null}
        </div>
        <div className="cc-approval-head-meta">
          <span className="cc-approval-host-alias" translate="no">
            {hostAlias}
          </span>
          <Badge tone="neutral" data-testid={`approval-tool-badge-${block.approvalId}`}>
            <span translate="no">{block.toolName}</span>
          </Badge>
        </div>
      </div>

      {/* 3-second scannable parameter / command preview (never auto-collapses) */}
      <div className="cc-approval-preview" data-testid={`approval-preview-${block.approvalId}`}>
        {preview.primaryLabel !== '命令' ? (
          <div className="cc-approval-preview-label">{preview.primaryLabel}</div>
        ) : null}
        <pre className="cc-approval-code" translate="no">
          <code>{preview.primaryValue}</code>
        </pre>
      </div>

      {/* Offline-queued banner with one-click revoke (`S-13` §二 State 5) */}
      {isOfflineQueued ? (
        <div
          className="cc-approval-offline-bar"
          role="status"
          data-testid={`approval-offline-bar-${block.approvalId}`}
        >
          <span>宿主机离线 · 你的审批裁决已加密暂存信箱，上线后自动生效</span>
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
              data-testid={`approval-revoke-offline-${block.approvalId}`}
            >
              撤回裁决
            </Button>
          ) : null}
        </div>
      ) : null}

      {/* Desktop inline monospace JSON editor (`S-13` §三) */}
      {!isResolved && editOpen && block.supportsUpdatedInput ? (
        <div className="cc-approval-editor" data-testid={`approval-inline-editor-${block.approvalId}`}>
          <TextField
            label="修改执行参数（JSON）"
            value={draftText}
            onChange={setDraftText}
            monospace
            multiline
            rows={5}
            autoFocusDesktop
            error={validation.valid ? null : validation.message}
            helperText="200 ms 自动校验 JSON 语法；修改后可使用快捷键或点击「允许本次」立即原位生效。"
            data-testid={`approval-json-editor-${block.approvalId}`}
          />
          <div className="cc-approval-editor-tools">
            <Button
              variant="ghost"
              size="sm"
              disabled={!isDirty}
              onClick={handleRestoreOriginal}
              data-testid={`approval-restore-btn-${block.approvalId}`}
            >
              还原原参数
            </Button>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setEditOpen(false)}
              data-testid={`approval-close-editor-btn-${block.approvalId}`}
            >
              收起编辑器
            </Button>
          </div>
        </div>
      ) : null}

      {/* Inline rejection-with-guidance panel (`HF-05`: tells Agent why & how to adjust) */}
      {!isResolved && rejectNoteOpen ? (
        <div
          className="cc-approval-reject-note-panel"
          onKeyDown={handleRejectNoteKeyDown}
          data-testid={`approval-reject-note-panel-${block.approvalId}`}
        >
          <TextField
            label="拒绝并附言指导 Agent 调整方案"
            value={rejectNoteText}
            onChange={setRejectNoteText}
            multiline
            rows={2}
            autoFocusDesktop
            placeholder="例如：请不要删除 dist 目录，改用 cargo check 验证即可"
            helperText="附言将经脱敏后直接传给当前执行器，帮助 Agent 按你的意图修正下一步；按 Esc 收起，⌘/Ctrl+Enter 提交。"
            data-testid={`approval-reject-note-input-${block.approvalId}`}
          />
          <div className="cc-approval-editor-tools">
            <Button
              variant="ghost"
              size="sm"
              disabled={submitPhase !== 'idle'}
              onClick={() => setRejectNoteOpen(false)}
              data-testid={`approval-reject-note-cancel-${block.approvalId}`}
            >
              取消
            </Button>
            <Button
              variant="danger"
              size="sm"
              disabled={submitPhase !== 'idle' || rejectNoteText.trim().length === 0}
              disabledReason={
                rejectNoteText.trim().length === 0 ? '请输入拒绝原因或替代指导方案' : undefined
              }
              onClick={() => {
                void executeDecision('reject', false, rejectNoteText);
              }}
              data-testid={`approval-reject-with-note-submit-${block.approvalId}`}
            >
              确认拒绝并附言
            </Button>
          </div>
        </div>
      ) : null}

      {/* Recoverable inline error banner preserving 100% of edited draft (`S-13` §二 State 6) */}
      {!isResolved && !mobileSheetOpen && submitError ? (
        <ErrorBanner
          summary={submitError.summary}
          hostLabel={submitError.hostId ?? hostAlias}
          recoveryLabel={
            submitError.code === 'INVALID_APPROVAL_INPUT_JSON' ||
            submitError.code === 'COMMAND_BLOCKED_BY_HOST_GUARD'
              ? '还原原参数'
              : submitError.recovery.label || '重试提交'
          }
          onRecover={() => {
            if (
              submitError.code === 'INVALID_APPROVAL_INPUT_JSON' ||
              submitError.code === 'COMMAND_BLOCKED_BY_HOST_GUARD'
            ) {
              handleRestoreOriginal();
            } else {
              setSubmitError(null);
            }
          }}
          data-testid={`approval-error-banner-${block.approvalId}`}
        />
      ) : null}

      {/* 150ms-5s phase copy & >5s dual escape hatch (`S-13` §二 State 2 & State 4) */}
      {!isResolved && (submitPhase === 'sending' || submitPhase === 'slow') ? (
        <div
          className="cc-approval-progress"
          role="status"
          data-testid={`approval-progress-${block.approvalId}`}
        >
          <span>{sendingCopy}</span>
          {submitPhase === 'slow' ? (
            <div className="cc-approval-escape-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  if (pendingDecision) {
                    void executeDecision(
                      pendingDecision,
                      true,
                      pendingDecision === 'reject' ? pendingRejectNoteRef.current : null,
                    );
                  }
                }}
                data-testid={`approval-slow-offline-${block.approvalId}`}
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelSlowSubmit}
                data-testid={`approval-slow-cancel-${block.approvalId}`}
              >
                取消并恢复编辑
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}

      {/* Primary action bar: natural Desktop DOM/Tab order (`修改参数`, `拒绝`, `本会话信任`, `允许本次`) / Mobile 2-col (`拒绝` LEFT, `允许本次` RIGHT) */}
      {!isResolved && !isOfflineQueued ? (
        <div className="cc-approval-actions" data-testid={`approval-actions-${block.approvalId}`}>
          {block.supportsUpdatedInput ? (
            <Button
              variant="secondary"
              size="md"
              className="cc-approval-btn-rewrite"
              disabled={submitPhase !== 'idle'}
              onClick={handleOpenRewrite}
              data-testid={`approval-rewrite-btn-${block.approvalId}`}
            >
              {isEditorOpen ? '收起参数' : '修改参数'}
            </Button>
          ) : null}

          <Button
            variant="ghost"
            size="md"
            className="cc-approval-btn-reject-note"
            disabled={submitPhase !== 'idle'}
            aria-expanded={rejectNoteOpen}
            onClick={() => {
              setSubmitError(null);
              setRejectNoteOpen((prev) => !prev);
            }}
            data-testid={`approval-reject-note-toggle-${block.approvalId}`}
          >
            {rejectNoteOpen ? '收起附言' : '附言拒绝'}
          </Button>

          <Button
            variant="danger"
            size="md"
            className="cc-approval-btn-reject"
            disabled={submitPhase !== 'idle'}
            onClick={() => {
              void executeDecision('reject');
            }}
            data-testid={`approval-reject-btn-${block.approvalId}`}
          >
            拒绝
          </Button>

          {/* Hard guard: STRICTLY omit `本会话信任` when `sessionTrustPrefix === null` (27 high-risk families & sensitive paths) */}
          {block.sessionTrustPrefix !== null ? (
            <Button
              variant="secondary"
              size="md"
              className="cc-approval-btn-trust"
              disabled={!canApprove}
              disabledReason={approveDisabledReason}
              onClick={() => {
                void executeDecision('allow_session');
              }}
              data-testid={`approval-allow-session-btn-${block.approvalId}`}
            >
              <span className="cc-approval-btn-label">
                <span>{`本会话信任 "${block.sessionTrustPrefix}"`}</span>
                <span className="cc-approval-kbd-desktop">
                  <Kbd keys={['Alt', 'Enter']} />
                </span>
              </span>
            </Button>
          ) : null}

          <Button
            variant="primary"
            size="md"
            className="cc-approval-btn-allow"
            disabled={!canApprove}
            disabledReason={approveDisabledReason}
            onClick={() => {
              void executeDecision('allow_once');
            }}
            data-testid={`approval-allow-once-btn-${block.approvalId}`}
          >
            <span className="cc-approval-btn-label">
              <span>允许本次</span>
              <span className="cc-approval-kbd-desktop">
                <Kbd keys={['Mod', 'Enter']} />
              </span>
            </span>
          </Button>
        </div>
      ) : null}

      {/* Calm summary of user's submitted rejection note on resolved rejected card (`HF-05`) */}
      {isResolved && block.status === 'rejected' && submittedRejectNote ? (
        <div
          className="cc-approval-reject-note-settled"
          role="status"
          data-testid={`approval-reject-note-settled-${block.approvalId}`}
        >
          <Badge tone="neutral">已附言指导</Badge>
          <span>{submittedRejectNote}</span>
        </div>
      ) : null}

      {/* Dual-device race: calm preserved unsaved draft strip (`CS-07` / `S-13` §4.2) */}
      {isResolved && preservedRaceDraft !== null ? (
        <div
          className={`cc-approval-race-draft${raceDraftFresh ? ' cc-approval-race-draft--fresh' : ''}`}
          role="status"
          data-testid={`approval-race-draft-${block.approvalId}`}
        >
          <div className="cc-approval-race-draft-head">
            <span>已保留你的未提交修改草稿（5s 内可复制）</span>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCopyRaceDraft}
              data-testid={`approval-race-copy-btn-${block.approvalId}`}
            >
              {raceDraftCopied ? '已复制草稿' : '复制草稿'}
            </Button>
          </div>
          <pre className="cc-approval-race-code" translate="no">
            <code>{preservedRaceDraft}</code>
          </pre>
        </div>
      ) : null}

      {/* Mobile Bottom Sheet for `修改参数` (`S-13` §4.1: `>= 16px` font, zero `autoFocus`) */}
      <ResponsiveOverlay
        open={mobileSheetOpen && !isResolved}
        onClose={() => setMobileSheetOpen(false)}
        title="修改执行参数"
        altitude="overlay"
        desktopVariant="modal"
        data-testid={`approval-rewrite-sheet-${block.approvalId}`}
      >
        <div className="cc-approval-sheet-body">
          {submitError ? (
            <ErrorBanner
              summary={submitError.summary}
              hostLabel={submitError.hostId ?? hostAlias}
              recoveryLabel={
                submitError.code === 'INVALID_APPROVAL_INPUT_JSON' ||
                submitError.code === 'COMMAND_BLOCKED_BY_HOST_GUARD'
                  ? '还原原参数'
                  : submitError.recovery.label || '重试提交'
              }
              onRecover={() => {
                if (
                  submitError.code === 'INVALID_APPROVAL_INPUT_JSON' ||
                  submitError.code === 'COMMAND_BLOCKED_BY_HOST_GUARD'
                ) {
                  handleRestoreOriginal();
                } else {
                  setSubmitError(null);
                }
              }}
              data-testid={`approval-error-banner-${block.approvalId}`}
            />
          ) : null}
          <TextField
            label="执行参数（JSON）"
            value={draftText}
            onChange={setDraftText}
            monospace
            multiline
            rows={6}
            error={validation.valid ? null : validation.message}
            helperText={
              isOffline
                ? '宿主机当前离线，提交后将加密暂存至离线密文信箱。'
                : '200 ms 实时校验 JSON 格式，确认后直接以改写后的参数执行。'
            }
            data-testid={`approval-sheet-editor-${block.approvalId}`}
          />
          <div className="cc-approval-sheet-footer">
            <Button
              variant="ghost"
              size="md"
              disabled={!isDirty}
              onClick={handleRestoreOriginal}
              data-testid={`approval-sheet-restore-${block.approvalId}`}
            >
              还原原参数
            </Button>
            <Button
              variant="primary"
              size="md"
              disabled={!canApprove}
              disabledReason={approveDisabledReason}
              onClick={() => {
                void executeDecision('allow_once');
              }}
              data-testid={`approval-sheet-submit-${block.approvalId}`}
            >
              保存并允许本次
            </Button>
          </div>
        </div>
      </ResponsiveOverlay>
    </section>
  );
}
