import { describe, expect, it } from 'vitest';
import type { EventEnvelope } from '../generated';
import { MemoryAsyncStorageBackend, type AsyncStorageBackend } from '../wasm-worker/idb-backend';
import {
  ASSET_BLOBS_MAX_BYTES,
  HOT_PROJECTION_MAX_BYTES,
  HOT_PROJECTION_MAX_EVENTS,
  IosThreeTableStorage,
  QuotaExceededStorageError,
  TOTAL_CACHE_MAX_BYTES,
} from '../wasm-worker/ios-storage';
import { WasmWorkerClient } from '../wasm-worker/worker-client';

function makeEvent(hostId: string, taskId: string, seq: number): EventEnvelope {
  return {
    hostId,
    eventSeq: seq,
    projectId: 'proj-1',
    taskId,
    sessionId: 'sess-1',
    tsMs: 1_760_000_000_000 + seq,
    causalityCmdId: null,
    event: { kind: 'message_delta', text: `chunk-${seq}` },
  };
}

describe('S-02 iOS PWA 3-Table Storage & 48 MiB LRU Quota (FD-1)', () => {
  it('converges 20,000 events (>16 MiB) + 40 MiB blobs to <= 48 MiB while isolating (hostId, taskId) and preserving pinned_vault', async () => {
    const storage = new IosThreeTableStorage();
    storage.setActiveTask('host-mac', 'task-active');
    await storage.putPinnedKv('device_identity', 'ed25519-pub-hex');
    await storage.putPinnedDraft({
      scopeKey: 'host-mac:task-active',
      text: '绝不可丢失的未提交草稿',
      attachmentHashes: ['b3-img-1'],
      mentionsJson: null,
      inlineCommentsJson: '[{"line":8}]',
      scrollOffsetPx: 320,
      updatedAtMs: 5000,
    });
    await storage.enqueueOfflineCommand({
      clientCmdId: '01950000-0000-7000-8000-000000000001',
      hostId: 'host-mac',
      sealedFrameBase64: 'Q0MCAA==',
      createdAtMs: 5001,
    });
    await storage.putPendingDecision('host-mac:apr-1', '{"status":"pending"}');

    // Same task_id on a different host must NOT inherit host-mac active-task immunity
    await storage.insertHotEvent(makeEvent('host-win11', 'task-active', 1), 1, 2048);

    // 20,000 events x 2,048 B = ~40 MiB raw pressure (exceeds BOTH 15,000 count & 16 MiB byte caps)
    for (let i = 1; i <= 20_000; i += 1) {
      const taskId = i <= 200 ? 'task-active' : `task-${(i % 19) + 1}`;
      await storage.insertHotEvent(makeEvent('host-mac', taskId, i), i, 2048);
    }

    // Duplicate (hostId, eventSeq) must not append or inflate stats
    const beforeDup = storage.getTaskEvents('host-mac', 'task-active').length;
    await storage.insertHotEvent(makeEvent('host-mac', 'task-active', 1), 30_000, 2048);
    expect(storage.getTaskEvents('host-mac', 'task-active').length).toBe(beforeDup);

    for (let b = 0; b < 40; b += 1) {
      await storage.insertAssetBlob(`blob-${b}`, new Uint8Array(1024 * 1024), 100_000 + b);
    }

    const stats = storage.stats();
    expect(stats.hotEvents).toBeLessThanOrEqual(HOT_PROJECTION_MAX_EVENTS);
    expect(stats.hotBytes).toBeLessThanOrEqual(HOT_PROJECTION_MAX_BYTES);
    expect(stats.blobBytes).toBeLessThanOrEqual(ASSET_BLOBS_MAX_BYTES);
    expect(stats.totalCacheBytes).toBeLessThanOrEqual(TOTAL_CACHE_MAX_BYTES);

    // Active task on host-mac, pending approvals, and pinned_vault remain 100% preserved
    expect(storage.getTaskEvents('host-mac', 'task-active').length).toBe(200);
    expect(storage.getTaskEvents('host-win11', 'task-active').length).toBe(0);
    expect(storage.getPendingDecisionCount()).toBe(1);
    expect(storage.getPinnedKv('device_identity')).toBe('ed25519-pub-hex');
    expect(storage.getPinnedDraft('host-mac:task-active')?.text).toBe('绝不可丢失的未提交草稿');
    expect(storage.listOfflineCommands().length).toBe(1);

    // Older tab draft write cannot overwrite newer monotonic updatedAtMs
    await storage.putPinnedDraft({
      scopeKey: 'host-mac:task-active',
      text: '过期旧草稿',
      attachmentHashes: [],
      mentionsJson: null,
      inlineCommentsJson: null,
      scrollOffsetPx: 0,
      updatedAtMs: 4999,
    });
    expect(storage.getPinnedDraft('host-mac:task-active')?.text).toBe('绝不可丢失的未提交草稿');
  });

  it('caches actual requestPersistence() outcome and retries once via emergency LRU on async QuotaExceededError', async () => {
    let failNext = true;
    const flakyBackend: AsyncStorageBackend = {
      async writeRecord(_table, key) {
        if (key === 'draft:host-mac:t2' && failNext) {
          failNext = false;
          const err = new Error('storage full');
          err.name = 'QuotaExceededError';
          throw err;
        }
      },
      async deleteRecord() {},
      async clearAll() {},
    };

    const storage = new IosThreeTableStorage(flakyBackend);
    // Repeated requestPersistence() when unsupported must keep returning false (never falsely true)
    expect(await storage.requestPersistence()).toBe(false);
    expect(await storage.requestPersistence()).toBe(false);

    await storage.insertAssetBlob('cold-blob', new Uint8Array(1024), 1);
    await storage.putPinnedDraft({
      scopeKey: 'host-mac:t2',
      text: '恢复重试成功',
      attachmentHashes: [],
      mentionsJson: null,
      inlineCommentsJson: null,
      scrollOffsetPx: 0,
      updatedAtMs: 10,
    });
    expect(storage.getPinnedDraft('host-mac:t2')?.text).toBe('恢复重试成功');
    expect(storage.stats().blobCount).toBe(0);

    // Permanently full backend throws structured CLIENT_STORAGE_QUOTA_EXCEEDED AppError
    const alwaysFullBackend: AsyncStorageBackend = {
      async writeRecord() {
        const err = new Error('permanently full');
        err.name = 'QuotaExceededError';
        throw err;
      },
      async deleteRecord() {},
      async clearAll() {},
    };
    const fullStorage = new IosThreeTableStorage(alwaysFullBackend);
    try {
      await fullStorage.putPinnedKv('k', 'v');
      expect.unreachable('expected QuotaExceededStorageError');
    } catch (err) {
      expect(err).toBeInstanceOf(QuotaExceededStorageError);
      expect((err as QuotaExceededStorageError).appError.code).toBe('CLIENT_STORAGE_QUOTA_EXCEEDED');
    }

    const worker = new WasmWorkerClient(storage);
    expect(worker.status().phaseLabel).toBe('正在初始化加密引擎…');
    const ready = await worker.initialize();
    expect(ready.state).toBe('ready');
    expect(ready.protocolMajor).toBe(2);
    expect((await worker.refreshStats()).pinnedDraftCount).toBe(1);
    worker.dispose();
  });

  it('does not double-subtract blobBytes when replacing a blob evicted during headroom cleanup', async () => {
    const storage = new IosThreeTableStorage();
    // Fill 32 MiB exactly with 32 x 1 MiB blobs; blob-0 is oldest (ts=1)
    for (let i = 0; i < 32; i += 1) {
      await storage.insertAssetBlob(`blob-${i}`, new Uint8Array(1024 * 1024), i + 1);
    }
    expect(storage.stats().blobBytes).toBe(32 * 1024 * 1024);

    // Replace oldest blob-0 with a larger 2 MiB blob -> headroom cleanup evicts blob-0 + blob-1 first,
    // then inserts the new 2 MiB blob-0. Total MUST equal exactly 32 MiB (30 x 1 MiB + 1 x 2 MiB).
    await storage.insertAssetBlob('blob-0', new Uint8Array(2 * 1024 * 1024), 100);
    expect(storage.stats().blobBytes).toBe(32 * 1024 * 1024);
    expect(storage.stats().blobCount).toBe(31);
  });

  it('S-27: evicts cold blobs under 32 MiB LRU pressure without evicting active task adopted design mockups', async () => {
    const storage = new IosThreeTableStorage();
    storage.setActiveTask('host-mac', 'task-s27');
    const adoptedHash = 'a'.repeat(64);
    storage.setActiveTaskAdoptedBlobs([adoptedHash]);

    // Insert adopted design mockup FIRST (oldest timestamp = 1)
    await storage.insertAssetBlob(adoptedHash, new Uint8Array(2 * 1024 * 1024), 1);

    // Flood 36 MiB of cold blobs (newer timestamps) exceeding the 32 MiB asset_blobs ceiling
    for (let i = 0; i < 36; i += 1) {
      await storage.insertAssetBlob(`cold-${i}`, new Uint8Array(1024 * 1024), 1_000 + i);
    }

    const stats = storage.stats();
    expect(stats.blobBytes).toBeLessThanOrEqual(ASSET_BLOBS_MAX_BYTES);
    expect(storage.getAssetBlob(adoptedHash, 99_999)?.byteLength).toBe(2 * 1024 * 1024);
    expect(storage.getAssetBlob('cold-0', 99_999)).toBeUndefined();
  });

  it('S-32: drops in-flight insertHotEvent and insertAssetBlob writes when clearAll() runs concurrently', async () => {
    const backend = new MemoryAsyncStorageBackend();
    const storage = new IosThreeTableStorage(backend);
    const pEvent = storage.insertHotEvent(makeEvent('host-mac', 'task-race', 42), 1_000, 128);
    const pBlob = storage.insertAssetBlob('b3-race-01', new Uint8Array([1, 2, 3, 4]), 1_000);
    await storage.clearAll();
    await Promise.all([pEvent, pBlob]);

    expect(storage.listHotEvents()).toEqual([]);
    expect(storage.getAssetBlob('b3-race-01', 2_000)).toBeUndefined();
    expect(storage.stats().hotEvents).toBe(0);
    expect(storage.stats().blobCount).toBe(0);
    expect(backend.tables.hot_projection.size).toBe(0);
    expect(backend.tables.asset_blobs.size).toBe(0);
    expect(backend.tables.pinned_vault.size).toBe(0);
  });
});
