import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  EffortLevel,
  ExecutorTriple,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  PermissionLevel,
  ProjectSummary,
  TaskDetail,
  TeamTemplateDto,
  WorkMode,
} from '../../bridge/generated';
import {
  formatTeamRoleShort,
  formatTripleSummary,
  getTeamRoleBadgeTone,
  roleSlotKey,
} from '../team';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  TextField,
} from '../../design-system';
import {
  ALL_PRODUCTION_HARNESSES,
  EFFORT_OPTIONS,
  LAB_MOCK_ENABLED,
  MOCK_DEV_MODEL_ID,
  PERMISSION_LEVEL_OPTIONS,
  clampEffortToSupported,
  deriveBranchPreview,
  deriveTaskTitleFromPrompt,
  findActiveMainDirWriteTask,
  getHarnessBadgeTone,
  getHarnessDisplayName,
  getHarnessPickerLabel,
  getHarnessUnreadyCopy,
  getMaxSupportedEffort,
  getPermissionLevelLabel,
  parseHarnessDoctorReadiness,
  resolveHarnessChannels,
  resolveHarnessModels,
  resolveSupportedEffortsForModel,
  resolveSupportedHarnessModel,
  sanitizeVisibleModelAliases,
  validateTaskBaseBranch,
  validateTaskTitle,
  type SupportedTaskHarness,
} from './taskValidation';
import './Tasks.css';

export interface CreateTaskSubmitPayload {
  projectId: string;
  title: string;
  workMode: WorkMode;
  baseBranch: string;
  triple: ExecutorTriple;
  channelId?: string | null;
  permissionLevel: PermissionLevel | null;
  teamTemplateId?: string | null;
  /** Optional first coding instruction auto-dispatched immediately after task creation (`HF-03`). */
  initialPrompt?: string | null;
}

export interface CreateTaskOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  project: ProjectSummary | null;
  effectiveSettings: EffectiveSettings | null;
  doctorReport?: HostDoctorReport | null;
  existingTasks: readonly TaskDetail[];
  /** Optional S-25 reusable 5-role Team Templates list. */
  teamTemplates?: readonly TeamTemplateDto[];
  /** Optional draft text carried over from a cancelled task (`[复制草稿新建任务]`, `S-09` §4.2). */
  carriedDraftText?: string | null;
  onCreateTask: (
    payload: CreateTaskSubmitPayload,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
  onOpenOfflineQueue: () => void;
  onOpenHostDoctor?: () => void;
}

interface CreateTaskFormDraft {
  title: string;
  initialPrompt: string;
  workMode: WorkMode;
  baseBranch: string;
  executorMode: SupportedTaskHarness | 'mock';
  modelId: string;
  effort: EffortLevel;
  channelId: string;
  /** `null` inherits Host default (`FD-7` §7.1); non-null overrides for this task only. */
  permissionOverride: PermissionLevel | null;
  /** `null` creates standard 1v1 task; non-null binds 5-role Team Template (`S-25`). */
  teamTemplateId: string | null;
}

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';
const VALIDATION_DEBOUNCE_MS = 200;
const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

function detectMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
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

function makeDefaultDraft(
  project: ProjectSummary | null,
  effectiveSettings: EffectiveSettings | null,
  doctorReport: HostDoctorReport | null,
): CreateTaskFormDraft {
  const settingsHarness = effectiveSettings?.defaultTriple.harness;
  const defaultHarness: SupportedTaskHarness =
    settingsHarness && ALL_PRODUCTION_HARNESSES.includes(settingsHarness)
      ? settingsHarness
      : 'claude';
  const catalog = resolveHarnessModels(doctorReport, defaultHarness);
  const resolvedModel = resolveSupportedHarnessModel(
    doctorReport,
    defaultHarness,
    effectiveSettings?.defaultTriple.modelId,
  );
  const supportedEfforts = resolveSupportedEffortsForModel(catalog, resolvedModel);
  const resolvedEffort = clampEffortToSupported(
    effectiveSettings?.defaultTriple.effort ?? 'high',
    supportedEfforts,
  );
  const channels = resolveHarnessChannels(doctorReport, defaultHarness);
  const defaultChannelId = channels.find((c) => c.isDefault)?.channelId ?? channels[0]?.channelId ?? 'default';
  return {
    title: '',
    initialPrompt: '',
    workMode: 'worktree',
    baseBranch: project?.defaultBranch || 'main',
    executorMode: defaultHarness,
    modelId: resolvedModel,
    effort: resolvedEffort,
    channelId: defaultChannelId,
    permissionOverride: null,
    teamTemplateId: null,
  };
}

