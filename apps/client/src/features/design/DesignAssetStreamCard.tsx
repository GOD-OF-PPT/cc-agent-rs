import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AppError,
  AssetState,
  OfflineQueueItem,
  RoleSlot,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
} from '../../design-system';
import {
  formatAssetSourceBadge,
  formatAssetStateMeta,
  formatDesignStatusSummary,
  isStructuredAppError,
  safeImageDimensions,
  shortBlake3,
} from './designValidation';
import './Design.css';

export type StreamDesignAdoptPhase = 'idle' | 'silent' | 'inline' | 'slow';

export interface DesignAssetStreamCardProps {
  hostAlias: string;
  blake3Hex: string;
  relPath: string;
  mime: string;
  byteLen: number;
  width: number;
  height: number;
  role: RoleSlot;
  state: AssetState;
  prompt: string | null;
  resolvedUrl: string | null;
  expanded: boolean;
  highlighted: boolean;
  isTaskTerminal: boolean;
  isOffline: boolean;
  offlineQueueItem: OfflineQueueItem | null;
  onToggleExpand: () => void;
  onOpenPreview: () => void;
  onAdopt: (opts?: {
    preferOfflineMailbox?: boolean;
  }) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<void> | void;
}

/**
 * In-stream anchored design mockup output & Adopt card (`S-27` §二/§三/§四):
 * - `Pending` state NEVER auto-collapses (`CS-05`).
 * - Resolved (`Adopted` / `Rejected`) cards support manual collapse honoring `userToggled = true`.
 * - Action bar strictly puts `[高清查看]` on left and `[采用此设计稿]` on right (`>= 48px` mobile CTA).
 * - Explicit `width` / `height` & `aspect-ratio` prevent CLS jumps; thumbnail uses `loading="lazy"`.
 */
