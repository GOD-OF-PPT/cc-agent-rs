import { useEffect, useId } from 'react';
import type { SlashCommandItem } from '../../bridge/generated';
import { Badge, Button, useOptionalOverlayStack } from '../../design-system';

export interface SlashCommandPopoverProps {
  open: boolean;
  items: SlashCommandItem[];
  activeIndex: number;
  activeHarnessLabel: string;
  onSelect: (item: SlashCommandItem) => void;
  onClose: () => void;
}

/**
 * Strictly two-group scoped `/` slash command menu (`S-12` §14, §17, `FD-2` §2.4 & `CS-02`):
 * - Group 1 (`scope === 'builtin'`): ONLY closed-loop built-ins (`/doctor`, `/new`).
 * - Group 2 (`scope === 'skill' | 'harness'`): `.agents/skills` + active-Harness-only commands.
 */
export function SlashCommandPopover({
  open,
  items,
  activeIndex,
  activeHarnessLabel,
  onSelect,
  onClose,
}: SlashCommandPopoverProps) {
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

  const builtinItems = items.filter((item) => item.scope === 'builtin');
  const skillAndHarnessItems = items.filter((item) => item.scope !== 'builtin');

  const orderedItems = [...builtinItems, ...skillAndHarnessItems];
  const indexOfItem = (target: SlashCommandItem): number =>
    orderedItems.findIndex((candidate) => candidate.name === target.name);

  return (
    <div
      className="cc-composer-popover"
      role="listbox"
      aria-label="斜杠命令菜单"
      data-testid="slash-popover"
    >
      <div className="cc-composer-popover-head">
        <span className="cc-composer-popover-title">斜杠命令与技能</span>
        <Badge tone="neutral">
          <span translate="no">{activeHarnessLabel}</span>
        </Badge>
      </div>

      {orderedItems.length === 0 ? (
        <div className="cc-composer-popover-empty" role="status" data-testid="slash-popover-empty">
          没有匹配的斜杠命令
        </div>
      ) : (
        <div className="cc-composer-popover-list">
          {builtinItems.length > 0 ? (
            <div className="cc-slash-group" data-testid="slash-group-builtin">
              <div className="cc-slash-group-label">平台内置指令</div>
              {builtinItems.map((item) => {
                const idx = indexOfItem(item);
                const selected = idx === activeIndex;
                return (
                  <Button
                    key={item.name}
                    variant="ghost"
                    size="sm"
                    role="option"
                    aria-selected={selected}
                    className={`cc-composer-popover-option${selected ? ' cc-composer-popover-option--active' : ''}`}
                    data-testid={`slash-option-${item.name.replace(/^\//, '')}`}
                    onClick={() => onSelect(item)}
                  >
                    <span className="cc-slash-option-name" translate="no">
                      {item.name}
                    </span>
                    <span className="cc-slash-option-desc">{item.description}</span>
                    <Badge tone="neutral">内置</Badge>
                  </Button>
                );
              })}
            </div>
          ) : null}

          {skillAndHarnessItems.length > 0 ? (
            <div className="cc-slash-group" data-testid="slash-group-scoped">
              <div className="cc-slash-group-label">仓库与当前执行器技能</div>
              {skillAndHarnessItems.map((item) => {
                const idx = indexOfItem(item);
                const selected = idx === activeIndex;
                return (
                  <Button
                    key={item.name}
                    variant="ghost"
                    size="sm"
                    role="option"
                    aria-selected={selected}
                    className={`cc-composer-popover-option${selected ? ' cc-composer-popover-option--active' : ''}`}
                    data-testid={`slash-option-${item.name.replace(/^\//, '')}`}
                    onClick={() => onSelect(item)}
                  >
                    <span className="cc-slash-option-name" translate="no">
                      {item.name}
                    </span>
                    <span className="cc-slash-option-desc">{item.description}</span>
                    <Badge tone={item.scope === 'harness' ? 'accent' : 'neutral'}>
                      {item.scope === 'harness' ? activeHarnessLabel : '技能'}
                    </Badge>
                  </Button>
                );
              })}
            </div>
          ) : null}
        </div>
      )}
    </div>
  );
}
