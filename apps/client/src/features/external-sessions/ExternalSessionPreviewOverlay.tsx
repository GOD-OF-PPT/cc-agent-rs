import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  ExternalSessionPreview,
  ExternalSessionSummary,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
} from '../../design-system';
import { getHarnessBadgeTone, getHarnessDisplayName } from '../tasks/taskValidation';
import {
  formatExternalByteSize,
  formatExternalRelativeTime,
} from './ExternalSessionsRailSection';
import './ExternalSessions.css';

const INLINE_DELAY_MS = 150;
const STALLED_DELAY_MS = 5_000;

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function roleDisplayLabel(role: string): string {
  const lower = role.toLowerCase();
  if (lower === 'user' || lower === 'human') return '用户';
  if (lower === 'assistant' || lower === 'model') return '助手';
  if (lower === 'tool' || lower === 'tool_result') return '工具';
  return role || '消息';
}

export interface ExternalSessionPreviewOverlayProps {
  open: boolean;
  hostId: string;
  hostAlias: string;
  session: ExternalSessionSummary | null;
  isOffline: boolean;
  onClose: () => void;
  onReconnectHost?: () => void;
  onLockStateUpdated?: (updatedSummary: ExternalSessionSummary) => void;
  onTakeoverSucceeded?: (summary: ExternalSessionSummary) => void;
  onJumpToTakenOverTask?: (taskId: string) => void;
}

