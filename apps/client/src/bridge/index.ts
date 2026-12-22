import { createFixtureBridge } from './fixture-bridge';
import { createLiveClientBridge } from './live-bridge';
import type { ClientBridge } from './types';

export type {
  ClientBridge,
  ConnectionHostEvent,
  HostConnectionSnapshot,
  OfflineQueueItem,
  OfflineSkippedNotice,
  PairingHostEvent,
  PairingRevokedNotice,
  RouteTier,
} from './types';

let defaultBridgeSingleton: ClientBridge | null = null;

/**
 * Selects the deterministic PlaywrightFixtureBridge in DEV / LAB builds (singleton-cached
 * across React 19 StrictMode double-mounts), while compiling strictly to
 * `createLiveClientBridge()` with 0 bytes of fixture code in production bundles.
 */
export function createDefaultClientBridge(): ClientBridge {
  if (defaultBridgeSingleton) {
    return defaultBridgeSingleton;
  }
  if (import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1') {
    defaultBridgeSingleton = createFixtureBridge();
  } else {
    defaultBridgeSingleton = createLiveClientBridge();
  }
  return defaultBridgeSingleton;
}
