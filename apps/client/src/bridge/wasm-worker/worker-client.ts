import type { QuotaUsageSnapshot } from '../generated';
import { IosThreeTableStorage } from './ios-storage';
import type { WorkerRequestMessage, WorkerResponseMessage } from './worker';

export type WorkerState = 'initializing' | 'ready' | 'error';

export interface WasmWorkerStatus {
  state: WorkerState;
  phaseLabel: string | null;
  protocolMajor: number;
  storagePersisted: boolean;
  runningInWorker: boolean;
  wasmLoaded: boolean;
  storageStats: QuotaUsageSnapshot;
}

/**
 * PWA Web Worker orchestration facade (`S-02` §2 & §3).
 *
 * Spawns the dedicated `worker.ts` Web Worker in browser runtimes (isolating `cc-client-wasm`
 * instantiation and 3-table IndexedDB off the UI thread) with deterministic inline fallback in
 * headless tests.
 */
export class WasmWorkerClient {
  readonly storage: IosThreeTableStorage;
  private readonly wasmUrl?: string;
  private worker: Worker | null = null;
  private state: WorkerState = 'initializing';
  private storagePersisted = false;
  private protocolMajor = 2;
  private wasmLoaded = false;
  private workerStats: QuotaUsageSnapshot | null = null;
  private nextReqId = 1;

  constructor(storage: IosThreeTableStorage = new IosThreeTableStorage(), wasmUrl?: string) {
    this.storage = storage;
    this.wasmUrl = wasmUrl;
  }

  async initialize(): Promise<WasmWorkerStatus> {
    this.state = 'initializing';
    if (typeof Worker !== 'undefined') {
      try {
        const w = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module' });
        this.worker = w;
        const reply = await this.rpc(w, {
          id: this.nextReqId++,
          op: 'init',
          wasmUrl: this.wasmUrl,
        });
        this.protocolMajor = reply.protocolMajor ?? 2;
        this.storagePersisted = Boolean(reply.storagePersisted);
        this.wasmLoaded = Boolean(reply.wasmLoaded);
        this.workerStats = reply.storageStats ?? null;
        this.state = 'ready';
        return this.status();
      } catch {
        this.worker?.terminate();
        this.worker = null;
      }
    }

    this.storagePersisted = await this.storage.requestPersistence();
    this.state = 'ready';
    return this.status();
  }

  async refreshStats(): Promise<QuotaUsageSnapshot> {
    if (this.worker) {
      const reply = await this.rpc(this.worker, { id: this.nextReqId++, op: 'stats' });
      if (reply.storageStats) {
        this.workerStats = reply.storageStats;
        return reply.storageStats;
      }
    }
    return this.storage.stats();
  }

  dispose(): void {
    this.worker?.terminate();
    this.worker = null;
  }

  status(): WasmWorkerStatus {
    return {
      state: this.state,
      phaseLabel: this.state === 'initializing' ? '正在初始化加密引擎…' : null,
      protocolMajor: this.protocolMajor,
      storagePersisted: this.storagePersisted,
      runningInWorker: this.worker !== null,
      wasmLoaded: this.wasmLoaded,
      storageStats: this.workerStats ?? this.storage.stats(),
    };
  }

  private rpc(worker: Worker, payload: WorkerRequestMessage): Promise<WorkerResponseMessage> {
    return new Promise<WorkerResponseMessage>((resolve, reject) => {
      const onMessage = (event: MessageEvent<WorkerResponseMessage>) => {
        if (event.data?.id !== payload.id) return;
        worker.removeEventListener('message', onMessage);
        worker.removeEventListener('error', onError);
        if (event.data.ok) {
          resolve(event.data);
        } else {
          reject(new Error(event.data.error ?? 'WASM worker RPC failed'));
        }
      };
      const onError = (err: ErrorEvent) => {
        worker.removeEventListener('message', onMessage);
        worker.removeEventListener('error', onError);
        reject(new Error(err.message || 'WASM worker crashed'));
      };
      worker.addEventListener('message', onMessage);
      worker.addEventListener('error', onError);
      worker.postMessage(payload);
    });
  }
}
