import { memo, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  ChangedFileSummary,
  DiffCommentItem,
  DiffSide,
  DiffViewport,
  HostConnectionSnapshot,
  HostSummary,
  TaskDetail,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  Skeleton,
  VirtualList,
  useTheme,
  type VirtualListViewportRange,
} from '../../design-system';
import { DiffCodeRow } from './DiffCodeRow';
import {
  classifyUnifiedLineKind,
  computeDiffSummaryStats,
  formatExternalIdeButtonLabel,
  formatRevealButtonLabel,
  isLocalHostForIde,
  parseViewportSyntaxSpans,
  readPinnedDiffComments,
  writePinnedDiffComments,
  type DiffViewportRowModel,
} from './diffStorage';
import { InlineCommentEditor } from './InlineCommentEditor';
import './DiffInspector.css';

const STAGE1_WINDOW_LINES = 80;
const STAGE2_CHUNK_LINES = 160;
const LOADING_SKELETON_DELAY_MS = 150;
const SUBMIT_PHASE_DELAY_MS = 150;
const SUBMIT_SLOW_DELAY_MS = 5_000;

const EMPTY_ROW_SPANS: DiffViewportRowModel['spans'] = [];
const EMPTY_ROW_COMMENTS: readonly DiffCommentItem[] = [];
const unloadedRowPool: DiffViewportRowModel[] = [];

function getUnloadedDiffRow(index: number): DiffViewportRowModel {
  let row = unloadedRowPool[index];
  if (!row) {
    row = {
      index,
      rawLine: '',
      kind: 'ctx',
      oldLineNo: null,
      newLineNo: null,
      spans: EMPTY_ROW_SPANS,
      loaded: false,
    };
    unloadedRowPool[index] = row;
  }
  return row;
}

export interface DiffInspectorPanelProps {
  host: HostSummary;
  snapshot: HostConnectionSnapshot | null;
  task: TaskDetail;
  isMobile: boolean;
  /** Suppresses redundant `Diff 审阅` title when hosted inside right-pane inspector tab bar. */
  embeddedInTabs?: boolean;
  /** External jump target (e.g. clicking a `FileEditRow` in `EngineeringStreamView`). */
  focusedTarget?: { relPath: string; seq: number } | null;
  /** Live update counter incremented whenever `WorkspaceDiffUpdated` arrives for this task. */
  workspaceDiffRev?: number;
  /** Live comments updated externally via `DiffCommentsUpdated` event stream. */
  liveComments?: readonly DiffCommentItem[] | null;
  onOpenIdeSettings: () => void;
  onOpenDisposeTask?: () => void;
  disposeDisabledReason?: string;
  onReworkSubmitted?: () => void;
  onChangedFilesLoaded?: (files: ChangedFileSummary[]) => void;
  onCommentsCountChange?: (draftCount: number) => void;
  onEditorDirtyChange?: (dirty: boolean) => void;
}

const EMPTY_VIRTUAL_ROWS: DiffViewportRowModel[] = [];

