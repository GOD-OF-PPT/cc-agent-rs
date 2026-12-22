import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AppError,
  AuthorizedClientSummary,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  OfflineQueueItem,
  OfflineSkippedNotice,
  PairingRevokedNotice,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  QuietContactFooter,
  useTheme,
} from '../../design-system';
import {
  ConnectionDiagnosticsOverlay,
  ConnectionErrorBanners,
  HostConnectionPill,
  OfflineMailboxOverlay,
  OfflineQueuedBanner,
  OfflineSkippedBanner,
  UpgradeGuideOverlay,
} from '../connection';
import {
  EngineeringStreamView,
  type InlineOfflineRevokeOutcome,
  type RestoredDraftInjection,
} from '../stream';
import {
  HostDoctorSettingsOverlay,
  hasDoctorEnvironmentWarning,
  type SettingsTabKey,
} from '../settings';
import { AuthorizedDevicesOverlay } from './AuthorizedDevicesOverlay';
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
  const [snapshotsByHost, setSnapshotsByHost] = useState<Record<string, HostConnectionSnapshot>>(
    {},
  );
  const [queueByHost, setQueueByHost] = useState<Record<string, OfflineQueueItem[]>>({});
  const [doctorByHost, setDoctorByHost] = useState<Record<string, HostDoctorReport>>({});
  const [settingsByHost, setSettingsByHost] = useState<Record<string, EffectiveSettings>>({});
  const [doctorLoading, setDoctorLoading] = useState(false);
  const [settingsLoading, setSettingsLoading] = useState(false);
  const [doctorError, setDoctorError] = useState<AppError | null>(null);
  const [settingsLoadError, setSettingsLoadError] = useState<AppError | null>(null);
  const [wizardOpen, setWizardOpen] = useState(false);
  const [devicesOpen, setDevicesOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsInitialTab, setSettingsInitialTab] = useState<SettingsTabKey>('doctor');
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
  const [restoredDraftInjection, setRestoredDraftInjection] =
    useState<RestoredDraftInjection | null>(null);

  const hostSwitcherRef = useRef<HTMLDivElement | null>(null);
  const draftInjectSeqRef = useRef(0);
  const selectedHostIdRef = useRef<string | null>(null);
  const hostLoadSeqRef = useRef(0);
  const liveSnapshotVerRef = useRef<Record<string, number>>({});
  const liveQueueVerRef = useRef<Record<string, number>>({});
  const liveDoctorVerRef = useRef<Record<string, number>>({});
  const liveSettingsVerRef = useRef<Record<string, number>>({});
  const doctorByHostRef = useRef<Record<string, HostDoctorReport>>({});
  doctorByHostRef.current = doctorByHost;
  const settingsByHostRef = useRef<Record<string, EffectiveSettings>>({});
  settingsByHostRef.current = settingsByHost;

  const activeHost: HostSummary | null =
    hosts.find((h) => h.hostId === selectedHostId) ?? hosts[0] ?? null;
  selectedHostIdRef.current = activeHost?.hostId ?? null;

  const activeSnapshot: HostConnectionSnapshot | null = activeHost
    ? (snapshotsByHost[activeHost.hostId] ?? null)
    : null;
  const activeQueue: OfflineQueueItem[] = activeHost ? (queueByHost[activeHost.hostId] ?? []) : [];
  const activeDoctor: HostDoctorReport | null = activeHost
    ? (doctorByHost[activeHost.hostId] ?? null)
    : null;
  const activeSettings: EffectiveSettings | null = activeHost
    ? (settingsByHost[activeHost.hostId] ?? null)
    : null;
  const showDoctorWarningDot = hasDoctorEnvironmentWarning(activeDoctor);

  const loadHostDetails = useCallback(
    async (hostId: string, seq: number) => {
      const snapVerBefore = liveSnapshotVerRef.current[hostId] ?? 0;
      const queueVerBefore = liveQueueVerRef.current[hostId] ?? 0;
      const doctorVerBefore = liveDoctorVerRef.current[hostId] ?? 0;
      const settingsVerBefore = liveSettingsVerRef.current[hostId] ?? 0;
      setDoctorLoading(true);
      setSettingsLoading(true);
      setDoctorError(null);
      setSettingsLoadError(null);
      try {
        const [nextClients, nextSnapshot, nextQueue, nextDoctor, nextSettings] = await Promise.all([
          bridge.listAuthorizedClients(hostId),
          bridge.getConnectionSnapshot(hostId),
          bridge.listOfflineQueue(hostId),
          bridge.getHostDoctor(hostId),
          bridge.getEffectiveSettings(hostId),
        ]);
        if (hostLoadSeqRef.current !== seq) return;
        setClients(nextClients);
        if ((liveSnapshotVerRef.current[hostId] ?? 0) === snapVerBefore) {
          setSnapshotsByHost((prev) => ({ ...prev, [hostId]: nextSnapshot }));
        }
        if ((liveQueueVerRef.current[hostId] ?? 0) === queueVerBefore) {
          setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
        }
        if ((liveDoctorVerRef.current[hostId] ?? 0) === doctorVerBefore) {
          setDoctorByHost((prev) => ({ ...prev, [hostId]: nextDoctor }));
        }
        if ((liveSettingsVerRef.current[hostId] ?? 0) === settingsVerBefore) {
          setSettingsByHost((prev) => ({ ...prev, [hostId]: nextSettings }));
        }
      } finally {
        if (hostLoadSeqRef.current === seq) {
          setDoctorLoading(false);
          setSettingsLoading(false);
        }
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
        setHosts((prev) => [
          confirmedHost,
          ...prev.filter((h) => h.hostId !== confirmedHost.hostId),
        ]);
        setSelectedHostId(confirmedHost.hostId);
        if (event.authorizedClients) {
          setClients(event.authorizedClients);
        } else {
          void bridge
            .listAuthorizedClients(confirmedHost.hostId)
            .then(setClients)
            .catch(() => {});
        }
        const snapVerBefore = liveSnapshotVerRef.current[confirmedHost.hostId] ?? 0;
        const queueVerBefore = liveQueueVerRef.current[confirmedHost.hostId] ?? 0;
        const doctorVerBefore = liveDoctorVerRef.current[confirmedHost.hostId] ?? 0;
        const settingsVerBefore = liveSettingsVerRef.current[confirmedHost.hostId] ?? 0;
        void bridge
          .getConnectionSnapshot(confirmedHost.hostId)
          .then((snap) => {
            if ((liveSnapshotVerRef.current[confirmedHost.hostId] ?? 0) === snapVerBefore) {
              setSnapshotsByHost((prev) => ({ ...prev, [confirmedHost.hostId]: snap }));
            }
          })
          .catch(() => {});
        void bridge
          .listOfflineQueue(confirmedHost.hostId)
          .then((items) => {
            if ((liveQueueVerRef.current[confirmedHost.hostId] ?? 0) === queueVerBefore) {
              setQueueByHost((prev) => ({ ...prev, [confirmedHost.hostId]: items }));
            }
          })
          .catch(() => {});
        void bridge
          .getHostDoctor(confirmedHost.hostId)
          .then((report) => {
            if ((liveDoctorVerRef.current[confirmedHost.hostId] ?? 0) === doctorVerBefore) {
              setDoctorByHost((prev) => ({ ...prev, [confirmedHost.hostId]: report }));
            }
          })
          .catch(() => {});
        void bridge
          .getEffectiveSettings(confirmedHost.hostId)
          .then((settings) => {
            if ((liveSettingsVerRef.current[confirmedHost.hostId] ?? 0) === settingsVerBefore) {
              setSettingsByHost((prev) => ({ ...prev, [confirmedHost.hostId]: settings }));
            }
          })
          .catch(() => {});
      } else if (event.type === 'device_revoked') {
        const notice = event.revokedNotice;
        setDevicesOpen(false);
        setSettingsOpen(false);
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
    return bridge.subscribeEvents('*', (batch) => {
      for (const env of batch) {
        if (env.event.kind === 'host_doctor_updated') {
          const { tools_json, service_active } = env.event;
          liveDoctorVerRef.current[env.hostId] =
            (liveDoctorVerRef.current[env.hostId] ?? 0) + 1;
          setDoctorByHost((prev) => ({
            ...prev,
            [env.hostId]: {
              hostId: env.hostId,
              serviceActive: service_active,
              toolsJson: tools_json,
              checkedAtMs: env.tsMs,
            },
          }));
          if (selectedHostIdRef.current === env.hostId) {
            setDoctorError(null);
          }
        } else if (env.event.kind === 'host_settings_updated') {
          const updated = env.event.settings;
          liveSettingsVerRef.current[env.hostId] =
            (liveSettingsVerRef.current[env.hostId] ?? 0) + 1;
          setSettingsByHost((prev) => ({
            ...prev,
            [env.hostId]: updated,
          }));
          if (selectedHostIdRef.current === env.hostId) {
            setSettingsLoadError(null);
          }
        }
      }
    });
  }, [bridge]);

  const refreshDoctorForHost = useCallback(
    (hostId: string) => {
      const doctorVerBefore = liveDoctorVerRef.current[hostId] ?? 0;
      setDoctorError(null);
      if (!doctorByHostRef.current[hostId]) {
        setDoctorLoading(true);
      }
      void bridge
        .getHostDoctor(hostId)
        .then((report) => {
          if ((liveDoctorVerRef.current[hostId] ?? 0) === doctorVerBefore) {
            setDoctorByHost((prev) => ({ ...prev, [hostId]: report }));
          }
        })
        .catch((err: unknown) => {
          if (selectedHostIdRef.current !== hostId) return;
          setDoctorError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'HOST_DOCTOR_TIMEOUT',
                  hostId,
                  harness: null,
                  summary: '读取宿主机环境体检快照失败，请重试',
                  recovery: { kind: 'retry_load_doctor', label: '重试读取' },
                },
          );
        })
        .finally(() => {
          if (selectedHostIdRef.current === hostId) {
            setDoctorLoading(false);
          }
        });
    },
    [bridge],
  );

  const refreshSettingsForHost = useCallback(
    (hostId: string) => {
      const settingsVerBefore = liveSettingsVerRef.current[hostId] ?? 0;
      setSettingsLoadError(null);
      if (!settingsByHostRef.current[hostId]) {
        setSettingsLoading(true);
      }
      void bridge
        .getEffectiveSettings(hostId)
        .then((settings) => {
          if ((liveSettingsVerRef.current[hostId] ?? 0) === settingsVerBefore) {
            setSettingsByHost((prev) => ({ ...prev, [hostId]: settings }));
          }
        })
        .catch((err: unknown) => {
          if (selectedHostIdRef.current !== hostId) return;
          setSettingsLoadError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId,
                  harness: null,
                  summary: '读取宿主机全局设置失败，请重试',
                  recovery: { kind: 'retry_load_settings', label: '重试读取' },
                },
          );
        })
        .finally(() => {
          if (selectedHostIdRef.current === hostId) {
            setSettingsLoading(false);
          }
        });
    },
    [bridge],
  );

  const handleOpenDoctorSettings = useCallback(
    (tab: SettingsTabKey = 'doctor') => {
      setSettingsInitialTab(tab);
      setSettingsOpen(true);
      const hostId = selectedHostIdRef.current;
      if (hostId) {
        refreshDoctorForHost(hostId);
        refreshSettingsForHost(hostId);
      }
    },
    [refreshDoctorForHost, refreshSettingsForHost],
  );

  // Global Cmd+, / Ctrl+, shortcut for Unified Settings Center (`S-07` §三 & §4.1, `I-03`, `JC-05`)
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== ',' || (!event.metaKey && !event.ctrlKey) || event.altKey || event.shiftKey) {
        return;
      }
      if (event.isComposing || event.keyCode === 229 || !selectedHostIdRef.current) return;
      event.preventDefault();
      handleOpenDoctorSettings('doctor');
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [handleOpenDoctorSettings]);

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
    async (clientCmdId: string): Promise<InlineOfflineRevokeOutcome> => {
      if (!activeHost) return 'failed';
      const targetHostId = activeHost.hostId;
      const targetHostAlias = activeHost.alias;
      setConnectionActionError(null);
      setRevokingOfflineIds((prev) => {
        const next = new Set(prev);
        next.add(clientCmdId);
        return next;
      });
      let outcome: InlineOfflineRevokeOutcome = 'failed';
      try {
        try {
          await bridge.sendCommand(targetHostId, {
            type: 'revoke_offline_command',
            target_cmd_id: clientCmdId,
          });
          outcome = 'removed';
        } catch (err) {
          if (isStructuredAppError(err) && err.code === 'OFFLINE_CMD_ALREADY_CONSUMED') {
            // Graceful non-error transition per S-05 §3 & §4.2 (event_seq synced by bridge & refreshed below)
            setConsumedNotice('宿主机已上线接收执行');
            outcome = 'already_consumed';
          } else if (isStructuredAppError(err) && err.code === 'DEVICE_REVOKED') {
            setMailboxOpen(false);
            setRevokedNotice({
              hostId: targetHostId,
              hostAlias: targetHostAlias,
              reasonCode: 'DEVICE_REVOKED',
            });
            await refreshHostState();
            outcome = 'failed';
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
            outcome = 'failed';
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
        return outcome;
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

  const handleRestoreSkippedDraft = useCallback((draftText: string) => {
    draftInjectSeqRef.current += 1;
    setRestoredDraftInjection({ token: draftInjectSeqRef.current, text: draftText });
    setSkippedNotice(null);
  }, []);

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

  const handleRunHostDoctor = useCallback(async () => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    setDoctorError(null);
    await bridge.sendCommand(hostId, { type: 'run_host_doctor' });
    const verBeforeFetch = (liveDoctorVerRef.current[hostId] ?? 0) + 1;
    liveDoctorVerRef.current[hostId] = verBeforeFetch;
    const latest = await bridge.getHostDoctor(hostId);
    if ((liveDoctorVerRef.current[hostId] ?? 0) === verBeforeFetch) {
      setDoctorByHost((prev) => ({ ...prev, [hostId]: latest }));
    }
  }, [bridge]);

  const handleSaveHostSettings = useCallback(
    async (
      patchJson: string,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ queuedOffline: boolean; effectiveSettings?: EffectiveSettings }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { queuedOffline: false };
      const res = await bridge.sendCommand(
        hostId,
        { type: 'update_host_settings', patch_json: patchJson },
        options,
      );
      if (!res.queuedOffline) {
        const verBeforeFetch = (liveSettingsVerRef.current[hostId] ?? 0) + 1;
        liveSettingsVerRef.current[hostId] = verBeforeFetch;
        const latest = await bridge.getEffectiveSettings(hostId);
        if ((liveSettingsVerRef.current[hostId] ?? 0) === verBeforeFetch) {
          setSettingsByHost((prev) => ({ ...prev, [hostId]: latest }));
        }
        return { queuedOffline: false, effectiveSettings: latest };
      }
      return { queuedOffline: true };
    },
    [bridge],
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
    <div
      className={`cc-pairing-shell${activeHost ? ' cc-pairing-shell--ready' : ''}`}
      data-testid="pairing-workspace-shell"
    >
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
              onClick={() => handleOpenDoctorSettings('doctor')}
              data-testid="topbar-doctor-settings-btn"
            >
              {showDoctorWarningDot ? (
                <span
                  className="cc-settings-topbar-dot"
                  aria-label="宿主机环境存在待处理项"
                  data-testid="topbar-doctor-warning-dot"
                />
              ) : null}
              环境体检与设置
            </Button>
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
          </div>
        ) : null}

        {activeHost ? (
          <EngineeringStreamView
            key={activeHost.hostId}
            host={activeHost}
            snapshot={activeSnapshot}
            offlineQueue={activeQueue}
            restoredDraftInjection={restoredDraftInjection}
            onRevokeOfflineCmd={handleRevokeOfflineItem}
            onReconnectHost={handleReconnectNow}
            onOpenOfflineQueue={() => setMailboxOpen(true)}
          />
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

      <HostDoctorSettingsOverlay
        open={settingsOpen}
        onClose={() => setSettingsOpen(false)}
        host={activeHost}
        snapshot={activeSnapshot}
        doctorReport={activeDoctor}
        doctorLoading={doctorLoading}
        doctorError={doctorError}
        effectiveSettings={activeSettings}
        settingsLoading={settingsLoading}
        settingsLoadError={settingsLoadError}
        initialTab={settingsInitialTab}
        onRunDoctor={handleRunHostDoctor}
        onRetryLoadDoctor={() => {
          if (activeHost) refreshDoctorForHost(activeHost.hostId);
        }}
        onRetryLoadSettings={() => {
          if (activeHost) refreshSettingsForHost(activeHost.hostId);
        }}
        onSaveHostSettings={handleSaveHostSettings}
        onOpenOfflineQueue={() => {
          setSettingsOpen(false);
          setMailboxOpen(true);
        }}
      />
    </div>
  );
}
