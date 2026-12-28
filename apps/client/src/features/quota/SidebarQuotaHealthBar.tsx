import { memo, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import type {
  EffectiveSettings,
  HarnessKind,
  QuotaHealth,
  QuotaSnapshotDto,
} from '../../bridge/generated';
import { Badge, Button, EmptyState, MiddleTruncate, ResponsiveOverlay } from '../../design-system';
import { getHarnessDisplayName } from '../tasks/taskValidation';
import {
  DEFAULT_QUOTA_WARNING_PCT,
  cloneBuiltinEquivalenceGroups,
  computeEffectiveQuotaHealth,
  effectiveQuotaUsagePct,
  evaluateSharedQuotaGuard,
  formatResetCountdown,
  normalizeChannelId,
  summarizePrimaryQuotaBar,
} from './quotaResolution';
import './QuotaHealth.css';

export interface QuotaDetailOverlayProps {
  open: boolean;
  onClose: () => void;
  anchorRef?: RefObject<HTMLElement | null>;
  quotas: readonly QuotaSnapshotDto[];
  effectiveSettings: EffectiveSettings | null;
  isOffline?: boolean;
  onOpenQuotaSettings?: () => void;
  onOpenGlobalQuotaDashboard?: () => void;
}

export const QuotaDetailOverlay = memo(function QuotaDetailOverlay({
  open,
  onClose,
  anchorRef,
  quotas,
  effectiveSettings,
  isOffline = false,
  onOpenQuotaSettings,
  onOpenGlobalQuotaDashboard,
}: QuotaDetailOverlayProps) {
  const [nowMs, setNowMs] = useState<number>(() => Date.now());
  const warningPct = effectiveSettings?.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT;
  const groups = useMemo(
    () =>
      effectiveSettings && effectiveSettings.equivalenceGroups.length > 0
        ? effectiveSettings.equivalenceGroups
        : cloneBuiltinEquivalenceGroups(),
    [effectiveSettings],
  );
  const summary = useMemo(
    () => summarizePrimaryQuotaBar(quotas, effectiveSettings, nowMs),
    [quotas, effectiveSettings, nowMs],
  );
  const sharedGuard = useMemo(
    () => evaluateSharedQuotaGuard(quotas, warningPct, nowMs),
    [quotas, warningPct, nowMs],
  );
  const hasFutureReset = useMemo(
    () => quotas.some((q) => q.resetsAtMs !== null && q.resetsAtMs > nowMs),
    [quotas, nowMs],
  );

  useEffect(() => {
    if (!open || !hasFutureReset) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1_000);
    return () => window.clearInterval(id);
  }, [open, hasFutureReset]);

  const sortedQuotas = useMemo(() => {
    return [...quotas].sort((a, b) => {
      const pctDiff = effectiveQuotaUsagePct(b, nowMs) - effectiveQuotaUsagePct(a, nowMs);
      if (Math.abs(pctDiff) > 0.01) return pctDiff;
      const hCmp = a.harness.localeCompare(b.harness);
      if (hCmp !== 0) return hCmp;
      return normalizeChannelId(a.channelId).localeCompare(normalizeChannelId(b.channelId));
    });
  }, [quotas, nowMs]);

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="订阅额度健康明细"
      altitude="overlay"
      desktopVariant={anchorRef ? 'popover' : 'modal'}
      anchorRef={anchorRef}
      data-testid="quota-detail-overlay"
    >
      <div className="cc-quota-detail-stack">
        {isOffline && summary ? (
          <div
            className="cc-quota-notice cc-quota-notice--offline"
            role="status"
            data-testid="quota-detail-offline-stamp"
          >
            <span>{`宿主机离线 · 上次同步 ${formatSyncTime(summary.latestUpdatedAtMs)}`}</span>
          </div>
        ) : null}

        {sharedGuard.active ? (
          <div
            className="cc-quota-notice cc-quota-notice--guard"
            role="status"
            data-testid="quota-shared-guard-banner"
          >
            <Badge tone="warning" dot>
              共享额度保护已激活
            </Badge>
            <span>
              {`已达 ${sharedGuard.warningPct}% 预警线：后台低优监督角色已自动降频，优先保障当前 1v1 编码额度`}
            </span>
          </div>
        ) : null}

        {sortedQuotas.length === 0 ? (
          onOpenQuotaSettings ? (
            <EmptyState
              title="暂无配额采样"
              description="暂未采集到订阅额度数据，发起对话或运行环境体检后自动更新"
              actionLabel="配置互通组与阈值"
              onAction={() => {
                onClose();
                onOpenQuotaSettings();
              }}
              data-testid="quota-detail-empty"
            />
          ) : (
            <EmptyState
              title="暂无配额采样"
              description="暂未采集到订阅额度数据，发起对话或运行环境体检后自动更新"
              data-testid="quota-detail-empty"
            />
          )
        ) : (
          <div className="cc-quota-channel-list" data-testid="quota-detail-list">
            {sortedQuotas.map((q) => {
              const ch = normalizeChannelId(q.channelId);
              const effPct = effectiveQuotaUsagePct(q, nowMs);
              const effHealth = computeEffectiveQuotaHealth(
                q.usagePct,
                q.health,
                warningPct,
                q.resetsAtMs,
                q.updatedAtMs,
                nowMs,
              );
              const scale = Math.max(0.02, Math.min(1, effPct / 100));
              return (
                <div
                  key={`${q.harness}:${ch}`}
                  className="cc-quota-channel-card"
                  data-testid={`quota-detail-row-${q.harness}-${ch}`}
                >
                  <div className="cc-quota-channel-head">
                    <div className="cc-quota-channel-id-wrap">
                      <Badge tone={harnessToBadgeTone(q.harness)} dot>
                        <span translate="no">{getHarnessDisplayName(q.harness)}</span>
                      </Badge>
                      <span className="cc-quota-channel-pill" translate="no">
                        <MiddleTruncate text={ch} />
                      </span>
                    </div>
                    <div className="cc-quota-channel-metrics">
                      <Badge tone={healthToBadgeTone(effHealth)} numeric>
                        {`${Math.round(effPct)}% · ${healthLabel(effHealth)}`}
                      </Badge>
                    </div>
                  </div>

                  <div
                    className="cc-quota-progress-track"
                    role="progressbar"
                    aria-label={`${getHarnessDisplayName(q.harness)} ${ch} 配额占用率`}
                    aria-valuenow={Math.round(effPct)}
                    aria-valuemin={0}
                    aria-valuemax={100}
                  >
                    <div
                      className={`cc-quota-progress-fill cc-quota-progress-fill--${effHealth}`}
                      style={{ transform: `scaleX(${scale})` }}
                    />
                  </div>

                  {q.resetsAtMs !== null && q.resetsAtMs > nowMs ? (
                    <div className="cc-quota-channel-reset">
                      <span>{`预计 ${formatResetCountdown(q.resetsAtMs, nowMs)} 后重置`}</span>
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        )}

        <div className="cc-quota-groups-summary" data-testid="quota-detail-groups-summary">
          <span className="cc-quota-groups-label">活跃等价互通组</span>
          <div className="cc-quota-groups-chips">
            {groups.map((g) => (
              <Badge key={g.id} tone="neutral">
                <span className="cc-quota-group-chip-id" translate="no">
                  <MiddleTruncate text={g.id} />
                </span>
              </Badge>
            ))}
          </div>
        </div>

        {onOpenQuotaSettings || onOpenGlobalQuotaDashboard ? (
          <div className="cc-quota-detail-footer">
            {onOpenGlobalQuotaDashboard ? (
              <Button
                variant="primary"
                size="sm"
                onClick={() => {
                  onClose();
                  onOpenGlobalQuotaDashboard();
                }}
                data-testid="quota-detail-open-global-dashboard-btn"
              >
                全局额度大盘
              </Button>
            ) : null}
            {onOpenQuotaSettings ? (
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  onClose();
                  onOpenQuotaSettings();
                }}
                data-testid="quota-detail-open-settings-btn"
              >
                配置等价互通组与预警阈值
              </Button>
            ) : null}
          </div>
        ) : null}
      </div>
    </ResponsiveOverlay>
  );
});

export interface SidebarQuotaHealthBarProps {
  quotas: readonly QuotaSnapshotDto[];
  effectiveSettings: EffectiveSettings | null;
  isOffline?: boolean;
  onOpenQuotaSettings?: () => void;
  onOpenGlobalQuotaDashboard?: () => void;
}

function healthToBadgeTone(health: QuotaHealth): 'success' | 'warning' | 'danger' {
  if (health === 'exhausted') return 'danger';
  if (health === 'warning') return 'warning';
  return 'success';
}

function healthLabel(health: QuotaHealth): string {
  if (health === 'exhausted') return '已耗尽';
  if (health === 'warning') return '预警';
  return '健康';
}

function harnessToBadgeTone(harness: HarnessKind): 'claude' | 'codex' | 'agy' | 'droid' {
  return harness;
}

function formatSyncTime(tsMs: number): string {
  if (!tsMs) return '未知';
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

export const SidebarQuotaHealthBar = memo(function SidebarQuotaHealthBar({
  quotas,
  effectiveSettings,
  isOffline = false,
  onOpenQuotaSettings,
  onOpenGlobalQuotaDashboard,
}: SidebarQuotaHealthBarProps) {
  const [detailOpen, setDetailOpen] = useState(false);
  const [nowMs, setNowMs] = useState<number>(() => Date.now());
  const triggerRef = useRef<HTMLDivElement | null>(null);

  const summary = useMemo(
    () => summarizePrimaryQuotaBar(quotas, effectiveSettings, nowMs),
    [quotas, effectiveSettings, nowMs],
  );

  const hasFutureReset = useMemo(
    () => quotas.some((q) => q.resetsAtMs !== null && q.resetsAtMs > nowMs),
    [quotas, nowMs],
  );
  const needsLiveTick = hasFutureReset && summary?.health === 'exhausted';

  useEffect(() => {
    if (!needsLiveTick) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1_000);
    return () => window.clearInterval(id);
  }, [needsLiveTick]);

  const countdownLabel =
    summary?.health === 'exhausted' && summary.earliestResetAtMs !== null
      ? formatResetCountdown(summary.earliestResetAtMs, nowMs)
      : null;

  return (
    <div className="cc-sidebar-quota-wrap" ref={triggerRef} data-testid="sidebar-quota-wrap">
      <Button
        variant="ghost"
        size="sm"
        className="cc-sidebar-quota-trigger"
        aria-expanded={detailOpen}
        aria-haspopup="dialog"
        onClick={() => {
          setNowMs(Date.now());
          setDetailOpen((prev) => !prev);
        }}
        data-testid="sidebar-quota-bar"
      >
        <span className="cc-sidebar-quota-inner">
          {summary ? (
            <>
              <span className="cc-sidebar-quota-row">
                <span
                  className={`cc-quota-dot cc-quota-dot--${summary.health}`}
                  aria-hidden="true"
                  data-testid="sidebar-quota-dot"
                  data-health={summary.health}
                />
                <span className="cc-sidebar-quota-label" translate="no">
                  <MiddleTruncate text={summary.label} />
                </span>
                <span aria-hidden="true" className="cc-sidebar-quota-sep">
                  {' · '}
                </span>
                <span
                  className="cc-sidebar-quota-pct"
                  translate="no"
                  data-testid="sidebar-quota-pct"
                >
                  {`${Math.round(summary.usagePct)}%`}
                </span>
                <span aria-hidden="true" className="cc-sidebar-quota-sep">
                  {' · '}
                </span>
                <span className="cc-sidebar-quota-status">{healthLabel(summary.health)}</span>
              </span>
              <span
                className="cc-sidebar-quota-meter-track"
                role="progressbar"
                aria-label={`${summary.label} 订阅额度占用率`}
                aria-valuenow={Math.round(summary.usagePct)}
                aria-valuemin={0}
                aria-valuemax={100}
                data-testid="sidebar-quota-meter"
              >
                <span
                  className={`cc-sidebar-quota-meter-fill cc-sidebar-quota-meter-fill--${summary.health}`}
                  style={{
                    transform: `scaleX(${Math.max(0.03, Math.min(1, summary.usagePct / 100))})`,
                  }}
                />
              </span>
              {summary.sharedGuardActive || countdownLabel ? (
                <span className="cc-sidebar-quota-subrow">
                  {summary.sharedGuardActive ? (
                    <Badge tone="warning" data-testid="sidebar-quota-shared-guard-badge">
                      共享额度保护已开启
                    </Badge>
                  ) : null}
                  {countdownLabel ? (
                    <span
                      className="cc-sidebar-quota-reset"
                      data-testid="sidebar-quota-reset-countdown"
                    >
                      {`重置 ${countdownLabel}`}
                    </span>
                  ) : null}
                </span>
              ) : null}
            </>
          ) : (
            <span className="cc-sidebar-quota-row" data-testid="sidebar-quota-empty-bar">
              <span className="cc-quota-dot cc-quota-dot--empty" aria-hidden="true" />
              <span className="cc-sidebar-quota-status">订阅额度 · 待采样</span>
            </span>
          )}
        </span>
      </Button>

      <QuotaDetailOverlay
        open={detailOpen}
        onClose={() => setDetailOpen(false)}
        anchorRef={triggerRef}
        quotas={quotas}
        effectiveSettings={effectiveSettings}
        isOffline={isOffline}
        onOpenQuotaSettings={onOpenQuotaSettings}
        onOpenGlobalQuotaDashboard={onOpenGlobalQuotaDashboard}
      />
    </div>
  );
});
