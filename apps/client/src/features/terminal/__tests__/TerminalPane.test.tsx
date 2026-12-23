import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import type {
  ClientBridge,
  OpenPtyOptions,
  PtyLifecycleEvent,
  PtySessionHandle,
} from '../../../bridge/types';
import type { HostConnectionSnapshot, HostSummary, TaskDetail } from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { TerminalPane } from '../TerminalPane';

function makeHost(online = true): HostSummary {
  return {
    hostId: 'host-mac-01',
    alias: 'MacBook-Pro',
    osKind: 'macos',
    online,
    rttMs: online ? 0 : null,
    routeTier: online ? 'tier0_ipc' : 'offline',
    lastEventSeq: 120,
    authorizedDeviceCount: 2,
  };
}

function makeSnapshot(online = true): HostConnectionSnapshot {
  return {
    hostId: 'host-mac-01',
    hostAlias: 'MacBook-Pro',
    phase: online ? 'ready' : 'offline',
    routeTier: online ? 'tier0_ipc' : 'offline',
    rttUs: online ? 100 : null,
    clientProtocolMajor: 2,
    clientProtocolMinor: 0,
    capabilities: {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: true,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: false,
    },
    relayReachable: true,
    offlineQueuedCount: 0,
    offlineUsedBytes: 0,
    offlineQuotaBytes: 8 * 1024 * 1024,
    lastEventSeq: 120,
    statusError: null,
  };
}

function makeTask(overrides: Partial<TaskDetail> = {}): TaskDetail {
  return {
    hostId: 'host-mac-01',
    taskId: 'task-s15',
    projectId: 'proj-01',
    title: '实现应急 PTY 终端',
    workMode: 'worktree',
    status: 'running',
    lastTurnSeq: 1,
    permissionLevel: 'supervised',
    defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
    channelId: 'default',
    disposalPolicy: 'create_pr',
    branchName: 'cc/s15-pty',
    baseBranch: 'main',
    worktreePath: '/Users/gordon/.cc-agent-rs/worktrees/proj-01/task-s15',
    pendingApprovalCount: 0,
    sessionTrustRules: [],
    createdAtMs: 1_760_000_000_000,
    updatedAtMs: 1_760_000_000_000,
    ...overrides,
  };
}

interface MockPtyHarness {
  bridge: ClientBridge;
  writes: Uint8Array[];
  resizeCalls: Array<{ cols: number; rows: number }>;
  pausedCalls: boolean[];
  closeCalls: Array<{ terminateProcess?: boolean }>;
  openedUrls: string[];
  emitData: (text: string) => void;
  emitControl: (ev: PtyLifecycleEvent) => void;
  setNextReplayText: (text: string | null) => void;
  openPtySpy: ReturnType<typeof vi.fn>;
}

function createMockPtyBridge(opts?: {
  mode?: 'desktop_tauri' | 'mobile_pwa';
  openDelayMs?: number;
  failNextOpen?: boolean;
  failExternalUrl?: boolean;
}): MockPtyHarness {
  const encoder = new TextEncoder();
  const writes: Uint8Array[] = [];
  const resizeCalls: Array<{ cols: number; rows: number }> = [];
  const pausedCalls: boolean[] = [];
  const closeCalls: Array<{ terminateProcess?: boolean }> = [];
  const openedUrls: string[] = [];
  let currentOnData: ((bytes: Uint8Array) => void) | null = null;
  let currentOnControl: ((ev: PtyLifecycleEvent) => void) | null = null;
  let shouldFail = Boolean(opts?.failNextOpen);
  let nextReplayText: string | null = null;

  const openPtySpy = vi.fn(
    async (
      _hostId: string,
      _taskId: string,
      onData: (bytes: Uint8Array) => void,
      openOptions?: OpenPtyOptions,
    ): Promise<PtySessionHandle> => {
      if (opts?.openDelayMs) {
        await new Promise((r) => setTimeout(r, opts.openDelayMs));
      }
      if (shouldFail) {
        shouldFail = false;
        throw {
          code: 'PTY_SPAWN_FAILED',
          hostId: 'MacBook-Pro',
          harness: null,
          summary: '工作区终端启动失败，请确认任务目录存在或重试',
          recovery: { kind: 'restart_pty', label: '重启终端' },
        };
      }
      currentOnData = onData;
      currentOnControl = openOptions?.onControl ?? null;
      const replayText = nextReplayText;
      nextReplayText = null;
      const initialBytes = encoder.encode(replayText ?? 'cc-agent-rs (task-s15) % ');
      currentOnControl?.({
        type: 'ready',
        cwd: '/Users/gordon/.cc-agent-rs/worktrees/proj-01/task-s15',
        sharedClientCount: 1,
        replayedBytes: replayText ? initialBytes.byteLength : 0,
      });
      onData(initialBytes);
      return {
        write: (data: Uint8Array) => writes.push(data),
        resize: (cols: number, rows: number) => resizeCalls.push({ cols, rows }),
        setPaused: (paused: boolean) => pausedCalls.push(paused),
        close: (closeOpts?: { terminateProcess?: boolean }) => closeCalls.push(closeOpts ?? {}),
      };
    },
  );

  const bridge = {
    mode: opts?.mode ?? 'desktop_tauri',
    openPty: openPtySpy,
    openExternalUrl: vi.fn(async (url: string) => {
      if (opts?.failExternalUrl) {
        throw new Error('open blocked');
      }
      openedUrls.push(url);
    }),
  } as unknown as ClientBridge;

  return {
    bridge,
    writes,
    resizeCalls,
    pausedCalls,
    closeCalls,
    openedUrls,
    openPtySpy,
    emitData: (text: string) => currentOnData?.(encoder.encode(text)),
    emitControl: (ev: PtyLifecycleEvent) => currentOnControl?.(ev),
    setNextReplayText: (text: string | null) => {
      nextReplayText = text;
    },
  };
}

