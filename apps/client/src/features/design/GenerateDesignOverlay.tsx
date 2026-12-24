import { useCallback, useEffect, useRef, useState } from 'react';
import type { AppError, TaskAssetSummary } from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  ResponsiveOverlay,
  TextField,
} from '../../design-system';
import {
  CODEX_UNAVAILABLE_FALLBACK_COPY,
  isCodexUnavailableError,
  isStructuredAppError,
  readDesignPromptDraft,
  shortBlake3,
  validateDesignPrompt,
  writeDesignPromptDraft,
} from './designValidation';
import './Design.css';

export type GenerateDesignPhase = 'idle' | 'silent' | 'inline' | 'slow';

export interface GenerateDesignOverlayProps {
  open: boolean;
  onClose: () => void;
  hostId: string;
  hostAlias: string;
  taskId: string;
  isOffline: boolean;
  isTaskTerminal: boolean;
  existingAssets: readonly TaskAssetSummary[];
  resolvedUrls: Readonly<Record<string, string>>;
  onGenerate: (prompt: string, referenceBlake3: string | null) => Promise<void>;
  onSwitchToUploadReference: () => void;
  onOpenHostDoctor?: () => void;
}

/**
 * Zero-API-Key Codex subscription design generation overlay (`S-27` §二/§三/§四):
 * - Strictly ZERO OpenAI API Key input fields (`B-03`, `domain-spec.md` §6).
 * - Scoped `hostId:taskId` prompt draft persistence + `<ResponsiveOverlay isDirty />` guard.
 * - `200 ms` debounced inline validation + dual Chinese IME guard (via `<TextField />`).
 * - 3-tier async envelope (`0-150ms` silent lock / `150ms-5s` stage bar / `>5s` cancel & restore draft).
 *   Online-only: NEVER silently queues offline (`S-27` §二/§三).
 */
