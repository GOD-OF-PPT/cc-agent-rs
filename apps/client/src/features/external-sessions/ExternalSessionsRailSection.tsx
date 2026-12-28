import { memo, useEffect, useMemo, useRef, useState } from 'react';
import type { AppError, ExternalSessionSummary } from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  MiddleTruncate,
  VirtualList,
} from '../../design-system';
import { getHarnessBadgeTone, getHarnessDisplayName } from '../tasks/taskValidation';
import './ExternalSessions.css';

export function formatExternalByteSize(byteLen: number): string {
  if (!Number.isFinite(byteLen) || byteLen <= 0) return '0 B';
  if (byteLen < 1024) return `${Math.round(byteLen)} B`;
  if (byteLen < 1024 * 1024) return `${(byteLen / 1024).toFixed(1)} KiB`;
  return `${(byteLen / (1024 * 1024)).toFixed(2)} MiB`;
}

export function formatExternalRelativeTime(updatedAtMs: number, nowMs: number): string {
  const diffSec = Math.max(0, Math.floor((nowMs - updatedAtMs) / 1000));
  if (diffSec < 60) return '刚刚';
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin} 分钟前`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr} 小时前`;
  const diffDay = Math.floor(diffHr / 24);
  return `${diffDay} 天前`;
}

export function extractExternalRepoName(repoPath: string): string {
  const clean = repoPath.replace(/\\/g, '/').replace(/\/+$/, '');
  const parts = clean.split('/').filter(Boolean);
  return parts[parts.length - 1] ?? (clean || '本地工作区');
}

export interface ExternalSessionsRailSectionProps {
  hostId?: string;
  hostAlias: string;
  sessions: readonly ExternalSessionSummary[];
  scanPhase: 'idle' | 'silent' | 'inline' | 'stalled';
  scanError: AppError | null;
  isOffline: boolean;
  selectedExternalId?: string | null;
  onRefreshScan: () => void;
  onCancelScan: () => void;
  onSelectSession: (session: ExternalSessionSummary) => void;
  onReconnectHost?: () => void;
}

const VIRTUALIZE_THRESHOLD = 50;

