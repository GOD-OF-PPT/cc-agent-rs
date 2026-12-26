import type { RefObject } from 'react';
import type { HostConnectionSnapshot, HostSummary } from '../../bridge/generated';
import type { LocalDaemonDescriptor } from '../../bridge/types';
import { Badge, Button, ResponsiveOverlay } from '../../design-system';
import {
  badgeToneForConnection,
  describeHostCapabilities,
  formatQuotaRatioMiB,
  formatRelayOffloadSummary,
  formatRouteTierLabel,
  formatRttUs,
  hasMinorVersionLag,
} from './routeFormatting';

export interface ConnectionDiagnosticsOverlayProps {
  open: boolean;
  onClose: () => void;
  anchorRef: RefObject<HTMLDivElement | null>;
  hosts: HostSummary[];
  activeHost: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  reconnecting: boolean;
  probingLan?: boolean;
  lanProbeFeedback?: string | null;
  onSelectHost: (hostId: string) => void;
  onReconnectNow: () => void;
  onProbeLanDirect?: () => void;
  onOpenOfflineQueue: () => void;
  onPairNewDevice: () => void;
  localDaemon?: LocalDaemonDescriptor | null;
  localDaemonAttachPhase?: 'idle' | 'silent' | 'inline' | 'stalled';
  onAttachLocalDaemon?: () => void;
}

