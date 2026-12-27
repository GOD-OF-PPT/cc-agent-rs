import { validatePairingCodeOrUri } from '../features/pairing/pairingValidation';
import {
  DEFAULT_QUOTA_WARNING_PCT,
  cloneBuiltinEquivalenceGroups,
} from '../features/quota/quotaResolution';
import { createBuiltinFlagshipTemplate } from '../features/team/teamValidation';
import {
  CRON_MAX_RECENT_RUNS,
  evaluateLocalFiveFieldCronPreview,
  sortCronJobsForDisplay,
} from '../features/cron/cronValidation';
import { synthesizeUnifiedInboxItems } from '../features/inbox/inboxModel';
import {
  buildMatchedSnippet,
  extractSearchableEventText,
  mergeHybridSearchHits,
} from '../features/palette/paletteModel';
import {
  NATIVE_SHELL_WINDOW_ID,
  postNativeShellBroadcast,
  trayBadgeEquals,
} from '../features/native-shell/nativeShellModel';
import { IosThreeTableStorage } from './wasm-worker/ios-storage';
import {
  probeBrowserWebRtcLanDirect,
  WEBRTC_LAN_PROBE_BUDGET_MS,
  type BrowserWebRtcLanSession,
} from './webrtc-lan';
import type {
  AppError,
  AuthorizedClientSummary,
  BurnInCutoverReport,
  ChangedFileSummary,
  ClientCommand,
  ClientForm,
  ConnectionHostEvent,
  CronJobSummary,
  CronSchedulePreview,
  DiffCommentItem,
  DiffViewport,
  EffectiveSettings,
  EventEnvelope,
  ExecutorTriple,
  ExternalSessionPreview,
  ExternalSessionSummary,
  FeatureMicroSpecCardDto,
  FoundationBridgeSummaryDto,
  GeneratedDeviceIdentity,
  HarnessKind,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  LearningItemDto,
  LearningRevisionDto,
  NativeTrayBadgeState,
  OfflineQueueItem,
  OptimizationConsoleSnapshotDto,
  OptimizationDiffResultDto,
  OptimizationFindingSeverity,
  OptimizationRunDto,
  PairingChallenge,
  PairingHostEvent,
  PendingApprovalSummary,
  ProjectFeatureNodeDto,
  ProjectOptimizationConfigDto,
  ProjectPathPreflight,
  ProjectSummary,
  PtyControlFrame,
  QuotaSnapshotDto,
  RtcSignalFrame,
  ScheduleSelectionDto,
  SearchHit,
  SecurityPostureReport,
  SelfEvolutionSnapshotDto,
  SlashCommandItem,
  StartOptimizationRunInput,
  TaskAssetSummary,
  TaskDetail,
  TaskTeamTopologySnapshot,
  TeamTemplateDto,
  UnifiedInboxItem,
  V1ProjectImportPreview,
  WorkspaceFileMatch,
  WorktreeGcCandidate,
} from './generated';
import type { ClientBridge, LocalDaemonDescriptor, OpenPtyOptions, PtySessionHandle } from './types';

const MAILBOX_QUOTA_BYTES = 8 * 1024 * 1024;
const LIVE_HOSTS_STORAGE_KEY = 'cc-agent-live-hosts-v2';
const LIVE_DEVICE_IDENTITY_STORAGE_KEY = 'cc-agent-live-device-identity-v2';
const LIVE_QUEUE_STORAGE_PREFIX = 'cc-agent-live-offline-queue-v2:';
const LIVE_QUOTAS_STORAGE_PREFIX = 'cc-agent-live-quotas-v2:';
const LIVE_TEAM_TEMPLATES_STORAGE_PREFIX = 'cc-agent-live-team-templates-v2:';
const LIVE_CRON_JOBS_STORAGE_PREFIX = 'cc-agent-live-cron-jobs-v2:';

interface TauriInternalsWindow {
  __TAURI_INTERNALS__?: {
    invoke?: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
    transformCallback?: (callback: (payload: unknown) => void, once?: boolean) => number;
    unregisterCallback?: (id: number) => void;
  };
  __CC_WASM_RUNTIME__?: PwaWasmCryptoRuntime;
}

/**
 * Cryptographic wire codec contract fulfilled by `crates/cc-client-wasm` (`wasm-bindgen` exports).
 */
export interface PwaWasmSessionCipherHandle {
  decode_relay_packet_and_open_event(packetBytes: Uint8Array): string;
  seal_pty_relay_packet?(
    targetEd25519Hex: string,
    seqOrReqId: number,
    ptyFrameJson: string,
  ): Uint8Array;
  seal_rtc_lan_ping_frame?(
    targetEd25519Hex: string,
    seqOrReqId: number,
    sentAtUs: number,
  ): Uint8Array;
  seal_pty_lan_wire_frame?(
    targetEd25519Hex: string,
    seqOrReqId: number,
    ptyFrameJson: string,
  ): Uint8Array;
  open_lan_wire_frame?(wireBytes: Uint8Array): string;
}

export interface PwaWasmCryptoRuntime {
  protocol_major?(): number;
  createSessionCipher(sessionKeyHex: string): PwaWasmSessionCipherHandle;
  generate_device_identity_json?(): string;
  x25519_ecdh_shared_secret?(clientX25519SeedHex: string, peerX25519PubHex: string): string;
  derive_sas_code?(
    hostEd25519Hex: string,
    clientEd25519Hex: string,
    sharedSecretHex: string,
  ): string;
  encode_relay_subscribe_client(targetEd25519Hex: string, sinceSeq: number): Uint8Array;
  encode_relay_mailbox_revoke(
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    cmdIdStr: string,
    nowMs: number,
  ): Uint8Array;
  decode_relay_revoke_ack_json(packetBytes: Uint8Array): string;
  encode_relay_wss_handshake_packet?(
    hostX25519Hex: string,
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    reqId: number,
    clientMinor: number,
  ): Uint8Array;
  encode_relay_wss_command_packet?(
    hostX25519Hex: string,
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    reqId: number,
    clientMinor: number,
    envelopeJson: string,
  ): Uint8Array;
  decode_relay_wss_rpc_reply_json?(
    clientX25519SeedHex: string,
    packetBytes: Uint8Array,
  ): string;
  encode_relay_mailbox_enqueue_packet?(
    hostX25519Hex: string,
    targetEd25519Hex: string,
    clientEd25519SeedHex: string,
    clientX25519SeedHex: string,
    envelopeJson: string,
    nowMs: number,
  ): Uint8Array;
  compute_blake3_hex?(bytes: Uint8Array): string;
  search_host_events?(hostId: string, query: string, limit: number): Promise<SearchHit[]>;
  exchange_rtc_signal?(hostId: string, offer: RtcSignalFrame): Promise<RtcSignalFrame>;
}

export interface StoredLiveHostRecord {
  summary: HostSummary;
  relayWsUrl?: string | null;
  hostEd25519PubHex?: string | null;
  hostX25519PubHex?: string | null;
  sessionKeyHex?: string | null;
  clientEd25519SeedHex?: string | null;
  clientX25519SeedHex?: string | null;
  lastEventSeq: number;
}

type DecodedRelayStreamPacket =
  | { kind: 'subscribe_client_ack'; hostOnline: boolean; replayedFrames: number }
  | { kind: 'event'; event: EventEnvelope }
  | { kind: 'pty'; pty: PtyControlFrame }
  | { kind: 'lan_pong'; sentAtUs: number }
  | {
      kind: 'mailbox_revoke_ack';
      cmdId: string;
      removed: boolean;
      alreadyConsumed: boolean;
      remainingBytes: number;
      error: AppError | null;
    }
  | { kind: 'ignored' };

type DecodedRevokeAck = {
  cmdId: string;
  removed: boolean;
  alreadyConsumed: boolean;
  remainingBytes: number;
  error: AppError | null;
};

type DesktopChannelPayload =
  | { kind: 'events'; hostId: string; events: EventEnvelope[] }
  | { kind: 'connection'; event: ConnectionHostEvent }
  | { kind: 'pairing'; event: PairingHostEvent };

/**
 * Creates a Tauri v2 `tauri::ipc::Channel` callback adapter that unwraps `{ message, index }`
 * and `{ end: true, index }` envelopes in strict `index` order (handling out-of-order async
 * `plugin:__TAURI_CHANNEL__|fetch` deliveries for payloads `>= 8 KiB`), while tolerating direct
 * unwrapped payloads in mocks.
 */
function createOrderedTauriChannelCallback(
  onMessage: (payload: unknown) => void,
  onEnd?: () => void,
): (raw: unknown) => void {
  let nextIndex = 0;
  let ended = false;
  const buffered = new Map<number, { message?: unknown; end?: boolean }>();

  return (raw: unknown) => {
    if (ended) return;
    if (
      typeof raw === 'object' &&
      raw !== null &&
      typeof (raw as { index?: unknown }).index === 'number' &&
      ('message' in raw || 'end' in raw)
    ) {
      const env = raw as { index: number; message?: unknown; end?: boolean };
      if (env.index < nextIndex) {
        return;
      }
      buffered.set(env.index, env);
      while (buffered.has(nextIndex)) {
        const current = buffered.get(nextIndex)!;
        buffered.delete(nextIndex);
        nextIndex += 1;
        if (current.end) {
          ended = true;
          buffered.clear();
          onEnd?.();
          return;
        }
        if ('message' in current && current.message !== undefined) {
          onMessage(current.message);
        }
      }
      return;
    }
    onMessage(raw);
  };
}

type DecodedWssRpcReply =
  | { kind: 'subscribe_client_ack'; hostOnline: boolean; replayedFrames: number }
  | {
      kind: 'mailbox_enqueue_ack';
      cmdId: string;
      accepted: boolean;
      queuedCount: number;
      usedBytes: number;
      quotaBytes: number;
      error: AppError | null;
    }
  | {
      kind: 'rpc_ack';
      reqId: number;
      ack: {
        clientCmdId: string;
        queuedOffline: boolean;
        resultSeq: number | null;
        alreadyConsumed: boolean;
      };
    }
  | { kind: 'rpc_err'; reqId: number; error: AppError }
  | {
      kind: 'handshake_welcome';
      reqId: number;
      hostId: string;
      hostAlias: string;
      capabilities: HostConnectionSnapshot['capabilities'];
      relaySessionKeyHex: string | null;
      error: AppError | null;
    }
  | { kind: 'ignored' };

let nextLiveWssRpcReqId = 1;

function allocateLiveWssRpcReqId(): number {
  const id = nextLiveWssRpcReqId;
  nextLiveWssRpcReqId += 1;
  return id;
}

/**
 * Generates an RFC 9562 UUIDv7 (`Version::SortRand`) required by `cc-db` `cmd_dedup_log`.
 */
function generateClientCmdUuid(): string {
  const bytes = new Uint8Array(16);
  if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
    crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < 16; i += 1) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }
  const nowMs = BigInt(Math.max(0, Date.now()));
  bytes[0] = Number((nowMs >> 40n) & 0xffn);
  bytes[1] = Number((nowMs >> 32n) & 0xffn);
  bytes[2] = Number((nowMs >> 24n) & 0xffn);
  bytes[3] = Number((nowMs >> 16n) & 0xffn);
  bytes[4] = Number((nowMs >> 8n) & 0xffn);
  bytes[5] = Number(nowMs & 0xffn);
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x70;
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

