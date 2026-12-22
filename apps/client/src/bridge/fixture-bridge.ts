import { validatePairingCodeOrUri } from '../features/pairing/pairingValidation';
import { S06StreamScenarioEngine, type StreamFixtureController } from './fixture';
import type {
  AppError,
  AuthorizedClientSummary,
  ClientCommand,
  ClientForm,
  ConnectionHostEvent,
  DiffViewport,
  EffectiveSettings,
  EventEnvelope,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  OfflineQueueItem,
  PairingChallenge,
  PairingHostEvent,
  RouteTier,
  SearchHit,
  SlashCommandItem,
  TaskDetail,
  WorkspaceFileMatch,
  WorktreeGcCandidate,
} from './generated';
import type { ClientBridge } from './types';

export type S05TierScenarioStep =
  | 'tier0'
  | 'reconnecting'
  | 'tier2_p2p'
  | 'tier3_wss'
  | 'vps_stopped_on_tier0';

export type S05MailboxScenarioStep =
  | 'offline_2_items'
  | 'mark_next_revoke_consumed'
  | 'quota_full_8mib';

export type S05SkewScenarioStep = 'skipped_with_draft' | 'major_mismatch' | 'minor_skew';

export interface PairingFixtureController {
  // S-04 pairing & revocation controls
  confirmHostSas(): void;
  rejectHostSas(): void;
  revokeCurrentDevice(hostId?: string): void;
  probeCommandAfterRevoke(hostId?: string): Promise<AppError['code'] | 'OK'>;
  seedPairedState(): void;
  reset(): void;
  setLatencyMs(ms: number): void;
  setSlowDelayMs(ms: number): void;
  // S-05 four-tier transport, offline mailbox, & version-skew controls
  setReconnectLatencyMs(ms: number): void;
  setRevokeLatencyMs(ms: number): void;
  runScenarioTierSwitchAndOfflineVps(step: S05TierScenarioStep): void;
  runScenarioMailboxQueueAndFull(step: S05MailboxScenarioStep): void;
  runScenarioOfflineSkippedAndSkew(step: S05SkewScenarioStep): void;
}

interface PendingPairingState {
  sessionId: string;
  hostId: string;
  hostAlias: string;
  deviceAlias: string;
  clientForm: ClientForm;
  slotKey: string | null;
  token: string;
  sasCode: string;
  expiresAtMs: number;
}

const VALID_SHORT_CODE = '4K9M7P2X';
const EXPIRED_SHORT_CODE = 'EXPRD008';
const UNREACHABLE_SHORT_CODE = 'N0H0ST08';
const SLOW_SHORT_CODE = 'S10W5500';

const DEFAULT_HOST_ID = 'host-mac-studio-01';
const DEFAULT_HOST_ALIAS = 'MacBook-Pro-M4';
const WIN11_HOST_ID = 'host-win11-workstation-02';
const WIN11_HOST_ALIAS = 'Win11-Workstation';
const MAILBOX_QUOTA_BYTES = 8 * 1024 * 1024;
const MAILBOX_TTL_MS = 7 * 24 * 60 * 60 * 1000;

const CURRENT_PUBKEY = '7f3c91a4e2b850d6c4f18e920a5b73d16e4c82f09a13b5d74c8e0f126a9b3c41';
const SIBLING_PUBKEY = '4b82e6c019f73a5d8e2c40b17f6a93d25c0e84a71b39f2d68e4c1a057b9d2e14';
const THIRD_PUBKEY = '9c15d0a83e6274fb1a8c50e3d94b72f60e8a13c57b24d9f06a3e81c45d7b90f2';

function makeError(
  code: AppError['code'],
  summary: string,
  kind: string,
  label: string,
  hostId: string | null = DEFAULT_HOST_ALIAS,
): AppError {
  return {
    code,
    hostId,
    harness: null,
    summary,
    recovery: { kind, label },
  };
}

function delay(ms: number): Promise<void> {
  if (ms <= 0) return Promise.resolve();
  return new Promise((resolve) => {
    window.setTimeout(resolve, ms);
  });
}

function defaultClientsFor(currentAlias: string, currentForm: ClientForm): AuthorizedClientSummary[] {
  const now = Date.now();
  const siblingIsMobile = currentForm === 'desktop_native';
  return [
    {
      clientPubkeyHex: CURRENT_PUBKEY,
      x25519PubkeyHex: '1a'.repeat(32),
      deviceAlias:
        currentAlias || (siblingIsMobile ? 'Mac Studio · 主力桌面端' : 'iPhone 16 Pro · 主屏幕 PWA'),
      clientForm: currentForm,
      pairedAtMs: now - 15_000,
      revokedAtMs: null,
      isCurrentDevice: true,
    },
    {
      clientPubkeyHex: SIBLING_PUBKEY,
      x25519PubkeyHex: '2b'.repeat(32),
      deviceAlias: siblingIsMobile ? 'iPhone 16 Pro · 通勤 PWA' : 'Mac Studio · 桌面原生端',
      clientForm: siblingIsMobile ? 'mobile_pwa' : 'desktop_native',
      pairedAtMs: now - 86_400_000,
      revokedAtMs: null,
      isCurrentDevice: false,
    },
    {
      clientPubkeyHex: THIRD_PUBKEY,
      x25519PubkeyHex: '3c'.repeat(32),
      deviceAlias: 'iPad Pro · 评审端',
      clientForm: 'mobile_pwa',
      pairedAtMs: now - 3 * 86_400_000,
      revokedAtMs: null,
      isCurrentDevice: false,
    },
  ];
}

