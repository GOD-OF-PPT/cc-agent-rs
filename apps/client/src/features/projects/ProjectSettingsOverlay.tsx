import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  DisposalPolicy,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  PermissionLevel,
  ProjectSummary,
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
  buildProjectSettingsPatch,
  getFirstDirtyProjectSettingKey,
  mergeLocalProjectDraftOntoRemote,
  projectToSettingsForm,
  validateProjectSettingsForm,
  validateSafeCommandEntry,
  type ProjectSettingsFieldKey,
  type ProjectSettingsFormState,
  type ProjectSettingsPatchPayload,
} from './projectValidation';
import './Projects.css';

export interface ProjectSettingsOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  effectiveSettings: EffectiveSettings | null;
  project: ProjectSummary | null;
  onSaveProjectSettings: (
    projectId: string,
    patch: ProjectSettingsPatchPayload,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean; project?: ProjectSummary }>;
  onOpenOfflineQueue: () => void;
}

const PREFLIGHT_DEBOUNCE_MS = 200;
const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

const PERMISSION_LABELS: Record<PermissionLevel, string> = {
  read_only: '只读',
  supervised: '监督审批',
  full_auto: '全自动',
};

const DISPOSAL_LABELS: Record<DisposalPolicy, string> = {
  create_pr: '创建 PR',
  merge: '仅合并',
  merge_and_push: '合并并推送',
  merge_push_deploy: '合并推送并部署',
  keep_worktree: '保留 Worktree',
};

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function emptySettingsForm(): ProjectSettingsFormState {
  return {
    defaultBranch: 'main',
    maxConcurrent: '3',
    safeCommands: [],
    deployCommand: '',
  };
}

