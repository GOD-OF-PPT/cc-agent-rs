import { useEffect, useState } from 'react';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  OfflineSkippedNotice,
} from '../../bridge/generated';
import { Badge, Button, ErrorBanner, ResponsiveOverlay, TextField } from '../../design-system';
import {
  badgeToneForConnection,
  formatCompactRouteTierLabel,
  formatOfflineSkipReason,
  formatQuotaRatioMiB,
  formatRouteTierLabel,
  formatRttUs,
} from './routeFormatting';

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';

function isMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
}

export interface HostConnectionPillProps {
  host: HostSummary;
  snapshot: HostConnectionSnapshot | null;
  onClick: () => void;
}

/**
 * Topbar Host connection / route-tier / tabular-nums RTT pill (`S-05` §2 & §4.1).
 * Honors `0–150 ms` silent reconnect window before exposing `正在重连 <alias>…`.
 */
export function HostConnectionPill({ host, snapshot, onClick }: HostConnectionPillProps) {
  const [mobile, setMobile] = useState<boolean>(isMobileViewport);
  const [showReconnectingCopy, setShowReconnectingCopy] = useState(false);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia(MOBILE_MEDIA_QUERY);
    const sync = () => setMobile(mq.matches);
    sync();
    mq.addEventListener('change', sync);
    return () => mq.removeEventListener('change', sync);
  }, []);

  const isReconnecting = snapshot?.phase === 'reconnecting';
  useEffect(() => {
    if (!isReconnecting) {
      setShowReconnectingCopy(false);
      return;
    }
    const timer = window.setTimeout(() => setShowReconnectingCopy(true), 150);
    return () => window.clearTimeout(timer);
  }, [isReconnecting]);

  const tier = snapshot?.routeTier ?? (host.online ? 'tier0_ipc' : 'offline');
  const phase = snapshot?.phase ?? (host.online ? 'ready' : 'offline');
  const tone = badgeToneForConnection(phase, tier);
  const rttText = snapshot ? formatRttUs(snapshot.rttUs) : null;

  let labelText: string;
  if (showReconnectingCopy) {
    labelText = mobile ? '重连中…' : `正在重连 ${host.alias}…`;
  } else if (phase === 'incompatible_major') {
    labelText = mobile ? `${host.alias} · 版本不兼容` : `${host.alias} · 主版本不兼容`;
  } else if (tier === 'offline') {
    labelText = `${host.alias} · 离线`;
  } else if (mobile) {
    labelText = `${host.alias} · ${formatCompactRouteTierLabel(tier)}`;
  } else {
    const tierLabel = formatRouteTierLabel(tier);
    labelText = rttText ? `${host.alias} · ${tierLabel} · ${rttText}` : `${host.alias} · ${tierLabel}`;
  }

  return (
    <Button
      variant="secondary"
      size="md"
      className="cc-conn-pill-btn"
      onClick={onClick}
      data-testid="host-switcher-btn"
    >
      <span className="cc-conn-pill-content" data-testid="host-connection-pill">
        <Badge tone={tone} dot numeric>
          <span className="cc-conn-pill-text" translate="no">
            {labelText}
          </span>
        </Badge>
      </span>
    </Button>
  );
}

export interface OfflineQueuedBannerProps {
  snapshot: HostConnectionSnapshot;
  latestItem: OfflineQueueItem | null;
  revokingLatest: boolean;
  onOpenQueue: () => void;
  onRevokeLatest: () => void;
}

export function OfflineQueuedBanner({
  snapshot,
  latestItem,
  revokingLatest,
  onOpenQueue,
  onRevokeLatest,
}: OfflineQueuedBannerProps) {
  return (
    <div className="cc-offline-banner" role="status" data-testid="offline-queued-banner">
      <div className="cc-offline-banner-main">
        <div className="cc-offline-banner-title">
          <Badge tone="warning" dot numeric>
            离线排队
          </Badge>
          <span className="cc-tabular" data-testid="offline-queued-summary">
            {`${snapshot.hostAlias} 当前离线 · ${snapshot.offlineQueuedCount} 条指令已加密暂存信箱（${formatQuotaRatioMiB(
              snapshot.offlineUsedBytes,
              snapshot.offlineQuotaBytes,
            )}）`}
          </span>
        </div>
      </div>
      <div className="cc-offline-banner-actions">
        <Button
          variant="secondary"
          size="md"
          onClick={onOpenQueue}
          data-testid="offline-banner-open-queue-btn"
        >
          查看队列
        </Button>
        {latestItem ? (
          <Button
            variant="ghost"
            size="md"
            loading={revokingLatest}
            loadingDelayMs={150}
            loadingLabel="正在撤回离线指令…"
            onClick={onRevokeLatest}
            data-testid="offline-banner-revoke-btn"
          >
            撤回
          </Button>
        ) : null}
      </div>
    </div>
  );
}

export interface OfflineSkippedBannerProps {
  notice: OfflineSkippedNotice;
  onRestoreDraft: (draft: string) => void;
  onDismiss: () => void;
}

