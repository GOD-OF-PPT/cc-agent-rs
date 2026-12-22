import type { AppError, AuthorizedClientSummary, HostSummary } from '../../bridge/generated';
import { Badge, Button, ErrorBanner, MiddleTruncate, ResponsiveOverlay } from '../../design-system';

export interface AuthorizedDevicesListProps {
  host: HostSummary;
  clients: AuthorizedClientSummary[];
  revokingPubkeys: ReadonlySet<string>;
  revokeError: AppError | null;
  onRecoverError: () => void;
  onRevoke: (client: AuthorizedClientSummary) => void;
  testIdPrefix: string;
}

function formatPairedTime(ms: number): string {
  try {
    return new Intl.DateTimeFormat('zh-CN', {
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    }).format(new Date(ms));
  } catch {
    return String(ms);
  }
}

function DeviceFormIcon({ form }: { form: AuthorizedClientSummary['clientForm'] }) {
  if (form === 'mobile_pwa') {
    return (
      <span className="cc-device-icon" aria-hidden="true" title="移动端主屏幕 PWA">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
          <rect
            x="4"
            y="1.5"
            width="8"
            height="13"
            rx="1.5"
            stroke="currentColor"
            strokeWidth="1.4"
          />
          <line x1="6.5" y1="12" x2="9.5" y2="12" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
        </svg>
      </span>
    );
  }
  return (
    <span className="cc-device-icon" aria-hidden="true" title="桌面原生客户端">
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
        <rect
          x="1.5"
          y="2.5"
          width="13"
          height="9"
          rx="1.5"
          stroke="currentColor"
          strokeWidth="1.4"
        />
        <line x1="5" y1="13.5" x2="11" y2="13.5" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
      </svg>
    </span>
  );
}

export function AuthorizedDevicesList({
  host,
  clients,
  revokingPubkeys,
  revokeError,
  onRecoverError,
  onRevoke,
  testIdPrefix,
}: AuthorizedDevicesListProps) {
  return (
    <div className="cc-device-list" data-testid={`${testIdPrefix}-list`}>
      {revokeError ? (
        <ErrorBanner
          summary={revokeError.summary}
          hostLabel={host.alias}
          recoveryLabel={revokeError.recovery.label}
          onRecover={onRecoverError}
          data-testid={`${testIdPrefix}-error`}
        />
      ) : null}

      {clients.map((client) => {
        const isRevoking = revokingPubkeys.has(client.clientPubkeyHex);
        const shortKey = client.clientPubkeyHex.slice(0, 8);
        return (
          <article
            key={client.clientPubkeyHex}
            className={`cc-device-row${isRevoking ? ' cc-device-row--revoking' : ''}`}
            data-revoking={isRevoking ? 'true' : undefined}
            data-testid={`${testIdPrefix}-row-${client.isCurrentDevice ? 'current' : shortKey}`}
          >
            <div className="cc-device-info">
              <DeviceFormIcon form={client.clientForm} />
              <div className="cc-device-details">
                <div className="cc-device-name-row">
                  <span className="cc-device-alias" translate="no">
                    {client.deviceAlias}
                  </span>
                  {client.isCurrentDevice ? (
                    <Badge tone="accent" dot>
                      当前设备
                    </Badge>
                  ) : null}
                  <Badge tone="neutral">
                    {client.clientForm === 'mobile_pwa' ? (
                      <span translate="no">iOS PWA</span>
                    ) : (
                      '桌面原生'
                    )}
                  </Badge>
                </div>
                <div className="cc-device-meta">
                  <span className="cc-device-key">
                    <MiddleTruncate text={client.clientPubkeyHex} />
                  </span>
                  <span>配对于 {formatPairedTime(client.pairedAtMs)}</span>
                </div>
              </div>
            </div>

            <div className="cc-device-action">
              {client.isCurrentDevice ? (
                <Button
                  variant="danger"
                  size="md"
                  disabledReason="当前设备无法吊销自身，请使用其他已授权设备或宿主机终端吊销"
                  data-testid={`${testIdPrefix}-revoke-current`}
                >
                  吊销此设备
                </Button>
              ) : (
                <Button
                  variant="danger"
                  size="md"
                  loading={isRevoking}
                  loadingDelayMs={150}
                  loadingLabel="正在吊销设备…"
                  armToConfirm={{ armedLabel: '再次点击确认吊销', timeoutMs: 3000 }}
                  onClick={() => onRevoke(client)}
                  data-testid={`${testIdPrefix}-revoke-${shortKey}`}
                >
                  吊销此设备
                </Button>
              )}
            </div>
          </article>
        );
      })}
    </div>
  );
}

export interface AuthorizedDevicesOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  clients: AuthorizedClientSummary[];
  revokingPubkeys: ReadonlySet<string>;
  revokeError: AppError | null;
  onRecoverError: () => void;
  onRevoke: (client: AuthorizedClientSummary) => void;
  onPairNewDevice: () => void;
}

export function AuthorizedDevicesOverlay({
  open,
  onClose,
  host,
  clients,
  revokingPubkeys,
  revokeError,
  onRecoverError,
  onRevoke,
  onPairNewDevice,
}: AuthorizedDevicesOverlayProps) {
  if (!host) return null;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title={`已授权设备 · ${host.alias}`}
      altitude="overlay"
      desktopVariant="modal"
      data-testid="authorized-devices-overlay"
    >
      <AuthorizedDevicesList
        host={host}
        clients={clients}
        revokingPubkeys={revokingPubkeys}
        revokeError={revokeError}
        onRecoverError={onRecoverError}
        onRevoke={onRevoke}
        testIdPrefix="drawer-device"
      />
      <div className="cc-devices-footer">
        <Button
          variant="primary"
          size="md"
          onClick={() => {
            onClose();
            onPairNewDevice();
          }}
          data-testid="drawer-pair-new-btn"
        >
          配对新设备
        </Button>
      </div>
    </ResponsiveOverlay>
  );
}
