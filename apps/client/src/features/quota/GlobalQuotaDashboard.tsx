import { memo, useEffect, useMemo, useState } from 'react';
import type {
  EffectiveSettings,
  HarnessKind,
  HostConnectionSnapshot,
  HostSummary,
  QuotaHealth,
  QuotaSnapshotDto,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  MiddleTruncate,
  ResponsiveOverlay,
} from '../../design-system';
import { getHarnessDisplayName } from '../tasks/taskValidation';
import {
  DEFAULT_QUOTA_WARNING_PCT,
  cloneBuiltinEquivalenceGroups,
  computeEffectiveQuotaHealth,
  effectiveQuotaUsagePct,
  evaluateSharedQuotaGuard,
  formatResetCountdown,
  normalizeChannelId,
} from './quotaResolution';
import './QuotaHealth.css';

export interface GlobalQuotaDashboardProps {
  open: boolean;
  mode?: 'modal' | 'embedded';
  onClose: () => void;
  hosts: readonly HostSummary[];
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot | undefined>>;
  quotasByHost: Readonly<Record<string, readonly QuotaSnapshotDto[] | undefined>>;
  settingsByHost: Readonly<Record<string, EffectiveSettings | undefined>>;
  onOpenHostSettings?: (hostId: string) => void;
  onOpenWorktreeGc?: (hostId?: string) => void;
}

function healthToBadgeTone(health: QuotaHealth): 'success' | 'warning' | 'danger' {
  if (health === 'exhausted') return 'danger';
  if (health === 'warning') return 'warning';
  return 'success';
}

function healthLabel(health: QuotaHealth): string {
  if (health === 'exhausted') return '已耗尽';
  if (health === 'warning') return '共享额度保护降频';
  return '健康';
}

function harnessToBadgeTone(harness: HarnessKind): 'claude' | 'codex' | 'agy' | 'droid' {
  return harness;
}

