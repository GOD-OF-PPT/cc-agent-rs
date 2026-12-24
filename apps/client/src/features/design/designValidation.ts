import type { AppError, AssetState, RoleSlot, TaskAssetSummary } from '../../bridge/generated';
import {
  formatHarnessShortLabel,
  formatTeamRoleShort,
  isStructuredAppError,
} from '../team/teamValidation';

export { formatHarnessShortLabel, formatTeamRoleShort, isStructuredAppError };

export const DESIGN_PROMPT_MIN_CHARS = 4;
export const DESIGN_MAX_BYTES = 10 * 1024 * 1024;
export const DESIGN_VIRTUAL_THRESHOLD = 50;
export const DESIGN_ALLOWED_MIMES = [
  'image/png',
  'image/jpeg',
  'image/webp',
] as const;

export type DesignAllowedMime = (typeof DESIGN_ALLOWED_MIMES)[number];

export const CODEX_UNAVAILABLE_FALLBACK_COPY =
  '宿主机 Codex 订阅未登录或生图配额已耗尽，可直接上传本地参考设计稿继续下游实施';

export function isDesignAllowedMime(mime: string): mime is DesignAllowedMime {
  return (
    mime === 'image/png' ||
    mime === 'image/jpeg' ||
    mime === 'image/webp'
  );
}

export function validateDesignPrompt(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed.length < DESIGN_PROMPT_MIN_CHARS) {
    return '请描述需要生成的界面布局与交互要素';
  }
  return null;
}

export function validateDesignUploadFile(
  file: Pick<File, 'type' | 'size' | 'name'>,
):
  | { ok: true; mime: DesignAllowedMime }
  | { ok: false; code: 'UNSUPPORTED_ASSET_MIME' | 'ASSET_TOO_LARGE'; summary: string } {
  const normalizedType = file.type.trim().toLowerCase();
  if (!isDesignAllowedMime(normalizedType)) {
    return {
      ok: false,
      code: 'UNSUPPORTED_ASSET_MIME',
      summary: '仅支持上传 PNG、JPEG 或 WebP 格式的参考设计稿',
    };
  }
  if (file.size <= 0 || file.size > DESIGN_MAX_BYTES) {
    return {
      ok: false,
      code: 'ASSET_TOO_LARGE',
      summary: '参考设计稿体积超过 10 MiB 硬上限，请压缩后重新上传',
    };
  }
  return { ok: true, mime: normalizedType };
}

export function isCodexUnavailableError(err: AppError | null): boolean {
  if (!err) return false;
  return (
    err.code === 'HARNESS_NOT_INSTALLED' ||
    err.code === 'HARNESS_AUTH_EXPIRED' ||
    err.code === 'RATE_LIMIT_EXHAUSTED'
  );
}

export function formatAssetStateMeta(state: AssetState): {
  label: string;
  tone: 'warning' | 'success' | 'neutral';
} {
  switch (state) {
    case 'pending':
      return { label: '待审阅', tone: 'warning' };
    case 'adopted':
      return { label: '已采用', tone: 'success' };
    case 'rejected':
      return { label: '已淘汰', tone: 'neutral' };
    case 'ready':
      return { label: '已就绪', tone: 'neutral' };
  }
}

export function isLocalReferenceMockup(
  asset: Pick<TaskAssetSummary, 'relPath'> & { role?: RoleSlot },
): boolean {
  if (
    asset.role &&
    typeof asset.role === 'object' &&
    'custom' in asset.role &&
    asset.role.custom === 'local_reference'
  ) {
    return true;
  }
  return asset.relPath.includes('/input-') || asset.relPath.startsWith('input-');
}

export function formatAssetSourceBadge(
  asset: Pick<TaskAssetSummary, 'role' | 'relPath'>,
): { label: string; isCodeToken: boolean } {
  if (isLocalReferenceMockup(asset)) {
    return { label: '本地参考图', isCodeToken: false };
  }
  if (asset.role === 'designer') {
    return { label: 'Designer', isCodeToken: true };
  }
  if (asset.role === 'orchestrator') {
    return { label: 'Orchestrator', isCodeToken: true };
  }
  return { label: formatTeamRoleShort(asset.role), isCodeToken: false };
}

export function formatAssetOriginMethod(
  asset: Pick<TaskAssetSummary, 'relPath'> & { role?: RoleSlot },
): string {
  return isLocalReferenceMockup(asset) ? '本地参考图' : 'Codex 订阅生成';
}

export function safeImageDimensions(asset: {
  width: number;
  height: number;
}): { width: number; height: number; hasKnownDims: boolean } {
  if (asset.width > 0 && asset.height > 0) {
    return { width: asset.width, height: asset.height, hasKnownDims: true };
  }
  return { width: 1440, height: 900, hasKnownDims: false };
}

export function formatDimensionsText(width: number, height: number): string {
  if (width > 0 && height > 0) {
    return `${width} × ${height}`;
  }
  return '尺寸待解析';
}

export function formatByteSize(byteLen: number): string {
  if (!Number.isFinite(byteLen) || byteLen <= 0) return '—';
  if (byteLen < 1024) return `${byteLen} B`;
  if (byteLen < 1024 * 1024) return `${(byteLen / 1024).toFixed(1)} KiB`;
  return `${(byteLen / (1024 * 1024)).toFixed(2)} MiB`;
}

export function shortBlake3(blake3Hex: string): string {
  return blake3Hex.slice(0, 10);
}

export function formatDesignStatusSummary(
  asset: Pick<TaskAssetSummary, 'state' | 'width' | 'height' | 'relPath'> & {
    role?: RoleSlot;
  },
): string {
  const dims = formatDimensionsText(asset.width, asset.height);
  const origin = formatAssetOriginMethod(asset);
  switch (asset.state) {
    case 'pending':
      return `待审阅 · ${dims} · ${origin}`;
    case 'adopted':
      return '已采用 · 将自动以 ACP 原图块注入下游实施者';
    case 'rejected':
      return `已淘汰 · ${dims} · 原文件仍保留于工作区，随时可重新采用`;
    case 'ready':
      return `已就绪 · ${dims} · ${origin}`;
  }
}

export function isDesignRoleAllowed(role: RoleSlot): boolean {
  return role === 'designer' || role === 'orchestrator';
}

const DESIGN_PROMPT_DRAFT_KEY_PREFIX = 'cc-agent-design-prompt:';

export function readDesignPromptDraft(hostId: string, taskId: string): string {
  try {
    return localStorage.getItem(`${DESIGN_PROMPT_DRAFT_KEY_PREFIX}${hostId}:${taskId}`) ?? '';
  } catch {
    return '';
  }
}

export function writeDesignPromptDraft(hostId: string, taskId: string, value: string): void {
  try {
    const key = `${DESIGN_PROMPT_DRAFT_KEY_PREFIX}${hostId}:${taskId}`;
    if (value.length === 0) {
      localStorage.removeItem(key);
    } else {
      localStorage.setItem(key, value);
    }
  } catch {
    // Ignore restricted storage mode
  }
}
