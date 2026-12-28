import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
import type {
  AppError,
  HostConnectionSnapshot,
  HostSummary,
  SearchHit,
} from '../../bridge/generated';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  Kbd,
  MiddleTruncate,
  ResponsiveOverlay,
  TextField,
  VirtualList,
} from '../../design-system';
import {
  buildQuickCommands,
  filterQuickCommands,
  formatSearchHitKindLabel,
  splitHighlightSegments,
  type PaletteQuickCommand,
} from './paletteModel';
import './CommandPalette.css';

const CONTACT_EMAIL = 'gordonhu2025@gmail.com';
const SEARCH_DEBOUNCE_MS = 200;
const SEARCH_INLINE_LOADING_DELAY_MS = 150;
const SEARCH_STALLED_DELAY_MS = 5_000;
const VIRTUALIZE_THRESHOLD = 50;

const HIT_TIME_FORMATTER = new Intl.DateTimeFormat('zh-CN', {
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
});

function formatHitTimestamp(tsMs: number): string {
  try {
    return HIT_TIME_FORMATTER.format(new Date(tsMs));
  } catch {
    return '--:--';
  }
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

type PaletteNavItem =
  | { kind: 'command'; key: string; command: PaletteQuickCommand }
  | { kind: 'hit'; key: string; hit: SearchHit };

function getSearchHitKey(hit: SearchHit): string {
  return `${hit.hostId}:${hit.eventSeq}:${hit.taskId ?? ''}:${hit.projectId ?? ''}:${hit.kind}`;
}

export interface GlobalCommandPaletteProps {
  open: boolean;
  onClose: () => void;
  hosts: readonly HostSummary[];
  activeHostId: string | null;
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot | null | undefined>>;
  desktopMainView: 'stream' | 'kanban';
  isMobile: boolean;
  theme: 'dark' | 'light';
  unmutedInboxCount: number;
  quickApprovalCount: number;
  onSearchGlobal: (
    query: string,
    hostId?: string,
  ) => Promise<{ hits: SearchHit[]; offlinePartial: boolean }>;
  onExecuteCommand: (action: PaletteQuickCommand['action']) => void;
  onJumpToSearchHit: (hit: SearchHit) => boolean;
}

export function GlobalCommandPalette({
  open,
  onClose,
  hosts,
  activeHostId,
  snapshotsByHost,
  desktopMainView,
  isMobile,
  theme,
  unmutedInboxCount,
  quickApprovalCount,
  onSearchGlobal,
  onExecuteCommand,
  onJumpToSearchHit,
}: GlobalCommandPaletteProps) {
  const [query, setQuery] = useState('');
  const [selectedScopeHostId, setSelectedScopeHostId] = useState<string | null>(null);
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [settledSearchKey, setSettledSearchKey] = useState<string | null>(null);
  const [offlinePartial, setOfflinePartial] = useState(false);
  const [elapsedMs, setElapsedMs] = useState<number | null>(null);
  const [searchPhase, setSearchPhase] = useState<'idle' | 'silent' | 'loading' | 'stalled'>('idle');
  const [searchError, setSearchError] = useState<AppError | null>(null);
  const [jumpUnavailableMessage, setJumpUnavailableMessage] = useState<string | null>(null);
  const [activeIndex, setActiveIndex] = useState(0);
  const [copiedContact, setCopiedContact] = useState(false);

  const prevOpenRef = useRef(false);
  const isComposingRef = useRef(false);
  const activeIndexRef = useRef(activeIndex);
  activeIndexRef.current = activeIndex;
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const scrollToIndexRef = useRef<((index: number) => void) | null>(null);
  const searchSeqRef = useRef(0);
  const lastDispatchedKeyRef = useRef<string | null>(null);
  const hostAliasMapRef = useRef<Map<string, string>>(new Map());
  const debounceTimerRef = useRef<number | null>(null);
  const loadingTimerRef = useRef<number | null>(null);
  const stalledTimerRef = useRef<number | null>(null);
  const copyResetTimerRef = useRef<number | null>(null);

  const clearSearchTimers = useCallback(() => {
    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }
    if (loadingTimerRef.current !== null) {
      window.clearTimeout(loadingTimerRef.current);
      loadingTimerRef.current = null;
    }
    if (stalledTimerRef.current !== null) {
      window.clearTimeout(stalledTimerRef.current);
      stalledTimerRef.current = null;
    }
  }, []);

  // Reset transient state strictly on `false -> true` open transitions (anti-snapback on `hosts` ticks).
  useEffect(() => {
    const wasOpen = prevOpenRef.current;
    prevOpenRef.current = open;
    if (open && !wasOpen) {
      searchSeqRef.current += 1;
      lastDispatchedKeyRef.current = null;
      isComposingRef.current = false;
      clearSearchTimers();
      setQuery('');
      setSelectedScopeHostId(null);
      setHits([]);
      setSettledSearchKey(null);
      setOfflinePartial(false);
      setElapsedMs(null);
      setSearchPhase('idle');
      setSearchError(null);
      setJumpUnavailableMessage(null);
      setActiveIndex(0);
      setCopiedContact(false);
    } else if (!open && wasOpen) {
      searchSeqRef.current += 1;
      lastDispatchedKeyRef.current = null;
      isComposingRef.current = false;
      clearSearchTimers();
      setSearchPhase('idle');
      setSettledSearchKey(null);
    }
  }, [open, clearSearchTimers]);

  // If the currently scoped host is unpaired/detached while open, safely fall back to all hosts.
  useEffect(() => {
    if (selectedScopeHostId && !hosts.some((h) => h.hostId === selectedScopeHostId)) {
      setSelectedScopeHostId(null);
    }
  }, [hosts, selectedScopeHostId]);

  useEffect(() => {
    return () => {
      searchSeqRef.current += 1;
      clearSearchTimers();
      if (copyResetTimerRef.current !== null) {
        window.clearTimeout(copyResetTimerRef.current);
      }
    };
  }, [clearSearchTimers]);

  const hostAliasMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const host of hosts) {
      map.set(host.hostId, host.alias);
    }
    return map;
  }, [hosts]);
  hostAliasMapRef.current = hostAliasMap;

  const scopeHostLabel = useMemo(() => {
    if (!selectedScopeHostId) return '全部宿主机';
    return hostAliasMap.get(selectedScopeHostId) ?? selectedScopeHostId;
  }, [hostAliasMap, selectedScopeHostId]);

  const runSearchNow = useCallback(
    (rawQuery: string, scopeHostId: string | null) => {
      const trimmed = rawQuery.trim();
      const targetKey = trimmed ? `${trimmed}::${scopeHostId ?? '*'}` : '';
      searchSeqRef.current += 1;
      const seq = searchSeqRef.current;
      clearSearchTimers();
      setSearchError(null);
      setJumpUnavailableMessage(null);

      if (!trimmed) {
        lastDispatchedKeyRef.current = null;
        setHits([]);
        setSettledSearchKey(null);
        setOfflinePartial(false);
        setElapsedMs(null);
        setSearchPhase('idle');
        return;
      }

      lastDispatchedKeyRef.current = targetKey;
      setSearchPhase('silent');
      const startedAt = typeof performance !== 'undefined' ? performance.now() : Date.now();

      loadingTimerRef.current = window.setTimeout(() => {
        if (searchSeqRef.current === seq) {
          setSearchPhase('loading');
        }
      }, SEARCH_INLINE_LOADING_DELAY_MS);

      stalledTimerRef.current = window.setTimeout(() => {
        if (searchSeqRef.current === seq) {
          setSearchPhase('stalled');
        }
      }, SEARCH_STALLED_DELAY_MS);

      const targetHostLabel = scopeHostId
        ? (hostAliasMapRef.current.get(scopeHostId) ?? scopeHostId)
        : '全部宿主机';

      void onSearchGlobal(trimmed, scopeHostId ?? undefined)
        .then((res) => {
          if (searchSeqRef.current !== seq) return;
          clearSearchTimers();
          const finishedAt = typeof performance !== 'undefined' ? performance.now() : Date.now();
          setHits(res.hits);
          setSettledSearchKey(targetKey);
          setOfflinePartial(res.offlinePartial);
          setElapsedMs(Math.max(0.1, finishedAt - startedAt));
          setSearchPhase('idle');
          setSearchError(null);
          setActiveIndex(0);
        })
        .catch((err) => {
          if (searchSeqRef.current !== seq) return;
          clearSearchTimers();
          setHits([]);
          setOfflinePartial(false);
          setElapsedMs(null);
          setSettledSearchKey(targetKey);
          setSearchPhase('idle');
          setSearchError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId: targetHostLabel,
                  harness: null,
                  summary: '历史检索暂时不可用，已保留输入关键词',
                  recovery: { kind: 'retry_operation', label: '重试检索' },
                },
          );
        });
    },
    [clearSearchTimers, onSearchGlobal],
  );

  // Debounced search on query changes (`200 ms`, `S-31` §三 row 2).
  useEffect(() => {
    if (!open) return;
    const trimmed = query.trim();
    if (!trimmed) {
      searchSeqRef.current += 1;
      lastDispatchedKeyRef.current = null;
      clearSearchTimers();
      setHits([]);
      setSettledSearchKey(null);
      setOfflinePartial(false);
      setElapsedMs(null);
      setSearchPhase('idle');
      setSearchError(null);
      setJumpUnavailableMessage(null);
      return;
    }

    const currentKey = `${trimmed}::${selectedScopeHostId ?? '*'}`;
    if (lastDispatchedKeyRef.current === currentKey) {
      return;
    }

    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current);
    }
    debounceTimerRef.current = window.setTimeout(() => {
      debounceTimerRef.current = null;
      runSearchNow(trimmed, selectedScopeHostId);
    }, SEARCH_DEBOUNCE_MS);

    return () => {
      if (debounceTimerRef.current !== null) {
        window.clearTimeout(debounceTimerRef.current);
        debounceTimerRef.current = null;
      }
    };
  }, [open, query, selectedScopeHostId, runSearchNow, clearSearchTimers]);

  const allCommands = useMemo(
    () =>
      buildQuickCommands({
        hosts,
        activeHostId,
        desktopMainView,
        isMobile,
        theme,
        unmutedInboxCount,
        quickApprovalCount,
      }),
    [
      hosts,
      activeHostId,
      desktopMainView,
      isMobile,
      theme,
      unmutedInboxCount,
      quickApprovalCount,
    ],
  );

  const filteredCommands = useMemo(
    () => filterQuickCommands(allCommands, query, selectedScopeHostId),
    [allCommands, query, selectedScopeHostId],
  );

  const trimmedQuery = query.trim();
  const currentSearchKey = trimmedQuery
    ? `${trimmedQuery}::${selectedScopeHostId ?? '*'}`
    : '';
  const isHitsSettled = trimmedQuery.length > 0 && settledSearchKey === currentSearchKey;
  const visibleHits = useMemo(
    () => (isHitsSettled && !searchError ? hits : []),
    [hits, isHitsSettled, searchError],
  );

  const navItems = useMemo<PaletteNavItem[]>(() => {
    const out: PaletteNavItem[] = [];
    for (const command of filteredCommands) {
      out.push({ kind: 'command', key: command.id, command });
    }
    for (const hit of visibleHits) {
      out.push({
        kind: 'hit',
        key: getSearchHitKey(hit),
        hit,
      });
    }
    return out;
  }, [filteredCommands, visibleHits]);

  useEffect(() => {
    if (navItems.length === 0) {
      setActiveIndex(0);
    } else if (activeIndex >= navItems.length) {
      setActiveIndex(0);
    }
  }, [navItems.length, activeIndex]);

  const executeItem = useCallback(
    (item: PaletteNavItem | undefined) => {
      if (!item) return;
      if (item.kind === 'command') {
        setJumpUnavailableMessage(null);
        onClose();
        onExecuteCommand(item.command.action);
        return;
      }
      const jumped = onJumpToSearchHit(item.hit);
      if (jumped) {
        setJumpUnavailableMessage(null);
        onClose();
      } else {
        setJumpUnavailableMessage(
          `目标历史事件（${item.hit.hostAlias ?? hostAliasMap.get(item.hit.hostId) ?? item.hit.hostId}）所属会话当前不可用或已离线移除`,
        );
      }
    },
    [hostAliasMap, onClose, onExecuteCommand, onJumpToSearchHit],
  );

  const handleSearchKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      // Dual Chinese IME guard (`CS-05` / `S-31` §一 #2): NEVER trigger selection or jump while composing
      const native = event.nativeEvent as globalThis.KeyboardEvent & { keyCode?: number };
      if (isComposingRef.current || native.isComposing || native.keyCode === 229) {
        return;
      }

      if (event.key === 'ArrowDown') {
        if (navItems.length === 0) return;
        event.preventDefault();
        const next = (activeIndexRef.current + 1) % navItems.length;
        activeIndexRef.current = next;
        setActiveIndex(next);
        scrollToIndexRef.current?.(next);
      } else if (event.key === 'ArrowUp') {
        if (navItems.length === 0) return;
        event.preventDefault();
        const next = (activeIndexRef.current - 1 + navItems.length) % navItems.length;
        activeIndexRef.current = next;
        setActiveIndex(next);
        scrollToIndexRef.current?.(next);
      } else if (event.key === 'Enter') {
        if (navItems.length === 0) return;
        event.preventDefault();
        executeItem(navItems[activeIndex] ?? navItems[0]);
      }
    },
    [activeIndex, executeItem, navItems],
  );

  const handleSelectScope = useCallback(
    (nextHostId: string | null) => {
      setSelectedScopeHostId(nextHostId);
      setActiveIndex(0);
      const trimmed = query.trim();
      if (trimmed) {
        runSearchNow(trimmed, nextHostId);
      }
    },
    [query, runSearchNow],
  );

  const handleCancelAndRetrySearch = useCallback(() => {
    runSearchNow(query, selectedScopeHostId);
  }, [query, runSearchNow, selectedScopeHostId]);

  const handleCopyContact = useCallback(() => {
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(CONTACT_EMAIL).catch(() => {
        // Ignore clipboard permission denial in restricted sandboxes
      });
    }
    setCopiedContact(true);
    if (copyResetTimerRef.current !== null) {
      window.clearTimeout(copyResetTimerRef.current);
    }
    copyResetTimerRef.current = window.setTimeout(() => {
      copyResetTimerRef.current = null;
      setCopiedContact(false);
    }, 2000);
  }, []);

  const useVirtualList = navItems.length > VIRTUALIZE_THRESHOLD;

  const renderCommandRow = useCallback(
    (command: PaletteQuickCommand, flatIndex: number) => {
      const isSelected = flatIndex === activeIndex;
      return (
        <Button
          key={command.id}
          variant="ghost"
          size="md"
          className={`cc-cmdk-row${isSelected ? ' cc-cmdk-row--active' : ''}`}
          role="option"
          aria-selected={isSelected}
          onClick={() => executeItem({ kind: 'command', key: command.id, command })}
          data-testid={`cmdk-command-row-${command.id}`}
        >
          <span className="cc-cmdk-row-main">
            <span className="cc-cmdk-row-head">
              <span className="cc-cmdk-row-title">{command.label}</span>
              {command.badgeText ? (
                <Badge tone={command.badgeTone ?? 'neutral'} numeric>
                  {command.badgeText}
                </Badge>
              ) : null}
            </span>
            <span className="cc-cmdk-row-desc">{command.description}</span>
          </span>
          {!isMobile && command.shortcut ? (
            <span className="cc-cmdk-row-shortcut">
              <Kbd keys={command.shortcut} />
            </span>
          ) : null}
        </Button>
      );
    },
    [activeIndex, executeItem, isMobile],
  );

  const renderHitRow = useCallback(
    (hit: SearchHit, flatIndex: number) => {
      const isSelected = flatIndex === activeIndex;
      const hostLabel = hit.hostAlias ?? hostAliasMap.get(hit.hostId) ?? hit.hostId;
      const segments = splitHighlightSegments(hit.snippet, trimmedQuery);
      const hitKey = getSearchHitKey(hit);
      return (
        <Button
          key={hitKey}
          variant="ghost"
          size="md"
          className={`cc-cmdk-row cc-cmdk-row--hit${isSelected ? ' cc-cmdk-row--active' : ''}`}
          role="option"
          aria-selected={isSelected}
          onClick={() =>
            executeItem({
              kind: 'hit',
              key: hitKey,
              hit,
            })
          }
          data-testid={`cmdk-hit-row-${hit.hostId}-${hit.eventSeq}`}
        >
          <span className="cc-cmdk-row-main">
            <span className="cc-cmdk-row-head">
              <Badge tone="neutral">
                <span translate="no">{hostLabel}</span>
              </Badge>
              <Badge tone="accent">{formatSearchHitKindLabel(hit.kind)}</Badge>
              {hit.taskTitle ? (
                <span className="cc-cmdk-hit-title" translate="no">
                  <MiddleTruncate text={hit.taskTitle} />
                </span>
              ) : null}
              <span className="cc-cmdk-hit-meta cc-tabular">
                {hit.eventSeq > 0 ? `#${hit.eventSeq} · ` : ''}
                {formatHitTimestamp(hit.tsMs)}
              </span>
            </span>
            <span className="cc-cmdk-hit-snippet">
              {segments.map((seg, segIdx) =>
                seg.matched ? (
                  <mark key={segIdx} className="cc-cmdk-highlight">
                    {seg.text}
                  </mark>
                ) : (
                  <span key={segIdx}>{seg.text}</span>
                ),
              )}
            </span>
          </span>
        </Button>
      );
    },
    [activeIndex, executeItem, hostAliasMap, trimmedQuery],
  );

  return (
    <ResponsiveOverlay
      open={open}
      onClose={onClose}
      title="全局检索与命令面板"
      altitude="palette"
      desktopVariant="modal"
      desktopSize="medium"
      hideHeader
      data-testid="global-command-palette"
    >
      <div
        className="cc-cmdk-root"
        onCompositionStart={() => {
          isComposingRef.current = true;
        }}
        onCompositionEnd={() => {
          isComposingRef.current = false;
        }}
      >
        <div className="cc-cmdk-search-bar">
          <div className="cc-cmdk-spotlight-row">
            <svg
              className="cc-cmdk-search-icon"
              width="16"
              height="16"
              viewBox="0 0 16 16"
              fill="none"
              aria-hidden="true"
            >
              <circle cx="7" cy="7" r="4.75" stroke="currentColor" strokeWidth="1.5" />
              <path
                d="M10.75 10.75L14 14"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
              />
            </svg>
            <div className="cc-cmdk-input-wrap">
              <TextField
                label="全局检索与快捷命令"
                frameless
                hideLabel
                value={query}
                onChange={setQuery}
                onKeyDown={handleSearchKeyDown}
                placeholder="输入关键词检索跨宿主机历史事件、任务或快捷命令…"
                autoFocusDesktop={!isMobile}
                autoComplete="off"
                spellCheck={false}
                inputRef={searchInputRef}
                data-testid="cmdk-search-input"
              />
            </div>
            {isHitsSettled && elapsedMs !== null && !searchError ? (
              <span className="cc-cmdk-latency-pill cc-tabular" translate="no">
                {`FTS5 ${elapsedMs.toFixed(1)}ms`}
              </span>
            ) : null}
            {!isMobile ? (
              <Button
                variant="ghost"
                size="sm"
                className="cc-cmdk-esc-btn"
                aria-label="关闭全局检索与命令面板"
                onClick={onClose}
              >
                <Kbd keys={['Esc']} />
              </Button>
            ) : (
              <IconButton
                ariaLabel="关闭全局检索与命令面板"
                onClick={onClose}
                data-testid="cmdk-mobile-close-btn"
              >
                <span aria-hidden="true">×</span>
              </IconButton>
            )}
          </div>

          <div
            className="cc-cmdk-scope-bar"
            role="radiogroup"
            aria-label="检索宿主机范围"
            data-testid="cmdk-scope-bar"
          >
            <Button
              variant={selectedScopeHostId === null ? 'primary' : 'ghost'}
              size="sm"
              role="radio"
              aria-checked={selectedScopeHostId === null}
              onClick={() => handleSelectScope(null)}
              data-testid="cmdk-scope-all"
            >
              全部宿主机（<span className="cc-tabular">{hosts.length}</span>）
            </Button>
            {hosts.map((host) => {
              const snap = snapshotsByHost[host.hostId];
              const isHostOffline = Boolean(
                snap ? snap.routeTier === 'offline' || snap.phase === 'offline' : !host.online,
              );
              const selected = selectedScopeHostId === host.hostId;
              return (
                <Button
                  key={host.hostId}
                  variant={selected ? 'primary' : 'ghost'}
                  size="sm"
                  role="radio"
                  aria-checked={selected}
                  onClick={() => handleSelectScope(host.hostId)}
                  data-testid={`cmdk-scope-host-${host.hostId}`}
                >
                  <span translate="no">{host.alias}</span>
                  {isHostOffline ? (
                    <Badge tone="neutral">离线缓存</Badge>
                  ) : null}
                </Button>
              );
            })}
          </div>
        </div>

        {isHitsSettled && !searchError && offlinePartial ? (
          <div className="cc-cmdk-notice-banner" role="status" data-testid="cmdk-offline-partial-banner">
            <Badge tone="warning" dot>
              离线缓存
            </Badge>
            <span>宿主机离线 · 当前展示本机已缓存结果</span>
          </div>
        ) : null}

        {jumpUnavailableMessage ? (
          <div className="cc-cmdk-notice-banner" role="status" data-testid="cmdk-jump-unavailable-banner">
            <Badge tone="warning" dot>
              无法跳转
            </Badge>
            <span>{jumpUnavailableMessage}</span>
          </div>
        ) : null}

        {searchPhase === 'loading' ? (
          <div className="cc-cmdk-status-row" role="status" data-testid="cmdk-search-loading">
            正在跨宿主机检索历史事件…
          </div>
        ) : searchPhase === 'stalled' ? (
          <div className="cc-cmdk-stalled-row" role="status" data-testid="cmdk-search-stalled">
            <span>历史检索响应较慢（超过 5 秒），已保留输入关键词</span>
            <Button
              variant="secondary"
              size="sm"
              onClick={handleCancelAndRetrySearch}
              data-testid="cmdk-search-stalled-retry"
            >
              取消并重试检索
            </Button>
          </div>
        ) : null}

        {searchError ? (
          <ErrorBanner
            stacked
            summary={searchError.summary}
            hostLabel={searchError.hostId ?? scopeHostLabel}
            recoveryLabel="重试检索"
            onRecover={handleCancelAndRetrySearch}
            data-testid="cmdk-error-banner"
          />
        ) : null}

        {isHitsSettled && visibleHits.length > 0 && elapsedMs !== null && !searchError ? (
          <div className="cc-cmdk-hits-summary cc-tabular" data-testid="cmdk-hits-summary">
            历史事件命中 {visibleHits.length} 条（
            {isMobile ? (offlinePartial ? '本机热缓存' : '跨机混合检索') : '本地 FTS5'} ·{' '}
            {elapsedMs.toFixed(1)} ms）
          </div>
        ) : null}

        <div
          className="cc-cmdk-results"
          role="listbox"
          aria-label="全局检索与命令结果"
          data-testid="cmdk-results-list"
        >
          {isHitsSettled &&
          searchPhase === 'idle' &&
          !searchError &&
          navItems.length === 0 ? (
            <EmptyState
              title={`未找到与“${trimmedQuery}”匹配的历史事件、任务或快捷命令`}
              description={
                selectedScopeHostId
                  ? '当前仅在单台宿主机范围检索，可切回「全部宿主机」扩大范围。'
                  : '请尝试输入其他任务标题、代码标识符或命令关键词。'
              }
              actionLabel={selectedScopeHostId ? '切换至全部宿主机' : '清空检索词'}
              onAction={() => {
                if (selectedScopeHostId) {
                  handleSelectScope(null);
                } else {
                  setQuery('');
                }
              }}
              data-testid="cmdk-empty-state"
            />
          ) : useVirtualList ? (
            <div className="cc-cmdk-virtual-host" data-testid="cmdk-virtual-list">
              <VirtualList
                items={navItems}
                height={360}
                estimateItemHeight={72}
                dynamicRowHeight
                scrollToIndexRef={scrollToIndexRef}
                getItemKey={(item) => item.key}
                renderItem={(item, idx) =>
                  item.kind === 'command'
                    ? renderCommandRow(item.command, idx)
                    : renderHitRow(item.hit, idx)
                }
              />
            </div>
          ) : (
            <>
              {filteredCommands.length > 0 ? (
                <section className="cc-cmdk-section" aria-label="快捷命令与视图跳转">
                  <div className="cc-cmdk-section-label">
                    快捷命令与视图跳转（<span className="cc-tabular">{filteredCommands.length}</span>）
                  </div>
                  <div className="cc-cmdk-section-list">
                    {filteredCommands.map((cmd, idx) => renderCommandRow(cmd, idx))}
                  </div>
                </section>
              ) : null}

              {visibleHits.length > 0 ? (
                <section className="cc-cmdk-section" aria-label="跨机任务与事件 FTS5 检索结果">
                  <div className="cc-cmdk-section-label">
                    跨机任务与事件检索（<span className="cc-tabular">{visibleHits.length}</span>）
                  </div>
                  <div className="cc-cmdk-section-list">
                    {visibleHits.map((hit, hitIdx) =>
                      renderHitRow(hit, filteredCommands.length + hitIdx),
                    )}
                  </div>
                </section>
              ) : null}
            </>
          )}
        </div>

        <footer className="cc-cmdk-footer" data-testid="cmdk-quiet-footer">
          <span className="cc-cmdk-footer-hints">
            {isMobile ? (
              '点选条目即刻跳转 · 下滑关闭'
            ) : (
              <>
                <Kbd keys={['↑', '↓']} /> 选择 · <Kbd keys={['↵']} /> 跳转 ·{' '}
                <Kbd keys={['Esc']} /> 关闭
              </>
            )}
          </span>
          <span className="cc-cmdk-footer-contact">
            <a
              className="cc-contact-link"
              href={`mailto:${CONTACT_EMAIL}`}
              translate="no"
              data-testid="cmdk-contact-mailto"
            >
              {CONTACT_EMAIL}
            </a>
            <Button
              variant="ghost"
              size="sm"
              onClick={handleCopyContact}
              data-testid="cmdk-copy-contact-btn"
            >
              {copiedContact ? '已复制' : '复制邮箱'}
            </Button>
          </span>
        </footer>
      </div>
    </ResponsiveOverlay>
  );
}
