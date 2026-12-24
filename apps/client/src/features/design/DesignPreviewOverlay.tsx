import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AppError,
  OfflineQueueItem,
  TaskAssetSummary,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  Skeleton,
} from '../../design-system';
import {
  formatAssetOriginMethod,
  formatAssetSourceBadge,
  formatAssetStateMeta,
  formatByteSize,
  formatDimensionsText,
  isStructuredAppError,
  safeImageDimensions,
  shortBlake3,
} from './designValidation';
import './Design.css';

export type AdoptSubmitPhase = 'idle' | 'silent' | 'inline' | 'slow';

export interface DesignPreviewOverlayProps {
  open: boolean;
  onClose: () => void;
  hostAlias: string;
  asset: TaskAssetSummary | null;
  resolvedUrl: string | null;
  urlLoading: boolean;
  urlError: string | null;
  onRetryResolveUrl: () => void;
  isTaskTerminal: boolean;
  isOffline: boolean;
  offlineQueueItem: OfflineQueueItem | null;
  onAdoptDecision: (
    blake3Hex: string,
    adopt: boolean,
    opts?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<void> | void;
}

/**
 * High-resolution design mockup comparison & Adopt/Reject overlay (`S-27` §二/§三/§四):
 * - Desktop: Modal side-by-side preview + metadata; Mobile: Bottom Sheet (`overscroll-behavior: contain`).
 * - Action bar strictly obeys `CS-06`: `[淘汰此稿]` on left, `[采用此设计稿]` on right (`>= 48px` mobile CTA).
 * - Explicit `width` / `height` & `aspect-ratio` prevent CLS jumps.
 * - Full 3-tier async latency envelope (`0-150ms` silent / `150ms-5s` inline / `>5s` dual escape hatch)
 *   + Offline-Queued notice with `[撤回]`.
 */
export function DesignPreviewOverlay({
  open,
  onClose,
  hostAlias,
  asset,
  resolvedUrl,
  urlLoading,
  urlError,
  onRetryResolveUrl,
  isTaskTerminal,
  isOffline,
  offlineQueueItem,
  onAdoptDecision,
  onRevokeOfflineCmd,
}: DesignPreviewOverlayProps) {
  const [phase, setPhase] = useState<AdoptSubmitPhase>('idle');
  const [activeIntent, setActiveIntent] = useState<'adopt' | 'reject' | null>(null);
  const [lastFailedAction, setLastFailedAction] = useState<'adopt' | 'reject' | 'revoke' | null>(
    null,
  );
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [revokingOffline, setRevokingOffline] = useState(false);
  const [imgLoadFailed, setImgLoadFailed] = useState(false);

  const attemptRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);
  const prevHashRef = useRef<string | null>(asset?.blake3Hex ?? null);
  const prevStateRef = useRef<TaskAssetSummary['state'] | null>(asset?.state ?? null);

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

  useEffect(() => {
    const curHash = asset?.blake3Hex ?? null;
    if (prevHashRef.current !== curHash) {
      prevHashRef.current = curHash;
      prevStateRef.current = asset?.state ?? null;
      attemptRef.current += 1;
      clearTimers();
      setPhase('idle');
      setActiveIntent(null);
      setLastFailedAction(null);
      setSubmitError(null);
      setRevokingOffline(false);
      setImgLoadFailed(false);
    }
  }, [asset?.blake3Hex, asset?.state, clearTimers]);

  useEffect(() => {
    setImgLoadFailed(false);
  }, [resolvedUrl]);

  // CS-07: Reset pending spinner & slow escape bar immediately if another device converges state first
  useEffect(() => {
    const curState = asset?.state ?? null;
    if (prevStateRef.current !== curState) {
      prevStateRef.current = curState;
      if (curState === 'adopted' || curState === 'rejected') {
        attemptRef.current += 1;
        clearTimers();
        setPhase('idle');
        setActiveIntent(null);
        setLastFailedAction(null);
        setSubmitError(null);
      }
    }
  }, [asset?.state, clearTimers]);