function inferDefaultRelayWsUrl(): string | null {
  if (typeof window === 'undefined' || !window.location?.host) return null;
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${window.location.host}/ws/e2ee`;
}

function loadOrCreatePwaDeviceIdentity(wasm: PwaWasmCryptoRuntime): GeneratedDeviceIdentity {
  if (typeof localStorage !== 'undefined') {
    try {
      const raw = localStorage.getItem(LIVE_DEVICE_IDENTITY_STORAGE_KEY);
      if (raw) {
        const parsed = JSON.parse(raw) as Partial<GeneratedDeviceIdentity>;
        if (
          typeof parsed.ed25519SeedHex === 'string' &&
          parsed.ed25519SeedHex.length === 64 &&
          typeof parsed.x25519SeedHex === 'string' &&
          parsed.x25519SeedHex.length === 64 &&
          typeof parsed.ed25519PubkeyHex === 'string' &&
          parsed.ed25519PubkeyHex.length === 64 &&
          typeof parsed.x25519PubkeyHex === 'string' &&
          parsed.x25519PubkeyHex.length === 64
        ) {
          return parsed as GeneratedDeviceIdentity;
        }
      }
    } catch {
      // Regenerate below
    }
  }
  if (typeof wasm.generate_device_identity_json !== 'function') {
    throw makeAppError(
      'WASM_RUNTIME_UNAVAILABLE',
      '加密运行时未就绪，暂不可建立端到端连接',
      'reload_wasm_runtime',
      '重新加载运行时',
    );
  }
  const created = JSON.parse(wasm.generate_device_identity_json()) as GeneratedDeviceIdentity;
  if (typeof localStorage !== 'undefined') {
    try {
      localStorage.setItem(LIVE_DEVICE_IDENTITY_STORAGE_KEY, JSON.stringify(created));
    } catch {
      // Ignore quota-constrained storage
    }
  }
  return created;
}

function parseWasmThrownError(err: unknown, hostId: string | null = null): AppError {
  if (isStructuredAppError(err)) return err;
  if (typeof err === 'string') {
    try {
      const parsed = JSON.parse(err) as unknown;
      if (isStructuredAppError(parsed)) {
        return hostId && !parsed.hostId ? { ...parsed, hostId } : parsed;
      }
    } catch {
      // Fall through to structured error fallback
    }
  }
  return makeAppError(
    'FRAME_INTEGRITY_FAILED',
    '端到端加密数据包编解码失败，请重试操作',
    'reconnect_now',
    '立即重连',
    hostId,
  );
}

function sendRelayWssRpcOverWs(
  wsUrl: string,
  subscribeBytes: Uint8Array,
  requestBytes: Uint8Array,
  reqId: number,
  clientX25519SeedHex: string,
  wasm: PwaWasmCryptoRuntime,
  hostAlias: string,
  timeoutMs = 5000,
  onRegisterAbort?: (abortFn: () => void) => void,
): Promise<
  | { hostOnline: false }
  | {
      hostOnline: true;
      reply: Extract<DecodedWssRpcReply, { kind: 'rpc_ack' | 'rpc_err' | 'handshake_welcome' }>;
    }
> {
  if (typeof WebSocket === 'undefined' || !wasm.decode_relay_wss_rpc_reply_json) {
    return Promise.reject(
      makeAppError(
        'WASM_RUNTIME_UNAVAILABLE',
        '加密运行时未就绪，暂不可建立端到端连接',
        'reload_wasm_runtime',
        '重新加载运行时',
        hostAlias,
      ),
    );
  }
  const decodeReply = wasm.decode_relay_wss_rpc_reply_json;

  return new Promise((resolve, reject) => {
    let settled = false;
    let subscribed = false;
    let ws: WebSocket | null = null;
    const cleanup = () => {
      window.clearTimeout(timer);
      if (ws) {
        ws.onopen = null;
        ws.onmessage = null;
        ws.onerror = null;
        ws.onclose = null;
        try {
          ws.close();
        } catch {
          // Ignore teardown errors
        }
        ws = null;
      }
    };
    const fail = (err: AppError) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(err);
    };
    onRegisterAbort?.(() => {
      fail(
        makeAppError(
          'RELAY_UNREACHABLE',
          '连接已中止，请重试',
          'reconnect_now',
          '立即重连',
          hostAlias,
        ),
      );
    });
    const timer = window.setTimeout(() => {
      fail(
        makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '目标宿主机响应超时，请确认 cc-daemon 正在运行且网络畅通',
          'retry_pairing_connect',
          '重试连接',
          hostAlias,
        ),
      );
    }, timeoutMs);

    try {
      ws = new WebSocket(wsUrl);
      ws.binaryType = 'arraybuffer';
      ws.onopen = () => {
        try {
          ws?.send(subscribeBytes);
        } catch {
          fail(
            makeAppError(
              'RELAY_UNREACHABLE',
              '无法连接零知识中继节点，请检查网络后重试',
              'reconnect_now',
              '立即重连',
              hostAlias,
            ),
          );
        }
      };
      ws.onmessage = (evt) => {
        void messageDataToBytes(evt.data)
          .then((bytes) => {
            if (settled || !bytes) return;
            let decoded: DecodedWssRpcReply;
            try {
              decoded = JSON.parse(decodeReply(clientX25519SeedHex, bytes)) as DecodedWssRpcReply;
            } catch {
              return;
            }
            if (!subscribed && decoded.kind === 'subscribe_client_ack') {
              subscribed = true;
              if (!decoded.hostOnline) {
                settled = true;
                cleanup();
                resolve({ hostOnline: false });
                return;
              }
              try {
                ws?.send(requestBytes);
              } catch {
                fail(
                  makeAppError(
                    'RELAY_UNREACHABLE',
                    '发送加密指令至中继失败，请重试',
                    'reconnect_now',
                    '立即重连',
                    hostAlias,
                  ),
                );
              }
              return;
            }
            if (
              (decoded.kind === 'rpc_ack' ||
                decoded.kind === 'rpc_err' ||
                decoded.kind === 'handshake_welcome') &&
              decoded.reqId === reqId
            ) {
              settled = true;
              cleanup();
              resolve({ hostOnline: true, reply: decoded });
            }
          })
          .catch(() => {});
      };
      ws.onerror = () => {
        fail(
          makeAppError(
            'RELAY_UNREACHABLE',
            '无法连接零知识中继节点，请检查网络后重试',
            'reconnect_now',
            '立即重连',
            hostAlias,
          ),
        );
      };
      ws.onclose = () => {
        fail(
          makeAppError(
            'RELAY_UNREACHABLE',
            '中继连接在返回加密回执前断开，请重试',
            'reconnect_now',
            '立即重连',
            hostAlias,
          ),
        );
      };
    } catch {
      fail(
        makeAppError(
          'RELAY_UNREACHABLE',
          '无法建立到中继节点的加密 WebSocket 连接',
          'reconnect_now',
          '立即重连',
          hostAlias,
        ),
      );
    }
  });
}

function sendSignedMailboxEnqueueOverWs(
  wsUrl: string,
  enqueueBytes: Uint8Array,
  clientX25519SeedHex: string,
  wasm: PwaWasmCryptoRuntime,
  hostAlias: string,
  timeoutMs = 5000,
): Promise<Extract<DecodedWssRpcReply, { kind: 'mailbox_enqueue_ack' }>> {
  if (typeof WebSocket === 'undefined' || !wasm.decode_relay_wss_rpc_reply_json) {
    return Promise.reject(
      makeAppError(
        'WASM_RUNTIME_UNAVAILABLE',
        '加密运行时未就绪，暂不可入队离线信箱',
        'reload_wasm_runtime',
        '重新加载运行时',
        hostAlias,
      ),
    );
  }
  const decodeReply = wasm.decode_relay_wss_rpc_reply_json;

  return new Promise((resolve, reject) => {
    let settled = false;
    let ws: WebSocket | null = null;
    const cleanup = () => {
      window.clearTimeout(timer);
      if (ws) {
        ws.onopen = null;
        ws.onmessage = null;
        ws.onerror = null;
        ws.onclose = null;
        try {
          ws.close();
        } catch {
          // Ignore teardown errors
        }
        ws = null;
      }
    };
    const fail = (err: AppError) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(err);
    };
    const timer = window.setTimeout(() => {
      fail(
        makeAppError(
          'RELAY_UNREACHABLE',
          '中继节点响应超时，离线密文入队失败，请稍后重试',
          'reconnect_now',
          '立即重连',
          hostAlias,
        ),
      );
    }, timeoutMs);

    try {
      ws = new WebSocket(wsUrl);
      ws.binaryType = 'arraybuffer';
      ws.onopen = () => {
        try {
          ws?.send(enqueueBytes);
        } catch {
          fail(
            makeAppError(
              'RELAY_UNREACHABLE',
              '发送离线密文帧至中继失败，请检查网络连接',
              'reconnect_now',
              '立即重连',
              hostAlias,
            ),
          );
        }
      };
      ws.onmessage = (evt) => {
        void messageDataToBytes(evt.data)
          .then((bytes) => {
            if (settled || !bytes) return;
            try {
              const decoded = JSON.parse(
                decodeReply(clientX25519SeedHex, bytes),
              ) as DecodedWssRpcReply;
              if (decoded.kind === 'mailbox_enqueue_ack') {
                settled = true;
                cleanup();
                resolve(decoded);
              }
            } catch {
              fail(
                makeAppError(
                  'FRAME_INTEGRITY_FAILED',
                  '无法校验中继返回的离线入队回执',
                  'reconnect_now',
                  '立即重连',
                  hostAlias,
                ),
              );
            }
          })
          .catch(() => {});
      };
      ws.onerror = () => {
        fail(
          makeAppError(
            'RELAY_UNREACHABLE',
            '无法连接零知识中继节点，离线密文入队失败',
            'reconnect_now',
            '立即重连',
            hostAlias,
          ),
        );
      };
      ws.onclose = () => {
        fail(
          makeAppError(
            'RELAY_UNREACHABLE',
            '中继连接在返回离线入队回执前断开，请重试',
            'reconnect_now',
            '立即重连',
            hostAlias,
          ),
        );
      };
    } catch {
      fail(
        makeAppError(
          'RELAY_UNREACHABLE',
          '无法建立到中继节点的加密 WebSocket 连接',
          'reconnect_now',
          '立即重连',
          hostAlias,
        ),
      );
    }
  });
}

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function makeAppError(
  code: AppError['code'],
  summary: string,
  kind: string,
  label: string,
  hostId: string | null = null,
): AppError {
  return {
    code,
    hostId,
    harness: null,
    summary,
    recovery: { kind, label },
  };
}

function detectClientMode(): 'desktop_tauri' | 'mobile_pwa' {
  if (typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window) {
    return 'desktop_tauri';
  }
  return 'mobile_pwa';
}

function getTauriInvoke():
  | (<T>(cmd: string, args?: Record<string, unknown>) => Promise<T>)
  | null {
  if (typeof window === 'undefined') return null;
  const invoke = (window as unknown as TauriInternalsWindow).__TAURI_INTERNALS__?.invoke;
  return typeof invoke === 'function' ? invoke : null;
}

function resolveWasmRuntime(injected?: PwaWasmCryptoRuntime): PwaWasmCryptoRuntime | null {
  if (injected) return injected;
  if (typeof window !== 'undefined') {
    return (window as unknown as TauriInternalsWindow).__CC_WASM_RUNTIME__ ?? null;
  }
  return null;
}

function readStoredHosts(): StoredLiveHostRecord[] {
  if (typeof localStorage === 'undefined') return [];
  try {
    const raw = localStorage.getItem(LIVE_HOSTS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    return Array.isArray(parsed) ? (parsed as StoredLiveHostRecord[]) : [];
  } catch {
    return [];
  }
}

function writeStoredHosts(records: StoredLiveHostRecord[]): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.setItem(LIVE_HOSTS_STORAGE_KEY, JSON.stringify(records));
  } catch {
    // Quota-constrained browsers fall back cleanly to in-memory state
  }
}

function readStoredQueue(hostId: string): OfflineQueueItem[] {
  if (typeof localStorage === 'undefined') return [];
  try {
    const raw = localStorage.getItem(`${LIVE_QUEUE_STORAGE_PREFIX}${hostId}`);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    return Array.isArray(parsed) ? (parsed as OfflineQueueItem[]) : [];
  } catch {
    return [];
  }
}

function writeStoredQueue(hostId: string, items: OfflineQueueItem[]): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.setItem(`${LIVE_QUEUE_STORAGE_PREFIX}${hostId}`, JSON.stringify(items));
  } catch {
    // Quota-constrained browsers fall back cleanly to in-memory state
  }
}

async function messageDataToBytes(data: unknown): Promise<Uint8Array | null> {
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) {
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  }
  if (typeof Blob !== 'undefined' && data instanceof Blob) {
    return new Uint8Array(await data.arrayBuffer());
  }
  return null;
}

function buildSnapshot(
  hostId: string,
  hostAlias: string,
  queue: OfflineQueueItem[],
  opts: {
    online: boolean;
    relayReachable: boolean;
    rttUs: number | null;
    lastEventSeq: number;
    queuedCountOverride?: number;
    usedBytesOverride?: number;
    statusError: AppError | null;
    lanTransportKind?: string;
    relayBytesOffloaded?: number;
  },
): HostConnectionSnapshot {
  const usedBytes =
    opts.usedBytesOverride ?? queue.reduce((acc, item) => acc + item.byteLen, 0);
  const routeTier = !opts.online
    ? 'offline'
    : opts.lanTransportKind === 'str0m_webrtc' || opts.lanTransportKind === 'iroh_quic'
      ? 'tier1_lan_quic'
      : 'tier3_relay_wss';
  return {
    hostId,
    hostAlias,
    phase: opts.online ? 'ready' : 'offline',
    routeTier,
    rttUs: opts.rttUs,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: true,
    },
    relayReachable: opts.relayReachable,
    offlineQueuedCount: opts.queuedCountOverride ?? queue.length,
    offlineUsedBytes: usedBytes,
    offlineQuotaBytes: MAILBOX_QUOTA_BYTES,
    lastEventSeq: opts.lastEventSeq,
    statusError: opts.statusError,
    lanTransportKind: opts.lanTransportKind,
    relayBytesOffloaded: opts.relayBytesOffloaded,
  };
}

/**
 * Executes a signed `RelayPacket::MailboxRevoke` exchange directly against `cc-relay` `/ws/e2ee`
 * and awaits the cryptographic `RelayPacket::MailboxRevokeAck` (`S-05` §3 & §4.2).
 */
async function sendSignedMailboxRevokeOverWs(
  wsUrl: string,
  revokePacketBytes: Uint8Array,
  wasm: PwaWasmCryptoRuntime,
  hostAlias: string,
  timeoutMs = 3000,
): Promise<DecodedRevokeAck> {
  if (typeof WebSocket === 'undefined') {
    throw makeAppError(
      'RELAY_UNREACHABLE',
      '当前运行环境不支持 WebSocket，无法向中继提交签名撤回',
      'reconnect_now',
      '立即重连',
      hostAlias,
    );
  }

  return new Promise<DecodedRevokeAck>((resolve, reject) => {
    let settled = false;
    let ws: WebSocket | null = null;
    const cleanup = () => {
      window.clearTimeout(timer);
      try {
        ws?.close();
      } catch {
        // Ignore teardown errors
      }
    };
    const fail = (err: AppError) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(err);
    };
    const timer = window.setTimeout(() => {
      fail(
        makeAppError(
          'RELAY_UNREACHABLE',
          '中继节点响应超时，离线指令撤回失败，请稍后重试',
          'reconnect_now',
          '立即重连',
          hostAlias,
        ),
      );
    }, timeoutMs);

    try {
      ws = new WebSocket(wsUrl);
      ws.binaryType = 'arraybuffer';
      ws.onopen = () => {
        try {
          ws?.send(revokePacketBytes);
        } catch {
          fail(
            makeAppError(
              'RELAY_UNREACHABLE',
              '发送签名撤回请求至中继失败，请检查网络连接',
              'reconnect_now',
              '立即重连',
              hostAlias,
            ),
          );
        }
      };
      ws.onmessage = (evt) => {
        void messageDataToBytes(evt.data).then((bytes) => {
          if (settled || !bytes) return;
          try {
            const ack = JSON.parse(wasm.decode_relay_revoke_ack_json(bytes)) as DecodedRevokeAck;
            settled = true;
            cleanup();
            resolve(ack);
          } catch {
            fail(
              makeAppError(
                'FRAME_INTEGRITY_FAILED',
                '无法校验中继返回的撤回回执，已拒绝本地状态变更',
                'reconnect_now',
                '立即重连',
                hostAlias,
              ),
            );
          }
        });
      };
      ws.onerror = () => {
        fail(
          makeAppError(
            'RELAY_UNREACHABLE',
            '无法连接零知识中继节点，离线指令撤回失败，请检查网络后重试',
            'reconnect_now',
            '立即重连',
            hostAlias,
          ),
        );
      };
      ws.onclose = () => {
        fail(
          makeAppError(
            'RELAY_UNREACHABLE',
            '中继连接在返回撤回回执前断开，请重试',
            'reconnect_now',
            '立即重连',
            hostAlias,
          ),
        );
      };
    } catch {
      fail(
        makeAppError(
          'RELAY_UNREACHABLE',
          '无法建立到中继节点的加密 WebSocket 连接',
          'reconnect_now',
          '立即重连',
          hostAlias,
        ),
      );
    }
  });
}

/**
 * Production dual-mode ClientBridge (`CS-08` Seam):
 * - Desktop Tauri v2: delegates commands, four-tier route telemetry, and offline queue to native IPC.
 * - Mobile iOS PWA / Web: speaks binary MessagePack `RelayPacket` over `/ws/e2ee`, invokes
 *   `cc-client-wasm` for `since_seq` event decryption/redaction & Ed25519-signed `MailboxRevoke`,
 *   and starts empty when no hosts are paired yet.
 */
export function createLiveClientBridge(injectedWasm?: PwaWasmCryptoRuntime): ClientBridge {
  const mode = detectClientMode();
  const pairingListeners = new Set<(event: PairingHostEvent) => void>();
  const abortedPairingSessions = new Set<string>();
  const pendingPairingTimers = new Map<string, number>();
  const connectionListeners = new Set<(event: ConnectionHostEvent) => void>();
  const eventSubscribers = new Map<string, Set<(events: EventEnvelope[]) => void>>();
  const activeSockets = new Map<string, WebSocket>();
  const activeHandshakes = new Map<string, { timerId: number; abort: () => void }>();
  const activeLanSessions = new Map<string, BrowserWebRtcLanSession>();
  const activeLanCiphers = new Map<string, PwaWasmSessionCipherHandle>();
  const inflightLanProbes = new Map<string, Promise<HostConnectionSnapshot>>();
  const activeCiphers = new Map<string, PwaWasmSessionCipherHandle>();
  const ptyFrameListeners = new Map<string, Set<(frame: PtyControlFrame) => void>>();
  let ptyOutboundSeq = 0;
  let lanPingSeq = 0;
  let resetEpoch = 0;
  const mobilePwaClientId = `mobile-pwa-${
    typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID().slice(0, 8)
      : Math.random().toString(36).slice(2, 10)
  }`;
  const liveSnapshots = new Map<string, HostConnectionSnapshot>();
  const liveDoctorReports = new Map<string, HostDoctorReport>();
  const liveSecurityPosture = new Map<string, SecurityPostureReport>();
  const liveBurnInReports = new Map<string, BurnInCutoverReport>();
  const liveSelfEvolution = new Map<string, SelfEvolutionSnapshotDto>();
  const liveLearningRevisions = new Map<string, LearningRevisionDto[]>();
  const liveOptimizationSnapshots = new Map<string, OptimizationConsoleSnapshotDto>();
  const liveOptimizationRunProjects = new Map<string, string>();
  const liveOptimizationDiffs = new Map<string, OptimizationDiffResultDto>();
  const liveRoutingPriors = new Map<
    string,
    Map<
      string,
      {
        domainKey: string;
        harness: HarnessKind;
        modelId: string;
        rescueWins: number;
        goldenOneshots: number;
        failures: number;
        updatedAtMs: number;
      }
    >
  >();
  const liveEffectiveSettings = new Map<string, EffectiveSettings>();
  const liveProjects = new Map<string, ProjectSummary[]>();
  const liveTasks = new Map<string, TaskDetail[]>();
  const liveTaskAssets = new Map<string, TaskAssetSummary[]>();
  const iosAssetStorage = new IosThreeTableStorage();
  let activeIosTaskScope: { hostId: string; taskId: string } | null = null;
  let lastSyncedTrayBadge: NativeTrayBadgeState | null = null;
  let desktopChannelCallbackId: number | null = null;
  let desktopChannelSubscribePromise: Promise<void> | null = null;
  let desktopChannelResubTimer: number | null = null;
  let desktopChannelResubDelayMs = 250;
  let desktopChannelEpoch = 0;
  let isResettingLocalCache = false;

  function hasDesktopListeners(): boolean {
    return (
      eventSubscribers.size > 0 ||
      connectionListeners.size > 0 ||
      pairingListeners.size > 0
    );
  }

  function clearDesktopResubTimer(): void {
    if (desktopChannelResubTimer !== null) {
      window.clearTimeout(desktopChannelResubTimer);
      desktopChannelResubTimer = null;
    }
  }

  function teardownDesktopEventChannel(): void {
    desktopChannelEpoch += 1;
    desktopChannelSubscribePromise = null;
    desktopChannelResubDelayMs = 250;
    clearDesktopResubTimer();
    if (desktopChannelCallbackId !== null && typeof window !== 'undefined') {
      const internals = (window as unknown as TauriInternalsWindow).__TAURI_INTERNALS__;
      internals?.unregisterCallback?.(desktopChannelCallbackId);
      desktopChannelCallbackId = null;
    }
  }

  function maybeTeardownDesktopEventChannel(): void {
    if (!hasDesktopListeners()) {
      teardownDesktopEventChannel();
    }
  }

  function scheduleDesktopEventChannelResubscribe(expectedEpoch: number): void {
    if (
      expectedEpoch !== desktopChannelEpoch ||
      isResettingLocalCache ||
      !hasDesktopListeners() ||
      desktopChannelResubTimer !== null
    ) {
      return;
    }
    const delayMs = desktopChannelResubDelayMs;
    desktopChannelResubDelayMs = Math.min(5_000, desktopChannelResubDelayMs * 2);
    desktopChannelResubTimer = window.setTimeout(() => {
      desktopChannelResubTimer = null;
      if (
        expectedEpoch === desktopChannelEpoch &&
        !isResettingLocalCache &&
        hasDesktopListeners()
      ) {
        ensureDesktopEventChannelSubscribed();
      }
    }, delayMs);
  }

  function ensureDesktopEventChannelSubscribed(): void {
    const invoke = getTauriInvoke();
    if (!invoke || isResettingLocalCache || !hasDesktopListeners()) return;
    if (desktopChannelCallbackId !== null || desktopChannelSubscribePromise !== null) return;
    const internals =
      typeof window !== 'undefined'
        ? (window as unknown as TauriInternalsWindow).__TAURI_INTERNALS__
        : undefined;
    if (typeof internals?.transformCallback !== 'function') return;

    clearDesktopResubTimer();
    const subEpoch = desktopChannelEpoch;
    let cbId = -1;
    const orderedHandler = createOrderedTauriChannelCallback(
      (payload: unknown) => {
        if (subEpoch !== desktopChannelEpoch || isResettingLocalCache) return;
        desktopChannelResubDelayMs = 250;
        if (typeof payload !== 'object' || payload === null) return;
        const msg = payload as Partial<DesktopChannelPayload>;
        if (msg.kind === 'events' && typeof msg.hostId === 'string' && Array.isArray(msg.events)) {
          dispatchEventBatch(msg.hostId, msg.events);
        } else if (msg.kind === 'connection' && msg.event && typeof msg.event === 'object') {
          emitConnectionEvent(msg.event);
        } else if (msg.kind === 'pairing' && msg.event && typeof msg.event === 'object') {
          emitPairingEvent(msg.event);
        }
      },
      () => {
        // Channel ended (`{ end: true }`): release old callback and auto-resubscribe if listeners remain
        if (subEpoch !== desktopChannelEpoch) return;
        if (desktopChannelCallbackId === cbId) {
          internals.unregisterCallback?.(cbId);
          desktopChannelCallbackId = null;
        }
        desktopChannelSubscribePromise = null;
        scheduleDesktopEventChannelResubscribe(subEpoch);
      },
    );
    cbId = internals.transformCallback(orderedHandler, false);
    desktopChannelCallbackId = cbId;
    desktopChannelSubscribePromise = invoke<void>('cc_subscribe_desktop_events', {
      onEvent: `__CHANNEL__:${cbId}`,
    })
      .then(() => {
        if (subEpoch !== desktopChannelEpoch) {
          internals.unregisterCallback?.(cbId);
        }
      })
      .catch(() => {
        if (subEpoch === desktopChannelEpoch) {
          if (desktopChannelCallbackId === cbId) {
            internals.unregisterCallback?.(cbId);
            desktopChannelCallbackId = null;
          }
          desktopChannelSubscribePromise = null;
          scheduleDesktopEventChannelResubscribe(subEpoch);
        }
      });
  }

  const syncIosAdoptedPins = (
    hostId: string,
    taskId: string,
    assets: readonly TaskAssetSummary[],
    activateScope: boolean,
  ) => {
    if (getTauriInvoke()) return;
    if (activateScope) {
      activeIosTaskScope = { hostId, taskId };
      iosAssetStorage.setActiveTask(hostId, taskId);
    } else if (
      !activeIosTaskScope ||
      activeIosTaskScope.hostId !== hostId ||
      activeIosTaskScope.taskId !== taskId
    ) {
      // S-27 §4.1: Background task events MUST NEVER unpin the currently opened task's adopted mockups
      return;
    }
    iosAssetStorage.setActiveTaskAdoptedBlobs(
      assets
        .filter((a) => a.kind === 'design_mockup' && a.state === 'adopted')
        .map((a) => a.blake3Hex),
    );
  };
  const liveQuotas = new Map<string, QuotaSnapshotDto[]>();
  const liveTeamTemplates = new Map<string, TeamTemplateDto[]>();
  const liveCronJobs = new Map<string, CronJobSummary[]>();
  const livePendingApprovals = new Map<string, PendingApprovalSummary[]>();

  function readStoredCronJobs(hostId: string): CronJobSummary[] {
    if (typeof localStorage === 'undefined') return [];
    try {
      const raw = localStorage.getItem(`${LIVE_CRON_JOBS_STORAGE_PREFIX}${hostId}`);
      if (!raw) return [];
      const parsed = JSON.parse(raw) as unknown;
      return Array.isArray(parsed) ? (parsed as CronJobSummary[]) : [];
    } catch {
      return [];
    }
  }

  function writeStoredCronJobs(hostId: string, items: CronJobSummary[]): void {
    if (typeof localStorage === 'undefined') return;
    try {
      localStorage.setItem(`${LIVE_CRON_JOBS_STORAGE_PREFIX}${hostId}`, JSON.stringify(items));
    } catch {
      // Ignore storage quota errors
    }
  }

  function readStoredTeamTemplates(hostId: string): TeamTemplateDto[] {
    if (typeof localStorage === 'undefined') return [createBuiltinFlagshipTemplate()];
    try {
      const raw = localStorage.getItem(`${LIVE_TEAM_TEMPLATES_STORAGE_PREFIX}${hostId}`);
      if (!raw) return [createBuiltinFlagshipTemplate()];
      const parsed = JSON.parse(raw) as unknown;
      return Array.isArray(parsed) && parsed.length > 0
        ? (parsed as TeamTemplateDto[])
        : [createBuiltinFlagshipTemplate()];
    } catch {
      return [createBuiltinFlagshipTemplate()];
    }
  }

  function writeStoredTeamTemplates(hostId: string, items: TeamTemplateDto[]): void {
    if (typeof localStorage === 'undefined') return;
    try {
      localStorage.setItem(`${LIVE_TEAM_TEMPLATES_STORAGE_PREFIX}${hostId}`, JSON.stringify(items));
    } catch {
      // Ignore storage quota errors
    }
  }

  function readStoredQuotas(hostId: string): QuotaSnapshotDto[] {
    if (typeof localStorage === 'undefined') return [];
    try {
      const raw = localStorage.getItem(`${LIVE_QUOTAS_STORAGE_PREFIX}${hostId}`);
      if (!raw) return [];
      const parsed = JSON.parse(raw) as unknown;
      return Array.isArray(parsed) ? (parsed as QuotaSnapshotDto[]) : [];
    } catch {
      return [];
    }
  }

  function writeStoredQuotas(hostId: string, items: QuotaSnapshotDto[]): void {
    if (typeof localStorage === 'undefined') return;
    try {
      localStorage.setItem(`${LIVE_QUOTAS_STORAGE_PREFIX}${hostId}`, JSON.stringify(items));
    } catch {
      // Ignore quota-constrained storage
    }
  }

  function upsertLiveQuota(hostId: string, nextItem: QuotaSnapshotDto): void {
    const prev = liveQuotas.get(hostId) ?? readStoredQuotas(hostId);
    const idx = prev.findIndex(
      (q) => q.harness === nextItem.harness && q.channelId === nextItem.channelId,
    );
    const nextList =
      idx >= 0 ? prev.map((q, i) => (i === idx ? nextItem : q)) : [...prev, nextItem];
    liveQuotas.set(hostId, nextList);
    writeStoredQuotas(hostId, nextList);
  }

  function emitConnectionEvent(event: ConnectionHostEvent): void {
    for (const listener of connectionListeners) {
      listener(event);
    }
  }

  function emitPairingEvent(event: PairingHostEvent): void {
    for (const listener of pairingListeners) {
      listener(event);
    }
  }

  function upsertStoredHost(record: StoredLiveHostRecord): void {
    const existing = readStoredHosts();
    const idx = existing.findIndex((r) => r.summary.hostId === record.summary.hostId);
    const next =
      idx >= 0 ? existing.map((r, i) => (i === idx ? record : r)) : [...existing, record];
    writeStoredHosts(next);
  }

  function dispatchEventBatch(hostId: string, events: EventEnvelope[]): void {
    if (events.length === 0) return;
    const hostSubs = eventSubscribers.get(hostId);
    if (hostSubs) {
      for (const cb of hostSubs) cb(events);
    }
    const wildcardSubs = eventSubscribers.get('*');
    if (wildcardSubs) {
      for (const cb of wildcardSubs) cb(events);
    }
  }

  function findStoredHost(hostId: string): StoredLiveHostRecord | undefined {
    return readStoredHosts().find((h) => h.summary.hostId === hostId);
  }

  function persistHostCursor(hostId: string, nextSeq: number): void {
    const records = readStoredHosts();
    let changed = false;
    const updated = records.map((rec) => {
      if (rec.summary.hostId === hostId && nextSeq > rec.lastEventSeq) {
        changed = true;
        return {
          ...rec,
          lastEventSeq: nextSeq,
          summary: { ...rec.summary, lastEventSeq: nextSeq },
        };
      }
      return rec;
    });
    if (changed) {
      writeStoredHosts(updated);
    }
  }

  function addOffloadedLanBytes(hostId: string, deltaBytes: number): void {
    if (deltaBytes <= 0) return;
    const prev = liveSnapshots.get(hostId);
    if (!prev) return;
    const nextSnap: HostConnectionSnapshot = {
      ...prev,
      relayBytesOffloaded: (prev.relayBytesOffloaded ?? 0) + deltaBytes,
    };
    liveSnapshots.set(hostId, nextSnap);
    emitConnectionEvent({ type: 'snapshot_updated', snapshot: nextSnap });
  }

  function closeHostSocket(hostId: string): void {
    const prevHandshake = activeHandshakes.get(hostId);
    if (prevHandshake !== undefined) {
      window.clearTimeout(prevHandshake.timerId);
      activeHandshakes.delete(hostId);
      prevHandshake.abort();
    }
    const prev = activeSockets.get(hostId);
    activeCiphers.delete(hostId);
    if (!prev) return;
    activeSockets.delete(hostId);
    try {
      prev.close();
    } catch {
      // Ignore close errors
    }
  }

  function handleDecodedStreamPayload(
    hostId: string,
    hostAlias: string,
    sinceSeq: number,
    decoded: DecodedRelayStreamPacket,
  ): void {
    if (decoded.kind === 'pty') {
      const ptyTaskId = 'task_id' in decoded.pty ? decoded.pty.task_id : null;
      if (ptyTaskId) {
        const listeners = ptyFrameListeners.get(`${hostId}:${ptyTaskId}`);
        if (listeners) {
          for (const listener of listeners) {
            listener(decoded.pty);
          }
        }
      }
      return;
    }

    if (decoded.kind === 'event') {
      const ev = decoded.event;
      void iosAssetStorage.insertHotEvent(ev, Date.now()).catch(() => {
        // Non-fatal hot_projection cache write failure (e.g. Safari private mode / quota)
      });
      const prevSnap = liveSnapshots.get(hostId);
      const nextSeq = Math.max(ev.eventSeq, prevSnap?.lastEventSeq ?? sinceSeq);
      persistHostCursor(hostId, nextSeq);
      if (prevSnap) {
        const updatedSnap: HostConnectionSnapshot = {
          ...prevSnap,
          lastEventSeq: nextSeq,
        };
        liveSnapshots.set(hostId, updatedSnap);
        emitConnectionEvent({ type: 'snapshot_updated', snapshot: updatedSnap });
      }
      if (ev.event.kind === 'host_doctor_updated') {
        liveDoctorReports.set(hostId, {
          hostId,
          serviceActive: ev.event.service_active,
          toolsJson: ev.event.tools_json,
          checkedAtMs: ev.tsMs,
          discoveredModels: ev.event.discovered_models ?? [],
          channels: ev.event.channels ?? [],
        });
      } else if (ev.event.kind === 'security_posture_updated') {
        liveSecurityPosture.set(hostId, ev.event.report);
      } else if (ev.event.kind === 'cutover_sign_off_updated') {
        const prevBurnIn = liveBurnInReports.get(hostId);
        if (prevBurnIn) {
          liveBurnInReports.set(hostId, {
            ...prevBurnIn,
            signedOffAtMs: ev.event.signed_off_at_ms,
            signedOffNote: ev.event.note ?? null,
          });
        } else {
          liveBurnInReports.set(hostId, {
            hostId,
            generatedAtMs: ev.tsMs,
            burninDaysElapsed: 7,
            isolationVerified: true,
            metrics: [],
            goldenScenarios: [],
            readyForCutover: true,
            signedOffAtMs: ev.event.signed_off_at_ms,
            signedOffNote: ev.event.note ?? null,
          });
        }
      } else if (ev.event.kind === 'self_evolution_config_updated') {
        const cur = getOrCreateLiveSelfEvolution(hostId, liveSelfEvolution);
        liveSelfEvolution.set(hostId, { ...cur, config: ev.event.config });
      } else if (ev.event.kind === 'learning_episode_captured') {
        const cur = getOrCreateLiveSelfEvolution(hostId, liveSelfEvolution);
        const ep = {
          ...ev.event.episode,
          sanitizedText: truncateMobileSummary(ev.event.episode.sanitizedText, 320),
        };
        const nextEpisodes = [
          ep,
          ...cur.recentEpisodes.filter((existing) => existing.episodeId !== ep.episodeId),
        ].slice(0, 40);
        const pendingEps = nextEpisodes.filter((e) => e.status === 'pending');
        const nextSnap: SelfEvolutionSnapshotDto = {
          ...cur,
          recentEpisodes: nextEpisodes,
          pendingEpisodeCount: pendingEps.length,
          pendingWeightSum: pendingEps.reduce((sum, e) => sum + e.weight, 0),
        };
        compactSelfEvolutionForMobileBudget(hostId, nextSnap, liveLearningRevisions);
        liveSelfEvolution.set(hostId, nextSnap);
      } else if (
        ev.event.kind === 'learning_item_upserted' ||
        ev.event.kind === 'learning_revision_rolled_back'
      ) {
        const cur = getOrCreateLiveSelfEvolution(hostId, liveSelfEvolution);
        const rawItem = ev.event.item;
        const item: LearningItemDto = {
          ...rawItem,
          content: truncateMobileSummary(rawItem.content, 1024),
        };
        const prevItem = cur.items.find((it) => it.itemId === item.itemId);
        const nextItems = [item, ...cur.items.filter((it) => it.itemId !== item.itemId)].slice(
          0,
          80,
        );
        const revKey = `${hostId}:${item.itemId}`;
        const prevRevs = liveLearningRevisions.get(revKey) ?? [];
        const revOp = ev.event.kind === 'learning_item_upserted' ? ev.event.op : 'rollback';
        const revReason =
          ev.event.kind === 'learning_revision_rolled_back'
            ? `rollback_to_rev_${ev.event.rolled_back_to_revision}`
            : revOp;
        liveLearningRevisions.set(
          revKey,
          [
            {
              revisionId: `rev-${item.itemId}-${item.currentRevision}`,
              itemId: item.itemId,
              revisionNo: item.currentRevision,
              op: revOp,
              prevContent: prevItem ? truncateMobileSummary(prevItem.content, 512) : null,
              nextContent: truncateMobileSummary(item.content, 512),
              reason: revReason,
              createdAtMs: ev.tsMs,
            },
            ...prevRevs.filter((r) => r.revisionNo !== item.currentRevision),
          ].slice(0, 12),
        );
        const nextSnap: SelfEvolutionSnapshotDto = {
          ...cur,
          items: nextItems,
          turn1Bundle: computeProjectedTurn1Bundle(nextItems),
        };
        compactSelfEvolutionForMobileBudget(hostId, nextSnap, liveLearningRevisions);
        liveSelfEvolution.set(hostId, nextSnap);
      } else if (ev.event.kind === 'learning_item_deleted') {
        const deletedItemId = ev.event.item_id;
        const cur = getOrCreateLiveSelfEvolution(hostId, liveSelfEvolution);
        const nextItems = cur.items.filter((it) => it.itemId !== deletedItemId);
        const nextSnap: SelfEvolutionSnapshotDto = {
          ...cur,
          items: nextItems,
          turn1Bundle: computeProjectedTurn1Bundle(nextItems),
        };
        liveLearningRevisions.delete(`${hostId}:${deletedItemId}`);
        compactSelfEvolutionForMobileBudget(hostId, nextSnap, liveLearningRevisions);
        liveSelfEvolution.set(hostId, nextSnap);
      } else if (ev.event.kind === 'memory_distillation_started') {
        const cur = getOrCreateLiveSelfEvolution(hostId, liveSelfEvolution);
        liveSelfEvolution.set(hostId, { ...cur, distillationInFlight: true });
      } else if (ev.event.kind === 'memory_distillation_completed') {
        const cur = getOrCreateLiveSelfEvolution(hostId, liveSelfEvolution);
        const summary = ev.event.summary;
        const nextEpisodes =
          summary.status === 'completed' && summary.pendingEpisodesRemaining === 0
            ? cur.recentEpisodes.map((e) =>
                e.status === 'pending' ? { ...e, status: 'distilled' as const } : e,
              )
            : cur.recentEpisodes;
        const recomputedWeight = nextEpisodes
          .filter((e) => e.status === 'pending')
          .reduce((sum, e) => sum + e.weight, 0);
        const nextSnap: SelfEvolutionSnapshotDto = {
          ...cur,
          distillationInFlight: false,
          lastDistillation: summary,
          recentEpisodes: nextEpisodes,
          pendingEpisodeCount: summary.pendingEpisodesRemaining,
          pendingWeightSum:
            summary.pendingEpisodesRemaining === 0
              ? 0
              : recomputedWeight > 0
                ? recomputedWeight
                : cur.pendingWeightSum,
        };
        compactSelfEvolutionForMobileBudget(hostId, nextSnap, liveLearningRevisions);
        liveSelfEvolution.set(hostId, nextSnap);
      } else if (ev.event.kind === 'optimization_feature_tree_updated') {
        const pid = ev.event.project_id;
        const cur = getOrCreateLiveOptimizationSnapshot(hostId, pid, liveOptimizationSnapshots);
        const nextNodes =
          cur.featureNodes.length === 0 && ev.event.node_count > 0
            ? synthesizeLiveProjectedFeatureTree(pid, ev.tsMs)
            : cur.featureNodes;
        const se = liveSelfEvolution.get(hostId);
        const foundationBridge = se
          ? computeLiveFoundationBridge(se, pid)
          : cur.foundationBridge;
        const nextSnap: OptimizationConsoleSnapshotDto = {
          ...cur,
          featureNodes: nextNodes,
          foundationBridge,
          nextCandidate: computeLiveNextCandidate(nextNodes, foundationBridge, ev.tsMs),
        };
        compactOptimizationForMobileBudget(nextSnap);
        liveOptimizationSnapshots.set(`${hostId}:${pid}`, nextSnap);
      } else if (ev.event.kind === 'optimization_config_updated') {
        const cfg = ev.event.config;
        const cur = getOrCreateLiveOptimizationSnapshot(
          hostId,
          cfg.projectId,
          liveOptimizationSnapshots,
        );
        const nextSnap: OptimizationConsoleSnapshotDto = { ...cur, config: cfg };
        compactOptimizationForMobileBudget(nextSnap);
        liveOptimizationSnapshots.set(`${hostId}:${cfg.projectId}`, nextSnap);
      } else if (ev.event.kind === 'optimization_finding_upserted') {
        const finding = {
          ...ev.event.finding,
          title: truncateMobileSummary(ev.event.finding.title, 240),
          evidence: truncateMobileSummary(ev.event.finding.evidence, 480),
        };
        const cur = getOrCreateLiveOptimizationSnapshot(
          hostId,
          finding.projectId,
          liveOptimizationSnapshots,
        );
        const nextFindings = [
          finding,
          ...cur.findings.filter((f) => f.findingId !== finding.findingId),
        ].slice(0, 60);
        const nextSnap: OptimizationConsoleSnapshotDto = { ...cur, findings: nextFindings };
        compactOptimizationForMobileBudget(nextSnap);
        liveOptimizationSnapshots.set(`${hostId}:${finding.projectId}`, nextSnap);
      } else if (ev.event.kind === 'optimization_run_updated') {
        const run = ev.event.run;
        liveOptimizationRunProjects.set(`${hostId}:${run.runId}`, run.projectId);
        const cur = getOrCreateLiveOptimizationSnapshot(
          hostId,
          run.projectId,
          liveOptimizationSnapshots,
        );
        const nextRuns = [
          run,
          ...cur.recentRuns.filter((r) => r.runId !== run.runId),
        ].slice(0, 20);
        const settledMerged =
          run.disposition === 'merged' || run.disposition === 'auto_merged';
        const settledHealthyNoop = run.disposition === 'healthy_noop';
        const settledRelease =
          settledHealthyNoop ||
          run.disposition === 'discarded' ||
          run.disposition === 'gate_failed' ||
          run.disposition === 'readonly_mutated';
        const normalizedTouched = new Set(
          run.touchedPaths.map((p) => normalizeOptimizerRelPath(p)).filter((s) => s.length > 0),
        );
        const nextFindings =
          settledMerged || settledRelease
            ? cur.findings.map((f) => {
                if (!run.claimedFindingIds.includes(f.findingId)) return f;
                let nextStatus: 'resolved' | 'open' = 'open';
                if (settledMerged) {
                  const normFp = normalizeOptimizerRelPath(f.filePath);
                  if (normFp.length > 0 && normalizedTouched.has(normFp)) {
                    nextStatus = 'resolved';
                  }
                }
                return {
                  ...f,
                  status: nextStatus,
                  claimedByRunId: null,
                  updatedAtMs: ev.tsMs,
                };
              })
            : cur.findings;
        const nextNodes =
          settledMerged || settledHealthyNoop || run.disposition === 'gate_failed'
            ? cur.featureNodes.map((n) => {
                if (n.nodeKey !== run.nodeKey) return n;
                if (settledMerged) {
                  return {
                    ...n,
                    coverageRuns: n.coverageRuns + 1,
                    healthyCooldownUntilMs: null,
                    consecutiveGateFailures: 0,
                    failureCooldownUntilMs: null,
                    lastRunAtMs: ev.tsMs,
                    updatedAtMs: ev.tsMs,
                  };
                }
                if (settledHealthyNoop) {
                  return {
                    ...n,
                    coverageRuns: n.coverageRuns + 1,
                    healthyCooldownUntilMs:
                      ev.tsMs + cur.config.healthyCooldownHours * 3_600_000,
                    consecutiveGateFailures: 0,
                    failureCooldownUntilMs: null,
                    lastRunAtMs: ev.tsMs,
                    updatedAtMs: ev.tsMs,
                  };
                }
                const nextFailures = n.consecutiveGateFailures + 1;
                return {
                  ...n,
                  consecutiveGateFailures: nextFailures,
                  failureCooldownUntilMs:
                    nextFailures >= 2
                      ? ev.tsMs + cur.config.failureCooldownHours * 3_600_000
                      : n.failureCooldownUntilMs,
                  lastRunAtMs: ev.tsMs,
                  updatedAtMs: ev.tsMs,
                };
              })
            : cur.featureNodes;
        const se = liveSelfEvolution.get(hostId);
        const foundationBridge = se
          ? computeLiveFoundationBridge(se, run.projectId)
          : cur.foundationBridge;
        const nextSnap: OptimizationConsoleSnapshotDto = {
          ...cur,
          featureNodes: nextNodes,
          findings: nextFindings,
          recentRuns: nextRuns,
          foundationBridge,
          runInFlight: nextRuns.some(
            (r) => r.disposition === 'running' || r.disposition === 'preparing',
          ),
          nextCandidate: computeLiveNextCandidate(nextNodes, foundationBridge, ev.tsMs),
        };
        compactOptimizationForMobileBudget(nextSnap);
        liveOptimizationSnapshots.set(`${hostId}:${run.projectId}`, nextSnap);
      } else if (ev.event.kind === 'authorized_client_updated') {
        const prevSec = liveSecurityPosture.get(hostId);
        if (prevSec) {
          const nextActive = ev.event.revoked
            ? Math.max(0, prevSec.activeDeviceCount - 1)
            : prevSec.activeDeviceCount + 1;
          const nextRevoked = ev.event.revoked
            ? prevSec.revokedDeviceCount + 1
            : prevSec.revokedDeviceCount;
          liveSecurityPosture.set(hostId, {
            ...prevSec,
            activeDeviceCount: nextActive,
            revokedDeviceCount: nextRevoked,
            checks: prevSec.checks.map((c) =>
              c.id === 'authorized_devices_audit'
                ? {
                    ...c,
                    detail: `当前活跃授权设备 ${nextActive} 台 · 历史已吊销设备 ${nextRevoked} 台（吊销 < 100 ms 强制断流）`,
                  }
                : c,
            ),
          });
        }
      } else if (ev.event.kind === 'host_settings_updated') {
        liveEffectiveSettings.set(hostId, ev.event.settings);
      } else if (ev.event.kind === 'quota_updated') {
        upsertLiveQuota(hostId, {
          harness: ev.event.harness,
          channelId: ev.event.channel_id || 'default',
          usagePct: ev.event.usage_pct,
          health: ev.event.health,
          resetsAtMs: ev.event.resets_at_ms ?? null,
          updatedAtMs: ev.tsMs,
        });
      } else if (
        ev.event.kind === 'project_registered' ||
        ev.event.kind === 'project_updated'
      ) {
        const updated = ev.event.project;
        const prevList = liveProjects.get(hostId) ?? [];
        const idx = prevList.findIndex((p) => p.projectId === updated.projectId);
        const nextList =
          idx >= 0
            ? prevList.map((p, i) => (i === idx ? updated : p))
            : [...prevList, updated];
        liveProjects.set(hostId, nextList);
      } else if (ev.event.kind === 'task_created') {
        const created = ev.event.task;
        const prevList = liveTasks.get(hostId) ?? [];
        const exists = prevList.some((t) => t.taskId === created.taskId);
        const nextList = exists
          ? prevList.map((t) => (t.taskId === created.taskId ? created : t))
          : [created, ...prevList];
        liveTasks.set(hostId, nextList);
      } else if (ev.event.kind === 'executor_switched' && ev.taskId) {
        const nextTriple = ev.event.to;
        const nextChannel = ev.event.channel_id;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? {
                  ...t,
                  defaultTriple: nextTriple,
                  channelId: nextChannel ?? t.channelId ?? 'default',
                  updatedAtMs: ev.tsMs,
                }
              : t,
          ),
        );
        recordLiveRoutingPrior(liveRoutingPriors, hostId, 'general', nextTriple, 'rescue', ev.tsMs);
      } else if (ev.event.kind === 'task_status_changed' && ev.taskId) {
        const nextStatus = ev.event.status;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? { ...t, status: nextStatus, updatedAtMs: ev.tsMs }
              : t,
          ),
        );
      } else if (ev.event.kind === 'turn_started' && ev.taskId) {
        const turnSeq = ev.event.turn_seq;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            if (t.status === 'completed' || t.status === 'cancelled') return t;
            return {
              ...t,
              status: 'running',
              lastTurnSeq: Math.max(t.lastTurnSeq, turnSeq),
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'turn_completed' && ev.taskId) {
        const turnSeq = ev.event.turn_seq;
        const prevList = liveTasks.get(hostId) ?? [];
        const matchedTask = prevList.find((t) => t.taskId === ev.taskId);
        if (matchedTask) {
          recordLiveRoutingPrior(
            liveRoutingPriors,
            hostId,
            'general',
            matchedTask.defaultTriple,
            'golden',
            ev.tsMs,
          );
        }
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            if (t.status === 'completed' || t.status === 'cancelled') return t;
            return {
              ...t,
              status: t.status === 'running' ? 'paused_standby' : t.status,
              lastTurnSeq: Math.max(t.lastTurnSeq, turnSeq),
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'turn_failed' && ev.taskId) {
        const turnSeq = ev.event.turn_seq;
        const nextFailedStatus =
          ev.event.category === 'auth_expired' ||
          ev.event.category === 'boot_timeout' ||
          ev.event.category === 'rate_limit_exhausted'
            ? ('paused_standby' as const)
            : ('failed' as const);
        const prevList = liveTasks.get(hostId) ?? [];
        const matchedTask = prevList.find((t) => t.taskId === ev.taskId);
        if (matchedTask) {
          recordLiveRoutingPrior(
            liveRoutingPriors,
            hostId,
            'general',
            matchedTask.defaultTriple,
            'failure',
            ev.tsMs,
          );
        }
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            if (t.status === 'completed' || t.status === 'cancelled') return t;
            return {
              ...t,
              status: nextFailedStatus,
              lastTurnSeq: Math.max(t.lastTurnSeq, turnSeq),
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'approval_requested' && ev.taskId) {
        const apprEv = ev.event;
        const prevApprovals = livePendingApprovals.get(hostId) ?? [];
        const nextSummary: PendingApprovalSummary = {
          approvalId: apprEv.approval_id,
          taskId: ev.taskId,
          sessionId: ev.sessionId ?? '',
          risk: apprEv.risk,
          toolName: apprEv.tool_name,
          inputJson: apprEv.input_json,
          supportsUpdatedInput: apprEv.supports_updated_input,
          sessionTrustPrefix: apprEv.session_trust_prefix ?? null,
          hibernated: apprEv.hibernated ?? false,
          createdAtMs: ev.tsMs,
        };
        livePendingApprovals.set(hostId, [
          ...prevApprovals.filter((a) => a.approvalId !== apprEv.approval_id),
          nextSummary,
        ]);
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            if (t.status === 'completed' || t.status === 'cancelled') return t;
            return {
              ...t,
              status: 'awaiting_approval',
              pendingApprovalCount: (t.pendingApprovalCount ?? 0) + 1,
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'approval_hibernated') {
        const hibId = ev.event.approval_id;
        const prevApprovals = livePendingApprovals.get(hostId) ?? [];
        livePendingApprovals.set(
          hostId,
          prevApprovals.map((a) =>
            a.approvalId === hibId ? { ...a, hibernated: true } : a,
          ),
        );
      } else if (ev.event.kind === 'approval_resolved' && ev.taskId) {
        const resolvedId = ev.event.approval_id;
        const prevApprovals = livePendingApprovals.get(hostId) ?? [];
        livePendingApprovals.set(
          hostId,
          prevApprovals.filter((a) => a.approvalId !== resolvedId),
        );
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            const nextPending = Math.max(0, (t.pendingApprovalCount ?? 1) - 1);
            return {
              ...t,
              status:
                nextPending === 0 && t.status === 'awaiting_approval'
                  ? 'running'
                  : t.status,
              pendingApprovalCount: nextPending,
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'task_mute_updated' && ev.taskId) {
        const mutedUntilMs = ev.event.muted_until_ms;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? {
                  ...t,
                  mutedUntilMs: mutedUntilMs ?? undefined,
                  updatedAtMs: ev.tsMs,
                }
              : t,
          ),
        );
      } else if (ev.event.kind === 'task_archived' && ev.taskId) {
        const archivedAtMs = ev.event.archived
          ? (ev.event.archived_at_ms ?? ev.tsMs)
          : undefined;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? {
                  ...t,
                  archivedAtMs,
                  updatedAtMs: ev.tsMs,
                }
              : t,
          ),
        );
      } else if (ev.event.kind === 'worktree_gc_executed') {
        const cleanedSet = new Set(ev.event.cleaned_task_ids);
        if (cleanedSet.size > 0) {
          const prevList = liveTasks.get(hostId) ?? [];
          liveTasks.set(
            hostId,
            prevList.map((t) =>
              cleanedSet.has(t.taskId)
                ? {
                    ...t,
                    worktreePath: null,
                    updatedAtMs: ev.tsMs,
                  }
                : t,
            ),
          );
          for (const cleanedId of cleanedSet) {
            liveTaskAssets.delete(`${hostId}:${cleanedId}`);
          }
        }
      } else if (ev.event.kind === 'session_trust_updated' && ev.taskId) {
        const nextRules = ev.event.rules;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? { ...t, sessionTrustRules: nextRules, updatedAtMs: ev.tsMs }
              : t,
          ),
        );
      } else if (ev.event.kind === 'external_session_synced' && ev.taskId) {
        const extEv = ev.event;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? {
                  ...t,
                  externalTakeover: {
                    externalId: extEv.external_id,
                    harness: extEv.harness,
                    released: extEv.released,
                    resumeCommand:
                      extEv.resume_command ?? t.externalTakeover?.resumeCommand ?? '',
                    syncedCursorBytes: t.externalTakeover?.syncedCursorBytes ?? 0,
                  },
                  updatedAtMs: ev.tsMs,
                }
              : t,
          ),
        );
      } else if (ev.event.kind === 'goal_iterated' && ev.taskId && ev.event.goal_state) {
        const nextGoalState = ev.event.goal_state;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? { ...t, goalState: nextGoalState, updatedAtMs: ev.tsMs }
              : t,
          ),
        );
      } else if (ev.event.kind === 'plan_submitted' && ev.taskId) {
        const planEv = ev.event;
        let parsedPlan = planEv.plan;
        if (!parsedPlan) {
          try {
            const steps = JSON.parse(planEv.steps_json);
            if (Array.isArray(steps)) {
              parsedPlan = {
                planId: planEv.plan_id,
                taskId: ev.taskId,
                summary: planEv.summary ?? null,
                steps,
                status: 'pending_approval',
                feedback: null,
                decidedBy: null,
                createdAtMs: ev.tsMs,
                decidedAtMs: null,
              };
            }
          } catch {
            parsedPlan = undefined;
          }
        }
        if (parsedPlan) {
          const nextPlan = parsedPlan;
          const prevList = liveTasks.get(hostId) ?? [];
          liveTasks.set(
            hostId,
            prevList.map((t) => {
              if (t.taskId !== ev.taskId) return t;
              const isTerminal = t.status === 'completed' || t.status === 'cancelled';
              return {
                ...t,
                status: isTerminal ? t.status : ('awaiting_approval' as const),
                activePlan: nextPlan,
                updatedAtMs: ev.tsMs,
              };
            }),
          );
        }
      } else if (ev.event.kind === 'plan_decided' && ev.taskId) {
        const decidedEv = ev.event;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            const prevPlan = t.activePlan;
            const nextPlan =
              prevPlan && prevPlan.planId === decidedEv.plan_id
                ? {
                    ...prevPlan,
                    status: decidedEv.approved
                      ? ('approved' as const)
                      : ('revision_requested' as const),
                    feedback: decidedEv.feedback ?? prevPlan.feedback,
                    decidedBy: decidedEv.decided_by ?? prevPlan.decidedBy,
                    decidedAtMs: ev.tsMs,
                  }
                : prevPlan;
            const nextStatus =
              t.status === 'awaiting_approval' && (t.pendingApprovalCount ?? 0) === 0
                ? decidedEv.approved
                  ? ('running' as const)
                  : ('planning' as const)
                : t.status;
            return {
              ...t,
              status: nextStatus,
              activePlan: nextPlan,
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'team_templates_updated') {
        liveTeamTemplates.set(hostId, ev.event.templates);
        writeStoredTeamTemplates(hostId, ev.event.templates);
      } else if (ev.event.kind === 'team_topology_updated' && ev.taskId) {
        const nextTopology = ev.event.topology;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) =>
            t.taskId === ev.taskId
              ? { ...t, teamTopology: nextTopology, updatedAtMs: ev.tsMs }
              : t,
          ),
        );
      } else if (ev.event.kind === 'agents_md_sync_proposed' && ev.taskId) {
        const proposed = ev.event.proposal;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            const baseTopology: TaskTeamTopologySnapshot = t.teamTopology ?? {
              templateId: 'builtin-flagship-5-role',
              templateName: '旗舰 5 角色团队',
              roles: [],
              subtasks: [],
              agentsMdProposals: [],
            };
            const rest = baseTopology.agentsMdProposals.filter(
              (p) => p.proposalId !== proposed.proposalId,
            );
            return {
              ...t,
              teamTopology: {
                ...baseTopology,
                agentsMdProposals: [...rest, proposed],
              },
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'agents_md_sync_decided' && ev.taskId) {
        const decidedEv = ev.event;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId || !t.teamTopology) return t;
            return {
              ...t,
              teamTopology: {
                ...t.teamTopology,
                agentsMdProposals: t.teamTopology.agentsMdProposals.map((p) =>
                  p.proposalId === decidedEv.proposal_id
                    ? {
                        ...p,
                        status: decidedEv.approved
                          ? ('approved' as const)
                          : ('revision_requested' as const),
                        decidedBy: decidedEv.decided_by ?? p.decidedBy,
                      }
                    : p,
                ),
              },
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'supervisor_noted' && ev.taskId) {
        const notedEv = ev.event;
        const prevList = liveTasks.get(hostId) ?? [];
        liveTasks.set(
          hostId,
          prevList.map((t) => {
            if (t.taskId !== ev.taskId) return t;
            const baseTopology: TaskTeamTopologySnapshot = t.teamTopology ?? {
              templateId: 'builtin-flagship-5-role',
              templateName: '旗舰 5 角色团队',
              roles: [],
              subtasks: [],
              agentsMdProposals: [],
            };
            const prevSup = baseTopology.supervisor ?? {
              activeFlight: false,
              zeroResidentProcess: true,
              lastInspectedEventSeq: ev.eventSeq,
              lastWakeupAtMs: ev.tsMs,
              nextPeriodicCheckAtMs: null,
              stallDeadlineAtMs: null,
              sharedQuotaThrottled: false,
              coalescedPendingTriggers: 0,
              activeEscalation: null,
              recentNotes: [],
            };
            const noteId = `sn-seq-${ev.eventSeq}`;
            const nextNotes = prevSup.recentNotes.some((n) => n.noteId === noteId)
              ? prevSup.recentNotes
              : [
                  ...prevSup.recentNotes,
                  {
                    noteId,
                    trigger: notedEv.trigger,
                    summary: notedEv.note,
                    escalated: notedEv.escalated,
                    createdAtMs: ev.tsMs,
                  },
                ].slice(-200);
            return {
              ...t,
              teamTopology: {
                ...baseTopology,
                supervisor: {
                  ...prevSup,
                  lastInspectedEventSeq: Math.max(
                    prevSup.lastInspectedEventSeq,
                    ev.eventSeq,
                  ),
                  lastWakeupAtMs: ev.tsMs,
                  activeEscalation:
                    notedEv.escalated && notedEv.escalation
                      ? notedEv.escalation
                      : prevSup.activeEscalation,
                  recentNotes: nextNotes,
                },
              },
              updatedAtMs: ev.tsMs,
            };
          }),
        );
      } else if (ev.event.kind === 'asset_produced' && ev.taskId) {
        const assetEv = ev.event;
        const scopeKey = `${hostId}:${ev.taskId}`;
        const prevAssets = liveTaskAssets.get(scopeKey) ?? [];
        const ext =
          assetEv.mime === 'image/jpeg'
            ? 'jpg'
            : assetEv.mime === 'image/webp'
              ? 'webp'
              : 'png';
        const relPath =
          assetEv.rel_path && assetEv.rel_path.trim().length > 0
            ? assetEv.rel_path
            : `.agents/task/assets/${assetEv.blake3_hex}.${ext}`;
        const isLocalRefRole =
          typeof assetEv.role === 'object' &&
          assetEv.role !== null &&
          'custom' in assetEv.role &&
          assetEv.role.custom === 'local_reference';
        // Only `ready` `/input-` rows are plain Composer uploads; any `pending`/`adopted`/`rejected`
        // `AssetProduced` record (including promoted `/input-` assets) is a `design_mockup`.
        const kind =
          assetEv.state === 'ready' && relPath.includes('/input-') && !isLocalRefRole
            ? 'user_input_image'
            : 'design_mockup';
        const prevMatch = prevAssets.find((a) => a.blake3Hex === assetEv.blake3_hex);
        const nextSummary: TaskAssetSummary = {
          taskId: ev.taskId,
          blake3Hex: assetEv.blake3_hex,
          kind,
          mime: assetEv.mime,
          relPath,
          byteLen: assetEv.byte_len || prevMatch?.byteLen || 0,
          width: assetEv.width || prevMatch?.width || 0,
          height: assetEv.height || prevMatch?.height || 0,
          role: assetEv.role,
          state: assetEv.state,
          prompt: assetEv.prompt ?? prevMatch?.prompt ?? null,
          createdAtMs: prevMatch?.createdAtMs ?? ev.tsMs,
        };
        const nextList = [
          nextSummary,
          ...prevAssets.filter((a) => a.blake3Hex !== assetEv.blake3_hex),
        ].sort((a, b) => b.createdAtMs - a.createdAtMs);
        liveTaskAssets.set(scopeKey, nextList);
        syncIosAdoptedPins(hostId, ev.taskId, nextList, false);
      } else if (ev.event.kind === 'cron_jobs_updated') {
        const sorted = sortCronJobsForDisplay(ev.event.jobs);
        liveCronJobs.set(hostId, sorted);
        writeStoredCronJobs(hostId, sorted);
      } else if (ev.event.kind === 'cron_job_fired') {
        const fired = ev.event;
        const prevJobs = liveCronJobs.get(hostId) ?? readStoredCronJobs(hostId);
        const nextJobs = prevJobs.map((j) => {
          if (j.cronId !== fired.cron_id) return j;
          if (j.payload.recentRuns.some((r) => r.runId === fired.run.runId)) return j;
          const nextCount = j.runCount + 1;
          const hitMax = j.maxRuns !== null && nextCount >= j.maxRuns;
          return {
            ...j,
            runCount: nextCount,
            enabled: hitMax ? false : j.enabled,
            nextFireAtMs: hitMax ? null : j.nextFireAtMs,
            lastFiredAtMs: fired.run.firedAtMs,
            payload: {
              ...j.payload,
              recentRuns: [fired.run, ...j.payload.recentRuns].slice(0, CRON_MAX_RECENT_RUNS),
            },
          };
        });
        liveCronJobs.set(hostId, nextJobs);
        writeStoredCronJobs(hostId, nextJobs);
      } else if (ev.event.kind === 'offline_command_skipped') {
        emitConnectionEvent({
          type: 'offline_command_skipped',
          notice: {
            hostId,
            hostAlias,
            clientCmdId: ev.event.client_cmd_id,
            reason: ev.event.reason,
            restoredDraft: ev.event.restored_draft,
            tsMs: ev.tsMs,
          },
        });
      }
      dispatchEventBatch(hostId, [ev]);
    }
  }

  /**
   * Opens (or re-opens for `since_seq` catch-up) a binary `/ws/e2ee` stream, sends
   * `RelayPacket::SubscribeClient`, and decrypts incoming `BlindWireFrame` events via `cc-client-wasm`.
   */
  function connectBrowserRelayStream(
    rec: StoredLiveHostRecord,
    opts?: { forceReconnect?: boolean },
  ): Promise<HostConnectionSnapshot> {
    const hostId = rec.summary.hostId;
    const hostAlias = rec.summary.alias;
    const queue = readStoredQueue(hostId);
    const wasm = resolveWasmRuntime(injectedWasm);
    const connEpoch = resetEpoch;

    if (
      typeof WebSocket === 'undefined' ||
      !rec.relayWsUrl ||
      !rec.hostEd25519PubHex ||
      !rec.sessionKeyHex ||
      !wasm
    ) {
      const openLan = activeLanSessions.get(hostId);
      const prevSnap = liveSnapshots.get(hostId);
      const offlineSnap = openLan?.isOpen()
        ? buildSnapshot(hostId, hostAlias, queue, {
            online: true,
            relayReachable: false,
            rttUs: prevSnap?.rttUs ?? openLan.rttUs,
            lastEventSeq: Math.max(rec.lastEventSeq, prevSnap?.lastEventSeq ?? 0),
            statusError: null,
            lanTransportKind: 'str0m_webrtc',
            relayBytesOffloaded: prevSnap?.relayBytesOffloaded,
          })
        : buildSnapshot(hostId, hostAlias, queue, {
            online: false,
            relayReachable: false,
            rttUs: null,
            lastEventSeq: rec.lastEventSeq,
            statusError: makeAppError(
              'RELAY_UNREACHABLE',
              '无法连接零知识中继节点，离线信箱暂不可达，同机与局域网直连不受影响',
              'reconnect_now',
              '立即重连',
              hostAlias,
            ),
            relayBytesOffloaded: prevSnap?.relayBytesOffloaded,
          });
      liveSnapshots.set(hostId, offlineSnap);
      emitConnectionEvent({ type: 'snapshot_updated', snapshot: offlineSnap });
      return Promise.resolve(offlineSnap);
    }

    if (opts?.forceReconnect) {
      closeHostSocket(hostId);
    } else if (activeSockets.has(hostId)) {
      return Promise.resolve(
        liveSnapshots.get(hostId) ??
          buildSnapshot(hostId, hostAlias, queue, {
            online: rec.summary.online,
            relayReachable: true,
            rttUs: rec.summary.rttMs === null ? null : rec.summary.rttMs * 1000,
            lastEventSeq: rec.lastEventSeq,
            statusError: null,
          }),
      );
    }

    const wsUrl = rec.relayWsUrl;
    const hostEd25519PubHex = rec.hostEd25519PubHex;
    const sinceSeq = Math.max(rec.lastEventSeq, liveSnapshots.get(hostId)?.lastEventSeq ?? 0);

    // Refresh rotated ephemeral Relay stream key on forceReconnect when full WASM PoP handshake is available (`S-36`).
    if (
      opts?.forceReconnect &&
      rec.hostX25519PubHex &&
      rec.clientEd25519SeedHex &&
      rec.clientX25519SeedHex &&
      wasm.encode_relay_wss_handshake_packet &&
      wasm.decode_relay_wss_rpc_reply_json
    ) {
      let subPacket: Uint8Array;
      let hsPacket: Uint8Array;
      const hsReqId = allocateLiveWssRpcReqId();
      try {
        subPacket = wasm.encode_relay_subscribe_client(
          hostEd25519PubHex,
          Number.MAX_SAFE_INTEGER,
        );
        hsPacket = wasm.encode_relay_wss_handshake_packet(
          rec.hostX25519PubHex,
          hostEd25519PubHex,
          rec.clientEd25519SeedHex,
          rec.clientX25519SeedHex,
          hsReqId,
          0,
        );
      } catch (err) {
        const errSnap = buildSnapshot(hostId, hostAlias, readStoredQueue(hostId), {
          online: false,
          relayReachable: false,
          rttUs: null,
          lastEventSeq: sinceSeq,
          statusError: parseWasmThrownError(err, hostAlias),
        });
        liveSnapshots.set(hostId, errSnap);
        emitConnectionEvent({ type: 'snapshot_updated', snapshot: errSnap });
        return Promise.resolve(errSnap);
      }
      let hsEntry: { timerId: number; abort: () => void } | null = null;
      let handshakeAborted = false;
      const clearTrackedHandshake = () => {
        if (hsEntry && activeHandshakes.get(hostId) === hsEntry) {
          activeHandshakes.delete(hostId);
        }
        hsEntry = null;
      };
      return sendRelayWssRpcOverWs(
        wsUrl,
        subPacket,
        hsPacket,
        hsReqId,
        rec.clientX25519SeedHex,
        wasm,
        hostAlias,
        2500,
        (abortFn) => {
          hsEntry = {
            timerId: 0,
            abort: () => {
              handshakeAborted = true;
              abortFn();
            },
          };
          activeHandshakes.set(hostId, hsEntry);
        },
      )
        .then((res) => {
          clearTrackedHandshake();
          if (connEpoch !== resetEpoch || handshakeAborted) {
            return buildSnapshot(hostId, hostAlias, [], {
              online: false,
              relayReachable: false,
              rttUs: null,
              lastEventSeq: 0,
              statusError: null,
            });
          }
          if (!res.hostOnline) {
            const offlineSnap = buildSnapshot(hostId, hostAlias, readStoredQueue(hostId), {
              online: false,
              relayReachable: true,
              rttUs: null,
              lastEventSeq: sinceSeq,
              statusError: null,
            });
            liveSnapshots.set(hostId, offlineSnap);
            emitConnectionEvent({ type: 'snapshot_updated', snapshot: offlineSnap });
            return offlineSnap;
          }
          if (res.reply.kind === 'handshake_welcome' && res.reply.error) {
            const errSnap = buildSnapshot(hostId, hostAlias, readStoredQueue(hostId), {
              online: false,
              relayReachable: true,
              rttUs: null,
              lastEventSeq: sinceSeq,
              statusError: res.reply.error,
            });
            liveSnapshots.set(hostId, errSnap);
            emitConnectionEvent({ type: 'snapshot_updated', snapshot: errSnap });
            return errSnap;
          }
          const refreshedKey =
            res.reply.kind === 'handshake_welcome' && res.reply.relaySessionKeyHex
              ? res.reply.relaySessionKeyHex
              : rec.sessionKeyHex;
          const nextRec: StoredLiveHostRecord = {
            ...rec,
            sessionKeyHex: refreshedKey,
          };
          upsertStoredHost(nextRec);
          return connectBrowserRelayStream(nextRec, { forceReconnect: false });
        })
        .catch(() => {
          clearTrackedHandshake();
          if (connEpoch !== resetEpoch || handshakeAborted) {
            return buildSnapshot(hostId, hostAlias, [], {
              online: false,
              relayReachable: false,
              rttUs: null,
              lastEventSeq: 0,
              statusError: null,
            });
          }
          return connectBrowserRelayStream(rec, { forceReconnect: false });
        });
    }

    const cipher = wasm.createSessionCipher(rec.sessionKeyHex);
    const t0 = typeof performance !== 'undefined' ? performance.now() : Date.now();

    return new Promise<HostConnectionSnapshot>((resolve) => {
      let handshakeSettled = false;
      let handshakeEntry: { timerId: number; abort: () => void } | null = null;
      const clearTimer = () => {
        if (handshakeEntry !== null) {
          window.clearTimeout(handshakeEntry.timerId);
          if (activeHandshakes.get(hostId) === handshakeEntry) {
            activeHandshakes.delete(hostId);
          }
          handshakeEntry = null;
        }
      };
      const settleHandshake = (snap: HostConnectionSnapshot) => {
        if (handshakeSettled) return;
        handshakeSettled = true;
        clearTimer();
        resolve(snap);
      };
      const abortHandshake = () => {
        settleHandshake(
          buildSnapshot(hostId, hostAlias, [], {
            online: false,
            relayReachable: false,
            rttUs: null,
            lastEventSeq: 0,
            statusError: null,
          }),
        );
      };

      const failOffline = () => {
        clearTimer();
        if (connEpoch !== resetEpoch) {
          abortHandshake();
          return;
        }
        const currentRec = findStoredHost(hostId) ?? rec;
        const currentQueue = readStoredQueue(hostId);
        const openLan = activeLanSessions.get(hostId);
        const prevSnap = liveSnapshots.get(hostId);
        const snap = openLan?.isOpen()
          ? buildSnapshot(hostId, hostAlias, currentQueue, {
              online: true,
              relayReachable: false,
              rttUs: prevSnap?.rttUs ?? openLan.rttUs,
              lastEventSeq: Math.max(currentRec.lastEventSeq, prevSnap?.lastEventSeq ?? 0),
              statusError: null,
              lanTransportKind: 'str0m_webrtc',
              relayBytesOffloaded: prevSnap?.relayBytesOffloaded,
            })
          : buildSnapshot(hostId, hostAlias, currentQueue, {
              online: false,
              relayReachable: false,
              rttUs: null,
              lastEventSeq: currentRec.lastEventSeq,
              statusError: makeAppError(
                'RELAY_UNREACHABLE',
                '无法连接零知识中继节点，离线信箱暂不可达，同机与局域网直连不受影响',
                'reconnect_now',
                '立即重连',
                hostAlias,
              ),
              relayBytesOffloaded: prevSnap?.relayBytesOffloaded,
            });
        liveSnapshots.set(hostId, snap);
        emitConnectionEvent({ type: 'snapshot_updated', snapshot: snap });
        settleHandshake(snap);
      };

      const timerId = window.setTimeout(() => {
        if (connEpoch !== resetEpoch) {
          abortHandshake();
          return;
        }
        failOffline();
      }, 2500);
      handshakeEntry = { timerId, abort: abortHandshake };
      activeHandshakes.set(hostId, handshakeEntry);

      try {
        const ws = new WebSocket(wsUrl);
        ws.binaryType = 'arraybuffer';
        activeSockets.set(hostId, ws);
        activeCiphers.set(hostId, cipher);

        ws.onopen = () => {
          if (connEpoch !== resetEpoch || activeSockets.get(hostId) !== ws) {
            try {
              ws.close();
            } catch {
              // Ignore close errors
            }
            return;
          }
          try {
            const subPacket = wasm.encode_relay_subscribe_client(hostEd25519PubHex, sinceSeq);
            ws.send(subPacket);
          } catch {
            if (activeSockets.get(hostId) === ws) {
              activeSockets.delete(hostId);
              activeCiphers.delete(hostId);
            }
            ws.onclose = null;
            ws.onerror = null;
            try {
              ws.close();
            } catch {
              // Ignore close errors
            }
            failOffline();
          }
        };

        ws.onmessage = (evt) => {
          void messageDataToBytes(evt.data).then((bytes) => {
            if (!bytes || connEpoch !== resetEpoch || activeSockets.get(hostId) !== ws) return;
            let decoded: DecodedRelayStreamPacket;
            try {
              decoded = JSON.parse(
                cipher.decode_relay_packet_and_open_event(bytes),
              ) as DecodedRelayStreamPacket;
            } catch {
              return;
            }

            if (decoded.kind === 'subscribe_client_ack') {
              const t1 = typeof performance !== 'undefined' ? performance.now() : Date.now();
              const rttUs = Math.max(100, Math.round((t1 - t0) * 1000));
              const currentRec = findStoredHost(hostId) ?? rec;
              const currentQueue = readStoredQueue(hostId);
              const openLan = activeLanSessions.get(hostId);
              const prevSnap = liveSnapshots.get(hostId);
              const snap = openLan?.isOpen()
                ? buildSnapshot(hostId, hostAlias, currentQueue, {
                    online: true,
                    relayReachable: true,
                    rttUs: prevSnap?.rttUs ?? openLan.rttUs,
                    lastEventSeq: Math.max(currentRec.lastEventSeq, prevSnap?.lastEventSeq ?? 0),
                    statusError: null,
                    lanTransportKind: 'str0m_webrtc',
                    relayBytesOffloaded: prevSnap?.relayBytesOffloaded,
                  })
                : buildSnapshot(hostId, hostAlias, currentQueue, {
                    online: decoded.hostOnline,
                    relayReachable: true,
                    rttUs: decoded.hostOnline ? rttUs : null,
                    lastEventSeq: Math.max(
                      currentRec.lastEventSeq,
                      liveSnapshots.get(hostId)?.lastEventSeq ?? 0,
                    ),
                    statusError: null,
                    relayBytesOffloaded: prevSnap?.relayBytesOffloaded,
                  });
              liveSnapshots.set(hostId, snap);
              emitConnectionEvent({ type: 'snapshot_updated', snapshot: snap });
              settleHandshake(snap);
              return;
            }

            handleDecodedStreamPayload(hostId, hostAlias, sinceSeq, decoded);
          });
        };

        ws.onerror = () => {
          if (connEpoch !== resetEpoch) {
            abortHandshake();
            return;
          }
          if (activeSockets.get(hostId) === ws) {
            activeSockets.delete(hostId);
            activeCiphers.delete(hostId);
            failOffline();
          } else {
            abortHandshake();
          }
        };

        ws.onclose = () => {
          if (connEpoch !== resetEpoch) {
            abortHandshake();
            return;
          }
          if (activeSockets.get(hostId) === ws) {
            activeSockets.delete(hostId);
            activeCiphers.delete(hostId);
            failOffline();
          } else {
            abortHandshake();
          }
        };
      } catch {
        activeSockets.delete(hostId);
        activeCiphers.delete(hostId);
        failOffline();
      }
    });
  }

  return {
    mode,
    async listHosts(): Promise<HostSummary[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<HostSummary[]>('cc_list_hosts');
      }
      return readStoredHosts().map((r) => r.summary);
    },
    async getHostDoctor(hostId: string): Promise<HostDoctorReport> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<HostDoctorReport>('cc_get_host_doctor', { hostId });
      }
      return (
        liveDoctorReports.get(hostId) ?? {
          hostId,
          serviceActive: false,
          toolsJson: '[]',
          checkedAtMs: 0,
          discoveredModels: [],
          channels: [],
        }
      );
    },
    async getSecurityPosture(hostId: string): Promise<SecurityPostureReport> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<SecurityPostureReport>('cc_get_security_posture', { hostId });
      }
      const cached = liveSecurityPosture.get(hostId);
      if (cached) {
        return {
          ...cached,
          checks: cached.checks.map((c) => ({ ...c })),
        };
      }
      return {
        hostId,
        checkedAtMs: 0,
        passedCount: 0,
        totalCount: 6,
        dataDirPath: '~/.cc-agent-rs',
        dataDirPermissionsTight: true,
        activeDeviceCount: 1,
        revokedDeviceCount: 0,
        checks: [],
      };
    },
    async previewV1ProjectImport(
      hostId: string,
      manifestPath: string,
    ): Promise<V1ProjectImportPreview> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<V1ProjectImportPreview>('cc_preview_v1_project_import', {
          hostId,
          manifestPath,
        });
      }
      const snap = liveSnapshots.get(hostId);
      if (!snap || snap.routeTier === 'offline' || snap.phase === 'offline') {
        throw makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '宿主机离线，恢复在线后可执行只读导入与切流签署',
          'retry_pairing_connect',
          '重试连接',
          hostId,
        );
      }
      throw makeAppError(
        'V1_MANIFEST_NOT_FOUND',
        '未找到指定的只读 v1 清单文件，请核对路径后重试',
        'edit_manifest_path',
        '修改路径',
        hostId,
      );
    },
    async getBurnInCutoverReport(hostId: string): Promise<BurnInCutoverReport> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<BurnInCutoverReport>('cc_get_burnin_cutover_report', { hostId });
      }
      const cached = liveBurnInReports.get(hostId);
      if (cached) {
        return {
          ...cached,
          metrics: cached.metrics.map((m) => ({ ...m })),
          goldenScenarios: cached.goldenScenarios.map((g) => ({ ...g })),
        };
      }
      return {
        hostId,
        generatedAtMs: 0,
        burninDaysElapsed: 0,
        isolationVerified: true,
        metrics: [],
        goldenScenarios: [],
        readyForCutover: false,
        signedOffAtMs: null,
        signedOffNote: null,
      };
    },
    async getSelfEvolutionSnapshot(
      hostId: string,
      projectId?: string,
      taskId?: string,
    ): Promise<SelfEvolutionSnapshotDto> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<SelfEvolutionSnapshotDto>('cc_get_self_evolution_snapshot', {
          hostId,
          projectId: projectId ?? null,
          taskId: taskId ?? null,
        });
      }
      const cur = getOrCreateLiveSelfEvolution(hostId, liveSelfEvolution);
      const filteredItems = projectId
        ? cur.items.filter((it) => it.scope === 'global' || it.projectId === projectId)
        : cur.items;
      const activeTask = taskId
        ? (liveTasks.get(hostId) ?? []).find((t) => t.taskId === taskId)
        : undefined;
      const projectedMgm =
        cur.mgmSuggestion ??
        computeProjectedLiveMgmSuggestion(
          liveRoutingPriors.get(hostId),
          activeTask?.defaultTriple,
          liveQuotas.get(hostId) ?? [],
          liveDoctorReports.get(hostId),
        );
      return {
        ...cur,
        items: filteredItems.map((it) => ({ ...it, triggerGlobs: [...it.triggerGlobs] })),
        recentEpisodes: cur.recentEpisodes.map((ep) => ({ ...ep })),
        turn1Bundle: computeProjectedTurn1Bundle(filteredItems),
        mgmSuggestion: projectedMgm,
      };
    },
    async listLearningRevisions(hostId: string, itemId: string): Promise<LearningRevisionDto[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<LearningRevisionDto[]>('cc_list_learning_revisions', { hostId, itemId });
      }
      return (liveLearningRevisions.get(`${hostId}:${itemId}`) ?? []).map((r) => ({ ...r }));
    },
    async getOptimizationConsoleSnapshot(
      hostId: string,
      projectId: string,
    ): Promise<OptimizationConsoleSnapshotDto> {
      const invoke = getTauriInvoke();
      if (invoke) {
        const snap = await invoke<OptimizationConsoleSnapshotDto>(
          'cc_get_optimization_console_snapshot',
          { hostId, projectId },
        );
        for (const run of snap.recentRuns) {
          liveOptimizationRunProjects.set(`${hostId}:${run.runId}`, run.projectId);
        }
        return snap;
      }
      const cur = getOrCreateLiveOptimizationSnapshot(hostId, projectId, liveOptimizationSnapshots);
      const se = liveSelfEvolution.get(hostId);
      const foundationBridge = se
        ? computeLiveFoundationBridge(se, projectId)
        : cur.foundationBridge;
      return {
        ...cur,
        foundationBridge,
        featureNodes: cur.featureNodes.map((n) => ({
          ...n,
          allowedPaths: [...n.allowedPaths],
          failureBlacklist: [...n.failureBlacklist],
          microSpecs: n.microSpecs.map((s) => ({
            ...s,
            allowedPaths: [...s.allowedPaths],
            neighborInvariants: [...s.neighborInvariants],
            fastVerifyCommands: [...s.fastVerifyCommands],
          })),
        })),
        findings: cur.findings.map((f) => ({ ...f })),
        recentRuns: cur.recentRuns.map((r) => ({
          ...r,
          claimedFindingIds: [...r.claimedFindingIds],
          touchedPaths: [...r.touchedPaths],
          roleReceipts: r.roleReceipts.map((rc) => ({ ...rc, triple: { ...rc.triple } })),
        })),
        nextCandidate:
          cur.nextCandidate ??
          computeLiveNextCandidate(cur.featureNodes, foundationBridge, Date.now()),
      };
    },
    async initOptimizationFeatureTree(
      hostId: string,
      projectId: string,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return this.sendCommand(
        hostId,
        { type: 'init_optimization_feature_tree', project_id: projectId },
        options,
      );
    },
    async updateOptimizationConfig(
      hostId: string,
      config: ProjectOptimizationConfigDto,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return this.sendCommand(
        hostId,
        { type: 'update_optimization_config', config },
        options,
      );
    },
    async startOptimizationRun(
      hostId: string,
      input: StartOptimizationRunInput,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return this.sendCommand(
        hostId,
        { type: 'start_optimization_run', input },
        options,
      );
    },
    async getOptimizationDiff(
      hostId: string,
      runId: string,
    ): Promise<OptimizationDiffResultDto> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<OptimizationDiffResultDto>('cc_get_optimization_diff', { hostId, runId });
      }
      const cached = liveOptimizationDiffs.get(`${hostId}:${runId}`);
      if (cached) return { ...cached };
      const projectId = liveOptimizationRunProjects.get(`${hostId}:${runId}`) ?? '';
      const snap = projectId
        ? liveOptimizationSnapshots.get(`${hostId}:${projectId}`)
        : undefined;
      const run = snap?.recentRuns.find((r) => r.runId === runId);
      if (run) {
        const diffText = synthesizeLiveProjectedDiff(run);
        const byteLen = new TextEncoder().encode(diffText).length;
        return {
          runId: run.runId,
          projectId: run.projectId,
          tier:
            run.disposition === 'review_ready'
              ? 'live_worktree'
              : run.mergeCommitSha
                ? 'merge_commit_backfill'
                : 'offline_snapshot',
          truncated: false,
          byteLen,
          unifiedDiff: diffText,
        };
      }
      return {
        runId,
        projectId,
        tier: 'offline_snapshot',
        truncated: false,
        byteLen: 0,
        unifiedDiff: '',
      };
    },
    async approveOptimizationMerge(
      hostId: string,
      runId: string,
      options?: { projectId?: string; preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      const resolvedProjectId =
        options?.projectId ??
        liveOptimizationRunProjects.get(`${hostId}:${runId}`) ??
        (liveProjects.get(hostId) ?? [])[0]?.projectId ??
        '';
      return this.sendCommand(
        hostId,
        {
          type: 'approve_optimization_merge',
          project_id: resolvedProjectId,
          run_id: runId,
        },
        options ? { preferOfflineMailbox: options.preferOfflineMailbox } : undefined,
      );
    },
    async discardOptimizationRun(
      hostId: string,
      runId: string,
      reason?: string,
      options?: { projectId?: string; preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      const resolvedProjectId =
        options?.projectId ??
        liveOptimizationRunProjects.get(`${hostId}:${runId}`) ??
        (liveProjects.get(hostId) ?? [])[0]?.projectId ??
        '';
      return this.sendCommand(
        hostId,
        {
          type: 'discard_optimization_run',
          project_id: resolvedProjectId,
          run_id: runId,
          reason: reason ?? null,
        },
        options ? { preferOfflineMailbox: options.preferOfflineMailbox } : undefined,
      );
    },
    async submitOptimizationFeedback(
      hostId: string,
      projectId: string,
      body: string,
      options?: {
        nodeKey?: string | null;
        filePath?: string | null;
        severity?: OptimizationFindingSeverity | null;
        preferOfflineMailbox?: boolean;
      },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> {
      return this.sendCommand(
        hostId,
        {
          type: 'submit_optimization_feedback',
          project_id: projectId,
          node_key: options?.nodeKey ?? null,
          file_path: options?.filePath ?? null,
          severity: options?.severity ?? null,
          body,
        },
        options ? { preferOfflineMailbox: options.preferOfflineMailbox } : undefined,
      );
    },
    async getEffectiveSettings(
      hostId: string,
      projectId?: string,
      taskId?: string,
    ): Promise<EffectiveSettings> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<EffectiveSettings>('cc_get_effective_settings', {
          hostId,
          projectId: projectId ?? null,
          taskId: taskId ?? null,
        });
      }
      const cached = liveEffectiveSettings.get(hostId);
      if (cached) return { ...cached };
      return {
        hostId,
        defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
        permissionLevel: 'supervised',
        disposalPolicy: 'create_pr',
        relayUrl: findStoredHost(hostId)?.relayWsUrl ?? null,
        managedCloneRoot: '~/.cc-agent-rs/repos',
        dndStartHhmm: null,
        dndEndHhmm: null,
        dndTimezone: null,
        equivalenceGroups: cloneBuiltinEquivalenceGroups(),
        quotaWarningPct: DEFAULT_QUOTA_WARNING_PCT,
      };
    },
    async getTaskDetail(hostId: string, taskId: string): Promise<TaskDetail> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<TaskDetail>('cc_get_task_detail', { hostId, taskId });
      }
      const cached = (liveTasks.get(hostId) ?? []).find((t) => t.taskId === taskId);
      if (cached) {
        return { ...cached, defaultTriple: { ...cached.defaultTriple } };
      }
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
        'retry_pairing_connect',
        '重试连接',
        hostId,
      );
    },
    async listTasks(hostId: string, projectId?: string): Promise<TaskDetail[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<TaskDetail[]>('cc_list_tasks', {
          hostId,
          projectId: projectId ?? null,
        });
      }
      const all = liveTasks.get(hostId) ?? [];
      const filtered = projectId ? all.filter((t) => t.projectId === projectId) : all;
      return filtered.map((t) => ({ ...t, defaultTriple: { ...t.defaultTriple } }));
    },
    async listProjects(hostId: string): Promise<ProjectSummary[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<ProjectSummary[]>('cc_list_projects', { hostId });
      }
      return (liveProjects.get(hostId) ?? []).map((p) => ({
        ...p,
        safeCommands: [...p.safeCommands],
        fallbackChain: (p.fallbackChain ?? []).map((t) => ({ ...t })),
      }));
    },
    async listQuotas(hostId: string): Promise<QuotaSnapshotDto[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<QuotaSnapshotDto[]>('cc_list_quotas', { hostId });
      }
      const cached = liveQuotas.get(hostId) ?? readStoredQuotas(hostId);
      if (!liveQuotas.has(hostId) && cached.length > 0) {
        liveQuotas.set(hostId, cached);
      }
      return cached.map((q) => ({ ...q }));
    },
    async listTeamTemplates(hostId: string): Promise<TeamTemplateDto[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        try {
          const list = await invoke<TeamTemplateDto[]>('cc_list_team_templates', { hostId });
          liveTeamTemplates.set(hostId, list);
          writeStoredTeamTemplates(hostId, list);
          return list;
        } catch {
          // Fall back cleanly to local cached projection (`< 2 ms`)
        }
      }
      const cached = liveTeamTemplates.get(hostId) ?? readStoredTeamTemplates(hostId);
      if (!liveTeamTemplates.has(hostId)) {
        liveTeamTemplates.set(hostId, cached);
      }
      return cached.map((tpl) => ({
        ...tpl,
        bindings: tpl.bindings.map((b) => ({
          ...b,
          primaryTriple: { ...b.primaryTriple },
          fallbackTriples: (b.fallbackTriples ?? []).map((fb) => ({ ...fb })),
        })),
      }));
    },
    async preflightProjectPath(hostId: string, rawPath: string): Promise<ProjectPathPreflight> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<ProjectPathPreflight>('cc_preflight_project_path', { hostId, rawPath });
      }
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机进行实时路径预检，可直接提交由宿主机最终校验',
        'retry_pairing_connect',
        '重试连接',
        hostId,
      );
    },
    async pickHostLocalDirectory(hostId: string): Promise<string | null> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<string | null>('cc_pick_local_directory', { hostId });
      }
      return null;
    },
    async startPairingHandshake(
      codeOrUri: string,
      deviceAlias: string,
      clientForm: ClientForm,
    ): Promise<PairingChallenge> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<PairingChallenge>('cc_start_pairing_handshake', {
          codeOrUri,
          deviceAlias,
          clientForm,
        });
      }
      const check = validatePairingCodeOrUri(codeOrUri);
      const parsed = check.parsed;
      const hostLabel = parsed?.hostAlias ?? parsed?.hostId ?? '目标宿主机';
      if (!check.valid || !parsed) {
        throw makeAppError(
          'PAIRING_TOKEN_EXPIRED',
          check.error ?? '配对码格式无效，请输入完整 cc-agent://pair 链接',
          'reenter_pairing_code',
          '重新输入配对码',
          hostLabel,
        );
      }
      if (
        parsed.kind !== 'uri' ||
        !parsed.hostId ||
        !parsed.hostAlias ||
        !parsed.pairingSlotId ||
        !parsed.hostEd25519PubHex ||
        !parsed.hostX25519PubHex
      ) {
        throw makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通（浏览器 / PWA 端请粘贴或扫描 cc-daemon pair 输出的完整 cc-agent://pair?v=2 链接）',
          'reenter_pairing_code',
          '重新输入配对链接',
          hostLabel,
        );
      }
      if (parsed.expiresAtMs !== undefined && Date.now() > parsed.expiresAtMs) {
        throw makeAppError(
          'PAIRING_TOKEN_EXPIRED',
          '配对码已失效（超 5 分钟），请在宿主机重新运行 cc-daemon pair',
          'reenter_pairing_code',
          '重新输入配对码',
          parsed.hostAlias,
        );
      }

      const wasm = resolveWasmRuntime(injectedWasm);
      if (
        !wasm ||
        !wasm.generate_device_identity_json ||
        !wasm.x25519_ecdh_shared_secret ||
        !wasm.derive_sas_code ||
        !wasm.encode_relay_wss_command_packet ||
        !wasm.encode_relay_wss_handshake_packet ||
        !wasm.decode_relay_wss_rpc_reply_json
      ) {
        throw makeAppError(
          'WASM_RUNTIME_UNAVAILABLE',
          '加密运行时未就绪，暂不可建立端到端连接',
          'reload_wasm_runtime',
          '重新加载运行时',
          parsed.hostAlias,
        );
      }

      const relayWsUrl = parsed.relayUrl ?? inferDefaultRelayWsUrl();
      if (!relayWsUrl) {
        throw makeAppError(
          'RELAY_UNREACHABLE',
          '配对链接未包含零知识中继地址，请在宿主机运行 cc-daemon pair --relay <WS_URL>',
          'reenter_pairing_code',
          '重新输入配对码',
          parsed.hostAlias,
        );
      }

      let identity: GeneratedDeviceIdentity;
      let sasCode: string;
      let subBytes: Uint8Array;
      let pairCmdBytes: Uint8Array;
      const pairCmdId = generateClientCmdUuid();
      const pairReqId = allocateLiveWssRpcReqId();
      try {
        identity = loadOrCreatePwaDeviceIdentity(wasm);
        const sharedSecretHex = wasm.x25519_ecdh_shared_secret(
          identity.x25519SeedHex,
          parsed.hostX25519PubHex,
        );
        sasCode = wasm.derive_sas_code(
          parsed.hostEd25519PubHex,
          identity.ed25519PubkeyHex,
          sharedSecretHex,
        );

        const pairEnvelopeJson = JSON.stringify({
          clientCmdId: pairCmdId,
          hostId: parsed.hostId,
          clientPubkeyHex: identity.ed25519PubkeyHex,
          issuedAtMs: Date.now(),
          command: {
            type: 'complete_pairing_handshake',
            request: {
              pairingSlotId: parsed.pairingSlotId,
              oneTimeToken: parsed.normalizedToken,
              clientEd25519PubHex: identity.ed25519PubkeyHex,
              clientX25519PubHex: identity.x25519PubkeyHex,
              deviceAlias: deviceAlias.trim() || 'iPhone · 主屏幕 PWA',
              clientForm,
            },
            auto_confirm_sas: true,
          },
          ed25519SigHex: null,
        });

        subBytes = wasm.encode_relay_subscribe_client(
          parsed.hostEd25519PubHex,
          Number.MAX_SAFE_INTEGER,
        );
        pairCmdBytes = wasm.encode_relay_wss_command_packet(
          parsed.hostX25519PubHex,
          parsed.hostEd25519PubHex,
          identity.ed25519SeedHex,
          identity.x25519SeedHex,
          pairReqId,
          0,
          pairEnvelopeJson,
        );
      } catch (err) {
        throw parseWasmThrownError(err, parsed.hostAlias);
      }

      const pairEpoch = resetEpoch;
      const pairRes = await sendRelayWssRpcOverWs(
        relayWsUrl,
        subBytes,
        pairCmdBytes,
        pairReqId,
        identity.x25519SeedHex,
        wasm,
        parsed.hostAlias,
        6000,
      );
      if (!pairRes.hostOnline) {
        throw makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '无法联系目标宿主机，请确认 cc-daemon 正在运行且已连接至中继节点',
          'retry_pairing_connect',
          '重试连接',
          parsed.hostAlias,
        );
      }
      if (pairRes.reply.kind === 'rpc_err') {
        throw pairRes.reply.error;
      }
      if (pairRes.reply.kind !== 'rpc_ack') {
        throw makeAppError(
          'FRAME_INTEGRITY_FAILED',
          '宿主机返回了未知配对响应，已安全中止配对',
          'retry_pairing_connect',
          '重试连接',
          parsed.hostAlias,
        );
      }

      // Immediately negotiate active rotated Relay event-stream session key via Ed25519 PoP handshake.
      const hsReqId = allocateLiveWssRpcReqId();
      let hsBytes: Uint8Array;
      try {
        hsBytes = wasm.encode_relay_wss_handshake_packet(
          parsed.hostX25519PubHex,
          parsed.hostEd25519PubHex,
          identity.ed25519SeedHex,
          identity.x25519SeedHex,
          hsReqId,
          0,
        );
      } catch (err) {
        throw parseWasmThrownError(err, parsed.hostAlias);
      }
      const hsRes = await sendRelayWssRpcOverWs(
        relayWsUrl,
        subBytes,
        hsBytes,
        hsReqId,
        identity.x25519SeedHex,
        wasm,
        parsed.hostAlias,
        6000,
      );
      if (
        !hsRes.hostOnline ||
        hsRes.reply.kind !== 'handshake_welcome' ||
        hsRes.reply.error ||
        !hsRes.reply.relaySessionKeyHex
      ) {
        throw (
          (hsRes.hostOnline && hsRes.reply.kind === 'handshake_welcome' && hsRes.reply.error) ||
          makeAppError(
            'PAIRING_HOST_UNREACHABLE',
            '已完成设备登记，但协商端到端流密钥失败，请重试连接',
            'retry_pairing_connect',
            '重试连接',
            parsed.hostAlias,
          )
        );
      }

      if (pairEpoch !== resetEpoch) {
        throw makeAppError(
          'PAIRING_HOST_UNREACHABLE',
          '本地设备缓存已重置，配对流程已安全中止',
          'reenter_pairing_code',
          '重新输入配对码',
          parsed.hostAlias,
        );
      }

      const pairingSessionId = generateClientCmdUuid();
      const hostSummary: HostSummary = {
        hostId: parsed.hostId,
        alias: hsRes.reply.hostAlias || parsed.hostAlias,
        osKind: 'unknown',
        online: true,
        routeTier: 'tier3_relay_wss',
        rttMs: 1,
        lastEventSeq: pairRes.reply.ack.resultSeq ?? 0,
        authorizedDeviceCount: 1,
      };
      const storedRec: StoredLiveHostRecord = {
        summary: hostSummary,
        relayWsUrl,
        hostEd25519PubHex: parsed.hostEd25519PubHex,
        hostX25519PubHex: parsed.hostX25519PubHex,
        sessionKeyHex: hsRes.reply.relaySessionKeyHex,
        clientEd25519SeedHex: identity.ed25519SeedHex,
        clientX25519SeedHex: identity.x25519SeedHex,
        lastEventSeq: hostSummary.lastEventSeq,
      };
      upsertStoredHost(storedRec);
      const initialSnap = buildSnapshot(parsed.hostId, hostSummary.alias, readStoredQueue(parsed.hostId), {
        online: true,
        relayReachable: true,
        rttUs: 1000,
        lastEventSeq: hostSummary.lastEventSeq,
        statusError: null,
      });
      liveSnapshots.set(parsed.hostId, {
        ...initialSnap,
        capabilities: hsRes.reply.capabilities,
      });
      void connectBrowserRelayStream(storedRec, { forceReconnect: false });

      const challenge: PairingChallenge = {
        pairingSessionId,
        hostId: parsed.hostId,
        hostAlias: hostSummary.alias,
        sasCode,
        hostEd25519PubHex: parsed.hostEd25519PubHex,
        hostX25519PubHex: parsed.hostX25519PubHex,
        expiresAtMs: parsed.expiresAtMs ?? Date.now() + 5 * 60 * 1000,
      };

      const confirmTimerId = window.setTimeout(() => {
        pendingPairingTimers.delete(pairingSessionId);
        const wasAborted = abortedPairingSessions.delete(pairingSessionId);
        if (pairEpoch !== resetEpoch || wasAborted) {
          return;
        }
        emitPairingEvent({
          type: 'sas_confirmed',
          host: hostSummary,
          authorizedClients: null,
        });
      }, 60);
      pendingPairingTimers.set(pairingSessionId, confirmTimerId);

      return challenge;
    },
    async abortPairingHandshake(pairingSessionId: string): Promise<void> {
      const pendingTimer = pendingPairingTimers.get(pairingSessionId);
      if (pendingTimer !== undefined) {
        window.clearTimeout(pendingTimer);
        pendingPairingTimers.delete(pairingSessionId);
      } else {
        abortedPairingSessions.add(pairingSessionId);
      }
      const invoke = getTauriInvoke();
      if (invoke) {
        await invoke<void>('cc_abort_pairing_handshake', { pairingSessionId });
      }
    },
    async listAuthorizedClients(hostId: string): Promise<AuthorizedClientSummary[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<AuthorizedClientSummary[]>('cc_list_authorized_clients', { hostId });
      }
      return [];
    },
    subscribePairingEvents(onEvent: (event: PairingHostEvent) => void): () => void {
      pairingListeners.add(onEvent);
      ensureDesktopEventChannelSubscribed();
      return () => {
        pairingListeners.delete(onEvent);
        maybeTeardownDesktopEventChannel();
      };
    },
    async getConnectionSnapshot(hostId: string): Promise<HostConnectionSnapshot> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<HostConnectionSnapshot>('cc_get_connection_snapshot', { hostId });
      }
      const cached = liveSnapshots.get(hostId);
      if (cached) return cached;
      const rec = findStoredHost(hostId);
      const queue = readStoredQueue(hostId);
      return buildSnapshot(hostId, rec?.summary.alias ?? hostId, queue, {
        online: false,
        relayReachable: false,
        rttUs: null,
        lastEventSeq: rec?.lastEventSeq ?? 0,
        statusError: makeAppError(
          'RELAY_UNREACHABLE',
          '无法连接零知识中继节点，离线信箱暂不可达，同机与局域网直连不受影响',
          'reconnect_now',
          '立即重连',
          rec?.summary.alias ?? hostId,
        ),
      });
    },
    async reconnectHostNow(hostId: string): Promise<HostConnectionSnapshot> {
      const invoke = getTauriInvoke();
      if (invoke) {
        const snap = await invoke<HostConnectionSnapshot>('cc_reconnect_host_now', { hostId });
        emitConnectionEvent({ type: 'snapshot_updated', snapshot: snap });
        return snap;
      }
      const rec = findStoredHost(hostId);
      if (!rec) {
        const queue = readStoredQueue(hostId);
        const snap = buildSnapshot(hostId, hostId, queue, {
          online: false,
          relayReachable: false,
          rttUs: null,
          lastEventSeq: 0,
          statusError: makeAppError(
            'RELAY_UNREACHABLE',
            '无法连接零知识中继节点，离线信箱暂不可达，同机与局域网直连不受影响',
            'reconnect_now',
            '立即重连',
            hostId,
          ),
        });
        liveSnapshots.set(hostId, snap);
        emitConnectionEvent({ type: 'snapshot_updated', snapshot: snap });
        return snap;
      }
      return connectBrowserRelayStream(rec, { forceReconnect: true });
    },
    async probeLanDirect(hostId: string): Promise<HostConnectionSnapshot> {
      const invoke = getTauriInvoke();
      if (invoke) {
        try {
          const snap = await invoke<HostConnectionSnapshot>('cc_probe_lan_direct', { hostId });
          emitConnectionEvent({ type: 'snapshot_updated', snapshot: snap });
          return snap;
        } catch {
          return invoke<HostConnectionSnapshot>('cc_get_connection_snapshot', { hostId });
        }
      }

      const existingInflight = inflightLanProbes.get(hostId);
      if (existingInflight) {
        return existingInflight;
      }

      const existing = liveSnapshots.get(hostId);
      const rec = findStoredHost(hostId);
      if (
        !existing ||
        existing.phase === 'offline' ||
        existing.phase === 'incompatible_major' ||
        !existing.capabilities.supportsStr0mLan
      ) {
        return (
          existing ??
          buildSnapshot(hostId, rec?.summary.alias ?? hostId, readStoredQueue(hostId), {
            online: false,
            relayReachable: false,
            rttUs: null,
            lastEventSeq: rec?.lastEventSeq ?? 0,
            statusError: null,
          })
        );
      }

      const wasm = resolveWasmRuntime(injectedWasm);
      if (!wasm?.exchange_rtc_signal || !rec?.hostEd25519PubHex || !rec.sessionKeyHex) {
        return existing;
      }

      const prevLan = activeLanSessions.get(hostId);
      if (prevLan?.isOpen()) {
        return existing;
      }

      // Dedicated per-LAN-session AEAD cipher (independent from WSS cipher anti-replay window,
      // matching Host `Str0mLanHostServer` which starts each LAN session at counter = 0!)
      const lanCipher = wasm.createSessionCipher(rec.sessionKeyHex);
      if (!lanCipher.seal_rtc_lan_ping_frame || !lanCipher.open_lan_wire_frame) {
        // Never promote to Tier-1 LAN without verified double-layer L0 AEAD LanPing/LanPong support
        return existing;
      }

      const targetEdHex = rec.hostEd25519PubHex;
      const hostAlias = rec.summary.alias;
      const probeEpoch = resetEpoch;
      let probeOffloadedBytes = 0;
      let lanPromoted = false;

      const probeTask: Promise<HostConnectionSnapshot> = (async (): Promise<HostConnectionSnapshot> => {
        const session = await probeBrowserWebRtcLanDirect({
          exchangeSignal: (offer) => wasm.exchange_rtc_signal!(hostId, offer),
          probeBudgetMs: WEBRTC_LAN_PROBE_BUDGET_MS,
          verifyAndKeepalive: {
            buildPingFrame: () => {
              lanPingSeq += 1;
              const wire = lanCipher.seal_rtc_lan_ping_frame!(
                targetEdHex,
                lanPingSeq,
                Math.round(Date.now() * 1000),
              );
              if (lanPromoted && probeEpoch === resetEpoch) {
                addOffloadedLanBytes(hostId, wire.byteLength);
              } else {
                probeOffloadedBytes += wire.byteLength;
              }
              return wire;
            },
            classifyFrame: (wireBytes: Uint8Array): 'pong' | 'consumed' | 'forward' => {
              if (probeEpoch !== resetEpoch) return 'consumed';
              try {
                const decoded = JSON.parse(
                  lanCipher.open_lan_wire_frame!(wireBytes),
                ) as DecodedRelayStreamPacket;
                if (decoded.kind === 'lan_pong') {
                  if (lanPromoted) {
                    addOffloadedLanBytes(hostId, wireBytes.byteLength);
                  } else {
                    probeOffloadedBytes += wireBytes.byteLength;
                  }
                  return 'pong';
                }
                // Single-pass decrypt & dispatch for Event / PTY frames (zero double-open / double-count!)
                if (decoded.kind === 'event' || decoded.kind === 'pty') {
                  if (lanPromoted) {
                    addOffloadedLanBytes(hostId, wireBytes.byteLength);
                  } else {
                    probeOffloadedBytes += wireBytes.byteLength;
                  }
                  const sinceSeq = liveSnapshots.get(hostId)?.lastEventSeq ?? rec.lastEventSeq;
                  handleDecodedStreamPayload(hostId, hostAlias, sinceSeq, decoded);
                }
              } catch {
                // Tampered or replay-violating AEAD frame rejected strictly once
              }
              return 'consumed';
            },
          },
          onDisconnected: () => {
            if (probeEpoch !== resetEpoch) return;
            activeLanSessions.delete(hostId);
            activeLanCiphers.delete(hostId);
            const cur = liveSnapshots.get(hostId);
            if (cur && cur.lanTransportKind === 'str0m_webrtc') {
              const fallbackSnap: HostConnectionSnapshot = {
                ...cur,
                phase: 'ready',
                routeTier: 'tier3_relay_wss',
                lanTransportKind: undefined,
                statusError: null,
              };
              liveSnapshots.set(hostId, fallbackSnap);
              emitConnectionEvent({ type: 'snapshot_updated', snapshot: fallbackSnap });
            }
            const latestRec = findStoredHost(hostId);
            if (latestRec) {
              void connectBrowserRelayStream(latestRec, { forceReconnect: true });
            }
          },
        });

        // Guard against vault reset occurring while LAN probe was in flight (zero resurrection!)
        if (probeEpoch !== resetEpoch) {
          session?.close();
          return buildSnapshot(hostId, hostAlias, [], {
            online: false,
            relayReachable: false,
            rttUs: null,
            lastEventSeq: 0,
            statusError: null,
          });
        }

        if (!session) {
          // Make-Before-Break: probe failed or timed out inside 1,500 ms -> keep active WSS silently
          return liveSnapshots.get(hostId) ?? existing;
        }

        const superseded = activeLanSessions.get(hostId);
        if (superseded && superseded !== session) {
          superseded.close();
        }
        activeLanSessions.set(hostId, session);
        activeLanCiphers.set(hostId, lanCipher);
        lanPromoted = true;

        const latestSnap = liveSnapshots.get(hostId) ?? existing;
        const promoted: HostConnectionSnapshot = {
          ...latestSnap,
          phase: 'ready',
          routeTier: 'tier1_lan_quic',
          lanTransportKind: 'str0m_webrtc',
          rttUs: session.rttUs,
          relayBytesOffloaded: (latestSnap.relayBytesOffloaded ?? 0) + probeOffloadedBytes,
          statusError: null,
        };
        liveSnapshots.set(hostId, promoted);
        emitConnectionEvent({ type: 'snapshot_updated', snapshot: promoted });
        return promoted;
      })();

      const trackedTask = probeTask.finally(() => {
        if (inflightLanProbes.get(hostId) === trackedTask) {
          inflightLanProbes.delete(hostId);
        }
      });

      inflightLanProbes.set(hostId, trackedTask);
      return trackedTask;
    },
    async resetLocalDeviceCache(): Promise<void> {
      const epochAtReset = ++resetEpoch;
      isResettingLocalCache = true;
      teardownDesktopEventChannel();
      inflightLanProbes.clear();
      for (const timerId of pendingPairingTimers.values()) {
        window.clearTimeout(timerId);
      }
      pendingPairingTimers.clear();
      abortedPairingSessions.clear();
      for (const entry of Array.from(activeHandshakes.values())) {
        window.clearTimeout(entry.timerId);
        entry.abort();
      }
      activeHandshakes.clear();
      for (const hostId of Array.from(activeSockets.keys())) {
        closeHostSocket(hostId);
      }
      for (const session of activeLanSessions.values()) {
        session.close();
      }
      activeLanSessions.clear();
      activeLanCiphers.clear();
      activeCiphers.clear();
      ptyFrameListeners.clear();
      activeIosTaskScope = null;
      lastSyncedTrayBadge = null;
      liveSnapshots.clear();
      liveDoctorReports.clear();
      liveSecurityPosture.clear();
      liveBurnInReports.clear();
      liveSelfEvolution.clear();
      liveLearningRevisions.clear();
      liveOptimizationSnapshots.clear();
      liveOptimizationRunProjects.clear();
      liveOptimizationDiffs.clear();
      liveRoutingPriors.clear();
      liveEffectiveSettings.clear();
      liveProjects.clear();
      liveTasks.clear();
      liveTaskAssets.clear();
      liveQuotas.clear();
      liveTeamTemplates.clear();
      liveCronJobs.clear();
      livePendingApprovals.clear();
      writeStoredHosts([]);
      if (typeof localStorage !== 'undefined') {
        try {
          const keysToRemove: string[] = [];
          for (let i = 0; i < localStorage.length; i += 1) {
            const key = localStorage.key(i);
            if (
              key &&
              (key === LIVE_HOSTS_STORAGE_KEY ||
                key.startsWith(LIVE_QUEUE_STORAGE_PREFIX) ||
                key.startsWith(LIVE_QUOTAS_STORAGE_PREFIX) ||
                key.startsWith(LIVE_TEAM_TEMPLATES_STORAGE_PREFIX) ||
                key.startsWith(LIVE_CRON_JOBS_STORAGE_PREFIX) ||
                ((key.startsWith('cc-agent-') || key.startsWith('cc-agent:')) &&
                  key !== 'cc-agent-theme' &&
                  key !== 'cc-agent-theme-pref'))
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
      await iosAssetStorage.clearAll();
      if (epochAtReset !== resetEpoch) {
        return;
      }
      const invoke = getTauriInvoke();
      if (invoke) {
        try {
          await invoke<void>('cc_reset_local_device_cache');
        } catch {
          // Graceful no-op if desktop host command is unavailable
        }
      }
      if (epochAtReset !== resetEpoch) {
        return;
      }
      isResettingLocalCache = false;
      if (invoke && hasDesktopListeners()) {
        ensureDesktopEventChannelSubscribed();
      }
    },
    async listOfflineQueue(hostId: string): Promise<OfflineQueueItem[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<OfflineQueueItem[]>('cc_list_offline_queue', { hostId });
      }
      return readStoredQueue(hostId);
    },
    subscribeConnectionEvents(onEvent: (event: ConnectionHostEvent) => void): () => void {
      connectionListeners.add(onEvent);
      ensureDesktopEventChannelSubscribed();
      return () => {
        connectionListeners.delete(onEvent);
        maybeTeardownDesktopEventChannel();
      };
    },
    async fetchEventsBefore(
      hostId: string,
      taskId: string,
      beforeSeq: number,
      limit: number,
    ): Promise<EventEnvelope[]> {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<EventEnvelope[]>('cc_fetch_events_before', {
          hostId,
          taskId,
          beforeSeq,
          limit,
        });
      }
      return [];
    },
    async sendCommand(
      hostId: string,
      command: ClientCommand,
      options?: { preferOfflineMailbox?: boolean },
    ) {
      const invoke = getTauriInvoke();
      if (invoke) {
        return invoke<{ clientCmdId: string; queuedOffline: boolean }>('cc_send_command', {
          hostId,
          command,
          preferOfflineMailbox: Boolean(options?.preferOfflineMailbox),
        });
      }
      if (command.type === 'revoke_offline_command') {
        const rec = findStoredHost(hostId);
        const hostAlias = rec?.summary.alias ?? hostId;
        const wasm = resolveWasmRuntime(injectedWasm);
        if (
          !rec?.relayWsUrl ||
          !rec.hostEd25519PubHex ||
          !rec.clientEd25519SeedHex ||
          !rec.clientX25519SeedHex ||
          !wasm
        ) {
          throw makeAppError(
            'RELAY_UNREACHABLE',
            '缺少中继地址或端到端签名上下文，无法向 cc-relay 提交签名撤回',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }

        const cmdEpoch = resetEpoch;
        const revokeBytes = wasm.encode_relay_mailbox_revoke(
          rec.hostEd25519PubHex,
          rec.clientEd25519SeedHex,
          rec.clientX25519SeedHex,
          command.target_cmd_id,
          Date.now(),
        );
        const ack = await sendSignedMailboxRevokeOverWs(
          rec.relayWsUrl,
          revokeBytes,
          wasm,
          hostAlias,
        );
        if (cmdEpoch !== resetEpoch) {
          return { clientCmdId: command.target_cmd_id, queuedOffline: false };
        }

        if (ack.removed) {
          const nextQueue = readStoredQueue(hostId).filter(
            (item) => item.clientCmdId !== command.target_cmd_id,
          );
          writeStoredQueue(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue });
          const prevSnap = liveSnapshots.get(hostId);
          const openLan = activeLanSessions.get(hostId);
          const isLanOpen = Boolean(openLan?.isOpen());
          const preservedLanTransport = isLanOpen
            ? 'str0m_webrtc'
            : prevSnap?.lanTransportKind !== 'str0m_webrtc'
              ? prevSnap?.lanTransportKind
              : undefined;
          const updatedSnap = buildSnapshot(hostId, hostAlias, nextQueue, {
            online: isLanOpen || (prevSnap ? prevSnap.routeTier !== 'offline' : false),
            relayReachable: true,
            rttUs: isLanOpen ? (prevSnap?.rttUs ?? openLan?.rttUs ?? null) : (prevSnap?.rttUs ?? null),
            lastEventSeq: prevSnap?.lastEventSeq ?? rec.lastEventSeq,
            usedBytesOverride: ack.remainingBytes,
            statusError:
              prevSnap?.statusError?.code === 'MAILBOX_QUOTA_EXCEEDED' &&
              ack.remainingBytes < MAILBOX_QUOTA_BYTES
                ? null
                : (prevSnap?.statusError ?? null),
            lanTransportKind: preservedLanTransport,
            relayBytesOffloaded: prevSnap?.relayBytesOffloaded,
          });
          liveSnapshots.set(hostId, updatedSnap);
          emitConnectionEvent({ type: 'snapshot_updated', snapshot: updatedSnap });
          return { clientCmdId: command.target_cmd_id, queuedOffline: false };
        }

        if (ack.alreadyConsumed) {
          const nextQueue = readStoredQueue(hostId).filter(
            (item) => item.clientCmdId !== command.target_cmd_id,
          );
          writeStoredQueue(hostId, nextQueue);
          emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue });
          emitConnectionEvent({
            type: 'offline_command_consumed',
            hostId,
            clientCmdId: command.target_cmd_id,
            message: '宿主机已上线接收执行',
          });
          void connectBrowserRelayStream(rec, { forceReconnect: true });
          throw (
            ack.error ??
            makeAppError(
              'OFFLINE_CMD_ALREADY_CONSUMED',
              '宿主机已上线接收执行该指令，无需撤回',
              'sync_latest_events',
              '同步最新状态',
              hostAlias,
            )
          );
        }

        // Relay rejected revocation (e.g., DEVICE_REVOKED / FRAME_INTEGRITY_FAILED) -> keep local queue untouched!
        throw (
          ack.error ??
          makeAppError(
            'RELAY_UNREACHABLE',
            '中继拒绝了离线指令撤回请求，请检查设备授权或网络后重试',
            'reconnect_now',
            '立即重连',
            hostAlias,
          )
        );
      }

      if (command.type === 'takeover_external_session') {
        const rec = findStoredHost(hostId);
        const hostAlias = rec?.summary.alias ?? hostId;
        const prevSnap = liveSnapshots.get(hostId);
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          !prevSnap ||
          prevSnap.routeTier === 'offline' ||
          prevSnap.phase === 'offline';
        if (isOffline) {
          throw makeAppError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }
      }

      if (
        command.type === 'rollback_turn' ||
        command.type === 'dispose_task'
      ) {
        const rec = findStoredHost(hostId);
        const hostAlias = rec?.summary.alias ?? hostId;
        const prevSnap = liveSnapshots.get(hostId);
        const isOffline =
          Boolean(options?.preferOfflineMailbox) ||
          !prevSnap ||
          prevSnap.routeTier === 'offline' ||
          prevSnap.phase === 'offline';
        if (isOffline) {
          throw makeAppError(
            'PAIRING_HOST_UNREACHABLE',
            '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付',
            'reconnect_now',
            '立即重连',
            hostAlias,
          );
        }
      }

      const liveRec = findStoredHost(hostId);
      const liveWasm = resolveWasmRuntime(injectedWasm);
      const cmdEpoch = resetEpoch;
      const prevSnapForOnline = liveSnapshots.get(hostId);
      const currentlyOffline =
        Boolean(options?.preferOfflineMailbox) ||
        !prevSnapForOnline ||
        prevSnapForOnline.routeTier === 'offline' ||
        prevSnapForOnline.phase === 'offline';

      // Online E2EE Relay WSS RPC path when host is online (`S-36` §2 State 7 Guarded check included).
      if (!currentlyOffline && liveRec) {
        if (
          !liveWasm?.encode_relay_wss_command_packet ||
          !liveWasm.decode_relay_wss_rpc_reply_json ||
          !liveRec.hostEd25519PubHex ||
          !liveRec.hostX25519PubHex ||
          !liveRec.clientEd25519SeedHex ||
          !liveRec.clientX25519SeedHex
        ) {
          throw makeAppError(
            'WASM_RUNTIME_UNAVAILABLE',
            '加密运行时未就绪，暂不可建立端到端连接',
            'reload_wasm_runtime',
            '重新加载运行时',
            liveRec.summary.alias,
          );
        }
        if (liveRec.relayWsUrl) {
          const clientCmdId = generateClientCmdUuid();
          const reqId = allocateLiveWssRpcReqId();
          const envelopeJson = JSON.stringify({
            clientCmdId,
            hostId,
            clientPubkeyHex: '',
            issuedAtMs: Date.now(),
            command,
            ed25519SigHex: null,
          });
          let subBytes: Uint8Array;
          let cmdBytes: Uint8Array;
          try {
            subBytes = liveWasm.encode_relay_subscribe_client(
              liveRec.hostEd25519PubHex,
              Number.MAX_SAFE_INTEGER,
            );
            cmdBytes = liveWasm.encode_relay_wss_command_packet(
              liveRec.hostX25519PubHex,
              liveRec.hostEd25519PubHex,
              liveRec.clientEd25519SeedHex,
              liveRec.clientX25519SeedHex,
              reqId,
              0,
              envelopeJson,
            );
          } catch (err) {
            throw parseWasmThrownError(err, liveRec.summary.alias);
          }
          const rpcRes = await sendRelayWssRpcOverWs(
            liveRec.relayWsUrl,
            subBytes,
            cmdBytes,
            reqId,
            liveRec.clientX25519SeedHex,
            liveWasm,
            liveRec.summary.alias,
          );
          if (cmdEpoch !== resetEpoch) {
            return { clientCmdId, queuedOffline: false };
          }
          if (rpcRes.hostOnline) {
            if (rpcRes.reply.kind === 'rpc_err') {
              throw rpcRes.reply.error;
            }
            if (rpcRes.reply.kind === 'rpc_ack') {
              return {
                clientCmdId: rpcRes.reply.ack.clientCmdId || clientCmdId,
                queuedOffline: false,
              };
            }
          } else {
            // Host transitioned offline right before RPC -> update snapshot and fall through to offline mailbox!
            const offlineSnap = buildSnapshot(hostId, liveRec.summary.alias, readStoredQueue(hostId), {
              online: false,
              relayReachable: true,
              rttUs: null,
              lastEventSeq: prevSnapForOnline?.lastEventSeq ?? liveRec.lastEventSeq,
              statusError: null,
            });
            liveSnapshots.set(hostId, offlineSnap);
            emitConnectionEvent({ type: 'snapshot_updated', snapshot: offlineSnap });
          }
        }
      }

      if (
        command.type === 'send_turn' ||
        command.type === 'update_host_settings' ||
        command.type === 'register_project' ||
        command.type === 'update_project_settings' ||
        command.type === 'create_task' ||
        command.type === 'cancel_task' ||
        command.type === 'resume_suspended_turn' ||
        command.type === 'switch_executor' ||
        command.type === 'cancel_safe_switchback' ||
        command.type === 'release_external_session' ||
        command.type === 'sync_external_session_delta' ||
        command.type === 'control_goal' ||
        command.type === 'decide_plan' ||
        command.type === 'upsert_team_template' ||
        command.type === 'delete_team_template' ||
        command.type === 'decide_agents_md_sync' ||
        command.type === 'resolve_supervisor_escalation' ||
        command.type === 'adopt_asset' ||
        command.type === 'upsert_cron_job' ||
        command.type === 'set_cron_job_enabled' ||
        command.type === 'trigger_cron_now' ||
        command.type === 'delete_cron_job' ||
        command.type === 'set_task_mute' ||
        command.type === 'archive_task' ||
        command.type === 'resolve_approval' ||
        command.type === 'revoke_session_trust' ||
        command.type === 'add_diff_comment' ||
        command.type === 'update_diff_comment' ||
        command.type === 'delete_diff_comment' ||
        command.type === 'submit_diff_comments_batch' ||
        command.type === 'trigger_memory_distillation' ||
        command.type === 'update_self_evolution_config' ||
        command.type === 'upsert_learning_item' ||
        command.type === 'rollback_learning_revision' ||
        command.type === 'delete_learning_item' ||
        command.type === 'sync_global_memory_bundle' ||
        command.type === 'init_optimization_feature_tree' ||
        command.type === 'update_optimization_config' ||
        command.type === 'submit_optimization_feedback' ||
        command.type === 'start_optimization_run' ||
        command.type === 'approve_optimization_merge' ||
        command.type === 'discard_optimization_run'
      ) {
        const rec = findStoredHost(hostId);
        if (rec) {
          const prevSnap = liveSnapshots.get(hostId);
          const isOffline =
            Boolean(options?.preferOfflineMailbox) ||
            !prevSnap ||
            prevSnap.routeTier === 'offline' ||
            prevSnap.phase === 'offline';
          if (isOffline) {
            const existing = readStoredQueue(hostId);
            const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
            const rawPayload =
              command.type === 'send_turn'
                ? command.prompt
                : command.type === 'update_host_settings'
                  ? command.patch_json
                  : JSON.stringify(command);
            const byteLen = Math.max(512, new TextEncoder().encode(rawPayload).byteLength * 2 + 256);
            if (currentUsed + byteLen > MAILBOX_QUOTA_BYTES) {
              throw makeAppError(
                'MAILBOX_QUOTA_EXCEEDED',
                '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
                'manage_offline_queue',
                '管理离线队列',
                rec.summary.alias,
              );
            }
            const clientCmdId = generateClientCmdUuid();
            const now = Date.now();
            let authoritativeUsedBytes: number | undefined;
            let authoritativeQueuedCount: number | undefined;
            let authoritativeByteLen = byteLen;

            // Transmit genuine signed `RelayPacket::MailboxEnqueue` to `cc-relay` for real paired hosts (`S-36`).
            const wasmForOffline = resolveWasmRuntime(injectedWasm);
            if (rec.hostX25519PubHex || wasmForOffline?.encode_relay_mailbox_enqueue_packet) {
              if (
                !rec.hostX25519PubHex ||
                !wasmForOffline?.encode_relay_mailbox_enqueue_packet ||
                !wasmForOffline.decode_relay_wss_rpc_reply_json ||
                !rec.hostEd25519PubHex ||
                !rec.clientEd25519SeedHex ||
                !rec.clientX25519SeedHex
              ) {
                throw makeAppError(
                  'WASM_RUNTIME_UNAVAILABLE',
                  '加密运行时未就绪，暂不可建立端到端连接',
                  'reload_wasm_runtime',
                  '重新加载运行时',
                  rec.summary.alias,
                );
              }
              if (rec.relayWsUrl) {
                const envelopeJson = JSON.stringify({
                  clientCmdId,
                  hostId,
                  clientPubkeyHex: '',
                  issuedAtMs: now,
                  command,
                  ed25519SigHex: null,
                });
                let enqueueBytes: Uint8Array;
                try {
                  enqueueBytes = wasmForOffline.encode_relay_mailbox_enqueue_packet(
                    rec.hostX25519PubHex,
                    rec.hostEd25519PubHex,
                    rec.clientEd25519SeedHex,
                    rec.clientX25519SeedHex,
                    envelopeJson,
                    now,
                  );
                } catch (err) {
                  throw parseWasmThrownError(err, rec.summary.alias);
                }
                const ack = await sendSignedMailboxEnqueueOverWs(
                  rec.relayWsUrl,
                  enqueueBytes,
                  rec.clientX25519SeedHex,
                  wasmForOffline,
                  rec.summary.alias,
                );
                if (cmdEpoch !== resetEpoch) {
                  return { clientCmdId, queuedOffline: false };
                }
                if (!ack.accepted) {
                  throw (
                    ack.error ??
                    makeAppError(
                      'MAILBOX_QUOTA_EXCEEDED',
                      '离线密文信箱拒收该指令，请检查设备授权或 8 MiB 容量配额',
                      'manage_offline_queue',
                      '管理离线队列',
                      rec.summary.alias,
                    )
                  );
                }
                authoritativeUsedBytes = ack.usedBytes;
                authoritativeQueuedCount = ack.queuedCount;
                authoritativeByteLen = Math.max(256, enqueueBytes.byteLength);
              }
            }
            const summaryLabel =
              command.type === 'send_turn'
                ? `发送指令：${
                    command.prompt.length > 36
                      ? `${command.prompt.slice(0, 36)}…`
                      : command.prompt
                  }`
                : command.type === 'update_host_settings'
                  ? '更新宿主机全局设置（Host SSoT）'
                  : command.type === 'register_project'
                    ? `注册项目：${command.name || command.repo_path}`
                    : command.type === 'update_project_settings'
                      ? `更新项目设置（${command.project_id}）`
                      : command.type === 'create_task'
                        ? `新建任务：${command.title}`
                        : command.type === 'cancel_task'
                          ? `取消任务（${command.task_id}）`
                          : command.type === 'resume_suspended_turn'
                            ? '恢复挂起轮次'
                            : command.type === 'switch_executor'
                              ? command.channel_id &&
                                command.channel_id.trim() !== 'default' &&
                                !command.enable_safe_switchback
                                ? `切换订阅通道至 ${command.channel_id.trim()}`
                                : `切换执行器至 ${command.target.harness} · ${command.target.modelId}`
                              : command.type === 'cancel_safe_switchback'
                                ? '取消安全点自动回切'
                                : command.type === 'release_external_session'
                                  ? '释放外部会话回本地终端 CLI'
                                  : command.type === 'sync_external_session_delta'
                                    ? '按字节游标同步外部终端新增对话'
                                    : command.type === 'control_goal'
                                      ? command.action.action === 'arm'
                                        ? '启用 Goal 2.0 自主闭环契约'
                                        : command.action.action === 'update'
                                          ? '更新 Goal 2.0 棘轮契约'
                                          : command.action.action === 'pause'
                                            ? '暂停 Goal 2.0 自动续跑'
                                            : command.action.action === 'resume'
                                              ? '恢复 Goal 2.0 自动续跑'
                                              : command.action.action === 'verify_now'
                                                ? '运行 Goal 2.0 独立 Verify Gate'
                                                : '终止 Goal 2.0 自主模式'
                                      : command.type === 'decide_plan'
                                        ? command.approved
                                          ? '批准 DAG 执行计划'
                                          : '附意见退回 DAG 计划重排'
                                        : command.type === 'upsert_team_template'
                                          ? `保存 5 角色团队模板：${command.template.name}`
                                          : command.type === 'delete_team_template'
                                            ? `删除自定义团队模板（${command.template_id}）`
                                            : command.type === 'decide_agents_md_sync'
                                              ? command.approved
                                                ? '批准写入仓库根 AGENTS.md'
                                                : '拒绝仓库根 AGENTS.md 更改'
                                              : command.type === 'resolve_supervisor_escalation'
                                                ? command.pause_task
                                                  ? `响应监督升级告警并暂停任务（${command.escalation_id}）`
                                                  : command.steer_prompt
                                                    ? `采纳监督建议注入引导（${command.escalation_id}）`
                                                    : `确认监督升级告警已知晓（${command.escalation_id}）`
                                                : command.type === 'adopt_asset'
                                                  ? command.adopt
                                                    ? `采用视觉设计稿（${command.blake3_hex.slice(0, 10)}）`
                                                    : `淘汰视觉设计稿（${command.blake3_hex.slice(0, 10)}）`
                                                  : command.type === 'upsert_cron_job'
                                                    ? (() => {
                                                        try {
                                                          const parsed = JSON.parse(command.job_json) as {
                                                            payload?: { title?: string };
                                                          };
                                                          const title = parsed.payload?.title?.trim();
                                                          return title
                                                            ? `保存本地定时任务：${title}`
                                                            : '保存本地定时任务';
                                                        } catch {
                                                          return '保存本地定时任务';
                                                        }
                                                      })()
                                                    : command.type === 'set_cron_job_enabled'
                                                      ? `${command.enabled ? '启用' : '停用'}本地定时任务（${command.cron_id}）`
                                                      : command.type === 'trigger_cron_now'
                                                        ? `立即试跑本地定时任务（${command.cron_id}）`
                                                        : command.type === 'delete_cron_job'
                                                          ? `删除本地定时任务（${command.cron_id}）`
                                                          : command.type === 'set_task_mute'
                                                            ? command.muted_until_ms === null
                                                              ? '恢复任务通知'
                                                              : command.muted_until_ms === -1
                                                                ? '设置任务永久静音'
                                                                : '设置任务定时静音'
                                                            : command.type === 'archive_task'
                                                              ? command.archive
                                                                ? '归档已完结任务'
                                                                : '取消归档历史任务'
                                      : command.type === 'resolve_approval'
                                ? `审批裁决：${
                                    command.decision === 'reject'
                                      ? '拒绝执行'
                                      : command.decision === 'allow_session'
                                        ? '本会话信任'
                                        : '允许本次'
                                  }（${command.approval_id}）`
                                : command.type === 'revoke_session_trust'
                                  ? command.rule_id
                                    ? '撤销单条本会话临时信任规则'
                                    : '撤销全部本会话临时信任规则'
                                  : command.type === 'add_diff_comment'
                                    ? `保存 Diff 行内批注（${command.rel_path}:${command.line_no}）`
                                    : command.type === 'update_diff_comment'
                                      ? '修改 Diff 草稿批注'
                                      : command.type === 'delete_diff_comment'
                                        ? '删除 Diff 草稿批注'
                                        : command.type === 'trigger_memory_distillation'
                                          ? '立即洗炼待处理记忆'
                                          : command.type === 'update_self_evolution_config'
                                            ? '更新自进化洗炼配置'
                                            : command.type === 'upsert_learning_item'
                                              ? `保存个人记忆：${command.input.title}`
                                              : command.type === 'rollback_learning_revision'
                                                ? `回滚记忆至 v${command.target_revision_no}`
                                                : command.type === 'delete_learning_item'
                                                  ? '删除个人记忆条目'
                                                  : command.type === 'sync_global_memory_bundle'
                                                    ? `跨主机 E2EE 同步 ${command.items.length} 条全局记忆`
                                                    : command.type === 'init_optimization_feature_tree'
                                                      ? '初始化项目三级功能树'
                                                      : command.type === 'update_optimization_config'
                                                        ? '更新项目自优化配置'
                                                        : command.type === 'submit_optimization_feedback'
                                                          ? '提交项目自优化问题反馈'
                                                          : command.type === 'start_optimization_run'
                                                            ? '启动项目 6 角色自优化流水线'
                                                            : command.type === 'approve_optimization_merge'
                                                              ? `批准合入自优化提案（${command.run_id}）`
                                                              : command.type === 'discard_optimization_run'
                                                                ? `丢弃自优化沙箱提案（${command.run_id}）`
                                                                : `打包发送 ${command.comment_ids.length} 条审阅意见返工`;
            const item: OfflineQueueItem = {
              clientCmdId,
              hostId,
              summaryLabel,
              byteLen: authoritativeByteLen,
              createdAtMs: now,
              expiresAtMs: now + 7 * 24 * 60 * 60 * 1000,
              taskId:
                command.type === 'send_turn' ||
                command.type === 'cancel_task' ||
                command.type === 'resume_suspended_turn' ||
                command.type === 'switch_executor' ||
                command.type === 'cancel_safe_switchback' ||
                command.type === 'release_external_session' ||
                command.type === 'sync_external_session_delta' ||
                command.type === 'control_goal' ||
                command.type === 'decide_agents_md_sync' ||
                command.type === 'resolve_supervisor_escalation' ||
                command.type === 'adopt_asset' ||
                command.type === 'set_task_mute' ||
                command.type === 'archive_task' ||
                command.type === 'revoke_session_trust' ||
                command.type === 'add_diff_comment' ||
                command.type === 'update_diff_comment' ||
                command.type === 'delete_diff_comment' ||
                command.type === 'submit_diff_comments_batch'
                  ? command.task_id
                  : command.type === 'decide_plan'
                    ? ((liveTasks.get(hostId) ?? []).find(
                        (t) => t.activePlan?.planId === command.plan_id,
                      )?.taskId ?? null)
                    : null,
            };
            if (cmdEpoch !== resetEpoch) {
              return { clientCmdId, queuedOffline: false };
            }
            const latestQueue = readStoredQueue(hostId);
            const nextQueue = [...latestQueue, item];
            writeStoredQueue(hostId, nextQueue);
            emitConnectionEvent({ type: 'queue_updated', hostId, items: nextQueue });
            const latestSnap = liveSnapshots.get(hostId) ?? prevSnap;
            const openLan = activeLanSessions.get(hostId);
            const isLanOpen = Boolean(openLan?.isOpen());
            const wasOnline =
              isLanOpen ||
              (Boolean(latestSnap) &&
                latestSnap?.routeTier !== 'offline' &&
                latestSnap?.phase !== 'offline');
            const preservedLanTransport = isLanOpen
              ? 'str0m_webrtc'
              : latestSnap?.lanTransportKind !== 'str0m_webrtc'
                ? latestSnap?.lanTransportKind
                : undefined;
            const updatedSnap = buildSnapshot(hostId, rec.summary.alias, nextQueue, {
              online: wasOnline,
              relayReachable:
                authoritativeUsedBytes !== undefined ? true : (latestSnap?.relayReachable ?? false),
              rttUs: wasOnline
                ? (latestSnap?.rttUs ?? (isLanOpen ? openLan?.rttUs ?? null : null))
                : null,
              lastEventSeq: latestSnap?.lastEventSeq ?? rec.lastEventSeq,
              queuedCountOverride: authoritativeQueuedCount,
              usedBytesOverride: authoritativeUsedBytes,
              statusError: null,
              lanTransportKind: preservedLanTransport,
              relayBytesOffloaded: latestSnap?.relayBytesOffloaded,
            });
            liveSnapshots.set(hostId, updatedSnap);
            emitConnectionEvent({ type: 'snapshot_updated', snapshot: updatedSnap });
            return { clientCmdId, queuedOffline: true };
          }
        }
      }

      if (command.type === 'execute_worktree_gc') {
        const rec = findStoredHost(hostId);
        const prevSnap = liveSnapshots.get(hostId);
        const isOffline =
          !prevSnap || prevSnap.routeTier === 'offline' || prevSnap.phase === 'offline';
        if (isOffline) {
          throw makeAppError(
            'RELAY_UNREACHABLE',
            '宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理',
            'reconnect_now',
            '立即重连',
            rec?.summary.alias ?? hostId,
          );
        }
      }

      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
        'retry_pairing_connect',
        '重试连接',
        hostId,
      );
    },
    subscribeEvents(
      hostId: string | '*',
      onBatch: (events: EventEnvelope[]) => void,
    ): () => void {
      let bucket = eventSubscribers.get(hostId);
      if (!bucket) {
        bucket = new Set();
        eventSubscribers.set(hostId, bucket);
      }
      bucket.add(onBatch);
      if (getTauriInvoke()) {
        ensureDesktopEventChannelSubscribed();
      } else if (hostId === '*') {
        for (const rec of readStoredHosts()) {
          void connectBrowserRelayStream(rec);
        }
      } else {
        const rec = findStoredHost(hostId);
        if (rec) {
          void connectBrowserRelayStream(rec);
        }
      }
      return () => {
        const set = eventSubscribers.get(hostId);
        if (!set) return;
        set.delete(onBatch);
        if (set.size === 0) {
          eventSubscribers.delete(hostId);
          if (getTauriInvoke()) {
            maybeTeardownDesktopEventChannel();
          } else if (hostId === '*') {
            for (const openHostId of Array.from(activeSockets.keys())) {
              if (!eventSubscribers.has(openHostId)) {
                closeHostSocket(openHostId);
              }
            }
          } else if (!eventSubscribers.has('*')) {
            closeHostSocket(hostId);
          }
        }
      };
    },
    async searchWorkspaceFiles(
      hostId: string,
      taskId: string,
      query: string,
      limit = 30,
    ): Promise<WorkspaceFileMatch[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<WorkspaceFileMatch[]>('cc_search_workspace_files', {
            hostId,
            taskId,
            query,
            limit,
          });
        } catch {
          return [];
        }
      }
      return [];
    },
    async listSlashCommands(hostId: string, taskId: string): Promise<SlashCommandItem[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<SlashCommandItem[]>('cc_list_slash_commands', {
            hostId,
            taskId,
          });
        } catch {
          // Fallback to S-12 safe platform builtins when daemon RPC is unavailable
        }
      }
      const supportsTurnRollback = liveSnapshots.get(hostId)?.capabilities.supportsTurnRollback !== false;
      const fallbackItems: SlashCommandItem[] = [
        {
          name: '/doctor',
          description: '打开宿主机环境体检与统一设置中心',
          scope: 'builtin',
          template: null,
        },
        {
          name: '/new',
          description: '在当前隔离 Worktree 开启干净新会话（保留全部代码改动）',
          scope: 'builtin',
          template: null,
        },
      ];
      if (supportsTurnRollback) {
        fallbackItems.push({
          name: '/undo',
          description: '回滚至上一轮文件快照，并将原指令与附件退回输入框',
          scope: 'builtin',
          template: null,
        });
      }
      fallbackItems.push({
        name: '/handoff',
        description: '提取权威交接包并无损热切至其他执行器（保留全部代码与技能血统）',
        scope: 'builtin',
        template: null,
      });
      fallbackItems.push({
        name: '/goal',
        description: '挂载或管理 Goal 2.0 自主闭环棘轮契约（锁定 AC + 独立 Verify Gate）',
        scope: 'builtin',
        template: null,
      });
      fallbackItems.push({
        name: '/feedback',
        description: '将当前工作流缺陷或改进建议沉淀至项目自优化问题池（Findings Backlog）',
        scope: 'builtin',
        template: '/feedback ',
      });
      return fallbackItems;
    },
    async uploadAsset(
      hostId: string,
      taskId: string,
      file: Blob,
      mime: 'image/png' | 'image/jpeg' | 'image/webp',
      onProgress?: (pct: number) => void,
      signal?: AbortSignal,
    ): Promise<{ blake3Hex: string; relPath: string }> {
      const hostAlias = findStoredHost(hostId)?.summary.alias ?? hostId;
      if (signal?.aborted) {
        throw new DOMException('Upload aborted', 'AbortError');
      }
      if (file.size > 10 * 1024 * 1024) {
        throw makeAppError(
          'ASSET_TOO_LARGE',
          '单个附件超过 10 MiB 体积上限',
          'replace_asset',
          '压缩或更换图片',
          hostAlias,
        );
      }
      if (mime !== 'image/png' && mime !== 'image/jpeg' && mime !== 'image/webp') {
        throw makeAppError(
          'UNSUPPORTED_ASSET_MIME',
          '当前仅支持 PNG、JPEG 与 WebP 格式图片附件',
          'reselect_asset',
          '重新选择图片',
          hostAlias,
        );
      }
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        const arrayBuf =
          typeof file.arrayBuffer === 'function'
            ? await file.arrayBuffer()
            : await new Promise<ArrayBuffer>((resolve, reject) => {
                const reader = new FileReader();
                reader.onload = () =>
                  resolve(reader.result instanceof ArrayBuffer ? reader.result : new ArrayBuffer(0));
                reader.onerror = () =>
                  reject(reader.error ?? new Error('Failed to read asset bytes'));
                reader.readAsArrayBuffer(file);
              });
        if (signal?.aborted) {
          throw new DOMException('Upload aborted', 'AbortError');
        }
        const bytes = new Uint8Array(arrayBuf);
        const chunkBytes = 256 * 1024;
        const totalChunks = Math.max(1, Math.ceil(bytes.length / chunkBytes));
        const transferId = `tx-${Date.now()}-${Math.random().toString(16).slice(2, 10)}`;
        const wasmRuntime =
          injectedWasm ??
          (typeof window !== 'undefined'
            ? (window as unknown as TauriInternalsWindow).__CC_WASM_RUNTIME__
            : undefined);

        try {
          const blake3Hex = wasmRuntime?.compute_blake3_hex
            ? wasmRuntime.compute_blake3_hex(bytes)
            : await tauriInvoke<string>('cc_compute_blake3_hex', {
                data: Array.from(bytes),
              });
          onProgress?.(0);
          let result: { blake3Hex: string; relPath: string } | null = null;
          for (let idx = 0; idx < totalChunks; idx += 1) {
            if (signal?.aborted) {
              void tauriInvoke('cc_abort_asset_upload', {
                hostId,
                taskId,
                transferId,
              }).catch(() => {});
              throw new DOMException('Upload aborted', 'AbortError');
            }
            const slice = bytes.subarray(idx * chunkBytes, (idx + 1) * chunkBytes);
            const resp = await tauriInvoke<{
              completed: boolean;
              progressPct: number;
              blake3Hex?: string;
              relPath?: string;
            }>('cc_upload_asset_chunk', {
              hostId,
              taskId,
              transferId,
              blake3Hex,
              mime,
              totalBytes: bytes.length,
              chunkIndex: idx,
              totalChunks,
              data: Array.from(slice),
            });
            if (signal?.aborted) {
              void tauriInvoke('cc_abort_asset_upload', {
                hostId,
                taskId,
                transferId,
              }).catch(() => {});
              throw new DOMException('Upload aborted', 'AbortError');
            }
            onProgress?.(resp.progressPct);
            if (resp.completed && resp.blake3Hex && resp.relPath) {
              result = { blake3Hex: resp.blake3Hex, relPath: resp.relPath };
            }
          }
          if (result) return result;
        } catch (err) {
          if (err instanceof DOMException && err.name === 'AbortError') {
            throw err;
          }
          if (
            typeof err === 'object' &&
            err !== null &&
            'code' in err &&
            'summary' in err &&
            'recovery' in err
          ) {
            throw err;
          }
          throw makeAppError(
            'RELAY_UNREACHABLE',
            '图片上传中断（分片传输失败），可一键重试上传',
            'retry_operation',
            '重试上传',
            hostAlias,
          );
        }
      }
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
        'retry_pairing_connect',
        '重试连接',
        hostAlias,
      );
    },
    async listChangedFiles(hostId: string, taskId: string): Promise<ChangedFileSummary[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<ChangedFileSummary[]>('cc_list_changed_files', {
            hostId,
            taskId,
          });
        } catch (err) {
          if (isStructuredAppError(err)) throw err;
          const alias = findStoredHost(hostId)?.summary.alias ?? hostId;
          throw makeAppError(
            'INTERNAL_ERROR',
            '加载工作区变更文件清单失败，请重试',
            'retry_operation',
            '重试加载差异',
            alias,
          );
        }
      }
      return [];
    },
    async listDiffComments(hostId: string, taskId: string): Promise<DiffCommentItem[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<DiffCommentItem[]>('cc_list_diff_comments', {
            hostId,
            taskId,
          });
        } catch (err) {
          if (isStructuredAppError(err)) throw err;
          return [];
        }
      }
      return [];
    },
    async getDiffViewport(
      hostId: string,
      taskId: string,
      relPath: string,
      startLine: number,
      count: number,
    ): Promise<DiffViewport> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<DiffViewport>('cc_get_diff_viewport', {
            hostId,
            taskId,
            relPath,
            startLine,
            count,
          });
        } catch (err) {
          if (isStructuredAppError(err)) throw err;
          const alias = findStoredHost(hostId)?.summary.alias ?? hostId;
          throw makeAppError(
            'INTERNAL_ERROR',
            `计算 ${relPath} 的差异视口失败，请重试`,
            'retry_operation',
            '重试加载差异',
            alias,
          );
        }
      }
      return {
        relPath,
        startLine,
        totalLines: 0,
        lines: [],
        oldLineNumbers: [],
        newLineNumbers: [],
        isBinary: false,
        collapsedByDefault: false,
        highlightedTokensJson: null,
      };
    },
    async resolveAssetUrl(hostId: string, blake3Hex: string): Promise<string> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<string>('cc_resolve_asset_url', { hostId, blake3Hex });
        } catch {
          return typeof navigator !== 'undefined' && /Windows/i.test(navigator.userAgent)
            ? `http://cc-asset.localhost/${blake3Hex}`
            : `cc-asset://${blake3Hex}`;
        }
      }
      return '';
    },
    async listTaskAssets(hostId: string, taskId: string): Promise<TaskAssetSummary[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          const rows = await tauriInvoke<TaskAssetSummary[]>('cc_list_task_assets', {
            hostId,
            taskId,
          });
          if (Array.isArray(rows)) {
            liveTaskAssets.set(`${hostId}:${taskId}`, rows);
            return rows;
          }
        } catch {
          // Fall back to live-projected asset summaries
        }
      }
      const fallbackList = [...(liveTaskAssets.get(`${hostId}:${taskId}`) ?? [])];
      syncIosAdoptedPins(hostId, taskId, fallbackList, true);
      return fallbackList;
    },
    async listCronJobs(hostId: string, projectId?: string): Promise<CronJobSummary[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          const rows = await tauriInvoke<CronJobSummary[]>('cc_list_cron_jobs', {
            hostId,
            projectId: projectId ?? null,
          });
          if (Array.isArray(rows)) {
            const sorted = sortCronJobsForDisplay(rows);
            if (!projectId) {
              liveCronJobs.set(hostId, sorted);
              writeStoredCronJobs(hostId, sorted);
            }
            return sorted;
          }
        } catch {
          // Fall back cleanly to local cached projection (`< 2 ms`)
        }
      }
      const cached = liveCronJobs.get(hostId) ?? readStoredCronJobs(hostId);
      if (!liveCronJobs.has(hostId) && cached.length > 0) {
        liveCronJobs.set(hostId, cached);
      }
      const filtered = projectId ? cached.filter((j) => j.projectId === projectId) : cached;
      return sortCronJobsForDisplay(filtered);
    },
    async listPendingApprovals(hostId: string): Promise<PendingApprovalSummary[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          const rows = await tauriInvoke<PendingApprovalSummary[]>('cc_list_pending_approvals', {
            hostId,
          });
          if (Array.isArray(rows)) {
            livePendingApprovals.set(hostId, rows);
            return rows;
          }
        } catch {
          // Fall back cleanly to local cached projection (`< 2 ms`)
        }
      }
      return [...(livePendingApprovals.get(hostId) ?? [])];
    },
    async listUnifiedInbox(hostId?: string): Promise<UnifiedInboxItem[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          const rows = await tauriInvoke<UnifiedInboxItem[]>('cc_list_unified_inbox', {
            hostId: hostId ?? null,
          });
          if (Array.isArray(rows)) {
            return rows;
          }
        } catch {
          // Fall back cleanly to local client-synthesized read-only view (`DG-3`)
        }
      }
      const hosts = readStoredHosts().map((r) => r.summary);
      const tasksByHostObj: Record<string, TaskDetail[]> = {};
      for (const [hid, list] of liveTasks.entries()) {
        tasksByHostObj[hid] = list;
      }
      const approvalsByHostObj: Record<string, PendingApprovalSummary[]> = {};
      for (const [hid, list] of livePendingApprovals.entries()) {
        approvalsByHostObj[hid] = list;
      }
      const assetsByScopeObj: Record<string, TaskAssetSummary[]> = {};
      for (const [scope, list] of liveTaskAssets.entries()) {
        assetsByScopeObj[scope] = list;
      }
      return synthesizeUnifiedInboxItems({
        hosts,
        tasksByHost: tasksByHostObj,
        pendingApprovalsByHost: approvalsByHostObj,
        taskAssetsByScope: assetsByScopeObj,
        hostFilter: hostId ?? null,
      });
    },
    async previewCronSchedule(hostId: string, scheduleExpr: string): Promise<CronSchedulePreview> {
      const snap = liveSnapshots.get(hostId);
      const isOffline = !snap || snap.routeTier === 'offline' || snap.phase === 'offline';
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke && !isOffline) {
        try {
          return await tauriInvoke<CronSchedulePreview>('cc_preview_cron_schedule', {
            hostId,
            scheduleExpr,
          });
        } catch {
          // Degrade to local 5-field standard Cron syntax validator & next-3 preview
        }
      }
      return evaluateLocalFiveFieldCronPreview(scheduleExpr);
    },
    async readTaskArtifact(hostId: string, taskId: string, relPath: string): Promise<string> {
      const norm = relPath.trim().replace(/\\/g, '/');
      if (
        !norm ||
        relPath.includes('\0') ||
        norm.startsWith('/') ||
        norm.includes('..') ||
        norm.includes('/./') ||
        norm.includes('//') ||
        !norm.startsWith('.agents/task/') ||
        norm === '.agents/task/' ||
        norm.endsWith('/') ||
        norm.endsWith('/.')
      ) {
        throw makeAppError(
          'INVALID_PROJECT_CONFIG',
          '越权路径已被拦截：仅允许读取 .agents/task/ 下的任务交接产物',
          'dismiss',
          '我知道了',
          hostId,
        );
      }
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<string>('cc_read_task_artifact', {
            hostId,
            taskId,
            relPath: norm,
          });
        } catch (err) {
          if (isStructuredAppError(err)) throw err;
          throw makeAppError(
            'HANDOFF_ARTIFACT_FAILED',
            '读取完整交接文件失败，已保留脱敏摘要预览',
            'retry_operation',
            '重试读取',
            hostId,
          );
        }
      }
      throw makeAppError(
        'HANDOFF_ARTIFACT_FAILED',
        '当前连接暂不支持拉取完整交接文件，请查看脱敏摘要',
        'retry_operation',
        '重试读取',
        hostId,
      );
    },
    async listExternalSessions(hostId: string): Promise<ExternalSessionSummary[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<ExternalSessionSummary[]>('cc_list_external_sessions', {
            hostId,
          });
        } catch (err) {
          if (isStructuredAppError(err)) throw err;
          const alias = findStoredHost(hostId)?.summary.alias ?? hostId;
          throw makeAppError(
            'INTERNAL_ERROR',
            '扫描宿主机外部 CLI 会话失败，请重试',
            'retry_operation',
            '重试扫描',
            alias,
          );
        }
      }
      return [];
    },
    async previewExternalSession(
      hostId: string,
      externalId: string,
      harness: HarnessKind,
    ): Promise<ExternalSessionPreview> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          return await tauriInvoke<ExternalSessionPreview>('cc_preview_external_session', {
            hostId,
            externalId,
            harness,
          });
        } catch (err) {
          if (isStructuredAppError(err)) throw err;
          const alias = findStoredHost(hostId)?.summary.alias ?? hostId;
          throw makeAppError(
            'INTERNAL_ERROR',
            '读取外部会话脱敏预览失败，请重试',
            'retry_operation',
            '重试预览',
            alias,
          );
        }
      }
      const alias = findStoredHost(hostId)?.summary.alias ?? hostId;
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '当前连接暂不支持读取外部会话脱敏预览，请确认宿主机在线后重试',
        'reconnect_now',
        '立即重连',
        alias,
      );
    },
    async searchGlobal(
      query: string,
      hostId?: string,
    ): Promise<{ hits: SearchHit[]; offlinePartial: boolean }> {
      const trimmed = query.trim();
      if (!trimmed) {
        return { hits: [], offlinePartial: false };
      }
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        return await tauriInvoke<{ hits: SearchHit[]; offlinePartial: boolean }>(
          'cc_search_global',
          {
            query: trimmed,
            hostId: hostId ?? null,
          },
        );
      }

      const needle = trimmed.toLowerCase();
      const storedHosts = readStoredHosts();
      const targetHosts = hostId
        ? storedHosts.filter((r) => r.summary.hostId === hostId)
        : storedHosts;
      const hostAliasById = new Map<string, string>(
        storedHosts.map((r) => [r.summary.hostId, r.summary.alias]),
      );
      const taskTitleByKey = new Map<string, string>();
      for (const [hid, tasks] of liveTasks.entries()) {
        for (const t of tasks) {
          taskTitleByKey.set(`${hid}:${t.taskId}`, t.title);
        }
      }

      const localHits: SearchHit[] = [];
      for (const ev of iosAssetStorage.listHotEvents(hostId)) {
        if (!hostAliasById.has(ev.hostId)) continue;
        const text = extractSearchableEventText(ev);
        if (!text || !text.toLowerCase().includes(needle)) continue;
        localHits.push({
          hostId: ev.hostId,
          eventSeq: ev.eventSeq,
          projectId: ev.projectId,
          taskId: ev.taskId,
          kind: ev.event.kind,
          tsMs: ev.tsMs,
          snippet: buildMatchedSnippet(text, trimmed, 140),
          taskTitle: ev.taskId ? taskTitleByKey.get(`${ev.hostId}:${ev.taskId}`) : undefined,
          hostAlias: hostAliasById.get(ev.hostId),
        });
      }

      for (const rec of targetHosts) {
        const hid = rec.summary.hostId;
        const alias = rec.summary.alias;
        for (const task of liveTasks.get(hid) ?? []) {
          const hay = `${task.title} ${task.branchName ?? ''}`.toLowerCase();
          if (!hay.includes(needle)) continue;
          const raw = task.branchName ? `${task.title} · ${task.branchName}` : task.title;
          localHits.push({
            hostId: hid,
            eventSeq: 0,
            projectId: task.projectId,
            taskId: task.taskId,
            kind: 'task_title',
            tsMs: task.updatedAtMs,
            snippet: buildMatchedSnippet(raw, trimmed, 140),
            taskTitle: task.title,
            hostAlias: alias,
          });
        }
        for (const proj of liveProjects.get(hid) ?? []) {
          const hay = `${proj.name} ${proj.repoPath}`.toLowerCase();
          if (!hay.includes(needle)) continue;
          localHits.push({
            hostId: hid,
            eventSeq: 0,
            projectId: proj.projectId,
            taskId: null,
            kind: 'project_title',
            tsMs: proj.createdAtMs,
            snippet: buildMatchedSnippet(`${proj.name} · ${proj.repoPath}`, trimmed, 140),
            taskTitle: proj.name,
            hostAlias: alias,
          });
        }
      }

      const onlineTargetHosts: StoredLiveHostRecord[] = [];
      let degradedOrOffline = targetHosts.length === 0;
      for (const rec of targetHosts) {
        const snap = liveSnapshots.get(rec.summary.hostId);
        const isOnline = Boolean(snap && snap.routeTier !== 'offline' && snap.phase !== 'offline');
        if (isOnline) {
          onlineTargetHosts.push(rec);
        } else {
          degradedOrOffline = true;
        }
      }

      const remoteHits: SearchHit[] = [];
      const wasmRuntime = resolveWasmRuntime(injectedWasm);
      const REMOTE_SEARCH_TIMEOUT_MS = 5_000;

      if (onlineTargetHosts.length > 0) {
        if (typeof wasmRuntime?.search_host_events === 'function') {
          const searchHostEvents = wasmRuntime.search_host_events.bind(wasmRuntime);
          const remoteResults = await Promise.all(
            onlineTargetHosts.map(async (rec) => {
              const hid = rec.summary.hostId;
              let timeoutId: ReturnType<typeof setTimeout> | null = null;
              try {
                const outcome = await Promise.race<
                  { ok: true; hits: SearchHit[] } | { ok: false; hits: SearchHit[] }
                >([
                  searchHostEvents(hid, trimmed, 80)
                    .then((hits) => ({ ok: true as const, hits }))
                    .catch(() => ({ ok: false as const, hits: [] as SearchHit[] })),
                  new Promise<{ ok: false; hits: SearchHit[] }>((resolve) => {
                    timeoutId = setTimeout(() => {
                      timeoutId = null;
                      resolve({ ok: false, hits: [] });
                    }, REMOTE_SEARCH_TIMEOUT_MS);
                  }),
                ]);
                return { hostId: hid, ...outcome };
              } finally {
                if (timeoutId !== null) {
                  clearTimeout(timeoutId);
                  timeoutId = null;
                }
              }
            }),
          );

          for (const res of remoteResults) {
            if (!res.ok) {
              degradedOrOffline = true;
              continue;
            }
            for (const hit of res.hits) {
              remoteHits.push({
                ...hit,
                hostAlias: hit.hostAlias ?? hostAliasById.get(hit.hostId),
                taskTitle:
                  hit.taskTitle ??
                  (hit.taskId ? taskTitleByKey.get(`${hit.hostId}:${hit.taskId}`) : undefined),
              });
            }
          }
        } else {
          degradedOrOffline = true;
        }
      }

      const merged = mergeHybridSearchHits(localHits, remoteHits, 80);
      return { hits: merged, offlinePartial: degradedOrOffline };
    },
    async syncNativeTrayBadge(state: NativeTrayBadgeState): Promise<void> {
      if (trayBadgeEquals(lastSyncedTrayBadge, state)) {
        return;
      }
      lastSyncedTrayBadge = { ...state };
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        try {
          await tauriInvoke<void>('cc_sync_native_tray_badge', { state: lastSyncedTrayBadge });
        } catch {
          // Graceful no-op when running in pure web preview without native tray handler
        }
      }
      postNativeShellBroadcast({
        type: 'tray_badge_updated',
        senderId: NATIVE_SHELL_WINDOW_ID,
        state: lastSyncedTrayBadge,
      });
    },
    async detectLocalDaemon(): Promise<LocalDaemonDescriptor | null> {
      const tauriInvoke = getTauriInvoke();
      if (!tauriInvoke) {
        return null;
      }
      try {
        const detected = await tauriInvoke<LocalDaemonDescriptor | null>(
          'cc_detect_local_daemon',
        );
        return detected ?? null;
      } catch {
        return null;
      }
    },
    async attachLocalDaemon(): Promise<HostSummary> {
      const tauriInvoke = getTauriInvoke();
      if (!tauriInvoke) {
        throw makeAppError(
          'DAEMON_IPC_UNREACHABLE',
          '未连接到本机 cc-daemon 守护服务，请启动服务后重试',
          'copy_start_daemon_cmd',
          '复制启动命令',
          '本机守护',
        );
      }
      const attachEpoch = resetEpoch;
      if (hasDesktopListeners()) {
        ensureDesktopEventChannelSubscribed();
      }
      try {
        const host = await tauriInvoke<HostSummary>('cc_attach_local_daemon');
        if (attachEpoch === resetEpoch && desktopChannelCallbackId === null) {
          emitPairingEvent({
            type: 'sas_confirmed',
            host,
            authorizedClients: null,
          });
        }
        return host;
      } catch (err) {
        if (isStructuredAppError(err)) throw err;
        throw makeAppError(
          'DAEMON_IPC_UNREACHABLE',
          '未连接到本机 cc-daemon 守护服务，请启动服务后重试',
          'copy_start_daemon_cmd',
          '复制启动命令',
          '本机守护',
        );
      }
    },
    async openInExternalIde(
      hostId: string,
      worktreePath: string,
      relPath?: string,
      lineNo?: number,
    ): Promise<void> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        await tauriInvoke<void>('cc_open_in_external_ide', {
          hostId,
          worktreePath,
          relPath: relPath ?? null,
          lineNo: lineNo ?? null,
        });
        return;
      }
      throw makeAppError(
        'EXTERNAL_IDE_NOT_FOUND',
        '未在本机找到已配置的外部编辑器，请检查安装状态或更换偏好',
        'open_ide_settings',
        '前往设置更换 IDE',
        hostId,
      );
    },
    async openExternalUrl(url: string): Promise<void> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        await tauriInvoke<void>('cc_open_external_url', { url });
        return;
      }
      if (typeof window !== 'undefined' && typeof window.open === 'function') {
        const opened = window.open(url, '_blank', 'noopener,noreferrer');
        if (!opened) {
          throw new Error('Browser blocked popup window');
        }
        return;
      }
      throw new Error('No external browser opener available');
    },
    async previewWorktreeGc(hostId: string): Promise<WorktreeGcCandidate[]> {
      const tauriInvoke = getTauriInvoke();
      if (tauriInvoke) {
        return tauriInvoke<WorktreeGcCandidate[]>('cc_preview_worktree_gc', { hostId });
      }
      const rec = findStoredHost(hostId);
      const snap = liveSnapshots.get(hostId);
      if (snap && (snap.routeTier === 'offline' || snap.phase === 'offline')) {
        throw makeAppError(
          'RELAY_UNREACHABLE',
          '宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理',
          'reconnect_now',
          '立即重连',
          rec?.summary.alias ?? hostId,
        );
      }
      const tasks = liveTasks.get(hostId) ?? [];
      const candidates: WorktreeGcCandidate[] = [];
      for (const task of tasks) {
        const isConcluded =
          task.status === 'completed' ||
          task.status === 'failed' ||
          task.status === 'cancelled';
        if (task.workMode !== 'worktree' || !isConcluded || !task.worktreePath?.trim()) {
          continue;
        }
        const assets = liveTaskAssets.get(`${hostId}:${task.taskId}`) ?? [];
        const assetBytes = assets.reduce((sum, a) => sum + Math.max(0, a.byteLen), 0);
        candidates.push({
          taskId: task.taskId,
          branchName: task.branchName ?? 'detached',
          worktreePath: task.worktreePath,
          dirtyProtected: true,
          approxBytes: assetBytes,
          taskTitle: task.title,
          dirtyReason: '需等待宿主机实时 Git 脏检确认后再执行清理',
          archived: Boolean(task.archivedAtMs),
          assetBytes,
        });
      }
      return candidates;
    },
    async openPty(
      hostId: string,
      taskId: string,
      onData: (bytes: Uint8Array) => void,
      options?: OpenPtyOptions,
    ): Promise<PtySessionHandle> {
      const tauriInvoke = getTauriInvoke();
      const hostAlias = findStoredHost(hostId)?.summary.alias ?? hostId;
      const cols = Math.max(10, Math.floor(options?.cols ?? 80));
      const rows = Math.max(4, Math.floor(options?.rows ?? 24));
      if (tauriInvoke) {
        const internals =
          typeof window !== 'undefined'
            ? (window as unknown as TauriInternalsWindow).__TAURI_INTERNALS__
            : undefined;
        let channelCallbackId: number | null = null;
        let readyDispatched = false;
        const preReadyPayloads: unknown[] = [];
        const dispatchChannelPayload = (raw: unknown) => {
          if (raw instanceof Uint8Array) {
            onData(raw);
            return;
          }
          if (raw instanceof ArrayBuffer) {
            onData(new Uint8Array(raw));
            return;
          }
          if (typeof raw !== 'object' || raw === null) return;
          const msg = raw as {
            kind?: string;
            bytes?: Uint8Array | ArrayBuffer | number[];
            droppedBytes?: number;
            sharedClientCount?: number;
            exitCode?: number | null;
            error?: AppError;
          };
          if (msg.kind === 'data' && msg.bytes) {
            const bytes =
              msg.bytes instanceof Uint8Array
                ? msg.bytes
                : msg.bytes instanceof ArrayBuffer
                  ? new Uint8Array(msg.bytes)
                  : new Uint8Array(msg.bytes);
            if (msg.droppedBytes && msg.droppedBytes > 0) {
              options?.onControl?.({
                type: 'backpressure',
                droppedBytes: msg.droppedBytes,
                active: true,
              });
            }
            if (msg.sharedClientCount && msg.sharedClientCount >= 1) {
              options?.onControl?.({
                type: 'shared_clients',
                count: msg.sharedClientCount,
              });
            }
            onData(bytes);
          } else if (msg.kind === 'exited') {
            options?.onControl?.({
              type: 'exited',
              exitCode: msg.exitCode ?? null,
            });
          } else if (msg.kind === 'spawn_failed' || msg.kind === 'spawnFailed') {
            options?.onControl?.({
              type: 'error',
              error:
                msg.error && isStructuredAppError(msg.error)
                  ? msg.error
                  : makeAppError(
                      'PTY_SPAWN_FAILED',
                      '工作区终端启动失败，请确认任务目录存在或重试',
                      'restart_pty',
                      '重启终端',
                      hostAlias,
                    ),
            });
          }
        };
        const onChannelPayload = createOrderedTauriChannelCallback((raw: unknown) => {
          if (!readyDispatched) {
            preReadyPayloads.push(raw);
            return;
          }
          dispatchChannelPayload(raw);
        });

        if (typeof internals?.transformCallback === 'function') {
          channelCallbackId = internals.transformCallback(onChannelPayload, false);
        }

        try {
          const opened = await tauriInvoke<{
            sessionToken: string;
            cwd: string;
            sharedClientCount: number;
            replayBytes?: Uint8Array | number[];
          }>('cc_open_pty', {
            hostId,
            taskId,
            cols,
            rows,
            restart: Boolean(options?.restart),
            onEvent: channelCallbackId !== null ? `__CHANNEL__:${channelCallbackId}` : undefined,
          });
          options?.onControl?.({
            type: 'ready',
            cwd: opened.cwd,
            sharedClientCount: opened.sharedClientCount,
            replayedBytes: opened.replayBytes?.length ?? 0,
          });
          if (opened.replayBytes && opened.replayBytes.length > 0) {
            onData(
              opened.replayBytes instanceof Uint8Array
                ? opened.replayBytes
                : new Uint8Array(opened.replayBytes),
            );
          }
          readyDispatched = true;
          for (const queued of preReadyPayloads.splice(0)) {
            dispatchChannelPayload(queued);
          }
          const token = opened.sessionToken;
          return {
            write(data: Uint8Array) {
              void tauriInvoke('cc_write_pty', {
                hostId,
                taskId,
                sessionToken: token,
                bytes: data,
              }).catch(() => {});
            },
            resize(nextCols: number, nextRows: number) {
              if (nextCols < 10 || nextRows < 4) return;
              void tauriInvoke('cc_resize_pty', {
                hostId,
                taskId,
                sessionToken: token,
                cols: Math.floor(nextCols),
                rows: Math.floor(nextRows),
              }).catch(() => {});
            },
            setPaused(paused: boolean) {
              void tauriInvoke('cc_pause_pty', {
                hostId,
                taskId,
                sessionToken: token,
                paused,
              }).catch(() => {});
            },
            close(opts?: { terminateProcess?: boolean }) {
              if (channelCallbackId !== null) {
                internals?.unregisterCallback?.(channelCallbackId);
                channelCallbackId = null;
              }
              void tauriInvoke('cc_close_pty', {
                hostId,
                taskId,
                sessionToken: token,
                terminateProcess: Boolean(opts?.terminateProcess),
              }).catch(() => {});
            },
          };
        } catch (err) {
          preReadyPayloads.length = 0;
          if (channelCallbackId !== null) {
            internals?.unregisterCallback?.(channelCallbackId);
          }
          if (isStructuredAppError(err)) throw err;
          throw makeAppError(
            'PTY_SPAWN_FAILED',
            '工作区终端启动失败，请确认任务目录存在或重试',
            'restart_pty',
            '重启终端',
            hostAlias,
          );
        }
      }
      // Mobile PWA / Browser Tier-1 str0m LAN DataChannel OR Tier-3 E2EE binary WSS `StreamKind::Pty = 3` path (`S-15` & `S-32`)
      const storedRec = findStoredHost(hostId);
      if (storedRec && storedRec.hostEd25519PubHex) {
        const hasOpenLan =
          Boolean(activeLanSessions.get(hostId)?.isOpen()) &&
          Boolean(activeLanCiphers.get(hostId)?.seal_pty_lan_wire_frame);
        if (!hasOpenLan && storedRec.relayWsUrl && !activeSockets.has(hostId)) {
          await connectBrowserRelayStream(storedRec);
        }
        const hostEd25519Hex = storedRec.hostEd25519PubHex;
        const initialWs = activeSockets.get(hostId);
        const canSendViaLan =
          Boolean(activeLanSessions.get(hostId)?.isOpen()) &&
          Boolean(activeLanCiphers.get(hostId)?.seal_pty_lan_wire_frame);
        const canSendViaWss =
          initialWs?.readyState === WebSocket.OPEN &&
          Boolean(activeCiphers.get(hostId)?.seal_pty_relay_packet);
        if (canSendViaLan || canSendViaWss) {
          const sendPtyFrame = (frame: PtyControlFrame) => {
            try {
              ptyOutboundSeq += 1;
              const lanSession = activeLanSessions.get(hostId);
              const lanCipher = activeLanCiphers.get(hostId);
              if (lanSession?.isOpen() && lanCipher?.seal_pty_lan_wire_frame) {
                const lanWire = lanCipher.seal_pty_lan_wire_frame(
                  hostEd25519Hex,
                  ptyOutboundSeq,
                  JSON.stringify(frame),
                );
                if (lanSession.sendWireFrame(lanWire)) {
                  addOffloadedLanBytes(hostId, lanWire.byteLength);
                  return;
                }
              }
              const ws = activeSockets.get(hostId);
              const wssCipher = activeCiphers.get(hostId);
              if (!ws || ws.readyState !== WebSocket.OPEN || !wssCipher?.seal_pty_relay_packet) {
                return;
              }
              const packet = wssCipher.seal_pty_relay_packet(
                hostEd25519Hex,
                ptyOutboundSeq,
                JSON.stringify(frame),
              );
              ws.send(packet);
            } catch {
              // Ignore transient close races on background socket drop
            }
          };

          const scopeKey = `${hostId}:${taskId}`;
          let scopeSet = ptyFrameListeners.get(scopeKey);
          if (!scopeSet) {
            scopeSet = new Set();
            ptyFrameListeners.set(scopeKey, scopeSet);
          }

          const taskSummary = (liveTasks.get(hostId) ?? []).find((t) => t.taskId === taskId);
          const resolvedCwd = taskSummary?.worktreePath ?? taskSummary?.branchName ?? taskId;

          const handle: PtySessionHandle = {
            write(data: Uint8Array) {
              sendPtyFrame({
                kind: 'input',
                task_id: taskId,
                bytes: Array.from(data),
              });
            },
            resize(nextCols: number, nextRows: number) {
              if (nextCols < 10 || nextRows < 4) return;
              sendPtyFrame({
                kind: 'resize',
                task_id: taskId,
                cols: Math.floor(nextCols),
                rows: Math.floor(nextRows),
              });
            },
            setPaused(paused: boolean) {
              sendPtyFrame({
                kind: 'set_paused',
                task_id: taskId,
                paused,
              });
            },
            close(opts?: { terminateProcess?: boolean }) {
              scopeSet?.delete(listener);
              if (scopeSet && scopeSet.size === 0) {
                ptyFrameListeners.delete(scopeKey);
              }
              if (opts?.terminateProcess) {
                sendPtyFrame({ kind: 'close', task_id: taskId });
              }
            },
          };

          let openSettled = false;
          let settleResolve: ((h: PtySessionHandle) => void) | null = null;
          let settleReject: ((err: AppError) => void) | null = null;
          let openTimer: number | null = null;

          const onEarlySocketClose = () => {
            if (openSettled) return;
            openSettled = true;
            clearOpenWait();
            scopeSet?.delete(listener);
            if (scopeSet && scopeSet.size === 0) {
              ptyFrameListeners.delete(scopeKey);
            }
            settleReject?.(
              makeAppError(
                'PTY_SPAWN_FAILED',
                '宿主机中继连接在终端启动前已断开，请恢复在线后重试',
                'restart_pty',
                '重启终端',
                hostAlias,
              ),
            );
          };

          const clearOpenWait = () => {
            if (openTimer !== null) {
              window.clearTimeout(openTimer);
              openTimer = null;
            }
            if (!canSendViaLan) {
              initialWs?.removeEventListener('close', onEarlySocketClose);
            }
          };

          const listener = (frame: PtyControlFrame) => {
            if (frame.kind === 'output') {
              const outBytes = new Uint8Array(frame.bytes);
              if (!openSettled) {
                openSettled = true;
                clearOpenWait();
                options?.onControl?.({
                  type: 'ready',
                  cwd: resolvedCwd,
                  sharedClientCount: Math.max(1, frame.shared_client_count ?? 1),
                  replayedBytes: frame.is_replay ? outBytes.byteLength : 0,
                });
                onData(outBytes);
                settleResolve?.(handle);
                return;
              }
              if (frame.dropped_bytes && frame.dropped_bytes > 0) {
                options?.onControl?.({
                  type: 'backpressure',
                  droppedBytes: frame.dropped_bytes,
                  active: true,
                });
              }
              if (frame.shared_client_count && frame.shared_client_count >= 1) {
                options?.onControl?.({
                  type: 'shared_clients',
                  count: frame.shared_client_count,
                });
              }
              onData(outBytes);
            } else if (frame.kind === 'spawn_failed') {
              const spawnErr = isStructuredAppError(frame.error)
                ? frame.error
                : makeAppError(
                    'PTY_SPAWN_FAILED',
                    '工作区终端启动失败，请确认任务目录存在或重试',
                    'restart_pty',
                    '重启终端',
                    hostAlias,
                  );
              if (!openSettled) {
                openSettled = true;
                clearOpenWait();
                scopeSet?.delete(listener);
                if (scopeSet && scopeSet.size === 0) {
                  ptyFrameListeners.delete(scopeKey);
                }
                settleReject?.(spawnErr);
                return;
              }
              options?.onControl?.({
                type: 'error',
                error: spawnErr,
              });
            } else if (frame.kind === 'exited') {
              if (!openSettled) {
                openSettled = true;
                clearOpenWait();
                options?.onControl?.({
                  type: 'ready',
                  cwd: resolvedCwd,
                  sharedClientCount: 1,
                  replayedBytes: 0,
                });
                settleResolve?.(handle);
              }
              options?.onControl?.({
                type: 'exited',
                exitCode: frame.exit_code ?? null,
              });
            }
          };
          scopeSet.add(listener);

          return await new Promise<PtySessionHandle>((resolve, reject) => {
            settleResolve = resolve;
            settleReject = reject;
            if (!canSendViaLan) {
              initialWs?.addEventListener('close', onEarlySocketClose);
            }
            openTimer = window.setTimeout(() => {
              if (openSettled) return;
              openSettled = true;
              clearOpenWait();
              scopeSet?.delete(listener);
              if (scopeSet && scopeSet.size === 0) {
                ptyFrameListeners.delete(scopeKey);
              }
              reject(
                makeAppError(
                  'PTY_SPAWN_FAILED',
                  '工作区终端启动超时，请确认宿主机在线并重试',
                  'restart_pty',
                  '重启终端',
                  hostAlias,
                ),
              );
            }, 8_000);

            if (options?.restart) {
              sendPtyFrame({ kind: 'close', task_id: taskId });
            }
            sendPtyFrame({
              kind: 'open',
              task_id: taskId,
              cols,
              rows,
              client_id: mobilePwaClientId,
            });
          });
        }
      }

      throw makeAppError(
        'PTY_SPAWN_FAILED',
        '工作区终端启动失败，请确认任务目录存在或重试',
        'restart_pty',
        '重启终端',
        hostAlias,
      );
    },
  };
}