describe('TerminalPane (S-15 7-state matrix, URL links, mobile keybar, visibility pause)', () => {
  beforeEach(() => {
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb: FrameRequestCallback) => {
      return window.setTimeout(() => cb(performance.now()), 0);
    });
    vi.spyOn(window, 'cancelAnimationFrame').mockImplementation((id: number) => {
      window.clearTimeout(id);
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('covers Ready, detected localhost URL native open, multi-client badge, Empty close & reopen', async () => {
    const mock = createMockPtyBridge();
    render(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask()}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
    });

    // Multi-client shared terminal hint (`S-15` §4.2)
    act(() => {
      mock.emitControl({ type: 'shared_clients', count: 2 });
      mock.emitData('  Local: http://localhost:5173/\r\n');
    });

    await waitFor(() => {
      expect(screen.getByTestId('pty-shared-badge').textContent).toContain('多端共享终端');
      expect(screen.getByTestId('pty-url-link-0')).toBeTruthy();
    });

    // Clicking localhost URL opens native OS browser (zero iframes, B-06)
    fireEvent.click(screen.getByTestId('pty-url-link-0'));
    await waitFor(() => {
      expect(mock.openedUrls).toEqual(['http://localhost:5173/']);
    });
    expect(document.querySelectorAll('iframe').length).toBe(0);

    // Explicit close -> State 1 Empty -> reopen
    fireEvent.click(screen.getByTestId('pty-close-btn'));
    expect(mock.closeCalls.at(-1)?.terminateProcess).toBe(true);
    expect(screen.getByTestId('pty-empty-state').textContent).toContain('工作区终端已关闭');

    fireEvent.click(screen.getByRole('button', { name: '启动工作区终端' }));
    await waitFor(() => {
      expect(mock.openPtySpy).toHaveBeenCalledTimes(2);
    });
  });

  it('covers Error-Recoverable (PTY_SPAWN_FAILED & exit 130) and Guarded cleaned workspace', async () => {
    const mock = createMockPtyBridge({ failNextOpen: true });
    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask()}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('pty-error-banner').textContent).toContain(
        '工作区终端启动失败，请确认任务目录存在或重试',
      );
    });

    // Click recovery button -> succeeds on retry
    fireEvent.click(screen.getByTestId('pty-error-banner').querySelector('button')!);
    await waitFor(() => {
      expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
    });

    // Simulate non-zero exit 130 -> renders 3-element ErrorBanner with restart CTA
    act(() => {
      mock.emitControl({ type: 'exited', exitCode: 130 });
    });
    await waitFor(() => {
      expect(screen.getByTestId('pty-exit-error-banner').textContent).toContain(
        '终端会话已退出（exit 130）',
      );
    });

    // Switch to cleaned worktree task -> State 7 Guarded
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask({ taskId: 'task-cleaned', status: 'cancelled', worktreePath: null })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('pty-guarded-state').textContent).toContain(
      '任务工作区已清理，无法启动终端',
    );
  });

  it('covers Offline read-only buffer, mobile 5-key VT100 bar, and visibilitychange pause', async () => {
    const mock = createMockPtyBridge({ mode: 'mobile_pwa' });
    const onReconnect = vi.fn();
    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask()}
              isMobile
              visible
              onReconnectHost={onReconnect}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('pty-mobile-keybar')).toBeTruthy();
    });

    // Send all 5 VT100 control keys
    fireEvent.click(screen.getByTestId('pty-key-esc'));
    fireEvent.click(screen.getByTestId('pty-key-tab'));
    fireEvent.click(screen.getByTestId('pty-key-ctrl-c'));
    fireEvent.click(screen.getByTestId('pty-key-up'));
    fireEvent.click(screen.getByTestId('pty-key-down'));

    expect(mock.writes.map((u) => Array.from(u))).toEqual([
      [0x1b],
      [0x09],
      [0x03],
      [0x1b, 0x5b, 0x41],
      [0x1b, 0x5b, 0x42],
    ]);

    // visibilitychange hidden -> paused; visible -> resumed (`S-15` §4.1)
    Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true });
    document.dispatchEvent(new Event('visibilitychange'));
    Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
    document.dispatchEvent(new Event('visibilitychange'));
    expect(mock.pausedCalls).toEqual([true, false]);

    // Host goes offline -> State 5 Offline banner preserving buffer + reconnect CTA
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(false)}
              snapshot={makeSnapshot(false)}
              task={makeTask()}
              isMobile
              visible
              onReconnectHost={onReconnect}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId('pty-offline-banner').textContent).toContain(
      '宿主机当前离线 · 交互式终端需要实时连接，恢复在线后可点击重连',
    );
    fireEvent.click(screen.getByTestId('pty-reconnect-btn'));
    expect(onReconnect).toHaveBeenCalledTimes(1);
  });

  it('enforces 0-150ms silent -> >150ms Loading state without premature Ready badge and forwards initial resize', async () => {
    const mock = createMockPtyBridge({ openDelayMs: 260 });
    render(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask()}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    // 0-150ms silent phase: loading indicator hidden AND status badge is NOT prematurely green `终端运行中`
    expect(screen.queryByTestId('pty-loading-indicator')).toBeNull();
    expect(screen.getByTestId('pty-status-badge').textContent).not.toContain('终端运行中');

    // > 150ms phase: loading indicator shows exact Chinese copy while badge stays non-ready
    await waitFor(
      () => {
        expect(screen.getByTestId('pty-loading-indicator').textContent).toContain(
          '正在启动任务工作区终端…',
        );
      },
      { timeout: 1000 },
    );
    expect(screen.getByTestId('pty-status-badge').textContent).not.toContain('终端运行中');

    // Once openPty resolves, transitions to Ready and forwards measured resize
    await waitFor(
      () => {
        expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
      },
      { timeout: 1000 },
    );
    expect(mock.resizeCalls.length).toBeGreaterThanOrEqual(1);
  });

  it('cleans up stale late-resolving openPty handle on unmount without leaking (CS-07)', async () => {
    const mock = createMockPtyBridge({ openDelayMs: 120 });
    const { unmount } = render(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask()}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    // Unmount while openPty is still in flight
    unmount();

    // Once openPty resolves later, stale scopeVersionRef must immediately detach/close handle
    await waitFor(
      () => {
        expect(mock.closeCalls.length).toBeGreaterThanOrEqual(1);
      },
      { timeout: 1000 },
    );
    expect(mock.closeCalls.at(-1)?.terminateProcess).toBe(false);
  });

  it('isolates hasBufferOutputRef across task switches for State 5 offline preservation and handles async SpawnFailed control errors', async () => {
    const mock = createMockPtyBridge();
    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask({ taskId: 'task-a' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
    });

    // Switch directly to Task B (mounted instance updates taskId)
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask({ taskId: 'task-b' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(mock.openPtySpy).toHaveBeenCalledTimes(2);
    });
    act(() => {
      mock.emitData('task-b output line\r\n');
    });
    await waitFor(() => {
      expect(screen.getByTestId('pty-shadow-fallback').textContent).toContain('task-b output line');
    });

    // Host goes offline -> Task B MUST preserve its read-only stage buffer (NOT fall back to never-started guard!)
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(false)}
              snapshot={makeSnapshot(false)}
              task={makeTask({ taskId: 'task-b' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('pty-offline-banner')).toBeTruthy();
      expect(screen.getByTestId('pty-stage')).toBeTruthy();
    });
    expect(screen.queryByTestId('pty-offline-guarded-state')).toBeNull();
    expect(screen.getByTestId('pty-stage').className).not.toContain('cc-pty-xterm-host--hidden');

    // Bring Host back online -> MUST re-attach live PTY session (`openPty` call #3, detaching stale handle),
    // cleanly replace stale pre-offline scrollback with Host ring-buffer replay (`replayedBytes > 0`) without
    // duplication or blanking, and then verify live `error` control event renders ErrorBanner (`PTY_SPAWN_FAILED`).
    mock.setNextReplayText('replayed ring buffer after reconnect\r\n');
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask({ taskId: 'task-b' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(mock.openPtySpy).toHaveBeenCalledTimes(3);
      expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
      expect(screen.getByTestId('pty-shadow-fallback').textContent).toContain(
        'replayed ring buffer after reconnect',
      );
    });
    expect(screen.getByTestId('pty-shadow-fallback').textContent).not.toContain('task-b output line');
    expect(mock.closeCalls.at(-1)?.terminateProcess).toBe(false);
    act(() => {
      mock.emitControl({
        type: 'error',
        error: {
          code: 'PTY_SPAWN_FAILED',
          hostId: 'MacBook-Pro',
          harness: null,
          summary: '工作区终端启动失败，请确认任务目录存在或重试',
          recovery: { kind: 'restart_pty', label: '重启终端' },
        },
      });
    });
    await waitFor(() => {
      expect(screen.getByTestId('pty-error-banner').textContent).toContain(
        '工作区终端启动失败，请确认任务目录存在或重试',
      );
    });

    // Switching directly from an offline Host to a different online Host in one commit MUST open PTY only once
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={{ ...makeHost(false), hostId: 'host-mac-offline' }}
              snapshot={{ ...makeSnapshot(false), hostId: 'host-mac-offline' }}
              task={makeTask({ hostId: 'host-mac-offline', taskId: 'task-offline' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('pty-offline-guarded-state')).toBeTruthy();
    });
    expect(mock.openPtySpy).toHaveBeenCalledTimes(3);

    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={{ ...makeHost(true), hostId: 'host-mac-02' }}
              snapshot={{ ...makeSnapshot(true), hostId: 'host-mac-02' }}
              task={makeTask({ hostId: 'host-mac-02', taskId: 'task-online-2' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
    });
    expect(mock.openPtySpy).toHaveBeenCalledTimes(4);
  });

  it('suppresses error and exit banners exclusively under Offline and Workspace-Cleaned Guarded states (CS-02/CS-03)', async () => {
    const mock = createMockPtyBridge();
    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask({ taskId: 'task-exclusivity' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
    });

    // Trigger non-zero exit (State 6b)
    act(() => {
      mock.emitControl({ type: 'exited', exitCode: 130 });
    });
    await waitFor(() => {
      expect(screen.getByTestId('pty-exit-error-banner')).toBeTruthy();
    });

    // Going offline MUST suppress pty-exit-error-banner so no dead [重启终端] CTA stacks with offline banner
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(false)}
              snapshot={makeSnapshot(false)}
              task={makeTask({ taskId: 'task-exclusivity' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('pty-offline-banner')).toBeTruthy();
    });
    expect(screen.queryByTestId('pty-exit-error-banner')).toBeNull();
    expect(screen.queryByTestId('pty-error-banner')).toBeNull();
    expect(screen.queryByTestId('pty-clean-exit-banner')).toBeNull();

    // Bring online, trigger PTY_SPAWN_FAILED (State 6a), then clean workspace -> State 7 exclusively
    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask({ taskId: 'task-exclusivity' })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('pty-status-badge').textContent).toContain('终端运行中');
    });
    act(() => {
      mock.emitControl({
        type: 'error',
        error: {
          code: 'PTY_SPAWN_FAILED',
          hostId: 'MacBook-Pro',
          harness: null,
          summary: '工作区终端启动失败，请确认任务目录存在或重试',
          recovery: { kind: 'restart_pty', label: '重启终端' },
        },
      });
    });
    await waitFor(() => {
      expect(screen.getByTestId('pty-error-banner')).toBeTruthy();
    });

    rerender(
      <ThemeProvider initialTheme="dark">
        <BridgeProvider bridge={mock.bridge}>
          <OverlayStackProvider>
            <TerminalPane
              host={makeHost(true)}
              snapshot={makeSnapshot(true)}
              task={makeTask({ taskId: 'task-exclusivity', worktreePath: null })}
              isMobile={false}
              visible
              onReconnectHost={vi.fn()}
            />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );
    await waitFor(() => {
      expect(screen.getByTestId('pty-guarded-state')).toBeTruthy();
    });
    expect(screen.queryByTestId('pty-error-banner')).toBeNull();
    expect(screen.queryByTestId('pty-exit-error-banner')).toBeNull();
    expect(screen.queryByTestId('pty-clean-exit-banner')).toBeNull();
  });
});
