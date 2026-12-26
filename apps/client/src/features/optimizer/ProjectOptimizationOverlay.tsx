import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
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
import type {
  AppError,
  EffortLevel,
  HarnessKind,
  HostConnectionSnapshot,
  HostSummary,
  OfflineQueueItem,
  OptimizationConsoleSnapshotDto,
  OptimizationDiffResultDto,
  OptimizationFindingSeverity,
  OptimizationFindingStatus,
  OptimizationRole,
  OptimizationRoleOverrideDto,
  OptimizationRunDto,
  PendingApprovalSummary,
  ProjectOptimizationConfigDto,
  ProjectSummary,
} from '../../bridge/generated';
import type { ClientBridge } from '../../bridge/types';
import {
  DEFAULT_TRIPLE_BY_HARNESS,
  EFFORT_LABELS,
  EFFORT_OPTIONS,
  HARNESS_LABELS,
  HARNESS_OPTIONS,
  OPTIMIZATION_ROLES_ORDER,
  OPTIMIZATION_ROLE_META,
  buildFeatureTreeHierarchy,
  computeCooldownRemainingHours,
  filterFindingsByStatus,
  formatDurationMs,
  formatZhNumber,
  formatZhTimestamp,
  getBaselineStateMeta,
  getDiffTierMeta,
  getDispositionMeta,
  getFindingSeverityMeta,
  getFindingStatusMeta,
  getRoleStatusMeta,
  getSurfaceKindMeta,
  isReceiptBlake3Clean,
  normalizeOptimizerError,
  validateFiveFieldCron,
} from './optimizerModel';
import './Optimizer.css';

type DesktopPanelTab = 'specs' | 'findings' | 'diff';
type MobileConsoleTab = 'tree' | 'pipeline' | 'findings' | 'diff';
type SubmitPhase = 'idle' | 'silent_lock' | 'streaming' | 'escape_hatch';

export interface ProjectOptimizationOverlayProps {
  open: boolean;
  onClose: () => void;
  bridge: ClientBridge;
  host: HostSummary | null;
  projects: readonly ProjectSummary[];
  initialProjectId?: string | null;
  initialRunId?: string | null;
  connectionSnapshot?: HostConnectionSnapshot | null;
  pendingApprovals?: readonly PendingApprovalSummary[];
  offlineQueueItems?: readonly OfflineQueueItem[];
  initialSnapshot?: OptimizationConsoleSnapshotDto | null;
  onSnapshotChange?: (
    hostId: string,
    projectId: string,
    snapshot: OptimizationConsoleSnapshotDto,
  ) => void;
  onRevokeOfflineCommand?: (cmdId: string) => Promise<unknown>;
  isMobile?: boolean;
}

const FINDING_FILTER_OPTIONS: Array<{ id: OptimizationFindingStatus | 'all'; label: string }> = [
  { id: 'all', label: '全部' },
  { id: 'open', label: '待认领' },
  { id: 'claimed', label: '修复中' },
  { id: 'resolved', label: '已结项' },
  { id: 'skipped_poison_pill', label: '毒丸隔离' },
];

const SEVERITY_OPTIONS: Array<{ id: OptimizationFindingSeverity; label: string }> = [
  { id: 'high', label: '高优' },
  { id: 'medium', label: '常规' },
  { id: 'low', label: '建议' },
];

const DIFF_VIRTUALIZE_THRESHOLD = 50;

function cloneConfig(cfg: ProjectOptimizationConfigDto): ProjectOptimizationConfigDto {
  return {
    ...cfg,
    roleOverrides: cfg.roleOverrides.map((ro) => ({
      role: ro.role,
      triple: { ...ro.triple },
    })),
    fallbackTriples: cfg.fallbackTriples.map((t) => ({ ...t })),
  };
}

