import type {
  AppError,
  EventEnvelope,
  OfflineMailboxEntry,
  PinnedDraft,
  QuotaUsageSnapshot,
} from '../generated';
import {
  IndexedDbStorageBackend,
  MemoryAsyncStorageBackend,
  type AsyncStorageBackend,
  type StorageTableName,
} from './idb-backend';

export const HOT_PROJECTION_MAX_BYTES = 16 * 1024 * 1024;
export const HOT_PROJECTION_MAX_EVENTS = 15_000;
export const ASSET_BLOBS_MAX_BYTES = 32 * 1024 * 1024;
export const TOTAL_CACHE_MAX_BYTES = 48 * 1024 * 1024;

export class QuotaExceededStorageError extends Error {
  readonly appError: AppError;
  constructor(hostId: string | null = null) {
    super('CLIENT_STORAGE_QUOTA_EXCEEDED');
    this.name = 'QuotaExceededStorageError';
    this.appError = {
      code: 'CLIENT_STORAGE_QUOTA_EXCEEDED',
      hostId,
      harness: null,
      summary: '设备本地缓存空间不足，请清理旧缓存后重试',
      recovery: {
        kind: 'clear_asset_cache',
        label: '清理离线图片缓存',
      },
    };
  }
}

interface HotTaskBucket {
  scopeKey: string;
  lastAccessedMs: number;
  totalBytes: number;
  seenSeqs: Set<number>;
  events: Array<{ event: EventEnvelope; bytes: number }>;
}

interface CachedBlob {
  blake3Hex: string;
  lastAccessedMs: number;
  bytes: Uint8Array;
}

/**
 * Three-table iOS PWA Storage & 48 MiB Task-Level LRU Engine (`FD-1` §1.2 / `S-02` §3).
 *
 * All DTO types (`PinnedDraft`, `OfflineMailboxEntry`, `QuotaUsageSnapshot`, `EventEnvelope`,
 * `AppError`) are imported from `../generated` (`ts-rs` single source of truth, `CS-09`).
 */
export class IosThreeTableStorage {
  private readonly backend: AsyncStorageBackend;
  // Table 1: pinned_vault (NEVER evicted)
  private readonly pinnedKv = new Map<string, string>();
  private readonly pinnedDrafts = new Map<string, PinnedDraft>();
  private readonly offlineMailbox = new Map<string, OfflineMailboxEntry>();
  // Table 2: hot_projection (non-evictable summaries/approvals/quotas + LRU task buckets)
  private readonly projectTaskSummaries = new Map<string, string>();
  private readonly pendingDecisions = new Map<string, string>();
  private readonly quotaSnapshots = new Map<string, string>();
  private readonly hotTasks = new Map<string, HotTaskBucket>();
  // Table 3: asset_blobs (<= 32 MiB access-time LRU; active task adopted mockups pinned)
  private readonly assetBlobs = new Map<string, CachedBlob>();
  private readonly pinnedAdoptedBlobs = new Set<string>();

  private activeTaskScope: string | null = null;
  private hotEventCount = 0;
  private hotBytes = 0;
  private blobBytes = 0;
  private clearEpoch = 0;
  private persistenceResult: boolean | null = null;

  constructor(backend?: AsyncStorageBackend) {
    this.backend =
      backend ??
      (typeof indexedDB !== 'undefined'
        ? new IndexedDbStorageBackend()
        : new MemoryAsyncStorageBackend());
  }

  static taskScope(hostId: string, taskId: string): string {
    return `${hostId}:${taskId}`;
  }

  /** Requests persistent browser storage quota (`navigator.storage.persist()`) and caches actual outcome. */
  async requestPersistence(): Promise<boolean> {
    if (this.persistenceResult !== null) {
      return this.persistenceResult;
    }
    if (
      typeof navigator !== 'undefined' &&
      navigator.storage &&
      typeof navigator.storage.persist === 'function'
    ) {
      try {
        this.persistenceResult = Boolean(await navigator.storage.persist());
        return this.persistenceResult;
      } catch {
        this.persistenceResult = false;
        return false;
      }
    }
    this.persistenceResult = false;
    return false;
  }

  setActiveTask(hostId: string | null, taskId: string | null): void {
    const nextScope =
      hostId && taskId ? IosThreeTableStorage.taskScope(hostId, taskId) : null;
    if (this.activeTaskScope !== nextScope) {
      this.activeTaskScope = nextScope;
      this.pinnedAdoptedBlobs.clear();
    }
  }

