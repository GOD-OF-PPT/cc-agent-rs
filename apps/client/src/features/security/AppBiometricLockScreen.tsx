import { useCallback, useEffect, useRef, useState } from 'react';
import type { AppError } from '../../bridge/generated';
import { Badge, Button, ErrorBanner } from '../../design-system';
import {
  isStructuredWebAuthnError,
  makeWebAuthnVerificationFailedError,
  verifyLocalBiometricCredential,
} from './biometricVault';
import './BiometricLock.css';

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

export interface AppBiometricLockScreenProps {
  credentialId: string;
  authenticatorLabel: string;
  isOffline: boolean;
  /** Strictly neutral aggregate update count while locked (ZERO business plaintext titles/commands!). */
  backgroundUpdateCount?: number;
  onUnlocked: () => void;
  onResetLocalVault: () => void;
}

/**
 * Full-screen high-contrast privacy lock shield (`S-32` §二/§三/§四).
 *
 * Security & privacy invariants:
 * - Renders ZERO business plaintext (no task titles, project names, host aliases, commands, or logs).
 * - Blocks ALL global keyboard shortcuts (`⌘K`, `⌘⇧A`, `⌘↵`, `⌘B`, `⌘,`, `⌘N`, `Escape`) in capture phase.
 * - Mobile unlock button enforces `min-height: 48px` with zero `autoFocus`; bottom reset uses 3s `Arm-to-Confirm`.
 */
