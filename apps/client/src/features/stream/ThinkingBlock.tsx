import { useEffect, useState } from 'react';
import { Button } from '../../design-system';
import type { ThinkingBlockItem } from './streamReducer';

export interface ThinkingBlockProps {
  block: ThinkingBlockItem;
  onToggle: (blockId: string) => void;
}

function formatStopwatchMmSs(elapsedMs: number): string {
  const totalSec = Math.max(0, Math.floor(elapsedMs / 1000));
  const mm = String(Math.floor(totalSec / 60)).padStart(2, '0');
  const ss = String(totalSec % 60).padStart(2, '0');
  return `${mm}:${ss}`;
}

/**
 * Streaming & auto-collapsing `ThinkingBlock` (`S-06` §2 & `Q3`):
 * - Streaming (`!completed && !userToggled`): pulsing dot + `tabular-nums` stopwatch + 5-line fade preview.
 * - Completed (`completed && !expanded`): single-line summary pill (`思考了 3.2s · 18 行 ▸`).
 * - Manually toggled (`userToggled = true`): permanently immune to automatic streaming collapse.
 */
export function ThinkingBlock({ block, onToggle }: ThinkingBlockProps) {
  const [nowMs, setNowMs] = useState<number>(() => Date.now());

  useEffect(() => {
    if (block.completed) return;
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => window.clearInterval(id);
  }, [block.completed]);

  const elapsedMs = block.completed
    ? (block.durationMs ?? 0)
    : Math.max(0, nowMs - block.startedAtMs);
  const secondsLabel = (Math.max(100, elapsedMs) / 1000).toFixed(1);
  const lineCount = Math.max(1, block.lineCount);

  const isExpanded = block.expanded;
  const isPreviewFade = !block.completed && !block.userToggled;

  const headerLabel = block.completed
    ? `思考了 ${secondsLabel}s · ${lineCount} 行 ${isExpanded ? '▾' : '▸'}`
    : `正在思考… ${formatStopwatchMmSs(elapsedMs)}`;

  return (
    <section
      className={`cc-thinking-block${isExpanded ? ' cc-thinking-block--expanded' : ''}`}
      data-testid="thinking-block"
      data-block-id={block.id}
      data-thinking-state={block.completed ? 'completed' : 'streaming'}
      data-expanded={isExpanded ? 'true' : 'false'}
      data-user-toggled={block.userToggled ? 'true' : 'false'}
    >
      <div className="cc-thinking-header">
        <Button
          variant="ghost"
          size="sm"
          className={`cc-thinking-toggle-btn${
            !block.completed ? ' cc-thinking-toggle-btn--streaming' : ''
          }`}
          onClick={() => onToggle(block.id)}
          data-testid="thinking-toggle-btn"
        >
          {!block.completed ? (
            <span className="cc-thinking-dot" aria-hidden="true" />
          ) : (
            <svg
              className="cc-thinking-icon"
              width="12"
              height="12"
              viewBox="0 0 16 16"
              fill="none"
              aria-hidden="true"
            >
              <path
                d="M8 2.25L9.35 6.15L13.25 7.5L9.35 8.85L8 12.75L6.65 8.85L2.75 7.5L6.65 6.15L8 2.25Z"
                stroke="currentColor"
                strokeWidth="1.25"
                strokeLinejoin="round"
              />
            </svg>
          )}
          <span className="cc-thinking-summary">{headerLabel}</span>
          {!block.completed ? (
            <span className="cc-thinking-hint">{isExpanded ? '收起完整思考 ▾' : '展开全文 ▸'}</span>
          ) : null}
        </Button>
      </div>

      {isPreviewFade && block.text.length > 0 ? (
        <div
          className="cc-thinking-preview-fade"
          data-testid="thinking-preview-fade"
          aria-live="off"
        >
          <pre className="cc-thinking-content">{block.text}</pre>
          <div className="cc-thinking-fade-mask" aria-hidden="true" />
        </div>
      ) : null}

      {isExpanded && block.text.length > 0 ? (
        <div className="cc-thinking-full" data-testid="thinking-full-body">
          <pre className="cc-thinking-content">{block.text}</pre>
        </div>
      ) : null}
    </section>
  );
}
