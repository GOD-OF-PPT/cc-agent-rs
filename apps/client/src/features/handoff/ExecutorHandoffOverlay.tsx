import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import type {
  AppError,
  EffectiveSettings,
  EffortLevel,
  ExecutorTriple,
  HarnessKind,
  HostDoctorReport,
  ProjectSummary,
  QuotaHealth,
  QuotaSnapshotDto,
  TaskDetail,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
} from '../../design-system';
import {
  computeEffectiveQuotaHealth,
  effectiveQuotaUsagePct,
  normalizeChannelId,
  resolveQuotaRecoveryTarget,
} from '../quota';
import {
  getHarnessDisplayName,
  parseHarnessDoctorReadiness,
  resolveHarnessChannels,
  resolveHarnessModels,
} from '../tasks/taskValidation';
import './Handoff.css';

const ALL_HARNESSES: readonly HarnessKind[] = ['claude', 'agy', 'droid', 'codex'];
const INLINE_DELAY_MS = 150;
const STALLED_DELAY_MS = 5_000;

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

function defaultModelForHarness(
  harness: HarnessKind,
  doctorReport: HostDoctorReport | null,
  effectiveSettings: EffectiveSettings | null,
  currentTriple: ExecutorTriple,
): { modelId: string; effort: EffortLevel } {
  const groups = effectiveSettings?.equivalenceGroups ?? [];
  for (const group of groups) {
    const hasCurrent = group.members.some(
      (m) => m.harness === currentTriple.harness && m.modelId === currentTriple.modelId,
    );
    if (hasCurrent) {
      const peer = group.members.find((m) => m.harness === harness);
      if (peer) {
        return { modelId: peer.modelId, effort: peer.effort };
      }
    }
  }
  const options = resolveHarnessModels(doctorReport, harness);
  const first = options[0];
  if (first) {
    const effort: EffortLevel = first.supportedEfforts.includes('high')
      ? 'high'
      : (first.supportedEfforts[0] ?? 'high');
    return { modelId: first.canonicalId, effort };
  }
  if (harness === 'codex') return { modelId: 'gpt-6.2-sol', effort: 'xhigh' };
  if (harness === 'agy') return { modelId: 'claude-opus-5-5-high', effort: 'high' };
  if (harness === 'droid') return { modelId: 'claude-opus-5-5', effort: 'high' };
  return { modelId: 'claude-opus-5-5', effort: 'high' };
}

function quotaHealthLabel(health: QuotaHealth): string {
  if (health === 'exhausted') return '已耗尽';
  if (health === 'warning') return '预警';
  return '健康';
}

export interface ExecutorHandoffOverlayProps {
  open: boolean;
  onClose: () => void;
  anchorRef?: RefObject<HTMLElement | null>;
  task: TaskDetail;
  hostAlias: string;
  doctorReport: HostDoctorReport | null;
  quotas: readonly QuotaSnapshotDto[];
  effectiveSettings: EffectiveSettings | null;
  project: ProjectSummary | null;
  isOffline: boolean;
  isMobile: boolean;
  onOpenHostDoctor?: () => void;
  onOpenOfflineQueue?: () => void;
  onConfirmSwitch: (
    target: ExecutorTriple,
    channelId: string,
    enableSafeSwitchback: boolean,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean }>;
}

