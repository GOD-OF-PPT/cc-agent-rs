import { useEffect, useId } from 'react';
import type { WorkspaceFileMatch } from '../../bridge/generated';
import {
  Badge,
  Button,
  MiddleTruncate,
  Skeleton,
  useOptionalOverlayStack,
} from '../../design-system';

export interface ContextMentionPopoverProps {
  open: boolean;
  loading: boolean;
  isOffline: boolean;
  items: WorkspaceFileMatch[];
  activeIndex: number;
  lineRangeSuffix: string | null;
  onSelect: (match: WorkspaceFileMatch) => void;
  onClose: () => void;
}

/**
 * Anchored `@file`/`@dir` fuzzy completion popover (`S-12` §13, §二 States 1/2/3/5, §4.1).
 * Registers with `OverlayStackProvider` at `altitude: 'popover'` so `Esc` closes ONLY the menu.
 */
export function ContextMentionPopover({
  open,
  loading,
  isOffline,
  items,
  activeIndex,
  lineRangeSuffix,
  onSelect,
  onClose,
}: ContextMentionPopoverProps) {
  const stackId = useId();
  const overlayStack = useOptionalOverlayStack();

  useEffect(() => {
    if (!open || !overlayStack) return;
    overlayStack.push(stackId, onClose, 'popover');
    return () => {
      overlayStack.remove(stackId);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, overlayStack, stackId]);

  useEffect(() => {
    if (!open || !overlayStack) return;
    overlayStack.update(stackId, onClose, 'popover');
  }, [open, overlayStack, stackId, onClose]);

  if (!open) return null;

  return (
    <div
      className="cc-composer-popover"
      role="listbox"
      aria-label="工作区文件与目录引用补全"
      data-testid="mention-popover"
    >
      <div className="cc-composer-popover-head">
        <span className="cc-composer-popover-title">引用工作区文件或目录（支持 :L10-L40）</span>
        <div className="cc-composer-popover-meta">
          {lineRangeSuffix ? (
            <Badge tone="accent" numeric>
              <span translate="no">{lineRangeSuffix}</span>
            </Badge>
          ) : null}
          {isOffline ? <Badge tone="warning">离线缓存列表</Badge> : null}
        </div>
      </div>

      {loading ? (
        <div className="cc-composer-popover-loading" data-testid="mention-popover-loading">
          <Skeleton rows={2} rowHeight={28} label="正在扫描工作区文件…" />
        </div>
      ) : items.length === 0 ? (
        <div className="cc-composer-popover-empty" role="status" data-testid="mention-popover-empty">
          未找到匹配的工作区文件
        </div>
      ) : (
        <div className="cc-composer-popover-list">
          {items.slice(0, 8).map((item, idx) => {
            const selected = idx === activeIndex;
            return (
              <Button
                key={`${item.isDir ? 'dir' : 'file'}:${item.relPath}`}
                variant="ghost"
                size="sm"
                role="option"
                aria-selected={selected}
                className={`cc-composer-popover-option${selected ? ' cc-composer-popover-option--active' : ''}`}
                data-testid="mention-popover-option"
                onClick={() => onSelect(item)}
              >
                <Badge tone={item.isDir ? 'accent' : 'neutral'}>
                  {item.isDir ? '目录' : '文件'}
                </Badge>
                <span className="cc-composer-popover-path">
                  <MiddleTruncate text={item.relPath} />
                </span>
                {lineRangeSuffix && !item.isDir ? (
                  <span className="cc-composer-popover-range" translate="no">
                    {lineRangeSuffix}
                  </span>
                ) : null}
              </Button>
            );
          })}
        </div>
      )}
    </div>
  );
}
