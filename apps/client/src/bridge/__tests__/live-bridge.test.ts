import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ConnectionHostEvent, EventEnvelope, OfflineQueueItem } from '../generated';
import {
  createLiveClientBridge,
  type PwaWasmCryptoRuntime,
  type StoredLiveHostRecord,
} from '../live-bridge';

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

function seedHostAndQueue(): void {
  const hostRec: StoredLiveHostRecord = {
    summary: {
      hostId: 'host-pwa-01',
      alias: 'MacBook-Pro-M4',
      osKind: 'macos',
      online: false,
      rttMs: null,
      routeTier: 'offline',
      lastEventSeq: 10,
      authorizedDeviceCount: 2,
    },
    relayWsUrl: 'wss://relay.example.invalid/ws/e2ee',
    hostEd25519PubHex: 'aa'.repeat(32),
    sessionKeyHex: 'bb'.repeat(32),
    clientEd25519SeedHex: 'cc'.repeat(32),
    clientX25519SeedHex: 'dd'.repeat(32),
    lastEventSeq: 10,
  };
  const queue: OfflineQueueItem[] = [
    {
      clientCmdId: '01950000-0000-7000-8000-000000000777',
      hostId: 'host-pwa-01',
      summaryLabel: '批准构建命令',
      byteLen: 4096,
      createdAtMs: 1_760_000_000_000,
      expiresAtMs: 1_760_604_800_000,
      taskId: 'task-1',
    },
  ];
  localStorage.setItem('cc-agent-live-hosts-v2', JSON.stringify([hostRec]));
  localStorage.setItem('cc-agent-live-offline-queue-v2:host-pwa-01', JSON.stringify(queue));
}

afterEach(() => {
  MockWebSocket.instances = [];
  localStorage.clear();
  vi.unstubAllGlobals();
});

