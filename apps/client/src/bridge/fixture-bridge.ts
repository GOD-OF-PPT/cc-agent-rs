import { validatePairingCodeOrUri } from '../features/pairing/pairingValidation';
import type {
  AppError,
  AuthorizedClientSummary,
  ClientCommand,
  ClientForm,
  DiffViewport,
  EffectiveSettings,
  EventEnvelope,
  HostDoctorReport,
  HostSummary,
  PairingChallenge,
  SearchHit,
  SlashCommandItem,
  TaskDetail,
  WorkspaceFileMatch,
  WorktreeGcCandidate,
} from './generated';
import type { ClientBridge, PairingHostEvent } from './types';

export interface PairingFixtureController {
  confirmHostSas(): void;
  rejectHostSas(): void;
  revokeCurrentDevice(hostId?: string): void;
  probeCommandAfterRevoke(hostId?: string): Promise<AppError['code'] | 'OK'>;
  seedPairedState(): void;
  reset(): void;
  setLatencyMs(ms: number): void;
  setSlowDelayMs(ms: number): void;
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

/**
 * Deterministic `PlaywrightFixtureBridge` for `S-04` (`CS-11`).
 * Tree-shaken to 0 bytes in production builds (`!import.meta.env.DEV && VITE_CC_LAB !== '1'`).
 */
export function createFixtureBridge(): ClientBridge {
  let hosts: HostSummary[] = [];
  const clientsByHost = new Map<string, AuthorizedClientSummary[]>();
  const pairingListeners = new Set<(event: PairingHostEvent) => void>();
  const consumedSlotIds = new Set<string>();
  const revokedHostIds = new Set<string>();

  let pendingPairing: PendingPairingState | null = null;
  let wrongCodeStrikes = 0;
  let slotBurned = false;
  let handshakeLatencyMs = 180;
  let slowDelayMs = 5_600;
  let cmdCounter = 1;

  const emitPairingEvent = (event: PairingHostEvent) => {
    for (const listener of pairingListeners) {
      listener(event);
    }
  };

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
        relayUrl: null,
      };
    },

    async getTaskDetail(hostId: string, taskId: string): Promise<TaskDetail> {
      throw makeError(
        'INTERNAL_ERROR',
        `Task ${taskId} not available in S-04`,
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

    async fetchEventsBefore(): Promise<EventEnvelope[]> {
      return [];
    },

    async sendCommand(hostId: string, command: ClientCommand) {
      if (revokedHostIds.has(hostId)) {
        throw makeError(
          'DEVICE_REVOKED',
          '此设备授权已被宿主机吊销，连接已断开',
          'repair_host',
          '重新配对宿主机',
          hostId,
        );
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
      return {
        clientCmdId: `01950000-0000-7000-8000-${String(cmdCounter++).padStart(12, '0')}`,
        queuedOffline: false,
      };
    },

    subscribeEvents(): () => void {
      return () => {};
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
        rttMs: 4,
        routeTier: 'tier1_lan',
        lastEventSeq: 12,
        authorizedDeviceCount: clients.length,
      };
      hosts = [hostSummary, ...hosts.filter((h) => h.hostId !== snap.hostId)];

      emitPairingEvent({
        type: 'sas_confirmed',
        host: hostSummary,
        authorizedClients: [...clients],
      });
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
      // Fresh cc-daemon pair flow is permitted after remote revocation
      slotBurned = false;
      wrongCodeStrikes = 0;
      hosts = hosts.filter((h) => h.hostId !== resolvedHostId);
      clientsByHost.delete(resolvedHostId);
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
        rttMs: 4,
        routeTier: 'tier1_lan',
        lastEventSeq: 12,
        authorizedDeviceCount: clients.length,
      };
      hosts = [hostSummary];
      revokedHostIds.clear();
      consumedSlotIds.clear();
      slotBurned = false;
      wrongCodeStrikes = 0;
      pendingPairing = null;
      emitPairingEvent({
        type: 'sas_confirmed',
        host: hostSummary,
        authorizedClients: [...clients],
      });
    },

    reset() {
      hosts = [];
      clientsByHost.clear();
      consumedSlotIds.clear();
      revokedHostIds.clear();
      pendingPairing = null;
      wrongCodeStrikes = 0;
      slotBurned = false;
      handshakeLatencyMs = 180;
      slowDelayMs = 5_600;
    },

    setLatencyMs(ms: number) {
      handshakeLatencyMs = Math.max(0, ms);
    },

    setSlowDelayMs(ms: number) {
      slowDelayMs = Math.max(0, ms);
    },
  };

  if (typeof window !== 'undefined') {
    (window as unknown as { __CC_PAIRING_FIXTURE__?: PairingFixtureController }).__CC_PAIRING_FIXTURE__ =
      controller;
  }

  return bridge;
}
