import { createContext, useContext, useRef, type ReactNode } from 'react';
import { createDefaultClientBridge } from './index';
import type { ClientBridge } from './types';

const BridgeContext = createContext<ClientBridge | null>(null);

export interface BridgeProviderProps {
  bridge?: ClientBridge;
  children: ReactNode;
}

export function BridgeProvider({ bridge, children }: BridgeProviderProps) {
  const defaultRef = useRef<ClientBridge | null>(null);
  if (!bridge && !defaultRef.current) {
    defaultRef.current = createDefaultClientBridge();
  }
  const resolved = bridge ?? (defaultRef.current as ClientBridge);
  return <BridgeContext.Provider value={resolved}>{children}</BridgeContext.Provider>;
}

export function useClientBridge(): ClientBridge {
  const ctx = useContext(BridgeContext);
  if (!ctx) {
    throw new Error('useClientBridge must be used inside <BridgeProvider>');
  }
  return ctx;
}
