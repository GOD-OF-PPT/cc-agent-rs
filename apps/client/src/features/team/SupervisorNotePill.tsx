import type { SupervisorTrigger } from '../../bridge/generated';
import { Badge, Button } from '../../design-system';
import type { SupervisorNoteBlock } from '../stream/streamReducer';
import './Team.css';

export interface SupervisorNotePillProps {
  block: SupervisorNoteBlock;
  onToggleExpand: (blockId: string) => void;
}

const NOTE_TIME_FORMATTER = new Intl.DateTimeFormat('zh-CN', {
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hour12: false,
});

export function formatSupervisorTriggerBadge(trigger: SupervisorTrigger): string {
  switch (trigger) {
    case 'event':
      return '事件触发';
    case 'periodic15m':
      return '15m 增量巡检';
    case 'stall20m':
      return '20m 卡死看门狗';
  }
}

export function supervisorTriggerTone(
  trigger: SupervisorTrigger,
  escalated: boolean,
): 'danger' | 'warning' | 'accent' | 'neutral' {
  if (escalated) return 'danger';
  switch (trigger) {
    case 'stall20m':
      return 'warning';
    case 'event':
      return 'accent';
    case 'periodic15m':
      return 'neutral';
  }
}

function formatNoteClock(tsMs: number): string {
  try {
    return NOTE_TIME_FORMATTER.format(new Date(tsMs));
  } catch {
    return '--:--:--';
  }
}

/**
 * Timeline `SupervisorNoted` micro-capsule (`S-26` §二/§三/§四, `CS-05`).
 *
 * - Normal patrol notes (`escalated: false`): low-noise collapsible summary row; clicking toggle
 *   marks `userToggled = true` so subsequent streaming updates NEVER auto-collapse it.
 * - Escalated alert notes (`escalated: true`): NEVER auto-collapses (`CS-05`).
 */
export function SupervisorNotePill({ block, onToggleExpand }: SupervisorNotePillProps) {
  const triggerLabel = formatSupervisorTriggerBadge(block.trigger);
  const tone = supervisorTriggerTone(block.trigger, block.escalated);
  const isExpanded = block.escalated ? true : block.expanded;
  const previewText =
    block.note.length > 72 ? `${block.note.slice(0, 72)}…` : block.note;

  return (
    <article
      className={`cc-supervisor-note-pill${
        block.escalated ? ' cc-supervisor-note-pill--escalated' : ''
      }`}
      data-testid={`supervisor-note-pill-${block.eventSeq}`}
      data-escalated={block.escalated ? 'true' : 'false'}
      data-expanded={isExpanded ? 'true' : 'false'}
      data-user-toggled={block.userToggled ? 'true' : 'false'}
    >
      {block.escalated ? (
        <div className="cc-supervisor-note-pill-head">
          <div className="cc-supervisor-note-pill-meta">
            <Badge tone="danger" dot>
              监督升级告警
            </Badge>
            <Badge tone={tone}>{triggerLabel}</Badge>
            <span className="cc-supervisor-note-pill-time cc-tabular">
              {formatNoteClock(block.tsMs)}
            </span>
          </div>
          <span className="cc-supervisor-note-pill-pinned">置顶告警 · 保持展开</span>
        </div>
      ) : (
        <div className="cc-supervisor-note-pill-head">
          <div className="cc-supervisor-note-pill-meta">
            <Badge tone="neutral">只读监督</Badge>
            <Badge tone={tone}>{triggerLabel}</Badge>
            {!isExpanded ? (
              <span className="cc-supervisor-note-pill-preview">{previewText}</span>
            ) : null}
          </div>
          <div className="cc-supervisor-note-pill-right">
            <span className="cc-supervisor-note-pill-time cc-tabular">
              {formatNoteClock(block.tsMs)}
            </span>
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={isExpanded}
              onClick={() => onToggleExpand(block.id)}
              data-testid={`supervisor-note-toggle-${block.eventSeq}`}
            >
              {isExpanded ? '收起' : '展开'}
            </Button>
          </div>
        </div>
      )}

      {isExpanded ? (
        <div
          className="cc-supervisor-note-pill-body"
          data-testid={`supervisor-note-body-${block.eventSeq}`}
        >
          <p className="cc-supervisor-note-pill-text">{block.note}</p>
          {block.escalation?.suggestedAction ? (
            <p className="cc-supervisor-note-pill-suggestion">
              {`建议操作：${block.escalation.suggestedAction}`}
            </p>
          ) : null}
        </div>
      ) : null}
    </article>
  );
}