function getOrCreateLiveSelfEvolution(
  hostId: string,
  map: Map<string, SelfEvolutionSnapshotDto>,
): SelfEvolutionSnapshotDto {
  const existing = map.get(hostId);
  if (existing) return existing;
  const fresh: SelfEvolutionSnapshotDto = {
    hostId,
    config: {
      enabled: true,
      primaryDistiller: null,
      fallbackDistillers: [],
      allowHostSparePool: true,
      cronExpr: '30 * * * *',
      idleTriggerSecs: 90,
      minPendingWeight: 5,
      autoSyncGlobalWhitelist: true,
      autoSyncProjectInstructions: true,
      updatedAtMs: 0,
    },
    turn1Bundle: {
      mountedItems: [],
      personaSlotsUsed: 0,
      expressionSlotsUsed: 0,
      guardrailSlotsUsed: 0,
      domainTriggeredCount: 0,
      totalChars: 0,
      proactiveTrigger: null,
      proactiveHint: null,
      preambleText: '',
    },
    items: [],
    recentEpisodes: [],
    pendingEpisodeCount: 0,
    pendingWeightSum: 0,
    distillationInFlight: false,
    lastDistillation: null,
    mgmSuggestion: null,
  };
  map.set(hostId, fresh);
  return fresh;
}

