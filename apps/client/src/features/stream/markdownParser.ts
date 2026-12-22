export type InlineToken =
  | { type: 'text'; value: string }
  | { type: 'code'; value: string }
  | { type: 'strong'; value: string };

export type MarkdownSegment =
  | { type: 'heading'; level: 1 | 2 | 3; text: string }
  | { type: 'paragraph'; tokens: InlineToken[] }
  | { type: 'list'; ordered: boolean; items: InlineToken[][] }
  | { type: 'code_block'; lang: string; code: string; closed: boolean };

export function parseInlineTokens(line: string): InlineToken[] {
  const tokens: InlineToken[] = [];
  let cursor = 0;
  const pattern = /(`[^`]+`|\*\*[^*]+\*\*)/g;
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
    }
    cursor = match.index + hit.length;
  }

  if (cursor < line.length) {
    tokens.push({ type: 'text', value: line.slice(cursor) });
  }
  return tokens;
}

/**
 * Deterministic lightweight Markdown parser supporting streaming unclosed fenced code blocks
 * (` ```lang ... `) with zero external dependencies and zero `dangerouslySetInnerHTML`.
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

    const headingMatch = /^(#{1,3})\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      flushParagraph();
      const level = Math.min(3, headingMatch[1]?.length ?? 1) as 1 | 2 | 3;
      segments.push({ type: 'heading', level, text: headingMatch[2] ?? '' });
      i += 1;
      continue;
    }

    if (/^[-*]\s+/.test(trimmed)) {
      flushParagraph();
      const items: InlineToken[][] = [];
      while (i < lines.length) {
        const cur = (lines[i] ?? '').trim();
        const itemMatch = /^[-*]\s+(.+)$/.exec(cur);
        if (!itemMatch) break;
        items.push(parseInlineTokens(itemMatch[1] ?? ''));
        i += 1;
      }
      segments.push({ type: 'list', ordered: false, items });
      continue;
    }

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
