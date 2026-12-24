import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AppError,
  HarnessKind,
  OfflineQueueItem,
  RoleSlot,
  SupervisorEscalationDto,
  SupervisorTrigger,
} from '../../bridge/generated';
import { Badge, Button, ErrorBanner } from '../../design-system';
import {
  formatHarnessShortLabel,
  formatTeamRoleShort,
  getHarnessBadgeTone,
  isStructuredAppError,
} from './teamValidation';
import './Team.css';

export type EscalationActionKind = 'steer' | 'pause' | 'acknowledge';
export type EscalationSubmitPhase = 'idle' | 'silent' | 'inline' | 'slow';

export interface ResolveEscalationRequest {
  escalationId: string;
  steerPrompt: string | null;
  pauseTask: boolean;
  actionKind: EscalationActionKind;
  preferOfflineMailbox?: boolean;
}

export interface SupervisorEscalationBannerProps {
  hostId: string;
  hostAlias: string;
  taskId: string;
  harness: HarnessKind;
  escalation: SupervisorEscalationDto;
  isTaskTerminal: boolean;
  isOffline: boolean;
  isMobile: boolean;
  offlineQueueItem: OfflineQueueItem | null;
  onResolve: (
    req: ResolveEscalationRequest,
  ) => Promise<{ clientCmdId: string; queuedOffline: boolean }>;
  onRevokeOfflineCmd?: (clientCmdId: string) => Promise<void> | void;
}

function formatTriggerHeadlineLabel(trigger: SupervisorTrigger): string {
  switch (trigger) {
    case 'stall20m':
      return '20 分钟无进展';
    case 'periodic15m':
      return '15 分钟增量巡检';
    case 'event':
      return '关键事件触发';
  }
}

function formatActionStageCopy(kind: EscalationActionKind): string {
  switch (kind) {
    case 'steer':
      return '正在采纳建议并注入执行引导…';
    case 'pause':
      return '正在暂停任务并移交人工介入…';
    case 'acknowledge':
      return '正在确认告警状态…';
  }
}

function formatRaisedByLabel(role: RoleSlot | null | undefined): string {
  if (!role) return 'Supervisor';
  if (role === 'supervisor') return 'Supervisor';
  if (role === 'orchestrator') return 'Orchestrator';
  return formatTeamRoleShort(role);
}

/**
 * Sticky `--z-hud` top escalation alert banner (`S-26` §二/§三/§四).
 *
 * Security & UX invariants:
 * - Solid elevated surface with `3px` `--status-danger` left accent bar (zero `backdrop-filter`).
 * - `Esc` NEVER dismisses an unacknowledged urgent escalation and NEVER interrupts a running turn.
 * - `[采纳建议注入引导]` sends `ResolveSupervisorEscalation { steer_prompt }` without altering the user's
 *   unsent Composer draft (`CS-07`).
 * - Full 3-tier latency envelope (`0-150ms` silent / `150ms-5s` inline copy / `>5s` dual escape hatch)
 *   + `Offline-Queued` state with `[撤回]` + stacked `<ErrorBanner />` recovery.
 */
