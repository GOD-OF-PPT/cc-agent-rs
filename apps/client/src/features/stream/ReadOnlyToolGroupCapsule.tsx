import { Badge, Button, MiddleTruncate } from '../../design-system';
import type { ReadOnlyToolGroupBlock } from './streamReducer';

export interface ReadOnlyToolGroupCapsuleProps {
  block: ReadOnlyToolGroupBlock;
  onToggle: (blockId: string) => void;
}

function formatDurationSeconds(ms: number): string {
  return (Math.max(100, ms) / 1000).toFixed(1);
}

/**
 * Contiguous read-only exploration micro-capsule (`S-11` §15 / `CS-05`):
 * - Merges strictly adjacent `ToolCategory::ReadOnly` calls (`Read`/`Grep`/`Glob`/`LS`).
 * - Streaming: pulsing running dot + `正在探索代码（已查 N 处）：<latest>…`
 * - Completed: `已探索 N 处代码 · 1.2s ▸` (`tabular-nums`).
 * - Manual toggle writes `userToggled = true` so subsequent streaming updates NEVER auto-collapse it.
 */
export function ReadOnlyToolGroupCapsule({ block, onToggle }: ReadOnlyToolGroupCapsuleProps) {
  const count = block.items.length;
  const latest = block.items[count - 1];
  const durationLabel = formatDurationSeconds(block.totalDurationMs);
  const chevron = block.expanded ? '▾' : '▸';
  const latestSummary = latest?.summary || latest?.title || '代码库';

  return (
    <section
      className={`cc-tool-ro-capsule${block.expanded ? ' cc-tool-ro-capsule--expanded' : ''}`}
      data-testid="readonly-tool-capsule"
      data-block-id={block.id}
      data-item-count={count}
      data-tool-state={block.streaming ? 'streaming' : 'completed'}
      data-expanded={block.expanded ? 'true' : 'false'}
      data-user-toggled={block.userToggled ? 'true' : 'false'}
    >
      <div className="cc-tool-ro-header">
        <Button
          variant="ghost"
          size="sm"
          className="cc-tool-ro-toggle-btn"
          aria-expanded={block.expanded}
          onClick={() => onToggle(block.id)}
          data-testid="readonly-tool-toggle-btn"
        >
          <span
            className={`cc-tool-status-dot${block.streaming ? ' cc-tool-status-dot--running' : ' cc-tool-status-dot--muted'}`}
            aria-hidden="true"
          />
          <svg
            className="cc-tool-micro-icon"
            width="12"
            height="12"
            viewBox="0 0 16 16"
            fill="none"
            aria-hidden="true"
          >
            <circle cx="7.25" cy="7.25" r="4.5" stroke="currentColor" strokeWidth="1.3" />
            <path d="M10.75 10.75L13.75 13.75" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
          </svg>
          {block.streaming ? (
            <span className="cc-tool-ro-label">
              {`正在探索代码（已查 ${count} 处）：${latestSummary}…`}
            </span>
          ) : (
            <span className="cc-tool-ro-label">
              {`已探索 ${count} 处代码 · ${durationLabel}s`}
            </span>
          )}
          <span className="cc-tool-chevron" aria-hidden="true">
            {chevron}
          </span>
        </Button>
      </div>

      {block.expanded ? (
        <ul className="cc-tool-ro-list" data-testid="readonly-tool-detail-list">
          {block.items.map((item) => (
            <li key={item.callId} className="cc-tool-ro-item" data-testid="readonly-tool-detail-item">
              <div className="cc-tool-ro-item-row">
                <Badge tone="neutral">
                  <span translate="no">{item.title}</span>
                </Badge>
                <span className="cc-tool-ro-item-summary">
                  <MiddleTruncate text={item.summary || item.title} />
                </span>
                {item.outputTruncated ? (
                  <Badge tone="warning">已截断超长输出</Badge>
                ) : null}
                <span className="cc-tool-meta-num">
                  {item.completed && item.durationMs !== null
                    ? `${formatDurationSeconds(item.durationMs)}s`
                    : '进行中…'}
                </span>
              </div>
              {item.output.trim().length > 0 ? (
                <pre className="cc-tool-ro-snippet">{item.output.trim()}</pre>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
