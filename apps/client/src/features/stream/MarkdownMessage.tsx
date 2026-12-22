import { useEffect, useMemo, useRef, useState } from 'react';
import { Badge, Button } from '../../design-system';
import {
  copyTextWithFallback,
  parseStreamMarkdown,
  type InlineToken,
} from './markdownParser';
import type { AssistantMessageBlock } from './streamReducer';

export interface MarkdownMessageProps {
  block: AssistantMessageBlock;
}

function renderInlineTokens(tokens: InlineToken[], keyPrefix: string) {
  return tokens.map((tok, idx) => {
    const key = `${keyPrefix}-${idx}`;
    if (tok.type === 'code') {
      return (
        <code key={key} className="cc-stream-inline-code" translate="no">
          {tok.value}
        </code>
      );
    }
    if (tok.type === 'strong') {
      return <strong key={key}>{tok.value}</strong>;
    }
    return <span key={key}>{tok.value}</span>;
  });
}

function CodeFence({ lang, code }: { lang: string; code: string }) {
  const [copied, setCopied] = useState(false);
  const resetTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (resetTimerRef.current !== null) {
        window.clearTimeout(resetTimerRef.current);
      }
    };
  }, []);

  const handleCopy = () => {
    // Immediate < 16 ms visual acknowledgement (`S-06` §3 row 6)
    setCopied(true);
    if (resetTimerRef.current !== null) {
      window.clearTimeout(resetTimerRef.current);
    }
    resetTimerRef.current = window.setTimeout(() => {
      setCopied(false);
      resetTimerRef.current = null;
    }, 1500);
    void copyTextWithFallback(code);
  };

  return (
    <div className="cc-stream-code-card" data-testid="stream-code-block">
      <div className="cc-stream-code-header">
        <span className="cc-stream-code-lang" translate="no">
          {lang}
        </span>
        <Button
          variant="ghost"
          size="sm"
          onClick={handleCopy}
          data-testid="stream-code-copy-btn"
        >
          {copied ? '已复制' : '复制代码'}
        </Button>
      </div>
      <pre className="cc-stream-code-pre" translate="no">
        <code>{code}</code>
      </pre>
    </div>
  );
}

/**
 * Bubble-less structured engineering Markdown output with code copy & real-time `tabular-nums` TPS.
 */
export function MarkdownMessage({ block }: MarkdownMessageProps) {
  const segments = useMemo(() => parseStreamMarkdown(block.text), [block.text]);

  return (
    <article
      className="cc-stream-assistant"
      data-testid="stream-assistant-message"
      data-streaming={block.streaming ? 'true' : 'false'}
    >
      <div className="cc-stream-markdown">
        {segments.map((seg, idx) => {
          const key = `${block.id}-seg-${idx}`;
          if (seg.type === 'heading') {
            if (seg.level === 1) {
              return (
                <h2 key={key} className="cc-stream-h1">
                  {seg.text}
                </h2>
              );
            }
            if (seg.level === 2) {
              return (
                <h3 key={key} className="cc-stream-h2">
                  {seg.text}
                </h3>
              );
            }
            return (
              <h4 key={key} className="cc-stream-h3">
                {seg.text}
              </h4>
            );
          }

          if (seg.type === 'code_block') {
            return <CodeFence key={key} lang={seg.lang} code={seg.code} />;
          }

          if (seg.type === 'list') {
            const ListTag = seg.ordered ? 'ol' : 'ul';
            return (
              <ListTag key={key} className="cc-stream-list">
                {seg.items.map((itemTokens, itemIdx) => (
                  <li key={`${key}-li-${itemIdx}`}>
                    {renderInlineTokens(itemTokens, `${key}-li-${itemIdx}`)}
                  </li>
                ))}
              </ListTag>
            );
          }

          return (
            <p key={key} className="cc-stream-paragraph">
              {renderInlineTokens(seg.tokens, key)}
            </p>
          );
        })}
      </div>

      {block.tps !== null ? (
        <div className="cc-stream-tps-row">
          <Badge tone={block.streaming ? 'accent' : 'neutral'} dot={block.streaming} numeric>
            <span data-testid="stream-tps-value" translate="no">
              {`${block.tps.toFixed(1)} tok/s`}
            </span>
          </Badge>
          {block.streaming ? (
            <span className="cc-stream-meta-caption">正在流式输出…</span>
          ) : null}
        </div>
      ) : null}
    </article>
  );
}