export function ExecutorHandoffOverlay({
  open,
  onClose,
  anchorRef,
  task,
  hostAlias,
  doctorReport,
  quotas,
  effectiveSettings,
  project,
  isOffline,
  isMobile,
  onOpenHostDoctor,
  onOpenOfflineQueue,
  onConfirmSwitch,
}: ExecutorHandoffOverlayProps) {
  const activeHarness = task.defaultTriple.harness;
  const activeChannel = normalizeChannelId(task.channelId);
  const warningThreshold = effectiveSettings?.quotaWarningPct ?? 80;
  const [snapshotNowMs, setSnapshotNowMs] = useState<number>(() => Date.now());

  const recommendation = useMemo(
    () =>
      resolveQuotaRecoveryTarget({
        currentTriple: task.defaultTriple,
        currentChannelId: activeChannel,
        trigger: 'rate_limit_exhausted',
        doctorReport,
        quotas,
        effectiveSettings,
        projectFallbackChain: project?.fallbackChain ?? [],
        nowMs: snapshotNowMs,
      }),
    [task.defaultTriple, activeChannel, doctorReport, quotas, effectiveSettings, project, snapshotNowMs],
  );

  const recommendedHarness: HarnessKind | null =
    recommendation.kind === 'switch_target' ? recommendation.target.harness : null;
  const recommendedTierKind =
    recommendation.kind === 'switch_target' ? recommendation.tier.kind : null;

  const harnessItems = useMemo(() => {
    return ALL_HARNESSES.map((harness) => {
      const readiness = parseHarnessDoctorReadiness(doctorReport, harness);
      const channels = resolveHarnessChannels(doctorReport, harness);
      const bestQuota = quotas
        .filter((q) => q.harness === harness)
        .map((q) => {
          const pct = effectiveQuotaUsagePct(q, snapshotNowMs);
          const health = computeEffectiveQuotaHealth(
            q.usagePct,
            q.health,
            warningThreshold,
            q.resetsAtMs ?? null,
            q.updatedAtMs,
            snapshotNowMs,
          );
          return { ...q, effectivePct: pct, effectiveHealth: health };
        })
        .sort((a, b) => a.effectivePct - b.effectivePct)[0] ?? null;

      const isEquivalencePeer = (effectiveSettings?.equivalenceGroups ?? []).some(
        (g) =>
          g.members.some(
            (m) =>
              m.harness === task.defaultTriple.harness &&
              m.modelId === task.defaultTriple.modelId,
          ) && g.members.some((m) => m.harness === harness && harness !== activeHarness),
      );

      const defaultPick = defaultModelForHarness(
        harness,
        doctorReport,
        effectiveSettings,
        task.defaultTriple,
      );

      return {
        harness,
        displayName: getHarnessDisplayName(harness),
        readiness,
        channels,
        bestQuota,
        isEquivalencePeer,
        defaultModelId: defaultPick.modelId,
        defaultEffort: defaultPick.effort,
      };
    });
  }, [doctorReport, quotas, effectiveSettings, task.defaultTriple, activeHarness, warningThreshold, snapshotNowMs]);

  const installedAlternativeCount = useMemo(() => {
    const otherInstalled = harnessItems.filter(
      (item) => item.harness !== activeHarness && item.readiness.installed,
    ).length;
    const sameHarnessChannels =
      harnessItems.find((item) => item.harness === activeHarness)?.channels.length ?? 1;
    return otherInstalled + (sameHarnessChannels >= 2 ? 1 : 0);
  }, [harnessItems, activeHarness]);

  const initialSelection = useMemo(() => {
    if (recommendation.kind === 'switch_target') {
      return {
        harness: recommendation.target.harness,
        modelId: recommendation.target.modelId,
        effort: recommendation.target.effort,
        channelId: recommendation.channelId,
      };
    }
    const firstReadyOther = harnessItems.find(
      (h) => h.harness !== activeHarness && h.readiness.ready,
    );
    if (firstReadyOther) {
      return {
        harness: firstReadyOther.harness,
        modelId: firstReadyOther.defaultModelId,
        effort: firstReadyOther.defaultEffort,
        channelId: firstReadyOther.channels[0]?.channelId ?? 'default',
      };
    }
    return {
      harness: activeHarness,
      modelId: task.defaultTriple.modelId,
      effort: task.defaultTriple.effort,
      channelId: activeChannel,
    };
  }, [recommendation, harnessItems, activeHarness, task.defaultTriple, activeChannel]);

  const [selectedHarness, setSelectedHarness] = useState<HarnessKind>(initialSelection.harness);
  const [selectedModelId, setSelectedModelId] = useState<string>(initialSelection.modelId);
  const [selectedEffort, setSelectedEffort] = useState<EffortLevel>(initialSelection.effort);
  const [selectedChannelId, setSelectedChannelId] = useState<string>(initialSelection.channelId);
  const [enableSafeSwitchback, setEnableSafeSwitchback] = useState<boolean>(true);
  const [phase, setPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [offlineQueuedNotice, setOfflineQueuedNotice] = useState<string | null>(null);

  const attemptSeqRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);
  const initializedKeyRef = useRef<string | null>(null);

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
    if (!open) {
      initializedKeyRef.current = null;
      attemptSeqRef.current += 1;
      clearTimers();
      setPhase('idle');
      setSubmitError(null);
      setOfflineQueuedNotice(null);
      return;
    }
    const scopeKey = `${task.hostId}:${task.taskId}`;
    if (initializedKeyRef.current === scopeKey) {
      return;
    }
    initializedKeyRef.current = scopeKey;
    attemptSeqRef.current += 1;
    clearTimers();
    setSnapshotNowMs(Date.now());
    setSelectedHarness(initialSelection.harness);
    setSelectedModelId(initialSelection.modelId);
    setSelectedEffort(initialSelection.effort);
    setSelectedChannelId(initialSelection.channelId);
    setSubmitError(null);
    setOfflineQueuedNotice(null);
    setPhase('idle');
  }, [open, task.hostId, task.taskId, initialSelection, clearTimers]);

  useEffect(
    () => () => {
      attemptSeqRef.current += 1;
      clearTimers();
    },
    [clearTimers],
  );

  const selectedEntry =
    harnessItems.find((h) => h.harness === selectedHarness) ?? harnessItems[0]!;
  const availableModels = useMemo(
    () => resolveHarnessModels(doctorReport, selectedHarness),
    [doctorReport, selectedHarness],
  );
  const isCrossHarness = selectedHarness !== activeHarness;
  const isSameAsActive =
    selectedHarness === activeHarness &&
    selectedModelId === task.defaultTriple.modelId &&
    normalizeChannelId(selectedChannelId) === activeChannel;
  const isTerminalTask = task.status === 'completed' || task.status === 'cancelled';
  const hasPendingApprovals = (task.pendingApprovalCount ?? 0) > 0;

  const confirmDisabledReason = isTerminalTask
    ? '已完结任务不可切换执行器'
    : hasPendingApprovals
      ? '请先处理当前待决权限审批，再执行跨执行器热切换'
      : !selectedEntry.readiness.ready
        ? !selectedEntry.readiness.installed
          ? `${selectedEntry.displayName} 未安装，请先在环境体检中安装`
          : `${selectedEntry.displayName} 需重新登录后方可切换`
        : isSameAsActive
          ? '当前已处于所选执行器与通道'
          : undefined;

  const handleSelectHarness = (harness: HarnessKind) => {
    const entry = harnessItems.find((h) => h.harness === harness);
    if (!entry) return;
    setSelectedHarness(harness);
    setSelectedModelId(entry.defaultModelId);
    setSelectedEffort(entry.defaultEffort);
    setSelectedChannelId(entry.channels[0]?.channelId ?? 'default');
    setSubmitError(null);
  };

  const executeSwitch = useCallback(
    async (preferOfflineMailbox = false) => {
      const seq = ++attemptSeqRef.current;
      clearTimers();
      setSubmitError(null);
      setOfflineQueuedNotice(null);
      setPhase('silent');

      inlineTimerRef.current = window.setTimeout(() => {
        inlineTimerRef.current = null;
        if (attemptSeqRef.current === seq) {
          setPhase('inline');
        }
      }, INLINE_DELAY_MS);
      stalledTimerRef.current = window.setTimeout(() => {
        stalledTimerRef.current = null;
        if (attemptSeqRef.current === seq) {
          setPhase('stalled');
        }
      }, STALLED_DELAY_MS);

      const target: ExecutorTriple = {
        harness: selectedHarness,
        modelId: selectedModelId,
        effort: selectedEffort,
      };
      const nextChannel = normalizeChannelId(selectedChannelId);
      const shouldArmSwitchback = isCrossHarness && enableSafeSwitchback;

      try {
        const res = await onConfirmSwitch(target, nextChannel, shouldArmSwitchback, {
          preferOfflineMailbox,
        });
        if (attemptSeqRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        if (res.queuedOffline) {
          setOfflineQueuedNotice('宿主机离线，切换执行器指令已加密暂存至离线信箱');
          return;
        }
        onClose();
      } catch (err) {
        if (attemptSeqRef.current !== seq) return;
        clearTimers();
        setPhase('idle');
        setSubmitError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'HANDOFF_ARTIFACT_FAILED',
                hostId: hostAlias,
                harness: activeHarness,
                summary: '跨执行器交接包生成失败，已安全保持原执行器会话不变',
                recovery: { kind: 'retry_handoff_switch', label: '重试切换' },
              },
        );
      }
    },
    [
      clearTimers,
      selectedHarness,
      selectedModelId,
      selectedEffort,
      selectedChannelId,
      isCrossHarness,
      enableSafeSwitchback,
      onConfirmSwitch,
      onClose,
      hostAlias,
      activeHarness,
    ],
  );

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="跨执行器无损接力"
      altitude="overlay"
      desktopVariant="popover"
      anchorRef={anchorRef}
      data-testid={isMobile ? 'task-header-handoff-sheet' : 'task-header-handoff-popover'}
    >
      <div className="cc-handoff-overlay-body" data-testid="handoff-overlay-body">
        {installedAlternativeCount === 0 ? (
          onOpenHostDoctor ? (
            <EmptyState
              title="暂无可切换的备选执行器"
              description="当前宿主机仅检测到 1 个可用执行器，安装其他 CLI 后即可跨执行器无损接力"
              actionLabel="打开环境体检"
              onAction={() => {
                onClose();
                onOpenHostDoctor();
              }}
              data-testid="handoff-empty-state"
            />
          ) : (
            <EmptyState
              title="暂无可切换的备选执行器"
              description="当前宿主机仅检测到 1 个可用执行器，安装其他 CLI 后即可跨执行器无损接力"
              data-testid="handoff-empty-state"
            />
          )
        ) : (
          <>
            <div className="cc-handoff-disclosure" data-testid="handoff-boundary-disclosure">
              原 CLI 私有内部思维链/缓存不迁移，工作区源码、交接摘要与技能血统 100% 保留
            </div>

            <div
              className="cc-handoff-harness-list"
              role="listbox"
              aria-label="选择目标执行器"
              data-testid="handoff-harness-list"
            >
              {harnessItems.map((item) => {
                const isSelected = item.harness === selectedHarness;
                const isCurrent = item.harness === activeHarness;
                const isRecommended = item.harness === recommendedHarness;
                const disabled = !item.readiness.ready;
                const dotClass = item.bestQuota
                  ? `cc-handoff-quota-dot cc-handoff-quota-dot--${item.bestQuota.effectiveHealth}`
                  : 'cc-handoff-quota-dot';
                const quotaText = item.bestQuota
                  ? `${Math.round(item.bestQuota.effectivePct)}% · ${quotaHealthLabel(item.bestQuota.effectiveHealth)}`
                  : '未采样';

                return (
                  <Button
                    key={item.harness}
                    variant="secondary"
                    size={isMobile ? 'md' : 'sm'}
                    role="option"
                    aria-selected={isSelected}
                    disabled={disabled}
                    disabledReason={
                      !item.readiness.installed
                        ? '宿主机未安装该 CLI'
                        : !item.readiness.ready
                          ? '需先重新登录订阅'
                          : undefined
                    }
                    className={`cc-handoff-harness-option${
                      isSelected ? ' cc-handoff-harness-option--selected' : ''
                    }${disabled ? ' cc-handoff-harness-option--disabled' : ''}`}
                    onClick={() => handleSelectHarness(item.harness)}
                    data-testid={`handoff-harness-opt-${item.harness}`}
                  >
                    <span className="cc-handoff-option-head">
                      <span className="cc-handoff-option-title">
                        <span translate="no">{item.displayName}</span>
                        {isCurrent ? <Badge tone="neutral">当前</Badge> : null}
                        {isRecommended && recommendedTierKind === 'equivalence_group' ? (
                          <Badge tone="accent">同等价组推荐</Badge>
                        ) : item.isEquivalencePeer ? (
                          <Badge tone="accent">同等价组</Badge>
                        ) : isRecommended && recommendedTierKind === 'project_fallback_chain' ? (
                          <Badge tone="warning">降级链推荐</Badge>
                        ) : null}
                      </span>
                      <span className="cc-handoff-quota-pill">
                        <span className={dotClass} aria-hidden="true" />
                        <span>{quotaText}</span>
                      </span>
                    </span>
                    <span className="cc-handoff-option-meta">
                      <span className="cc-handoff-option-model" translate="no">
                        <MiddleTruncate text={item.defaultModelId} />
                      </span>
                      <span className="cc-tabular">
                        {!item.readiness.installed
                          ? '未安装'
                          : !item.readiness.ready
                            ? '需重新登录'
                            : item.channels.length >= 2
                              ? `${item.channels.length} 个订阅池通道`
                              : '同 Worktree 新会话'}
                      </span>
                    </span>
                  </Button>
                );
              })}
            </div>

            <div className="cc-handoff-subcontrols">
              {availableModels.length > 0 ? (
                <label className="cc-handoff-subcontrol-row">
                  <span className="cc-handoff-subcontrol-label">目标模型</span>
                  <select
                    className="cc-handoff-select"
                    translate="no"
                    value={selectedModelId}
                    onChange={(e) => setSelectedModelId(e.target.value)}
                    data-testid="handoff-model-select"
                  >
                    {!availableModels.some((m) => m.canonicalId === selectedModelId) ? (
                      <option value={selectedModelId}>{selectedModelId}</option>
                    ) : null}
                    {availableModels.map((m) => (
                      <option key={m.canonicalId} value={m.canonicalId}>
                        {m.canonicalId}
                      </option>
                    ))}
                  </select>
                </label>
              ) : null}

              {selectedEntry.channels.length >= 2 ? (
                <label className="cc-handoff-subcontrol-row">
                  <span className="cc-handoff-subcontrol-label">订阅池通道</span>
                  <select
                    className="cc-handoff-select"
                    translate="no"
                    value={selectedChannelId}
                    onChange={(e) => setSelectedChannelId(e.target.value)}
                    data-testid="handoff-channel-select"
                  >
                    {selectedEntry.channels.map((ch) => (
                      <option key={ch.channelId} value={ch.channelId}>
                        {ch.channelId}
                      </option>
                    ))}
                  </select>
                </label>
              ) : null}
            </div>

            {isCrossHarness ? (
              <Button
                variant="secondary"
                size={isMobile ? 'md' : 'sm'}
                role="switch"
                aria-checked={enableSafeSwitchback}
                className={`cc-handoff-switchback-toggle${
                  enableSafeSwitchback ? ' cc-handoff-switchback-toggle--on' : ''
                }`}
                onClick={() => setEnableSafeSwitchback((v) => !v)}
                data-testid="handoff-safe-switchback-checkbox"
              >
                <span
                  className={`cc-handoff-switchback-indicator${
                    enableSafeSwitchback ? ' cc-handoff-switchback-indicator--on' : ''
                  }`}
                  aria-hidden="true"
                >
                  {enableSafeSwitchback ? '✓' : ''}
                </span>
                <span className="cc-handoff-switchback-copy">
                  <span className="cc-handoff-switchback-title">
                    首选额度恢复后，在安全点自动切回
                  </span>
                  <span className="cc-handoff-switchback-hint">
                    仅在当前轮次落定且无待决审批时自动反向接力，绝不中途打断
                  </span>
                </span>
              </Button>
            ) : null}

            {phase === 'inline' ? (
              <div
                className="cc-handoff-status-bar"
                role="status"
                data-testid="handoff-loading-inline"
              >
                正在提取权威 /handoff 交接包并校验工作区文件…
              </div>
            ) : null}

            {phase === 'stalled' ? (
              <div
                className="cc-handoff-status-bar cc-handoff-status-bar--stalled"
                role="alert"
                data-testid="handoff-loading-stalled"
              >
                <span>提取交接包并切换执行器响应较慢（已等待 5s）</span>
                <div className="cc-handoff-status-actions">
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={() => {
                      void executeSwitch(true);
                    }}
                    data-testid="handoff-stalled-queue-offline"
                  >
                    转入离线密文信箱排队
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => {
                      attemptSeqRef.current += 1;
                      clearTimers();
                      setPhase('idle');
                    }}
                    data-testid="handoff-stalled-cancel"
                  >
                    取消保持原会话
                  </Button>
                </div>
              </div>
            ) : null}

            {offlineQueuedNotice ? (
              <div
                className="cc-handoff-status-bar"
                role="status"
                data-testid="handoff-offline-queued-notice"
              >
                <span>{offlineQueuedNotice}</span>
                {onOpenOfflineQueue ? (
                  <div className="cc-handoff-status-actions">
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => {
                        onClose();
                        onOpenOfflineQueue();
                      }}
                      data-testid="handoff-open-offline-queue-btn"
                    >
                      管理离线队列
                    </Button>
                  </div>
                ) : null}
              </div>
            ) : null}

            {submitError ? (
              <ErrorBanner
                stacked
                hostLabel={submitError.hostId ?? hostAlias}
                harness={submitError.harness ?? activeHarness}
                summary={submitError.summary}
                recoveryLabel={submitError.recovery.label || '重试切换'}
                onRecover={() => {
                  void executeSwitch(isOffline);
                }}
                data-testid="handoff-submit-error-banner"
                data-error-code={submitError.code}
              />
            ) : null}

            <div className="cc-handoff-footer">
              <Button
                variant="primary"
                size={isMobile ? 'md' : 'sm'}
                className="cc-handoff-confirm-btn"
                loading={phase === 'silent' || phase === 'inline'}
                loadingDelayMs={150}
                loadingLabel="正在提取权威 /handoff 交接包并校验工作区文件…"
                disabled={Boolean(confirmDisabledReason) || phase !== 'idle'}
                disabledReason={confirmDisabledReason}
                onClick={() => {
                  void executeSwitch(isOffline);
                }}
                data-testid="handoff-confirm-btn"
              >
                {isOffline ? '加密暂存切换指令' : '确认无损切换'}
              </Button>
            </div>
          </>
        )}
      </div>
    </ResponsiveOverlay>
  );
}
