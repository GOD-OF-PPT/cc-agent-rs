import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Badge,
  Button,
  ComposerInput,
  EmptyState,
  ErrorBanner,
  IconButton,
  Kbd,
  MiddleTruncate,
  QuietContactFooter,
  ResponsiveOverlay,
  SplitPane,
  VirtualList,
  useScopedDraft,
  useTheme,
  type ComposerSubmissionPhase,
} from '../design-system';
import './PrimitivesLab.css';

interface StreamItem {
  id: number;
  label: string;
  harness: 'Codex' | 'Claude' | 'Droid' | 'AGY';
}

const HARNESS_NAMES: readonly StreamItem['harness'][] = ['Codex', 'Claude', 'Droid', 'AGY'];

function makeInitialRows(count: number): StreamItem[] {
  const out: StreamItem[] = [];
  for (let i = 1; i <= count; i += 1) {
    out.push({
      id: i,
      label: `事件 #${i} · 已同步至本地 WAL 副本`,
      harness: HARNESS_NAMES[i % HARNESS_NAMES.length] ?? 'Claude',
    });
  }
  return out;
}

export interface PrimitivesLabProps {
  onBackHome: () => void;
}

export default function PrimitivesLab({ onBackHome }: PrimitivesLabProps) {
  const { theme, toggleTheme } = useTheme();

  // #1 Button states
  const [variantActionNote, setVariantActionNote] = useState('就绪 · 点击任意按钮触发反馈');
  const [deleteCount, setDeleteCount] = useState(0);
  const [fastLoading, setFastLoading] = useState(false);
  const [fastRuns, setFastRuns] = useState(0);
  const [slowLoading, setSlowLoading] = useState(false);
  const [slowRuns, setSlowRuns] = useState(0);
  const fastTimerRef = useRef<number | null>(null);
  const slowTimerRef = useRef<number | null>(null);

  // #2 IconButton active demo
  const [pinActive, setPinActive] = useState(false);

  // #6 ResponsiveOverlay states (2-layer stack + anchored Popover + isDirty guard + nested armed Esc)
  const [layer1Open, setLayer1Open] = useState(false);
  const [layer2Open, setLayer2Open] = useState(false);
  const [overlayDirty, setOverlayDirty] = useState(false);
  const [overlayResetCount, setOverlayResetCount] = useState(0);
  const layer2AnchorRef = useRef<HTMLSpanElement | null>(null);

  // #8 VirtualList 10,000 items + streaming append
  const [rows, setRows] = useState<StreamItem[]>(() => makeInitialRows(10_000));

  // #9 ComposerInput states (multi-task draft isolation, IME, 200ms preflight, stalled escape)
  const [activeTask, setActiveTask] = useState<'host-mac:task-a' | 'host-mac:task-b'>('host-mac:task-a');
  const [draft, setDraft] = useScopedDraft(activeTask);
  const [composerMode, setComposerMode] = useState<'idle' | 'running'>('idle');
  const [submissionPhase, setSubmissionPhase] = useState<ComposerSubmissionPhase>('idle');
  const [jsonPreflightMode, setJsonPreflightMode] = useState(false);
  const [validationError, setValidationError] = useState<string | undefined>(undefined);
  const [submittedEntries, setSubmittedEntries] = useState<string[]>([]);
  const [pastedImages, setPastedImages] = useState<string[]>([]);
  const [interruptCount, setInterruptCount] = useState(0);

  // #10 ErrorBanner dismiss/recover state
  const [offlineBannerText, setOfflineBannerText] = useState(
    'Win11-Workstation 当前离线，指令已加密暂存至离线信箱（上线自动执行）',
  );
  const [errorBannerVisible, setErrorBannerVisible] = useState(true);

  useEffect(() => {
    return () => {
      if (fastTimerRef.current !== null) window.clearTimeout(fastTimerRef.current);
      if (slowTimerRef.current !== null) window.clearTimeout(slowTimerRef.current);
    };
  }, []);

  // 200ms debounced inline preflight validation demo (Q4)
  useEffect(() => {
    if (!jsonPreflightMode || draft.trim().length === 0) {
      setValidationError(undefined);
      return;
    }
    const timer = window.setTimeout(() => {
      try {
        JSON.parse(draft);
        setValidationError(undefined);
      } catch {
        setValidationError('JSON 语法无效，请检查引号与闭合括号后再提交');
      }
    }, 200);
    return () => window.clearTimeout(timer);
  }, [draft, jsonPreflightMode]);

  const runFastAsync = () => {
    if (fastLoading) return;
    setFastLoading(true);
    setFastRuns((n) => n + 1);
    fastTimerRef.current = window.setTimeout(() => {
      setFastLoading(false);
      fastTimerRef.current = null;
    }, 120);
  };

  const runSlowAsync = () => {
    if (slowLoading) return;
    setSlowLoading(true);
    setSlowRuns((n) => n + 1);
    slowTimerRef.current = window.setTimeout(() => {
      setSlowLoading(false);
      slowTimerRef.current = null;
    }, 650);
  };

  const appendFiveRows = () => {
    setRows((prev) => {
      const start = prev.length + 1;
      const next: StreamItem[] = [];
      for (let i = 0; i < 5; i += 1) {
        const id = start + i;
        next.push({
          id,
          label: `流式追加 #${id} · 实时输出动作`,
          harness: HARNESS_NAMES[id % HARNESS_NAMES.length] ?? 'AGY',
        });
      }
      return [...prev, ...next];
    });
  };

  const handleComposerSubmit = (text: string) => {
    setSubmittedEntries((prev) => [`[${activeTask}] ${text}`, ...prev].slice(0, 6));
    setDraft('');
  };

  const statusBadgeText = useMemo(
    () => (theme === 'dark' ? 'Dark · 暗色主态' : 'Light · 浅色对等'),
    [theme],
  );

  return (
    <div className="cc-lab-shell" data-testid="primitives-lab">
      <header className="cc-lab-header">
        <div className="cc-lab-brand">
          <Badge tone="accent" dot>
            <span translate="no">S-01 /__lab</span>
          </Badge>
          <h1 className="cc-lab-title">10 大受控原语互动实验室</h1>
        </div>

        <div className="cc-lab-header-actions">
          <Badge tone="neutral" numeric>
            {statusBadgeText}
          </Badge>
          <Button
            variant="secondary"
            size="sm"
            data-testid="lab-theme-toggle"
            onClick={toggleTheme}
          >
            {theme === 'dark' ? '切换浅色主题' : '切换暗色主题'}
          </Button>
          <Button variant="ghost" size="sm" data-testid="lab-back-home" onClick={onBackHome}>
            查看生产空态 /
          </Button>
        </div>
      </header>

      <main className="cc-lab-main">
        <div className="cc-lab-grid">
          {/* Card 1: Button (Variants, 150ms anti-flicker, Arm-to-Confirm, Guarded) */}
          <section className="cc-lab-card" data-testid="lab-card-button">
            <div className="cc-lab-card-head">
              <h2 className="cc-lab-card-title">#1 Button · 防闪烁与二次武装</h2>
              <span className="cc-lab-card-sub">CS-03 / CS-07 / Q2</span>
            </div>

            <div className="cc-lab-row">
              <Button
                variant="primary"
                data-testid="lab-btn-primary"
                onClick={() => setVariantActionNote('已触发：批准并执行')}
              >
                批准并执行
              </Button>
              <Button
                variant="secondary"
                data-testid="lab-btn-secondary"
                onClick={() => setVariantActionNote('已触发：切换至 Antigravity')}
              >
                切换至 Antigravity
              </Button>
              <Button
                variant="ghost"
                data-testid="lab-btn-ghost"
                onClick={() => setVariantActionNote('已触发：查看队列')}
              >
                查看队列
              </Button>
              <Button
                variant="danger"
                armToConfirm={{ armedLabel: '再次点击确认删除 (3s)', timeoutMs: 3000 }}
                data-testid="lab-arm-delete"
                onClick={() => setDeleteCount((n) => n + 1)}
              >
                删除 Worktree
              </Button>
              <Badge tone="neutral" numeric data-testid="lab-arm-count">
                确认次数：{deleteCount}
              </Badge>
              <Badge tone="accent" data-testid="lab-variant-status">
                {variantActionNote}
              </Badge>
            </div>

            <div className="cc-lab-row">
              <Button
                variant="secondary"
                size="sm"
                loading={fastLoading}
                loadingDelayMs={150}
                loadingLabel="不应闪烁…"
                data-testid="lab-btn-fast"
                onClick={runFastAsync}
              >
                快 IPC 测试 (80ms 无转圈 · {fastRuns})
              </Button>
              <Button
                variant="secondary"
                size="sm"
                loading={slowLoading}
                loadingDelayMs={150}
                loadingLabel="正在验证连接…"
                data-testid="lab-btn-slow"
                onClick={runSlowAsync}
              >
                慢操作测试 (650ms 显阶段 · {slowRuns})
              </Button>
            </div>

            <div className="cc-lab-row">
              <Button
                variant="primary"
                size="sm"
                disabledReason="当前主目录已有活跃写任务，请改用隔离 Worktree"
                data-testid="lab-btn-guarded"
              >
                在主目录启动任务
              </Button>
            </div>
          </section>

          {/* Card 2 & 3 & 4: IconButton, Kbd, Badge */}
          <section className="cc-lab-card" data-testid="lab-card-badges">
            <div className="cc-lab-card-head">
              <h2 className="cc-lab-card-title">#2–#4 IconButton · Badge · Kbd</h2>
              <span className="cc-lab-card-sub">D2-11 克制语义色 + tabular-nums</span>
            </div>

            <div className="cc-lab-row">
              <IconButton
                ariaLabel="切换固定侧栏"
                shortcut={['Mod', 'B']}
                active={pinActive}
                data-testid="lab-icon-pin"
                onClick={() => setPinActive((v) => !v)}
              >
                <span aria-hidden="true">⊞</span>
              </IconButton>
              <IconButton
                ariaLabel="打开命令面板"
                shortcut={['Mod', 'K']}
                data-testid="lab-icon-cmdk"
                onClick={() => setLayer1Open(true)}
              >
                <span aria-hidden="true">⌘</span>
              </IconButton>
              <Kbd keys={['Mod', 'Enter']} />
              <Kbd keys={['Alt', 'Enter']} />
              <Kbd keys={['Esc']} />
              <Kbd keys={['Mod', 'K']} platformOverride="windows" />
            </div>

            <div className="cc-lab-row">
              <Badge tone="codex" dot>
                <span translate="no">Codex</span>
              </Badge>
              <Badge tone="claude" dot pulse>
                <span translate="no">Claude</span>
              </Badge>
              <Badge tone="droid" dot>
                <span translate="no">Droid</span>
              </Badge>
              <Badge tone="agy" dot>
                <span translate="no">AGY</span>
              </Badge>
              <Badge tone="success" dot numeric>
                84.2% · 12 ms
              </Badge>
              <Badge tone="warning" dot>
                离线信箱 2 条
              </Badge>
              <Badge tone="danger" dot>
                高危拦截
              </Badge>
            </div>
          </section>

          {/* Card 5: MiddleTruncate & #6 ResponsiveOverlay */}
          <section className="cc-lab-card" data-testid="lab-card-overlay">
            <div className="cc-lab-card-head">
              <h2 className="cc-lab-card-title">#5 MiddleTruncate · #6 ResponsiveOverlay</h2>
              <span className="cc-lab-card-sub">海拔栈 Esc · 焦点归还 · isDirty 保护</span>
            </div>

            <div className="cc-lab-col">
              <div className="cc-lab-narrow-box">
                <MiddleTruncate
                  text="crates/cc-adapters/src/worktree/manager.rs"
                  data-testid="lab-mid-trunc"
                />
              </div>

              <div className="cc-lab-row">
                <Button
                  variant="primary"
                  size="sm"
                  data-testid="lab-open-layer1"
                  onClick={() => setLayer1Open(true)}
                >
                  打开一层浮层
                </Button>
                <label className="cc-lab-checkbox-label">
                  <input
                    type="checkbox"
                    checked={overlayDirty}
                    data-testid="lab-dirty-toggle"
                    onChange={(e) => setOverlayDirty(e.target.checked)}
                  />
                  <span>模拟脏表单 (isDirty)</span>
                </label>
              </div>
            </div>

            <ResponsiveOverlay
              open={layer1Open}
              onClose={() => {
                setLayer2Open(false);
                setLayer1Open(false);
              }}
              title="一层浮层 · 目标契约设置"
              altitude="overlay"
              desktopVariant="modal"
              isDirty={overlayDirty}
              data-testid="lab-overlay-1"
            >
              <p>
                桌面端渲染为居中 Modal 并捕获焦点；iOS 视口自动切换为带拖拽手柄的 Bottom
                Sheet（含 overscroll-behavior: contain）。
              </p>
              <div className="cc-lab-overlay-stack-actions">
                <span ref={layer2AnchorRef}>
                  <Button
                    variant="secondary"
                    size="sm"
                    data-testid="lab-open-layer2"
                    onClick={() => setLayer2Open(true)}
                  >
                    打开二层嵌套浮层
                  </Button>
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => setOverlayDirty((v) => !v)}
                >
                  {overlayDirty ? '标为已保存 (clean)' : '标为未保存 (dirty)'}
                </Button>
                <Button
                  variant="danger"
                  size="sm"
                  armToConfirm={{ armedLabel: '再次点击确认重置 (3s)', timeoutMs: 3000 }}
                  data-testid="lab-overlay-arm-btn"
                  onClick={() => setOverlayResetCount((n) => n + 1)}
                >
                  重置配置 ({overlayResetCount})
                </Button>
              </div>
            </ResponsiveOverlay>

            <ResponsiveOverlay
              open={layer2Open}
              onClose={() => setLayer2Open(false)}
              title="二层浮层 · 执行器快速选择"
              altitude="palette"
              desktopVariant="popover"
              anchorRef={layer2AnchorRef}
              data-testid="lab-overlay-2"
            >
              <p>按 Esc 仅关闭本顶层浮层，保留一层浮层打开；再次按 Esc 关闭一层并归还焦点。</p>
            </ResponsiveOverlay>
          </section>

          {/* Card 7: SplitPane */}
          <section className="cc-lab-card" data-testid="lab-card-split">
            <div className="cc-lab-card-head">
              <h2 className="cc-lab-card-title">#7 SplitPane · 1px 视宽 / 7px 抓握</h2>
              <span className="cc-lab-card-sub">拖拽 / 方向键微调 / 双击复位</span>
            </div>

            <SplitPane
              storageKey="cc-lab-split-demo"
              defaultSize={180}
              minSize={120}
              maxSize={280}
              side="left"
              data-testid="lab-split"
              primary={
                <div className="cc-lab-col">
                  <Badge tone="neutral">左栏 (180px)</Badge>
                  <span className="cc-lab-card-sub">双击分割线复位</span>
                </div>
              }
              secondary={
                <div className="cc-lab-col">
                  <Badge tone="accent">弹性主区</Badge>
                  <span className="cc-lab-card-sub">支持鼠标拖拽与键盘 ArrowLeft/ArrowRight</span>
                </div>
              }
            />
          </section>

          {/* Card 8: VirtualList (10,000 items + <32px sticky unlock) */}
          <section className="cc-lab-card cc-lab-card--wide" data-testid="lab-card-vlist">
            <div className="cc-lab-card-head">
              <h2 className="cc-lab-card-title">#8 VirtualList · 10,000 项虚拟滚动与 32px 粘性解锁</h2>
              <div className="cc-lab-row">
                <Badge tone="neutral" numeric data-testid="lab-vlist-total">
                  总条目：{rows.length.toLocaleString('en-US')}
                </Badge>
                <Button
                  variant="secondary"
                  size="sm"
                  data-testid="lab-vlist-append"
                  onClick={appendFiveRows}
                >
                  追加 5 条流式输出
                </Button>
              </div>
            </div>

            <VirtualList
              items={rows}
              estimateItemHeight={32}
              height={224}
              followBottom
              stickyThresholdPx={32}
              getItemKey={(item) => item.id}
              data-testid="lab-vlist"
              renderItem={(item) => (
                <div className="cc-lab-log-row">
                  <span className="cc-lab-log-idx">#{item.id}</span>
                  <span className="cc-lab-log-msg">{item.label}</span>
                  <Badge
                    tone={
                      item.harness === 'Codex'
                        ? 'codex'
                        : item.harness === 'Claude'
                          ? 'claude'
                          : item.harness === 'Droid'
                            ? 'droid'
                            : 'agy'
                    }
                  >
                    <span translate="no">{item.harness}</span>
                  </Badge>
                </div>
              )}
            />
          </section>

          {/* Card 9: ComposerInput (IME guard, task-scoped draft, preflight, >5s escape) */}
          <section className="cc-lab-card cc-lab-card--wide" data-testid="lab-card-composer">
            <div className="cc-lab-card-head">
              <h2 className="cc-lab-card-title">#9 ComposerInput · IME 双守卫、跨任务草稿隔离与 5s 逃生舱</h2>
              <div className="cc-lab-row">
                <Button
                  variant={activeTask === 'host-mac:task-a' ? 'primary' : 'secondary'}
                  size="sm"
                  data-testid="lab-switch-task-a"
                  onClick={() => setActiveTask('host-mac:task-a')}
                >
                  任务 A
                </Button>
                <Button
                  variant={activeTask === 'host-mac:task-b' ? 'primary' : 'secondary'}
                  size="sm"
                  data-testid="lab-switch-task-b"
                  onClick={() => setActiveTask('host-mac:task-b')}
                >
                  任务 B
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  data-testid="lab-toggle-running"
                  onClick={() => setComposerMode((m) => (m === 'idle' ? 'running' : 'idle'))}
                >
                  {composerMode === 'idle' ? '切至运行态 (Steer+中断)' : '切回空闲态'}
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  data-testid="lab-trigger-stalled"
                  onClick={() =>
                    setSubmissionPhase((p) => (p === 'stalled_escape' ? 'idle' : 'stalled_escape'))
                  }
                >
                  {submissionPhase === 'stalled_escape' ? '退出 5s 逃生态' : '模拟 >5s 逃生舱'}
                </Button>
                <Button
                  variant={jsonPreflightMode ? 'primary' : 'ghost'}
                  size="sm"
                  data-testid="lab-toggle-json-preflight"
                  onClick={() => setJsonPreflightMode((v) => !v)}
                >
                  {jsonPreflightMode ? 'JSON 预检：开' : 'JSON 预检：关'}
                </Button>
              </div>
            </div>

            <ComposerInput
              value={draft}
              onChange={setDraft}
              onSubmit={handleComposerSubmit}
              mode={composerMode}
              submissionPhase={submissionPhase}
              phaseText="等待宿主机响应已超 5s，可转入离线信箱或无损恢复草稿"
              draftScopeKey={activeTask}
              validationError={validationError}
              placeholder="输入指令测试 IME 组字防误发、Shift+Enter 换行与任务草稿隔离…"
              data-testid="lab-composer"
              onQueueOffline={() => {
                setSubmittedEntries((prev) => [`[离线信箱:${activeTask}] ${draft}`, ...prev].slice(0, 6));
                setSubmissionPhase('idle');
                setDraft('');
              }}
              onCancelRestore={() => {
                // Verbatim zero-loss draft preservation: draft stays untouched!
                setSubmissionPhase('idle');
              }}
              onInterrupt={() => {
                setInterruptCount((n) => n + 1);
                setComposerMode('idle');
              }}
              onPasteFiles={(files) => {
                setPastedImages((prev) => [...prev, ...files.map((f) => f.name || f.type)]);
              }}
            />

            <div className="cc-lab-row">
              <Badge tone="neutral" numeric data-testid="lab-submit-count">
                已提交：{submittedEntries.length}
              </Badge>
              <Badge tone="danger" numeric data-testid="lab-interrupt-count">
                已中断：{interruptCount}
              </Badge>
              {pastedImages.map((img, i) => (
                <Badge key={`${img}-${i}`} tone="accent">
                  图片芯片：{img}
                </Badge>
              ))}
            </div>

            {submittedEntries.length > 0 ? (
              <ul className="cc-lab-submit-log" data-testid="lab-submit-log">
                {submittedEntries.map((entry, idx) => (
                  <li key={`${idx}-${entry}`}>{entry}</li>
                ))}
              </ul>
            ) : null}
          </section>

          {/* Card 10: ErrorBanner & EmptyState */}
          <section className="cc-lab-card cc-lab-card--wide" data-testid="lab-card-feedback">
            <div className="cc-lab-card-head">
              <h2 className="cc-lab-card-title">#10 ErrorBanner & EmptyState · 三要素可恢复提示</h2>
              <span className="cc-lab-card-sub">Offline-Queued / Error-Recoverable / Empty</span>
            </div>

            <ErrorBanner
              tone="warning"
              hostLabel="Win11-Workstation"
              harness="droid"
              summary={offlineBannerText}
              recoveryLabel="查看队列"
              onRecover={() => setOfflineBannerText('离线信箱队列（1 条待发，宿主机上线后自动执行）')}
              secondaryLabel="撤回"
              onSecondary={() => setOfflineBannerText('已撤回离线指令并还原原始草稿')}
              data-testid="lab-banner-offline"
            />

            {errorBannerVisible ? (
              <ErrorBanner
                tone="danger"
                hostLabel="MacBook-Pro"
                harness="claude"
                summary="与 MacBook-Pro 的连接已中断，本地缓存仍可浏览"
                recoveryLabel="立即重连"
                onRecover={() => setErrorBannerVisible(false)}
                data-testid="lab-banner-error"
              />
            ) : (
              <div className="cc-lab-row">
                <Badge tone="success" dot>
                  连接已恢复
                </Badge>
                <Button variant="ghost" size="sm" onClick={() => setErrorBannerVisible(true)}>
                  重新演示故障横幅
                </Button>
              </div>
            )}

            <EmptyState
              title="暂无待处理审批"
              description="当 Claude、Codex、AGY 或 Droid 需要执行白名单外操作时，3 秒决策审批卡会出现在此处。"
              data-testid="lab-empty-sample"
            />
          </section>
        </div>
      </main>

      <QuietContactFooter />
    </div>
  );
}
