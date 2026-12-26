import type { AppError } from './generated';
import type { PwaWasmCryptoRuntime, PwaWasmSessionCipherHandle } from './live-bridge';

/**
 * Raw ES module shape emitted by `cc-wasm-gen` (`wasm-bindgen --target web`) for `cc-client-wasm`.
 */
export interface RawWasmBindgenModule {
  default: (
    moduleOrPath?:
      | string
      | URL
      | Response
      | BufferSource
      | WebAssembly.Module
      | { module_or_path: string | URL | Response | BufferSource | WebAssembly.Module },
  ) => Promise<unknown>;
  protocol_major: () => number;
  sas_tag?: () => string;
  generate_device_identity_json: () => string;
  x25519_ecdh_shared_secret: (clientX25519SeedHex: string, peerX25519PubHex: string) => string;
  derive_sas_code: (
    hostEd25519Hex: string,
    clientEd25519Hex: string,
    sharedSecretHex: string,
  ) => string;
  WasmSessionCipher: new (sessionKeyHex: string) => PwaWasmSessionCipherHandle;
  encode_relay_subscribe_client: (targetEd25519Hex: string, sinceSeq: number) => Uint8Array;
  encode_relay_mailbox_revoke: (
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    cmdIdStr: string,
    nowMs: number,
  ) => Uint8Array;
  decode_relay_revoke_ack_json: (packetBytes: Uint8Array) => string;
  encode_relay_wss_handshake_packet: (
    hostX25519Hex: string,
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    reqId: number,
    clientMinor: number,
  ) => Uint8Array;
  encode_relay_wss_command_packet: (
    hostX25519Hex: string,
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    reqId: number,
    clientMinor: number,
    envelopeJson: string,
  ) => Uint8Array;
  decode_relay_wss_rpc_reply_json: (
    clientX25519SeedHex: string,
    packetBytes: Uint8Array,
  ) => string;
  encode_relay_mailbox_enqueue_packet: (
    hostX25519Hex: string,
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    envelopeJson: string,
    nowMs: number,
  ) => Uint8Array;
  redact_text?: (input: string) => string;
}

interface BootstrapWindow extends Window {
  __TAURI_INTERNALS__?: unknown;
  __CC_WASM_RUNTIME__?: PwaWasmCryptoRuntime;
  __CC_FORCE_PWA_WASM_BOOTSTRAP__?: boolean;
  __CC_WASM_MODULE_LOADER__?: () => Promise<RawWasmBindgenModule>;
}

export interface EnsurePwaWasmOptions {
  forceReload?: boolean;
  loader?: () => Promise<RawWasmBindgenModule>;
  skipServiceWorker?: boolean;
}

const EXPECTED_PROTOCOL_MAJOR = 2;
const TEST_HOOKS_ALLOWED = import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1';

let bootstrapGen = 0;
let inflightBootstrap: Promise<PwaWasmCryptoRuntime> | null = null;
let swRegistered = false;

export function makeWasmRuntimeUnavailableError(detail?: string): AppError {
  const base = '浏览器加密运行时加载失败，请刷新页面或检查静态资源完整性';
  return {
    code: 'WASM_RUNTIME_UNAVAILABLE',
    hostId: null,
    harness: null,
    summary: detail ? `${base}（${detail}）` : base,
    recovery: {
      kind: 'reload_wasm_runtime',
      label: '重新加载运行时',
    },
  };
}

/**
 * Returns `true` when running as a production non-Tauri browser/PWA (or when explicitly forced
 * in isolated unit tests via `window.__CC_FORCE_PWA_WASM_BOOTSTRAP__`).
 */
export function shouldBootstrapPwaWasm(): boolean {
  if (typeof window === 'undefined') return false;
  const win = window as unknown as BootstrapWindow;
  if ('__TAURI_INTERNALS__' in win && win.__TAURI_INTERNALS__) {
    return false;
  }
  if (TEST_HOOKS_ALLOWED && win.__CC_FORCE_PWA_WASM_BOOTSTRAP__) {
    return true;
  }
  return Boolean(import.meta.env.PROD && import.meta.env.VITE_CC_LAB !== '1');
}

async function defaultImportWasmModule(): Promise<RawWasmBindgenModule> {
  const win = window as unknown as BootstrapWindow;
  if (TEST_HOOKS_ALLOWED && typeof win.__CC_WASM_MODULE_LOADER__ === 'function') {
    return win.__CC_WASM_MODULE_LOADER__();
  }
  if (typeof WebAssembly === 'undefined') {
    throw new Error('WebAssembly is disabled in this browser');
  }
  const jsUrl = new URL('/wasm/cc_client_wasm.js', window.location.origin).href;
  const bgWasmUrl = new URL('/wasm/cc_client_wasm_bg.wasm', window.location.origin).href;
  const mod = (await import(/* @vite-ignore */ jsUrl)) as RawWasmBindgenModule;
  if (typeof mod?.default !== 'function') {
    throw new Error('cc_client_wasm.js missing default init export');
  }
  await mod.default({ module_or_path: bgWasmUrl });
  return mod;
}

