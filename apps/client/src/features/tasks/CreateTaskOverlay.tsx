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
  WorkMode,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  TextField,
} from '../../design-system';
import {
  EFFORT_OPTIONS,
  LAB_MOCK_ENABLED,
  MOCK_DEV_MODEL_ID,
  PERMISSION_LEVEL_OPTIONS,
  clampEffortToSupported,
  deriveBranchPreview,
  findActiveMainDirWriteTask,
  getPermissionLevelLabel,
  parseHarnessDoctorReadiness,
  resolveHarnessModels,
  resolveSupportedEffortsForModel,
  resolveSupportedHarnessModel,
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
  permissionLevel: PermissionLevel | null;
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
  workMode: WorkMode;
  baseBranch: string;
  executorMode: SupportedTaskHarness | 'mock';
  modelId: string;
  effort: EffortLevel;
  /** `null` inherits Host default (`FD-7` §7.1); non-null overrides for this task only. */
  permissionOverride: PermissionLevel | null;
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
  const defaultHarness: SupportedTaskHarness =
    effectiveSettings?.defaultTriple.harness === 'agy' ? 'agy' : 'claude';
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
  return {
    title: '',
    workMode: 'worktree',
    baseBranch: project?.defaultBranch || 'main',
    executorMode: defaultHarness,
    modelId: resolvedModel,
    effort: resolvedEffort,
    permissionOverride: null,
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
      candidate.workMode !== defaultDraft.workMode ||
      candidate.baseBranch.trim() !== defaultDraft.baseBranch.trim() ||
      candidate.executorMode !== defaultDraft.executorMode ||
      candidate.modelId !== defaultDraft.modelId ||
      candidate.effort !== defaultDraft.effort ||
      candidate.permissionOverride !== null,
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

  const claudeReadiness = useMemo(
    () => parseHarnessDoctorReadiness(doctorReport, 'claude'),
    [doctorReport],
  );
  const agyReadiness = useMemo(
    () => parseHarnessDoctorReadiness(doctorReport, 'agy'),
    [doctorReport],
  );
  const activeSupportedHarness: SupportedTaskHarness =
    draft.executorMode === 'agy' ? 'agy' : 'claude';
  const activeModels = useMemo(
    () => resolveHarnessModels(doctorReport, activeSupportedHarness),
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
  const visibleEffortOptions = useMemo(
    () => EFFORT_OPTIONS.filter((opt) => supportedEfforts.includes(opt.value)),
    [supportedEfforts],
  );

  const claudeBlockedLocally = draft.executorMode === 'claude' && !claudeReadiness.ready;
  const agyBlockedLocally = draft.executorMode === 'agy' && !agyReadiness.ready;
  const harnessBlockedLocally = claudeBlockedLocally || agyBlockedLocally;

  const handleSelectExecutor = useCallback(
    (nextMode: SupportedTaskHarness | 'mock') => {
      setModelPickerOpen(false);
      if (nextMode === 'mock') {
        updateDraft({ executorMode: 'mock' });
        return;
      }
      const nextCatalog = resolveHarnessModels(doctorReport, nextMode);
      const nextModelId = resolveSupportedHarnessModel(doctorReport, nextMode, draft.modelId);
      const nextSupportedEfforts = resolveSupportedEffortsForModel(nextCatalog, nextModelId);
      const nextEffort = clampEffortToSupported(draft.effort, nextSupportedEfforts);
      updateDraft({
        executorMode: nextMode,
        modelId: nextModelId,
        effort: nextEffort,
      });
    },
    [doctorReport, draft.modelId, draft.effort, updateDraft],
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

  const liveTitleError = useMemo(() => validateTaskTitle(draft.title), [draft.title]);
  const debouncedTitleError = useMemo(
    () => (debouncedDraft.title.length > 0 ? validateTaskTitle(debouncedDraft.title) : null),
    [debouncedDraft.title],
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
    () => deriveBranchPreview(draft.title || 'new-task'),
    [draft.title],
  );

  const isDirty = useMemo(() => isDraftModified(draft), [draft, isDraftModified]);

  const submitCreateTask = useCallback(
    async (modeOverride?: WorkMode, preferOfflineMailbox = false) => {
      if (!host || !project) return;
      const targetMode = modeOverride ?? draft.workMode;
      const titleErr = validateTaskTitle(draft.title);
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
        draft.executorMode === 'agy' ? 'agy' : 'claude';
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

      try {
        await onCreateTask(
          {
            projectId: project.projectId,
            title: draft.title.trim(),
            workMode: targetMode,
            baseBranch: draft.baseBranch.trim(),
            triple: {
              harness: resolvedHarness,
              modelId: resolvedModelId,
              effort: clampedEffort,
            },
            permissionLevel: draft.permissionOverride,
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

  const submitDisabledReason =
    submitPhase === 'stalled'
      ? '响应较慢，请选择转入离线信箱或取消等待'
      : agyBlockedLocally
        ? '宿主机未检测到已登录的 AGY CLI，请先前往环境体检查看安装与登录命令'
        : claudeBlockedLocally
          ? '宿主机未检测到已登录的 Claude Code，请先在环境体检中完成配置'
          : liveTitleError
            ? liveTitleError
            : liveBranchError
              ? liveBranchError
              : mainDirBlockedLocally && activeMainDirTask
                ? `主目录正被「${activeMainDirTask.title}」占用，请切换隔离 Worktree`
                : undefined;

  const isSubmitDisabled = submitPhase !== 'idle' || Boolean(submitDisabledReason);
  const inheritedHarnessLabel =
    effectiveSettings?.defaultTriple.harness === 'agy' ? 'Antigravity' : 'Claude';
  const inheritedModelLabel = resolveSupportedHarnessModel(
    doctorReport,
    effectiveSettings?.defaultTriple.harness === 'agy' ? 'agy' : 'claude',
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
          placeholder="例如：修复构建流水线竞态或补齐单测"
          error={debouncedTitleError ?? undefined}
          autoFocusDesktop={!isMobile}
          inputRef={titleInputRef}
          data-testid="create-task-title-input"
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
              className="cc-task-pill-group"
              role="radiogroup"
              aria-label="执行器"
              data-testid="create-task-executor-radios"
            >
              <Button
                variant="secondary"
                size="sm"
                role="radio"
                aria-checked={draft.executorMode === 'claude'}
                className={draft.executorMode === 'claude' ? 'cc-task-pill--active' : undefined}
                onClick={() => handleSelectExecutor('claude')}
                data-testid="create-task-executor-claude"
              >
                <Badge tone={claudeReadiness.ready ? 'claude' : 'warning'} dot>
                  <span translate="no">
                    {claudeReadiness.version
                      ? `Claude Code v${claudeReadiness.version}`
                      : 'Claude Code'}
                  </span>
                </Badge>
              </Button>

              <Button
                variant="secondary"
                size="sm"
                role="radio"
                aria-checked={draft.executorMode === 'agy'}
                className={draft.executorMode === 'agy' ? 'cc-task-pill--active' : undefined}
                onClick={() => handleSelectExecutor('agy')}
                data-testid="create-task-executor-agy"
              >
                <Badge tone={agyReadiness.ready ? 'agy' : 'warning'} dot>
                  <span translate="no">
                    {agyReadiness.version
                      ? `Antigravity (AGY) v${agyReadiness.version}`
                      : 'Antigravity (AGY)'}
                  </span>
                </Badge>
                {!agyReadiness.ready ? (
                  <span className="cc-task-readiness-tag" data-testid="create-task-agy-status-tag">
                    {agyReadiness.installed ? '未登录' : '未安装'}
                  </span>
                ) : null}
              </Button>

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

          {claudeBlockedLocally ? (
            <div
              className="cc-task-mutex-guard"
              role="status"
              data-testid="create-task-claude-guarded"
            >
              <span>宿主机未检测到已登录的 Claude Code，请先在环境体检中完成配置</span>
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

          {agyBlockedLocally ? (
            <div
              className="cc-task-mutex-guard"
              role="status"
              data-testid="create-task-agy-guarded"
            >
              <span>宿主机未检测到已登录的 AGY CLI，请先前往环境体检查看安装与登录命令</span>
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
                      disabledReason={
                        agyBlockedLocally
                          ? '宿主机未检测到已登录的 AGY CLI，请先前往环境体检查看安装与登录命令'
                          : claudeBlockedLocally
                            ? '宿主机未检测到已登录的 Claude Code，请先在环境体检中完成配置'
                            : undefined
                      }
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
                  disabledReason={
                    agyBlockedLocally
                      ? '宿主机未检测到已登录的 AGY CLI，请先前往环境体检查看安装与登录命令'
                      : claudeBlockedLocally
                        ? '宿主机未检测到已登录的 Claude Code，请先在环境体检中完成配置'
                        : undefined
                  }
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
              {isOffline ? '离线排队创建任务' : '创建并开始'}
            </Button>
          </div>
        </div>
      </div>

      {/* Controlled ResponsiveOverlay for dynamic model catalog: Popover on Desktop (Esc/FocusTrap/FocusReturn), Bottom Sheet (`>= 48px`) on Mobile (`S-17` §四 4.1, `CS-04`/`CS-06`) */}
      <ResponsiveOverlay
        open={modelPickerOpen}
        onClose={() => setModelPickerOpen(false)}
        title={activeSupportedHarness === 'agy' ? '选择 Antigravity 模型' : '选择 Claude Code 模型'}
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
                  <span className="cc-task-model-option-meta" translate="no">
                    {opt.canonicalId}
                    {opt.aliases.length > 0 ? ` · 别名: ${opt.aliases.join(', ')}` : ''}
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
