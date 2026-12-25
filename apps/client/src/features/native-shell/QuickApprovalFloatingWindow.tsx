import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useClientBridge } from '../../bridge/BridgeContext';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  PendingApprovalSummary,
  UnifiedInboxItem,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  Kbd,
  MiddleTruncate,
  ResponsiveOverlay,
} from '../../design-system';
import { UpgradeGuideOverlay } from '../connection';
import {
  AppBiometricLockScreen,
  broadcastBiometricLockedState,
  clearLocalDeviceCacheForReset,
  readBiometricLockConfig,
  readBiometricLockedState,
  subscribeBiometricCrossWindowSync,
  type BiometricLockConfig,
} from '../security';
import {
  createSafeBroadcastChannel,
  filterQuickApprovalQueue,
  NATIVE_SHELL_BROADCAST_CHANNEL,
  NATIVE_SHELL_WINDOW_ID,
  postNativeShellBroadcast,
  synthesizeNativeTrayBadgeState,
  trayBadgeEquals,
  type NativeShellBroadcastMessage,
} from './nativeShellModel';
import './NativeShell.css';

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function parseApprovalPreview(rawInputJson: string | undefined): {
  commandText: string;
  cwdText: string | null;
} {
  if (!rawInputJson) return { commandText: '', cwdText: null };
  try {
    const parsed = JSON.parse(rawInputJson) as Record<string, unknown>;
    const command =
      typeof parsed.command === 'string'
        ? parsed.command
        : typeof parsed.cmd === 'string'
          ? parsed.cmd
          : rawInputJson;
    const cwd = typeof parsed.cwd === 'string' ? parsed.cwd : null;
    return { commandText: command, cwdText: cwd };
  } catch {
    return { commandText: rawInputJson, cwdText: null };
  }
}

export interface QuickApprovalPanelProps {
  open: boolean;
  standalone?: boolean;
  onClose: () => void;
  hosts: readonly HostSummary[];
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot | null | undefined>>;
  inboxItems: readonly UnifiedInboxItem[];
  pendingApprovalsByHost: Readonly<Record<string, readonly PendingApprovalSummary[] | undefined>>;
  onSubmitApproval: (
    hostId: string,
    approvalId: string,
    decision: 'allow_once' | 'deny',
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCommand: (hostId: string, clientCmdId: string) => Promise<void>;
  onOpenUpgradeGuide?: (hostId: string) => void;
}

export function QuickApprovalPanel({
  open,
  standalone = false,
  onClose,
  hosts,
  snapshotsByHost,
  inboxItems,
  pendingApprovalsByHost,
  onSubmitApproval,
  onRevokeOfflineCommand,
  onOpenUpgradeGuide,
}: QuickApprovalPanelProps) {
  const queue = useMemo(() => filterQuickApprovalQueue(inboxItems), [inboxItems]);
  const [clearedInSession, setClearedInSession] = useState(false);
  const [submitPhase, setSubmitPhase] = useState<'idle' | 'locking' | 'sending' | 'stalled'>(
    'idle',
  );
  const [submittingDecision, setSubmittingDecision] = useState<'allow_once' | 'deny' | null>(null);
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [failedAction, setFailedAction] = useState<
    | { kind: 'decision'; decision: 'allow_once' | 'deny' }
    | { kind: 'revoke' }
    | null
  >(null);
  const [offlineQueuedNotice, setOfflineQueuedNotice] = useState<{
    hostId: string;
    hostAlias: string;
    clientCmdId: string;
    approvalId: string;
  } | null>(null);
  const [revokingOffline, setRevokingOffline] = useState(false);

  const prevOpenRef = useRef(false);
  const prevHeadApprovalIdRef = useRef<string | null>(null);
  const panelRootRef = useRef<HTMLDivElement | null>(null);
  const failedActionRef = useRef(failedAction);
  failedActionRef.current = failedAction;
  const hadQueueRef = useRef(false);
  const submitSeqRef = useRef(0);
  const revokeSeqRef = useRef(0);
  const isComposingRef = useRef(false);
  const phaseTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);