function computeProjectedTurn1Bundle(items: LearningItemDto[]) {
  const sorted = [...items]
    .filter((it) => it.mountTier === 'core_turn1')
    .sort((a, b) => b.bayesianUtility - a.bayesianUtility || b.updatedAtMs - a.updatedAtMs);
  const mounted: LearningItemDto[] = [];
  let persona = 0;
  let expr = 0;
  let guardrail = 0;
  let chars = 52;
  for (const it of sorted) {
    if (persona + expr + guardrail >= 14) break;
    const add = it.title.length + it.content.length + 16;
    if (chars + add > 3200) continue;
    if (it.category === 'persona_style' && persona < 4) {
      persona += 1;
      chars += add;
      mounted.push(it);
    } else if (it.category === 'expression_defect' && expr < 5) {
      expr += 1;
      chars += add;
      mounted.push(it);
    } else if (it.category === 'defect_guardrail' && guardrail < 5) {
      guardrail += 1;
      chars += add;
      mounted.push(it);
    }
  }
  return {
    mountedItems: mounted,
    personaSlotsUsed: persona,
    expressionSlotsUsed: expr,
    guardrailSlotsUsed: guardrail,
    domainTriggeredCount: 0,
    totalChars: mounted.length === 0 ? 0 : chars,
    proactiveTrigger: null,
    proactiveHint: null,
    preambleText: '',
  };
}

