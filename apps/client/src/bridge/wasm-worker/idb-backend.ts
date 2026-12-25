export type StorageTableName = 'pinned_vault' | 'hot_projection' | 'asset_blobs';

export interface AsyncStorageBackend {
  writeRecord(table: StorageTableName, key: string, payload: unknown, byteLen: number): Promise<void>;
  deleteRecord(table: StorageTableName, key: string): Promise<void>;
  clearAll(): Promise<void>;
}

export const PWA_IDB_NAME = 'cc_agent_rs_pwa_v2';
const DB_NAME = PWA_IDB_NAME;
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

  async clearAll(): Promise<void> {
    if (typeof indexedDB === 'undefined') return;
    try {
      const db = await this.openDb();
      const existingStores = STORE_NAMES.filter((name) => db.objectStoreNames.contains(name));
      if (existingStores.length === 0) return;
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction(existingStores, 'readwrite');
        for (const name of existingStores) {
          tx.objectStore(name).clear();
        }
        tx.oncomplete = () => resolve();
        tx.onabort = () => reject(tx.error ?? new Error('IndexedDB clearAll aborted'));
        tx.onerror = () => reject(tx.error ?? new Error('IndexedDB clearAll failed'));
      });
    } catch {
      // Best-effort cleanup when IndexedDB is unavailable or restricted
    }
  }
}

/**
 * Best-effort wipes all three `cc_agent_rs_pwa_v2` object stores (`pinned_vault`, `hot_projection`,
 * `asset_blobs`) using a readwrite transaction that does not block on open connections (`S-32` §三).
 */
export async function clearAllPwaIndexedDbStores(): Promise<void> {
  if (typeof indexedDB === 'undefined') return;
  try {
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const req = indexedDB.open(DB_NAME, DB_VERSION);
      req.onupgradeneeded = () => {
        const opened = req.result;
        for (const name of STORE_NAMES) {
          if (!opened.objectStoreNames.contains(name)) {
            opened.createObjectStore(name);
          }
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error ?? new Error('Failed to open IndexedDB for wipe'));
    });
    try {
      const existingStores = STORE_NAMES.filter((name) => db.objectStoreNames.contains(name));
      if (existingStores.length > 0) {
        await new Promise<void>((resolve, reject) => {
          const tx = db.transaction(existingStores, 'readwrite');
          for (const name of existingStores) {
            tx.objectStore(name).clear();
          }
          tx.oncomplete = () => resolve();
          tx.onabort = () => reject(tx.error ?? new Error('IndexedDB wipe aborted'));
          tx.onerror = () => reject(tx.error ?? new Error('IndexedDB wipe failed'));
        });
      }
    } finally {
      db.close();
    }
  } catch {
    // Ignore restricted/private-browsing IndexedDB errors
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

  async clearAll(): Promise<void> {
    this.tables.pinned_vault.clear();
    this.tables.hot_projection.clear();
    this.tables.asset_blobs.clear();
  }
}
