import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  V1ImportCandidateStatus,
  V1ProjectImportCandidate,
  V1ProjectImportPreview,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  Skeleton,
  TextField,
  VirtualList,
} from '../../design-system';
import {
  DEFAULT_V1_MANIFEST_PATH,
  validateV1ManifestPath,
} from './cutoverMarkdown';
import './Cutover.css';

const PREFLIGHT_DEBOUNCE_MS = 200;
const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;
const VIRTUALIZE_THRESHOLD = 50;

type AsyncPhase = 'idle' | 'silent' | 'inline' | 'stalled';

interface V1ImportHostDraft {
  manifestPath: string;
  selectedRepoPaths: string[];
}

export interface V1ProjectImportOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  onPreviewManifest: (manifestPath: string) => Promise<V1ProjectImportPreview>;
  onImportProjects: (
    manifestPath: string,
    selectedRepoPaths: string[],
  ) => Promise<{ importedCount: number; skippedCount: number }>;
  onOpenUpgradeGuide?: () => void;
}

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function statusBadgeMeta(status: V1ImportCandidateStatus): {
  tone: 'success' | 'neutral' | 'warning';
  label: string;
} {
  if (status === 'importable') {
    return { tone: 'success', label: '可安全导入' };
  }
  if (status === 'already_registered') {
    return { tone: 'neutral', label: '已注册 · 幂等跳过' };
  }
  return { tone: 'warning', label: '路径不存在或非 Git 仓 · 默认排除' };
}