export function GenerateDesignOverlay({
  open,
  onClose,
  hostId,
  hostAlias,
  taskId,
  isOffline,
  isTaskTerminal,
  existingAssets,
  resolvedUrls,
  onGenerate,
  onSwitchToUploadReference,
  onOpenHostDoctor,
}: GenerateDesignOverlayProps) {
  const scopeKey = `${hostId}:${taskId}`;
  const [prompt, setPrompt] = useState<string>(() => readDesignPromptDraft(hostId, taskId));
  const [referenceBlake3, setReferenceBlake3] = useState<string | null>(null);
  const [validationError, setValidationError] = useState<string | null>(null);
  const [touched, setTouched] = useState(false);
  const [phase, setPhase] = useState<GenerateDesignPhase>('idle');
  const [submitError, setSubmitError] = useState<AppError | null>(null);

  const attemptRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);
  const validateTimerRef = useRef<number | null>(null);
  const prevScopeRef = useRef(scopeKey);
  const submittedPromptRef = useRef('');
  const overlayDismissRef = useRef<(() => void) | null>(null);

  const clearTimers = useCallback(() => {
    if (typeof window === 'undefined') return;
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (slowTimerRef.current !== null) {
      window.clearTimeout(slowTimerRef.current);
      slowTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      clearTimers();
      if (validateTimerRef.current !== null && typeof window !== 'undefined') {
        window.clearTimeout(validateTimerRef.current);
      }
    };
  }, [clearTimers]);

  useEffect(() => {
    if (prevScopeRef.current !== scopeKey) {
      prevScopeRef.current = scopeKey;
      attemptRef.current += 1;
      clearTimers();
      setPrompt(readDesignPromptDraft(hostId, taskId));
      setReferenceBlake3(null);
      setValidationError(null);
      setTouched(false);
      setPhase('idle');
      setSubmitError(null);
    }
  }, [scopeKey, hostId, taskId, clearTimers]);

  // 200 ms debounced inline preflight validation (`S-27` §三)
  useEffect(() => {
    if (!touched) return;
    if (typeof window === 'undefined') {
      setValidationError(validateDesignPrompt(prompt));
      return;
    }
    if (validateTimerRef.current !== null) {
      window.clearTimeout(validateTimerRef.current);
    }
    validateTimerRef.current = window.setTimeout(() => {
      setValidationError(validateDesignPrompt(prompt));
    }, 200);
    return () => {
      if (validateTimerRef.current !== null) {
        window.clearTimeout(validateTimerRef.current);
      }
    };
  }, [prompt, touched]);

  const handlePromptChange = useCallback(
    (next: string) => {
      setPrompt(next);
      setTouched(true);
      writeDesignPromptDraft(hostId, taskId, next);
    },
    [hostId, taskId],
  );

  const handleCancelAndRestore = useCallback(() => {
    attemptRef.current += 1;
    clearTimers();
    setPhase('idle');
    if (submittedPromptRef.current.length > 0 && prompt.length === 0) {
      setPrompt(submittedPromptRef.current);
      writeDesignPromptDraft(hostId, taskId, submittedPromptRef.current);
    }
  }, [clearTimers, hostId, prompt.length, taskId]);

  const handleSubmit = useCallback(async () => {
    setTouched(true);
    const errText = validateDesignPrompt(prompt);
    setValidationError(errText);
    if (errText || isOffline || isTaskTerminal) return;

    const trimmed = prompt.trim();
    submittedPromptRef.current = prompt;
    const seq = ++attemptRef.current;
    clearTimers();
    setSubmitError(null);
    setPhase('silent');

    if (typeof window !== 'undefined') {
      inlineTimerRef.current = window.setTimeout(() => {
        if (attemptRef.current === seq) {
          setPhase('inline');
        }
      }, 150);
      slowTimerRef.current = window.setTimeout(() => {
        if (attemptRef.current === seq) {
          setPhase('slow');
        }
      }, 5_000);
    }

    try {
      await onGenerate(trimmed, referenceBlake3);
      if (attemptRef.current !== seq) return;
      clearTimers();
      setPhase('idle');
      setSubmitError(null);
      setPrompt('');
      setReferenceBlake3(null);
      setTouched(false);
      setValidationError(null);
      writeDesignPromptDraft(hostId, taskId, '');
      onClose();
    } catch (err) {
      if (attemptRef.current !== seq) return;
      clearTimers();
      setPhase('idle');
      if (isStructuredAppError(err)) {
        setSubmitError(err);
      } else {
        setSubmitError({
          code: 'HARNESS_AUTH_EXPIRED',
          hostId: hostAlias,
          harness: 'codex',
          summary: CODEX_UNAVAILABLE_FALLBACK_COPY,
          recovery: { kind: 'upload_reference_mockup', label: '上传参考设计稿' },
        });
      }
    }
  }, [
    prompt,
    isOffline,
    isTaskTerminal,
    clearTimers,
    onGenerate,
    referenceBlake3,
    hostId,
    taskId,
    onClose,
    hostAlias,
  ]);

  const isBusy = phase !== 'idle';
  const isDirty = prompt.trim().length > 0 || referenceBlake3 !== null;
  const promptInvalid = validateDesignPrompt(prompt) !== null;
  const submitDisabledReason = isTaskTerminal
    ? '当前任务已处于终态，不可生成新的设计稿'
    : isOffline
      ? '宿主机离线，恢复在线后可生成或上传设计稿'
      : promptInvalid
        ? '请描述需要生成的界面布局与交互要素'
        : undefined;

  const codexUnavailable = isCodexUnavailableError(submitError);

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="生成视觉设计稿"
      altitude="overlay"
      desktopVariant="modal"
      isDirty={isDirty && !isBusy}
      requestDismissRef={overlayDismissRef}
      dirtyConfirm={{
        message: '当前设计稿提示词草稿尚未提交，确认放弃编辑？',
        discardLabel: '放弃修改',
        keepLabel: '继续编辑',
      }}
      data-testid="generate-design-overlay"
    >
      <div className="cc-design-gen-form">
        <div className="cc-design-zero-key-note" role="note" data-testid="design-zero-key-note">
          <Badge tone="accent">零 API Key</Badge>
          <span>
            直接复用宿主机已登录 <span translate="no">Codex</span> 订阅会话生成高保真视觉稿（
            <span translate="no">SharedReader</span> 租约，与源码写入并发不阻塞）。
          </span>
        </div>

        {submitError ? (
          <ErrorBanner
            stacked
            summary={codexUnavailable ? CODEX_UNAVAILABLE_FALLBACK_COPY : submitError.summary}
            hostLabel={submitError.hostId ?? hostAlias}
            harness={submitError.harness ?? 'codex'}
            recoveryLabel={codexUnavailable ? '上传参考设计稿' : submitError.recovery.label || '重试生成'}
            onRecover={() => {
              if (codexUnavailable) {
                setSubmitError(null);
                onClose();
                onSwitchToUploadReference();
              } else {
                void handleSubmit();
              }
            }}
            secondaryLabel={codexUnavailable && onOpenHostDoctor ? '打开环境体检' : undefined}
            onSecondary={
              codexUnavailable && onOpenHostDoctor
                ? () => {
                    onClose();
                    onOpenHostDoctor();
                  }
                : undefined
            }
            data-testid="generate-design-error-banner"
          />
        ) : null}

        <TextField
          label="界面布局与交互描述"
          multiline
          rows={4}
          autoFocusDesktop
          value={prompt}
          onChange={handlePromptChange}
          placeholder="例如：极简工业暗色双栏控制台，左侧 240px 导航、中间单列工程流、右侧卡片式设计稿对比栏，强调 1px 精致边框与表格数字对齐…"
          error={validationError ?? undefined}
          helperText="至少 4 个字符；支持中文输入法组合防误触，取消或失败后草稿完整保留。"
          disabled={isBusy}
          data-testid="generate-design-prompt-input"
        />

        {existingAssets.length > 0 ? (
          <div className="cc-design-ref-section" data-testid="generate-design-ref-picker">
            <div className="cc-design-ref-header">
              <span>参考设计稿（可选）</span>
              {referenceBlake3 ? (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => setReferenceBlake3(null)}
                  disabled={isBusy}
                  data-testid="generate-design-ref-clear"
                >
                  清除参考图
                </Button>
              ) : null}
            </div>
            <div className="cc-design-ref-grid" role="listbox" aria-label="选择参考设计稿">
              {existingAssets.slice(0, 6).map((item) => {
                const selected = referenceBlake3 === item.blake3Hex;
                const thumbUrl = resolvedUrls[item.blake3Hex];
                return (
                  <Button
                    key={item.blake3Hex}
                    variant={selected ? 'secondary' : 'ghost'}
                    size="sm"
                    role="option"
                    aria-selected={selected}
                    disabled={isBusy}
                    onClick={() =>
                      setReferenceBlake3((prev) =>
                        prev === item.blake3Hex ? null : item.blake3Hex,
                      )
                    }
                    data-testid={`generate-design-ref-opt-${shortBlake3(item.blake3Hex)}`}
                  >
                    <span className="cc-design-ref-option">
                      {thumbUrl ? (
                        <img
                          src={thumbUrl}
                          alt={`参考图 ${shortBlake3(item.blake3Hex)}`}
                          width={28}
                          height={20}
                          className="cc-design-ref-thumb"
                        />
                      ) : null}
                      <span translate="no">{shortBlake3(item.blake3Hex)}</span>
                      {selected ? <Badge tone="accent">已选</Badge> : null}
                    </span>
                  </Button>
                );
              })}
            </div>
          </div>
        ) : null}

        {phase === 'inline' || phase === 'slow' ? (
          <div
            className="cc-design-stage-row"
            role="status"
            aria-live="polite"
            data-testid="generate-design-stage-row"
          >
            <span className="cc-design-stage-copy">
              <span className="cc-design-stage-dot" aria-hidden="true" />
              <span>正在通过宿主机 Codex 订阅零 Key 生成设计稿…</span>
            </span>
            {phase === 'slow' ? (
              <div className="cc-design-stage-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleCancelAndRestore}
                  data-testid="generate-design-cancel-restore-btn"
                >
                  取消并恢复草稿
                </Button>
              </div>
            ) : null}
          </div>
        ) : null}

        <div className="cc-design-gen-footer">
          <Button
            variant="secondary"
            size="md"
            onClick={() => {
              if (overlayDismissRef.current) {
                overlayDismissRef.current();
              } else {
                onClose();
              }
            }}
            disabled={isBusy}
            data-testid="generate-design-close-btn"
          >
            取消
          </Button>
          <Button
            variant="primary"
            size="md"
            loading={isBusy}
            loadingDelayMs={150}
            loadingLabel="生成中…"
            disabled={Boolean(submitDisabledReason) || isBusy}
            disabledReason={submitDisabledReason}
            onClick={() => {
              void handleSubmit();
            }}
            data-testid="generate-design-confirm-btn"
          >
            确认生成设计稿
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
