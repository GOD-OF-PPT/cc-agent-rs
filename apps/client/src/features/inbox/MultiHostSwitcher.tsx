import type { HostConnectionSnapshot, HostSummary } from '../../bridge/generated';
import { Badge, Button, MiddleTruncate } from '../../design-system';
import { formatHostOsBadge, formatRouteTierCompact } from './inboxModel';
import './Inbox.css';

export interface MultiHostSwitcherProps {
  hosts: readonly HostSummary[];
  activeHostId: string | null;
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot>>;
  unmutedCountByHost: Readonly<Record<string, number>>;
  onSelectHost: (hostId: string) => void;
  onOpenDiagnostics: () => void;
  onPairNewHost: () => void;
  isMobile?: boolean;
}

function formatRttCompact(
  snap: HostConnectionSnapshot | undefined,
  host: HostSummary,
): string {
  const online =
    snap !== undefined
      ? snap.phase === 'ready' || snap.phase === 'syncing'
      : host.online;
  if (!online) return '离线';
  if (snap?.rttUs !== null && snap?.rttUs !== undefined) {
    if (snap.rttUs < 1_000) return `${(snap.rttUs / 1_000).toFixed(1)}ms`;
    if (snap.rttUs < 10_000 && snap.rttUs % 1_000 !== 0) {
      return `${(snap.rttUs / 1_000).toFixed(1)}ms`;
    }
    return `${Math.round(snap.rttUs / 1_000)}ms`;
  }
  if (host.rttMs !== null && host.rttMs !== undefined) {
    return `${host.rttMs}ms`;
  }
  return '在线';
}

export function MultiHostSwitcher({
  hosts,
  activeHostId,
  snapshotsByHost,
  unmutedCountByHost,
  onSelectHost,
  onOpenDiagnostics,
  onPairNewHost,
  isMobile = false,
}: MultiHostSwitcherProps) {
  return (
    <div
      className={`cc-multi-host-switcher${isMobile ? ' cc-multi-host-switcher--mobile' : ''}`}
      role="group"
      aria-label="多宿主机切换与状态条"
      data-testid="multi-host-switcher"
    >
      {hosts.map((host) => {
        const snap = snapshotsByHost[host.hostId];
        const isActive = host.hostId === activeHostId;
        const isIncompatible = snap?.phase === 'incompatible_major';
        const online =
          snap !== undefined
            ? snap.phase === 'ready' || snap.phase === 'syncing'
            : host.online;
        const tierLabel = isIncompatible
          ? '版本不兼容'
          : formatRouteTierCompact(snap?.routeTier ?? host.routeTier, online, snap?.lanTransportKind);
        const rttLabel = isIncompatible ? '' : formatRttCompact(snap, host);
        const unmutedCount = unmutedCountByHost[host.hostId] ?? 0;

        return (
          <span
            key={host.hostId}
            className="cc-multi-host-pill-slot"
            data-testid={!isMobile && isActive ? 'host-switcher-btn' : undefined}
          >
            <Button
              variant={isActive ? 'secondary' : 'ghost'}
              size={isMobile ? 'md' : 'sm'}
              aria-pressed={isActive}
              title={
                isActive
                  ? `${formatHostOsBadge(host.osKind)} · 当前宿主机 · 点击查看连接与路由诊断`
                  : `点击切换至 ${formatHostOsBadge(host.osKind)} 宿主机 ${host.alias}`
              }
              className={`cc-multi-host-pill${isActive ? ' cc-multi-host-pill--active' : ''}${!online ? ' cc-multi-host-pill--offline' : ''}`}
              onClick={() => {
                if (isActive) {
                  onOpenDiagnostics();
                } else {
                  onSelectHost(host.hostId);
                }
              }}
              data-testid={`multi-host-pill-${host.hostId}`}
            >
              <span
                className="cc-multi-host-pill-inner"
                data-online={online ? 'true' : 'false'}
                data-active={isActive ? 'true' : 'false'}
              >
                <span
                  className={`cc-multi-host-dot${
                    isIncompatible
                      ? ' cc-multi-host-dot--danger'
                      : online
                        ? ' cc-multi-host-dot--online'
                        : ' cc-multi-host-dot--offline'
                  }`}
                  aria-hidden="true"
                />
                {isMobile ? (
                  <span className="cc-multi-host-os" translate="no">
                    {formatHostOsBadge(host.osKind)}
                  </span>
                ) : null}
                <span className="cc-multi-host-alias" translate="no">
                  <MiddleTruncate text={host.alias} />
                </span>
                <span className="cc-multi-host-meta cc-tabular">
                  {online ? `${tierLabel} · ${rttLabel}` : tierLabel}
                </span>
                {unmutedCount > 0 ? (
                  <Badge
                    tone="warning"
                    numeric
                    data-testid={`multi-host-pill-badge-${host.hostId}`}
                  >
                    {unmutedCount}
                  </Badge>
                ) : null}
                {isActive ? (
                  <span className="cc-multi-host-diag-chevron" aria-hidden="true">
                    ▾
                  </span>
                ) : null}
              </span>
            </Button>
          </span>
        );
      })}

      <Button
        variant="ghost"
        size="sm"
        className="cc-multi-host-pair-btn"
        aria-label="配对新宿主机"
        onClick={onPairNewHost}
        data-testid="multi-host-pair-new-btn"
      >
        {isMobile ? '+ 配对' : '+'}
      </Button>
    </div>
  );
}
