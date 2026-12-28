export type InlineToken =
  | { type: 'text'; value: string }
  | { type: 'code'; value: string }
  | { type: 'strong'; value: string }
  | { type: 'em'; value: string }
  | { type: 'del'; value: string }
  | { type: 'link'; label: string; href: string };

export type TableAlign = 'left' | 'center' | 'right';

export type MarkdownSegment =
  | { type: 'heading'; level: 1 | 2 | 3 | 4; text: string; tokens: InlineToken[] }
  | { type: 'paragraph'; tokens: InlineToken[] }
  | { type: 'list'; ordered: boolean; items: InlineToken[][]; checks?: Array<boolean | null> }
  | { type: 'code_block'; lang: string; code: string; closed: boolean }
  | { type: 'blockquote'; lines: InlineToken[][] }
  | { type: 'hr' }
  | {
      type: 'table';
      headers: InlineToken[][];
      alignments: TableAlign[];
      rows: InlineToken[][][];
    };

function isSafeExternalHref(raw: string): boolean {
  const normalized = raw.trim().toLowerCase();
  return (
    normalized.startsWith('https://') ||
    normalized.startsWith('http://') ||
    normalized.startsWith('mailto:')
  );
}

export function parseInlineTokens(line: string): InlineToken[] {
  const tokens: InlineToken[] = [];
  let cursor = 0;
  const pattern =
    /(`[^`]+`|\*\*[^*]+\*\*|~~[^~]+~~|\[[^\]\n]+\]\(([^)\s]+)\)|\*([^\s*](?:[^*\n]*?[^\s*])?)\*)/g;
  let match: RegExpExecArray | null;

  while ((match = pattern.exec(line)) !== null) {
    if (match.index > cursor) {
      tokens.push({ type: 'text', value: line.slice(cursor, match.index) });
    }
    const hit = match[0];
    if (hit.startsWith('`') && hit.endsWith('`')) {
      tokens.push({ type: 'code', value: hit.slice(1, -1) });
    } else if (hit.startsWith('**') && hit.endsWith('**')) {
      tokens.push({ type: 'strong', value: hit.slice(2, -2) });
    } else if (hit.startsWith('~~') && hit.endsWith('~~')) {
      tokens.push({ type: 'del', value: hit.slice(2, -2) });
    } else if (hit.startsWith('[') && hit.endsWith(')')) {
      const splitIdx = hit.indexOf('](');
      const label = splitIdx > 0 ? hit.slice(1, splitIdx) : hit;
      const href = splitIdx > 0 ? hit.slice(splitIdx + 2, -1) : '';
      if (label.length > 0 && isSafeExternalHref(href)) {
        tokens.push({ type: 'link', label, href: href.trim() });
      } else {
        tokens.push({ type: 'text', value: hit });
      }
    } else if (hit.startsWith('*') && hit.endsWith('*') && hit.length > 2) {
      tokens.push({ type: 'em', value: hit.slice(1, -1) });
    } else {
      tokens.push({ type: 'text', value: hit });
    }
    cursor = match.index + hit.length;
  }

  if (cursor < line.length) {
    tokens.push({ type: 'text', value: line.slice(cursor) });
  }
  return tokens;
}

function splitTableCells(rawLine: string): string[] {
  let trimmed = rawLine.trim();
  if (trimmed.startsWith('|')) trimmed = trimmed.slice(1);
  if (trimmed.endsWith('|')) trimmed = trimmed.slice(0, -1);
  return trimmed.split('|').map((cell) => cell.trim());
}

function parseTableSeparator(rawLine: string): TableAlign[] | null {
  if (!rawLine.includes('-')) return null;
  const cells = splitTableCells(rawLine);
  if (cells.length === 0) return null;
  const aligns: TableAlign[] = [];
  for (const cell of cells) {
    if (!/^:?-{3,}:?$/.test(cell)) return null;
    const startsColon = cell.startsWith(':');
    const endsColon = cell.endsWith(':');
    if (startsColon && endsColon) aligns.push('center');
    else if (endsColon) aligns.push('right');
    else aligns.push('left');
  }
  return aligns;
}

/**
 * Deterministic lightweight Markdown parser supporting streaming unclosed fenced code blocks,
 * GFM tables, blockquotes, checklists, horizontal rules, headings (`h1`–`h4`), and protocol-safe
 * external links with zero external dependencies and zero `dangerouslySetInnerHTML`.
 */
export function parseStreamMarkdown(source: string): MarkdownSegment[] {
  if (!source) return [];
  const normalized = source.replace(/\r\n/g, '\n');
  const lines = normalized.split('\n');
  const segments: MarkdownSegment[] = [];

  let i = 0;
  let paragraphBuf: string[] = [];

  const flushParagraph = () => {
    if (paragraphBuf.length === 0) return;
    const text = paragraphBuf.join('\n').trim();
    paragraphBuf = [];
    if (text.length > 0) {
      segments.push({ type: 'paragraph', tokens: parseInlineTokens(text) });
    }
  };

  while (i < lines.length) {
    const line = lines[i] ?? '';
    const trimmed = line.trim();

    // Fenced code block (handles streaming unclosed fence cleanly)
    const fenceMatch = /^```([a-zA-Z0-9_+-]*)\s*$/.exec(trimmed);
    if (fenceMatch) {
      flushParagraph();
      const lang = fenceMatch[1] || 'text';
      const codeLines: string[] = [];
      i += 1;
      let closed = false;
      while (i < lines.length) {
        const inner = lines[i] ?? '';
        if (/^```\s*$/.test(inner.trim())) {
          closed = true;
          i += 1;
          break;
        }
        codeLines.push(inner);
        i += 1;
      }
      segments.push({
        type: 'code_block',
        lang,
        code: codeLines.join('\n'),
        closed,
      });
      continue;
    }

    if (trimmed.length === 0) {
      flushParagraph();
      i += 1;
      continue;
    }

    // Horizontal rule (`---`, `***`, `___`)
    if (/^(?:---+|\*\*\*+|___+)\s*$/.test(trimmed)) {
      flushParagraph();
      segments.push({ type: 'hr' });
      i += 1;
      continue;
    }

    // Heading (`#`..`######`, clamped to 1..4)
    const headingMatch = /^(#{1,6})\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      flushParagraph();
      const level = Math.min(4, headingMatch[1]?.length ?? 1) as 1 | 2 | 3 | 4;
      const text = headingMatch[2] ?? '';
      segments.push({ type: 'heading', level, text, tokens: parseInlineTokens(text) });
      i += 1;
      continue;
    }

    // Blockquote (`> ...`)
    if (/^>\s?/.test(trimmed)) {
      flushParagraph();
      const quoteLines: InlineToken[][] = [];
      while (i < lines.length) {
        const cur = (lines[i] ?? '').trim();
        const qMatch = /^>\s?(.*)$/.exec(cur);
        if (!qMatch) break;
        quoteLines.push(parseInlineTokens(qMatch[1] ?? ''));
        i += 1;
      }
      segments.push({ type: 'blockquote', lines: quoteLines });
      continue;
    }

    // GFM Pipe Table (`| H1 | H2 |` + `| --- | :---: |` + rows)
    if (trimmed.includes('|') && i + 1 < lines.length) {
      const nextTrimmed = (lines[i + 1] ?? '').trim();
      const headerCells = splitTableCells(trimmed);
      const alignments = parseTableSeparator(nextTrimmed);
      if (alignments && headerCells.length >= 2 && headerCells.length === alignments.length) {
        flushParagraph();
        const headers = headerCells.map((cell) => parseInlineTokens(cell));
        const rows: InlineToken[][][] = [];
        i += 2;
        while (i < lines.length) {
          const rowLine = (lines[i] ?? '').trim();
          if (rowLine.length === 0 || !rowLine.includes('|')) break;
          const rawCells = splitTableCells(rowLine);
          const paddedCells: InlineToken[][] = [];
          for (let col = 0; col < headers.length; col += 1) {
            paddedCells.push(parseInlineTokens(rawCells[col] ?? ''));
          }
          rows.push(paddedCells);
          i += 1;
        }
        segments.push({ type: 'table', headers, alignments, rows });
        continue;
      }
    }

    // Unordered list (including `- [x] / - [ ]` task checklists)
    if (/^[-*]\s+/.test(trimmed)) {
      flushParagraph();
      const items: InlineToken[][] = [];
      const checks: Array<boolean | null> = [];
      let hasAnyCheck = false;
      while (i < lines.length) {
        const cur = (lines[i] ?? '').trim();
        const itemMatch = /^[-*]\s+(.+)$/.exec(cur);
        if (!itemMatch) break;
        const body = itemMatch[1] ?? '';
        const checkMatch = /^\[([ xX])\]\s+(.+)$/.exec(body);
        if (checkMatch) {
          hasAnyCheck = true;
          checks.push((checkMatch[1] ?? '').toLowerCase() === 'x');
          items.push(parseInlineTokens(checkMatch[2] ?? ''));
        } else {
          checks.push(null);
          items.push(parseInlineTokens(body));
        }
        i += 1;
      }
      segments.push(
        hasAnyCheck
          ? { type: 'list', ordered: false, items, checks }
          : { type: 'list', ordered: false, items },
      );
      continue;
    }

    // Ordered list
    if (/^\d+\.\s+/.test(trimmed)) {
      flushParagraph();
      const items: InlineToken[][] = [];
      while (i < lines.length) {
        const cur = (lines[i] ?? '').trim();
        const itemMatch = /^\d+\.\s+(.+)$/.exec(cur);
        if (!itemMatch) break;
        items.push(parseInlineTokens(itemMatch[1] ?? ''));
        i += 1;
      }
      segments.push({ type: 'list', ordered: true, items });
      continue;
    }

    paragraphBuf.push(line);
    i += 1;
  }

  flushParagraph();
  return segments;
}

/**
 * Copies text via `navigator.clipboard`, falling back cleanly to offscreen selection copy
 * when clipboard permission is unavailable (`S-06` §3 row 6).
 */
export async function copyTextWithFallback(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to legacy selection copy fallback
    }
  }
  if (typeof document === 'undefined') return false;
  const el = document.createElement('textarea');
  el.value = text;
  el.setAttribute('readonly', 'true');
  el.style.position = 'fixed';
  el.style.left = '-9999px';
  el.style.top = '0';
  try {
    document.body.appendChild(el);
    el.focus();
    el.select();
    return typeof document.execCommand === 'function' ? document.execCommand('copy') : false;
  } catch {
    return false;
  } finally {
    if (el.parentNode) {
      el.parentNode.removeChild(el);
    }
  }
}
