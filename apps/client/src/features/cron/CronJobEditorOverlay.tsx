import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  CronJobSummary,
  CronMissedPolicy,
  CronSchedulePreview,
  EffectiveSettings,
  EffortLevel,
  ExecutorTriple,
  HarnessKind,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  PermissionLevel,
  ProjectSummary,
  TaskDetail,
  TeamTemplateDto,
  WorkMode,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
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
  clampEffortToSupported,
  EFFORT_OPTIONS,
  findActiveMainDirWriteTask,
  getHarnessDisplayName,
  getPermissionLevelLabel,
  resolveHarnessModels,
  resolveSupportedEffortsForModel,
  resolveSupportedHarnessModel,
} from '../tasks/taskValidation';
import {
  CRON_DEFAULT_RUN_ONCE_GRACE_MS,
  CRON_MAX_PROMPT_CHARS,
  CRON_MAX_TITLE_CHARS,
  CRON_QUICK_PRESETS,
  CRON_SYNTAX_EXAMPLES,
  evaluateLocalFiveFieldCronPreview,
  formatCronFullTimestamp,
  formatLocalRunAtInput,
  formatMissedPolicyLabel,
  parseLocalRunAtInput,
  parseMaxRunsInput,
} from './cronValidation';

export type CronScheduleMode = 'cron' | 'run_at';

export interface CronEditorDraft {
  projectId: string;
  title: string;
  prompt: string;
  scheduleMode: CronScheduleMode;
  scheduleExpr: string;
  runAtInput: string;
  workMode: WorkMode;
  missedPolicy: CronMissedPolicy;
  maxRunsInput: string;
  enabled: boolean;
  /** `null` inherits Host default triple */
  harnessOverride: HarnessKind | null;
  /** `null` inherits resolved default model for `harnessOverride` */
  modelIdOverride: string | null;
  /** `null` inherits Host default effort */
  effortOverride: EffortLevel | null;
  /** `null` inherits Host default permission level */
  permissionOverride: PermissionLevel | null;
  /** `null` runs standard 1v1 task */
  teamTemplateId: string | null;
  /** Preserved custom `run_once` grace window in ms (`null` falls back to 24h when `missedPolicy === 'run_once'`). */
  graceWindowMs: number | null;
}

export interface CronJobEditorOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  projects: readonly ProjectSummary[];
  tasks: readonly TaskDetail[];
  teamTemplates: readonly TeamTemplateDto[];
  effectiveSettings: EffectiveSettings | null;
  doctorReport: HostDoctorReport | null;
  initialProjectId: string | null;
  editingJob: CronJobSummary | null;
  /** Restored draft passed back when revoking an offline queued UpsertCronJob (`S-28` §二 State 5). */
  restoredDraft?: CronEditorDraft | null;
  onClearRestoredDraft?: () => void;
  onRefreshCronJobs?: () => Promise<void>;
  onSaved: (
    savedDraft: CronEditorDraft,
    result: { clientCmdId: string; queuedOffline: boolean },
    targetCronId: string | null,
  ) => void;
}

const VALIDATION_DEBOUNCE_MS = 200;
const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;
const CRON_DRAFT_STORAGE_PREFIX = 'cc-agent-cron-editor-draft-v1:';

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function makeDefaultRunAtInput(): string {
  const nextHour = Date.now() + 60 * 60 * 1000;
  return formatLocalRunAtInput(nextHour);
}

export function buildCronEditorDraft(
  projects: readonly ProjectSummary[],
  initialProjectId: string | null,
  editingJob: CronJobSummary | null,
): CronEditorDraft {
  if (editingJob) {
    const isRunAt = editingJob.scheduleExpr === null && editingJob.runAtMs !== null;
    return {
      projectId: editingJob.projectId,
      title: editingJob.payload.title,
      prompt: editingJob.payload.prompt,
      scheduleMode: isRunAt ? 'run_at' : 'cron',
      scheduleExpr: editingJob.scheduleExpr ?? '0 9 * * *',
      runAtInput:
        editingJob.runAtMs !== null
          ? formatLocalRunAtInput(editingJob.runAtMs)
          : makeDefaultRunAtInput(),
      workMode: editingJob.payload.workMode,
      missedPolicy: editingJob.missedPolicy,
      maxRunsInput: editingJob.maxRuns !== null ? String(editingJob.maxRuns) : '',
      enabled: editingJob.enabled,
      harnessOverride: editingJob.payload.triple?.harness ?? null,
      modelIdOverride: editingJob.payload.triple?.modelId ?? null,
      effortOverride: editingJob.payload.triple?.effort ?? null,
      permissionOverride: editingJob.payload.permissionLevel ?? null,
      teamTemplateId: editingJob.payload.teamTemplateId ?? null,
      graceWindowMs: editingJob.payload.graceWindowMs ?? null,
    };
  }

  const fallbackProjectId =
    (initialProjectId && projects.some((p) => p.projectId === initialProjectId)
      ? initialProjectId
      : projects[0]?.projectId) ?? '';

  return {
    projectId: fallbackProjectId,
    title: '',
    prompt: '',
    scheduleMode: 'cron',
    scheduleExpr: '0 9 * * *',
    runAtInput: makeDefaultRunAtInput(),
    workMode: 'worktree',
    missedPolicy: 'queue',
    maxRunsInput: '',
    enabled: true,
    harnessOverride: null,
    modelIdOverride: null,
    effortOverride: null,
    permissionOverride: null,
    teamTemplateId: null,
    graceWindowMs: null,
  };
}

function draftsEqual(a: CronEditorDraft, b: CronEditorDraft): boolean {
  return (
    a.projectId === b.projectId &&
    a.title === b.title &&
    a.prompt === b.prompt &&
    a.scheduleMode === b.scheduleMode &&
    a.scheduleExpr === b.scheduleExpr &&
    a.runAtInput === b.runAtInput &&
    a.workMode === b.workMode &&
    a.missedPolicy === b.missedPolicy &&
    a.maxRunsInput === b.maxRunsInput &&
    a.enabled === b.enabled &&
    a.harnessOverride === b.harnessOverride &&
    a.modelIdOverride === b.modelIdOverride &&
    a.effortOverride === b.effortOverride &&
    a.permissionOverride === b.permissionOverride &&
    a.teamTemplateId === b.teamTemplateId &&
    a.graceWindowMs === b.graceWindowMs
  );
}