  const clearTimers = useCallback(() => {
    if (phaseTimerRef.current !== null) {
      window.clearTimeout(phaseTimerRef.current);
      phaseTimerRef.current = null;
    }
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
  }, []);

  const headItem = queue[0] ?? null;

  useEffect(() => {
    const wasOpen = prevOpenRef.current;
    prevOpenRef.current = open;
    if (open && !wasOpen) {
      submitSeqRef.current += 1;
      revokeSeqRef.current += 1;
      isComposingRef.current = false;
      clearTimers();
      hadQueueRef.current = queue.length > 0;
      prevHeadApprovalIdRef.current = headItem?.approvalId ?? null;
      setClearedInSession(false);
      setSubmitPhase('idle');
      setSubmittingDecision(null);
      setSubmitError(null);
      setFailedAction(null);
      setOfflineQueuedNotice(null);
      setRevokingOffline(false);
    } else if (!open && wasOpen) {
      submitSeqRef.current += 1;
      revokeSeqRef.current += 1;
      isComposingRef.current = false;
      clearTimers();
      setSubmitPhase('idle');
      setSubmittingDecision(null);
      setFailedAction(null);
      setRevokingOffline(false);
    }
  }, [open, clearTimers, queue.length, headItem?.approvalId]);

  useEffect(() => {
    if (!open) return;
    const currentHeadId = headItem?.approvalId ?? null;
    if (prevHeadApprovalIdRef.current !== currentHeadId) {
      prevHeadApprovalIdRef.current = currentHeadId;
      submitSeqRef.current += 1;
      clearTimers();
      setSubmitPhase('idle');
      setSubmittingDecision(null);
      setSubmitError(null);
      setFailedAction(null);
    }
  }, [open, headItem?.approvalId, clearTimers]);

  useEffect(() => {
    if (!open || !offlineQueuedNotice) return;
    const stillQueued = queue.some((item) => item.approvalId === offlineQueuedNotice.approvalId);
    if (!stillQueued) {
      revokeSeqRef.current += 1;
      setRevokingOffline(false);
      setOfflineQueuedNotice(null);
      if (failedActionRef.current?.kind === 'revoke') {
        setSubmitError(null);
        setFailedAction(null);
      }
    }
  }, [open, queue, offlineQueuedNotice]);

  useEffect(() => {
    if (!open) return;
    if (queue.length > 0) {
      hadQueueRef.current = true;
      setClearedInSession(false);
    } else if (hadQueueRef.current) {
      setClearedInSession(true);
    }
  }, [open, queue.length]);

  useEffect(() => {
    return () => {
      submitSeqRef.current += 1;
      revokeSeqRef.current += 1;
      clearTimers();
    };
  }, [clearTimers]);

  const headApprovalDetail = useMemo(() => {
    if (!headItem?.approvalId) return null;
    const list = pendingApprovalsByHost[headItem.hostId] ?? [];
    return list.find((a) => a.approvalId === headItem.approvalId) ?? null;
  }, [headItem, pendingApprovalsByHost]);

  const headSnapshot = headItem ? (snapshotsByHost[headItem.hostId] ?? null) : null;
  const isIncompatibleMajor = headSnapshot?.phase === 'incompatible_major';
  const isHeadHostOffline = Boolean(
    headSnapshot && (headSnapshot.routeTier === 'offline' || headSnapshot.phase === 'offline'),
  );
  const isHeadQueuedOffline = Boolean(
    headItem?.approvalId && offlineQueuedNotice?.approvalId === headItem.approvalId,
  );
  const isBusy = submitPhase !== 'idle';