function wrapRawModuleAsRuntime(mod: RawWasmBindgenModule): PwaWasmCryptoRuntime {
  const major = typeof mod.protocol_major === 'function' ? mod.protocol_major() : -1;
  if (major !== EXPECTED_PROTOCOL_MAJOR) {
    throw new Error(`protocol major mismatch: expected v${EXPECTED_PROTOCOL_MAJOR}, got v${major}`);
  }
  return {
    protocol_major: () => mod.protocol_major(),
    createSessionCipher: (sessionKeyHex: string) => new mod.WasmSessionCipher(sessionKeyHex),
    generate_device_identity_json: () => mod.generate_device_identity_json(),
    x25519_ecdh_shared_secret: (clientX25519SeedHex, peerX25519PubHex) =>
      mod.x25519_ecdh_shared_secret(clientX25519SeedHex, peerX25519PubHex),
    derive_sas_code: (hostEd25519Hex, clientEd25519Hex, sharedSecretHex) =>
      mod.derive_sas_code(hostEd25519Hex, clientEd25519Hex, sharedSecretHex),
    encode_relay_subscribe_client: (targetEd25519Hex, sinceSeq) =>
      mod.encode_relay_subscribe_client(targetEd25519Hex, sinceSeq),
    encode_relay_mailbox_revoke: (
      targetEd25519Hex,
      clientEd25519SeedHex,
      clientX25519SeedHex,
      cmdIdStr,
      nowMs,
    ) =>
      mod.encode_relay_mailbox_revoke(
        targetEd25519Hex,
        clientEd25519SeedHex,
        clientX25519SeedHex,
        cmdIdStr,
        nowMs,
      ),
    decode_relay_revoke_ack_json: (packetBytes) => mod.decode_relay_revoke_ack_json(packetBytes),
    encode_relay_wss_handshake_packet: (
      hostX25519Hex,
      targetEd25519Hex,
      clientEd25519SeedHex,
      clientX25519SeedHex,
      reqId,
      clientMinor,
    ) =>
      mod.encode_relay_wss_handshake_packet(
        hostX25519Hex,
        targetEd25519Hex,
        clientEd25519SeedHex,
        clientX25519SeedHex,
        reqId,
        clientMinor,
      ),
    encode_relay_wss_command_packet: (
      hostX25519Hex,
      targetEd25519Hex,
      clientEd25519SeedHex,
      clientX25519SeedHex,
      reqId,
      clientMinor,
      envelopeJson,
    ) =>
      mod.encode_relay_wss_command_packet(
        hostX25519Hex,
        targetEd25519Hex,
        clientEd25519SeedHex,
        clientX25519SeedHex,
        reqId,
        clientMinor,
        envelopeJson,
      ),
    decode_relay_wss_rpc_reply_json: (clientX25519SeedHex, packetBytes) =>
      mod.decode_relay_wss_rpc_reply_json(clientX25519SeedHex, packetBytes),
    encode_relay_mailbox_enqueue_packet: (
      hostX25519Hex,
      targetEd25519Hex,
      clientEd25519SeedHex,
      clientX25519SeedHex,
      envelopeJson,
      nowMs,
    ) =>
      mod.encode_relay_mailbox_enqueue_packet(
        hostX25519Hex,
        targetEd25519Hex,
        clientEd25519SeedHex,
        clientX25519SeedHex,
        envelopeJson,
        nowMs,
      ),
  };
}

/**
 * Registers `/sw.js` in production browser/PWA mode (non-blocking, idempotent).
 */
export function registerPwaServiceWorker(): void {
  if (swRegistered || typeof window === 'undefined' || typeof navigator === 'undefined') return;
  const win = window as unknown as BootstrapWindow;
  if ('__TAURI_INTERNALS__' in win && win.__TAURI_INTERNALS__) return;
  if (!('serviceWorker' in navigator) || typeof navigator.serviceWorker?.register !== 'function') {
    return;
  }
  swRegistered = true;
  void navigator.serviceWorker.register('/sw.js', { scope: '/' }).catch(() => {
    // Non-fatal in insecure or restricted contexts; WASM runtime continues normally.
  });
}

/**
 * Single-flight PWA WASM runtime initializer (`S-36` §4.2 StrictMode safe):
 * compiles/mounts `window.__CC_WASM_RUNTIME__` once and registers `/sw.js`.
 */
export function ensurePwaWasmRuntime(
  options?: EnsurePwaWasmOptions,
): Promise<PwaWasmCryptoRuntime> {
  if (typeof window === 'undefined') {
    return Promise.reject(makeWasmRuntimeUnavailableError('non-browser environment'));
  }
  const win = window as unknown as BootstrapWindow;
  if (options?.forceReload) {
    bootstrapGen += 1;
    inflightBootstrap = null;
    delete win.__CC_WASM_RUNTIME__;
  } else if (win.__CC_WASM_RUNTIME__) {
    return Promise.resolve(win.__CC_WASM_RUNTIME__);
  }

  if (inflightBootstrap) {
    return inflightBootstrap;
  }

  const attemptGen = bootstrapGen;
  const loader = options?.loader ?? defaultImportWasmModule;

  // Defer `loader()` into a microtask so synchronous throws never outrun `inflightBootstrap` assignment.
  const pending: Promise<PwaWasmCryptoRuntime> = Promise.resolve()
    .then(() => loader())
    .then((mod) => {
      const runtime = wrapRawModuleAsRuntime(mod);
      if (attemptGen === bootstrapGen) {
        win.__CC_WASM_RUNTIME__ = runtime;
        if (!options?.skipServiceWorker) {
          registerPwaServiceWorker();
        }
      }
      return runtime;
    })
    .catch((err: unknown) => {
      const reason = err instanceof Error ? err.message : undefined;
      throw makeWasmRuntimeUnavailableError(reason);
    });

  inflightBootstrap = pending;
  void pending
    .finally(() => {
      if (inflightBootstrap === pending) {
        inflightBootstrap = null;
      }
    })
    .catch(() => {});

  return pending;
}

/** Resets single-flight state between isolated Vitest runs. */
export function resetPwaWasmBootstrapForTests(): void {
  bootstrapGen += 1;
  inflightBootstrap = null;
  swRegistered = false;
}
