import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge, type PairingFixtureController } from '../../../bridge/fixture-bridge';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { PairingWorkspaceView } from '../../pairing/PairingWorkspaceView';
import {
  describeHostCapabilities,
  formatCompactRouteTierLabel,
  formatOfflineSkipReason,
  formatQuotaRatioMiB,
  formatRouteTierLabel,
  formatRttUs,
  hasMinorVersionLag,
} from '../routeFormatting';

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

function getController(): PairingFixtureController {
  const ctrl = (window as unknown as { __CC_PAIRING_FIXTURE__?: PairingFixtureController })
    .__CC_PAIRING_FIXTURE__;
  if (!ctrl) throw new Error('missing __CC_PAIRING_FIXTURE__');
  return ctrl;
}

describe('S-05 Four-Tier Connection Pill, Offline Mailbox Race & Skipped Draft Recovery', () => {
  it('formats sub-ms RTT, route tiers, MiB quota ratios, minor skew, and unlocked S-32 str0m capability', () => {
    expect(formatRouteTierLabel('tier0_ipc')).toBe('本机 IPC');
    expect(formatRouteTierLabel('tier1_lan_quic')).toBe('局域网 QUIC');
    expect(formatRouteTierLabel('tier1_lan_quic', 'str0m_webrtc')).toBe('局域网直连 (str0m)');
    expect(formatRouteTierLabel('tier2_p2p_quic')).toBe('P2P 直连');
    expect(formatRouteTierLabel('tier3_relay_wss')).toBe('中继加密');
    expect(formatRouteTierLabel('offline')).toBe('离线');
    expect(formatCompactRouteTierLabel('tier0_ipc')).toBe('IPC');
    expect(formatCompactRouteTierLabel('tier1_lan_quic', 'str0m_webrtc')).toBe('局域网直连');

    expect(formatRttUs(100)).toBe('0.1 ms');
    expect(formatRttUs(1_400)).toBe('1.4 ms');
    expect(formatRttUs(18_000)).toBe('18 ms');
    expect(formatRttUs(46_000)).toBe('46 ms');
    expect(formatRttUs(null)).toBeNull();

    expect(formatQuotaRatioMiB(419_430, 8 * 1024 * 1024)).toBe('0.4 / 8 MiB');
    expect(formatQuotaRatioMiB(8 * 1024 * 1024, 8 * 1024 * 1024)).toBe('8 / 8 MiB');
    expect(formatOfflineSkipReason('turn_seq_stale')).toContain('轮次已推进');

    const caps = {
      protocolMajor: 2,
      protocolMinor: 0,
      supportsTurnRollback: false,
      supportsRemoteClone: true,
      supportsRmcpTeam: true,
      supportsStr0mLan: false,
    };
    const displayedCaps = describeHostCapabilities(caps);
    expect(displayedCaps).toHaveLength(4);
    expect(displayedCaps.some((c) => c.label.includes('str0m WebRTC'))).toBe(true);

    expect(
      hasMinorVersionLag({
        hostId: 'h1',
        hostAlias: 'Mac',
        phase: 'ready',
        routeTier: 'tier0_ipc',
        rttUs: 100,
        clientProtocolMajor: 2,
        clientProtocolMinor: 1,
        capabilities: caps,
        relayReachable: true,
        offlineQueuedCount: 0,
        offlineUsedBytes: 0,
        offlineQuotaBytes: 8 * 1024 * 1024,
        lastEventSeq: 10,
        statusError: null,
      }),
    ).toBe(true);
  });

  it('honors 0–150ms silent reconnect window before showing reconnecting copy and handles ALREADY_CONSUMED calmly', async () => {
    vi.useFakeTimers();
    const bridge = createFixtureBridge();
    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const ctrl = getController();
    await act(async () => {
      ctrl.runScenarioTierSwitchAndOfflineVps('tier0');
      await Promise.resolve();
    });
    expect(screen.getByTestId('host-connection-pill').textContent).toContain(
      'MacBook-Pro-M4 · 本机 IPC · 0.1 ms',
    );

    // 0-150ms silent reconnect window: must NOT flash reconnecting copy immediately
    act(() => {
      ctrl.runScenarioTierSwitchAndOfflineVps('reconnecting');
    });
    act(() => {
      vi.advanceTimersByTime(100);
    });
    expect(screen.getByTestId('host-connection-pill').textContent).not.toContain('正在重连');

    // >150ms reveals inline reconnecting copy
    act(() => {
      vi.advanceTimersByTime(60);
    });
    expect(screen.getByTestId('host-connection-pill').textContent).toContain(
      '正在重连 MacBook-Pro-M4…',
    );

    // Offline mailbox ALREADY_CONSUMED race shows calm non-error notice instead of red error banner
    await act(async () => {
      ctrl.setRevokeLatencyMs(0);
      ctrl.runScenarioMailboxQueueAndFull('offline_2_items');
      ctrl.runScenarioMailboxQueueAndFull('mark_next_revoke_consumed');
      await Promise.resolve();
    });

    fireEvent.click(screen.getByTestId('offline-banner-open-queue-btn'));
    const revokeBtn = screen.getByTestId('mailbox-revoke-0501');
    await act(async () => {
      fireEvent.click(revokeBtn);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId('mailbox-consumed-notice').textContent).toContain(
      '宿主机已上线接收执行',
    );
    expect(screen.queryByTestId('connection-status-error-banner')).toBeNull();
  });

  it('restores OfflineCommandSkipped draft verbatim to scoped draft slot and focuses input', async () => {
    const bridge = createFixtureBridge();
    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const ctrl = getController();
    await act(async () => {
      ctrl.runScenarioOfflineSkippedAndSkew('skipped_with_draft');
      await Promise.resolve();
    });

    expect(screen.getByTestId('offline-skipped-banner')).toBeTruthy();
    fireEvent.click(screen.getByTestId('restore-skipped-draft-btn'));

    const input = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    expect(input.value).toBe('请重构 cc-transport 四级路由重连状态机并验证 20 次切网追平');
    expect(localStorage.getItem('cc-agent-draft:host-mac-studio-01:task-default')).toBe(
      '请重构 cc-transport 四级路由重连状态机并验证 20 次切网追平',
    );
  });

  it('triggers foreground catch-up on visibilitychange and surfaces non-ALREADY_CONSUMED revoke errors cleanly', async () => {
    const baseBridge = createFixtureBridge();
    const reconnectSpy = vi.spyOn(baseBridge, 'reconnectHostNow');
    const sendCmdSpy = vi.spyOn(baseBridge, 'sendCommand').mockRejectedValueOnce({
      code: 'RELAY_UNREACHABLE',
      hostId: 'Win11-Workstation',
      harness: null,
      summary: '无法连接零知识中继节点，撤回离线指令失败',
      recovery: { kind: 'reconnect_now', label: '立即重连' },
    });

    render(
      <ThemeProvider>
        <BridgeProvider bridge={baseBridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const ctrl = getController();
    await act(async () => {
      ctrl.setReconnectLatencyMs(0);
      ctrl.runScenarioMailboxQueueAndFull('offline_2_items');
      await Promise.resolve();
    });

    // 1. Simulate visibilitychange wake -> MUST immediately call reconnectHostNow for foreground catch-up
    const callsBefore = reconnectSpy.mock.calls.length;
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(reconnectSpy.mock.calls.length).toBeGreaterThan(callsBefore);

    // 2. Re-enter offline 2 items & trigger non-ALREADY_CONSUMED revoke error ->
    // MUST render structured ErrorBanner AND release loading state cleanly!
    await act(async () => {
      ctrl.runScenarioMailboxQueueAndFull('offline_2_items');
      await Promise.resolve();
    });
    fireEvent.click(screen.getByTestId('offline-banner-open-queue-btn'));
    const revokeBtn = screen.getByTestId('mailbox-revoke-0501') as HTMLButtonElement;
    await act(async () => {
      fireEvent.click(revokeBtn);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(sendCmdSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('mailbox-action-error-banner').textContent).toContain(
      '无法连接零知识中继节点',
    );
    expect(revokeBtn.disabled).toBe(false);
  });
});
