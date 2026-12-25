import type { AppError } from '../../bridge/generated';
import { clearAllPwaIndexedDbStores } from '../../bridge/wasm-worker/idb-backend';
import { createSafeBroadcastChannel } from '../native-shell/nativeShellModel';

/** Strictly Client-Local WebAuthn / Face ID biometric lock config key (`S-32` §五, never synced to Host/Relay). */
export const BIOMETRIC_LOCK_STORAGE_KEY = 'cc-agent-biometric-lock-v1';

/** Persisted Client-Local lock shield flag for cross-window sync (`PairingWorkspaceView` <-> `?window=quick-approval`). */
export const BIOMETRIC_LOCKED_STATE_KEY = 'cc-agent-biometric-locked-v1';

/** Cross-window BroadcastChannel name synchronizing biometric config, lock shield, and local vault resets. */
export const BIOMETRIC_LOCK_BROADCAST_CHANNEL = 'cc-agent-biometric-lock-channel';

/** Same-window custom event dispatched whenever local biometric config or lock state changes. */
export const BIOMETRIC_LOCK_SYNC_EVENT = 'cc-biometric-lock-changed';

export type BiometricAutoLockTimeoutSec = 0 | 60 | 300;

export interface BiometricLockConfig {
  enabled: boolean;
  credentialId: string | null;
  timeoutSec: BiometricAutoLockTimeoutSec;
  registeredAtMs: number | null;
  authenticatorLabel: string;
}

export interface BiometricCrossWindowUpdate {
  config?: BiometricLockConfig;
  locked?: boolean;
  vaultReset?: boolean;
}

export interface WebAuthnMockAdapter {
  isSupported(): boolean | Promise<boolean>;
  register(signal?: AbortSignal): Promise<{ credentialId: string; authenticatorLabel?: string }>;
  verify(credentialId: string, signal?: AbortSignal): Promise<void>;
}

/**
 * Q1 Zero-Prod-Leak Gate: WebAuthn mock adapter hook is strictly stripped to 0 bytes in
 * production builds (`import.meta.env.DEV === false && VITE_CC_LAB !== '1'`).
 */
const WEBAUTHN_MOCK_ALLOWED = import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1';

const WINDOW_INSTANCE_ID = `bio-${
  typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID().slice(0, 8)
    : Math.random().toString(36).slice(2, 10)
}`;

type BiometricChannelMessage =
  | { type: 'lock_state'; senderId: string; locked: boolean }
  | { type: 'config_changed'; senderId: string; config: BiometricLockConfig }
  | { type: 'vault_reset'; senderId: string };

function postBiometricChannelMessage(msg: BiometricChannelMessage): void {
  const ch = createSafeBroadcastChannel(BIOMETRIC_LOCK_BROADCAST_CHANNEL);
  if (!ch) return;
  try {
    ch.postMessage(msg);
  } catch {
    // Ignore restricted/private browser contexts without BroadcastChannel
  } finally {
    ch.close();
  }
}

function getDevWebAuthnMock(): WebAuthnMockAdapter | null {
  if (!WEBAUTHN_MOCK_ALLOWED || typeof window === 'undefined') {
    return null;
  }
  const adapter = (
    window as unknown as { __CC_WEBAUTHN_MOCK__?: WebAuthnMockAdapter }
  ).__CC_WEBAUTHN_MOCK__;
  return adapter ?? null;
}

export function detectBiometricLabel(): string {
  if (typeof navigator === 'undefined') return '生物识别';
  const ua = navigator.userAgent ?? '';
  if (/iPhone|iPad/i.test(ua)) return 'Face ID / Touch ID';
  if (/Macintosh|Mac OS X/i.test(ua)) return 'Touch ID / Face ID';
  return '本机生物识别';
}

export function defaultBiometricLockConfig(): BiometricLockConfig {
  return {
    enabled: false,
    credentialId: null,
    timeoutSec: 60,
    registeredAtMs: null,
    authenticatorLabel: detectBiometricLabel(),
  };
}

