import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  ResponsiveOverlay,
  Skeleton,
  TextField,
  type BadgeTone,
} from '../../design-system';
import type {
  AppError,
  EffortLevel,
  ExecutorTriple,
  HarnessKind,
  HostConnectionSnapshot,
  HostSummary,
  LearningCategory,
  LearningItemDto,
  LearningMountTier,
  LearningRevisionDto,
  LearningScope,
  SelfEvolutionConfigDto,
  SelfEvolutionSnapshotDto,
} from '../../bridge/generated';
import type { ClientBridge } from '../../bridge/types';
import './Memory.css';

export type MemoryCategoryTab =
  | 'persona_style'
  | 'expression_defect'
  | 'defect_guardrail'
  | 'portable_skill'
  | 'project_norm';

interface CategoryTabSpec {
  id: MemoryCategoryTab;
  label: string;
  defaultScope: LearningScope;
  defaultCategory: LearningCategory;
  defaultMountTier: LearningMountTier;
}

const CATEGORY_TABS: CategoryTabSpec[] = [
  {
    id: 'persona_style',
    label: '个人风格',
    defaultScope: 'global',
    defaultCategory: 'persona_style',
    defaultMountTier: 'core_turn1',
  },
  {
    id: 'expression_defect',
    label: '表达缺陷转译',
    defaultScope: 'global',
    defaultCategory: 'expression_defect',
    defaultMountTier: 'core_turn1',
  },
  {
    id: 'defect_guardrail',
    label: '盲区护栏',
    defaultScope: 'global',
    defaultCategory: 'defect_guardrail',
    defaultMountTier: 'core_turn1',
  },
  {
    id: 'portable_skill',
    label: '跨项目技能',
    defaultScope: 'global',
    defaultCategory: 'portable_skill',
    defaultMountTier: 'on_demand_skill',
  },
  {
    id: 'project_norm',
    label: '项目规范',
    defaultScope: 'project',
    defaultCategory: 'project_rule',
    defaultMountTier: 'domain_triggered',
  },
];

const HARNESS_CYCLE: HarnessKind[] = ['claude', 'codex', 'agy', 'droid'];
const HARNESS_DISPLAY: Record<HarnessKind, string> = {
  claude: 'Claude',
  codex: 'Codex',
  agy: 'AGY',
  droid: 'Droid',
};

const EFFORT_CYCLE: EffortLevel[] = ['low', 'medium', 'high'];
const MAX_FALLBACK_SLOTS = 5;
const SLUG_RE = /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/;
const NUMBER_FMT = new Intl.NumberFormat('zh-CN');
const DATETIME_FMT = new Intl.DateTimeFormat('zh-CN', {
  dateStyle: 'short',
  timeStyle: 'short',
});

type SubmitPhase = 'idle' | 'silent_lock' | 'streaming' | 'escape_hatch';
type EnvelopeOutcome = 'applied' | 'queued_offline' | 'failed' | 'cancelled';

interface EditingItemMeta {
  scope: LearningScope;
  projectId: string | null;
  category: LearningCategory;
  mountTier: LearningMountTier;
}

function isAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function normalizeError(err: unknown, hostLabel?: string): AppError {
  if (isAppError(err)) return err;
  const fallbackMsg =
    typeof err === 'object' && err !== null && 'message' in err && typeof err.message === 'string'
      ? err.message
      : '操作失败，请稍后重试';
  return {
    code: 'INTERNAL_ERROR',
    hostId: hostLabel ?? null,
    harness: null,
    summary: fallbackMsg,
    recovery: { kind: 'retry_operation', label: '重试操作' },
  };
}

function itemMatchesTab(item: LearningItemDto, tab: MemoryCategoryTab): boolean {
  if (tab === 'project_norm') {
    return item.scope === 'project' || item.category === 'project_rule' || item.category === 'project_skill';
  }
  return item.category === tab;
}

function episodeStatusTone(status: string): BadgeTone {
  if (status === 'pending') return 'warning';
  if (status === 'distilled') return 'success';
  return 'neutral';
}

function episodeStatusLabel(status: string): string {
  if (status === 'pending') return '待洗炼';
  if (status === 'distilled') return '已沉淀';
  return '已忽略';
}

export interface SelfEvolutionMemoryOverlayProps {
  open: boolean;
  onClose: () => void;
  bridge: ClientBridge;
  host: HostSummary | null;
  pairedHosts: HostSummary[];
  connectionSnapshot: HostConnectionSnapshot | null;
  activeProjectId?: string | null;
  activeTaskId?: string | null;
  initialSnapshot?: SelfEvolutionSnapshotDto | null;
  onSnapshotChange?: (hostId: string, snapshot: SelfEvolutionSnapshotDto) => void;
}

