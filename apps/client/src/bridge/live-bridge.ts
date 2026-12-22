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

/**
 * Production ClientBridge baseline for M0 S-04 (`CS-08` Seam).
 * Full Tier-0..3 live transport and Tauri/WASM daemon channels connect in `S-05`.
 */
export function createLiveClientBridge(): ClientBridge {
  const mode = detectClientMode();
  const pairingListeners = new Set<(event: PairingHostEvent) => void>();

  return {
    mode,
    async listHosts(): Promise<HostSummary[]> {
      return [];
    },
    async getHostDoctor(hostId: string): Promise<HostDoctorReport> {
      return { hostId, serviceActive: false, toolsJson: '[]', checkedAtMs: Date.now() };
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
    async getTaskDetail(hostId: string, _taskId: string): Promise<TaskDetail> {
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
        'retry_pairing_connect',
        '重试连接',
        hostId,
      );
    },
    async startPairingHandshake(
      codeOrUri: string,
      _deviceAlias: string,
      _clientForm: ClientForm,
    ): Promise<PairingChallenge> {
      const check = validatePairingCodeOrUri(codeOrUri);
      const hostLabel = check.parsed?.hostAlias ?? check.parsed?.hostId ?? '目标宿主机';
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
        'retry_pairing_connect',
        '重试连接',
        hostLabel,
      );
    },
    async abortPairingHandshake(): Promise<void> {
      // No-op when no active transport handshake is open
    },
    async listAuthorizedClients(): Promise<AuthorizedClientSummary[]> {
      return [];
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
    async sendCommand(hostId: string, _command: ClientCommand) {
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
        'retry_pairing_connect',
        '重试连接',
        hostId,
      );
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
      throw makeAppError(
        'PAIRING_HOST_UNREACHABLE',
        '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
        'retry_pairing_connect',
        '重试连接',
      );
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
      return { hits: [], offlinePartial: true };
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
}