export function readBiometricLockConfig(): BiometricLockConfig {
  const fallback = defaultBiometricLockConfig();
  if (typeof localStorage === 'undefined') return fallback;
  try {
    const raw = localStorage.getItem(BIOMETRIC_LOCK_STORAGE_KEY);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<BiometricLockConfig>;
    const timeoutSec: BiometricAutoLockTimeoutSec =
      parsed.timeoutSec === 0 || parsed.timeoutSec === 60 || parsed.timeoutSec === 300
        ? parsed.timeoutSec
        : 60;
    return {
      enabled:
        Boolean(parsed.enabled) &&
        typeof parsed.credentialId === 'string' &&
        parsed.credentialId.length > 0,
      credentialId: typeof parsed.credentialId === 'string' ? parsed.credentialId : null,
      timeoutSec,
      registeredAtMs: typeof parsed.registeredAtMs === 'number' ? parsed.registeredAtMs : null,
      authenticatorLabel:
        typeof parsed.authenticatorLabel === 'string' && parsed.authenticatorLabel.trim().length > 0
          ? parsed.authenticatorLabel
          : fallback.authenticatorLabel,
    };
  } catch {
    return fallback;
  }
}

/**
 * Reads persisted Client-Local lock shield status so secondary windows (`?window=quick-approval`)
 * opening while the main window is locked immediately boot behind the privacy shield.
 */
export function readBiometricLockedState(): boolean {
  const cfg = readBiometricLockConfig();
  if (!cfg.enabled || !cfg.credentialId) return false;
  if (typeof localStorage === 'undefined') return false;
  try {
    return localStorage.getItem(BIOMETRIC_LOCKED_STATE_KEY) === 'true';
  } catch {
    return false;
  }
}

export function writeBiometricLockConfig(config: BiometricLockConfig): void {
  if (typeof localStorage !== 'undefined') {
    try {
      localStorage.setItem(BIOMETRIC_LOCK_STORAGE_KEY, JSON.stringify(config));
      if (!config.enabled || !config.credentialId) {
        localStorage.removeItem(BIOMETRIC_LOCKED_STATE_KEY);
      }
    } catch {
      // Restricted browser storage modes degrade gracefully to in-memory state
    }
  }
  if (typeof window !== 'undefined') {
    window.dispatchEvent(
      new CustomEvent<BiometricCrossWindowUpdate>(BIOMETRIC_LOCK_SYNC_EVENT, {
        detail: {
          config,
          locked: !config.enabled ? false : undefined,
        },
      }),
    );
  }
  postBiometricChannelMessage({
    type: 'config_changed',
    senderId: WINDOW_INSTANCE_ID,
    config,
  });
}

export function clearBiometricLockConfig(opts?: { vaultReset?: boolean }): void {
  if (typeof localStorage !== 'undefined') {
    try {
      localStorage.removeItem(BIOMETRIC_LOCK_STORAGE_KEY);
      localStorage.removeItem(BIOMETRIC_LOCKED_STATE_KEY);
    } catch {
      // Ignore restricted storage errors
    }
  }
  const resetConfig = defaultBiometricLockConfig();
  if (typeof window !== 'undefined') {
    window.dispatchEvent(
      new CustomEvent<BiometricCrossWindowUpdate>(BIOMETRIC_LOCK_SYNC_EVENT, {
        detail: {
          config: resetConfig,
          locked: false,
          vaultReset: Boolean(opts?.vaultReset),
        },
      }),
    );
  }
  if (opts?.vaultReset) {
    postBiometricChannelMessage({ type: 'vault_reset', senderId: WINDOW_INSTANCE_ID });
  } else {
    postBiometricChannelMessage({
      type: 'config_changed',
      senderId: WINDOW_INSTANCE_ID,
      config: resetConfig,
    });
  }
}

export function broadcastBiometricLockedState(locked: boolean): void {
  if (typeof localStorage !== 'undefined') {
    try {
      if (locked) {
        localStorage.setItem(BIOMETRIC_LOCKED_STATE_KEY, 'true');
      } else {
        localStorage.removeItem(BIOMETRIC_LOCKED_STATE_KEY);
      }
    } catch {
      // Ignore restricted storage errors
    }
  }
  if (typeof window !== 'undefined') {
    window.dispatchEvent(
      new CustomEvent<BiometricCrossWindowUpdate>(BIOMETRIC_LOCK_SYNC_EVENT, {
        detail: { locked },
      }),
    );
  }
  postBiometricChannelMessage({
    type: 'lock_state',
    senderId: WINDOW_INSTANCE_ID,
    locked,
  });
}

