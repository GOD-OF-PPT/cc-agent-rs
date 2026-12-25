import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  WorktreeGcCandidate,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  Skeleton,
} from '../../design-system';
import { formatByteSizeCompact } from '../connection/routeFormatting';
import './WorktreeGc.css';

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

function isAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export interface WorktreeGcExecutionSummary {
  cleanedCount: number;
  skippedDirtyCount: number;
  freedBytes: number;
}

export interface WorktreeGcOverlayProps {
  open: boolean;
  onClose: () => void;
  hosts: readonly HostSummary[];
  initialHostId: string | null;
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot | undefined>>;
  lastExecutionSummaryByHost?: Readonly<
    Record<string, WorktreeGcExecutionSummary | null | undefined>
  >;
  onClearExecutionSummary?: (hostId: string) => void;
  onPreviewWorktreeGc: (hostId: string) => Promise<WorktreeGcCandidate[]>;
  onExecuteWorktreeGc: (
    hostId: string,
    taskIds: string[],
    forceDirty: boolean,
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
}

export const WorktreeGcOverlay = memo(function WorktreeGcOverlay({
  open,
  onClose,
  hosts,
  initialHostId,
  snapshotsByHost,
  lastExecutionSummaryByHost = {},
  onClearExecutionSummary,
  onPreviewWorktreeGc,
  onExecuteWorktreeGc,
}: WorktreeGcOverlayProps) {
  const [selectedHostId, setSelectedHostId] = useState<string>(
    () => initialHostId ?? hosts[0]?.hostId ?? '',
  );
  const [candidates, setCandidates] = useState<WorktreeGcCandidate[]>([]);
  const [selectedSafeIds, setSelectedSafeIds] = useState<ReadonlySet<string>>(() => new Set());
  const [scanPhase, setScanPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [scanError, setScanError] = useState<AppError | null>(null);
  const [execPhase, setExecPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [execTargetMode, setExecTargetMode] = useState<'safe_batch' | 'force_single' | null>(null);
  const [execTargetTaskId, setExecTargetTaskId] = useState<string | null>(null);
  const [execError, setExecError] = useState<AppError | null>(null);

  const scanSeqRef = useRef(0);
  const execSeqRef = useRef(0);
  const unmountedRef = useRef(false);
  const prevOpenRef = useRef(false);
  const scanInlineTimerRef = useRef<number | null>(null);
  const scanStalledTimerRef = useRef<number | null>(null);
  const execInlineTimerRef = useRef<number | null>(null);
  const execStalledTimerRef = useRef<number | null>(null);

  const clearScanTimers = useCallback(() => {
    if (scanInlineTimerRef.current !== null) {
      window.clearTimeout(scanInlineTimerRef.current);
      scanInlineTimerRef.current = null;
    }
    if (scanStalledTimerRef.current !== null) {
      window.clearTimeout(scanStalledTimerRef.current);
      scanStalledTimerRef.current = null;
    }
  }, []);

  const clearExecTimers = useCallback(() => {
    if (execInlineTimerRef.current !== null) {
      window.clearTimeout(execInlineTimerRef.current);
      execInlineTimerRef.current = null;
    }
    if (execStalledTimerRef.current !== null) {
      window.clearTimeout(execStalledTimerRef.current);
      execStalledTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      scanSeqRef.current += 1;
      execSeqRef.current += 1;
      clearScanTimers();
      clearExecTimers();
    };
  }, [clearScanTimers, clearExecTimers]);

  // Synchronize selected host safely when a host disappears without snapping back on `snapshot_updated` ticks
  const activeHost = useMemo(() => {
    const matched = hosts.find((h) => h.hostId === selectedHostId);
    return matched ?? hosts[0] ?? null;
  }, [hosts, selectedHostId]);

  const activeHostId = activeHost?.hostId ?? '';
  const activeHostIdRef = useRef(activeHostId);
  activeHostIdRef.current = activeHostId;
  const activeHostAlias = activeHost?.alias ?? activeHostId;
  const activeSnap = activeHostId ? snapshotsByHost[activeHostId] : undefined;
  const isHostOffline = Boolean(
    activeSnap
      ? activeSnap.routeTier === 'offline' ||
          activeSnap.phase === 'offline' ||
          activeSnap.phase === 'incompatible_major'
      : activeHost && !activeHost.online,
  );
  const activeExecutionSummary = activeHostId
    ? (lastExecutionSummaryByHost[activeHostId] ?? null)
    : null;

  const runScan = useCallback(
    async (hostId: string, hostAlias: string) => {
      if (!hostId) return;
      const seq = ++scanSeqRef.current;
      clearScanTimers();
      setScanError(null);
      setScanPhase('silent');

      scanInlineTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && scanSeqRef.current === seq) {
          setScanPhase('inline');
        }
      }, INLINE_PHASE_DELAY_MS);
      scanStalledTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && scanSeqRef.current === seq) {
          setScanPhase('stalled');
        }
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const list = await onPreviewWorktreeGc(hostId);
        if (
          unmountedRef.current ||
          scanSeqRef.current !== seq ||
          activeHostIdRef.current !== hostId
        ) {
          return;
        }
        clearScanTimers();
        setScanPhase('idle');
        setCandidates(list);
        // Default select ONLY verified safe candidates (`dirtyProtected === false`)
        setSelectedSafeIds(new Set(list.filter((c) => !c.dirtyProtected).map((c) => c.taskId)));
      } catch (err) {
        if (
          unmountedRef.current ||
          scanSeqRef.current !== seq ||
          activeHostIdRef.current !== hostId
        ) {
          return;
        }
        clearScanTimers();
        setScanPhase('idle');
        const appErr: AppError = isAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              summary: '扫描历史 Worktree 脏状态失败，请重试扫描',
              hostId: hostAlias,
              harness: null,
              recovery: { kind: 'retry_operation', label: '重试扫描' },
            };
        setScanError(appErr);
      }
    },
    [clearScanTimers, onPreviewWorktreeGc],
  );

  // Only initialize `selectedHostId` on open transition (`false -> true`), never on `hosts` reference churn.
  useEffect(() => {
    const wasOpen = prevOpenRef.current;
    prevOpenRef.current = open;
    if (!open) {
      scanSeqRef.current += 1;
      execSeqRef.current += 1;
      clearScanTimers();
      clearExecTimers();
      setCandidates([]);
      setSelectedSafeIds(new Set());
      setScanPhase('idle');
      setExecPhase('idle');
      setExecTargetMode(null);
      setExecTargetTaskId(null);
      setScanError(null);
      setExecError(null);
      return;
    }
    if (!wasOpen) {
      const target =
        initialHostId && hosts.some((h) => h.hostId === initialHostId)
          ? initialHostId
          : (hosts[0]?.hostId ?? '');
      setSelectedHostId(target);
    }
  }, [open, initialHostId, hosts, clearScanTimers, clearExecTimers]);

  // Isolate per-host state strictly on `activeHostId` change or offline transition (`S-30` §4.2 / `DG-3`).
  useEffect(() => {
    if (!open || !activeHostId) return;
    scanSeqRef.current += 1;
    execSeqRef.current += 1;
    clearScanTimers();
    clearExecTimers();
    setCandidates([]);
    setSelectedSafeIds(new Set());
    setScanPhase('idle');
    setExecPhase('idle');
    setExecTargetMode(null);
    setExecTargetTaskId(null);
    setScanError(null);
    setExecError(null);
    if (isHostOffline) {
      return;
    }
    void runScan(activeHostId, activeHostAlias);
  }, [open, activeHostId, activeHostAlias, isHostOffline, runScan, clearScanTimers, clearExecTimers]);

  const safeCandidates = useMemo(
    () => candidates.filter((c) => !c.dirtyProtected),
    [candidates],
  );
  const dirtyCandidates = useMemo(
    () => candidates.filter((c) => c.dirtyProtected),
    [candidates],
  );

  const selectedSafeList = useMemo(
    () => safeCandidates.filter((c) => selectedSafeIds.has(c.taskId)),
    [safeCandidates, selectedSafeIds],
  );
  const selectedSafeBytes = useMemo(
    () => selectedSafeList.reduce((sum, c) => sum + c.approxBytes, 0),
    [selectedSafeList],
  );
  const totalSafeBytes = useMemo(
    () => safeCandidates.reduce((sum, c) => sum + c.approxBytes, 0),
    [safeCandidates],
  );

  const handleToggleSafeCandidate = useCallback((taskId: string) => {
    setSelectedSafeIds((prev) => {
      const next = new Set(prev);
      if (next.has(taskId)) {
        next.delete(taskId);
      } else {
        next.add(taskId);
      }
      return next;
    });
  }, []);

  const executeClean = useCallback(
    async (taskIds: string[], forceDirty: boolean) => {
      const targetHostId = activeHostId;
      const targetHostAlias = activeHostAlias;
      if (!targetHostId || isHostOffline || taskIds.length === 0 || scanPhase !== 'idle') return;
      const seq = ++execSeqRef.current;
      clearExecTimers();
      setExecError(null);
      onClearExecutionSummary?.(targetHostId);
      setExecTargetMode(forceDirty ? 'force_single' : 'safe_batch');
      setExecTargetTaskId(forceDirty ? (taskIds[0] ?? null) : null);
      setExecPhase('silent');

      execInlineTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && execSeqRef.current === seq) {
          setExecPhase('inline');
        }
      }, INLINE_PHASE_DELAY_MS);
      execStalledTimerRef.current = window.setTimeout(() => {
        if (!unmountedRef.current && execSeqRef.current === seq) {
          setExecPhase('stalled');
        }
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        await onExecuteWorktreeGc(targetHostId, taskIds, forceDirty);
        if (
          unmountedRef.current ||
          execSeqRef.current !== seq ||
          activeHostIdRef.current !== targetHostId
        ) {
          return;
        }
        clearExecTimers();
        setExecPhase('idle');
        setExecTargetMode(null);
        setExecTargetTaskId(null);
        await runScan(targetHostId, targetHostAlias);
      } catch (err) {
        if (
          unmountedRef.current ||
          execSeqRef.current !== seq ||
          activeHostIdRef.current !== targetHostId
        ) {
          return;
        }
        clearExecTimers();
        setExecPhase('idle');
        setExecTargetMode(null);
        setExecTargetTaskId(null);
        const appErr: AppError = isAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              summary: '清理 Worktree 目录失败，请检查文件锁占用后重新扫描',
              hostId: targetHostAlias,
              harness: null,
              recovery: { kind: 'retry_operation', label: '重新扫描' },
            };
        setExecError(appErr);
      }
    },
    [
      activeHostAlias,
      activeHostId,
      clearExecTimers,
      isHostOffline,
      onClearExecutionSummary,
      onExecuteWorktreeGc,
      runScan,
      scanPhase,
    ],
  );

  const handleCancelStalledScan = useCallback(() => {
    scanSeqRef.current += 1;
    clearScanTimers();
    setScanPhase('idle');
  }, [clearScanTimers]);

  const handleCancelStalledExec = useCallback(() => {
    execSeqRef.current += 1;
    clearExecTimers();
    setExecPhase('idle');
    setExecTargetMode(null);
    setExecTargetTaskId(null);
  }, [clearExecTimers]);

  const isBusy = scanPhase !== 'idle' || execPhase !== 'idle';
  const batchDisabledReason = isHostOffline
    ? '宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理'
    : scanPhase !== 'idle'
      ? '正在扫描历史 Worktree 脏状态，请稍候'
      : selectedSafeList.length === 0
        ? '当前无安全可回收项（脏改动目录需逐条确认）'
        : undefined;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="归档与空间治理"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="medium"
      data-testid="worktree-gc-overlay"
    >
      <div className="cc-gc-stack" data-testid="worktree-gc-content">
        <div className="cc-gc-header-bar">
          <div className="cc-gc-host-pills" role="radiogroup" aria-label="选择空间治理宿主机">
            {hosts.map((host) => {
              const active = host.hostId === activeHostId;
              return (
                <Button
                  key={host.hostId}
                  variant="ghost"
                  size="sm"
                  role="radio"
                  aria-checked={active}
                  disabled={execPhase !== 'idle'}
                  className={active ? 'cc-gc-pill--active' : undefined}
                  onClick={() => {
                    onClearExecutionSummary?.(host.hostId);
                    setSelectedHostId(host.hostId);
                  }}
                  data-testid={`gc-host-pill-${host.hostId}`}
                >
                  <span translate="no">{host.alias}</span>
                </Button>
              );
            })}
          </div>

          <Button
            variant="secondary"
            size="sm"
            loading={scanPhase === 'silent' || scanPhase === 'inline'}
            loadingDelayMs={INLINE_PHASE_DELAY_MS}
            loadingLabel="正在扫描…"
            disabled={isHostOffline || execPhase !== 'idle'}
            disabledReason={
              isHostOffline
                ? '宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理'
                : undefined
            }
            onClick={() => {
              if (activeHostId) void runScan(activeHostId, activeHostAlias);
            }}
            data-testid="gc-rescan-btn"
          >
            重新扫描
          </Button>
        </div>

        {isHostOffline ? (
          <div
            className="cc-gc-summary-bar cc-gc-summary-bar--warning"
            role="status"
            data-testid="gc-offline-guarded-banner"
          >
            <span>宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理</span>
          </div>
        ) : null}

        {activeExecutionSummary ? (
          <div
            className="cc-gc-summary-bar cc-gc-summary-bar--success cc-tabular"
            role="status"
            data-testid="gc-execution-summary-banner"
          >
            <span>
              {`已完成空间回收：清理 ${activeExecutionSummary.cleanedCount} 个过期 Worktree，释放 ${formatByteSizeCompact(activeExecutionSummary.freedBytes)}，跳过 ${activeExecutionSummary.skippedDirtyCount} 个脏改动目录`}
            </span>
          </div>
        ) : null}

        {scanPhase === 'stalled' ? (
          <div
            className="cc-gc-summary-bar cc-gc-summary-bar--warning"
            role="alert"
            data-testid="gc-scan-stalled-banner"
          >
            <span>扫描耗时较长（已超过 5 s），可保留上次扫描结果或重试</span>
            <div className="cc-gc-stalled-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={handleCancelStalledScan}
                data-testid="gc-scan-stalled-cancel"
              >
                取消并保留上次结果
              </Button>
              <Button
                variant="primary"
                size="sm"
                onClick={() => {
                  if (activeHostId) void runScan(activeHostId, activeHostAlias);
                }}
                data-testid="gc-scan-stalled-retry"
              >
                重试扫描
              </Button>
            </div>
          </div>
        ) : null}

        {execPhase === 'stalled' ? (
          <div
            className="cc-gc-summary-bar cc-gc-summary-bar--warning"
            role="alert"
            data-testid="gc-exec-stalled-banner"
          >
            <span>
              {execTargetMode === 'force_single'
                ? '正在强制清理指定 Worktree（已超过 5 s）…'
                : '正在回收安全 Worktree 并修剪私有检查点（已超过 5 s）…'}
            </span>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelStalledExec}
              data-testid="gc-exec-stalled-cancel"
            >
              取消等待
            </Button>
          </div>
        ) : null}

        {scanError ? (
          <ErrorBanner
            stacked
            summary={scanError.summary}
            hostLabel={scanError.hostId ?? activeHostAlias}
            recoveryLabel={scanError.recovery.label || '重试扫描'}
            onRecover={() => {
              if (activeHostId) void runScan(activeHostId, activeHostAlias);
            }}
            data-testid="gc-scan-error-banner"
          />
        ) : null}

        {execError ? (
          <ErrorBanner
            stacked
            summary={execError.summary}
            hostLabel={execError.hostId ?? activeHostAlias}
            recoveryLabel={execError.recovery.label || '重新扫描'}
            onRecover={() => {
              setExecError(null);
              if (activeHostId) void runScan(activeHostId, activeHostAlias);
            }}
            data-testid="gc-exec-error-banner"
          />
        ) : null}

        {scanPhase === 'inline' && candidates.length === 0 ? (
          <Skeleton
            rows={4}
            rowHeight={76}
            label="正在扫描历史 Worktree 脏状态与大附件占用…"
            data-testid="gc-scan-skeleton"
          />
        ) : candidates.length === 0 && !isHostOffline && scanPhase === 'idle' ? (
          <EmptyState
            title="暂无可回收空间"
            description="当前宿主机所有历史 Worktree 与大附件均已整洁，无需空间回收"
            data-testid="gc-empty-state"
          />
        ) : candidates.length > 0 ? (
          <>
            <div className="cc-gc-summary-bar cc-tabular" data-testid="gc-candidates-summary">
              <span>
                {`共扫描 ${candidates.length} 项历史 Worktree：${safeCandidates.length} 项安全可回收（约 ${formatByteSizeCompact(totalSafeBytes)}），${dirtyCandidates.length} 项含未合并改动已默认保护`}
              </span>
            </div>

            <div className="cc-gc-list" role="list" data-testid="gc-candidates-list">
              {candidates.map((cand) => {
                const isSafe = !cand.dirtyProtected;
                const isChecked = isSafe && selectedSafeIds.has(cand.taskId);
                const isForceCleaningThis =
                  execTargetMode === 'force_single' &&
                  execTargetTaskId === cand.taskId &&
                  (execPhase === 'silent' || execPhase === 'inline');
                return (
                  <div
                    key={cand.taskId}
                    role="listitem"
                    className={`cc-gc-row${cand.dirtyProtected ? ' cc-gc-row--dirty' : ''}`}
                    data-testid={`gc-row-${cand.taskId}`}
                  >
                    <div className="cc-gc-row-top">
                      <div className="cc-gc-row-left">
                        {isSafe ? (
                          <Button
                            variant="secondary"
                            size="sm"
                            role="checkbox"
                            aria-checked={isChecked}
                            aria-label={`选择回收 ${cand.taskTitle ?? cand.taskId}`}
                            className={`cc-gc-checkbox-btn${
                              isChecked ? ' cc-gc-checkbox-btn--checked' : ''
                            }`}
                            disabled={isBusy}
                            onClick={() => handleToggleSafeCandidate(cand.taskId)}
                            data-testid={`gc-safe-checkbox-${cand.taskId}`}
                          >
                            {isChecked ? '✓' : ' '}
                          </Button>
                        ) : null}

                        <div className="cc-gc-row-info">
                          <div className="cc-gc-row-title-line">
                            <span className="cc-gc-row-title">
                              <MiddleTruncate text={cand.taskTitle ?? cand.taskId} />
                            </span>
                            {isSafe ? (
                              <Badge tone="success" data-testid={`gc-badge-safe-${cand.taskId}`}>
                                安全可回收
                              </Badge>
                            ) : (
                              <Badge
                                tone="warning"
                                data-testid={`gc-badge-dirty-${cand.taskId}`}
                              >
                                含未合并/未推送改动 · 默认排除
                              </Badge>
                            )}
                            {cand.archived ? <Badge tone="neutral">已归档</Badge> : null}
                          </div>

                          <span className="cc-gc-row-mono" translate="no">
                            <MiddleTruncate text={cand.branchName} />
                          </span>
                          <span className="cc-gc-row-mono" translate="no">
                            <MiddleTruncate text={cand.worktreePath} />
                          </span>

                          {cand.dirtyReason ? (
                            <span
                              className="cc-gc-row-reason"
                              data-testid={`gc-dirty-reason-${cand.taskId}`}
                            >
                              {cand.dirtyReason}
                            </span>
                          ) : null}
                        </div>
                      </div>

                      <div className="cc-gc-row-metrics">
                        <span className="cc-gc-row-bytes cc-tabular">
                          {formatByteSizeCompact(cand.approxBytes)}
                        </span>
                        {cand.assetBytes > 0 ? (
                          <span className="cc-gc-row-asset-bytes cc-tabular">
                            {`含大附件 ${formatByteSizeCompact(cand.assetBytes)}`}
                          </span>
                        ) : null}
                      </div>
                    </div>

                    {cand.dirtyProtected ? (
                      <div className="cc-gc-row-dirty-footer">
                        <span className="cc-gc-dirty-warn-text">
                          强删将永久丢失该分支未提交/未推送代码，且不删除历史事件日志
                        </span>
                        <Button
                          variant="danger"
                          size="sm"
                          armToConfirm={{
                            armedLabel: '再次点击确认永久删除脏目录（3s）',
                            timeoutMs: 3_000,
                          }}
                          loading={isForceCleaningThis}
                          loadingDelayMs={INLINE_PHASE_DELAY_MS}
                          loadingLabel="正在强制清理指定 Worktree…"
                          disabled={isHostOffline || isBusy}
                          disabledReason={
                            isHostOffline
                              ? '宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理'
                              : undefined
                          }
                          onClick={() => {
                            void executeClean([cand.taskId], true);
                          }}
                          data-testid={`gc-force-clean-${cand.taskId}`}
                        >
                          强制清理脏 Worktree
                        </Button>
                      </div>
                    ) : null}
                  </div>
                );
              })}
            </div>
          </>
        ) : null}

        <div className="cc-gc-footer">
          <span className="cc-gc-footer-hint">
            批量回收严格执行 force_dirty: false，同步修剪私有检查点且 0 删 event_log
          </span>
          <Button
            variant="primary"
            size="md"
            className="cc-gc-primary-clean-btn cc-tabular"
            loading={
              execTargetMode === 'safe_batch' &&
              (execPhase === 'silent' || execPhase === 'inline')
            }
            loadingDelayMs={INLINE_PHASE_DELAY_MS}
            loadingLabel="正在回收安全 Worktree…"
            disabled={Boolean(batchDisabledReason) || isBusy}
            disabledReason={batchDisabledReason}
            onClick={() => {
              void executeClean(
                selectedSafeList.map((c) => c.taskId),
                false,
              );
            }}
            data-testid="gc-batch-clean-safe-btn"
          >
            {selectedSafeList.length > 0
              ? `一键回收 ${selectedSafeList.length} 项安全空间（${formatByteSizeCompact(selectedSafeBytes)}）`
              : '一键回收 0 项安全空间'}
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
});
