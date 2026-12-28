import { useEffect, useMemo, useRef, useState } from 'react';
import type { HarnessKind } from '../../bridge/generated';
import { Badge, Button } from '../../design-system';
import { getHarnessDisplayName } from '../tasks/taskValidation';
import {
  copyTextWithFallback,
  parseStreamMarkdown,
  type InlineToken,
} from './markdownParser';
import type { AssistantMessageBlock } from './streamReducer';

export interface MarkdownMessageProps {
  block: AssistantMessageBlock;
  harness?: HarnessKind;
  modelId?: string;
  tsMs?: number;
  showHeader?: boolean;
  /** Optional full-turn text override copied by the turn header `[复制]` action (`MS-02`). */
  copyText?: string;
  /** Whether the full turn is still streaming (hides turn-level copy until complete). */
  copyStreaming?: boolean;
}

function formatMessageTime(tsMs: number): string {
  try {
    return new Date(tsMs).toLocaleTimeString('zh-CN', {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });
  } catch {
    return '';
  }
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
    if (tok.type === 'em') {
      return <em key={key}>{tok.value}</em>;
    }
    if (tok.type === 'del') {
      return (
        <del key={key} className="cc-stream-del">
          {tok.value}
        </del>
      );
    }
    if (tok.type === 'link') {
      return (
        <a
          key={key}
          href={tok.href}
          target="_blank"
          rel="noopener noreferrer"
          className="cc-stream-link"
        >
          {tok.label}
        </a>
      );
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

  const lineCount = useMemo(() => {
    if (!code) return 0;
    return code.split('\n').length;
  }, [code]);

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
        <span className="cc-stream-code-meta">
          <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path
              d="M5.5 4.5L2 8L5.5 11.5M10.5 4.5L14 8L10.5 11.5M9 3L7 13"
              stroke="currentColor"
              strokeWidth="1.3"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
          <span className="cc-stream-code-lang" translate="no">
            {lang}
          </span>
          {lineCount > 0 ? (
            <span className="cc-stream-code-lines" aria-hidden="true">
              {`${lineCount} 行`}
            </span>
          ) : null}
        </span>
        <Button
          variant="ghost"
          size="sm"
          className="cc-stream-code-copy-btn"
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
 * Bubble-less structured engineering Markdown output with assistant turn identity,
 * GFM tables/blockquotes/checklists, 1-click reply copy & real-time `tabular-nums` TPS.
 */
export function MarkdownMessage({
  block,
  harness,
  modelId,
  tsMs,
  showHeader = false,
  copyText,
  copyStreaming,
}: MarkdownMessageProps) {
  const segments = useMemo(() => parseStreamMarkdown(block.text), [block.text]);
  const [msgCopied, setMsgCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const targetCopyText = copyText ?? block.text;
  const isCopyStreaming = copyStreaming ?? block.streaming;

  const handleCopyMessage = () => {
    setMsgCopied(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      setMsgCopied(false);
      copyTimerRef.current = null;
    }, 1500);
    void copyTextWithFallback(targetCopyText);
  };

  const renderHeader = Boolean(showHeader && harness);
  const canCopyMessage = !isCopyStreaming && targetCopyText.trim().length > 0;
  const timeText = tsMs ? formatMessageTime(tsMs) : '';

  const copyButtonNode = canCopyMessage ? (
    <Button
      variant="ghost"
      size="sm"
      className="cc-assistant-copy-btn"
      onClick={handleCopyMessage}
      data-testid="stream-assistant-copy-btn"
    >
      <span className="cc-assistant-copy-inner">
        {msgCopied ? (
          <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path
              d="M3.25 8.5L6.5 11.75L12.75 4.75"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        ) : (
          <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <rect
              x="5.5"
              y="5.5"
              width="8"
              height="8"
              rx="1.25"
              stroke="currentColor"
              strokeWidth="1.3"
            />
            <path
              d="M3.5 10.5H3C2.45 10.5 2 10.05 2 9.5V3C2 2.45 2.45 2 3 2H9.5C10.05 2 10.5 2.45 10.5 3V3.5"
              stroke="currentColor"
              strokeWidth="1.3"
              strokeLinecap="round"
            />
          </svg>
        )}
        <span>{msgCopied ? '已复制' : '复制'}</span>
      </span>
    </Button>
  ) : null;

  return (
    <article
      className="cc-stream-assistant"
      data-testid="stream-assistant-message"
      data-streaming={block.streaming ? 'true' : 'false'}
    >
      {renderHeader && harness ? (
        <div className="cc-stream-assistant-head" data-testid="stream-assistant-head">
          <div className="cc-stream-assistant-identity">
            <span
              className={`cc-assistant-harness-dot cc-assistant-harness-dot--${harness}`}
              aria-hidden="true"
            />
            <span className="cc-assistant-role-name" translate="no">
              {getHarnessDisplayName(harness)}
            </span>
            {modelId ? (
              <span className="cc-assistant-model-id" translate="no">
                {modelId}
              </span>
            ) : null}
          </div>
          <div className="cc-stream-assistant-head-meta">
            {block.tps !== null ? (
              <Badge tone={block.streaming ? 'accent' : 'neutral'} dot={block.streaming} numeric>
                <span data-testid="stream-tps-value" translate="no">
                  {`${block.tps.toFixed(1)} tok/s`}
                </span>
              </Badge>
            ) : null}
            {block.streaming ? (
              <span className="cc-stream-meta-caption">流式输出中…</span>
            ) : null}
            {timeText ? (
              <span className="cc-stream-meta-caption" translate="no">
                {timeText}
              </span>
            ) : null}
            {copyButtonNode}
          </div>
        </div>
      ) : null}

      <div className="cc-stream-markdown">
        {segments.map((seg, idx) => {
          const key = `${block.id}-seg-${idx}`;
          if (seg.type === 'heading') {
            if (seg.level === 1) {
              return (
                <h2 key={key} className="cc-stream-h1">
                  {renderInlineTokens(seg.tokens, key)}
                </h2>
              );
            }
            if (seg.level === 2) {
              return (
                <h3 key={key} className="cc-stream-h2">
                  {renderInlineTokens(seg.tokens, key)}
                </h3>
              );
            }
            if (seg.level === 3) {
              return (
                <h4 key={key} className="cc-stream-h3">
                  {renderInlineTokens(seg.tokens, key)}
                </h4>
              );
            }
            return (
              <h5 key={key} className="cc-stream-h4">
                {renderInlineTokens(seg.tokens, key)}
              </h5>
            );
          }

          if (seg.type === 'hr') {
            return <hr key={key} className="cc-stream-hr" />;
          }

          if (seg.type === 'blockquote') {
            return (
              <blockquote key={key} className="cc-stream-blockquote">
                {seg.lines.map((lineTokens, qIdx) => (
                  <p key={`${key}-q-${qIdx}`} className="cc-stream-blockquote-line">
                    {renderInlineTokens(lineTokens, `${key}-q-${qIdx}`)}
                  </p>
                ))}
              </blockquote>
            );
          }

          if (seg.type === 'table') {
            return (
              <div key={key} className="cc-stream-table-wrap" data-testid="stream-markdown-table">
                <table className="cc-stream-table">
                  <thead>
                    <tr>
                      {seg.headers.map((headerTokens, colIdx) => (
                        <th
                          key={`${key}-th-${colIdx}`}
                          className={`cc-stream-table-cell cc-stream-table-cell--${seg.alignments[colIdx] ?? 'left'}`}
                        >
                          {renderInlineTokens(headerTokens, `${key}-th-${colIdx}`)}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {seg.rows.map((row, rowIdx) => (
                      <tr key={`${key}-tr-${rowIdx}`}>
                        {row.map((cellTokens, colIdx) => (
                          <td
                            key={`${key}-td-${rowIdx}-${colIdx}`}
                            className={`cc-stream-table-cell cc-stream-table-cell--${seg.alignments[colIdx] ?? 'left'}`}
                          >
                            {renderInlineTokens(cellTokens, `${key}-td-${rowIdx}-${colIdx}`)}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          }

          if (seg.type === 'code_block') {
            return <CodeFence key={key} lang={seg.lang} code={seg.code} />;
          }

          if (seg.type === 'list') {
            const ListTag = seg.ordered ? 'ol' : 'ul';
            const hasChecks = Boolean(seg.checks);
            return (
              <ListTag
                key={key}
                className={`cc-stream-list${hasChecks ? ' cc-stream-list--checklist' : ''}`}
              >
                {seg.items.map((itemTokens, itemIdx) => {
                  const checkVal = seg.checks?.[itemIdx] ?? null;
                  return (
                    <li
                      key={`${key}-li-${itemIdx}`}
                      className={checkVal !== null ? 'cc-stream-checklist-item' : undefined}
                    >
                      {checkVal !== null ? (
                        <span
                          className={`cc-stream-checkbox${
                            checkVal ? ' cc-stream-checkbox--checked' : ''
                          }`}
                          aria-hidden="true"
                        >
                          {checkVal ? '✓' : ''}
                        </span>
                      ) : null}
                      <span>{renderInlineTokens(itemTokens, `${key}-li-${itemIdx}`)}</span>
                    </li>
                  );
                })}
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

      {!renderHeader && (block.tps !== null || copyButtonNode) ? (
        <div className="cc-stream-tps-row">
          {block.tps !== null ? (
            <Badge tone={block.streaming ? 'accent' : 'neutral'} dot={block.streaming} numeric>
              <span data-testid="stream-tps-value" translate="no">
                {`${block.tps.toFixed(1)} tok/s`}
              </span>
            </Badge>
          ) : null}
          {block.streaming ? (
            <span className="cc-stream-meta-caption">正在流式输出…</span>
          ) : null}
          {copyButtonNode}
        </div>
      ) : null}
    </article>
  );
}
