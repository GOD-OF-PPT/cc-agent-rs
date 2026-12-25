import { useCallback, useEffect, useRef, useState } from 'react';
import type { AppError } from '../../bridge/generated';
import { Badge, Button, ErrorBanner } from '../../design-system';
import {
  checkPlatformAuthenticatorSupported,
  isStructuredWebAuthnError,
  makeWebAuthnVerificationFailedError,
  registerLocalBiometricCredential,
  verifyLocalBiometricCredential,
  type BiometricAutoLockTimeoutSec,
  type BiometricLockConfig,
} from './biometricVault';
import './BiometricLock.css';

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

const TIMEOUT_OPTIONS: ReadonlyArray<{
  value: BiometricAutoLockTimeoutSec;
  label: string;
}> = [
  { value: 0, label: '切后台立即锁定' },
  { value: 60, label: '离开 1 分钟' },
  { value: 300, label: '离开 5 分钟' },
];

export interface BiometricLockSettingsSectionProps {
  config: BiometricLockConfig;
  isOffline: boolean;
  onChangeConfig: (next: BiometricLockConfig) => void;
  onLockNow: () => void;
}

/**
 * Client-Local WebAuthn / Face ID Biometric Lock Gate settings (`S-32` §二/§三/§五).
 * Strictly local (`localStorage` / `pinned_vault`), zero network writes, zero Host SSoT `isDirty`.
 */
