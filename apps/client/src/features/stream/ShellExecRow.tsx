import { useEffect, useState } from 'react';
import { Badge, Button } from '../../design-system';
import type { ShellExecRowBlock } from './streamReducer';

export interface ShellExecRowProps {
  block: ShellExecRowBlock;
  onToggle: (blockId: string) => void;
}

function formatDurationSeconds(ms: number): string {
  return (Math.max(100, ms) / 1000).toFixed(1);
}

/**
 * Independent command execution row (`S-11` §17 / `CS-05`):
 * - Status dot + single-line monospace command summary + `tabular-nums` duration + exit code `<Badge />`.
 * - Non-zero exit code or `!ok` forces auto-expand with danger left border and NEVER auto-collapses.
 * - Includes `[复制输出]` button and `已截断超长输出` micro-badge when `outputTruncated === true`.
 */
export function ShellExecRow({ block, onToggle }: ShellExecRowProps) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1800);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const isFailed =
    block.completed && (!block.ok || (block.exitCode !== null && block.exitCode !== 0));
  const isRunning = !block.completed;
  const chevron = block.expanded ? '▾' : '▸';
  const durationLabel =
    block.completed && block.durationMs !== null ? `${formatDurationSeconds(block.durationMs)}s` : null;

  const handleCopyOutput = () => {
    setCopied(true);
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(block.output || block.command).catch(() => {
        // Clipboard permission restricted in headless/non-HTTPS contexts
      });
    }
  };

  return (
    <section
      className={`cc-shell-row${isFailed ? ' cc-shell-row--failed' : ''}${
        block.expanded ? ' cc-shell-row--expanded' : ''
      }`}
      data-testid="shell-exec-row"
      data-block-id={block.id}
      data-call-id={block.callId}
      data-shell-status={isRunning ? 'running' : isFailed ? 'failed' : 'ok'}
      data-exit-code={block.exitCode ?? undefined}
      data-output-truncated={block.outputTruncated ? 'true' : 'false'}
      data-expanded={block.expanded ? 'true' : 'false'}
      data-user-toggled={block.userToggled ? 'true' : 'false'}
    >
      <div className="cc-shell-row-header">
        <Button
          variant="ghost"
          size="sm"
          className="cc-shell-row-toggle-btn"
          aria-expanded={block.expanded}
          onClick={() => onToggle(block.id)}
          data-testid="shell-exec-toggle-btn"
        >
          <span
            className={`cc-tool-status-dot${
              isRunning
                ? ' cc-tool-status-dot--running'
                : isFailed
                  ? ' cc-tool-status-dot--danger'
                  : ' cc-tool-status-dot--success'
            }`}
            aria-hidden="true"
          />
          <span className="cc-shell-prompt-sigil" aria-hidden="true">
            $
          </span>
          <span className="cc-shell-row-command" translate="no" title={block.command}>
            {isRunning ? `正在执行 ${block.command}…` : block.command}
          </span>
          <span className="cc-shell-row-meta">
            {block.outputTruncated ? (
              <Badge tone="warning" data-testid="shell-output-truncated-badge">
                已截断超长输出
              </Badge>
            ) : null}
            {isRunning ? (
              <Badge tone="accent" dot pulse>
                运行中
              </Badge>
            ) : isFailed ? (
              <Badge tone="danger" numeric data-testid="shell-exit-badge">
                {`命令执行失败（exit ${block.exitCode ?? 1}）`}
              </Badge>
            ) : (
              <Badge tone="success" numeric data-testid="shell-exit-badge">
                <span translate="no">{`exit ${block.exitCode ?? 0}`}</span>
              </Badge>
            )}
            {durationLabel ? (
              <span className="cc-tool-meta-num" translate="no">
                {durationLabel}
              </span>
            ) : null}
            <span className="cc-tool-chevron" aria-hidden="true">
              {chevron}
            </span>
          </span>
        </Button>
      </div>

      {block.expanded ? (
        <div className="cc-shell-row-output" data-testid="shell-exec-output">
          <div className="cc-shell-output-toolbar">
            <span className="cc-shell-output-caption">
              {isFailed
                ? `命令执行失败（exit ${block.exitCode ?? 1}）· 错误日志`
                : block.outputTruncated
                  ? '标准输出（已截断超长输出）'
                  : '命令输出日志'}
            </span>
            <Button
              variant="ghost"
              size="sm"
              onClick={handleCopyOutput}
              data-testid="shell-copy-output-btn"
            >
              {copied ? '已复制' : '复制输出'}
            </Button>
          </div>
          <pre className="cc-tool-log-pre">
            {block.output.length > 0 ? block.output : '（无标准输出）'}
          </pre>
        </div>
      ) : null}
    </section>
  );
}