/**
 * Subscribes to same-window CustomEvent, cross-tab `storage`, and cross-window `BroadcastChannel`
 * updates so main workspace and standalone Quick Approval windows lock/unlock/reset atomically.
 */
export function subscribeBiometricCrossWindowSync(
  onUpdate: (update: BiometricCrossWindowUpdate) => void,
): () => void {
  const onSyncEvent = (evt: Event) => {
    const detail = (evt as CustomEvent<BiometricCrossWindowUpdate>).detail;
    if (detail) onUpdate(detail);
  };

  const onStorage = (evt: StorageEvent) => {
    if (evt.key === BIOMETRIC_LOCK_STORAGE_KEY || evt.key === null) {
      const next = readBiometricLockConfig();
      onUpdate({
        config: next,
        locked: next.enabled ? readBiometricLockedState() : false,
      });
    } else if (evt.key === BIOMETRIC_LOCKED_STATE_KEY) {
      onUpdate({ locked: readBiometricLockedState() });
    }
  };

  const channel = createSafeBroadcastChannel(BIOMETRIC_LOCK_BROADCAST_CHANNEL);
  if (channel) {
    channel.onmessage = (evt: MessageEvent<unknown>) => {
      const msg = evt.data as Partial<BiometricChannelMessage> | null;
      if (!msg || msg.senderId === WINDOW_INSTANCE_ID) return;
      if (msg.type === 'lock_state' && typeof msg.locked === 'boolean') {
        onUpdate({ config: readBiometricLockConfig(), locked: msg.locked });
      } else if (msg.type === 'config_changed' && msg.config) {
        onUpdate({
          config: msg.config,
          locked: msg.config.enabled ? undefined : false,
        });
      } else if (msg.type === 'vault_reset') {
        onUpdate({
          config: defaultBiometricLockConfig(),
          locked: false,
          vaultReset: true,
        });
      }
    };
  }

  if (typeof window !== 'undefined') {
    window.addEventListener(BIOMETRIC_LOCK_SYNC_EVENT, onSyncEvent);
    window.addEventListener('storage', onStorage);
  }

  return () => {
    if (typeof window !== 'undefined') {
      window.removeEventListener(BIOMETRIC_LOCK_SYNC_EVENT, onSyncEvent);
      window.removeEventListener('storage', onStorage);
    }
    try {
      channel?.close();
    } catch {
      // Ignore close errors
    }
  };
}

export function makeWebAuthnUnsupportedError(): AppError {
  return {
    code: 'WEBAUTHN_UNSUPPORTED',
    hostId: null,
    harness: null,
    summary: '当前浏览器环境不支持本机 Face ID / 生物识别锁屏',
    recovery: { kind: 'dismiss', label: '关闭此提示' },
  };
}

export function makeWebAuthnVerificationFailedError(): AppError {
  return {
    code: 'WEBAUTHN_VERIFICATION_FAILED',
    hostId: null,
    harness: null,
    summary: '生物识别验证未完成，请重试或检查系统 Face ID 权限',
    recovery: { kind: 'retry_biometric', label: '重试生物识别解锁' },
  };
}

export function isStructuredWebAuthnError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function bytesToBase64Url(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]!);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
}

function base64UrlToBytes(input: string): Uint8Array {
  const padded = input
    .replace(/-/g, '+')
    .replace(/_/g, '/')
    .padEnd(Math.ceil(input.length / 4) * 4, '=');
  const binary = atob(padded);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

function randomBytes(len: number): Uint8Array {
  const buf = new Uint8Array(len);
  if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
    crypto.getRandomValues(buf);
  } else {
    for (let i = 0; i < len; i += 1) {
      buf[i] = (Date.now() + i * 31) & 0xff;
    }
  }
  return buf;
}

export async function checkPlatformAuthenticatorSupported(): Promise<boolean> {
  const mock = getDevWebAuthnMock();
  if (mock) {
    try {
      return Boolean(await mock.isSupported());
    } catch {
      return false;
    }
  }
  if (
    typeof window === 'undefined' ||
    typeof window.PublicKeyCredential === 'undefined' ||
    typeof navigator === 'undefined' ||
    !navigator.credentials ||
    typeof navigator.credentials.create !== 'function' ||
    typeof navigator.credentials.get !== 'function'
  ) {
    return false;
  }
  if (
    typeof window.PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable !== 'function'
  ) {
    return false;
  }
  try {
    return await window.PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable();
  } catch {
    return false;
  }
}