export function V1ProjectImportOverlay({
  open,
  onClose,
  host,
  snapshot,
  onPreviewManifest,
  onImportProjects,
  onOpenUpgradeGuide,
}: V1ProjectImportOverlayProps) {
  const hostId = host?.hostId ?? null;
  const hostIdRef = useRef<string | null>(hostId);
  hostIdRef.current = hostId;
  const lastHostIdRef = useRef<string | null>(hostId);

  const draftsByHostRef = useRef<Record<string, V1ImportHostDraft>>({});

  const [manifestPath, setManifestPath] = useState<string>('');
  const [debouncedPath, setDebouncedPath] = useState<string>('');
  const [previewedRawPath, setPreviewedRawPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<V1ProjectImportPreview | null>(null);
  const [selectedRepoPaths, setSelectedRepoPaths] = useState<string[]>([]);

  const [previewPhase, setPreviewPhase] = useState<AsyncPhase>('idle');
  const [importPhase, setImportPhase] = useState<AsyncPhase>('idle');
  const [error, setError] = useState<AppError | null>(null);
  const [importResult, setImportResult] = useState<{
    importedCount: number;
    skippedCount: number;
  } | null>(null);

  const previewSeqRef = useRef(0);
  const importSeqRef = useRef(0);
  const timersRef = useRef<number[]>([]);
  const pathInputRef = useRef<HTMLInputElement | null>(null);
  const requestDismissRef = useRef<(() => void) | null>(null);

  const clearTimers = useCallback(() => {
    for (const id of timersRef.current) {
      window.clearTimeout(id);
    }
    timersRef.current = [];
  }, []);

  useEffect(() => {
    return () => {
      previewSeqRef.current += 1;
      importSeqRef.current += 1;
      clearTimers();
    };
  }, [clearTimers]);

  const persistDraft = useCallback(
    (targetHostId: string | null, nextPath: string, nextSelected: string[]) => {
      if (!targetHostId) return;
      if (nextPath.trim().length > 0 || nextSelected.length > 0) {
        draftsByHostRef.current[targetHostId] = {
          manifestPath: nextPath,
          selectedRepoPaths: nextSelected,
        };
      } else {
        delete draftsByHostRef.current[targetHostId];
      }
    },
    [],
  );

  // Per-hostId draft isolation (`CS-07` / `S-34` §4.1)
  useEffect(() => {
    if (lastHostIdRef.current === hostId) return;
    lastHostIdRef.current = hostId;
    previewSeqRef.current += 1;
    importSeqRef.current += 1;
    clearTimers();
    setPreviewPhase('idle');
    setImportPhase('idle');
    setError(null);
    setImportResult(null);
    setPreview(null);
    setPreviewedRawPath(null);
    const saved = hostId ? draftsByHostRef.current[hostId] : undefined;
    const restoredPath = saved?.manifestPath ?? '';
    setManifestPath(restoredPath);
    setDebouncedPath(restoredPath);
    setSelectedRepoPaths(saved?.selectedRepoPaths ?? []);
  }, [hostId, clearTimers]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedPath(manifestPath);
    }, PREFLIGHT_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [manifestPath]);

  const isIncompatibleMajor = snapshot?.phase === 'incompatible_major';
  const isOffline =
    !isIncompatibleMajor &&
    (snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline');

  const livePathError = useMemo(() => validateV1ManifestPath(manifestPath), [manifestPath]);
  const debouncedPathError = useMemo(
    () => validateV1ManifestPath(debouncedPath),
    [debouncedPath],
  );

  const handleChangePath = useCallback(
    (next: string) => {
      setManifestPath(next);
      setError(null);
      setImportResult(null);
      if (previewedRawPath !== null && next.trim() !== previewedRawPath) {
        setPreview(null);
        setPreviewedRawPath(null);
        setSelectedRepoPaths([]);
        persistDraft(hostIdRef.current, next, []);
        return;
      }
      persistDraft(hostIdRef.current, next, selectedRepoPaths);
    },
    [persistDraft, previewedRawPath, selectedRepoPaths],
  );

  const handleQuickFillDefault = useCallback(() => {
    setManifestPath(DEFAULT_V1_MANIFEST_PATH);
    setDebouncedPath(DEFAULT_V1_MANIFEST_PATH);
    setError(null);
    setImportResult(null);
    if (previewedRawPath !== null && DEFAULT_V1_MANIFEST_PATH !== previewedRawPath) {
      setPreview(null);
      setPreviewedRawPath(null);
      setSelectedRepoPaths([]);
      persistDraft(hostIdRef.current, DEFAULT_V1_MANIFEST_PATH, []);
      return;
    }
    persistDraft(hostIdRef.current, DEFAULT_V1_MANIFEST_PATH, selectedRepoPaths);
  }, [persistDraft, previewedRawPath, selectedRepoPaths]);

  const isBusy = previewPhase !== 'idle' || importPhase !== 'idle';

  const handlePreview = useCallback(
    async (force = false) => {
      if (isOffline || isIncompatibleMajor) return;
      if (!force && isBusy) return;
      const trimmed = manifestPath.trim();
      const validationErr = validateV1ManifestPath(trimmed);
      if (!trimmed || validationErr) {
        setDebouncedPath(manifestPath);
        pathInputRef.current?.focus();
        return;
      }

      const seq = ++previewSeqRef.current;
      clearTimers();
      setError(null);
      setImportResult(null);
      setPreviewPhase('silent');

      const tInline = window.setTimeout(() => {
        if (previewSeqRef.current === seq) setPreviewPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const tStalled = window.setTimeout(() => {
        if (previewSeqRef.current === seq) setPreviewPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);
      timersRef.current.push(tInline, tStalled);

      try {
        const result = await onPreviewManifest(trimmed);
        if (previewSeqRef.current !== seq) return;
        clearTimers();
        setPreviewPhase('idle');
        setPreview(result);
        setPreviewedRawPath(trimmed);
        const autoSelected = result.candidates
          .filter((c) => c.status === 'importable')
          .map((c) => c.repoPath);
        setSelectedRepoPaths(autoSelected);
        persistDraft(hostIdRef.current, trimmed, autoSelected);
      } catch (err) {
        if (previewSeqRef.current !== seq) return;
        clearTimers();
        setPreviewPhase('idle');
        setPreview(null);
        setPreviewedRawPath(null);
        setSelectedRepoPaths([]);
        if (isStructuredAppError(err)) {
          setError(err);
        } else {
          setError({
            code: 'V1_MANIFEST_NOT_FOUND',
            hostId: host?.alias ?? host?.hostId ?? null,
            harness: null,
            summary: '未找到指定的只读 v1 清单文件，请核对路径后重试',
            recovery: { kind: 'edit_manifest_path', label: '修改路径' },
          });
        }
      }
    },
    [
      isOffline,
      isIncompatibleMajor,
      isBusy,
      manifestPath,
      clearTimers,
      onPreviewManifest,
      persistDraft,
      host,
    ],
  );

  const handleCancelPreviewWait = useCallback(() => {
    previewSeqRef.current += 1;
    clearTimers();
    setPreviewPhase('idle');
  }, [clearTimers]);

  const selectedSet = useMemo(() => new Set(selectedRepoPaths), [selectedRepoPaths]);

  const toggleCandidate = useCallback(
    (repoPath: string) => {
      setImportResult(null);
      setError(null);
      setSelectedRepoPaths((prev) => {
        const next = prev.includes(repoPath)
          ? prev.filter((p) => p !== repoPath)
          : [...prev, repoPath];
        persistDraft(hostIdRef.current, manifestPath, next);
        return next;
      });
    },
    [manifestPath, persistDraft],
  );

  const summaryCounts = useMemo(() => {
    const list = preview?.candidates ?? [];
    let importable = 0;
    let already = 0;
    let missing = 0;
    for (const c of list) {
      if (c.status === 'importable') importable += 1;
      else if (c.status === 'already_registered') already += 1;
      else missing += 1;
    }
    return { total: list.length, importable, already, missing };
  }, [preview]);

  const selectedImportablePaths = useMemo(() => {
    if (!preview) return [];
    return preview.candidates
      .filter((c) => c.status === 'importable' && selectedSet.has(c.repoPath))
      .map((c) => c.repoPath);
  }, [preview, selectedSet]);

  const handleExecuteImport = useCallback(
    async (force = false) => {
      if (isOffline || isIncompatibleMajor) return;
      if (!force && isBusy) return;
      if (
        !preview ||
        previewedRawPath === null ||
        manifestPath.trim() !== previewedRawPath ||
        selectedImportablePaths.length === 0
      ) {
        return;
      }

      const seq = ++importSeqRef.current;
      clearTimers();
      setError(null);
      setImportResult(null);
      setImportPhase('silent');

      const tInline = window.setTimeout(() => {
        if (importSeqRef.current === seq) setImportPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const tStalled = window.setTimeout(() => {
        if (importSeqRef.current === seq) setImportPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);
      timersRef.current.push(tInline, tStalled);

      try {
        const res = await onImportProjects(manifestPath.trim(), selectedImportablePaths);
        if (importSeqRef.current !== seq) return;
        clearTimers();
        setImportPhase('idle');
        setImportResult(res);
        const importedSet = new Set(selectedImportablePaths);
        setPreview((prev) => {
          if (!prev) return prev;
          return {
            ...prev,
            candidates: prev.candidates.map((c) =>
              importedSet.has(c.repoPath)
                ? {
                    ...c,
                    status: 'already_registered',
                    note: '已在 ~/.cc-agent-rs/host.db 注册 · 幂等跳过',
                  }
                : c,
            ),
          };
        });
        setSelectedRepoPaths([]);
        if (hostIdRef.current) {
          delete draftsByHostRef.current[hostIdRef.current];
        }
      } catch (err) {
        if (importSeqRef.current !== seq) return;
        clearTimers();
        setImportPhase('idle');
        if (isStructuredAppError(err)) {
          setError(err);
        } else {
          setError({
            code: 'INTERNAL_ERROR',
            hostId: host?.alias ?? host?.hostId ?? null,
            harness: null,
            summary: '导入 v1 项目清单失败，请确认宿主机在线后重试',
            recovery: { kind: 'retry_v1_import', label: '重试导入' },
          });
        }
      }
    },
    [
      isOffline,
      isIncompatibleMajor,
      isBusy,
      preview,
      selectedImportablePaths,
      clearTimers,
      onImportProjects,
      manifestPath,
      host,
    ],
  );

  const handleCancelImportWait = useCallback(() => {
    importSeqRef.current += 1;
    clearTimers();
    setImportPhase('idle');
  }, [clearTimers]);

  const isDirty = useMemo(
    () =>
      importResult === null &&
      (manifestPath.trim().length > 0 || selectedImportablePaths.length > 0),
    [importResult, manifestPath, selectedImportablePaths.length],
  );

  const handleDiscardAndClose = useCallback(() => {
    previewSeqRef.current += 1;
    importSeqRef.current += 1;
    clearTimers();
    setPreviewPhase('idle');
    setImportPhase('idle');
    setError(null);
    setImportResult(null);
    setPreview(null);
    setPreviewedRawPath(null);
    setManifestPath('');
    setDebouncedPath('');
    setSelectedRepoPaths([]);
    if (hostIdRef.current) {
      delete draftsByHostRef.current[hostIdRef.current];
    }
    onClose();
  }, [clearTimers, onClose]);

  const handleKeepEditing = useCallback(() => {
    pathInputRef.current?.focus();
  }, []);

  const previewDisabledReason = isIncompatibleMajor
    ? '宿主机主版本不兼容，请先升级两端后再执行只读导入'
    : isOffline
      ? '宿主机离线，恢复在线后可执行只读导入与切流签署'
      : !manifestPath.trim()
        ? '请先输入旧版 v1 只读项目清单路径'
        : debouncedPathError || livePathError
          ? (debouncedPathError ?? livePathError ?? '清单路径格式无效')
          : undefined;

  const importDisabledReason = isIncompatibleMajor
    ? '宿主机主版本不兼容，请先升级两端后再执行只读导入'
    : isOffline
      ? '宿主机离线，恢复在线后可执行只读导入与切流签署'
      : !preview ||
          previewedRawPath === null ||
          manifestPath.trim() !== previewedRawPath ||
          selectedImportablePaths.length === 0
        ? '请至少勾选 1 个可安全导入的本地 Git 仓库'
        : undefined;

  const renderCandidateRow = useCallback(
    (candidate: V1ProjectImportCandidate, index: number) => {
      const isImportable = candidate.status === 'importable';
      const checked = isImportable && selectedSet.has(candidate.repoPath);
      const badge = statusBadgeMeta(candidate.status);
      return (
        <div
          key={`${candidate.repoPath}-${index}`}
          className={`cc-v1-candidate-row${isImportable ? '' : ' cc-v1-candidate-row--excluded'}`}
          data-testid={`v1-candidate-row-${index}`}
          data-candidate-status={candidate.status}
        >
          <Button
            variant={checked ? 'primary' : 'secondary'}
            size="sm"
            role="checkbox"
            aria-checked={checked}
            aria-label={
              isImportable
                ? `选择导入项目 ${candidate.name}`
                : `${candidate.name} 不可导入（${badge.label}）`
            }
            disabled={!isImportable || importPhase !== 'idle' || isOffline || isIncompatibleMajor}
            className="cc-v1-candidate-check"
            onClick={() => toggleCandidate(candidate.repoPath)}
            data-testid={`v1-candidate-checkbox-${index}`}
          >
            {checked ? '✓' : '○'}
          </Button>
          <div className="cc-v1-candidate-body">
            <div className="cc-v1-candidate-head">
              <div className="cc-v1-candidate-title-group">
                <span className="cc-v1-candidate-name" translate="no">
                  {candidate.name}
                </span>
                <Badge tone="neutral">
                  <span className="cc-v1-branch-trunc" translate="no">
                    <MiddleTruncate text={candidate.defaultBranch} />
                  </span>
                </Badge>
              </div>
              <div className="cc-v1-candidate-title-group">
                {candidate.strippedUnsafeCommands.length > 0 ? (
                  <Badge
                    tone="warning"
                    dot
                    data-testid={`v1-candidate-stripped-badge-${index}`}
                  >
                    含高危命令已自动剔除
                  </Badge>
                ) : null}
                <Badge tone={badge.tone} dot>
                  {badge.label}
                </Badge>
              </div>
            </div>
            <div className="cc-v1-candidate-path" translate="no">
              <MiddleTruncate text={candidate.repoPath} />
            </div>
            {candidate.safeCommands.length > 0 || candidate.strippedUnsafeCommands.length > 0 ? (
              <div className="cc-v1-candidate-meta">
                {candidate.safeCommands.map((cmd) => (
                  <span key={`safe-${cmd}`} className="cc-v1-cmd-pill" translate="no">
                    {cmd}
                  </span>
                ))}
                {candidate.strippedUnsafeCommands.map((cmd) => (
                  <span
                    key={`stripped-${cmd}`}
                    className="cc-v1-cmd-pill cc-v1-cmd-pill--stripped"
                    translate="no"
                    title="已由安全护栏自动剔除"
                  >
                    {cmd}
                  </span>
                ))}
              </div>
            ) : null}
            {candidate.note ? (
              <div className="cc-v1-candidate-note">{candidate.note}</div>
            ) : null}
          </div>
        </div>
      );
    },
    [selectedSet, importPhase, isOffline, isIncompatibleMajor, toggleCandidate],
  );

  return (
    <ResponsiveOverlay
      open={open}
      onClose={handleDiscardAndClose}
      title="只读导入 v1 项目清单"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="medium"
      isDirty={isDirty}
      dirtyConfirm={{
        message: '当前有未提交的 v1 清单路径或勾选状态，确定放弃吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      onKeepEditing={handleKeepEditing}
      requestDismissRef={requestDismissRef}
      data-testid="v1-import-overlay"
    >
      <div className="cc-v1-import-root">
        <div className="cc-v1-readonly-banner" role="note" data-testid="v1-readonly-guarantee">
          <div className="cc-v1-readonly-banner-main">
            <Badge tone="accent" dot>
              O_RDONLY
            </Badge>
            <span className="cc-v1-readonly-banner-text">
              严格只读：绝不修改 ~/.cc-agent/，所有导入均幂等写入 ~/.cc-agent-rs/host.db
            </span>
          </div>
          {preview?.readOnlyVerified ? (
            <Badge tone="success" dot data-testid="v1-readonly-verified-badge">
              只读哈希已核验
            </Badge>
          ) : null}
        </div>

        {isIncompatibleMajor ? (
          <div
            className="cc-v1-notice cc-v1-notice--warning"
            role="status"
            data-testid="v1-import-incompatible-banner"
          >
            <span>宿主机主版本不兼容，请先升级两端后再执行只读导入</span>
            {onOpenUpgradeGuide ? (
              <Button variant="secondary" size="sm" onClick={onOpenUpgradeGuide}>
                查看升级指引
              </Button>
            ) : null}
          </div>
        ) : null}

        {isOffline ? (
          <div
            className="cc-v1-notice cc-v1-notice--muted"
            role="status"
            data-testid="v1-import-offline-banner"
          >
            <span>宿主机离线，恢复在线后可执行只读导入与切流签署</span>
          </div>
        ) : null}

        {error ? (
          <ErrorBanner
            stacked
            summary={error.summary}
            hostLabel={error.hostId ?? host?.alias ?? undefined}
            recoveryLabel={error.recovery.label || '修改路径'}
            onRecover={() => {
              if (error.recovery.kind === 'retry_v1_import') {
                void handleExecuteImport(true);
              } else {
                setError(null);
                pathInputRef.current?.focus();
                pathInputRef.current?.select();
              }
            }}
            data-testid="v1-import-error-banner"
          />
        ) : null}

        {importResult ? (
          <div
            className="cc-v1-notice cc-v1-notice--success"
            role="status"
            data-testid="v1-import-success-banner"
          >
            <span>
              已成功导入 {importResult.importedCount} 个项目（~/.cc-agent/ 保持 100% 只读未改动）
              {importResult.skippedCount > 0
                ? ` · 已跳过 ${importResult.skippedCount} 个已有或不可用条目`
                : ''}
            </span>
          </div>
        ) : null}

        <div className="cc-v1-path-section">
          <div className="cc-v1-path-row">
            <div className="cc-v1-path-field" translate="no">
              <TextField
                label="旧版 v1 只读项目清单路径"
                value={manifestPath}
                onChange={handleChangePath}
                onSubmit={() => {
                  void handlePreview(false);
                }}
                placeholder={DEFAULT_V1_MANIFEST_PATH}
                error={debouncedPathError}
                monospace
                spellCheck={false}
                autoFocusDesktop
                disabled={isOffline || isIncompatibleMajor || importPhase !== 'idle'}
                inputRef={pathInputRef}
                data-testid="v1-manifest-path-input"
              />
            </div>
            <Button
              variant="secondary"
              size="md"
              className="cc-v1-mobile-btn"
              loading={previewPhase === 'silent' || previewPhase === 'inline'}
              loadingDelayMs={INLINE_PHASE_DELAY_MS}
              disabled={previewPhase !== 'idle' || importPhase !== 'idle' || Boolean(previewDisabledReason)}
              disabledReason={previewDisabledReason}
              onClick={() => {
                void handlePreview(false);
              }}
              data-testid="v1-manifest-preview-btn"
            >
              解析预览
            </Button>
          </div>
          <div className="cc-v1-path-quick-row">
            <Button
              variant="ghost"
              size="sm"
              className="cc-v1-mobile-btn"
              disabled={isOffline || isIncompatibleMajor || isBusy}
              onClick={handleQuickFillDefault}
              data-testid="v1-fill-default-path-btn"
            >
              回填默认路径 ~/.cc-agent/projects.json
            </Button>
          </div>
        </div>

        {previewPhase === 'inline' ? (
          <div
            className="cc-v1-notice"
            role="status"
            data-testid="v1-preview-inline-loading"
          >
            <span>正在只读解析 v1 项目清单并校验本地 Git 仓库…</span>
          </div>
        ) : null}

        {previewPhase === 'stalled' ? (
          <div
            className="cc-v1-notice cc-v1-notice--warning"
            role="status"
            data-testid="v1-preview-stalled-escape"
          >
            <span>清单解析耗时超过 5 秒，可取消等待并保留路径或立即重试</span>
            <div className="cc-v1-notice-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={handleCancelPreviewWait}
                data-testid="v1-preview-cancel-wait-btn"
              >
                取消并保留路径
              </Button>
              <Button
                variant="primary"
                size="sm"
                onClick={() => {
                  void handlePreview(true);
                }}
                data-testid="v1-preview-retry-stalled-btn"
              >
                重试解析
              </Button>
            </div>
          </div>
        ) : null}

        {importPhase === 'inline' ? (
          <div
            className="cc-v1-notice"
            role="status"
            data-testid="v1-import-inline-loading"
          >
            <span>正在幂等导入已选项目至 ~/.cc-agent-rs/…</span>
          </div>
        ) : null}

        {importPhase === 'stalled' ? (
          <div
            className="cc-v1-notice cc-v1-notice--warning"
            role="status"
            data-testid="v1-import-stalled-escape"
          >
            <span>导入写入耗时超过 5 秒，可取消等待并保留勾选状态或重试</span>
            <div className="cc-v1-notice-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={handleCancelImportWait}
                data-testid="v1-import-cancel-wait-btn"
              >
                取消等待
              </Button>
              <Button
                variant="primary"
                size="sm"
                onClick={() => {
                  void handleExecuteImport(true);
                }}
                data-testid="v1-import-retry-stalled-btn"
              >
                重试导入
              </Button>
            </div>
          </div>
        ) : null}

        {previewPhase === 'inline' || previewPhase === 'stalled' ? (
          <div className="cc-v1-skeleton-stack">
            <Skeleton
              rows={3}
              rowHeight={56}
              label="正在只读解析 v1 项目清单…"
              data-testid="v1-preview-skeleton"
            />
          </div>
        ) : !preview || preview.candidates.length === 0 ? (
          <EmptyState
            title="等待解析只读项目清单"
            description="输入旧版 v1 只读项目清单路径（如 ~/.cc-agent/projects.json），预览后安全导入至 ~/.cc-agent-rs/"
            data-testid="v1-import-empty-state"
          />
        ) : (
          <>
            <div className="cc-v1-summary-bar" data-testid="v1-preview-summary">
              <span className="cc-v1-summary-text">
                发现 {summaryCounts.total} 个 v1 项目：{summaryCounts.importable} 个可安全导入，
                {summaryCounts.already} 个已注册（自动跳过），{summaryCounts.missing}{' '}
                个路径缺失（已排除）
              </span>
              <Badge tone="accent" numeric>
                已选 {selectedImportablePaths.length}
              </Badge>
            </div>

            {preview.candidates.length > VIRTUALIZE_THRESHOLD ? (
              <div
                className="cc-v1-candidate-vlist-wrap"
                data-testid="v1-candidates-virtual-list"
              >
                <VirtualList
                  items={preview.candidates}
                  estimateItemHeight={108}
                  height={304}
                  getItemKey={(c, idx) => `${c.repoPath}-${idx}`}
                  renderItem={(item, idx) => renderCandidateRow(item, idx)}
                />
              </div>
            ) : (
              <div className="cc-v1-candidate-list" data-testid="v1-candidates-list">
                {preview.candidates.map((item, idx) => renderCandidateRow(item, idx))}
              </div>
            )}
          </>
        )}

        <div className="cc-v1-footer">
          <div className="cc-v1-footer-actions">
            <Button
              variant="secondary"
              size="md"
              className="cc-v1-mobile-btn"
              onClick={() => {
                if (requestDismissRef.current) {
                  requestDismissRef.current();
                } else {
                  handleDiscardAndClose();
                }
              }}
              data-testid="v1-import-close-btn"
            >
              关闭
            </Button>
          </div>
          <div className="cc-v1-footer-actions">
            <Button
              variant="primary"
              size="md"
              className="cc-v1-primary-cta"
              loading={importPhase === 'silent' || importPhase === 'inline'}
              loadingDelayMs={INLINE_PHASE_DELAY_MS}
              disabled={
                importPhase !== 'idle' ||
                previewPhase !== 'idle' ||
                Boolean(importDisabledReason)
              }
              disabledReason={importDisabledReason}
              onClick={() => {
                void handleExecuteImport(false);
              }}
              data-testid="v1-import-confirm-btn"
            >
              导入已选 {selectedImportablePaths.length} 个项目
            </Button>
          </div>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
