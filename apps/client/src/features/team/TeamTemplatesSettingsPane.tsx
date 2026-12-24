import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type {
  AppError,
  EffortLevel,
  ExecutorTriple,
  HarnessKind,
  PermissionLevel,
  RoleSlot,
  TeamTemplateDto,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  Skeleton,
  TextField,
  VirtualList,
} from '../../design-system';
import { clampEffortForHarness } from '../quota/quotaResolution';
import {
  TEAM_TEMPLATE_MAX_FALLBACKS,
  buildDraftCopySummary,
  cloneTeamTemplate,
  createBuiltinFlagshipTemplate,
  createNewCustomTemplateDraft,
  defaultModelForHarness,
  formatTeamRoleLabel,
  formatTeamRoleShort,
  formatTripleSummary,
  getHarnessBadgeTone,
  getTeamRoleBadgeTone,
  isForcedReadOnlyRole,
  isStructuredAppError,
  readTeamTemplateDraftStorage,
  roleSlotKey,
  sanitizeTemplateForSubmit,
  validateTeamTemplateDraft,
  writeTeamTemplateDraftStorage,
  type TeamTemplateValidationResult,
} from './teamValidation';
import './Team.css';

const PREFLIGHT_DEBOUNCE_MS = 200;
const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;
const VIRTUALIZE_THRESHOLD = 50;
const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';

const HARNESS_OPTIONS: ReadonlyArray<{ value: HarnessKind; label: string }> = [
  { value: 'claude', label: 'Claude Code' },
  { value: 'codex', label: 'Codex' },
  { value: 'agy', label: 'AGY' },
  { value: 'droid', label: 'Droid' },
];

const EFFORT_OPTIONS: ReadonlyArray<{ value: EffortLevel; label: string }> = [
  { value: 'low', label: 'Low' },
  { value: 'medium', label: 'Medium' },
  { value: 'high', label: 'High' },
  { value: 'xhigh', label: 'XHigh' },
  { value: 'max', label: 'Max' },
];

const WRITABLE_PERMISSION_OPTIONS: ReadonlyArray<{
  value: PermissionLevel;
  label: string;
}> = [
  { value: 'read_only', label: '只读' },
  { value: 'supervised', label: '监督审批' },
  { value: 'full_auto', label: '全自动' },
];

export interface TeamTemplatesSettingsPaneProps {
  hostId: string;
  hostAlias: string;
  isOffline: boolean;
  templates: readonly TeamTemplateDto[];
  loading: boolean;
  loadError?: AppError | null;
  onRetryLoad?: () => void;
  onUpsertTemplate: (
    template: TeamTemplateDto,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean; templates?: TeamTemplateDto[] }>;
  onDeleteTemplate: (
    templateId: string,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean; templates?: TeamTemplateDto[] }>;
  onOpenOfflineQueue: () => void;
  onDirtyChange?: (dirty: boolean) => void;
}