export async function registerLocalBiometricCredential(
  signal?: AbortSignal,
): Promise<{ credentialId: string; authenticatorLabel: string }> {
  const supported = await checkPlatformAuthenticatorSupported();
  if (!supported) {
    throw makeWebAuthnUnsupportedError();
  }

  const mock = getDevWebAuthnMock();
  if (mock) {
    try {
      const res = await mock.register(signal);
      if (!res?.credentialId) {
        throw makeWebAuthnVerificationFailedError();
      }
      return {
        credentialId: res.credentialId,
        authenticatorLabel: res.authenticatorLabel || detectBiometricLabel(),
      };
    } catch (err) {
      if (isStructuredWebAuthnError(err)) throw err;
      throw makeWebAuthnVerificationFailedError();
    }
  }

  try {
    const challenge = randomBytes(32);
    const userId = randomBytes(16);
    const cred = await navigator.credentials.create({
      signal,
      publicKey: {
        challenge: challenge.buffer as ArrayBuffer,
        rp: { name: 'CC-Agent Local Vault' },
        user: {
          id: userId.buffer as ArrayBuffer,
          name: 'cc-agent-local-device',
          displayName: 'CC-Agent 本机设备',
        },
        pubKeyCredParams: [
          { type: 'public-key', alg: -7 },
          { type: 'public-key', alg: -257 },
        ],
        authenticatorSelection: {
          authenticatorAttachment: 'platform',
          userVerification: 'required',
          residentKey: 'preferred',
        },
        timeout: 60_000,
      },
    });
    if (!cred || cred.type !== 'public-key') {
      throw makeWebAuthnVerificationFailedError();
    }
    const pkCred = cred as PublicKeyCredential;
    const rawId = new Uint8Array(pkCred.rawId);
    return {
      credentialId: bytesToBase64Url(rawId),
      authenticatorLabel: detectBiometricLabel(),
    };
  } catch (err) {
    if (isStructuredWebAuthnError(err)) throw err;
    throw makeWebAuthnVerificationFailedError();
  }
}

export async function verifyLocalBiometricCredential(
  credentialId: string,
  signal?: AbortSignal,
): Promise<void> {
  const supported = await checkPlatformAuthenticatorSupported();
  if (!supported) {
    throw makeWebAuthnUnsupportedError();
  }

  const mock = getDevWebAuthnMock();
  if (mock) {
    try {
      await mock.verify(credentialId, signal);
      return;
    } catch (err) {
      if (isStructuredWebAuthnError(err)) throw err;
      throw makeWebAuthnVerificationFailedError();
    }
  }

  try {
    const challenge = randomBytes(32);
    const idBytes = base64UrlToBytes(credentialId);
    const assertion = await navigator.credentials.get({
      signal,
      publicKey: {
        challenge: challenge.buffer as ArrayBuffer,
        allowCredentials: [
          {
            type: 'public-key',
            id: idBytes.buffer as ArrayBuffer,
          },
        ],
        userVerification: 'required',
        timeout: 60_000,
      },
    });
    if (!assertion) {
      throw makeWebAuthnVerificationFailedError();
    }
  } catch (err) {
    if (isStructuredWebAuthnError(err)) throw err;
    throw makeWebAuthnVerificationFailedError();
  }
}

/**
 * Zero-dead-end local vault escape hatch (`S-32` §三): clears local biometric lock config,
 * paired host keys, offline queue metadata, and drafts so the user returns cleanly to initial pairing.
 */
export function clearLocalDeviceCacheForReset(): void {
  if (typeof localStorage !== 'undefined') {
    try {
      const keysToRemove: string[] = [];
      for (let i = 0; i < localStorage.length; i += 1) {
        const key = localStorage.key(i);
        if (
          key &&
          (key.startsWith('cc-agent-') || key.startsWith('cc-agent:')) &&
          key !== 'cc-agent-theme' &&
          key !== 'cc-agent-theme-pref'
        ) {
          keysToRemove.push(key);
        }
      }
      for (const key of keysToRemove) {
        localStorage.removeItem(key);
      }
    } catch {
      // Ignore restricted storage errors
    }
  }
  void clearAllPwaIndexedDbStores();
  clearBiometricLockConfig({ vaultReset: true });
}
