import {
  useEffect,
  useId,
  useRef,
  useState,
  type ChangeEvent as ReactChangeEvent,
  type ClipboardEvent as ReactClipboardEvent,
  type DragEvent as ReactDragEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from 'react';
import { Button } from './Button';
import { Kbd } from './Kbd';

export type ComposerSubmissionPhase = 'idle' | 'silent_lock' | 'phase_progress' | 'stalled_escape';

export interface ComposerInputProps {
  value: string;
  onChange: (next: string) => void;
  onSubmit: (text: string) => void;
  mode: 'idle' | 'running';
  /** Optional override for the idle primary submit button label (defaults to `'发送'`). */
  idleSubmitLabel?: string;
  submissionPhase?: ComposerSubmissionPhase;
  phaseText?: string;
  onQueueOffline?: () => void;
  onCancelRestore?: () => void;
  onInterrupt?: () => void;
  interrupting?: boolean;
  emptyDisabledReason?: string;
  submitDisabledReason?: string;
  draftScopeKey?: string;
  validationError?: string;
  placeholder: string;
  onPasteFiles?: (files: File[]) => void;
  /** Enables left-side image attach trigger (`aria-label="添加截图或图片"`) + drag-and-drop (`S-12`). */
  onPickImages?: (files: File[]) => void;
  attachDisabledReason?: string;
  /** Allows submitting when ready `@` mentions or uploaded images exist even if prompt text is empty. */
  canSubmitEmptyText?: boolean;
  /** Anchored `@`/`/` completion popover rendered above `.cc-composer` (`z-index: var(--z-popover)`). */
  overlaySlot?: ReactNode;
  /** Compact `@` mention & image attachment chips rendered above `<textarea>`. */
  topSlot?: ReactNode;
  /** Compact context metadata pills rendered inside the bottom-left composer footer. */
  metaSlot?: ReactNode;
  /** Called strictly AFTER the Dual Chinese IME Guard passes; return `true` when menu consumed key. */
  onMenuKeyDown?: (event: ReactKeyboardEvent<HTMLTextAreaElement>) => boolean;
  onCaretOrTextChange?: (text: string, caret: number, composing: boolean) => void;
  onCompositionChange?: (composing: boolean) => void;
  autoFocusDesktop?: boolean;
  textareaRef?: React.RefObject<HTMLTextAreaElement | null>;
  fileInputRef?: React.RefObject<HTMLInputElement | null>;
  'data-testid'?: string;
}

function isCoarseOrMobile(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return (
    window.matchMedia('(max-width: 767px)').matches ||
    window.matchMedia('(pointer: coarse)').matches
  );
}

export function ComposerInput({
  value,
  onChange,
  onSubmit,
  mode,
  idleSubmitLabel = '发送',
  submissionPhase = 'idle',
  phaseText,
  onQueueOffline,
  onCancelRestore,
  onInterrupt,
  interrupting = false,
  emptyDisabledReason,
  submitDisabledReason,
  draftScopeKey,
  validationError,
  placeholder,
  onPasteFiles,
  onPickImages,
  attachDisabledReason,
  canSubmitEmptyText = false,
  overlaySlot,
  topSlot,
  metaSlot,
  onMenuKeyDown,
  onCaretOrTextChange,
  onCompositionChange,
  autoFocusDesktop = false,
  textareaRef: externalTextareaRef,
  fileInputRef: externalFileInputRef,
  'data-testid': testId,
}: ComposerInputProps) {
  const isComposingRef = useRef(false);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const validationId = useId();
  const [vvBottomInset, setVvBottomInset] = useState(0);
  const [dragActive, setDragActive] = useState(false);

  const assignTextareaRef = (node: HTMLTextAreaElement | null) => {
    textareaRef.current = node;
    if (externalTextareaRef) {
      externalTextareaRef.current = node;
    }
  };

  const assignFileInputRef = (node: HTMLInputElement | null) => {
    fileInputRef.current = node;
    if (externalFileInputRef) {
      externalFileInputRef.current = node;
    }
  };

  // Desktop-only explicit focus; strictly banned on mobile/coarse (CS-06)
  useEffect(() => {
    if (!autoFocusDesktop || isCoarseOrMobile()) return;
    textareaRef.current?.focus();
  }, [autoFocusDesktop]);

  // Smooth content-driven auto-grow (`52px`..`220px`) eliminating clunky Win32 textarea resize corners
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    if (!value) {
      el.style.height = '';
      return;
    }
    el.style.height = 'auto';
    const measured = el.scrollHeight;
    if (measured > 0) {
      el.style.height = `${Math.min(Math.max(measured, 52), 220)}px`;
    } else {
      el.style.height = '';
    }
  }, [value]);

  // iOS virtual keyboard visualViewport tracking (CS-06 / ui-design-spec §6.2)
  useEffect(() => {
    const vv = typeof window !== 'undefined' ? window.visualViewport : null;
    if (!vv) return;
    const syncInset = () => {
      const occluded = Math.max(0, Math.round(window.innerHeight - vv.height - vv.offsetTop));
      setVvBottomInset(occluded);
    };
    vv.addEventListener('resize', syncInset);
    vv.addEventListener('scroll', syncInset);
    return () => {
      vv.removeEventListener('resize', syncInset);
      vv.removeEventListener('scroll', syncInset);
    };
  }, []);

  const isSubmitting = submissionPhase !== 'idle';
  const hasPayload = value.trim().length > 0 || canSubmitEmptyText;
  const canSubmit = hasPayload && !validationError && !submitDisabledReason && !isSubmitting;

  const triggerSubmit = () => {
    if (!canSubmit) return;
    // Controlled zero-loss contract (Q2/Q4): never clear `value` internally before caller accepts!
    onSubmit(value);
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    // Dual Chinese IME composition guard (CS-05 / S-12): never trigger menu navigation or submit during composition
    const nativeComposing = event.nativeEvent.isComposing;
    const imeKeyCode = event.keyCode === 229;
    if (isComposingRef.current || nativeComposing || imeKeyCode) {
      return;
    }

    if (onMenuKeyDown && onMenuKeyDown(event)) {
      return;
    }

    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      triggerSubmit();
    }
  };

  const forwardFiles = (files: File[]) => {
    if (files.length === 0) return;
    if (onPickImages) {
      onPickImages(files);
    } else if (onPasteFiles) {
      onPasteFiles(files);
    }
  };

  const handlePaste = (event: ReactClipboardEvent<HTMLTextAreaElement>) => {
    // Never preventDefault on text paste (CS-05)
    if ((!onPasteFiles && !onPickImages) || !event.clipboardData) return;
    const files: File[] = [];
    for (const item of Array.from(event.clipboardData.items)) {
      if (item.kind === 'file') {
        const file = item.getAsFile();
        if (file) files.push(file);
      }
    }
    if (files.length > 0) {
      forwardFiles(files);
    }
  };

  const handleFileInputChange = (event: ReactChangeEvent<HTMLInputElement>) => {
    const files = event.target.files ? Array.from(event.target.files) : [];
    event.target.value = '';
    if (files.length > 0) {
      forwardFiles(files);
    }
  };

  const handleDragOver = (event: ReactDragEvent<HTMLDivElement>) => {
    if (!onPickImages) return;
    if (event.dataTransfer?.types?.includes('Files')) {
      event.preventDefault();
      setDragActive(true);
    }
  };

  const handleDragLeave = (event: ReactDragEvent<HTMLDivElement>) => {
    if (!onPickImages) return;
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
      setDragActive(false);
    }
  };

  const handleDrop = (event: ReactDragEvent<HTMLDivElement>) => {
    if (!onPickImages) return;
    event.preventDefault();
    setDragActive(false);
    const files = event.dataTransfer?.files ? Array.from(event.dataTransfer.files) : [];
    if (files.length > 0) {
      forwardFiles(files);
    }
  };

  const primaryLabel = mode === 'running' ? '插入引导' : idleSubmitLabel;

  return (
    <div
      className={`cc-composer${validationError ? ' cc-composer--invalid' : ''}${dragActive ? ' cc-composer--drag-over' : ''}`}
      style={vvBottomInset > 0 ? { marginBottom: `${vvBottomInset}px` } : undefined}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      data-testid={testId}
      data-draft-scope={draftScopeKey}
      data-submission-phase={submissionPhase}
    >
      {overlaySlot ? <div className="cc-composer-overlay-anchor">{overlaySlot}</div> : null}

      {topSlot ? <div className="cc-composer-top-slot">{topSlot}</div> : null}

      {onPickImages ? (
        <input
          ref={assignFileInputRef}
          type="file"
          accept="image/png,image/jpeg,image/webp"
          multiple
          tabIndex={-1}
          aria-hidden="true"
          className="cc-composer-file-input"
          data-testid="composer-file-input"
          onChange={handleFileInputChange}
        />
      ) : null}

      <textarea
        ref={assignTextareaRef}
        className="cc-composer-textarea"
        value={value}
        placeholder={placeholder}
        autoComplete="off"
        spellCheck={false}
        aria-label={placeholder}
        aria-invalid={Boolean(validationError) || undefined}
        aria-describedby={validationError ? validationId : undefined}
        data-testid={testId ? `${testId}-textarea` : 'composer-textarea'}
        onChange={(e) => {
          const nextVal = e.target.value;
          const caret = e.target.selectionStart ?? nextVal.length;
          onChange(nextVal);
          onCaretOrTextChange?.(nextVal, caret, isComposingRef.current);
        }}
        onSelect={(e) => {
          const target = e.currentTarget;
          onCaretOrTextChange?.(
            target.value,
            target.selectionStart ?? target.value.length,
            isComposingRef.current,
          );
        }}
        onCompositionStart={() => {
          isComposingRef.current = true;
          onCompositionChange?.(true);
        }}
        onCompositionEnd={(e) => {
          isComposingRef.current = false;
          onCompositionChange?.(false);
          const target = e.currentTarget;
          onCaretOrTextChange?.(target.value, target.selectionStart ?? target.value.length, false);
        }}
        onKeyDown={handleKeyDown}
        onPaste={handlePaste}
      />

      {validationError ? (
        <div id={validationId} className="cc-composer-validation" role="alert">
          {validationError}
        </div>
      ) : null}

      {submissionPhase === 'stalled_escape' ? (
        <div
          className="cc-composer-escape"
          role="status"
          data-testid={testId ? `${testId}-escape` : 'composer-escape'}
        >
          <span>{phaseText ?? '等待宿主机响应已超过 5s，可转入离线信箱或无损恢复草稿'}</span>
          <div className="cc-composer-escape-actions">
            {onQueueOffline ? (
              <Button
                variant="secondary"
                size="sm"
                data-testid="composer-queue-offline"
                onClick={onQueueOffline}
              >
                转入离线密文信箱排队
              </Button>
            ) : null}
            {onCancelRestore ? (
              <Button
                variant="ghost"
                size="sm"
                data-testid="composer-cancel-restore"
                onClick={onCancelRestore}
              >
                取消并恢复草稿
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}

      <div className="cc-composer-footer">
        <div className="cc-composer-meta">
          {onPickImages ? (
            <Button
              variant="ghost"
              size="sm"
              className="cc-composer-attach-btn"
              aria-label="添加截图或图片"
              disabled={Boolean(attachDisabledReason)}
              disabledReason={attachDisabledReason}
              data-testid="composer-attach-image-btn"
              onClick={() => {
                fileInputRef.current?.click();
              }}
            >
              <svg
                width="16"
                height="16"
                viewBox="0 0 16 16"
                fill="none"
                aria-hidden="true"
              >
                <rect
                  x="1.75"
                  y="2.75"
                  width="12.5"
                  height="10.5"
                  rx="1.75"
                  stroke="currentColor"
                  strokeWidth="1.25"
                />
                <circle cx="5.5" cy="6.25" r="1.15" fill="currentColor" />
                <path
                  d="M2.5 11.5L6.25 8L9 10.5L11 8.75L13.5 11.5"
                  stroke="currentColor"
                  strokeWidth="1.25"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
              </svg>
              <span>图片</span>
            </Button>
          ) : null}
          {metaSlot}
          {(submissionPhase === 'phase_progress' || submissionPhase === 'idle') && phaseText ? (
            <span role="status" data-testid="composer-phase-status">
              {phaseText}
            </span>
          ) : null}
        </div>

        <div className="cc-composer-actions">
          {mode === 'running' && onInterrupt ? (
            <Button
              variant="danger"
              size="sm"
              loading={interrupting}
              loadingDelayMs={150}
              loadingLabel="正在中断…"
              data-testid={testId ? `${testId}-interrupt` : 'composer-interrupt'}
              onClick={onInterrupt}
            >
              {interrupting ? '正在中断…' : '中断'}
            </Button>
          ) : null}

          <Button
            variant="primary"
            size="sm"
            loading={submissionPhase === 'silent_lock' || submissionPhase === 'phase_progress'}
            loadingDelayMs={submissionPhase === 'phase_progress' ? 0 : 150}
            loadingLabel={phaseText ?? '正在投递…'}
            disabled={
              !canSubmit &&
              submissionPhase !== 'silent_lock' &&
              submissionPhase !== 'phase_progress'
            }
            disabledReason={
              submissionPhase === 'stalled_escape'
                ? (phaseText ?? '响应较慢（已等待 5s）')
                : submitDisabledReason
                  ? submitDisabledReason
                  : emptyDisabledReason !== undefined
                    ? !isSubmitting && !validationError && !hasPayload
                      ? emptyDisabledReason
                      : ''
                    : undefined
            }
            data-testid={testId ? `${testId}-submit` : 'composer-submit'}
            onClick={triggerSubmit}
          >
            <span>{primaryLabel}</span>
            {!isSubmitting ? <Kbd keys={['Enter']} /> : null}
          </Button>
        </div>
      </div>
    </div>
  );
}