export function BiometricLockSettingsSection({
  config,
  isOffline,
  onChangeConfig,
  onLockNow,
}: BiometricLockSettingsSectionProps) {
  const [supported, setSupported] = useState<boolean | null>(null);
  const [phase, setPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [pendingAction, setPendingAction] = useState<'enable' | 'disable' | null>(null);
  const [error, setError] = useState<AppError | null>(null);

  const runSeqRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    let active = true;
    void checkPlatformAuthenticatorSupported().then((ok) => {
      if (active) setSupported(ok);
    });
    return () => {
      active = false;
      runSeqRef.current += 1;
      abortRef.current?.abort();
    };
  }, []);

  const cancelPending = useCallback(() => {
    runSeqRef.current += 1;
    abortRef.current?.abort();
    abortRef.current = null;
    setPhase('idle');
    setPendingAction(null);
  }, []);

  const handleToggleBiometric = useCallback(
    async (action: 'enable' | 'disable') => {
      if (supported === false || phase !== 'idle') return;
      const seq = ++runSeqRef.current;
      const controller = new AbortController();
      abortRef.current = controller;
      setError(null);
      setPendingAction(action);
      setPhase('silent');

      const inlineTimer = window.setTimeout(() => {
        if (runSeqRef.current === seq) setPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const stalledTimer = window.setTimeout(() => {
        if (runSeqRef.current === seq) setPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        if (action === 'enable') {
          const registered = await registerLocalBiometricCredential(controller.signal);
          if (runSeqRef.current !== seq) return;
          onChangeConfig({
            ...config,
            enabled: true,
            credentialId: registered.credentialId,
            registeredAtMs: Date.now(),
            authenticatorLabel: registered.authenticatorLabel,
          });
        } else {
          const credId = config.credentialId;
          if (credId) {
            await verifyLocalBiometricCredential(credId, controller.signal);
          }
          if (runSeqRef.current !== seq) return;
          onChangeConfig({
            ...config,
            enabled: false,
            credentialId: null,
            registeredAtMs: null,
          });
        }
        if (runSeqRef.current === seq) {
          setPhase('idle');
          setPendingAction(null);
          abortRef.current = null;
        }
      } catch (err) {
        if (runSeqRef.current !== seq) return;
        setPhase('idle');
        setPendingAction(null);
        abortRef.current = null;
        setError(isStructuredWebAuthnError(err) ? err : makeWebAuthnVerificationFailedError());
      } finally {
        window.clearTimeout(inlineTimer);
        window.clearTimeout(stalledTimer);
      }
    },
    [config, onChangeConfig, phase, supported],
  );

  const handleTimeoutChange = useCallback(
    (timeoutSec: BiometricAutoLockTimeoutSec) => {
      if (!config.enabled) return;
      onChangeConfig({
        ...config,
        timeoutSec,
      });
    },
    [config, onChangeConfig],
  );

  const isUnsupported = supported === false;

  return (
    <div
      className="cc-biometric-settings"
      data-testid="settings-section-biometric-lock"
      data-client-local="true"
    >
      <div className="cc-biometric-settings-head">
        <div className="cc-biometric-settings-title-wrap">
          <span className="cc-biometric-settings-title">本机安全与 Face ID 门禁</span>
          <Badge tone="neutral">Client-Local</Badge>
          {config.enabled ? (
            <Badge tone="success" dot data-testid="biometric-enabled-badge">
              已启用本机门禁
            </Badge>
          ) : isUnsupported ? (
            <Badge tone="warning" dot data-testid="biometric-unsupported-badge">
              环境不支持
            </Badge>
          ) : (
            <Badge tone="neutral" data-testid="biometric-disabled-badge">
              未启用
            </Badge>
          )}
        </div>
      </div>

      <p className="cc-biometric-settings-desc">
        仅对当前设备生效，不同步至宿主机。开启后，切后台或超过空闲时长返回时需验证本机 Face ID /
        Touch ID 解锁（仅本机生效）。
      </p>

      {isOffline ? (
        <div
          className="cc-biometric-status-bar cc-biometric-status-bar--warning"
          role="status"
          data-testid="biometric-offline-note"
        >
          <span>宿主机离线，本机生物识别门禁照常工作，待发指令已暂存离线信箱</span>
        </div>
      ) : null}

      {isUnsupported ? (
        <div
          className="cc-biometric-status-bar cc-biometric-status-bar--warning"
          role="status"
          data-testid="biometric-unsupported-notice"
        >
          <span>当前浏览器环境不支持本机 WebAuthn 生物识别认证器</span>
        </div>
      ) : null}

      {error ? (
        <ErrorBanner
          stacked
          summary={error.summary}
          recoveryLabel={error.recovery.label}
          onRecover={() => {
            if (error.code === 'WEBAUTHN_UNSUPPORTED') {
              setError(null);
            } else {
              void handleToggleBiometric(config.enabled ? 'disable' : 'enable');
            }
          }}
          data-testid="biometric-settings-error-banner"
          data-error-code={error.code}
        />
      ) : null}

      {phase === 'inline' ? (
        <div
          className="cc-biometric-status-bar"
          role="status"
          data-testid="biometric-settings-phase-inline"
        >
          <span>正在等待系统 Face ID / 生物识别验证…</span>
        </div>
      ) : null}

      {phase === 'stalled' ? (
        <div
          className="cc-biometric-status-bar cc-biometric-status-bar--warning"
          role="alert"
          data-testid="biometric-settings-phase-stalled"
        >
          <span>生物识别验证等待较久（已超过 5 s），可取消并恢复原开关态</span>
          <Button
            variant="secondary"
            size="sm"
            onClick={cancelPending}
            data-testid="biometric-settings-cancel-stalled-btn"
          >
            取消并恢复原开关态
          </Button>
        </div>
      ) : null}

      {config.enabled ? (
        <>
          <div
            className="cc-biometric-status-bar cc-biometric-status-bar--ready"
            data-testid="biometric-bound-passkey-bar"
          >
            <span>
              已绑定本机平台通行密钥（{config.authenticatorLabel}），凭证仅保存在当前设备本地保险库
            </span>
          </div>

          <div className="cc-biometric-timeout-group">
            <span className="cc-biometric-timeout-label">空闲自动锁定超时策略</span>
            <div
              className="cc-biometric-timeout-radios"
              role="radiogroup"
              aria-label="空闲自动锁定超时策略"
              data-testid="biometric-timeout-radiogroup"
            >
              {TIMEOUT_OPTIONS.map((opt) => (
                <Button
                  key={opt.value}
                  variant="secondary"
                  size="sm"
                  role="radio"
                  aria-checked={config.timeoutSec === opt.value}
                  className={
                    config.timeoutSec === opt.value ? 'cc-biometric-choice--active' : undefined
                  }
                  onClick={() => handleTimeoutChange(opt.value)}
                  data-testid={`biometric-timeout-${opt.value}`}
                >
                  {opt.label}
                </Button>
              ))}
            </div>
          </div>

          <div className="cc-biometric-actions">
            <Button
              variant="primary"
              size="md"
              disabled={phase !== 'idle'}
              onClick={onLockNow}
              data-testid="biometric-lock-now-btn"
            >
              立即锁定验证
            </Button>
            <Button
              variant="secondary"
              size="md"
              loading={pendingAction === 'disable' && (phase === 'silent' || phase === 'inline')}
              loadingDelayMs={INLINE_PHASE_DELAY_MS}
              loadingLabel="正在验证身份以关闭…"
              disabled={isUnsupported || phase !== 'idle'}
              disabledReason={
                isUnsupported
                  ? '当前浏览器环境不支持本机 WebAuthn 生物识别认证器'
                  : undefined
              }
              onClick={() => {
                void handleToggleBiometric('disable');
              }}
              data-testid="biometric-disable-btn"
            >
              关闭 Face ID 锁屏
            </Button>
          </div>
        </>
      ) : (
        <div className="cc-biometric-actions">
          <Button
            variant="primary"
            size="md"
            loading={pendingAction === 'enable' && (phase === 'silent' || phase === 'inline')}
            loadingDelayMs={INLINE_PHASE_DELAY_MS}
            loadingLabel="正在等待系统 Face ID / 生物识别验证…"
            disabled={isUnsupported || phase !== 'idle'}
            disabledReason={
              isUnsupported
                ? '当前浏览器环境不支持本机 WebAuthn 生物识别认证器'
                : undefined
            }
            onClick={() => {
              void handleToggleBiometric('enable');
            }}
            data-testid="biometric-enable-btn"
          >
            启用 Face ID / 生物识别锁屏
          </Button>
        </div>
      )}
    </div>
  );
}