export const ExternalSessionsRailSection = memo(function ExternalSessionsRailSection({
  hostId,
  hostAlias,
  sessions,
  scanPhase,
  scanError,
  isOffline,
  selectedExternalId = null,
  onRefreshScan,
  onCancelScan,
  onSelectSession,
  onReconnectHost,
}: ExternalSessionsRailSectionProps) {
  const [expanded, setExpanded] = useState(sessions.length > 0);
  const userToggledRef = useRef(false);
  const sessionsLenRef = useRef(sessions.length);
  sessionsLenRef.current = sessions.length;
  const nowMs = useMemo(() => Date.now(), [sessions]);

  // CS-07: Reset local collapsible state cleanly when switching hosts so Host A never leaks into Host B
  useEffect(() => {
    userToggledRef.current = false;
    setExpanded(sessionsLenRef.current > 0);
  }, [hostId]);

  useEffect(() => {
    if (!userToggledRef.current && sessions.length > 0) {
      setExpanded(true);
    }
  }, [sessions.length]);

  useEffect(() => {
    if (scanPhase === 'inline' || scanPhase === 'stalled') {
      setExpanded(true);
    }
  }, [scanPhase]);

  return (
    <section
      className="cc-ext-rail-section"
      aria-label="外部会话"
      data-testid="external-sessions-section"
    >
      <div className="cc-ext-rail-head">
        <Button
          variant="ghost"
          size="sm"
          className="cc-ext-rail-toggle"
          aria-expanded={expanded}
          onClick={() => {
            userToggledRef.current = true;
            setExpanded((prev) => !prev);
          }}
          data-testid="external-sessions-toggle"
        >
          <span
            className={`cc-ext-rail-chevron${expanded ? ' cc-ext-rail-chevron--open' : ''}`}
            aria-hidden="true"
          >
            ▸
          </span>
          <span className="cc-ext-rail-title">外部会话</span>
          {sessions.length > 0 ? (
            <Badge tone="neutral" numeric data-testid="external-sessions-count-badge">
              {sessions.length}
            </Badge>
          ) : null}
          {isOffline && sessions.length > 0 ? (
            <Badge tone="warning" data-testid="external-sessions-offline-cache-badge">
              离线缓存
            </Badge>
          ) : null}
        </Button>

        <IconButton
          ariaLabel={
            isOffline ? '宿主机离线，暂无法刷新扫描外部会话' : '刷新扫描外部会话'
          }
          disabled={isOffline || scanPhase !== 'idle'}
          onClick={() => {
            setExpanded(true);
            onRefreshScan();
          }}
          data-testid="external-sessions-refresh-btn"
        >
          <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path
              d="M13.25 8A5.25 5.25 0 1 1 11.7 4.28M13.25 3.25V5.75H10.75"
              stroke="currentColor"
              strokeWidth="1.35"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </IconButton>
      </div>

      {expanded ? (
        <>
          {scanPhase === 'inline' ? (
            <div
              className="cc-ext-rail-status"
              role="status"
              data-testid="external-sessions-scan-inline"
            >
              正在零拷贝扫描并脱敏外部会话日志…
            </div>
          ) : null}

          {scanPhase === 'stalled' ? (
            <div
              className="cc-ext-rail-status cc-ext-rail-status--stalled"
              role="alert"
              data-testid="external-sessions-scan-stalled"
            >
              <span>扫描外部会话响应较慢（已等待 5s）</span>
              <Button
                variant="secondary"
                size="sm"
                onClick={onCancelScan}
                data-testid="external-sessions-scan-cancel-btn"
              >
                取消并恢复
              </Button>
            </div>
          ) : null}

          {isOffline ? (
            <div
              className="cc-ext-rail-status"
              role="status"
              data-testid="external-sessions-offline-notice"
            >
              宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管
            </div>
          ) : null}

          {scanError ? (
            <ErrorBanner
              summary={scanError.summary}
              hostLabel={scanError.hostId ?? hostAlias}
              recoveryLabel={
                scanError.recovery.kind === 'reconnect_now' && onReconnectHost
                  ? scanError.recovery.label || '立即重连'
                  : !isOffline
                    ? scanError.recovery.kind === 'reconnect_now'
                      ? '重试扫描'
                      : scanError.recovery.label || '重试扫描'
                    : undefined
              }
              onRecover={
                scanError.recovery.kind === 'reconnect_now' && onReconnectHost
                  ? onReconnectHost
                  : !isOffline
                    ? onRefreshScan
                    : undefined
              }
              data-testid="external-sessions-scan-error"
            />
          ) : null}

          {sessions.length === 0 ? (
            scanPhase !== 'inline' ? (
              !isOffline && scanPhase === 'idle' ? (
                <EmptyState
                  title="暂无外部会话"
                  description="暂未发现本机外部终端会话，在终端启动 Codex / Claude / Droid / AGY 后点击刷新即可接管"
                  actionLabel="刷新扫描"
                  onAction={onRefreshScan}
                  data-testid="external-sessions-empty"
                />
              ) : (
                <EmptyState
                  title="暂无外部会话"
                  description="暂未发现本机外部终端会话，在终端启动 Codex / Claude / Droid / AGY 后点击刷新即可接管"
                  data-testid="external-sessions-empty"
                />
              )
            ) : null
          ) : sessions.length > VIRTUALIZE_THRESHOLD ? (
            <VirtualList
              items={sessions}
              estimateItemHeight={84}
              height={360}
              dynamicRowHeight
              className="cc-ext-rail-vlist"
              getItemKey={(s) => `${s.harness}:${s.externalId}`}
              renderItem={(session) => {
                const isSelected = selectedExternalId === session.externalId;
                const repoName = extractExternalRepoName(session.repoPath);
                const lockLabel = session.lockedByExternal
                  ? '活跃占用中'
                  : session.takenOverTaskId
                    ? '已接管'
                    : '可接管';
                const lockTone = session.lockedByExternal
                  ? 'warning'
                  : session.takenOverTaskId
                    ? 'accent'
                    : 'success';
                return (
                  <div className="cc-ext-rail-item cc-ext-rail-vlist-row">
                    <Button
                      variant="ghost"
                      size="sm"
                      className={`cc-ext-row-btn${isSelected ? ' cc-ext-row-btn--active' : ''}`}
                      onClick={() => onSelectSession(session)}
                      data-testid={`external-session-item-${session.externalId}`}
                    >
                      <span className="cc-ext-row-inner">
                        <span className="cc-ext-row-top">
                          <Badge tone={getHarnessBadgeTone(session.harness)} dot>
                            <span translate="no">{getHarnessDisplayName(session.harness)}</span>
                          </Badge>
                          <Badge
                            tone={lockTone}
                            data-testid={`external-session-lock-badge-${session.externalId}`}
                          >
                            {lockLabel}
                          </Badge>
                        </span>
                        <span className="cc-ext-row-repo-line">
                          <span className="cc-ext-row-repo" translate="no">
                            <MiddleTruncate text={repoName} />
                          </span>
                          {session.branchName ? (
                            <span className="cc-ext-row-branch" translate="no">
                              <MiddleTruncate text={session.branchName} />
                            </span>
                          ) : null}
                        </span>
                        <span className="cc-ext-row-meta">
                          <span>
                            <span className="cc-tabular-num">{session.messageCount}</span> 条消息
                          </span>
                          <span aria-hidden="true">·</span>
                          <span className="cc-tabular-num">
                            {formatExternalByteSize(session.byteLen)}
                          </span>
                          <span aria-hidden="true">·</span>
                          <span>
                            最近更新{' '}
                            <span className="cc-tabular-num">
                              {formatExternalRelativeTime(session.updatedAtMs, nowMs)}
                            </span>
                          </span>
                        </span>
                      </span>
                    </Button>
                  </div>
                );
              }}
              data-testid="external-sessions-list"
            />
          ) : (
            <div
              className="cc-ext-rail-list"
              role="list"
              aria-label="本机外部终端会话列表"
              data-testid="external-sessions-list"
            >
              {sessions.map((session) => {
                const isSelected = selectedExternalId === session.externalId;
                const repoName = extractExternalRepoName(session.repoPath);
                const lockLabel = session.lockedByExternal
                  ? '活跃占用中'
                  : session.takenOverTaskId
                    ? '已接管'
                    : '可接管';
                const lockTone = session.lockedByExternal
                  ? 'warning'
                  : session.takenOverTaskId
                    ? 'accent'
                    : 'success';
                return (
                  <div
                    key={`${session.harness}:${session.externalId}`}
                    role="listitem"
                    className="cc-ext-rail-item"
                  >
                    <Button
                      variant="ghost"
                      size="sm"
                      className={`cc-ext-row-btn${isSelected ? ' cc-ext-row-btn--active' : ''}`}
                      onClick={() => onSelectSession(session)}
                      data-testid={`external-session-item-${session.externalId}`}
                    >
                      <span className="cc-ext-row-inner">
                        <span className="cc-ext-row-top">
                          <Badge tone={getHarnessBadgeTone(session.harness)} dot>
                            <span translate="no">{getHarnessDisplayName(session.harness)}</span>
                          </Badge>
                          <Badge
                            tone={lockTone}
                            data-testid={`external-session-lock-badge-${session.externalId}`}
                          >
                            {lockLabel}
                          </Badge>
                        </span>
                        <span className="cc-ext-row-repo-line">
                          <span className="cc-ext-row-repo" translate="no">
                            <MiddleTruncate text={repoName} />
                          </span>
                          {session.branchName ? (
                            <span className="cc-ext-row-branch" translate="no">
                              <MiddleTruncate text={session.branchName} />
                            </span>
                          ) : null}
                        </span>
                        <span className="cc-ext-row-meta">
                          <span>
                            <span className="cc-tabular-num">{session.messageCount}</span> 条消息
                          </span>
                          <span aria-hidden="true">·</span>
                          <span className="cc-tabular-num">
                            {formatExternalByteSize(session.byteLen)}
                          </span>
                          <span aria-hidden="true">·</span>
                          <span>
                            最近更新{' '}
                            <span className="cc-tabular-num">
                              {formatExternalRelativeTime(session.updatedAtMs, nowMs)}
                            </span>
                          </span>
                        </span>
                      </span>
                    </Button>
                  </div>
                );
              })}
            </div>
          )}
        </>
      ) : null}
    </section>
  );
});