  const executeDecision = useCallback(
    (decision: 'allow_once' | 'deny', preferOfflineMailbox = false) => {
      if (!headItem?.approvalId || isIncompatibleMajor || isHeadQueuedOffline) return;
      if (submitPhase !== 'idle' && !preferOfflineMailbox) return;

      submitSeqRef.current += 1;
      const seq = submitSeqRef.current;
      clearTimers();
      setSubmitError(null);
      setFailedAction(null);
      setSubmittingDecision(decision);
      setSubmitPhase('locking');

      phaseTimerRef.current = window.setTimeout(() => {
        if (submitSeqRef.current === seq) {
          setSubmitPhase('sending');
        }
      }, 150);

      stalledTimerRef.current = window.setTimeout(() => {
        if (submitSeqRef.current === seq) {
          setSubmitPhase('stalled');
        }
      }, 5_000);

      const targetHostId = headItem.hostId;
      const targetHostAlias = headItem.hostAlias;
      const targetApprovalId = headItem.approvalId;

      void onSubmitApproval(targetHostId, targetApprovalId, decision, {
        preferOfflineMailbox: preferOfflineMailbox || isHeadHostOffline,
      })
        .then((res) => {
          if (submitSeqRef.current !== seq) return;
          clearTimers();
          setSubmitPhase('idle');
          setSubmittingDecision(null);
          setFailedAction(null);
          if (res.queuedOffline) {
            setOfflineQueuedNotice({
              hostId: targetHostId,
              hostAlias: targetHostAlias,
              clientCmdId: res.clientCmdId,
              approvalId: targetApprovalId,
            });
          } else {
            setOfflineQueuedNotice(null);
          }
        })
        .catch((err) => {
          if (submitSeqRef.current !== seq) return;
          clearTimers();
          setSubmitPhase('idle');
          setSubmittingDecision(null);
          if (isStructuredAppError(err) && err.code === 'APPROVAL_ALREADY_RESOLVED') {
            setSubmitError(null);
            setFailedAction(null);
            return;
          }
          setFailedAction({ kind: 'decision', decision });
          setSubmitError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId: targetHostAlias,
                  harness: null,
                  summary:
                    decision === 'deny'
                      ? '拒绝快捷审批提交失败，请重试拒绝'
                      : '快捷审批决策提交失败，请重试批准',
                  recovery: {
                    kind: 'retry_operation',
                    label: decision === 'deny' ? '重试拒绝' : '重试批准',
                  },
                },
          );
        });
    },
    [
      clearTimers,
      headItem,
      isHeadHostOffline,
      isHeadQueuedOffline,
      isIncompatibleMajor,
      onSubmitApproval,
      submitPhase,
    ],
  );

  const handleCancelStalledWait = useCallback(() => {
    submitSeqRef.current += 1;
    clearTimers();
    setSubmitPhase('idle');
    setSubmittingDecision(null);
  }, [clearTimers]);

  const handleRevokeQueued = useCallback(() => {
    if (!offlineQueuedNotice || revokingOffline) return;
    const seq = ++revokeSeqRef.current;
    const targetNotice = offlineQueuedNotice;
    setRevokingOffline(true);
    setSubmitError(null);
    setFailedAction(null);
    void onRevokeOfflineCommand(targetNotice.hostId, targetNotice.clientCmdId)
      .then(() => {
        if (revokeSeqRef.current !== seq) return;
        setOfflineQueuedNotice(null);
        setFailedAction(null);
      })
      .catch((err) => {
        if (revokeSeqRef.current !== seq) return;
        setFailedAction({ kind: 'revoke' });
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: targetNotice.hostAlias,
                harness: null,
                summary: '撤回离线快捷审批指令失败，请重试撤回',
                recovery: { kind: 'retry_operation', label: '重试撤回' },
              },
        );
      })
      .finally(() => {
        if (revokeSeqRef.current === seq) {
          setRevokingOffline(false);
        }
      });
  }, [offlineQueuedNotice, onRevokeOfflineCommand, revokingOffline]);

  // Global Cmd/Ctrl+Enter approve & standalone Esc hide (`S-31` §一 #3 & §三 row 6).
  useEffect(() => {
    if (!open) return;
    const onCompStart = () => {
      isComposingRef.current = true;
    };
    const onCompEnd = () => {
      isComposingRef.current = false;
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (isComposingRef.current || event.isComposing || event.keyCode === 229) {
        return;
      }
      if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
        if (typeof document !== 'undefined') {
          if (document.querySelector('.cc-overlay-root--palette')) {
            return;
          }
          const allOverlays = document.querySelectorAll('.cc-overlay-root');
          if (standalone) {
            if (allOverlays.length > 0) return;
          } else {
            const myOverlay = panelRootRef.current?.closest('.cc-overlay-root') ?? null;
            if (
              !myOverlay ||
              allOverlays.length === 0 ||
              allOverlays[allOverlays.length - 1] !== myOverlay
            ) {
              return;
            }
          }
        }
        if (!headItem?.approvalId || isIncompatibleMajor || isHeadQueuedOffline || isBusy) return;
        event.preventDefault();
        executeDecision('allow_once');
      } else if (standalone && event.key === 'Escape') {
        if (typeof document !== 'undefined' && document.querySelectorAll('.cc-overlay-root').length > 0) {
          return;
        }
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener('compositionstart', onCompStart, true);
    window.addEventListener('compositionend', onCompEnd, true);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      isComposingRef.current = false;
      window.removeEventListener('compositionstart', onCompStart, true);
      window.removeEventListener('compositionend', onCompEnd, true);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [
    open,
    standalone,
    headItem,
    isIncompatibleMajor,
    isHeadQueuedOffline,
    isBusy,
    executeDecision,
    onClose,
  ]);

  const traySummary = useMemo(
    () => synthesizeNativeTrayBadgeState(hosts, snapshotsByHost, inboxItems),
    [hosts, snapshotsByHost, inboxItems],
  );

  const preview = parseApprovalPreview(headApprovalDetail?.inputJson ?? headItem?.summary);
  const riskTone = headApprovalDetail?.risk === 'high' ? 'danger' : 'warning';
  const riskLabel = headApprovalDetail?.risk === 'high' ? '高危操作' : '需人工确认';

  return (
    <div ref={panelRootRef} className="cc-quick-appr-root" data-testid="quick-approval-panel">
      <div className="cc-quick-appr-header-bar">
        <span className="cc-quick-appr-counter cc-tabular" data-testid="quick-approval-queue-counter">
          {queue.length > 0
            ? `剩余 ${queue.length} 项跨机待审批 · ⌘↵ 批准并执行`
            : '当前全部宿主机无待审批项'}
        </span>
        <Badge tone={traySummary.pendingCount > 0 ? 'warning' : 'success'} numeric>
          托盘待办 {traySummary.pendingCount}
        </Badge>
      </div>

      {offlineQueuedNotice ? (
        <div
          className="cc-quick-appr-offline-banner"
          role="status"
          data-testid="quick-approval-offline-queued-banner"
        >
          <span>
            宿主机离线，快捷审批决策已加密暂存至离线信箱（
            <span translate="no">{offlineQueuedNotice.hostAlias}</span>）
          </span>
          <Button
            variant="secondary"
            size="sm"
            loading={revokingOffline}
            loadingDelayMs={150}
            loadingLabel="正在撤回…"
            onClick={handleRevokeQueued}
            data-testid="quick-approval-offline-revoke-btn"
          >
            撤回
          </Button>
        </div>
      ) : null}

      {submitError ? (
        <ErrorBanner
          stacked
          summary={submitError.summary}
          hostLabel={submitError.hostId ?? headItem?.hostAlias}
          recoveryLabel={
            failedAction?.kind === 'revoke'
              ? '重试撤回'
              : failedAction?.kind === 'decision' && failedAction.decision === 'deny'
                ? '重试拒绝'
                : '重试批准'
          }
          onRecover={() => {
            if (failedAction?.kind === 'revoke') {
              handleRevokeQueued();
            } else if (failedAction?.kind === 'decision') {
              executeDecision(failedAction.decision);
            } else {
              setSubmitError(null);
            }
          }}
          data-testid="quick-approval-error-banner"
        />
      ) : null}

      {!headItem ? (
        <EmptyState
          title="当前全部宿主机无待审批项"
          description={
            clearedInSession
              ? '本次跨宿主机待审批已全部清零，主窗口与系统托盘角标已同步归零。按 Esc 可瞬时隐退。'
              : '当任意宿主机 Agent 请求工具或命令权限时，可在此以 ⌘↵ 在 3 秒内原地完成裁决。'
          }
          actionLabel="隐退悬浮窗"
          onAction={onClose}
          data-testid="quick-approval-empty-state"
        />
      ) : (
        <article
          className={`cc-quick-appr-card cc-quick-appr-card--${riskTone}`}
          data-testid={`quick-approval-card-${headItem.approvalId ?? headItem.itemId}`}
        >
          <div className="cc-quick-appr-meta">
            <Badge tone={riskTone} dot>
              {riskLabel}
            </Badge>
            <Badge tone="neutral">
              <span translate="no">{headItem.hostAlias}</span>
            </Badge>
            {headItem.muted ? <Badge tone="neutral">已静音任务</Badge> : null}
            <span className="cc-quick-appr-task-title" translate="no">
              <MiddleTruncate text={headItem.taskTitle} />
            </span>
          </div>

          {preview.cwdText ? (
            <div className="cc-quick-appr-cwd" translate="no">
              <MiddleTruncate text={preview.cwdText} />
            </div>
          ) : null}

          <pre className="cc-quick-appr-code" translate="no">
            <code>{preview.commandText || headItem.summary}</code>
          </pre>

          {isIncompatibleMajor ? (
            <div
              className="cc-quick-appr-incompatible-banner"
              role="alert"
              data-testid="quick-approval-incompatible-banner"
            >
              <span>宿主机主版本不兼容，快捷审批写操作已禁用，请先升级两端</span>
              {onOpenUpgradeGuide ? (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => onOpenUpgradeGuide(headItem.hostId)}
                  data-testid="quick-approval-upgrade-btn"
                >
                  查看升级指引
                </Button>
              ) : null}
            </div>
          ) : null}

          {submitPhase === 'sending' ? (
            <div className="cc-quick-appr-status-row" role="status">
              正在提交快捷审批决策…
            </div>
          ) : submitPhase === 'stalled' ? (
            <div className="cc-quick-appr-stalled-row" role="status">
              <span>等待宿主机确认超过 5 秒，可选择转入离线信箱或取消等待</span>
              <div className="cc-quick-appr-stalled-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => executeDecision(submittingDecision ?? 'allow_once', true)}
                >
                  转入离线信箱
                </Button>
                <Button variant="ghost" size="sm" onClick={handleCancelStalledWait}>
                  取消等待
                </Button>
              </div>
            </div>
          ) : null}

          <div className="cc-quick-appr-actions">
            <Button
              variant="danger"
              size="md"
              disabled={isIncompatibleMajor || isHeadQueuedOffline || isBusy}
              disabledReason={
                isIncompatibleMajor
                  ? '宿主机主版本不兼容，快捷审批写操作已禁用，请先升级两端'
                  : isHeadQueuedOffline
                    ? '该审批决策已暂存至离线信箱，可点击上方撤回'
                    : undefined
              }
              loading={isBusy && submittingDecision === 'deny'}
              loadingDelayMs={150}
              loadingLabel="正在拒绝…"
              onClick={() => executeDecision('deny')}
              data-testid="quick-approval-deny-btn"
            >
              拒绝本次
            </Button>
            <Button
              variant="primary"
              size="md"
              disabled={isIncompatibleMajor || isHeadQueuedOffline || isBusy}
              disabledReason={
                isIncompatibleMajor
                  ? '宿主机主版本不兼容，快捷审批写操作已禁用，请先升级两端'
                  : isHeadQueuedOffline
                    ? '该审批决策已暂存至离线信箱，可点击上方撤回'
                    : undefined
              }
              loading={isBusy && submittingDecision === 'allow_once'}
              loadingDelayMs={150}
              loadingLabel="正在提交快捷审批决策…"
              onClick={() => executeDecision('allow_once')}
              data-testid="quick-approval-approve-btn"
            >
              <span className="cc-quick-appr-approve-inner">
                <span>批准并执行</span>
                <Kbd keys={['Mod', '↵']} />
              </span>
            </Button>
          </div>
        </article>
      )}
    </div>
  );
}