  /**
   * Pins adopted design mockups belonging to the currently active task so `<= 32 MiB` / `48 MiB`
   * LRU eviction trims cold blobs first and never strips the opened task's adopted visual references (`S-27` §4.1).
   */
  setActiveTaskAdoptedBlobs(blake3Hashes: Iterable<string>): void {
    this.pinnedAdoptedBlobs.clear();
    for (const hash of blake3Hashes) {
      const trimmed = hash.trim();
      if (trimmed) {
        this.pinnedAdoptedBlobs.add(trimmed);
      }
    }
  }

  async putPinnedKv(key: string, value: string): Promise<void> {
    await this.writeWithEmergencyRetry('pinned_vault', `kv:${key}`, value, value.length * 2, () => {
      this.pinnedKv.set(key, value);
    });
  }

  getPinnedKv(key: string): string | undefined {
    return this.pinnedKv.get(key);
  }

  /** Monotonic LWW by `(scopeKey, updatedAtMs)` so multi-tab writes never lose newer drafts. */
  async putPinnedDraft(entry: PinnedDraft): Promise<void> {
    const existing = this.pinnedDrafts.get(entry.scopeKey);
    if (existing && existing.updatedAtMs > entry.updatedAtMs) {
      return;
    }
    const byteLen =
      entry.text.length * 2 +
      (entry.inlineCommentsJson?.length ?? 0) * 2 +
      entry.attachmentHashes.length * 64;
    await this.writeWithEmergencyRetry('pinned_vault', `draft:${entry.scopeKey}`, entry, byteLen, () => {
      this.pinnedDrafts.set(entry.scopeKey, entry);
    });
  }

  getPinnedDraft(scopeKey: string): PinnedDraft | undefined {
    return this.pinnedDrafts.get(scopeKey);
  }

  async enqueueOfflineCommand(entry: OfflineMailboxEntry): Promise<void> {
    await this.writeWithEmergencyRetry(
      'pinned_vault',
      `mailbox:${entry.clientCmdId}`,
      entry,
      entry.sealedFrameBase64.length,
      () => {
        this.offlineMailbox.set(entry.clientCmdId, entry);
      },
    );
  }

  async removeOfflineCommand(clientCmdId: string): Promise<void> {
    this.offlineMailbox.delete(clientCmdId);
    await this.backend.deleteRecord('pinned_vault', `mailbox:${clientCmdId}`);
  }

  listOfflineCommands(): OfflineMailboxEntry[] {
    return Array.from(this.offlineMailbox.values());
  }

  async putProjectTaskSummary(key: string, summaryJson: string): Promise<void> {
    await this.writeWithEmergencyRetry(
      'hot_projection',
      `summary:${key}`,
      summaryJson,
      summaryJson.length,
      () => {
        this.projectTaskSummaries.set(key, summaryJson);
      },
    );
  }

  async putPendingDecision(key: string, decisionJson: string): Promise<void> {
    await this.writeWithEmergencyRetry(
      'hot_projection',
      `pending:${key}`,
      decisionJson,
      decisionJson.length,
      () => {
        this.pendingDecisions.set(key, decisionJson);
      },
    );
  }

  async putQuotaSnapshot(key: string, quotaJson: string): Promise<void> {
    await this.writeWithEmergencyRetry(
      'hot_projection',
      `quota:${key}`,
      quotaJson,
      quotaJson.length,
      () => {
        this.quotaSnapshots.set(key, quotaJson);
      },
    );
  }

  getPendingDecisionCount(): number {
    return this.pendingDecisions.size;
  }

  async insertHotEvent(
    event: EventEnvelope,
    accessedAtMs: number,
    approxBytes?: number,
  ): Promise<void> {
    const epochAtStart = this.clearEpoch;
    const scopeKey = IosThreeTableStorage.taskScope(
      event.hostId,
      event.taskId ?? `__host__:${event.hostId}`,
    );
    const existingBucket = this.hotTasks.get(scopeKey);
    if (existingBucket?.seenSeqs.has(event.eventSeq)) {
      existingBucket.lastAccessedMs = Math.max(existingBucket.lastAccessedMs, accessedAtMs);
      return;
    }

    const bytes = approxBytes ?? JSON.stringify(event).length;
    // Proactive incremental LRU eviction BEFORE writing to backend so bounded backends avoid emergency wipes
    await this.enforceQuotasWithHeadroom(bytes, 1, 0);
    if (this.clearEpoch !== epochAtStart) {
      return;
    }

    await this.writeWithEmergencyRetry(
      'hot_projection',
      `evt:${event.hostId}:${event.eventSeq}`,
      event,
      bytes,
      () => {
        let bucket = this.hotTasks.get(scopeKey);
        if (!bucket) {
          bucket = {
            scopeKey,
            lastAccessedMs: accessedAtMs,
            totalBytes: 0,
            seenSeqs: new Set<number>(),
            events: [],
          };
          this.hotTasks.set(scopeKey, bucket);
        }
        bucket.lastAccessedMs = Math.max(bucket.lastAccessedMs, accessedAtMs);
        bucket.totalBytes += bytes;
        bucket.seenSeqs.add(event.eventSeq);
        bucket.events.push({ event, bytes });
        this.hotEventCount += 1;
        this.hotBytes += bytes;
      },
      epochAtStart,
    );
    if (this.clearEpoch === epochAtStart) {
      await this.enforceQuotas();
    }
  }