export function ExternalSessionPreviewOverlay({
  open,
  hostId,
  hostAlias,
  session,
  isOffline,
  onClose,
  onReconnectHost,
  onLockStateUpdated,
  onTakeoverSucceeded,
  onJumpToTakenOverTask,
}: ExternalSessionPreviewOverlayProps) {
  const bridge = useClientBridge();
  const [preview, setPreview] = useState<ExternalSessionPreview | null>(null);
  const [loadPhase, setLoadPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [loadIntent, setLoadIntent] = useState<'preview' | 'recheck_lock'>('preview');
  const [loadError, setLoadError] = useState<AppError | null>(null);
  const [takeoverPhase, setTakeoverPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>(
    'idle',
  );
  const [takeoverError, setTakeoverError] = useState<AppError | null>(null);

  const loadSeqRef = useRef(0);
  const loadInlineTimerRef = useRef<number | null>(null);
  const loadStalledTimerRef = useRef<number | null>(null);

  const takeoverSeqRef = useRef(0);
  const takeoverInlineTimerRef = useRef<number | null>(null);
  const takeoverStalledTimerRef = useRef<number | null>(null);

  const clearLoadTimers = useCallback(() => {
    if (loadInlineTimerRef.current !== null) {
      window.clearTimeout(loadInlineTimerRef.current);
      loadInlineTimerRef.current = null;
    }
    if (loadStalledTimerRef.current !== null) {
      window.clearTimeout(loadStalledTimerRef.current);
      loadStalledTimerRef.current = null;
    }
  }, []);

  const clearTakeoverTimers = useCallback(() => {
    if (takeoverInlineTimerRef.current !== null) {
      window.clearTimeout(takeoverInlineTimerRef.current);
      takeoverInlineTimerRef.current = null;
    }
    if (takeoverStalledTimerRef.current !== null) {
      window.clearTimeout(takeoverStalledTimerRef.current);
      takeoverStalledTimerRef.current = null;
    }
  }, []);

  const fetchPreview = useCallback(
    async (
      targetHostId: string,
      targetSession: ExternalSessionSummary,
      intent: 'preview' | 'recheck_lock',
    ) => {
      const seq = ++loadSeqRef.current;
      clearLoadTimers();
      setLoadIntent(intent);
      setLoadError(null);
      setLoadPhase('silent');

      loadInlineTimerRef.current = window.setTimeout(() => {
        loadInlineTimerRef.current = null;
        if (loadSeqRef.current === seq) setLoadPhase('inline');
      }, INLINE_DELAY_MS);
      loadStalledTimerRef.current = window.setTimeout(() => {
        loadStalledTimerRef.current = null;
        if (loadSeqRef.current === seq) setLoadPhase('stalled');
      }, STALLED_DELAY_MS);

      try {
        const result = await bridge.previewExternalSession(
          targetHostId,
          targetSession.externalId,
          targetSession.harness,
        );
        if (loadSeqRef.current !== seq) return;
        clearLoadTimers();
        setLoadPhase('idle');
        setPreview(result);
        setTakeoverError((prev) => {
          if (!prev) return null;
          if (prev.code === 'PAIRING_HOST_UNREACHABLE') return null;
          if (result.summary.lockedByExternal) return null;
          if (prev.code === 'EXTERNAL_SESSION_LOCKED' && !result.summary.lockedByExternal) {
            return null;
          }
          return prev;
        });
        onLockStateUpdated?.(result.summary);
      } catch (err) {
        if (loadSeqRef.current !== seq) return;
        clearLoadTimers();
        setLoadPhase('idle');
        setLoadError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: targetSession.harness,
                summary: '读取外部会话脱敏预览失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试读取' },
              },
        );
      }
    },
    [bridge, clearLoadTimers, hostAlias, onLockStateUpdated],
  );

  // Reset cross-host / cross-session state whenever scope changes
  useEffect(() => {
    loadSeqRef.current += 1;
    takeoverSeqRef.current += 1;
    clearLoadTimers();
    clearTakeoverTimers();
    setPreview(null);
    setLoadPhase('idle');
    setLoadError(null);
    setTakeoverPhase('idle');
    setTakeoverError(null);
  }, [
    open,
    hostId,
    session?.externalId,
    session?.harness,
    clearLoadTimers,
    clearTakeoverTimers,
  ]);

  // Fetch live redacted preview ONLY while online; automatically hydrates if host reconnects while open (`S-22` §二 State 5)
  useEffect(() => {
    if (!open || !session || isOffline) return;
    void fetchPreview(hostId, session, 'preview');
  }, [
    open,
    isOffline,
    hostId,
    session?.externalId,
    session?.harness,
    fetchPreview,
  ]);

  useEffect(
    () => () => {
      loadSeqRef.current += 1;
      takeoverSeqRef.current += 1;
      clearLoadTimers();
      clearTakeoverTimers();
    },
    [clearLoadTimers, clearTakeoverTimers],
  );

  const activeSummary: ExternalSessionSummary | null = preview?.summary ?? session;
  const isLocked = Boolean(
    activeSummary?.lockedByExternal || takeoverError?.code === 'EXTERNAL_SESSION_LOCKED',
  );
  const nowMs = useMemo(() => Date.now(), [activeSummary?.updatedAtMs]);

  const handleRefreshLockState = useCallback(() => {
    if (isOffline || !activeSummary) return;
    void fetchPreview(hostId, activeSummary, 'recheck_lock');
  }, [activeSummary, fetchPreview, hostId, isOffline]);

  const handleCancelLoad = useCallback(() => {
    loadSeqRef.current += 1;
    clearLoadTimers();
    setLoadPhase('idle');
  }, [clearLoadTimers]);

  const handleCancelTakeover = useCallback(() => {
    takeoverSeqRef.current += 1;
    clearTakeoverTimers();
    setTakeoverPhase('idle');
  }, [clearTakeoverTimers]);

  const handleTakeover = useCallback(async () => {
    if (!activeSummary || isOffline || isLocked) return;
    const seq = ++takeoverSeqRef.current;
    clearTakeoverTimers();
    setTakeoverError(null);
    setTakeoverPhase('silent');

    takeoverInlineTimerRef.current = window.setTimeout(() => {
      takeoverInlineTimerRef.current = null;
      if (takeoverSeqRef.current === seq) setTakeoverPhase('inline');
    }, INLINE_DELAY_MS);
    takeoverStalledTimerRef.current = window.setTimeout(() => {
      takeoverStalledTimerRef.current = null;
      if (takeoverSeqRef.current === seq) setTakeoverPhase('stalled');
    }, STALLED_DELAY_MS);

    try {
      // S-22 §二/§三: takeover requires live host active-lock verification, NEVER queues offline
      await bridge.sendCommand(
        hostId,
        {
          type: 'takeover_external_session',
          external_id: activeSummary.externalId,
          harness: activeSummary.harness,
        },
        { preferOfflineMailbox: false },
      );
      if (takeoverSeqRef.current !== seq) return;
      clearTakeoverTimers();
      setTakeoverPhase('idle');
      onTakeoverSucceeded?.(activeSummary);
      onClose();
    } catch (err) {
      if (takeoverSeqRef.current !== seq) return;
      clearTakeoverTimers();
      setTakeoverPhase('idle');
      const appErr: AppError = isStructuredAppError(err)
        ? err
        : {
            code: 'INTERNAL_ERROR',
            hostId: hostAlias,
            harness: activeSummary.harness,
            summary: '接管外部会话失败，请确认原终端状态后重试',
            recovery: { kind: 'retry_operation', label: '重试接管' },
          };
      setTakeoverError(appErr);
      if (appErr.code === 'EXTERNAL_SESSION_LOCKED') {
        const lockedSummary: ExternalSessionSummary = {
          ...activeSummary,
          lockedByExternal: true,
        };
        setPreview((prev) =>
          prev ? { ...prev, summary: lockedSummary } : prev,
        );
        onLockStateUpdated?.(lockedSummary);
      }
    }
  }, [
    activeSummary,
    bridge,
    clearTakeoverTimers,
    hostAlias,
    hostId,
    isLocked,
    isOffline,
    onClose,
    onLockStateUpdated,
    onTakeoverSucceeded,
  ]);

  const takeoverDisabledReason = isOffline
    ? '宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管'
    : isLocked
      ? '检测到原终端进程仍在运行，退出后即可一键接管'
      : undefined;

  return (
    <ResponsiveOverlay
      open={open && Boolean(activeSummary)}
      onClose={onClose}
      title="外部会话只读脱敏预览"
      altitude="overlay"
      desktopVariant="modal"
      data-testid="external-session-preview-overlay"
    >
      {activeSummary ? (
        <div className="cc-ext-preview-stack">
          <div className="cc-ext-preview-summary">
            <div className="cc-ext-preview-badges">
              <Badge tone={getHarnessBadgeTone(activeSummary.harness)} dot>
                <span translate="no">{getHarnessDisplayName(activeSummary.harness)}</span>
              </Badge>
              <Badge
                tone={
                  isLocked
                    ? 'warning'
                    : activeSummary.takenOverTaskId
                      ? 'accent'
                      : 'success'
                }
                data-testid="external-preview-lock-badge"
              >
                {isLocked
                  ? '活跃占用中'
                  : activeSummary.takenOverTaskId
                    ? '已接管'
                    : '可接管'}
              </Badge>
              <Badge tone="neutral" numeric>
                {formatExternalByteSize(activeSummary.byteLen)}
              </Badge>
            </div>

            <div
              className="cc-ext-preview-status-line"
              data-testid="external-preview-status-summary"
            >
              <span>{isLocked ? '只读预览' : '可接管'}</span>
              <span aria-hidden="true">·</span>
              <span className="cc-ext-preview-branch" translate="no">
                <MiddleTruncate text={activeSummary.branchName ?? 'main'} />
              </span>
              <span aria-hidden="true">·</span>
              <span>
                <span className="cc-tabular-num">{activeSummary.messageCount}</span> 条消息
              </span>
              <span aria-hidden="true">·</span>
              <span>
                最近更新{' '}
                <span className="cc-tabular-num">
                  {formatExternalRelativeTime(activeSummary.updatedAtMs, nowMs)}
                </span>
              </span>
            </div>

            <div className="cc-ext-preview-path-row">
              <span>工作区：</span>
              <span className="cc-ext-preview-path" translate="no">
                <MiddleTruncate text={activeSummary.repoPath} />
              </span>
            </div>
          </div>

          {isOffline ? (
            <div
              className="cc-ext-rail-status"
              role="status"
              data-testid="external-preview-offline-banner"
            >
              宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管
            </div>
          ) : null}

          {isLocked ? (
            <ErrorBanner
              stacked
              hostLabel={hostAlias}
              harness={activeSummary.harness}
              summary="原终端仍在使用该会话，已切换为只读预览以防冲突"
              recoveryLabel={
                isOffline ? (onReconnectHost ? '立即重连' : undefined) : '刷新锁状态'
              }
              onRecover={isOffline ? onReconnectHost : handleRefreshLockState}
              data-testid="external-preview-locked-banner"
            />
          ) : null}

          {loadPhase === 'inline' ? (
            <div
              className="cc-ext-rail-status"
              role="status"
              data-testid="external-preview-loading-inline"
            >
              {loadIntent === 'recheck_lock'
                ? '正在复检外部终端锁状态…'
                : '正在零拷贝扫描并脱敏外部会话日志…'}
            </div>
          ) : null}

          {loadPhase === 'stalled' ? (
            <div
              className="cc-ext-rail-status cc-ext-rail-status--stalled"
              role="alert"
              data-testid="external-preview-loading-stalled"
            >
              <span>
                {loadIntent === 'recheck_lock'
                  ? '复检外部终端锁状态响应较慢（已等待 5s）'
                  : '加载外部会话脱敏预览响应较慢（已等待 5s）'}
              </span>
              <Button
                variant="secondary"
                size="sm"
                onClick={handleCancelLoad}
                data-testid="external-preview-loading-cancel-btn"
              >
                取消并恢复
              </Button>
            </div>
          ) : null}

          {loadError ? (
            <ErrorBanner
              stacked
              hostLabel={loadError.hostId ?? hostAlias}
              harness={loadError.harness ?? activeSummary.harness}
              summary={loadError.summary}
              recoveryLabel={
                loadError.recovery.kind === 'reconnect_now' && onReconnectHost
                  ? loadError.recovery.label || '立即重连'
                  : !isOffline
                    ? loadError.recovery.kind === 'reconnect_now'
                      ? '重试读取'
                      : loadError.recovery.label || '重试读取'
                    : undefined
              }
              onRecover={
                loadError.recovery.kind === 'reconnect_now' && onReconnectHost
                  ? onReconnectHost
                  : !isOffline
                    ? () => {
                        void fetchPreview(hostId, activeSummary, 'preview');
                      }
                    : undefined
              }
              data-testid="external-preview-load-error"
            />
          ) : null}

          {takeoverError && takeoverError.code !== 'EXTERNAL_SESSION_LOCKED' ? (
            <ErrorBanner
              stacked
              hostLabel={takeoverError.hostId ?? hostAlias}
              harness={takeoverError.harness ?? activeSummary.harness}
              summary={takeoverError.summary}
              recoveryLabel={
                takeoverError.recovery.kind === 'reconnect_now' && onReconnectHost
                  ? takeoverError.recovery.label || '立即重连'
                  : !isOffline && !isLocked
                    ? takeoverError.recovery.kind === 'reconnect_now'
                      ? '重试接管'
                      : takeoverError.recovery.label || '重试接管'
                    : undefined
              }
              onRecover={
                takeoverError.recovery.kind === 'reconnect_now' && onReconnectHost
                  ? onReconnectHost
                  : !isOffline && !isLocked
                    ? () => {
                        void handleTakeover();
                      }
                    : undefined
              }
              data-testid="external-takeover-error-banner"
            />
          ) : null}

          {takeoverPhase === 'stalled' ? (
            <div
              className="cc-ext-rail-status cc-ext-rail-status--stalled"
              role="alert"
              data-testid="external-takeover-stalled-escape"
            >
              <span>接管外部会话响应较慢（已等待 5s，锁校验需在线完成）</span>
              <Button
                variant="secondary"
                size="sm"
                onClick={handleCancelTakeover}
                data-testid="external-takeover-stalled-cancel"
              >
                取消并恢复
              </Button>
            </div>
          ) : null}

          <div
            className="cc-ext-preview-entries"
            aria-label="脱敏对话切片预览"
            data-testid="external-preview-entries"
          >
            {preview && preview.entries.length > 0 ? (
              <>
                {preview.entries.map((entry, idx) => (
                  <article
                    key={`${entry.role}-${entry.tsMs ?? idx}-${idx}`}
                    className="cc-ext-preview-entry"
                    data-testid="external-preview-entry"
                  >
                    <div className="cc-ext-preview-entry-head">
                      <Badge tone={entry.role === 'user' ? 'accent' : 'neutral'}>
                        {roleDisplayLabel(entry.role)}
                      </Badge>
                    </div>
                    <p className="cc-ext-preview-entry-text">{entry.text}</p>
                  </article>
                ))}
                {preview.truncated ? (
                  <p className="cc-ext-preview-truncated">
                    已零拷贝截取最近脱敏对话切片（接管后按完整游标继续同步）
                  </p>
                ) : null}
              </>
            ) : loadPhase === 'idle' && !loadError ? (
              <p className="cc-ext-preview-truncated">暂无可展示的脱敏对话切片</p>
            ) : null}
          </div>

          <div className="cc-ext-preview-footer">
            {activeSummary.takenOverTaskId && onJumpToTakenOverTask ? (
              <Button
                variant="secondary"
                size="md"
                onClick={() => {
                  onJumpToTakenOverTask(activeSummary.takenOverTaskId as string);
                  onClose();
                }}
                data-testid="external-preview-jump-task-btn"
              >
                查看已接管任务
              </Button>
            ) : null}
            <Button
              variant="primary"
              size="md"
              loading={takeoverPhase !== 'idle'}
              loadingDelayMs={150}
              loadingLabel="正在接管外部会话并同步上下文…"
              disabled={
                Boolean(takeoverDisabledReason) ||
                takeoverPhase !== 'idle' ||
                loadPhase !== 'idle'
              }
              disabledReason={takeoverDisabledReason}
              onClick={() => {
                void handleTakeover();
              }}
              data-testid="external-preview-takeover-btn"
            >
              一键接管为受管任务
            </Button>
          </div>
        </div>
      ) : null}
    </ResponsiveOverlay>
  );
}
