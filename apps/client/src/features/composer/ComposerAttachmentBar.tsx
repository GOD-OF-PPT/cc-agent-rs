import type { ContextMention } from '../../bridge/generated';
import { Badge, Button, MiddleTruncate } from '../../design-system';
import {
  MAX_IMAGE_ATTACHMENTS,
  MAX_MENTIONS,
  type DraftImageAttachment,
} from './composerTypes';
import { formatMentionRangeLabel, mentionIdentityKey } from './parseComposerTrigger';

export interface ComposerAttachmentBarProps {
  mentions: ContextMention[];
  attachments: DraftImageAttachment[];
  onRemoveMention: (index: number) => void;
  onRemoveAttachment: (id: string) => void;
  onRetryAttachment: (id: string) => void;
  onPreviewAttachment: (att: DraftImageAttachment) => void;
}

/**
 * Compact `@file`/`@dir` chips & `36×36px` chunked image attachment chips above Composer textarea
 * (`S-12` §13, §15, §二 States 2/3/6, `CS-04` primitives-only).
 */
export function ComposerAttachmentBar({
  mentions,
  attachments,
  onRemoveMention,
  onRemoveAttachment,
  onRetryAttachment,
  onPreviewAttachment,
}: ComposerAttachmentBarProps) {
  if (mentions.length === 0 && attachments.length === 0) {
    return null;
  }

  return (
    <div className="cc-attachment-bar" data-testid="composer-attachment-bar">
      <div className="cc-attachment-summary-row">
        {mentions.length > 0 ? (
          <span className="cc-attachment-counter" data-testid="composer-mention-counter">
            {`引用 ${mentions.length}/${MAX_MENTIONS}`}
          </span>
        ) : null}
        {attachments.length > 0 ? (
          <span className="cc-attachment-counter" data-testid="composer-image-counter">
            {`附件 ${attachments.length}/${MAX_IMAGE_ATTACHMENTS}`}
          </span>
        ) : null}
      </div>

      <div className="cc-attachment-chip-list">
        {mentions.map((mention, idx) => {
          const rangeLabel = formatMentionRangeLabel(mention);
          return (
            <div
              key={mentionIdentityKey(mention)}
              className="cc-mention-chip"
              data-testid="composer-mention-chip"
            >
              <Badge tone={mention.isDir ? 'accent' : 'neutral'}>
                {mention.isDir ? '目录' : '文件'}
              </Badge>
              <span className="cc-mention-chip-at" aria-hidden="true">
                @
              </span>
              <span className="cc-mention-chip-path">
                <MiddleTruncate text={mention.relPath} />
              </span>
              {rangeLabel ? (
                <span className="cc-mention-chip-range" translate="no">
                  {rangeLabel}
                </span>
              ) : null}
              <Button
                variant="ghost"
                size="sm"
                className="cc-chip-remove-btn"
                aria-label={`移除引用 ${mention.relPath}`}
                data-testid="composer-mention-remove-btn"
                onClick={() => onRemoveMention(idx)}
              >
                ×
              </Button>
            </div>
          );
        })}

        {attachments.map((att) => {
          const isUploading = att.status === 'uploading';
          const isError = att.status === 'error';
          const pct = Math.max(0, Math.min(100, Math.round(att.progressPct)));
          const ringRadius = 11;
          const ringCircumference = 2 * Math.PI * ringRadius;
          const dashOffset = ringCircumference * (1 - pct / 100);

          return (
            <div
              key={att.id}
              className={`cc-image-chip${isError ? ' cc-image-chip--error' : ''}`}
              data-testid="composer-image-chip"
              data-upload-status={att.status}
              data-upload-pct={pct}
            >
              <Button
                variant="ghost"
                size="sm"
                className="cc-image-chip-thumb-btn"
                disabled={att.status !== 'ready'}
                aria-label={`预览图片 ${att.name}`}
                data-testid="composer-image-preview-btn"
                onClick={() => onPreviewAttachment(att)}
              >
                <span className="cc-image-chip-thumb-wrap">
                  {att.previewUrl ? (
                    <img
                      src={att.previewUrl}
                      alt={att.name}
                      className="cc-image-chip-thumb"
                    />
                  ) : (
                    <span className="cc-image-chip-placeholder" aria-hidden="true">
                      IMG
                    </span>
                  )}
                  {isUploading ? (
                    <span className="cc-image-chip-ring" aria-hidden="true">
                      <svg width="28" height="28" viewBox="0 0 28 28">
                        <circle
                          cx="14"
                          cy="14"
                          r={ringRadius}
                          fill="none"
                          stroke="currentColor"
                          strokeOpacity="0.25"
                          strokeWidth="2.5"
                        />
                        <circle
                          cx="14"
                          cy="14"
                          r={ringRadius}
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="2.5"
                          strokeDasharray={ringCircumference}
                          strokeDashoffset={dashOffset}
                          strokeLinecap="round"
                          transform="rotate(-90 14 14)"
                        />
                      </svg>
                    </span>
                  ) : null}
                </span>
              </Button>

              <div className="cc-image-chip-info">
                <span className="cc-image-chip-name">
                  <MiddleTruncate text={att.name} />
                </span>
                {isUploading ? (
                  <span
                    className="cc-image-chip-status"
                    data-testid="composer-image-progress"
                  >
                    {`上传中 ${pct}%…`}
                  </span>
                ) : isError ? (
                  <div className="cc-image-chip-error-row">
                    <span className="cc-image-chip-status cc-image-chip-status--error">
                      {att.errorMessage ?? '图片上传中断'}
                    </span>
                    <Button
                      variant="secondary"
                      size="sm"
                      className="cc-image-chip-retry-btn"
                      data-testid="composer-image-retry-btn"
                      onClick={() => onRetryAttachment(att.id)}
                    >
                      重试上传
                    </Button>
                  </div>
                ) : (
                  <span className="cc-image-chip-status">
                    {`${Math.max(1, Math.round(att.byteLen / 1024))} KiB`}
                  </span>
                )}
              </div>

              <Button
                variant="ghost"
                size="sm"
                className="cc-chip-remove-btn"
                aria-label={`移除图片 ${att.name}`}
                data-testid="composer-image-remove-btn"
                onClick={() => onRemoveAttachment(att.id)}
              >
                ×
              </Button>
            </div>
          );
        })}
      </div>
    </div>
  );
}
