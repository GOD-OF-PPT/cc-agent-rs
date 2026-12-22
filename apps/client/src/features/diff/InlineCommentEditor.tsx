import { useCallback, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import type { DiffSide } from '../../bridge/generated';
import { Badge, Button, ErrorBanner, Kbd, MiddleTruncate, TextField } from '../../design-system';

export interface InlineCommentEditorProps {
  relPath: string;
  lineNo: number;
  side: DiffSide;
  hostAlias: string;
  isMobile: boolean;
  isEditingExisting?: boolean;
  saving: boolean;
  errorMessage: string | null;
  value: string;
  onChange: (next: string) => void;
  onSave: () => Promise<void>;
  onCancel: () => void;
  onRetryClearError?: () => void;
}

/**
 * Controlled inline review comment editor used directly beneath a Desktop diff line or inside
 * a Mobile iOS PWA Bottom Sheet (`S-14` §三 & §四.1).
 *
 * Enforces:
 * - Zero raw HTML textarea or button tags (100% `<TextField>` & `<Button>` primitives).
 * - Dual Chinese IME composition guard on `Mod+Enter` and `Esc`.
 * - Empty body `disabledReason="请输入审阅意见内容"`.
 * - `isDirty` close guard on `Esc` / cancel so unsaved review notes are never lost accidentally.
 */
export function InlineCommentEditor({
  relPath,
  lineNo,
  side,
  hostAlias,
  isMobile,
  isEditingExisting = false,
  saving,
  errorMessage,
  value,
  onChange,
  onSave,
  onCancel,
  onRetryClearError,
}: InlineCommentEditorProps) {
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const isComposingRef = useRef(false);

  const trimmed = value.trim();
  const isDirty = trimmed.length > 0;
  const saveDisabledReason = trimmed.length === 0 ? '请输入审阅意见内容' : undefined;

  const requestClose = useCallback(() => {
    if (isDirty) {
      setConfirmDiscard(true);
      return;
    }
    onCancel();
  }, [isDirty, onCancel]);

  const handleKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      const native = event.nativeEvent as globalThis.KeyboardEvent & { keyCode?: number };
      if (isComposingRef.current || native.isComposing || native.keyCode === 229) return;

      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        requestClose();
        return;
      }

      if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        event.stopPropagation();
        if (trimmed.length > 0 && !saving) {
          void onSave();
        }
      }
    },
    [onSave, requestClose, saving, trimmed.length],
  );

  return (
    <div
      className="cc-diff-comment-editor"
      onCompositionStart={() => {
        isComposingRef.current = true;
      }}
      onCompositionEnd={() => {
        isComposingRef.current = false;
      }}
      data-testid={`diff-comment-editor-${lineNo}-${side}`}
    >
      <div className="cc-diff-comment-editor-head">
        <span className="cc-diff-comment-anchor" translate="no">
          <MiddleTruncate text={`${relPath}:${lineNo}`} />
        </span>
        <Badge tone="neutral">{side === 'old' ? '旧行' : '新行'}</Badge>
      </div>

      {errorMessage ? (
        <ErrorBanner
          summary={errorMessage}
          hostLabel={hostAlias}
          recoveryLabel="知道了"
          onRecover={() => onRetryClearError?.()}
          data-testid="diff-comment-editor-error"
        />
      ) : null}

      <TextField
        label="行内审阅批注"
        placeholder="描述期望的修改方式、边界情况或测试补充…"
        value={value}
        onChange={(next) => {
          setConfirmDiscard(false);
          onChange(next);
        }}
        multiline
        rows={isMobile ? 4 : 3}
        autoFocusDesktop={!isMobile}
        onKeyDown={handleKeyDown}
        helperText={
          isMobile
            ? '保存后自动持久化至本地草稿箱，支持稍后一键打包发给执行器返工。'
            : '按 Esc 收起（有内容时二次确认），或使用快捷键保存批注。'
        }
        data-testid="diff-comment-textarea"
      />

      {confirmDiscard ? (
        <div
          className="cc-diff-comment-discard-bar"
          role="alert"
          data-testid="diff-comment-discard-confirm"
        >
          <span>当前批注尚未保存，确认放弃？</span>
          <div className="cc-diff-comment-discard-actions">
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setConfirmDiscard(false)}
              data-testid="diff-comment-keep-editing-btn"
            >
              继续编辑
            </Button>
            <Button
              variant="danger"
              size="sm"
              onClick={() => {
                setConfirmDiscard(false);
                onCancel();
              }}
              data-testid="diff-comment-confirm-discard-btn"
            >
              放弃批注
            </Button>
          </div>
        </div>
      ) : null}

      <div className="cc-diff-comment-editor-actions">
        <Button
          variant="ghost"
          size={isMobile ? 'md' : 'sm'}
          disabled={saving}
          onClick={requestClose}
          data-testid="diff-comment-cancel-btn"
        >
          取消
        </Button>
        <Button
          variant="primary"
          size={isMobile ? 'md' : 'sm'}
          loading={saving}
          loadingDelayMs={150}
          loadingLabel="正在保存批注…"
          disabled={saving || trimmed.length === 0}
          disabledReason={saveDisabledReason}
          onClick={() => {
            void onSave();
          }}
          data-testid="diff-comment-save-btn"
        >
          <span className="cc-diff-save-btn-inner">
            <span>{isEditingExisting ? '保存修改' : '保存批注'}</span>
            {!isMobile ? (
              <span className="cc-diff-kbd-desktop">
                <Kbd keys={['Mod', 'Enter']} />
              </span>
            ) : null}
          </span>
        </Button>
      </div>
    </div>
  );
}
