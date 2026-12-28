import { useCallback, useEffect, useRef, useState } from 'react';
import type { AppError, ClientForm, PairingChallenge } from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import { Badge, Button, ErrorBanner, ResponsiveOverlay, TextField } from '../../design-system';
import {
  formatCountdownMmSs,
  formatSasCodeGrouped,
  validateDeviceAlias,
  validatePairingCodeOrUri,
} from './pairingValidation';

export interface PairingWizardOverlayProps {
  open: boolean;
  onClose: () => void;
  stalledThresholdMs?: number;
}

type WizardPhase = 'input' | 'connecting' | 'sas';

interface BarcodeDetectorLike {
  detect(source: HTMLVideoElement): Promise<Array<{ rawValue?: string }>>;
}

interface BarcodeDetectorCtor {
  new (options?: { formats?: string[] }): BarcodeDetectorLike;
}

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';

function isMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
}

function getBarcodeDetectorCtor(): BarcodeDetectorCtor | null {
  if (typeof window === 'undefined') return null;
  const candidate = (window as unknown as { BarcodeDetector?: BarcodeDetectorCtor })
    .BarcodeDetector;
  return typeof candidate === 'function' ? candidate : null;
}

function supportsLiveQrCameraScan(): boolean {
  if (typeof navigator === 'undefined') return false;
  return (
    getBarcodeDetectorCtor() !== null &&
    typeof navigator.mediaDevices?.getUserMedia === 'function'
  );
}

