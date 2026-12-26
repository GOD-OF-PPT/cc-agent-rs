import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { App } from '../../App';
import type { ConnectionHostEvent, PairingHostEvent } from '../generated';
import {
  createLiveClientBridge,
  type PwaWasmCryptoRuntime,
  type StoredLiveHostRecord,
} from '../live-bridge';
import {
  ensurePwaWasmRuntime,
  resetPwaWasmBootstrapForTests,
  type RawWasmBindgenModule,
} from '../wasm-bootstrap';

class MockWebSocket {
  static instances: MockWebSocket[] = [];
  binaryType = 'blob';
  url: string;
  sent: Uint8Array[] = [];
  closed = false;
  onopen: (() => void) | null = null;
  onmessage: ((evt: { data: unknown }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: (() => void) | null = null;

  constructor(url: string) {
    this.url = url;
    MockWebSocket.instances.push(this);
  }

  send(data: Uint8Array | ArrayBuffer): void {
    this.sent.push(data instanceof Uint8Array ? data : new Uint8Array(data));
  }

  close(): void {
    this.closed = true;
  }

  emitOpen(): void {
    this.onopen?.();
  }

  emitBinary(bytes: Uint8Array): void {
    this.onmessage?.({ data: bytes.buffer });
  }
}

interface TestBootstrapWindow extends Window {
  __CC_FORCE_PWA_WASM_BOOTSTRAP__?: boolean;
  __CC_WASM_MODULE_LOADER__?: () => Promise<RawWasmBindgenModule>;
  __CC_WASM_RUNTIME__?: PwaWasmCryptoRuntime;
}

function makeFakeRawWasmModule(protocolMajor = 2): RawWasmBindgenModule {
  return {
    default: async () => undefined,
    protocol_major: () => protocolMajor,
    sas_tag: () => 'cc-agent-rs-sas-v2',
    generate_device_identity_json: () =>
      JSON.stringify({
        ed25519SeedHex: '11'.repeat(32),
        x25519SeedHex: '22'.repeat(32),
        ed25519PubkeyHex: '33'.repeat(32),
        x25519PubkeyHex: '44'.repeat(32),
      }),
    x25519_ecdh_shared_secret: () => '55'.repeat(32),
    derive_sas_code: () => '482917',
    WasmSessionCipher: class FakeCipher {
      decode_relay_packet_and_open_event() {
        return JSON.stringify({ kind: 'ignored' });
      }
    },
    encode_relay_subscribe_client: () => new Uint8Array([0x01]),
    encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
    decode_relay_revoke_ack_json: () => '{}',
    encode_relay_wss_handshake_packet: () => new Uint8Array([0x03]),
    encode_relay_wss_command_packet: () => new Uint8Array([0x04]),
    decode_relay_wss_rpc_reply_json: () => JSON.stringify({ kind: 'ignored' }),
    encode_relay_mailbox_enqueue_packet: () => new Uint8Array([0x05]),
  };
}

afterEach(() => {
  cleanup();
  MockWebSocket.instances = [];
  localStorage.clear();
  resetPwaWasmBootstrapForTests();
  const win = window as unknown as TestBootstrapWindow;
  delete win.__CC_FORCE_PWA_WASM_BOOTSTRAP__;
  delete win.__CC_WASM_MODULE_LOADER__;
  delete win.__CC_WASM_RUNTIME__;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('S-36 PWA cc-client-wasm bootstrap, error recovery & live Relay WSS pairing/commands', () => {
  it('deduplicates concurrent StrictMode ensurePwaWasmRuntime calls and validates protocol_major === 2', async () => {
    const loader = vi.fn(async () => makeFakeRawWasmModule(2));

    const [rt1, rt2] = await Promise.all([
      ensurePwaWasmRuntime({ loader, skipServiceWorker: true }),
      ensurePwaWasmRuntime({ loader, skipServiceWorker: true }),
    ]);

    expect(loader).toHaveBeenCalledTimes(1);
    expect(rt1).toBe(rt2);
    expect(rt1.protocol_major?.()).toBe(2);
    const win = window as unknown as TestBootstrapWindow;
    expect(win.__CC_WASM_RUNTIME__).toBe(rt1);

    // Protocol major mismatch rejects with structured WASM_RUNTIME_UNAVAILABLE error
    const badLoader = vi.fn(async () => makeFakeRawWasmModule(99));
    await expect(
      ensurePwaWasmRuntime({ forceReload: true, loader: badLoader, skipServiceWorker: true }),
    ).rejects.toMatchObject({
      code: 'WASM_RUNTIME_UNAVAILABLE',
      recovery: { kind: 'reload_wasm_runtime', label: '重新加载运行时' },
    });
  });

  it('renders WASM_RUNTIME_UNAVAILABLE ErrorBanner on bootstrap failure and recovers on [重新加载运行时]', async () => {
    const win = window as unknown as TestBootstrapWindow;
    win.__CC_FORCE_PWA_WASM_BOOTSTRAP__ = true;

    let attempts = 0;
    win.__CC_WASM_MODULE_LOADER__ = async () => {
      attempts += 1;
      if (attempts === 1) {
        throw new Error('simulated corrupt wasm binary');
      }
      return makeFakeRawWasmModule(2);
    };

    render(<App />);

    const banner = await screen.findByTestId('wasm-runtime-error-banner');
    expect(banner.getAttribute('data-error-code')).toBe('WASM_RUNTIME_UNAVAILABLE');
    expect(banner.textContent).toContain(
      '浏览器加密运行时加载失败，请刷新页面或检查静态资源完整性',
    );

    const reloadBtn = screen.getByRole('button', { name: '重新加载运行时' });
    await act(async () => {
      fireEvent.click(reloadBtn);
    });

    await waitFor(() => {
      expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    });
    expect(attempts).toBe(2);
    expect(win.__CC_WASM_RUNTIME__?.protocol_major?.()).toBe(2);
  });

  it('completes mobile_pwa startPairingHandshake via /ws/e2ee without polluting localStorage on failure', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);

    const hostEd = 'aa'.repeat(32);
    const hostX = 'bb'.repeat(32);
    const relayUrl = 'ws://127.0.0.1:18443/ws/e2ee';
    const pairUri = `cc-agent://pair?v=2&host_id=host-s36&alias=Mac-S36&ek=${hostEd}&xk=${hostX}&slot=slot-01&token=4K9M7P2X&relay=${encodeURIComponent(relayUrl)}&exp=${Date.now() + 300_000}`;

    let mode: 'expired' | 'happy' = 'expired';
    let lastCommandReqId = 0;
    let lastHandshakeReqId = 0;

    const wasm: PwaWasmCryptoRuntime = {
      protocol_major: () => 2,
      generate_device_identity_json: () =>
        JSON.stringify({
          ed25519SeedHex: '11'.repeat(32),
          x25519SeedHex: '22'.repeat(32),
          ed25519PubkeyHex: '33'.repeat(32),
          x25519PubkeyHex: '44'.repeat(32),
        }),
      x25519_ecdh_shared_secret: () => '55'.repeat(32),
      derive_sas_code: () => '482917',
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: (bytes: Uint8Array) => {
          if (bytes[0] === 0xa1) {
            return JSON.stringify({
              kind: 'subscribe_client_ack',
              hostOnline: true,
              replayedFrames: 0,
            });
          }
          return JSON.stringify({ kind: 'ignored' });
        },
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => '{}',
      encode_relay_wss_command_packet: (_hx, _ted, _ed, _x, reqId) => {
        lastCommandReqId = reqId;
        return new Uint8Array([0x10]);
      },
      encode_relay_wss_handshake_packet: (_hx, _ted, _ed, _x, reqId) => {
        lastHandshakeReqId = reqId;
        return new Uint8Array([0x20]);
      },
      decode_relay_wss_rpc_reply_json: (_seed, bytes) => {
        if (bytes[0] === 0xa1) {
          return JSON.stringify({
            kind: 'subscribe_client_ack',
            hostOnline: true,
            replayedFrames: 0,
          });
        }
        if (bytes[0] === 0xb1) {
          return JSON.stringify({
            kind: 'rpc_err',
            reqId: lastCommandReqId,
            error: {
              code: 'PAIRING_TOKEN_EXPIRED',
              hostId: 'Mac-S36',
              harness: null,
              summary: '配对码已失效',
              recovery: { kind: 'reenter_pairing_code', label: '重新输入配对码' },
            },
          });
        }
        if (bytes[0] === 0xb2) {
          return JSON.stringify({
            kind: 'rpc_ack',
            reqId: lastCommandReqId,
            ack: {
              clientCmdId: '01950000-0000-7000-8000-000000000101',
              queuedOffline: false,
              resultSeq: 1,
              alreadyConsumed: false,
            },
          });
        }
        if (bytes[0] === 0xc2) {
          return JSON.stringify({
            kind: 'handshake_welcome',
            reqId: lastHandshakeReqId,
            hostId: 'host-s36',
            hostAlias: 'Mac-S36',
            capabilities: {
              protocolMajor: 2,
              protocolMinor: 0,
              supportsTurnRollback: true,
              supportsRemoteClone: true,
              supportsRmcpTeam: true,
              supportsStr0mLan: true,
            },
            relaySessionKeyHex: 'ee'.repeat(32),
            error: null,
          });
        }
        return JSON.stringify({ kind: 'ignored' });
      },
    };

    const bridge = createLiveClientBridge(wasm);

    // 1. Expired pairing token fails cleanly and does NOT pollute stored hosts
    const expiredPromise = bridge.startPairingHandshake(pairUri, 'iPhone PWA', 'mobile_pwa');
    const wsExpired = MockWebSocket.instances[0]!;
    wsExpired.emitOpen();
    wsExpired.emitBinary(new Uint8Array([0xa1]));
    await new Promise((r) => setTimeout(r, 0));
    wsExpired.emitBinary(new Uint8Array([0xb1]));
    await expect(expiredPromise).rejects.toMatchObject({ code: 'PAIRING_TOKEN_EXPIRED' });
    expect(await bridge.listHosts()).toEqual([]);

    // 2. Happy path pairs, negotiates rotated sessionKeyHex, persists record, and emits sas_confirmed
    mode = 'happy';
    expect(mode).toBe('happy');
    const pairingEvents: PairingHostEvent[] = [];
    bridge.subscribePairingEvents((ev) => pairingEvents.push(ev));

    const happyPromise = bridge.startPairingHandshake(pairUri, 'iPhone PWA', 'mobile_pwa');
    const wsPair = MockWebSocket.instances[1]!;
    wsPair.emitOpen();
    wsPair.emitBinary(new Uint8Array([0xa1]));
    await new Promise((r) => setTimeout(r, 0));
    wsPair.emitBinary(new Uint8Array([0xb2]));
    await new Promise((r) => setTimeout(r, 0));

    // Handshake RPC socket opens immediately after CompletePairingHandshake ACK
    const wsHs = MockWebSocket.instances[2]!;
    wsHs.emitOpen();
    wsHs.emitBinary(new Uint8Array([0xa1]));
    await new Promise((r) => setTimeout(r, 0));
    wsHs.emitBinary(new Uint8Array([0xc2]));

    const challenge = await happyPromise;
    expect(challenge.sasCode).toBe('482917');
    expect(challenge.hostX25519PubHex).toBe(hostX);
    expect(await bridge.listHosts()).toHaveLength(1);

    const storedRaw = JSON.parse(
      localStorage.getItem('cc-agent-live-hosts-v2') ?? '[]',
    ) as StoredLiveHostRecord[];
    expect(storedRaw[0]?.hostX25519PubHex).toBe(hostX);
    expect(storedRaw[0]?.sessionKeyHex).toBe('ee'.repeat(32));

    await waitFor(() => {
      expect(pairingEvents.some((e) => e.type === 'sas_confirmed')).toBe(true);
    });
  });

  it('sends online Relay WSS RPC command and handles offline MailboxEnqueue ACK & rejection', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);

    const rec: StoredLiveHostRecord = {
      summary: {
        hostId: 'host-s36-cmd',
        alias: 'Mac-S36-Cmd',
        osKind: 'macos',
        online: true,
        rttMs: 4,
        routeTier: 'tier3_relay_wss',
        lastEventSeq: 5,
        authorizedDeviceCount: 1,
      },
      relayWsUrl: 'ws://127.0.0.1:18443/ws/e2ee',
      hostEd25519PubHex: 'aa'.repeat(32),
      hostX25519PubHex: 'bb'.repeat(32),
      sessionKeyHex: 'cc'.repeat(32),
      clientEd25519SeedHex: '11'.repeat(32),
      clientX25519SeedHex: '22'.repeat(32),
      lastEventSeq: 5,
    };
    localStorage.setItem('cc-agent-live-hosts-v2', JSON.stringify([rec]));

    let lastRpcReqId = 0;
    const encodeCmdSpy = vi.fn((_hx, _ted, _ed, _x, reqId: number) => {
      lastRpcReqId = reqId;
      return new Uint8Array([0x31]);
    });
    const encodeEnqueueSpy = vi.fn(() => new Uint8Array([0x41, 0x42, 0x43]));

    const wasm: PwaWasmCryptoRuntime = {
      protocol_major: () => 2,
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: (bytes: Uint8Array) => {
          if (bytes[0] === 0xa1) {
            return JSON.stringify({
              kind: 'subscribe_client_ack',
              hostOnline: true,
              replayedFrames: 0,
            });
          }
          return JSON.stringify({ kind: 'ignored' });
        },
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => '{}',
      encode_relay_wss_command_packet: encodeCmdSpy,
      encode_relay_mailbox_enqueue_packet: encodeEnqueueSpy,
      decode_relay_wss_rpc_reply_json: (_seed, bytes) => {
        if (bytes[0] === 0xa1) {
          return JSON.stringify({
            kind: 'subscribe_client_ack',
            hostOnline: true,
            replayedFrames: 0,
          });
        }
        if (bytes[0] === 0xd1) {
          return JSON.stringify({
            kind: 'rpc_ack',
            reqId: lastRpcReqId,
            ack: {
              clientCmdId: '01950000-0000-7000-8000-000000000202',
              queuedOffline: false,
              resultSeq: 6,
              alreadyConsumed: false,
            },
          });
        }
        if (bytes[0] === 0xe1) {
          return JSON.stringify({
            kind: 'mailbox_enqueue_ack',
            cmdId: '01950000-0000-7000-8000-000000000303',
            accepted: false,
            queuedCount: 0,
            usedBytes: 8 * 1024 * 1024,
            quotaBytes: 8 * 1024 * 1024,
            error: {
              code: 'MAILBOX_QUOTA_EXCEEDED',
              hostId: 'Mac-S36-Cmd',
              harness: null,
              summary: '离线密文信箱已满（8 MiB）',
              recovery: { kind: 'manage_offline_queue', label: '管理离线队列' },
            },
          });
        }
        if (bytes[0] === 0xe2) {
          return JSON.stringify({
            kind: 'mailbox_enqueue_ack',
            cmdId: '01950000-0000-7000-8000-000000000304',
            accepted: true,
            queuedCount: 1,
            usedBytes: 2048,
            quotaBytes: 8 * 1024 * 1024,
            error: null,
          });
        }
        return JSON.stringify({ kind: 'ignored' });
      },
    };

    const bridge = createLiveClientBridge(wasm);
    const connEvents: ConnectionHostEvent[] = [];
    bridge.subscribeConnectionEvents((e) => connEvents.push(e));

    // Bring stream online
    const unsub = bridge.subscribeEvents('host-s36-cmd', () => {});
    const streamWs = MockWebSocket.instances[0]!;
    streamWs.emitOpen();
    streamWs.emitBinary(new Uint8Array([0xa1]));
    await new Promise((r) => setTimeout(r, 0));

    // 1. Online command goes through Relay WSS RPC
    const onlineCmdPromise = bridge.sendCommand('host-s36-cmd', { type: 'run_host_doctor' });
    const rpcWs = MockWebSocket.instances[1]!;
    rpcWs.emitOpen();
    rpcWs.emitBinary(new Uint8Array([0xa1]));
    await new Promise((r) => setTimeout(r, 0));
    rpcWs.emitBinary(new Uint8Array([0xd1]));
    const onlineRes = await onlineCmdPromise;
    expect(encodeCmdSpy).toHaveBeenCalledTimes(1);
    expect(onlineRes).toEqual({
      clientCmdId: '01950000-0000-7000-8000-000000000202',
      queuedOffline: false,
    });

    // 2. Offline MailboxEnqueue rejected -> throws and does NOT pollute queue
    const rejectedOffline = bridge.sendCommand(
      'host-s36-cmd',
      {
        type: 'send_turn',
        task_id: 'task-1',
        prompt: 'hello offline',
        mentions: [],
        asset_hashes: [],
        expected_last_turn_seq: null,
      },
      { preferOfflineMailbox: true },
    );
    const enqueueWs1 = MockWebSocket.instances[2]!;
    enqueueWs1.emitOpen();
    enqueueWs1.emitBinary(new Uint8Array([0xe1]));
    await expect(rejectedOffline).rejects.toMatchObject({ code: 'MAILBOX_QUOTA_EXCEEDED' });
    expect(await bridge.listOfflineQueue('host-s36-cmd')).toHaveLength(0);

    // 3. Offline MailboxEnqueue accepted -> persists queue entry & updates authoritative usedBytes
    const acceptedOffline = bridge.sendCommand(
      'host-s36-cmd',
      {
        type: 'send_turn',
        task_id: 'task-1',
        prompt: 'hello offline',
        mentions: [],
        asset_hashes: [],
        expected_last_turn_seq: null,
      },
      { preferOfflineMailbox: true },
    );
    const enqueueWs2 = MockWebSocket.instances[3]!;
    enqueueWs2.emitOpen();
    enqueueWs2.emitBinary(new Uint8Array([0xe2]));
    const offlineRes = await acceptedOffline;
    expect(encodeEnqueueSpy).toHaveBeenCalledTimes(2);
    expect(offlineRes.queuedOffline).toBe(true);
    expect(await bridge.listOfflineQueue('host-s36-cmd')).toHaveLength(1);
    const snapAfterEnqueue = await bridge.getConnectionSnapshot('host-s36-cmd');
    expect(snapAfterEnqueue.offlineUsedBytes).toBe(2048);
    expect(snapAfterEnqueue.offlineQueuedCount).toBe(1);

    // 4. Authoritative queuedCount from Relay overrides local queue length when Relay has entries from another device
    const remoteCountOffline = bridge.sendCommand(
      'host-s36-cmd',
      {
        type: 'send_turn',
        task_id: 'task-1',
        prompt: 'another offline turn',
        mentions: [],
        asset_hashes: [],
        expected_last_turn_seq: null,
      },
      { preferOfflineMailbox: true },
    );
    const enqueueWs3 = MockWebSocket.instances[4]!;
    enqueueWs3.emitOpen();
    enqueueWs3.emitBinary(new Uint8Array([0xe2]));
    await remoteCountOffline;
    expect((await bridge.getConnectionSnapshot('host-s36-cmd')).offlineQueuedCount).toBe(1);

    // 5. Vault wipe during in-flight offline MailboxEnqueue MUST NOT resurrect queue or snapshot
    const wipedOffline = bridge.sendCommand(
      'host-s36-cmd',
      {
        type: 'send_turn',
        task_id: 'task-1',
        prompt: 'in-flight during reset',
        mentions: [],
        asset_hashes: [],
        expected_last_turn_seq: null,
      },
      { preferOfflineMailbox: true },
    );
    const enqueueWs4 = MockWebSocket.instances[5]!;
    enqueueWs4.emitOpen();
    await bridge.resetLocalDeviceCache?.();
    enqueueWs4.emitBinary(new Uint8Array([0xe2]));
    const wipedRes = await wipedOffline;
    expect(wipedRes.queuedOffline).toBe(false);
    expect(await bridge.listOfflineQueue('host-s36-cmd')).toHaveLength(0);

    unsub();
  });

  it('enforces 0-150ms silent / >150ms inline loading hint, sync-throw recovery, and State 7 WASM_RUNTIME_UNAVAILABLE guard', async () => {
    // 1. Synchronous throw inside loader does not poison single-flight state
    const syncThrowLoader = vi.fn(() => {
      throw new Error('sync loader crash');
    });
    await expect(
      ensurePwaWasmRuntime({ loader: syncThrowLoader, skipServiceWorker: true }),
    ).rejects.toMatchObject({ code: 'WASM_RUNTIME_UNAVAILABLE' });
    const recoveredRt = await ensurePwaWasmRuntime({
      loader: async () => makeFakeRawWasmModule(2),
      skipServiceWorker: true,
    });
    expect(recoveredRt.protocol_major?.()).toBe(2);

    // 2. App Loading phase: 0-150ms silent, >150ms renders inline hint `正在初始化端到端加密运行时…`
    resetPwaWasmBootstrapForTests();
    const win = window as unknown as TestBootstrapWindow;
    delete win.__CC_WASM_RUNTIME__;
    win.__CC_FORCE_PWA_WASM_BOOTSTRAP__ = true;
    let resolveDelayed!: (m: RawWasmBindgenModule) => void;
    win.__CC_WASM_MODULE_LOADER__ = () =>
      new Promise<RawWasmBindgenModule>((res) => {
        resolveDelayed = res;
      });

    render(<App />);
    const loadingShell = screen.getByTestId('wasm-bootstrap-loading-shell');
    expect(loadingShell.textContent?.trim()).toBe('');

    await waitFor(
      () => {
        expect(screen.getByRole('status').textContent).toContain('正在初始化端到端加密运行时…');
      },
      { timeout: 1000 },
    );
    await act(async () => {
      resolveDelayed(makeFakeRawWasmModule(2));
    });
    await waitFor(() => {
      expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    });

    // 3. State 7 Guarded: paired host with hostX25519PubHex rejects with WASM_RUNTIME_UNAVAILABLE when WASM missing
    delete win.__CC_WASM_RUNTIME__;
    const pairedRec: StoredLiveHostRecord = {
      summary: {
        hostId: 'host-s36-guarded',
        alias: 'Mac-Guarded',
        osKind: 'macos',
        online: false,
        rttMs: null,
        routeTier: 'offline',
        lastEventSeq: 1,
        authorizedDeviceCount: 1,
      },
      relayWsUrl: 'ws://127.0.0.1:18443/ws/e2ee',
      hostEd25519PubHex: 'aa'.repeat(32),
      hostX25519PubHex: 'bb'.repeat(32),
      sessionKeyHex: 'cc'.repeat(32),
      clientEd25519SeedHex: '11'.repeat(32),
      clientX25519SeedHex: '22'.repeat(32),
      lastEventSeq: 1,
    };
    localStorage.setItem('cc-agent-live-hosts-v2', JSON.stringify([pairedRec]));
    const bridgeNoWasm = createLiveClientBridge();
    await expect(
      bridgeNoWasm.sendCommand(
        'host-s36-guarded',
        {
          type: 'send_turn',
          task_id: 'task-1',
          prompt: 'should guard',
          mentions: [],
          asset_hashes: [],
          expected_last_turn_seq: null,
        },
        { preferOfflineMailbox: true },
      ),
    ).rejects.toMatchObject({
      code: 'WASM_RUNTIME_UNAVAILABLE',
      summary: '加密运行时未就绪，暂不可建立端到端连接',
    });
    expect(await bridgeNoWasm.listOfflineQueue('host-s36-guarded')).toHaveLength(0);

    // 4. State 7 Guarded: host record missing hostX25519PubHex rejects with WASM_RUNTIME_UNAVAILABLE both offline & online
    vi.stubGlobal('WebSocket', MockWebSocket);
    const missingKeyRec: StoredLiveHostRecord = {
      ...pairedRec,
      summary: { ...pairedRec.summary, hostId: 'host-missing-x25519', alias: 'Mac-NoX25519' },
      hostX25519PubHex: null,
    };
    localStorage.setItem('cc-agent-live-hosts-v2', JSON.stringify([missingKeyRec]));
    const fullWasm: PwaWasmCryptoRuntime = {
      protocol_major: () => 2,
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: (bytes: Uint8Array) =>
          bytes[0] === 0xa1
            ? JSON.stringify({ kind: 'subscribe_client_ack', hostOnline: true, replayedFrames: 0 })
            : JSON.stringify({ kind: 'ignored' }),
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => '{}',
      encode_relay_wss_command_packet: () => new Uint8Array([0x03]),
      encode_relay_mailbox_enqueue_packet: () => new Uint8Array([0x04]),
      decode_relay_wss_rpc_reply_json: () => JSON.stringify({ kind: 'ignored' }),
    };
    const bridgeMissingKey = createLiveClientBridge(fullWasm);
    await expect(
      bridgeMissingKey.sendCommand(
        'host-missing-x25519',
        {
          type: 'send_turn',
          task_id: 'task-1',
          prompt: 'offline missing x25519',
          mentions: [],
          asset_hashes: [],
          expected_last_turn_seq: null,
        },
        { preferOfflineMailbox: true },
      ),
    ).rejects.toMatchObject({
      code: 'WASM_RUNTIME_UNAVAILABLE',
      summary: '加密运行时未就绪，暂不可建立端到端连接',
    });
    expect(await bridgeMissingKey.listOfflineQueue('host-missing-x25519')).toHaveLength(0);

    // Bring missing-key host online -> online sendCommand also guards with WASM_RUNTIME_UNAVAILABLE
    const unsubMissing = bridgeMissingKey.subscribeEvents('host-missing-x25519', () => {});
    const wsMissing = MockWebSocket.instances[MockWebSocket.instances.length - 1]!;
    wsMissing.emitOpen();
    wsMissing.emitBinary(new Uint8Array([0xa1]));
    await new Promise((r) => setTimeout(r, 0));
    await expect(
      bridgeMissingKey.sendCommand('host-missing-x25519', { type: 'run_host_doctor' }),
    ).rejects.toMatchObject({
      code: 'WASM_RUNTIME_UNAVAILABLE',
      summary: '加密运行时未就绪，暂不可建立端到端连接',
    });
    unsubMissing();

    // 5. Overlapping forceReconnect: superseded PoP handshake MUST NOT open stale-key stream or clobber rotated key
    MockWebSocket.instances = [];
    localStorage.setItem('cc-agent-live-hosts-v2', JSON.stringify([pairedRec]));
    const cipherKeysUsed: string[] = [];
    let hsReqId2 = 0;
    const overlapWasm: PwaWasmCryptoRuntime = {
      protocol_major: () => 2,
      createSessionCipher: (keyHex: string) => {
        cipherKeysUsed.push(keyHex);
        return {
          decode_relay_packet_and_open_event: (bytes: Uint8Array) =>
            bytes[0] === 0xa1
              ? JSON.stringify({ kind: 'subscribe_client_ack', hostOnline: true, replayedFrames: 0 })
              : JSON.stringify({ kind: 'ignored' }),
        };
      },
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => '{}',
      encode_relay_wss_handshake_packet: (_hx, _ted, _ed, _x, reqId: number) => {
        hsReqId2 = reqId;
        return new Uint8Array([0x20]);
      },
      decode_relay_wss_rpc_reply_json: (_seed, bytes) => {
        if (bytes[0] === 0xa1) {
          return JSON.stringify({ kind: 'subscribe_client_ack', hostOnline: true, replayedFrames: 0 });
        }
        return JSON.stringify({
          kind: 'handshake_welcome',
          reqId: hsReqId2,
          hostId: 'host-s36-guarded',
          hostAlias: 'Mac-Guarded',
          capabilities: {
            protocolMajor: 2,
            protocolMinor: 0,
            supportsTurnRollback: true,
            supportsRemoteClone: true,
            supportsRmcpTeam: true,
            supportsStr0mLan: true,
          },
          relaySessionKeyHex: 'ff'.repeat(32),
          error: null,
        });
      },
    };
    const bridgeOverlap = createLiveClientBridge(overlapWasm);
    const p1 = bridgeOverlap.reconnectHostNow('host-s36-guarded');
    const p2 = bridgeOverlap.reconnectHostNow('host-s36-guarded');
    await p1;
    // Call 1 was aborted by Call 2 -> MUST NOT have created a stale-key cipher!
    expect(cipherKeysUsed).toEqual([]);
    const wsHs2 = MockWebSocket.instances[1]!;
    wsHs2.emitOpen();
    wsHs2.emitBinary(new Uint8Array([0xa1]));
    await new Promise((r) => setTimeout(r, 0));
    wsHs2.emitBinary(new Uint8Array([0xc2]));
    await new Promise((r) => setTimeout(r, 0));
    const wsStream2 = MockWebSocket.instances[2]!;
    wsStream2.emitOpen();
    wsStream2.emitBinary(new Uint8Array([0xa1]));
    const finalSnap = await p2;
    expect(finalSnap.phase).toBe('ready');
    expect(cipherKeysUsed).toEqual(['ff'.repeat(32)]);
  });
});
