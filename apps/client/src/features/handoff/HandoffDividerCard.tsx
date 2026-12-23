import { memo, useCallback, useEffect, useRef, useState } from 'react';
import type { ExecutorTriple } from '../../bridge/generated';
import { Badge, Button, MiddleTruncate } from '../../design-system';
import { getHarnessDisplayName } from '../tasks/taskValidation';
import './Handoff.css';

const READ_INLINE_DELAY_MS = 150;

function formatTripleShort(triple: ExecutorTriple): string {
  return `${getHarnessDisplayName(triple.harness)} · ${triple.modelId}`;
}

export interface HandoffDividerCardProps {
  blockId: string;
  from: ExecutorTriple | null;
  to: ExecutorTriple | null;
  channelId: string;
  authoritativeVerbatim: boolean;
  artifactPath: string | null;
  previewMarkdown: string | null;
  lineageCount: number;
  expanded: boolean;
  onToggleExpand: () => void;
  onReadFullArtifact?: (relPath: string) => Promise<string>;
}

export const HandoffDividerCard = memo(function HandoffDividerCard({
  blockId,
  from,
  to,
  channelId,
  authoritativeVerbatim,
  artifactPath,
  previewMarkdown,
  lineageCount,
  expanded,
  onToggleExpand,
  onReadFullArtifact,
}: HandoffDividerCardProps) {
  const [fullContent, setFullContent] = useState<string | null>(null);
  const [loadPhase, setLoadPhase] = useState<'idle' | 'silent' | 'inline'>('idle');
  const [loadHint, setLoadHint] = useState<string | null>(null);
  const reqSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);

  const clearTimer = useCallback(() => {
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    reqSeqRef.current += 1;
    clearTimer();
    setFullContent(null);
    setLoadPhase('idle');
    setLoadHint(null);
  }, [blockId, artifactPath, clearTimer]);

  useEffect(
    () => () => {
      reqSeqRef.current += 1;
      clearTimer();
    },
    [clearTimer],
  );

  const handleLoadFull = useCallback(async () => {
    if (!artifactPath || !onReadFullArtifact) return;
    const seq = ++reqSeqRef.current;
    clearTimer();
    setLoadHint(null);
    setLoadPhase('silent');
    inlineTimerRef.current = window.setTimeout(() => {
      inlineTimerRef.current = null;
      if (reqSeqRef.current === seq) {
        setLoadPhase('inline');
      }
    }, READ_INLINE_DELAY_MS);
    try {
      const text = await onReadFullArtifact(artifactPath);
      if (reqSeqRef.current !== seq) return;
      clearTimer();
      setLoadPhase('idle');
      setFullContent(text);
    } catch {
      if (reqSeqRef.current !== seq) return;
      clearTimer();
      setLoadPhase('idle');
      setLoadHint('无法拉取完整文件，已保留脱敏交接摘要');
    }
  }, [artifactPath, onReadFullArtifact, clearTimer]);

  const handleToggle = useCallback(() => {
    const nextExpanded = !expanded;
    onToggleExpand();
    if (nextExpanded && !previewMarkdown && !fullContent && artifactPath && onReadFullArtifact) {
      void handleLoadFull();
    }
  }, [expanded, onToggleExpand, previewMarkdown, fullContent, artifactPath, onReadFullArtifact, handleLoadFull]);

  const displayedMarkdown = fullContent ?? previewMarkdown ?? '';
  const hasPreviewableArtifact = Boolean(previewMarkdown || artifactPath);

  return (
    <div
      className="cc-handoff-divider-card"
      data-testid="stream-handoff-divider"
      data-block-id={blockId}
      data-authoritative={authoritativeVerbatim ? 'true' : 'false'}
    >
      <div className="cc-handoff-divider-rule">
        <span className="cc-handoff-divider-line" aria-hidden="true" />
        <span>跨执行器无损交接分界线</span>
        <span className="cc-handoff-divider-line" aria-hidden="true" />
      </div>

      <div className="cc-handoff-divider-header">
        <div className="cc-handoff-divider-triples" translate="no" data-testid="handoff-divider-triples">
          {from ? <span>{formatTripleShort(from)}</span> : null}
          {from && to ? (
            <span className="cc-handoff-divider-arrow" aria-hidden="true">
              →
            </span>
          ) : null}
          {to ? (
            <span>
              {formatTripleShort(to)}
              {channelId && channelId !== 'default' ? ` · ${channelId}` : ''}
            </span>
          ) : (
            <span>正在就绪目标会话…</span>
          )}
        </div>

        <div className="cc-handoff-divider-badges">
          <Badge
            tone={authoritativeVerbatim ? 'accent' : 'warning'}
            data-testid="handoff-divider-source-badge"
          >
            {authoritativeVerbatim ? '权威 /handoff 原文交接' : '本地事件流与 Diff 兜底合成'}
          </Badge>
        </div>
      </div>

      <div className="cc-handoff-divider-meta">
        <span className="cc-handoff-divider-lineage" data-testid="handoff-divider-lineage">
          {`Lineage Bridge · 已继承 ${lineageCount} 项 MCP / 技能 / 规则`}
        </span>

        {artifactPath ? (
          <span
            className="cc-handoff-divider-path"
            translate="no"
            data-testid="handoff-divider-artifact-path"
          >
            <MiddleTruncate text={artifactPath} />
          </span>
        ) : null}

        {hasPreviewableArtifact ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={handleToggle}
            aria-expanded={expanded}
            data-testid="handoff-divider-toggle-btn"
          >
            {expanded ? '收起交接摘要' : '展开交接摘要'}
          </Button>
        ) : null}
      </div>

      {expanded ? (
        <div className="cc-handoff-divider-preview" data-testid="handoff-divider-preview">
          {loadPhase === 'inline' && !displayedMarkdown ? (
            <span role="status">正在加载完整交接文档…</span>
          ) : (
            <pre className="cc-handoff-divider-pre" data-testid="handoff-divider-markdown">
              {displayedMarkdown || '（暂无可预览的交接正文）'}
            </pre>
          )}
          <div className="cc-handoff-divider-preview-foot">
            {loadHint ? (
              <span className="cc-handoff-divider-inline-hint" role="status">
                {loadHint}
              </span>
            ) : (
              <span>
                {fullContent ? '已加载完整脱敏原文' : '脱敏预览切片（上限 8 KiB）'}
              </span>
            )}
            {artifactPath && onReadFullArtifact && !fullContent ? (
              <Button
                variant="secondary"
                size="sm"
                loading={loadPhase !== 'idle'}
                loadingDelayMs={150}
                loadingLabel="正在加载全文…"
                onClick={() => {
                  void handleLoadFull();
                }}
                data-testid="handoff-divider-load-full-btn"
              >
                加载完整交接原文
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}
    </div>
  );
});
