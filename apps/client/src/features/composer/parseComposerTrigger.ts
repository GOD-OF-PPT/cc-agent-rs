import type { ContextMention } from '../../bridge/generated';
import type { ComposerTrigger } from './composerTypes';

export interface ParsedLineRange {
  pathQuery: string;
  startLine: number | null;
  endLine: number | null;
}

export function parseMentionRangeSuffix(raw: string): ParsedLineRange {
  const colonIdx = raw.lastIndexOf(':');
  if (colonIdx <= 0) {
    return { pathQuery: raw, startLine: null, endLine: null };
  }
  const pathPart = raw.slice(0, colonIdx);
  const rangePart = raw.slice(colonIdx + 1).trim();
  if (!rangePart) {
    return { pathQuery: raw, startLine: null, endLine: null };
  }

  const rangeMatch = /^[Ll]?(\d+)(?:-([Ll]?(\d+))?)?$/.exec(rangePart);
  if (!rangeMatch) {
    return { pathQuery: raw, startLine: null, endLine: null };
  }

  const start = Number.parseInt(rangeMatch[1] ?? '0', 10);
  if (!Number.isFinite(start) || start <= 0) {
    return { pathQuery: raw, startLine: null, endLine: null };
  }
  const endRaw = rangeMatch[3];
  if (endRaw !== undefined) {
    const end = Number.parseInt(endRaw, 10);
    if (!Number.isFinite(end) || end <= 0) {
      return { pathQuery: pathPart, startLine: start, endLine: null };
    }
    return { pathQuery: pathPart, startLine: start, endLine: Math.max(start, end) };
  }
  if (rangePart.endsWith('-')) {
    return { pathQuery: pathPart, startLine: start, endLine: null };
  }
  return { pathQuery: pathPart, startLine: start, endLine: start };
}

/**
 * Pure deterministic Composer `@` / `/` trigger parser (`S-12` §三 & `CS-06`).
 * Strictly returns `null` whenever `isComposing === true` so Chinese IME composition never
 * opens or filters completion popovers.
 */
export function parseComposerTrigger(
  text: string,
  caretIndex: number,
  isComposing: boolean,
): ComposerTrigger | null {
  if (isComposing) return null;
  const clampedCaret = Math.max(0, Math.min(caretIndex, text.length));
  const beforeCaret = text.slice(0, clampedCaret);

  // 1. Line-start `/` slash trigger (`S-12` §14 & §三 row 2)
  const slashMatch = /(^|\n)\/([^\s/]*)$/.exec(beforeCaret);
  if (slashMatch) {
    const prefixLen = slashMatch[1]?.length ?? 0;
    const startIndex = (slashMatch.index ?? 0) + prefixLen;
    return {
      kind: 'slash',
      startIndex,
      endIndex: clampedCaret,
      query: slashMatch[2] ?? '',
    };
  }

  // 2. `@` mention trigger (start of text or preceded by whitespace / opening bracket)
  const mentionMatch = /(^|[\s([{"'（【])@([^\s@]*)$/.exec(beforeCaret);
  if (mentionMatch) {
    const prefixLen = mentionMatch[1]?.length ?? 0;
    const startIndex = (mentionMatch.index ?? 0) + prefixLen;
    const rawQuery = mentionMatch[2] ?? '';
    const { pathQuery, startLine, endLine } = parseMentionRangeSuffix(rawQuery);
    return {
      kind: 'mention',
      startIndex,
      endIndex: clampedCaret,
      rawQuery,
      pathQuery,
      startLine,
      endLine,
    };
  }

  return null;
}

export function replaceComposerTriggerRange(
  text: string,
  trigger: ComposerTrigger,
  replacement = '',
): { nextText: string; nextCaret: number } {
  const before = text.slice(0, trigger.startIndex);
  const after = text.slice(trigger.endIndex);
  const nextText = `${before}${replacement}${after}`;
  return {
    nextText,
    nextCaret: before.length + replacement.length,
  };
}

export function formatMentionRangeLabel(mention: ContextMention): string {
  if (mention.startLine === null || mention.startLine === undefined) {
    return '';
  }
  if (
    mention.endLine !== null &&
    mention.endLine !== undefined &&
    mention.endLine !== mention.startLine
  ) {
    return `:L${mention.startLine}-${mention.endLine}`;
  }
  return `:L${mention.startLine}`;
}

export function mentionIdentityKey(mention: ContextMention): string {
  return `${mention.isDir ? 'dir' : 'file'}:${mention.relPath}:${mention.startLine ?? ''}-${mention.endLine ?? ''}`;
}
