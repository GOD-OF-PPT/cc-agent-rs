import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  EffortLevel,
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
  ComposerInput,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  useScopedDraft,
  type ComposerSubmissionPhase,
} from '../../design-system';
import type { CreateTaskSubmitPayload } from './CreateTaskOverlay';
import {
  ALL_PRODUCTION_HARNESSES,
  EFFORT_OPTIONS,
  LAB_MOCK_ENABLED,
  MOCK_DEV_MODEL_ID,
  PERMISSION_LEVEL_OPTIONS,
  clampEffortToSupported,
  deriveTaskTitleFromPrompt,
  findActiveMainDirWriteTask,
  getHarnessBadgeTone,
  getHarnessDisplayName,
  getHarnessPickerLabel,
  getHarnessUnreadyCopy,
  getPermissionLevelLabel,
  getWorkModeLabel,
  parseHarnessDoctorReadiness,
  resolveHarnessChannels,
  resolveHarnessModels,
  resolveSupportedEffortsForModel,
  resolveSupportedHarnessModel,
  type SupportedTaskHarness,
} from './taskValidation';
import './Tasks.css';

const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export interface ProjectQuickStartComposerProps {
  host: HostSummary;
  snapshot: HostConnectionSnapshot | null;
  project: ProjectSummary;
  effectiveSettings: EffectiveSettings | null;
  doctorReport?: HostDoctorReport | null;
  existingTasks: readonly TaskDetail[];
  isMobile?: boolean;
  onQuickCreateTask: (
    payload: CreateTaskSubmitPayload,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
  onOpenAdvancedCreate: () => void;
  onOpenHostDoctor?: () => void;
  onOpenOfflineQueue: () => void;
}

/**
 * Zero-Modal Quick-Start Composer rendered on empty project workspaces (`HF-03`):
 * lets users pick WorkMode, Executor/Model/Effort, and Permission inline, type their
 * first coding prompt, and press `Enter` to auto-derive the task title, create the task,
 * and dispatch Turn 1 immediately.
 */
export function ProjectQuickStartComposer({
  host,
  snapshot,
  project,
  effectiveSettings,
  doctorReport = null,
  existingTasks,
  isMobile = false,
  onQuickCreateTask,
  onOpenAdvancedCreate,
  onOpenHostDoctor,
  onOpenOfflineQueue,
}: ProjectQuickStartComposerProps) {
  const scopeKey = `quickstart:${host.hostId}:${project.projectId}`;
  const [prompt, setPrompt] = useScopedDraft(scopeKey);

  const defaultHarness: SupportedTaskHarness = useMemo(() => {
    const h = effectiveSettings?.defaultTriple.harness;
    return h && ALL_PRODUCTION_HARNESSES.includes(h) ? h : 'claude';
  }, [effectiveSettings?.defaultTriple.harness]);

  const [workMode, setWorkMode] = useState<WorkMode>('worktree');
  const [executorMode, setExecutorMode] = useState<SupportedTaskHarness | 'mock'>(defaultHarness);
  const [modelId, setModelId] = useState<string>(() =>
    resolveSupportedHarnessModel(
      doctorReport,
      defaultHarness,
      effectiveSettings?.defaultTriple.modelId,
    ),
  );
  const [effort, setEffort] = useState<EffortLevel>(() => {
    const catalog = resolveHarnessModels(doctorReport, defaultHarness);
    const resolvedModel = resolveSupportedHarnessModel(
      doctorReport,
      defaultHarness,
      effectiveSettings?.defaultTriple.modelId,
    );
    return clampEffortToSupported(
      effectiveSettings?.defaultTriple.effort ?? 'high',
      resolveSupportedEffortsForModel(catalog, resolvedModel),
    );
  });
  const [permissionOverride, setPermissionOverride] = useState<PermissionLevel | null>(null);
  const [executorPopoverOpen, setExecutorPopoverOpen] = useState(false);
  const [permissionPopoverOpen, setPermissionPopoverOpen] = useState(false);
  const [submissionPhase, setSubmissionPhase] = useState<ComposerSubmissionPhase>('idle');
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [offlineQueuedNotice, setOfflineQueuedNotice] = useState(false);

  const executorAnchorRef = useRef<HTMLDivElement | null>(null);
  const permissionAnchorRef = useRef<HTMLDivElement | null>(null);
  const submitSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);
  const lastScopeKeyRef = useRef(scopeKey);
  const userCustomizedRef = useRef(false);

  const clearTimers = useCallback(() => {
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      submitSeqRef.current += 1;
      clearTimers();
    };
  }, [clearTimers]);

  // Reset transient selections & pending submission states cleanly on host/project switch
  useEffect(() => {
    if (lastScopeKeyRef.current === scopeKey) return;
    lastScopeKeyRef.current = scopeKey;
    userCustomizedRef.current = false;
    submitSeqRef.current += 1;
    clearTimers();
    setSubmissionPhase('idle');
    setSubmitError(null);
    setOfflineQueuedNotice(false);
    setExecutorPopoverOpen(false);
    setPermissionPopoverOpen(false);
    setWorkMode('worktree');
    setPermissionOverride(null);
    setExecutorMode(defaultHarness);
    const nextModel = resolveSupportedHarnessModel(
      doctorReport,
      defaultHarness,
      effectiveSettings?.defaultTriple.modelId,
    );
    setModelId(nextModel);
    const catalog = resolveHarnessModels(doctorReport, defaultHarness);
    setEffort(
      clampEffortToSupported(
        effectiveSettings?.defaultTriple.effort ?? 'high',
        resolveSupportedEffortsForModel(catalog, nextModel),
      ),
    );
  }, [
    scopeKey,
    clearTimers,
    defaultHarness,
    doctorReport,
    effectiveSettings?.defaultTriple.modelId,
    effectiveSettings?.defaultTriple.effort,
  ]);

  // Sync inherited Host/Project defaults on late async settings/doctor hydration until user customizes (`HF-03`)
  useEffect(() => {
    if (userCustomizedRef.current) return;
    setExecutorMode(defaultHarness);
    const nextModel = resolveSupportedHarnessModel(
      doctorReport,
      defaultHarness,
      effectiveSettings?.defaultTriple.modelId,
    );
    setModelId(nextModel);
    const catalog = resolveHarnessModels(doctorReport, defaultHarness);
    setEffort(
      clampEffortToSupported(
        effectiveSettings?.defaultTriple.effort ?? 'high',
        resolveSupportedEffortsForModel(catalog, nextModel),
      ),
    );
  }, [
    defaultHarness,
    doctorReport,
    effectiveSettings?.defaultTriple.modelId,
    effectiveSettings?.defaultTriple.effort,
  ]);

  const activeHarness: SupportedTaskHarness = executorMode === 'mock' ? 'claude' : executorMode;
  const activeModels = useMemo(
    () => resolveHarnessModels(doctorReport, activeHarness),
    [doctorReport, activeHarness],
  );
  const activeChannels = useMemo(
    () => resolveHarnessChannels(doctorReport, activeHarness),
    [doctorReport, activeHarness],
  );
  const supportedEfforts = useMemo(
    () => resolveSupportedEffortsForModel(activeModels, modelId),
    [activeModels, modelId],
  );
  const visibleEfforts = useMemo(
    () => EFFORT_OPTIONS.filter((opt) => supportedEfforts.includes(opt.value)),
    [supportedEfforts],
  );
  const activeReadiness = useMemo(
    () => parseHarnessDoctorReadiness(doctorReport, activeHarness),
    [doctorReport, activeHarness],
  );
  const harnessBlocked = executorMode !== 'mock' && !activeReadiness.ready;
  const harnessBlockedCopy = harnessBlocked ? getHarnessUnreadyCopy(activeHarness) : undefined;

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';
  const hostDefaultPerm: PermissionLevel = effectiveSettings?.permissionLevel ?? 'supervised';
  const effectivePerm: PermissionLevel = permissionOverride ?? hostDefaultPerm;

  const activeMainDirTask = useMemo(
    () => findActiveMainDirWriteTask(existingTasks, project.projectId),
    [existingTasks, project.projectId],
  );
  const mainDirBlocked = Boolean(
    workMode === 'main_dir' && effectivePerm !== 'read_only' && activeMainDirTask,
  );

  const handleSelectHarness = useCallback(
    (next: SupportedTaskHarness | 'mock') => {
      userCustomizedRef.current = true;
      setExecutorMode(next);
      setSubmitError(null);
      if (next === 'mock') return;
      const catalog = resolveHarnessModels(doctorReport, next);
      const resolvedModel = resolveSupportedHarnessModel(doctorReport, next, modelId);
      setModelId(resolvedModel);
      setEffort((prev) =>
        clampEffortToSupported(prev, resolveSupportedEffortsForModel(catalog, resolvedModel)),
      );
    },
    [doctorReport, modelId],
  );

  const handleSelectModel = useCallback(
    (nextModelId: string) => {
      userCustomizedRef.current = true;
      setModelId(nextModelId);
      setEffort((prev) =>
        clampEffortToSupported(prev, resolveSupportedEffortsForModel(activeModels, nextModelId)),
      );
    },
    [activeModels],
  );

  const dispatchQuickStart = useCallback(
    async (
      rawText: string,
      options?: { modeOverride?: WorkMode; preferOfflineMailbox?: boolean },
    ) => {
      const trimmedPrompt = rawText.trim();
      if (!trimmedPrompt) return;
      const effectiveMode = options?.modeOverride ?? workMode;
      if (options?.modeOverride && options.modeOverride !== workMode) {
        setWorkMode(options.modeOverride);
      }

      const derivedTitle = deriveTaskTitleFromPrompt(trimmedPrompt);
      const resolvedHarness: SupportedTaskHarness =
        executorMode === 'mock' ? 'claude' : executorMode;
      const resolvedModelId =
        LAB_MOCK_ENABLED && executorMode === 'mock'
          ? MOCK_DEV_MODEL_ID
          : resolveSupportedHarnessModel(doctorReport, resolvedHarness, modelId);
      const clampedEffort = clampEffortToSupported(
        effort,
        resolveSupportedEffortsForModel(
          resolveHarnessModels(doctorReport, resolvedHarness),
          resolvedModelId,
        ),
      );
      const resolvedChannelId =
        executorMode === 'mock'
          ? null
          : activeChannels.find((c) => c.isDefault)?.channelId ??
            activeChannels[0]?.channelId ??
            'default';

      const seq = ++submitSeqRef.current;
      clearTimers();
      setSubmitError(null);
      setOfflineQueuedNotice(false);
      setSubmissionPhase('silent_lock');

      inlineTimerRef.current = window.setTimeout(() => {
        inlineTimerRef.current = null;
        if (submitSeqRef.current === seq) {
          setSubmissionPhase('phase_progress');
        }
      }, INLINE_PHASE_DELAY_MS);

      stalledTimerRef.current = window.setTimeout(() => {
        stalledTimerRef.current = null;
        if (submitSeqRef.current === seq) {
          setSubmissionPhase('stalled_escape');
        }
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const res = await onQuickCreateTask(
          {
            projectId: project.projectId,
            title: derivedTitle,
            workMode: effectiveMode,
            baseBranch: project.defaultBranch || 'main',
            triple: {
              harness: resolvedHarness,
              modelId: resolvedModelId,
              effort: clampedEffort,
            },
            channelId: resolvedChannelId,
            permissionLevel: permissionOverride,
            teamTemplateId: null,
            initialPrompt: trimmedPrompt,
          },
          { preferOfflineMailbox: options?.preferOfflineMailbox ?? isOffline },
        );
        if (submitSeqRef.current !== seq) return;
        clearTimers();
        setSubmissionPhase('idle');
        if (res.queuedOffline) {
          // Offline: keep prompt draft intact so zero characters are lost before task lands
          setOfflineQueuedNotice(true);
        } else {
          setPrompt('');
        }
      } catch (err) {
        if (submitSeqRef.current !== seq) return;
        clearTimers();
        setSubmissionPhase('idle');
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'GIT_WORKTREE_CREATE_FAILED',
                hostId: host.alias,
                harness: resolvedHarness,
                summary: '快速创建任务失败，你的指令草稿已完整保留，请重试或使用高级配置',
                recovery: { kind: 'change_base_branch', label: '打开高级配置' },
              },
        );
      }
    },
    [
      workMode,
      executorMode,
      doctorReport,
      modelId,
      effort,
      activeChannels,
      clearTimers,
      onQuickCreateTask,
      project.projectId,
      project.defaultBranch,
      permissionOverride,
      isOffline,
      setPrompt,
      host.alias,
    ],
  );

  const handleCancelStalled = useCallback(() => {
    submitSeqRef.current += 1;
    clearTimers();
    setSubmissionPhase('idle');
  }, [clearTimers]);

  const handleRecoverError = useCallback(() => {
    if (!submitError) return;
    if (submitError.code === 'WORKSPACE_MAIN_DIR_BUSY') {
      void dispatchQuickStart(prompt, { modeOverride: 'worktree', preferOfflineMailbox: false });
      return;
    }
    if (submitError.code === 'MAILBOX_QUOTA_EXCEEDED') {
      onOpenOfflineQueue();
      return;
    }
    onOpenAdvancedCreate();
  }, [submitError, dispatchQuickStart, prompt, onOpenOfflineQueue, onOpenAdvancedCreate]);

  const submitDisabledReason = harnessBlockedCopy
    ? harnessBlockedCopy
    : mainDirBlocked && activeMainDirTask
      ? `主目录正被「${activeMainDirTask.title}」占用，请切换隔离 Worktree`
      : undefined;

  const phaseText =
    submissionPhase === 'phase_progress'
      ? workMode === 'worktree'
        ? '正在创建隔离 Worktree 并发送首条指令…'
        : '正在准备主目录并发送首条指令…'
      : submissionPhase === 'stalled_escape'
        ? '响应较慢（已等待 5s），可转入离线信箱或取消并保留指令草稿'
        : undefined;

  const effortLabel = EFFORT_OPTIONS.find((e) => e.value === effort)?.label ?? effort;

  return (
    <section
      className="cc-quickstart-shell"
      aria-label={`在 ${project.name} 快速发起新任务`}
      data-testid="project-quick-start-shell"
    >
      {harnessBlocked && harnessBlockedCopy ? (
        <div className="cc-task-mutex-guard" role="status" data-testid="quickstart-harness-guard">
          <span>{harnessBlockedCopy}</span>
          {onOpenHostDoctor ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={onOpenHostDoctor}
              data-testid="quickstart-open-doctor-btn"
            >
              打开环境体检
            </Button>
          ) : null}
        </div>
      ) : null}

      {offlineQueuedNotice ? (
        <div
          className="cc-quickstart-notice"
          role="status"
          data-testid="quickstart-offline-notice"
        >
          <Badge tone="warning" dot>
            离线已入队
          </Badge>
          <span>宿主机当前离线，新建任务已加密入队；你的首条指令草稿已保留在输入框中。</span>
        </div>
      ) : null}

      {submitError ? (
        <ErrorBanner
          summary={submitError.summary}
          hostLabel={submitError.hostId ?? host.alias}
          recoveryLabel={
            submitError.code === 'WORKSPACE_MAIN_DIR_BUSY'
              ? '改用隔离 Worktree 重试'
              : submitError.code === 'MAILBOX_QUOTA_EXCEEDED'
                ? '管理离线队列'
                : '打开高级配置'
          }
          onRecover={handleRecoverError}
          data-testid="quickstart-error-banner"
        />
      ) : null}

      <div className="cc-quickstart-bar" data-testid="quickstart-controls-bar">
        <div className="cc-quickstart-bar-left">
          <Button
            variant="secondary"
            size="sm"
            className="cc-quickstart-pill"
            onClick={() => setWorkMode((prev) => (prev === 'worktree' ? 'main_dir' : 'worktree'))}
            data-testid="quickstart-workmode-toggle"
          >
            <Badge tone={workMode === 'worktree' ? 'success' : 'warning'}>
              {getWorkModeLabel(workMode)}
            </Badge>
            <span className="cc-quickstart-pill-sub">
              {workMode === 'worktree' ? '独立分支' : '直接修改'}
            </span>
          </Button>

          <div className="cc-quickstart-anchor" ref={executorAnchorRef}>
            <Button
              variant="secondary"
              size="sm"
              className="cc-quickstart-pill"
              aria-expanded={executorPopoverOpen}
              aria-haspopup="dialog"
              onClick={() => {
                setPermissionPopoverOpen(false);
                setExecutorPopoverOpen((prev) => !prev);
              }}
              data-testid="quickstart-executor-trigger"
            >
              <Badge tone={harnessBlocked ? 'warning' : getHarnessBadgeTone(activeHarness)} dot>
                <span translate="no">
                  {executorMode === 'mock'
                    ? 'Mock'
                    : `${getHarnessDisplayName(activeHarness)} · ${modelId} · ${effortLabel}`}
                </span>
              </Badge>
              <span aria-hidden="true">▾</span>
            </Button>
          </div>

          <div className="cc-quickstart-anchor" ref={permissionAnchorRef}>
            <Button
              variant="secondary"
              size="sm"
              className="cc-quickstart-pill"
              aria-expanded={permissionPopoverOpen}
              aria-haspopup="listbox"
              onClick={() => {
                setExecutorPopoverOpen(false);
                setPermissionPopoverOpen((prev) => !prev);
              }}
              data-testid="quickstart-permission-trigger"
            >
              <span>{`权限：${getPermissionLevelLabel(effectivePerm)}`}</span>
              <span aria-hidden="true">▾</span>
            </Button>
          </div>
        </div>

        <Button
          variant="ghost"
          size="sm"
          onClick={onOpenAdvancedCreate}
          data-testid="quickstart-advanced-btn"
        >
          高级配置…
        </Button>
      </div>

      <ComposerInput
        value={prompt}
        onChange={setPrompt}
        onSubmit={(text) => {
          void dispatchQuickStart(text);
        }}
        mode="idle"
        idleSubmitLabel={isOffline ? '离线创建并排队' : '创建并发送'}
        submissionPhase={submissionPhase}
        phaseText={phaseText}
        onQueueOffline={() => {
          void dispatchQuickStart(prompt, { preferOfflineMailbox: true });
        }}
        onCancelRestore={handleCancelStalled}
        emptyDisabledReason="输入你的首个编码目标，按 Enter 将自动新建隔离任务并立即开始"
        submitDisabledReason={submitDisabledReason}
        draftScopeKey={scopeKey}
        placeholder={`直接输入「${project.name}」的首条指令，按 Enter 自动新建任务并开始执行…`}
        metaSlot={
          <span className="cc-quickstart-meta-hint">
            {prompt.trim().length > 0 ? (
              `自动标题：「${deriveTaskTitleFromPrompt(prompt)}」`
            ) : (
              <>
                <span>基线分支：</span>
                <span className="cc-quickstart-branch-trunc" translate="no">
                  <MiddleTruncate text={project.defaultBranch || 'main'} />
                </span>
                <span> · Enter 创建并发送 · Shift+Enter 换行</span>
              </>
            )}
          </span>
        }
        data-testid="project-quick-start-composer"
      />

      <ResponsiveOverlay
        open={executorPopoverOpen}
        onClose={() => setExecutorPopoverOpen(false)}
        title="选择执行器、模型与思考深度"
        altitude="overlay"
        desktopVariant="popover"
        anchorRef={executorAnchorRef}
        data-testid={isMobile ? 'quickstart-executor-sheet' : 'quickstart-executor-popover'}
      >
        <div className="cc-quickstart-popover-stack">
          <div className="cc-task-section">
            <span className="cc-task-section-label">执行器</span>
            <div className="cc-task-pill-group" role="radiogroup" aria-label="快速启动执行器">
              {ALL_PRODUCTION_HARNESSES.map((h) => {
                const ready = parseHarnessDoctorReadiness(doctorReport, h).ready;
                const selected = executorMode === h;
                return (
                  <Button
                    key={h}
                    variant="secondary"
                    size="sm"
                    role="radio"
                    aria-checked={selected}
                    className={selected ? 'cc-task-pill--active' : undefined}
                    onClick={() => handleSelectHarness(h)}
                    data-testid={`quickstart-harness-${h}`}
                  >
                    <Badge tone={ready ? getHarnessBadgeTone(h) : 'warning'} dot>
                      <span translate="no">{getHarnessPickerLabel(h)}</span>
                    </Badge>
                  </Button>
                );
              })}
              {LAB_MOCK_ENABLED ? (
                <Button
                  variant="secondary"
                  size="sm"
                  role="radio"
                  aria-checked={executorMode === 'mock'}
                  className={executorMode === 'mock' ? 'cc-task-pill--active' : undefined}
                  onClick={() => handleSelectHarness('mock')}
                  data-testid="quickstart-harness-mock"
                >
                  <span translate="no">Mock</span>
                </Button>
              ) : null}
            </div>
          </div>

          {executorMode !== 'mock' ? (
            <div className="cc-task-section">
              <span className="cc-task-section-label">模型</span>
              <div className="cc-task-pill-group" role="radiogroup" aria-label="快速启动模型">
                {activeModels.map((m) => (
                  <Button
                    key={m.canonicalId}
                    variant="secondary"
                    size="sm"
                    role="radio"
                    aria-checked={modelId === m.canonicalId}
                    className={modelId === m.canonicalId ? 'cc-task-pill--active' : undefined}
                    onClick={() => handleSelectModel(m.canonicalId)}
                    data-testid={`quickstart-model-${m.canonicalId}`}
                  >
                    <span translate="no">{m.canonicalId}</span>
                  </Button>
                ))}
              </div>
            </div>
          ) : null}

          <div className="cc-task-section">
            <span className="cc-task-section-label">思考深度</span>
            <div className="cc-task-pill-group" role="radiogroup" aria-label="快速启动思考深度">
              {visibleEfforts.map((opt) => (
                <Button
                  key={opt.value}
                  variant="secondary"
                  size="sm"
                  role="radio"
                  aria-checked={effort === opt.value}
                  className={effort === opt.value ? 'cc-task-pill--active' : undefined}
                  onClick={() => {
                    userCustomizedRef.current = true;
                    setEffort(opt.value);
                  }}
                  data-testid={`quickstart-effort-${opt.value}`}
                >
                  {opt.label}
                </Button>
              ))}
            </div>
          </div>
        </div>
      </ResponsiveOverlay>

      <ResponsiveOverlay
        open={permissionPopoverOpen}
        onClose={() => setPermissionPopoverOpen(false)}
        title="选择本任务权限模式"
        altitude="overlay"
        desktopVariant="popover"
        anchorRef={permissionAnchorRef}
        data-testid={isMobile ? 'quickstart-perm-sheet' : 'quickstart-perm-popover'}
      >
        <div
          className="cc-task-model-popover-list"
          role="listbox"
          aria-label="快速启动权限模式"
        >
          {PERMISSION_LEVEL_OPTIONS.map((opt) => {
            const selected = effectivePerm === opt.value;
            return (
              <Button
                key={opt.value}
                variant="secondary"
                size={isMobile ? 'md' : 'sm'}
                role="option"
                aria-selected={selected}
                className={`cc-task-model-option${selected ? ' cc-task-model-option--active' : ''}`}
                onClick={() => {
                  setPermissionOverride(opt.value === hostDefaultPerm ? null : opt.value);
                  setPermissionPopoverOpen(false);
                }}
                data-testid={`quickstart-perm-${opt.value}`}
              >
                <span className="cc-task-model-option-inner">
                  <span className="cc-task-model-option-head">
                    <span className="cc-task-model-option-name">{opt.label}</span>
                    {opt.value === hostDefaultPerm ? <Badge tone="neutral">默认</Badge> : null}
                  </span>
                  <span className="cc-task-model-option-meta">{opt.desc}</span>
                </span>
              </Button>
            );
          })}
        </div>
      </ResponsiveOverlay>
    </section>
  );
}
