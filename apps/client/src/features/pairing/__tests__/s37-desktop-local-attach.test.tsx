import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge } from '../../../bridge/fixture-bridge';
import { createLiveClientBridge } from '../../../bridge/live-bridge';
import type { ClientBridge, LocalDaemonDescriptor } from '../../../bridge/types';
import type { EventEnvelope, HostSummary } from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { PairingWorkspaceView } from '../PairingWorkspaceView';

function mockViewport(mobile: boolean) {
  Object.defineProperty(window, 'matchMedia', {
    writable: true,
    configurable: true,
    value: (query: string) => ({
      matches:
        mobile &&
        (query.includes('max-width: 767px') || query.includes('pointer: coarse')),
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }),
  });
}

function renderWithBridge(bridge: ClientBridge) {
  return render(
    <ThemeProvider>
      <BridgeProvider bridge={bridge}>
        <OverlayStackProvider>
          <PairingWorkspaceView />
        </OverlayStackProvider>
      </BridgeProvider>
    </ThemeProvider>,
  );
}

describe('S-37 Desktop Local Daemon Tier-0 IPC Attach & Tauri Event Channel', () => {
  beforeEach(() => {
    localStorage.clear();
    mockViewport(false);
    window.history.pushState({}, '', '/');
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it('keeps default empty state 100% unchanged when no local daemon is detected', async () => {
    const bridge = createFixtureBridge();
    renderWithBridge(bridge);

    await waitFor(() => {
      expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    });
    expect(screen.queryByTestId('local-daemon-attach-btn')).toBeNull();
    expect(screen.getByTestId('empty-state-cta').textContent).toContain('配对第一台宿主机');
  });

  it('reveals 1-click Tier-0 IPC local attach on Desktop and transitions to Ready', async () => {
    window.history.pushState({}, '', '/?s37_local_daemon=ready&s37_attach_delay_ms=10');
    const bridge = createFixtureBridge();
    renderWithBridge(bridge);

    const attachBtn = await screen.findByTestId('local-daemon-attach-btn');
    expect(attachBtn.textContent).toContain('一键直连本机 cc-daemon（Tier-0 IPC）');
    expect(screen.getByTestId('home-empty-state').textContent).toContain(
      '检测到本机 cc-daemon（Mac Studio · 本机守护）正在运行',
    );
    expect(screen.getByTestId('empty-state-cta').textContent).toContain('扫码或输入配对码');

    fireEvent.click(attachBtn);

    await waitFor(() => {
      expect(screen.getByTestId('host-connection-pill')).toBeTruthy();
    });
    expect(screen.getByTestId('host-connection-pill').textContent).toContain(
      'Mac Studio · 本机守护',
    );
    expect(screen.getByTestId('host-connection-pill').textContent).toContain('本机 IPC');
  });

  it('enforces 3-tier latency envelope (0-150ms silent lock, >150ms inline hint, >5s cancel escape hatch)', async () => {
    vi.useFakeTimers();
    let resolveAttach: ((host: HostSummary) => void) | null = null;
    const baseBridge = createFixtureBridge();
    const descriptor: LocalDaemonDescriptor = {
      hostId: 'host-local-slow',
      hostAlias: 'Mac Studio · 慢响应本机',
      ipcSocketPath: '~/.cc-agent-rs/daemon.sock',
      pubkeyEd25519Hex: 'aa'.repeat(32),
    };
    const bridge: ClientBridge = {
      ...baseBridge,
      detectLocalDaemon: async () => descriptor,
      attachLocalDaemon: () =>
        new Promise<HostSummary>((resolve) => {
          resolveAttach = resolve;
        }),
    };

    renderWithBridge(bridge);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    const attachBtn = screen.getByTestId('local-daemon-attach-btn') as HTMLButtonElement;
    fireEvent.click(attachBtn);

    // 0-150ms: silent lock, zero inline spinner/status
    expect(attachBtn.disabled).toBe(true);
    expect(screen.queryByTestId('local-daemon-inline-status')).toBeNull();

    // >150ms: inline phase label
    await act(async () => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId('local-daemon-inline-status').textContent).toContain(
      '正在通过本机 Tier-0 IPC 连接 cc-daemon…',
    );
    expect(screen.queryByTestId('local-daemon-cancel-btn')).toBeNull();

    // >5s: cancel escape hatch appears
    await act(async () => {
      vi.advanceTimersByTime(4900);
    });
    const cancelBtn = screen.getByTestId('local-daemon-cancel-btn');
    fireEvent.click(cancelBtn);

    // Cancelled: interactive controls restored immediately and stale resolve is ignored
    expect((screen.getByTestId('local-daemon-attach-btn') as HTMLButtonElement).disabled).toBe(
      false,
    );
    expect(screen.queryByTestId('local-daemon-inline-status')).toBeNull();

    await act(async () => {
      resolveAttach?.({
        hostId: 'host-local-slow',
        alias: 'Mac Studio · 慢响应本机',
        osKind: 'macos',
        online: true,
        rttMs: 1,
        routeTier: 'tier0_ipc',
        lastEventSeq: 1,
        authorizedDeviceCount: 1,
      });
      await Promise.resolve();
    });
    expect(screen.queryByTestId('host-connection-pill')).toBeNull();
  });

  it('renders DAEMON_IPC_UNREACHABLE ErrorBanner with copy start cmd and retry recovery', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });

    window.history.pushState({}, '', '/?s37_local_daemon=unreachable&s37_attach_delay_ms=5');
    const bridge = createFixtureBridge();
    renderWithBridge(bridge);

    const attachBtn = await screen.findByTestId('local-daemon-attach-btn');
    fireEvent.click(attachBtn);

    const banner = await screen.findByTestId('local-daemon-error-banner');
    expect(banner.getAttribute('data-error-code')).toBe('DAEMON_IPC_UNREACHABLE');
    expect(banner.textContent).toContain('未连接到本机 cc-daemon 守护服务，请启动服务后重试');

    fireEvent.click(screen.getByTestId('local-daemon-copy-cmd-btn'));
    expect(writeText).toHaveBeenCalledWith('cc-daemon run');
    expect(screen.getByTestId('local-daemon-copy-cmd-btn').textContent).toContain(
      '已复制启动命令',
    );

    // Simulate daemon started and click retry
    (
      window as unknown as {
        __CC_PAIRING_FIXTURE__?: {
          setLocalDaemonScenario: (mode: 'ready', delayMs: number) => void;
        };
      }
    ).__CC_PAIRING_FIXTURE__?.setLocalDaemonScenario('ready', 5);
    fireEvent.click(screen.getByTestId('local-daemon-retry-btn'));

    await waitFor(() => {
      expect(screen.getByTestId('host-connection-pill')).toBeTruthy();
    });
    expect(screen.queryByTestId('local-daemon-error-banner')).toBeNull();
  });

  it('renders 0% local daemon attach DOM on mobile/iOS viewport even if bridge supports detectLocalDaemon', async () => {
    mockViewport(true);
    window.history.pushState({}, '', '/?s37_local_daemon=ready');
    const bridge = createFixtureBridge();
    renderWithBridge(bridge);

    await waitFor(() => {
      expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    });
    expect(screen.queryByTestId('local-daemon-attach-btn')).toBeNull();
    expect(screen.queryByTestId('local-daemon-error-banner')).toBeNull();
    expect(screen.getByTestId('empty-state-cta').textContent).toContain('配对第一台宿主机');
  });

  it('wires live-bridge Tauri cc_subscribe_desktop_events, cc_detect_local_daemon, and cc_attach_local_daemon', async () => {
    const callbacks = new Map<number, (payload: unknown) => void>();
    let nextCbId = 100;
    const unregistered: number[] = [];
    const invokeCalls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];

    const mockHost: HostSummary = {
      hostId: 'host-tauri-local',
      alias: 'Mac Studio · Tauri',
      osKind: 'macos',
      online: true,
      rttMs: 1,
      routeTier: 'tier0_ipc',
      lastEventSeq: 3,
      authorizedDeviceCount: 1,
    };

    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      transformCallback: (cb: (payload: unknown) => void) => {
        const id = nextCbId++;
        callbacks.set(id, cb);
        return id;
      },
      unregisterCallback: (id: number) => {
        unregistered.push(id);
        callbacks.delete(id);
      },
      invoke: async (cmd: string, args?: Record<string, unknown>) => {
        invokeCalls.push({ cmd, args });
        if (cmd === 'cc_detect_local_daemon') {
          return {
            hostId: 'host-tauri-local',
            hostAlias: 'Mac Studio · Tauri',
            ipcSocketPath: '/tmp/daemon.sock',
            pubkeyEd25519Hex: 'cc'.repeat(32),
          } satisfies LocalDaemonDescriptor;
        }
        if (cmd === 'cc_attach_local_daemon') {
          return mockHost;
        }
        return undefined;
      },
    };

    const bridge = createLiveClientBridge();
    expect(bridge.mode).toBe('desktop_tauri');

    const detected = await bridge.detectLocalDaemon?.();
    expect(detected?.hostId).toBe('host-tauri-local');

    const receivedEvents: EventEnvelope[] = [];
    const receivedConn: string[] = [];
    const receivedPairing: string[] = [];
    const unsubEvents = bridge.subscribeEvents('*', (evs) => receivedEvents.push(...evs));
    const unsubConn = bridge.subscribeConnectionEvents((e) => receivedConn.push(e.type));
    const unsubPair = bridge.subscribePairingEvents((e) => receivedPairing.push(e.type));

    // Single-flight cc_subscribe_desktop_events registered exactly once across 3 listeners
    const subCalls = invokeCalls.filter((c) => c.cmd === 'cc_subscribe_desktop_events');
    expect(subCalls).toHaveLength(1);
    const channelToken = subCalls[0]?.args?.onEvent as string;
    expect(channelToken).toMatch(/^__CHANNEL__:\d+$/);
    const cbId = Number(channelToken.split(':')[1]);
    const dispatch = callbacks.get(cbId);
    expect(dispatch).toBeDefined();

    // Deliver Tauri v2 `{ message, index }` wrapped packets OUT OF ORDER (index 1 before 0, then 2)
    // to prove ordered Channel buffering works for both `< 8 KiB` eval and `>= 8 KiB` fetch payloads!
    dispatch?.({
      index: 1,
      message: {
        kind: 'connection',
        event: { type: 'offline_command_consumed', clientCmdId: 'cmd-1', message: '已执行' },
      },
    });
    expect(receivedConn).toEqual([]); // Must wait for index 0 first!

    dispatch?.({
      index: 0,
      message: {
        kind: 'events',
        hostId: 'host-tauri-local',
        events: [
          {
            hostId: 'host-tauri-local',
            eventSeq: 4,
            projectId: null,
            taskId: null,
            sessionId: null,
            tsMs: Date.now(),
            causalityCmdId: null,
            event: {
              kind: 'turn_completed',
              turn_seq: 1,
              token_in: 10,
              token_out: 20,
              context_usage_pct: 5,
              duration_ms: 100,
            },
          },
        ],
      },
    });
    dispatch?.({
      index: 2,
      message: {
        kind: 'pairing',
        event: { type: 'sas_confirmed', host: mockHost, authorizedClients: null },
      },
    });

    expect(receivedEvents).toHaveLength(1);
    expect(receivedConn).toEqual(['offline_command_consumed']);
    expect(receivedPairing).toEqual(['sas_confirmed']);

    // Simulate Tauri v2 `{ end: true, index: 3 }` channel disconnect -> auto-resubscribes!
    vi.useFakeTimers();
    dispatch?.({ index: 3, end: true });
    expect(unregistered).toContain(cbId);
    await act(async () => {
      vi.advanceTimersByTime(300);
    });
    const subCallsAfterReconnect = invokeCalls.filter(
      (c) => c.cmd === 'cc_subscribe_desktop_events',
    );
    expect(subCallsAfterReconnect).toHaveLength(2);
    const cbId2 = Number((subCallsAfterReconnect[1]?.args?.onEvent as string).split(':')[1]);
    vi.useRealTimers();

    const attached = await bridge.attachLocalDaemon?.();
    expect(attached?.hostId).toBe('host-tauri-local');

    // Unsubscribing all listeners tears down the active channel cleanly
    unsubEvents();
    unsubConn();
    unsubPair();
    expect(unregistered).toContain(cbId2);
  });

  it('prevents stale cancelled attach from clearing a new attempt latency timers', async () => {
    vi.useFakeTimers();
    const resolvers: Array<(host: HostSummary) => void> = [];
    const baseBridge = createFixtureBridge();
    const descriptor: LocalDaemonDescriptor = {
      hostId: 'host-local-race',
      hostAlias: 'Mac Studio · 竞态测试',
      ipcSocketPath: '~/.cc-agent-rs/daemon.sock',
      pubkeyEd25519Hex: 'aa'.repeat(32),
    };
    const bridge: ClientBridge = {
      ...baseBridge,
      detectLocalDaemon: async () => descriptor,
      attachLocalDaemon: () =>
        new Promise<HostSummary>((resolve) => {
          resolvers.push(resolve);
        }),
    };

    renderWithBridge(bridge);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    // Attempt #1 stalls past 5s and is cancelled
    fireEvent.click(screen.getByTestId('local-daemon-attach-btn'));
    await act(async () => {
      vi.advanceTimersByTime(5100);
    });
    fireEvent.click(screen.getByTestId('local-daemon-cancel-btn'));

    // Attempt #2 begins
    fireEvent.click(screen.getByTestId('local-daemon-attach-btn'));
    // Stale Attempt #1 settles at 50ms -> MUST NOT wipe Attempt #2's 150ms/5000ms timers!
    await act(async () => {
      vi.advanceTimersByTime(50);
      resolvers[0]?.({
        hostId: 'host-local-race',
        alias: 'Mac Studio · 竞态测试',
        osKind: 'macos',
        online: true,
        rttMs: 1,
        routeTier: 'tier0_ipc',
        lastEventSeq: 1,
        authorizedDeviceCount: 1,
      });
      await Promise.resolve();
    });

    // Advance past 150ms -> Attempt #2 inline status MUST still appear!
    await act(async () => {
      vi.advanceTimersByTime(120);
    });
    expect(screen.getByTestId('local-daemon-inline-status').textContent).toContain(
      '正在通过本机 Tier-0 IPC 连接 cc-daemon…',
    );
  });
});
