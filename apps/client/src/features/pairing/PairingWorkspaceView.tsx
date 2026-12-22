import { useCallback, useEffect, useRef, useState } from 'react';
import type { AppError, AuthorizedClientSummary, HostSummary } from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import type { PairingRevokedNotice } from '../../bridge/types';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  QuietContactFooter,
  ResponsiveOverlay,
  useTheme,
} from '../../design-system';
import { AuthorizedDevicesList, AuthorizedDevicesOverlay } from './AuthorizedDevicesOverlay';
import { PairingWizardOverlay } from './PairingWizardOverlay';
import './PairingWorkspaceView.css';

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export function PairingWorkspaceView() {
  const bridge = useClientBridge();
  const { theme, toggleTheme } = useTheme();

  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [selectedHostId, setSelectedHostId] = useState<string | null>(null);
  const [clients, setClients] = useState<AuthorizedClientSummary[]>([]);
  const [newlyPairedHostId, setNewlyPairedHostId] = useState<string | null>(null);
  const [wizardOpen, setWizardOpen] = useState(false);
  const [devicesOpen, setDevicesOpen] = useState(false);
  const [hostPopoverOpen, setHostPopoverOpen] = useState(false);
  const [revokingPubkeys, setRevokingPubkeys] = useState<ReadonlySet<string>>(() => new Set());
  const [revokeError, setRevokeError] = useState<AppError | null>(null);
  const [failedRevokeClient, setFailedRevokeClient] = useState<AuthorizedClientSummary | null>(null);
  const [loadError, setLoadError] = useState<AppError | null>(null);
  const [revokedNotice, setRevokedNotice] = useState<PairingRevokedNotice | null>(null);

  const hostSwitcherRef = useRef<HTMLDivElement | null>(null);
  const selectedHostIdRef = useRef<string | null>(null);
  const hostLoadSeqRef = useRef(0);

  const activeHost: HostSummary | null =
    hosts.find((h) => h.hostId === selectedHostId) ?? hosts[0] ?? null;
  selectedHostIdRef.current = activeHost?.hostId ?? null;

  const refreshHostState = useCallback(
    async (preferredHostId?: string | null) => {
      const seq = ++hostLoadSeqRef.current;
      try {
        setLoadError(null);
        const nextHosts = await bridge.listHosts();
        if (hostLoadSeqRef.current !== seq) return;
        setHosts(nextHosts);
        const targetId =
          preferredHostId && nextHosts.some((h) => h.hostId === preferredHostId)
            ? preferredHostId
            : nextHosts[0]?.hostId ?? null;
        setSelectedHostId(targetId);
        if (targetId) {
          const nextClients = await bridge.listAuthorizedClients(targetId);
          if (hostLoadSeqRef.current !== seq) return;
          setClients(nextClients);
        } else {
          setClients([]);
        }
      } catch (err) {
        if (hostLoadSeqRef.current !== seq) return;
        setLoadError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: preferredHostId ?? '目标宿主机',
                harness: null,
                summary: '读取已配对宿主机列表失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试读取' },
              },
        );
      }
    },
    [bridge],
  );

  useEffect(() => {
    void refreshHostState();
  }, [refreshHostState]);

  useEffect(() => {
    return bridge.subscribePairingEvents((event) => {
      if (event.type === 'sas_confirmed' && event.host) {
        const confirmedHost = event.host;
        setRevokedNotice(null);
        setNewlyPairedHostId(confirmedHost.hostId);
        setHosts((prev) => [
          confirmedHost,
          ...prev.filter((h) => h.hostId !== confirmedHost.hostId),
        ]);
        setSelectedHostId(confirmedHost.hostId);
        if (event.authorizedClients) {
          setClients(event.authorizedClients);
        } else {
          void bridge.listAuthorizedClients(confirmedHost.hostId).then(setClients);
        }
      } else if (event.type === 'device_revoked' && event.revokedNotice) {
        const notice = event.revokedNotice;
        setDevicesOpen(false);
        setHostPopoverOpen(false);
        setRevokeError(null);
        setRevokedNotice(notice);
        void refreshHostState();
      }
    });
  }, [bridge, refreshHostState]);

  const handleSelectHost = useCallback(
    async (hostId: string) => {
      const seq = ++hostLoadSeqRef.current;
      setSelectedHostId(hostId);
      setHostPopoverOpen(false);
      setRevokeError(null);
      setFailedRevokeClient(null);
      try {
        const nextClients = await bridge.listAuthorizedClients(hostId);
        if (hostLoadSeqRef.current !== seq) return;
        setClients(nextClients);
      } catch (err) {
        if (hostLoadSeqRef.current !== seq) return;
        setRevokeError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId,
                harness: null,
                summary: '读取该宿主机已授权设备失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试读取' },
              },
        );
      }
    },
    [bridge],
  );

  const handleRevokeDevice = useCallback(
    async (client: AuthorizedClientSummary) => {
      if (!activeHost || client.isCurrentDevice) return;
      const targetHostId = activeHost.hostId;
      const targetHostAlias = activeHost.alias;
      setRevokeError(null);
      setFailedRevokeClient(null);
      setRevokingPubkeys((prev) => {
        const next = new Set(prev);
        next.add(client.clientPubkeyHex);
        return next;
      });
      try {
        await bridge.sendCommand(targetHostId, {
          type: 'revoke_authorized_client',
          client_pubkey_hex: client.clientPubkeyHex,
        });
        const nextHosts = await bridge.listHosts();
        setHosts(nextHosts);
        if (selectedHostIdRef.current === targetHostId) {
          const nextClients = await bridge.listAuthorizedClients(targetHostId);
          if (selectedHostIdRef.current === targetHostId) {
            setClients(nextClients);
          }
        }
      } catch (err) {
        const mapped: AppError = isStructuredAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              hostId: targetHostAlias,
              harness: null,
              summary: '吊销设备失败，请确认宿主机在线后重试',
              recovery: { kind: 'retry_operation', label: '重试操作' },
            };
        if (mapped.code === 'DEVICE_REVOKED') {
          setDevicesOpen(false);
          setRevokedNotice({
            hostId: targetHostId,
            hostAlias: targetHostAlias,
            reasonCode: 'DEVICE_REVOKED',
          });
          await refreshHostState();
        } else if (selectedHostIdRef.current === targetHostId) {
          setRevokeError(mapped);
          setFailedRevokeClient(client);
        }
      } finally {
        setRevokingPubkeys((prev) => {
          const next = new Set(prev);
          next.delete(client.clientPubkeyHex);
          return next;
        });
      }
    },
    [activeHost, bridge, refreshHostState],
  );

  const handleRecoverRevokeError = useCallback(() => {
    const retryTarget = failedRevokeClient;
    setRevokeError(null);
    setFailedRevokeClient(null);
    if (retryTarget) {
      void handleRevokeDevice(retryTarget);
    } else if (activeHost) {
      void handleSelectHost(activeHost.hostId);
    }
  }, [failedRevokeClient, handleRevokeDevice, activeHost, handleSelectHost]);

  return (
    <div className="cc-pairing-shell" data-testid="pairing-workspace-shell">
      {activeHost ? (
        <header className="cc-pairing-topbar" data-testid="pairing-topbar">
          <div className="cc-pairing-topbar-left" ref={hostSwitcherRef}>
            <Button
              variant="secondary"
              size="md"
              onClick={() => setHostPopoverOpen(true)}
              data-testid="host-switcher-btn"
            >
              <span className="cc-host-switcher-content">
                <Badge tone={activeHost.online ? 'success' : 'warning'} dot>
                  {activeHost.online ? '在线' : '离线'}
                </Badge>
                <span translate="no">{activeHost.alias}</span>
              </span>
            </Button>
          </div>

          <div className="cc-pairing-topbar-actions">
            <Button
              variant="secondary"
              size="md"
              onClick={() => setDevicesOpen(true)}
              data-testid="open-devices-btn"
            >
              已授权设备（<span className="cc-tabular-num">{clients.length}</span>）
            </Button>
            <Button
              variant="primary"
              size="md"
              onClick={() => setWizardOpen(true)}
              data-testid="topbar-pair-new-btn"
            >
              配对新设备
            </Button>
            <IconButton
              ariaLabel={theme === 'dark' ? '切换浅色主题' : '切换深色主题'}
              onClick={toggleTheme}
              data-testid="topbar-theme-toggle"
            >
              <span aria-hidden="true">{theme === 'dark' ? '☀' : '☾'}</span>
            </IconButton>
          </div>
        </header>
      ) : null}

      <main
        className={`cc-pairing-main${activeHost ? ' cc-pairing-main--ready' : ''}`}
      >
        {loadError ? (
          <div className="cc-pairing-revoked-wrap">
            <ErrorBanner
              summary={loadError.summary}
              hostLabel={loadError.hostId ?? undefined}
              recoveryLabel={loadError.recovery.label}
              onRecover={() => {
                void refreshHostState(selectedHostId);
              }}
              data-testid="pairing-load-error-banner"
            />
          </div>
        ) : null}

        {revokedNotice ? (
          <div className="cc-pairing-revoked-wrap">
            <ErrorBanner
              summary="此设备授权已被宿主机吊销，连接已断开"
              hostLabel={revokedNotice.hostAlias}
              recoveryLabel="重新配对宿主机"
              onRecover={() => {
                setRevokedNotice(null);
                setWizardOpen(true);
              }}
              data-testid="device-revoked-banner"
            />
          </div>
        ) : null}

        {activeHost ? (
          <section
            className={`cc-host-card${
              newlyPairedHostId === activeHost.hostId ? ' cc-host-card--highlight' : ''
            }`}
            data-testid="paired-host-card"
          >
            <div className="cc-host-card-head">
              <div className="cc-host-identity">
                <div className="cc-host-title-row">
                  <h1 className="cc-host-name" translate="no">
                    {activeHost.alias}
                  </h1>
                  <Badge tone="success" dot>
                    E2EE 已配对
                  </Badge>
                  <Badge tone="neutral">
                    <span translate="no">{activeHost.osKind}</span>
                  </Badge>
                </div>
                <div className="cc-host-meta">
                  <span className="cc-host-id-code" translate="no">
                    {activeHost.hostId}
                  </span>
                  <span>·</span>
                  <span>Ed25519 / X25519 零知识信任已建立</span>
                </div>
              </div>

              <Button
                variant="secondary"
                size="md"
                onClick={() => setDevicesOpen(true)}
                data-testid="card-manage-devices-btn"
              >
                管理已授权设备
              </Button>
            </div>

            <div className="cc-section-header">
              <h2 className="cc-section-title">已授权设备列表</h2>
              <span className="cc-section-subtitle">
                任意其他设备均可秒级吊销，当前设备受保护无法自我吊销
              </span>
            </div>

            <AuthorizedDevicesList
              host={activeHost}
              clients={clients}
              revokingPubkeys={revokingPubkeys}
              revokeError={revokeError}
              onRecoverError={handleRecoverRevokeError}
              onRevoke={(client) => {
                void handleRevokeDevice(client);
              }}
              testIdPrefix="workspace-device"
            />
          </section>
        ) : (
          <EmptyState
            title="尚未配对宿主机"
            description="在宿主机运行 cc-daemon pair 后扫码或输入 8 位短码即可建立零知识加密连接。"
            actionLabel="配对第一台宿主机"
            onAction={() => setWizardOpen(true)}
            data-testid="home-empty-state"
          />
        )}
      </main>

      <QuietContactFooter />

      <PairingWizardOverlay open={wizardOpen} onClose={() => setWizardOpen(false)} />

      <AuthorizedDevicesOverlay
        open={devicesOpen}
        onClose={() => setDevicesOpen(false)}
        host={activeHost}
        clients={clients}
        revokingPubkeys={revokingPubkeys}
        revokeError={revokeError}
        onRecoverError={handleRecoverRevokeError}
        onRevoke={(client) => {
          void handleRevokeDevice(client);
        }}
        onPairNewDevice={() => setWizardOpen(true)}
      />

      <ResponsiveOverlay
        open={hostPopoverOpen}
        onClose={() => setHostPopoverOpen(false)}
        title="已配对宿主机"
        altitude="popover"
        desktopVariant="popover"
        anchorRef={hostSwitcherRef}
        data-testid="host-switcher-popover"
      >
        <div className="cc-host-popover-list">
          {hosts.map((host) => (
            <Button
              key={host.hostId}
              variant={host.hostId === activeHost?.hostId ? 'primary' : 'secondary'}
              size="md"
              className="cc-host-popover-item"
              onClick={() => {
                void handleSelectHost(host.hostId);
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
          <Button
            variant="ghost"
            size="md"
            className="cc-host-popover-item"
            onClick={() => {
              setHostPopoverOpen(false);
              setWizardOpen(true);
            }}
            data-testid="host-popover-pair-new-btn"
          >
            + 配对新设备
          </Button>
        </div>
      </ResponsiveOverlay>
    </div>
  );
}
