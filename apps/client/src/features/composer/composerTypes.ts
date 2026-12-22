import type { ContextMention } from '../../bridge/generated';

export const MAX_MENTIONS = 10;
export const MAX_IMAGE_ATTACHMENTS = 4;
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
export const ALLOWED_IMAGE_MIMES = ['image/png', 'image/jpeg', 'image/webp'] as const;

export type AllowedImageMime = (typeof ALLOWED_IMAGE_MIMES)[number];

export interface DraftImageAttachment {
  id: string;
  name: string;
  mime: AllowedImageMime;
  byteLen: number;
  status: 'uploading' | 'ready' | 'error';
  progressPct: number;
  blake3Hex: string | null;
  relPath: string | null;
  previewUrl: string | null;
  errorMessage: string | null;
  /** Retained in memory for one-click `[重试上传]` if chunked upload is interrupted. */
  file?: File;
}

export interface PersistedImageAttachment {
  id: string;
  name: string;
  mime: AllowedImageMime;
  byteLen: number;
  blake3Hex: string;
  relPath: string;
}

export interface ScopedComposerDraftMeta {
  mentions: ContextMention[];
  attachments: PersistedImageAttachment[];
  updatedAtMs: number;
}

export type ComposerTrigger =
  | {
      kind: 'mention';
      startIndex: number;
      endIndex: number;
      rawQuery: string;
      pathQuery: string;
      startLine: number | null;
      endLine: number | null;
    }
  | {
      kind: 'slash';
      startIndex: number;
      endIndex: number;
      query: string;
    };

export function isAllowedImageMime(mime: string): mime is AllowedImageMime {
  const lower = mime.trim().toLowerCase();
  return (
    lower === 'image/png' ||
    lower === 'image/jpeg' ||
    lower === 'image/webp'
  );
}