  async insertAssetBlob(blake3Hex: string, bytes: Uint8Array, accessedAtMs: number): Promise<void> {
    const epochAtStart = this.clearEpoch;
    const existingBefore = this.assetBlobs.get(blake3Hex);
    const deltaBytes = existingBefore
      ? Math.max(0, bytes.byteLength - existingBefore.bytes.byteLength)
      : bytes.byteLength;
    await this.enforceQuotasWithHeadroom(0, 0, deltaBytes);
    if (this.clearEpoch !== epochAtStart) {
      return;
    }

    await this.writeWithEmergencyRetry(
      'asset_blobs',
      blake3Hex,
      bytes,
      bytes.byteLength,
      () => {
        // Look up live entry inside commitMemory so eviction during headroom/emergency cleanup never double-subtracts.
        const prev = this.assetBlobs.get(blake3Hex);
        if (prev) {
          this.blobBytes = Math.max(0, this.blobBytes - prev.bytes.byteLength);
        }
        this.assetBlobs.set(blake3Hex, { blake3Hex, lastAccessedMs: accessedAtMs, bytes });
        this.blobBytes += bytes.byteLength;
      },
      epochAtStart,
    );
    if (this.clearEpoch === epochAtStart) {
      await this.enforceQuotas();
    }
  }

  getTaskEvents(hostId: string, taskId: string): EventEnvelope[] {
    const scopeKey = IosThreeTableStorage.taskScope(hostId, taskId);
    return this.hotTasks.get(scopeKey)?.events.map((item) => item.event) ?? [];
  }

  /** Lists all cached `hot_projection` events (optionally filtered by `hostId`) for offline/hybrid `searchGlobal` (`FD-1` §1.3). */
  listHotEvents(hostId?: string): EventEnvelope[] {
    const out: EventEnvelope[] = [];
    for (const bucket of this.hotTasks.values()) {
      for (const item of bucket.events) {
        if (hostId && item.event.hostId !== hostId) continue;
        out.push(item.event);
      }
    }
    return out;
  }

  getAssetBlob(blake3Hex: string, nowMs: number): Uint8Array | undefined {
    const blob = this.assetBlobs.get(blake3Hex);
    if (!blob) return undefined;
    blob.lastAccessedMs = Math.max(blob.lastAccessedMs, nowMs);
    return blob.bytes;
  }

  stats(): QuotaUsageSnapshot {
    return {
      pinnedKeyCount: this.pinnedKv.size,
      pinnedDraftCount: this.pinnedDrafts.size,
      offlineMailboxCount: this.offlineMailbox.size,
      hotEvents: this.hotEventCount,
      hotBytes: this.hotBytes,
      blobCount: this.assetBlobs.size,
      blobBytes: this.blobBytes,
      totalCacheBytes: this.hotBytes + this.blobBytes,
    };
  }

  async enforceQuotas(): Promise<void> {
    await this.enforceQuotasWithHeadroom(0, 0, 0);
  }

  private async enforceQuotasWithHeadroom(
    incomingHotBytes: number,
    incomingHotEvents: number,
    incomingBlobBytes: number,
  ): Promise<void> {
    while (this.blobBytes + incomingBlobBytes > ASSET_BLOBS_MAX_BYTES) {
      if (!(await this.evictOldestBlob())) break;
    }

    while (
      this.hotBytes + incomingHotBytes > HOT_PROJECTION_MAX_BYTES ||
      this.hotEventCount + incomingHotEvents > HOT_PROJECTION_MAX_EVENTS
    ) {
      if (!(await this.evictOldestNonActiveTask())) break;
    }

    while (
      this.hotBytes + incomingHotBytes + this.blobBytes + incomingBlobBytes >
      TOTAL_CACHE_MAX_BYTES
    ) {
      if (await this.evictOldestBlob()) continue;
      if (!(await this.evictOldestNonActiveTask())) break;
    }
  }