export function ProjectSettingsOverlay({
  open,
  onClose,
  host,
  snapshot,
  effectiveSettings,
  project,
  onSaveProjectSettings,
  onOpenOfflineQueue,
}: ProjectSettingsOverlayProps) {
  const [baselineForm, setBaselineForm] = useState<ProjectSettingsFormState>(() =>
    project ? projectToSettingsForm(project) : emptySettingsForm(),
  );
  const [form, setForm] = useState<ProjectSettingsFormState>(() =>
    project ? projectToSettingsForm(project) : emptySettingsForm(),
  );
  const [debouncedForm, setDebouncedForm] = useState<ProjectSettingsFormState>(form);
  const [newSafeCmd, setNewSafeCmd] = useState('');
  const [debouncedNewSafeCmd, setDebouncedNewSafeCmd] = useState('');

  const [savePhase, setSavePhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [saveError, setSaveError] = useState<AppError | null>(null);
  const [saveSuccessNotice, setSaveSuccessNotice] = useState<string | null>(null);
  const [offlineQueuedNotice, setOfflineQueuedNotice] = useState(false);
  const [remotePendingProject, setRemotePendingProject] = useState<ProjectSummary | null>(null);

  const lastProjectKeyRef = useRef<string | null>(
    host && project ? `${host.hostId}:${project.projectId}` : null,
  );
  const lastAppliedProjectRef = useRef<ProjectSummary | null>(project);
  const submittedFormRef = useRef<ProjectSettingsFormState | null>(null);
  const saveRunSeqRef = useRef(0);

  const branchInputRef = useRef<HTMLInputElement | null>(null);
  const maxConcInputRef = useRef<HTMLInputElement | null>(null);
  const safeCmdInputRef = useRef<HTMLInputElement | null>(null);
  const deployInputRef = useRef<HTMLInputElement | null>(null);

  const { patch: currentPatch, isDirty } = useMemo(
    () => buildProjectSettingsPatch(baselineForm, form),
    [baselineForm, form],
  );
  const isDirtyRef = useRef(isDirty);
  isDirtyRef.current = isDirty;

  // Synchronize switching project or receiving remote ProjectUpdated
  useEffect(() => {
    const key = host && project ? `${host.hostId}:${project.projectId}` : null;
    if (lastProjectKeyRef.current !== key) {
      lastProjectKeyRef.current = key;
      lastAppliedProjectRef.current = project;
      saveRunSeqRef.current += 1;
      submittedFormRef.current = null;
      setSavePhase('idle');
      setSaveError(null);
      setSaveSuccessNotice(null);
      setOfflineQueuedNotice(false);
      setRemotePendingProject(null);
      setNewSafeCmd('');
      setDebouncedNewSafeCmd('');
      const next = project ? projectToSettingsForm(project) : emptySettingsForm();
      setBaselineForm(next);
      setForm(next);
      setDebouncedForm(next);
      return;
    }

    if (!project) return;
    const prev = lastAppliedProjectRef.current;
    if (prev && JSON.stringify(prev) === JSON.stringify(project)) return;
    lastAppliedProjectRef.current = project;

    const incomingForm = projectToSettingsForm(project);
    const matchesSubmitted =
      submittedFormRef.current !== null &&
      !buildProjectSettingsPatch(incomingForm, submittedFormRef.current).isDirty;

    if ((!isDirtyRef.current && savePhase === 'idle') || matchesSubmitted) {
      setBaselineForm(incomingForm);
      setForm(incomingForm);
      setDebouncedForm(incomingForm);
      setRemotePendingProject(null);
    } else {
      setRemotePendingProject(project);
    }
  }, [host, project, savePhase]);

  useEffect(() => {
    if (open) {
      setSaveError(null);
      setSaveSuccessNotice(null);
      setOfflineQueuedNotice(false);
    }
  }, [open]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedForm(form);
    }, PREFLIGHT_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [form]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedNewSafeCmd(newSafeCmd);
    }, PREFLIGHT_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [newSafeCmd]);

  const liveValidation = useMemo(() => validateProjectSettingsForm(form), [form]);
  const debouncedValidation = useMemo(
    () => validateProjectSettingsForm(debouncedForm),
    [debouncedForm],
  );
  const newSafeCmdError = useMemo(
    () => (debouncedNewSafeCmd.trim() ? validateSafeCommandEntry(debouncedNewSafeCmd) : null),
    [debouncedNewSafeCmd],
  );
  const liveNewSafeCmdError = useMemo(
    () => (newSafeCmd.trim() ? validateSafeCommandEntry(newSafeCmd) : null),
    [newSafeCmd],
  );

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';

  const focusField = useCallback((field: ProjectSettingsFieldKey | null) => {
    const map: Record<ProjectSettingsFieldKey, HTMLInputElement | null> = {
      defaultBranch: branchInputRef.current,
      maxConcurrent: maxConcInputRef.current,
      safeCommands: safeCmdInputRef.current,
      deployCommand: deployInputRef.current,
    };
    const target = field ? map[field] : map.defaultBranch;
    target?.focus();
    target?.scrollIntoView?.({ block: 'nearest' });
  }, []);

  const hasPendingSafeCmdDraft = newSafeCmd.trim().length > 0;
  const overlayIsDirty = isDirty || hasPendingSafeCmdDraft;

  const handleKeepEditing = useCallback(() => {
    if (!isDirty && hasPendingSafeCmdDraft) {
      focusField('safeCommands');
      return;
    }
    const firstDirty = getFirstDirtyProjectSettingKey(baselineForm, form);
    focusField(firstDirty ?? 'defaultBranch');
  }, [isDirty, hasPendingSafeCmdDraft, baselineForm, form, focusField]);

  const handleAddSafeCommand = useCallback(() => {
    const trimmed = newSafeCmd.trim();
    if (!trimmed) return;
    const err = validateSafeCommandEntry(trimmed);
    setDebouncedNewSafeCmd(newSafeCmd);
    if (err) {
      safeCmdInputRef.current?.focus();
      return;
    }
    setSaveError(null);
    setSaveSuccessNotice(null);
    setOfflineQueuedNotice(false);
    setForm((prev) =>
      prev.safeCommands.includes(trimmed)
        ? prev
        : { ...prev, safeCommands: [...prev.safeCommands, trimmed] },
    );
    setNewSafeCmd('');
    setDebouncedNewSafeCmd('');
  }, [newSafeCmd]);

  const handleRemoveSafeCommand = useCallback((idx: number) => {
    setSaveError(null);
    setSaveSuccessNotice(null);
    setOfflineQueuedNotice(false);
    setForm((prev) => ({
      ...prev,
      safeCommands: prev.safeCommands.filter((_, i) => i !== idx),
    }));
  }, []);

  const handleSave = useCallback(
    async (preferOfflineMailbox = false) => {
      if (!host || !project) return;
      const immediate = validateProjectSettingsForm(form);
      setDebouncedForm(form);
      if (!immediate.valid) {
        focusField(immediate.firstInvalidField);
        return;
      }
      if (!isDirty) return;

      submittedFormRef.current = form;
      const seq = ++saveRunSeqRef.current;
      setSaveError(null);
      setSaveSuccessNotice(null);
      setOfflineQueuedNotice(false);
      setSavePhase('silent');

      const inlineTimer = window.setTimeout(() => {
        if (saveRunSeqRef.current === seq) setSavePhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const stalledTimer = window.setTimeout(() => {
        if (saveRunSeqRef.current === seq) setSavePhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const res = await onSaveProjectSettings(project.projectId, currentPatch, {
          preferOfflineMailbox,
        });
        if (saveRunSeqRef.current !== seq) return;
        setSavePhase('idle');
        submittedFormRef.current = null;
        if (res.queuedOffline) {
          setBaselineForm(form);
          setOfflineQueuedNotice(true);
        } else {
          const next = res.project ? projectToSettingsForm(res.project) : form;
          setBaselineForm(next);
          setForm(next);
          setDebouncedForm(next);
          setRemotePendingProject(null);
          setSaveSuccessNotice('项目设置已保存并同步至已配对设备');
        }
      } catch (err) {
        if (saveRunSeqRef.current !== seq) return;
        setSavePhase('idle');
        submittedFormRef.current = null;
        setSaveError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INVALID_PROJECT_CONFIG',
                hostId: host.alias,
                harness: null,
                summary: '保存项目设置失败，请检查表单字段后重试',
                recovery: { kind: 'edit_project_config', label: '检查项目配置' },
              },
        );
      } finally {
        window.clearTimeout(inlineTimer);
        window.clearTimeout(stalledTimer);
      }
    },
    [host, project, form, isDirty, currentPatch, onSaveProjectSettings, focusField],
  );

  const handleCloseClean = useCallback(() => {
    saveRunSeqRef.current += 1;
    submittedFormRef.current = null;
    setSavePhase('idle');
    setSaveError(null);
    setSaveSuccessNotice(null);
    setOfflineQueuedNotice(false);
    setRemotePendingProject(null);
    setNewSafeCmd('');
    setDebouncedNewSafeCmd('');
    setForm(baselineForm);
    setDebouncedForm(baselineForm);
    onClose();
  }, [baselineForm, onClose]);

  const saveDisabledReason =
    savePhase === 'stalled'
      ? '响应较慢，请选择转入离线信箱或取消等待'
      : !debouncedValidation.valid
        ? (debouncedValidation.primaryReason ?? '存在格式无效的配置项')
        : !isDirty
          ? '当前没有未保存修改'
          : undefined;

  const isSaveDisabled =
    savePhase !== 'idle' || !isDirty || !debouncedValidation.valid || !liveValidation.valid;

  return (
    <ResponsiveOverlay
      open={open && Boolean(project)}
      onClose={handleCloseClean}
      title={project ? `项目设置 · ${project.name}` : '项目设置'}
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      isDirty={overlayIsDirty}
      dirtyConfirm={{
        message: '当前有未保存的项目设置修改，确定放弃吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      onKeepEditing={handleKeepEditing}
      data-testid="project-settings-overlay"
    >
      {project ? (
        <div className="cc-project-form-stack">
          <div className="cc-project-clone-root-hint" data-testid="project-settings-repo-path">
            <span>宿主机路径：</span>
            <span translate="no">
              <MiddleTruncate text={project.repoPath} />
            </span>
          </div>

          {effectiveSettings ? (
            <div
              className="cc-project-inherit-card"
              data-testid="project-inherited-host-defaults"
            >
              <span className="cc-project-inherit-title">
                默认继承来源（Host SSoT · {host?.alias ?? '宿主机'}）
              </span>
              <span>
                执行器：
                <span translate="no">
                  {effectiveSettings.defaultTriple.harness} ·{' '}
                  {effectiveSettings.defaultTriple.modelId}（{effectiveSettings.defaultTriple.effort}
                  ）
                </span>
                ｜ 权限：{PERMISSION_LABELS[effectiveSettings.permissionLevel]} ｜ 交付策略：
                {DISPOSAL_LABELS[effectiveSettings.disposalPolicy]}
              </span>
            </div>
          ) : null}

          {remotePendingProject ? (
            <div
              className="cc-project-banner"
              role="alert"
              data-testid="project-remote-conflict-banner"
            >
              <span>另一台设备已更新该项目设置，请选择是否载入最新值</span>
              <div className="cc-project-banner-actions">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => {
                    const next = projectToSettingsForm(remotePendingProject);
                    setBaselineForm(next);
                    setForm(next);
                    setDebouncedForm(next);
                    setRemotePendingProject(null);
                  }}
                  data-testid="project-conflict-load-latest"
                >
                  载入最新值
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    const remoteForm = projectToSettingsForm(remotePendingProject);
                    const merged = mergeLocalProjectDraftOntoRemote(baselineForm, form, remoteForm);
                    setBaselineForm(remoteForm);
                    setForm(merged);
                    setDebouncedForm(merged);
                    setRemotePendingProject(null);
                  }}
                  data-testid="project-conflict-keep-draft"
                >
                  保留我的草稿
                </Button>
              </div>
            </div>
          ) : null}

          {saveError ? (
            <ErrorBanner
              summary={saveError.summary}
              hostLabel={saveError.hostId ?? host?.alias ?? undefined}
              recoveryLabel={saveError.recovery.label || '检查项目配置'}
              onRecover={() => focusField(liveValidation.firstInvalidField ?? 'defaultBranch')}
              data-testid="project-settings-error-banner"
            />
          ) : null}

          {saveSuccessNotice ? (
            <div
              className="cc-project-banner cc-project-banner--success"
              role="status"
              data-testid="project-settings-success-banner"
            >
              <span>{saveSuccessNotice}</span>
            </div>
          ) : null}

          <div className="cc-project-grid-2">
            <TextField
              label="默认基线分支（default_branch）"
              value={form.defaultBranch}
              onChange={(v) => {
                setSaveError(null);
                setSaveSuccessNotice(null);
                setOfflineQueuedNotice(false);
                setForm((prev) => ({ ...prev, defaultBranch: v }));
              }}
              placeholder="main"
              error={debouncedValidation.defaultBranchError}
              monospace
              inputRef={branchInputRef}
              data-testid="project-settings-branch-input"
            />

            <TextField
              label="并行任务上限（max_concurrent，1–16）"
              value={form.maxConcurrent}
              onChange={(v) => {
                setSaveError(null);
                setSaveSuccessNotice(null);
                setOfflineQueuedNotice(false);
                setForm((prev) => ({ ...prev, maxConcurrent: v }));
              }}
              placeholder="3"
              error={debouncedValidation.maxConcurrentError}
              monospace
              inputMode="numeric"
              inputRef={maxConcInputRef}
              data-testid="project-settings-max-concurrent-input"
            />
          </div>

          <div className="cc-project-safe-list">
            <div className="cc-project-safe-add-row">
              <div className="cc-project-path-field">
                <TextField
                  label="安全命令白名单（safe_commands）"
                  value={newSafeCmd}
                  onChange={setNewSafeCmd}
                  onSubmit={handleAddSafeCommand}
                  placeholder="例如：cargo test 或 pnpm lint（禁止含管道与高危关机命令）"
                  error={newSafeCmdError ?? debouncedValidation.safeCommandsError}
                  monospace
                  inputRef={safeCmdInputRef}
                  data-testid="project-safe-cmd-input"
                />
              </div>
              <Button
                variant="secondary"
                size="md"
                disabled={!newSafeCmd.trim() || Boolean(liveNewSafeCmdError)}
                disabledReason={liveNewSafeCmdError ?? undefined}
                onClick={handleAddSafeCommand}
                data-testid="project-safe-cmd-add-btn"
              >
                添加白名单
              </Button>
            </div>

            {form.safeCommands.length > 0 ? (
              <div className="cc-project-safe-list" data-testid="project-safe-cmd-list">
                {form.safeCommands.map((cmd, idx) => (
                  <div key={`${cmd}-${idx}`} className="cc-project-safe-item">
                    <code className="cc-project-safe-code" translate="no">
                      {cmd}
                    </code>
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => handleRemoveSafeCommand(idx)}
                      data-testid={`project-safe-cmd-remove-${idx}`}
                    >
                      移除
                    </Button>
                  </div>
                ))}
              </div>
            ) : null}
          </div>

          <TextField
            label="部署收尾命令（deploy_command，可选）"
            value={form.deployCommand}
            onChange={(v) => {
              setSaveError(null);
              setSaveSuccessNotice(null);
              setOfflineQueuedNotice(false);
              setForm((prev) => ({ ...prev, deployCommand: v }));
            }}
            placeholder="留空表示不执行部署步骤（供 merge_push_deploy 交付策略调用）"
            error={debouncedValidation.deployCommandError}
            monospace
            inputRef={deployInputRef}
            data-testid="project-settings-deploy-input"
          />

          {savePhase === 'stalled' ? (
            <div
              className="cc-project-banner"
              role="alert"
              data-testid="project-settings-stalled-escape"
            >
              <span>响应较慢（已等待 5 s），可选择转入离线信箱或取消保留草稿</span>
              <div className="cc-project-banner-actions">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => {
                    saveRunSeqRef.current += 1;
                    void handleSave(true);
                  }}
                  data-testid="project-settings-stalled-queue-offline"
                >
                  转入离线密文信箱排队
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    saveRunSeqRef.current += 1;
                    submittedFormRef.current = null;
                    setSavePhase('idle');
                  }}
                  data-testid="project-settings-stalled-cancel-restore"
                >
                  取消并恢复草稿
                </Button>
              </div>
            </div>
          ) : null}

          <div className="cc-project-footer">
            {offlineQueuedNotice ? (
              <div
                className="cc-project-banner"
                role="status"
                data-testid="project-settings-offline-queued-banner"
              >
                <span>
                  <Badge tone="warning" dot>
                    已入离线信箱
                  </Badge>{' '}
                  宿主机离线 · 项目设置修改已入离线信箱
                </span>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={onOpenOfflineQueue}
                  data-testid="project-settings-view-offline-queue-btn"
                >
                  查看离线队列
                </Button>
              </div>
            ) : null}

            <div className="cc-project-footer-row">
              <span className="cc-project-footer-status" data-testid="project-settings-save-phase">
                {isOffline ? (
                  <Badge tone="warning" dot data-testid="project-settings-offline-badge">
                    宿主机离线
                  </Badge>
                ) : null}
                <span>
                  {savePhase === 'inline'
                    ? '正在保存项目设置…'
                    : isOffline
                      ? '宿主机离线 · 保存后将加密暂存至离线信箱'
                      : isDirty
                        ? '检测到未保存修改，关闭浮层将触发防误丢确认'
                        : '项目级配置已与宿主机同步'}
                </span>
              </span>

              <Button
                variant="primary"
                size="md"
                loading={savePhase === 'silent' || savePhase === 'inline'}
                loadingDelayMs={INLINE_PHASE_DELAY_MS}
                disabled={isSaveDisabled}
                disabledReason={saveDisabledReason}
                onClick={() => {
                  void handleSave(false);
                }}
                data-testid="project-settings-save-btn"
              >
                保存项目设置
              </Button>
            </div>
          </div>
        </div>
      ) : null}
    </ResponsiveOverlay>
  );
}
