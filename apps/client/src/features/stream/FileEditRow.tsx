import { Badge, Button, MiddleTruncate } from '../../design-system';
import type { FileEditRowBlock } from './streamReducer';

export interface FileEditRowProps {
  block: FileEditRowBlock;
  onToggle: (blockId: string) => void;
  onOpenDiff?: (relPath: string) => void;
}

/**
 * Independent file edit anchor row (`S-11` §16 / `S-14` §14 / `CS-02` / `CS-05`):
 * - Displays `<MiddleTruncate />` file path (`translate="no"`) + monospace `+add / -del` badges (`tabular-nums`).
 * - Clicking toggles inline concise change summary; when `onOpenDiff` is wired (`S-14`), also exposes
 *   a direct `[查看 Diff]` jump button opening the right-pane Diff inspector (or iOS Diff segment).
 */
export function FileEditRow({ block, onToggle, onOpenDiff }: FileEditRowProps) {
  const chevron = block.expanded ? '▾' : '▸';
  const summaryText =
    block.output.trim().length > 0
      ? block.output.trim()
      : block.additions !== null || block.deletions !== null
        ? `已修改 ${block.relPath} (+${block.additions ?? 0} -${block.deletions ?? 0})`
        : `已应用对 ${block.relPath} 的文件编辑。`;

  return (
    <section
      className={`cc-file-edit-row${block.expanded ? ' cc-file-edit-row--expanded' : ''}`}
      data-testid="file-edit-row"
      data-block-id={block.id}
      data-expanded={block.expanded ? 'true' : 'false'}
      data-user-toggled={block.userToggled ? 'true' : 'false'}
    >
      <div className="cc-file-edit-header">
        <Button
          variant="ghost"
          size="sm"
          className="cc-file-edit-toggle-btn"
          aria-expanded={block.expanded}
          onClick={() => onToggle(block.id)}
          data-testid="file-edit-toggle-btn"
        >
          <span
            className={`cc-tool-status-dot${block.completed ? ' cc-tool-status-dot--success' : ' cc-tool-status-dot--running'}`}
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
            <path
              d="M4 2.25H9.25L12.5 5.5V13.75H4V2.25Z"
              stroke="currentColor"
              strokeWidth="1.25"
              strokeLinejoin="round"
            />
            <path
              d="M6.25 9.25H9.75M8 7.5V11"
              stroke="currentColor"
              strokeWidth="1.25"
              strokeLinecap="round"
            />
          </svg>
          <span className="cc-file-edit-verb">{block.completed ? '已修改' : '正在修改'}</span>
          <span className="cc-file-edit-path">
            <MiddleTruncate text={block.relPath} />
          </span>
          {block.additions !== null || block.deletions !== null ? (
            <span className="cc-file-edit-stats" data-testid="file-edit-stats">
              <span className="cc-diff-stat-add" translate="no">
                {`+${block.additions ?? 0}`}
              </span>
              <span className="cc-diff-stat-del" translate="no">
                {`-${block.deletions ?? 0}`}
              </span>
            </span>
          ) : null}
          {block.outputTruncated ? <Badge tone="warning">已截断超长输出</Badge> : null}
          <span className="cc-tool-chevron" aria-hidden="true">
            {chevron}
          </span>
        </Button>

        {onOpenDiff ? (
          <Button
            variant="ghost"
            size="sm"
            className="cc-file-edit-diff-btn"
            onClick={() => onOpenDiff(block.relPath)}
            data-testid="file-edit-open-diff-btn"
          >
            查看 Diff
          </Button>
        ) : null}
      </div>

      {block.expanded ? (
        <div className="cc-file-edit-detail" data-testid="file-edit-detail">
          <pre className="cc-tool-log-pre">{summaryText}</pre>
        </div>
      ) : null}
    </section>
  );
}
