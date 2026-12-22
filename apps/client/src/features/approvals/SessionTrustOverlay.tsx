import { useCallback, useEffect, useState, type RefObject } from 'react';
import type { AppError, SessionTrustRule } from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  ResponsiveOverlay,
} from '../../design-system';
import './Approvals.css';

export interface SessionTrustOverlayProps {
  open: boolean;
  onClose: () => void;
  anchorRef?: RefObject<HTMLElement | null>;
  hostAlias: string;
  rules: readonly SessionTrustRule[];
  onRevokeRule: (ruleId: string | null) => Promise<void>;
}

/**
 * Popover (Desktop) / Bottom Sheet (iOS PWA) listing active task-scoped temporary
 * session trust rules with single-row `×` revoke and `[全部撤销]` (`FD-3` §3.2 / `S-13` §二 State 1).
 */
export function SessionTrustOverlay({
  open,
  onClose,
  anchorRef,
  hostAlias,
  rules,
  onRevokeRule,
}: SessionTrustOverlayProps) {
  const [revokingId, setRevokingId] = useState<string | 'all' | null>(null);
  const [showSingleRevokingCopy, setShowSingleRevokingCopy] = useState(false);
  const [revokeError, setRevokeError] = useState<AppError | null>(null);

  // `> 150 ms` explicit progress copy for single-row `×` revocation (`S-13` §二 State 4)
  useEffect(() => {
    if (revokingId === null || revokingId === 'all') {
      setShowSingleRevokingCopy(false);
      return;
    }
    const timer = window.setTimeout(() => {
      setShowSingleRevokingCopy(true);
    }, 150);
    return () => window.clearTimeout(timer);
  }, [revokingId]);

  const handleRevoke = useCallback(
    async (ruleId: string | null) => {
      if (revokingId !== null) return;
      setRevokeError(null);
      setRevokingId(ruleId ?? 'all');
      try {
        await onRevokeRule(ruleId);
      } catch (err) {
        const appErr: AppError =
          typeof err === 'object' && err !== null && 'code' in err && 'summary' in err
            ? (err as AppError)
            : {
                code: 'INTERNAL_ERROR',
                hostId: hostAlias,
                harness: null,
                summary: '撤销临时信任规则失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试撤销' },
              };
        setRevokeError(appErr);
      } finally {
        setRevokingId(null);
      }
    },
    [hostAlias, onRevokeRule, revokingId],
  );

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="本会话临时信任规则"
      altitude="popover"
      desktopVariant="popover"
      anchorRef={anchorRef}
      data-testid="session-trust-overlay"
    >
      <div className="cc-trust-overlay-body">
        {revokeError ? (
          <ErrorBanner
            summary={revokeError.summary}
            hostLabel={revokeError.hostId ?? hostAlias}
            recoveryLabel={revokeError.recovery.label || '重试撤销'}
            onRecover={() => setRevokeError(null)}
            data-testid="session-trust-error-banner"
          />
        ) : null}

        {rules.length === 0 ? (
          <EmptyState
            title="当前任务没有临时信任规则。"
            description="在审批卡点击「本会话信任」后，规则会显示在此处并可随时撤销。"
            data-testid="session-trust-empty"
          />
        ) : (
          <>
            <div className="cc-trust-rule-list" role="list" data-testid="session-trust-rule-list">
              {rules.map((rule) => {
                const isBusy = revokingId === rule.ruleId || revokingId === 'all';
                return (
                  <div
                    key={rule.ruleId}
                    role="listitem"
                    className="cc-trust-rule-row"
                    data-testid={`session-trust-rule-${rule.ruleId}`}
                  >
                    <div className="cc-trust-rule-info">
                      <span className="cc-trust-rule-pattern" translate="no">
                        {rule.pattern}
                      </span>
                      <Badge tone="neutral">
                        {rule.kind === 'file_edit_worktree' ? '工作区文件' : 'Shell 前缀'}
                      </Badge>
                    </div>
                    <IconButton
                      ariaLabel={`撤销信任 ${rule.pattern}`}
                      disabled={isBusy}
                      onClick={() => {
                        void handleRevoke(rule.ruleId);
                      }}
                      data-testid={`session-trust-revoke-${rule.ruleId}`}
                    >
                      <span aria-hidden="true">×</span>
                    </IconButton>
                  </div>
                );
              })}
            </div>

            {showSingleRevokingCopy ? (
              <div
                className="cc-trust-revoking-status"
                role="status"
                data-testid="session-trust-revoking-status"
              >
                正在撤销临时信任…
              </div>
            ) : null}

            <div className="cc-trust-overlay-footer">
              <Button
                variant="danger"
                size="sm"
                loading={revokingId === 'all'}
                loadingDelayMs={150}
                loadingLabel="正在撤销临时信任…"
                disabled={revokingId !== null}
                onClick={() => {
                  void handleRevoke(null);
                }}
                data-testid="session-trust-revoke-all-btn"
              >
                全部撤销
              </Button>
            </div>
          </>
        )}
      </div>
    </ResponsiveOverlay>
  );
}