describe('live-bridge PWA /ws/e2ee RelayPacket framing & signed MailboxRevoke (S-05)', () => {
  it('sends SubscribeClient on open, decodes BlindWireFrame via cc-client-wasm, and advances since_seq cursor', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const subscribeSpy = vi.fn(() => new Uint8Array([0x01, 0x02, 0x03]));
    const decodeStreamSpy = vi.fn((bytes: Uint8Array) => {
      if (bytes[0] === 0xaa) {
        return JSON.stringify({
          kind: 'subscribe_client_ack',
          hostOnline: true,
          replayedFrames: 1,
        });
      }
      return JSON.stringify({
        kind: 'event',
        event: {
          hostId: 'host-pwa-01',
          eventSeq: 11,
          projectId: 'proj-1',
          taskId: 'task-1',
          sessionId: 'sess-1',
          tsMs: 1_760_000_000_011,
          causalityCmdId: null,
          event: { kind: 'message_delta', text: 'decrypted via wasm' },
        },
      });
    });

    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: decodeStreamSpy,
      }),
      encode_relay_subscribe_client: subscribeSpy,
      encode_relay_mailbox_revoke: vi.fn(() => new Uint8Array([0x99])),
      decode_relay_revoke_ack_json: vi.fn(() => '{}'),
    };

    const bridge = createLiveClientBridge(wasm);
    const receivedEvents: EventEnvelope[] = [];
    const connEvents: ConnectionHostEvent[] = [];
    bridge.subscribeConnectionEvents((e) => connEvents.push(e));

    const unsub = bridge.subscribeEvents('host-pwa-01', (batch) => {
      receivedEvents.push(...batch);
    });

    expect(MockWebSocket.instances).toHaveLength(1);
    const ws = MockWebSocket.instances[0]!;
    ws.emitOpen();
    expect(subscribeSpy).toHaveBeenCalledWith('aa'.repeat(32), 10);
    expect(ws.sent).toHaveLength(1);

    // Relay sends SubscribeClientAck -> snapshot transitions to tier3_relay_wss
    ws.emitBinary(new Uint8Array([0xaa]));
    await new Promise((r) => setTimeout(r, 0));
    const snap = await bridge.getConnectionSnapshot('host-pwa-01');
    expect(snap.routeTier).toBe('tier3_relay_wss');
    expect(snap.relayReachable).toBe(true);

    // Relay sends BlindWireFrame -> WASM decrypts & dispatches to eventSubscribers and advances cursor to 11
    ws.emitBinary(new Uint8Array([0xbb]));
    await new Promise((r) => setTimeout(r, 0));
    expect(receivedEvents).toHaveLength(1);
    expect(receivedEvents[0]?.eventSeq).toBe(11);
    expect((await bridge.getConnectionSnapshot('host-pwa-01')).lastEventSeq).toBe(11);
    expect(connEvents.some((e) => e.type === 'snapshot_updated')).toBe(true);

    unsub();
    expect(ws.closed).toBe(true);
  });

  it('sends Ed25519-signed MailboxRevoke to cc-relay and ONLY removes local queue entry after Relay ACK', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const encodeRevokeSpy = vi.fn(() => new Uint8Array([0xde, 0xad, 0xbe, 0xef]));
    let nextAckJson = JSON.stringify({
      cmdId: '01950000-0000-7000-8000-000000000777',
      removed: false,
      alreadyConsumed: false,
      remainingBytes: 4096,
      error: {
        code: 'DEVICE_REVOKED',
        hostId: 'MacBook-Pro-M4',
        harness: null,
        summary: '此设备授权已被宿主机吊销，连接已断开',
        recovery: { kind: 'repair_host', label: '重新配对宿主机' },
      },
    });

    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () => JSON.stringify({ kind: 'ignored' }),
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: encodeRevokeSpy,
      decode_relay_revoke_ack_json: () => nextAckJson,
    };

    const bridge = createLiveClientBridge(wasm);

    // 1. Relay rejects revoke -> MUST throw structured error and NOT delete localStorage queue item!
    const failedPromise = bridge.sendCommand('host-pwa-01', {
      type: 'revoke_offline_command',
      target_cmd_id: '01950000-0000-7000-8000-000000000777',
    });
    const ws1 = MockWebSocket.instances[0]!;
    ws1.emitOpen();
    expect(encodeRevokeSpy).toHaveBeenCalledTimes(1);
    expect(Array.from(ws1.sent[0]!)).toEqual([0xde, 0xad, 0xbe, 0xef]);
    ws1.emitBinary(new Uint8Array([0x55]));

    await expect(failedPromise).rejects.toMatchObject({ code: 'DEVICE_REVOKED' });
    expect(await bridge.listOfflineQueue('host-pwa-01')).toHaveLength(1);

    // 2. Relay confirms removed: true -> removes from localStorage queue & updates remainingBytes!
    nextAckJson = JSON.stringify({
      cmdId: '01950000-0000-7000-8000-000000000777',
      removed: true,
      alreadyConsumed: false,
      remainingBytes: 0,
      error: null,
    });
    const okPromise = bridge.sendCommand('host-pwa-01', {
      type: 'revoke_offline_command',
      target_cmd_id: '01950000-0000-7000-8000-000000000777',
    });
    const ws2 = MockWebSocket.instances[1]!;
    ws2.emitOpen();
    ws2.emitBinary(new Uint8Array([0x66]));

    await expect(okPromise).resolves.toEqual({
      clientCmdId: '01950000-0000-7000-8000-000000000777',
      queuedOffline: false,
    });
    expect(await bridge.listOfflineQueue('host-pwa-01')).toHaveLength(0);
  });

  it('dispatches Desktop Tauri PTY ready strictly before replayBytes and early __CHANNEL__ chunks (S-15)', async () => {
    const callbacks = new Map<number, (payload: unknown) => void>();
    const unregistered: number[] = [];
    const encoder = new TextEncoder();
    const decoder = new TextDecoder();
    const events: string[] = [];

    const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'cc_open_pty') {
        const onEventToken = String(args?.onEvent ?? '');
        const cbId = Number(onEventToken.replace('__CHANNEL__:', ''));
        // Emit a live __CHANNEL__ chunk while cc_open_pty IPC is still resolving
        callbacks.get(cbId)?.({
          kind: 'data',
          bytes: Array.from(encoder.encode('live-after-replay')),
        });
        return {
          sessionToken: 'tok-desktop-1',
          cwd: '/Users/gordon/workspace/cc-agent-rs',
          sharedClientCount: 2,
          replayBytes: Array.from(encoder.encode('replayed-64k-ring')),
        };
      }
      return undefined;
    });

    const tauriWindow = window as unknown as {
      __TAURI_INTERNALS__?: {
        invoke?: typeof invoke;
        transformCallback?: (cb: (payload: unknown) => void, once?: boolean) => number;
        unregisterCallback?: (id: number) => void;
      };
    };
    tauriWindow.__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: (cb) => {
        const id = callbacks.size + 1;
        callbacks.set(id, cb);
        return id;
      },
      unregisterCallback: (id) => {
        unregistered.push(id);
        callbacks.delete(id);
      },
    };

    try {
      const bridge = createLiveClientBridge();
      const handle = await bridge.openPty(
        'host-mac-01',
        'task-s15',
        (bytes) => {
          events.push(`data:${decoder.decode(bytes)}`);
        },
        {
          cols: 100,
          rows: 30,
          onControl: (ev) => {
            if (ev.type === 'ready') {
              events.push(`ready:${ev.replayedBytes}:${ev.sharedClientCount}`);
            }
          },
        },
      );

      expect(events).toEqual([
        `ready:${encoder.encode('replayed-64k-ring').byteLength}:2`,
        'data:replayed-64k-ring',
        'data:live-after-replay',
      ]);

      handle.close({ terminateProcess: false });
      expect(unregistered).toEqual([1]);
    } finally {
      delete tauriWindow.__TAURI_INTERNALS__;
    }
  });

  it('queues switch_executor and resume_suspended_turn into the offline mailbox when offline or preferOfflineMailbox is set (S-19)', async () => {
    seedHostAndQueue();
    const bridge = createLiveClientBridge();

    const switchAck = await bridge.sendCommand(
      'host-pwa-01',
      {
        type: 'switch_executor',
        task_id: 'task-s19-droid',
        target: { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
        channel_id: 'sub-b',
        enable_safe_switchback: false,
      },
      { preferOfflineMailbox: true },
    );
    expect(switchAck.queuedOffline).toBe(true);

    const resumeAck = await bridge.sendCommand(
      'host-pwa-01',
      {
        type: 'resume_suspended_turn',
        task_id: 'task-s19-droid',
      },
      { preferOfflineMailbox: true },
    );
    expect(resumeAck.queuedOffline).toBe(true);

    const queue = await bridge.listOfflineQueue('host-pwa-01');
    const switchItem = queue.find((item) => item.clientCmdId === switchAck.clientCmdId);
    const resumeItem = queue.find((item) => item.clientCmdId === resumeAck.clientCmdId);
    expect(switchItem).toMatchObject({
      taskId: 'task-s19-droid',
      summaryLabel: '切换订阅通道至 sub-b',
    });
    expect(resumeItem).toMatchObject({
      taskId: 'task-s19-droid',
      summaryLabel: '恢复挂起轮次',
    });
  });

  it('closes multi-host WebSockets only when neither wildcard nor per-host subscribers remain (S-29)', () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: vi.fn(() => JSON.stringify({ kind: 'noop' })),
      }),
      encode_relay_subscribe_client: vi.fn(() => new Uint8Array([0x01])),
      encode_relay_mailbox_revoke: vi.fn(() => new Uint8Array([0x02])),
      decode_relay_revoke_ack_json: vi.fn(() => '{}'),
    };

    const bridge = createLiveClientBridge(wasm);
    const unsubAll = bridge.subscribeEvents('*', () => {});
    const unsubOne = bridge.subscribeEvents('host-pwa-01', () => {});
    expect(MockWebSocket.instances).toHaveLength(1);
    const ws = MockWebSocket.instances[0]!;
    expect(ws.closed).toBe(false);

    // Unsubscribing per-host listener MUST NOT close socket while wildcard '*' is still active
    unsubOne();
    expect(ws.closed).toBe(false);

    // Unsubscribing wildcard '*' MUST close sockets that have no remaining per-host listener
    unsubAll();
    expect(ws.closed).toBe(true);
  });
});