function defaultAliasFor(mobile: boolean): string {
  if (mobile) return 'iPhone · 主屏幕 PWA';
  if (typeof navigator !== 'undefined') {
    const ua = navigator.userAgent;
    if (/Windows/i.test(ua)) return 'Windows · 桌面原生端';
    if (/Linux/i.test(ua) && !/Android/i.test(ua)) return 'Linux · 桌面原生端';
  }
  return 'Mac · 桌面原生端';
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

function toAppError(err: unknown): AppError {
  if (isStructuredAppError(err)) return err;
  return {
    code: 'PAIRING_HOST_UNREACHABLE',
    hostId: null,
    harness: null,
    summary: '无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通',
    recovery: { kind: 'retry_pairing_connect', label: '重试连接' },
  };
}

export function PairingWizardOverlay({
  open,
  onClose,
  stalledThresholdMs = 5000,
}: PairingWizardOverlayProps) {
  const bridge = useClientBridge();
  const [mobile, setMobile] = useState<boolean>(isMobileViewport);
  const [phase, setPhase] = useState<WizardPhase>('input');
  const [codeOrUri, setCodeOrUri] = useState('');
  const [deviceAlias, setDeviceAlias] = useState<string>(() => defaultAliasFor(isMobileViewport()));
  const [codeTouched, setCodeTouched] = useState(false);
  const [aliasTouched, setAliasTouched] = useState(false);
  const [codeInlineError, setCodeInlineError] = useState<string | null>(null);
  const [aliasInlineError, setAliasInlineError] = useState<string | null>(null);
  const [stalled, setStalled] = useState(false);
  const [bannerError, setBannerError] = useState<AppError | null>(null);
  const [scanningCamera, setScanningCamera] = useState(false);
  const [scanNotice, setScanNotice] = useState<string | null>(null);
  const [challenge, setChallenge] = useState<PairingChallenge | null>(null);
  const [remainingMs, setRemainingMs] = useState<number>(0);

  const codeInputRef = useRef<HTMLInputElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const mediaStreamRef = useRef<MediaStream | null>(null);
  const scanRafRef = useRef<number | null>(null);
  const cameraScanSeqRef = useRef(0);
  const requestSeqRef = useRef(0);
  const stalledTimerRef = useRef<number | null>(null);
  const phaseRef = useRef<WizardPhase>('input');
  phaseRef.current = phase;

  const stopCameraScan = useCallback(() => {
    cameraScanSeqRef.current += 1;
    if (scanRafRef.current !== null) {
      window.cancelAnimationFrame(scanRafRef.current);
      scanRafRef.current = null;
    }
    if (mediaStreamRef.current) {
      for (const track of mediaStreamRef.current.getTracks()) {
        track.stop();
      }
      mediaStreamRef.current = null;
    }
    if (videoRef.current) {
      videoRef.current.srcObject = null;
    }
    setScanningCamera(false);
  }, []);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia(MOBILE_MEDIA_QUERY);
    const onChange = () => setMobile(mq.matches);
    onChange();
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const clearStalledTimer = useCallback(() => {
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
    setStalled(false);
  }, []);

  // Reset ephemeral state & release any camera stream when overlay closes
  useEffect(() => {
    if (!open) {
      stopCameraScan();
      clearStalledTimer();
      requestSeqRef.current += 1;
      setPhase('input');
      setCodeOrUri('');
      setDeviceAlias(defaultAliasFor(isMobileViewport()));
      setCodeTouched(false);
      setAliasTouched(false);
      setCodeInlineError(null);
      setAliasInlineError(null);
      setBannerError(null);
      setScanNotice(null);
      setChallenge(null);
      setRemainingMs(0);
    }
  }, [open, clearStalledTimer, stopCameraScan]);

  useEffect(() => {
    return () => {
      clearStalledTimer();
      stopCameraScan();
    };
  }, [clearStalledTimer, stopCameraScan]);

  // 200ms debounced inline preflight for pairing code/URI (Q4 / S-04 §3)
  useEffect(() => {
    if (!codeTouched) {
      setCodeInlineError(null);
      return;
    }
    const timer = window.setTimeout(() => {
      const result = validatePairingCodeOrUri(codeOrUri);
      setCodeInlineError(result.error);
    }, 200);
    return () => window.clearTimeout(timer);
  }, [codeOrUri, codeTouched]);

  // 200ms debounced inline preflight for device alias
  useEffect(() => {
    if (!aliasTouched) {
      setAliasInlineError(null);
      return;
    }
    const timer = window.setTimeout(() => {
      setAliasInlineError(validateDeviceAlias(deviceAlias));
    }, 200);
    return () => window.clearTimeout(timer);
  }, [deviceAlias, aliasTouched]);

  // Subscribe to Host SAS confirm / reject events while actively awaiting SAS
  useEffect(() => {
    if (!open) return;
    return bridge.subscribePairingEvents((event) => {
      if (phaseRef.current !== 'sas') return;
      if (event.type === 'sas_confirmed') {
        stopCameraScan();
        clearStalledTimer();
        setChallenge(null);
        setPhase('input');
        onClose();
      } else if (event.type === 'sas_rejected') {
        clearStalledTimer();
        setChallenge(null);
        setPhase('input');
        setCodeOrUri('');
        setCodeTouched(false);
        setBannerError({
          code: 'PAIRING_SAS_MISMATCH',
          hostId: challenge?.hostAlias ?? '目标宿主机',
          harness: null,
          summary: '安全指纹不匹配，已终止配对以防中间人拦截',
          recovery: { kind: 'restart_pairing', label: '重新扫码配对' },
        });
      }
    });
  }, [open, bridge, onClose, clearStalledTimer, stopCameraScan, challenge?.hostAlias]);

  // 5-minute SAS countdown ticker
  useEffect(() => {
    if (phase !== 'sas' || !challenge) return;
    const updateTick = () => {
      const left = Math.max(0, challenge.expiresAtMs - Date.now());
      setRemainingMs(left);
      if (left <= 0) {
        void bridge.abortPairingHandshake(challenge.pairingSessionId, 'user_cancelled');
        setChallenge(null);
        setPhase('input');
        setBannerError({
          code: 'PAIRING_TOKEN_EXPIRED',
          hostId: challenge.hostAlias,
          harness: null,
          summary: '配对码已失效（超 5 分钟或输错达上限），请在宿主机重新运行 cc-daemon pair',
          recovery: { kind: 'reenter_pairing_code', label: '重新输入配对码' },
        });
      }
    };
    updateTick();
    const interval = window.setInterval(updateTick, 500);
    return () => window.clearInterval(interval);
  }, [phase, challenge, bridge]);

  const codeCheck = validatePairingCodeOrUri(codeOrUri);
  const aliasErrorImmediate = validateDeviceAlias(deviceAlias);
  const canSubmit = codeCheck.valid && aliasErrorImmediate === null && phase === 'input';

  const submitDisabledReason = !codeCheck.valid
    ? '请输入 8 位短配对码或完整 cc-agent://pair 链接'
    : aliasErrorImmediate ?? undefined;

  const startHandshake = useCallback(async () => {
    if (!codeCheck.valid || aliasErrorImmediate !== null || phase !== 'input') return;

    stopCameraScan();
    const mySeq = ++requestSeqRef.current;
    setBannerError(null);
    setScanNotice(null);
    setPhase('connecting');
    clearStalledTimer();

    stalledTimerRef.current = window.setTimeout(() => {
      if (requestSeqRef.current === mySeq) {
        setStalled(true);
      }
    }, stalledThresholdMs);

    const clientForm: ClientForm = mobile ? 'mobile_pwa' : 'desktop_native';
    try {
      const nextChallenge = await bridge.startPairingHandshake(
        codeOrUri.trim(),
        deviceAlias.trim(),
        clientForm,
      );
      if (requestSeqRef.current !== mySeq) {
        void bridge
          .abortPairingHandshake(nextChallenge.pairingSessionId, 'user_cancelled')
          .catch(() => {});
        return;
      }
      clearStalledTimer();
      setChallenge(nextChallenge);
      setRemainingMs(Math.max(0, nextChallenge.expiresAtMs - Date.now()));
      setPhase('sas');
    } catch (err) {
      if (requestSeqRef.current !== mySeq) return;
      clearStalledTimer();
      setPhase('input');
      setBannerError(toAppError(err));
    }
  }, [
    codeCheck.valid,
    aliasErrorImmediate,
    phase,
    stopCameraScan,
    clearStalledTimer,
    stalledThresholdMs,
    mobile,
    bridge,
    codeOrUri,
    deviceAlias,
  ]);

  const handleCancelStalled = useCallback(() => {
    requestSeqRef.current += 1;
    clearStalledTimer();
    setPhase('input');
    window.requestAnimationFrame(() => {
      codeInputRef.current?.focus();
    });
  }, [clearStalledTimer]);

  const handleSasMismatchAbort = useCallback(async () => {
    const activeChallenge = challenge;
    try {
      if (activeChallenge) {
        await bridge.abortPairingHandshake(activeChallenge.pairingSessionId, 'sas_mismatch');
      }
    } catch {
      // Best-effort abort notification; local state MUST still exit SAS immediately
    } finally {
      setChallenge(null);
      setPhase('input');
      setCodeOrUri('');
      setCodeTouched(false);
      setBannerError({
        code: 'PAIRING_SAS_MISMATCH',
        hostId: activeChallenge?.hostAlias ?? '目标宿主机',
        harness: null,
        summary: '安全指纹不匹配，已终止配对以防中间人拦截',
        recovery: { kind: 'restart_pairing', label: '重新扫码配对' },
      });
    }
  }, [bridge, challenge]);

  const handleCancelPairing = useCallback(async () => {
    const activeChallenge = challenge;
    stopCameraScan();
    requestSeqRef.current += 1;
    clearStalledTimer();
    try {
      if (activeChallenge) {
        await bridge.abortPairingHandshake(activeChallenge.pairingSessionId, 'user_cancelled');
      }
    } catch {
      // Never leave overlay stuck open if abort RPC fails on network drop
    } finally {
      setChallenge(null);
      setPhase('input');
      onClose();
    }
  }, [bridge, challenge, clearStalledTimer, onClose, stopCameraScan]);

  const handleRecoverError = useCallback(() => {
    const kind = bannerError?.recovery.kind;
    setBannerError(null);
    if (kind === 'retry_pairing_connect') {
      void startHandshake();
      return;
    }
    window.requestAnimationFrame(() => {
      codeInputRef.current?.focus();
    });
  }, [bannerError, startHandshake]);

  const handleStartLiveCameraScan = useCallback(async () => {
    const DetectorCtor = getBarcodeDetectorCtor();
    if (!DetectorCtor || !navigator.mediaDevices?.getUserMedia) return;

    stopCameraScan();
    const myCameraSeq = ++cameraScanSeqRef.current;
    setScanNotice(null);
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: 'environment' },
      });
      if (cameraScanSeqRef.current !== myCameraSeq) {
        for (const track of stream.getTracks()) {
          track.stop();
        }
        return;
      }
      mediaStreamRef.current = stream;
      setScanningCamera(true);
      const detector = new DetectorCtor({ formats: ['qr_code'] });

      const tick = () => {
        const video = videoRef.current;
        if (cameraScanSeqRef.current !== myCameraSeq || !mediaStreamRef.current) return;
        if (video && video.srcObject !== mediaStreamRef.current) {
          video.srcObject = mediaStreamRef.current;
          void video.play?.();
        }
        if (video && video.readyState >= 2) {
          void detector
            .detect(video)
            .then((codes) => {
              if (cameraScanSeqRef.current !== myCameraSeq) return;
              const raw = codes.find((c) => typeof c.rawValue === 'string' && c.rawValue.trim())?.rawValue;
              if (raw && validatePairingCodeOrUri(raw).valid) {
                setCodeOrUri(raw.trim());
                setCodeTouched(true);
                stopCameraScan();
                return;
              }
              if (cameraScanSeqRef.current === myCameraSeq && mediaStreamRef.current) {
                scanRafRef.current = window.requestAnimationFrame(tick);
              }
            })
            .catch(() => {
              if (cameraScanSeqRef.current === myCameraSeq && mediaStreamRef.current) {
                scanRafRef.current = window.requestAnimationFrame(tick);
              }
            });
        } else if (cameraScanSeqRef.current === myCameraSeq && mediaStreamRef.current) {
          scanRafRef.current = window.requestAnimationFrame(tick);
        }
      };

      scanRafRef.current = window.requestAnimationFrame(tick);
    } catch {
      if (cameraScanSeqRef.current !== myCameraSeq) return;
      stopCameraScan();
      setScanNotice('未获得摄像头权限，已自动切换为粘贴配对链接或手动输入 8 位短码。');
    }
  }, [stopCameraScan]);

  const isDirty = phase === 'sas' || phase === 'connecting' || codeOrUri.trim().length > 0;
  const formattedSas = challenge ? formatSasCodeGrouped(challenge.sasCode) : '';
  const canUseCameraScan = mobile && supportsLiveQrCameraScan();

  return (
    <ResponsiveOverlay
      open={open}
      onClose={() => {
        void handleCancelPairing();
      }}
      title={phase === 'sas' ? '核对 6 位安全指纹（SAS）' : '配对宿主机'}
      altitude="overlay"
      desktopVariant="modal"
      isDirty={isDirty}
      dirtyConfirm={{
        message:
          phase === 'sas'
            ? '正在等待宿主机确认安全指纹，确定放弃本次配对吗？'
            : '当前已填写配对信息，确定放弃本次配对吗？',
        keepLabel: '继续配对',
        discardLabel: '放弃',
      }}
      data-testid="pairing-wizard-overlay"
    >
      {phase === 'sas' && challenge ? (
        <div className="cc-wizard-stack" data-testid="pairing-sas-step">
          <div className="cc-sas-card">
            <Badge tone="accent" dot>
              <span translate="no">{challenge.hostAlias}</span>
            </Badge>
            <div className="cc-sas-code" translate="no" data-testid="pairing-sas-code">
              {formattedSas}
            </div>
            <p className="cc-sas-instruction" data-testid="pairing-sas-instruction">
              请在宿主机终端确认相同指纹：
              <span className="cc-tabular-num" translate="no">
                {formattedSas}
              </span>
            </p>
            <div className="cc-sas-meta">
              <Badge tone="warning" dot numeric>
                <span data-testid="pairing-sas-countdown">
                  剩余有效期 {formatCountdownMmSs(remainingMs)}
                </span>
              </Badge>
              <span>等待宿主机终端人工确认…</span>
            </div>
          </div>

          <div className="cc-wizard-actions cc-wizard-actions--split">
            <Button
              variant="danger"
              size="md"
              onClick={() => {
                void handleSasMismatchAbort();
              }}
              data-testid="pairing-sas-mismatch-btn"
            >
              指纹不一致，中止配对
            </Button>
            <Button
              variant="secondary"
              size="md"
              onClick={() => {
                void handleCancelPairing();
              }}
              data-testid="pairing-sas-cancel-btn"
            >
              取消配对
            </Button>
          </div>
        </div>
      ) : (
        <div className="cc-wizard-stack" data-testid="pairing-input-step">
          <p className="cc-wizard-hint">
            在宿主机终端运行 <code className="cc-wizard-cmd" translate="no">cc-daemon pair</code>{' '}
            获取一次性二维码或 8 位短码（5 分钟有效，单次消费即焚）。
          </p>

          {bannerError ? (
            <ErrorBanner
              summary={bannerError.summary}
              hostLabel={bannerError.hostId ?? '目标宿主机'}
              recoveryLabel={bannerError.recovery.label}
              onRecover={handleRecoverError}
              data-testid="pairing-error-banner"
            />
          ) : null}

          <TextField
            label="8 位短配对码或 cc-agent://pair 链接"
            value={codeOrUri}
            onChange={(next) => {
              setCodeOrUri(next);
              setCodeTouched(true);
            }}
            onSubmit={() => {
              if (canSubmit) {
                void startHandshake();
              }
            }}
            placeholder="例如 4K9M-7P2X 或 cc-agent://pair?v=2&…"
            error={codeInlineError}
            monospace
            autoFocusDesktop
            disabled={phase === 'connecting'}
            inputRef={codeInputRef}
            data-testid="pairing-code-input"
          />

          <TextField
            label="当前设备别名"
            value={deviceAlias}
            onChange={(next) => {
              setDeviceAlias(next);
              setAliasTouched(true);
            }}
            onSubmit={() => {
              if (canSubmit) {
                void startHandshake();
              }
            }}
            placeholder="例如 Mac Studio · 桌面原生端"
            error={aliasInlineError}
            disabled={phase === 'connecting'}
            maxLength={48}
            data-testid="pairing-alias-input"
          />

          {canUseCameraScan ? (
            <div>
              {scanningCamera ? (
                <div className="cc-wizard-stack">
                  <video ref={videoRef} className="cc-qr-video" muted playsInline />
                  <Button
                    variant="secondary"
                    size="md"
                    onClick={stopCameraScan}
                    data-testid="pairing-stop-scan-btn"
                  >
                    关闭摄像头扫码
                  </Button>
                </div>
              ) : (
                <Button
                  variant="secondary"
                  size="md"
                  disabled={phase === 'connecting'}
                  onClick={() => {
                    void handleStartLiveCameraScan();
                  }}
                  data-testid="pairing-scan-qr-btn"
                >
                  使用摄像头扫码
                </Button>
              )}
            </div>
          ) : null}

          {scanNotice ? (
            <p className="cc-wizard-scan-notice" role="status" data-testid="pairing-scan-notice">
              {scanNotice}
            </p>
          ) : null}

          {stalled && phase === 'connecting' ? (
            <div className="cc-wizard-stalled" role="status" data-testid="pairing-stalled-escape">
              <span>端到端加密通道协商超过 5 秒，你可以随时取消并修改配对码，已填写内容将完整保留。</span>
              <div>
                <Button
                  variant="secondary"
                  size="md"
                  onClick={handleCancelStalled}
                  data-testid="pairing-cancel-stalled-btn"
                >
                  取消并修改配对码
                </Button>
              </div>
            </div>
          ) : null}

          <div className="cc-wizard-actions">
            <Button
              variant="secondary"
              size="md"
              onClick={() => {
                void handleCancelPairing();
              }}
              data-testid="pairing-close-btn"
            >
              取消配对
            </Button>
            <Button
              variant="primary"
              size="md"
              loading={phase === 'connecting'}
              loadingDelayMs={150}
              loadingLabel="正在协商端到端加密通道…"
              disabledReason={phase === 'input' ? submitDisabledReason : undefined}
              onClick={() => {
                void startHandshake();
              }}
              data-testid="pairing-submit-btn"
            >
              开始验证指纹
            </Button>
          </div>
        </div>
      )}
    </ResponsiveOverlay>
  );
}
