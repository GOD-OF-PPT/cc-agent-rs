import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  SecurityCheckItem,
  SecurityCheckStatus,
  SecurityPostureReport,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  Skeleton,
} from '../../design-system';

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

export interface SecurityPostureSectionProps {
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  report: SecurityPostureReport | null;
  loading: boolean;
  error: AppError | null;
  onRunAudit: () => Promise<SecurityPostureReport | void>;
  onTightenPermissions: () => Promise<SecurityPostureReport | void>;
  onOpenAuthorizedDevices?: () => void;
  onOpenUpgradeGuide?: () => void;
}

type AsyncPhase = 'idle' | 'silent' | 'inline' | 'stalled';

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function formatCheckedAt(tsMs: number): string {
  if (!tsMs) return '尚未核验';
  try {
    return new Date(tsMs).toLocaleTimeString('zh-CN', {
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
      hour12: false,
    });
  } catch {
    return String(tsMs);
  }
}

async function copyTextWithFallback(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fallback below
    }
  }
  if (typeof document === 'undefined') return false;
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', 'true');
    ta.className = 'cc-sr-only';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

function badgeForCheck(status: SecurityCheckStatus): {
  tone: 'success' | 'warning' | 'danger';
  label: string;
} {
  if (status === 'pass') {
    return { tone: 'success', label: '通过' };
  }
  if (status === 'warn') {
    return { tone: 'warning', label: '建议收紧权限' };
  }
  return { tone: 'danger', label: '异常' };
}

function defaultRemediationCommand(report: SecurityPostureReport | null): string {
  const path = report?.dataDirPath || '~/.cc-agent-rs';
  const fromCheck = report?.checks.find((c) => c.remediationCmd)?.remediationCmd;
  if (fromCheck) return fromCheck;
  if (path.includes('\\') || /^[A-Za-z]:/.test(path)) {
    return `icacls "${path}" /inheritance:r /grant:r "%USERNAME%:(OI)(CI)F"`;
  }
  return `chmod 700 "${path}" && chmod 600 "${path}"/*`;
}