function readPersistedDraft(scopeKey: string): CronEditorDraft | null {
  if (typeof localStorage === 'undefined') return null;
  try {
    const raw = localStorage.getItem(`${CRON_DRAFT_STORAGE_PREFIX}${scopeKey}`);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<CronEditorDraft>;
    if (!parsed || typeof parsed.title !== 'string' || typeof parsed.prompt !== 'string') {
      return null;
    }
    return {
      projectId: parsed.projectId ?? '',
      title: parsed.title,
      prompt: parsed.prompt,
      scheduleMode: parsed.scheduleMode === 'run_at' ? 'run_at' : 'cron',
      scheduleExpr: typeof parsed.scheduleExpr === 'string' ? parsed.scheduleExpr : '0 9 * * *',
      runAtInput:
        typeof parsed.runAtInput === 'string' ? parsed.runAtInput : makeDefaultRunAtInput(),
      workMode: parsed.workMode === 'main_dir' ? 'main_dir' : 'worktree',
      missedPolicy:
        parsed.missedPolicy === 'skip' || parsed.missedPolicy === 'run_once'
          ? parsed.missedPolicy
          : 'queue',
      maxRunsInput: typeof parsed.maxRunsInput === 'string' ? parsed.maxRunsInput : '',
      enabled: typeof parsed.enabled === 'boolean' ? parsed.enabled : true,
      harnessOverride: parsed.harnessOverride ?? null,
      modelIdOverride: parsed.modelIdOverride ?? null,
      effortOverride: parsed.effortOverride ?? null,
      permissionOverride: parsed.permissionOverride ?? null,
      teamTemplateId: parsed.teamTemplateId ?? null,
      graceWindowMs: typeof parsed.graceWindowMs === 'number' ? parsed.graceWindowMs : null,
    };
  } catch {
    return null;
  }
}

function writePersistedDraft(scopeKey: string, draft: CronEditorDraft | null): void {
  if (typeof localStorage === 'undefined') return;
  try {
    const key = `${CRON_DRAFT_STORAGE_PREFIX}${scopeKey}`;
    if (!draft) {
      localStorage.removeItem(key);
    } else {
      localStorage.setItem(key, JSON.stringify(draft));
    }
  } catch {
    // Ignore quota errors
  }
}

function jobRevisionFingerprint(job: CronJobSummary | null): string {
  if (!job) return '';
  return JSON.stringify({
    cronId: job.cronId,
    projectId: job.projectId,
    scheduleExpr: job.scheduleExpr,
    runAtMs: job.runAtMs,
    missedPolicy: job.missedPolicy,
    maxRuns: job.maxRuns,
    enabled: job.enabled,
    title: job.payload.title,
    prompt: job.payload.prompt,
    workMode: job.payload.workMode,
    triple: job.payload.triple,
    permissionLevel: job.payload.permissionLevel,
    teamTemplateId: job.payload.teamTemplateId,
    graceWindowMs: job.payload.graceWindowMs,
  });
}

