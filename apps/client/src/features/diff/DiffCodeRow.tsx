import { memo, type ReactNode } from 'react';
import type { DiffCommentItem, DiffSide } from '../../bridge/generated';
import { Badge, Button, IconButton } from '../../design-system';
import {
  resolveCommentAnchorForRow,
  syntaxTokenClassName,
  type DiffViewportRowModel,
} from './diffStorage';
import { InlineCommentEditor } from './InlineCommentEditor';

export interface DiffCodeRowProps {
  row: DiffViewportRowModel;
  relPath: string;
  hostAlias: string;
  isMobile: boolean;
  comments: readonly DiffCommentItem[];
  editingTarget: { relPath: string; lineNo: number; side: DiffSide } | null;
  editingCommentId: string | null;
  draftBody: string;
  savingComment: boolean;
  deletingCommentIds: ReadonlySet<string>;
  commentError: string | null;
  onStartComment: (lineNo: number, side: DiffSide) => void;
  onEditComment: (comment: DiffCommentItem) => void;
  onDraftBodyChange: (next: string) => void;
  onSaveComment: () => Promise<void>;
  onCancelComment: () => void;
  onClearCommentError: () => void;
  onDeleteComment: (commentId: string) => Promise<void>;
}

/**
 * Single virtualized unified-diff code line row with dual `tabular-nums` line numbers,
 * semantic `--syn-*` syntax highlight spans, `+` comment anchor, and attached inline comments.
 */