export function DesignAssetStreamCard({
  hostAlias,
  blake3Hex,
  relPath,
  width,
  height,
  role,
  state,
  prompt,
  resolvedUrl,
  expanded,
  highlighted,
  isTaskTerminal,
  isOffline,
  offlineQueueItem,
  onToggleExpand,
  onOpenPreview,
  onAdopt,
  onRevokeOfflineCmd,
}: DesignAssetStreamCardProps) {
  const [phase, setPhase] = useState<StreamDesignAdoptPhase>('idle');
  const [lastFailedAction, setLastFailedAction] = useState<'adopt' | 'revoke' | null>(null);
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [revokingOffline, setRevokingOffline] = useState(false);

  const attemptRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);
  const prevStateRef = useRef<AssetState>(state);

  const clearTimers = useCallback(() => {
    if (typeof window === 'undefined') return;
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (slowTimerRef.current !== null) {
      window.clearTimeout(slowTimerRef.current);
      slowTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => clearTimers();
  }, [clearTimers]);

  // CS-07: Clear slow/in-flight adoption state immediately when another device converges state first
  useEffect(() => {
    if (prevStateRef.current !== state) {
      prevStateRef.current = state;
      if (state === 'adopted' || state === 'rejected') {
        attemptRef.current += 1;
        clearTimers();
        setPhase('idle');
        setLastFailedAction(null);
        setSubmitError(null);
      }
    }
  }, [state, clearTimers]);

  const dispatchAdopt = useCallback(
    async (preferOfflineMailbox?: boolean) => {
      const seq = ++attemptRef.current;
      clearTimers();
      setLastFailedAction(null);
      setSubmitError(null);
      setPhase('silent');

      if (typeof window !== 'undefined') {
        inlineTimerRef.current = window.setTimeout(() => {
          if (attemptRef.current === seq) {
            setPhase('inline');
          }
        }, 150);
        slowTimerRef.current = window.setTimeout(() => {
          if (attemptRef.current === seq) {
            setPhase('slow');
          }
        }, 5_000);
      }

      try {
        await onAdopt({ preferOfflineMailbox });
        if (attemptRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        setSubmitError(null);
      } catch (err) {
        if (attemptRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        setLastFailedAction('adopt');
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '采用设计稿失败，原审阅状态保持不变，可重试提交',
                recovery: { kind: 'retry_operation', label: '重试采用' },
              },
        );
      }
    },
    [clearTimers, hostAlias, onAdopt],
  );

  const handleCancelSlow = useCallback(() => {
    attemptRef.current += 1;
    clearTimers();
    setPhase('idle');
  }, [clearTimers]);

  const handleRevokeOffline = useCallback(async () => {
    if (!offlineQueueItem || !onRevokeOfflineCmd || revokingOffline) return;
    setRevokingOffline(true);
    setLastFailedAction(null);
    setSubmitError(null);
    try {
      await onRevokeOfflineCmd(offlineQueueItem.clientCmdId);
    } catch (err) {
      setLastFailedAction('revoke');
      setSubmitError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'RELAY_UNREACHABLE',
              hostId: hostAlias,
              harness: null,
              summary: '撤回离线设计稿采用指令失败，请检查网络连接后重试',
              recovery: { kind: 'retry_operation', label: '重试操作' },
            },
      );
    } finally {
      setRevokingOffline(false);
    }
  }, [hostAlias, offlineQueueItem, onRevokeOfflineCmd, revokingOffline]);

  const isPending = state === 'pending';
  // CS-05: Pending design cards NEVER collapse
  const effectiveExpanded = isPending ? true : expanded;
  const stateMeta = formatAssetStateMeta(state);
  const sourceBadge = formatAssetSourceBadge({ role, relPath });
  const dims = safeImageDimensions({ width, height });
  const isBusy = phase !== 'idle';

  const adoptDisabledReason = isTaskTerminal
    ? '当前任务已处于终态，不可采用设计稿'
    : state === 'adopted'
      ? '该设计稿已采用，下游实施者将自动接收 ACP 原图块'
      : offlineQueueItem
        ? '该设计稿采用裁决已在离线信箱排队'
        : undefined;

  return (
    <article
      className={`cc-design-stream-card cc-design-stream-card--${state}${
        highlighted ? ' cc-design-stream-card--highlighted' : ''
      }`}
      aria-label={`视觉设计稿产出卡 ${shortBlake3(blake3Hex)}`}
      data-testid="design-asset-stream-card"
      data-blake3={blake3Hex}
      data-state={state}
    >
      <div className="cc-design-stream-head">
        <div className="cc-design-stream-title-group">
          <Badge tone={stateMeta.tone} dot data-testid="design-stream-state-badge">
            {stateMeta.label}
          </Badge>
          <Badge tone="neutral">
            <span translate={sourceBadge.isCodeToken ? 'no' : undefined}>
              {sourceBadge.label}
            </span>
          </Badge>
          <span className="cc-design-stream-title">视觉设计稿</span>
        </div>

        <div className="cc-design-card-badges">
          <span className="cc-design-hash-pill" translate="no">
            {shortBlake3(blake3Hex)}
          </span>
          {!isPending ? (
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={effectiveExpanded}
              onClick={onToggleExpand}
              data-testid="design-stream-toggle-btn"
            >
              {effectiveExpanded ? '收起' : '展开'}
            </Button>
          ) : null}
        </div>
      </div>

      {effectiveExpanded ? (
        <>
          <div className="cc-design-stream-body">
            <div
              className="cc-design-stream-thumb-wrap"
              style={{ aspectRatio: `${dims.width} / ${dims.height}` }}
            >
              {resolvedUrl ? (
                <img
                  src={resolvedUrl}
                  alt={prompt || `视觉设计稿 ${shortBlake3(blake3Hex)}`}
                  width={dims.width}
                  height={dims.height}
                  loading="lazy"
                  className="cc-design-stream-thumb"
                  data-testid="design-stream-thumb"
                />
              ) : (
                <div className="cc-design-card-img-placeholder">正在加载设计稿预览…</div>
              )}
            </div>

            <div className="cc-design-stream-info">
              <p className="cc-design-stream-summary" data-testid="design-stream-summary">
                {formatDesignStatusSummary({ state, width, height, relPath, role })}
              </p>
              <div className="cc-design-card-path-row">
                <span className="cc-design-card-path" translate="no">
                  <MiddleTruncate text={relPath} />
                </span>
              </div>
              {prompt ? <p className="cc-design-stream-prompt">{prompt}</p> : null}
            </div>
          </div>

          {offlineQueueItem ? (
            <div
              className="cc-design-offline-row"
              role="status"
              data-testid="design-stream-offline-queued"
            >
              <span>宿主机离线，设计稿采用裁决已加密暂存至离线信箱</span>
              {onRevokeOfflineCmd ? (
                <Button
                  variant="secondary"
                  size="sm"
                  loading={revokingOffline}
                  loadingDelayMs={150}
                  loadingLabel="正在撤回…"
                  onClick={() => {
                    void handleRevokeOffline();
                  }}
                  data-testid="design-stream-offline-revoke-btn"
                >
                  撤回
                </Button>
              ) : null}
            </div>
          ) : null}

          {phase === 'inline' || phase === 'slow' ? (
            <div
              className="cc-design-stage-row"
              role="status"
              aria-live="polite"
              data-testid="design-stream-stage-row"
            >
              <span className="cc-design-stage-copy">
                <span className="cc-design-stage-dot" aria-hidden="true" />
                <span>正在标记设计稿为已采用并同步至下游实施上下文…</span>
              </span>
              {phase === 'slow' ? (
                <div className="cc-design-stage-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      void dispatchAdopt(true);
                    }}
                    data-testid="design-stream-slow-offline-btn"
                  >
                    转入离线密文信箱排队
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={handleCancelSlow}
                    data-testid="design-stream-slow-cancel-btn"
                  >
                    取消并恢复
                  </Button>
                </div>
              ) : null}
            </div>
          ) : null}

          {submitError ? (
            <ErrorBanner
              stacked
              summary={submitError.summary}
              hostLabel={submitError.hostId ?? hostAlias}
              recoveryLabel={submitError.recovery.label || '重试采用'}
              onRecover={() => {
                if (lastFailedAction === 'revoke') {
                  void handleRevokeOffline();
                } else {
                  void dispatchAdopt(isOffline);
                }
              }}
              data-testid="design-stream-error-banner"
            />
          ) : null}

          <div className="cc-design-stream-actions" data-testid="design-stream-actions">
            <Button
              variant="secondary"
              size="sm"
              className="cc-design-secondary-cta"
              onClick={onOpenPreview}
              data-testid="design-stream-preview-btn"
            >
              高清查看
            </Button>
            <div className="cc-design-primary-slot">
              <Button
                variant="primary"
                size="sm"
                className="cc-design-primary-cta"
                loading={isBusy}
                loadingDelayMs={150}
                loadingLabel="采用中…"
                disabled={Boolean(adoptDisabledReason) || isBusy}
                disabledReason={adoptDisabledReason}
                onClick={() => {
                  void dispatchAdopt(isOffline);
                }}
                data-testid="design-stream-adopt-btn"
              >
                {state === 'adopted' ? '已采用此设计稿' : '采用此设计稿'}
              </Button>
            </div>
          </div>
        </>
      ) : null}
    </article>
  );
}
