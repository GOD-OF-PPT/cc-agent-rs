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

  it('merges iOS PWA local hot_projection + remote HostStore FTS5 hits and degrades to offlinePartial on remote error or >5s timeout (S-31)', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const searchHostEvents = vi
      .fn()
      .mockResolvedValueOnce([
        {
          hostId: 'host-pwa-01',
          eventSeq: 11,
          projectId: 'proj-1',
          taskId: 'task-1',
          kind: 'message_completed',
          tsMs: 1_760_000_000_011,
          snippet: 'remote authoritative FTS5 match: ProcessTreeGuard',
          taskTitle: '核心进程守护',
        },
        {
          hostId: 'host-pwa-01',
          eventSeq: 4,
          projectId: 'proj-1',
          taskId: 'task-1',
          kind: 'message_completed',
          tsMs: 1_760_000_000_004,
          snippet: 'cold historical FTS5 match: ProcessTreeGuard',
        },
      ])
      .mockRejectedValueOnce(new Error('relay dropped mid-search'));

    const decodeStream = vi.fn((bytes: Uint8Array) => {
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
          event: { kind: 'message_completed', full_text: 'local hot cache: ProcessTreeGuard' },
        },
      });
    });

    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: decodeStream,
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => '{}',
      search_host_events: searchHostEvents,
    };

    const bridge = createLiveClientBridge(wasm);
    const unsub = bridge.subscribeEvents('host-pwa-01', () => {});
    const ws = MockWebSocket.instances[0]!;
    ws.emitOpen();
    ws.emitBinary(new Uint8Array([0xaa]));
    ws.emitBinary(new Uint8Array([0xbb]));
    await new Promise((r) => setTimeout(r, 0));

    // 1. Online hybrid search merges & deduplicates (host-pwa-01, 11) preferring remote snippet
    const hybrid = await bridge.searchGlobal('ProcessTreeGuard');
    expect(hybrid.offlinePartial).toBe(false);
    expect(hybrid.hits).toHaveLength(2);
    expect(hybrid.hits[0]?.eventSeq).toBe(11);
    expect(hybrid.hits[0]?.snippet).toContain('remote authoritative FTS5');
    expect(hybrid.hits[0]?.hostAlias).toBe('MacBook-Pro-M4');
    expect(hybrid.hits[1]?.eventSeq).toBe(4);

    // 2. Remote failure mid-search degrades seamlessly to local hot_projection with offlinePartial = true
    const degraded = await bridge.searchGlobal('ProcessTreeGuard');
    expect(degraded.offlinePartial).toBe(true);
    expect(degraded.hits).toHaveLength(1);
    expect(degraded.hits[0]?.eventSeq).toBe(11);
    expect(degraded.hits[0]?.snippet).toContain('local hot cache');

    // 3. syncNativeTrayBadge deduplicates identical state payloads
    const invoke = vi.fn().mockResolvedValue(undefined);
    const tauriWindow = window as unknown as {
      __TAURI_INTERNALS__?: { invoke?: typeof invoke };
    };
    tauriWindow.__TAURI_INTERNALS__ = { invoke };
    try {
      const tray = {
        pendingCount: 2,
        urgentEscalationCount: 0,
        onlineHostCount: 1,
        totalHostCount: 1,
        tooltip: 'CC-AGENT · 待处理 2 项 · 1/1 台宿主机在线',
      };
      await bridge.syncNativeTrayBadge?.(tray);
      await bridge.syncNativeTrayBadge?.({ ...tray });
      expect(invoke).toHaveBeenCalledTimes(1);
      await bridge.syncNativeTrayBadge?.({ ...tray, pendingCount: 1 });
      expect(invoke).toHaveBeenCalledTimes(2);
    } finally {
      delete tauriWindow.__TAURI_INTERNALS__;
    }

    unsub();
  });

  it('queues System 1 memory commands into PWA offline mailbox & bounds projection under 256 KiB (S-39)', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () => JSON.stringify({ kind: 'ignored' }),
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => JSON.stringify({ removed: true }),
    };

    const bridge = createLiveClientBridge(wasm);

    const res1 = await bridge.sendCommand(
      'host-pwa-01',
      { type: 'trigger_memory_distillation', project_id: null },
      { preferOfflineMailbox: true },
    );
    expect(res1.queuedOffline).toBe(true);

    const res2 = await bridge.sendCommand(
      'host-pwa-01',
      { type: 'delete_learning_item', item_id: 'mem-1' },
      { preferOfflineMailbox: true },
    );
    expect(res2.queuedOffline).toBe(true);

    const queued = await bridge.listOfflineQueue('host-pwa-01');
    expect(queued.some((q) => q.summaryLabel === '立即洗炼待处理记忆')).toBe(true);
    expect(queued.some((q) => q.summaryLabel === '删除个人记忆条目')).toBe(true);

    const snap = await bridge.getSelfEvolutionSnapshot('host-pwa-01');
    const byteLen = new TextEncoder().encode(JSON.stringify(snap)).length;
    expect(byteLen).toBeLessThan(256 * 1024);
  });

  it('queues System 2 self-optimization commands offline, exposes /feedback builtin, and bounds PWA snapshot < 256 KiB', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () => JSON.stringify({ kind: 'ignored' }),
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => JSON.stringify({ removed: true }),
    };

    const bridge = createLiveClientBridge(wasm);
    const slashes = await bridge.listSlashCommands('host-pwa-01', 'task-1');
    expect(slashes.some((s) => s.name === '/feedback' && s.template === '/feedback ')).toBe(true);

    const fbAck = await bridge.submitOptimizationFeedback(
      'host-pwa-01',
      'proj-alpha',
      '移动端 Diff 面板在弱网重连后需保持滚动位置',
      { preferOfflineMailbox: true },
    );
    expect(fbAck.queuedOffline).toBe(true);

    const mergeAck = await bridge.approveOptimizationMerge('host-pwa-01', 'run-review-1', {
      projectId: 'proj-alpha',
      preferOfflineMailbox: true,
    });
    expect(mergeAck.queuedOffline).toBe(true);

    const queued = await bridge.listOfflineQueue('host-pwa-01');
    expect(queued.some((q) => q.summaryLabel.includes('自优化'))).toBe(true);

    const snap = await bridge.getOptimizationConsoleSnapshot('host-pwa-01', 'proj-alpha');
    expect(snap.config.failureCooldownHours).toBe(18);
    const snapBytes = new TextEncoder().encode(JSON.stringify(snap)).length;
    expect(snapBytes).toBeLessThan(256 * 1024);
  });

  it('applies FD-9 two-tier failure cooldown (2nd gate_failed = 18h) and guarantees < 256 KiB budget on huge runs', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const hugeExcerpt = 'E'.repeat(90_000);
    const eventsQueue: EventEnvelope[] = [
      {
        hostId: 'host-pwa-01',
        eventSeq: 11,
        projectId: 'proj-huge',
        taskId: null,
        sessionId: null,
        tsMs: 1_760_000_001_000,
        causalityCmdId: null,
        event: {
          kind: 'optimization_feature_tree_updated',
          project_id: 'proj-huge',
          node_count: 6,
        },
      },
      ...[1, 2, 3, 4].map(
        (idx): EventEnvelope => ({
          hostId: 'host-pwa-01',
          eventSeq: 11 + idx,
          projectId: 'proj-huge',
          taskId: null,
          sessionId: null,
          tsMs: 1_760_000_001_000 + idx * 1_000,
          causalityCmdId: null,
          event: {
            kind: 'optimization_run_updated',
            run: {
              runId: `run-huge-${idx}`,
              projectId: 'proj-huge',
              nodeKey: 'l3-inbox-merge',
              parentL2Key: 'l2-optimizer-console',
              parentL1Key: 'l1-dual-viewport-ui',
              surfaceKind: 'ui_ux',
              archConsolidation: false,
              baselineState: 'synced',
              baseCommitSha: 'aca0b0e',
              worktreeBranch: `opt/huge-${idx}`,
              disposition: 'gate_failed',
              currentRole: 'tester',
              reworkRound: 2,
              claimedFindingIds: [],
              touchedPaths: ['apps/client/src/features/inbox/UnifiedInboxOverlay.tsx'],
              roleReceipts: [],
              gateEvaluation: null,
              hasDiffSnapshot: false,
              mergeCommitSha: null,
              pendingApprovalId: null,
              rootCauseExcerpt: hugeExcerpt,
              errorCode: 'OPTIMIZER_GATE_FAILED',
              lastHeartbeatMs: 1_760_000_001_000 + idx * 1_000,
              startedAtMs: 1_760_000_000_000,
              completedAtMs: 1_760_000_001_000 + idx * 1_000,
            },
          },
        }),
      ),
    ];

    let cursor = 0;
    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () => {
          const ev = eventsQueue[cursor++];
          return JSON.stringify(ev ? { kind: 'event', event: ev } : { kind: 'ignored' });
        },
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => JSON.stringify({ removed: true }),
    };

    const bridge = createLiveClientBridge(wasm);
    const unsub = bridge.subscribeEvents('host-pwa-01', () => {});
    const ws = MockWebSocket.instances[0]!;
    ws.emitOpen();

    // Emit tree init + 1st gate_failed -> consecutiveGateFailures = 1, NO cooldown yet!
    ws.emitBinary(new Uint8Array([0x01]));
    ws.emitBinary(new Uint8Array([0x02]));
    await new Promise((r) => setTimeout(r, 0));
    const afterFirst = await bridge.getOptimizationConsoleSnapshot('host-pwa-01', 'proj-huge');
    const nodeAfter1 = afterFirst.featureNodes.find((n) => n.nodeKey === 'l3-inbox-merge');
    expect(nodeAfter1?.consecutiveGateFailures).toBe(1);
    expect(nodeAfter1?.failureCooldownUntilMs).toBeNull();

    // Emit 2nd, 3rd, 4th huge gate_failed runs -> cooldown activates at 18h & total size stays < 256 KiB!
    ws.emitBinary(new Uint8Array([0x03]));
    await new Promise((r) => setTimeout(r, 0));
    const afterSecond = await bridge.getOptimizationConsoleSnapshot('host-pwa-01', 'proj-huge');
    const nodeAfter2 = afterSecond.featureNodes.find((n) => n.nodeKey === 'l3-inbox-merge');
    expect(nodeAfter2?.consecutiveGateFailures).toBe(2);
    expect(nodeAfter2?.failureCooldownUntilMs).toBe(1_760_000_003_000 + 18 * 3_600_000);

    ws.emitBinary(new Uint8Array([0x04]));
    ws.emitBinary(new Uint8Array([0x05]));
    await new Promise((r) => setTimeout(r, 0));
    const afterFourHuge = await bridge.getOptimizationConsoleSnapshot('host-pwa-01', 'proj-huge');
    const totalBytes = new TextEncoder().encode(JSON.stringify(afterFourHuge)).length;
    expect(totalBytes).toBeLessThan(256 * 1024);

    unsub();
  });

  it('settles merged findings strictly by touchedPaths intersection (FD-9 §9.2)', async () => {
    vi.stubGlobal('WebSocket', MockWebSocket);
    seedHostAndQueue();

    const eventsQueue: EventEnvelope[] = [
      {
        hostId: 'host-pwa-01',
        eventSeq: 21,
        projectId: 'proj-touch',
        taskId: null,
        sessionId: null,
        tsMs: 1_760_000_010_000,
        causalityCmdId: null,
        event: {
          kind: 'optimization_finding_upserted',
          deduplicated: false,
          finding: {
            findingId: 'f-touched',
            projectId: 'proj-touch',
            nodeKey: 'l3-inbox-merge',
            filePath: 'apps/client/src/a.ts',
            fingerprint: 'fp-a',
            severity: 'high',
            source: 'user_feedback',
            title: 'Touched finding',
            evidence: 'a',
            status: 'claimed',
            claimedByRunId: 'run-merge-1',
            attemptCount: 1,
            createdAtMs: 1_760_000_010_000,
            updatedAtMs: 1_760_000_010_000,
          },
        },
      },
      {
        hostId: 'host-pwa-01',
        eventSeq: 22,
        projectId: 'proj-touch',
        taskId: null,
        sessionId: null,
        tsMs: 1_760_000_010_100,
        causalityCmdId: null,
        event: {
          kind: 'optimization_finding_upserted',
          deduplicated: false,
          finding: {
            findingId: 'f-untouched',
            projectId: 'proj-touch',
            nodeKey: 'l3-inbox-merge',
            filePath: 'apps/client/src/b.ts',
            fingerprint: 'fp-b',
            severity: 'medium',
            source: 'broad_scan',
            title: 'Untouched finding',
            evidence: 'b',
            status: 'claimed',
            claimedByRunId: 'run-merge-1',
            attemptCount: 1,
            createdAtMs: 1_760_000_010_100,
            updatedAtMs: 1_760_000_010_100,
          },
        },
      },
      {
        hostId: 'host-pwa-01',
        eventSeq: 23,
        projectId: 'proj-touch',
        taskId: null,
        sessionId: null,
        tsMs: 1_760_000_011_000,
        causalityCmdId: null,
        event: {
          kind: 'optimization_run_updated',
          run: {
            runId: 'run-merge-1',
            projectId: 'proj-touch',
            nodeKey: 'l3-inbox-merge',
            parentL2Key: null,
            parentL1Key: null,
            surfaceKind: 'ui_ux',
            archConsolidation: false,
            baselineState: 'synced',
            baseCommitSha: 'aca0b0e',
            worktreeBranch: 'opt/merge-1',
            disposition: 'merged',
            currentRole: null,
            reworkRound: 0,
            claimedFindingIds: ['f-touched', 'f-untouched'],
            touchedPaths: ['./apps/client/src/a.ts'],
            roleReceipts: [],
            gateEvaluation: null,
            hasDiffSnapshot: false,
            mergeCommitSha: 'abc1234',
            pendingApprovalId: null,
            rootCauseExcerpt: null,
            errorCode: null,
            lastHeartbeatMs: 1_760_000_011_000,
            startedAtMs: 1_760_000_010_000,
            completedAtMs: 1_760_000_011_000,
          },
        },
      },
    ];

    let cursor = 0;
    const wasm: PwaWasmCryptoRuntime = {
      createSessionCipher: () => ({
        decode_relay_packet_and_open_event: () => {
          const ev = eventsQueue[cursor++];
          return JSON.stringify(ev ? { kind: 'event', event: ev } : { kind: 'ignored' });
        },
      }),
      encode_relay_subscribe_client: () => new Uint8Array([0x01]),
      encode_relay_mailbox_revoke: () => new Uint8Array([0x02]),
      decode_relay_revoke_ack_json: () => JSON.stringify({ removed: true }),
    };

    const bridge = createLiveClientBridge(wasm);
    const unsub = bridge.subscribeEvents('host-pwa-01', () => {});
    const ws = MockWebSocket.instances[0]!;
    ws.emitOpen();
    ws.emitBinary(new Uint8Array([0x01]));
    ws.emitBinary(new Uint8Array([0x02]));
    ws.emitBinary(new Uint8Array([0x03]));
    await new Promise((r) => setTimeout(r, 0));

    const snap = await bridge.getOptimizationConsoleSnapshot('host-pwa-01', 'proj-touch');
    expect(snap.findings.find((f) => f.findingId === 'f-touched')?.status).toBe('resolved');
    expect(snap.findings.find((f) => f.findingId === 'f-untouched')?.status).toBe('open');
    unsub();
  });
});