export function SupervisorEscalationBanner({
  hostId,
  hostAlias,
  taskId,
  harness,
  escalation,
  isTaskTerminal,
  isOffline,
  isMobile,
  offlineQueueItem,
  onResolve,
  onRevokeOfflineCmd,
}: SupervisorEscalationBannerProps) {
  const scopeKey = `${hostId}:${taskId}:${escalation.escalationId}`;
  const [submitPhase, setSubmitPhase] = useState<EscalationSubmitPhase>('idle');
  const [activeAction, setActiveAction] = useState<EscalationActionKind | null>(null);
  const [submitError, setSubmitError] = useState<AppError | null>(null);
  const [lastFailedReq, setLastFailedReq] = useState<ResolveEscalationRequest | null>(null);
  const [revokingOffline, setRevokingOffline] = useState(false);

  const attemptRef = useRef(0);
  const inlineTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);
  const prevScopeRef = useRef(scopeKey);

  const clearTimers = useCallback(() => {
    if (typeof window === 'undefined') return;
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
    if (slowTimerRef.current !== null) {
      window.clearTimeout(slowTimerRef.current);
      slowTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      clearTimers();
    };
  }, [clearTimers]);

  useEffect(() => {
    if (prevScopeRef.current !== scopeKey) {
      prevScopeRef.current = scopeKey;
      attemptRef.current += 1;
      clearTimers();
      setSubmitPhase('idle');
      setActiveAction(null);
      setSubmitError(null);
      setLastFailedReq(null);
      setRevokingOffline(false);
    }
  }, [scopeKey, clearTimers]);

  const runResolve = useCallback(
    async (req: ResolveEscalationRequest) => {
      const seq = ++attemptRef.current;
      clearTimers();
      setActiveAction(req.actionKind);
      setSubmitPhase('silent');
      setSubmitError(null);
      setLastFailedReq(req);

      if (typeof window !== 'undefined') {
        inlineTimerRef.current = window.setTimeout(() => {
          if (attemptRef.current === seq) {
            setSubmitPhase('inline');
          }
        }, 150);
        slowTimerRef.current = window.setTimeout(() => {
          if (attemptRef.current === seq) {
            setSubmitPhase('slow');
          }
        }, 5_000);
      }

      try {
        await onResolve(req);
        if (attemptRef.current !== seq) return;
        clearTimers();
        setSubmitPhase('idle');
        setActiveAction(null);
        setSubmitError(null);
      } catch (err) {
        if (attemptRef.current !== seq) return;
        clearTimers();
        setSubmitPhase('idle');
        setActiveAction(null);
        if (isStructuredAppError(err)) {
          setSubmitError(err);
        } else {
          setSubmitError({
            code: 'INTERNAL_ERROR',
            hostId: hostAlias,
            harness,
            summary: '处置监督升级告警失败，已保留告警条与原任务态',
            recovery: { kind: 'retry_operation', label: '重试操作' },
          });
        }
      }
    },
    [clearTimers, harness, hostAlias, onResolve],
  );

  const handleCancelSlow = useCallback(() => {
    attemptRef.current += 1;
    clearTimers();
    setSubmitPhase('idle');
    setActiveAction(null);
  }, [clearTimers]);

  const handleQueueSlowOffline = useCallback(() => {
    if (!lastFailedReq) return;
    void runResolve({ ...lastFailedReq, preferOfflineMailbox: true });
  }, [lastFailedReq, runResolve]);

  const handleRevokeOffline = useCallback(async () => {
    if (!offlineQueueItem || !onRevokeOfflineCmd || revokingOffline) return;
    setRevokingOffline(true);
    try {
      await onRevokeOfflineCmd(offlineQueueItem.clientCmdId);
    } finally {
      setRevokingOffline(false);
    }
  }, [offlineQueueItem, onRevokeOfflineCmd, revokingOffline]);

  const isBusy = submitPhase !== 'idle';
  const suggestedAction = escalation.suggestedAction?.trim() || null;
  const triggerHeadline = formatTriggerHeadlineLabel(escalation.trigger);
  const raisedByText = formatRaisedByLabel(escalation.raisedBy);
  const isCritical = escalation.severity === 'critical';
  const terminalDisabledReason = isTaskTerminal
    ? '当前任务已结束，无需再处置历史升级告警'
    : undefined;
  const offlineQueuedReason = offlineQueueItem
    ? '已有告警处置指令在离线密文信箱排队，可先撤回再重新选择'
    : undefined;
  const commonDisabledReason = terminalDisabledReason ?? offlineQueuedReason;

  return (
    <section
      className={`cc-supervisor-escalation-banner${
        isCritical
          ? ' cc-supervisor-escalation-banner--critical'
          : ' cc-supervisor-escalation-banner--warning'
      }`}
      role="alert"
      aria-live="assertive"
      aria-label="监督者升级告警横幅"
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation();
        }
      }}
      data-testid="supervisor-escalation-banner"
      data-escalation-id={escalation.escalationId}
    >
      <div className="cc-supervisor-escalation-head">
        <div className="cc-supervisor-escalation-badges">
          <Badge tone={isCritical ? 'danger' : 'warning'} dot pulse={isCritical}>
            {isCritical ? '紧急升级告警' : '监督预警'}
          </Badge>
          <Badge tone="neutral">{triggerHeadline}</Badge>
          <Badge tone="neutral">
            <span translate="no">{`Host · ${hostAlias}`}</span>
          </Badge>
          <Badge tone={getHarnessBadgeTone(harness)}>
            <span translate="no">{formatHarnessShortLabel(harness)}</span>
          </Badge>
          <Badge tone="accent">
            <span translate="no">{`发起：${raisedByText}`}</span>
          </Badge>
        </div>
      </div>

      <p
        className="cc-supervisor-escalation-summary"
        data-testid="supervisor-escalation-summary"
      >
        {`监督者升级告警（${triggerHeadline}）：${escalation.summary}`}
      </p>

      {suggestedAction ? (
        <div
          className="cc-supervisor-escalation-suggestion"
          data-testid="supervisor-escalation-suggestion"
        >
          <span className="cc-supervisor-escalation-suggestion-label">建议操作：</span>
          <span>{suggestedAction}</span>
        </div>
      ) : null}

      {offlineQueueItem ? (
        <div
          className="cc-supervisor-escalation-offline-bar"
          role="status"
          data-testid="supervisor-escalation-offline-queued"
        >
          <div className="cc-supervisor-escalation-offline-copy">
            <Badge tone="warning" dot>
              离线信箱排队中
            </Badge>
            <span>宿主机离线，告警处置指令已加密暂存至离线信箱</span>
          </div>
          {onRevokeOfflineCmd ? (
            <Button
              variant="secondary"
              size="sm"
              loading={revokingOffline}
              loadingDelayMs={150}
              loadingLabel="正在撤回…"
              disabled={revokingOffline}
              onClick={() => {
                void handleRevokeOffline();
              }}
              data-testid="supervisor-escalation-offline-revoke-btn"
            >
              撤回
            </Button>
          ) : null}
        </div>
      ) : null}

      {submitPhase === 'inline' && activeAction ? (
        <div
          className="cc-team-status-bar"
          role="status"
          data-testid="supervisor-escalation-progress-inline"
        >
          <span>{formatActionStageCopy(activeAction)}</span>
        </div>
      ) : null}

      {submitPhase === 'slow' && activeAction ? (
        <div
          className="cc-team-status-bar"
          role="alert"
          data-testid="supervisor-escalation-slow-escape"
        >
          <span>{`${formatActionStageCopy(activeAction)}响应较慢（已等待 5s）`}</span>
          <div className="cc-supervisor-escalation-slow-actions">
            <Button
              variant="primary"
              size="sm"
              onClick={handleQueueSlowOffline}
              data-testid="supervisor-escalation-slow-offline-btn"
            >
              转入离线密文信箱排队
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelSlow}
              data-testid="supervisor-escalation-slow-cancel-btn"
            >
              取消并恢复
            </Button>
          </div>
        </div>
      ) : null}

      {submitError ? (
        <ErrorBanner
          stacked
          summary={submitError.summary}
          hostLabel={submitError.hostId ?? hostAlias}
          harness={submitError.harness ?? harness}
          recoveryLabel={submitError.recovery.label || '重试操作'}
          onRecover={() => {
            if (lastFailedReq) {
              void runResolve(lastFailedReq);
            } else {
              setSubmitError(null);
            }
          }}
          data-testid="supervisor-escalation-error-banner"
        />
      ) : null}

      <div className="cc-supervisor-escalation-actions">
        {suggestedAction ? (
          <div className="cc-supervisor-escalation-primary-slot">
            <Button
              variant="primary"
              size={isMobile ? 'md' : 'sm'}
              className="cc-supervisor-escalation-primary-btn"
              loading={isBusy && activeAction === 'steer'}
              loadingDelayMs={150}
              disabled={isBusy || Boolean(commonDisabledReason)}
              disabledReason={commonDisabledReason}
              onClick={() => {
                void runResolve({
                  escalationId: escalation.escalationId,
                  steerPrompt: suggestedAction,
                  pauseTask: false,
                  actionKind: 'steer',
                  preferOfflineMailbox: isOffline,
                });
              }}
              data-testid="supervisor-escalation-adopt-steer-btn"
            >
              采纳建议注入引导
            </Button>
          </div>
        ) : null}
        <Button
          variant="secondary"
          size={isMobile ? 'md' : 'sm'}
          className="cc-supervisor-escalation-action-btn"
          loading={isBusy && activeAction === 'pause'}
          loadingDelayMs={150}
          disabled={isBusy || Boolean(commonDisabledReason)}
          disabledReason={suggestedAction ? undefined : commonDisabledReason}
          onClick={() => {
            void runResolve({
              escalationId: escalation.escalationId,
              steerPrompt: null,
              pauseTask: true,
              actionKind: 'pause',
              preferOfflineMailbox: isOffline,
            });
          }}
          data-testid="supervisor-escalation-pause-task-btn"
        >
          暂停任务人工介入
        </Button>
        <Button
          variant="ghost"
          size={isMobile ? 'md' : 'sm'}
          className="cc-supervisor-escalation-action-btn"
          loading={isBusy && activeAction === 'acknowledge'}
          loadingDelayMs={150}
          disabled={isBusy || Boolean(commonDisabledReason)}
          onClick={() => {
            void runResolve({
              escalationId: escalation.escalationId,
              steerPrompt: null,
              pauseTask: false,
              actionKind: 'acknowledge',
              preferOfflineMailbox: isOffline,
            });
          }}
          data-testid="supervisor-escalation-ack-btn"
        >
          标记已知晓
        </Button>
      </div>
    </section>
  );
}