  const dispatchDecision = useCallback(
    async (adopt: boolean, preferOfflineMailbox?: boolean) => {
      if (!asset) return;
      const seq = ++attemptRef.current;
      clearTimers();
      setActiveIntent(adopt ? 'adopt' : 'reject');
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
        await onAdoptDecision(asset.blake3Hex, adopt, { preferOfflineMailbox });
        if (attemptRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        setActiveIntent(null);
        setSubmitError(null);
      } catch (err) {
        if (attemptRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        setActiveIntent(null);
        setLastFailedAction(adopt ? 'adopt' : 'reject');
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: adopt
                  ? '标记设计稿为已采用失败，已恢复原审阅状态'
                  : '标记设计稿为已淘汰失败，已恢复原审阅状态',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        );
      }
    },
    [asset, clearTimers, hostAlias, onAdoptDecision],
  );

  const handleCancelSlow = useCallback(() => {
    attemptRef.current += 1;
    clearTimers();
    setPhase('idle');
    setActiveIntent(null);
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
              summary: '撤回离线设计稿裁决失败，请检查网络连接后重试',
              recovery: { kind: 'retry_operation', label: '重试操作' },
            },
      );
    } finally {
      setRevokingOffline(false);
    }
  }, [hostAlias, offlineQueueItem, onRevokeOfflineCmd, revokingOffline]);

  if (!asset) {
    return (
      <ResponsiveOverlay
        open={false}
        onClose={onClose}
        title="高清设计稿对比预览"
        altitude="overlay"
        desktopVariant="modal"
      >
        <div />
      </ResponsiveOverlay>
    );
  }

  const stateMeta = formatAssetStateMeta(asset.state);
  const sourceBadge = formatAssetSourceBadge(asset);
  const dims = safeImageDimensions(asset);
  const isBusy = phase !== 'idle';
  const rejectDisabled =
    isTaskTerminal || asset.state === 'rejected' || Boolean(offlineQueueItem) || isBusy;
  // CS-03 / CS-06: Avoid duplicating identical shared guards across sibling footer buttons;
  // offlineQueueItem notice is already displayed in `.cc-design-offline-row` directly above.
  const rejectDisabledReason =
    !isTaskTerminal && !offlineQueueItem && asset.state === 'rejected'
      ? '该设计稿已处于已淘汰状态'
      : undefined;
  const adoptDisabled =
    isTaskTerminal || asset.state === 'adopted' || Boolean(offlineQueueItem) || isBusy;
  const adoptDisabledReason = isTaskTerminal
    ? '当前任务已处于终态，不可变更设计稿状态'
    : !offlineQueueItem && asset.state === 'adopted'
      ? '该设计稿已采用，将自动注入下游实施者'
      : undefined;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="高清设计稿对比预览"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      data-testid="design-preview-overlay"
    >
      <div className="cc-design-preview-layout">
        <div className="cc-design-preview-stage" data-testid="design-preview-stage">
          {urlLoading ? (
            <div
              className="cc-design-card-img-placeholder"
              style={{ aspectRatio: `${dims.width} / ${dims.height}` }}
              role="status"
              data-testid="design-preview-loading"
            >
              <Skeleton rows={1} rowHeight={180} label="正在解密加载高清设计稿…" />
            </div>
          ) : urlError || imgLoadFailed || !resolvedUrl ? (
            <div
              className="cc-design-card-img-placeholder"
              style={{ aspectRatio: `${dims.width} / ${dims.height}` }}
              data-testid="design-preview-url-error"
            >
              <div>
                <p>{urlError ?? '加载高清设计稿失败，请点击重试解码。'}</p>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    setImgLoadFailed(false);
                    onRetryResolveUrl();
                  }}
                >
                  重试加载原图
                </Button>
              </div>
            </div>
          ) : (
            <img
              src={resolvedUrl}
              alt={asset.prompt || `设计稿 ${shortBlake3(asset.blake3Hex)}`}
              width={dims.width}
              height={dims.height}
              style={{ aspectRatio: `${dims.width} / ${dims.height}` }}
              className="cc-design-preview-img"
              onError={() => setImgLoadFailed(true)}
              data-testid="design-preview-img"
            />
          )}
        </div>

        <div className="cc-design-preview-meta">
          <div className="cc-design-card-badges">
            <Badge tone={stateMeta.tone} dot data-testid="design-preview-state-badge">
              {stateMeta.label}
            </Badge>
            <Badge tone="neutral">
              <span translate={sourceBadge.isCodeToken ? 'no' : undefined}>
                {sourceBadge.label}
              </span>
            </Badge>
          </div>

          <dl className="cc-design-meta-list">
            <div className="cc-design-meta-row">
              <dt className="cc-design-meta-dt">来源通道</dt>
              <dd className="cc-design-meta-dd">{formatAssetOriginMethod(asset)}</dd>
            </div>
            <div className="cc-design-meta-row">
              <dt className="cc-design-meta-dt">像素尺寸与体积</dt>
              <dd className="cc-design-meta-dd" data-testid="design-preview-dims">
                {`${formatDimensionsText(asset.width, asset.height)} · ${formatByteSize(asset.byteLen)}`}
              </dd>
            </div>
            <div className="cc-design-meta-row">
              <dt className="cc-design-meta-dt">工作区相对路径</dt>
              <dd className="cc-design-meta-dd cc-design-meta-mono" translate="no">
                <MiddleTruncate text={asset.relPath} />
              </dd>
            </div>
            <div className="cc-design-meta-row">
              <dt className="cc-design-meta-dt">BLAKE3 内容指纹</dt>
              <dd className="cc-design-meta-dd cc-design-meta-mono" translate="no">
                {shortBlake3(asset.blake3Hex)}
              </dd>
            </div>
            {asset.prompt ? (
              <div className="cc-design-meta-row">
                <dt className="cc-design-meta-dt">生成提示词 / 标题</dt>
                <dd className="cc-design-meta-dd">{asset.prompt}</dd>
              </div>
            ) : null}
          </dl>

          <p className="cc-design-nondestructive-note">
            淘汰仅更新审阅状态，不会物理删除工作区中的原图文件，随时可重新点击「采用此设计稿」恢复。
          </p>
        </div>
      </div>

      {offlineQueueItem ? (
        <div
          className="cc-design-offline-row"
          role="status"
          data-testid="design-preview-offline-queued"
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
              data-testid="design-preview-offline-revoke-btn"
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
          data-testid="design-preview-stage-row"
        >
          <span className="cc-design-stage-copy">
            <span className="cc-design-stage-dot" aria-hidden="true" />
            <span>
              {activeIntent === 'reject'
                ? '正在标记设计稿为已淘汰…'
                : '正在标记设计稿为已采用并同步至下游实施上下文…'}
            </span>
          </span>
          {phase === 'slow' ? (
            <div className="cc-design-stage-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  void dispatchDecision(activeIntent !== 'reject', true);
                }}
                data-testid="design-preview-slow-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelSlow}
                data-testid="design-preview-slow-cancel-btn"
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
          harness={submitError.harness ?? undefined}
          recoveryLabel={submitError.recovery.label || '重试操作'}
          onRecover={() => {
            if (lastFailedAction === 'revoke') {
              void handleRevokeOffline();
            } else {
              void dispatchDecision(lastFailedAction !== 'reject', isOffline);
            }
          }}
          data-testid="design-preview-error-banner"
        />
      ) : null}

      <div className="cc-design-preview-footer" data-testid="design-preview-footer">
        <Button
          variant="secondary"
          size="md"
          className="cc-design-secondary-cta"
          loading={isBusy && activeIntent === 'reject'}
          loadingDelayMs={150}
          loadingLabel="淘汰中…"
          disabled={rejectDisabled}
          disabledReason={rejectDisabledReason}
          onClick={() => {
            void dispatchDecision(false, isOffline);
          }}
          data-testid="design-preview-reject-btn"
        >
          淘汰此稿
        </Button>

        <div className="cc-design-primary-slot">
          <Button
            variant="primary"
            size="md"
            className="cc-design-primary-cta"
            loading={isBusy && activeIntent === 'adopt'}
            loadingDelayMs={150}
            loadingLabel="采用中…"
            disabled={adoptDisabled}
            disabledReason={adoptDisabledReason}
            onClick={() => {
              void dispatchDecision(true, isOffline);
            }}
            data-testid="design-preview-adopt-btn"
          >
            {asset.state === 'adopted' ? '已采用此设计稿' : '采用此设计稿'}
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