export function SecurityPostureSection({
  host,
  snapshot,
  report,
  loading,
  error,
  onRunAudit,
  onTightenPermissions,
  onOpenAuthorizedDevices,
  onOpenUpgradeGuide,
}: SecurityPostureSectionProps) {
  const [auditPhase, setAuditPhase] = useState<AsyncPhase>('idle');
  const [tightenPhase, setTightenPhase] = useState<AsyncPhase>('idle');
  const [localError, setLocalError] = useState<AppError | null>(null);
  const [tightenSuccessNotice, setTightenSuccessNotice] = useState<string | null>(null);
  const [copiedCmd, setCopiedCmd] = useState<boolean>(false);
  const [manualCopyCmd, setManualCopyCmd] = useState<string | null>(null);

  const auditSeqRef = useRef(0);
  const tightenSeqRef = useRef(0);
  const timersRef = useRef<number[]>([]);
  const copyTimerRef = useRef<number | null>(null);

  const clearTimers = useCallback(() => {
    for (const id of timersRef.current) {
      window.clearTimeout(id);
    }
    timersRef.current = [];
  }, []);

  const clearCopyTimer = useCallback(() => {
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      auditSeqRef.current += 1;
      tightenSeqRef.current += 1;
      clearTimers();
      clearCopyTimer();
    };
  }, [clearTimers, clearCopyTimer]);

  // Reset transient notices when switching host
  const hostId = host?.hostId ?? null;
  useEffect(() => {
    auditSeqRef.current += 1;
    tightenSeqRef.current += 1;
    clearTimers();
    clearCopyTimer();
    setAuditPhase('idle');
    setTightenPhase('idle');
    setLocalError(null);
    setTightenSuccessNotice(null);
    setCopiedCmd(false);
    setManualCopyCmd(null);
  }, [hostId, clearTimers, clearCopyTimer]);

  const isIncompatibleMajor = snapshot?.phase === 'incompatible_major';
  const isOffline =
    !isIncompatibleMajor &&
    (snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline');

  const guardDisabledReason = isIncompatibleMajor
    ? '宿主机主版本不兼容，请先升级两端后再执行安全基线核验'
    : isOffline
      ? '宿主机离线，恢复在线后可执行实时安全基线核验'
      : undefined;

  const isBusy = auditPhase !== 'idle' || tightenPhase !== 'idle';
  const effectiveError = localError ?? error;
  const remediationCmd = defaultRemediationCommand(report);

  const handleCopyRemediation = useCallback(async () => {
    const ok = await copyTextWithFallback(remediationCmd);
    if (ok) {
      clearCopyTimer();
      setCopiedCmd(true);
      setManualCopyCmd(null);
      copyTimerRef.current = window.setTimeout(() => {
        copyTimerRef.current = null;
        setCopiedCmd(false);
      }, 2_000);
    } else {
      setManualCopyCmd(remediationCmd);
    }
  }, [remediationCmd, clearCopyTimer]);

  const handleRunAudit = useCallback(
    async (force = false) => {
      if (guardDisabledReason || (!force && isBusy)) return;
      const seq = ++auditSeqRef.current;
      clearTimers();
      clearCopyTimer();
      setCopiedCmd(false);
      setLocalError(null);
      setTightenSuccessNotice(null);
      setManualCopyCmd(null);
      setAuditPhase('silent');

      const tInline = window.setTimeout(() => {
        if (auditSeqRef.current === seq) setAuditPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const tStalled = window.setTimeout(() => {
        if (auditSeqRef.current === seq) setAuditPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);
      timersRef.current.push(tInline, tStalled);

      try {
        await onRunAudit();
        if (auditSeqRef.current !== seq) return;
        clearTimers();
        setAuditPhase('idle');
      } catch (err) {
        if (auditSeqRef.current !== seq) return;
        clearTimers();
        setAuditPhase('idle');
        if (isStructuredAppError(err)) {
          setLocalError(err);
        } else {
          setLocalError({
            code: 'PAIRING_HOST_UNREACHABLE',
            hostId: host?.alias ?? host?.hostId ?? null,
            harness: null,
            summary: '执行宿主机安全基线自检失败，请确认宿主机在线后重试',
            recovery: { kind: 'retry_security_audit', label: '重试自检' },
          });
        }
      }
    },
    [guardDisabledReason, isBusy, clearTimers, clearCopyTimer, onRunAudit, host],
  );

  const handleCancelAuditWait = useCallback(() => {
    auditSeqRef.current += 1;
    clearTimers();
    setAuditPhase('idle');
  }, [clearTimers]);

  const handleTightenPermissions = useCallback(async () => {
    if (guardDisabledReason || isBusy) return;
    const seq = ++tightenSeqRef.current;
    clearTimers();
    clearCopyTimer();
    setCopiedCmd(false);
    setLocalError(null);
    setTightenSuccessNotice(null);
    setManualCopyCmd(null);
    setTightenPhase('silent');

    const tInline = window.setTimeout(() => {
      if (tightenSeqRef.current === seq) setTightenPhase('inline');
    }, INLINE_PHASE_DELAY_MS);
    const tStalled = window.setTimeout(() => {
      if (tightenSeqRef.current === seq) setTightenPhase('stalled');
    }, STALLED_ESCAPE_DELAY_MS);
    timersRef.current.push(tInline, tStalled);

    try {
      await onTightenPermissions();
      if (tightenSeqRef.current !== seq) return;
      clearTimers();
      setTightenPhase('idle');
      setTightenSuccessNotice(
        '已将本地数据目录收紧为用户独占权限（Unix 0700/0600 或 Win11 独占 ACL）',
      );
    } catch (err) {
      if (tightenSeqRef.current !== seq) return;
      clearTimers();
      setTightenPhase('idle');
      if (isStructuredAppError(err)) {
        setLocalError(err);
      } else {
        setLocalError({
          code: 'DATA_DIR_CHMOD_FAILED',
          hostId: host?.alias ?? host?.hostId ?? null,
          harness: null,
          summary: '无法自动修改数据目录权限，请在宿主机终端执行推荐修正命令后重检',
          recovery: { kind: 'copy_remediation_command', label: '复制修正命令' },
        });
      }
    }
  }, [guardDisabledReason, isBusy, clearTimers, clearCopyTimer, onTightenPermissions, host]);

  const handleCancelTightenWait = useCallback(() => {
    tightenSeqRef.current += 1;
    clearTimers();
    setTightenPhase('idle');
  }, [clearTimers]);

  const hasReport = Boolean(report && report.checkedAtMs > 0 && report.checks.length > 0);
  const allPassed = Boolean(
    hasReport &&
      report &&
      report.passedCount === report.totalCount &&
      report.dataDirPermissionsTight &&
      !report.checks.some((c) => c.status !== 'pass'),
  );
  const hasFailure = Boolean(report?.checks.some((c) => c.status === 'fail'));
  const showChmodErrorBanner = effectiveError?.code === 'DATA_DIR_CHMOD_FAILED';

  return (
    <div
      className="cc-security-posture-root"
      data-testid="security-posture-section"
      aria-label="宿主机安全基线自检"
    >
      {isIncompatibleMajor ? (
        <div
          className="cc-security-notice cc-security-notice--warning"
          role="status"
          data-testid="security-incompatible-banner"
        >
          <span className="cc-security-notice-text">
            宿主机主版本不兼容，请先升级两端后再执行安全基线核验
          </span>
          {onOpenUpgradeGuide ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={onOpenUpgradeGuide}
              data-testid="security-open-upgrade-guide-btn"
            >
              查看升级指引
            </Button>
          ) : null}
        </div>
      ) : null}

      {isOffline ? (
        <div
          className="cc-security-notice cc-security-notice--muted"
          role="status"
          data-testid="security-offline-banner"
        >
          <span className="cc-security-notice-text">
            宿主机离线，当前展示上次核验缓存（恢复在线后可重新执行自检）
          </span>
        </div>
      ) : null}

      {effectiveError ? (
        <div className="cc-security-error-wrap" data-testid="security-error-region">
          <ErrorBanner
            stacked
            summary={
              showChmodErrorBanner
                ? '无法自动修改数据目录权限，请在宿主机终端执行推荐修正命令后重检'
                : effectiveError.summary
            }
            hostLabel={effectiveError.hostId ?? host?.alias ?? undefined}
            recoveryLabel={
              showChmodErrorBanner
                ? copiedCmd
                  ? '已复制修正命令'
                  : '复制修正命令'
                : effectiveError.recovery.label || '重试自检'
            }
            onRecover={() => {
              if (showChmodErrorBanner) {
                void handleCopyRemediation();
              } else {
                void handleRunAudit();
              }
            }}
            data-testid="security-error-banner"
          />
          {showChmodErrorBanner ? (
            <div className="cc-security-remediation-box" data-testid="security-remediation-box">
              <div className="cc-security-remediation-label">宿主机手动修正命令</div>
              <code className="cc-security-remediation-code" translate="no">
                {remediationCmd}
              </code>
              {manualCopyCmd ? (
                <div className="cc-security-manual-copy-hint" role="status">
                  浏览器剪贴板受限，请手动选中上方命令复制执行。
                </div>
              ) : null}
            </div>
          ) : null}
        </div>
      ) : null}

      {tightenSuccessNotice ? (
        <div
          className="cc-security-notice cc-security-notice--success"
          role="status"
          data-testid="security-tighten-success-banner"
        >
          <span className="cc-security-notice-text">{tightenSuccessNotice}</span>
        </div>
      ) : null}

      {auditPhase === 'inline' || tightenPhase === 'inline' ? (
        <div className="cc-security-phase-row" role="status" data-testid="security-inline-phase">
          <span>
            {tightenPhase === 'inline'
              ? '正在收紧本地数据目录权限至用户独占…'
              : '正在核验宿主机安全基线与文件权限…'}
          </span>
        </div>
      ) : null}

      {auditPhase === 'stalled' ? (
        <div className="cc-security-stalled-row" role="status" data-testid="security-stalled-escape">
          <span>安全基线核验耗时较长，可取消并保留上次核验缓存或立即重试。</span>
          <div className="cc-security-stalled-actions">
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelAuditWait}
              data-testid="security-cancel-wait-btn"
            >
              取消并保留上次核验缓存
            </Button>
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                handleCancelAuditWait();
                void handleRunAudit(true);
              }}
              data-testid="security-retry-audit-btn"
            >
              重试自检
            </Button>
          </div>
        </div>
      ) : null}

      {tightenPhase === 'stalled' ? (
        <div className="cc-security-stalled-row" role="status" data-testid="security-tighten-stalled">
          <span>收紧本地数据目录权限耗时较长，可取消等待或复制终端命令手动修正。</span>
          <div className="cc-security-stalled-actions">
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelTightenWait}
              data-testid="security-cancel-tighten-btn"
            >
              取消等待
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                void handleCopyRemediation();
              }}
              data-testid="security-stalled-copy-cmd-btn"
            >
              复制修正命令
            </Button>
          </div>
        </div>
      ) : null}

      {loading && !hasReport ? (
        <div className="cc-security-skeleton-stack" data-testid="security-loading-skeleton">
          <Skeleton rows={4} label="正在核验宿主机安全基线与文件权限…" />
        </div>
      ) : !hasReport ? (
        <div className="cc-security-empty-wrap" data-testid="security-empty-state">
          <EmptyState
            title="尚未执行安全基线自检"
            description="点击立即核验宿主机安全护栏、脱敏引擎、目录权限与设备授权状态"
          />
          <div className="cc-security-empty-action">
            <Button
              variant="primary"
              size="md"
              disabledReason={guardDisabledReason}
              disabled={isBusy}
              onClick={() => {
                void handleRunAudit();
              }}
              data-testid="security-run-initial-btn"
            >
              运行安全基线自检
            </Button>
          </div>
        </div>
      ) : (
        <>
          <div className="cc-security-header" data-testid="security-summary-header">
            <div className="cc-security-header-meta">
              <div className="cc-security-header-title-row">
                <h3 className="cc-security-heading">宿主机安全基线自检</h3>
                {allPassed ? (
                  <Badge tone="success" numeric data-testid="security-summary-badge">
                    {`安全基线已通过 (${report!.passedCount}/${report!.totalCount})`}
                  </Badge>
                ) : hasFailure ? (
                  <Badge tone="danger" numeric data-testid="security-summary-badge">
                    {`存在安全告警 (${report!.passedCount}/${report!.totalCount})`}
                  </Badge>
                ) : (
                  <Badge tone="warning" data-testid="security-summary-badge">
                    建议收紧权限
                  </Badge>
                )}
              </div>
              <p className="cc-security-summary-copy" data-testid="security-summary-copy">
                {allPassed
                  ? `${report!.passedCount}/${report!.totalCount} 项宿主机安全基线核验通过（第 0 层护栏已强制启用）`
                  : `已完成 ${report!.totalCount} 项宿主机安全体征核验，通过 ${report!.passedCount}/${report!.totalCount} 项`}
              </p>
              <div className="cc-security-meta-line">
                <span className="cc-security-meta-stat" data-testid="security-checked-at">
                  {`上次核验：${formatCheckedAt(report!.checkedAtMs)}`}
                </span>
                <span className="cc-security-meta-sep" aria-hidden="true">
                  ·
                </span>
                <span className="cc-security-meta-stat" data-testid="security-device-counts">
                  {`活跃设备 ${report!.activeDeviceCount} · 已吊销 ${report!.revokedDeviceCount}`}
                </span>
              </div>
            </div>

            <div className="cc-security-header-actions">
              <Button
                variant="secondary"
                size="sm"
                disabledReason={guardDisabledReason}
                disabled={isBusy}
                onClick={() => {
                  void handleRunAudit();
                }}
                data-testid="security-rerun-btn"
              >
                重新运行安全基线自检
              </Button>
            </div>
          </div>

          <ul className="cc-security-checks-grid" role="list" data-testid="security-checks-list">
            {report!.checks.map((item: SecurityCheckItem) => {
              const badge = badgeForCheck(item.status);
              const isPermCard = item.id === 'data_dir_permissions';
              const isDevicesCard = item.id === 'authorized_devices_audit';
              const showTightenButton = isPermCard && !report!.dataDirPermissionsTight;

              return (
                <li
                  key={item.id}
                  className={`cc-security-check-card cc-security-check-card--${item.status}`}
                  data-testid={`security-check-${item.id}`}
                >
                  <div className="cc-security-check-top">
                    <span className="cc-security-check-title">{item.title}</span>
                    <Badge tone={badge.tone} data-testid={`security-check-badge-${item.id}`}>
                      {badge.label}
                    </Badge>
                  </div>

                  <p className="cc-security-check-detail">{item.detail}</p>

                  {isPermCard ? (
                    <div className="cc-security-path-row" data-testid="security-data-dir-path">
                      <span className="cc-security-path-label">数据目录</span>
                      <span className="cc-security-path-value" translate="no">
                        <MiddleTruncate text={report!.dataDirPath} />
                      </span>
                    </div>
                  ) : null}

                  {showTightenButton ? (
                    <div className="cc-security-card-actions">
                      <Button
                        variant="primary"
                        size="sm"
                        disabledReason={guardDisabledReason}
                        disabled={isBusy}
                        onClick={() => {
                          void handleTightenPermissions();
                        }}
                        data-testid="security-tighten-permissions-btn"
                      >
                        一键收紧目录权限
                      </Button>
                    </div>
                  ) : null}

                  {isDevicesCard && onOpenAuthorizedDevices ? (
                    <div className="cc-security-card-actions">
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={onOpenAuthorizedDevices}
                        data-testid="security-open-devices-btn"
                      >
                        管理已授权与已吊销设备
                      </Button>
                    </div>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </>
      )}
    </div>
  );
}
