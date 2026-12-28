import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  ProjectPathPreflight,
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
  deriveDefaultCloneDirName,
  normalizeDisplayRepoPath,
  validateCloneRepoUrl,
  validateTargetDirName,
} from './projectValidation';
import './Projects.css';

export type AddProjectMode = 'local' | 'clone';

export interface AddProjectOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  effectiveSettings: EffectiveSettings | null;
  existingProjects?: ProjectSummary[];
  initialMode?: AddProjectMode;
  initialCloneUrl?: string;
  initialTargetDir?: string;
  onPreflightPath: (rawPath: string) => Promise<ProjectPathPreflight>;
  onPickLocalDirectory?: () => Promise<string | null>;
  onRegisterProject: (
    payload: {
      repoPath: string;
      name: string | null;
      defaultBranch: string | null;
      initIfMissing: boolean;
    },
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
  onStartClone: (repoUrl: string, targetDirName: string | null) => Promise<void>;
  onJumpToExistingProject: (projectId: string) => void;
  onOpenOfflineQueue: () => void;
  onOpenV1Import?: () => void;
}

interface AddProjectDraft {
  localPath: string;
  localName: string;
  cloneUrl: string;
  cloneTargetDir: string;
}

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';
const PREFLIGHT_DEBOUNCE_MS = 200;
const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;

function detectMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
}

