import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  BurnInCutoverReport,
  HostConnectionSnapshot,
  HostSummary,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  Skeleton,
  TextField,
} from '../../design-system';
import {
  REQUIRED_BURNIN_DAYS,
  SUPPORT_CONTACT_EMAIL,
  buildCutoverRetirementMarkdown,
  computeChecklistDigestHex,
} from './cutoverMarkdown';
import './Cutover.css';

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

type AsyncPhase = 'idle' | 'silent' | 'inline' | 'stalled';

export interface CutoverReadinessPanelProps {
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  report: BurnInCutoverReport | null;
  loading: boolean;
  error: AppError | null;
  onRefreshReport: () => Promise<BurnInCutoverReport | void>;
  onRecordCutoverSignOff: (
    checklistDigestBlake3: string,
    note: string | null,
  ) => Promise<BurnInCutoverReport | void>;
  onOpenV1Import?: () => void;
  onOpenUpgradeGuide?: () => void;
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

function formatTimestamp(tsMs: number | null): string {
  if (!tsMs) return '尚未生成';
  try {
    return new Date(tsMs).toLocaleString('zh-CN', {
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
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

export function CutoverReadinessPanel({
  host,
  snapshot,
  report,
  loading,
  error,
  onRefreshReport,
  onRecordCutoverSignOff,
  onOpenV1Import,
  onOpenUpgradeGuide,
}: CutoverReadinessPanelProps) {
  const hostId = host?.hostId ?? null;

  const [refreshPhase, setRefreshPhase] = useState<AsyncPhase>('idle');
  const [signOffPhase, setSignOffPhase] = useState<AsyncPhase>('idle');
  const [localError, setLocalError] = useState<AppError | null>(null);
  const [signOffNote, setSignOffNote] = useState<string>('');
  const [signOffSuccessNotice, setSignOffSuccessNotice] = useState<boolean>(false);
  const [copiedMarkdown, setCopiedMarkdown] = useState<boolean>(false);
  const [manualCopyMarkdown, setManualCopyMarkdown] = useState<string | null>(null);

  const rootRef = useRef<HTMLDivElement | null>(null);
  const refreshSeqRef = useRef(0);
  const signOffSeqRef = useRef(0);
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
      refreshSeqRef.current += 1;
      signOffSeqRef.current += 1;
      clearTimers();
      clearCopyTimer();
    };
  }, [clearTimers, clearCopyTimer]);

  // Reset host-scoped transient UI notices on host switch
  useEffect(() => {
    refreshSeqRef.current += 1;
    signOffSeqRef.current += 1;
    clearTimers();
    clearCopyTimer();
    setRefreshPhase('idle');
    setSignOffPhase('idle');
    setLocalError(null);
    setSignOffNote('');
    setSignOffSuccessNotice(false);
    setCopiedMarkdown(false);
    setManualCopyMarkdown(null);
  }, [hostId, clearTimers, clearCopyTimer]);

  const isIncompatibleMajor = snapshot?.phase === 'incompatible_major';
  const isOffline =
    !isIncompatibleMajor &&
    (snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline');

  const isBusy = refreshPhase !== 'idle' || signOffPhase !== 'idle';
  const effectiveError = localError ?? error;

  const hasReport = Boolean(
    report && report.generatedAtMs > 0 && report.metrics.length > 0,
  );
  const passedMetricsCount = useMemo(
    () => (report ? report.metrics.filter((m) => m.passed).length : 0),
    [report],
  );
  const totalMetricsCount = report?.metrics.length ?? 13;
  const passedGasCount = useMemo(
    () => (report ? report.goldenScenarios.filter((g) => g.passed).length : 0),
    [report],
  );
  const totalGasCount = report?.goldenScenarios.length ?? 4;
  const isSignedOff = Boolean(report?.signedOffAtMs);

  const scrollToFirstFailedGate = useCallback(() => {
    const el = rootRef.current?.querySelector<HTMLElement>('[data-gate-failed="true"]');
    el?.scrollIntoView?.({ block: 'center' });
  }, []);

  const handleRefresh = useCallback(
    async (force = false) => {
      if (isOffline || isIncompatibleMajor) return;
      if (!force && isBusy) return;
      const seq = ++refreshSeqRef.current;
      clearTimers();
      clearCopyTimer();
      setCopiedMarkdown(false);
      setManualCopyMarkdown(null);
      setLocalError(null);
      setRefreshPhase('silent');

      const tInline = window.setTimeout(() => {
        if (refreshSeqRef.current === seq) setRefreshPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const tStalled = window.setTimeout(() => {
        if (refreshSeqRef.current === seq) setRefreshPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);
      timersRef.current.push(tInline, tStalled);

      try {
        await onRefreshReport();
        if (refreshSeqRef.current !== seq) return;
        clearTimers();
        setRefreshPhase('idle');
      } catch (err) {
        if (refreshSeqRef.current !== seq) return;
        clearTimers();
        setRefreshPhase('idle');
        if (isStructuredAppError(err)) {
          setLocalError(err);
        } else {
          setLocalError({
            code: 'PAIRING_HOST_UNREACHABLE',
            hostId: host?.alias ?? host?.hostId ?? null,
            harness: null,
            summary: '刷新 7 天影子压测遥测失败，请确认宿主机在线后重试',
            recovery: { kind: 'retry_burnin_refresh', label: '重试刷新' },
          });
        }
      }
    },
    [
      isOffline,
      isIncompatibleMajor,
      isBusy,
      clearTimers,
      clearCopyTimer,
      onRefreshReport,
      host,
    ],
  );

  const handleCancelRefreshWait = useCallback(() => {
    refreshSeqRef.current += 1;
    clearTimers();
    setRefreshPhase('idle');
  }, [clearTimers]);

  const handleCopyMarkdown = useCallback(async () => {
    if (!report) return;
    const md = buildCutoverRetirementMarkdown(report);
    const ok = await copyTextWithFallback(md);
    if (ok) {
      clearCopyTimer();
      setCopiedMarkdown(true);
      setManualCopyMarkdown(null);
      copyTimerRef.current = window.setTimeout(() => {
        copyTimerRef.current = null;
        setCopiedMarkdown(false);
      }, 2_000);
    } else {
      setManualCopyMarkdown(md);
    }
  }, [report, clearCopyTimer]);

  const handleSignOff = useCallback(
    async (force = false) => {
      if (isOffline || isIncompatibleMajor || !report || !report.readyForCutover) return;
      if (!force && isBusy) return;

      const seq = ++signOffSeqRef.current;
      clearTimers();
      clearCopyTimer();
      setCopiedMarkdown(false);
      setLocalError(null);
      setSignOffSuccessNotice(false);
      setSignOffPhase('silent');

      const tInline = window.setTimeout(() => {
        if (signOffSeqRef.current === seq) setSignOffPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const tStalled = window.setTimeout(() => {
        if (signOffSeqRef.current === seq) setSignOffPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);
      timersRef.current.push(tInline, tStalled);

      try {
        const md = buildCutoverRetirementMarkdown(report);
        const digest = await computeChecklistDigestHex(md);
        const trimmedNote = signOffNote.trim() || null;
        await onRecordCutoverSignOff(digest, trimmedNote);
        if (signOffSeqRef.current !== seq) return;
        clearTimers();
        setSignOffPhase('idle');
        setSignOffSuccessNotice(true);
      } catch (err) {
        if (signOffSeqRef.current !== seq) return;
        clearTimers();
        setSignOffPhase('idle');
        if (isStructuredAppError(err)) {
          setLocalError(err);
        } else {
          setLocalError({
            code: 'CUTOVER_GATES_INCOMPLETE',
            hostId: host?.alias ?? host?.hostId ?? null,
            harness: null,
            summary: '尚有必选验收门禁未通过，暂不可签署正式切流',
            recovery: { kind: 'view_failed_gates', label: '查看未通过项' },
          });
        }
      }
    },
    [
      isOffline,
      isIncompatibleMajor,
      report,
      isBusy,
      clearTimers,
      clearCopyTimer,
      signOffNote,
      onRecordCutoverSignOff,
      host,
    ],
  );

  const handleCancelSignOffWait = useCallback(() => {
    signOffSeqRef.current += 1;
    clearTimers();
    setSignOffPhase('idle');
  }, [clearTimers]);

  const refreshDisabledReason = isIncompatibleMajor
    ? '宿主机主版本不兼容，请先升级两端后再刷新遥测'
    : isOffline
      ? '宿主机离线，恢复在线后可执行只读导入与切流签署'
      : undefined;

  const signOffDisabledReason = isIncompatibleMajor
    ? '宿主机主版本不兼容，请先升级两端后再签署正式切流'
    : isOffline
      ? '宿主机离线，恢复在线后可执行只读导入与切流签署'
      : !hasReport || !report?.readyForCutover
        ? '尚有必选验收门禁未就绪，暂不可签署正式切流'
        : isSignedOff
          ? '已完成本机切流终审签署，无需重复操作'
          : undefined;

  return (
    <div
      className="cc-cutover-root"
      ref={rootRef}
      data-testid="cutover-readiness-panel"
      aria-label="7 天影子压测遥测与 v1 切流核对单"
    >
      {isIncompatibleMajor ? (
        <div
          className="cc-v1-notice cc-v1-notice--warning"
          role="status"
          data-testid="cutover-incompatible-banner"
        >
          <span>宿主机主版本不兼容，请先升级两端后再执行切流核验</span>
          {onOpenUpgradeGuide ? (
            <Button variant="secondary" size="sm" onClick={onOpenUpgradeGuide}>
              查看升级指引
            </Button>
          ) : null}
        </div>
      ) : null}

      {isOffline ? (
        <div
          className="cc-v1-notice cc-v1-notice--muted"
          role="status"
          data-testid="cutover-offline-banner"
        >
          <span>宿主机离线，恢复在线后可执行只读导入与切流签署（当前展示上次缓存遥测）</span>
        </div>
      ) : null}

      {effectiveError ? (
        <ErrorBanner
          stacked
          summary={effectiveError.summary}
          hostLabel={effectiveError.hostId ?? host?.alias ?? undefined}
          recoveryLabel={effectiveError.recovery.label || '重试刷新'}
          onRecover={() => {
            if (effectiveError.code === 'CUTOVER_GATES_INCOMPLETE') {
              setLocalError(null);
              scrollToFirstFailedGate();
            } else {
              void handleRefresh(true);
            }
          }}
          data-testid="cutover-error-banner"
        />
      ) : null}

      <div className="cc-cutover-header">
        <div className="cc-cutover-header-info">
          <div className="cc-cutover-title-row">
            <h3 className="cc-cutover-title">7 天影子压测遥测与 v1 切流核对单</h3>
            {hasReport && report ? (
              <>
                <Badge tone="accent" numeric data-testid="cutover-days-badge">
                  {report.burninDaysElapsed} / {REQUIRED_BURNIN_DAYS} 天
                </Badge>
                {isSignedOff ? (
                  <Badge tone="success" dot data-testid="cutover-signed-badge">
                    v2 切流核对单已签署归档
                  </Badge>
                ) : report.readyForCutover ? (
                  <Badge tone="success" dot data-testid="cutover-ready-badge">
                    全部门禁就绪
                  </Badge>
                ) : (
                  <Badge tone="warning" dot data-testid="cutover-blocked-badge">
                    存在未通过门禁
                  </Badge>
                )}
              </>
            ) : null}
          </div>
          <p className="cc-cutover-subtitle">
            宿主机：{host?.alias ?? '未选择'} · 遥测更新：
            {formatTimestamp(report?.generatedAtMs ?? null)}
          </p>
        </div>
        <div className="cc-cutover-header-actions">
          {onOpenV1Import ? (
            <Button
              variant="secondary"
              size="sm"
              className="cc-cutover-mobile-btn"
              onClick={onOpenV1Import}
              data-testid="cutover-open-v1-import-btn"
            >
              只读导入 v1 项目清单
            </Button>
          ) : null}
          <Button
            variant="secondary"
            size="sm"
            className="cc-cutover-mobile-btn"
            loading={refreshPhase === 'silent' || refreshPhase === 'inline'}
            loadingDelayMs={INLINE_PHASE_DELAY_MS}
            disabled={isBusy || Boolean(refreshDisabledReason)}
            disabledReason={refreshDisabledReason}
            onClick={() => {
              void handleRefresh(false);
            }}
            data-testid="cutover-refresh-btn"
          >
            刷新影子压测遥测
          </Button>
        </div>
      </div>

      {refreshPhase === 'inline' ? (
        <div
          className="cc-v1-notice"
          role="status"
          data-testid="cutover-refresh-inline-loading"
        >
          <span>正在汇总宿主机 7 天双轨影子压测遥测与 GAS-01..GAS-04 状态…</span>
        </div>
      ) : null}

      {refreshPhase === 'stalled' ? (
        <div
          className="cc-v1-notice cc-v1-notice--warning"
          role="status"
          data-testid="cutover-refresh-stalled-escape"
        >
          <span>遥测汇总耗时超过 5 秒，可取消并保留上次遥测或立即重试</span>
          <div className="cc-v1-notice-actions">
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelRefreshWait}
              data-testid="cutover-refresh-cancel-btn"
            >
              取消并保留上次遥测
            </Button>
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                void handleRefresh(true);
              }}
              data-testid="cutover-refresh-retry-stalled-btn"
            >
              重试刷新
            </Button>
          </div>
        </div>
      ) : null}

      {signOffPhase === 'inline' ? (
        <div
          className="cc-v1-notice"
          role="status"
          data-testid="cutover-signoff-inline-loading"
        >
          <span>正在记录切流签署状态…</span>
        </div>
      ) : null}

      {signOffPhase === 'stalled' ? (
        <div
          className="cc-v1-notice cc-v1-notice--warning"
          role="status"
          data-testid="cutover-signoff-stalled-escape"
        >
          <span>签署记录耗时超过 5 秒，可取消等待或重试签署</span>
          <div className="cc-v1-notice-actions">
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelSignOffWait}
              data-testid="cutover-signoff-cancel-btn"
            >
              取消等待
            </Button>
            <Button
              variant="primary"
              size="sm"
              onClick={() => {
                void handleSignOff(true);
              }}
              data-testid="cutover-signoff-retry-stalled-btn"
            >
              重试签署
            </Button>
          </div>
        </div>
      ) : null}

      {loading && !hasReport ? (
        <div className="cc-v1-skeleton-stack">
          <Skeleton
            rows={4}
            rowHeight={72}
            label="正在加载影子压测遥测…"
            data-testid="cutover-loading-skeleton"
          />
        </div>
      ) : !hasReport || !report ? (
        isOffline || isIncompatibleMajor ? (
          <EmptyState
            title="尚未采集影子压测遥测"
            description={
              isIncompatibleMajor
                ? '宿主机主版本不兼容，请先升级两端后再刷新双轨物理隔离与 13 项硬指标。'
                : '宿主机离线，恢复在线后可点击刷新获取双轨物理隔离、13 项硬指标与 GAS-01..GAS-04 验收状态。'
            }
            data-testid="cutover-empty-state"
          />
        ) : (
          <EmptyState
            title="尚未采集影子压测遥测"
            description="点击「刷新影子压测遥测」获取双轨物理隔离、13 项硬指标与 GAS-01..GAS-04 验收状态。"
            actionLabel="刷新影子压测遥测"
            onAction={() => {
              void handleRefresh(false);
            }}
            data-testid="cutover-empty-state"
          />
        )
      ) : (
        <>
          <div
            className="cc-cutover-card"
            data-testid="cutover-isolation-card"
            data-gate-failed={report.isolationVerified ? undefined : 'true'}
          >
            <div className="cc-cutover-card-head">
              <h4 className="cc-cutover-card-title">D2-01 双轨物理隔离核对</h4>
              <Badge tone={report.isolationVerified ? 'success' : 'danger'} dot>
                {report.isolationVerified ? '物理隔离通过' : '隔离异常'}
              </Badge>
            </div>
            <div className="cc-cutover-isolation-grid">
              <div className="cc-cutover-isolation-item">
                <span className="cc-cutover-isolation-label">v2 独立数据目录（绝不写入 ~/.cc-agent/）</span>
                <span className="cc-cutover-isolation-value" translate="no">
                  ~/.cc-agent-rs/
                </span>
              </div>
              <div className="cc-cutover-isolation-item">
                <span className="cc-cutover-isolation-label">本地 IPC / 命名管道</span>
                <span className="cc-cutover-isolation-value" translate="no">
                  daemon.sock / \\.\pipe\cc-agent-rs
                </span>
              </div>
              <div className="cc-cutover-isolation-item">
                <span className="cc-cutover-isolation-label">OS 独立守护服务标识</span>
                <span className="cc-cutover-isolation-value" translate="no">
                  com.ccagent.rs.daemon / CCAgentRsDaemon
                </span>
              </div>
            </div>
          </div>

          <div className="cc-cutover-card" data-testid="cutover-metrics-card">
            <div className="cc-cutover-card-head">
              <h4 className="cc-cutover-card-title">13 项 7 天影子压测硬指标</h4>
              <Badge
                tone={passedMetricsCount === totalMetricsCount ? 'success' : 'warning'}
                numeric
                data-testid="cutover-metrics-count-badge"
              >
                {passedMetricsCount} / {totalMetricsCount} 通过
              </Badge>
            </div>
            <div className="cc-cutover-metrics-grid">
              {report.metrics.map((metric) => (
                <div
                  key={metric.id}
                  className={`cc-cutover-metric-row${metric.passed ? '' : ' cc-cutover-metric-row--fail'}`}
                  data-testid={`cutover-metric-${metric.id}`}
                  data-gate-failed={metric.passed ? undefined : 'true'}
                >
                  <div className="cc-cutover-metric-meta">
                    <span className="cc-cutover-metric-label">{metric.label}</span>
                    <span className="cc-cutover-metric-target">
                      目标：{metric.targetThreshold}
                    </span>
                  </div>
                  <div className="cc-cutover-metric-right">
                    <span className="cc-cutover-metric-value" translate="no">
                      {metric.observedValue}
                    </span>
                    <Badge tone={metric.passed ? 'success' : 'danger'}>
                      {metric.passed ? '通过' : '未通过'}
                    </Badge>
                  </div>
                </div>
              ))}
            </div>
          </div>

          <div className="cc-cutover-card" data-testid="cutover-gas-card">
            <div className="cc-cutover-card-head">
              <h4 className="cc-cutover-card-title">GAS-01 ~ GAS-04 黄金验收场景矩阵</h4>
              <Badge
                tone={passedGasCount === totalGasCount ? 'success' : 'warning'}
                numeric
                data-testid="cutover-gas-count-badge"
              >
                {passedGasCount} / {totalGasCount} 就绪
              </Badge>
            </div>
            <div className="cc-cutover-gas-grid">
              {report.goldenScenarios.map((scenario) => (
                <div
                  key={scenario.id}
                  className="cc-cutover-gas-card"
                  data-testid={`cutover-gas-${scenario.id}`}
                  data-gate-failed={scenario.passed ? undefined : 'true'}
                >
                  <div className="cc-cutover-gas-head">
                    <span className="cc-cutover-gas-id" translate="no">
                      {scenario.id}
                    </span>
                    <Badge tone={scenario.passed ? 'success' : 'danger'} dot>
                      {scenario.passed ? '已验收' : '未就绪'}
                    </Badge>
                  </div>
                  <div className="cc-cutover-gas-title">{scenario.title}</div>
                  <div className="cc-cutover-gas-evidence">{scenario.evidence}</div>
                </div>
              ))}
            </div>
          </div>

          <div className="cc-cutover-signoff-box" data-testid="cutover-signoff-box">
            {isSignedOff || signOffSuccessNotice ? (
              <div
                className="cc-v1-notice cc-v1-notice--success"
                role="status"
                data-testid="cutover-signed-banner"
              >
                <span className="cc-cutover-signoff-stamp">
                  v2 切流核对单已签署归档 · 签署时间：{formatTimestamp(report.signedOffAtMs)}
                  {report.signedOffNote ? ` · 备注：${report.signedOffNote}` : ''}
                </span>
              </div>
            ) : null}

            {!isSignedOff ? (
              <TextField
                label="切流签署备注（可选）"
                value={signOffNote}
                onChange={setSignOffNote}
                placeholder="例如：已完成 7 天双轨影子压测，准备零停机下线旧版 VPS PostgreSQL"
                disabled={isOffline || isIncompatibleMajor || !report.readyForCutover || isBusy}
                data-testid="cutover-signoff-note-input"
              />
            ) : null}

            <div className="cc-cutover-signoff-actions">
              <Button
                variant="secondary"
                size="md"
                className="cc-cutover-mobile-btn"
                onClick={() => {
                  void handleCopyMarkdown();
                }}
                data-testid="cutover-copy-markdown-btn"
              >
                {copiedMarkdown ? '已复制核对单' : '复制 Markdown 切流与 v1 退役核对单'}
              </Button>
              <Button
                variant="primary"
                size="md"
                className="cc-cutover-primary-cta"
                loading={signOffPhase === 'silent' || signOffPhase === 'inline'}
                loadingDelayMs={INLINE_PHASE_DELAY_MS}
                disabled={isBusy || Boolean(signOffDisabledReason)}
                disabledReason={signOffDisabledReason}
                armToConfirm={{
                  armedLabel: '再次点击确认签署 v2 切流',
                  timeoutMs: 3_000,
                }}
                onClick={() => {
                  void handleSignOff(false);
                }}
                data-testid="cutover-signoff-btn"
              >
                {isSignedOff ? 'v2 切流核对单已签署归档' : '签署 v2 正式切流完成'}
              </Button>
            </div>

            {manualCopyMarkdown ? (
              <div className="cc-cutover-manual-copy" data-testid="cutover-manual-copy-box">
                <span>浏览器未授予剪贴板权限，请手动全选复制以下 Markdown 切流核对单：</span>
                <pre className="cc-cutover-manual-copy-pre">{manualCopyMarkdown}</pre>
              </div>
            ) : null}

            <div className="cc-cutover-contact-line" data-testid="cutover-contact-line">
              <span>全项目 S-01 ~ S-34 全部闭环交付 · 技术支持与切流反馈</span>
              <a
                href={`mailto:${SUPPORT_CONTACT_EMAIL}`}
                className="cc-cutover-contact-link"
                translate="no"
              >
                {SUPPORT_CONTACT_EMAIL}
              </a>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
