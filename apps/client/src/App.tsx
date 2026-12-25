import { Suspense, lazy, useCallback, useEffect, useState } from 'react';
import { BridgeProvider } from './bridge/BridgeContext';
import { OverlayStackProvider, ThemeProvider } from './design-system';
import { QuickApprovalStandaloneWindow } from './features/native-shell';
import { PairingWorkspaceView } from './features/pairing/PairingWorkspaceView';

// Q1 Zero-Prod-Leak Gate: PrimitivesLab is tree-shaken to 0 bytes in production builds!
const LAB_ENABLED = import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1';
const LazyPrimitivesLab = LAB_ENABLED ? lazy(() => import('./lab/PrimitivesLab')) : null;

function readPathname(): string {
  return typeof window !== 'undefined' ? window.location.pathname : '/';
}

function readWindowMode(): string | null {
  if (typeof window === 'undefined') return null;
  return new URLSearchParams(window.location.search).get('window');
}

export function App() {
  const [pathname, setPathname] = useState<string>(readPathname);
  const [windowMode, setWindowMode] = useState<string | null>(readWindowMode);

  useEffect(() => {
    const onPopState = () => {
      setPathname(readPathname());
      setWindowMode(readWindowMode());
    };
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  const navigate = useCallback((nextPath: string) => {
    if (typeof window !== 'undefined' && window.location.pathname !== nextPath) {
      window.history.pushState({}, '', nextPath);
    }
    setPathname(nextPath);
    setWindowMode(readWindowMode());
  }, []);

  const showLab = LAB_ENABLED && LazyPrimitivesLab !== null && pathname === '/__lab';
  const showQuickApprovalWindow = windowMode === 'quick-approval';

  return (
    <ThemeProvider>
      <BridgeProvider>
        <OverlayStackProvider>
          {showLab && LazyPrimitivesLab ? (
            <Suspense fallback={null}>
              <LazyPrimitivesLab onBackHome={() => navigate('/')} />
            </Suspense>
          ) : showQuickApprovalWindow ? (
            <QuickApprovalStandaloneWindow />
          ) : (
            <PairingWorkspaceView />
          )}
        </OverlayStackProvider>
      </BridgeProvider>
    </ThemeProvider>
  );
}