function emptyDraft(): AddProjectDraft {
  return { localPath: '', localName: '', cloneUrl: '', cloneTargetDir: '' };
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

export function AddProjectOverlay({
  open,
  onClose,
  host,
  snapshot,
  effectiveSettings,
  existingProjects = [],
  initialMode,
  initialCloneUrl,
  initialTargetDir,
  onPreflightPath,
  onPickLocalDirectory,
  onRegisterProject,
  onStartClone,
  onJumpToExistingProject,
  onOpenOfflineQueue,
  onOpenV1Import,
}: AddProjectOverlayProps) {
  const [isMobile, setIsMobile] = useState<boolean>(detectMobileViewport);
  const [mode, setMode] = useState<AddProjectMode>(
    () => initialMode ?? (detectMobileViewport() ? 'clone' : 'local'),
  );
  const draftsByHostRef = useRef<Record<string, AddProjectDraft>>({});
  const lastHostIdRef = useRef<string | null>(host?.hostId ?? null);
  const hostIdRef = useRef<string | null>(host?.hostId ?? null);
  hostIdRef.current = host?.hostId ?? null;

  const [draft, setDraft] = useState<AddProjectDraft>(emptyDraft);
  const [debouncedDraft, setDebouncedDraft] = useState<AddProjectDraft>(emptyDraft);

  // Local path remote preflight state (`200 ms` debounce + `150 ms` silent delay)
  const [preflight, setPreflight] = useState<ProjectPathPreflight | null>(null);
  const [preflightPhase, setPreflightPhase] = useState<'idle' | 'silent' | 'inline'>('idle');
  const [preflightDegraded, setPreflightDegraded] = useState(false);
  const preflightSeqRef = useRef(0);

  // Submit async state machine (`Q2` 3-tier envelope)
  const [submitPhase, setSubmitPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [submitActionKind, setSubmitActionKind] = useState<'register' | 'init' | 'clone'>(
    'register',
  );
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [offlineQueuedNotice, setOfflineQueuedNotice] = useState(false);
  const submitSeqRef = useRef(0);

  const localPathInputRef = useRef<HTMLInputElement | null>(null);
  const localNameInputRef = useRef<HTMLInputElement | null>(null);
  const cloneUrlInputRef = useRef<HTMLInputElement | null>(null);
  const cloneDirInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia(MOBILE_MEDIA_QUERY);
    const onChange = () => setIsMobile(mq.matches);
    onChange();
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const syncDraftForHost = useCallback((targetHostId: string | null, next: AddProjectDraft) => {
    if (!targetHostId) return;
    const hasContent =
      next.localPath.trim().length > 0 ||
      next.localName.trim().length > 0 ||
      next.cloneUrl.trim().length > 0 ||
      next.cloneTargetDir.trim().length > 0;
    if (hasContent) {
      draftsByHostRef.current[targetHostId] = next;
    } else {
      delete draftsByHostRef.current[targetHostId];
    }
  }, []);

  // Host-switch isolation (`HV-03`)
  useEffect(() => {
    const nextHostId = host?.hostId ?? null;
    if (lastHostIdRef.current === nextHostId) return;
    lastHostIdRef.current = nextHostId;
    submitSeqRef.current += 1;
    preflightSeqRef.current += 1;
    setSubmitPhase('idle');
    setPreflightPhase('idle');
    setPreflight(null);
    setPreflightDegraded(false);
    setSubmitError(null);
    setOfflineQueuedNotice(false);
    const restored = (nextHostId ? draftsByHostRef.current[nextHostId] : undefined) ?? emptyDraft();
    setDraft(restored);
    setDebouncedDraft(restored);
  }, [host?.hostId]);

  // Reset transient notices & honor initial mode / retry URL on open
  useEffect(() => {
    if (!open) return;
    setSubmitError(null);
    setOfflineQueuedNotice(false);
    setMode(initialMode ?? (isMobile ? 'clone' : 'local'));
    if (initialCloneUrl) {
      setDraft((prev) => {
        const next: AddProjectDraft = {
          ...prev,
          cloneUrl: initialCloneUrl,
          cloneTargetDir: initialTargetDir ?? prev.cloneTargetDir,
        };
        syncDraftForHost(hostIdRef.current, next);
        return next;
      });
      setDebouncedDraft((prev) => ({
        ...prev,
        cloneUrl: initialCloneUrl,
        cloneTargetDir: initialTargetDir ?? prev.cloneTargetDir,
      }));
    }
  }, [open, initialMode, initialCloneUrl, initialTargetDir, isMobile, syncDraftForHost]);

  const updateDraft = useCallback(
    (partial: Partial<AddProjectDraft>) => {
      setSubmitError(null);
      setOfflineQueuedNotice(false);
      if ('localPath' in partial) {
        preflightSeqRef.current += 1;
        setPreflight(null);
        setPreflightPhase('idle');
        setPreflightDegraded(false);
      }
      setDraft((prev) => {
        const next = { ...prev, ...partial };
        syncDraftForHost(hostIdRef.current, next);
        return next;
      });
    },
    [syncDraftForHost],
  );

  // 200 ms debounce for both local path preflight and clone URL validation (`Q4`)
  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedDraft(draft);
    }, PREFLIGHT_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [draft]);

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';
  const supportsRemoteClone = snapshot?.capabilities.supportsRemoteClone ?? true;
  const isLocalTier0 =
    snapshot?.routeTier === 'tier0_ipc' || (!snapshot && host?.routeTier === 'tier0_ipc');
  const canPickLocalDirectory = !isMobile && isLocalTier0 && Boolean(onPickLocalDirectory);

  // Remote `preflightProjectPath` when `localPath` settles (`200 ms` debounced)
  useEffect(() => {
    if (!open || mode !== 'local' || !host || isOffline) {
      preflightSeqRef.current += 1;
      setPreflightPhase('idle');
      if (isOffline) {
        setPreflight(null);
        setPreflightDegraded(false);
      }
      return;
    }

    const rawPath = debouncedDraft.localPath.trim();
    if (!rawPath) {
      preflightSeqRef.current += 1;
      setPreflight(null);
      setPreflightPhase('idle');
      setPreflightDegraded(false);
      return;
    }

    const seq = ++preflightSeqRef.current;
    setPreflightPhase('silent');
    setPreflightDegraded(false);

    const inlineTimer = window.setTimeout(() => {
      if (preflightSeqRef.current === seq) {
        setPreflightPhase('inline');
      }
    }, INLINE_PHASE_DELAY_MS);

    void onPreflightPath(rawPath)
      .then((res) => {
        if (preflightSeqRef.current !== seq) return;
        setPreflight(res);
        setPreflightPhase('idle');
        setPreflightDegraded(false);
      })
      .catch(() => {
        if (preflightSeqRef.current !== seq) return;
        // Network error gracefully degrades to allowing submit for authoritative backend check (`S-08` §三 row 2)
        setPreflight(null);
        setPreflightPhase('idle');
        setPreflightDegraded(true);
      })
      .finally(() => {
        window.clearTimeout(inlineTimer);
      });

    return () => {
      window.clearTimeout(inlineTimer);
    };
  }, [open, mode, host, isOffline, debouncedDraft.localPath, onPreflightPath]);

  const activePreflight: ProjectPathPreflight | null =
    preflight && debouncedDraft.localPath.trim() === draft.localPath.trim() ? preflight : null;
  const isDirty = useMemo(
    () =>
      draft.localPath.trim().length > 0 ||
      draft.localName.trim().length > 0 ||
      draft.cloneUrl.trim().length > 0 ||
      draft.cloneTargetDir.trim().length > 0,
    [draft],
  );

  const liveCloneUrlError = useMemo(
    () => (draft.cloneUrl.trim() ? validateCloneRepoUrl(draft.cloneUrl) : null),
    [draft.cloneUrl],
  );
  const debouncedCloneUrlError = useMemo(
    () => (debouncedDraft.cloneUrl.trim() ? validateCloneRepoUrl(debouncedDraft.cloneUrl) : null),
    [debouncedDraft.cloneUrl],
  );
  const debouncedTargetDirError = useMemo(
    () => validateTargetDirName(debouncedDraft.cloneTargetDir),
    [debouncedDraft.cloneTargetDir],
  );
  const derivedRepoSlug = useMemo(
    () => deriveDefaultCloneDirName(draft.cloneUrl),
    [draft.cloneUrl],
  );

  const clearDraftAndClose = useCallback(() => {
    submitSeqRef.current += 1;
    preflightSeqRef.current += 1;
    setSubmitPhase('idle');
    setPreflightPhase('idle');
    setSubmitError(null);
    setOfflineQueuedNotice(false);
    setPreflight(null);
    setPreflightDegraded(false);
    if (host) {
      delete draftsByHostRef.current[host.hostId];
    }
    const clean = emptyDraft();
    setDraft(clean);
    setDebouncedDraft(clean);
    onClose();
  }, [host, onClose]);

  const handlePickDirectory = useCallback(async () => {
    if (!onPickLocalDirectory) return;
    const picked = await onPickLocalDirectory();
    if (picked) {
      updateDraft({ localPath: picked });
      setDebouncedDraft((prev) => ({ ...prev, localPath: picked }));
    }
  }, [onPickLocalDirectory, updateDraft]);

  const handleSubmitRegister = useCallback(
    async (initIfMissing: boolean, preferOfflineMailbox = false) => {
      if (!host) return;
      const trimmedPath = draft.localPath.trim();
      if (!trimmedPath) {
        localPathInputRef.current?.focus();
        return;
      }

      const seq = ++submitSeqRef.current;
      setSubmitActionKind(initIfMissing ? 'init' : 'register');
      setSubmitError(null);
      setOfflineQueuedNotice(false);
      setSubmitPhase('silent');

      const inlineTimer = window.setTimeout(() => {
        if (submitSeqRef.current === seq) setSubmitPhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const stalledTimer = window.setTimeout(() => {
        if (submitSeqRef.current === seq) setSubmitPhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const res = await onRegisterProject(
          {
            repoPath: trimmedPath,
            name: draft.localName.trim() || null,
            defaultBranch: activePreflight?.detectedBranch ?? null,
            initIfMissing,
          },
          { preferOfflineMailbox },
        );
        if (submitSeqRef.current !== seq) return;
        setSubmitPhase('idle');
        if (res.queuedOffline) {
          delete draftsByHostRef.current[host.hostId];
          const clean = emptyDraft();
          setDraft(clean);
          setDebouncedDraft(clean);
          setOfflineQueuedNotice(true);
        } else {
          clearDraftAndClose();
        }
      } catch (err) {
        if (submitSeqRef.current !== seq) return;
        setSubmitPhase('idle');
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INVALID_PROJECT_CONFIG',
                hostId: host.alias,
                harness: null,
                summary: '注册项目失败，请检查宿主机路径后重试',
                recovery: { kind: 'edit_project_config', label: '检查项目配置' },
              },
        );
      } finally {
        window.clearTimeout(inlineTimer);
        window.clearTimeout(stalledTimer);
      }
    },
    [host, draft.localPath, draft.localName, activePreflight?.detectedBranch, onRegisterProject, clearDraftAndClose],
  );

  const handleSubmitClone = useCallback(async () => {
    if (!host) return;
    setDebouncedDraft(draft);
    const urlErr = validateCloneRepoUrl(draft.cloneUrl);
    if (urlErr) {
      cloneUrlInputRef.current?.focus();
      return;
    }
    const dirErr = validateTargetDirName(draft.cloneTargetDir);
    if (dirErr) return;

    const seq = ++submitSeqRef.current;
    setSubmitActionKind('clone');
    setSubmitError(null);
    setSubmitPhase('silent');

    const inlineTimer = window.setTimeout(() => {
      if (submitSeqRef.current === seq) setSubmitPhase('inline');
    }, INLINE_PHASE_DELAY_MS);
    const stalledTimer = window.setTimeout(() => {
      if (submitSeqRef.current === seq) setSubmitPhase('stalled');
    }, STALLED_ESCAPE_DELAY_MS);

    try {
      await onStartClone(draft.cloneUrl.trim(), draft.cloneTargetDir.trim() || null);
      if (submitSeqRef.current !== seq) return;
      clearDraftAndClose();
    } catch (err) {
      if (submitSeqRef.current !== seq) return;
      setSubmitPhase('idle');
      setSubmitError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'PROJECT_CLONE_FAILED',
              hostId: host.alias,
              harness: null,
              summary: '发起远程克隆失败，请检查仓库地址与宿主机连接',
              recovery: { kind: 'edit_clone_url', label: '修改仓库地址' },
            },
      );
    } finally {
      window.clearTimeout(inlineTimer);
      window.clearTimeout(stalledTimer);
    }
  }, [host, draft, onStartClone, clearDraftAndClose]);

  const handleKeepEditing = useCallback(() => {
    if (mode === 'local') {
      if (draft.localPath.trim().length > 0 || !draft.localName.trim()) {
        localPathInputRef.current?.focus();
      } else {
        localNameInputRef.current?.focus();
      }
    } else if (draft.cloneUrl.trim().length > 0 || !draft.cloneTargetDir.trim()) {
      cloneUrlInputRef.current?.focus();
    } else {
      cloneDirInputRef.current?.focus();
    }
  }, [mode, draft.localPath, draft.localName, draft.cloneUrl, draft.cloneTargetDir]);

  const resolveDuplicateProjectId = useCallback((): string | null => {
    if (activePreflight?.existingProjectId) return activePreflight.existingProjectId;
    if (mode === 'local') {
      const normalized = normalizeDisplayRepoPath(draft.localPath);
      const hit = existingProjects.find(
        (p) => normalizeDisplayRepoPath(p.repoPath) === normalized,
      );
      return hit?.projectId ?? null;
    }
    const dirName = draft.cloneTargetDir.trim() || deriveDefaultCloneDirName(draft.cloneUrl);
    if (!dirName) return null;
    const hit = existingProjects.find((p) => {
      const base = p.repoPath.split(/[\\/]/).filter(Boolean).pop();
      return base === dirName;
    });
    return hit?.projectId ?? null;
  }, [activePreflight?.existingProjectId, mode, draft.localPath, draft.cloneTargetDir, draft.cloneUrl, existingProjects]);

  const localPathTrimmed = draft.localPath.trim();
  const isPathNotGit = Boolean(
    activePreflight &&
      activePreflight.exists &&
      !activePreflight.isGitRepo &&
      !activePreflight.existingProjectId,
  );
  const isPathAlreadyRegistered = Boolean(activePreflight?.existingProjectId);
  const isPathMissing = Boolean(activePreflight && !activePreflight.exists);

  const registerDisabledReason =
    submitPhase === 'stalled'
      ? '响应较慢，请选择转入离线信箱或取消等待'
      : !localPathTrimmed
        ? '请输入宿主机本地仓库路径'
        : isPathAlreadyRegistered
          ? '该路径已注册为项目'
          : isPathMissing
            ? '目标目录在宿主机上不存在'
            : isPathNotGit
              ? '目录尚非 Git 仓库，可点击下方初始化'
              : undefined;

  const isRegisterDisabled = submitPhase !== 'idle' || Boolean(registerDisabledReason);

  const cloneDisabledReason =
    submitPhase === 'stalled'
      ? '响应较慢，请取消等待后重试或检查宿主机连接'
      : !supportsRemoteClone
        ? '当前宿主机版本不支持远程克隆'
        : isOffline
          ? '宿主机离线，暂无法发起实时远程克隆'
          : !draft.cloneUrl.trim()
            ? '请输入远程 Git 仓库地址'
            : debouncedCloneUrlError || liveCloneUrlError
              ? '仅支持 https://、ssh:// 或 git@ 仓库地址'
              : debouncedTargetDirError
                ? '目标目录名格式无效'
                : undefined;

  const isCloneDisabled = submitPhase !== 'idle' || Boolean(cloneDisabledReason);

  return (
    <ResponsiveOverlay
      open={open}
      onClose={clearDraftAndClose}
      title="添加项目"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      isDirty={isDirty}
      dirtyConfirm={{
        message: '当前有未提交的项目表单内容，确定放弃吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      onKeepEditing={handleKeepEditing}
      data-testid="add-project-overlay"
    >
      <div className="cc-project-form-stack">
        <div className="cc-project-tabs-bar">
          <div className="cc-project-tabs" role="tablist" aria-label="添加项目方式">
            <Button
              variant="secondary"
              size="sm"
              role="tab"
              aria-selected={mode === 'local'}
              className={mode === 'local' ? 'cc-project-tab--active' : undefined}
              onClick={() => setMode('local')}
              data-testid="project-add-tab-local"
            >
              本地已有目录
            </Button>
            <Button
              variant="secondary"
              size="sm"
              role="tab"
              aria-selected={mode === 'clone'}
              className={mode === 'clone' ? 'cc-project-tab--active' : undefined}
              onClick={() => setMode('clone')}
              data-testid="project-add-tab-clone"
            >
              远程 URL 克隆
            </Button>
          </div>
          {onOpenV1Import ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={onOpenV1Import}
              data-testid="open-v1-import-btn"
            >
              只读导入 v1 项目清单
            </Button>
          ) : null}
        </div>

        {submitError ? (
          <ErrorBanner
            summary={submitError.summary}
            hostLabel={submitError.hostId ?? host?.alias ?? undefined}
            recoveryLabel={submitError.recovery.label || '重试操作'}
            onRecover={() => {
              if (
                submitError.code === 'PROJECT_PATH_NOT_GIT_REPO' &&
                mode === 'local'
              ) {
                void handleSubmitRegister(true, false);
              } else if (submitError.code === 'PROJECT_PATH_ALREADY_EXISTS') {
                const existingId = resolveDuplicateProjectId();
                if (existingId) {
                  clearDraftAndClose();
                  onJumpToExistingProject(existingId);
                } else if (mode === 'local') {
                  localPathInputRef.current?.focus();
                } else {
                  cloneUrlInputRef.current?.focus();
                }
              } else if (mode === 'local') {
                localPathInputRef.current?.focus();
              } else {
                cloneUrlInputRef.current?.focus();
              }
            }}
            data-testid="add-project-error-banner"
          />
        ) : null}

        {mode === 'local' ? (
          <>
            <div className="cc-project-path-row">
              <div className="cc-project-path-field">
                <TextField
                  label="宿主机本地目录路径"
                  value={draft.localPath}
                  onChange={(v) => updateDraft({ localPath: v })}
                  placeholder="/Users/dev/workspace/my-repo 或 C:\Repos\my-repo"
                  monospace
                  autoFocusDesktop={!isMobile}
                  inputRef={localPathInputRef}
                  data-testid="project-local-path-input"
                />
              </div>
              {canPickLocalDirectory ? (
                <Button
                  variant="secondary"
                  size="md"
                  onClick={() => {
                    void handlePickDirectory();
                  }}
                  data-testid="project-pick-dir-btn"
                >
                  选择目录
                </Button>
              ) : null}
            </div>

            {preflightPhase === 'inline' ? (
              <div
                className="cc-project-preflight-card"
                role="status"
                data-testid="project-preflight-loading"
              >
                <span>正在检查路径与 Git 状态…</span>
              </div>
            ) : null}

            {preflightDegraded ? (
              <div
                className="cc-project-preflight-card"
                role="status"
                data-testid="project-preflight-degraded"
              >
                <span>实时路径预检暂不可用，可直接提交由宿主机最终校验。</span>
              </div>
            ) : null}

            {isPathAlreadyRegistered && activePreflight?.existingProjectId ? (
              <ErrorBanner
                summary="该 Git 仓库已在当前宿主机注册"
                hostLabel={host?.alias ?? undefined}
                recoveryLabel="跳转至已有项目"
                onRecover={() => {
                  const targetId = activePreflight.existingProjectId!;
                  clearDraftAndClose();
                  onJumpToExistingProject(targetId);
                }}
                data-testid="project-already-exists-banner"
              />
            ) : activePreflight && activePreflight.exists && activePreflight.isGitRepo ? (
              <div
                className="cc-project-preflight-card cc-project-preflight-card--ready"
                role="status"
                data-testid="project-preflight-git-ready"
              >
                <div className="cc-project-preflight-head">
                  <Badge tone="success" dot>
                    已识别 Git 仓库
                  </Badge>
                  <span translate="no">
                    {activePreflight.suggestedName ||
                      activePreflight.normalizedPath.split(/[\\/]/).filter(Boolean).pop() ||
                      'repository'}
                  </span>
                  <span>
                    默认分支：
                    <span translate="no">{activePreflight.detectedBranch ?? 'main'}</span>
                  </span>
                </div>
                <div className="cc-project-preflight-meta" translate="no">
                  <MiddleTruncate text={activePreflight.normalizedPath} />
                </div>
              </div>
            ) : isPathNotGit && activePreflight ? (
              <div
                className="cc-project-preflight-card cc-project-preflight-card--warn"
                role="status"
                data-testid="project-preflight-not-git"
              >
                <div className="cc-project-preflight-head">
                  <Badge tone="warning" dot>
                    非 Git 仓库
                  </Badge>
                  <span>目录尚非 Git 仓库，可点击下方初始化</span>
                </div>
                <div className="cc-project-preflight-meta" translate="no">
                  <MiddleTruncate text={activePreflight.normalizedPath} />
                </div>
                <div>
                  <Button
                    variant="primary"
                    size="sm"
                    loading={
                      submitActionKind === 'init' &&
                      (submitPhase === 'silent' || submitPhase === 'inline')
                    }
                    loadingDelayMs={INLINE_PHASE_DELAY_MS}
                    disabled={submitPhase !== 'idle'}
                    onClick={() => {
                      void handleSubmitRegister(true, false);
                    }}
                    data-testid="project-init-and-register-btn"
                  >
                    在此目录执行 git init 并注册
                  </Button>
                </div>
              </div>
            ) : isPathMissing ? (
              <div
                className="cc-project-preflight-card cc-project-preflight-card--warn"
                role="status"
                data-testid="project-preflight-missing"
              >
                <span>目标目录在宿主机上不存在，请核对路径后再试。</span>
              </div>
            ) : null}

            <TextField
              label="项目显示名称（可选）"
              value={draft.localName}
              onChange={(v) => updateDraft({ localName: v })}
              placeholder={activePreflight?.suggestedName || '留空则默认取目录名'}
              inputRef={localNameInputRef}
              data-testid="project-local-name-input"
            />

            {submitPhase === 'stalled' ? (
              <div
                className="cc-project-banner"
                role="alert"
                data-testid="project-submit-stalled-escape"
              >
                <span>响应较慢（已等待 5 s），可转入离线信箱或取消并保留表单</span>
                <div className="cc-project-banner-actions">
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={() => {
                      submitSeqRef.current += 1;
                      void handleSubmitRegister(submitActionKind === 'init', true);
                    }}
                    data-testid="project-stalled-queue-offline"
                  >
                    转入离线密文信箱排队
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      submitSeqRef.current += 1;
                      setSubmitPhase('idle');
                    }}
                    data-testid="project-stalled-cancel-restore"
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
                  data-testid="project-offline-queued-banner"
                >
                  <span>
                    <Badge tone="warning" dot>
                      已入离线信箱
                    </Badge>{' '}
                    宿主机离线 · 项目注册指令已加密暂存至离线信箱，上线后自动生效
                  </span>
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={onOpenOfflineQueue}
                    data-testid="project-view-offline-queue-btn"
                  >
                    查看离线队列
                  </Button>
                </div>
              ) : null}

              <div className="cc-project-footer-row">
                <span className="cc-project-footer-status" data-testid="project-register-phase">
                  {isOffline ? (
                    <Badge tone="warning" dot data-testid="project-add-offline-badge">
                      宿主机离线
                    </Badge>
                  ) : null}
                  <span>
                    {submitPhase === 'inline'
                      ? '正在注册项目…'
                      : isOffline
                        ? '实时路径预检已停用，提交后将加密入离线信箱'
                        : '将经跨平台路径归一化去重后登记至宿主机 host.db'}
                  </span>
                </span>

                <Button
                  variant="primary"
                  size="md"
                  loading={
                    submitActionKind === 'register' &&
                    (submitPhase === 'silent' || submitPhase === 'inline')
                  }
                  loadingDelayMs={INLINE_PHASE_DELAY_MS}
                  disabled={isRegisterDisabled}
                  disabledReason={registerDisabledReason}
                  onClick={() => {
                    void handleSubmitRegister(false, false);
                  }}
                  data-testid="project-register-submit-btn"
                >
                  注册本地项目
                </Button>
              </div>
            </div>
          </>
        ) : (
          <>
            <div className="cc-project-clone-root-hint" data-testid="project-clone-root-hint">
              <span>将托管克隆至宿主机目录：</span>
              <span translate="no">
                <MiddleTruncate
                  text={effectiveSettings?.managedCloneRoot || '~/.cc-agent-rs/repos'}
                />
              </span>
            </div>

            <TextField
              label="远程 Git 仓库地址"
              value={draft.cloneUrl}
              onChange={(v) => updateDraft({ cloneUrl: v })}
              placeholder="https://github.com/org/repo.git 或 git@github.com:org/repo.git"
              error={debouncedCloneUrlError}
              monospace
              inputMode="url"
              autoFocusDesktop={!isMobile}
              inputRef={cloneUrlInputRef}
              data-testid="project-clone-url-input"
            />

            <TextField
              label="目标目录名（可选）"
              value={draft.cloneTargetDir}
              onChange={(v) => updateDraft({ cloneTargetDir: v })}
              placeholder={derivedRepoSlug || '留空则默认取仓库名'}
              error={debouncedTargetDirError}
              monospace
              inputRef={cloneDirInputRef}
              data-testid="project-clone-dir-input"
            />

            {submitPhase === 'stalled' ? (
              <div
                className="cc-project-banner"
                role="alert"
                data-testid="project-clone-stalled-escape"
              >
                <span>响应较慢（已等待 5 s），可取消等待并保留仓库地址后重试</span>
                <div className="cc-project-banner-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      submitSeqRef.current += 1;
                      setSubmitPhase('idle');
                      cloneUrlInputRef.current?.focus();
                    }}
                    data-testid="project-clone-stalled-cancel-restore"
                  >
                    取消并恢复草稿
                  </Button>
                </div>
              </div>
            ) : null}

            <div className="cc-project-footer">
              <div className="cc-project-footer-row">
                <span className="cc-project-footer-status" data-testid="project-clone-phase">
                  {isOffline ? (
                    <Badge tone="warning" dot data-testid="project-clone-offline-badge">
                      宿主机离线
                    </Badge>
                  ) : null}
                  <span>
                    {submitPhase === 'inline'
                      ? '正在发起远程克隆…'
                      : '复用宿主机本机 Git 凭据助手与 ssh-agent，绝不采集或保存任何 PAT 与私钥'}
                  </span>
                </span>

                <Button
                  variant="primary"
                  size="md"
                  loading={
                    submitActionKind === 'clone' &&
                    (submitPhase === 'silent' || submitPhase === 'inline')
                  }
                  loadingDelayMs={INLINE_PHASE_DELAY_MS}
                  disabled={isCloneDisabled}
                  disabledReason={cloneDisabledReason}
                  onClick={() => {
                    void handleSubmitClone();
                  }}
                  data-testid="project-start-clone-btn"
                >
                  开始克隆
                </Button>
              </div>
            </div>
          </>
        )}
      </div>
    </ResponsiveOverlay>
  );
}