export function ProjectOptimizationOverlay({
  open,
  onClose,
  bridge,
  host,
  projects,
  initialProjectId = null,
  initialRunId = null,
  connectionSnapshot = null,
  pendingApprovals = [],
  offlineQueueItems = [],
  initialSnapshot = null,
  onSnapshotChange,
  onRevokeOfflineCommand,
  isMobile = false,
}: ProjectOptimizationOverlayProps) {
  const hostId = host?.hostId ?? null;
  const hostAlias = host?.alias ?? hostId ?? '';
  const isOffline =
    connectionSnapshot?.routeTier === 'offline' || connectionSnapshot?.phase === 'offline';

  const [selectedProjectId, setSelectedProjectId] = useState<string>(
    initialProjectId ?? projects[0]?.projectId ?? '',
  );
  const [snapshot, setSnapshot] = useState<OptimizationConsoleSnapshotDto | null>(initialSnapshot);
  const [loading, setLoading] = useState(false);
  const [loadingSlow, setLoadingSlow] = useState(false);
  const [selectedNodeKey, setSelectedNodeKey] = useState<string | null>(null);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(initialRunId);
  const [desktopTab, setDesktopTab] = useState<DesktopPanelTab>('specs');
  const [mobileTab, setMobileTab] = useState<MobileConsoleTab>('tree');
  const [findingFilter, setFindingFilter] = useState<OptimizationFindingStatus | 'all'>('all');

  // Diff viewer state (scroll container stays mounted across inline approvals!)
  const [diffResult, setDiffResult] = useState<OptimizationDiffResultDto | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);
  const [diffError, setDiffError] = useState<AppError | null>(null);
  const diffScrollRef = useRef<HTMLDivElement | null>(null);

  // Proposal discard negative feedback input
  const [discardReason, setDiscardReason] = useState('');

  // Inline feedback form state
  const [feedbackBody, setFeedbackBody] = useState('');
  const [feedbackFilePath, setFeedbackFilePath] = useState('');
  const [feedbackSeverity, setFeedbackSeverity] = useState<OptimizationFindingSeverity>('medium');
  const [feedbackError, setFeedbackError] = useState<string | null>(null);
  const [feedbackSuccessNotice, setFeedbackSuccessNotice] = useState<string | null>(null);

  // 3-stage deterministic latency envelope state
  const [submitPhase, setSubmitPhase] = useState<SubmitPhase>('idle');
  const [submitStageLabel, setSubmitStageLabel] = useState<string>('');
  const [actionError, setActionError] = useState<AppError | null>(null);
  const [inlineApprovalBusy, setInlineApprovalBusy] = useState(false);
  const [revokingCmdId, setRevokingCmdId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  // Nested Role Override & Schedule Config drawer state
  const [roleDrawerOpen, setRoleDrawerOpen] = useState(false);
  const [configDraft, setConfigDraft] = useState<ProjectOptimizationConfigDto | null>(null);
  const [cronError, setCronError] = useState<string | null>(null);
  const [savingConfig, setSavingConfig] = useState(false);

  const attemptSeqRef = useRef(0);
  const snapshotReqSeqRef = useRef(0);
  const diffReqSeqRef = useRef(0);
  const activeScopeRef = useRef<{ hostId: string | null; projectId: string }>({
    hostId,
    projectId: selectedProjectId,
  });
  activeScopeRef.current = { hostId, projectId: selectedProjectId };
  const activeRunIdRef = useRef<string | null>(null);
  const configDrawerDismissRef = useRef<(() => void) | null>(null);
  const stageTimer150Ref = useRef<number | null>(null);
  const stageTimer5000Ref = useRef<number | null>(null);
  const pendingEscapeActionRef = useRef<(() => Promise<void>) | null>(null);
  const pendingAbortResolveRef = useRef<((outcome: 'ok' | 'failed' | 'cancelled') => void) | null>(
    null,
  );
  const loadingTimerRef = useRef<number | null>(null);
  const cronDebounceRef = useRef<number | null>(null);
  const unmountedRef = useRef(false);

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      if (stageTimer150Ref.current !== null) window.clearTimeout(stageTimer150Ref.current);
      if (stageTimer5000Ref.current !== null) window.clearTimeout(stageTimer5000Ref.current);
      if (loadingTimerRef.current !== null) window.clearTimeout(loadingTimerRef.current);
      if (cronDebounceRef.current !== null) window.clearTimeout(cronDebounceRef.current);
    };
  }, []);

  // Sync active project when overlay opens or projects change
  useEffect(() => {
    if (!open) return;
    if (initialProjectId && projects.some((p) => p.projectId === initialProjectId)) {
      setSelectedProjectId(initialProjectId);
    } else if (!selectedProjectId || !projects.some((p) => p.projectId === selectedProjectId)) {
      setSelectedProjectId(projects[0]?.projectId ?? '');
    }
  }, [open, initialProjectId, projects, selectedProjectId]);

  useEffect(() => {
    if (open && initialRunId) {
      setSelectedRunId(initialRunId);
      setDesktopTab('diff');
      setMobileTab('diff');
    }
  }, [open, initialRunId]);

  // Keep local snapshot in sync when parent pushes updated snapshot
  useEffect(() => {
    if (initialSnapshot && initialSnapshot.projectId === selectedProjectId) {
      setSnapshot(initialSnapshot);
    }
  }, [initialSnapshot, selectedProjectId]);

  // Heartbeat timer while open
  useEffect(() => {
    if (!open) return;
    setNowMs(Date.now());
    const id = window.setInterval(() => setNowMs(Date.now()), 1_000);
    return () => window.clearInterval(id);
  }, [open]);

  const clearEnvelopeTimers = useCallback(() => {
    if (stageTimer150Ref.current !== null) {
      window.clearTimeout(stageTimer150Ref.current);
      stageTimer150Ref.current = null;
    }
    if (stageTimer5000Ref.current !== null) {
      window.clearTimeout(stageTimer5000Ref.current);
      stageTimer5000Ref.current = null;
    }
  }, []);

  const refreshSnapshot = useCallback(
    async (targetHostId: string, targetProjectId: string, silent = false) => {
      if (!targetHostId || !targetProjectId) return;
      const reqSeq = ++snapshotReqSeqRef.current;
      const isCurrent = () =>
        !unmountedRef.current &&
        snapshotReqSeqRef.current === reqSeq &&
        activeScopeRef.current.hostId === targetHostId &&
        activeScopeRef.current.projectId === targetProjectId;
      if (!silent) {
        setLoading(true);
        setLoadingSlow(false);
        if (loadingTimerRef.current !== null) window.clearTimeout(loadingTimerRef.current);
        loadingTimerRef.current = window.setTimeout(() => {
          if (isCurrent()) setLoadingSlow(true);
        }, 150);
      }
      try {
        const next = await bridge.getOptimizationConsoleSnapshot(targetHostId, targetProjectId);
        if (!isCurrent()) return;
        setSnapshot(next);
        onSnapshotChange?.(targetHostId, targetProjectId, next);
      } catch (err) {
        if (isCurrent() && !silent) {
          setActionError(normalizeOptimizerError(err, hostAlias));
        }
      } finally {
        if (snapshotReqSeqRef.current === reqSeq) {
          if (loadingTimerRef.current !== null) {
            window.clearTimeout(loadingTimerRef.current);
            loadingTimerRef.current = null;
          }
          if (!unmountedRef.current && !silent) {
            setLoading(false);
            setLoadingSlow(false);
          }
        }
      }
    },
    [bridge, hostAlias, onSnapshotChange],
  );

  // Initial load on open / project switch
  useEffect(() => {
    if (!open || !hostId || !selectedProjectId) return;
    void refreshSnapshot(hostId, selectedProjectId, false);
  }, [open, hostId, selectedProjectId, refreshSnapshot]);

  // Subscribe to real-time System 2 & approval events while open
  useEffect(() => {
    if (!open || !hostId || !selectedProjectId) return;
    return bridge.subscribeEvents(hostId, (batch) => {
      const relevant = batch.some(
        (env) =>
          env.event.kind === 'optimization_feature_tree_updated' ||
          env.event.kind === 'optimization_config_updated' ||
          env.event.kind === 'optimization_finding_upserted' ||
          env.event.kind === 'optimization_run_updated' ||
          env.event.kind === 'approval_requested' ||
          env.event.kind === 'approval_resolved' ||
          env.event.kind === 'learning_item_upserted' ||
          env.event.kind === 'learning_episode_captured',
      );
      if (relevant) {
        void refreshSnapshot(hostId, selectedProjectId, true);
      }
    });
  }, [open, hostId, selectedProjectId, bridge, refreshSnapshot]);

  // Keep selected node & selected run pointed at valid entries
  useEffect(() => {
    if (!snapshot) return;
    const hasSelectedNode =
      selectedNodeKey && snapshot.featureNodes.some((n) => n.nodeKey === selectedNodeKey);
    if (!hasSelectedNode) {
      const preferred =
        snapshot.nextCandidate?.nodeKey ??
        snapshot.featureNodes.find((n) => n.level === 3)?.nodeKey ??
        snapshot.featureNodes[0]?.nodeKey ??
        null;
      setSelectedNodeKey(preferred);
    }
    const hasSelectedRun =
      selectedRunId && snapshot.recentRuns.some((r) => r.runId === selectedRunId);
    if (!hasSelectedRun) {
      setSelectedRunId(snapshot.recentRuns[0]?.runId ?? null);
    }
  }, [snapshot, selectedNodeKey, selectedRunId]);

  const selectedRun: OptimizationRunDto | null = useMemo(() => {
    if (!snapshot || snapshot.recentRuns.length === 0) return null;
    return (
      snapshot.recentRuns.find((r) => r.runId === selectedRunId) ?? snapshot.recentRuns[0] ?? null
    );
  }, [snapshot, selectedRunId]);

  activeRunIdRef.current = selectedRun?.runId ?? null;

  const loadRunDiff = useCallback(
    async (targetHostId: string, targetRunId: string) => {
      const reqSeq = ++diffReqSeqRef.current;
      const isCurrent = () =>
        !unmountedRef.current &&
        diffReqSeqRef.current === reqSeq &&
        activeScopeRef.current.hostId === targetHostId &&
        activeRunIdRef.current === targetRunId;
      setDiffLoading(true);
      setDiffError(null);
      try {
        const res = await bridge.getOptimizationDiff(targetHostId, targetRunId);
        if (!isCurrent()) return;
        setDiffResult(res);
      } catch (err) {
        if (!isCurrent()) return;
        setDiffError(normalizeOptimizerError(err, hostAlias));
      } finally {
        if (isCurrent()) {
          setDiffLoading(false);
        }
      }
    },
    [bridge, hostAlias],
  );

  // Fetch 3-tier diff whenever selected run changes (without remounting scroll container)
  useEffect(() => {
    if (!open || !hostId || !selectedRun?.runId) {
      diffReqSeqRef.current += 1;
      setDiffResult(null);
      setDiffLoading(false);
      setDiffError(null);
      return;
    }
    void loadRunDiff(hostId, selectedRun.runId);
  }, [open, hostId, selectedRun?.runId, selectedRun?.disposition, loadRunDiff]);

  // Surface run-level error codes (OPTIMIZER_GATE_FAILED / OPTIMIZER_READONLY_ROLE_MUTATED)
  const selectedRunError: AppError | null = useMemo(() => {
    if (!selectedRun) return null;
    if (
      selectedRun.errorCode === 'OPTIMIZER_GATE_FAILED' ||
      selectedRun.disposition === 'gate_failed'
    ) {
      return {
        code: 'OPTIMIZER_GATE_FAILED',
        hostId: hostAlias,
        harness: null,
        summary:
          selectedRun.rootCauseExcerpt ??
          selectedRun.gateEvaluation?.rootCauseExcerpt ??
          '四重确定性门禁未通过，已自动阻止合入并保留根因摘要与 Diff 快照',
        recovery: { kind: 'inspect_gate_diff', label: '查看根因摘要与 Diff' },
      };
    }
    if (
      selectedRun.errorCode === 'OPTIMIZER_READONLY_ROLE_MUTATED' ||
      selectedRun.disposition === 'readonly_mutated'
    ) {
      return {
        code: 'OPTIMIZER_READONLY_ROLE_MUTATED',
        hostId: hostAlias,
        harness: null,
        summary:
          selectedRun.rootCauseExcerpt ??
          '只读角色在隔离工作树中产生文件漂移（BLAKE3 校验不一致），已安全回滚并中止本轮',
        recovery: { kind: 'retry_operation', label: '切换冷区切片重试' },
      };
    }
    return null;
  }, [selectedRun, hostAlias]);

  // Detect active inline sandbox tool approval
  const activeInlineApproval: {
    run: OptimizationRunDto;
    approval: PendingApprovalSummary | null;
  } | null = useMemo(() => {
    if (!snapshot) return null;
    const waitingRun = snapshot.recentRuns.find(
      (r) =>
        Boolean(r.pendingApprovalId) &&
        (r.disposition === 'running' || r.disposition === 'preparing'),
    );
    if (!waitingRun || !waitingRun.pendingApprovalId) return null;
    const matched =
      pendingApprovals.find((a) => a.approvalId === waitingRun.pendingApprovalId) ?? null;
    return { run: waitingRun, approval: matched };
  }, [snapshot, pendingApprovals]);

  const offlineOptimizationItems = useMemo(
    () =>
      offlineQueueItems.filter(
        (item) =>
          item.summaryLabel.includes('自优化') ||
          item.summaryLabel.includes('功能树') ||
          item.summaryLabel.includes('提案') ||
          item.summaryLabel.includes('/feedback'),
      ),
    [offlineQueueItems],
  );

  const treeHierarchy = useMemo(
    () => buildFeatureTreeHierarchy(snapshot?.featureNodes ?? []),
    [snapshot?.featureNodes],
  );

  const selectedNode = useMemo(() => {
    if (!snapshot || !selectedNodeKey) return null;
    return snapshot.featureNodes.find((n) => n.nodeKey === selectedNodeKey) ?? null;
  }, [snapshot, selectedNodeKey]);

  const activeL2Node = useMemo(() => {
    if (!snapshot || !selectedNode) return null;
    if (selectedNode.level === 2) return selectedNode;
    if (selectedNode.level === 3 && selectedNode.parentKey) {
      return snapshot.featureNodes.find((n) => n.nodeKey === selectedNode.parentKey) ?? null;
    }
    if (selectedNode.level === 1) {
      return (
        snapshot.featureNodes.find(
          (n) => n.level === 2 && n.parentKey === selectedNode.nodeKey,
        ) ?? null
      );
    }
    return null;
  }, [snapshot, selectedNode]);

  const selectedCooldownHours = useMemo(() => {
    if (!selectedNode || selectedNode.level !== 3) return null;
    return computeCooldownRemainingHours(selectedNode, nowMs);
  }, [selectedNode, nowMs]);

  const filteredFindings = useMemo(
    () => filterFindingsByStatus(snapshot?.findings ?? [], findingFilter),
    [snapshot?.findings, findingFilter],
  );

  // Generic 3-stage deterministic async envelope executor
  const runWithEnvelope = useCallback(
    async (
      stageCopy: string,
      task: (preferOfflineMailbox?: boolean) => Promise<{ clientCmdId: string; queuedOffline: boolean }>,
      onSuccess?: (res: { clientCmdId: string; queuedOffline: boolean }) => void,
    ): Promise<'ok' | 'failed' | 'cancelled'> => {
      const prevAbort = pendingAbortResolveRef.current;
      pendingAbortResolveRef.current = null;
      prevAbort?.('cancelled');

      const seq = ++attemptSeqRef.current;
      clearEnvelopeTimers();
      setActionError(null);
      setSubmitPhase('silent_lock');
      setSubmitStageLabel(stageCopy);

      const abortPromise = new Promise<'ok' | 'failed' | 'cancelled'>((resolve) => {
        pendingAbortResolveRef.current = resolve;
      });

      pendingEscapeActionRef.current = async () => {
        if (attemptSeqRef.current !== seq) return;
        attemptSeqRef.current += 1;
        clearEnvelopeTimers();
        pendingEscapeActionRef.current = null;
        setSubmitPhase('idle');
        const abort = pendingAbortResolveRef.current;
        pendingAbortResolveRef.current = null;
        try {
          const offlineRes = await task(true);
          if (!unmountedRef.current) {
            onSuccess?.(offlineRes);
            if (hostId && selectedProjectId) {
              void refreshSnapshot(hostId, selectedProjectId, true);
            }
          }
          abort?.('ok');
        } catch (err) {
          if (!unmountedRef.current) {
            setActionError(normalizeOptimizerError(err, hostAlias));
          }
          abort?.('failed');
        } finally {
          if (!unmountedRef.current) {
            setInlineApprovalBusy(false);
            setSavingConfig(false);
          }
        }
      };

      stageTimer150Ref.current = window.setTimeout(() => {
        if (attemptSeqRef.current !== seq || unmountedRef.current) return;
        setSubmitPhase('streaming');
      }, 150);

      stageTimer5000Ref.current = window.setTimeout(() => {
        if (attemptSeqRef.current !== seq || unmountedRef.current) return;
        setSubmitPhase('escape_hatch');
      }, 5_000);

      const inFlightPromise: Promise<'ok' | 'failed' | 'cancelled'> = (async () => {
        try {
          const res = await task(false);
          if (attemptSeqRef.current !== seq || unmountedRef.current) return 'cancelled';
          clearEnvelopeTimers();
          pendingEscapeActionRef.current = null;
          pendingAbortResolveRef.current = null;
          setSubmitPhase('idle');
          onSuccess?.(res);
          if (hostId && selectedProjectId) {
            void refreshSnapshot(hostId, selectedProjectId, true);
          }
          return 'ok';
        } catch (err) {
          if (attemptSeqRef.current !== seq || unmountedRef.current) return 'cancelled';
          clearEnvelopeTimers();
          pendingEscapeActionRef.current = null;
          pendingAbortResolveRef.current = null;
          setSubmitPhase('idle');
          setActionError(normalizeOptimizerError(err, hostAlias));
          return 'failed';
        }
      })();

      return Promise.race([inFlightPromise, abortPromise]);
    },
    [clearEnvelopeTimers, hostAlias, hostId, selectedProjectId, refreshSnapshot],
  );

  const handleCancelEnvelope = useCallback(() => {
    attemptSeqRef.current += 1;
    clearEnvelopeTimers();
    pendingEscapeActionRef.current = null;
    setSubmitPhase('idle');
    setInlineApprovalBusy(false);
    setSavingConfig(false);
    const abort = pendingAbortResolveRef.current;
    pendingAbortResolveRef.current = null;
    abort?.('cancelled');
  }, [clearEnvelopeTimers]);

  const handleQueueOfflineEscape = useCallback(() => {
    const fn = pendingEscapeActionRef.current;
    if (fn) void fn();
  }, []);

  const handleInitFeatureTree = useCallback(async () => {
    if (!hostId || !selectedProjectId) return;
    await runWithEnvelope('正在初始化项目三级功能树与 L2 整批微规格卡…', (preferOffline) =>
      bridge.initOptimizationFeatureTree(
        hostId,
        selectedProjectId,
        preferOffline ? { preferOfflineMailbox: true } : undefined,
      ),
    );
  }, [hostId, selectedProjectId, runWithEnvelope, bridge]);

  const handleStartRun = useCallback(
    async (targetNodeKey: string | null, force = false) => {
      if (!hostId || !selectedProjectId) return;
      const roleStage = '正在隔离 Worktree 中执行「Scanner」阶段…';
      await runWithEnvelope(
        roleStage,
        (preferOffline) =>
          bridge.startOptimizationRun(
            hostId,
            { projectId: selectedProjectId, targetNodeKey, force },
            preferOffline ? { preferOfflineMailbox: true } : undefined,
          ),
        () => {
          setSelectedRunId(null);
          if (isMobile) setMobileTab('pipeline');
        },
      );
    },
    [hostId, selectedProjectId, runWithEnvelope, bridge, isMobile],
  );

  const handleSwitchColdSlice = useCallback(() => {
    if (!snapshot?.nextCandidate) return;
    setSelectedNodeKey(snapshot.nextCandidate.nodeKey);
    setActionError(null);
  }, [snapshot?.nextCandidate]);

  const handleApproveMerge = useCallback(async () => {
    if (!hostId || !selectedRun) return;
    await runWithEnvelope('正在校验四重门禁并安全合入主分支…', (preferOffline) =>
      bridge.approveOptimizationMerge(hostId, selectedRun.runId, {
        projectId: selectedRun.projectId,
        preferOfflineMailbox: preferOffline,
      }),
    );
  }, [hostId, selectedRun, runWithEnvelope, bridge]);

  const handleDiscardRun = useCallback(async () => {
    if (!hostId || !selectedRun) return;
    const reasonText = discardReason.trim() || undefined;
    const outcome = await runWithEnvelope('正在清理隔离沙箱并写入 System 1 负向反馈…', (preferOffline) =>
      bridge.discardOptimizationRun(hostId, selectedRun.runId, reasonText, {
        projectId: selectedRun.projectId,
        preferOfflineMailbox: preferOffline,
      }),
    );
    if (outcome === 'ok') {
      setDiscardReason('');
    }
  }, [hostId, selectedRun, discardReason, runWithEnvelope, bridge]);

  const handleSubmitInlineFeedback = useCallback(async () => {
    if (!hostId || !selectedProjectId) return;
    const trimmed = feedbackBody.trim();
    if (trimmed.length === 0) {
      setFeedbackError('请输入问题描述或改进建议后再写入问题池');
      return;
    }
    setFeedbackError(null);
    setFeedbackSuccessNotice(null);
    const savedBody = feedbackBody;
    const outcome = await runWithEnvelope('正在写入项目自优化问题池…', (preferOffline) =>
      bridge.submitOptimizationFeedback(hostId, selectedProjectId, trimmed, {
        nodeKey: selectedNode?.level === 3 ? selectedNode.nodeKey : null,
        filePath: feedbackFilePath.trim() || null,
        severity: feedbackSeverity,
        preferOfflineMailbox: preferOffline,
      }),
    );
    if (outcome === 'ok') {
      setFeedbackBody('');
      setFeedbackFilePath('');
      setFeedbackSuccessNotice('已写入扫修分离问题池，下一轮巡检将优先认领');
    } else if (outcome === 'failed') {
      // Zero-loss draft restore
      setFeedbackBody(savedBody);
    }
  }, [
    hostId,
    selectedProjectId,
    feedbackBody,
    feedbackFilePath,
    feedbackSeverity,
    selectedNode,
    runWithEnvelope,
    bridge,
  ]);

  const handleInlineSandboxApproval = useCallback(
    async (decision: 'allow_once' | 'reject') => {
      if (!hostId || !activeInlineApproval?.run.pendingApprovalId || inlineApprovalBusy) return;
      const approvalId = activeInlineApproval.run.pendingApprovalId;
      setInlineApprovalBusy(true);
      try {
        await runWithEnvelope(
          decision === 'allow_once'
            ? '正在放行沙箱工具并续跑隔离工作树…'
            : '正在拒绝沙箱工具并中止本轮巡检…',
          (preferOffline) => {
            const cmd = {
              type: 'resolve_approval' as const,
              approval_id: approvalId,
              decision,
              updated_input_json: null,
              trust_prefix: null,
            };
            return preferOffline
              ? bridge.sendCommand(hostId, cmd, { preferOfflineMailbox: true })
              : bridge.sendCommand(hostId, cmd);
          },
        );
      } finally {
        if (!unmountedRef.current) setInlineApprovalBusy(false);
      }
    },
    [hostId, activeInlineApproval, inlineApprovalBusy, runWithEnvelope, bridge],
  );

  // Nested Role Override & Schedule Config drawer logic
  const handleOpenConfigDrawer = useCallback(() => {
    if (!snapshot) return;
    setActionError(null);
    setConfigDraft(cloneConfig(snapshot.config));
    setCronError(validateFiveFieldCron(snapshot.config.cronExpr));
    setRoleDrawerOpen(true);
  }, [snapshot]);

  const hasEmptyRoleModelId = useMemo(
    () => Boolean(configDraft?.roleOverrides.some((ro) => ro.triple.modelId.trim().length === 0)),
    [configDraft],
  );

  const isConfigDirty = useMemo(() => {
    if (!roleDrawerOpen || !configDraft || !snapshot) return false;
    return JSON.stringify(configDraft) !== JSON.stringify(snapshot.config);
  }, [roleDrawerOpen, configDraft, snapshot]);

  const handleCronDraftChange = useCallback((nextCron: string) => {
    setConfigDraft((prev) => (prev ? { ...prev, cronExpr: nextCron } : prev));
    if (cronDebounceRef.current !== null) window.clearTimeout(cronDebounceRef.current);
    cronDebounceRef.current = window.setTimeout(() => {
      if (!unmountedRef.current) {
        setCronError(validateFiveFieldCron(nextCron));
      }
    }, 200);
  }, []);

  const handleToggleRoleOverride = useCallback((role: OptimizationRole) => {
    setConfigDraft((prev) => {
      if (!prev) return prev;
      const exists = prev.roleOverrides.some((ro) => ro.role === role);
      const nextOverrides: OptimizationRoleOverrideDto[] = exists
        ? prev.roleOverrides.filter((ro) => ro.role !== role)
        : [
            ...prev.roleOverrides,
            { role, triple: { ...DEFAULT_TRIPLE_BY_HARNESS.claude } },
          ];
      return { ...prev, roleOverrides: nextOverrides };
    });
  }, []);

  const handleUpdateRoleOverride = useCallback(
    (
      role: OptimizationRole,
      patch: Partial<{ harness: HarnessKind; modelId: string; effort: EffortLevel }>,
    ) => {
      setConfigDraft((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          roleOverrides: prev.roleOverrides.map((ro) => {
            if (ro.role !== role) return ro;
            const nextHarness = patch.harness ?? ro.triple.harness;
            const nextModel =
              patch.modelId !== undefined
                ? patch.modelId
                : patch.harness && patch.harness !== ro.triple.harness
                  ? DEFAULT_TRIPLE_BY_HARNESS[patch.harness].modelId
                  : ro.triple.modelId;
            return {
              ...ro,
              triple: {
                harness: nextHarness,
                modelId: nextModel,
                effort: patch.effort ?? ro.triple.effort,
              },
            };
          }),
        };
      });
    },
    [],
  );

  const handleSaveConfigDrawer = useCallback(async () => {
    if (!hostId || !configDraft) return;
    const cronValidation = validateFiveFieldCron(configDraft.cronExpr);
    if (cronValidation) {
      setCronError(cronValidation);
      return;
    }
    if (hasEmptyRoleModelId) {
      return;
    }
    setSavingConfig(true);
    try {
      const outcome = await runWithEnvelope('正在保存 6 角色模型覆盖与巡检调度配置…', (preferOffline) =>
        bridge.updateOptimizationConfig(
          hostId,
          configDraft,
          preferOffline ? { preferOfflineMailbox: true } : undefined,
        ),
      );
      if (!unmountedRef.current && outcome === 'ok') {
        setRoleDrawerOpen(false);
      }
    } finally {
      if (!unmountedRef.current) {
        setSavingConfig(false);
      }
    }
  }, [hostId, configDraft, hasEmptyRoleModelId, runWithEnvelope, bridge]);

  const isActionBusy = submitPhase !== 'idle' || savingConfig;

  const activeHeartbeatSecs = useMemo(() => {
    if (!selectedRun) return 0;
    const base = selectedRun.lastHeartbeatMs || selectedRun.startedAtMs;
    return Math.max(0, Math.floor((nowMs - base) / 1_000));
  }, [selectedRun, nowMs]);

  const activeStreamingRoleLabel = useMemo(() => {
    if (selectedRun?.currentRole) {
      return OPTIMIZATION_ROLE_META[selectedRun.currentRole].label;
    }
    return 'Implementer';
  }, [selectedRun?.currentRole]);

  const renderTreeColumn = () => (
    <section
      className="cc-opt-tree-col"
      aria-label="三级功能树"
      data-testid="optimizer-feature-tree"
    >
      <div className="cc-opt-section-head">
        <h3 className="cc-opt-section-title">三级功能树（L1 → L2 → L3）</h3>
        <Badge tone="neutral" numeric>
          {formatZhNumber(snapshot?.featureNodes.length ?? 0)} 节点
        </Badge>
      </div>
      {treeHierarchy.map((domain) => (
        <div key={domain.l1.nodeKey} className="cc-opt-domain-block">
          <div className="cc-opt-l1-title">
            <span>{domain.l1.title}</span>
            <Badge tone={getSurfaceKindMeta(domain.l1.surfaceKind).tone}>
              {getSurfaceKindMeta(domain.l1.surfaceKind).label}
            </Badge>
          </div>
          {domain.l2Groups.map(({ l2, l3Children }) => (
            <div key={l2.nodeKey} className="cc-opt-l2-block">
              <Button
                variant={selectedNodeKey === l2.nodeKey ? 'secondary' : 'ghost'}
                size="sm"
                onClick={() => setSelectedNodeKey(l2.nodeKey)}
                data-testid={`optimizer-node-${l2.nodeKey}`}
              >
                <span>
                  L2 · {l2.title}（{formatZhNumber(l2.microSpecs.length)} 卡）
                </span>
              </Button>
              {l3Children.map((l3) => {
                const cdHours = computeCooldownRemainingHours(l3, nowMs);
                const isNextCold = snapshot?.nextCandidate?.nodeKey === l3.nodeKey;
                const isSelected = selectedNodeKey === l3.nodeKey;
                return (
                  <Button
                    key={l3.nodeKey}
                    variant={isSelected ? 'primary' : 'ghost'}
                    size="sm"
                    onClick={() => {
                      setSelectedNodeKey(l3.nodeKey);
                      if (!isMobile) setDesktopTab('specs');
                    }}
                    data-testid={`optimizer-node-${l3.nodeKey}`}
                  >
                    <span className="cc-opt-node-head">
                      <span>L3 · {l3.title}</span>
                      <span className="cc-opt-node-meta">
                        <Badge tone={getSurfaceKindMeta(l3.surfaceKind).tone}>
                          {getSurfaceKindMeta(l3.surfaceKind).label}
                        </Badge>
                        {isNextCold ? <Badge tone="success">冷区推荐</Badge> : null}
                        {cdHours !== null ? (
                          <Badge tone="warning" numeric>
                            冷却 {cdHours}h
                          </Badge>
                        ) : null}
                        <span className="cc-opt-tabular">
                          覆盖 {formatZhNumber(l3.coverageRuns)}
                        </span>
                      </span>
                    </span>
                  </Button>
                );
              })}
            </div>
          ))}
        </div>
      ))}
    </section>
  );

  const renderPipelineStepperCard = () => {
    const run = selectedRun;
    return (
      <section
        className="cc-opt-section-card"
        aria-label="6 角色隔离流水线与四重门禁"
        data-testid="optimizer-pipeline-section"
      >
        <div className="cc-opt-section-head">
          <h3 className="cc-opt-section-title">6 角色流水线与四重门禁</h3>
          {run ? (
            <div className="cc-opt-node-meta">
              <Badge tone={getDispositionMeta(run.disposition).tone}>
                {getDispositionMeta(run.disposition).label}
              </Badge>
              <Badge tone={getBaselineStateMeta(run.baselineState).tone}>
                {getBaselineStateMeta(run.baselineState).label}
              </Badge>
              <Badge tone="neutral" numeric>
                返工 {run.reworkRound} 轮
              </Badge>
              <span className="cc-opt-tabular">心跳 {activeHeartbeatSecs}s 前</span>
            </div>
          ) : null}
        </div>

        {snapshot && snapshot.recentRuns.length > 0 ? (
          <div className="cc-opt-run-strip" role="tablist" aria-label="最近自优化轮次">
            {snapshot.recentRuns.map((r) => (
              <Button
                key={r.runId}
                variant={r.runId === selectedRun?.runId ? 'primary' : 'secondary'}
                size="sm"
                role="tab"
                aria-selected={r.runId === selectedRun?.runId}
                onClick={() => setSelectedRunId(r.runId)}
                data-testid={`optimizer-run-pill-${r.runId}`}
              >
                <span translate="no">{r.nodeKey}</span>
                <Badge tone={getDispositionMeta(r.disposition).tone}>
                  {getDispositionMeta(r.disposition).label}
                </Badge>
              </Button>
            ))}
          </div>
        ) : (
          <p className="cc-opt-inline-hint">
            当前项目暂无历史运行记录，点击右上角「自动冷区巡检」即可启动首轮 6 角色隔离沙箱巡检。
          </p>
        )}

        {run && (run.disposition === 'running' || run.disposition === 'preparing') ? (
          <div
            className="cc-opt-stage-bar"
            role="status"
            data-testid="optimizer-running-role-banner"
          >
            <span>
              正在隔离 Worktree 中执行「{activeStreamingRoleLabel}」阶段…（心跳 {activeHeartbeatSecs}s）
            </span>
            {run.worktreeBranch ? <MiddleTruncate text={run.worktreeBranch} /> : null}
          </div>
        ) : null}

        {run ? (
          <>
            <div className="cc-opt-stepper-grid" data-testid="optimizer-six-role-stepper">
              {OPTIMIZATION_ROLES_ORDER.map((role) => {
                const receipt = run.roleReceipts.find((r) => r.role === role);
                const meta = OPTIMIZATION_ROLE_META[role];
                const isActive = run.currentRole === role && run.disposition === 'running';
                const status = receipt?.status ?? (isActive ? 'running' : 'pending');
                const statusMeta = getRoleStatusMeta(status);
                const isFailed = status === 'failed' || status === 'mutated_violation';
                const blake3Clean = receipt ? isReceiptBlake3Clean(receipt) : true;
                return (
                  <div
                    key={role}
                    className={`cc-opt-role-card${isActive ? ' cc-opt-role-card--active' : ''}${isFailed ? ' cc-opt-role-card--failed' : ''}`}
                    data-testid={`optimizer-role-step-${role}`}
                  >
                    <div className="cc-opt-role-head">
                      <span>
                        {meta.shortLabel} <span translate="no">{meta.label}</span>
                      </span>
                      <Badge tone={statusMeta.tone}>{statusMeta.label}</Badge>
                    </div>
                    <div className="cc-opt-node-meta">
                      {receipt ? (
                        <>
                          <span translate="no">{receipt.triple.modelId}</span>
                          <span>{formatDurationMs(receipt.completedAtMs - receipt.startedAtMs)}</span>
                          {meta.readOnly ? (
                            <Badge tone={blake3Clean ? 'success' : 'danger'}>
                              {blake3Clean ? 'BLAKE3 一致' : 'BLAKE3 漂移'}
                            </Badge>
                          ) : null}
                        </>
                      ) : (
                        <span>{meta.summary}</span>
                      )}
                    </div>
                    {receipt?.summary ? (
                      <p className="cc-opt-role-summary">{receipt.summary}</p>
                    ) : null}
                  </div>
                );
              })}
            </div>

            {run.gateEvaluation ? (
              <div className="cc-opt-gates-grid" data-testid="optimizer-four-gates-grid">
                {run.gateEvaluation.checks.map((gate) => (
                  <div
                    key={gate.gateNo}
                    className={`cc-opt-gate-item${gate.passed ? '' : ' cc-opt-gate-item--fail'}`}
                    data-testid={`optimizer-gate-${gate.gateNo}`}
                  >
                    <div className="cc-opt-role-head">
                      <span>{gate.gateName}</span>
                      <Badge tone={gate.passed ? 'success' : 'danger'}>
                        {gate.passed ? '通过' : '拦截'}
                      </Badge>
                    </div>
                    <span>{gate.detail}</span>
                  </div>
                ))}
              </div>
            ) : null}
          </>
        ) : null}
      </section>
    );
  };

  const renderMicroSpecDeck = () => {
    const cards = activeL2Node?.microSpecs ?? [];
    const targetSliceKey = selectedNode?.level === 3 ? selectedNode.nodeKey : null;
    const isSliceInCooldown = selectedCooldownHours !== null;
    return (
      <section
        className="cc-opt-section-card"
        aria-label="L2 整批微规格卡 Deck"
        data-testid="optimizer-micro-spec-deck"
      >
        <div className="cc-opt-section-head">
          <div>
            <h3 className="cc-opt-section-title">
              L2 整批七态微规格卡 Deck
              {activeL2Node ? ` · ${activeL2Node.title}` : ''}
            </h3>
            {selectedNode ? (
              <p className="cc-opt-inline-hint">
                当前选中节点：<code translate="no">{selectedNode.nodeKey}</code> ·{' '}
                {selectedNode.summary}
              </p>
            ) : null}
          </div>
          {targetSliceKey ? (
            <Button
              variant="primary"
              size="sm"
              disabled={isActionBusy || isSliceInCooldown || Boolean(activeInlineApproval)}
              onClick={() => {
                void handleStartRun(targetSliceKey, false);
              }}
              data-testid="optimizer-run-slice-btn"
            >
              巡检此切片
            </Button>
          ) : null}
        </div>

        {isSliceInCooldown && selectedNode ? (
          <div
            className="cc-opt-cooldown-guard"
            role="status"
            data-testid="optimizer-cooldown-guard"
          >
            <span>
              该功能切片当前处于退避冷却期（剩余{' '}
              <span className="cc-opt-tabular">{selectedCooldownHours}h</span>
              ），可切换冷区切片或强制巡检
            </span>
            <div className="cc-opt-header-actions">
              {snapshot?.nextCandidate ? (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleSwitchColdSlice}
                  data-testid="optimizer-guard-switch-cold-btn"
                >
                  切换冷区切片
                </Button>
              ) : null}
              <Button
                variant="danger"
                size="sm"
                disabled={isActionBusy}
                onClick={() => {
                  void handleStartRun(selectedNode.nodeKey, true);
                }}
                data-testid="optimizer-guard-force-run-btn"
              >
                强制立即巡检
              </Button>
            </div>
          </div>
        ) : null}

        {cards.length > 0 ? (
          <div className="cc-opt-spec-grid">
            {cards.map((card) => (
              <article
                key={card.cardId}
                className="cc-opt-spec-card"
                data-testid={`optimizer-spec-card-${card.l3NodeKey}`}
              >
                <div className="cc-opt-section-head">
                  <strong>{card.title}</strong>
                  <Badge tone={getSurfaceKindMeta(card.surfaceKind).tone}>
                    {getSurfaceKindMeta(card.surfaceKind).label}
                  </Badge>
                </div>
                <div className="cc-opt-node-meta">
                  <span>切片键：</span>
                  <span className="cc-opt-code-chip" translate="no">
                    {card.l3NodeKey}
                  </span>
                </div>
                <div className="cc-opt-code-list">
                  {card.allowedPaths.map((p) => (
                    <span key={p} className="cc-opt-code-chip" translate="no">
                      <MiddleTruncate text={p} />
                    </span>
                  ))}
                </div>
                {card.neighborInvariants.length > 0 ? (
                  <p className="cc-opt-inline-hint">
                    邻域不变量：{card.neighborInvariants.join('；')}
                  </p>
                ) : null}
                {card.fastVerifyCommands.length > 0 ? (
                  <div className="cc-opt-code-list">
                    {card.fastVerifyCommands.map((cmd) => (
                      <span key={cmd} className="cc-opt-code-chip" translate="no">
                        {cmd}
                      </span>
                    ))}
                  </div>
                ) : null}
                <div>
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={isActionBusy || Boolean(activeInlineApproval)}
                    onClick={() => {
                      setSelectedNodeKey(card.l3NodeKey);
                      void handleStartRun(card.l3NodeKey, false);
                    }}
                    data-testid={`optimizer-spec-run-${card.l3NodeKey}`}
                  >
                    巡检此切片
                  </Button>
                </div>
              </article>
            ))}
          </div>
        ) : (
          <p className="cc-opt-inline-hint">
            请选择左侧任意 L2 或 L3 节点以查看该模块的整批七态微规格卡。
          </p>
        )}
      </section>
    );
  };

  const renderFindingsBacklog = () => (
    <section
      className="cc-opt-section-card"
      aria-label="扫修分离问题池"
      data-testid="optimizer-findings-section"
    >
      <div className="cc-opt-section-head">
        <h3 className="cc-opt-section-title">扫修分离问题池（Findings Backlog）</h3>
        <Badge tone="neutral" numeric>
          {formatZhNumber(filteredFindings.length)} / {formatZhNumber(snapshot?.findings.length ?? 0)}
        </Badge>
      </div>

      <div className="cc-opt-findings-filters" role="tablist" aria-label="问题池状态筛选">
        {FINDING_FILTER_OPTIONS.map((opt) => (
          <Button
            key={opt.id}
            variant={findingFilter === opt.id ? 'primary' : 'ghost'}
            size="sm"
            role="tab"
            aria-selected={findingFilter === opt.id}
            onClick={() => setFindingFilter(opt.id)}
            data-testid={`optimizer-finding-filter-${opt.id}`}
          >
            {opt.label}
          </Button>
        ))}
      </div>

      <div className="cc-opt-findings-list">
        {filteredFindings.length === 0 ? (
          <p className="cc-opt-inline-hint">当前筛选状态下暂无问题池条目。</p>
        ) : filteredFindings.length > DIFF_VIRTUALIZE_THRESHOLD ? (
          <VirtualList
            items={filteredFindings}
            estimateItemHeight={108}
            height={420}
            dynamicRowHeight
            getItemKey={(finding) => finding.findingId}
            renderItem={(finding) => {
              const st = getFindingStatusMeta(finding.status);
              const sev = getFindingSeverityMeta(finding.severity);
              return (
                <article
                  className="cc-opt-finding-card"
                  data-testid={`optimizer-finding-${finding.findingId}`}
                >
                  <div className="cc-opt-section-head">
                    <strong>{finding.title}</strong>
                    <div className="cc-opt-node-meta">
                      <Badge tone={sev.tone}>{sev.label}</Badge>
                      <Badge tone={st.tone}>{st.label}</Badge>
                      <Badge tone={finding.attemptCount >= 3 ? 'danger' : 'neutral'} numeric>
                        尝试 {finding.attemptCount} 次
                      </Badge>
                    </div>
                  </div>
                  <p className="cc-opt-role-summary">{finding.evidence}</p>
                  <div className="cc-opt-node-meta">
                    <span className="cc-opt-code-chip" translate="no">
                      {finding.nodeKey}
                    </span>
                    <span className="cc-opt-code-chip" translate="no">
                      <MiddleTruncate text={finding.filePath} />
                    </span>
                    <span>更新于 {formatZhTimestamp(finding.updatedAtMs)}</span>
                  </div>
                </article>
              );
            }}
            data-testid="optimizer-findings-virtual-list"
          />
        ) : (
          filteredFindings.map((finding) => {
            const st = getFindingStatusMeta(finding.status);
            const sev = getFindingSeverityMeta(finding.severity);
            return (
              <article
                key={finding.findingId}
                className="cc-opt-finding-card"
                data-testid={`optimizer-finding-${finding.findingId}`}
              >
                <div className="cc-opt-section-head">
                  <strong>{finding.title}</strong>
                  <div className="cc-opt-node-meta">
                    <Badge tone={sev.tone}>{sev.label}</Badge>
                    <Badge tone={st.tone}>{st.label}</Badge>
                    <Badge tone={finding.attemptCount >= 3 ? 'danger' : 'neutral'} numeric>
                      尝试 {finding.attemptCount} 次
                    </Badge>
                  </div>
                </div>
                <p className="cc-opt-role-summary">{finding.evidence}</p>
                <div className="cc-opt-node-meta">
                  <span className="cc-opt-code-chip" translate="no">
                    {finding.nodeKey}
                  </span>
                  <span className="cc-opt-code-chip" translate="no">
                    <MiddleTruncate text={finding.filePath} />
                  </span>
                  <span>更新于 {formatZhTimestamp(finding.updatedAtMs)}</span>
                </div>
              </article>
            );
          })
        )}
      </div>

      <div className="cc-opt-feedback-form" data-testid="optimizer-inline-feedback-form">
        <strong>快速提交新反馈至问题池</strong>
        <TextField
          label="问题描述或改进建议"
          value={feedbackBody}
          onChange={(val) => {
            setFeedbackBody(val);
            if (feedbackError) setFeedbackError(null);
          }}
          placeholder="例如：移动端收件箱在弱网重连后需保留当前展开的 Diff"
          multiline
          rows={3}
          error={feedbackError}
          data-testid="optimizer-feedback-body-input"
        />
        <TextField
          label="关联源码路径（可选）"
          value={feedbackFilePath}
          onChange={setFeedbackFilePath}
          placeholder="apps/client/src/features/inbox/UnifiedInboxOverlay.tsx"
          monospace
          data-testid="optimizer-feedback-path-input"
        />
        <div className="cc-opt-header-top">
          <div className="cc-opt-header-actions" role="radiogroup" aria-label="问题优先级">
            {SEVERITY_OPTIONS.map((opt) => (
              <Button
                key={opt.id}
                variant={feedbackSeverity === opt.id ? 'primary' : 'secondary'}
                size="sm"
                role="radio"
                aria-checked={feedbackSeverity === opt.id}
                onClick={() => setFeedbackSeverity(opt.id)}
                data-testid={`optimizer-feedback-sev-${opt.id}`}
              >
                {opt.label}
              </Button>
            ))}
          </div>
          <Button
            variant="primary"
            size="sm"
            disabled={isActionBusy}
            onClick={() => {
              void handleSubmitInlineFeedback();
            }}
            data-testid="optimizer-feedback-submit-btn"
          >
            写入问题池
          </Button>
        </div>
        {feedbackSuccessNotice ? (
          <p className="cc-opt-inline-hint" role="status" data-testid="optimizer-feedback-success">
            {feedbackSuccessNotice}
          </p>
        ) : null}
      </div>
    </section>
  );

  const renderThreeTierDiffViewer = () => {
    const tierMeta = diffResult ? getDiffTierMeta(diffResult.tier) : null;
    const diffLines = diffResult?.unifiedDiff ? diffResult.unifiedDiff.split('\n') : [];
    const canDispose = selectedRun?.disposition === 'review_ready';

    return (
      <section
        className="cc-opt-section-card"
        aria-label="三级离线 Unified Diff 回看器"
        data-testid="optimizer-diff-section"
      >
        <div className="cc-opt-section-head">
          <h3 className="cc-opt-section-title">三级离线 Unified Diff 回看</h3>
          <div className="cc-opt-node-meta">
            {tierMeta ? (
              <Badge tone={tierMeta.tone} data-testid="optimizer-diff-tier-badge">
                {tierMeta.label}
              </Badge>
            ) : null}
            {diffResult ? (
              <Badge tone="neutral" numeric>
                {formatZhNumber(diffResult.byteLen)} B
              </Badge>
            ) : null}
            {diffResult?.truncated ? <Badge tone="warning">已按 256 KiB 截断</Badge> : null}
          </div>
        </div>

        {diffError ? (
          <ErrorBanner
            summary={diffError.summary}
            hostLabel={diffError.hostId ?? hostAlias}
            recoveryLabel={diffError.recovery.label}
            onRecover={() => {
              if (hostId && selectedRun) {
                void loadRunDiff(hostId, selectedRun.runId);
              }
            }}
          />
        ) : null}

        <div
          ref={diffScrollRef}
          className={`cc-opt-diff-scroll${diffLines.length > DIFF_VIRTUALIZE_THRESHOLD ? ' cc-opt-diff-scroll--virtual' : ''}`}
          translate="no"
          data-testid="optimizer-diff-scroll-container"
        >
          {diffLoading && !diffResult ? (
            <div className="cc-opt-diff-skeleton">
              <Skeleton rows={4} rowHeight={24} label="正在加载三级离线 Diff…" />
            </div>
          ) : diffLines.length === 0 ? (
            <div className="cc-opt-diff-line">当前轮次暂无可展示的 Unified Diff 内容。</div>
          ) : diffLines.length > DIFF_VIRTUALIZE_THRESHOLD ? (
            <VirtualList<string>
              items={diffLines}
              estimateItemHeight={20}
              height={340}
              dynamicRowHeight
              getItemKey={(_, idx) => idx}
              renderItem={(line) => {
                const cls =
                  line.startsWith('+') && !line.startsWith('+++')
                    ? 'cc-opt-diff-line cc-opt-diff-line--add'
                    : line.startsWith('-') && !line.startsWith('---')
                      ? 'cc-opt-diff-line cc-opt-diff-line--del'
                      : line.startsWith('@@')
                        ? 'cc-opt-diff-line cc-opt-diff-line--hunk'
                        : 'cc-opt-diff-line';
                return <div className={cls}>{line || ' '}</div>;
              }}
              className="cc-opt-diff-virtual"
              data-testid="optimizer-diff-virtual-list"
            />
          ) : (
            diffLines.map((line, idx) => {
              const cls = line.startsWith('+') && !line.startsWith('+++')
                ? 'cc-opt-diff-line cc-opt-diff-line--add'
                : line.startsWith('-') && !line.startsWith('---')
                  ? 'cc-opt-diff-line cc-opt-diff-line--del'
                  : line.startsWith('@@')
                    ? 'cc-opt-diff-line cc-opt-diff-line--hunk'
                    : 'cc-opt-diff-line';
              return (
                <div key={idx} className={cls}>
                  {line || ' '}
                </div>
              );
            })
          )}
        </div>

        {canDispose && selectedRun ? (
          <div className="cc-opt-proposal-actions" data-testid="optimizer-proposal-disposal-bar">
            <div className="cc-opt-proposal-reason">
              <TextField
                label="丢弃原因（可选，将回写至 System 1 负向学习物料）"
                value={discardReason}
                onChange={setDiscardReason}
                placeholder="例如：该改动引入额外复杂度，建议拆分处理"
                data-testid="optimizer-discard-reason-input"
              />
            </div>
            <div className="cc-opt-proposal-btns">
              <Button
                variant="danger"
                size="md"
                disabled={isActionBusy}
                armToConfirm={{
                  armedLabel: '确认丢弃并回写？',
                  timeoutMs: 3_000,
                }}
                onClick={() => {
                  void handleDiscardRun();
                }}
                data-testid="optimizer-discard-run-btn"
              >
                丢弃并写负向反馈
              </Button>
              <Button
                variant="primary"
                size="md"
                disabled={isActionBusy}
                armToConfirm={{
                  armedLabel: '确认批准合入主分支？',
                  timeoutMs: 3_000,
                }}
                onClick={() => {
                  void handleApproveMerge();
                }}
                data-testid="optimizer-approve-merge-btn"
              >
                一键批准合入
              </Button>
            </div>
          </div>
        ) : null}
      </section>
    );
  };

  return (
    <>
      <ResponsiveOverlay
        open={open}
        onClose={() => {
          if (!isActionBusy && !roleDrawerOpen) onClose();
        }}
        title="项目 / CC-AGENT 自优化（System 2 · 单沙箱 6 角色四重门禁闭环）"
        altitude="overlay"
        desktopVariant="modal"
        desktopSize="wide"
        data-testid="project-optimization-overlay"
      >
        <div className="cc-opt-root">
          {/* Header & FoundationBridge Pill */}
          <div className="cc-opt-header-card">
            <div className="cc-opt-header-top">
              <div className="cc-opt-project-row">
                <label htmlFor="cc-opt-project-select" className="cc-opt-inline-hint">
                  目标项目
                </label>
                <select
                  id="cc-opt-project-select"
                  className="cc-opt-select"
                  value={selectedProjectId}
                  onChange={(e) => setSelectedProjectId(e.target.value)}
                  translate="no"
                  data-testid="optimizer-project-select"
                >
                  {projects.map((p) => (
                    <option key={p.projectId} value={p.projectId}>
                      {p.name}
                    </option>
                  ))}
                </select>
                {host ? <Badge tone="neutral">{host.alias}</Badge> : null}
              </div>
              <div className="cc-opt-header-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={!selectedProjectId || isActionBusy}
                  onClick={() => {
                    void handleInitFeatureTree();
                  }}
                  data-testid="optimizer-header-init-tree-btn"
                >
                  加载/推导三级功能树
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={!snapshot || isActionBusy}
                  onClick={handleOpenConfigDrawer}
                  data-testid="optimizer-open-config-btn"
                >
                  角色模型覆盖
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  disabled={
                    !snapshot ||
                    snapshot.featureNodes.length === 0 ||
                    isActionBusy ||
                    Boolean(activeInlineApproval)
                  }
                  onClick={() => {
                    void handleStartRun(null, false);
                  }}
                  data-testid="optimizer-auto-run-btn"
                >
                  自动冷区巡检
                </Button>
              </div>
            </div>

            <div
              className="cc-opt-bridge-pill"
              data-testid="optimizer-foundation-bridge-pill"
            >
              <span className="cc-opt-bridge-title">
                <Badge tone="success">FoundationBridge</Badge>
                <span>已桥接 System 1 个人自进化记忆底座</span>
              </span>
              {snapshot ? (
                <span className="cc-opt-bridge-stats">
                  <span>风格 {formatZhNumber(snapshot.foundationBridge.globalPersonaCount)}</span>
                  <span>·</span>
                  <span>
                    表达 {formatZhNumber(snapshot.foundationBridge.expressionDefectCount)}
                  </span>
                  <span>·</span>
                  <span>防呆 {formatZhNumber(snapshot.foundationBridge.guardrailCount)}</span>
                  <span>·</span>
                  <span>项目规范 {formatZhNumber(snapshot.foundationBridge.projectRuleCount)}</span>
                  <span>·</span>
                  <span>
                    摩擦权重 {formatZhNumber(snapshot.foundationBridge.projectFrictionWeight)}
                  </span>
                </span>
              ) : null}
            </div>
            {snapshot && snapshot.foundationBridge.topGuardrailHints.length > 0 ? (
              <div className="cc-opt-bridge-hints">
                {snapshot.foundationBridge.topGuardrailHints.map((hint, idx) => (
                  <Badge key={idx} tone="neutral">
                    护栏：{hint}
                  </Badge>
                ))}
              </div>
            ) : null}
          </div>

          {/* 3-stage deterministic latency envelope banner */}
          {!roleDrawerOpen && (submitPhase === 'streaming' || submitPhase === 'escape_hatch') ? (
            <div className="cc-opt-stage-bar" role="status" data-testid="optimizer-stage-bar">
              <span>{submitStageLabel}</span>
              {submitPhase === 'escape_hatch' ? (
                <div className="cc-opt-header-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={handleQueueOfflineEscape}
                    data-testid="optimizer-escape-offline-btn"
                  >
                    转入离线密文信箱排队
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={handleCancelEnvelope}
                    data-testid="optimizer-escape-cancel-btn"
                  >
                    取消
                  </Button>
                </div>
              ) : null}
            </div>
          ) : null}

          {/* Offline-Queued state */}
          {isOffline || offlineOptimizationItems.length > 0 ? (
            <div className="cc-opt-offline-bar" role="status" data-testid="optimizer-offline-bar">
              <span>
                宿主机离线，自优化指令已入离线队列等待重连
                {offlineOptimizationItems.length > 0
                  ? `（待执行 ${formatZhNumber(offlineOptimizationItems.length)} 条）`
                  : ''}
              </span>
              {offlineOptimizationItems[0] && onRevokeOfflineCommand ? (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={revokingCmdId === offlineOptimizationItems[0].clientCmdId}
                  onClick={() => {
                    const targetId = offlineOptimizationItems[0]?.clientCmdId;
                    if (!targetId) return;
                    setRevokingCmdId(targetId);
                    void onRevokeOfflineCommand(targetId).finally(() => {
                      if (!unmountedRef.current) setRevokingCmdId(null);
                    });
                  }}
                  data-testid="optimizer-offline-revoke-btn"
                >
                  撤回
                </Button>
              ) : null}
            </div>
          ) : null}

          {/* Inline 3-second sandbox tool approval card (NEVER unmounts Diff scroll container!) */}
          {activeInlineApproval ? (
            <div
              className="cc-opt-inline-approval"
              role="region"
              aria-label="沙箱内联权限审批"
              data-testid="optimizer-inline-approval-card"
            >
              <div className="cc-opt-inline-approval-head">
                <strong>
                  沙箱工具需要人工审批放行（节点{' '}
                  <span translate="no">{activeInlineApproval.run.nodeKey}</span>）
                </strong>
                <Badge tone="warning">等待放行 · 批准后无缝续跑</Badge>
              </div>
              <pre className="cc-opt-inline-approval-cmd" translate="no">
                {activeInlineApproval.approval?.toolName ??
                  `Approval #${activeInlineApproval.run.pendingApprovalId}`}
              </pre>
              <div
                className={`cc-opt-inline-approval-actions${isMobile ? ' cc-opt-inline-approval-actions--mobile' : ''}`}
              >
                <Button
                  variant="danger"
                  size={isMobile ? 'md' : 'sm'}
                  disabled={inlineApprovalBusy || isActionBusy}
                  onClick={() => {
                    void handleInlineSandboxApproval('reject');
                  }}
                  data-testid="optimizer-inline-reject-btn"
                >
                  拒绝并中止
                </Button>
                <Button
                  variant="primary"
                  size={isMobile ? 'md' : 'sm'}
                  disabled={inlineApprovalBusy || isActionBusy}
                  onClick={() => {
                    void handleInlineSandboxApproval('allow_once');
                  }}
                  data-testid="optimizer-inline-approve-btn"
                >
                  批准执行
                </Button>
              </div>
            </div>
          ) : null}

          {/* Recoverable structured ErrorBanner */}
          {(!roleDrawerOpen && actionError) || selectedRunError ? (
            (() => {
              const err = (!roleDrawerOpen ? actionError : null) ?? selectedRunError;
              if (!err) return null;
              return (
                <ErrorBanner
                  summary={err.summary}
                  hostLabel={err.hostId ?? hostAlias}
                  data-testid="optimizer-error-banner"
                  data-error-code={err.code}
                  actions={
                    <>
                      {err.code === 'OPTIMIZER_NODE_IN_COOLDOWN' ? (
                        <>
                          {snapshot?.nextCandidate ? (
                            <Button
                              variant="secondary"
                              size="sm"
                              onClick={handleSwitchColdSlice}
                              data-testid="optimizer-switch-cold-btn"
                            >
                              切换冷区切片
                            </Button>
                          ) : null}
                          <Button
                            variant="danger"
                            size="sm"
                            disabled={isActionBusy}
                            onClick={() => {
                              void handleStartRun(
                                selectedNode?.level === 3 ? selectedNode.nodeKey : null,
                                true,
                              );
                            }}
                            data-testid="optimizer-force-run-btn"
                          >
                            强制立即巡检
                          </Button>
                        </>
                      ) : err.code === 'OPTIMIZER_GATE_FAILED' ? (
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => {
                            setDesktopTab('diff');
                            setMobileTab('diff');
                          }}
                          data-testid="optimizer-view-gate-diff-btn"
                        >
                          查看根因摘要与 Diff
                        </Button>
                      ) : (
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => {
                            setActionError(null);
                            if (err.code === 'OPTIMIZER_READONLY_ROLE_MUTATED') {
                              handleSwitchColdSlice();
                            }
                          }}
                          data-testid="optimizer-error-recover-btn"
                        >
                          {err.recovery.label || '重试操作'}
                        </Button>
                      )}
                    </>
                  }
                />
              );
            })()
          ) : null}

          {/* Empty project guard or Loading state */}
          {projects.length === 0 ? (
            <EmptyState
              title="尚未注册项目仓库"
              description="请先在左侧注册宿主机本地 Git 仓库或克隆项目，即可开启 6 角色隔离沙箱自优化。"
              data-testid="optimizer-no-project-empty"
            />
          ) : loading && !snapshot ? (
            <div className="cc-opt-section-card" data-testid="optimizer-loading-state">
              {loadingSlow ? (
                <p role="status" className="cc-opt-inline-hint" data-testid="optimizer-loading-stage">
                  正在加载三级功能树与问题池状态…
                </p>
              ) : null}
              <Skeleton rows={4} rowHeight={48} label="正在加载三级功能树与问题池状态…" />
            </div>
          ) : snapshot && snapshot.featureNodes.length === 0 ? (
            /* Empty state */
            <EmptyState
              title="尚未建立三级功能树"
              description="当前项目尚未建立三级功能树，一键初始化即可开启 6 角色隔离沙箱自优化。"
              data-testid="optimizer-empty-state"
              actions={
                <div className="cc-opt-header-actions">
                  <Button
                    variant="primary"
                    size="md"
                    disabled={isActionBusy}
                    onClick={() => {
                      void handleInitFeatureTree();
                    }}
                    data-testid="optimizer-init-builtin-btn"
                  >
                    加载内置全栈功能树
                  </Button>
                  <Button
                    variant="secondary"
                    size="md"
                    disabled={isActionBusy}
                    onClick={() => {
                      void handleInitFeatureTree();
                    }}
                    data-testid="optimizer-init-infer-btn"
                  >
                    自动推导三级功能树
                  </Button>
                </div>
              }
            />
          ) : snapshot ? (
            /* Ready state: Dual-Viewport Adaptive Layout */
            isMobile ? (
              <>
                <div
                  className="cc-opt-mobile-tabs"
                  role="tablist"
                  aria-label="自优化控制台移动端分区"
                  data-testid="optimizer-mobile-tabs"
                >
                  {(
                    [
                      { id: 'tree', label: '功能树' },
                      { id: 'pipeline', label: '流水线' },
                      { id: 'findings', label: '问题池' },
                      { id: 'diff', label: 'Diff' },
                    ] as const
                  ).map((tab) => (
                    <Button
                      key={tab.id}
                      variant={mobileTab === tab.id ? 'primary' : 'ghost'}
                      size="md"
                      role="tab"
                      aria-selected={mobileTab === tab.id}
                      onClick={() => setMobileTab(tab.id)}
                      data-testid={`optimizer-mobile-tab-${tab.id}`}
                    >
                      {tab.label}
                    </Button>
                  ))}
                </div>
                {mobileTab === 'tree' ? (
                  <>
                    {renderTreeColumn()}
                    {renderMicroSpecDeck()}
                  </>
                ) : null}
                {mobileTab === 'pipeline' ? renderPipelineStepperCard() : null}
                {mobileTab === 'findings' ? renderFindingsBacklog() : null}
                {mobileTab === 'diff' ? renderThreeTierDiffViewer() : null}
              </>
            ) : (
              <div className="cc-opt-desktop-grid" data-testid="optimizer-desktop-grid">
                {renderTreeColumn()}
                <div className="cc-opt-main-col">
                  {renderPipelineStepperCard()}
                  <div className="cc-opt-subtabs" role="tablist" aria-label="自优化工作区面板">
                    <Button
                      variant={desktopTab === 'specs' ? 'primary' : 'ghost'}
                      size="sm"
                      role="tab"
                      aria-selected={desktopTab === 'specs'}
                      onClick={() => setDesktopTab('specs')}
                      data-testid="optimizer-tab-specs"
                    >
                      微规格卡 Deck
                    </Button>
                    <Button
                      variant={desktopTab === 'findings' ? 'primary' : 'ghost'}
                      size="sm"
                      role="tab"
                      aria-selected={desktopTab === 'findings'}
                      onClick={() => setDesktopTab('findings')}
                      data-testid="optimizer-tab-findings"
                    >
                      扫修问题池（{formatZhNumber(snapshot.findings.length)}）
                    </Button>
                    <Button
                      variant={desktopTab === 'diff' ? 'primary' : 'ghost'}
                      size="sm"
                      role="tab"
                      aria-selected={desktopTab === 'diff'}
                      onClick={() => setDesktopTab('diff')}
                      data-testid="optimizer-tab-diff"
                    >
                      三级离线 Diff
                    </Button>
                  </div>
                  {desktopTab === 'specs' ? renderMicroSpecDeck() : null}
                  {desktopTab === 'findings' ? renderFindingsBacklog() : null}
                  {desktopTab === 'diff' ? renderThreeTierDiffViewer() : null}
                </div>
              </div>
            )
          ) : null}
        </div>
      </ResponsiveOverlay>

      {/* Nested Role Override & Schedule Config Drawer (`isDirty` + Escape isolated) */}
      <ResponsiveOverlay
        open={roleDrawerOpen && Boolean(configDraft)}
        onClose={() => {
          if (!savingConfig) setRoleDrawerOpen(false);
        }}
        title="6 角色模型覆盖与巡检配置"
        altitude="palette"
        desktopVariant="drawer"
        isDirty={isConfigDirty}
        requestDismissRef={configDrawerDismissRef}
        dirtyConfirm={{
          message: '当前 6 角色模型覆盖与巡检配置尚未保存，确认放弃修改？',
          discardLabel: '放弃修改',
          keepLabel: '继续编辑',
        }}
        data-testid="optimizer-config-drawer"
      >
        {configDraft ? (
          <div className="cc-opt-drawer-form">
            {submitPhase === 'streaming' || submitPhase === 'escape_hatch' ? (
              <div
                className="cc-opt-stage-bar"
                role="status"
                data-testid="optimizer-drawer-stage-bar"
              >
                <span>{submitStageLabel}</span>
                {submitPhase === 'escape_hatch' ? (
                  <div className="cc-opt-header-actions">
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={handleQueueOfflineEscape}
                      data-testid="optimizer-drawer-escape-offline-btn"
                    >
                      转入离线密文信箱排队
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={handleCancelEnvelope}
                      data-testid="optimizer-drawer-escape-cancel-btn"
                    >
                      取消
                    </Button>
                  </div>
                ) : null}
              </div>
            ) : null}

            {actionError ? (
              <ErrorBanner
                summary={actionError.summary}
                hostLabel={actionError.hostId ?? hostAlias}
                recoveryLabel={actionError.recovery.label || '重试保存'}
                onRecover={() => {
                  void handleSaveConfigDrawer();
                }}
                data-testid="optimizer-drawer-error-banner"
              />
            ) : null}

            <div className="cc-opt-header-actions">
              <Button
                variant={configDraft.enabled ? 'primary' : 'secondary'}
                size="sm"
                role="switch"
                aria-checked={configDraft.enabled}
                onClick={() =>
                  setConfigDraft((prev) => (prev ? { ...prev, enabled: !prev.enabled } : prev))
                }
                data-testid="optimizer-cfg-enabled-toggle"
              >
                {configDraft.enabled ? '定时巡检：已启用' : '定时巡检：已暂停'}
              </Button>
              <Button
                variant={configDraft.autoMergeLowRisk ? 'primary' : 'secondary'}
                size="sm"
                role="switch"
                aria-checked={configDraft.autoMergeLowRisk}
                onClick={() =>
                  setConfigDraft((prev) =>
                    prev ? { ...prev, autoMergeLowRisk: !prev.autoMergeLowRisk } : prev,
                  )
                }
                data-testid="optimizer-cfg-automerge-toggle"
              >
                {configDraft.autoMergeLowRisk ? '低风险自动合入：开启' : '低风险自动合入：人工审阅'}
              </Button>
              <Button
                variant={configDraft.allowHostSparePool ? 'primary' : 'secondary'}
                size="sm"
                role="switch"
                aria-checked={configDraft.allowHostSparePool}
                onClick={() =>
                  setConfigDraft((prev) =>
                    prev ? { ...prev, allowHostSparePool: !prev.allowHostSparePool } : prev,
                  )
                }
                data-testid="optimizer-cfg-spare-toggle"
              >
                {configDraft.allowHostSparePool ? '宿主机健康池兜底：允许' : '宿主机健康池兜底：关闭'}
              </Button>
            </div>

            <div className="cc-opt-drawer-grid">
              <TextField
                label="定时巡检 Cron（5 段表达式）"
                value={configDraft.cronExpr}
                onChange={handleCronDraftChange}
                monospace
                error={cronError}
                placeholder="0 3 * * *"
                data-testid="optimizer-cfg-cron-input"
              />
              <TextField
                label="健康冷却小时数"
                value={String(configDraft.healthyCooldownHours)}
                inputMode="numeric"
                onChange={(val) => {
                  const parsed = Math.max(1, Math.min(168, Number.parseInt(val, 10) || 1));
                  setConfigDraft((prev) =>
                    prev ? { ...prev, healthyCooldownHours: parsed } : prev,
                  );
                }}
                data-testid="optimizer-cfg-healthy-cd-input"
              />
              <TextField
                label="失败冷却小时数（12–24h）"
                value={String(configDraft.failureCooldownHours)}
                inputMode="numeric"
                onChange={(val) => {
                  const parsed = Math.max(12, Math.min(24, Number.parseInt(val, 10) || 18));
                  setConfigDraft((prev) =>
                    prev ? { ...prev, failureCooldownHours: parsed } : prev,
                  );
                }}
                data-testid="optimizer-cfg-failure-cd-input"
              />
            </div>

            <div>
              <h4 className="cc-opt-section-title">逐角色 ExecutorTriple 覆盖（6 角色）</h4>
              <p className="cc-opt-inline-hint">
                未覆盖的角色默认跟随项目默认模型与宿主机健康配额池自动择优。
              </p>
            </div>

            {OPTIMIZATION_ROLES_ORDER.map((role) => {
              const override = configDraft.roleOverrides.find((ro) => ro.role === role);
              const meta = OPTIMIZATION_ROLE_META[role];
              return (
                <div
                  key={role}
                  className="cc-opt-role-override-row"
                  data-testid={`optimizer-role-override-${role}`}
                >
                  <div className="cc-opt-section-head">
                    <strong>
                      {meta.shortLabel} <span translate="no">{meta.label}</span>
                    </strong>
                    <Button
                      variant={override ? 'primary' : 'secondary'}
                      size="sm"
                      onClick={() => handleToggleRoleOverride(role)}
                      data-testid={`optimizer-role-override-toggle-${role}`}
                    >
                      {override ? '已覆盖模型（点此恢复默认）' : '使用默认模型（点此覆盖）'}
                    </Button>
                  </div>
                  {override ? (
                    <div className="cc-opt-role-override-controls">
                      <select
                        className="cc-opt-select"
                        aria-label={`${meta.label} 执行器`}
                        value={override.triple.harness}
                        onChange={(e) =>
                          handleUpdateRoleOverride(role, {
                            harness: e.target.value as HarnessKind,
                          })
                        }
                        data-testid={`optimizer-role-harness-${role}`}
                      >
                        {HARNESS_OPTIONS.map((h) => (
                          <option key={h} value={h}>
                            {HARNESS_LABELS[h]}
                          </option>
                        ))}
                      </select>
                      <TextField
                        label="模型 ID"
                        value={override.triple.modelId}
                        onChange={(val) => handleUpdateRoleOverride(role, { modelId: val })}
                        monospace
                        error={
                          override.triple.modelId.trim().length === 0
                            ? '请填写有效的模型 ID'
                            : null
                        }
                        data-testid={`optimizer-role-model-${role}`}
                      />
                      <select
                        className="cc-opt-select"
                        aria-label={`${meta.label} 推理深度`}
                        value={override.triple.effort}
                        onChange={(e) =>
                          handleUpdateRoleOverride(role, {
                            effort: e.target.value as EffortLevel,
                          })
                        }
                        data-testid={`optimizer-role-effort-${role}`}
                      >
                        {EFFORT_OPTIONS.map((ef) => (
                          <option key={ef} value={ef}>
                            深度：{EFFORT_LABELS[ef]}
                          </option>
                        ))}
                      </select>
                    </div>
                  ) : null}
                </div>
              );
            })}

            <div className="cc-opt-header-actions">
              <Button
                variant="secondary"
                size="md"
                disabled={savingConfig}
                onClick={() => {
                  if (configDrawerDismissRef.current) {
                    configDrawerDismissRef.current();
                  } else {
                    setRoleDrawerOpen(false);
                  }
                }}
                data-testid="optimizer-cfg-cancel-btn"
              >
                取消
              </Button>
              <Button
                variant="primary"
                size="md"
                disabled={savingConfig || Boolean(cronError) || hasEmptyRoleModelId}
                onClick={() => {
                  void handleSaveConfigDrawer();
                }}
                data-testid="optimizer-cfg-save-btn"
              >
                保存配置
              </Button>
            </div>
          </div>
        ) : null}
      </ResponsiveOverlay>
    </>
  );
}
