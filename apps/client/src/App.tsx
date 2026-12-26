import { Suspense, lazy, useCallback, useEffect, useState } from 'react';
import { BridgeProvider } from './bridge/BridgeContext';
import type { AppError } from './bridge/generated';
import {
  ensurePwaWasmRuntime,
  makeWasmRuntimeUnavailableError,
  shouldBootstrapPwaWasm,
} from './bridge/wasm-bootstrap';
import { ErrorBanner, OverlayStackProvider, ThemeProvider } from './design-system';
import { QuickApprovalStandaloneWindow } from './features/native-shell';
import { PairingWorkspaceView } from './features/pairing/PairingWorkspaceView';

// Q1 Zero-Prod-Leak Gate: PrimitivesLab is tree-shaken to 0 bytes in production builds!
const LAB_ENABLED = import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1';
const LazyPrimitivesLab = LAB_ENABLED ? lazy(() => import('./lab/PrimitivesLab')) : null;
const LOADING_DELAY_MS = 150;

function readPathname(): string {
  return typeof window !== 'undefined' ? window.location.pathname : '/';
}

function readWindowMode(): string | null {
  if (typeof window === 'undefined') return null;
  return new URLSearchParams(window.location.search).get('window');
}

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export function App() {
  const [pathname, setPathname] = useState<string>(readPathname);
  const [windowMode, setWindowMode] = useState<string | null>(readWindowMode);
  const needsPwaWasm = shouldBootstrapPwaWasm();
  const [wasmReady, setWasmReady] = useState<boolean>(() => !needsPwaWasm);
  const [showWasmLoadingHint, setShowWasmLoadingHint] = useState<boolean>(false);
  const [wasmError, setWasmError] = useState<AppError | null>(null);
  const [reloadNonce, setReloadNonce] = useState<number>(0);

  useEffect(() => {
    const onPopState = () => {
      setPathname(readPathname());
      setWindowMode(readWindowMode());
    };
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  useEffect(() => {
    if (!needsPwaWasm) {
      setWasmReady(true);
      setWasmError(null);
      setShowWasmLoadingHint(false);
      return;
    }
    let cancelled = false;
    setWasmError(null);
    setShowWasmLoadingHint(false);

    // S-36 §2 State 2: silent 0–150 ms to avoid flicker; display inline hint only past 150 ms.
    const hintTimer = window.setTimeout(() => {
      if (!cancelled) {
        setShowWasmLoadingHint(true);
      }
    }, LOADING_DELAY_MS);

    void ensurePwaWasmRuntime({ forceReload: reloadNonce > 0 })
      .then(() => {
        if (cancelled) return;
        window.clearTimeout(hintTimer);
        setShowWasmLoadingHint(false);
        setWasmError(null);
        setWasmReady(true);
      })
      .catch((err: unknown) => {
        if (cancelled) return;
        window.clearTimeout(hintTimer);
        setShowWasmLoadingHint(false);
        setWasmReady(false);
        setWasmError(isStructuredAppError(err) ? err : makeWasmRuntimeUnavailableError());
      });

    return () => {
      cancelled = true;
      window.clearTimeout(hintTimer);
    };
  }, [needsPwaWasm, reloadNonce]);

  const handleReloadWasm = useCallback(() => {
    setReloadNonce((n) => n + 1);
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
          ) : wasmError ? (
            <main
              data-testid="wasm-bootstrap-error-shell"
              style={{
                minHeight: '100dvh',
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                padding: 'var(--space-6)',
                backgroundColor: 'var(--bg-surface)',
              }}
            >
              <div style={{ width: '100%', maxWidth: '520px' }}>
                <ErrorBanner
                  summary={wasmError.summary}
                  hostLabel={wasmError.hostId ?? '端到端加密运行时'}
                  recoveryLabel={wasmError.recovery.label}
                  onRecover={handleReloadWasm}
                  data-testid="wasm-runtime-error-banner"
                  data-error-code={wasmError.code}
                />
              </div>
            </main>
          ) : !wasmReady ? (
            <main
              data-testid="wasm-bootstrap-loading-shell"
              style={{
                minHeight: '100dvh',
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                padding: 'var(--space-6)',
                backgroundColor: 'var(--bg-surface)',
                color: 'var(--fg-secondary)',
                fontSize: 'var(--text-body)',
              }}
            >
              {showWasmLoadingHint ? (
                <span role="status" aria-live="polite">
                  正在初始化端到端加密运行时…
                </span>
              ) : null}
            </main>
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