const MOBILE_SELF_EVOLUTION_BUDGET_BYTES = 256 * 1024;
const MOBILE_SELF_EVOLUTION_TARGET_BYTES = 240 * 1024;

function truncateMobileSummary(text: string, maxChars: number): string {
  if (text.length <= maxChars) return text;
  return `${text.slice(0, maxChars - 1)}…`;
}

/**
 * Enforces `FD-8 §8.1` & `S-39 §4.1`: keeps PWA `liveSelfEvolution` + `liveLearningRevisions`
 * strictly bounded under `256 KiB` summary metadata (respecting the `48 MiB` iOS quota).
 */
function compactSelfEvolutionForMobileBudget(
  hostId: string,
  snap: SelfEvolutionSnapshotDto,
  revisions: Map<string, LearningRevisionDto[]>,
): void {
  const validItemIds = new Set(snap.items.map((it) => it.itemId));
  const prefix = `${hostId}:`;
  for (const key of [...revisions.keys()]) {
    if (key.startsWith(prefix)) {
      const itemId = key.slice(prefix.length);
      if (!validItemIds.has(itemId)) {
        revisions.delete(key);
      }
    }
  }

  const encoder = new TextEncoder();
  const measureBytes = (): number => {
    let total = encoder.encode(JSON.stringify(snap)).length;
    for (const [key, list] of revisions.entries()) {
      if (key.startsWith(prefix)) {
        total += encoder.encode(JSON.stringify(list)).length;
      }
    }
    return total;
  };

  if (measureBytes() <= MOBILE_SELF_EVOLUTION_BUDGET_BYTES) return;

  // Step 1: trim older episodes first
  while (snap.recentEpisodes.length > 10 && measureBytes() > MOBILE_SELF_EVOLUTION_TARGET_BYTES) {
    snap.recentEpisodes.pop();
  }
  // Step 2: trim revision cache depth per item
  if (measureBytes() > MOBILE_SELF_EVOLUTION_TARGET_BYTES) {
    for (const [key, list] of revisions.entries()) {
      if (key.startsWith(prefix) && list.length > 3) {
        revisions.set(key, list.slice(0, 3));
      }
    }
  }
  // Step 3: trim non-Turn-1 items if still above mobile summary budget
  while (snap.items.length > 14 && measureBytes() > MOBILE_SELF_EVOLUTION_TARGET_BYTES) {
    let dropIdx = -1;
    for (let i = snap.items.length - 1; i >= 0; i--) {
      if (snap.items[i]?.mountTier !== 'core_turn1') {
        dropIdx = i;
        break;
      }
    }
    const removed =
      dropIdx >= 0 ? snap.items.splice(dropIdx, 1)[0] : snap.items.pop();
    if (removed) {
      revisions.delete(`${hostId}:${removed.itemId}`);
    }
  }
  snap.turn1Bundle = computeProjectedTurn1Bundle(snap.items);
}