export interface QuickApprovalFloatingOverlayProps extends QuickApprovalPanelProps {}

export function QuickApprovalFloatingOverlay(props: QuickApprovalFloatingOverlayProps) {
  return (
    <ResponsiveOverlay
      open={props.open}
      onClose={props.onClose}
      title="全局悬浮快捷审批"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="default"
      data-testid="quick-approval-floating-overlay"
    >
      <QuickApprovalPanel {...props} />
    </ResponsiveOverlay>
  );
}

/**
 * Standalone floating quick-approval route (`?window=quick-approval`) for Desktop Tauri
 * multi-window mode (`S-31` §本切片新增显露的 UI 控件 & §三 row 6).
 */
export function QuickApprovalStandaloneWindow({
  onDismissWindow,
}: {
  onDismissWindow?: () => void;
}) {
  const bridge = useClientBridge();
  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [snapshotsByHost, setSnapshotsByHost] = useState<
    Record<string, HostConnectionSnapshot | null>
  >({});
  const [inboxItems, setInboxItems] = useState<UnifiedInboxItem[]>([]);
  const [pendingApprovalsByHost, setPendingApprovalsByHost] = useState<
    Record<string, PendingApprovalSummary[]>
  >({});
  const [hidden, setHidden] = useState(false);
  const [upgradeGuideHostId, setUpgradeGuideHostId] = useState<string | null>(null);
  const [biometricConfig, setBiometricConfig] = useState<BiometricLockConfig>(
    readBiometricLockConfig,
  );
  const [appLocked, setAppLocked] = useState<boolean>(readBiometricLockedState);
  const hiddenSinceRef = useRef<number | null>(null);

  const mountedRef = useRef(true);
  const refreshSeqRef = useRef(0);
  const vaultResetEpochRef = useRef(0);
  const handlingLocalVaultResetRef = useRef(false);
  const lastSyncedTrayRef = useRef<ReturnType<typeof synthesizeNativeTrayBadgeState> | null>(null);

  const refreshAll = useCallback(
    async (options?: { emitTraySync?: boolean }) => {
      const seq = ++refreshSeqRef.current;
      const nextHosts = await bridge.listHosts().catch(() => []);
      if (!mountedRef.current || refreshSeqRef.current !== seq) return;

      const [nextInbox, snapEntries, apprEntries] = await Promise.all([
        bridge.listUnifiedInbox().catch(() => []),
        Promise.all(
          nextHosts.map(async (h) => [
            h.hostId,
            await bridge.getConnectionSnapshot(h.hostId).catch(() => null),
          ] as const),
        ),
        Promise.all(
          nextHosts.map(async (h) => [
            h.hostId,
            await bridge.listPendingApprovals(h.hostId).catch(() => []),
          ] as const),
        ),
      ]);
      if (!mountedRef.current || refreshSeqRef.current !== seq) return;

      const nextSnaps: Record<string, HostConnectionSnapshot | null> = {};
      for (const [hid, snap] of snapEntries) {
        nextSnaps[hid] = snap;
      }
      const nextApprs: Record<string, PendingApprovalSummary[]> = {};
      for (const [hid, apprs] of apprEntries) {
        nextApprs[hid] = apprs;
      }
      setHosts(nextHosts);
      setSnapshotsByHost(nextSnaps);
      setPendingApprovalsByHost(nextApprs);
      setInboxItems(nextInbox);

      const tray = synthesizeNativeTrayBadgeState(nextHosts, nextSnaps, nextInbox);
      if (options?.emitTraySync !== false && !trayBadgeEquals(lastSyncedTrayRef.current, tray)) {
        lastSyncedTrayRef.current = tray;
        await bridge.syncNativeTrayBadge?.(tray);
      }
    },
    [bridge],
  );

  useEffect(() => {
    mountedRef.current = true;
    void refreshAll({ emitTraySync: true });
    const unsubEvents = bridge.subscribeEvents('*', () => {
      void refreshAll({ emitTraySync: true });
    });
    const unsubConn = bridge.subscribeConnectionEvents(() => {
      void refreshAll({ emitTraySync: true });
    });
    const channel = createSafeBroadcastChannel(NATIVE_SHELL_BROADCAST_CHANNEL);
    if (channel) {
      channel.onmessage = (event: MessageEvent<unknown>) => {
        const msg = event.data as Partial<NativeShellBroadcastMessage> | null;
        if (!msg || msg.senderId === NATIVE_SHELL_WINDOW_ID) return;
        if (msg.type === 'approval_mutated' || msg.type === 'tray_badge_updated') {
          void refreshAll({ emitTraySync: false });
        }
      };
    }
    return () => {
      mountedRef.current = false;
      refreshSeqRef.current += 1;
      unsubEvents();
      unsubConn();
      channel?.close();
    };
  }, [bridge, refreshAll]);

  // S-32: Keep QuickApprovalStandaloneWindow shielded whenever Client-Local biometric lock activates
  useEffect(() => {
    const unsubSync = subscribeBiometricCrossWindowSync((update) => {
      if (update.config) {
        setBiometricConfig(update.config);
        if (!update.config.enabled) setAppLocked(false);
      }
      if (typeof update.locked === 'boolean') {
        setAppLocked(update.locked);
      }
      if (update.vaultReset) {
        if (handlingLocalVaultResetRef.current) return;
        refreshSeqRef.current += 1;
        vaultResetEpochRef.current += 1;
        lastSyncedTrayRef.current = null;
        setAppLocked(false);
        setHosts([]);
        setSnapshotsByHost({});
        setInboxItems([]);
        setPendingApprovalsByHost({});
        setUpgradeGuideHostId(null);
        void bridge.resetLocalDeviceCache?.()?.catch(() => {});
      }
    });
    const onVisibilityChange = () => {
      const cfg = readBiometricLockConfig();
      if (!cfg.enabled || !cfg.credentialId) return;
      if (document.visibilityState === 'hidden') {
        hiddenSinceRef.current = Date.now();
        if (cfg.timeoutSec === 0) {
          setAppLocked(true);
          broadcastBiometricLockedState(true);
        }
      } else if (hiddenSinceRef.current !== null) {
        if (Date.now() - hiddenSinceRef.current >= cfg.timeoutSec * 1000) {
          setAppLocked(true);
          broadcastBiometricLockedState(true);
        }
        hiddenSinceRef.current = null;
      }
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      unsubSync();
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  }, [bridge]);

  const handleSubmitApproval = useCallback(
    async (
      hostId: string,
      approvalId: string,
      decision: 'allow_once' | 'deny',
      options?: { preferOfflineMailbox?: boolean },
    ) => {
      const resetEpochAtStart = vaultResetEpochRef.current;
      const res = await bridge.sendCommand(
        hostId,
        {
          type: 'resolve_approval',
          approval_id: approvalId,
          decision: decision === 'allow_once' ? 'allow_once' : 'reject',
          updated_input_json: null,
          trust_prefix: null,
        },
        options,
      );
      if (!mountedRef.current || vaultResetEpochRef.current !== resetEpochAtStart) {
        return res;
      }
      postNativeShellBroadcast({
        type: 'approval_mutated',
        senderId: NATIVE_SHELL_WINDOW_ID,
        hostId,
        approvalId,
      });
      await refreshAll({ emitTraySync: true });
      return res;
    },
    [bridge, refreshAll],
  );

  const handleRevokeOffline = useCallback(
    async (hostId: string, clientCmdId: string) => {
      const resetEpochAtStart = vaultResetEpochRef.current;
      await bridge.sendCommand(hostId, {
        type: 'revoke_offline_command',
        target_cmd_id: clientCmdId,
      });
      if (!mountedRef.current || vaultResetEpochRef.current !== resetEpochAtStart) {
        return;
      }
      postNativeShellBroadcast({
        type: 'approval_mutated',
        senderId: NATIVE_SHELL_WINDOW_ID,
        hostId,
      });
      await refreshAll({ emitTraySync: true });
    },
    [bridge, refreshAll],
  );

  const handleHide = useCallback(() => {
    setHidden(true);
    onDismissWindow?.();
  }, [onDismissWindow]);

  if (appLocked && biometricConfig.enabled && biometricConfig.credentialId) {
    const anyOnline = hosts.some((h) => {
      const s = snapshotsByHost[h.hostId];
      return s ? s.routeTier !== 'offline' && s.phase !== 'offline' : h.online;
    });
    return (
      <AppBiometricLockScreen
        credentialId={biometricConfig.credentialId}
        authenticatorLabel={biometricConfig.authenticatorLabel}
        isOffline={hosts.length > 0 && !anyOnline}
        backgroundUpdateCount={filterQuickApprovalQueue(inboxItems).length}
        onUnlocked={() => {
          setAppLocked(false);
          broadcastBiometricLockedState(false);
        }}
        onResetLocalVault={() => {
          void (async () => {
            handlingLocalVaultResetRef.current = true;
            try {
              refreshSeqRef.current += 1;
              vaultResetEpochRef.current += 1;
              lastSyncedTrayRef.current = null;
              setAppLocked(false);
              setHosts([]);
              setSnapshotsByHost({});
              setInboxItems([]);
              setPendingApprovalsByHost({});
              setUpgradeGuideHostId(null);
              clearLocalDeviceCacheForReset();
              try {
                await bridge.resetLocalDeviceCache?.();
              } catch {
                // Best-effort bridge cache wipe
              }
              setBiometricConfig(readBiometricLockConfig());
            } finally {
              handlingLocalVaultResetRef.current = false;
            }
          })();
        }}
      />
    );
  }

  return (
    <main
      className="cc-quick-appr-standalone-shell cc-native-main-opaque"
      data-testid="quick-approval-standalone-window"
    >
      <div className="cc-quick-appr-standalone-card">
        <header className="cc-quick-appr-standalone-head">
          <h1 className="cc-quick-appr-standalone-title">CC-AGENT · 全局悬浮快捷审批</h1>
          <Button
            variant="ghost"
            size="sm"
            onClick={hidden ? () => setHidden(false) : handleHide}
            data-testid="quick-approval-standalone-toggle-btn"
          >
            {hidden ? '恢复显示' : '隐退 (Esc)'}
          </Button>
        </header>
        {hidden ? (
          <EmptyState
            title="悬浮快捷审批窗已隐退"
            description="在桌面任意应用按下 ⌘⇧A 可随时重新唤出，待审批计数持续在系统托盘同步。"
            actionLabel="恢复显示"
            onAction={() => setHidden(false)}
            data-testid="quick-approval-standalone-hidden-state"
          />
        ) : (
          <QuickApprovalPanel
            open
            standalone
            onClose={handleHide}
            hosts={hosts}
            snapshotsByHost={snapshotsByHost}
            inboxItems={inboxItems}
            pendingApprovalsByHost={pendingApprovalsByHost}
            onSubmitApproval={handleSubmitApproval}
            onRevokeOfflineCommand={handleRevokeOffline}
            onOpenUpgradeGuide={(hid) => setUpgradeGuideHostId(hid)}
          />
        )}
      </div>
      <UpgradeGuideOverlay
        open={upgradeGuideHostId !== null}
        onClose={() => setUpgradeGuideHostId(null)}
        snapshot={upgradeGuideHostId ? (snapshotsByHost[upgradeGuideHostId] ?? null) : null}
      />
    </main>
  );
}
