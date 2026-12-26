/**
 * Pairing input validation & formatting helpers aligned 1:1 with `cc-engine::pairing::decode_pairing_uri`
 * & `S-04` §2–§3 (`FD-6` §6.1).
 * Supports:
 * - 8-char Crockford Base32 short code (case-insensitive, optional hyphens/spaces, e.g. `4K9M-7P2X`)
 * - Strict full-network `cc-agent://pair?v=2&host_id=...&alias=...&ek=<64hex>&xk=<64hex>&slot=...&token=<8b32>&exp=<i64>` URI
 */

const CROCKFORD_B32_RE = /^[0-9ABCDEFGHJKMNPQRSTVWXYZ]{8}$/;
const HEX_64_RE = /^[0-9a-fA-F]{64}$/;
const ALL_ZERO_64 = '0'.repeat(64);
const INT_RE = /^\d+$/;

export interface ParsedPairingInput {
  kind: 'short_code' | 'uri';
  normalizedToken: string;
  hostId?: string;
  hostAlias?: string;
  pairingSlotId?: string;
  hostEd25519PubHex?: string;
  hostX25519PubHex?: string;
  relayUrl?: string;
  irohNodeId?: string;
  lanAddrs?: string[];
  expiresAtMs?: number;
}

export interface PairingValidationResult {
  valid: boolean;
  error: string | null;
  parsed?: ParsedPairingInput;
}

const INVALID_PAIRING_MSG = '请输入 8 位短配对码或完整 cc-agent://pair 链接';

export function normalizeShortCode(raw: string): string {
  return raw
    .trim()
    .toUpperCase()
    .replace(/[\s-]+/g, '');
}

function decodePercentStrict(raw: string): string | null {
  try {
    return decodeURIComponent(raw.replace(/\+/g, ' '));
  } catch {
    return null;
  }
}

export function validatePairingCodeOrUri(raw: string): PairingValidationResult {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { valid: false, error: INVALID_PAIRING_MSG };
  }

  if (trimmed.includes('://')) {
    // Must match backend `cc-engine::decode_pairing_uri` 1:1: exact `cc-agent://pair?` prefix, no `#fragment`
    if (!trimmed.startsWith('cc-agent://pair?') || trimmed.includes('#')) {
      return { valid: false, error: INVALID_PAIRING_MSG };
    }

    const queryStr = trimmed.slice('cc-agent://pair?'.length);
    if (!queryStr) {
      return { valid: false, error: INVALID_PAIRING_MSG };
    }

    const params = new Map<string, string>();
    for (const pair of queryStr.split('&')) {
      if (!pair) continue;
      const eqIdx = pair.indexOf('=');
      if (eqIdx <= 0) {
        return { valid: false, error: INVALID_PAIRING_MSG };
      }
      const key = pair.slice(0, eqIdx);
      const decodedVal = decodePercentStrict(pair.slice(eqIdx + 1));
      if (decodedVal === null || params.has(key)) {
        return { valid: false, error: INVALID_PAIRING_MSG };
      }
      params.set(key, decodedVal);
    }

    const version = params.get('v');
    const hostId = params.get('host_id')?.trim() ?? '';
    const hostAlias = params.get('alias')?.trim() ?? '';
    const ek = params.get('ek')?.trim() ?? '';
    const xk = params.get('xk')?.trim() ?? '';
    const slot = params.get('slot')?.trim() ?? '';
    const token = normalizeShortCode(params.get('token') ?? '');
    const exp = params.get('exp')?.trim() ?? '';

    const validKeys =
      HEX_64_RE.test(ek) &&
      ek !== ALL_ZERO_64 &&
      HEX_64_RE.test(xk) &&
      xk !== ALL_ZERO_64;

    if (
      version !== '2' ||
      !hostId ||
      !hostAlias ||
      !validKeys ||
      !slot ||
      !CROCKFORD_B32_RE.test(token) ||
      !INT_RE.test(exp)
    ) {
      return { valid: false, error: INVALID_PAIRING_MSG };
    }

    const lan = params.get('lan');
    let lanAddrs: string[] | undefined;
    if (lan !== undefined && lan.length > 0) {
      const split = lan.split(',').map((entry) => entry.trim());
      if (split.some((entry) => entry.length === 0)) {
        return { valid: false, error: INVALID_PAIRING_MSG };
      }
      lanAddrs = split;
    }

    const relayRaw = params.get('relay')?.trim();
    const irohRaw = params.get('iroh')?.trim();
    const expiresAtMs = Number(exp);

    return {
      valid: true,
      error: null,
      parsed: {
        kind: 'uri',
        normalizedToken: token,
        hostId,
        hostAlias,
        pairingSlotId: slot,
        hostEd25519PubHex: ek.toLowerCase(),
        hostX25519PubHex: xk.toLowerCase(),
        relayUrl: relayRaw && relayRaw.length > 0 ? relayRaw : undefined,
        irohNodeId: irohRaw && irohRaw.length > 0 ? irohRaw : undefined,
        lanAddrs,
        expiresAtMs: Number.isFinite(expiresAtMs) ? expiresAtMs : undefined,
      },
    };
  }

  const shortCode = normalizeShortCode(trimmed);
  if (!CROCKFORD_B32_RE.test(shortCode)) {
    return { valid: false, error: INVALID_PAIRING_MSG };
  }

  return {
    valid: true,
    error: null,
    parsed: {
      kind: 'short_code',
      normalizedToken: shortCode,
    },
  };
}

export function validateDeviceAlias(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return '请为当前设备输入一个便于识别的别名';
  }
  if (trimmed.length > 48) {
    return '设备别名请控制在 48 个字符以内';
  }
  return null;
}

export function formatSasCodeGrouped(rawSixDigits: string): string {
  const digits = rawSixDigits.replace(/\D/g, '').slice(0, 6);
  if (digits.length !== 6) return rawSixDigits;
  return `${digits.slice(0, 3)} ${digits.slice(3, 6)}`;
}

export function formatCountdownMmSs(remainingMs: number): string {
  const clamped = Math.max(0, Math.ceil(remainingMs / 1000));
  const mins = Math.floor(clamped / 60);
  const secs = clamped % 60;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}
