import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  probeBrowserWebRtcLanDirect,
  WEBRTC_LAN_CHANNEL_LABEL,
  WEBRTC_LAN_KEEPALIVE_INTERVAL_MS,
  WEBRTC_LAN_KEEPALIVE_TIMEOUT_MS,
} from '../webrtc-lan';
import { createLiveClientBridge, type PwaWasmCryptoRuntime } from '../live-bridge';

class FakeDataChannel {
  binaryType = 'arraybuffer';
  readyState: 'connecting' | 'open' | 'closed' = 'connecting';
  onopen: (() => void) | null = null;
  onmessage: ((evt: { data: ArrayBuffer }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  sent: Uint8Array[] = [];
  closedCount = 0;

  constructor(
    public readonly label: string,
    private readonly onSendHook: (bytes: Uint8Array, dc: FakeDataChannel) => void,
  ) {}

  send(buf: ArrayBuffer) {
    const bytes = new Uint8Array(buf);
    this.sent.push(bytes);
    this.onSendHook(bytes, this);
  }

  emitOpen() {
    this.readyState = 'open';
    this.onopen?.();
  }

  emitMessage(bytes: Uint8Array) {
    this.onmessage?.({
      data: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer,
    });
  }

  close() {
    this.closedCount += 1;
    this.readyState = 'closed';
  }
}

let lastFakePc: FakePeerConnection | null = null;
let createdPeerConnections: FakePeerConnection[] = [];
let nextOnSendHook: (bytes: Uint8Array, dc: FakeDataChannel) => void = () => {};
let autoOpenOnRemoteDesc = true;

class FakePeerConnection {
  iceGatheringState = 'complete';
  iceConnectionState: 'new' | 'connected' | 'disconnected' | 'failed' | 'closed' = 'new';
  localDescription: { type: string; sdp: string } | null = null;
  oniceconnectionstatechange: (() => void) | null = null;
  dc: FakeDataChannel | null = null;
  closed = false;

  constructor(_cfg?: RTCConfiguration) {
    lastFakePc = this;
    createdPeerConnections.push(this);
  }

  addEventListener() {}
  removeEventListener() {}

  createDataChannel(label: string) {
    this.dc = new FakeDataChannel(label, nextOnSendHook);
    return this.dc as unknown as RTCDataChannel;
  }

  async createOffer() {
    return { type: 'offer', sdp: 'v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n' };
  }

  async setLocalDescription(desc: { type: string; sdp: string }) {
    this.localDescription = desc;
  }

  async setRemoteDescription(_desc: { type: string; sdp: string }) {
    this.iceConnectionState = 'connected';
    if (autoOpenOnRemoteDesc) {
      queueMicrotask(() => this.dc?.emitOpen());
    }
  }

  close() {
    this.closed = true;
    this.iceConnectionState = 'closed';
  }
}

const originalRtc = globalThis.RTCPeerConnection;

afterEach(() => {
  globalThis.RTCPeerConnection = originalRtc;
  localStorage.clear();
  lastFakePc = null;
  createdPeerConnections = [];
  nextOnSendHook = () => {};
  autoOpenOnRemoteDesc = true;
  vi.useRealTimers();
});

describe('S-32 webrtc-lan & live-bridge end-to-end AEAD ping, keepalive <2s fallback, dedicated LAN cipher, single-pass decode & reset guard', () => {
  it('verifies first-frame AEAD LanPing/LanPong, routes non-pong wire frames once, and triggers <2s fallback with default keepalive timings', async () => {
    vi.useFakeTimers();
    globalThis.RTCPeerConnection = FakePeerConnection as unknown as typeof RTCPeerConnection;

    // Worst-case default sum MUST stay strictly under the 2,000 ms S-32 §4.2 fallback SLA
    expect(WEBRTC_LAN_KEEPALIVE_INTERVAL_MS + WEBRTC_LAN_KEEPALIVE_TIMEOUT_MS).toBeLessThan(2_000);

    let dropPongs = false;
    nextOnSendHook = (bytes, dc) => {
      if (!dropPongs && bytes[0] === 0xaa) {
        queueMicrotask(() => dc.emitMessage(new Uint8Array([0xbb, 0x01])));
      }
    };

    const receivedWire: Uint8Array[] = [];
    let disconnectedCount = 0;

    const session = await probeBrowserWebRtcLanDirect({
      exchangeSignal: async (offer) => {
        expect(offer.kind).toBe('web_rtc_lan_offer');
        return { kind: 'web_rtc_lan_answer', sdp: 'v=0\r\na=answer\r\n', accepted: true };
      },
      verifyAndKeepalive: {
        buildPingFrame: () => new Uint8Array([0xaa, 0x01]),
        classifyFrame: (b) => (b[0] === 0xbb ? 'pong' : 'forward'),
      },
      onWireFrame: (b) => receivedWire.push(b),
      onDisconnected: () => {
        disconnectedCount += 1;
      },
    });

    expect(session).not.toBeNull();
    expect(session?.channelLabel).toBe(WEBRTC_LAN_CHANNEL_LABEL);
    expect(session?.isOpen()).toBe(true);

    // Non-pong event frame passes through strictly once to onWireFrame
    lastFakePc?.dc?.emitMessage(new Uint8Array([0xcc, 0x09, 0x08]));
    await Promise.resolve();
    expect(receivedWire).toHaveLength(1);
    expect(Array.from(receivedWire[0]!)).toEqual([0xcc, 0x09, 0x08]);

    // Simulate Wi-Fi -> 5G silent UDP blackout using default timings -> MUST fall back strictly < 2,000 ms!
    dropPongs = true;
    await vi.advanceTimersByTimeAsync(1_900);
    expect(disconnectedCount).toBe(1);
    expect(session?.isOpen()).toBe(false);
    expect(lastFakePc?.closed).toBe(true);
  });

  it('uses an isolated per-LAN-session cipher (no WSS replay collision) and decrypts/dispatches each LAN event strictly once', async () => {
    globalThis.RTCPeerConnection = FakePeerConnection as unknown as typeof RTCPeerConnection;

    nextOnSendHook = (bytes, dc) => {
      if (bytes[0] === 0x11) {
        queueMicrotask(() => dc.emitMessage(new Uint8Array([0x22, 0x00, 0x00, 0x00])));
      }
    };

    const hostId = 'host-pwa-isolated-cipher';
    localStorage.setItem(
      'cc-agent-live-hosts-v2',
      JSON.stringify([
        {
          summary: {
            hostId,
            alias: 'Mac-LAN-SinglePass',
            osKind: 'macos',
            online: true,
            rttMs: 40,
            routeTier: 'tier3_relay_wss',
            lastEventSeq: 10,
            authorizedDeviceCount: 1,
          },
          relayWsUrl: 'wss://relay.example.local/ws/e2ee',
          hostEd25519PubHex: 'cc'.repeat(32),
          sessionKeyHex: 'dd'.repeat(32),
          lastEventSeq: 10,
        },
      ]),
    );

    let cipherCreateCount = 0;
    let lanOpenCalls = 0;
    let lastLanCipherId = 0;
    const seenEventWireIds = new Set<number>();

    const wasmMock: PwaWasmCryptoRuntime = {
      createSessionCipher: () => {
        const myId = ++cipherCreateCount;
        return {
          decode_relay_packet_and_open_event: () =>
            JSON.stringify({ kind: 'subscribe_client_ack', hostOnline: true, replayedFrames: 0 }),
          seal_rtc_lan_ping_frame: () => new Uint8Array([0x11, 0x02, 0x03]),
          open_lan_wire_frame: (bytes) => {
            lastLanCipherId = myId;
            lanOpenCalls += 1;
            if (bytes[0] === 0x22) {
              return JSON.stringify({ kind: 'lan_pong', sentAtUs: 123 });
            }
            const frameId = bytes[1] ?? 0;
            if (seenEventWireIds.has(frameId)) {
              throw new Error('ReplayDetected: duplicate open_lan_wire_frame call');
            }
            seenEventWireIds.add(frameId);
            return JSON.stringify({
              kind: 'event',
              event: {
                hostId,
                eventSeq: 11,
                projectId: 'proj-1',
                taskId: 'task-1',
                sessionId: 'sess-1',
                tsMs: Date.now(),
                causalityCmdId: null,
                event: { kind: 'message_delta', text: 'lan-direct-once' },
              },
            });
          },
        };
      },
      encode_relay_subscribe_client: () => new Uint8Array([1]),
      encode_relay_mailbox_revoke: () => new Uint8Array([2]),
      decode_relay_revoke_ack_json: () => JSON.stringify({}),
      exchange_rtc_signal: async () => ({
        kind: 'web_rtc_lan_answer',
        sdp: 'v=0\r\na=ok\r\n',
        accepted: true,
      }),
    };

    const origWs = globalThis.WebSocket;
    class FakeWs {
      binaryType = 'arraybuffer';
      readyState = 1;
      onopen: (() => void) | null = null;
      onmessage: ((evt: { data: ArrayBuffer }) => void) | null = null;
      onerror: (() => void) | null = null;
      onclose: (() => void) | null = null;
      constructor() {
        queueMicrotask(() => {
          this.onopen?.();
          this.onmessage?.({ data: new Uint8Array([1]).buffer });
        });
      }
      send() {}
      close() {}
    }
    globalThis.WebSocket = FakeWs as unknown as typeof WebSocket;

    try {
      const bridge = createLiveClientBridge(wasmMock);
      const receivedEvents: number[] = [];
      const unsub = bridge.subscribeEvents(hostId, (batch) => {
        for (const ev of batch) receivedEvents.push(ev.eventSeq);
      });
      await bridge.reconnectHostNow(hostId);
      const countBeforeProbe = cipherCreateCount;
      const promoted = await bridge.probeLanDirect!(hostId);
      expect(promoted.routeTier).toBe('tier1_lan_quic');
      expect(promoted.lanTransportKind).toBe('str0m_webrtc');
      expect(cipherCreateCount).toBe(countBeforeProbe + 1);
      expect(lastLanCipherId).toBe(countBeforeProbe + 1);
      const openCallsAfterHandshake = lanOpenCalls;
      const bytesAfterHandshake = promoted.relayBytesOffloaded ?? 0;
      expect(bytesAfterHandshake).toBe(3 + 4); // exact ping (3B) + pong (4B), zero synthetic offset!

      // Deliver 1 binary LAN event frame (10 bytes) -> MUST open ONCE, dispatch ONCE, and count 10 bytes ONCE!
      lastFakePc?.dc?.emitMessage(new Uint8Array([0x55, 0x07, 1, 2, 3, 4, 5, 6, 7, 8]));
      await new Promise((r) => setTimeout(r, 10));
      expect(lanOpenCalls).toBe(openCallsAfterHandshake + 1);
      expect(receivedEvents).toEqual([11]);
      const updatedSnap = await bridge.getConnectionSnapshot(hostId);
      expect(updatedSnap.relayBytesOffloaded).toBe(bytesAfterHandshake + 10);

      unsub();
      await bridge.resetLocalDeviceCache!();
    } finally {
      globalThis.WebSocket = origWs;
    }
  });

  it('deduplicates concurrent live-bridge probeLanDirect calls and prevents vault-reset resurrection', async () => {
    globalThis.RTCPeerConnection = FakePeerConnection as unknown as typeof RTCPeerConnection;

    let resolveSignal!: (val: { kind: 'web_rtc_lan_answer'; sdp: string; accepted: boolean }) => void;
    let signalCalls = 0;

    nextOnSendHook = (bytes, dc) => {
      if (bytes[0] === 0x11) {
        queueMicrotask(() => dc.emitMessage(new Uint8Array([0x22, 0x00, 0x00, 0x00])));
      }
    };

    const hostId = 'host-pwa-s32';
    localStorage.setItem(
      'cc-agent-live-hosts-v2',
      JSON.stringify([
        {
          summary: {
            hostId,
            alias: 'Mac-LAN',
            osKind: 'macos',
            online: true,
            rttMs: 42,
            routeTier: 'tier3_relay_wss',
            lastEventSeq: 12,
            authorizedDeviceCount: 1,
          },
          relayWsUrl: 'wss://relay.example.local/ws/e2ee',
          hostEd25519PubHex: 'aa'.repeat(32),
          sessionKeyHex: 'bb'.repeat(32),
          lastEventSeq: 12,
        },
      ]),
    );

    const wasmMock: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () =>
          JSON.stringify({ kind: 'subscribe_client_ack', hostOnline: true, replayedFrames: 0 }),
        seal_rtc_lan_ping_frame: () => new Uint8Array([0x11, 0x02, 0x03]),
        open_lan_wire_frame: (bytes) =>
          bytes[0] === 0x22
            ? JSON.stringify({ kind: 'lan_pong', sentAtUs: 123 })
            : JSON.stringify({ kind: 'ignored' }),
      }),
      encode_relay_subscribe_client: () => new Uint8Array([1]),
      encode_relay_mailbox_revoke: () => new Uint8Array([2]),
      decode_relay_revoke_ack_json: () => JSON.stringify({}),
      exchange_rtc_signal: () => {
        signalCalls += 1;
        return new Promise((resolve) => {
          resolveSignal = resolve;
        });
      },
    };

    const origWs = globalThis.WebSocket;
    class FakeWs {
      binaryType = 'arraybuffer';
      readyState = 1;
      onopen: (() => void) | null = null;
      onmessage: ((evt: { data: ArrayBuffer }) => void) | null = null;
      onerror: (() => void) | null = null;
      onclose: (() => void) | null = null;
      constructor() {
        queueMicrotask(() => {
          this.onopen?.();
          this.onmessage?.({ data: new Uint8Array([1]).buffer });
        });
      }
      send() {}
      close() {}
    }
    globalThis.WebSocket = FakeWs as unknown as typeof WebSocket;

    try {
      const bridge = createLiveClientBridge(wasmMock);
      await bridge.reconnectHostNow(hostId);

      // Fire 2 concurrent probeLanDirect calls -> deduplicated into 1 RTCPeerConnection + 1 signal
      const p1 = bridge.probeLanDirect!(hostId);
      const p2 = bridge.probeLanDirect!(hostId);
      await new Promise((r) => setTimeout(r, 10));
      expect(signalCalls).toBe(1);
      expect(createdPeerConnections).toHaveLength(1);

      // Trigger local vault reset while probe is in flight -> MUST NOT resurrect host or leak peer connection!
      await bridge.resetLocalDeviceCache!();
      resolveSignal({ kind: 'web_rtc_lan_answer', sdp: 'v=0\r\na=ok\r\n', accepted: true });
      const [r1, r2] = await Promise.all([p1, p2]);
      expect(r1.routeTier).toBe('offline');
      expect(r2.routeTier).toBe('offline');
      expect(createdPeerConnections[0]?.closed).toBe(true);
      expect(await bridge.listHosts()).toEqual([]);
    } finally {
      globalThis.WebSocket = origWs;
    }
  });