interface CachedFileLines {
  blake3Hex: string;
  totalLines: number;
  isBinary: boolean;
  collapsedByDefault: boolean;
  rows: DiffViewportRowModel[];
  loadedRanges: Array<{ start: number; end: number }>;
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

function fileStatusTone(status: string): 'success' | 'danger' | 'warning' | 'neutral' {
  if (status === 'A') return 'success';
  if (status === 'D') return 'danger';
  if (status === 'M') return 'warning';
  return 'neutral';
}

function isRangeCovered(
  ranges: ReadonlyArray<{ start: number; end: number }>,
  start: number,
  end: number,
): boolean {
  for (const r of ranges) {
    if (r.start <= start && r.end >= end) return true;
  }
  return false;
}

function shouldKeepLocalDraftInMerge(
  comment: DiffCommentItem,
  mergedMap: ReadonlyMap<string, DiffCommentItem>,
  offline: boolean,
): boolean {
  if (mergedMap.has(comment.commentId)) return false;
  if (comment.status !== 'draft') return false;
  // Deduplicate offline-queued draft `cmt-offline-<cmdId>` once Host SSoT replays it as `cmt-<cmdId>`
  if (comment.commentId.startsWith('cmt-offline-')) {
    const syncedId = `cmt-${comment.commentId.slice('cmt-offline-'.length)}`;
    if (mergedMap.has(syncedId)) return false;
    return true;
  }
  return offline || comment.commentId.startsWith('cmt-local-');
}

function mergeCommentsByOrder(items: Iterable<DiffCommentItem>): DiffCommentItem[] {
  return Array.from(items).sort(
    (a, b) => a.createdAtMs - b.createdAtMs || a.commentId.localeCompare(b.commentId),
  );
}

function mergeViewportIntoCache(
  prev: CachedFileLines | undefined,
  blake3Hex: string,
  vp: DiffViewport,
): CachedFileLines {
  const sameVersion = prev && prev.blake3Hex === blake3Hex && prev.totalLines === vp.totalLines;
  let rows: DiffViewportRowModel[];
  if (sameVersion) {
    rows = prev.rows.slice();
  } else {
    rows = new Array<DiffViewportRowModel>(vp.totalLines);
    for (let j = 0; j < vp.totalLines; j += 1) {
      rows[j] = getUnloadedDiffRow(j);
    }
  }
  const loadedRanges = sameVersion ? [...prev.loadedRanges] : [];

  const parsedSpans = parseViewportSyntaxSpans(vp);
  for (let i = 0; i < vp.lines.length; i += 1) {
    const absIndex = vp.startLine + i;
    if (absIndex < 0 || absIndex >= vp.totalLines) continue;
    const rawLine = vp.lines[i] ?? '';
    const kind = classifyUnifiedLineKind(rawLine);
    rows[absIndex] = {
      index: absIndex,
      rawLine,
      kind,
      oldLineNo: vp.oldLineNumbers?.[i] ?? null,
      newLineNo: vp.newLineNumbers?.[i] ?? null,
      spans: parsedSpans[i] ?? [],
      loaded: true,
    };
  }
  loadedRanges.push({ start: vp.startLine, end: vp.startLine + vp.lines.length });

  return {
    blake3Hex,
    totalLines: vp.totalLines,
    isBinary: vp.isBinary,
    collapsedByDefault: vp.collapsedByDefault,
    rows,
    loadedRanges,
  };
}

/**
 * Right-pane Context Inspector (`380px` Desktop `<SplitPane />` / `< 1100px` right slide-out drawer /
 * iOS PWA `Diff 审阅` full-width pane) delivering Stage-1 `< 20 ms` 10k-line Diff, inline comments
 * with `pinned_vault` persistence, batch rework submission, and Desktop-only external IDE handoff
 * (`S-14` / `SR-08` / `UC-07` / `B-01`).
 */
function DiffInspectorPanelInner({
  host,
  snapshot,
  task,
  isMobile,
  embeddedInTabs = false,
  focusedTarget = null,
  workspaceDiffRev = 0,
  liveComments = null,
  onOpenIdeSettings,
  onOpenDisposeTask,
  disposeDisabledReason,
  onReworkSubmitted,
  onChangedFilesLoaded,
  onCommentsCountChange,
  onEditorDirtyChange,
}: DiffInspectorPanelProps) {
  const bridge = useClientBridge();
  const { externalIde, codeLigatures } = useTheme();
  const remoteIdeHintId = useId();

  const isOffline =
    snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline' || !host.online;
  const showDesktopIdeControls = !isMobile && bridge.mode !== 'mobile_pwa';
  const localIdeAllowed = isLocalHostForIde(host, snapshot);

  const [files, setFiles] = useState<ChangedFileSummary[]>([]);
  const [selectedRelPath, setSelectedRelPath] = useState<string | null>(null);
  const [expandedCollapsedFiles, setExpandedCollapsedFiles] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [fileCaches, setFileCaches] = useState<Record<string, CachedFileLines>>({});
  const [viewportFetching, setViewportFetching] = useState(false);
  const [showLoadingSkeleton, setShowLoadingSkeleton] = useState(false);
  const [viewportError, setViewportError] = useState<AppError | null>(null);
  const [revertedFileNotice, setRevertedFileNotice] = useState<string | null>(null);
  const [stage1PaintMs, setStage1PaintMs] = useState<number | null>(null);
  const [staleFileNotice, setStaleFileNotice] = useState(false);
  const [mobileFilePickerOpen, setMobileFilePickerOpen] = useState(false);

  const [comments, setComments] = useState<DiffCommentItem[]>(() =>
    readPinnedDiffComments(host.hostId, task.taskId),
  );
  const [editingTarget, setEditingTarget] = useState<{
    relPath: string;
    lineNo: number;
    side: DiffSide;
  } | null>(null);
  const [editingCommentId, setEditingCommentId] = useState<string | null>(null);
  const [draftBody, setDraftBody] = useState('');
  const [savingComment, setSavingComment] = useState(false);
  const [commentError, setCommentError] = useState<string | null>(null);
  const [deletingCommentIds, setDeletingCommentIds] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [deleteError, setDeleteError] = useState<{ commentId: string; error: AppError } | null>(
    null,
  );

  const [batchPhase, setBatchPhase] = useState<'idle' | 'locking' | 'sending' | 'slow'>('idle');
  const [batchError, setBatchError] = useState<AppError | null>(null);
  const [offlineSubmittedBanner, setOfflineSubmittedBanner] = useState(false);
  const [ideError, setIdeError] = useState<AppError | null>(null);
  const [openingIde, setOpeningIde] = useState(false);

  const scrollToIndexRef = useRef<((index: number) => void) | null>(null);
  const inFlightRangesRef = useRef<Set<string>>(new Set());
  const loadingTimerRef = useRef<number | null>(null);
  const batchPhaseTimerRef = useRef<number | null>(null);
  const batchSlowTimerRef = useRef<number | null>(null);
  const batchGenRef = useRef(0);
  const scopeVersionRef = useRef(0);
  const viewportGenRef = useRef(0);
  const selectedRelPathRef = useRef<string | null>(null);
  selectedRelPathRef.current = selectedRelPath;
  const isOfflineRef = useRef(isOffline);
  isOfflineRef.current = isOffline;
  const hostAliasRef = useRef(host.alias);
  hostAliasRef.current = host.alias;
  const onChangedFilesLoadedRef = useRef(onChangedFilesLoaded);
  onChangedFilesLoadedRef.current = onChangedFilesLoaded;
  const workspaceDiffRevRef = useRef(workspaceDiffRev);
  workspaceDiffRevRef.current = workspaceDiffRev;
  const pendingFocusedRelRef = useRef<string | null>(null);
  const filesRef = useRef(files);
  filesRef.current = files;
  const commentsRef = useRef(comments);
  commentsRef.current = comments;
  const editingTargetRef = useRef(editingTarget);
  editingTargetRef.current = editingTarget;
  const lastWorkspaceDiffRevRef = useRef(workspaceDiffRev);

  const clearLoadingTimer = useCallback(() => {
    if (loadingTimerRef.current !== null) {
      window.clearTimeout(loadingTimerRef.current);
      loadingTimerRef.current = null;
    }
  }, []);

  const clearBatchTimers = useCallback(() => {
    if (batchPhaseTimerRef.current !== null) {
      window.clearTimeout(batchPhaseTimerRef.current);
      batchPhaseTimerRef.current = null;
    }
    if (batchSlowTimerRef.current !== null) {
      window.clearTimeout(batchSlowTimerRef.current);
      batchSlowTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      scopeVersionRef.current += 1;
      batchGenRef.current += 1;
      clearLoadingTimer();
      clearBatchTimers();
      onEditorDirtyChange?.(false);
    };
  }, [clearBatchTimers, clearLoadingTimer, onEditorDirtyChange]);

  // Notify parent drawer about unsaved editor draft so `< 1100px` overlay protects against capture-phase Esc
  const editorIsDirty = editingTarget !== null && draftBody.trim().length > 0;
  useEffect(() => {
    onEditorDirtyChange?.(editorIsDirty);
  }, [editorIsDirty, onEditorDirtyChange]);

  // Synchronize comments whenever live stream `DiffCommentsUpdated` updates arrive (multi-device convergence)
  useEffect(() => {
    if (!liveComments) return;
    const pinnedLocal = readPinnedDiffComments(host.hostId, task.taskId);
    const mergedMap = new Map<string, DiffCommentItem>();
    for (const c of liveComments) {
      mergedMap.set(c.commentId, c);
    }
    for (const c of pinnedLocal) {
      if (shouldKeepLocalDraftInMerge(c, mergedMap, isOfflineRef.current)) {
        mergedMap.set(c.commentId, c);
      }
    }
    const merged = mergeCommentsByOrder(mergedMap.values());
    setComments(merged);
    writePinnedDiffComments(host.hostId, task.taskId, merged);
  }, [host.hostId, liveComments, task.taskId]);

  const draftComments = useMemo(() => comments.filter((c) => c.status === 'draft'), [comments]);
  useEffect(() => {
    onCommentsCountChange?.(draftComments.length);
  }, [draftComments.length, onCommentsCountChange]);

  // Load changed files & comments with strict `(hostId, taskId)` generation guard (`CS-07` Q4)
  const refreshFilesAndComments = useCallback(
    async (preserveActiveEditor: boolean, expectedRelPath?: string): Promise<ChangedFileSummary[] | null> => {
      const reqScopeVer = scopeVersionRef.current;
      const targetHostId = host.hostId;
      const targetTaskId = task.taskId;
      try {
        const [nextFiles, remoteComments] = await Promise.all([
          bridge.listChangedFiles(targetHostId, targetTaskId),
          bridge.listDiffComments(targetHostId, targetTaskId),
        ]);
        if (scopeVersionRef.current !== reqScopeVer) return null;

        setFiles(nextFiles);
        setViewportError(null);
        onChangedFilesLoadedRef.current?.(nextFiles);

        // Merge Host SSoT comments while preserving unsynced offline/local drafts and deduplicating
        // replayed `cmt-offline-<cmdId>` once `cmt-<cmdId>` arrives from Host SSoT.
        const pinnedLocal = readPinnedDiffComments(targetHostId, targetTaskId);
        const mergedMap = new Map<string, DiffCommentItem>();
        for (const c of remoteComments) {
          mergedMap.set(c.commentId, c);
        }
        for (const c of pinnedLocal) {
          if (shouldKeepLocalDraftInMerge(c, mergedMap, isOfflineRef.current)) {
            mergedMap.set(c.commentId, c);
          }
        }
        const merged = mergeCommentsByOrder(mergedMap.values());
        setComments(merged);
        writePinnedDiffComments(targetHostId, targetTaskId, merged);

        const relToCheck = expectedRelPath ?? pendingFocusedRelRef.current ?? undefined;
        if (relToCheck) {
          pendingFocusedRelRef.current = null;
          if (!nextFiles.some((f) => f.relPath === relToCheck)) {
            setRevertedFileNotice(`文件 ${relToCheck} 变更已还原，已刷新变更文件清单`);
          }
        }

        setSelectedRelPath((prev) => {
          if (relToCheck && nextFiles.some((f) => f.relPath === relToCheck)) return relToCheck;
          if (prev && nextFiles.some((f) => f.relPath === prev)) return prev;
          return nextFiles[0]?.relPath ?? null;
        });

        if (!preserveActiveEditor) {
          setStaleFileNotice(false);
        }
        return nextFiles;
      } catch (err) {
        if (scopeVersionRef.current !== reqScopeVer) return null;
        if (!isOfflineRef.current && filesRef.current.length === 0) {
          setViewportError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId: hostAliasRef.current,
                  harness: null,
                  summary: '加载工作区文件差异清单失败，请重试',
                  recovery: { kind: 'retry_operation', label: '重试加载差异' },
                },
          );
        }
        return null;
      }
    },
    [bridge, host.hostId, task.taskId],
  );

  // Reset task-scoped state STRICTLY on `(hostId, taskId)` change — NEVER on online/offline or alias change!
  useEffect(() => {
    scopeVersionRef.current += 1;
    viewportGenRef.current += 1;
    batchGenRef.current += 1;
    editingTargetRef.current = null;
    lastWorkspaceDiffRevRef.current = workspaceDiffRevRef.current;
    pendingFocusedRelRef.current = null;
    clearLoadingTimer();
    clearBatchTimers();
    inFlightRangesRef.current.clear();

    setFiles([]);
    setSelectedRelPath(null);
    setFileCaches({});
    setExpandedCollapsedFiles(new Set());
    setViewportFetching(false);
    setShowLoadingSkeleton(false);
    setViewportError(null);
    setRevertedFileNotice(null);
    setEditingTarget(null);
    setEditingCommentId(null);
    setDraftBody('');
    setSavingComment(false);
    setDeletingCommentIds(new Set());
    setDeleteError(null);
    setCommentError(null);
    setIdeError(null);
    setOpeningIde(false);
    setMobileFilePickerOpen(false);
    setBatchPhase('idle');
    setBatchError(null);
    setOfflineSubmittedBanner(false);
    setStaleFileNotice(false);

    const pinned = readPinnedDiffComments(host.hostId, task.taskId);
    setComments(pinned);
    void refreshFilesAndComments(false);
  }, [clearBatchTimers, clearLoadingTimer, host.hostId, refreshFilesAndComments, task.taskId]);

  // Handle concurrent `WorkspaceDiffUpdated` event without destroying focused comment editor (`S-14` §4.2)
  useEffect(() => {
    if (workspaceDiffRev === lastWorkspaceDiffRevRef.current) return;
    lastWorkspaceDiffRevRef.current = workspaceDiffRev;
    if (editingTargetRef.current !== null) {
      setStaleFileNotice(true);
      return;
    }
    viewportGenRef.current += 1;
    setFileCaches({});
    setViewportError(null);
    inFlightRangesRef.current.clear();
    void refreshFilesAndComments(false);
  }, [workspaceDiffRev, refreshFilesAndComments]);

  // Handle external `FileEditRow` jump requests (refreshing & notifying even when `files` is empty or freshly mounted)
  useEffect(() => {
    if (!focusedTarget) return;
    const targetRel = focusedTarget.relPath;
    setRevertedFileNotice(null);
    if (!filesRef.current.some((f) => f.relPath === targetRel)) {
      pendingFocusedRelRef.current = targetRel;
      void refreshFilesAndComments(true, targetRel);
      return;
    }
    pendingFocusedRelRef.current = null;
    setSelectedRelPath(targetRel);
    setExpandedCollapsedFiles((prev) => {
      const next = new Set(prev);
      next.add(targetRel);
      return next;
    });
    const rafId = window.requestAnimationFrame(() => {
      scrollToIndexRef.current?.(0);
    });
    return () => {
      window.cancelAnimationFrame(rafId);
    };
  }, [focusedTarget, refreshFilesAndComments]);

  const activeFile = useMemo(
    () => files.find((f) => f.relPath === selectedRelPath) ?? files[0] ?? null,
    [files, selectedRelPath],
  );

  const isFileCollapsed = Boolean(
    activeFile &&
      activeFile.collapsedByDefault &&
      !expandedCollapsedFiles.has(activeFile.relPath),
  );

  // Stage-1 (`[0, 80)`) viewport fetch with `< 20 ms` telemetry mark (`SR-08`) & strict scope guard
  const fetchViewportRange = useCallback(
    async (file: ChangedFileSummary, startLine: number, count: number, isStage1: boolean) => {
      const reqScopeVer = scopeVersionRef.current;
      const reqVpGen = viewportGenRef.current;
      const rangeKey = `${reqScopeVer}:${reqVpGen}:${host.hostId}:${task.taskId}:${file.relPath}:${file.blake3Hex}:${startLine}:${count}`;
      if (inFlightRangesRef.current.has(rangeKey)) return;
      inFlightRangesRef.current.add(rangeKey);

      const t0 = typeof performance !== 'undefined' ? performance.now() : Date.now();
      if (isStage1) {
        setViewportFetching(true);
        setViewportError(null);
        clearLoadingTimer();
        loadingTimerRef.current = window.setTimeout(() => {
          if (
            scopeVersionRef.current === reqScopeVer &&
            viewportGenRef.current === reqVpGen &&
            selectedRelPathRef.current === file.relPath
          ) {
            setShowLoadingSkeleton(true);
          }
        }, LOADING_SKELETON_DELAY_MS);
      }

      try {
        const vp = await bridge.getDiffViewport(
          host.hostId,
          task.taskId,
          file.relPath,
          startLine,
          count,
        );
        if (scopeVersionRef.current !== reqScopeVer || viewportGenRef.current !== reqVpGen) {
          return;
        }
        if (isStage1 && selectedRelPathRef.current === file.relPath) {
          clearLoadingTimer();
          setViewportFetching(false);
          setShowLoadingSkeleton(false);
          const elapsed = (typeof performance !== 'undefined' ? performance.now() : Date.now()) - t0;
          setStage1PaintMs(Math.round(elapsed * 100) / 100);
          if (typeof performance !== 'undefined' && typeof performance.mark === 'function') {
            performance.mark('cc-s14-diff-stage1-ready');
          }
        }
        if (isStage1) {
          setFileCaches((prev) => ({
            ...prev,
            [file.relPath]: mergeViewportIntoCache(prev[file.relPath], file.blake3Hex, vp),
          }));
        } else {
          window.requestAnimationFrame(() => {
            if (scopeVersionRef.current !== reqScopeVer || viewportGenRef.current !== reqVpGen) {
              return;
            }
            setFileCaches((prev) => ({
              ...prev,
              [file.relPath]: mergeViewportIntoCache(prev[file.relPath], file.blake3Hex, vp),
            }));
          });
        }

        // File was reverted/deleted between list and viewport load -> auto-refresh file list & notify
        if (isStage1 && !vp.isBinary && vp.totalLines === 0) {
          void refreshFilesAndComments(true, file.relPath);
        }
      } catch (err) {
        if (scopeVersionRef.current !== reqScopeVer || viewportGenRef.current !== reqVpGen) {
          return;
        }
        if (isStage1 && selectedRelPathRef.current === file.relPath) {
          clearLoadingTimer();
          setViewportFetching(false);
          setShowLoadingSkeleton(false);
          setViewportError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId: host.alias,
                  harness: null,
                  summary: `计算 ${file.relPath} 的差异视口失败，请重试`,
                  recovery: { kind: 'retry_operation', label: '重试加载差异' },
                },
          );
        }
      } finally {
        inFlightRangesRef.current.delete(rangeKey);
      }
    },
    [bridge, clearLoadingTimer, host.alias, host.hostId, refreshFilesAndComments, task.taskId],
  );

  useEffect(() => {
    if (!activeFile || isFileCollapsed || activeFile.isBinary) {
      clearLoadingTimer();
      setViewportFetching(false);
      setShowLoadingSkeleton(false);
      setViewportError(null);
      return;
    }
    const existing = fileCaches[activeFile.relPath];
    if (
      existing &&
      existing.blake3Hex === activeFile.blake3Hex &&
      existing.loadedRanges.length > 0
    ) {
      clearLoadingTimer();
      setViewportFetching(false);
      setShowLoadingSkeleton(false);
      setViewportError(null);
      return;
    }
    void fetchViewportRange(activeFile, 0, STAGE1_WINDOW_LINES, true);
  }, [activeFile, clearLoadingTimer, fileCaches, fetchViewportRange, isFileCollapsed]);

  const activeCache = activeFile ? fileCaches[activeFile.relPath] : undefined;

  // Stage-2 lazy scroll-triggered window fetching
  const handleViewportRangeChange = useCallback(
    (range: VirtualListViewportRange) => {
      if (!activeFile || !activeCache || isFileCollapsed || activeFile.isBinary) return;
      if (activeCache.totalLines === 0) return;

      const chunkStart =
        Math.floor(Math.max(0, range.firstVisibleIndex) / STAGE2_CHUNK_LINES) * STAGE2_CHUNK_LINES;
      const chunkEnd = Math.min(activeCache.totalLines, chunkStart + STAGE2_CHUNK_LINES);
      if (
        chunkEnd > chunkStart &&
        !isRangeCovered(activeCache.loadedRanges, chunkStart, chunkEnd)
      ) {
        void fetchViewportRange(activeFile, chunkStart, STAGE2_CHUNK_LINES, false);
        return;
      }

      const nextStart = chunkStart + STAGE2_CHUNK_LINES;
      if (range.lastVisibleIndex + 24 >= nextStart && nextStart < activeCache.totalLines) {
        const nextEnd = Math.min(activeCache.totalLines, nextStart + STAGE2_CHUNK_LINES);
        if (!isRangeCovered(activeCache.loadedRanges, nextStart, nextEnd)) {
          void fetchViewportRange(activeFile, nextStart, STAGE2_CHUNK_LINES, false);
        }
      }
    },
    [activeCache, activeFile, fetchViewportRange, isFileCollapsed],
  );

  // Reuse pre-populated pooled row array directly from cache (zero per-scroll Map hash lookups)
  const virtualRows =
    activeCache && activeCache.totalLines > 0 ? activeCache.rows : EMPTY_VIRTUAL_ROWS;

  const getDiffRowKey = useCallback((row: DiffViewportRowModel) => row.index, []);
  const handleCancelComment = useCallback(() => {
    setEditingTarget(null);
    setEditingCommentId(null);
    setDraftBody('');
    setCommentError(null);
  }, []);
  const handleClearCommentError = useCallback(() => {
    setCommentError(null);
  }, []);

  const commentsByLineKey = useMemo(() => {
    const map = new Map<string, DiffCommentItem[]>();
    if (!activeFile) return map;
    for (const c of comments) {
      if (c.relPath !== activeFile.relPath) continue;
      const key = `${c.side}:${c.lineNo}`;
      const bucket = map.get(key);
      if (bucket) {
        bucket.push(c);
      } else {
        map.set(key, [c]);
      }
    }
    return map;
  }, [activeFile, comments]);

  const handleStartComment = useCallback(
    (lineNo: number, side: DiffSide) => {
      if (!activeFile) return;
      setCommentError(null);
      setEditingCommentId(null);
      setDraftBody('');
      setEditingTarget({ relPath: activeFile.relPath, lineNo, side });
    },
    [activeFile],
  );

  const handleEditComment = useCallback((comment: DiffCommentItem) => {
    if (comment.status !== 'draft') return;
    setCommentError(null);
    setEditingCommentId(comment.commentId);
    setDraftBody(comment.body);
    setEditingTarget({
      relPath: comment.relPath,
      lineNo: comment.lineNo,
      side: comment.side,
    });
  }, []);

  const handleSaveComment = useCallback(async () => {
    if (!editingTarget || savingComment) return;
    const body = draftBody.trim();
    if (body.length === 0) return;

    const reqScopeVer = scopeVersionRef.current;
    const targetHostId = host.hostId;
    const targetTaskId = task.taskId;
    setSavingComment(true);
    setCommentError(null);

    if (editingCommentId) {
      const targetCommentId = editingCommentId;
      const previousBody =
        commentsRef.current.find((c) => c.commentId === targetCommentId)?.body ?? '';

      // Optimistic `< 16 ms` in-place draft edit (`S-14` §15)
      setComments((prev) => {
        const next = prev.map((c) =>
          c.commentId === targetCommentId ? { ...c, body } : c,
        );
        writePinnedDiffComments(targetHostId, targetTaskId, next);
        return next;
      });

      try {
        await bridge.sendCommand(targetHostId, {
          type: 'update_diff_comment',
          task_id: targetTaskId,
          comment_id: targetCommentId,
          body,
        });
        if (scopeVersionRef.current !== reqScopeVer) return;
        setEditingTarget(null);
        setEditingCommentId(null);
        setDraftBody('');
      } catch (err) {
        // Always roll back persisted `pinned_vault` for `(targetHostId, targetTaskId)` even if user switched tasks
        const storedPrev = readPinnedDiffComments(targetHostId, targetTaskId);
        writePinnedDiffComments(
          targetHostId,
          targetTaskId,
          storedPrev.map((c) => (c.commentId === targetCommentId ? { ...c, body: previousBody } : c)),
        );
        if (scopeVersionRef.current !== reqScopeVer) return;
        setComments((prev) => {
          const next = prev.map((c) =>
            c.commentId === targetCommentId ? { ...c, body: previousBody } : c,
          );
          writePinnedDiffComments(targetHostId, targetTaskId, next);
          return next;
        });
        const msg = isStructuredAppError(err)
          ? err.summary
          : '保存修改失败，输入内容已完整保留';
        setCommentError(msg);
      } finally {
        if (scopeVersionRef.current === reqScopeVer) {
          setSavingComment(false);
        }
      }
      return;
    }

    const optimisticId = `cmt-local-${Date.now()}-${Math.random().toString(16).slice(2, 7)}`;
    const optimisticItem: DiffCommentItem = {
      commentId: optimisticId,
      taskId: targetTaskId,
      relPath: editingTarget.relPath,
      lineNo: editingTarget.lineNo,
      side: editingTarget.side,
      body,
      status: 'draft',
      createdAtMs: Date.now(),
    };

    // Optimistic `< 16 ms` insertion (`S-14` §二 State 4 & §三)
    setComments((prev) => {
      const next = [...prev, optimisticItem];
      writePinnedDiffComments(targetHostId, targetTaskId, next);
      return next;
    });

    try {
      const ack = await bridge.sendCommand(targetHostId, {
        type: 'add_diff_comment',
        task_id: targetTaskId,
        rel_path: editingTarget.relPath,
        line_no: editingTarget.lineNo,
        side: editingTarget.side,
        body,
      });
      const resolvedId = ack.queuedOffline
        ? `cmt-offline-${ack.clientCmdId || Date.now()}`
        : ack.clientCmdId
          ? `cmt-${ack.clientCmdId}`
          : optimisticId;
      // Always reconcile persisted `pinned_vault` for `(targetHostId, targetTaskId)` even across task switches
      const storedAfterAck = readPinnedDiffComments(targetHostId, targetTaskId);
      const alreadyInStorage = storedAfterAck.some((c) => c.commentId === resolvedId);
      const reconciledStorage = alreadyInStorage
        ? storedAfterAck.filter((c) => c.commentId !== optimisticId)
        : storedAfterAck.map((c) =>
            c.commentId === optimisticId ? { ...c, commentId: resolvedId } : c,
          );
      writePinnedDiffComments(targetHostId, targetTaskId, reconciledStorage);
      if (scopeVersionRef.current !== reqScopeVer) return;
      setComments((prev) => {
        const alreadyHasResolved = prev.some((c) => c.commentId === resolvedId);
        const next = alreadyHasResolved
          ? prev.filter((c) => c.commentId !== optimisticId)
          : prev.map((c) => (c.commentId === optimisticId ? { ...c, commentId: resolvedId } : c));
        writePinnedDiffComments(targetHostId, targetTaskId, next);
        return next;
      });
      setEditingTarget(null);
      setEditingCommentId(null);
      setDraftBody('');
    } catch (err) {
      // Always remove failed `cmt-local-*` from Task A's `pinned_vault` even if user switched tasks
      const storedOnErr = readPinnedDiffComments(targetHostId, targetTaskId);
      writePinnedDiffComments(
        targetHostId,
        targetTaskId,
        storedOnErr.filter((c) => c.commentId !== optimisticId),
      );
      if (scopeVersionRef.current !== reqScopeVer) return;
      setComments((prev) => {
        const next = prev.filter((c) => c.commentId !== optimisticId);
        writePinnedDiffComments(targetHostId, targetTaskId, next);
        return next;
      });
      const msg = isStructuredAppError(err)
        ? err.summary
        : '保存审阅批注失败，输入内容已完整保留';
      setCommentError(msg);
    } finally {
      if (scopeVersionRef.current === reqScopeVer) {
        setSavingComment(false);
      }
    }
  }, [bridge, draftBody, editingCommentId, editingTarget, host.hostId, savingComment, task.taskId]);

  const handleDeleteComment = useCallback(
    async (commentId: string) => {
      if (deletingCommentIds.has(commentId)) return;
      const reqScopeVer = scopeVersionRef.current;
      const targetHostId = host.hostId;
      const targetTaskId = task.taskId;
      const deletedItem = commentsRef.current.find((c) => c.commentId === commentId) ?? null;

      setDeleteError(null);
      setDeletingCommentIds((prev) => {
        const next = new Set(prev);
        next.add(commentId);
        return next;
      });
      // Optimistic `< 16 ms` removal
      setComments((prev) => {
        const next = prev.filter((c) => c.commentId !== commentId);
        writePinnedDiffComments(targetHostId, targetTaskId, next);
        return next;
      });
      if (editingCommentId === commentId) {
        setEditingTarget(null);
        setEditingCommentId(null);
        setDraftBody('');
      }
      try {
        await bridge.sendCommand(targetHostId, {
          type: 'delete_diff_comment',
          task_id: targetTaskId,
          comment_id: commentId,
        });
      } catch (err) {
        // Restore persisted `pinned_vault` even if task switched; surface `<ErrorBanner />` when active
        if (deletedItem) {
          const stored = readPinnedDiffComments(targetHostId, targetTaskId);
          if (!stored.some((c) => c.commentId === deletedItem.commentId)) {
            writePinnedDiffComments(
              targetHostId,
              targetTaskId,
              mergeCommentsByOrder([...stored, deletedItem]),
            );
          }
        }
        if (scopeVersionRef.current !== reqScopeVer) return;
        if (deletedItem) {
          setComments((prev) => {
            if (prev.some((c) => c.commentId === deletedItem.commentId)) return prev;
            const next = mergeCommentsByOrder([...prev, deletedItem]);
            writePinnedDiffComments(targetHostId, targetTaskId, next);
            return next;
          });
        }
        setDeleteError({
          commentId,
          error: isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAliasRef.current,
                harness: null,
                summary: '删除草稿批注失败，原批注已自动还原',
                recovery: { kind: 'retry_operation', label: '重试删除' },
              },
        });
      } finally {
        if (scopeVersionRef.current === reqScopeVer) {
          setDeletingCommentIds((prev) => {
            const next = new Set(prev);
            next.delete(commentId);
            return next;
          });
        }
      }
    },
    [bridge, deletingCommentIds, editingCommentId, host.hostId, task.taskId],
  );

  const handleSubmitBatchRework = useCallback(
    async (forceOfflineMailbox = false) => {
      if (draftComments.length === 0) return;
      const reqScopeVer = scopeVersionRef.current;
      const targetHostId = host.hostId;
      const targetTaskId = task.taskId;
      const gen = ++batchGenRef.current;
      clearBatchTimers();
      setBatchError(null);
      setOfflineSubmittedBanner(false);
      setBatchPhase('locking');

      batchPhaseTimerRef.current = window.setTimeout(() => {
        if (scopeVersionRef.current === reqScopeVer && batchGenRef.current === gen) {
          setBatchPhase('sending');
        }
      }, SUBMIT_PHASE_DELAY_MS);

      batchSlowTimerRef.current = window.setTimeout(() => {
        if (scopeVersionRef.current === reqScopeVer && batchGenRef.current === gen) {
          setBatchPhase('slow');
        }
      }, SUBMIT_SLOW_DELAY_MS);

      try {
        const targetIds = draftComments.map((c) => c.commentId);
        const ack = await bridge.sendCommand(
          targetHostId,
          {
            type: 'submit_diff_comments_batch',
            task_id: targetTaskId,
            comment_ids: targetIds,
          },
          forceOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
        );
        if (scopeVersionRef.current !== reqScopeVer || batchGenRef.current !== gen) return;
        clearBatchTimers();
        setBatchPhase('idle');

        if (ack.queuedOffline) {
          setOfflineSubmittedBanner(true);
          return;
        }

        const submittedSet = new Set(targetIds);
        setComments((prev) => {
          const next = prev.map((c) =>
            submittedSet.has(c.commentId) ? { ...c, status: 'submitted' } : c,
          );
          writePinnedDiffComments(targetHostId, targetTaskId, next);
          return next;
        });
        onReworkSubmitted?.();
      } catch (err) {
        if (scopeVersionRef.current !== reqScopeVer || batchGenRef.current !== gen) return;
        clearBatchTimers();
        setBatchPhase('idle');
        setBatchError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: host.alias,
                harness: null,
                summary: '打包发送审阅意见失败，所有草稿批注已完整保留',
                recovery: { kind: 'retry_operation', label: '重试打包发送' },
              },
        );
      }
    },
    [
      bridge,
      clearBatchTimers,
      draftComments,
      host.alias,
      host.hostId,
      onReworkSubmitted,
      task.taskId,
    ],
  );

  const handleOpenExternalIde = useCallback(
    async (revealOnly: boolean) => {
      if (!showDesktopIdeControls || !localIdeAllowed || openingIde) return;
      const reqScopeVer = scopeVersionRef.current;
      setIdeError(null);
      setOpeningIde(true);
      try {
        const worktreePath = task.worktreePath ?? '.';
        const relPath = activeFile?.relPath;
        const firstNewLine =
          activeCache?.rows[1]?.newLineNo ??
          activeCache?.rows[0]?.newLineNo ??
          undefined;
        const lineNo = revealOnly ? undefined : (editingTarget?.lineNo ?? firstNewLine ?? 1);
        await bridge.openInExternalIde(
          host.hostId,
          revealOnly ? `reveal:${worktreePath}` : worktreePath,
          relPath,
          lineNo,
        );
      } catch (err) {
        if (scopeVersionRef.current !== reqScopeVer) return;
        const ideDisplayName =
          externalIde === 'cursor' ? 'Cursor' : externalIde === 'vscode' ? 'VS Code' : 'Zed';
        setIdeError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'EXTERNAL_IDE_NOT_FOUND',
                hostId: host.alias,
                harness: null,
                summary: `未在本机找到已配置的 ${ideDisplayName}，请检查安装路径或更换默认编辑器`,
                recovery: { kind: 'open_ide_settings', label: '前往设置更换 IDE' },
              },
        );
      } finally {
        if (scopeVersionRef.current === reqScopeVer) {
          setOpeningIde(false);
        }
      }
    },
    [
      activeCache,
      activeFile?.relPath,
      bridge,
      editingTarget?.lineNo,
      externalIde,
      host.alias,
      host.hostId,
      localIdeAllowed,
      openingIde,
      showDesktopIdeControls,
      task.worktreePath,
    ],
  );

  const handleManualRefreshAfterStale = useCallback(() => {
    setStaleFileNotice(false);
    viewportGenRef.current += 1;
    setFileCaches({});
    setViewportError(null);
    inFlightRangesRef.current.clear();
    void refreshFilesAndComments(true);
  }, [refreshFilesAndComments]);

  const stats = useMemo(() => computeDiffSummaryStats(files), [files]);
  const remoteIdeDisabledReason = !localIdeAllowed
    ? `该工作区位于远端宿主机 ${host.alias}，无法用本机 IDE 直接打开`
    : undefined;

  const activeFileRelPath = activeFile?.relPath ?? '';
  const hasAnyFileComments = commentsByLineKey.size > 0;
  const renderDiffRow = useCallback(
    (row: DiffViewportRowModel) => {
      let rowComments: readonly DiffCommentItem[] = EMPTY_ROW_COMMENTS;
      if (hasAnyFileComments) {
        if (row.kind === 'del' && row.oldLineNo !== null) {
          const list = commentsByLineKey.get(`old:${row.oldLineNo}`);
          if (list && list.length > 0) rowComments = list;
        } else if (row.newLineNo !== null) {
          const list = commentsByLineKey.get(`new:${row.newLineNo}`);
          if (list && list.length > 0) rowComments = list;
        }
      }
      return (
        <DiffCodeRow
          row={row}
          relPath={activeFileRelPath}
          hostAlias={host.alias}
          isMobile={isMobile}
          comments={rowComments}
          editingTarget={editingTarget}
          editingCommentId={editingCommentId}
          draftBody={draftBody}
          savingComment={savingComment}
          deletingCommentIds={deletingCommentIds}
          commentError={commentError}
          onStartComment={handleStartComment}
          onEditComment={handleEditComment}
          onDraftBodyChange={setDraftBody}
          onSaveComment={handleSaveComment}
          onCancelComment={handleCancelComment}
          onClearCommentError={handleClearCommentError}
          onDeleteComment={handleDeleteComment}
        />
      );
    },
    [
      activeFileRelPath,
      commentError,
      commentsByLineKey,
      deletingCommentIds,
      draftBody,
      editingCommentId,
      editingTarget,
      handleCancelComment,
      handleClearCommentError,
      handleDeleteComment,
      handleEditComment,
      handleSaveComment,
      handleStartComment,
      hasAnyFileComments,
      host.alias,
      isMobile,
      savingComment,
    ],
  );

  return (
    <aside
      className="cc-diff-inspector"
      aria-label="Diff 审阅检查器"
      data-testid="diff-inspector-panel"
      data-stage1-paint-ms={stage1PaintMs !== null ? String(stage1PaintMs) : ''}
    >
      {/* Inspector Header (compact single-line toolbar when embedded in right tabs, Boards 02 & 03) */}
      <div
        className={`cc-diff-header${embeddedInTabs ? ' cc-diff-header--embedded' : ''}`}
        data-testid="diff-inspector-header"
      >
        <div className="cc-diff-header-title-row">
          {!embeddedInTabs ? (
            <h2 className="cc-diff-header-title">Diff 审阅</h2>
          ) : null}
          {stats.fileCount > 0 ? (
            <Badge tone="neutral" numeric data-testid="diff-summary-badge">
              {`${stats.fileCount} 个文件 (+${stats.additions} -${stats.deletions})`}
            </Badge>
          ) : embeddedInTabs ? (
            <span className="cc-diff-header-subtle-status">工作区变更</span>
          ) : null}

          {/* Desktop-only External IDE, Finder & Direct PR Delivery actions (0 IDE DOM nodes on Mobile PWA per B-01) */}
          {showDesktopIdeControls ||
          (!isMobile && onOpenDisposeTask && files.length > 0 && task.status !== 'cancelled') ? (
            <div className="cc-diff-header-actions">
              {showDesktopIdeControls ? (
                <div className="cc-diff-ide-actions" data-testid="diff-desktop-ide-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    className="cc-diff-ide-btn"
                    disabled={!localIdeAllowed || openingIde}
                    aria-describedby={remoteIdeDisabledReason ? remoteIdeHintId : undefined}
                    onClick={() => {
                      void handleOpenExternalIde(false);
                    }}
                    data-testid="diff-open-external-ide-btn"
                  >
                    {formatExternalIdeButtonLabel(externalIde)}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    className="cc-diff-ide-btn"
                    disabled={!localIdeAllowed || openingIde}
                    aria-describedby={remoteIdeDisabledReason ? remoteIdeHintId : undefined}
                    onClick={() => {
                      void handleOpenExternalIde(true);
                    }}
                    data-testid="diff-reveal-in-finder-btn"
                  >
                    {formatRevealButtonLabel(host.osKind)}
                  </Button>
                </div>
              ) : null}
              {!isMobile && onOpenDisposeTask && files.length > 0 && task.status !== 'cancelled' ? (
                <Button
                  variant="primary"
                  size="sm"
                  className="cc-diff-ide-btn"
                  disabled={Boolean(disposeDisabledReason)}
                  disabledReason={disposeDisabledReason}
                  onClick={onOpenDisposeTask}
                  data-testid="diff-open-dispose-btn"
                >
                  交付 / 建 PR
                </Button>
              ) : null}
            </div>
          ) : null}
        </div>
        {showDesktopIdeControls && remoteIdeDisabledReason ? (
          <p
            id={remoteIdeHintId}
            className="cc-diff-remote-ide-hint"
            data-testid="diff-remote-ide-hint"
          >
            {remoteIdeDisabledReason}
          </p>
        ) : null}
      </div>

      {/* External IDE missing error recovery banner (`EXTERNAL_IDE_NOT_FOUND`, S-14 §二 State 6) */}
      {ideError ? (
        <div className="cc-diff-banner-slot">
          <ErrorBanner
            summary={ideError.summary}
            hostLabel={ideError.hostId ?? host.alias}
            recoveryLabel={ideError.recovery.label || '前往设置更换 IDE'}
            onRecover={() => {
              setIdeError(null);
              onOpenIdeSettings();
            }}
            secondaryLabel={formatRevealButtonLabel(host.osKind)}
            onSecondary={() => {
              setIdeError(null);
              void handleOpenExternalIde(true);
            }}
            data-testid="diff-ide-error-banner"
          />
        </div>
      ) : null}

      {/* Offline cached snapshot notice (`S-14` §二 State 5) */}
      {isOffline ? (
        <div className="cc-diff-status-strip" role="status" data-testid="diff-offline-strip">
          <span>宿主机离线 · 已展示上次同步快照，审阅意见可在上线后打包提交</span>
        </div>
      ) : null}

      {/* Delete comment failure recovery banner (`CS-03` State 6, zero silent catch) */}
      {deleteError ? (
        <div className="cc-diff-banner-slot">
          <ErrorBanner
            summary={deleteError.error.summary}
            hostLabel={deleteError.error.hostId ?? host.alias}
            recoveryLabel={deleteError.error.recovery.label || '重试删除'}
            onRecover={() => {
              const targetId = deleteError.commentId;
              setDeleteError(null);
              void handleDeleteComment(targetId);
            }}
            data-testid="diff-delete-error-banner"
          />
        </div>
      ) : null}

      {/* Reverted / deleted file notice (`S-14` §三 L49) */}
      {revertedFileNotice ? (
        <div className="cc-diff-status-strip" role="status" data-testid="diff-reverted-file-strip">
          <span>{revertedFileNotice}</span>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => setRevertedFileNotice(null)}
            data-testid="diff-reverted-dismiss-btn"
          >
            知道了
          </Button>
        </div>
      ) : null}

      {/* Non-disruptive concurrent file update notice while editing a comment (`S-14` §4.2) */}
      {staleFileNotice ? (
        <div className="cc-diff-status-strip" role="status" data-testid="diff-stale-file-strip">
          <span>文件内容已更新</span>
          <Button
            variant="secondary"
            size="sm"
            onClick={handleManualRefreshAfterStale}
            data-testid="diff-refresh-stale-btn"
          >
            刷新差异
          </Button>
        </div>
      ) : null}

      {files.length === 0 ? (
        <div className="cc-diff-empty-wrap">
          {viewportError ? (
            <ErrorBanner
              summary={viewportError.summary}
              hostLabel={viewportError.hostId ?? host.alias}
              recoveryLabel={viewportError.recovery.label || '重试加载差异'}
              onRecover={() => {
                setViewportError(null);
                void refreshFilesAndComments(false);
              }}
              data-testid="diff-viewport-error-banner"
            />
          ) : (
            <EmptyState
              title="当前工作区暂无代码变更"
              description="执行器修改文件或你在外部编辑器保存后，差异将实时呈现在此处。"
              data-testid="diff-empty-state"
            />
          )}
        </div>
      ) : (
        <>
          {/* Changed file selector: Mobile compact picker chip vs Desktop compact list */}
          {isMobile ? (
            <div className="cc-diff-mobile-picker-bar">
              <Button
                variant="secondary"
                size="md"
                className="cc-diff-mobile-picker-btn"
                onClick={() => setMobileFilePickerOpen(true)}
                data-testid="diff-mobile-file-picker-btn"
              >
                <span className="cc-diff-mobile-picker-inner">
                  {activeFile ? (
                    <Badge tone={fileStatusTone(activeFile.status)}>{activeFile.status}</Badge>
                  ) : null}
                  <span className="cc-diff-file-path" translate="no">
                    <MiddleTruncate text={activeFile?.relPath ?? ''} />
                  </span>
                  <span aria-hidden="true">▾</span>
                </span>
              </Button>
            </div>
          ) : (
            <div className="cc-diff-file-list" role="list" data-testid="diff-file-list">
              {files.map((file) => {
                const isSelected = activeFile?.relPath === file.relPath;
                const fileDraftCount = draftComments.filter(
                  (c) => c.relPath === file.relPath,
                ).length;
                return (
                  <div key={file.relPath} role="listitem">
                    <Button
                      variant="ghost"
                      size="sm"
                      className={`cc-diff-file-item${isSelected ? ' cc-diff-file-item--active' : ''}`}
                      onClick={() => setSelectedRelPath(file.relPath)}
                      aria-current={isSelected ? 'true' : undefined}
                      data-testid={`diff-file-item-${file.relPath}`}
                      data-selected={isSelected ? 'true' : 'false'}
                    >
                      <span className="cc-diff-file-item-inner">
                        <Badge tone={fileStatusTone(file.status)}>{file.status}</Badge>
                        <span className="cc-diff-file-path" translate="no">
                          <MiddleTruncate text={file.relPath} />
                        </span>
                        {fileDraftCount > 0 ? (
                          <Badge tone="warning" numeric>
                            {fileDraftCount}
                          </Badge>
                        ) : null}
                        <span className="cc-diff-file-stats" translate="no">
                          <span className="cc-diff-file-stat-add">{`+${file.additions}`}</span>
                          <span className="cc-diff-file-stat-del">{`-${file.deletions}`}</span>
                        </span>
                      </span>
                    </Button>
                  </div>
                );
              })}
            </div>
          )}

          {/* Code Diff Viewport (Stage-1 80 lines -> Stage-2 VirtualList) */}
          <div
            className={`cc-diff-viewport-shell${codeLigatures ? ' cc-diff-viewport--ligatures' : ''}`}
            data-testid="diff-viewport-shell"
          >
            {activeFile && isFileCollapsed ? (
              <div
                className="cc-diff-collapsed-notice"
                data-testid={`diff-collapsed-notice-${activeFile.relPath}`}
              >
                <div className="cc-diff-collapsed-title">
                  {activeFile.isBinary
                    ? '二进制文件（已默认折叠）'
                    : '锁文件或快照文件（已默认折叠）'}
                </div>
                <div className="cc-diff-collapsed-meta" translate="no">
                  <span className="cc-diff-collapsed-path">
                    <MiddleTruncate text={activeFile.relPath} />
                  </span>
                  <span>{`+${activeFile.additions} -${activeFile.deletions}`}</span>
                </div>
                {!activeFile.isBinary ? (
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      setExpandedCollapsedFiles((prev) => {
                        const next = new Set(prev);
                        next.add(activeFile.relPath);
                        return next;
                      });
                    }}
                    data-testid={`diff-expand-collapsed-btn-${activeFile.relPath}`}
                  >
                    展开查看差异
                  </Button>
                ) : null}
              </div>
            ) : viewportError ? (
              <div className="cc-diff-empty-wrap">
                <ErrorBanner
                  summary={viewportError.summary}
                  hostLabel={viewportError.hostId ?? host.alias}
                  recoveryLabel={viewportError.recovery.label || '重试加载差异'}
                  onRecover={() => {
                    setViewportError(null);
                    if (activeFile) {
                      void fetchViewportRange(activeFile, 0, STAGE1_WINDOW_LINES, true);
                    }
                  }}
                  data-testid="diff-viewport-error-banner"
                />
              </div>
            ) : showLoadingSkeleton ? (
              <div className="cc-diff-skeleton-wrap" data-testid="diff-loading-skeleton">
                <div className="cc-diff-loading-label">正在计算文件差异…</div>
                <Skeleton rows={8} rowHeight={22} label="正在计算文件差异…" />
              </div>
            ) : activeFile && virtualRows.length > 0 ? (
              <VirtualList
                key={`${host.hostId}:${task.taskId}:${activeFile.relPath}:${activeCache?.blake3Hex ?? ''}`}
                items={virtualRows}
                estimateItemHeight={isMobile ? 44 : 24}
                height={420}
                dynamicRowHeight
                onViewportRangeChange={handleViewportRangeChange}
                scrollToIndexRef={scrollToIndexRef}
                getItemKey={getDiffRowKey}
                className="cc-diff-vlist"
                data-testid="diff-virtual-list"
                renderItem={renderDiffRow}
              />
            ) : viewportFetching || !activeCache ? (
              /* 0–150 ms anti-flicker silent window (`CS-03` Q2 #1): zero text, spinner, or empty flash */
              <div className="cc-diff-silent-loading" data-testid="diff-silent-loading" />
            ) : (
              <div className="cc-diff-empty-wrap">
                <EmptyState
                  title="该文件暂无文本差异"
                  description="该文件可能已被还原或仅包含权限与元数据变更。"
                  data-testid="diff-file-empty-state"
                />
              </div>
            )}
          </div>
        </>
      )}

      {/* Batch submit error or offline queued feedback */}
      {batchError ? (
        <div className="cc-diff-banner-slot">
          <ErrorBanner
            summary={batchError.summary}
            hostLabel={batchError.hostId ?? host.alias}
            recoveryLabel={batchError.recovery.label || '重试打包发送'}
            onRecover={() => {
              void handleSubmitBatchRework(false);
            }}
            data-testid="diff-batch-error-banner"
          />
        </div>
      ) : null}

      {offlineSubmittedBanner ? (
        <div className="cc-diff-status-strip" role="status" data-testid="diff-batch-offline-queued">
          <span>审阅意见返工指令已加密暂存离线信箱，宿主机上线后自动投递执行</span>
        </div>
      ) : null}

      {/* Sticky Bottom Batch Rework Bar (`S-14` §15, §二 State 4, §三) */}
      {draftComments.length >= 1 ? (
        <div className="cc-diff-batch-bar" data-testid="diff-batch-rework-bar">
          <div className="cc-diff-batch-info">
            <span className="cc-diff-batch-count" data-testid="diff-batch-count">
              {`已批注 ${draftComments.length} 处`}
            </span>
            {batchPhase === 'sending' || batchPhase === 'slow' ? (
              <span className="cc-diff-batch-phase" role="status" data-testid="diff-batch-phase">
                {`正在打包 ${draftComments.length} 条审阅意见发给执行器…`}
              </span>
            ) : null}
          </div>

          <div className="cc-diff-batch-actions">
            {batchPhase === 'slow' ? (
              <>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    void handleSubmitBatchRework(true);
                  }}
                  data-testid="diff-batch-slow-offline-btn"
                >
                  转入离线密文信箱排队
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    batchGenRef.current += 1;
                    clearBatchTimers();
                    setBatchPhase('idle');
                  }}
                  data-testid="diff-batch-slow-cancel-btn"
                >
                  取消并保留批注
                </Button>
              </>
            ) : (
              <Button
                variant="primary"
                size={isMobile ? 'md' : 'sm'}
                disabled={batchPhase !== 'idle'}
                onClick={() => {
                  void handleSubmitBatchRework(false);
                }}
                data-testid="diff-batch-submit-btn"
              >
                打包发给执行器返工
              </Button>
            )}
          </div>
        </div>
      ) : null}

      {/* Mobile iOS PWA Sticky Bottom PR Delivery Bar when no pending draft rework comments (`HF-06`, Board 6B) */}
      {isMobile &&
      onOpenDisposeTask &&
      files.length > 0 &&
      task.status !== 'cancelled' &&
      draftComments.length === 0 ? (
        <div className="cc-diff-mobile-deliver-bar" data-testid="diff-mobile-deliver-bar">
          <Button
            variant="primary"
            size="md"
            className="cc-diff-mobile-deliver-btn"
            disabled={Boolean(disposeDisabledReason)}
            disabledReason={disposeDisabledReason}
            onClick={onOpenDisposeTask}
            data-testid="diff-mobile-dispose-btn"
          >
            一键交付 / 创建 PR
          </Button>
        </div>
      ) : null}

      {/* Mobile iOS PWA File Picker Bottom Sheet (`S-14` §4.1) */}
      {isMobile ? (
        <ResponsiveOverlay
          open={mobileFilePickerOpen}
          onClose={() => setMobileFilePickerOpen(false)}
          title="选择变更文件"
          altitude="overlay"
          desktopVariant="modal"
          data-testid="diff-mobile-file-sheet"
        >
          <div className="cc-diff-mobile-sheet-list" role="list">
            {files.map((file) => {
              const isSelected = activeFile?.relPath === file.relPath;
              return (
                <div key={file.relPath} role="listitem">
                  <Button
                    variant={isSelected ? 'secondary' : 'ghost'}
                    size="md"
                    className="cc-diff-mobile-sheet-item"
                    onClick={() => {
                      setSelectedRelPath(file.relPath);
                      setMobileFilePickerOpen(false);
                    }}
                    data-testid={`diff-mobile-file-option-${file.relPath}`}
                  >
                    <span className="cc-diff-file-item-inner">
                      <Badge tone={fileStatusTone(file.status)}>{file.status}</Badge>
                      <span className="cc-diff-file-path" translate="no">
                        <MiddleTruncate text={file.relPath} />
                      </span>
                      <span className="cc-diff-file-stats" translate="no">
                        <span className="cc-diff-file-stat-add">{`+${file.additions}`}</span>
                        <span className="cc-diff-file-stat-del">{`-${file.deletions}`}</span>
                      </span>
                    </span>
                  </Button>
                </div>
              );
            })}
          </div>
        </ResponsiveOverlay>
      ) : null}

      {/* Mobile iOS PWA Inline Comment Bottom Sheet (`>= 16px`, zero `autoFocus`, `isDirty` guard) */}
      {isMobile ? (
        <ResponsiveOverlay
          open={editingTarget !== null}
          onClose={() => {
            setEditingTarget(null);
            setEditingCommentId(null);
            setDraftBody('');
            setCommentError(null);
          }}
          title={editingCommentId ? '编辑行内审阅批注' : '添加行内审阅批注'}
          altitude="overlay"
          desktopVariant="modal"
          isDirty={draftBody.trim().length > 0}
          dirtyConfirm={{
            message: '当前批注尚未保存，确认放弃？',
            discardLabel: '放弃批注',
            keepLabel: '继续编辑',
          }}
          data-testid="diff-mobile-comment-sheet"
        >
          {editingTarget ? (
            <InlineCommentEditor
              relPath={editingTarget.relPath}
              lineNo={editingTarget.lineNo}
              side={editingTarget.side}
              hostAlias={host.alias}
              isMobile
              isEditingExisting={editingCommentId !== null}
              saving={savingComment}
              errorMessage={commentError}
              value={draftBody}
              onChange={setDraftBody}
              onSave={handleSaveComment}
              onCancel={handleCancelComment}
              onRetryClearError={handleClearCommentError}
            />
          ) : null}
        </ResponsiveOverlay>
      ) : null}
    </aside>
  );
}

