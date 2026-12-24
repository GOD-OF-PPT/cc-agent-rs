import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  AssetState,
  OfflineQueueItem,
  TaskAssetSummary,
  TaskDetail,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  HiddenFileInput,
  MiddleTruncate,
  Skeleton,
  VirtualList,
  type VirtualListViewportRange,
} from '../../design-system';
import { DesignPreviewOverlay } from './DesignPreviewOverlay';
import { GenerateDesignOverlay } from './GenerateDesignOverlay';
import {
  CODEX_UNAVAILABLE_FALLBACK_COPY,
  DESIGN_VIRTUAL_THRESHOLD,
  formatAssetSourceBadge,
  formatAssetStateMeta,
  formatDimensionsText,
  isCodexUnavailableError,
  isStructuredAppError,
  safeImageDimensions,
  shortBlake3,
  validateDesignUploadFile,
} from './designValidation';
import './Design.css';

export interface DesignGalleryPanelProps {
  hostId: string;
  hostAlias: string;
  task: TaskDetail;
  assets: readonly TaskAssetSummary[];
  loading: boolean;
  loadError: AppError | null;
  isOffline: boolean;
  offlineQueue: readonly OfflineQueueItem[];
  externalPreviewBlake3?: string | null;
  onClearExternalPreview?: () => void;
  onRetryLoad: () => void;
  onGenerateDesign: (prompt: string, referenceBlake3: string | null) => Promise<void>;
  onRegisterMockup: (blake3Hex: string, title: string | null) => Promise<void>;
  onAdoptAsset: (
    blake3Hex: string,
    adopt: boolean,
    opts?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<void> | void;
  onOpenHostDoctor?: () => void;
}

type UploadStage = 'idle' | 'uploading' | 'register_silent' | 'registering' | 'register_slow';
type CardAdoptPhase = 'idle' | 'silent' | 'inline' | 'slow';
type PanelErrorAction = 'load' | 'upload' | { kind: 'adopt'; blake3Hex: string } | null;

/**
 * Right-pane & mobile segmented tab `设计稿` Gallery Panel (`S-27` §二/§三/§四):
 * - Top trigger bar: `[生成设计稿]` (Codex subscription zero-Key) + `[上传参考设计稿]` (256 KiB chunked fallback).
 * - Gallery cards with explicit `width`/`height` + `aspect-ratio` (zero CLS), below-fold `loading="lazy"`,
 *   auto-switching to `<VirtualList />` at `> 50` assets (`docs/ui-design-spec.md` §7.2).
 * - Zero OpenAI API Key inputs (`B-03`).
 */
export function DesignGalleryPanel({
  hostId,
  hostAlias,
  task,
  assets,
  loading,
  loadError,
  isOffline,
  offlineQueue,
  externalPreviewBlake3 = null,
  onClearExternalPreview,
  onRetryLoad,
  onGenerateDesign,
  onRegisterMockup,
  onAdoptAsset,
  onRevokeOfflineCmd,
  onOpenHostDoctor,
}: DesignGalleryPanelProps) {
  const bridge = useClientBridge();
  const scopeKey = `${hostId}:${task.taskId}`;

  const [generateOpen, setGenerateOpen] = useState(false);
  const [previewBlake3, setPreviewBlake3] = useState<string | null>(null);
  const [resolvedUrls, setResolvedUrls] = useState<Record<string, string>>({});
  const [urlLoadingByHash, setUrlLoadingByHash] = useState<Record<string, boolean>>({});
  const [urlErrorByHash, setUrlErrorByHash] = useState<Record<string, string>>({});

  const [uploadStage, setUploadStage] = useState<UploadStage>('idle');
  const [uploadPct, setUploadPct] = useState(0);
  const [panelError, setPanelError] = useState<AppError | null>(null);
  const [panelErrorAction, setPanelErrorAction] = useState<PanelErrorAction>(null);
  const [cardAdoptState, setCardAdoptState] = useState<{
    blake3Hex: string | null;
    initialState: AssetState | null;
    phase: CardAdoptPhase;
  }>({ blake3Hex: null, initialState: null, phase: 'idle' });
  const [virtualRange, setVirtualRange] = useState<VirtualListViewportRange>({
    firstVisibleIndex: 0,
    lastVisibleIndex: 24,
  });

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const uploadAbortRef = useRef<AbortController | null>(null);
  const registerSeqRef = useRef(0);
  const registerInlineTimerRef = useRef<number | null>(null);
  const registerSlowTimerRef = useRef<number | null>(null);
  const cardAdoptSeqRef = useRef(0);
  const cardAdoptInlineTimerRef = useRef<number | null>(null);
  const cardAdoptSlowTimerRef = useRef<number | null>(null);
  const resolvedUrlsRef = useRef(resolvedUrls);
  resolvedUrlsRef.current = resolvedUrls;
  const inflightUrlRef = useRef<Set<string>>(new Set());

  const clearRegisterTimers = useCallback(() => {
    if (typeof window === 'undefined') return;
    if (registerInlineTimerRef.current !== null) {
      window.clearTimeout(registerInlineTimerRef.current);
      registerInlineTimerRef.current = null;
    }
    if (registerSlowTimerRef.current !== null) {
      window.clearTimeout(registerSlowTimerRef.current);
      registerSlowTimerRef.current = null;
    }
  }, []);

  const clearCardAdoptTimers = useCallback(() => {
    if (typeof window === 'undefined') return;
    if (cardAdoptInlineTimerRef.current !== null) {
      window.clearTimeout(cardAdoptInlineTimerRef.current);
      cardAdoptInlineTimerRef.current = null;
    }
    if (cardAdoptSlowTimerRef.current !== null) {
      window.clearTimeout(cardAdoptSlowTimerRef.current);
      cardAdoptSlowTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      uploadAbortRef.current?.abort();
      clearRegisterTimers();
      clearCardAdoptTimers();
    };
  }, [clearRegisterTimers, clearCardAdoptTimers]);

  // Reset transient per-task upload/preview state when switching tasks
  const prevScopeRef = useRef(scopeKey);
  useEffect(() => {
    if (prevScopeRef.current !== scopeKey) {
      prevScopeRef.current = scopeKey;
      uploadAbortRef.current?.abort();
      registerSeqRef.current += 1;
      cardAdoptSeqRef.current += 1;
      clearRegisterTimers();
      clearCardAdoptTimers();
      setUploadStage('idle');
      setUploadPct(0);
      setCardAdoptState({ blake3Hex: null, initialState: null, phase: 'idle' });
      setPanelError(null);
      setPanelErrorAction(null);
      setVirtualRange({ firstVisibleIndex: 0, lastVisibleIndex: 24 });
      setPreviewBlake3(null);
      setGenerateOpen(false);
    }
  }, [scopeKey, clearRegisterTimers, clearCardAdoptTimers]);

  useEffect(() => {
    if (externalPreviewBlake3) {
      setPreviewBlake3(externalPreviewBlake3);
    }
  }, [externalPreviewBlake3]);

  const resolveAssetImage = useCallback(
    async (blake3Hex: string, forceRetry = false) => {
      const cacheKey = `${hostId}:${blake3Hex}`;
      if (!forceRetry && (resolvedUrlsRef.current[blake3Hex] || inflightUrlRef.current.has(cacheKey))) {
        return;
      }
      inflightUrlRef.current.add(cacheKey);
      setUrlLoadingByHash((prev) => ({ ...prev, [blake3Hex]: true }));
      setUrlErrorByHash((prev) => {
        if (!(blake3Hex in prev)) return prev;
        const next = { ...prev };
        delete next[blake3Hex];
        return next;
      });
      try {
        const url = await bridge.resolveAssetUrl(hostId, blake3Hex);
        if (!url || url.trim().length === 0) {
          setUrlErrorByHash((prev) => ({
            ...prev,
            [blake3Hex]: '加载高清设计稿失败，请点击重试解码。',
          }));
        } else {
          setResolvedUrls((prev) => ({ ...prev, [blake3Hex]: url }));
        }
      } catch {
        setUrlErrorByHash((prev) => ({
          ...prev,
          [blake3Hex]: '加载高清设计稿失败，请点击重试解码。',
        }));
      } finally {
        inflightUrlRef.current.delete(cacheKey);
        setUrlLoadingByHash((prev) => ({ ...prev, [blake3Hex]: false }));
      }
    },
    [bridge, hostId],
  );

  // S-27 §二/§三: Gallery, counts & EmptyState strictly display `design_mockup` rows
  // (never leaking S-12 Composer `user_input_image` screenshots), while `assets` stays
  // available to `GenerateDesignOverlay`'s optional `reference_blake3` picker.
  const designMockups = useMemo(
    () => assets.filter((a) => a.kind === 'design_mockup'),
    [assets],
  );

  // Proactively resolve thumbnails for visible design mockups (including scrolled-in >50 virtual rows)
  useEffect(() => {
    const overscan = 6;
    const isVirtual = designMockups.length > DESIGN_VIRTUAL_THRESHOLD;
    const start = isVirtual ? Math.max(0, virtualRange.firstVisibleIndex - overscan) : 0;
    const end = isVirtual
      ? Math.min(designMockups.length, virtualRange.lastVisibleIndex + overscan + 1)
      : designMockups.length;
    for (let i = start; i < end; i += 1) {
      const item = designMockups[i];
      if (item && !resolvedUrlsRef.current[item.blake3Hex]) {
        void resolveAssetImage(item.blake3Hex);
      }
    }
  }, [designMockups, virtualRange.firstVisibleIndex, virtualRange.lastVisibleIndex, resolveAssetImage]);

  // Also resolve top 6 reference thumbnails when GenerateDesignOverlay is opened
  useEffect(() => {
    if (!generateOpen) return;
    for (const item of assets.slice(0, 6)) {
      if (!resolvedUrlsRef.current[item.blake3Hex]) {
        void resolveAssetImage(item.blake3Hex);
      }
    }
  }, [generateOpen, assets, resolveAssetImage]);

  const isTaskTerminal = task.status === 'completed' || task.status === 'cancelled';
  const onlineActionDisabledReason = isTaskTerminal
    ? '当前任务已处于终态，不可生成或上传设计稿'
    : isOffline
      ? '宿主机离线，恢复在线后可生成或上传设计稿'
      : undefined;

  const triggerFilePicker = useCallback(() => {
    if (onlineActionDisabledReason || uploadStage !== 'idle') return;
    fileInputRef.current?.click();
  }, [onlineActionDisabledReason, uploadStage]);

  const handleCancelUpload = useCallback(() => {
    uploadAbortRef.current?.abort();
    uploadAbortRef.current = null;
    registerSeqRef.current += 1;
    clearRegisterTimers();
    setUploadStage('idle');
    setUploadPct(0);
  }, [clearRegisterTimers]);

  const handleFilesSelected = useCallback(
    async (files: File[]) => {
      const file = files[0];
      if (!file) return;
      setPanelError(null);
      setPanelErrorAction(null);
      const check = validateDesignUploadFile(file);
      if (!check.ok) {
        setPanelErrorAction('upload');
        setPanelError({
          code: check.code,
          hostId: hostAlias,
          harness: null,
          summary: check.summary,
          recovery: { kind: 'reselect_asset', label: '重新选择图片' },
        });
        return;
      }

      const ac = new AbortController();
      uploadAbortRef.current = ac;
      const seq = ++registerSeqRef.current;
      setUploadStage('uploading');
      setUploadPct(0);

      try {
        const uploaded = await bridge.uploadAsset(
          hostId,
          task.taskId,
          file,
          check.mime,
          (pct) => {
            if (registerSeqRef.current === seq) {
              setUploadPct(pct);
            }
          },
          ac.signal,
        );
        if (registerSeqRef.current !== seq) return;

        // S-27 §三 Row 5: 0-150ms silent lock -> 150ms-5s inline notice -> >5s cancel & restore
        setUploadStage('register_silent');
        clearRegisterTimers();
        if (typeof window !== 'undefined') {
          registerInlineTimerRef.current = window.setTimeout(() => {
            if (registerSeqRef.current === seq) {
              setUploadStage('registering');
            }
          }, 150);
          registerSlowTimerRef.current = window.setTimeout(() => {
            if (registerSeqRef.current === seq) {
              setUploadStage('register_slow');
            }
          }, 5_000);
        }

        const cleanTitle = file.name.replace(/\.[^.]+$/, '').trim() || '本地参考设计稿';
        await onRegisterMockup(uploaded.blake3Hex, cleanTitle);
        if (registerSeqRef.current !== seq) return;
        clearRegisterTimers();
        setUploadStage('idle');
        setUploadPct(0);
        setPanelError(null);
        void resolveAssetImage(uploaded.blake3Hex, true);
      } catch (err) {
        if (registerSeqRef.current !== seq) return;
        clearRegisterTimers();
        setUploadStage('idle');
        setUploadPct(0);
        if (err instanceof DOMException && err.name === 'AbortError') {
          return;
        }
        setPanelErrorAction('upload');
        setPanelError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '上传或登记参考设计稿失败，请重试',
                recovery: { kind: 'retry_operation', label: '重新选择图片' },
              },
        );
      } finally {
        if (uploadAbortRef.current === ac) {
          uploadAbortRef.current = null;
        }
      }
    },
    [
      bridge,
      clearRegisterTimers,
      hostAlias,
      hostId,
      onRegisterMockup,
      resolveAssetImage,
      task.taskId,
    ],
  );

  const handleCancelCardAdopt = useCallback(() => {
    cardAdoptSeqRef.current += 1;
    clearCardAdoptTimers();
    setCardAdoptState({ blake3Hex: null, initialState: null, phase: 'idle' });
  }, [clearCardAdoptTimers]);

  const handleQuickAdopt = useCallback(
    async (blake3Hex: string, forceOfflineMailbox?: boolean) => {
      const seq = ++cardAdoptSeqRef.current;
      clearCardAdoptTimers();
      setPanelError(null);
      setPanelErrorAction(null);
      const startState =
        designMockups.find((a) => a.blake3Hex === blake3Hex)?.state ?? null;
      setCardAdoptState({ blake3Hex, initialState: startState, phase: 'silent' });
      if (typeof window !== 'undefined') {
        cardAdoptInlineTimerRef.current = window.setTimeout(() => {
          if (cardAdoptSeqRef.current === seq) {
            setCardAdoptState({ blake3Hex, initialState: startState, phase: 'inline' });
          }
        }, 150);
        cardAdoptSlowTimerRef.current = window.setTimeout(() => {
          if (cardAdoptSeqRef.current === seq) {
            setCardAdoptState({ blake3Hex, initialState: startState, phase: 'slow' });
          }
        }, 5_000);
      }
      try {
        await onAdoptAsset(blake3Hex, true, {
          preferOfflineMailbox: forceOfflineMailbox ?? isOffline,
        });
        if (cardAdoptSeqRef.current !== seq) return;
        clearCardAdoptTimers();
        setCardAdoptState({ blake3Hex: null, initialState: null, phase: 'idle' });
      } catch (err) {
        if (cardAdoptSeqRef.current !== seq) return;
        clearCardAdoptTimers();
        setCardAdoptState({ blake3Hex: null, initialState: null, phase: 'idle' });
        setPanelErrorAction({ kind: 'adopt', blake3Hex });
        setPanelError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '采用设计稿失败，请重试操作',
                recovery: { kind: 'retry_operation', label: '重试操作' },
              },
        );
      }
    },
    [clearCardAdoptTimers, designMockups, hostAlias, isOffline, onAdoptAsset],
  );

  // CS-07: Clear card quick-adopt spinner/timers immediately if another device converges state first
  // (guarding `initialState !== 'rejected'` so re-adopting a rejected card is NEVER prematurely aborted).
  useEffect(() => {
    const pendingHash = cardAdoptState.blake3Hex;
    if (!pendingHash) return;
    const match = designMockups.find((a) => a.blake3Hex === pendingHash);
    if (
      !match ||
      match.state === 'adopted' ||
      (match.state === 'rejected' && cardAdoptState.initialState !== 'rejected')
    ) {
      cardAdoptSeqRef.current += 1;
      clearCardAdoptTimers();
      setCardAdoptState({ blake3Hex: null, initialState: null, phase: 'idle' });
      setPanelError(null);
      setPanelErrorAction(null);
    }
  }, [
    cardAdoptState.blake3Hex,
    cardAdoptState.initialState,
    designMockups,
    clearCardAdoptTimers,
  ]);

  const previewAsset = useMemo(
    () =>
      previewBlake3
        ? designMockups.find((a) => a.blake3Hex === previewBlake3) ?? null
        : null,
    [designMockups, previewBlake3],
  );

  const offlineQueueByHash = useMemo(() => {
    const map = new Map<string, OfflineQueueItem>();
    for (const item of offlineQueue) {
      if (item.taskId !== task.taskId) continue;
      for (const a of designMockups) {
        if (
          item.summaryLabel.includes(shortBlake3(a.blake3Hex)) ||
          item.summaryLabel.includes(a.blake3Hex.slice(0, 8)) ||
          item.summaryLabel.includes(a.blake3Hex)
        ) {
          map.set(a.blake3Hex, item);
        }
      }
    }
    return map;
  }, [offlineQueue, task.taskId, designMockups]);

  const counts = useMemo(() => {
    let adopted = 0;
    let pending = 0;
    for (const a of designMockups) {
      if (a.state === 'adopted') adopted += 1;
      else if (a.state === 'pending') pending += 1;
    }
    return { total: designMockups.length, adopted, pending };
  }, [designMockups]);

  const renderDesignCard = useCallback(
    (asset: TaskAssetSummary, idx: number) => {
      const stateMeta = formatAssetStateMeta(asset.state);
      const sourceBadge = formatAssetSourceBadge(asset);
      const dims = safeImageDimensions(asset);
      const imgUrl = resolvedUrls[asset.blake3Hex];
      const queuedItem = offlineQueueByHash.get(asset.blake3Hex) ?? null;
      const adoptDisabledReason = isTaskTerminal
        ? '当前任务已处于终态'
        : asset.state === 'adopted'
          ? '该设计稿已采用'
          : queuedItem
            ? '采用裁决已在离线信箱排队'
            : undefined;

      return (
        <article
          key={asset.blake3Hex}
          className={`cc-design-card cc-design-card--${asset.state}`}
          data-testid={`design-gallery-card-${shortBlake3(asset.blake3Hex)}`}
          data-blake3={asset.blake3Hex}
          data-state={asset.state}
        >
          <div
            className="cc-design-card-media"
            style={{ aspectRatio: `${dims.width} / ${dims.height}` }}
          >
            {imgUrl ? (
              <img
                src={imgUrl}
                alt={asset.prompt || `设计稿 ${shortBlake3(asset.blake3Hex)}`}
                width={dims.width}
                height={dims.height}
                loading={idx < 4 ? 'eager' : 'lazy'}
                className="cc-design-card-img"
                data-testid={`design-gallery-img-${shortBlake3(asset.blake3Hex)}`}
              />
            ) : (
              <div className="cc-design-card-img-placeholder">正在加载设计稿预览…</div>
            )}
          </div>

          <div className="cc-design-card-meta">
            <div className="cc-design-card-head">
              <div className="cc-design-card-badges">
                <Badge tone={stateMeta.tone} dot>
                  {stateMeta.label}
                </Badge>
                <Badge tone="neutral">
                  <span translate={sourceBadge.isCodeToken ? 'no' : undefined}>
                    {sourceBadge.label}
                  </span>
                </Badge>
              </div>
              <span className="cc-design-dims">
                {formatDimensionsText(asset.width, asset.height)}
              </span>
            </div>

            <div className="cc-design-card-path-row">
              <span className="cc-design-card-path" translate="no">
                <MiddleTruncate text={asset.relPath} />
              </span>
              <span className="cc-design-hash-pill" translate="no">
                {shortBlake3(asset.blake3Hex)}
              </span>
            </div>

            {asset.prompt ? <p className="cc-design-card-prompt">{asset.prompt}</p> : null}
          </div>

          <div className="cc-design-card-actions">
            <Button
              variant="secondary"
              size="sm"
              className="cc-design-secondary-cta"
              onClick={() => {
                setPreviewBlake3(asset.blake3Hex);
                void resolveAssetImage(asset.blake3Hex);
              }}
              data-testid={`design-card-preview-btn-${shortBlake3(asset.blake3Hex)}`}
            >
              高清查看
            </Button>
            <div className="cc-design-primary-slot">
              <Button
                variant="primary"
                size="sm"
                className="cc-design-primary-cta"
                loading={
                  cardAdoptState.blake3Hex === asset.blake3Hex &&
                  cardAdoptState.phase !== 'idle'
                }
                loadingDelayMs={150}
                loadingLabel="采用中…"
                disabled={
                  Boolean(adoptDisabledReason) ||
                  (cardAdoptState.blake3Hex === asset.blake3Hex &&
                    cardAdoptState.phase !== 'idle')
                }
                disabledReason={adoptDisabledReason}
                onClick={() => {
                  void handleQuickAdopt(asset.blake3Hex);
                }}
                data-testid={`design-card-adopt-btn-${shortBlake3(asset.blake3Hex)}`}
              >
                {asset.state === 'adopted' ? '已采用' : '采用此设计稿'}
              </Button>
            </div>
          </div>
        </article>
      );
    },
    [
      cardAdoptState.blake3Hex,
      cardAdoptState.phase,
      handleQuickAdopt,
      isTaskTerminal,
      offlineQueueByHash,
      resolveAssetImage,
      resolvedUrls,
    ],
  );

  const activeError = panelError ?? loadError;
  const isCodexFallbackError = isCodexUnavailableError(activeError);

  return (
    <section
      className="cc-design-panel"
      aria-label="视觉设计稿画廊"
      data-testid="design-gallery-panel"
    >
      <HiddenFileInput
        inputRef={fileInputRef}
        accept="image/png,image/jpeg,image/webp"
        onSelectFiles={(files) => {
          void handleFilesSelected(files);
        }}
        data-testid="design-upload-file-input"
      />

      <header className="cc-design-panel-head">
        <div className="cc-design-panel-title-group">
          <h3 className="cc-design-panel-title">视觉设计稿</h3>
          <p className="cc-design-panel-sub">
            复用宿主机 Codex 订阅零 Key 生成，采用后自动以 ACP 原图直传下游实施者
          </p>
        </div>
        <div className="cc-design-panel-actions">
          <Button
            variant="primary"
            size="sm"
            disabled={Boolean(onlineActionDisabledReason)}
            disabledReason={onlineActionDisabledReason}
            onClick={() => setGenerateOpen(true)}
            data-testid="design-open-generate-btn"
          >
            生成设计稿
          </Button>
          <Button
            variant="secondary"
            size="sm"
            className="cc-tabular"
            disabled={Boolean(onlineActionDisabledReason) || uploadStage !== 'idle'}
            loading={uploadStage !== 'idle'}
            loadingDelayMs={150}
            loadingLabel={`上传中（${uploadPct}%）…`}
            onClick={triggerFilePicker}
            data-testid="design-upload-reference-btn"
          >
            上传参考设计稿
          </Button>
        </div>
      </header>

      {uploadStage === 'uploading' ||
      uploadStage === 'registering' ||
      uploadStage === 'register_slow' ? (
        <div
          className="cc-design-stage-row"
          role="status"
          aria-live="polite"
          data-testid="design-upload-progress-row"
        >
          <span className="cc-design-stage-copy">
            <span className="cc-design-stage-dot" aria-hidden="true" />
            <span>
              {uploadStage === 'uploading'
                ? `正在分片加密上传参考设计稿（${uploadPct}%）…`
                : '正在登记本地参考设计稿…'}
            </span>
          </span>
          {uploadStage === 'uploading' || uploadStage === 'register_slow' ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={handleCancelUpload}
              data-testid="design-upload-cancel-btn"
            >
              取消并恢复
            </Button>
          ) : null}
        </div>
      ) : null}

      {cardAdoptState.blake3Hex &&
      (cardAdoptState.phase === 'inline' || cardAdoptState.phase === 'slow') ? (
        <div
          className="cc-design-stage-row"
          role="status"
          aria-live="polite"
          data-testid="design-card-adopt-stage-row"
        >
          <span className="cc-design-stage-copy">
            <span className="cc-design-stage-dot" aria-hidden="true" />
            <span>正在标记设计稿为已采用并同步至下游实施上下文…</span>
          </span>
          {cardAdoptState.phase === 'slow' ? (
            <div className="cc-design-stage-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  if (cardAdoptState.blake3Hex) {
                    void handleQuickAdopt(cardAdoptState.blake3Hex, true);
                  }
                }}
                data-testid="design-card-adopt-slow-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelCardAdopt}
                data-testid="design-card-adopt-slow-cancel-btn"
              >
                取消并恢复
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}

      {activeError ? (
        <ErrorBanner
          stacked
          summary={
            isCodexFallbackError ? CODEX_UNAVAILABLE_FALLBACK_COPY : activeError.summary
          }
          hostLabel={activeError.hostId ?? hostAlias}
          harness={activeError.harness ?? undefined}
          recoveryLabel={
            isCodexFallbackError
              ? '上传参考设计稿'
              : activeError.code === 'UNSUPPORTED_ASSET_MIME' ||
                  activeError.code === 'ASSET_TOO_LARGE'
                ? '重新选择图片'
                : activeError.recovery.label || '重试加载'
          }
          onRecover={() => {
            const action = panelErrorAction;
            setPanelError(null);
            setPanelErrorAction(null);
            if (
              isCodexFallbackError ||
              action === 'upload' ||
              activeError.code === 'UNSUPPORTED_ASSET_MIME' ||
              activeError.code === 'ASSET_TOO_LARGE'
            ) {
              triggerFilePicker();
            } else if (action && typeof action === 'object' && action.kind === 'adopt') {
              void handleQuickAdopt(action.blake3Hex);
            } else {
              onRetryLoad();
            }
          }}
          secondaryLabel={
            isCodexFallbackError && onOpenHostDoctor ? '打开环境体检' : undefined
          }
          onSecondary={isCodexFallbackError ? onOpenHostDoctor : undefined}
          data-testid="design-panel-error-banner"
        />
      ) : null}

      {counts.total > 0 ? (
        <div className="cc-design-summary-strip" data-testid="design-gallery-summary">
          <span>{`共 ${counts.total} 张设计稿`}</span>
          <span aria-hidden="true">·</span>
          <Badge tone="success" numeric>
            {`已采用 ${counts.adopted}`}
          </Badge>
          {counts.pending > 0 ? (
            <Badge tone="warning" numeric>
              {`待审阅 ${counts.pending}`}
            </Badge>
          ) : null}
        </div>
      ) : null}

      {loading && designMockups.length === 0 ? (
        <Skeleton rows={2} rowHeight={160} label="正在加载任务设计稿列表…" />
      ) : designMockups.length === 0 ? (
        <div data-testid="design-gallery-empty">
          {onlineActionDisabledReason ? (
            <EmptyState
              title="暂无视觉设计稿"
              description="当前任务暂无视觉设计稿，可通过宿主机 Codex 订阅零 Key 生成或直接上传参考图"
            />
          ) : (
            <EmptyState
              title="暂无视觉设计稿"
              description="当前任务暂无视觉设计稿，可通过宿主机 Codex 订阅零 Key 生成或直接上传参考图"
              actionLabel="生成设计稿"
              onAction={() => setGenerateOpen(true)}
            />
          )}
          <div className="cc-design-empty-actions">
            <Button
              variant="secondary"
              size="sm"
              disabled={Boolean(onlineActionDisabledReason) || uploadStage !== 'idle'}
              onClick={triggerFilePicker}
              data-testid="design-empty-upload-btn"
            >
              上传参考设计稿
            </Button>
          </div>
        </div>
      ) : designMockups.length > DESIGN_VIRTUAL_THRESHOLD ? (
        <div className="cc-design-virtual-wrap" data-testid="design-gallery-virtual-list">
          <VirtualList
            items={designMockups}
            estimateItemHeight={270}
            height={520}
            dynamicRowHeight
            onViewportRangeChange={setVirtualRange}
            getItemKey={(item) => item.blake3Hex}
            renderItem={(item, idx) => (
              <div className="cc-design-virtual-row">{renderDesignCard(item, idx)}</div>
            )}
          />
        </div>
      ) : (
        <div className="cc-design-grid" data-testid="design-gallery-grid">
          {designMockups.map((item, idx) => renderDesignCard(item, idx))}
        </div>
      )}

      <GenerateDesignOverlay
        open={generateOpen}
        onClose={() => setGenerateOpen(false)}
        hostId={hostId}
        hostAlias={hostAlias}
        taskId={task.taskId}
        isOffline={isOffline}
        isTaskTerminal={isTaskTerminal}
        existingAssets={assets}
        resolvedUrls={resolvedUrls}
        onGenerate={onGenerateDesign}
        onSwitchToUploadReference={triggerFilePicker}
        onOpenHostDoctor={onOpenHostDoctor}
      />

      <DesignPreviewOverlay
        open={Boolean(previewAsset)}
        onClose={() => {
          setPreviewBlake3(null);
          onClearExternalPreview?.();
        }}
        hostAlias={hostAlias}
        asset={previewAsset}
        resolvedUrl={previewAsset ? resolvedUrls[previewAsset.blake3Hex] ?? null : null}
        urlLoading={previewAsset ? Boolean(urlLoadingByHash[previewAsset.blake3Hex]) : false}
        urlError={previewAsset ? urlErrorByHash[previewAsset.blake3Hex] ?? null : null}
        onRetryResolveUrl={() => {
          if (previewAsset) {
            void resolveAssetImage(previewAsset.blake3Hex, true);
          }
        }}
        isTaskTerminal={isTaskTerminal}
        isOffline={isOffline}
        offlineQueueItem={
          previewAsset ? offlineQueueByHash.get(previewAsset.blake3Hex) ?? null : null
        }
        onAdoptDecision={onAdoptAsset}
        onRevokeOfflineCmd={onRevokeOfflineCmd}
      />
    </section>
  );
}