  it('preserves active str0m LAN snapshot when background WSS drops/reconnects and blocks post-reset WSS resurrection', async () => {
    globalThis.RTCPeerConnection = FakePeerConnection as unknown as typeof RTCPeerConnection;

    nextOnSendHook = (bytes, dc) => {
      if (bytes[0] === 0x11) {
        queueMicrotask(() => dc.emitMessage(new Uint8Array([0x22, 0x00, 0x00, 0x00])));
      }
    };

    const hostId = 'host-pwa-wss-drop-preserve';
    localStorage.setItem(
      'cc-agent-live-hosts-v2',
      JSON.stringify([
        {
          summary: {
            hostId,
            alias: 'Mac-LAN-Resilient',
            osKind: 'macos',
            online: true,
            rttMs: 42,
            routeTier: 'tier3_relay_wss',
            lastEventSeq: 20,
            authorizedDeviceCount: 1,
          },
          relayWsUrl: 'wss://relay.example.local/ws/e2ee',
          hostEd25519PubHex: 'ee'.repeat(32),
          sessionKeyHex: 'ff'.repeat(32),
          lastEventSeq: 20,
        },
      ]),
    );

    const wasmMock: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () =>
          JSON.stringify({ kind: 'subscribe_client_ack', hostOnline: true, replayedFrames: 0 }),
        seal_rtc_lan_ping_frame: () => new Uint8Array([0x11, 0x02, 0x03]),
        open_lan_wire_frame: (bytes) =>
          bytes[0] === 0x22
            ? JSON.stringify({ kind: 'lan_pong', sentAtUs: 456 })
            : JSON.stringify({ kind: 'ignored' }),
      }),
      encode_relay_subscribe_client: () => new Uint8Array([1]),
      encode_relay_mailbox_revoke: () => new Uint8Array([2]),
      decode_relay_revoke_ack_json: () => JSON.stringify({}),
      exchange_rtc_signal: async () => ({
        kind: 'web_rtc_lan_answer',
        sdp: 'v=0\r\na=ok\r\n',
        accepted: true,
      }),
    };

    const origWs = globalThis.WebSocket;
    const createdWs: FakeControllableWs[] = [];
    let autoAck = true;
    class FakeControllableWs {
      binaryType = 'arraybuffer';
      readyState = 1;
      onopen: (() => void) | null = null;
      onmessage: ((evt: { data: ArrayBuffer }) => void) | null = null;
      onerror: (() => void) | null = null;
      onclose: (() => void) | null = null;
      constructor() {
        createdWs.push(this);
        queueMicrotask(() => {
          this.onopen?.();
          if (autoAck) {
            this.onmessage?.({ data: new Uint8Array([1]).buffer });
          }
        });
      }
      send() {}
      close() {
        this.readyState = 3;
      }
    }
    globalThis.WebSocket = FakeControllableWs as unknown as typeof WebSocket;

    try {
      const bridge = createLiveClientBridge(wasmMock);
      await bridge.reconnectHostNow(hostId);
      const promoted = await bridge.probeLanDirect!(hostId);
      expect(promoted.routeTier).toBe('tier1_lan_quic');
      expect(promoted.lanTransportKind).toBe('str0m_webrtc');
      const offloadedBefore = promoted.relayBytesOffloaded ?? 0;
      expect(offloadedBefore).toBe(7);

      // 1. Background VPS/WSS socket drops while LAN DataChannel is open -> MUST preserve str0m LAN direct!
      createdWs[createdWs.length - 1]?.onclose?.();
      const afterWssDrop = await bridge.getConnectionSnapshot(hostId);
      expect(afterWssDrop.phase).toBe('ready');
      expect(afterWssDrop.routeTier).toBe('tier1_lan_quic');
      expect(afterWssDrop.lanTransportKind).toBe('str0m_webrtc');
      expect(afterWssDrop.relayReachable).toBe(false);
      expect(afterWssDrop.statusError).toBeNull();
      expect(afterWssDrop.relayBytesOffloaded).toBe(offloadedBefore);

      // 2. Background WSS reconnects & receives subscribe_client_ack -> MUST keep str0m LAN direct & offloaded bytes!
      const afterWssReconnect = await bridge.reconnectHostNow(hostId);
      expect(afterWssReconnect.routeTier).toBe('tier1_lan_quic');
      expect(afterWssReconnect.lanTransportKind).toBe('str0m_webrtc');
      expect(afterWssReconnect.relayReachable).toBe(true);
      expect(afterWssReconnect.relayBytesOffloaded).toBe(offloadedBefore);

      // 3. Vault reset while a WSS reconnect handshake is pending -> old socket error MUST NOT resurrect snapshot!
      autoAck = false;
      const pendingReconnect = bridge.reconnectHostNow(hostId);
      await Promise.resolve();
      const staleWs = createdWs[createdWs.length - 1];
      const emittedAfterReset: string[] = [];
      const unsub = bridge.subscribeConnectionEvents((evt) => {
        if (evt.type === 'snapshot_updated') emittedAfterReset.push(evt.snapshot.hostId);
      });
      await bridge.resetLocalDeviceCache!();
      staleWs?.onerror?.();
      staleWs?.onclose?.();
      await pendingReconnect;
      expect(emittedAfterReset).toEqual([]);
      unsub();
    } finally {
      globalThis.WebSocket = origWs;
    }
  });

  it('preserves str0m LAN on ws.send/constructor throw, preserves relayBytesOffloaded on 5G fallback WSS reconnect, and wipes iosAssetStorage searchGlobal hits on vault reset', async () => {
    globalThis.RTCPeerConnection = FakePeerConnection as unknown as typeof RTCPeerConnection;

    let activeDc: FakeDataChannel | null = null;
    nextOnSendHook = (bytes, dc) => {
      activeDc = dc;
      if (bytes[0] === 0x11) {
        queueMicrotask(() => dc.emitMessage(new Uint8Array([0x22, 0x00, 0x00, 0x00])));
      }
    };

    const hostId = 'host-pwa-r4-reg';
    localStorage.setItem(
      'cc-agent-live-hosts-v2',
      JSON.stringify([
        {
          summary: {
            hostId,
            alias: 'Mac-R4-Audit',
            osKind: 'macos',
            online: true,
            rttMs: 36,
            routeTier: 'tier3_relay_wss',
            lastEventSeq: 10,
            authorizedDeviceCount: 1,
          },
          relayWsUrl: 'wss://relay.example.local/ws/e2ee',
          hostEd25519PubHex: 'ab'.repeat(32),
          sessionKeyHex: 'cd'.repeat(32),
          lastEventSeq: 10,
        },
      ]),
    );
    localStorage.setItem(
      `cc-agent-live-offline-queue-v2:${hostId}`,
      JSON.stringify([]),
    );

    const wasmMock: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () =>
          JSON.stringify({ kind: 'subscribe_client_ack', hostOnline: true, replayedFrames: 0 }),
        seal_rtc_lan_ping_frame: () => new Uint8Array([0x11, 0x02, 0x03]),
        open_lan_wire_frame: (bytes) => {
          if (bytes[0] === 0x22) {
            return JSON.stringify({ kind: 'lan_pong', sentAtUs: 456 });
          }
          if (bytes[0] === 0x33) {
            return JSON.stringify({
              kind: 'event',
              event: {
                hostId,
                eventSeq: 11,
                projectId: 'proj-r4',
                taskId: 'task-r4',
                sessionId: 'sess-r4',
                tsMs: 1_760_000_001_000,
                causalityCmdId: null,
                event: {
                  kind: 'message_delta',
                  text: 'TOP_SECRET_R4_VAULT_TOKEN_9911',
                },
              },
            });
          }
          return JSON.stringify({ kind: 'ignored' });
        },
      }),
      encode_relay_subscribe_client: () => new Uint8Array([1]),
      encode_relay_mailbox_revoke: () => new Uint8Array([2]),
      decode_relay_revoke_ack_json: () => JSON.stringify({}),
      exchange_rtc_signal: async () => ({
        kind: 'web_rtc_lan_answer',
        sdp: 'v=0\r\na=ok\r\n',
        accepted: true,
      }),
    };

    const origWs = globalThis.WebSocket;
    let wsMode: 'ok' | 'throw_ctor' | 'throw_send' = 'ok';
    class FakeR4Ws {
      binaryType = 'arraybuffer';
      readyState = 1;
      onopen: (() => void) | null = null;
      onmessage: ((evt: { data: ArrayBuffer }) => void) | null = null;
      onerror: (() => void) | null = null;
      onclose: (() => void) | null = null;
      constructor() {
        if (wsMode === 'throw_ctor') {
          throw new Error('simulated WebSocket ctor failure');
        }
        queueMicrotask(() => {
          this.onopen?.();
          if (wsMode === 'ok') {
            this.onmessage?.({ data: new Uint8Array([1]).buffer });
          }
        });
      }
      send() {
        if (wsMode === 'throw_send') {
          throw new Error('simulated ws.send failure');
        }
      }
      close() {
        this.readyState = 3;
      }
    }
    globalThis.WebSocket = FakeR4Ws as unknown as typeof WebSocket;

    try {
      const bridge = createLiveClientBridge(wasmMock);
      await bridge.reconnectHostNow(hostId);
      const promoted = await bridge.probeLanDirect!(hostId);
      expect(promoted.routeTier).toBe('tier1_lan_quic');
      expect(promoted.lanTransportKind).toBe('str0m_webrtc');

      // Deliver an encrypted event over LAN -> populates iosAssetStorage hot_projection + increments relayBytesOffloaded
      const lanDc = activeDc as FakeDataChannel | null;
      lanDc?.emitMessage(new Uint8Array([0x33, 0x01, 0x02, 0x03, 0x04, 0x05]));
      await new Promise((r) => setTimeout(r, 0));
      const afterEventSnap = await bridge.getConnectionSnapshot(hostId);
      const cumulativeOffloaded = afterEventSnap.relayBytesOffloaded ?? 0;
      expect(cumulativeOffloaded).toBeGreaterThan(7);

      // Search finds the LAN event before reset
      const hitsBeforeReset = await bridge.searchGlobal!('TOP_SECRET_R4_VAULT_TOKEN_9911');
      expect(hitsBeforeReset.hits.length).toBe(1);

      // Defect #1: WebSocket constructor throw & ws.send throw during reconnectHostNow MUST preserve active str0m_webrtc LAN!
      wsMode = 'throw_ctor';
      const afterCtorThrow = await bridge.reconnectHostNow(hostId);
      expect(afterCtorThrow.routeTier).toBe('tier1_lan_quic');
      expect(afterCtorThrow.lanTransportKind).toBe('str0m_webrtc');
      expect(afterCtorThrow.relayBytesOffloaded).toBe(cumulativeOffloaded);

      wsMode = 'throw_send';
      const afterSendThrow = await bridge.reconnectHostNow(hostId);
      expect(afterSendThrow.routeTier).toBe('tier1_lan_quic');
      expect(afterSendThrow.lanTransportKind).toBe('str0m_webrtc');
      expect(afterSendThrow.relayBytesOffloaded).toBe(cumulativeOffloaded);

      // Defect #5: 5G LAN channel drops -> background WSS reconnects & MUST preserve cumulative relayBytesOffloaded!
      wsMode = 'ok';
      lanDc?.close();
      lanDc?.onclose?.();
      await new Promise((r) => setTimeout(r, 0));
      const after5gFallback = await bridge.getConnectionSnapshot(hostId);
      expect(after5gFallback.routeTier).toBe('tier3_relay_wss');
      expect(after5gFallback.lanTransportKind).toBeUndefined();
      expect(after5gFallback.relayBytesOffloaded).toBe(cumulativeOffloaded);

      // Defect #3: Vault reset MUST wipe iosAssetStorage + per-host localStorage so searchGlobal returns 0 hits!
      await bridge.resetLocalDeviceCache!();
      expect(localStorage.getItem(`cc-agent-live-offline-queue-v2:${hostId}`)).toBeNull();
      const hitsAfterReset = await bridge.searchGlobal!('TOP_SECRET_R4_VAULT_TOKEN_9911');
      expect(hitsAfterReset.hits).toEqual([]);
    } finally {
      globalThis.WebSocket = origWs;
    }
  });

  it('emits zero unhandled promise rejections when probe budget hits 0 before setRemoteDescription or when dc closes/errors during exchangeSignal', async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => {
      unhandled.push(reason);
    };
    process.on('unhandledRejection', onUnhandled);

    const origRtc = globalThis.RTCPeerConnection;
    let fakeNow = 1_000;
    const nowSpy = vi.spyOn(performance, 'now').mockImplementation(() => fakeNow);
    try {
      // Case A: probe budget hits 0 right before setRemoteDescription (despite 100 ms min clamp) and setRemoteDescription rejects after pc.close()
      let setRemoteDescCalled = false;
      let remoteDescRejected = false;
      class RejectingRemoteDescPc extends FakePeerConnection {
        override async setRemoteDescription(): Promise<void> {
          setRemoteDescCalled = true;
          return new Promise<void>((_resolve, reject) => {
            setTimeout(() => {
              remoteDescRejected = true;
              reject(new Error('pc closed during setRemoteDescription'));
            }, 15);
          });
        }
      }
      globalThis.RTCPeerConnection = RejectingRemoteDescPc as unknown as typeof RTCPeerConnection;

      const resA = await probeBrowserWebRtcLanDirect({
        probeBudgetMs: 100,
        exchangeSignal: async () => {
          // Yield once so raceWithBudget(exchangeSignal, remainingMs(deadlineMs)) evaluates remainingMs=100 first,
          // then advance clock past deadlineMs (1_000 + 100 = 1_100) so setRemoteDescription sees remainingMs === 0!
          await Promise.resolve();
          fakeNow += 150;
          return {
            kind: 'web_rtc_lan_answer',
            sdp: 'v=0\r\na=late\r\n',
            accepted: true,
          };
        },
      });
      expect(resA).toBeNull();
      // Proves raceWithBudget short-circuited synchronously via `budgetMs <= 0` BEFORE the 15 ms rejection fired
      expect(setRemoteDescCalled).toBe(true);
      expect(remoteDescRejected).toBe(false);

      // Wait for the late setRemoteDescription rejection to settle and verify zero unhandledRejection events
      await new Promise((r) => setTimeout(r, 30));
      expect(remoteDescRejected).toBe(true);
      expect(unhandled).toEqual([]);

      // Case B: dc.onclose / dc.onerror fires early during exchangeSignal before channelOpenPromise is awaited
      fakeNow = 2_000;
      autoOpenOnRemoteDesc = false;
      globalThis.RTCPeerConnection = FakePeerConnection as unknown as typeof RTCPeerConnection;
      const resB = await probeBrowserWebRtcLanDirect({
        probeBudgetMs: 250,
        exchangeSignal: async () => {
          lastFakePc?.dc?.onerror?.();
          lastFakePc?.dc?.onclose?.();
          return {
            kind: 'web_rtc_lan_answer',
            sdp: '',
            accepted: false,
          };
        },
      });
      expect(resB).toBeNull();

      // Flush timers & microtasks so any unhandled rejections would surface
      await new Promise((r) => setTimeout(r, 30));
      expect(unhandled).toEqual([]);
    } finally {
      nowSpy.mockRestore();
      process.off('unhandledRejection', onUnhandled);
      globalThis.RTCPeerConnection = origRtc;
    }
  });
});
