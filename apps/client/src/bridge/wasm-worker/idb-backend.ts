export type StorageTableName = 'pinned_vault' | 'hot_projection' | 'asset_blobs';

export interface AsyncStorageBackend {
  writeRecord(table: StorageTableName, key: string, payload: unknown, byteLen: number): Promise<void>;
  deleteRecord(table: StorageTableName, key: string): Promise<void>;
}

const DB_NAME = 'cc_agent_rs_pwa_v2';
const DB_VERSION = 1;
const STORE_NAMES: readonly StorageTableName[] = [
  'pinned_vault',
  'hot_projection',
  'asset_blobs',
];

/**
 * Production browser IndexedDB adapter creating the three isolated object stores specified in
 * `FD-1` §1.2 (`pinned_vault`, `hot_projection`, `asset_blobs`) and propagating async
 * `QuotaExceededError` transaction aborts to `IosThreeTableStorage` for emergency LRU recovery.
 */
export class IndexedDbStorageBackend implements AsyncStorageBackend {
  private dbPromise: Promise<IDBDatabase> | null = null;

  private openDb(): Promise<IDBDatabase> {
    if (this.dbPromise) return this.dbPromise;
    if (typeof indexedDB === 'undefined') {
      return Promise.reject(new Error('IndexedDB is unavailable in this environment'));
    }
    this.dbPromise = new Promise<IDBDatabase>((resolve, reject) => {
      const req = indexedDB.open(DB_NAME, DB_VERSION);
      req.onupgradeneeded = () => {
        const db = req.result;
        for (const name of STORE_NAMES) {
          if (!db.objectStoreNames.contains(name)) {
            db.createObjectStore(name);
          }
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => {
        this.dbPromise = null;
        reject(req.error ?? new Error('Failed to open IndexedDB'));
      };
    });
    return this.dbPromise;
  }

  async writeRecord(
    table: StorageTableName,
    key: string,
    payload: unknown,
    _byteLen: number,
  ): Promise<void> {
    const db = await this.openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(table, 'readwrite');
      tx.objectStore(table).put(payload, key);
      tx.oncomplete = () => resolve();
      tx.onabort = () => reject(tx.error ?? new DOMException('Quota exceeded', 'QuotaExceededError'));
      tx.onerror = () => reject(tx.error ?? new Error('IndexedDB write failed'));
    });
  }

  async deleteRecord(table: StorageTableName, key: string): Promise<void> {
    const db = await this.openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(table, 'readwrite');
      tx.objectStore(table).delete(key);
      tx.oncomplete = () => resolve();
      tx.onabort = () => reject(tx.error ?? new Error('IndexedDB delete aborted'));
      tx.onerror = () => reject(tx.error ?? new Error('IndexedDB delete failed'));
    });
  }
}

/** Deterministic in-memory async backend used in Node/Vitest or when IndexedDB is absent. */
export class MemoryAsyncStorageBackend implements AsyncStorageBackend {
  readonly tables: Record<StorageTableName, Map<string, { payload: unknown; byteLen: number }>> = {
    pinned_vault: new Map(),
    hot_projection: new Map(),
    asset_blobs: new Map(),
  };

  async writeRecord(
    table: StorageTableName,
    key: string,
    payload: unknown,
    byteLen: number,
  ): Promise<void> {
    this.tables[table].set(key, { payload, byteLen });
  }

  async deleteRecord(table: StorageTableName, key: string): Promise<void> {
    this.tables[table].delete(key);
  }
}