function detectInitialForm(): ClientForm {
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    if (window.matchMedia('(max-width: 767px), (pointer: coarse)').matches) {
      return 'mobile_pwa';
    }
  }
  return 'desktop_native';
}

function makeHealthySnapshot(
  hostId: string,
  hostAlias: string,
  routeTier: RouteTier = 'tier0_ipc',
  rttUs: number | null = 100,
): HostConnectionSnapshot {
  return {
    hostId,
    hostAlias,
    phase: routeTier === 'offline' ? 'offline' : 'ready',
    routeTier,
    rttUs,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: false,
    },
    relayReachable: true,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: MAILBOX_QUOTA_BYTES,
    lastEventSeq: 48,
    statusError: null,
  };
}

/**
 * Deterministic `PlaywrightFixtureBridge` for `S-04` + `S-05` (`CS-11`).
 * Tree-shaken to 0 bytes in production builds (`!import.meta.env.DEV && VITE_CC_LAB !== '1'`).
 */
export function createFixtureBridge(): ClientBridge {
  let hosts: HostSummary[] = [];
  const clientsByHost = new Map<string, AuthorizedClientSummary[]>();
  const snapshotsByHost = new Map<string, HostConnectionSnapshot>();
  const queueByHost = new Map<string, OfflineQueueItem[]>();
  const consumedOnNextRevoke = new Set<string>();
  const pairingListeners = new Set<(event: PairingHostEvent) => void>();
  const connectionListeners = new Set<(event: ConnectionHostEvent) => void>();
  const eventSubscribers = new Map<string, Set<(events: EventEnvelope[]) => void>>();
  const bufferedEventsByHost = new Map<string, EventEnvelope[]>();
  const consumedSlotIds = new Set<string>();
  const revokedHostIds = new Set<string>();

  let pendingPairing: PendingPairingState | null = null;
  let wrongCodeStrikes = 0;
  let slotBurned = false;
  let handshakeLatencyMs = 180;
  let slowDelayMs = 5_600;
  let reconnectLatencyMs = 40;
  let revokeLatencyMs = 40;
  let cmdCounter = 1;

  const emitPairingEvent = (event: PairingHostEvent) => {
    for (const listener of pairingListeners) {
      listener(event);
    }
  };

  const emitConnectionEvent = (event: ConnectionHostEvent) => {
    for (const listener of connectionListeners) {
      listener(event);
    }
  };

  const clearBufferedEvents = (hostId?: string) => {
    if (hostId) {
      bufferedEventsByHost.delete(hostId);
    } else {
      bufferedEventsByHost.clear();
    }
  };

  const emitEventBatch = (hostId: string, events: EventEnvelope[]) => {
    if (events.length === 0) return;
    const prev = bufferedEventsByHost.get(hostId) ?? [];
    bufferedEventsByHost.set(hostId, prev.concat(events));
    const hostSubs = eventSubscribers.get(hostId);
    if (hostSubs) {
      for (const cb of hostSubs) cb(events);
    }
    const wildcardSubs = eventSubscribers.get('*');
    if (wildcardSubs) {
      for (const cb of wildcardSubs) cb(events);
    }
  };

  const nextCmdId = (): string =>
    `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`;

  const syncHostSummaryFromSnapshot = (snap: HostConnectionSnapshot) => {
    hosts = hosts.map((h) =>
      h.hostId === snap.hostId
        ? {
            ...h,
            alias: snap.hostAlias,
            online: snap.phase === 'ready' || snap.phase === 'syncing',
            rttMs: snap.rttUs === null ? null : Math.max(0, Math.round(snap.rttUs / 1000)),
            routeTier: snap.routeTier,
            lastEventSeq: snap.lastEventSeq,
          }
        : h,
    );
  };

  const ensureHostPresent = (hostId: string, alias: string, osKind: string) => {
    if (!hosts.some((h) => h.hostId === hostId)) {
      const form = detectInitialForm();
      const clients = defaultClientsFor(
        form === 'mobile_pwa' ? 'iPhone 16 Pro · 主屏幕 PWA' : 'Mac Studio · 主力桌面端',
        form,
      );
      clientsByHost.set(hostId, clients);
      const summary: HostSummary = {
        hostId,
        alias,
        osKind,
        online: true,
        rttMs: 0,
        routeTier: 'tier0_ipc',
        lastEventSeq: 48,
        authorizedDeviceCount: clients.length,
      };
      hosts = [summary, ...hosts.filter((h) => h.hostId !== hostId)];
      snapshotsByHost.set(hostId, makeHealthySnapshot(hostId, alias, 'tier0_ipc', 100));
      queueByHost.set(hostId, []);
      emitPairingEvent({
        type: 'sas_confirmed',
        host: summary,
        authorizedClients: [...clients],
      });
    }
  };

  const putSnapshot = (snap: HostConnectionSnapshot) => {
    snapshotsByHost.set(snap.hostId, snap);
    syncHostSummaryFromSnapshot(snap);
    emitConnectionEvent({ type: 'snapshot_updated', snapshot: { ...snap } });
  };

  const streamEngine = new S06StreamScenarioEngine({
    defaultHostId: DEFAULT_HOST_ID,
    defaultHostAlias: DEFAULT_HOST_ALIAS,
    defaultTaskId: 'task-default',
    ensureDefaultHostOnline: () => {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'tier0_ipc', 100);
      putSnapshot({
        ...base,
        phase: 'ready',
        routeTier: 'tier0_ipc',
        rttUs: 100,
        relayReachable: true,
        statusError: null,
      });
    },
    setDefaultHostOffline: () => {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'offline', null);
      queueByHost.set(DEFAULT_HOST_ID, []);
      putSnapshot({
        ...base,
        phase: 'offline',
        routeTier: 'offline',
        rttUs: null,
        relayReachable: true,
        offlineQueuedCount: 0,
        offlineUsedBytes: 0,
        statusError: null,
      });
      emitConnectionEvent({
        type: 'queue_updated',
        hostId: DEFAULT_HOST_ID,
        items: [],
      });
    },
    getSnapshot: (hostId: string) => snapshotsByHost.get(hostId),
    enqueueOfflineCommand: (
      hostId: string,
      taskId: string,
      summaryLabel: string,
      payloadByteLen: number,
    ) => {
      const existing = queueByHost.get(hostId) ?? [];
      const currentUsed = existing.reduce((sum, item) => sum + item.byteLen, 0);
      const snap = snapshotsByHost.get(hostId);
      if (currentUsed + payloadByteLen > MAILBOX_QUOTA_BYTES) {
        const quotaErr = makeError(
          'MAILBOX_QUOTA_EXCEEDED',
          '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
          'manage_offline_queue',
          '管理离线队列',
          snap?.hostAlias ?? hostId,
        );
        if (snap) {
          putSnapshot({ ...snap, statusError: quotaErr });
        }
        throw quotaErr;
      }
      const clientCmdId = nextCmdId();
      const now = Date.now();
      const item: OfflineQueueItem = {
        clientCmdId,
        hostId,
        summaryLabel,
        byteLen: payloadByteLen,
        createdAtMs: now,
        expiresAtMs: now + MAILBOX_TTL_MS,
        taskId,
      };
      const nextList = [...existing, item];
      const nextUsed = currentUsed + payloadByteLen;
      queueByHost.set(hostId, nextList);
      if (snap) {
        putSnapshot({
          ...snap,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          offlineQueuedCount: nextList.length,
          offlineUsedBytes: nextUsed,
        });
      }
      emitConnectionEvent({
        type: 'queue_updated',
        hostId,
        items: nextList.map((i) => ({ ...i })),
      });
      return { clientCmdId, item };
    },
    emitOfflineSkippedNotice: (hostId: string, restoredDraft: string) => {
      const snap = snapshotsByHost.get(hostId);
      const nextList: OfflineQueueItem[] = [];
      queueByHost.set(hostId, nextList);
      if (snap) {
        putSnapshot({
          ...snap,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          offlineQueuedCount: 0,
          offlineUsedBytes: 0,
          statusError: null,
        });
      }
      emitConnectionEvent({
        type: 'queue_updated',
        hostId,
        items: [],
      });
      emitConnectionEvent({
        type: 'offline_command_skipped',
        notice: {
          hostId,
          hostAlias: snap?.hostAlias ?? DEFAULT_HOST_ALIAS,
          clientCmdId: nextCmdId(),
          reason: 'turn_seq_stale',
          restoredDraft,
          tsMs: Date.now(),
        },
      });
    },
    clearBufferedEvents,
    emitEvents: emitEventBatch,
    nextCmdId,
  });

  const bridge: ClientBridge = {
    mode: detectInitialForm() === 'mobile_pwa' ? 'mobile_pwa' : 'desktop_tauri',

    async listHosts(): Promise<HostSummary[]> {
      return hosts.map((h) => ({ ...h }));
    },

    async getHostDoctor(hostId: string): Promise<HostDoctorReport> {
      return { hostId, serviceActive: true, toolsJson: '[]', checkedAtMs: Date.now() };
    },

    async getEffectiveSettings(hostId: string): Promise<EffectiveSettings> {
      return {
        hostId,
        defaultTriple: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
        permissionLevel: 'supervised',
        disposalPolicy: 'create_pr',
        relayUrl: 'wss://relay.cc-agent.local/ws/e2ee',
      };
    },

    async getTaskDetail(hostId: string, taskId: string): Promise<TaskDetail> {
      throw makeError(
        'INTERNAL_ERROR',
        `Task ${taskId} not available in S-05`,
        'retry_operation',
        '重试操作',
        hostId,
      );
    },

    async startPairingHandshake(
      codeOrUri: string,
      deviceAlias: string,
      clientForm: ClientForm,
    ): Promise<PairingChallenge> {
      const check = validatePairingCodeOrUri(codeOrUri);
      if (!check.valid || !check.parsed) {
        throw makeError(
          'PAIRING_TOKEN_EXPIRED',
          '请输入 8 位短配对码或完整 cc-agent://pair 链接',
          'reenter_pairing_code',
          '重新输入配对码',
          '目标宿主机',
        );
      }

      const token = check.parsed.normalizedToken;
      const errHostLabel = check.parsed.hostAlias ?? check.parsed.hostId ?? DEFAULT_HOST_ALIAS;
      const explicitSlotId = check.parsed.pairingSlotId ?? null;

      if (token === SLOW_SHORT_CODE) {
        await delay(slowDelayMs);
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
          'retry_pairing_connect',
          '重试连接',
          errHostLabel,
        );
      }

      await delay(handshakeLatencyMs);

      if (
        token === EXPIRED_SHORT_CODE ||
        slotBurned ||
        (explicitSlotId !== null && consumedSlotIds.has(explicitSlotId))
      ) {
        throw makeError(
          'PAIRING_TOKEN_EXPIRED',
          '配对码已失效（超 5 分钟或输错达上限），请在宿主机重新运行 cc-daemon pair',
          'reenter_pairing_code',
          '重新输入配对码',
          errHostLabel,
        );
      }

      if (token === UNREACHABLE_SHORT_CODE) {
        throw makeError(
          'PAIRING_HOST_UNREACHABLE',
          '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
          'retry_pairing_connect',
          '重试连接',
          errHostLabel,
        );
      }

      if (token !== VALID_SHORT_CODE) {
        wrongCodeStrikes += 1;
        if (wrongCodeStrikes >= 3) {
          slotBurned = true;
          throw makeError(
            'PAIRING_TOKEN_EXPIRED',
            '配对码已失效（超 5 分钟或输错达上限），请在宿主机重新运行 cc-daemon pair',
            'reenter_pairing_code',
            '重新输入配对码',
            errHostLabel,
          );
        }
        const remaining = 3 - wrongCodeStrikes;
        throw makeError(
          'PAIRING_TOKEN_EXPIRED',
          `配对码不匹配（剩余 ${remaining} 次尝试，连续输错 3 次将立即作废）`,
          'reenter_pairing_code',
          '重新输入配对码',
          errHostLabel,
        );
      }

      const hostId = check.parsed.hostId ?? DEFAULT_HOST_ID;
      const hostAlias = check.parsed.hostAlias ?? DEFAULT_HOST_ALIAS;
      const expiresAtMs = Date.now() + 5 * 60 * 1000;
      const sessionId = `psess-${Date.now()}`;

      pendingPairing = {
        sessionId,
        hostId,
        hostAlias,
        deviceAlias: deviceAlias.trim(),
        clientForm,
        slotKey: explicitSlotId,
        token,
        sasCode: '482917',
        expiresAtMs,
      };

      return {
        pairingSessionId: sessionId,
        hostId,
        hostAlias,
        hostEd25519PubHex: '11'.repeat(32),
        hostX25519PubHex: '22'.repeat(32),
        sasCode: '482917',
        expiresAtMs,
      };
    },

    async abortPairingHandshake(
      pairingSessionId: string,
      _reason: 'sas_mismatch' | 'user_cancelled',
    ): Promise<void> {
      if (pendingPairing?.sessionId === pairingSessionId) {
        pendingPairing = null;
      }
    },

    async listAuthorizedClients(hostId: string): Promise<AuthorizedClientSummary[]> {
      return (clientsByHost.get(hostId) ?? []).map((c) => ({ ...c }));
    },

    subscribePairingEvents(onEvent: (event: PairingHostEvent) => void): () => void {
      pairingListeners.add(onEvent);
      return () => {
        pairingListeners.delete(onEvent);
      };
    },

    async getConnectionSnapshot(hostId: string): Promise<HostConnectionSnapshot> {
      const existing = snapshotsByHost.get(hostId);
      if (existing) return { ...existing };
      const host = hosts.find((h) => h.hostId === hostId);
      const snap = makeHealthySnapshot(hostId, host?.alias ?? DEFAULT_HOST_ALIAS);
      snapshotsByHost.set(hostId, snap);
      return { ...snap };
    },

    async reconnectHostNow(hostId: string): Promise<HostConnectionSnapshot> {
      const prev =
        snapshotsByHost.get(hostId) ??
        makeHealthySnapshot(hostId, hosts.find((h) => h.hostId === hostId)?.alias ?? hostId);
      if (prev.phase === 'incompatible_major') {
        return { ...prev };
      }

      putSnapshot({ ...prev, phase: 'reconnecting' });
      await delay(reconnectLatencyMs);

      const nextTier: RouteTier =
        prev.routeTier === 'offline'
          ? 'tier2_p2p_quic'
          : prev.routeTier === 'tier3_relay_wss'
            ? 'tier2_p2p_quic'
            : prev.routeTier;
      const nextRttUs =
        nextTier === 'tier0_ipc' ? 100 : nextTier === 'tier1_lan_quic' ? 1_200 : 18_000;
      const restored: HostConnectionSnapshot = {
        ...prev,
        phase: 'ready',
        routeTier: nextTier,
        rttUs: nextRttUs,
        lastEventSeq: prev.lastEventSeq + 1,
        statusError: null,
      };
      putSnapshot(restored);
      return { ...restored };
    },

    async listOfflineQueue(hostId: string): Promise<OfflineQueueItem[]> {
      return (queueByHost.get(hostId) ?? []).map((item) => ({ ...item }));
    },

    subscribeConnectionEvents(onEvent: (event: ConnectionHostEvent) => void): () => void {
      connectionListeners.add(onEvent);
      return () => {
        connectionListeners.delete(onEvent);
      };
    },

    async fetchEventsBefore(
      hostId: string,
      taskId: string,
      beforeSeq: number,
      limit: number,
    ): Promise<EventEnvelope[]> {
      return streamEngine.fetchEventsBefore(hostId, taskId, beforeSeq, limit);
    },

    async sendCommand(
      hostId: string,
      command: ClientCommand,
      options?: { preferOfflineMailbox?: boolean },
    ) {
      if (revokedHostIds.has(hostId)) {
        throw makeError(
          'DEVICE_REVOKED',
          '此设备授权已被宿主机吊销，连接已断开',
          'repair_host',
          '重新配对宿主机',
          hostId,
        );
      }

      const snap = snapshotsByHost.get(hostId);
      if (snap?.phase === 'incompatible_major' && command.type !== 'revoke_offline_command') {
        throw (
          snap.statusError ??
          makeError(
            'PROTOCOL_MAJOR_MISMATCH',
            `客户端 (v${snap.clientProtocolMajor}.${snap.clientProtocolMinor}) 与宿主机 (v${snap.capabilities.protocolMajor}.${snap.capabilities.protocolMinor}) 主版本不兼容`,
            'open_upgrade_guide',
            '查看升级指引',
            snap.hostAlias,
          )
        );
      }

      if (command.type === 'revoke_offline_command') {
        await delay(revokeLatencyMs);
        const list = queueByHost.get(hostId) ?? [];
        const targetId = command.target_cmd_id;
        const wasConsumed = consumedOnNextRevoke.delete(targetId);
        const nextList = list.filter((item) => item.clientCmdId !== targetId);
        const usedBytes = nextList.reduce((sum, item) => sum + item.byteLen, 0);
        queueByHost.set(hostId, nextList);

        if (snap) {
          const updatedSnap: HostConnectionSnapshot = {
            ...snap,
            offlineQueuedCount: nextList.length,
            offlineUsedBytes: usedBytes,
            lastEventSeq: wasConsumed ? snap.lastEventSeq + 1 : snap.lastEventSeq,
            statusError:
              snap.statusError?.code === 'MAILBOX_QUOTA_EXCEEDED' && usedBytes < MAILBOX_QUOTA_BYTES
                ? null
                : snap.statusError,
          };
          putSnapshot(updatedSnap);
        }
        emitConnectionEvent({
          type: 'queue_updated',
          hostId,
          items: nextList.map((i) => ({ ...i })),
        });

        if (wasConsumed) {
          emitConnectionEvent({
            type: 'offline_command_consumed',
            hostId,
            clientCmdId: targetId,
            message: '宿主机已上线接收执行',
          });
          throw makeError(
            'OFFLINE_CMD_ALREADY_CONSUMED',
            '宿主机已上线接收执行该指令，无需撤回',
            'sync_latest_events',
            '同步最新状态',
            snap?.hostAlias ?? hostId,
          );
        }

        return {
          clientCmdId: `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`,
          queuedOffline: false,
        };
      }

      if (command.type === 'revoke_authorized_client') {
        const list = clientsByHost.get(hostId) ?? [];
        const target = list.find((c) => c.clientPubkeyHex === command.client_pubkey_hex);
        if (!target) {
          throw makeError(
            'INTERNAL_ERROR',
            '目标授权设备不存在或已被吊销',
            'retry_operation',
            '重试操作',
            hostId,
          );
        }
        if (target.isCurrentDevice) {
          throw makeError(
            'INTERNAL_ERROR',
            '当前设备无法吊销自身，请使用其他已授权设备或宿主机终端吊销',
            'retry_operation',
            '我知道了',
            hostId,
          );
        }
        const nextList = list.filter((c) => c.clientPubkeyHex !== command.client_pubkey_hex);
        clientsByHost.set(hostId, nextList);
        hosts = hosts.map((h) =>
          h.hostId === hostId ? { ...h, authorizedDeviceCount: nextList.length } : h,
        );
        return {
          clientCmdId: `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`,
          queuedOffline: false,
        };
      }

      const streamHandled = await streamEngine.handleStreamCommand(hostId, command, options);
      if (streamHandled !== null) {
        return streamHandled;
      }

      return {
        clientCmdId: nextCmdId(),
        queuedOffline: snap?.routeTier === 'offline',
      };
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
      // Mirror real HostTransport::subscribe_events replay for events emitted prior to component mount
      if (hostId === '*') {
        for (const buffered of bufferedEventsByHost.values()) {
          if (buffered.length > 0) onBatch(buffered);
        }
      } else {
        const buffered = bufferedEventsByHost.get(hostId);
        if (buffered && buffered.length > 0) {
          onBatch(buffered);
        }
      }
      return () => {
        const set = eventSubscribers.get(hostId);
        if (!set) return;
        set.delete(onBatch);
        if (set.size === 0) {
          eventSubscribers.delete(hostId);
        }
      };
    },

    async searchWorkspaceFiles(): Promise<WorkspaceFileMatch[]> {
      return [];
    },

    async listSlashCommands(): Promise<SlashCommandItem[]> {
      return [];
    },

    async uploadAsset(): Promise<{ blake3Hex: string; relPath: string }> {
      return { blake3Hex: '00'.repeat(32), relPath: '' };
    },

    async getDiffViewport(
      _hostId: string,
      _taskId: string,
      relPath: string,
      startLine: number,
    ): Promise<DiffViewport> {
      return { relPath, startLine, totalLines: 0, lines: [] };
    },

    async resolveAssetUrl(): Promise<string> {
      return '';
    },

    async searchGlobal(): Promise<{ hits: SearchHit[]; offlinePartial: boolean }> {
      return { hits: [], offlinePartial: false };
    },

    async openInExternalIde(): Promise<void> {},

    async previewWorktreeGc(): Promise<WorktreeGcCandidate[]> {
      return [];
    },

    async openPty() {
      return {
        write() {},
        resize() {},
        close() {},
      };
    },
  };

  const controller: PairingFixtureController = {
    confirmHostSas() {
      if (!pendingPairing) return;
      const snap = pendingPairing;
      pendingPairing = null;
      if (snap.slotKey) {
        consumedSlotIds.add(snap.slotKey);
      }
      wrongCodeStrikes = 0;
      revokedHostIds.delete(snap.hostId);

      const clients = defaultClientsFor(snap.deviceAlias, snap.clientForm);
      clientsByHost.set(snap.hostId, clients);

      const hostSummary: HostSummary = {
        hostId: snap.hostId,
        alias: snap.hostAlias,
        osKind: 'macos',
        online: true,
        rttMs: 0,
        routeTier: 'tier0_ipc',
        lastEventSeq: 48,
        authorizedDeviceCount: clients.length,
      };
      hosts = [hostSummary, ...hosts.filter((h) => h.hostId !== snap.hostId)];
      const connSnap = makeHealthySnapshot(snap.hostId, snap.hostAlias, 'tier0_ipc', 100);
      snapshotsByHost.set(snap.hostId, connSnap);
      queueByHost.set(snap.hostId, []);

      emitPairingEvent({
        type: 'sas_confirmed',
        host: hostSummary,
        authorizedClients: [...clients],
      });
      emitConnectionEvent({ type: 'snapshot_updated', snapshot: connSnap });
    },

    rejectHostSas() {
      if (!pendingPairing) return;
      pendingPairing = null;
      emitPairingEvent({ type: 'sas_rejected' });
    },

    revokeCurrentDevice(hostId?: string) {
      const target = hostId ? hosts.find((h) => h.hostId === hostId) : hosts[0];
      const resolvedHostId = target?.hostId ?? DEFAULT_HOST_ID;
      const resolvedAlias = target?.alias ?? DEFAULT_HOST_ALIAS;
      revokedHostIds.add(resolvedHostId);
      slotBurned = false;
      wrongCodeStrikes = 0;
      hosts = hosts.filter((h) => h.hostId !== resolvedHostId);
      clientsByHost.delete(resolvedHostId);
      snapshotsByHost.delete(resolvedHostId);
      queueByHost.delete(resolvedHostId);
      emitPairingEvent({
        type: 'device_revoked',
        revokedNotice: {
          hostId: resolvedHostId,
          hostAlias: resolvedAlias,
          reasonCode: 'DEVICE_REVOKED',
        },
      });
    },

    async probeCommandAfterRevoke(hostId?: string): Promise<AppError['code'] | 'OK'> {
      try {
        await bridge.sendCommand(hostId ?? DEFAULT_HOST_ID, { type: 'run_host_doctor' });
        return 'OK';
      } catch (err) {
        if (typeof err === 'object' && err !== null && 'code' in err) {
          return (err as AppError).code;
        }
        return 'INTERNAL_ERROR';
      }
    },

    seedPairedState() {
      const form = detectInitialForm();
      const clients = defaultClientsFor(
        form === 'mobile_pwa' ? 'iPhone 16 Pro · 主屏幕 PWA' : 'Mac Studio · 主力桌面端',
        form,
      );
      clientsByHost.set(DEFAULT_HOST_ID, clients);
      const hostSummary: HostSummary = {
        hostId: DEFAULT_HOST_ID,
        alias: DEFAULT_HOST_ALIAS,
        osKind: 'macos',
        online: true,
        rttMs: 0,
        routeTier: 'tier0_ipc',
        lastEventSeq: 48,
        authorizedDeviceCount: clients.length,
      };
      hosts = [hostSummary];
      const connSnap = makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'tier0_ipc', 100);
      snapshotsByHost.set(DEFAULT_HOST_ID, connSnap);
      queueByHost.set(DEFAULT_HOST_ID, []);
      revokedHostIds.clear();
      consumedSlotIds.clear();
      consumedOnNextRevoke.clear();
      slotBurned = false;
      wrongCodeStrikes = 0;
      pendingPairing = null;
      emitPairingEvent({
        type: 'sas_confirmed',
        host: hostSummary,
        authorizedClients: [...clients],
      });
      emitConnectionEvent({ type: 'snapshot_updated', snapshot: connSnap });
    },

    reset() {
      hosts = [];
      clientsByHost.clear();
      snapshotsByHost.clear();
      queueByHost.clear();
      consumedSlotIds.clear();
      consumedOnNextRevoke.clear();
      revokedHostIds.clear();
      bufferedEventsByHost.clear();
      streamEngine.reset();
      pendingPairing = null;
      wrongCodeStrikes = 0;
      slotBurned = false;
      handshakeLatencyMs = 180;
      slowDelayMs = 5_600;
      reconnectLatencyMs = 40;
      revokeLatencyMs = 40;
    },

    setLatencyMs(ms: number) {
      handshakeLatencyMs = Math.max(0, ms);
    },

    setSlowDelayMs(ms: number) {
      slowDelayMs = Math.max(0, ms);
    },

    setReconnectLatencyMs(ms: number) {
      reconnectLatencyMs = Math.max(0, ms);
    },

    setRevokeLatencyMs(ms: number) {
      revokeLatencyMs = Math.max(0, ms);
    },

    runScenarioTierSwitchAndOfflineVps(step: S05TierScenarioStep) {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS);

      if (step === 'tier0') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'reconnecting') {
        putSnapshot({
          ...base,
          phase: 'reconnecting',
          routeTier: 'tier2_p2p_quic',
          rttUs: null,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'tier2_p2p') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier2_p2p_quic',
          rttUs: 18_000,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'tier3_wss') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier3_relay_wss',
          rttUs: 46_000,
          relayReachable: true,
          statusError: null,
        });
      } else if (step === 'vps_stopped_on_tier0') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          relayReachable: false,
          statusError: null,
        });
      }
    },

    runScenarioMailboxQueueAndFull(step: S05MailboxScenarioStep) {
      ensureHostPresent(WIN11_HOST_ID, WIN11_HOST_ALIAS, 'windows');
      const now = Date.now();
      const base =
        snapshotsByHost.get(WIN11_HOST_ID) ??
        makeHealthySnapshot(WIN11_HOST_ID, WIN11_HOST_ALIAS, 'offline', null);

      if (step === 'offline_2_items') {
        const items: OfflineQueueItem[] = [
          {
            clientCmdId: '01950000-0000-7000-8000-000000000501',
            hostId: WIN11_HOST_ID,
            summaryLabel: '批准构建命令：cargo test -p cc-transport',
            byteLen: 210_000,
            createdAtMs: now - 120_000,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: 'task-win11-01',
          },
          {
            clientCmdId: '01950000-0000-7000-8000-000000000502',
            hostId: WIN11_HOST_ID,
            summaryLabel: '追加任务指令：补齐四级路由超时单测并检查 Clippy',
            byteLen: 209_430,
            createdAtMs: now - 45_000,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: 'task-win11-01',
          },
        ];
        queueByHost.set(WIN11_HOST_ID, items);
        consumedOnNextRevoke.clear();
        const usedBytes = items.reduce((s, i) => s + i.byteLen, 0);
        putSnapshot({
          ...base,
          hostAlias: WIN11_HOST_ALIAS,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          relayReachable: true,
          offlineQueuedCount: items.length,
          offlineUsedBytes: usedBytes,
          offlineQuotaBytes: MAILBOX_QUOTA_BYTES,
          statusError: null,
        });
        emitConnectionEvent({
          type: 'queue_updated',
          hostId: WIN11_HOST_ID,
          items: items.map((i) => ({ ...i })),
        });
      } else if (step === 'mark_next_revoke_consumed') {
        const list = queueByHost.get(WIN11_HOST_ID) ?? [];
        for (const item of list) {
          consumedOnNextRevoke.add(item.clientCmdId);
        }
      } else if (step === 'quota_full_8mib') {
        const items: OfflineQueueItem[] = [
          {
            clientCmdId: '01950000-0000-7000-8000-000000000509',
            hostId: WIN11_HOST_ID,
            summaryLabel: '大附件指令包（待主机上线拉取）',
            byteLen: MAILBOX_QUOTA_BYTES,
            createdAtMs: now - 30_000,
            expiresAtMs: now + MAILBOX_TTL_MS,
            taskId: 'task-win11-01',
          },
        ];
        queueByHost.set(WIN11_HOST_ID, items);
        putSnapshot({
          ...base,
          hostAlias: WIN11_HOST_ALIAS,
          phase: 'offline',
          routeTier: 'offline',
          rttUs: null,
          relayReachable: true,
          offlineQueuedCount: items.length,
          offlineUsedBytes: MAILBOX_QUOTA_BYTES,
          offlineQuotaBytes: MAILBOX_QUOTA_BYTES,
          statusError: makeError(
            'MAILBOX_QUOTA_EXCEEDED',
            '离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线',
            'manage_offline_queue',
            '管理离线队列',
            WIN11_HOST_ALIAS,
          ),
        });
        emitConnectionEvent({
          type: 'queue_updated',
          hostId: WIN11_HOST_ID,
          items: items.map((i) => ({ ...i })),
        });
      }
    },

    runScenarioOfflineSkippedAndSkew(step: S05SkewScenarioStep) {
      ensureHostPresent(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS, 'macos');
      const base =
        snapshotsByHost.get(DEFAULT_HOST_ID) ??
        makeHealthySnapshot(DEFAULT_HOST_ID, DEFAULT_HOST_ALIAS);

      if (step === 'skipped_with_draft') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier2_p2p_quic',
          rttUs: 18_000,
          lastEventSeq: base.lastEventSeq + 3,
          statusError: null,
        });
        emitConnectionEvent({
          type: 'offline_command_skipped',
          notice: {
            hostId: DEFAULT_HOST_ID,
            hostAlias: DEFAULT_HOST_ALIAS,
            clientCmdId: '01950000-0000-7000-8000-000000000599',
            reason: 'turn_seq_stale',
            restoredDraft: '请重构 cc-transport 四级路由重连状态机并验证 20 次切网追平',
            tsMs: Date.now(),
          },
        });
      } else if (step === 'major_mismatch') {
        putSnapshot({
          ...base,
          phase: 'incompatible_major',
          routeTier: 'offline',
          rttUs: null,
          clientProtocolMajor: 2,
          clientProtocolMinor: 1,
          capabilities: {
            protocolMajor: 1,
            protocolMinor: 0,
            supportsTurnRollback: false,
            supportsRemoteClone: false,
            supportsRmcpTeam: false,
            supportsStr0mLan: false,
          },
          statusError: makeError(
            'PROTOCOL_MAJOR_MISMATCH',
            '客户端 (v2.1) 与宿主机 (v1.0) 主版本不兼容',
            'open_upgrade_guide',
            '查看升级指引',
            DEFAULT_HOST_ALIAS,
          ),
        });
      } else if (step === 'minor_skew') {
        putSnapshot({
          ...base,
          phase: 'ready',
          routeTier: 'tier0_ipc',
          rttUs: 100,
          clientProtocolMajor: 2,
          clientProtocolMinor: 1,
          capabilities: {
            protocolMajor: 2,
            protocolMinor: 0,
            supportsTurnRollback: false,
            supportsRemoteClone: true,
            supportsRmcpTeam: true,
            supportsStr0mLan: false,
          },
          statusError: null,
        });
      }
    },
  };

  const streamController: StreamFixtureController = streamEngine.createController();

  if (typeof window !== 'undefined') {
    const win = window as unknown as {
      __CC_PAIRING_FIXTURE__?: PairingFixtureController;
      __CC_STREAM_FIXTURE__?: StreamFixtureController;
    };
    win.__CC_PAIRING_FIXTURE__ = controller;
    win.__CC_STREAM_FIXTURE__ = streamController;
  }

  return bridge;
}
