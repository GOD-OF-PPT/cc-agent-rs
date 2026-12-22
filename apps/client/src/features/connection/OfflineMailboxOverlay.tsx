import type { AppError, HostConnectionSnapshot, OfflineQueueItem } from '../../bridge/generated';
import { Badge, Button, EmptyState, ErrorBanner, ResponsiveOverlay } from '../../design-system';
import { formatByteSizeCompact, formatQuotaRatioMiB } from './routeFormatting';

export interface OfflineMailboxOverlayProps {
  open: boolean;
  onClose: () => void;
  snapshot: HostConnectionSnapshot | null;
  items: OfflineQueueItem[];
  revokingIds: ReadonlySet<string>;
  consumedNotice: string | null;
  actionError: AppError | null;
  onDismissConsumedNotice: () => void;
  onRecoverActionError: () => void;
  onRevokeItem: (clientCmdId: string) => void;
}

export function OfflineMailboxOverlay({
  open,
  onClose,
  snapshot,
  items,
  revokingIds,
  consumedNotice,
  actionError,
  onDismissConsumedNotice,
  onRecoverActionError,
  onRevokeItem,
}: OfflineMailboxOverlayProps) {
  const usedBytes = snapshot?.offlineUsedBytes ?? 0;
  const quotaBytes = snapshot?.offlineQuotaBytes ?? 8 * 1024 * 1024;
  const ratio = Math.min(1, quotaBytes > 0 ? usedBytes / quotaBytes : 0);
  const isFull = usedBytes >= quotaBytes;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="离线密文信箱队列"
      altitude="overlay"
      desktopVariant="modal"
      data-testid="offline-mailbox-overlay"
    >
      <div className="cc-mailbox-body">
        <div className="cc-mailbox-quota-box" data-testid="mailbox-quota-box">
          <div className="cc-mailbox-quota-head">
            <span>中继密文配额（零明文 · 7 天 TTL）</span>
            <span className="cc-tabular" data-testid="mailbox-quota-ratio">
              {formatQuotaRatioMiB(usedBytes, quotaBytes)}
            </span>
          </div>
          <div className="cc-mailbox-quota-track" aria-hidden="true">
            <div
              className={`cc-mailbox-quota-fill${isFull ? ' cc-mailbox-quota-fill--danger' : ''}`}
              style={{ transform: `scaleX(${ratio})` }}
            />
          </div>
        </div>

        {actionError ? (
          <ErrorBanner
            summary={actionError.summary}
            hostLabel={actionError.hostId ?? undefined}
            recoveryLabel={actionError.recovery.label}
            onRecover={onRecoverActionError}
            data-testid="mailbox-action-error-banner"
          />
        ) : null}

        {consumedNotice ? (
          <div className="cc-skipped-banner" role="status" data-testid="mailbox-consumed-notice">
            <div className="cc-skipped-banner-main">
              <div className="cc-skipped-banner-title">
                <Badge tone="success" dot>
                  已接收执行
                </Badge>
                <span>{consumedNotice}</span>
              </div>
              <p className="cc-skipped-banner-desc">
                宿主机在撤回前已上线拉取并签发销毁回执，当前事件游标已自动对齐。
              </p>
            </div>
            <Button variant="ghost" size="sm" onClick={onDismissConsumedNotice}>
              知道了
            </Button>
          </div>
        ) : null}

        {items.length === 0 ? (
          <EmptyState
            title="离线密文信箱为空"
            description="当前没有等待宿主机上线的离线指令。"
            data-testid="mailbox-empty-state"
          />
        ) : (
          <div className="cc-mailbox-list" data-testid="mailbox-queue-list">
            {items.map((item) => {
              const revoking = revokingIds.has(item.clientCmdId);
              return (
                <div
                  key={item.clientCmdId}
                  className="cc-mailbox-item"
                  data-testid={`mailbox-item-${item.clientCmdId.slice(-4)}`}
                >
                  <div className="cc-mailbox-item-info">
                    <span className="cc-mailbox-item-summary">{item.summaryLabel}</span>
                    <div className="cc-mailbox-item-meta">
                      <Badge tone="warning">已加密暂存</Badge>
                      <span className="cc-tabular">{formatByteSizeCompact(item.byteLen)}</span>
                      <span translate="no">{item.clientCmdId.slice(-8)}</span>
                    </div>
                  </div>
                  <Button
                    variant="secondary"
                    size="md"
                    loading={revoking}
                    loadingDelayMs={150}
                    loadingLabel="正在撤回离线指令…"
                    onClick={() => onRevokeItem(item.clientCmdId)}
                    data-testid={`mailbox-revoke-${item.clientCmdId.slice(-4)}`}
                  >
                    撤回
                  </Button>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </ResponsiveOverlay>
  );
}