function recordLiveRoutingPrior(
  priorsByHost: Map<
    string,
    Map<
      string,
      {
        domainKey: string;
        harness: HarnessKind;
        modelId: string;
        rescueWins: number;
        goldenOneshots: number;
        failures: number;
        updatedAtMs: number;
      }
    >
  >,
  hostId: string,
  domainKey: string,
  triple: ExecutorTriple,
  outcome: 'rescue' | 'golden' | 'failure',
  tsMs: number,
): void {
  let hostMap = priorsByHost.get(hostId);
  if (!hostMap) {
    hostMap = new Map();
    priorsByHost.set(hostId, hostMap);
  }
  const key = `${domainKey}:${triple.harness}:${triple.modelId}`;
  const prev = hostMap.get(key) ?? {
    domainKey,
    harness: triple.harness,
    modelId: triple.modelId,
    rescueWins: 0,
    goldenOneshots: 0,
    failures: 0,
    updatedAtMs: tsMs,
  };
  if (outcome === 'rescue') prev.rescueWins += 1;
  else if (outcome === 'golden') prev.goldenOneshots += 1;
  else prev.failures += 1;
  prev.updatedAtMs = tsMs;
  hostMap.set(key, prev);
}

function computeProjectedLiveMgmSuggestion(
  priors:
    | Map<
        string,
        {
          domainKey: string;
          harness: HarnessKind;
          modelId: string;
          rescueWins: number;
          goldenOneshots: number;
          failures: number;
          updatedAtMs: number;
        }
      >
    | undefined,
  currentTriple: ExecutorTriple | undefined,
  quotas: QuotaSnapshotDto[],
  doctor?: HostDoctorReport,
): SelfEvolutionSnapshotDto['mgmSuggestion'] {
  if (!priors || priors.size === 0) return null;
  const doctorAllows = (harness: HarnessKind): boolean => {
    if (!doctor?.toolsJson) return true;
    try {
      const parsed = JSON.parse(doctor.toolsJson) as Array<{
        tool?: string;
        installed?: boolean;
        authState?: string;
      }>;
      if (!Array.isArray(parsed)) return true;
      const probe = parsed.find((it) => it.tool === harness);
      if (!probe) return true;
      return Boolean(probe.installed) && probe.authState !== 'auth_required';
    } catch {
      return true;
    }
  };
  const quotaAllows = (harness: HarnessKind): boolean => {
    const matching = quotas.filter((q) => q.harness === harness);
    if (matching.length === 0) return true;
    return matching.some((q) => q.usagePct < 95 && q.health !== 'exhausted');
  };
  const ranked = [...priors.values()]
    .map((p) => {
      const sampleCount = p.rescueWins + p.goldenOneshots + p.failures;
      const winRate = (p.rescueWins + p.goldenOneshots + 1) / (sampleCount + 2);
      return { ...p, sampleCount, winRate };
    })
    .filter((p) => p.sampleCount >= 3 && doctorAllows(p.harness) && quotaAllows(p.harness))
    .sort(
      (a, b) =>
        b.winRate - a.winRate ||
        b.sampleCount - a.sampleCount ||
        b.updatedAtMs - a.updatedAtMs,
    );
  const best = ranked[0];
  if (!best) return null;
  if (currentTriple) {
    if (currentTriple.harness === best.harness && currentTriple.modelId === best.modelId) {
      return null;
    }
    const curPrior = ranked.find(
      (p) => p.harness === currentTriple.harness && p.modelId === currentTriple.modelId,
    );
    if (curPrior && curPrior.winRate >= best.winRate) return null;
  }
  const winRatePct = Math.round(Math.max(0, Math.min(100, best.winRate * 100)));
  return {
    domainKey: best.domainKey,
    recommendedTriple: {
      harness: best.harness,
      modelId: best.modelId,
      effort: 'high',
    },
    winRatePct,
    sampleCount: best.sampleCount,
    rationale: `在 ${best.domainKey} 域历史 ${best.sampleCount} 次样本中胜率 ${winRatePct}%，建议一键切换为 ${best.modelId}`,
  };
}