export function AppBiometricLockScreen({
  credentialId,
  authenticatorLabel,
  isOffline,
  backgroundUpdateCount = 0,
  onUnlocked,
  onResetLocalVault,
}: AppBiometricLockScreenProps) {
  const [phase, setPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [error, setError] = useState<AppError | null>(null);

  const runSeqRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    return () => {
      runSeqRef.current += 1;
      abortRef.current?.abort();
    };
  }, []);

  // Capture-phase keyboard barrier: prevent ANY background shortcut (`⌘K`, `⌘⇧A`, `⌘↵`, `Esc`) from leaking
  useEffect(() => {
    const onCaptureKeyDown = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.key === 'Escape') {
        event.preventDefault();
        event.stopImmediatePropagation();
        event.stopPropagation();
      }
    };
    window.addEventListener('keydown', onCaptureKeyDown, true);
    return () => {
      window.removeEventListener('keydown', onCaptureKeyDown, true);
    };
  }, []);

  const handleUnlock = useCallback(async () => {
    if (phase !== 'idle') return;
    const seq = ++runSeqRef.current;
    const controller = new AbortController();
    abortRef.current = controller;
    setError(null);
    setPhase('silent');

    const inlineTimer = window.setTimeout(() => {
      if (runSeqRef.current === seq) setPhase('inline');
    }, INLINE_PHASE_DELAY_MS);
    const stalledTimer = window.setTimeout(() => {
      if (runSeqRef.current === seq) setPhase('stalled');
    }, STALLED_ESCAPE_DELAY_MS);

    try {
      await verifyLocalBiometricCredential(credentialId, controller.signal);
      if (runSeqRef.current !== seq) return;
      setPhase('idle');
      abortRef.current = null;
      onUnlocked();
    } catch (err) {
      if (runSeqRef.current !== seq) return;
      setPhase('idle');
      abortRef.current = null;
      setError(isStructuredWebAuthnError(err) ? err : makeWebAuthnVerificationFailedError());
    } finally {
      window.clearTimeout(inlineTimer);
      window.clearTimeout(stalledTimer);
    }
  }, [credentialId, onUnlocked, phase]);

  const handleCancelStalledAndRetry = useCallback(() => {
    runSeqRef.current += 1;
    abortRef.current?.abort();
    abortRef.current = null;
    setPhase('idle');
    setError(null);
  }, []);

  return (
    <div
      className="cc-biometric-lock-screen"
      role="dialog"
      aria-modal="true"
      aria-labelledby="cc-biometric-lock-heading"
      data-testid="biometric-lock-screen"
    >
      <div className="cc-biometric-lock-card">
        <div className="cc-biometric-lock-icon" aria-hidden="true">
          <svg width="26" height="26" viewBox="0 0 24 24" fill="none">
            <rect
              x="4.5"
              y="10.5"
              width="15"
              height="10"
              rx="2.5"
              stroke="currentColor"
              strokeWidth="1.75"
            />
            <path
              d="M8 10.5V7.5a4 4 0 0 1 8 0v3"
              stroke="currentColor"
              strokeWidth="1.75"
              strokeLinecap="round"
            />
          </svg>
        </div>

        <div className="cc-biometric-lock-head">
          <h1 id="cc-biometric-lock-heading" className="cc-biometric-lock-title">
            应用已锁定 · 请验证身份后查看
          </h1>
          <p className="cc-biometric-lock-subtitle">
            工作台内容与审批上下文已安全隐藏，后台加密同步与未提交草稿持续保留。
          </p>
        </div>

        <div className="cc-biometric-lock-badges">
          <Badge tone="neutral">{authenticatorLabel}</Badge>
          {backgroundUpdateCount > 0 ? (
            <Badge tone="accent" numeric data-testid="biometric-lock-neutral-count">
              {`后台已同步 ${backgroundUpdateCount} 条更新`}
            </Badge>
          ) : null}
          {isOffline ? (
            <Badge tone="warning" dot data-testid="biometric-lock-offline-badge">
              宿主机离线 · 本机门禁离线可用
            </Badge>
          ) : null}
        </div>

        {isOffline ? (
          <div className="cc-biometric-lock-phase" role="status">
            宿主机离线，本机生物识别门禁照常工作，待发指令已暂存离线信箱
          </div>
        ) : null}

        {phase === 'inline' ? (
          <div
            className="cc-biometric-lock-phase"
            role="status"
            data-testid="biometric-unlock-phase-inline"
          >
            正在验证本机生物识别凭证…
          </div>
        ) : null}

        {phase === 'stalled' ? (
          <div
            className="cc-biometric-lock-phase cc-biometric-lock-phase--stalled"
            role="alert"
            data-testid="biometric-unlock-phase-stalled"
          >
            <span>等待系统生物识别响应已超过 5 s</span>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelStalledAndRetry}
              data-testid="biometric-unlock-stalled-cancel"
            >
              取消并重试验证
            </Button>
          </div>
        ) : null}

        {error ? (
          <div className="cc-biometric-lock-error-wrap">
            <ErrorBanner
              stacked
              summary={error.summary}
              recoveryLabel={error.recovery.label}
              onRecover={() => {
                if (error.code === 'WEBAUTHN_UNSUPPORTED') {
                  setError(null);
                } else {
                  void handleUnlock();
                }
              }}
              data-testid="biometric-lock-error-banner"
              data-error-code={error.code}
            />
          </div>
        ) : null}

        <div className="cc-biometric-lock-primary-actions">
          <Button
            variant="primary"
            size="md"
            className="cc-biometric-unlock-btn"
            loading={phase === 'silent' || phase === 'inline'}
            loadingDelayMs={INLINE_PHASE_DELAY_MS}
            loadingLabel="正在验证本机生物识别凭证…"
            disabled={phase !== 'idle'}
            onClick={() => {
              void handleUnlock();
            }}
            data-testid="biometric-unlock-btn"
          >
            使用 Face ID / 生物识别解锁
          </Button>
        </div>

        <div className="cc-biometric-lock-footer">
          <p className="cc-biometric-lock-escape-note">
            若系统通行密钥已被移除导致无法验证，可清除本机缓存并重新配对宿主机。
          </p>
          <Button
            variant="danger"
            size="md"
            className="cc-biometric-reset-btn"
            armToConfirm={{
              armedLabel: '再次点击确认清除本机缓存并重新配对',
              timeoutMs: 3000,
            }}
            onClick={onResetLocalVault}
            data-testid="biometric-reset-vault-btn"
          >
            清除本机缓存并重新配对
          </Button>
        </div>
      </div>
    </div>
  );
}
