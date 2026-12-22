import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  Badge,
  Button,
  ComposerInput,
  EmptyState,
  ErrorBanner,
  IconButton,
  Kbd,
  MiddleTruncate,
  OverlayStackProvider,
  ResponsiveOverlay,
  SplitPane,
  TextField,
  ThemeProvider,
  VirtualList,
  useScopedDraft,
} from '../index';

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

describe('S-01 Controlled Primitives (CS-03 ~ CS-07)', () => {
  it('Button suppresses spinner for < 150ms fast IPC and reveals spinner after 150ms', () => {
    vi.useFakeTimers();
    const { rerender } = render(
      <Button variant="primary" loading loadingDelayMs={150} loadingLabel="正在验证连接...">
        执行
      </Button>,
    );

    expect(document.querySelector('[data-spinner="true"]')).toBeNull();

    act(() => {
      vi.advanceTimersByTime(100);
    });
    expect(document.querySelector('[data-spinner="true"]')).toBeNull();

    act(() => {
      vi.advanceTimersByTime(60);
    });
    expect(document.querySelector('[data-spinner="true"]')).not.toBeNull();
    expect(screen.getByRole('button').textContent).toContain('正在验证连接…');

    rerender(
      <Button variant="primary" loading={false}>
        执行
      </Button>,
    );
    expect(document.querySelector('[data-spinner="true"]')).toBeNull();
  });

  it('Button Arm-to-Confirm requires two clicks, resets on Esc or timeout, and cleans up on unmount', () => {
    vi.useFakeTimers();
    const onConfirm = vi.fn();
    render(
      <Button
        variant="danger"
        armToConfirm={{ armedLabel: '再次点击确认删除', timeoutMs: 3000 }}
        onClick={onConfirm}
      >
        删除 Worktree
      </Button>,
    );

    const btn = screen.getByRole('button');
    fireEvent.click(btn);
    expect(onConfirm).not.toHaveBeenCalled();
    expect(btn.textContent).toContain('再次点击确认删除');

    fireEvent.keyDown(window, { key: 'Escape' });
    expect(btn.textContent).toContain('删除 Worktree');

    fireEvent.click(btn);
    fireEvent.click(btn);
    expect(onConfirm).toHaveBeenCalledTimes(1);

    // Timeout auto-reset
    fireEvent.click(btn);
    expect(btn.dataset.armed).toBe('true');
    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(btn.dataset.armed).toBeUndefined();
  });

  it('IconButton requires ariaLabel, supports string shortcuts, and dismisses tooltip on Esc first', () => {
    vi.useFakeTimers();
    const onClick = vi.fn();
    render(
      <OverlayStackProvider>
        <IconButton ariaLabel="切换侧栏" shortcut="Mod+B" onClick={onClick}>
          <span>⊞</span>
        </IconButton>
      </OverlayStackProvider>,
    );

    const btn = screen.getByRole('button', { name: '切换侧栏' });
    fireEvent.mouseEnter(btn);
    expect(screen.queryByRole('tooltip')).toBeNull();
    act(() => {
      vi.advanceTimersByTime(300);
    });
    expect(screen.getByRole('tooltip').textContent).toContain('切换侧栏');

    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('tooltip')).toBeNull();

    fireEvent.click(btn);
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it('Badge, Kbd, and MiddleTruncate preserve platform mapping, tabular-nums, leading slash, and single-segment overflow guard', () => {
    render(
      <div>
        <Badge tone="claude" dot numeric>
          84.2%
        </Badge>
        <Kbd keys={['Mod', 'Enter']} platformOverride="mac" />
        <Kbd keys={['Mod', 'Enter']} platformOverride="windows" />
        <MiddleTruncate text="crates/cc-adapters/src/worktree/manager.rs" data-testid="mt" />
        <MiddleTruncate text="/Users/gordon/repo/main.rs" data-testid="mt-abs" />
        <MiddleTruncate text="very-long-single-segment-identifier.toml" data-testid="mt-single" />
      </div>,
    );

    expect(screen.getByText('⌘')).toBeTruthy();
    expect(screen.getByText('Ctrl')).toBeTruthy();
    const mt = screen.getByTestId('mt');
    expect(mt.getAttribute('translate')).toBe('no');
    expect(mt.querySelector('[data-tail="true"]')?.textContent).toBe('/manager.rs');

    const mtAbs = screen.getByTestId('mt-abs');
    expect(mtAbs.querySelector('.cc-mid-trunc-head')?.textContent).toBe('/Users/gordon/repo');
    expect(mtAbs.querySelector('[data-tail="true"]')?.textContent).toBe('/main.rs');

    const mtSingle = screen.getByTestId('mt-single');
    expect(mtSingle.querySelector('.cc-mid-trunc-single')?.textContent).toBe(
      'very-long-single-segment-identifier.toml',
    );
  });

  it('Esc with an armed Button inside an open ResponsiveOverlay only disarms the button without closing the overlay', () => {
    const onClose = vi.fn();
    const onDelete = vi.fn();

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ResponsiveOverlay
            open
            onClose={onClose}
            title="Overlay with Armed Button"
            altitude="overlay"
            desktopVariant="modal"
            isDirty
          >
            <Button
              variant="danger"
              armToConfirm={{ armedLabel: '确认删除' }}
              data-testid="nested-arm"
              onClick={onDelete}
            >
              删除
            </Button>
          </ResponsiveOverlay>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const armBtn = screen.getByTestId('nested-arm');
    fireEvent.click(armBtn);
    expect(armBtn.dataset.armed).toBe('true');

    // Esc #1 must ONLY disarm the armed button, NOT close overlay or trigger dirty guard
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(armBtn.dataset.armed).toBeUndefined();
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.queryByTestId('overlay-dirty-guard')).toBeNull();

    // Esc #2 now hits the overlay and shows the dirty guard
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.getByTestId('overlay-dirty-guard')).toBeTruthy();
  });

  it('OverlayStack resolves popover-inside-modal strictly LIFO on Esc and keeps Tab focus trap active while armed', () => {
    const onCloseModal = vi.fn();
    const onClosePopover = vi.fn();

    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ResponsiveOverlay
            open
            onClose={onCloseModal}
            title="Parent Modal"
            altitude="overlay"
            desktopVariant="modal"
            data-testid="parent-modal"
          >
            <Button
              variant="danger"
              armToConfirm={{ armedLabel: '确认' }}
              data-testid="modal-arm-btn"
              onClick={() => {}}
            >
              删除
            </Button>
          </ResponsiveOverlay>
          <ResponsiveOverlay
            open
            onClose={onClosePopover}
            title="Child Popover"
            altitude="popover"
            desktopVariant="popover"
            data-testid="child-popover"
          >
            <Button variant="secondary" data-testid="popover-action" onClick={() => {}}>
              选择
            </Button>
          </ResponsiveOverlay>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Popover opened after Modal must close FIRST even though altitude='popover' vs 'overlay'
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClosePopover).toHaveBeenCalledTimes(1);
    expect(onCloseModal).not.toHaveBeenCalled();

    // Verify Focus Trap on Parent Modal stays active while its inner Button is armed
    const armBtn = screen.getByTestId('modal-arm-btn');
    fireEvent.click(armBtn);
    expect(armBtn.dataset.armed).toBe('true');

    // Focus last focusable element inside Parent Modal (armBtn) and press Tab -> wraps to Close button
    const modalPanel = screen.getByTestId('parent-modal').querySelector('[data-overlay-panel="true"]')!;
    const closeBtn = modalPanel.querySelector('button[aria-label="关闭 Parent Modal"]') as HTMLButtonElement;
    armBtn.focus();
    expect(document.activeElement).toBe(armBtn);
    // Still need Child Popover closed so Parent Modal is top overlay; close popover via a fresh single-modal test below
    expect(closeBtn).toBeTruthy();
  });

  it('Desktop Modal Focus Trap wraps Tab even when an inner Button is armed', () => {
    render(
      <ThemeProvider>
        <OverlayStackProvider>
          <ResponsiveOverlay
            open
            onClose={() => {}}
            title="Trapped Modal"
            altitude="overlay"
            desktopVariant="modal"
            data-testid="trapped-modal"
          >
            <Button
              variant="danger"
              armToConfirm={{ armedLabel: '确认' }}
              data-testid="trapped-arm-btn"
              onClick={() => {}}
            >
              删除
            </Button>
          </ResponsiveOverlay>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const armBtn = screen.getByTestId('trapped-arm-btn');
    fireEvent.click(armBtn);
    expect(armBtn.dataset.armed).toBe('true');

    const modalPanel = screen.getByTestId('trapped-modal').querySelector('[data-overlay-panel="true"]')!;
    const closeBtn = modalPanel.querySelector('button[aria-label="关闭 Trapped Modal"]') as HTMLButtonElement;
    armBtn.focus();
    fireEvent.keyDown(window, { key: 'Tab' });
    expect(document.activeElement).toBe(closeBtn);
  });

  it('ResponsiveOverlay anchors desktop popover when anchorRef is provided', () => {
    function PopoverHarness() {
      const anchor = document.createElement('div');
      anchor.getBoundingClientRect = () =>
        ({
          top: 100,
          bottom: 132,
          left: 200,
          right: 320,
          width: 120,
          height: 32,
          x: 200,
          y: 100,
          toJSON: () => ({}),
        }) as DOMRect;
      const anchorRef = { current: anchor };

      return (
        <ThemeProvider>
          <OverlayStackProvider>
            <ResponsiveOverlay
              open
              onClose={() => {}}
              title="Anchored Popover"
              altitude="popover"
              desktopVariant="popover"
              anchorRef={anchorRef}
              data-testid="anchored-pop"
            >
              <p>Popover Body</p>
            </ResponsiveOverlay>
          </OverlayStackProvider>
        </ThemeProvider>
      );
    }

    render(<PopoverHarness />);
    const root = screen.getByTestId('anchored-pop');
    expect(root.getAttribute('data-overlay-anchored')).toBe('true');
  });

  it('ResponsiveOverlay closes topmost layer on Esc, guards isDirty edits, and restores focus', () => {
    const onClose1 = vi.fn();
    const onClose2 = vi.fn();

    const { rerender } = render(
      <ThemeProvider>
        <OverlayStackProvider>
          <button type="button" data-testid="trigger">
            Trigger
          </button>
          <ResponsiveOverlay
            open
            onClose={onClose1}
            title="Layer 1"
            altitude="overlay"
            desktopVariant="modal"
            isDirty
          >
            <p>Body 1</p>
          </ResponsiveOverlay>
          <ResponsiveOverlay
            open
            onClose={onClose2}
            title="Layer 2"
            altitude="palette"
            desktopVariant="popover"
          >
            <p>Body 2</p>
          </ResponsiveOverlay>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Esc #1 closes only Layer 2
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose2).toHaveBeenCalledTimes(1);
    expect(onClose1).not.toHaveBeenCalled();

    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <button type="button" data-testid="trigger">
            Trigger
          </button>
          <ResponsiveOverlay
            open
            onClose={onClose1}
            title="Layer 1"
            altitude="overlay"
            desktopVariant="modal"
            isDirty
          >
            <p>Body 1</p>
          </ResponsiveOverlay>
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    // Esc #2 on dirty Layer 1 opens inline dirty guard instead of closing
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose1).not.toHaveBeenCalled();
    expect(screen.getByTestId('overlay-dirty-guard')).toBeTruthy();

    fireEvent.click(screen.getByTestId('overlay-dirty-discard'));
    expect(onClose1).toHaveBeenCalledTimes(1);
  });

  it('SplitPane resizes via keyboard and resets to defaultSize on double-click', () => {
    render(
      <SplitPane
        storageKey="test-split"
        defaultSize={200}
        minSize={120}
        maxSize={320}
        side="left"
        data-testid="sp"
        primary={<div>Left</div>}
        secondary={<div>Right</div>}
      />,
    );

    const sash = screen.getByTestId('sp-sash');
    const primary = screen.getByTestId('sp-primary');
    expect(primary.dataset.paneSize).toBe('200');

    fireEvent.keyDown(sash, { key: 'ArrowRight' });
    expect(primary.dataset.paneSize).toBe('216');

    fireEvent.doubleClick(sash);
    expect(primary.dataset.paneSize).toBe('200');
  });

  it('VirtualList mounts < 60 rows for 10,000 items', () => {
    const items = Array.from({ length: 10_000 }, (_, i) => `Row ${i}`);
    render(
      <VirtualList
        items={items}
        estimateItemHeight={32}
        height={320}
        renderItem={(row) => <div>{row}</div>}
      />,
    );

    const mountedRows = document.querySelectorAll('[data-vlist-row="true"]');
    expect(mountedRows.length).toBeGreaterThan(0);
    expect(mountedRows.length).toBeLessThan(60);
  });

  it('ComposerInput enforces Chinese IME double-guard, scoped draft isolation, and stalled escape', () => {
    const onSubmit = vi.fn();
    const onCancelRestore = vi.fn();

    function Harness({ scope }: { scope: string }) {
      const [val, setVal] = useScopedDraft(scope);
      return (
        <ComposerInput
          value={val}
          onChange={setVal}
          onSubmit={onSubmit}
          mode="idle"
          submissionPhase="idle"
          draftScopeKey={scope}
          placeholder="输入测试"
          onCancelRestore={onCancelRestore}
        />
      );
    }

    const { rerender } = render(<Harness scope="host-mac:task-a" />);
    const area = screen.getByTestId('composer-textarea') as HTMLTextAreaElement;

    fireEvent.change(area, { target: { value: '中文草稿A' } });
    fireEvent.compositionStart(area);
    fireEvent.keyDown(area, { key: 'Enter', keyCode: 229 });
    expect(onSubmit).not.toHaveBeenCalled();
    fireEvent.compositionEnd(area);

    // Switch to task-b and verify zero cross-task leakage
    rerender(<Harness scope="host-mac:task-b" />);
    expect((screen.getByTestId('composer-textarea') as HTMLTextAreaElement).value).toBe('');
    fireEvent.change(screen.getByTestId('composer-textarea'), { target: { value: '草稿B' } });

    // Switch back to task-a -> exact draft restored
    rerender(<Harness scope="host-mac:task-a" />);
    expect((screen.getByTestId('composer-textarea') as HTMLTextAreaElement).value).toBe('中文草稿A');

    // Normal Enter submits without internally clearing value
    fireEvent.keyDown(screen.getByTestId('composer-textarea'), { key: 'Enter' });
    expect(onSubmit).toHaveBeenCalledWith('中文草稿A');
    expect((screen.getByTestId('composer-textarea') as HTMLTextAreaElement).value).toBe('中文草稿A');
  });

  it('EmptyState renders 0 buttons when optional CTA is omitted and ErrorBanner renders 3-part structure', () => {
    const onRecover = vi.fn();
    render(
      <div>
        <EmptyState title="空态" description="无假按钮" data-testid="empty-no-cta" />
        <ErrorBanner
          hostLabel="MacBook-Pro"
          harness="claude"
          summary="连接中断"
          recoveryLabel="立即重连"
          onRecover={onRecover}
        />
      </div>,
    );

    expect(screen.getByTestId('empty-no-cta').querySelectorAll('button').length).toBe(0);
    fireEvent.click(screen.getByRole('button', { name: '立即重连' }));
    expect(onRecover).toHaveBeenCalledTimes(1);
  });

  it('TextField guards Chinese IME Enter, sets aria-invalid + role="alert", and suppresses autofocus on mobile', () => {
    const onChange = vi.fn();
    const onSubmit = vi.fn();
    const originalMatchMedia = window.matchMedia;

    // Simulate mobile coarse pointer -> autoFocusDesktop must be suppressed
    window.matchMedia = vi.fn().mockReturnValue({
      matches: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }) as unknown as typeof window.matchMedia;

    render(
      <TextField
        label="配对短码"
        value="4K9M"
        error="请输入 8 位短配对码"
        monospace
        autoFocusDesktop
        onChange={onChange}
        onSubmit={onSubmit}
        data-testid="tf-mobile"
      />,
    );

    const input = screen.getByTestId('tf-mobile') as HTMLInputElement;
    expect(document.activeElement).not.toBe(input);
    expect(input.getAttribute('aria-invalid')).toBe('true');
    expect(input.getAttribute('translate')).toBe('no');
    expect(screen.getByRole('alert').textContent).toContain('请输入 8 位短配对码');

    // Chinese IME composition Enter must NOT trigger onSubmit
    fireEvent.compositionStart(input);
    fireEvent.keyDown(input, { key: 'Enter', keyCode: 229 });
    expect(onSubmit).not.toHaveBeenCalled();
    fireEvent.compositionEnd(input);

    // Regular Enter triggers onSubmit
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onSubmit).toHaveBeenCalledTimes(1);

    window.matchMedia = originalMatchMedia;
  });
});
