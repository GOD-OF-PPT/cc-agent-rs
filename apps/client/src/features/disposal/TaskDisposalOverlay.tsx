import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useClientBridge } from '../../bridge/BridgeContext';
import type {
  AppError,
  DisposalPolicy,
  ProjectSummary,
  TaskDetail,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
} from '../../design-system';
import {
  DISPOSAL_POLICY_OPTIONS,
  buildMergeConflictResolutionPrompt,
  getDisposalLoadingCopy,
  getDisposalPolicyLabel,
} from './disposalHelpers';
import './TaskDisposal.css';

export interface DisposalResultState {
  policy: DisposalPolicy;
  prUrl: string | null;
  compareUrl: string | null;
  deployOutput: string | null;
}

export interface TaskDisposalOverlayProps {
  open: boolean;
  onClose: () => void;
  hostId: string;
  hostAlias: string;
  project: ProjectSummary;
  task: TaskDetail;
  isOffline: boolean;
  isMobile: boolean;
  streamRunning: boolean;
  diffChangedFileCount: number;
  initialResult?: DisposalResultState | null;
  onOpenHostDoctor?: () => void;
  onDispatchConflictResolutionTurn: (promptText: string) => void;
  onDisposedSuccess?: (result: DisposalResultState) => void;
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

/**
 * 5-Policy Task Delivery & Conflict Recovery Overlay (`S-16` / `UC-08` / `FD-7` §7.2).
 *
 * - Desktop (`1440x900`): centered Modal with `[派当前执行器自动解冲突并跑测试]` + `[在外部 IDE 中打开处理]`.
 * - Mobile (`390x844` iOS PWA): Bottom Sheet (`>= 48px` touch cards, zero `autoFocus`, hides external IDE button per `B-01`).
 */
export function TaskDisposalOverlay({
  open,
  onClose,
  hostId,
  hostAlias,
  project,
  task,
  isOffline,
  isMobile,
  streamRunning,
  diffChangedFileCount,
  initialResult = null,
  onOpenHostDoctor,
  onDispatchConflictResolutionTurn,
  onDisposedSuccess,
}: TaskDisposalOverlayProps) {
  const bridge = useClientBridge();
  const baseBranch = task.baseBranch ?? project.defaultBranch ?? 'main';
  const headBranch = task.branchName ?? baseBranch;
  const inheritedPolicy: DisposalPolicy = task.disposalPolicy ?? 'create_pr';

  const [selectedPolicy, setSelectedPolicy] = useState<DisposalPolicy>(inheritedPolicy);
  const [submitting, setSubmitting] = useState(false);
  const [result, setResult] = useState<DisposalResultState | null>(initialResult);
  const [disposalError, setDisposalError] = useState<AppError | null>(null);
  const [conflictFiles, setConflictFiles] = useState<string[]>([]);
  const [deployLog, setDeployLog] = useState<string | null>(null);
  const [copyFeedback, setCopyFeedback] = useState<string | null>(null);
  const [ideError, setIdeError] = useState<AppError | null>(null);

  const scopeVersionRef = useRef(0);
  const awaitingDisposalEventRef = useRef(false);
  const activeDisposalCmdIdRef = useRef<string | null>(null);
  const inheritedPolicyRef = useRef<DisposalPolicy>(inheritedPolicy);
  inheritedPolicyRef.current = inheritedPolicy;
  const initialResultRef = useRef<DisposalResultState | null>(initialResult);
  initialResultRef.current = initialResult;
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    // Always invalidate in-flight async callbacks on close, task/host switch, or unmount (`Q4` / `CS-07`).
    scopeVersionRef.current += 1;
    awaitingDisposalEventRef.current = false;
    activeDisposalCmdIdRef.current = null;
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
    if (open) {
      setSelectedPolicy(inheritedPolicyRef.current);
      setSubmitting(false);
      setResult(initialResultRef.current);
      setDisposalError(null);
      setConflictFiles([]);
      setDeployLog(initialResultRef.current?.deployOutput ?? null);
      setCopyFeedback(null);
      setIdeError(null);
    }
    return () => {
      scopeVersionRef.current += 1;
      awaitingDisposalEventRef.current = false;
      activeDisposalCmdIdRef.current = null;
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, [open, task.taskId, hostId]);

  // Listen for live deploy output chunks (`tool_call_output_delta`) and `task_disposed` settlement events
  useEffect(() => {
    if (!open) return;
    const unsub = bridge.subscribeEvents(hostId, (batch) => {
      if (!awaitingDisposalEventRef.current) return;
      for (const env of batch) {
        if (env.taskId !== task.taskId) continue;
        if (
          env.event.kind === 'tool_call_output_delta' &&
          env.event.call_id.startsWith('deploy-')
        ) {
          const chunk = env.event.chunk;
          setDeployLog((prev) => `${prev ?? ''}${chunk}`);
          continue;
        }
        if (env.event.kind !== 'task_disposed') continue;
        if (
          activeDisposalCmdIdRef.current &&
          env.causalityCmdId &&
          env.causalityCmdId !== activeDisposalCmdIdRef.current
        ) {
          continue;
        }
        awaitingDisposalEventRef.current = false;
        activeDisposalCmdIdRef.current = null;
        const ev = env.event;
        if (ev.deploy_output) {
          setDeployLog(ev.deploy_output);
        }
        if (ev.conflict_files.length > 0) {
          setConflictFiles(ev.conflict_files);
        }
        if (ev.error) {
          setDisposalError(ev.error);
          setSubmitting(false);
        } else {
          const nextResult: DisposalResultState = {
            policy: ev.policy,
            prUrl: ev.pr_url ?? null,
            compareUrl: ev.compare_url ?? null,
            deployOutput: ev.deploy_output ?? null,
          };
          setResult(nextResult);
          setDisposalError(null);
          setConflictFiles([]);
          setSubmitting(false);
          onDisposedSuccess?.(nextResult);
        }
      }
    });
    return unsub;
  }, [open, bridge, hostId, task.taskId, onDisposedSuccess]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const isTaskBusy =
    streamRunning ||
    task.status === 'running' ||
    task.status === 'planning' ||
    task.status === 'awaiting_approval';
  const hasNoChanges =
    diffChangedFileCount === 0 && task.lastTurnSeq === 0 && task.status !== 'completed';
  const policyRequiresChanges = selectedPolicy !== 'keep_worktree';
  const deployMissing =
    selectedPolicy === 'merge_push_deploy' &&
    (!project.deployCommand || project.deployCommand.trim().length === 0);

  const confirmDisabledReason = useMemo(() => {
    if (isOffline) {
      return '宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付';
    }
    if (isTaskBusy) {
      return '任务正在执行中，请先中断后再回滚或交付';
    }
    if (policyRequiresChanges && hasNoChanges) {
      return '当前分支暂无相对基线分支的新变更';
    }
    if (deployMissing) {
      return '当前项目尚未配置部署命令（deploy_command）';
    }
    return undefined;
  }, [isOffline, isTaskBusy, policyRequiresChanges, hasNoChanges, deployMissing]);

  const showCopyToast = useCallback((text: string) => {
    setCopyFeedback(text);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      copyTimerRef.current = null;
      setCopyFeedback(null);
    }, 2400);
  }, []);