  /** Emergency cache purge triggered on browser `QuotaExceededError`; never touches `pinned_vault` or pending approvals. */
  async emergencyEvictColdCaches(): Promise<boolean> {
    let freed = false;
    while (await this.evictOldestBlob()) {
      freed = true;
    }
    while (await this.evictOldestNonActiveTask()) {
      freed = true;
    }
    return freed;
  }

  /**
   * Complete local vault wipe invoked on `清除本机缓存并重新配对` (`S-32` §三): synchronously
   * clears every in-memory table (`pinned_vault`, `hot_projection`, `asset_blobs`) and counters
   * before wiping the persistent IndexedDB stores so wiped plaintext cannot remain searchable.
   */
  async clearAll(): Promise<void> {
    this.clearEpoch += 1;
    this.pinnedKv.clear();
    this.pinnedDrafts.clear();
    this.offlineMailbox.clear();
    this.projectTaskSummaries.clear();
    this.pendingDecisions.clear();
    this.quotaSnapshots.clear();
    this.hotTasks.clear();
    this.assetBlobs.clear();
    this.pinnedAdoptedBlobs.clear();
    this.activeTaskScope = null;
    this.hotEventCount = 0;
    this.hotBytes = 0;
    this.blobBytes = 0;
    await this.backend.clearAll();
  }

  private async writeWithEmergencyRetry(
    table: StorageTableName,
    key: string,
    payload: unknown,
    bytes: number,
    commitMemory: () => void,
    expectedClearEpoch: number = this.clearEpoch,
  ): Promise<void> {
    const epochAtStart = expectedClearEpoch;
    if (this.clearEpoch !== epochAtStart) {
      return;
    }
    try {
      await this.backend.writeRecord(table, key, payload, bytes);
      if (this.clearEpoch !== epochAtStart) {
        await this.backend.deleteRecord(table, key).catch(() => {});
        return;
      }
      commitMemory();
    } catch (err) {
      if (this.clearEpoch !== epochAtStart) {
        return;
      }
      if (isQuotaExceeded(err)) {
        const freed = await this.emergencyEvictColdCaches();
        if (this.clearEpoch !== epochAtStart) {
          return;
        }
        if (freed) {
          try {
            await this.backend.writeRecord(table, key, payload, bytes);
            if (this.clearEpoch !== epochAtStart) {
              await this.backend.deleteRecord(table, key).catch(() => {});
              return;
            }
            commitMemory();
            return;
          } catch (retryErr) {
            if (isQuotaExceeded(retryErr)) {
              throw new QuotaExceededStorageError();
            }
            throw retryErr;
          }
        }
        throw new QuotaExceededStorageError();
      }
      throw err;
    }
  }

  private async evictOldestBlob(): Promise<boolean> {
    let oldest: CachedBlob | null = null;
    for (const blob of this.assetBlobs.values()) {
      if (this.pinnedAdoptedBlobs.has(blob.blake3Hex)) continue;
      if (
        !oldest ||
        blob.lastAccessedMs < oldest.lastAccessedMs ||
        (blob.lastAccessedMs === oldest.lastAccessedMs && blob.blake3Hex < oldest.blake3Hex)
      ) {
        oldest = blob;
      }
    }
    if (!oldest) return false;
    this.assetBlobs.delete(oldest.blake3Hex);
    this.blobBytes = Math.max(0, this.blobBytes - oldest.bytes.byteLength);
    await this.backend.deleteRecord('asset_blobs', oldest.blake3Hex);
    return true;
  }

  private async evictOldestNonActiveTask(): Promise<boolean> {
    let victim: HotTaskBucket | null = null;
    for (const bucket of this.hotTasks.values()) {
      if (bucket.scopeKey === this.activeTaskScope) continue;
      if (
        !victim ||
        bucket.lastAccessedMs < victim.lastAccessedMs ||
        (bucket.lastAccessedMs === victim.lastAccessedMs && bucket.scopeKey < victim.scopeKey)
      ) {
        victim = bucket;
      }
    }
    if (!victim) return false;
    this.hotTasks.delete(victim.scopeKey);
    this.hotEventCount = Math.max(0, this.hotEventCount - victim.events.length);
    this.hotBytes = Math.max(0, this.hotBytes - victim.totalBytes);
    for (const item of victim.events) {
      await this.backend.deleteRecord(
        'hot_projection',
        `evt:${item.event.hostId}:${item.event.eventSeq}`,
      );
    }
    return true;
  }
}

function isQuotaExceeded(err: unknown): boolean {
  if (!err || typeof err !== 'object') return false;
  const name = 'name' in err ? String((err as { name: unknown }).name) : '';
  return name === 'QuotaExceededError' || name === 'NS_ERROR_DOM_QUOTA_REACHED';
}