export function CreateTaskOverlay({
  open,
  onClose,
  host,
  snapshot,
  project,
  effectiveSettings,
  doctorReport = null,
  existingTasks,
  teamTemplates = [],
  carriedDraftText,
  onCreateTask,
  onOpenOfflineQueue,
  onOpenHostDoctor,
}: CreateTaskOverlayProps) {
  const [isMobile, setIsMobile] = useState<boolean>(detectMobileViewport);
  const [modelPickerOpen, setModelPickerOpen] = useState(false);
  const scopeKey = host && project ? `${host.hostId}:${project.projectId}` : null;
  const draftsByScopeRef = useRef<Record<string, CreateTaskFormDraft>>({});
  const lastScopeKeyRef = useRef<string | null>(scopeKey);
  const scopeKeyRef = useRef<string | null>(scopeKey);
  scopeKeyRef.current = scopeKey;

  const defaultDraft = useMemo(
    () => makeDefaultDraft(project, effectiveSettings, doctorReport),
    [project, effectiveSettings, doctorReport],
  );

  const [draft, setDraft] = useState<CreateTaskFormDraft>(defaultDraft);
  const [debouncedDraft, setDebouncedDraft] = useState<CreateTaskFormDraft>(defaultDraft);
  const [submitPhase, setSubmitPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const submitSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);
  const wasOpenRef = useRef(false);

  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const baseBranchInputRef = useRef<HTMLInputElement | null>(null);
  const errorBannerWrapRef = useRef<HTMLDivElement | null>(null);
  const modelPickerWrapRef = useRef<HTMLDivElement | null>(null);
  const executorRadiosRef = useRef<HTMLDivElement | null>(null);

  const clearSubmitTimers = useCallback(() => {
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
  }, []);

  useEffect(
    () => () => {
      submitSeqRef.current += 1;
      clearSubmitTimers();
    },
    [clearSubmitTimers],
  );

  useEffect(() => {
    if (!submitError) return;
    const el = errorBannerWrapRef.current;
    if (!el) return;
    const scrollParent = el.closest('.cc-overlay-body');
    if (scrollParent) {
      scrollParent.scrollTop = 0;
    } else if (typeof el.scrollIntoView === 'function') {
      el.scrollIntoView({ block: 'start', behavior: 'instant' });
    }
  }, [submitError]);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia(MOBILE_MEDIA_QUERY);
    const onChange = () => setIsMobile(mq.matches);
    onChange();
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const isDraftModified = useCallback(
    (candidate: CreateTaskFormDraft): boolean =>
      candidate.title.trim().length > 0 ||
      candidate.initialPrompt.trim().length > 0 ||
      candidate.workMode !== defaultDraft.workMode ||
      candidate.baseBranch.trim() !== defaultDraft.baseBranch.trim() ||
      candidate.executorMode !== defaultDraft.executorMode ||
      candidate.modelId !== defaultDraft.modelId ||
      candidate.effort !== defaultDraft.effort ||
      candidate.channelId !== defaultDraft.channelId ||
      candidate.permissionOverride !== null ||
      candidate.teamTemplateId !== null,
    [defaultDraft],
  );

  const syncScopeDraft = useCallback(
    (key: string | null, next: CreateTaskFormDraft) => {
      if (!key) return;
      if (isDraftModified(next)) {
        draftsByScopeRef.current[key] = next;
      } else {
        delete draftsByScopeRef.current[key];
      }
    },
    [isDraftModified],
  );

  // Per-(hostId, projectId) draft isolation when switching host or project (`HV-03`)
  useEffect(() => {
    if (lastScopeKeyRef.current === scopeKey) return;
    lastScopeKeyRef.current = scopeKey;
    submitSeqRef.current += 1;
    clearSubmitTimers();
    setSubmitPhase('idle');
    setSubmitError(null);
    setModelPickerOpen(false);
    const restored = (scopeKey ? draftsByScopeRef.current[scopeKey] : undefined) ?? defaultDraft;
    setDraft(restored);
    setDebouncedDraft(restored);
  }, [scopeKey, defaultDraft, clearSubmitTimers]);

  // Reset transient error/phase strictly on false -> true open transition (never wipe mid-flight on background defaultDraft refresh)
  useEffect(() => {
    const justOpened = open && !wasOpenRef.current;
    wasOpenRef.current = open;
    if (!open) {
      submitSeqRef.current += 1;
      clearSubmitTimers();
      setModelPickerOpen(false);
      return;
    }
    if (justOpened) {
      submitSeqRef.current += 1;
      clearSubmitTimers();
      setSubmitError(null);
      setSubmitPhase('idle');
      setModelPickerOpen(false);
    }
    const saved = scopeKey ? draftsByScopeRef.current[scopeKey] : undefined;
    if (!saved) {
      setDraft(defaultDraft);
      setDebouncedDraft(defaultDraft);
    }
  }, [open, scopeKey, defaultDraft, clearSubmitTimers]);

  // 200 ms debounced inline validation (`Q4` / `S-09` §三)
  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedDraft(draft);
    }, VALIDATION_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [draft]);

  const updateDraft = useCallback(
    (partial: Partial<CreateTaskFormDraft>) => {
      setSubmitError(null);
      setDraft((prev) => {
        const next = { ...prev, ...partial };
        syncScopeDraft(scopeKeyRef.current, next);
        return next;
      });
    },
    [syncScopeDraft],
  );

  const clearDraftAndClose = useCallback(() => {
    submitSeqRef.current += 1;
    clearSubmitTimers();
    setSubmitPhase('idle');
    setSubmitError(null);
    setModelPickerOpen(false);
    if (scopeKeyRef.current) {
      delete draftsByScopeRef.current[scopeKeyRef.current];
    }
    setDraft(defaultDraft);
    setDebouncedDraft(defaultDraft);
    onClose();
  }, [defaultDraft, onClose, clearSubmitTimers]);

  const readinessByHarness = useMemo(
    () => ({
      claude: parseHarnessDoctorReadiness(doctorReport, 'claude'),
      agy: parseHarnessDoctorReadiness(doctorReport, 'agy'),
      codex: parseHarnessDoctorReadiness(doctorReport, 'codex'),
      droid: parseHarnessDoctorReadiness(doctorReport, 'droid'),
    }),
    [doctorReport],
  );
  const activeSupportedHarness: SupportedTaskHarness =
    draft.executorMode === 'mock' ? 'claude' : draft.executorMode;
  const activeReadiness = readinessByHarness[activeSupportedHarness];
  const activeModels = useMemo(
    () => resolveHarnessModels(doctorReport, activeSupportedHarness),
    [doctorReport, activeSupportedHarness],
  );
  const activeChannels = useMemo(
    () => resolveHarnessChannels(doctorReport, activeSupportedHarness),
    [doctorReport, activeSupportedHarness],
  );
  const activeModelDescriptor = useMemo(
    () =>
      activeModels.find((m) => m.canonicalId === draft.modelId) ?? activeModels[0]!,
    [activeModels, draft.modelId],
  );
  const supportedEfforts = useMemo(
    () => resolveSupportedEffortsForModel(activeModels, activeModelDescriptor.canonicalId),
    [activeModels, activeModelDescriptor.canonicalId],
  );
  const maxSupportedEffort = useMemo(
    () => getMaxSupportedEffort(supportedEfforts),
    [supportedEfforts],
  );
  const visibleEffortOptions = useMemo(
    () => EFFORT_OPTIONS.filter((opt) => supportedEfforts.includes(opt.value)),
    [supportedEfforts],
  );
  const showEffortClampHint =
    draft.executorMode !== 'mock' && maxSupportedEffort !== 'max';

  const harnessBlockedLocally = draft.executorMode !== 'mock' && !activeReadiness.ready;

  const handleSelectExecutor = useCallback(
    (nextMode: SupportedTaskHarness | 'mock') => {
      setModelPickerOpen(false);
      if (nextMode === 'mock') {
        updateDraft({ executorMode: 'mock', channelId: 'default' });
        return;
      }
      const nextCatalog = resolveHarnessModels(doctorReport, nextMode);
      const nextModelId = resolveSupportedHarnessModel(doctorReport, nextMode, draft.modelId);
      const nextSupportedEfforts = resolveSupportedEffortsForModel(nextCatalog, nextModelId);
      const nextEffort = clampEffortToSupported(draft.effort, nextSupportedEfforts);
      const nextChannels = resolveHarnessChannels(doctorReport, nextMode);
      const nextChannelId = nextChannels.some((c) => c.channelId === draft.channelId)
        ? draft.channelId
        : nextChannels.find((c) => c.isDefault)?.channelId ?? nextChannels[0]?.channelId ?? 'default';
      updateDraft({
        executorMode: nextMode,
        modelId: nextModelId,
        effort: nextEffort,
        channelId: nextChannelId,
      });
    },
    [doctorReport, draft.modelId, draft.effort, draft.channelId, updateDraft],
  );

  const executorChoices = useMemo<ReadonlyArray<SupportedTaskHarness | 'mock'>>(
    () => (LAB_MOCK_ENABLED ? [...ALL_PRODUCTION_HARNESSES, 'mock'] : ALL_PRODUCTION_HARNESSES),
    [],
  );

  const handleExecutorRadioKeyDown = useCallback(
    (event: React.KeyboardEvent<HTMLDivElement>) => {
      const idx = executorChoices.indexOf(draft.executorMode);
      if (idx < 0) return;
      let nextIdx: number | null = null;
      if (event.key === 'ArrowRight' || event.key === 'ArrowDown') {
        nextIdx = (idx + 1) % executorChoices.length;
      } else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') {
        nextIdx = (idx - 1 + executorChoices.length) % executorChoices.length;
      } else if (event.key === 'Home') {
        nextIdx = 0;
      } else if (event.key === 'End') {
        nextIdx = executorChoices.length - 1;
      }
      if (nextIdx === null) return;
      event.preventDefault();
      const nextChoice = executorChoices[nextIdx]!;
      handleSelectExecutor(nextChoice);
      const radioEl = executorRadiosRef.current?.querySelector<HTMLButtonElement>(
        `[data-testid="create-task-executor-${nextChoice}"]`,
      );
      radioEl?.focus();
    },
    [executorChoices, draft.executorMode, handleSelectExecutor],
  );

  const handleSelectModel = useCallback(
    (canonicalId: string, closePicker = false) => {
      const nextSupportedEfforts = resolveSupportedEffortsForModel(activeModels, canonicalId);
      const nextEffort = clampEffortToSupported(draft.effort, nextSupportedEfforts);
      updateDraft({ modelId: canonicalId, effort: nextEffort });
      if (closePicker) {
        setModelPickerOpen(false);
      }
    },
    [activeModels, draft.effort, updateDraft],
  );

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';
  const hostDefaultPerm: PermissionLevel = effectiveSettings?.permissionLevel ?? 'supervised';
  const effectivePerm: PermissionLevel = draft.permissionOverride ?? hostDefaultPerm;

  const activeMainDirTask = useMemo(
    () => (project ? findActiveMainDirWriteTask(existingTasks, project.projectId) : null),
    [existingTasks, project],
  );
  const mainDirBlockedLocally = Boolean(
    draft.workMode === 'main_dir' && effectivePerm !== 'read_only' && activeMainDirTask,
  );

  const derivedTitleFromPrompt = useMemo(
    () =>
      draft.title.trim().length === 0 && draft.initialPrompt.trim().length > 0
        ? deriveTaskTitleFromPrompt(draft.initialPrompt)
        : null,
    [draft.title, draft.initialPrompt],
  );
  const effectiveTitle = draft.title.trim() || derivedTitleFromPrompt || '';
  const liveTitleError = useMemo(() => validateTaskTitle(effectiveTitle), [effectiveTitle]);
  const debouncedEffectiveTitle =
    debouncedDraft.title.trim() ||
    (debouncedDraft.initialPrompt.trim().length > 0
      ? deriveTaskTitleFromPrompt(debouncedDraft.initialPrompt)
      : '');
  const debouncedTitleError = useMemo(
    () => (debouncedDraft.title.length > 0 ? validateTaskTitle(debouncedEffectiveTitle) : null),
    [debouncedDraft.title, debouncedEffectiveTitle],
  );
  const liveBranchError = useMemo(
    () => validateTaskBaseBranch(draft.baseBranch),
    [draft.baseBranch],
  );
  const debouncedBranchError = useMemo(
    () => validateTaskBaseBranch(debouncedDraft.baseBranch),
    [debouncedDraft.baseBranch],
  );

  const branchPreview = useMemo(
    () => deriveBranchPreview(effectiveTitle || 'new-task'),
    [effectiveTitle],
  );

  const isDirty = useMemo(() => isDraftModified(draft), [draft, isDraftModified]);

  const submitCreateTask = useCallback(
    async (modeOverride?: WorkMode, preferOfflineMailbox = false) => {
      if (!host || !project) return;
      const targetMode = modeOverride ?? draft.workMode;
      const resolvedTitle =
        draft.title.trim() ||
        (draft.initialPrompt.trim().length > 0
          ? deriveTaskTitleFromPrompt(draft.initialPrompt)
          : '');
      const titleErr = validateTaskTitle(resolvedTitle);
      if (titleErr) {
        setDebouncedDraft(draft);
        titleInputRef.current?.focus();
        return;
      }
      const branchErr = validateTaskBaseBranch(draft.baseBranch);
      if (branchErr) {
        setDebouncedDraft(draft);
        baseBranchInputRef.current?.focus();
        return;
      }

      if (modeOverride && modeOverride !== draft.workMode) {
        updateDraft({ workMode: modeOverride });
      }

      const seq = ++submitSeqRef.current;
      clearSubmitTimers();
      setSubmitError(null);
      setSubmitPhase('silent');

      inlineTimerRef.current = window.setTimeout(() => {
        inlineTimerRef.current = null;
        if (submitSeqRef.current === seq) setSubmitPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        stalledTimerRef.current = null;
        if (submitSeqRef.current === seq) setSubmitPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);

      const resolvedHarness: SupportedTaskHarness =
        draft.executorMode === 'mock' ? 'claude' : draft.executorMode;
      const resolvedModelId =
        LAB_MOCK_ENABLED && draft.executorMode === 'mock'
          ? MOCK_DEV_MODEL_ID
          : resolveSupportedHarnessModel(doctorReport, resolvedHarness, draft.modelId);
      const clampedEffort = clampEffortToSupported(
        draft.effort,
        resolveSupportedEffortsForModel(
          resolveHarnessModels(doctorReport, resolvedHarness),
          resolvedModelId,
        ),
      );
      const resolvedChannelId =
        draft.executorMode === 'mock'
          ? null
          : activeChannels.some((c) => c.channelId === draft.channelId)
            ? draft.channelId
            : activeChannels[0]?.channelId ?? 'default';

      try {
        const trimmedInitialPrompt = draft.initialPrompt.trim();
        await onCreateTask(
          {
            projectId: project.projectId,
            title: resolvedTitle,
            workMode: targetMode,
            baseBranch: draft.baseBranch.trim(),
            triple: {
              harness: resolvedHarness,
              modelId: resolvedModelId,
              effort: clampedEffort,
            },
            channelId: resolvedChannelId,
            permissionLevel: draft.permissionOverride,
            teamTemplateId: draft.teamTemplateId,
            initialPrompt: trimmedInitialPrompt.length > 0 ? trimmedInitialPrompt : null,
          },
          { preferOfflineMailbox },
        );
        if (submitSeqRef.current !== seq) return;
        clearDraftAndClose();
      } catch (err) {
        if (submitSeqRef.current !== seq) return;
        setSubmitPhase('idle');
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'GIT_WORKTREE_CREATE_FAILED',
                hostId: host.alias,
                harness: null,
                summary: '无法为任务创建隔离 Worktree，请检查基线分支或磁盘空间',
                recovery: { kind: 'change_base_branch', label: '更换基线分支重试' },
              },
        );
      } finally {
        if (submitSeqRef.current === seq) {
          clearSubmitTimers();
        }
      }
    },
    [
      host,
      project,
      draft,
      doctorReport,
      activeChannels,
      updateDraft,
      onCreateTask,
      clearDraftAndClose,
      clearSubmitTimers,
    ],
  );

  const handleRecoverError = useCallback(() => {
    if (!submitError) return;
    if (submitError.code === 'WORKSPACE_MAIN_DIR_BUSY') {
      // One-click recovery (`S-09` §二 row 6 & §三 row 3): switch to Worktree & reuse form immediately
      void submitCreateTask('worktree', false);
      return;
    }
    if (submitError.code === 'MAILBOX_QUOTA_EXCEEDED') {
      onOpenOfflineQueue();
      return;
    }
    if (submitError.code === 'GIT_WORKTREE_CREATE_FAILED') {
      baseBranchInputRef.current?.focus();
      return;
    }
    titleInputRef.current?.focus();
  }, [submitError, submitCreateTask, onOpenOfflineQueue]);

  const harnessBlockedCopy = harnessBlockedLocally
    ? getHarnessUnreadyCopy(activeSupportedHarness)
    : undefined;

  const submitDisabledReason =
    submitPhase === 'stalled'
      ? '响应较慢，请选择转入离线信箱或取消等待'
      : harnessBlockedCopy
        ? harnessBlockedCopy
        : liveTitleError
          ? liveTitleError
          : liveBranchError
            ? liveBranchError
            : mainDirBlockedLocally && activeMainDirTask
              ? `主目录正被「${activeMainDirTask.title}」占用，请切换隔离 Worktree`
              : undefined;

  const isSubmitDisabled = submitPhase !== 'idle' || Boolean(submitDisabledReason);
  const inheritedHarness: SupportedTaskHarness =
    effectiveSettings?.defaultTriple.harness &&
    ALL_PRODUCTION_HARNESSES.includes(effectiveSettings.defaultTriple.harness)
      ? effectiveSettings.defaultTriple.harness
      : 'claude';
  const inheritedHarnessLabel = getHarnessDisplayName(inheritedHarness);
  const inheritedModelLabel = resolveSupportedHarnessModel(
    doctorReport,
    inheritedHarness,
    effectiveSettings?.defaultTriple.modelId,
  );

  return (
    <ResponsiveOverlay
      open={open && Boolean(project)}
      onClose={clearDraftAndClose}
      title={project ? `新建任务 · ${project.name}` : '新建任务'}
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      isDirty={isDirty}
      dirtyConfirm={{
        message: '当前有未提交的新建任务表单内容，确定放弃吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      onKeepEditing={() => {
        if (!isMobile) {
          titleInputRef.current?.focus();
        }
      }}
      data-testid="create-task-overlay"
    >
      <div className="cc-task-form-stack">
        {carriedDraftText && carriedDraftText.trim().length > 0 ? (
          <div
            className="cc-task-draft-carry-notice"
            role="status"
            data-testid="create-task-carried-draft-notice"
          >
            <Badge tone="accent" dot>
              已带入原草稿
            </Badge>
            <span>创建成功后将自动填充原已取消任务的未发送草稿至输入框。</span>
          </div>
        ) : null}

        {submitError ? (
          <div ref={errorBannerWrapRef}>
            <ErrorBanner
              summary={submitError.summary}
              hostLabel={submitError.hostId ?? host?.alias ?? undefined}
              recoveryLabel={
                submitError.code === 'WORKSPACE_MAIN_DIR_BUSY'
                  ? '改为隔离 Worktree 启动'
                  : submitError.recovery.label || '重试操作'
              }
              onRecover={handleRecoverError}
              data-testid="create-task-error-banner"
            />
          </div>
        ) : null}

        <TextField
          label="任务标题"
          value={draft.title}
          onChange={(v) => updateDraft({ title: v })}
          placeholder="例如：修复构建流水线竞态或补齐单测（填写下方首条指令时可留空自动生成）"
          helperText={
            derivedTitleFromPrompt
              ? `未填标题，将自动使用首条指令生成标题：「${derivedTitleFromPrompt}」`
              : undefined
          }
          error={debouncedTitleError ?? undefined}
          autoFocusDesktop={!isMobile}
          inputRef={titleInputRef}
          data-testid="create-task-title-input"
        />

        <TextField
          label="首条指令（选填，创建后立即发送执行）"
          value={draft.initialPrompt}
          onChange={(v) => updateDraft({ initialPrompt: v })}
          placeholder="例如：请排查构建脚本在 Windows 下的路径拼接问题并补齐回归测试"
          multiline
          rows={3}
          helperText="选填：输入后创建完成会自动切入该任务并立即发起首轮对话。"
          data-testid="create-task-initial-prompt-input"
        />

        <div className="cc-task-section">
          <div className="cc-task-section-head">
            <span className="cc-task-section-label">工作模式</span>
            <span className="cc-task-inherit-hint">
              默认推荐隔离 Worktree，自动创建独立目录与分支，互不踩踏改动
            </span>
          </div>

          <div
            className="cc-task-mode-grid"
            role="radiogroup"
            aria-label="工作模式"
            data-testid="create-task-workmode-group"
          >
            <Button
              variant="secondary"
              size="md"
              role="radio"
              aria-checked={draft.workMode === 'worktree'}
              className={`cc-task-choice-card${draft.workMode === 'worktree' ? ' cc-task-choice-card--active' : ''}`}
              onClick={() => updateDraft({ workMode: 'worktree' })}
              data-testid="create-task-mode-worktree"
            >
              <span className="cc-task-choice-inner">
                <span className="cc-task-choice-head">
                  <span className="cc-task-choice-title">隔离 Worktree</span>
                  <Badge tone="success">推荐</Badge>
                </span>
                <span className="cc-task-choice-desc">
                  独立目录与专属分支，隐藏 <span translate="no">.agents/task/</span> 保持工作树干净
                </span>
              </span>
            </Button>

            <Button
              variant="secondary"
              size="md"
              role="radio"
              aria-checked={draft.workMode === 'main_dir'}
              className={`cc-task-choice-card${
                draft.workMode === 'main_dir'
                  ? mainDirBlockedLocally
                    ? ' cc-task-choice-card--busy'
                    : ' cc-task-choice-card--active'
                  : ''
              }`}
              onClick={() => updateDraft({ workMode: 'main_dir' })}
              data-testid="create-task-mode-main-dir"
            >
              <span className="cc-task-choice-inner">
                <span className="cc-task-choice-head">
                  <span className="cc-task-choice-title">
                    主目录 <span translate="no">main_dir</span>
                  </span>
                  {activeMainDirTask ? (
                    <Badge tone="warning" dot>
                      写占用中
                    </Badge>
                  ) : null}
                </span>
                <span className="cc-task-choice-desc">
                  {activeMainDirTask
                    ? `正被「${activeMainDirTask.title}」占用（写任务互斥）`
                    : '直接在仓库主目录修改，仅允许单活跃写任务'}
                </span>
              </span>
            </Button>
          </div>

          {mainDirBlockedLocally && activeMainDirTask ? (
            <div
              className="cc-task-mutex-guard"
              role="status"
              data-testid="create-task-main-dir-guard"
            >
              <span>主目录正被「{activeMainDirTask.title}」占用，请切换隔离 Worktree</span>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => updateDraft({ workMode: 'worktree' })}
                data-testid="create-task-inline-switch-worktree"
              >
                切换为隔离 Worktree
              </Button>
            </div>
          ) : null}

          {draft.workMode === 'worktree' ? (
            <div className="cc-task-branch-preview" data-testid="create-task-branch-preview">
              <span>预计派生分支：</span>
              <span className="cc-task-branch-preview-code" translate="no">
                <MiddleTruncate text={branchPreview} />
              </span>
            </div>
          ) : null}
        </div>

        <div className="cc-task-section">
          <div className="cc-task-section-head">
            <span className="cc-task-section-label">基线分支</span>
            <span className="cc-task-inherit-hint">
              继承自项目默认：
              <span className="cc-task-inherit-branch" translate="no">
                <MiddleTruncate text={project?.defaultBranch ?? 'main'} />
              </span>
            </span>
          </div>
          <TextField
            label="基线分支名称"
            value={draft.baseBranch}
            onChange={(v) => updateDraft({ baseBranch: v })}
            placeholder={project?.defaultBranch ?? 'main'}
            monospace
            error={debouncedBranchError ?? undefined}
            inputRef={baseBranchInputRef}
            data-testid="create-task-base-branch-input"
          />
        </div>

        <div className="cc-task-section">
          <div className="cc-task-section-head">
            <span className="cc-task-section-label">执行器与思考深度</span>
            <span className="cc-task-inherit-hint">
              继承自宿主机默认：
              <span translate="no">{`${inheritedHarnessLabel} · ${inheritedModelLabel}`}</span>
            </span>
          </div>

          <div className="cc-task-pill-group" data-testid="create-task-executor-group">
            <div
              ref={executorRadiosRef}
              className="cc-task-pill-group"
              role="radiogroup"
              aria-label="执行器"
              onKeyDown={handleExecutorRadioKeyDown}
              data-testid="create-task-executor-radios"
            >
              {ALL_PRODUCTION_HARNESSES.map((harness) => {
                const readiness = readinessByHarness[harness];
                const pickerLabel = getHarnessPickerLabel(harness);
                const selected = draft.executorMode === harness;
                return (
                  <Button
                    key={harness}
                    variant="secondary"
                    size="sm"
                    role="radio"
                    aria-checked={selected}
                    className={selected ? 'cc-task-pill--active' : undefined}
                    onClick={() => handleSelectExecutor(harness)}
                    data-testid={`create-task-executor-${harness}`}
                  >
                    <Badge tone={readiness.ready ? getHarnessBadgeTone(harness) : 'warning'} dot>
                      <span translate="no">
                        {readiness.version ? `${pickerLabel} v${readiness.version}` : pickerLabel}
                      </span>
                    </Badge>
                    {!readiness.ready ? (
                      <span
                        className="cc-task-readiness-tag"
                        data-testid={`create-task-${harness}-status-tag`}
                      >
                        {readiness.installed ? '未登录' : '未安装'}
                      </span>
                    ) : null}
                  </Button>
                );
              })}

              {LAB_MOCK_ENABLED ? (
                <Button
                  variant="secondary"
                  size="sm"
                  role="radio"
                  aria-checked={draft.executorMode === 'mock'}
                  className={draft.executorMode === 'mock' ? 'cc-task-pill--active' : undefined}
                  onClick={() => handleSelectExecutor('mock')}
                  data-testid="create-task-executor-mock"
                >
                  <span translate="no">Mock</span>
                </Button>
              ) : null}
            </div>
          </div>

          {harnessBlockedLocally && harnessBlockedCopy ? (
            <div
              className="cc-task-mutex-guard"
              role="status"
              data-testid={`create-task-${activeSupportedHarness}-guarded`}
            >
              <span>{harnessBlockedCopy}</span>
              {onOpenHostDoctor ? (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    onClose();
                    onOpenHostDoctor();
                  }}
                  data-testid="create-task-open-doctor-btn"
                >
                  打开环境体检
                </Button>
              ) : null}
            </div>
          ) : null}

          {draft.executorMode !== 'mock' ? (
            <div className="cc-task-model-picker-wrap" ref={modelPickerWrapRef} data-testid="create-task-model-group">
              <div className="cc-task-model-bar">
                <div
                  className="cc-task-pill-group"
                  role="radiogroup"
                  aria-label="模型"
                  data-testid="create-task-model-radios"
                >
                  {activeModels.map((opt) => (
                    <Button
                      key={opt.canonicalId}
                      variant="secondary"
                      size="sm"
                      role="radio"
                      aria-checked={draft.modelId === opt.canonicalId}
                      className={
                        draft.modelId === opt.canonicalId ? 'cc-task-pill--active' : undefined
                      }
                      disabled={harnessBlockedLocally}
                      disabledReason={harnessBlockedCopy}
                      onClick={() => handleSelectModel(opt.canonicalId)}
                      data-testid={`create-task-model-${opt.canonicalId}`}
                    >
                      <span translate="no">{opt.canonicalId}</span>
                    </Button>
                  ))}
                </div>

                <Button
                  variant="ghost"
                  size="sm"
                  aria-expanded={modelPickerOpen}
                  aria-haspopup="listbox"
                  disabled={harnessBlockedLocally}
                  disabledReason={harnessBlockedCopy}
                  onClick={() => setModelPickerOpen((prev) => !prev)}
                  data-testid="create-task-model-picker-trigger"
                >
                  {`模型目录 (${activeModels.length}) ${modelPickerOpen ? '▴' : '▾'}`}
                </Button>
              </div>
            </div>
          ) : null}

          <div
            className="cc-task-pill-group"
            role="radiogroup"
            aria-label="思考深度"
            data-testid="create-task-effort-group"
          >
            {visibleEffortOptions.map((opt) => (
              <Button
                key={opt.value}
                variant="secondary"
                size="sm"
                role="radio"
                aria-checked={draft.effort === opt.value}
                className={draft.effort === opt.value ? 'cc-task-pill--active' : undefined}
                onClick={() => updateDraft({ effort: opt.value })}
                data-testid={`create-task-effort-${opt.value}`}
              >
                {opt.label}
              </Button>
            ))}
          </div>

          {showEffortClampHint ? (
            <p
              className="cc-task-effort-clamp-hint"
              role="status"
              data-testid="create-task-effort-clamped-hint"
            >
              当前模型最高支持 <span translate="no">{maxSupportedEffort}</span> 推理档位，已自动对齐
            </p>
          ) : null}

          {draft.executorMode !== 'mock' && activeChannels.length >= 2 ? (
            <div className="cc-task-channel-block" data-testid="create-task-channel-group">
              <div className="cc-task-section-head">
                <span className="cc-task-section-label">订阅通道（多账号池）</span>
                <span className="cc-task-inherit-hint">
                  同执行器多订阅隔离池，任务启动后也可在顶栏零交接直切
                </span>
              </div>
              <div
                className="cc-task-pill-group"
                role="radiogroup"
                aria-label="订阅通道"
                data-testid="create-task-channel-radios"
              >
                {activeChannels.map((ch) => {
                  const selected = draft.channelId === ch.channelId;
                  return (
                    <Button
                      key={ch.channelId}
                      variant="secondary"
                      size="sm"
                      role="radio"
                      aria-checked={selected}
                      className={selected ? 'cc-task-pill--active' : undefined}
                      disabled={harnessBlockedLocally}
                      disabledReason={harnessBlockedCopy}
                      onClick={() => updateDraft({ channelId: ch.channelId })}
                      data-testid={`create-task-channel-${ch.channelId}`}
                    >
                      <span>{ch.displayName}</span>
                    </Button>
                  );
                })}
              </div>
            </div>
          ) : null}
        </div>

        <div className="cc-task-section">
          <div className="cc-task-section-head">
            <span className="cc-task-section-label">权限级别</span>
            <span className="cc-task-inherit-hint" data-testid="create-task-perm-inherit-hint">
              {draft.permissionOverride === null
                ? `继承自宿主机默认：${getPermissionLevelLabel(hostDefaultPerm)}（仅作用于本任务，不修改项目或宿主机默认值）`
                : `本任务独立覆写为：${getPermissionLevelLabel(draft.permissionOverride)}（不影响项目或宿主机默认值）`}
            </span>
          </div>

          <div
            className="cc-task-perm-grid"
            role="radiogroup"
            aria-label="权限级别"
            data-testid="create-task-permission-group"
          >
            {PERMISSION_LEVEL_OPTIONS.map((opt) => {
              const selected = effectivePerm === opt.value;
              return (
                <Button
                  key={opt.value}
                  variant="secondary"
                  size="sm"
                  role="radio"
                  aria-checked={selected}
                  className={`cc-task-choice-card${selected ? ' cc-task-choice-card--active' : ''}`}
                  onClick={() =>
                    updateDraft({
                      permissionOverride: opt.value === hostDefaultPerm ? null : opt.value,
                    })
                  }
                  data-testid={`create-task-perm-${opt.value}`}
                >
                  <span className="cc-task-choice-inner">
                    <span className="cc-task-choice-head">
                      <span className="cc-task-choice-title">{opt.label}</span>
                      {opt.value === hostDefaultPerm ? <Badge tone="neutral">默认</Badge> : null}
                    </span>
                    <span className="cc-task-choice-desc">{opt.desc}</span>
                  </span>
                </Button>
              );
            })}
          </div>
        </div>

        <div className="cc-task-section">
          <div className="cc-task-section-head">
            <label className="cc-task-section-label" htmlFor="cc-create-task-team-template">
              团队模板（可选）
            </label>
            <span className="cc-task-inherit-hint">
              {draft.teamTemplateId
                ? '将以 5 角色多智能体团队模式（Planning 态）启动'
                : '不选即以常规 1v1 单执行器模式运行'}
            </span>
          </div>
          <select
            id="cc-create-task-team-template"
            className="cc-team-select"
            value={draft.teamTemplateId ?? ''}
            onChange={(e) => {
              const val = e.target.value.trim();
              updateDraft({ teamTemplateId: val ? val : null });
            }}
            data-testid="create-task-team-template-select"
          >
            <option value="">不启用团队模板（1v1 单执行器模式）</option>
            {teamTemplates.map((tpl) => (
              <option key={tpl.templateId} value={tpl.templateId}>
                {tpl.name}
              </option>
            ))}
          </select>
          {draft.teamTemplateId ? (() => {
            const selectedTpl = teamTemplates.find((t) => t.templateId === draft.teamTemplateId);
            if (!selectedTpl) return null;
            return (
              <div
                className="cc-task-team-preview"
                data-testid="create-task-team-template-preview"
              >
                <span className="cc-task-team-preview-title">
                  5 角色解耦绑定预览（Reviewer / Supervisor 强制只读）
                </span>
                <div className="cc-team-role-chips">
                  {selectedTpl.bindings.map((b) => (
                    <span key={roleSlotKey(b.role)} className="cc-team-role-chip">
                      <Badge tone={getTeamRoleBadgeTone(b.role)}>
                        {formatTeamRoleShort(b.role)}
                      </Badge>
                      <span className="cc-team-role-chip-triple" translate="no">
                        <MiddleTruncate text={formatTripleSummary(b.primaryTriple)} />
                      </span>
                    </span>
                  ))}
                </div>
              </div>
            );
          })() : null}
        </div>

        {submitPhase === 'stalled' ? (
          <div
            className="cc-task-stalled-banner"
            role="alert"
            data-testid="create-task-stalled-escape"
          >
            <span>响应较慢（已等待 5 s），可转入离线信箱排队或取消并保留表单</span>
            <div className="cc-task-stalled-actions">
              <Button
                variant="primary"
                size="sm"
                onClick={() => {
                  submitSeqRef.current += 1;
                  clearSubmitTimers();
                  void submitCreateTask(undefined, true);
                }}
                data-testid="create-task-stalled-queue-offline"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  submitSeqRef.current += 1;
                  clearSubmitTimers();
                  setSubmitPhase('idle');
                }}
                data-testid="create-task-stalled-cancel-restore"
              >
                取消并恢复草稿
              </Button>
            </div>
          </div>
        ) : null}

        <div className="cc-task-footer">
          <div className="cc-task-footer-row">
            <span className="cc-task-footer-status" data-testid="create-task-phase-status">
              {isOffline ? (
                <>
                  <Badge tone="warning" dot data-testid="create-task-offline-badge">
                    宿主机离线
                  </Badge>
                  <span>提交后将加密入队，上线后自动建 Worktree</span>
                </>
              ) : submitPhase === 'inline' ? (
                draft.workMode === 'worktree'
                  ? '正在准备隔离 Worktree 与任务分支…'
                  : '正在准备主目录工作区…'
              ) : (
                '单任务修改权限或模型不会污染宿主机与项目默认设置'
              )}
            </span>

            <Button
              variant="primary"
              size="md"
              loading={submitPhase === 'silent' || submitPhase === 'inline'}
              loadingDelayMs={INLINE_PHASE_DELAY_MS}
              loadingLabel={
                draft.workMode === 'worktree'
                  ? '正在准备隔离 Worktree 与任务分支…'
                  : '正在准备主目录工作区…'
              }
              disabled={isSubmitDisabled}
              disabledReason={submitDisabledReason}
              onClick={() => {
                void submitCreateTask(undefined, false);
              }}
              data-testid="create-task-submit-btn"
            >
              {isOffline
                ? '离线排队创建任务'
                : draft.initialPrompt.trim().length > 0
                  ? '创建并立即发送'
                  : '创建并开始'}
            </Button>
          </div>
        </div>
      </div>

      {/* Controlled ResponsiveOverlay for dynamic model catalog: Popover on Desktop (Esc/FocusTrap/FocusReturn), Bottom Sheet (`>= 48px`) on Mobile (`S-17`/`S-19`, `CS-04`/`CS-06`) */}
      <ResponsiveOverlay
        open={modelPickerOpen}
        onClose={() => setModelPickerOpen(false)}
        title={`选择 ${getHarnessDisplayName(activeSupportedHarness)} 模型`}
        altitude="overlay"
        desktopVariant="popover"
        anchorRef={modelPickerWrapRef}
        data-testid={isMobile ? 'create-task-model-sheet' : 'create-task-model-popover'}
      >
        <div
          className={isMobile ? 'cc-task-model-sheet-list' : 'cc-task-model-popover-list'}
          role="listbox"
          aria-label={isMobile ? '移动端模型选择' : '可用模型目录'}
        >
          {activeModels.map((opt) => {
            const selected = draft.modelId === opt.canonicalId;
            const visibleAliases = sanitizeVisibleModelAliases(opt.aliases);
            return (
              <Button
                key={opt.canonicalId}
                variant="secondary"
                size={isMobile ? 'md' : 'sm'}
                role="option"
                aria-selected={selected}
                className={`cc-task-model-option${isMobile ? ' cc-task-model-option--sheet' : ''}${selected ? ' cc-task-model-option--active' : ''}`}
                onClick={() => handleSelectModel(opt.canonicalId, true)}
                data-testid={
                  isMobile
                    ? `create-task-model-sheet-opt-${opt.canonicalId}`
                    : `create-task-model-popover-opt-${opt.canonicalId}`
                }
              >
                <span className="cc-task-model-option-inner">
                  <span className="cc-task-model-option-head">
                    <span className="cc-task-model-option-name" translate="no">
                      {opt.displayName}
                    </span>
                    {opt.supportsImages ? <Badge tone="neutral">支持读图</Badge> : null}
                  </span>
                  <span className="cc-task-model-option-meta">
                    <span translate="no">{opt.canonicalId}</span>
                    {visibleAliases.length > 0 ? (
                      <>
                        {' · 别名: '}
                        <span translate="no">{visibleAliases.join(', ')}</span>
                      </>
                    ) : null}
                  </span>
                </span>
              </Button>
            );
          })}
        </div>
      </ResponsiveOverlay>
    </ResponsiveOverlay>
  );
}