function getOrCreateLiveOptimizationSnapshot(
  hostId: string,
  projectId: string,
  map: Map<string, OptimizationConsoleSnapshotDto>,
): OptimizationConsoleSnapshotDto {
  const key = `${hostId}:${projectId}`;
  const existing = map.get(key);
  if (existing) return existing;
  const created: OptimizationConsoleSnapshotDto = {
    projectId,
    config: {
      projectId,
      enabled: false,
      cronExpr: '0 3 * * *',
      autoMergeLowRisk: false,
      healthyCooldownHours: 24,
      failureCooldownHours: 18,
      maxReworkRounds: 2,
      roleOverrides: [],
      fallbackTriples: [],
      allowHostSparePool: true,
      updatedAtMs: 0,
    },
    foundationBridge: {
      globalPersonaCount: 0,
      expressionDefectCount: 0,
      guardrailCount: 0,
      projectRuleCount: 0,
      projectFrictionWeight: 0,
      topGuardrailHints: [],
    },
    featureNodes: [],
    findings: [],
    recentRuns: [],
    nextCandidate: null,
    runInFlight: false,
  };
  map.set(key, created);
  return created;
}

function computeLiveFoundationBridge(
  se: SelfEvolutionSnapshotDto,
  projectId: string,
): FoundationBridgeSummaryDto {
  let globalPersonaCount = 0;
  let expressionDefectCount = 0;
  let guardrailCount = 0;
  let projectRuleCount = 0;
  const topGuardrailHints: string[] = [];
  for (const item of se.items) {
    if (item.scope !== 'global' && item.projectId !== projectId) continue;
    if (item.category === 'persona_style') globalPersonaCount += 1;
    else if (item.category === 'expression_defect') expressionDefectCount += 1;
    else if (item.category === 'defect_guardrail') {
      guardrailCount += 1;
      if (topGuardrailHints.length < 4) topGuardrailHints.push(item.title);
    } else if (item.category === 'project_rule' || item.category === 'project_skill') {
      projectRuleCount += 1;
      if (topGuardrailHints.length < 4) topGuardrailHints.push(item.title);
    }
  }
  const projectFrictionWeight = se.recentEpisodes
    .filter((ep) => ep.projectId === projectId || ep.projectId === null)
    .reduce((sum, ep) => sum + ep.weight, 0);
  return {
    globalPersonaCount,
    expressionDefectCount,
    guardrailCount,
    projectRuleCount,
    projectFrictionWeight,
    topGuardrailHints,
  };
}