  const handleCopyUrl = useCallback(
    async (url: string) => {
      const version = scopeVersionRef.current;
      try {
        if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
          await navigator.clipboard.writeText(url);
          if (scopeVersionRef.current !== version) return;
          showCopyToast('已复制链接');
          return;
        }
        if (scopeVersionRef.current !== version) return;
        showCopyToast('请手动复制上方链接');
      } catch {
        if (scopeVersionRef.current !== version) return;
        showCopyToast('剪贴板受限，请手动复制链接');
      }
    },
    [showCopyToast],
  );

  const handleOpenExternalUrl = useCallback(
    async (url: string) => {
      const version = scopeVersionRef.current;
      try {
        if (bridge.openExternalUrl) {
          await bridge.openExternalUrl(url);
          return;
        }
        if (typeof window !== 'undefined') {
          window.open(url, '_blank', 'noopener,noreferrer');
        }
      } catch {
        if (scopeVersionRef.current !== version) return;
        await handleCopyUrl(url);
      }
    },
    [bridge, handleCopyUrl],
  );

  const handleExecuteDisposal = useCallback(async () => {
    if (confirmDisabledReason || submitting) return;
    const version = ++scopeVersionRef.current;
    awaitingDisposalEventRef.current = true;
    activeDisposalCmdIdRef.current = null;
    setSubmitting(true);
    setDisposalError(null);
    setConflictFiles([]);
    setDeployLog(null);
    setIdeError(null);

    try {
      const ack = await bridge.sendCommand(hostId, {
        type: 'dispose_task',
        task_id: task.taskId,
        policy: selectedPolicy,
      });
      if (scopeVersionRef.current !== version) return;
      if (awaitingDisposalEventRef.current) {
        activeDisposalCmdIdRef.current = ack.clientCmdId;
      }
    } catch (err: unknown) {
      if (scopeVersionRef.current !== version) return;
      setSubmitting(false);
      const mapped: AppError = isStructuredAppError(err)
        ? err
        : {
            code: 'INTERNAL_ERROR',
            hostId: hostAlias,
            harness: null,
            summary: '交付收尾执行失败，请检查宿主机状态后重试',
            recovery: { kind: 'retry_operation', label: '重试操作' },
          };
      // Keep listening briefly if `DISPOSAL_DEPLOY_FAILED` / `DISPOSAL_MERGE_CONFLICT` event arrives right after RPC error
      if (
        mapped.code !== 'DISPOSAL_DEPLOY_FAILED' &&
        mapped.code !== 'DISPOSAL_MERGE_CONFLICT'
      ) {
        awaitingDisposalEventRef.current = false;
      }
      setDisposalError(mapped);
      if (mapped.conflictFiles && mapped.conflictFiles.length > 0) {
        setConflictFiles(mapped.conflictFiles);
      }
    }
  }, [confirmDisabledReason, submitting, bridge, hostId, task.taskId, selectedPolicy, hostAlias]);

  const handleAutoResolveConflict = useCallback(() => {
    const prompt = buildMergeConflictResolutionPrompt(baseBranch, conflictFiles);
    onClose();
    onDispatchConflictResolutionTurn(prompt);
  }, [baseBranch, conflictFiles, onClose, onDispatchConflictResolutionTurn]);

  const handleOpenInExternalIde = useCallback(async () => {
    const targetPath = task.worktreePath ?? project.repoPath;
    const version = scopeVersionRef.current;
    setIdeError(null);
    try {
      await bridge.openInExternalIde(hostId, targetPath, conflictFiles[0]);
    } catch (err: unknown) {
      if (scopeVersionRef.current !== version) return;
      setIdeError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'EXTERNAL_IDE_NOT_FOUND',
              hostId: hostAlias,
              harness: null,
              summary: '未在本机找到已配置的外部编辑器，请检查安装状态或更换偏好',
              recovery: { kind: 'open_ide_settings', label: '前往设置更换 IDE' },
            },
      );
    }
  }, [bridge, hostId, hostAlias, task.worktreePath, project.repoPath, conflictFiles]);

  const activeUrl = result?.prUrl ?? result?.compareUrl ?? null;
  const isCompareFallback = Boolean(result && !result.prUrl && result.compareUrl);
  const canShowDesktopIdeAction = !isMobile && bridge.mode !== 'mobile_pwa';

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="交付收尾"
      altitude="overlay"
      desktopVariant="modal"
      data-testid="task-disposal-overlay"
    >
      <div className="cc-disposal-body">
        <div className="cc-disposal-header-meta">
          <span className="cc-disposal-branch-chip" translate="no">
            <MiddleTruncate text={headBranch} />
            <span aria-hidden="true">→</span>
            <MiddleTruncate text={baseBranch} />
          </span>
          <span className="cc-disposal-inheritance" data-testid="disposal-inheritance-note">
            {`继承自项目默认：${getDisposalPolicyLabel(inheritedPolicy)}（${inheritedPolicy}）`}
          </span>
        </div>

        {/* State 5: Offline Guarded */}
        {isOffline ? (
          <div
            className="cc-disposal-notice cc-disposal-notice--warning"
            role="status"
            data-testid="disposal-offline-guard"
          >
            宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付
          </div>
        ) : null}

        {/* State 1: Empty (No new changes relative to base branch) */}
        {!isOffline && hasNoChanges && !result ? (
          <div
            className="cc-disposal-notice"
            role="status"
            data-testid="disposal-empty-changes-notice"
          >
            当前分支暂无相对基线分支的新变更
          </div>
        ) : null}

        {/* Live Streaming Deploy Log while `merge_push_deploy` is running (`S-16` §二 Rows 2 & 4) */}
        {submitting && deployLog ? (
          <pre className="cc-disposal-deploy-log" data-testid="disposal-deploy-log-live">
            {deployLog}
          </pre>
        ) : null}

        {/* State 3: Ready Result Card (`pr_url`, `compare_url` fallback, or merge/deploy summary) */}
        {result ? (
          <section className="cc-disposal-result-card" data-testid="disposal-result-card">
            <div className="cc-disposal-result-head">
              <h3 className="cc-disposal-result-title">
                {result.prUrl
                  ? 'Pull Request 已创建'
                  : isCompareFallback
                    ? '分支已推送（本机未登录 gh，可一键打开预填 PR 页）'
                    : result.policy === 'keep_worktree'
                      ? '任务已完成（Worktree 已保留）'
                      : `已成功交付（${getDisposalPolicyLabel(result.policy)}）`}
              </h3>
              {isCompareFallback ? (
                <Badge tone="accent" data-testid="disposal-compare-badge">
                  已推送分支
                </Badge>
              ) : (
                <Badge tone="success" dot>
                  已交付
                </Badge>
              )}
            </div>

            {activeUrl ? (
              <div className="cc-disposal-url-box" translate="no" data-testid="disposal-result-url">
                <MiddleTruncate text={activeUrl} />
              </div>
            ) : null}

            {activeUrl ? (
              <div className="cc-disposal-result-actions">
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => {
                    void handleOpenExternalUrl(activeUrl);
                  }}
                  data-testid={
                    isCompareFallback ? 'disposal-open-compare-btn' : 'disposal-open-pr-btn'
                  }
                >
                  {isCompareFallback ? '一键打开预填 Compare PR 页面' : '打开 PR 页面'}
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    void handleCopyUrl(activeUrl);
                  }}
                  data-testid="disposal-copy-url-btn"
                >
                  {copyFeedback ?? '复制链接'}
                </Button>
              </div>
            ) : null}

            {deployLog ? (
              <pre className="cc-disposal-deploy-log" data-testid="disposal-deploy-log">
                {deployLog}
              </pre>
            ) : null}
          </section>
        ) : null}

        {/* State 6: Error-Recoverable (`DISPOSAL_MERGE_CONFLICT`, `GIT_AUTH_FAILED`, `DISPOSAL_DEPLOY_FAILED`) */}
        {disposalError ? (
          <section className="cc-disposal-conflict-box" data-testid="disposal-error-section">
            <ErrorBanner
              summary={disposalError.summary}
              hostLabel={disposalError.hostId ?? hostAlias}
              recoveryLabel={
                disposalError.code === 'DISPOSAL_MERGE_CONFLICT'
                  ? '派当前执行器自动解冲突并跑测试'
                  : disposalError.code === 'GIT_AUTH_FAILED'
                    ? '打开环境体检'
                    : disposalError.code === 'DISPOSAL_DEPLOY_FAILED'
                      ? '重试部署命令'
                      : disposalError.recovery.label || '重试交付'
              }
              onRecover={() => {
                if (disposalError.code === 'DISPOSAL_MERGE_CONFLICT') {
                  handleAutoResolveConflict();
                } else if (disposalError.code === 'GIT_AUTH_FAILED') {
                  onClose();
                  onOpenHostDoctor?.();
                } else {
                  void handleExecuteDisposal();
                }
              }}
              data-testid={
                disposalError.code === 'DISPOSAL_MERGE_CONFLICT'
                  ? 'disposal-conflict-banner'
                  : 'disposal-error-banner'
              }
            />

            {disposalError.code === 'DISPOSAL_MERGE_CONFLICT' ? (
              <>
                {conflictFiles.length > 0 ? (
                  <ul className="cc-disposal-file-list" data-testid="disposal-conflict-file-list">
                    {conflictFiles.map((file) => (
                      <li
                        key={file}
                        className="cc-disposal-file-item"
                        translate="no"
                        data-testid="disposal-conflict-file-item"
                      >
                        <MiddleTruncate text={file} />
                      </li>
                    ))}
                  </ul>
                ) : null}
                <div className="cc-disposal-conflict-actions">
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={handleAutoResolveConflict}
                    data-testid="disposal-auto-resolve-btn"
                  >
                    派当前执行器自动解冲突并跑测试
                  </Button>
                  {canShowDesktopIdeAction ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => {
                        void handleOpenInExternalIde();
                      }}
                      data-testid="disposal-open-ide-btn"
                    >
                      在外部 IDE 中打开处理
                    </Button>
                  ) : null}
                </div>
              </>
            ) : null}

            {deployLog ? (
              <pre className="cc-disposal-deploy-log" data-testid="disposal-deploy-log">
                {deployLog}
              </pre>
            ) : null}
          </section>
        ) : null}

        {ideError ? (
          <ErrorBanner
            summary={ideError.summary}
            hostLabel={ideError.hostId ?? hostAlias}
            recoveryLabel={ideError.recovery.label || '前往设置更换 IDE'}
            onRecover={() => {
              onClose();
              onOpenHostDoctor?.();
            }}
            data-testid="disposal-ide-error-banner"
          />
        ) : null}

        {/* 5 DisposalPolicy Selection Cards */}
        {!result ? (
          <div
            className="cc-disposal-policy-list"
            role="radiogroup"
            aria-label="选择任务交付收尾策略"
            data-testid="disposal-policy-list"
          >
            {DISPOSAL_POLICY_OPTIONS.map((opt) => {
              const selected = selectedPolicy === opt.policy;
              const isDeployUnconfigured =
                opt.policy === 'merge_push_deploy' &&
                (!project.deployCommand || project.deployCommand.trim().length === 0);
              return (
                <Button
                  key={opt.policy}
                  variant="ghost"
                  size="sm"
                  role="radio"
                  aria-checked={selected}
                  disabled={submitting || isDeployUnconfigured}
                  disabledReason={
                    isDeployUnconfigured
                      ? '当前项目尚未配置部署命令（deploy_command）'
                      : undefined
                  }
                  className={`cc-disposal-policy-option${selected ? ' cc-disposal-policy-option--selected' : ''}`}
                  onClick={() => {
                    setSelectedPolicy(opt.policy);
                    setDisposalError(null);
                  }}
                  data-testid={`disposal-policy-${opt.policy}`}
                >
                  <span className="cc-disposal-policy-inner">
                    <span className="cc-disposal-policy-top">
                      <span className="cc-disposal-policy-title">{opt.label}</span>
                      <span className="cc-disposal-policy-code" translate="no">
                        {opt.shortCode}
                      </span>
                    </span>
                    <span className="cc-disposal-policy-desc">
                      {opt.description(baseBranch, project.deployCommand)}
                    </span>
                  </span>
                </Button>
              );
            })}
          </div>
        ) : null}

        <div className="cc-disposal-footer">
          <Button variant="ghost" size="sm" onClick={onClose} data-testid="disposal-close-btn">
            {result ? '完成并关闭' : '取消'}
          </Button>
          {!result ? (
            <Button
              variant="primary"
              size="sm"
              loading={submitting}
              loadingDelayMs={150}
              loadingLabel={getDisposalLoadingCopy(selectedPolicy, baseBranch)}
              disabled={Boolean(confirmDisabledReason) || submitting}
              disabledReason={confirmDisabledReason}
              onClick={() => {
                void handleExecuteDisposal();
              }}
              data-testid="disposal-confirm-btn"
            >
              确认交付
            </Button>
          ) : null}
        </div>
      </div>
    </ResponsiveOverlay>
  );
}