export const DiffCodeRow = memo(function DiffCodeRow({
  row,
  relPath,
  hostAlias,
  isMobile,
  comments,
  editingTarget,
  editingCommentId,
  draftBody,
  savingComment,
  deletingCommentIds,
  commentError,
  onStartComment,
  onEditComment,
  onDraftBodyChange,
  onSaveComment,
  onCancelComment,
  onClearCommentError,
  onDeleteComment,
}: DiffCodeRowProps) {
  const anchor = resolveCommentAnchorForRow(row);
  const isEditingHere =
    !isMobile &&
    anchor !== null &&
    editingTarget !== null &&
    editingTarget.relPath === relPath &&
    editingTarget.lineNo === anchor.lineNo &&
    editingTarget.side === anchor.side;

  const marker =
    row.kind === 'add' ? '+' : row.kind === 'del' ? '-' : row.kind === 'hunk' ? '' : ' ';

  const codeSpansNode = (
    <span className="cc-diff-code-text" translate="no">
      {row.loaded ? (
        row.spans.length > 0 ? (
          (() => {
            const parts: ReactNode[] = [];
            let curCls = '';
            let curText = '';
            let runIdx = 0;
            const flush = () => {
              if (!curText) return;
              if (curCls) {
                parts.push(
                  <span key={runIdx} className={curCls}>
                    {curText}
                  </span>,
                );
              } else {
                parts.push(curText);
              }
              runIdx += 1;
              curText = '';
            };
            for (let i = 0; i < row.spans.length; i += 1) {
              const span = row.spans[i]!;
              const cls = syntaxTokenClassName(span.token) ?? '';
              if (cls === curCls) {
                curText += span.text;
              } else {
                flush();
                curCls = cls;
                curText = span.text;
              }
            }
            flush();
            return parts.length === 1 ? parts[0] : parts;
          })()
        ) : (
          '\u00A0'
        )
      ) : (
        <span className="cc-diff-code-placeholder">正在加载差异区段…</span>
      )}
    </span>
  );

  return (
    <div
      className={`cc-diff-row-group cc-diff-row-group--${row.kind}`}
      data-testid={`diff-row-${row.index}`}
      data-diff-line-kind={row.kind}
      data-diff-old-line={row.oldLineNo ?? ''}
      data-diff-new-line={row.newLineNo ?? ''}
    >
      {isMobile && anchor !== null ? (
        <Button
          variant="ghost"
          size="sm"
          className={`cc-diff-line-mobile-btn cc-diff-line--${row.kind}`}
          onClick={() => onStartComment(anchor.lineNo, anchor.side)}
          data-testid={`diff-mobile-line-btn-${anchor.lineNo}-${anchor.side}`}
        >
          <span className="cc-diff-gutter cc-diff-gutter--old" aria-hidden="true">
            {row.oldLineNo ?? ''}
          </span>
          <span className="cc-diff-gutter cc-diff-gutter--new" aria-hidden="true">
            {row.newLineNo ?? ''}
          </span>
          <span className="cc-diff-marker" aria-hidden="true">
            {marker}
          </span>
          {codeSpansNode}
        </Button>
      ) : (
        <div className={`cc-diff-line cc-diff-line--${row.kind}`}>
          <span className="cc-diff-gutter cc-diff-gutter--old" aria-hidden="true">
            {row.oldLineNo ?? ''}
          </span>
          <span className="cc-diff-gutter cc-diff-gutter--new" aria-hidden="true">
            {row.newLineNo ?? ''}
          </span>
          <span className="cc-diff-add-slot">
            {anchor !== null ? (
              <span className="cc-diff-add-comment-btn">
                <IconButton
                  disableTooltip
                  ariaLabel={`在第 ${anchor.lineNo} 行添加审阅批注`}
                  onClick={() => onStartComment(anchor.lineNo, anchor.side)}
                  data-testid={`diff-add-comment-btn-${anchor.lineNo}-${anchor.side}`}
                >
                  <span aria-hidden="true">+</span>
                </IconButton>
              </span>
            ) : null}
          </span>
          <span className="cc-diff-marker" aria-hidden="true">
            {marker}
          </span>
          {codeSpansNode}
        </div>
      )}

      {comments.length > 0 ? (
        <div className="cc-diff-inline-comments">
          {comments.map((comment) => {
            const isDraft = comment.status === 'draft';
            const isDeleting = deletingCommentIds.has(comment.commentId);
            return (
              <div
                key={comment.commentId}
                className={`cc-diff-comment-card${isDraft ? '' : ' cc-diff-comment-card--submitted'}`}
                data-testid={`diff-comment-card-${comment.commentId}`}
                data-comment-status={comment.status}
              >
                <div className="cc-diff-comment-card-head">
                  <div className="cc-diff-comment-card-meta">
                    <span className="cc-diff-comment-anchor" translate="no">
                      {`L${comment.lineNo}`}
                    </span>
                    <Badge tone={isDraft ? 'warning' : 'neutral'}>
                      {isDraft ? '待发草稿' : '已提交'}
                    </Badge>
                  </div>
                  {isDraft ? (
                    <div className="cc-diff-comment-card-actions">
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={isDeleting || savingComment}
                        onClick={() => onEditComment(comment)}
                        data-testid={`diff-comment-edit-btn-${comment.commentId}`}
                      >
                        编辑
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        loading={isDeleting}
                        loadingDelayMs={150}
                        loadingLabel="删除中…"
                        disabled={isDeleting}
                        onClick={() => {
                          void onDeleteComment(comment.commentId);
                        }}
                        data-testid={`diff-comment-delete-btn-${comment.commentId}`}
                      >
                        删除
                      </Button>
                    </div>
                  ) : null}
                </div>
                <p className="cc-diff-comment-body">{comment.body}</p>
              </div>
            );
          })}
        </div>
      ) : null}

      {isEditingHere && anchor !== null ? (
        <InlineCommentEditor
          relPath={relPath}
          lineNo={anchor.lineNo}
          side={anchor.side}
          hostAlias={hostAlias}
          isMobile={false}
          isEditingExisting={editingCommentId !== null}
          saving={savingComment}
          errorMessage={commentError}
          value={draftBody}
          onChange={onDraftBodyChange}
          onSave={onSaveComment}
          onCancel={onCancelComment}
          onRetryClearError={onClearCommentError}
        />
      ) : null}
    </div>
  );
});