function formatCachedTime(tsMs: number): string {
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

export const GlobalQuotaDashboard = memo(function GlobalQuotaDashboard({
  open,
  mode = 'modal',
  onClose,
  hosts,
  snapshotsByHost,
  quotasByHost,
  settingsByHost,
  onOpenHostSettings,
  onOpenWorktreeGc,
}: GlobalQuotaDashboardProps) {
  const [nowMs, setNowMs] = useState<number>(() => Date.now());

  const hasFutureReset = useMemo(() => {
    for (const host of hosts) {
      const list = quotasByHost[host.hostId] ?? [];
      if (list.some((q) => q.resetsAtMs !== null && q.resetsAtMs > nowMs)) {
        return true;
      }
    }
    return false;
  }, [hosts, quotasByHost, nowMs]);

  useEffect(() => {
    if (!open || !hasFutureReset) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1_000);
    return () => window.clearInterval(id);
  }, [open, hasFutureReset]);

  const equivalenceGroups = useMemo(() => {
    const merged = new Map<
      string,
      { id: string; displayName: string; harnesses: Set<HarnessKind>; memberCount: number }
    >();
    for (const host of hosts) {
      const groups =
        settingsByHost[host.hostId]?.equivalenceGroups &&
        (settingsByHost[host.hostId]?.equivalenceGroups.length ?? 0) > 0
          ? (settingsByHost[host.hostId]?.equivalenceGroups ?? [])
          : cloneBuiltinEquivalenceGroups();
      for (const g of groups) {
        const existing = merged.get(g.id);
        if (!existing) {
          merged.set(g.id, {
            id: g.id,
            displayName: g.displayName,
            harnesses: new Set(g.members.map((m) => m.harness)),
            memberCount: g.members.length,
          });
        } else {
          for (const m of g.members) existing.harnesses.add(m.harness);
        }
      }
    }
    if (merged.size === 0) {
      for (const g of cloneBuiltinEquivalenceGroups()) {
        merged.set(g.id, {
          id: g.id,
          displayName: g.displayName,
          harnesses: new Set(g.members.map((m) => m.harness)),
          memberCount: g.members.length,
        });
      }
    }
    return Array.from(merged.values());
  }, [hosts, settingsByHost]);

  const hostSections = useMemo(() => {
    return hosts.map((host) => {
      const snap = snapshotsByHost[host.hostId];
      const online = snap
        ? snap.routeTier !== 'offline' && snap.phase !== 'offline'
        : host.online;
      const settings = settingsByHost[host.hostId] ?? null;
      const warningPct = settings?.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT;
      const quotas = [...(quotasByHost[host.hostId] ?? [])].sort((a, b) => {
        const diff = effectiveQuotaUsagePct(b, nowMs) - effectiveQuotaUsagePct(a, nowMs);
        if (Math.abs(diff) > 0.01) return diff;
        const hCmp = a.harness.localeCompare(b.harness);
        if (hCmp !== 0) return hCmp;
        return normalizeChannelId(a.channelId).localeCompare(normalizeChannelId(b.channelId));
      });
      const sharedGuard = evaluateSharedQuotaGuard(quotas, warningPct, nowMs);
      const latestUpdatedAtMs = quotas.reduce((max, q) => Math.max(max, q.updatedAtMs), 0);
      return {
        host,
        online,
        warningPct,
        quotas,
        sharedGuard,
        latestUpdatedAtMs,
      };
    });
  }, [hosts, snapshotsByHost, quotasByHost, settingsByHost, nowMs]);

  const totalSnapshots = useMemo(
    () => hostSections.reduce((sum, s) => sum + s.quotas.length, 0),
    [hostSections],
  );

  const anySharedGuard = useMemo(
    () => hostSections.some((s) => s.sharedGuard.active),
    [hostSections],
  );

  const primaryHostId = hosts[0]?.hostId ?? null;

  const body = (
    <div
      className={`cc-global-quota-stack${
        mode === 'embedded' ? ' cc-global-quota-stack--embedded' : ''
      }`}
      data-testid="global-quota-dashboard-content"
    >
      {mode === 'embedded' ? (
        <div className="cc-global-quota-embedded-head">
          <div className="cc-global-quota-embedded-title-wrap">
            <h2 className="cc-global-quota-embedded-title">全局额度大盘</h2>
            <Badge tone="neutral" numeric>
              {`${hosts.length} 台宿主机`}
            </Badge>
          </div>
          <div className="cc-global-quota-embedded-actions">
            {onOpenHostSettings && primaryHostId ? (
              <Button
                variant="secondary"
                size="md"
                onClick={() => onOpenHostSettings(primaryHostId)}
                data-testid="mobile-quota-open-settings-btn"
              >
                环境体检与设置
              </Button>
            ) : null}
            {onOpenWorktreeGc ? (
              <Button
                variant="secondary"
                size="md"
                onClick={() => onOpenWorktreeGc(primaryHostId ?? undefined)}
                data-testid="mobile-quota-open-gc-btn"
              >
                归档与空间治理
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}

      {anySharedGuard ? (
        <div
          className="cc-quota-notice cc-quota-notice--guard"
          role="status"
          data-testid="global-quota-shared-guard-banner"
        >
          <Badge tone="warning" dot>
            共享额度保护已激活
          </Badge>
          <span>
            检测到宿主机通道已达预警线：后台低优监督巡检已自动降频，优先保障高优编码会话额度
          </span>
        </div>
      ) : null}

      <div className="cc-global-quota-eq-section" data-testid="global-quota-equivalence-groups">
        <span className="cc-quota-groups-label">跨宿主机等价互通组（Equivalence Groups）</span>
        <div className="cc-global-quota-eq-grid">
          {equivalenceGroups.map((group) => {
            const matchingQuotas = hostSections.flatMap((s) =>
              s.quotas
                .filter((q) => group.harnesses.has(q.harness))
                .map((q) => ({
                  hostAlias: s.host.alias,
                  pct: effectiveQuotaUsagePct(q, nowMs),
                  health: computeEffectiveQuotaHealth(
                    q.usagePct,
                    q.health,
                    s.warningPct,
                    q.resetsAtMs,
                    q.updatedAtMs,
                    nowMs,
                  ),
                })),
            );
            const healthyCount = matchingQuotas.filter((m) => m.health === 'healthy').length;
            const groupTone: 'success' | 'warning' | 'danger' | 'neutral' =
              matchingQuotas.length === 0
                ? 'neutral'
                : healthyCount > 0
                  ? 'success'
                  : matchingQuotas.some((m) => m.health === 'warning')
                    ? 'warning'
                    : 'danger';
            return (
              <div
                key={group.id}
                className="cc-global-quota-eq-card"
                data-testid={`global-quota-eq-${group.id}`}
              >
                <div className="cc-global-quota-eq-head">
                  <span className="cc-global-quota-eq-id" translate="no">
                    <MiddleTruncate text={group.id} />
                  </span>
                  <Badge tone={groupTone} numeric>
                    {matchingQuotas.length > 0
                      ? `${healthyCount}/${matchingQuotas.length} 健康通道`
                      : `${group.memberCount} 成员`}
                  </Badge>
                </div>
                <span className="cc-global-quota-eq-name">{group.displayName}</span>
              </div>
            );
          })}
        </div>
      </div>

      {totalSnapshots === 0 ? (
        <EmptyState
          title="暂无多机额度采样"
          description="已配对宿主机发起对话或完成体检后，将实时同步各 Harness 与订阅通道额度。"
          data-testid="global-quota-empty"
        />
      ) : (
        <div className="cc-global-quota-hosts" data-testid="global-quota-hosts-list">
          {hostSections.map((sec) => (
            <section
              key={sec.host.hostId}
              className="cc-global-quota-host-section"
              aria-label={`${sec.host.alias} 订阅额度`}
              data-testid={`global-quota-host-${sec.host.hostId}`}
            >
              <div className="cc-global-quota-host-head">
                <div className="cc-global-quota-host-title-wrap">
                  <Badge tone={sec.online ? 'success' : 'warning'} dot>
                    <span translate="no">{sec.host.alias}</span>
                  </Badge>
                  {!sec.online ? (
                    <span
                      className="cc-global-quota-offline-stamp cc-tabular"
                      data-testid={`global-quota-offline-stamp-${sec.host.hostId}`}
                    >
                      {`离线缓存 · 上次同步 ${formatCachedTime(sec.latestUpdatedAtMs)}`}
                    </span>
                  ) : null}
                </div>
                {onOpenHostSettings ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      if (mode === 'modal') onClose();
                      onOpenHostSettings(sec.host.hostId);
                    }}
                    data-testid={`global-quota-host-settings-${sec.host.hostId}`}
                  >
                    阈值设置
                  </Button>
                ) : null}
              </div>

              {sec.quotas.length === 0 ? (
                <div className="cc-global-quota-host-empty">该宿主机暂无额度采样</div>
              ) : (
                <div className="cc-quota-channel-list">
                  {sec.quotas.map((q) => {
                    const ch = normalizeChannelId(q.channelId);
                    const effPct = effectiveQuotaUsagePct(q, nowMs);
                    const clampedPct = Math.max(2, Math.min(100, Math.round(effPct)));
                    const effHealth = computeEffectiveQuotaHealth(
                      q.usagePct,
                      q.health,
                      sec.warningPct,
                      q.resetsAtMs,
                      q.updatedAtMs,
                      nowMs,
                    );
                    return (
                      <div
                        key={`${sec.host.hostId}:${q.harness}:${ch}`}
                        className="cc-quota-channel-card"
                        data-testid={`global-quota-row-${sec.host.hostId}-${q.harness}-${ch}`}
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

                        <svg
                          className="cc-global-quota-progress-svg"
                          viewBox="0 0 100 6"
                          preserveAspectRatio="none"
                          role="progressbar"
                          aria-label={`${sec.host.alias} ${getHarnessDisplayName(q.harness)} ${ch} 配额占用率`}
                          aria-valuenow={Math.round(effPct)}
                          aria-valuemin={0}
                          aria-valuemax={100}
                        >
                          <rect
                            className="cc-global-quota-progress-track-rect"
                            x={0}
                            y={0}
                            width={100}
                            height={6}
                            rx={3}
                          />
                          <rect
                            className={`cc-global-quota-progress-fill-rect cc-global-quota-progress-fill-rect--${effHealth}`}
                            x={0}
                            y={0}
                            width={clampedPct}
                            height={6}
                            rx={3}
                          />
                        </svg>

                        {q.resetsAtMs !== null && q.resetsAtMs > nowMs ? (
                          <div className="cc-quota-channel-reset cc-tabular">
                            <span>{`预计 ${formatResetCountdown(q.resetsAtMs, nowMs)} 后重置`}</span>
                          </div>
                        ) : null}
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          ))}
        </div>
      )}
    </div>
  );

  if (mode === 'embedded') {
    return open ? body : null;
  }

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="全局额度大盘"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="medium"
      data-testid="global-quota-dashboard-overlay"
    >
      {body}
    </ResponsiveOverlay>
  );
});
