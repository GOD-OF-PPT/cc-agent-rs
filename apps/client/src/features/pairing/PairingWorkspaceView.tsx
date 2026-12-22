import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AppError,
  AuthorizedClientSummary,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  OfflineSkippedNotice,
  PairingRevokedNotice,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  QuietContactFooter,
  useScopedDraft,
  useTheme,
} from '../../design-system';
import {
  ConnectionDiagnosticsOverlay,
  ConnectionErrorBanners,
  HostConnectionPill,
  OfflineMailboxOverlay,
  OfflineQueuedBanner,
  OfflineSkippedBanner,
  RestoredDraftSlot,
  UpgradeGuideOverlay,
} from '../connection';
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

function isCoarseOrMobile(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(max-width: 767px), (pointer: coarse)').matches;
}

export function PairingWorkspaceView() {
  const bridge = useClientBridge();
  const { theme, toggleTheme } = useTheme();

  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [selectedHostId, setSelectedHostId] = useState<string | null>(null);
  const [clients, setClients] = useState<AuthorizedClientSummary[]>([]);
  const [snapshotsByHost, setSnapshotsByHost] = useState<Record<string, HostConnectionSnapshot>>(
    {},
  );
  const [queueByHost, setQueueByHost] = useState<Record<string, OfflineQueueItem[]>>({});
  const [newlyPairedHostId, setNewlyPairedHostId] = useState<string | null>(null);
  const [wizardOpen, setWizardOpen] = useState(false);
  const [devicesOpen, setDevicesOpen] = useState(false);
  const [hostPopoverOpen, setHostPopoverOpen] = useState(false);
  const [mailboxOpen, setMailboxOpen] = useState(false);
  const [upgradeGuideOpen, setUpgradeGuideOpen] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const [revokingPubkeys, setRevokingPubkeys] = useState<ReadonlySet<string>>(() => new Set());
  const [revokingOfflineIds, setRevokingOfflineIds] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [revokeError, setRevokeError] = useState<AppError | null>(null);
  const [connectionActionError, setConnectionActionError] = useState<AppError | null>(null);
  const [failedRevokeClient, setFailedRevokeClient] = useState<AuthorizedClientSummary | null>(
    null,
  );
  const [loadError, setLoadError] = useState<AppError | null>(null);
  const [revokedNotice, setRevokedNotice] = useState<PairingRevokedNotice | null>(null);
  const [consumedNotice, setConsumedNotice] = useState<string | null>(null);
  const [skippedNotice, setSkippedNotice] = useState<OfflineSkippedNotice | null>(null);

  const hostSwitcherRef = useRef<HTMLDivElement | null>(null);
  const restoredDraftInputRef = useRef<HTMLInputElement | null>(null);
  const selectedHostIdRef = useRef<string | null>(null);
  const hostLoadSeqRef = useRef(0);
  const liveSnapshotVerRef = useRef<Record<string, number>>({});
  const liveQueueVerRef = useRef<Record<string, number>>({});

  const activeHost: HostSummary | null =
    hosts.find((h) => h.hostId === selectedHostId) ?? hosts[0] ?? null;
  selectedHostIdRef.current = activeHost?.hostId ?? null;

  const activeSnapshot: HostConnectionSnapshot | null = activeHost
    ? (snapshotsByHost[activeHost.hostId] ?? null)
    : null;
  const activeQueue: OfflineQueueItem[] = activeHost ? (queueByHost[activeHost.hostId] ?? []) : [];

  const draftScopeKey = activeHost ? `${activeHost.hostId}:default` : 'unpaired:default';
  const [restoredDraft, setRestoredDraft] = useScopedDraft(draftScopeKey);

  const loadHostDetails = useCallback(
    async (hostId: string, seq: number) => {
      const snapVerBefore = liveSnapshotVerRef.current[hostId] ?? 0;
      const queueVerBefore = liveQueueVerRef.current[hostId] ?? 0;
      const [nextClients, nextSnapshot, nextQueue] = await Promise.all([
        bridge.listAuthorizedClients(hostId),
        bridge.getConnectionSnapshot(hostId),
        bridge.listOfflineQueue(hostId),
      ]);
      if (hostLoadSeqRef.current !== seq) return;
      setClients(nextClients);
      if ((liveSnapshotVerRef.current[hostId] ?? 0) === snapVerBefore) {
        setSnapshotsByHost((prev) => ({ ...prev, [hostId]: nextSnapshot }));
      }
      if ((liveQueueVerRef.current[hostId] ?? 0) === queueVerBefore) {
        setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
      }
    },
    [bridge],
  );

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
            : (nextHosts[0]?.hostId ?? null);
        setSelectedHostId(targetId);
        if (targetId) {
          await loadHostDetails(targetId, seq);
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
    [bridge, loadHostDetails],
  );

  useEffect(() => {
    void refreshHostState();
  }, [refreshHostState]);

  useEffect(() => {
    return bridge.subscribePairingEvents((event) => {
      if (event.type === 'sas_confirmed') {
        // Invalidate any stale in-flight initial listHosts() so it cannot clobber newly paired hosts
        hostLoadSeqRef.current += 1;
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
        const snapVerBefore = liveSnapshotVerRef.current[confirmedHost.hostId] ?? 0;
        const queueVerBefore = liveQueueVerRef.current[confirmedHost.hostId] ?? 0;
        void bridge.getConnectionSnapshot(confirmedHost.hostId).then((snap) => {
          if ((liveSnapshotVerRef.current[confirmedHost.hostId] ?? 0) === snapVerBefore) {
            setSnapshotsByHost((prev) => ({ ...prev, [confirmedHost.hostId]: snap }));
          }
        });
        void bridge.listOfflineQueue(confirmedHost.hostId).then((items) => {
          if ((liveQueueVerRef.current[confirmedHost.hostId] ?? 0) === queueVerBefore) {
            setQueueByHost((prev) => ({ ...prev, [confirmedHost.hostId]: items }));
          }
        });
      } else if (event.type === 'device_revoked') {
        const notice = event.revokedNotice;
        setDevicesOpen(false);
        setHostPopoverOpen(false);
        setMailboxOpen(false);
        setUpgradeGuideOpen(false);
        setRevokeError(null);
        setRevokedNotice(notice);
        void refreshHostState();
      }
    });
  }, [bridge, refreshHostState]);

  useEffect(() => {
    return bridge.subscribeConnectionEvents((event) => {
      if (event.type === 'snapshot_updated') {
        const snap = event.snapshot;
        liveSnapshotVerRef.current[snap.hostId] =
          (liveSnapshotVerRef.current[snap.hostId] ?? 0) + 1;
        setSnapshotsByHost((prev) => ({ ...prev, [snap.hostId]: snap }));
        setHosts((prev) =>
          prev.map((h) =>
            h.hostId === snap.hostId
              ? {
                  ...h,
                  alias: snap.hostAlias,
                  online: snap.phase === 'ready' || snap.phase === 'syncing',
                  rttMs: snap.rttUs === null ? null : Math.max(0, Math.round(snap.rttUs / 1000)),
                  routeTier: snap.routeTier,
                  lastEventSeq: snap.lastEventSeq,
                }
              : h,
          ),
        );
      } else if (event.type === 'queue_updated') {
        liveQueueVerRef.current[event.hostId] = (liveQueueVerRef.current[event.hostId] ?? 0) + 1;
        setQueueByHost((prev) => ({ ...prev, [event.hostId]: event.items }));
      } else if (event.type === 'offline_command_consumed') {
        setConsumedNotice(event.message);
      } else if (event.type === 'offline_command_skipped') {
        setSkippedNotice(event.notice);
      }
    });
  }, [bridge]);

  useEffect(() => {
    const triggerForegroundCatchup = () => {
      if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return;
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      void bridge
        .reconnectHostNow(hostId)
        .then(async (nextSnap) => {
          if (selectedHostIdRef.current !== hostId) return;
          liveSnapshotVerRef.current[hostId] = (liveSnapshotVerRef.current[hostId] ?? 0) + 1;
          setSnapshotsByHost((prev) => ({ ...prev, [hostId]: nextSnap }));
          const nextQueue = await bridge.listOfflineQueue(hostId);
          if (selectedHostIdRef.current !== hostId) return;
          liveQueueVerRef.current[hostId] = (liveQueueVerRef.current[hostId] ?? 0) + 1;
          setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
        })
        .catch(() => {
          // Structured error state surfaces via active snapshot or explicit user retry
        });
    };

    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', triggerForegroundCatchup);
    }
    if (typeof window !== 'undefined') {
      window.addEventListener('online', triggerForegroundCatchup);
    }
    return () => {
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', triggerForegroundCatchup);
      }
      if (typeof window !== 'undefined') {
        window.removeEventListener('online', triggerForegroundCatchup);
      }
    };
  }, [bridge]);

  const handleSelectHost = useCallback(
    async (hostId: string) => {
      const seq = ++hostLoadSeqRef.current;
      setSelectedHostId(hostId);
      setHostPopoverOpen(false);
      setRevokeError(null);
      setConnectionActionError(null);
      setFailedRevokeClient(null);
      setConsumedNotice(null);
      try {
        await loadHostDetails(hostId, seq);
      } catch (err) {
        if (hostLoadSeqRef.current !== seq) return;
        setRevokeError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId,
                harness: null,
                summary: '读取该宿主机状态失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试读取' },
              },
        );
      }
    },
    [loadHostDetails],
  );

  const handleReconnectNow = useCallback(async () => {
    if (!activeHost) return;
    const targetHostId = activeHost.hostId;
    const targetHostAlias = activeHost.alias;
    setConnectionActionError(null);
    setReconnecting(true);
    try {
      const nextSnap = await bridge.reconnectHostNow(targetHostId);
      liveSnapshotVerRef.current[targetHostId] =
        (liveSnapshotVerRef.current[targetHostId] ?? 0) + 1;
      setSnapshotsByHost((prev) => ({ ...prev, [targetHostId]: nextSnap }));
    } catch (err) {
      if (selectedHostIdRef.current === targetHostId) {
        setConnectionActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'RELAY_UNREACHABLE',
                hostId: targetHostAlias,
                harness: null,
                summary: '重新探测宿主机路由失败，请检查网络或守护进程后重试',
                recovery: { kind: 'reconnect_now', label: '立即重连' },
              },
        );
      }
    } finally {
      setReconnecting(false);
    }
  }, [activeHost, bridge]);

  const handleRevokeOfflineItem = useCallback(
    async (clientCmdId: string) => {
      if (!activeHost) return;
      const targetHostId = activeHost.hostId;
      const targetHostAlias = activeHost.alias;
      setConnectionActionError(null);
      setRevokingOfflineIds((prev) => {
        const next = new Set(prev);
        next.add(clientCmdId);
        return next;
      });
      try {
        try {
          await bridge.sendCommand(targetHostId, {
            type: 'revoke_offline_command',
            target_cmd_id: clientCmdId,
          });
        } catch (err) {
          if (isStructuredAppError(err) && err.code === 'OFFLINE_CMD_ALREADY_CONSUMED') {
            // Graceful non-error transition per S-05 §3 & §4.2 (event_seq synced by bridge & refreshed below)
            setConsumedNotice('宿主机已上线接收执行');
          } else if (isStructuredAppError(err) && err.code === 'DEVICE_REVOKED') {
            setMailboxOpen(false);
            setRevokedNotice({
              hostId: targetHostId,
              hostAlias: targetHostAlias,
              reasonCode: 'DEVICE_REVOKED',
            });
            await refreshHostState();
          } else if (selectedHostIdRef.current === targetHostId) {
            setConnectionActionError(
              isStructuredAppError(err)
                ? err
                : {
                    code: 'RELAY_UNREACHABLE',
                    hostId: targetHostAlias,
                    harness: null,
                    summary: '撤回离线指令失败，请检查与中继节点的连接后重试',
                    recovery: { kind: 'reconnect_now', label: '立即重连' },
                  },
            );
          }
        }

        try {
          const snapVerBefore = liveSnapshotVerRef.current[targetHostId] ?? 0;
          const queueVerBefore = liveQueueVerRef.current[targetHostId] ?? 0;
          const [nextSnap, nextQueue] = await Promise.all([
            bridge.getConnectionSnapshot(targetHostId),
            bridge.listOfflineQueue(targetHostId),
          ]);
          if (selectedHostIdRef.current === targetHostId) {
            if ((liveSnapshotVerRef.current[targetHostId] ?? 0) === snapVerBefore) {
              setSnapshotsByHost((prev) => ({ ...prev, [targetHostId]: nextSnap }));
            }
            if ((liveQueueVerRef.current[targetHostId] ?? 0) === queueVerBefore) {
              setQueueByHost((prev) => ({ ...prev, [targetHostId]: nextQueue }));
            }
          }
        } catch {
          // Do not mask primary outcome or leave button stuck loading if post-revoke refresh fails
        }
      } finally {
        setRevokingOfflineIds((prev) => {
          const next = new Set(prev);
          next.delete(clientCmdId);
          return next;
        });
      }
    },
    [activeHost, bridge, refreshHostState],
  );

  const handleRestoreSkippedDraft = useCallback(
    (draft: string) => {
      setRestoredDraft(draft);
      setSkippedNotice(null);
      if (!isCoarseOrMobile()) {
        window.requestAnimationFrame(() => {
          restoredDraftInputRef.current?.focus();
        });
      }
    },
    [setRestoredDraft],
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

  const latestOfflineItem: OfflineQueueItem | null =
    activeQueue.length > 0 ? (activeQueue[activeQueue.length - 1] ?? null) : null;
  const activeSkippedNotice =
    skippedNotice && activeHost && skippedNotice.hostId === activeHost.hostId
      ? skippedNotice
      : null;

  return (
    <div className="cc-pairing-shell" data-testid="pairing-workspace-shell">
      {activeHost ? (
        <header className="cc-pairing-topbar" data-testid="pairing-topbar">
          <div className="cc-pairing-topbar-left" ref={hostSwitcherRef}>
            <HostConnectionPill
              host={activeHost}
              snapshot={activeSnapshot}
              onClick={() => setHostPopoverOpen(true)}
            />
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

      <main className={`cc-pairing-main${activeHost ? ' cc-pairing-main--ready' : ''}`}>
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
          <div className="cc-conn-banner-stack">
            <ConnectionErrorBanners
              statusError={activeSnapshot?.statusError ?? connectionActionError}
              onManageOfflineQueue={() => setMailboxOpen(true)}
              onOpenUpgradeGuide={() => setUpgradeGuideOpen(true)}
              onReconnectNow={() => {
                void handleReconnectNow();
              }}
            />

            {activeSnapshot &&
            activeSnapshot.routeTier === 'offline' &&
            activeSnapshot.offlineQueuedCount > 0 ? (
              <OfflineQueuedBanner
                snapshot={activeSnapshot}
                latestItem={latestOfflineItem}
                revokingLatest={
                  latestOfflineItem ? revokingOfflineIds.has(latestOfflineItem.clientCmdId) : false
                }
                onOpenQueue={() => setMailboxOpen(true)}
                onRevokeLatest={() => {
                  if (latestOfflineItem) {
                    void handleRevokeOfflineItem(latestOfflineItem.clientCmdId);
                  }
                }}
              />
            ) : null}

            {activeSkippedNotice ? (
              <OfflineSkippedBanner
                notice={activeSkippedNotice}
                onRestoreDraft={handleRestoreSkippedDraft}
                onDismiss={() => setSkippedNotice(null)}
              />
            ) : null}

            {restoredDraft.length > 0 ? (
              <RestoredDraftSlot
                hostAlias={activeHost.alias}
                value={restoredDraft}
                onChange={setRestoredDraft}
                onClear={() => setRestoredDraft('')}
                inputRef={restoredDraftInputRef}
              />
            ) : null}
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

      <ConnectionDiagnosticsOverlay
        open={hostPopoverOpen}
        onClose={() => setHostPopoverOpen(false)}
        anchorRef={hostSwitcherRef}
        hosts={hosts}
        activeHost={activeHost}
        snapshot={activeSnapshot}
        reconnecting={reconnecting}
        onSelectHost={(hostId) => {
          void handleSelectHost(hostId);
        }}
        onReconnectNow={() => {
          void handleReconnectNow();
        }}
        onOpenOfflineQueue={() => setMailboxOpen(true)}
        onPairNewDevice={() => setWizardOpen(true)}
      />

      <OfflineMailboxOverlay
        open={mailboxOpen}
        onClose={() => setMailboxOpen(false)}
        snapshot={activeSnapshot}
        items={activeQueue}
        revokingIds={revokingOfflineIds}
        consumedNotice={consumedNotice}
        actionError={connectionActionError}
        onDismissConsumedNotice={() => setConsumedNotice(null)}
        onRecoverActionError={() => {
          setConnectionActionError(null);
          void handleReconnectNow();
        }}
        onRevokeItem={(cmdId) => {
          void handleRevokeOfflineItem(cmdId);
        }}
      />

      <UpgradeGuideOverlay
        open={upgradeGuideOpen}
        onClose={() => setUpgradeGuideOpen(false)}
        snapshot={activeSnapshot}
      />
    </div>
  );
}