export function ConnectionDiagnosticsOverlay({
  open,
  onClose,
  anchorRef,
  hosts,
  activeHost,
  snapshot,
  reconnecting,
  probingLan = false,
  lanProbeFeedback = null,
  onSelectHost,
  onReconnectNow,
  onProbeLanDirect,
  onOpenOfflineQueue,
  onPairNewDevice,
  localDaemon = null,
  localDaemonAttachPhase = 'idle',
  onAttachLocalDaemon,
}: ConnectionDiagnosticsOverlayProps) {
  const tierLabel = snapshot
    ? formatRouteTierLabel(snapshot.routeTier, snapshot.lanTransportKind)
    : '离线';
  const rttLabel = snapshot ? formatRttUs(snapshot.rttUs) : null;
  const tone = snapshot ? badgeToneForConnection(snapshot.phase, snapshot.routeTier) : 'neutral';
  const minorLag = snapshot ? hasMinorVersionLag(snapshot) : false;
  const capabilities = snapshot ? describeHostCapabilities(snapshot.capabilities) : [];
  const offload = snapshot ? formatRelayOffloadSummary(snapshot) : null;

  const canReconnect =
    snapshot !== null &&
    snapshot.phase !== 'incompatible_major' &&
    (snapshot.routeTier === 'offline' ||
      snapshot.routeTier === 'tier3_relay_wss' ||
      snapshot.phase === 'reconnecting');

  const reconnectDisabledReason =
    snapshot?.phase === 'incompatible_major'
      ? '主协议版本不兼容，请先升级宿主机或客户端'
      : !canReconnect
        ? '当前已处于直连通道，无需手动重连'
        : undefined;

  const canProbeLan =
    snapshot !== null &&
    snapshot.capabilities.supportsStr0mLan &&
    snapshot.phase !== 'offline' &&
    snapshot.phase !== 'incompatible_major' &&
    snapshot.routeTier !== 'offline';

  const probeLanDisabledReason =
    snapshot?.phase === 'incompatible_major'
      ? '主协议版本不兼容，请先升级宿主机或客户端'
      : snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline'
        ? '宿主机离线，暂无法探测局域网直连'
        : undefined;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="连接诊断与宿主机路由"
      altitude="popover"
      desktopVariant="popover"
      anchorRef={anchorRef}
      data-testid="host-switcher-popover"
    >
      <div className="cc-conn-diag" data-testid="connection-diagnostics-body">
        {snapshot ? (
          <>
            <div className="cc-conn-diag-grid">
              <div
                className={`cc-conn-diag-metric${offload?.isStr0mDirect ? ' cc-conn-diag-metric--wide' : ''}`}
              >
                <span className="cc-conn-diag-label">当前路由层级</span>
                <span className="cc-conn-diag-value" data-testid="diag-route-tier">
                  <Badge tone={tone} dot numeric>
                    {tierLabel}
                    {rttLabel ? ` · ${rttLabel}` : ''}
                  </Badge>
                </span>
              </div>
              <div className="cc-conn-diag-metric">
                <span className="cc-conn-diag-label">事件同步游标</span>
                <span className="cc-conn-diag-value cc-tabular" data-testid="diag-event-seq">
                  {snapshot.phase === 'syncing'
                    ? '正在同步最新事件…'
                    : `seq #${snapshot.lastEventSeq}`}
                </span>
              </div>
              <div className="cc-conn-diag-metric">
                <span className="cc-conn-diag-label">零知识中继状态</span>
                <span className="cc-conn-diag-value" data-testid="diag-relay-status">
                  {snapshot.relayReachable ? '中继可达' : '中继已断开'}
                </span>
              </div>
              <div className="cc-conn-diag-metric">
                <span className="cc-conn-diag-label">协议版本协商</span>
                <span className="cc-conn-diag-value cc-tabular" data-testid="diag-proto-ver">
                  {`v${snapshot.clientProtocolMajor}.${snapshot.clientProtocolMinor} ⇄ v${snapshot.capabilities.protocolMajor}.${snapshot.capabilities.protocolMinor}`}
                </span>
              </div>
              {offload && (offload.isStr0mDirect || (snapshot.relayBytesOffloaded ?? 0) > 0) ? (
                <div
                  className={`cc-conn-diag-metric${!offload.isStr0mDirect ? ' cc-conn-diag-metric--wide' : ''}`}
                >
                  <span className="cc-conn-diag-label">本会话已节省中继流量</span>
                  <span className="cc-conn-diag-value cc-tabular" data-testid="diag-relay-offloaded">
                    {offload.isStr0mDirect
                      ? `${offload.savedPctLabel} · ${offload.offloadedBytesLabel}`
                      : `已直连卸载 ${offload.offloadedBytesLabel}`}
                  </span>
                </div>
              ) : null}
            </div>

            {offload?.isStr0mDirect ? (
              <div
                className="cc-conn-diag-notice cc-conn-diag-notice--success"
                role="status"
                data-testid="diag-str0m-active-banner"
              >
                局域网直连已生效（str0m WebRTC），当前实时数据流不经 VPS 中继
              </div>
            ) : snapshot.routeTier === 'tier3_relay_wss' ? (
              <div
                className="cc-conn-diag-notice"
                role="status"
                data-testid="diag-relay-mode-notice"
              >
                {lanProbeFeedback ?? '当前经中继通道加密连接'}
              </div>
            ) : lanProbeFeedback ? (
              <div
                className="cc-conn-diag-notice"
                role="status"
                data-testid="diag-lan-probe-feedback"
              >
                {lanProbeFeedback}
              </div>
            ) : null}

            {!snapshot.relayReachable &&
            (snapshot.routeTier === 'tier0_ipc' || snapshot.routeTier === 'tier1_lan_quic') ? (
              <div className="cc-conn-diag-notice" data-testid="diag-vps-down-local-ok">
                中继已断开（本机/局域网直连不受影响）
              </div>
            ) : null}

            {minorLag ? (
              <div
                className="cc-conn-diag-notice cc-conn-diag-notice--warning"
                data-testid="diag-minor-skew-notice"
              >
                {`宿主机版本较旧（v${snapshot.capabilities.protocolMajor}.${snapshot.capabilities.protocolMinor}），部分新能力待升级后启用`}
              </div>
            ) : null}

            {!snapshot.capabilities.supportsStr0mLan && snapshot.phase !== 'incompatible_major' ? (
              <div
                className="cc-conn-diag-notice cc-conn-diag-notice--warning"
                data-testid="diag-str0m-legacy-notice"
              >
                当前宿主机版本暂不支持 str0m 局域网直连，请升级 cc-daemon
              </div>
            ) : null}

            <div className="cc-conn-caps-list" data-testid="diag-capabilities-list">
              <span className="cc-conn-section-label">宿主机能力协商</span>
              {capabilities.map((cap) => (
                <div key={cap.key} className="cc-conn-cap-row">
                  <span>{cap.label}</span>
                  <Badge tone={cap.supported ? 'success' : 'neutral'}>
                    {cap.supported ? '已启用' : '待宿主机升级'}
                  </Badge>
                </div>
              ))}
            </div>

            <div className="cc-conn-diag-actions">
              <Button
                variant="primary"
                size="md"
                loading={reconnecting}
                loadingDelayMs={150}
                loadingLabel="正在重连…"
                disabled={!canReconnect}
                disabledReason={reconnectDisabledReason}
                onClick={onReconnectNow}
                data-testid="diag-reconnect-now-btn"
              >
                立即重连
              </Button>
              {snapshot.capabilities.supportsStr0mLan && onProbeLanDirect ? (
                <Button
                  variant="secondary"
                  size="md"
                  loading={probingLan}
                  loadingDelayMs={150}
                  loadingLabel="正在后台探测局域网 str0m 直连通道…"
                  disabled={!canProbeLan || probingLan}
                  disabledReason={probeLanDisabledReason}
                  onClick={onProbeLanDirect}
                  data-testid="diag-probe-lan-btn"
                >
                  重新探测局域网直连
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size="md"
                onClick={() => {
                  onClose();
                  onOpenOfflineQueue();
                }}
                data-testid="diag-open-mailbox-btn"
              >
                <span className="cc-tabular">
                  {`离线信箱（${snapshot.offlineQueuedCount} · ${formatQuotaRatioMiB(
                    snapshot.offlineUsedBytes,
                    snapshot.offlineQuotaBytes,
                  )}）`}
                </span>
              </Button>
            </div>
          </>
        ) : null}

        <div className="cc-conn-section-divider" />

        <div className="cc-host-popover-list">
          <span className="cc-conn-section-label">已配对宿主机</span>
          {hosts.map((host) => (
            <Button
              key={host.hostId}
              variant={host.hostId === activeHost?.hostId ? 'primary' : 'secondary'}
              size="md"
              className="cc-host-popover-item"
              onClick={() => {
                onSelectHost(host.hostId);
              }}
              data-testid={`host-option-${host.hostId}`}
            >
              <span className="cc-host-popover-row">
                <span translate="no">{host.alias}</span>
                <Badge tone="neutral" numeric>
                  {host.authorizedDeviceCount} 台设备
                </Badge>
              </span>
            </Button>
          ))}
          {localDaemon && onAttachLocalDaemon ? (
            <Button
              variant="secondary"
              size="md"
              className="cc-host-popover-item"
              disabled={localDaemonAttachPhase !== 'idle'}
              disabledReason={
                localDaemonAttachPhase !== 'idle' ? '正在连接本机守护进程…' : undefined
              }
              onClick={() => {
                onClose();
                onAttachLocalDaemon();
              }}
              data-testid="host-popover-local-daemon-attach-btn"
            >
              {localDaemonAttachPhase === 'inline' || localDaemonAttachPhase === 'stalled'
                ? '正在连接本机守护进程…'
                : '一键直连本机 cc-daemon（Tier-0 IPC）'}
            </Button>
          ) : null}
          <Button
            variant="ghost"
            size="md"
            className="cc-host-popover-item"
            onClick={() => {
              onClose();
              onPairNewDevice();
            }}
            data-testid="host-popover-pair-new-btn"
          >
            + 配对新设备
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