export function SelfEvolutionMemoryOverlay({
  open,
  onClose,
  bridge,
  host,
  pairedHosts,
  connectionSnapshot,
  activeProjectId = null,
  activeTaskId = null,
  initialSnapshot = null,
  onSnapshotChange,
}: SelfEvolutionMemoryOverlayProps) {
  const [snapshot, setSnapshot] = useState<SelfEvolutionSnapshotDto | null>(initialSnapshot);
  const [loading, setLoading] = useState(false);
  const [showLoadingSkeleton, setShowLoadingSkeleton] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  const [activeTab, setActiveTab] = useState<MemoryCategoryTab>('persona_style');

  // Create / edit memory item state
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingItemId, setEditingItemId] = useState<string | null>(null);
  const [editingItemMeta, setEditingItemMeta] = useState<EditingItemMeta | null>(null);
  const [whitelistGuideVisible, setWhitelistGuideVisible] = useState(false);
  const [liveDistillStage, setLiveDistillStage] = useState<string | null>(null);
  const [slugInput, setSlugInput] = useState('');
  const [titleInput, setTitleInput] = useState('');
  const [contentInput, setContentInput] = useState('');
  const [globsInput, setGlobsInput] = useState('');
  const [slugError, setSlugError] = useState<string | null>(null);

  // 3-tier distillation rotation chain editor state
  const [configOpen, setConfigOpen] = useState(false);
  const [cfgEnabled, setCfgEnabled] = useState(true);
  const [primaryHarness, setPrimaryHarness] = useState<HarnessKind>('claude');
  const [primaryModelId, setPrimaryModelId] = useState('claude-sonnet-4-6');
  const [primaryEffort, setPrimaryEffort] = useState<EffortLevel>('medium');
  const [fallbacks, setFallbacks] = useState<ExecutorTriple[]>([]);
  const [allowSparePool, setAllowSparePool] = useState(true);
  const [cronExpr, setCronExpr] = useState('30 * * * *');
  const [cronError, setCronError] = useState<string | null>(null);
  const [cronPreviewText, setCronPreviewText] = useState<string | null>(null);
  const [configDirty, setConfigDirty] = useState(false);
  const [editorDirty, setEditorDirty] = useState(false);

  // Version tree expansion & episodes drawer
  const [expandedItemId, setExpandedItemId] = useState<string | null>(null);
  const [revisionsByItem, setRevisionsByItem] = useState<Record<string, LearningRevisionDto[]>>({});
  const [episodesOpen, setEpisodesOpen] = useState(false);

  // 3-stage latency envelope (`0-150ms` silent lock -> `150ms-5s` stage label -> `>5s` escape hatch)
  const [submitPhase, setSubmitPhase] = useState<SubmitPhase>('idle');
  const [submitStageLabel, setSubmitStageLabel] = useState('正在异步洗炼待处理物料…');
  const [offlineQueuedNotice, setOfflineQueuedNotice] = useState<{
    cmdId: string;
    label: string;
    targets: Array<{ hostId: string; cmdId: string }>;
  } | null>(null);
  const [syncNotice, setSyncNotice] = useState<string | null>(null);

  const stageTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const escapeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const loadingTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const activeOpCancelledRef = useRef(false);
  const pendingActionRetryRef = useRef<(() => Promise<void>) | null>(null);
  const onSnapshotChangeRef = useRef(onSnapshotChange);
  onSnapshotChangeRef.current = onSnapshotChange;
  const configDirtyRef = useRef(configDirty);
  configDirtyRef.current = configDirty;

  const isHostOffline =
    connectionSnapshot?.phase === 'offline' || connectionSnapshot?.routeTier === 'offline';

  const clearSubmitTimers = useCallback(() => {
    if (stageTimerRef.current) {
      clearTimeout(stageTimerRef.current);
      stageTimerRef.current = null;
    }
    if (escapeTimerRef.current) {
      clearTimeout(escapeTimerRef.current);
      escapeTimerRef.current = null;
    }
  }, []);

  const hydrateConfigForm = useCallback((cfg: SelfEvolutionConfigDto) => {
    setCfgEnabled(cfg.enabled);
    setPrimaryHarness(cfg.primaryDistiller?.harness ?? 'claude');
    setPrimaryModelId(cfg.primaryDistiller?.modelId ?? 'claude-sonnet-4-6');
    setPrimaryEffort(cfg.primaryDistiller?.effort ?? 'medium');
    setFallbacks(cfg.fallbackDistillers.map((t) => ({ ...t })));
    setAllowSparePool(cfg.allowHostSparePool);
    setCronExpr(cfg.cronExpr || '30 * * * *');
    setCronError(null);
    setConfigDirty(false);
  }, []);

  const refreshSnapshot = useCallback(
    async (opts?: { preserveError?: boolean }) => {
      if (!host) return;
      setLoading(true);
      if (!opts?.preserveError) {
        setError(null);
      }
      if (loadingTimerRef.current) clearTimeout(loadingTimerRef.current);
      loadingTimerRef.current = setTimeout(() => {
        setShowLoadingSkeleton(true);
      }, 150);
      try {
        const next = await bridge.getSelfEvolutionSnapshot(
          host.hostId,
          activeProjectId ?? undefined,
          activeTaskId ?? undefined,
        );
        setSnapshot(next);
        onSnapshotChangeRef.current?.(host.hostId, next);
        if (!configDirtyRef.current) {
          hydrateConfigForm(next.config);
        }
      } catch (err) {
        setError(normalizeError(err, host.alias));
      } finally {
        if (loadingTimerRef.current) {
          clearTimeout(loadingTimerRef.current);
          loadingTimerRef.current = null;
        }
        setLoading(false);
        setShowLoadingSkeleton(false);
      }
    },
    [host, bridge, activeProjectId, activeTaskId, hydrateConfigForm],
  );

  useEffect(() => {
    if (!open) {
      setEditorOpen(false);
      setEditorDirty(false);
      setConfigDirty(false);
      setEditingItemId(null);
      setEditingItemMeta(null);
      setWhitelistGuideVisible(false);
      setLiveDistillStage(null);
      return;
    }
    if (!host) return;
    if (initialSnapshot && initialSnapshot.hostId === host.hostId) {
      setSnapshot(initialSnapshot);
      hydrateConfigForm(initialSnapshot.config);
    } else {
      setSnapshot(null);
    }
    void refreshSnapshot();
    return () => {
      clearSubmitTimers();
      if (loadingTimerRef.current) {
        clearTimeout(loadingTimerRef.current);
        loadingTimerRef.current = null;
      }
    };
  }, [open, host?.hostId]);

  // Live event subscription for Single-Flight distillation progress, completion refresh & cross-device sync (`S-39 §二/§四`)
  useEffect(() => {
    if (!open || !host || typeof bridge.subscribeEvents !== 'function') return;
    const unsubscribe = bridge.subscribeEvents(host.hostId, (envelopes) => {
      let shouldRefresh = false;
      let preserveErrorOnRefresh = false;
      for (const env of envelopes) {
        if (env.hostId !== host.hostId) continue;
        if (env.event.kind === 'memory_distillation_started') {
          const { tier_used, pending_episodes, selected_triple } = env.event;
          const slotDesc = tier_used === 1 ? '主槽位' : `备选槽位 #${tier_used}`;
          setLiveDistillStage(
            `正在经${slotDesc}（${selected_triple.modelId}）洗炼 ${pending_episodes} 条物料…`,
          );
          setSnapshot((prev) => (prev ? { ...prev, distillationInFlight: true } : prev));
        } else if (env.event.kind === 'memory_distillation_completed') {
          const summary = env.event.summary;
          setLiveDistillStage(null);
          setSnapshot((prev) =>
            prev
              ? {
                  ...prev,
                  distillationInFlight: false,
                  lastDistillation: summary,
                  pendingEpisodeCount: summary.pendingEpisodesRemaining,
                }
              : prev,
          );
          if (summary.status === 'exhausted') {
            preserveErrorOnRefresh = true;
            setError({
              code: 'DISTILLATION_ALL_MODELS_EXHAUSTED',
              hostId: host.hostId,
              harness: summary.selectedTriple?.harness ?? null,
              summary: '自进化洗炼主备模型额度均已耗尽，待处理物料已无损保留',
              recovery: { kind: 'configure_distiller_chain', label: '配置轮转备选链' },
            });
          }
          shouldRefresh = true;
        } else if (
          env.event.kind === 'self_evolution_config_updated' ||
          env.event.kind === 'learning_episode_captured' ||
          env.event.kind === 'learning_item_upserted' ||
          env.event.kind === 'learning_revision_rolled_back' ||
          env.event.kind === 'learning_item_deleted'
        ) {
          shouldRefresh = true;
        }
      }
      if (shouldRefresh) {
        void refreshSnapshot({ preserveError: preserveErrorOnRefresh });
      }
    });
    return () => {
      unsubscribe();
    };
  }, [open, host?.hostId, bridge, refreshSnapshot]);

  // 200ms inline slug preflight validation (`S-39 §二/§三`)
  useEffect(() => {
    if (!editorOpen) return;
    const handle = setTimeout(() => {
      const trimmed = slugInput.trim();
      if (!trimmed) {
        setSlugError(null);
        return;
      }
      if (!SLUG_RE.test(trimmed)) {
        setSlugError('slug 仅允许小写字母、数字与连字符（[a-z0-9-]+），严禁路径分隔符');
      } else {
        setSlugError(null);
      }
    }, 200);
    return () => clearTimeout(handle);
  }, [editorOpen, slugInput]);

  // 200ms inline Cron preflight preview (`S-39 §三`)
  useEffect(() => {
    if (!configOpen || !host) return;
    const handle = setTimeout(() => {
      const trimmed = cronExpr.trim();
      if (!trimmed) {
        setCronError('请填写 5 段标准 Cron 表达式（例如 30 * * * *）');
        setCronPreviewText(null);
        return;
      }
      void bridge
        .previewCronSchedule(host.hostId, trimmed)
        .then((res) => {
          if (!res.valid) {
            setCronError(res.errorReason ?? 'Cron 表达式格式无效，请使用标准 5 段格式');
            setCronPreviewText(null);
          } else {
            setCronError(null);
            const firstFireMs = res.nextFireTimesMs[0];
            setCronPreviewText(
              typeof firstFireMs === 'number'
                ? `下次定时洗炼：${DATETIME_FMT.format(new Date(firstFireMs))}`
                : 'Cron 表达式格式合法',
            );
          }
        })
        .catch(() => {
          const fields = trimmed.split(/\s+/).filter(Boolean);
          if (fields.length !== 5) {
            setCronError('Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）');
            setCronPreviewText(null);
          } else {
            setCronError(null);
            setCronPreviewText('5 段 Cron 表达式合法');
          }
        });
    }, 200);
    return () => clearTimeout(handle);
  }, [configOpen, cronExpr, host, bridge]);

  const runWithLatencyEnvelope = useCallback(
    async (
      stageCopy: string,
      offlineSummary: string,
      exec: (
        preferOfflineMailbox?: boolean,
      ) => Promise<{
        clientCmdId: string;
        queuedOffline: boolean;
        queuedTargets?: Array<{ hostId: string; cmdId: string }>;
      }>,
    ): Promise<EnvelopeOutcome> => {
      clearSubmitTimers();
      activeOpCancelledRef.current = false;
      setError(null);
      setWhitelistGuideVisible(false);
      setSyncNotice(null);
      setSubmitStageLabel(stageCopy);
      setSubmitPhase('silent_lock');

      const toQueuedNotice = (res: {
        clientCmdId: string;
        queuedTargets?: Array<{ hostId: string; cmdId: string }>;
      }) => {
        const targets =
          res.queuedTargets && res.queuedTargets.length > 0
            ? res.queuedTargets
            : host
              ? [{ hostId: host.hostId, cmdId: res.clientCmdId }]
              : [];
        return { cmdId: res.clientCmdId, label: offlineSummary, targets };
      };

      pendingActionRetryRef.current = async () => {
        const res = await exec(true);
        if (res.queuedOffline) {
          setOfflineQueuedNotice(toQueuedNotice(res));
        }
      };

      stageTimerRef.current = setTimeout(() => {
        setSubmitPhase((cur) => (cur === 'silent_lock' ? 'streaming' : cur));
      }, 150);
      escapeTimerRef.current = setTimeout(() => {
        setSubmitPhase((cur) => (cur === 'streaming' || cur === 'silent_lock' ? 'escape_hatch' : cur));
      }, 5_000);

      try {
        const result = await exec(false);
        if (activeOpCancelledRef.current) return 'cancelled';
        clearSubmitTimers();
        setSubmitPhase('idle');
        if (result.queuedOffline) {
          setOfflineQueuedNotice(toQueuedNotice(result));
          return 'queued_offline';
        }
        setOfflineQueuedNotice(null);
        await refreshSnapshot();
        return 'applied';
      } catch (err) {
        if (activeOpCancelledRef.current) return 'cancelled';
        clearSubmitTimers();
        setSubmitPhase('idle');
        setError(normalizeError(err, host?.alias));
        return 'failed';
      }
    },
    [clearSubmitTimers, host, refreshSnapshot],
  );

  const handleTriggerDistillation = useCallback(async () => {
    if (!host) return;
    await runWithLatencyEnvelope(
      '正在异步洗炼待处理物料…',
      '手动触发自进化洗炼',
      (preferOfflineMailbox) =>
        bridge.sendCommand(
          host.hostId,
          { type: 'trigger_memory_distillation', project_id: activeProjectId ?? null },
          { preferOfflineMailbox },
        ),
    );
  }, [host, bridge, activeProjectId, runWithLatencyEnvelope]);

  const handleSaveConfig = useCallback(async () => {
    if (!host) return;
    if (fallbacks.length > MAX_FALLBACK_SLOTS) {
      setError({
        code: 'INVALID_HOST_SETTINGS',
        hostId: host.hostId,
        harness: null,
        summary: '备选轮转链最多配置 5 个模型槽位',
        recovery: { kind: 'edit_settings', label: '调整备选链' },
      });
      return;
    }
    const nextCfg: SelfEvolutionConfigDto = {
      enabled: cfgEnabled,
      primaryDistiller: {
        harness: primaryHarness,
        modelId: primaryModelId.trim() || 'claude-sonnet-4-6',
        effort: primaryEffort,
      },
      fallbackDistillers: fallbacks.map((fb) => ({
        harness: fb.harness,
        modelId: fb.modelId.trim() || 'gpt-5.4',
        effort: fb.effort,
      })),
      allowHostSparePool: allowSparePool,
      cronExpr: cronExpr.trim() || '30 * * * *',
      idleTriggerSecs: snapshot?.config.idleTriggerSecs ?? 90,
      minPendingWeight: snapshot?.config.minPendingWeight ?? 5,
      autoSyncGlobalWhitelist: snapshot?.config.autoSyncGlobalWhitelist ?? true,
      autoSyncProjectInstructions: snapshot?.config.autoSyncProjectInstructions ?? true,
      updatedAtMs: Date.now(),
    };
    const outcome = await runWithLatencyEnvelope(
      '正在保存三层洗炼轮转配置…',
      '更新自进化洗炼配置',
      (preferOfflineMailbox) =>
        bridge.sendCommand(
          host.hostId,
          { type: 'update_self_evolution_config', config: nextCfg },
          { preferOfflineMailbox },
        ),
    );
    if (outcome === 'applied' || outcome === 'queued_offline') {
      setConfigDirty(false);
    }
  }, [
    host,
    fallbacks,
    cfgEnabled,
    primaryHarness,
    primaryModelId,
    primaryEffort,
    allowSparePool,
    cronExpr,
    snapshot,
    bridge,
    runWithLatencyEnvelope,
  ]);

  const openCreateEditor = useCallback(() => {
    setEditingItemId(null);
    setEditingItemMeta(null);
    setSlugInput('');
    setTitleInput('');
    setContentInput('');
    setGlobsInput('');
    setSlugError(null);
    setEditorDirty(false);
    setEditorOpen(true);
  }, []);

  const openEditEditor = useCallback((item: LearningItemDto) => {
    setEditingItemId(item.itemId);
    setEditingItemMeta({
      scope: item.scope,
      projectId: item.projectId,
      category: item.category,
      mountTier: item.mountTier,
    });
    setSlugInput(item.slug);
    setTitleInput(item.title);
    setContentInput(item.content);
    setGlobsInput(item.triggerGlobs.join(', '));
    setSlugError(null);
    setEditorDirty(false);
    setEditorOpen(true);
  }, []);

  const handleSaveLearningItem = useCallback(async () => {
    if (!host) return;
    const cleanSlug = slugInput.trim();
    const cleanTitle = titleInput.trim();
    const cleanContent = contentInput.trim();
    if (!SLUG_RE.test(cleanSlug)) {
      setSlugError('slug 仅允许小写字母、数字与连字符（[a-z0-9-]+），严禁路径分隔符');
      return;
    }
    if (!cleanTitle || !cleanContent) {
      return;
    }
    const tabSpec = CATEGORY_TABS.find((t) => t.id === activeTab) ?? {
      id: 'persona_style' as const,
      label: '个人风格',
      defaultScope: 'global' as const,
      defaultCategory: 'persona_style' as const,
      defaultMountTier: 'core_turn1' as const,
    };
    const resolvedScope = editingItemMeta ? editingItemMeta.scope : tabSpec.defaultScope;
    const resolvedProjectId = editingItemMeta
      ? editingItemMeta.projectId
      : resolvedScope === 'project'
        ? activeProjectId
        : null;
    const resolvedCategory = editingItemMeta ? editingItemMeta.category : tabSpec.defaultCategory;
    const resolvedMountTier = editingItemMeta ? editingItemMeta.mountTier : tabSpec.defaultMountTier;
    const triggerGlobs = globsInput
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    const outcome = await runWithLatencyEnvelope(
      '正在保存个人记忆条目…',
      `保存记忆：${cleanTitle}`,
      (preferOfflineMailbox) =>
        bridge.sendCommand(
          host.hostId,
          {
            type: 'upsert_learning_item',
            input: {
              itemId: editingItemId,
              scope: resolvedScope,
              projectId: resolvedProjectId,
              category: resolvedCategory,
              slug: cleanSlug,
              title: cleanTitle,
              content: cleanContent,
              triggerGlobs,
              mountTier: resolvedMountTier,
              reason: editingItemId ? 'manual_edit' : 'manual_create',
              sourceProjectId: activeProjectId,
            },
          },
          { preferOfflineMailbox },
        ),
    );
    if (outcome === 'applied' || outcome === 'queued_offline') {
      setEditorDirty(false);
      setEditorOpen(false);
      setEditingItemMeta(null);
    }
  }, [
    host,
    slugInput,
    titleInput,
    contentInput,
    globsInput,
    activeTab,
    editingItemId,
    editingItemMeta,
    activeProjectId,
    bridge,
    runWithLatencyEnvelope,
  ]);

  const handleToggleRevisions = useCallback(
    async (itemId: string) => {
      if (!host) return;
      if (expandedItemId === itemId) {
        setExpandedItemId(null);
        return;
      }
      setExpandedItemId(itemId);
      try {
        const revs = await bridge.listLearningRevisions(host.hostId, itemId);
        setRevisionsByItem((prev) => ({ ...prev, [itemId]: revs }));
      } catch (err) {
        setError(normalizeError(err, host.alias));
      }
    },
    [host, expandedItemId, bridge],
  );

  const handleRollbackRevision = useCallback(
    async (itemId: string, revisionNo: number) => {
      if (!host) return;
      await runWithLatencyEnvelope(
        `正在回滚至版本 v${revisionNo}…`,
        `回滚记忆版本 v${revisionNo}`,
        (preferOfflineMailbox) =>
          bridge.sendCommand(
            host.hostId,
            {
              type: 'rollback_learning_revision',
              item_id: itemId,
              target_revision_no: revisionNo,
              reason: `ui_rollback_to_v${revisionNo}`,
            },
            { preferOfflineMailbox },
          ),
      );
      try {
        const revs = await bridge.listLearningRevisions(host.hostId, itemId);
        setRevisionsByItem((prev) => ({ ...prev, [itemId]: revs }));
      } catch {
        // ignore secondary revision refresh failure
      }
    },
    [host, bridge, runWithLatencyEnvelope],
  );

  const handleDeleteItem = useCallback(
    async (item: LearningItemDto) => {
      if (!host) return;
      await runWithLatencyEnvelope(
        `正在删除记忆 ${item.title}…`,
        `删除记忆：${item.title}`,
        (preferOfflineMailbox) =>
          bridge.sendCommand(
            host.hostId,
            { type: 'delete_learning_item', item_id: item.itemId },
            { preferOfflineMailbox },
          ),
      );
      if (expandedItemId === item.itemId) {
        setExpandedItemId(null);
      }
    },
    [host, bridge, expandedItemId, runWithLatencyEnvelope],
  );

  const handleSyncGlobalAcrossHosts = useCallback(async () => {
    if (!host || !snapshot || submitPhase !== 'idle') return;
    const globalItems = snapshot.items.filter((it) => it.scope === 'global');
    const targets = pairedHosts.filter((h) => h.hostId !== host.hostId);
    if (targets.length === 0) return;
    const targetNames = targets.map((t) => t.alias).join('、');
    const outcome = await runWithLatencyEnvelope(
      `正在通过客户端 E2EE 向 ${targetNames} 同步 ${globalItems.length} 条全局记忆…`,
      `跨主机同步 ${globalItems.length} 条全局记忆`,
      async (preferOfflineMailbox) => {
        let lastCmdId = '';
        const queuedTargets: Array<{ hostId: string; cmdId: string }> = [];
        for (const target of targets) {
          const res = await bridge.sendCommand(
            target.hostId,
            {
              type: 'sync_global_memory_bundle',
              items: globalItems,
            },
            { preferOfflineMailbox },
          );
          lastCmdId = res.clientCmdId;
          if (res.queuedOffline) {
            queuedTargets.push({ hostId: target.hostId, cmdId: res.clientCmdId });
          }
        }
        return {
          clientCmdId: lastCmdId,
          queuedOffline: queuedTargets.length > 0,
          queuedTargets,
        };
      },
    );
    if (outcome === 'applied') {
      setSyncNotice(
        `已通过客户端 E2EE 通道向 ${targets.length} 台宿主机同步 ${globalItems.length} 条全局记忆`,
      );
    }
  }, [host, snapshot, pairedHosts, bridge, submitPhase, runWithLatencyEnvelope]);

  const handleRevokeOfflineCommand = useCallback(async () => {
    if (!host || !offlineQueuedNotice) return;
    try {
      const targets =
        offlineQueuedNotice.targets.length > 0
          ? offlineQueuedNotice.targets
          : [{ hostId: host.hostId, cmdId: offlineQueuedNotice.cmdId }];
      for (const entry of targets) {
        await bridge.sendCommand(entry.hostId, {
          type: 'revoke_offline_command',
          target_cmd_id: entry.cmdId,
        });
      }
      setOfflineQueuedNotice(null);
    } catch (err) {
      setError(normalizeError(err, host.alias));
    }
  }, [host, offlineQueuedNotice, bridge]);

  const handleSendToOfflineQueueEscape = useCallback(async () => {
    activeOpCancelledRef.current = true;
    clearSubmitTimers();
    setSubmitPhase('idle');
    if (pendingActionRetryRef.current) {
      try {
        await pendingActionRetryRef.current();
      } catch (err) {
        setError(normalizeError(err, host?.alias));
      }
    }
  }, [clearSubmitTimers, host?.alias]);

  const handleCancelWaitEscape = useCallback(() => {
    activeOpCancelledRef.current = true;
    clearSubmitTimers();
    setSubmitPhase('idle');
  }, [clearSubmitTimers]);

  const filteredItems = useMemo(() => {
    if (!snapshot) return [];
    return snapshot.items.filter((it) => itemMatchesTab(it, activeTab));
  }, [snapshot, activeTab]);

  const turn1UsedSlots = snapshot
    ? snapshot.turn1Bundle.personaSlotsUsed +
      snapshot.turn1Bundle.expressionSlotsUsed +
      snapshot.turn1Bundle.guardrailSlotsUsed
    : 0;
  const turn1TotalChars = snapshot?.turn1Bundle.totalChars ?? 0;
  const budgetPct = Math.min(100, Math.round((turn1TotalChars / 3200) * 100));
  const distillationInFlight = Boolean(snapshot?.distillationInFlight);
  const busySubmitting = submitPhase !== 'idle';
  const fallbackLimitReached = fallbacks.length >= MAX_FALLBACK_SLOTS;
  const fallbackOverflow = fallbacks.length > MAX_FALLBACK_SLOTS;
  const isDirty = configDirty || editorDirty;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title={host ? `自进化记忆 · ${host.alias}` : '自进化记忆'}
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      isDirty={isDirty}
      dirtyConfirm={{
        message: '记忆规则或洗炼轮转配置有未保存修改，确定要放弃吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      data-testid="self-evolution-memory-overlay"
    >
      <div className="cc-memory-root">
        {/* Top Turn-1 Budget & Distillation Action Summary */}
        <section className="cc-memory-summary-card" data-testid="memory-budget-card">
          <div className="cc-memory-summary-top">
            <div className="cc-memory-budget-meta" data-testid="memory-budget-counter">
              <strong>
                {turn1UsedSlots} / 14 槽 · {NUMBER_FMT.format(turn1TotalChars)} /{' '}
                {NUMBER_FMT.format(3200)} 字
              </strong>
              <span className="cc-memory-budget-sub">
                风格 {snapshot?.turn1Bundle.personaSlotsUsed ?? 0}/4 · 转译{' '}
                {snapshot?.turn1Bundle.expressionSlotsUsed ?? 0}/5 · 护栏{' '}
                {snapshot?.turn1Bundle.guardrailSlotsUsed ?? 0}/5
              </span>
            </div>
            <div className="cc-memory-item-badges">
              <Badge tone={(snapshot?.pendingEpisodeCount ?? 0) > 0 ? 'warning' : 'neutral'}>
                待洗炼 {snapshot?.pendingEpisodeCount ?? 0} 条（权重 {snapshot?.pendingWeightSum ?? 0}）
              </Badge>
              {distillationInFlight ? <Badge tone="accent" dot pulse>洗炼在途</Badge> : null}
            </div>
          </div>

          <div
            className="cc-memory-progress-track"
            role="progressbar"
            aria-label="Turn-1 记忆字数预算"
            aria-valuenow={turn1TotalChars}
            aria-valuemin={0}
            aria-valuemax={3200}
          >
            <div
              className={`cc-memory-progress-fill${budgetPct >= 85 ? ' cc-memory-progress-fill--warn' : ''}`}
              style={{ transform: `scaleX(${Math.max(0, Math.min(1, budgetPct / 100))})` }}
            />
          </div>

          <div className="cc-memory-summary-actions">
            <Button
              variant="primary"
              size="sm"
              disabled={distillationInFlight || busySubmitting}
              disabledReason={
                distillationInFlight ? '正在进行一轮洗炼，请等待当前轮次结算' : undefined
              }
              onClick={() => void handleTriggerDistillation()}
              data-testid="memory-distill-now-btn"
            >
              立即洗炼
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={openCreateEditor}
              data-testid="memory-new-item-btn"
            >
              手动新增规则
            </Button>
            <Button
              variant="secondary"
              size="sm"
              aria-expanded={configOpen}
              onClick={() => setConfigOpen((prev) => !prev)}
              data-testid="memory-toggle-rotation-btn"
            >
              {configOpen ? '收起三层轮转配置' : '配置轮转备选链'}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={episodesOpen}
              onClick={() => setEpisodesOpen((prev) => !prev)}
              data-testid="memory-toggle-episodes-btn"
            >
              近期采集物料（{snapshot?.recentEpisodes.length ?? 0}）
            </Button>
            {pairedHosts.length >= 2 ? (
              <Button
                variant="secondary"
                size="sm"
                disabled={busySubmitting}
                onClick={() => void handleSyncGlobalAcrossHosts()}
                data-testid="memory-sync-hosts-btn"
              >
                E2EE 同步全局记忆
              </Button>
            ) : null}
          </div>

          {distillationInFlight ? (
            <p className="cc-memory-guard-note" data-testid="memory-single-flight-guard">
              正在进行一轮洗炼，请等待当前轮次结算
            </p>
          ) : null}
        </section>

        {/* 3-Stage Latency Envelope Banner (150ms–5s inline stage, >5s dual escape hatch) */}
        {submitPhase === 'streaming' || submitPhase === 'escape_hatch' ? (
          <div className="cc-memory-stage-row" role="status" data-testid="memory-submit-stage">
            <span>{liveDistillStage ?? submitStageLabel}</span>
            {submitPhase === 'escape_hatch' ? (
              <div className="cc-memory-row-wrap">
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => void handleSendToOfflineQueueEscape()}
                  data-testid="memory-escape-offline-btn"
                >
                  转入离线队列
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={handleCancelWaitEscape}
                  data-testid="memory-escape-cancel-btn"
                >
                  取消等待
                </Button>
              </div>
            ) : null}
          </div>
        ) : null}

        {/* Offline-Queued State Banner */}
        {offlineQueuedNotice || isHostOffline ? (
          <div className="cc-memory-offline-bar" role="status" data-testid="memory-offline-queued">
            <span>
              宿主机离线，记忆变更已入离线队列等待重连
              {offlineQueuedNotice ? `（${offlineQueuedNotice.label}）` : ''}
            </span>
            {offlineQueuedNotice ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => void handleRevokeOfflineCommand()}
                data-testid="memory-offline-revoke-btn"
              >
                撤回
              </Button>
            ) : null}
          </div>
        ) : null}

        {syncNotice ? (
          <div className="cc-memory-stage-row" role="status" data-testid="memory-sync-notice">
            <span>{syncNotice}</span>
          </div>
        ) : null}

        {/* Live Broadcast Distillation Progress Row (`S-39 §二/§四`) */}
        {liveDistillStage && submitPhase === 'idle' ? (
          <div className="cc-memory-stage-row" role="status" data-testid="memory-live-distill-stage">
            <span>{liveDistillStage}</span>
          </div>
        ) : null}

        {/* Error-Recoverable State Banner */}
        {error ? (
          <ErrorBanner
            summary={error.summary}
            hostLabel={host?.alias}
            harness={error.harness ?? undefined}
            recoveryLabel={error.recovery.label}
            data-testid="memory-error-banner"
            data-error-code={error.code}
            onRecover={() => {
              if (error.code === 'DISTILLATION_ALL_MODELS_EXHAUSTED') {
                setConfigOpen(true);
                setError(null);
              } else if (error.code === 'LEARNING_PATH_OUTSIDE_WHITELIST') {
                setWhitelistGuideVisible(true);
              } else {
                void refreshSnapshot();
              }
            }}
          />
        ) : null}

        {whitelistGuideVisible ? (
          <div className="cc-memory-stage-row" role="status" data-testid="memory-whitelist-guide">
            <span>
              受控学习目录白名单仅允许写入{' '}
              <code translate="no">~/.agents/rules/&lt;slug&gt;.md</code> 与{' '}
              <code translate="no">~/.agents/skills/&lt;slug&gt;/(SKILL|REFERENCE).md</code>（slug
              仅含 <code translate="no">[a-z0-9-]</code>）。
            </span>
          </div>
        ) : null}

        {/* 3-Tier Distillation Model Rotation Chain Editor */}
        {configOpen ? (
          <section className="cc-memory-section-card" data-testid="memory-rotation-editor">
            <div className="cc-memory-section-head">
              <h3 className="cc-memory-section-title">独立三层洗炼模型轮转链</h3>
              <div className="cc-memory-row-wrap">
                <Button
                  variant={cfgEnabled ? 'primary' : 'secondary'}
                  size="sm"
                  role="switch"
                  aria-checked={cfgEnabled}
                  onClick={() => {
                    setCfgEnabled((v) => !v);
                    setConfigDirty(true);
                  }}
                  data-testid="memory-cfg-enabled-toggle"
                >
                  {cfgEnabled ? '自动洗炼：已开启' : '自动洗炼：已暂停'}
                </Button>
                <Button
                  variant={allowSparePool ? 'primary' : 'secondary'}
                  size="sm"
                  role="switch"
                  aria-checked={allowSparePool}
                  onClick={() => {
                    setAllowSparePool((v) => !v);
                    setConfigDirty(true);
                  }}
                  data-testid="memory-cfg-spare-toggle"
                >
                  {allowSparePool ? '同机富余订阅池：开启' : '同机富余订阅池：关闭'}
                </Button>
              </div>
            </div>

            <div className="cc-memory-slot-row">
              <Badge tone="accent">Tier 1 主模型</Badge>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  const next =
                    HARNESS_CYCLE[
                      (HARNESS_CYCLE.indexOf(primaryHarness) + 1) % HARNESS_CYCLE.length
                    ] ?? 'claude';
                  setPrimaryHarness(next);
                  setConfigDirty(true);
                }}
                data-testid="memory-primary-harness-btn"
              >
                执行器：{HARNESS_DISPLAY[primaryHarness]}
              </Button>
              <div className="cc-memory-slot-field">
                <TextField
                  label="主洗炼模型 ID"
                  value={primaryModelId}
                  onChange={(v) => {
                    setPrimaryModelId(v);
                    setConfigDirty(true);
                  }}
                  monospace
                  data-testid="memory-primary-model-input"
                />
              </div>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  const next =
                    EFFORT_CYCLE[(EFFORT_CYCLE.indexOf(primaryEffort) + 1) % EFFORT_CYCLE.length] ??
                    'medium';
                  setPrimaryEffort(next);
                  setConfigDirty(true);
                }}
              >
                深度：{primaryEffort}
              </Button>
            </div>

            <div className="cc-memory-form-grid">
              <div className="cc-memory-section-head">
                <span className="cc-memory-budget-sub">
                  Tier 2 备选轮转槽（{fallbacks.length} / {MAX_FALLBACK_SLOTS}，临时兜底永不改写主绑定）
                </span>
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={fallbackLimitReached}
                  disabledReason={
                    fallbackLimitReached ? '备选轮转链最多配置 5 个模型槽位' : undefined
                  }
                  onClick={() => {
                    setFallbacks((prev) => [
                      ...prev,
                      { harness: 'codex', modelId: 'gpt-5.4', effort: 'medium' },
                    ]);
                    setConfigDirty(true);
                  }}
                  data-testid="memory-add-fallback-btn"
                >
                  添加备选槽位
                </Button>
              </div>
              {fallbackLimitReached ? (
                <p className="cc-memory-guard-note" data-testid="memory-fallback-limit-guard">
                  备选轮转链最多配置 5 个模型槽位
                </p>
              ) : null}

              {fallbacks.map((fb, idx) => (
                <div
                  key={`${fb.harness}-${idx}`}
                  className="cc-memory-slot-row"
                  data-testid={`memory-fallback-slot-${idx}`}
                >
                  <Badge tone="neutral">备选 #{idx + 1}</Badge>
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      const nextHarness =
                        HARNESS_CYCLE[
                          (HARNESS_CYCLE.indexOf(fb.harness) + 1) % HARNESS_CYCLE.length
                        ] ?? 'claude';
                      setFallbacks((prev) =>
                        prev.map((row, i) => (i === idx ? { ...row, harness: nextHarness } : row)),
                      );
                      setConfigDirty(true);
                    }}
                  >
                    {HARNESS_DISPLAY[fb.harness]}
                  </Button>
                  <div className="cc-memory-slot-field">
                    <TextField
                      label={`备选槽 #${idx + 1} 模型 ID`}
                      value={fb.modelId}
                      onChange={(v) => {
                        setFallbacks((prev) =>
                          prev.map((row, i) => (i === idx ? { ...row, modelId: v } : row)),
                        );
                        setConfigDirty(true);
                      }}
                      monospace
                    />
                  </div>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      setFallbacks((prev) => prev.filter((_, i) => i !== idx));
                      setConfigDirty(true);
                    }}
                  >
                    移除
                  </Button>
                </div>
              ))}
            </div>

            <TextField
              label="定时洗炼 Cron（标准 5 段）"
              value={cronExpr}
              onChange={(v) => {
                setCronExpr(v);
                setConfigDirty(true);
              }}
              monospace
              error={cronError}
              helperText={cronPreviewText ?? '默认每小时第 30 分钟（30 * * * *）非阻塞批洗炼'}
              data-testid="memory-cron-input"
            />

            <div className="cc-memory-row-wrap">
              <Button
                variant="primary"
                size="sm"
                disabled={Boolean(cronError) || fallbackOverflow || busySubmitting}
                onClick={() => void handleSaveConfig()}
                data-testid="memory-save-config-btn"
              >
                保存洗炼配置
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  if (snapshot) hydrateConfigForm(snapshot.config);
                  setConfigOpen(false);
                }}
              >
                取消
              </Button>
            </div>
          </section>
        ) : null}

        {/* Create / Edit Learning Item Form */}
        {editorOpen ? (
          <section className="cc-memory-section-card" data-testid="memory-item-editor">
            <h3 className="cc-memory-section-title">
              {editingItemId ? '编辑记忆条目' : '新增个人记忆条目'}
            </h3>
            <div className="cc-memory-form-grid">
              <TextField
                label="唯一标识 slug（[a-z0-9-]+）"
                value={slugInput}
                onChange={(v) => {
                  setSlugInput(v);
                  setEditorDirty(true);
                }}
                placeholder="例如 concise-chinese-summary"
                monospace
                readOnly={Boolean(editingItemId)}
                error={slugError}
                data-testid="memory-slug-input"
              />
              <TextField
                label="规则标题"
                value={titleInput}
                onChange={(v) => {
                  setTitleInput(v);
                  setEditorDirty(true);
                }}
                placeholder="例如：先给结论再附命令"
                data-testid="memory-title-input"
              />
              <TextField
                label="记忆内容（将自动经 SecretRedactor 脱敏与斜杠全角中和）"
                value={contentInput}
                onChange={(v) => {
                  setContentInput(v);
                  setEditorDirty(true);
                }}
                multiline
                rows={4}
                placeholder="填写希望 AI 长期遵循的风格偏好、表达习惯或防踩坑护栏…"
                data-testid="memory-content-input"
              />
              <TextField
                label="按需触发目录 Glob（可选，逗号分隔）"
                value={globsInput}
                onChange={(v) => {
                  setGlobsInput(v);
                  setEditorDirty(true);
                }}
                placeholder="例如 apps/client/**/*.tsx, crates/cc-protocol/**"
                monospace
                data-testid="memory-globs-input"
              />
              <div className="cc-memory-row-wrap">
                <Button
                  variant="primary"
                  size="sm"
                  disabled={
                    Boolean(slugError) ||
                    !slugInput.trim() ||
                    !titleInput.trim() ||
                    !contentInput.trim() ||
                    busySubmitting
                  }
                  onClick={() => void handleSaveLearningItem()}
                  data-testid="memory-save-item-btn"
                >
                  保存记忆
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    setEditorDirty(false);
                    setEditorOpen(false);
                  }}
                >
                  取消
                </Button>
              </div>
            </div>
          </section>
        ) : null}

        {/* Recent Captured Episodes Drawer */}
        {episodesOpen ? (
          <section className="cc-memory-section-card" data-testid="memory-episodes-drawer">
            <h3 className="cc-memory-section-title">近期无感采集物料（已脱敏）</h3>
            {snapshot && snapshot.recentEpisodes.length > 0 ? (
              <div className="cc-memory-episode-list">
                {snapshot.recentEpisodes.map((ep) => (
                  <div
                    key={ep.episodeId}
                    className="cc-memory-episode-row"
                    data-testid={`memory-episode-${ep.episodeId}`}
                  >
                    <p className="cc-memory-episode-text">{ep.sanitizedText}</p>
                    <div className="cc-memory-item-badges">
                      <Badge tone="neutral">{ep.signal}</Badge>
                      <Badge tone="accent">权重 {ep.weight}</Badge>
                      <Badge tone={episodeStatusTone(ep.status)}>
                        {episodeStatusLabel(ep.status)}
                      </Badge>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <p className="cc-memory-loading-label">
                近期暂无待处理或已沉淀物料，纠偏、回滚或拒绝计划时将自动无感采集。
              </p>
            )}
          </section>
        ) : null}

        {/* Loading State (>150ms Skeleton) */}
        {loading && showLoadingSkeleton && !snapshot ? (
          <div className="cc-memory-skeleton-stack" data-testid="memory-loading-state">
            <p className="cc-memory-loading-label">正在同步宿主机自进化记忆与槽位预算…</p>
            <Skeleton rows={3} rowHeight={52} label="正在同步宿主机自进化记忆与槽位预算…" />
          </div>
        ) : null}

        {/* Five-Category Switcher */}
        <div className="cc-memory-tabs" role="tablist" aria-label="记忆分类视图">
          {CATEGORY_TABS.map((tab) => {
            const count = snapshot
              ? snapshot.items.filter((it) => itemMatchesTab(it, tab.id)).length
              : 0;
            const selected = activeTab === tab.id;
            return (
              <Button
                key={tab.id}
                variant={selected ? 'primary' : 'ghost'}
                size="sm"
                role="tab"
                aria-selected={selected}
                onClick={() => setActiveTab(tab.id)}
                data-testid={`memory-tab-${tab.id}`}
              >
                {tab.label}（{count}）
              </Button>
            );
          })}
        </div>

        {/* Empty State vs Ready Category List */}
        {!loading && (!snapshot || snapshot.items.length === 0) ? (
          <EmptyState
            title="暂无个人自进化记忆"
            description="尚未沉淀个人自进化记忆，日常纠偏与回滚将在后台自动无感采集并批量洗炼。"
            data-testid="memory-empty-state"
            actions={
              <div className="cc-memory-row-wrap">
                <Button variant="primary" size="md" onClick={openCreateEditor}>
                  手动新增规则
                </Button>
                <Button
                  variant="secondary"
                  size="md"
                  disabled={distillationInFlight || busySubmitting}
                  onClick={() => void handleTriggerDistillation()}
                >
                  立即洗炼
                </Button>
              </div>
            }
          />
        ) : (
          <div className="cc-memory-layout" data-testid="memory-items-list">
            {filteredItems.length === 0 ? (
              <p className="cc-memory-loading-label">
                当前分类暂无条目，可切换其他分类或点击「手动新增规则」。
              </p>
            ) : (
              <div className="cc-memory-list">
                {filteredItems.map((item) => {
                  const isExpanded = expandedItemId === item.itemId;
                  const revs = revisionsByItem[item.itemId] ?? [];
                  return (
                    <article
                      key={item.itemId}
                      className="cc-memory-item-card"
                      data-testid={`memory-item-${item.slug}`}
                    >
                      <div className="cc-memory-item-header">
                        <div className="cc-memory-item-title-block">
                          <h4 className="cc-memory-item-title">{item.title}</h4>
                          <span className="cc-memory-item-slug" translate="no">
                            {item.scope === 'global' ? 'Global' : 'Project'} · {item.slug}
                          </span>
                        </div>
                        <div className="cc-memory-item-badges">
                          <Badge tone="accent">v{item.currentRevision}</Badge>
                          <Badge tone="success">
                            效用 {Math.round(item.bayesianUtility * 100)}%
                          </Badge>
                          <Badge tone="neutral">{item.mountTier}</Badge>
                        </div>
                      </div>

                      <p className="cc-memory-item-content">{item.content}</p>

                      <div className="cc-memory-item-actions">
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => openEditEditor(item)}
                          data-testid={`memory-edit-${item.slug}`}
                        >
                          编辑
                        </Button>
                        <Button
                          variant="ghost"
                          size="sm"
                          aria-expanded={isExpanded}
                          onClick={() => void handleToggleRevisions(item.itemId)}
                          data-testid={`memory-revisions-toggle-${item.slug}`}
                        >
                          {isExpanded ? '收起版本树' : '版本树'}
                        </Button>
                        <Button
                          variant="danger"
                          size="sm"
                          armToConfirm={{ armedLabel: '确认删除条目？', timeoutMs: 3000 }}
                          onClick={() => void handleDeleteItem(item)}
                          data-testid={`memory-delete-${item.slug}`}
                        >
                          删除条目
                        </Button>
                      </div>

                      {isExpanded ? (
                        <div
                          className="cc-memory-revisions"
                          data-testid={`memory-revisions-list-${item.slug}`}
                        >
                          {revs.length === 0 ? (
                            <p className="cc-memory-rev-text">暂无历史修订记录。</p>
                          ) : (
                            revs.map((rev) => {
                              const isCurrent = rev.revisionNo === item.currentRevision;
                              return (
                                <div key={rev.revisionId} className="cc-memory-rev-row">
                                  <div className="cc-memory-rev-meta">
                                    <div className="cc-memory-item-badges">
                                      <Badge tone={isCurrent ? 'accent' : 'neutral'}>
                                        v{rev.revisionNo} · {rev.op}
                                      </Badge>
                                      <span className="cc-memory-item-slug">{rev.reason}</span>
                                    </div>
                                    <p className="cc-memory-rev-text">{rev.nextContent}</p>
                                  </div>
                                  {!isCurrent ? (
                                    <Button
                                      variant="secondary"
                                      size="sm"
                                      armToConfirm={{
                                        armedLabel: `确认回滚至 v${rev.revisionNo}？`,
                                        timeoutMs: 3000,
                                      }}
                                      onClick={() =>
                                        void handleRollbackRevision(item.itemId, rev.revisionNo)
                                      }
                                      data-testid={`memory-rollback-${item.slug}-v${rev.revisionNo}`}
                                    >
                                      回滚至此版本
                                    </Button>
                                  ) : null}
                                </div>
                              );
                            })
                          )}
                        </div>
                      ) : null}
                    </article>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
    </ResponsiveOverlay>
  );
}