function computeLiveNextCandidate(
  nodes: ProjectFeatureNodeDto[],
  foundationBridge: FoundationBridgeSummaryDto,
  nowMs: number,
): ScheduleSelectionDto | null {
  const eligible = nodes
    .filter(
      (n) =>
        n.level === 3 &&
        !(n.healthyCooldownUntilMs && n.healthyCooldownUntilMs > nowMs) &&
        !(n.failureCooldownUntilMs && n.failureCooldownUntilMs > nowMs),
    )
    .sort((a, b) => a.coverageRuns - b.coverageRuns || (a.lastRunAtMs ?? 0) - (b.lastRunAtMs ?? 0));
  const best = eligible[0];
  if (!best) return null;
  return {
    projectId: best.projectId,
    nodeKey: best.nodeKey,
    surfaceKind: best.surfaceKind,
    baselineState: 'synced',
    baseCommitSha: null,
    archConsolidation: best.consecutiveLocalPatches >= 3,
    score: 100 / (best.coverageRuns + 1),
    rationale: `冷区优先：${best.title}（历史覆盖 ${best.coverageRuns} 次，摩擦权重 ${foundationBridge.projectFrictionWeight}）`,
    claimedFindingIds: [],
    failureBlacklist: [...best.failureBlacklist],
    foundationBridge,
  };
}

function synthesizeLiveProjectedFeatureTree(
  projectId: string,
  nowMs: number,
): ProjectFeatureNodeDto[] {
  const mk = (
    nodeKey: string,
    parentKey: string | null,
    level: number,
    title: string,
    summary: string,
    surfaceKind: ProjectFeatureNodeDto['surfaceKind'],
    allowedPaths: string[],
    microSpecs: FeatureMicroSpecCardDto[],
  ): ProjectFeatureNodeDto => ({
    projectId,
    nodeKey,
    parentKey,
    level,
    title,
    summary,
    surfaceKind,
    allowedPaths,
    microSpecs,
    coverageRuns: 0,
    consecutiveLocalPatches: 0,
    consecutiveGateFailures: 0,
    failureBlacklist: [],
    healthyCooldownUntilMs: null,
    failureCooldownUntilMs: null,
    lastRunAtMs: null,
    updatedAtMs: nowMs,
  });
  return [
    mk(
      'l1-core-runtime',
      null,
      1,
      '核心运行时与状态底座',
      '宿主机守护进程、SQLite SSoT 与零知识加密护栏。',
      'host_runtime',
      ['crates/'],
      [],
    ),
    mk(
      'l2-state-pipeline',
      'l1-core-runtime',
      2,
      '会话流与自优化状态引擎',
      '6 角色单沙箱流水线与四重门禁闭环。',
      'backend_state',
      ['crates/cc-engine/', 'crates/cc-db/'],
      [
        {
          cardId: 'spec-l3-stream-pump',
          l3NodeKey: 'l3-stream-pump',
          title: '事件流泵与命令幂等',
          surfaceKind: 'backend_state',
          allowedPaths: ['crates/cc-engine/src/stream_pump.rs'],
          neighborInvariants: ['严禁破坏 cmd_dedup_log 幂等边界'],
          fastVerifyCommands: ['cargo test -p cc-engine --lib'],
        },
      ],
    ),
    mk(
      'l3-stream-pump',
      'l2-state-pipeline',
      3,
      '事件流泵与命令幂等',
      '单向事件流消费与离线重放收敛。',
      'backend_state',
      ['crates/cc-engine/src/stream_pump.rs'],
      [],
    ),
    mk(
      'l1-dual-viewport-ui',
      null,
      1,
      '双端控制台与交互界面',
      '桌面 Tauri 与 iOS PWA 统一设计原语与双端交互闭环。',
      'ui_ux',
      ['apps/client/src/'],
      [],
    ),
    mk(
      'l2-optimizer-console',
      'l1-dual-viewport-ui',
      2,
      '自优化控制台与收件箱联动',
      '三级功能树、三级离线 Diff 回看与统一待办收件箱提案。',
      'ui_ux',
      ['apps/client/src/features/optimizer/', 'apps/client/src/features/inbox/'],
      [
        {
          cardId: 'spec-l3-inbox-merge',
          l3NodeKey: 'l3-inbox-merge',
          title: '收件箱合入提案与多端竞态',
          surfaceKind: 'ui_ux',
          allowedPaths: ['apps/client/src/features/inbox/UnifiedInboxOverlay.tsx'],
          neighborInvariants: ['iOS 按钮高度 >= 48px 且多端已处置零报错'],
          fastVerifyCommands: ['npm --prefix apps/client run typecheck'],
        },
      ],
    ),
    mk(
      'l3-inbox-merge',
      'l2-optimizer-console',
      3,
      '收件箱合入提案与多端竞态',
      '跨机 review_ready 提案聚合与 Arm-to-Confirm 安全合入。',
      'ui_ux',
      ['apps/client/src/features/inbox/UnifiedInboxOverlay.tsx'],
      [],
    ),
  ];
}

function synthesizeLiveProjectedDiff(run: OptimizationRunDto): string {
  const lines = [
    `# 轮次 ${run.runId} · 节点 ${run.nodeKey}（状态：${run.disposition}）`,
    ...(run.mergeCommitSha ? [`# 合并提交：${run.mergeCommitSha}`] : []),
  ];
  if (run.touchedPaths.length === 0) {
    lines.push('# 本轮暂无文件改动摘要');
  } else {
    for (const p of run.touchedPaths) {
      lines.push(`diff --git a/${p} b/${p}`, `--- a/${p}`, `+++ b/${p}`);
    }
  }
  return lines.join('\n');
}

function normalizeOptimizerRelPath(path: string): string {
  return path.trim().replace(/\\/g, '/').replace(/^(\.\/)+/, '').replace(/^\/+/, '');
}

function truncateField(text: string, maxChars: number): string {
  if (text.length <= maxChars) return text;
  return `${text.slice(0, maxChars)}…`;
}

function compactOptimizationForMobileBudget(snap: OptimizationConsoleSnapshotDto): void {
  const MAX_BUDGET = 240 * 1024;
  if (snap.findings.length > 60) snap.findings.length = 60;
  if (snap.recentRuns.length > 20) snap.recentRuns.length = 20;
  const encoder = new TextEncoder();
  let encodedLen = encoder.encode(JSON.stringify(snap)).length;
  while (encodedLen > MAX_BUDGET && snap.recentRuns.length > 4) {
    snap.recentRuns.pop();
    encodedLen = encoder.encode(JSON.stringify(snap)).length;
  }
  while (encodedLen > MAX_BUDGET && snap.findings.length > 10) {
    snap.findings.pop();
    encodedLen = encoder.encode(JSON.stringify(snap)).length;
  }
  if (encodedLen > MAX_BUDGET) {
    for (const run of snap.recentRuns) {
      if (run.rootCauseExcerpt) run.rootCauseExcerpt = truncateField(run.rootCauseExcerpt, 512);
      for (const receipt of run.roleReceipts) {
        receipt.summary = truncateField(receipt.summary, 256);
      }
      if (run.gateEvaluation) {
        if (run.gateEvaluation.rootCauseExcerpt) {
          run.gateEvaluation.rootCauseExcerpt = truncateField(
            run.gateEvaluation.rootCauseExcerpt,
            512,
          );
        }
        for (const chk of run.gateEvaluation.checks) {
          chk.detail = truncateField(chk.detail, 256);
        }
      }
    }
    for (const f of snap.findings) {
      f.evidence = truncateField(f.evidence, 256);
    }
    encodedLen = encoder.encode(JSON.stringify(snap)).length;
  }
  while (encodedLen > MAX_BUDGET && snap.recentRuns.length > 1) {
    snap.recentRuns.pop();
    encodedLen = encoder.encode(JSON.stringify(snap)).length;
  }
  while (encodedLen > MAX_BUDGET && snap.findings.length > 0) {
    snap.findings.pop();
    encodedLen = encoder.encode(JSON.stringify(snap)).length;
  }
}
