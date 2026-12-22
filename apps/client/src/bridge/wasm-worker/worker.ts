/// <reference lib="webworker" />
import type { QuotaUsageSnapshot } from '../generated';
import { IosThreeTableStorage } from './ios-storage';

export interface WorkerRequestMessage {
  id: number;
  op: 'init' | 'stats';
  wasmUrl?: string;
}

export interface WorkerResponseMessage {
  id: number;
  ok: boolean;
  protocolMajor?: number;
  storagePersisted?: boolean;
  wasmLoaded?: boolean;
  storageStats?: QuotaUsageSnapshot;
  error?: string;
}

interface WasmProtocolExports {
  protocol_major?: () => number;
}

const storage = new IosThreeTableStorage();
let activeProtocolMajor = 2;
let wasmLoaded = false;

async function maybeLoadWasmModule(wasmUrl?: string): Promise<void> {
  if (!wasmUrl || typeof WebAssembly === 'undefined' || typeof fetch !== 'function') {
    return;
  }
  const resp = await fetch(wasmUrl);
  if (!resp.ok) {
    throw new Error(`Failed to fetch cc-client-wasm (${resp.status})`);
  }
  const bytes = await resp.arrayBuffer();
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const exports = instance.exports as unknown as WasmProtocolExports;
  if (typeof exports.protocol_major === 'function') {
    activeProtocolMajor = exports.protocol_major();
  }
  wasmLoaded = true;
}

/**
 * Dedicated iOS PWA Web Worker entrypoint isolating `cc-client-wasm` instantiation & 3-table
 * IndexedDB I/O off the main UI thread (`S-02` §1.3 & §2).
 */
if (typeof self !== 'undefined' && typeof self.addEventListener === 'function') {
  self.addEventListener('message', (event: MessageEvent<WorkerRequestMessage>) => {
    const req = event.data;
    if (!req) return;
    if (req.op === 'init') {
      void (async () => {
        try {
          await maybeLoadWasmModule(req.wasmUrl);
          const persisted = await storage.requestPersistence();
          const reply: WorkerResponseMessage = {
            id: req.id,
            ok: true,
            protocolMajor: activeProtocolMajor,
            storagePersisted: persisted,
            wasmLoaded,
            storageStats: storage.stats(),
          };
          self.postMessage(reply);
        } catch (err: unknown) {
          const reply: WorkerResponseMessage = {
            id: req.id,
            ok: false,
            error: err instanceof Error ? err.message : String(err),
          };
          self.postMessage(reply);
        }
      })();
    } else if (req.op === 'stats') {
      const reply: WorkerResponseMessage = {
        id: req.id,
        ok: true,
        protocolMajor: activeProtocolMajor,
        wasmLoaded,
        storageStats: storage.stats(),
      };
      self.postMessage(reply);
    }
  });
}
