import type {
  ChangedFileSummary,
  DiffCommentItem,
  DiffSide,
  DiffSyntaxSpan,
  DiffViewport,
  HostConnectionSnapshot,
  HostSummary,
  PinnedDraft,
  SyntaxTokenKind,
} from '../../bridge/generated';
import type { ExternalIdeKind } from '../../design-system';

const COMMENTS_DRAFT_STORAGE_PREFIX = 'cc-agent-diff-comments-v1:';
const INSPECTOR_COLLAPSED_KEY = 'cc-agent-right-inspector-collapsed';

export type UnifiedLineKind = 'hunk' | 'add' | 'del' | 'ctx';

export interface DiffViewportRowModel {
  index: number;
  rawLine: string;
  kind: UnifiedLineKind;
  oldLineNo: number | null;
  newLineNo: number | null;
  spans: readonly DiffSyntaxSpan[];
  loaded: boolean;
}

export function diffCommentsScopeKey(hostId: string, taskId: string): string {
  return `${hostId}:${taskId}`;
}

export function readStoredInspectorCollapsed(): boolean {
  try {
    return localStorage.getItem(INSPECTOR_COLLAPSED_KEY) === 'true';
  } catch {
    return false;
  }
}

export function writeStoredInspectorCollapsed(collapsed: boolean): void {
  try {
    localStorage.setItem(INSPECTOR_COLLAPSED_KEY, collapsed ? 'true' : 'false');
  } catch {
    // Ignore storage quota / private mode failures
  }
}

/**
 * Mirrors per-(hostId, taskId) inline diff review comments into persistent local storage
 * using the `PinnedDraft` (`pinned_vault`) schema so task switches, reloads, and offline work
 * never lose unsaved review comments (`S-14` §4.1 / `CS-07`).
 */
export function readPinnedDiffComments(hostId: string, taskId: string): DiffCommentItem[] {
  try {
    const raw = localStorage.getItem(`${COMMENTS_DRAFT_STORAGE_PREFIX}${diffCommentsScopeKey(hostId, taskId)}`);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as Partial<PinnedDraft> | DiffCommentItem[];
    if (Array.isArray(parsed)) {
      return parsed;
    }
    if (parsed && typeof parsed.inlineCommentsJson === 'string') {
      const inner = JSON.parse(parsed.inlineCommentsJson) as unknown;
      return Array.isArray(inner) ? (inner as DiffCommentItem[]) : [];
    }
    return [];
  } catch {
    return [];
  }
}

export function writePinnedDiffComments(
  hostId: string,
  taskId: string,
  comments: readonly DiffCommentItem[],
): void {
  const scopeKey = diffCommentsScopeKey(hostId, taskId);
  try {
    const key = `${COMMENTS_DRAFT_STORAGE_PREFIX}${scopeKey}`;
    if (comments.length === 0) {
      localStorage.removeItem(key);
      return;
    }
    const pinned: PinnedDraft = {
      scopeKey,
      text: '',
      mentionsJson: null,
      attachmentHashes: [],
      inlineCommentsJson: JSON.stringify(comments),
      scrollOffsetPx: 0,
      updatedAtMs: Date.now(),
    };
    localStorage.setItem(key, JSON.stringify(pinned));
  } catch {
    // Ignore restricted storage mode
  }
}

export function classifyUnifiedLineKind(rawLine: string): UnifiedLineKind {
  if (rawLine.startsWith('@@')) return 'hunk';
  if (rawLine.startsWith('+')) return 'add';
  if (rawLine.startsWith('-')) return 'del';
  return 'ctx';
}

export function stripDiffLinePrefix(rawLine: string, kind: UnifiedLineKind): string {
  if (kind === 'hunk') return rawLine;
  if (rawLine.startsWith('+') || rawLine.startsWith('-') || rawLine.startsWith(' ')) {
    return rawLine.slice(1);
  }
  return rawLine;
}

export function parseViewportSyntaxSpans(viewport: DiffViewport): DiffSyntaxSpan[][] {
  if (!viewport.highlightedTokensJson) {
    return viewport.lines.map((line) => {
      const kind = classifyUnifiedLineKind(line);
      return [
        {
          text: stripDiffLinePrefix(line, kind),
          token: kind === 'hunk' ? 'comment' : 'plain',
        },
      ];
    });
  }
  try {
    const parsed = JSON.parse(viewport.highlightedTokensJson) as unknown;
    if (Array.isArray(parsed) && parsed.length === viewport.lines.length) {
      return parsed as DiffSyntaxSpan[][];
    }
  } catch {
    // Fallback to plain spans if malformed
  }
  return viewport.lines.map((line) => {
    const kind = classifyUnifiedLineKind(line);
    return [{ text: stripDiffLinePrefix(line, kind), token: 'plain' }];
  });
}

export function syntaxTokenClassName(token: SyntaxTokenKind): string | undefined {
  switch (token) {
    case 'keyword':
      return 'cc-syn-kw';
    case 'function':
      return 'cc-syn-fn';
    case 'type':
      return 'cc-syn-type';
    case 'string':
      return 'cc-syn-str';
    case 'comment':
      return 'cc-syn-comment';
    case 'number':
      return 'cc-syn-num';
    case 'plain':
    default:
      return undefined;
  }
}

export function resolveCommentAnchorForRow(
  row: DiffViewportRowModel,
): { lineNo: number; side: DiffSide } | null {
  if (row.kind === 'hunk' || !row.loaded) return null;
  if (row.kind === 'del') {
    return row.oldLineNo !== null ? { lineNo: row.oldLineNo, side: 'old' } : null;
  }
  if (row.newLineNo !== null) {
    return { lineNo: row.newLineNo, side: 'new' };
  }
  if (row.oldLineNo !== null) {
    return { lineNo: row.oldLineNo, side: 'old' };
  }
  return null;
}

export function computeDiffSummaryStats(files: readonly ChangedFileSummary[]): {
  fileCount: number;
  additions: number;
  deletions: number;
} {
  let additions = 0;
  let deletions = 0;
  for (const f of files) {
    additions += f.additions;
    deletions += f.deletions;
  }
  return { fileCount: files.length, additions, deletions };
}

export function formatExternalIdeButtonLabel(ide: ExternalIdeKind): string {
  switch (ide) {
    case 'cursor':
      return '在 Cursor 中打开';
    case 'vscode':
      return '在 VS Code 中打开';
    case 'zed':
    default:
      return '在 Zed 中打开';
  }
}

export function formatRevealButtonLabel(osKind: string): string {
  return osKind.toLowerCase().includes('win') ? '在资源管理器中显示' : '在 Finder 中显示';
}

/**
 * Checks whether the current Desktop client is connected to a co-located local Host (`tier0_ipc`)
 * so native external IDE / Finder handoff can open local worktree paths directly (`S-14` §二 State 7).
 */
export function isLocalHostForIde(
  host: HostSummary,
  snapshot: HostConnectionSnapshot | null,
): boolean {
  if (snapshot?.routeTier === 'tier0_ipc') return true;
  if (
    snapshot?.routeTier === 'tier1_lan_quic' ||
    snapshot?.routeTier === 'tier2_p2p_quic' ||
    snapshot?.routeTier === 'tier3_relay_wss'
  ) {
    return false;
  }
  return host.routeTier === 'tier0_ipc';
}