function areDiffInspectorPropsEqual(
  prev: DiffInspectorPanelProps,
  next: DiffInspectorPanelProps,
): boolean {
  return (
    prev.host.hostId === next.host.hostId &&
    prev.host.alias === next.host.alias &&
    prev.host.online === next.host.online &&
    prev.host.osKind === next.host.osKind &&
    prev.host.routeTier === next.host.routeTier &&
    prev.host.rttMs === next.host.rttMs &&
    (prev.snapshot?.phase ?? null) === (next.snapshot?.phase ?? null) &&
    (prev.snapshot?.routeTier ?? null) === (next.snapshot?.routeTier ?? null) &&
    prev.task.taskId === next.task.taskId &&
    (prev.task.status === 'cancelled') === (next.task.status === 'cancelled') &&
    prev.task.worktreePath === next.task.worktreePath &&
    prev.isMobile === next.isMobile &&
    prev.workspaceDiffRev === next.workspaceDiffRev &&
    prev.liveComments === next.liveComments &&
    (prev.focusedTarget?.relPath ?? null) === (next.focusedTarget?.relPath ?? null) &&
    (prev.focusedTarget?.seq ?? null) === (next.focusedTarget?.seq ?? null) &&
    prev.onOpenIdeSettings === next.onOpenIdeSettings &&
    prev.onOpenDisposeTask === next.onOpenDisposeTask &&
    prev.disposeDisabledReason === next.disposeDisabledReason &&
    prev.onReworkSubmitted === next.onReworkSubmitted &&
    prev.onChangedFilesLoaded === next.onChangedFilesLoaded &&
    prev.onCommentsCountChange === next.onCommentsCountChange &&
    prev.onEditorDirtyChange === next.onEditorDirtyChange
  );
}

export const DiffInspectorPanel = memo(DiffInspectorPanelInner, areDiffInspectorPropsEqual);