export function CronJobEditorOverlay({
  open,
  onClose,
  host,
  snapshot,
  projects,
  tasks,
  teamTemplates,
  effectiveSettings,
  doctorReport,
  initialProjectId,
  editingJob,
  restoredDraft = null,
  onClearRestoredDraft,
  onRefreshCronJobs,
  onSaved,
}: CronJobEditorOverlayProps) {
  const bridge = useClientBridge();
  const hostId = host?.hostId ?? null;
  const hostAlias = host?.alias ?? snapshot?.hostAlias ?? '宿主机';
  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';

  const [targetCronId, setTargetCronId] = useState<string | null>(editingJob?.cronId ?? null);
  const scopeKey = hostId ? `${hostId}:${targetCronId ?? 'new'}` : null;

  // Snapshot baseline once per open session so wall-clock minute boundaries or prop array identities
  // never cause false `isDirty === true` on an untouched form (`CS-07` / `S-28` §三).
  const [baselineDraft, setBaselineDraft] = useState<CronEditorDraft>(() =>
    buildCronEditorDraft(projects, initialProjectId, editingJob),
  );
  const [draft, setDraft] = useState<CronEditorDraft>(baselineDraft);
  const [debouncedDraft, setDebouncedDraft] = useState<CronEditorDraft>(baselineDraft);
  const [previewState, setPreviewState] = useState<{
    expr: string;
    phase: 'idle' | 'silent' | 'inline';
    result: CronSchedulePreview | null;
    offlineFallback: boolean;
  }>({ expr: '', phase: 'idle', result: null, offlineFallback: false });
  const [showExamples, setShowExamples] = useState(false);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [submitPhase, setSubmitPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [remoteConflict, setRemoteConflict] = useState<'updated' | 'deleted' | null>(null);
  const [copiedSummary, setCopiedSummary] = useState(false);

  const requestDismissRef = useRef<(() => void) | null>(null);
  const lastSubmitOfflineRef = useRef(false);
  const baselineRevisionRef = useRef<string>('');
  const wasOpenRef = useRef(false);
  const submitSeqRef = useRef(0);
  const previewSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);
  const previewInlineTimerRef = useRef<number | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const promptTextareaRef = useRef<HTMLTextAreaElement | null>(null);
  const exprInputRef = useRef<HTMLInputElement | null>(null);
  const runAtInputRef = useRef<HTMLInputElement | null>(null);
  const maxRunsInputRef = useRef<HTMLInputElement | null>(null);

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

  const clearPreviewTimer = useCallback(() => {
    if (previewInlineTimerRef.current !== null) {
      window.clearTimeout(previewInlineTimerRef.current);
      previewInlineTimerRef.current = null;
    }
  }, []);

  useEffect(
    () => () => {
      submitSeqRef.current += 1;
      previewSeqRef.current += 1;
      clearSubmitTimers();
      clearPreviewTimer();
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    },
    [clearSubmitTimers, clearPreviewTimer],
  );

  const isDirty = useMemo(() => !draftsEqual(draft, baselineDraft), [draft, baselineDraft]);

  // Initialize cleanly on false -> true open transition (never overwrite active user draft on background updates)
  useEffect(() => {
    const justOpened = open && !wasOpenRef.current;
    wasOpenRef.current = open;
    if (!open) {
      submitSeqRef.current += 1;
      clearSubmitTimers();
      clearPreviewTimer();
      setSubmitPhase('idle');
      setSubmitError(null);
      setRemoteConflict(null);
      setShowExamples(false);
      return;
    }
    if (!justOpened) return;

    submitSeqRef.current += 1;
    clearSubmitTimers();
    setSubmitPhase('idle');
    setSubmitError(null);
    setRemoteConflict(null);
    setCopiedSummary(false);
    setShowExamples(false);

    const nextTargetId = editingJob?.cronId ?? null;
    setTargetCronId(nextTargetId);
    baselineRevisionRef.current = jobRevisionFingerprint(editingJob);

    const nextScope = hostId ? `${hostId}:${nextTargetId ?? 'new'}` : null;
    const defaultSnapshot = buildCronEditorDraft(projects, initialProjectId, editingJob);
    setBaselineDraft(defaultSnapshot);

    const initial =
      restoredDraft ??
      (nextScope ? readPersistedDraft(nextScope) : null) ??
      defaultSnapshot;

    if (restoredDraft) {
      onClearRestoredDraft?.();
    }

    setDraft(initial);
    setDebouncedDraft(initial);
    setShowAdvanced(
      Boolean(
        initial.harnessOverride || initial.permissionOverride || initial.teamTemplateId,
      ),
    );
  }, [
    open,
    hostId,
    editingJob,
    projects,
    initialProjectId,
    restoredDraft,
    onClearRestoredDraft,
    clearSubmitTimers,
    clearPreviewTimer,
  ]);

  // CS-07 / S-28 §4.2: Detect remote update or deletion while user is editing an existing job
  useEffect(() => {
    if (!open || !targetCronId) return;
    if (!editingJob) {
      if (isDirty) {
        setRemoteConflict('deleted');
      }
      return;
    }
    const rev = jobRevisionFingerprint(editingJob);
    if (baselineRevisionRef.current && rev !== baselineRevisionRef.current) {
      if (isDirty) {
        setRemoteConflict('updated');
      } else {
        baselineRevisionRef.current = rev;
        const fresh = buildCronEditorDraft(projects, initialProjectId, editingJob);
        setBaselineDraft(fresh);
        setDraft(fresh);
        setDebouncedDraft(fresh);
      }
    }
  }, [open, targetCronId, editingJob, isDirty, projects, initialProjectId]);

  // 200ms debounced inline preflight (`S-28` §三)
  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => {
      setDebouncedDraft(draft);
    }, VALIDATION_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [open, draft]);

  // Live 200ms previewCronSchedule call when in 5-field Cron mode
  useEffect(() => {
    if (!open || !hostId || debouncedDraft.scheduleMode !== 'cron') {
      clearPreviewTimer();
      setPreviewState({ expr: '', phase: 'idle', result: null, offlineFallback: false });
      return;
    }

    const expr = debouncedDraft.scheduleExpr.trim();
    if (!expr) {
      clearPreviewTimer();
      setPreviewState({
        expr: '',
        phase: 'idle',
        result: {
          valid: false,
          errorReason: 'Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）',
          nextFireTimesMs: [],
        },
        offlineFallback: isOffline,
      });
      return;
    }

    const seq = ++previewSeqRef.current;
    clearPreviewTimer();

    if (isOffline) {
      const localPreview = evaluateLocalFiveFieldCronPreview(expr);
      setPreviewState({ expr, phase: 'idle', result: localPreview, offlineFallback: true });
      return;
    }

    // Clear stale prior-expression result immediately so an invalid edited expr can never borrow validity
    setPreviewState({ expr, phase: 'silent', result: null, offlineFallback: false });
    previewInlineTimerRef.current = window.setTimeout(() => {
      if (previewSeqRef.current === seq) {
        setPreviewState((prev) => (prev.expr === expr ? { ...prev, phase: 'inline' } : prev));
      }
    }, INLINE_PHASE_DELAY_MS);

    let cancelled = false;
    void bridge
      .previewCronSchedule(hostId, expr)
      .then((res) => {
        if (cancelled || previewSeqRef.current !== seq) return;
        clearPreviewTimer();
        setPreviewState({ expr, phase: 'idle', result: res, offlineFallback: false });
      })
      .catch(() => {
        if (cancelled || previewSeqRef.current !== seq) return;
        clearPreviewTimer();
        setPreviewState({
          expr,
          phase: 'idle',
          result: evaluateLocalFiveFieldCronPreview(expr),
          offlineFallback: true,
        });
      });

    return () => {
      cancelled = true;
      clearPreviewTimer();
    };
  }, [open, hostId, debouncedDraft.scheduleMode, debouncedDraft.scheduleExpr, isOffline, bridge, clearPreviewTimer]);

  const updateDraft = useCallback(
    (partial: Partial<CronEditorDraft>) => {
      setSubmitError(null);
      setDraft((prev) => {
        const next = { ...prev, ...partial };
        if (scopeKey) {
          writePersistedDraft(scopeKey, draftsEqual(next, baselineDraft) ? null : next);
        }
        return next;
      });
    },
    [scopeKey, baselineDraft],
  );

  // Explicit discard (`[放弃修改]` or clean close) clears localStorage draft so abandoned edits never resurrect (`CS-07`)
  const handleDiscardAndClose = useCallback(() => {
    if (scopeKey) {
      writePersistedDraft(scopeKey, null);
    }
    onClose();
  }, [scopeKey, onClose]);

  const trimmedLiveExpr = draft.scheduleExpr.trim();
  const matchingPreviewResult =
    draft.scheduleMode === 'cron' && previewState.expr === trimmedLiveExpr
      ? previewState.result
      : null;

  // Compute structured field validation synchronously on live `draft` so edits within 200ms can never bypass `Guarded`
  const validation = useMemo(() => {
    const projectError =
      !draft.projectId || !projects.some((p) => p.projectId === draft.projectId)
        ? '请先在左栏注册至少 1 个本地项目仓库'
        : null;

    const cleanTitle = draft.title.trim();
    const titleError =
      cleanTitle.length === 0
        ? '请输入定时任务标题'
        : cleanTitle.length > CRON_MAX_TITLE_CHARS
          ? `标题长度不得超过 ${CRON_MAX_TITLE_CHARS} 个字符`
          : null;

    const cleanPrompt = draft.prompt.trim();
    const promptError =
      cleanPrompt.length === 0
        ? '请输入定时任务执行指令 Prompt'
        : cleanPrompt.length > CRON_MAX_PROMPT_CHARS
          ? `执行指令长度不得超过 ${CRON_MAX_PROMPT_CHARS} 个字符`
          : null;

    const maxRunsCheck = parseMaxRunsInput(draft.maxRunsInput);
    const maxRunsExhaustedError =
      targetCronId &&
      editingJob &&
      draft.enabled &&
      maxRunsCheck.valid &&
      maxRunsCheck.value !== null &&
      editingJob.runCount >= maxRunsCheck.value
        ? `已运行 ${editingJob.runCount} 次，启用前请将最大执行次数调至 > ${editingJob.runCount} 或留空不限`
        : null;
    const maxRunsError =
      (!maxRunsCheck.valid ? maxRunsCheck.error : null) ?? maxRunsExhaustedError;

    let cronError: string | null = null;
    let runAtError: string | null = null;
    let parsedRunAtMs: number | null = null;

    if (draft.scheduleMode === 'cron') {
      if (matchingPreviewResult) {
        if (!matchingPreviewResult.valid) {
          cronError =
            matchingPreviewResult.errorReason ??
            'Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）';
        }
      } else {
        const localCheck = evaluateLocalFiveFieldCronPreview(draft.scheduleExpr);
        if (!localCheck.valid) {
          cronError =
            localCheck.errorReason ??
            'Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）';
        }
      }
    } else {
      parsedRunAtMs = parseLocalRunAtInput(draft.runAtInput);
      if (parsedRunAtMs === null) {
        runAtError = '请使用 YYYY-MM-DD HH:mm 格式输入有效的一次性触发时间';
      } else if ((!targetCronId || draft.enabled) && parsedRunAtMs <= Date.now()) {
        runAtError = '一次性定时执行时间必须晚于当前时间';
      }
    }

    const activeMainDirTask =
      draft.workMode === 'main_dir' && draft.projectId
        ? findActiveMainDirWriteTask(tasks, draft.projectId)
        : null;

    const disabledReason =
      projectError ??
      (cronError || runAtError
        ? '请先输入有效的 5 段 Cron 表达式或未来执行时间'
        : maxRunsError
          ? maxRunsError
          : titleError || promptError
            ? '请填写定时任务标题与执行指令 Prompt'
            : undefined);

    return {
      projectError,
      titleError,
      promptError,
      cronError,
      runAtError,
      parsedRunAtMs,
      maxRunsCheck,
      maxRunsError,
      activeMainDirTask,
      disabledReason,
      canSubmit: !disabledReason,
    };
  }, [draft, projects, tasks, matchingPreviewResult, targetCronId, editingJob]);

  const harnessModelOptions = useMemo(
    () => (draft.harnessOverride ? resolveHarnessModels(doctorReport, draft.harnessOverride) : []),
    [doctorReport, draft.harnessOverride],
  );

  const effectiveModelIdForHarness = useMemo(() => {
    if (!draft.harnessOverride) return null;
    return (
      draft.modelIdOverride ??
      resolveSupportedHarnessModel(
        doctorReport,
        draft.harnessOverride,
        effectiveSettings?.defaultTriple.modelId,
      )
    );
  }, [draft.harnessOverride, draft.modelIdOverride, doctorReport, effectiveSettings]);

  const supportedEffortsForModel = useMemo(() => {
    if (!draft.harnessOverride || !effectiveModelIdForHarness) return [];
    return resolveSupportedEffortsForModel(harnessModelOptions, effectiveModelIdForHarness);
  }, [draft.harnessOverride, effectiveModelIdForHarness, harnessModelOptions]);

  const effectiveEffortForHarness = useMemo(() => {
    if (!draft.harnessOverride) return null;
    const rawEffort = draft.effortOverride ?? effectiveSettings?.defaultTriple.effort ?? 'high';
    return clampEffortToSupported(rawEffort, supportedEffortsForModel);
  }, [draft.harnessOverride, draft.effortOverride, effectiveSettings, supportedEffortsForModel]);

  const buildPayloadJob = useCallback((): CronJobSummary => {
    let triple: ExecutorTriple | null = null;
    if (draft.harnessOverride) {
      const resolvedModelId =
        draft.modelIdOverride ??
        resolveSupportedHarnessModel(
          doctorReport,
          draft.harnessOverride,
          effectiveSettings?.defaultTriple.modelId,
        );
      const resolvedEffort =
        effectiveEffortForHarness ??
        draft.effortOverride ??
        effectiveSettings?.defaultTriple.effort ??
        'high';
      triple = {
        harness: draft.harnessOverride,
        modelId: resolvedModelId,
        effort: resolvedEffort,
      };
    }

    const parsedMax = parseMaxRunsInput(draft.maxRunsInput);
    const isCron = draft.scheduleMode === 'cron';
    const parsedRunAt = isCron ? null : parseLocalRunAtInput(draft.runAtInput);

    return {
      cronId: targetCronId ?? '',
      projectId: draft.projectId,
      scheduleExpr: isCron ? draft.scheduleExpr.trim() : null,
      runAtMs: parsedRunAt,
      missedPolicy: draft.missedPolicy,
      maxRuns: parsedMax.valid ? parsedMax.value : null,
      runCount: targetCronId ? (editingJob?.runCount ?? 0) : 0,
      enabled: draft.enabled,
      payload: {
        title: draft.title.trim(),
        prompt: draft.prompt.trim(),
        workMode: draft.workMode,
        triple,
        permissionLevel: draft.permissionOverride,
        teamTemplateId: draft.teamTemplateId,
        graceWindowMs:
          draft.missedPolicy === 'run_once'
            ? (draft.graceWindowMs ?? CRON_DEFAULT_RUN_ONCE_GRACE_MS)
            : null,
        recentRuns: [],
      },
      lastFiredAtMs: targetCronId ? (editingJob?.lastFiredAtMs ?? null) : null,
      nextFireAtMs: null,
    };
  }, [
    draft,
    targetCronId,
    editingJob,
    doctorReport,
    effectiveSettings,
    effectiveEffortForHarness,
  ]);

  const handleSubmit = useCallback(
    async (preferOfflineMailbox = false) => {
      if (!hostId || !validation.canSubmit) return;
      lastSubmitOfflineRef.current = preferOfflineMailbox;
      const seq = ++submitSeqRef.current;
      clearSubmitTimers();
      setSubmitError(null);
      setSubmitPhase('silent');

      inlineTimerRef.current = window.setTimeout(() => {
        if (submitSeqRef.current === seq) {
          setSubmitPhase('inline');
        }
      }, INLINE_PHASE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        if (submitSeqRef.current === seq) {
          setSubmitPhase('stalled');
        }
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const job = buildPayloadJob();
        const res = await bridge.sendCommand(
          hostId,
          {
            type: 'upsert_cron_job',
            job_json: JSON.stringify(job),
          },
          preferOfflineMailbox ? { preferOfflineMailbox: true } : undefined,
        );
        if (submitSeqRef.current !== seq) return;
        clearSubmitTimers();
        setSubmitPhase('idle');
        if (scopeKey) {
          writePersistedDraft(scopeKey, null);
        }
        onSaved({ ...draft }, res, targetCronId);
        onClose();
      } catch (err) {
        if (submitSeqRef.current !== seq) return;
        clearSubmitTimers();
        setSubmitPhase('idle');
        if (isStructuredAppError(err)) {
          setSubmitError(err);
        } else {
          setSubmitError({
            code: 'INTERNAL_ERROR',
            hostId: hostAlias,
            harness: null,
            summary: '保存本地定时任务失败，表单草稿已完整保留',
            recovery: { kind: 'retry_operation', label: '重试操作' },
          });
        }
      }
    },
    [
      hostId,
      hostAlias,
      validation.canSubmit,
      clearSubmitTimers,
      buildPayloadJob,
      bridge,
      scopeKey,
      draft,
      targetCronId,
      onSaved,
      onClose,
    ],
  );

  const handleCancelStalledSubmit = useCallback(() => {
    submitSeqRef.current += 1;
    clearSubmitTimers();
    setSubmitPhase('idle');
  }, [clearSubmitTimers]);

  const handleFocusInvalidField = useCallback(() => {
    if (validation.titleError) {
      titleInputRef.current?.focus();
    } else if (validation.promptError) {
      promptTextareaRef.current?.focus();
    } else if (draft.scheduleMode === 'cron' && validation.cronError) {
      exprInputRef.current?.focus();
    } else if (draft.scheduleMode === 'run_at' && validation.runAtError) {
      runAtInputRef.current?.focus();
    } else if (validation.maxRunsError) {
      maxRunsInputRef.current?.focus();
    } else if (draft.scheduleMode === 'cron') {
      exprInputRef.current?.focus();
    } else {
      runAtInputRef.current?.focus();
    }
    setSubmitError(null);
  }, [
    validation.titleError,
    validation.promptError,
    validation.cronError,
    validation.runAtError,
    validation.maxRunsError,
    draft.scheduleMode,
  ]);

  const handleRecoverSubmitError = useCallback(() => {
    const err = submitError;
    if (!err) return;
    if (err.recovery.kind === 'retry_operation') {
      void handleSubmit(lastSubmitOfflineRef.current);
      return;
    }
    if (err.code === 'CRON_JOB_NOT_FOUND' || err.recovery.kind === 'refresh_cron_jobs') {
      setSubmitError(null);
      if (onRefreshCronJobs) {
        void onRefreshCronJobs().catch((refreshErr: unknown) => {
          setSubmitError(
            isStructuredAppError(refreshErr)
              ? refreshErr
              : {
                  code: 'INTERNAL_ERROR',
                  hostId: hostAlias,
                  harness: null,
                  summary: '刷新定时任务列表失败，请稍后重试',
                  recovery: { kind: 'refresh_cron_jobs', label: '刷新定时列表' },
                },
          );
        });
      }
      return;
    }
    handleFocusInvalidField();
  }, [submitError, handleSubmit, onRefreshCronJobs, hostAlias, handleFocusInvalidField]);

  const handleCopyDraftSummary = useCallback(() => {
    const summary = [
      `标题: ${draft.title.trim() || '(未填写)'}`,
      draft.scheduleMode === 'cron'
        ? `Cron: ${draft.scheduleExpr.trim()}`
        : `一次性时间: ${draft.runAtInput.trim()}`,
      `策略: ${formatMissedPolicyLabel(draft.missedPolicy)}`,
      `指令: ${draft.prompt.trim()}`,
    ].join('\n');
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(summary).catch(() => {});
    }
    setCopiedSummary(true);
    if (copiedTimerRef.current !== null) {
      window.clearTimeout(copiedTimerRef.current);
    }
    copiedTimerRef.current = window.setTimeout(() => {
      setCopiedSummary(false);
    }, 5000);
  }, [draft]);

  const handleSaveAsNewCronJob = useCallback(() => {
    if (scopeKey) {
      writePersistedDraft(scopeKey, null);
    }
    const freshBaseline = buildCronEditorDraft(projects, initialProjectId, null);
    setBaselineDraft(freshBaseline);
    if (hostId) {
      const newScope = `${hostId}:new`;
      writePersistedDraft(newScope, draftsEqual(draft, freshBaseline) ? null : draft);
    }
    baselineRevisionRef.current = '';
    setTargetCronId(null);
    setRemoteConflict(null);
  }, [scopeKey, projects, initialProjectId, hostId, draft]);

  const isSubmitting = submitPhase !== 'idle';
  const showTitleError = draft.title.length > 0 ? validation.titleError : null;
  const showPromptError = draft.prompt.length > 0 ? validation.promptError : null;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={handleDiscardAndClose}
      title={targetCronId ? '编辑本地定时任务' : '新建本地定时任务'}
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="medium"
      isDirty={isDirty}
      requestDismissRef={requestDismissRef}
      dirtyConfirm={{
        message: '定时任务草稿尚未保存，确定放弃已填内容吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      data-testid="cron-job-editor-overlay"
    >
      <div className="cc-cron-editor-body">
        {remoteConflict ? (
          <div
            className="cc-cron-conflict-banner"
            role="status"
            data-testid="cron-remote-conflict-banner"
          >
            <div className="cc-cron-conflict-text">
              {remoteConflict === 'deleted'
                ? '该定时任务已被其他终端删除。你的当前编辑草稿已完整保留，可复制摘要或另存为新定时任务。'
                : '该定时任务刚被其他终端更新。为防覆盖你的输入，当前草稿已完整保留，可复制摘要或另存为新定时任务。'}
            </div>
            <div className="cc-cron-conflict-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={handleCopyDraftSummary}
                data-testid="cron-conflict-copy-btn"
              >
                {copiedSummary ? '已复制草稿摘要（5s）' : '复制草稿摘要'}
              </Button>
              <Button
                variant="primary"
                size="sm"
                onClick={handleSaveAsNewCronJob}
                data-testid="cron-conflict-save-as-new-btn"
              >
                另存为新定时任务
              </Button>
            </div>
          </div>
        ) : null}

        {submitError ? (
          <ErrorBanner
            stacked
            summary={submitError.summary}
            hostLabel={submitError.hostId ?? hostAlias}
            recoveryLabel={submitError.recovery.label || '重试操作'}
            onRecover={handleRecoverSubmitError}
            data-testid="cron-editor-error-banner"
          />
        ) : null}

        <div className="cc-cron-field-group">
          <span className="cc-cron-field-label">所属本地项目</span>
          <div className="cc-cron-pill-row" role="radiogroup" aria-label="所属本地项目">
            {projects.map((proj) => {
              const selected = draft.projectId === proj.projectId;
              return (
                <Button
                  key={proj.projectId}
                  variant={selected ? 'secondary' : 'ghost'}
                  size="sm"
                  role="radio"
                  aria-checked={selected}
                  data-selected={selected ? 'true' : 'false'}
                  className="cc-cron-pill-btn"
                  disabled={isSubmitting}
                  onClick={() => updateDraft({ projectId: proj.projectId })}
                  data-testid={`cron-editor-project-${proj.projectId}`}
                >
                  <span className="cc-cron-pill-truncate" translate="no">
                    <MiddleTruncate text={proj.name} />
                  </span>
                </Button>
              );
            })}
          </div>
        </div>

        <TextField
          label="定时任务标题"
          value={draft.title}
          onChange={(v) => updateDraft({ title: v })}
          placeholder="例如：每日 09:00 回归测试巡检"
          maxLength={CRON_MAX_TITLE_CHARS}
          error={showTitleError}
          disabled={isSubmitting}
          autoFocusDesktop
          inputRef={titleInputRef}
          data-testid="cron-title-input"
        />

        <TextField
          label="执行指令 Prompt"
          value={draft.prompt}
          onChange={(v) => updateDraft({ prompt: v })}
          placeholder="输入每次触发时交给执行器的明确工程指令…"
          multiline
          rows={4}
          maxLength={CRON_MAX_PROMPT_CHARS}
          error={showPromptError}
          disabled={isSubmitting}
          textareaRef={promptTextareaRef}
          data-testid="cron-prompt-input"
        />

        <div className="cc-cron-field-group">
          <span className="cc-cron-field-label">调度模式</span>
          <div className="cc-cron-pill-row" role="radiogroup" aria-label="调度模式">
            <Button
              variant={draft.scheduleMode === 'cron' ? 'secondary' : 'ghost'}
              size="sm"
              role="radio"
              aria-checked={draft.scheduleMode === 'cron'}
              data-selected={draft.scheduleMode === 'cron' ? 'true' : 'false'}
              disabled={isSubmitting}
              onClick={() =>
                updateDraft({
                  scheduleMode: 'cron',
                  missedPolicy:
                    draft.missedPolicy === 'run_once' ? 'queue' : draft.missedPolicy,
                })
              }
              data-testid="cron-mode-cron"
            >
              标准 5 段 Cron
            </Button>
            <Button
              variant={draft.scheduleMode === 'run_at' ? 'secondary' : 'ghost'}
              size="sm"
              role="radio"
              aria-checked={draft.scheduleMode === 'run_at'}
              data-selected={draft.scheduleMode === 'run_at' ? 'true' : 'false'}
              disabled={isSubmitting}
              onClick={() =>
                updateDraft({
                  scheduleMode: 'run_at',
                  missedPolicy: 'run_once',
                })
              }
              data-testid="cron-mode-run-at"
            >
              一次性定时 (run_at)
            </Button>
          </div>
        </div>

        <div className="cc-cron-schedule-split">
          <div className="cc-cron-schedule-left">
            {draft.scheduleMode === 'cron' ? (
              <>
                <div className="cc-cron-presets-row">
                  {CRON_QUICK_PRESETS.map((preset) => (
                    <Button
                      key={preset.id}
                      variant={draft.scheduleExpr.trim() === preset.expr ? 'secondary' : 'ghost'}
                      size="sm"
                      disabled={isSubmitting}
                      onClick={() => updateDraft({ scheduleExpr: preset.expr })}
                      data-testid={`cron-preset-${preset.id}`}
                    >
                      {preset.label}
                    </Button>
                  ))}
                </div>
                <TextField
                  label="5 段 Cron 表达式（分 时 日 月 周）"
                  value={draft.scheduleExpr}
                  onChange={(v) => updateDraft({ scheduleExpr: v })}
                  placeholder="0 9 * * 1-5"
                  monospace
                  spellCheck={false}
                  error={validation.cronError}
                  disabled={isSubmitting}
                  inputRef={exprInputRef}
                  data-testid="cron-expr-input"
                />
                {validation.cronError ? (
                  <div className="cc-cron-example-toggle">
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => setShowExamples((prev) => !prev)}
                      data-testid="cron-examples-toggle-btn"
                    >
                      {showExamples ? '收起常用示例' : '查看常用示例'}
                    </Button>
                  </div>
                ) : null}
                {showExamples ? (
                  <div className="cc-cron-examples-box" data-testid="cron-examples-box">
                    {CRON_SYNTAX_EXAMPLES.map((item) => (
                      <div key={item.expr} className="cc-cron-example-item">
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => {
                            updateDraft({ scheduleExpr: item.expr });
                            setShowExamples(false);
                          }}
                        >
                          <span className="cc-cron-mono-code" translate="no">
                            {item.expr}
                          </span>
                        </Button>
                        <span className="cc-cron-example-desc">{item.desc}</span>
                      </div>
                    ))}
                  </div>
                ) : null}
              </>
            ) : (
              <>
                <div className="cc-cron-presets-row">
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={isSubmitting}
                    onClick={() =>
                      updateDraft({
                        runAtInput: formatLocalRunAtInput(Date.now() + 60 * 60 * 1000),
                      })
                    }
                    data-testid="cron-run-at-preset-1h"
                  >
                    1 小时后
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={isSubmitting}
                    onClick={() => {
                      const t = new Date();
                      t.setDate(t.getDate() + 1);
                      t.setHours(9, 0, 0, 0);
                      updateDraft({ runAtInput: formatLocalRunAtInput(t.getTime()) });
                    }}
                    data-testid="cron-run-at-preset-tomorrow"
                  >
                    明日 09:00
                  </Button>
                </div>
                <TextField
                  label="一次性执行时间（YYYY-MM-DD HH:mm）"
                  value={draft.runAtInput}
                  onChange={(v) => updateDraft({ runAtInput: v })}
                  placeholder="2026-05-02 09:00"
                  monospace
                  spellCheck={false}
                  error={validation.runAtError}
                  disabled={isSubmitting}
                  inputRef={runAtInputRef}
                  data-testid="cron-run-at-input"
                />
              </>
            )}
          </div>

          <div className="cc-cron-preview-card" data-testid="cron-preview-card">
            <div className="cc-cron-preview-head">
              <span className="cc-cron-preview-title">
                {draft.scheduleMode === 'cron' ? '未来 3 次触发预览' : '一次性执行预览'}
              </span>
              {previewState.offlineFallback ? (
                <Badge tone="warning" data-testid="cron-preview-offline-badge">
                  离线本地预检
                </Badge>
              ) : null}
            </div>
            {draft.scheduleMode === 'cron' ? (
              previewState.phase === 'inline' && previewState.expr === trimmedLiveExpr ? (
                <div className="cc-cron-preview-status" role="status">
                  正在校验 Cron 表达式并计算未来触发时间…
                </div>
              ) : matchingPreviewResult?.valid && matchingPreviewResult.nextFireTimesMs.length > 0 ? (
                <ol className="cc-cron-preview-list" data-testid="cron-preview-times">
                  {matchingPreviewResult.nextFireTimesMs.map((ts, idx) => (
                    <li key={`${ts}-${idx}`} className="cc-cron-preview-item cc-tabular">
                      <span className="cc-cron-preview-idx">#{idx + 1}</span>
                      <span>{formatCronFullTimestamp(ts)}</span>
                    </li>
                  ))}
                </ol>
              ) : (
                <div className="cc-cron-preview-invalid">
                  {validation.cronError ?? '输入 5 段 Cron 表达式后自动计算未来触发时间'}
                </div>
              )
            ) : validation.parsedRunAtMs !== null && !validation.runAtError ? (
              <div className="cc-cron-preview-item cc-tabular" data-testid="cron-preview-run-at">
                <span>目标时刻：{formatCronFullTimestamp(validation.parsedRunAtMs)}</span>
              </div>
            ) : (
              <div className="cc-cron-preview-invalid">
                {validation.runAtError ?? '请输入晚于当前时间的 YYYY-MM-DD HH:mm'}
              </div>
            )}
          </div>
        </div>

        <div className="cc-cron-field-group">
          <span className="cc-cron-field-label">工作区隔离模式（默认推荐隔离 Worktree）</span>
          <div className="cc-cron-pill-row" role="radiogroup" aria-label="工作区模式">
            <Button
              variant={draft.workMode === 'worktree' ? 'secondary' : 'ghost'}
              size="sm"
              role="radio"
              aria-checked={draft.workMode === 'worktree'}
              data-selected={draft.workMode === 'worktree' ? 'true' : 'false'}
              disabled={isSubmitting}
              onClick={() => updateDraft({ workMode: 'worktree' })}
              data-testid="cron-workmode-worktree"
            >
              隔离 Worktree（推荐）
            </Button>
            <Button
              variant={draft.workMode === 'main_dir' ? 'secondary' : 'ghost'}
              size="sm"
              role="radio"
              aria-checked={draft.workMode === 'main_dir'}
              data-selected={draft.workMode === 'main_dir' ? 'true' : 'false'}
              disabled={isSubmitting}
              onClick={() => updateDraft({ workMode: 'main_dir' })}
              data-testid="cron-workmode-main-dir"
            >
              主目录 (main_dir)
            </Button>
          </div>
          {validation.activeMainDirTask ? (
            <div className="cc-cron-inline-warn" role="status">
              当前主目录已有活跃写任务，建议改用隔离 Worktree 以免触发并发写互斥阻断。
            </div>
          ) : null}
        </div>

        <div className="cc-cron-field-group">
          <span className="cc-cron-field-label">关机 / 休眠错过窗口补偿策略（防雪崩）</span>
          <div className="cc-cron-pill-row" role="radiogroup" aria-label="错过补偿策略">
            {(['queue', 'skip', 'run_once'] as const).map((policy) => {
              const selected = draft.missedPolicy === policy;
              return (
                <Button
                  key={policy}
                  variant={selected ? 'secondary' : 'ghost'}
                  size="sm"
                  role="radio"
                  aria-checked={selected}
                  data-selected={selected ? 'true' : 'false'}
                  disabled={isSubmitting}
                  onClick={() => updateDraft({ missedPolicy: policy })}
                  data-testid={`cron-policy-${policy}`}
                >
                  {formatMissedPolicyLabel(policy)}
                </Button>
              );
            })}
          </div>
        </div>

        <TextField
          label="最大执行次数 max_runs（可选，留空不限次数）"
          value={draft.maxRunsInput}
          onChange={(v) => updateDraft({ maxRunsInput: v })}
          placeholder="留空不限，或输入 >= 1 的正整数（如 30）"
          monospace
          inputMode="numeric"
          spellCheck={false}
          error={validation.maxRunsError}
          disabled={isSubmitting}
          inputRef={maxRunsInputRef}
          data-testid="cron-max-runs-input"
        />

        <div className="cc-cron-advanced-wrap">
          <Button
            variant="ghost"
            size="sm"
            aria-expanded={showAdvanced}
            onClick={() => setShowAdvanced((prev) => !prev)}
            data-testid="cron-advanced-toggle-btn"
          >
            {showAdvanced ? '收起高级执行覆盖（执行器 / 团队模板 / 权限档位）' : '展开高级执行覆盖（可选）'}
          </Button>

          {showAdvanced ? (
            <div className="cc-cron-advanced-panel" data-testid="cron-advanced-panel">
              <div className="cc-cron-field-group">
                <span className="cc-cron-field-label">执行器覆盖</span>
                <div className="cc-cron-pill-row" role="radiogroup" aria-label="执行器覆盖">
                  <Button
                    variant={draft.harnessOverride === null ? 'secondary' : 'ghost'}
                    size="sm"
                    role="radio"
                    aria-checked={draft.harnessOverride === null}
                    data-selected={draft.harnessOverride === null ? 'true' : 'false'}
                    disabled={isSubmitting}
                    onClick={() =>
                      updateDraft({
                        harnessOverride: null,
                        modelIdOverride: null,
                        effortOverride: null,
                      })
                    }
                  >
                    继承宿主机默认
                  </Button>
                  {ALL_PRODUCTION_HARNESSES.map((harness) => {
                    const selected = draft.harnessOverride === harness;
                    return (
                      <Button
                        key={harness}
                        variant={selected ? 'secondary' : 'ghost'}
                        size="sm"
                        role="radio"
                        aria-checked={selected}
                        data-selected={selected ? 'true' : 'false'}
                        disabled={isSubmitting}
                        onClick={() => {
                          const nextModel = resolveSupportedHarnessModel(
                            doctorReport,
                            harness,
                            draft.harnessOverride === harness
                              ? draft.modelIdOverride
                              : effectiveSettings?.defaultTriple.modelId,
                          );
                          const nextEfforts = resolveSupportedEffortsForModel(
                            resolveHarnessModels(doctorReport, harness),
                            nextModel,
                          );
                          const nextEffort = clampEffortToSupported(
                            draft.effortOverride ??
                              effectiveSettings?.defaultTriple.effort ??
                              'high',
                            nextEfforts,
                          );
                          updateDraft({
                            harnessOverride: harness,
                            modelIdOverride: nextModel,
                            effortOverride: nextEffort,
                          });
                        }}
                      >
                        {getHarnessDisplayName(harness)}
                      </Button>
                    );
                  })}
                </div>
              </div>

              {draft.harnessOverride && harnessModelOptions.length > 0 ? (
                <div className="cc-cron-field-group">
                  <span className="cc-cron-field-label">模型覆盖</span>
                  <div className="cc-cron-pill-row" role="radiogroup" aria-label="模型覆盖">
                    {harnessModelOptions.map((model) => {
                      const selected = effectiveModelIdForHarness === model.canonicalId;
                      return (
                        <Button
                          key={model.canonicalId}
                          variant={selected ? 'secondary' : 'ghost'}
                          size="sm"
                          role="radio"
                          aria-checked={selected}
                          data-selected={selected ? 'true' : 'false'}
                          disabled={isSubmitting}
                          onClick={() => {
                            const nextEfforts = resolveSupportedEffortsForModel(
                              harnessModelOptions,
                              model.canonicalId,
                            );
                            updateDraft({
                              modelIdOverride: model.canonicalId,
                              effortOverride: clampEffortToSupported(
                                effectiveEffortForHarness ?? 'high',
                                nextEfforts,
                              ),
                            });
                          }}
                        >
                          <span translate="no">{model.canonicalId}</span>
                        </Button>
                      );
                    })}
                  </div>
                </div>
              ) : null}

              {draft.harnessOverride && supportedEffortsForModel.length > 0 ? (
                <div className="cc-cron-field-group">
                  <span className="cc-cron-field-label">思考强度覆盖</span>
                  <div className="cc-cron-pill-row" role="radiogroup" aria-label="思考强度覆盖">
                    {EFFORT_OPTIONS.filter((opt) =>
                      supportedEffortsForModel.includes(opt.value),
                    ).map((opt) => {
                      const selected = effectiveEffortForHarness === opt.value;
                      return (
                        <Button
                          key={opt.value}
                          variant={selected ? 'secondary' : 'ghost'}
                          size="sm"
                          role="radio"
                          aria-checked={selected}
                          data-selected={selected ? 'true' : 'false'}
                          disabled={isSubmitting}
                          onClick={() => updateDraft({ effortOverride: opt.value })}
                        >
                          {opt.label}
                        </Button>
                      );
                    })}
                  </div>
                </div>
              ) : null}

              <div className="cc-cron-field-group">
                <span className="cc-cron-field-label">权限档位覆盖</span>
                <div className="cc-cron-pill-row" role="radiogroup" aria-label="权限档位覆盖">
                  <Button
                    variant={draft.permissionOverride === null ? 'secondary' : 'ghost'}
                    size="sm"
                    role="radio"
                    aria-checked={draft.permissionOverride === null}
                    data-selected={draft.permissionOverride === null ? 'true' : 'false'}
                    disabled={isSubmitting}
                    onClick={() => updateDraft({ permissionOverride: null })}
                  >
                    继承宿主机默认
                  </Button>
                  {(['read_only', 'supervised', 'full_auto'] as const).map((perm) => {
                    const selected = draft.permissionOverride === perm;
                    return (
                      <Button
                        key={perm}
                        variant={selected ? 'secondary' : 'ghost'}
                        size="sm"
                        role="radio"
                        aria-checked={selected}
                        data-selected={selected ? 'true' : 'false'}
                        disabled={isSubmitting}
                        onClick={() => updateDraft({ permissionOverride: perm })}
                      >
                        {getPermissionLevelLabel(perm)}
                      </Button>
                    );
                  })}
                </div>
              </div>

              {teamTemplates.length > 0 ? (
                <div className="cc-cron-field-group">
                  <span className="cc-cron-field-label">可选 5 角色团队模板</span>
                  <div className="cc-cron-pill-row" role="radiogroup" aria-label="可选 5 角色团队模板">
                    <Button
                      variant={draft.teamTemplateId === null ? 'secondary' : 'ghost'}
                      size="sm"
                      role="radio"
                      aria-checked={draft.teamTemplateId === null}
                      data-selected={draft.teamTemplateId === null ? 'true' : 'false'}
                      disabled={isSubmitting}
                      onClick={() => updateDraft({ teamTemplateId: null })}
                    >
                      标准 1v1
                    </Button>
                    {teamTemplates.map((tpl) => {
                      const selected = draft.teamTemplateId === tpl.templateId;
                      return (
                        <Button
                          key={tpl.templateId}
                          variant={selected ? 'secondary' : 'ghost'}
                          size="sm"
                          role="radio"
                          aria-checked={selected}
                          data-selected={selected ? 'true' : 'false'}
                          disabled={isSubmitting}
                          onClick={() => updateDraft({ teamTemplateId: tpl.templateId })}
                        >
                          <span className="cc-cron-pill-truncate" translate="no">
                            <MiddleTruncate text={tpl.name} />
                          </span>
                        </Button>
                      );
                    })}
                  </div>
                </div>
              ) : null}
            </div>
          ) : null}
        </div>

        {submitPhase === 'inline' ? (
          <div className="cc-cron-phase-banner" role="status" data-testid="cron-editor-inline-phase">
            正在保存宿主机本地定时任务…
          </div>
        ) : null}

        {submitPhase === 'stalled' ? (
          <div
            className="cc-cron-escape-banner"
            role="status"
            data-testid="cron-editor-stalled-escape"
          >
            <span>等待宿主机确认保存超时，草稿已完整保留：</span>
            <div className="cc-cron-escape-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  void handleSubmit(true);
                }}
                data-testid="cron-editor-escape-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelStalledSubmit}
                data-testid="cron-editor-escape-cancel-btn"
              >
                取消并恢复草稿
              </Button>
            </div>
          </div>
        ) : null}

        <div className="cc-cron-editor-footer">
          <Button
            variant="ghost"
            size="md"
            disabled={isSubmitting}
            onClick={() => {
              if (requestDismissRef.current) {
                requestDismissRef.current();
              } else {
                handleDiscardAndClose();
              }
            }}
            data-testid="cron-editor-cancel-btn"
          >
            取消
          </Button>
          <Button
            variant="primary"
            size="md"
            className="cc-cron-save-primary-btn"
            loading={isSubmitting}
            loadingDelayMs={150}
            loadingLabel="保存中…"
            disabledReason={validation.disabledReason}
            onClick={() => {
              void handleSubmit(false);
            }}
            data-testid="cron-save-btn"
          >
            保存定时任务
          </Button>
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