export function TeamTemplatesSettingsPane({
  hostId,
  hostAlias,
  isOffline,
  templates,
  loading,
  loadError = null,
  onRetryLoad,
  onUpsertTemplate,
  onDeleteTemplate,
  onOpenOfflineQueue,
  onDirtyChange,
}: TeamTemplatesSettingsPaneProps) {
  const [initialSavedRecord] = useState(() => readTeamTemplateDraftStorage(hostId));
  const [editingDraft, setEditingDraft] = useState<TeamTemplateDto | null>(
    () => initialSavedRecord?.draft ?? null,
  );
  const [editingSourceUpdatedAtMs, setEditingSourceUpdatedAtMs] = useState<number | null>(
    () => initialSavedRecord?.sourceUpdatedAtMs ?? null,
  );
  const [editingIsNew, setEditingIsNew] = useState<boolean>(
    () => initialSavedRecord?.isNew ?? false,
  );
  const [isDirty, setIsDirty] = useState<boolean>(() => initialSavedRecord !== null);
  const editingIsNewRef = useRef(editingIsNew);
  editingIsNewRef.current = editingIsNew;
  const editingSourceUpdatedAtMsRef = useRef(editingSourceUpdatedAtMs);
  editingSourceUpdatedAtMsRef.current = editingSourceUpdatedAtMs;

  const [debouncedValidation, setDebouncedValidation] = useState<TeamTemplateValidationResult>(() =>
    validateTeamTemplateDraft(createBuiltinFlagshipTemplate()),
  );

  // Remote concurrent mutation while local draft is dirty (`S-25` §4.2 row 5 / `CS-07`)
  const [remoteConflictKind, setRemoteConflictKind] = useState<'updated' | 'deleted' | null>(null);
  const [draftCopied, setDraftCopied] = useState(false);

  // 3-tier latency envelope for Upsert / Delete
  const [submitOp, setSubmitOp] = useState<'save' | 'delete' | null>(null);
  const [submitPhase, setSubmitPhase] = useState<'idle' | 'locking' | 'sending' | 'slow'>('idle');
  const [pendingDeleteId, setPendingDeleteId] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [offlineQueuedMsg, setOfflineQueuedMsg] = useState<string | null>(null);

  const nameInputRef = useRef<HTMLInputElement | null>(null);
  const submitGenRef = useRef(0);
  const phaseTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);
  const prevHostIdRef = useRef(hostId);

  const isMobileViewport = useCallback(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
    return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
  }, []);

  const clearTimers = useCallback(() => {
    if (phaseTimerRef.current !== null) {
      window.clearTimeout(phaseTimerRef.current);
      phaseTimerRef.current = null;
    }
    if (slowTimerRef.current !== null) {
      window.clearTimeout(slowTimerRef.current);
      slowTimerRef.current = null;
    }
  }, []);

  useEffect(() => () => clearTimers(), [clearTimers]);

  // Host switch restores per-host isolated draft + metadata (`CS-07`)
  useEffect(() => {
    if (prevHostIdRef.current !== hostId) {
      prevHostIdRef.current = hostId;
      const saved = readTeamTemplateDraftStorage(hostId);
      setEditingDraft(saved?.draft ?? null);
      setEditingIsNew(saved?.isNew ?? false);
      setEditingSourceUpdatedAtMs(saved?.sourceUpdatedAtMs ?? null);
      editingIsNewRef.current = saved?.isNew ?? false;
      editingSourceUpdatedAtMsRef.current = saved?.sourceUpdatedAtMs ?? null;
      setIsDirty(saved !== null);
      setRemoteConflictKind(null);
      setSubmitError(null);
      setOfflineQueuedMsg(null);
    }
  }, [hostId]);

  useEffect(() => {
    onDirtyChange?.(isDirty);
  }, [isDirty, onDirtyChange]);

  // 200ms debounced preflight validation (`S-25` §三)
  useEffect(() => {
    if (!editingDraft) return;
    const timer = window.setTimeout(() => {
      setDebouncedValidation(validateTeamTemplateDraft(editingDraft));
    }, PREFLIGHT_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [editingDraft]);

  const liveValidation = useMemo(
    () => (editingDraft ? validateTeamTemplateDraft(editingDraft) : null),
    [editingDraft],
  );

  // Detect remote edit/delete on the template currently being edited without losing dirty draft (`CS-07`)
  useEffect(() => {
    if (!editingDraft || !isDirty || editingIsNew || loading || templates.length === 0) return;
    const matched = templates.find((t) => t.templateId === editingDraft.templateId);
    if (!matched) {
      setRemoteConflictKind('deleted');
    } else if (
      editingSourceUpdatedAtMs !== null &&
      matched.updatedAtMs !== editingSourceUpdatedAtMs
    ) {
      setRemoteConflictKind('updated');
    } else {
      setRemoteConflictKind(null);
    }
  }, [editingDraft, isDirty, editingIsNew, loading, templates, editingSourceUpdatedAtMs]);

  const startNewTemplate = useCallback(
    (base?: TeamTemplateDto) => {
      const next = createNewCustomTemplateDraft(base);
      setEditingDraft(next);
      setEditingIsNew(true);
      setEditingSourceUpdatedAtMs(null);
      editingIsNewRef.current = true;
      editingSourceUpdatedAtMsRef.current = null;
      setIsDirty(true);
      setRemoteConflictKind(null);
      setSubmitError(null);
      setOfflineQueuedMsg(null);
      setDebouncedValidation(validateTeamTemplateDraft(next));
      writeTeamTemplateDraftStorage(hostId, next, { isNew: true, sourceUpdatedAtMs: null });
      if (!isMobileViewport()) {
        window.requestAnimationFrame(() => nameInputRef.current?.focus());
      }
    },
    [hostId, isMobileViewport],
  );

  const startEditTemplate = useCallback(
    (tpl: TeamTemplateDto) => {
      if (tpl.isBuiltin) {
        startNewTemplate(tpl);
        return;
      }
      const cloned = cloneTeamTemplate(tpl);
      setEditingDraft(cloned);
      setEditingIsNew(false);
      setEditingSourceUpdatedAtMs(tpl.updatedAtMs);
      editingIsNewRef.current = false;
      editingSourceUpdatedAtMsRef.current = tpl.updatedAtMs;
      setIsDirty(false);
      setRemoteConflictKind(null);
      setSubmitError(null);
      setOfflineQueuedMsg(null);
      setDebouncedValidation(validateTeamTemplateDraft(cloned));
      writeTeamTemplateDraftStorage(hostId, null);
      if (!isMobileViewport()) {
        window.requestAnimationFrame(() => nameInputRef.current?.focus());
      }
    },
    [hostId, isMobileViewport, startNewTemplate],
  );

  const updateDraft = useCallback(
    (updater: (prev: TeamTemplateDto) => TeamTemplateDto) => {
      setEditingDraft((prev) => {
        if (!prev) return prev;
        const next = updater(prev);
        writeTeamTemplateDraftStorage(hostId, next, {
          isNew: editingIsNewRef.current,
          sourceUpdatedAtMs: editingSourceUpdatedAtMsRef.current,
        });
        return next;
      });
      setIsDirty(true);
      setSubmitError(null);
      setOfflineQueuedMsg(null);
    },
    [hostId],
  );

  const closeEditor = useCallback(() => {
    setEditingDraft(null);
    setEditingIsNew(false);
    setEditingSourceUpdatedAtMs(null);
    setIsDirty(false);
    setRemoteConflictKind(null);
    setSubmitError(null);
    writeTeamTemplateDraftStorage(hostId, null);
  }, [hostId]);

  const handleSave = useCallback(
    async (preferOfflineMailbox = false) => {
      if (!editingDraft) return;
      const check = validateTeamTemplateDraft(editingDraft);
      setDebouncedValidation(check);
      if (!check.valid) {
        return;
      }
      const sanitized = sanitizeTemplateForSubmit(editingDraft);
      clearTimers();
      submitGenRef.current += 1;
      const gen = submitGenRef.current;
      setSubmitOp('save');
      setSubmitPhase('locking');
      setSubmitError(null);
      setOfflineQueuedMsg(null);

      phaseTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) setSubmitPhase('sending');
      }, INLINE_PHASE_DELAY_MS);
      slowTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) setSubmitPhase('slow');
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const res = await onUpsertTemplate(sanitized, { preferOfflineMailbox });
        if (submitGenRef.current !== gen) return;
        clearTimers();
        setSubmitPhase('idle');
        setSubmitOp(null);
        if (res.queuedOffline) {
          setOfflineQueuedMsg('宿主机离线，团队模板变更指令已加密暂存至离线信箱');
          setIsDirty(false);
          writeTeamTemplateDraftStorage(hostId, null);
        } else {
          closeEditor();
        }
      } catch (err: unknown) {
        if (submitGenRef.current !== gen) return;
        clearTimers();
        setSubmitPhase('idle');
        setSubmitOp(null);
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '保存 5 角色团队模板失败，请检查配置后重试。',
                recovery: { kind: 'retry_operation', label: '定位模板名称' },
              },
        );
      }
    },
    [clearTimers, closeEditor, editingDraft, hostAlias, hostId, onUpsertTemplate],
  );

  const handleDelete = useCallback(
    async (templateId: string, preferOfflineMailbox = false) => {
      clearTimers();
      submitGenRef.current += 1;
      const gen = submitGenRef.current;
      setSubmitOp('delete');
      setPendingDeleteId(templateId);
      setSubmitPhase('locking');
      setSubmitError(null);
      setOfflineQueuedMsg(null);

      phaseTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) setSubmitPhase('sending');
      }, INLINE_PHASE_DELAY_MS);
      slowTimerRef.current = window.setTimeout(() => {
        if (submitGenRef.current === gen) setSubmitPhase('slow');
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const res = await onDeleteTemplate(templateId, { preferOfflineMailbox });
        if (submitGenRef.current !== gen) return;
        clearTimers();
        setSubmitPhase('idle');
        setSubmitOp(null);
        setPendingDeleteId(null);
        if (res.queuedOffline) {
          setOfflineQueuedMsg('宿主机离线，自定义团队模板删除指令已加密暂存至离线信箱');
        }
        if (editingDraft && editingDraft.templateId === templateId && !isDirty) {
          closeEditor();
        }
      } catch (err: unknown) {
        if (submitGenRef.current !== gen) return;
        clearTimers();
        setSubmitPhase('idle');
        setSubmitOp(null);
        setPendingDeleteId(null);
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '删除自定义团队模板失败，请刷新列表后重试。',
                recovery: { kind: 'retry_operation', label: '重新同步模板列表' },
              },
        );
      }
    },
    [clearTimers, closeEditor, editingDraft, hostAlias, isDirty, onDeleteTemplate],
  );

  const handleCancelSlow = useCallback(() => {
    submitGenRef.current += 1;
    clearTimers();
    setSubmitPhase('idle');
    setSubmitOp(null);
    setPendingDeleteId(null);
  }, [clearTimers]);

  const handleSaveAsNewFromConflict = useCallback(() => {
    if (!editingDraft) return;
    const suffix = Math.random().toString(36).slice(2, 6);
    const next: TeamTemplateDto = {
      ...cloneTeamTemplate(editingDraft),
      templateId: `tpl-${Date.now().toString(36)}-${suffix}`,
      name: `${editingDraft.name.trim().slice(0, 52)} (副本)`,
      isBuiltin: false,
    };
    setEditingDraft(next);
    setEditingIsNew(true);
    setEditingSourceUpdatedAtMs(null);
    editingIsNewRef.current = true;
    editingSourceUpdatedAtMsRef.current = null;
    setRemoteConflictKind(null);
    writeTeamTemplateDraftStorage(hostId, next, { isNew: true, sourceUpdatedAtMs: null });
  }, [editingDraft, hostId]);

  const handleDiscardAndReloadConflict = useCallback(() => {
    if (!editingDraft) return;
    const remote = templates.find((t) => t.templateId === editingDraft.templateId);
    if (remote && !remote.isBuiltin) {
      startEditTemplate(remote);
    } else {
      closeEditor();
    }
  }, [closeEditor, editingDraft, startEditTemplate, templates]);

  const handleCopyDraftSummary = useCallback(() => {
    if (!editingDraft || typeof navigator === 'undefined' || !navigator.clipboard) return;
    void navigator.clipboard
      .writeText(buildDraftCopySummary(editingDraft))
      .then(() => {
        setDraftCopied(true);
        window.setTimeout(() => setDraftCopied(false), 5_000);
      })
      .catch(() => {});
  }, [editingDraft]);

  const updateBinding = useCallback(
    (role: RoleSlot, updater: (prev: TeamTemplateDto['bindings'][number]) => TeamTemplateDto['bindings'][number]) => {
      const targetKey = roleSlotKey(role);
      updateDraft((prev) => ({
        ...prev,
        bindings: prev.bindings.map((b) =>
          roleSlotKey(b.role) === targetKey ? updater(b) : b,
        ),
      }));
    },
    [updateDraft],
  );

  const renderTemplateCard = useCallback(
    (tpl: TeamTemplateDto) => {
      const isDeletingThis = submitOp === 'delete' && pendingDeleteId === tpl.templateId;
      return (
        <article
          key={tpl.templateId}
          className="cc-team-card"
          data-testid={`team-template-card-${tpl.templateId}`}
        >
          <div className="cc-team-card-head">
            <div className="cc-team-card-title-row">
              <span className="cc-team-card-name">
                <MiddleTruncate text={tpl.name} />
              </span>
              {tpl.isBuiltin ? (
                <Badge tone="accent">内置旗舰</Badge>
              ) : (
                <Badge tone="neutral">自定义</Badge>
              )}
              <Badge tone="neutral" numeric>
                {`${tpl.bindings.length} 角色`}
              </Badge>
            </div>
            <div className="cc-team-card-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => startNewTemplate(tpl)}
                disabled={submitPhase !== 'idle'}
                data-testid={`team-template-duplicate-${tpl.templateId}`}
              >
                复制为新模板
              </Button>
              {!tpl.isBuiltin ? (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => startEditTemplate(tpl)}
                  disabled={submitPhase !== 'idle'}
                  data-testid={`team-template-edit-${tpl.templateId}`}
                >
                  编辑模板
                </Button>
              ) : null}
              {tpl.isBuiltin ? (
                <Button
                  variant="ghost"
                  size="sm"
                  disabled
                  disabledReason="内置旗舰模板不可删除，可复制新建自定义模板"
                  data-testid={`team-template-delete-${tpl.templateId}`}
                >
                  删除
                </Button>
              ) : (
                <Button
                  variant="danger"
                  size="sm"
                  disabled={submitPhase !== 'idle'}
                  loading={isDeletingThis}
                  armToConfirm={{
                    armedLabel: '再次点击确认删除',
                    timeoutMs: 3_000,
                  }}
                  onClick={() => {
                    void handleDelete(tpl.templateId, false);
                  }}
                  data-testid={`team-template-delete-${tpl.templateId}`}
                >
                  删除
                </Button>
              )}
            </div>
          </div>

          <div className="cc-team-role-chips">
            {tpl.bindings.map((b) => {
              const key = roleSlotKey(b.role);
              return (
                <span key={key} className="cc-team-role-chip">
                  <Badge tone={getTeamRoleBadgeTone(b.role)}>{formatTeamRoleShort(b.role)}</Badge>
                  <Badge tone={getHarnessBadgeTone(b.primaryTriple.harness)}>
                    <span translate="no">{b.primaryTriple.harness}</span>
                  </Badge>
                  <span className="cc-team-role-chip-triple" translate="no">
                    <MiddleTruncate text={formatTripleSummary(b.primaryTriple)} />
                  </span>
                  {isForcedReadOnlyRole(b.role) ? (
                    <Badge tone="warning">强制只读</Badge>
                  ) : null}
                </span>
              );
            })}
          </div>
        </article>
      );
    },
    [handleDelete, pendingDeleteId, startEditTemplate, startNewTemplate, submitOp, submitPhase],
  );

  const effectiveTemplates = useMemo(
    () => (templates.length > 0 ? templates : [createBuiltinFlagshipTemplate()]),
    [templates],
  );

  const isBusy = submitPhase !== 'idle';

  return (
    <div className="cc-team-pane" data-testid="team-templates-settings-pane">
      <div className="cc-team-pane-head">
        <div className="cc-team-pane-title-wrap">
          <h3 className="cc-team-pane-title">5 角色团队模板（角色与 Harness 100% 解耦）</h3>
          <p className="cc-team-pane-desc">
            同一 Harness 可兼任多个角色槽位且各自持有独立会话；Reviewer 与 Supervisor 槽位受架构安全约束强制锁定只读。
          </p>
        </div>
        <Button
          variant="primary"
          size="sm"
          onClick={() => startNewTemplate()}
          disabled={isBusy}
          data-testid="team-template-create-btn"
        >
          新建自定义模板
        </Button>
      </div>

      {loadError ? (
        <ErrorBanner
          stacked
          summary={loadError.summary}
          hostLabel={hostAlias}
          recoveryLabel={loadError.recovery.label}
          onRecover={onRetryLoad}
          data-testid="team-templates-load-error"
        />
      ) : null}

      {submitError ? (
        <ErrorBanner
          stacked
          summary={submitError.summary}
          hostLabel={hostAlias}
          recoveryLabel={
            submitError.code === 'BUILTIN_TEMPLATE_IMMUTABLE'
              ? '复制为新模板'
              : submitError.recovery.label
          }
          onRecover={() => {
            if (submitError.code === 'BUILTIN_TEMPLATE_IMMUTABLE') {
              const builtin = effectiveTemplates.find((t) => t.isBuiltin);
              startNewTemplate(builtin);
            } else if (editingDraft) {
              setSubmitError(null);
              nameInputRef.current?.focus();
            } else {
              setSubmitError(null);
              onRetryLoad?.();
            }
          }}
          data-testid="team-templates-submit-error"
        />
      ) : null}

      {offlineQueuedMsg ? (
        <div className="cc-team-status-bar" role="status" data-testid="team-template-offline-banner">
          <span>
            <Badge tone="warning">离线排队</Badge> {offlineQueuedMsg}
          </span>
          <Button variant="secondary" size="sm" onClick={onOpenOfflineQueue}>
            查看离线信箱
          </Button>
        </div>
      ) : null}

      {submitPhase === 'sending' || submitPhase === 'slow' ? (
        <div className="cc-team-status-bar" role="status" data-testid="team-template-submit-phase">
          <span>
            {submitOp === 'delete'
              ? '正在删除自定义团队模板…'
              : '正在保存 5 角色团队模板…'}
          </span>
          {submitPhase === 'slow' ? (
            <div className="cc-team-remote-notice-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => {
                  if (submitOp === 'delete' && pendingDeleteId) {
                    void handleDelete(pendingDeleteId, true);
                  } else {
                    void handleSave(true);
                  }
                }}
                data-testid="team-template-slow-offline-btn"
              >
                转入离线密文信箱排队
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelSlow}
                data-testid="team-template-slow-cancel-btn"
              >
                取消并恢复草稿
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}

      {editingDraft ? (
        <section
          className="cc-team-editor"
          aria-label="编辑 5 角色团队模板"
          data-testid="team-template-editor"
        >
          <div className="cc-team-editor-head">
            <h4 className="cc-team-pane-title">
              {editingIsNew ? '新建自定义团队模板' : '编辑自定义团队模板'}
            </h4>
            <div className="cc-team-card-actions">
              {isOffline ? <Badge tone="warning">离线模式 · 将入密文信箱</Badge> : null}
              <Button
                variant="ghost"
                size="sm"
                onClick={closeEditor}
                disabled={isBusy}
                data-testid="team-template-editor-cancel-btn"
              >
                返回列表
              </Button>
            </div>
          </div>

          {remoteConflictKind ? (
            <div
              className="cc-team-remote-notice"
              role="status"
              data-testid="team-template-remote-conflict"
            >
              <span>
                {remoteConflictKind === 'deleted'
                  ? '另一端已删除此模板；已无损保留你当前未保存草稿，可另存为新模板或复制草稿摘要。'
                  : '另一端刚刚更新了此模板；已无损保留你当前未保存草稿，可另存为新模板或放弃并重读远端版本。'}
              </span>
              <div className="cc-team-remote-notice-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleSaveAsNewFromConflict}
                  data-testid="team-template-conflict-save-as-new"
                >
                  另存为新模板
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={handleCopyDraftSummary}
                  data-testid="team-template-conflict-copy"
                >
                  {draftCopied ? '已复制摘要' : '复制草稿摘要'}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={handleDiscardAndReloadConflict}
                  data-testid="team-template-conflict-discard"
                >
                  放弃并重读
                </Button>
              </div>
            </div>
          ) : null}

          <div className="cc-team-field">
            <TextField
              label="模板名称（2–64 字符）"
              value={editingDraft.name}
              onChange={(value) => {
                updateDraft((prev) => ({ ...prev, name: value }));
              }}
              onSubmit={() => {
                void handleSave(false);
              }}
              error={debouncedValidation.nameError}
              placeholder="例如：Rust 核心攻坚 5 角色团队"
              autoFocusDesktop
              inputRef={nameInputRef}
              data-testid="team-template-name-input"
            />
          </div>

          <div className="cc-team-binding-list">
            {editingDraft.bindings.map((binding) => {
              const key = roleSlotKey(binding.role);
              const lockedReadOnly = isForcedReadOnlyRole(binding.role);
              const roleErr = debouncedValidation.roleErrors[key];
              return (
                <div
                  key={key}
                  className="cc-team-binding-row"
                  data-testid={`team-binding-row-${key}`}
                >
                  <div className="cc-team-binding-head">
                    <div className="cc-team-role-badges">
                      <Badge tone={getTeamRoleBadgeTone(binding.role)}>
                        {formatTeamRoleLabel(binding.role)}
                      </Badge>
                      {lockedReadOnly ? (
                        <Badge tone="warning" data-testid={`team-role-readonly-badge-${key}`}>
                          强制只读
                        </Badge>
                      ) : null}
                    </div>
                    {lockedReadOnly ? (
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled
                        disabledReason="审查者与监督者槽位受架构安全约束强制只读，不可授予写权限"
                        data-testid={`team-role-perm-locked-${key}`}
                      >
                        权限已锁定：只读
                      </Button>
                    ) : null}
                  </div>

                  <div className="cc-team-binding-grid">
                    <div className="cc-team-field">
                      <label className="cc-team-field-label" htmlFor={`team-harness-${key}`}>
                        主 Harness
                      </label>
                      <select
                        id={`team-harness-${key}`}
                        className="cc-team-select"
                        translate="no"
                        value={binding.primaryTriple.harness}
                        onChange={(e) => {
                          const nextHarness = e.target.value as HarnessKind;
                          const defaults = defaultModelForHarness(nextHarness);
                          updateBinding(binding.role, (b) => ({
                            ...b,
                            primaryTriple: {
                              harness: nextHarness,
                              modelId: defaults.modelId,
                              effort: defaults.effort,
                            },
                          }));
                        }}
                        data-testid={`team-binding-harness-${key}`}
                      >
                        {HARNESS_OPTIONS.map((opt) => (
                          <option key={opt.value} value={opt.value}>
                            {opt.label}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div className="cc-team-field" translate="no">
                      <TextField
                        label="主模型 ID"
                        monospace
                        value={binding.primaryTriple.modelId}
                        onChange={(modelId) => {
                          updateBinding(binding.role, (b) => ({
                            ...b,
                            primaryTriple: { ...b.primaryTriple, modelId },
                          }));
                        }}
                        onSubmit={() => {
                          void handleSave(false);
                        }}
                        data-testid={`team-binding-model-${key}`}
                      />
                    </div>

                    <div className="cc-team-field">
                      <label className="cc-team-field-label" htmlFor={`team-effort-${key}`}>
                        推理档位
                      </label>
                      <select
                        id={`team-effort-${key}`}
                        className="cc-team-select"
                        translate="no"
                        value={binding.primaryTriple.effort}
                        onChange={(e) => {
                          const effort = clampEffortForHarness(
                            binding.primaryTriple.harness,
                            binding.primaryTriple.modelId,
                            e.target.value as EffortLevel,
                            null,
                          );
                          updateBinding(binding.role, (b) => ({
                            ...b,
                            primaryTriple: { ...b.primaryTriple, effort },
                          }));
                        }}
                        data-testid={`team-binding-effort-${key}`}
                      >
                        {EFFORT_OPTIONS.map((opt) => (
                          <option
                            key={opt.value}
                            value={opt.value}
                            disabled={
                              binding.primaryTriple.harness === 'codex' && opt.value === 'max'
                            }
                          >
                            {opt.label}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div className="cc-team-field" translate="no">
                      <TextField
                        label="订阅通道（可选）"
                        monospace
                        value={binding.channelId ?? ''}
                        onChange={(channelId) => {
                          updateBinding(binding.role, (b) => ({
                            ...b,
                            channelId: channelId.trim() ? channelId : null,
                          }));
                        }}
                        placeholder="default"
                        data-testid={`team-binding-channel-${key}`}
                      />
                    </div>

                    {!lockedReadOnly ? (
                      <div className="cc-team-field">
                        <label className="cc-team-field-label" htmlFor={`team-perm-${key}`}>
                          角色权限
                        </label>
                        <select
                          id={`team-perm-${key}`}
                          className="cc-team-select"
                          value={binding.permissionLevel}
                          onChange={(e) => {
                            const permissionLevel = e.target.value as PermissionLevel;
                            updateBinding(binding.role, (b) => ({
                              ...b,
                              permissionLevel,
                            }));
                          }}
                          data-testid={`team-binding-perm-${key}`}
                        >
                          {WRITABLE_PERMISSION_OPTIONS.map((opt) => (
                            <option key={opt.value} value={opt.value}>
                              {opt.label}
                            </option>
                          ))}
                        </select>
                      </div>
                    ) : null}
                  </div>

                  {/* Role-level Fallback Chain */}
                  <div className="cc-team-fallbacks">
                    <div className="cc-team-fallbacks-head">
                      <span className="cc-team-field-label cc-tabular">
                        角色备选链（额度耗尽自动切换 · {binding.fallbackTriples.length}/{TEAM_TEMPLATE_MAX_FALLBACKS}）
                      </span>
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={binding.fallbackTriples.length >= TEAM_TEMPLATE_MAX_FALLBACKS}
                        onClick={() => {
                          const altHarness: HarnessKind =
                            binding.primaryTriple.harness === 'claude' ? 'codex' : 'claude';
                          const defaults = defaultModelForHarness(altHarness);
                          const nextFb: ExecutorTriple = {
                            harness: altHarness,
                            modelId: defaults.modelId,
                            effort: defaults.effort,
                          };
                          updateBinding(binding.role, (b) => ({
                            ...b,
                            fallbackTriples: [...b.fallbackTriples, nextFb],
                          }));
                        }}
                        data-testid={`team-binding-add-fallback-${key}`}
                      >
                        添加备选
                      </Button>
                    </div>
                    {binding.fallbackTriples.map((fb, idx) => (
                      <div
                        key={`${key}-fb-${idx}`}
                        className="cc-team-fallback-row"
                        data-testid={`team-binding-fallback-${key}-${idx}`}
                      >
                        <select
                          aria-label={`${formatTeamRoleShort(binding.role)} 备选 ${idx + 1} Harness`}
                          className="cc-team-select"
                          translate="no"
                          value={fb.harness}
                          onChange={(e) => {
                            const nextHarness = e.target.value as HarnessKind;
                            const defaults = defaultModelForHarness(nextHarness);
                            updateBinding(binding.role, (b) => ({
                              ...b,
                              fallbackTriples: b.fallbackTriples.map((item, i) =>
                                i === idx
                                  ? {
                                      harness: nextHarness,
                                      modelId: defaults.modelId,
                                      effort: defaults.effort,
                                    }
                                  : item,
                              ),
                            }));
                          }}
                        >
                          {HARNESS_OPTIONS.map((opt) => (
                            <option key={opt.value} value={opt.value}>
                              {opt.label}
                            </option>
                          ))}
                        </select>
                        <div translate="no">
                          <TextField
                            label={`${formatTeamRoleShort(binding.role)} 备选 ${idx + 1} 模型`}
                            monospace
                            value={fb.modelId}
                            onChange={(modelId) => {
                              updateBinding(binding.role, (b) => ({
                                ...b,
                                fallbackTriples: b.fallbackTriples.map((item, i) =>
                                  i === idx ? { ...item, modelId } : item,
                                ),
                              }));
                            }}
                          />
                        </div>
                        <select
                          aria-label={`${formatTeamRoleShort(binding.role)} 备选 ${idx + 1} 推理档位`}
                          className="cc-team-select"
                          translate="no"
                          value={fb.effort}
                          onChange={(e) => {
                            const effort = clampEffortForHarness(
                              fb.harness,
                              fb.modelId,
                              e.target.value as EffortLevel,
                              null,
                            );
                            updateBinding(binding.role, (b) => ({
                              ...b,
                              fallbackTriples: b.fallbackTriples.map((item, i) =>
                                i === idx ? { ...item, effort } : item,
                              ),
                            }));
                          }}
                        >
                          {EFFORT_OPTIONS.map((opt) => (
                            <option
                              key={opt.value}
                              value={opt.value}
                              disabled={fb.harness === 'codex' && opt.value === 'max'}
                            >
                              {opt.label}
                            </option>
                          ))}
                        </select>
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => {
                            updateBinding(binding.role, (b) => ({
                              ...b,
                              fallbackTriples: b.fallbackTriples.filter((_, i) => i !== idx),
                            }));
                          }}
                          data-testid={`team-binding-remove-fallback-${key}-${idx}`}
                        >
                          移除
                        </Button>
                      </div>
                    ))}
                  </div>

                  {roleErr ? (
                    <span className="cc-team-field-error" role="alert">
                      {roleErr}
                    </span>
                  ) : null}
                </div>
              );
            })}
          </div>

          <div className="cc-team-editor-footer">
            <span className="cc-team-pane-desc">
              {liveValidation?.firstError ?? '所有 5 角色槽位校验通过，可安全保存至宿主机。'}
            </span>
            <div className="cc-team-card-actions">
              <Button
                variant="secondary"
                size="sm"
                onClick={closeEditor}
                disabled={isBusy}
              >
                取消
              </Button>
              <Button
                variant="primary"
                size="sm"
                loading={submitOp === 'save' && isBusy}
                disabled={isBusy || !liveValidation?.valid}
                disabledReason={liveValidation?.firstError ?? undefined}
                onClick={() => {
                  void handleSave(false);
                }}
                data-testid="team-template-save-btn"
              >
                保存团队模板
              </Button>
            </div>
          </div>
        </section>
      ) : loading && templates.length === 0 ? (
        <div className="cc-team-list" data-testid="team-templates-loading">
          <Skeleton rows={3} rowHeight={64} label="正在加载 5 角色团队模板…" />
        </div>
      ) : effectiveTemplates.length === 0 ? (
        <EmptyState
          title="尚未配置自定义团队模板"
          description="点击「新建自定义模板」即可将 5 个角色槽位解耦绑定至任意已安装 Harness。"
          actionLabel="新建自定义模板"
          onAction={() => startNewTemplate()}
        />
      ) : effectiveTemplates.length > VIRTUALIZE_THRESHOLD ? (
        <div className="cc-team-virtual-wrap" data-testid="team-templates-virtual-list">
          <VirtualList
            items={effectiveTemplates}
            getItemKey={(tpl) => tpl.templateId}
            estimateItemHeight={132}
            height={288}
            renderItem={(tpl) => renderTemplateCard(tpl)}
          />
        </div>
      ) : (
        <div className="cc-team-list" data-testid="team-templates-list">
          {effectiveTemplates.map((tpl) => renderTemplateCard(tpl))}
        </div>
      )}
    </div>
  );
}
