import { Suspense, lazy, useCallback, useEffect, useState } from 'react';
import { BridgeProvider } from './bridge/BridgeContext';
import { OverlayStackProvider, ThemeProvider } from './design-system';
import { PairingWorkspaceView } from './features/pairing/PairingWorkspaceView';

// Q1 Zero-Prod-Leak Gate: PrimitivesLab is tree-shaken to 0 bytes in production builds!
const LAB_ENABLED = import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1';
const LazyPrimitivesLab = LAB_ENABLED ? lazy(() => import('./lab/PrimitivesLab')) : null;

function readPathname(): string {
  return typeof window !== 'undefined' ? window.location.pathname : '/';
}

export function App() {
  const [pathname, setPathname] = useState<string>(readPathname);

  useEffect(() => {
    const onPopState = () => setPathname(readPathname());
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  const navigate = useCallback((nextPath: string) => {
    if (typeof window !== 'undefined' && window.location.pathname !== nextPath) {
      window.history.pushState({}, '', nextPath);
    }
    setPathname(nextPath);
  }, []);

  const showLab = LAB_ENABLED && LazyPrimitivesLab !== null && pathname === '/__lab';

  return (
    <ThemeProvider>
      <BridgeProvider>
        <OverlayStackProvider>
          {showLab && LazyPrimitivesLab ? (
            <Suspense fallback={null}>
              <LazyPrimitivesLab onBackHome={() => navigate('/')} />
            </Suspense>
          ) : (
            <PairingWorkspaceView />
          )}
        </OverlayStackProvider>
      </BridgeProvider>
    </ThemeProvider>
  );
}