export function OfflineSkippedBanner({
  notice,
  onRestoreDraft,
  onDismiss,
}: OfflineSkippedBannerProps) {
  return (
    <div className="cc-skipped-banner" role="status" data-testid="offline-skipped-banner">
      <div className="cc-skipped-banner-main">
        <div className="cc-skipped-banner-title">
          <Badge tone="accent" dot>
            陈旧离线指令已跳过
          </Badge>
          <span translate="no">{notice.hostAlias}</span>
        </div>
        <p className="cc-skipped-banner-desc">{formatOfflineSkipReason(notice.reason)}</p>
      </div>
      <div className="cc-skipped-banner-actions">
        {notice.restoredDraft ? (
          <Button
            variant="primary"
            size="md"
            onClick={() => onRestoreDraft(notice.restoredDraft ?? '')}
            data-testid="restore-skipped-draft-btn"
          >
            恢复原草稿至输入框
          </Button>
        ) : null}
        <Button variant="ghost" size="md" onClick={onDismiss} data-testid="dismiss-skipped-btn">
          忽略
        </Button>
      </div>
    </div>
  );
}

export interface RestoredDraftSlotProps {
  hostAlias: string;
  value: string;
  onChange: (next: string) => void;
  onClear: () => void;
  inputRef: React.RefObject<HTMLInputElement | null>;
}

export function RestoredDraftSlot({
  hostAlias,
  value,
  onChange,
  onClear,
  inputRef,
}: RestoredDraftSlotProps) {
  const [copied, setCopied] = useState(false);

  const handleCopy = async () => {
    try {
      await navigator.clipboard?.writeText(value);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      inputRef.current?.select();
    }
  };

  return (
    <section className="cc-restored-draft-card" data-testid="restored-draft-slot">
      <div className="cc-restored-draft-head">
        <Badge tone="accent" dot>
          {`已无损恢复离线草稿 · ${hostAlias}`}
        </Badge>
        <span className="cc-skipped-banner-desc">已持久化至本机任务草稿槽，刷新或切回不丢失</span>
      </div>
      <TextField
        inputRef={inputRef}
        label="已恢复的原始草稿"
        value={value}
        onChange={onChange}
        placeholder="原始离线草稿内容"
        data-testid="restored-draft-input"
      />
      <div className="cc-restored-draft-actions">
        <Button
          variant="secondary"
          size="md"
          onClick={() => {
            void handleCopy();
          }}
          data-testid="restored-draft-copy-btn"
        >
          {copied ? '已复制草稿' : '复制草稿'}
        </Button>
        <Button
          variant="ghost"
          size="md"
          onClick={onClear}
          data-testid="restored-draft-clear-btn"
        >
          清空暂存草稿
        </Button>
      </div>
    </section>
  );
}

export interface ConnectionErrorBannersProps {
  statusError: AppError | null;
  onManageOfflineQueue: () => void;
  onOpenUpgradeGuide: () => void;
  onReconnectNow: () => void;
}

export function ConnectionErrorBanners({
  statusError,
  onManageOfflineQueue,
  onOpenUpgradeGuide,
  onReconnectNow,
}: ConnectionErrorBannersProps) {
  if (!statusError) return null;

  const handleRecover = () => {
    if (statusError.code === 'MAILBOX_QUOTA_EXCEEDED') {
      onManageOfflineQueue();
    } else if (statusError.code === 'PROTOCOL_MAJOR_MISMATCH') {
      onOpenUpgradeGuide();
    } else {
      onReconnectNow();
    }
  };

  return (
    <ErrorBanner
      summary={statusError.summary}
      hostLabel={statusError.hostId ?? undefined}
      recoveryLabel={statusError.recovery.label}
      onRecover={handleRecover}
      data-testid="connection-status-error-banner"
    />
  );
}

export interface UpgradeGuideOverlayProps {
  open: boolean;
  onClose: () => void;
  snapshot: HostConnectionSnapshot | null;
}

export function UpgradeGuideOverlay({ open, onClose, snapshot }: UpgradeGuideOverlayProps) {
  const [copied, setCopied] = useState(false);
  const upgradeCmd = 'cargo install --locked cc-daemon && cc-daemon --version';

  const handleCopy = async () => {
    try {
      await navigator.clipboard?.writeText(upgradeCmd);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard unavailable in restricted context
    }
  };

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="协议主版本升级指引"
      altitude="overlay"
      desktopVariant="modal"
      data-testid="upgrade-guide-overlay"
    >
      <div className="cc-mailbox-body">
        <p className="cc-skipped-banner-desc">
          {snapshot
            ? `当前客户端协议版本为 v${snapshot.clientProtocolMajor}.${snapshot.clientProtocolMinor}，宿主机 ${snapshot.hostAlias} 为 v${snapshot.capabilities.protocolMajor}.${snapshot.capabilities.protocolMinor}。为保护本地工作区安全，主版本不一致时已阻断写操作。`
            : '客户端与宿主机主协议版本不一致，请先升级两端至同一主版本后重连。'}
        </p>
        <pre className="cc-upgrade-code" translate="no">
          {upgradeCmd}
        </pre>
        <div className="cc-restored-draft-actions">
          <Button
            variant="primary"
            size="md"
            onClick={() => {
              void handleCopy();
            }}
            data-testid="upgrade-guide-copy-btn"
          >
            {copied ? '已复制升级命令' : '复制升级命令'}
          </Button>
          <Button variant="secondary" size="md" onClick={onClose}>
            关闭
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
