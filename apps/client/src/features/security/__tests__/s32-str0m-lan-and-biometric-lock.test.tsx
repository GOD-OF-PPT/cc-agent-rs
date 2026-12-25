import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BridgeProvider } from '../../../bridge/BridgeContext';
import { createFixtureBridge, type PairingFixtureController } from '../../../bridge/fixture-bridge';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import { PairingWorkspaceView } from '../../pairing/PairingWorkspaceView';
import { QuickApprovalStandaloneWindow } from '../../native-shell';
import * as nativeShellModel from '../../native-shell/nativeShellModel';
import {
  BIOMETRIC_LOCK_STORAGE_KEY,
  broadcastBiometricLockedState,
  clearLocalDeviceCacheForReset,
  readBiometricLockConfig,
  writeBiometricLockConfig,
  type WebAuthnMockAdapter,
} from '../biometricVault';

function getController(): PairingFixtureController {
  const ctrl = (window as unknown as { __CC_PAIRING_FIXTURE__?: PairingFixtureController })
    .__CC_PAIRING_FIXTURE__;
  if (!ctrl) throw new Error('missing __CC_PAIRING_FIXTURE__');
  return ctrl;
}

function setWebAuthnMock(mock: WebAuthnMockAdapter | undefined): void {
  (window as unknown as { __CC_WEBAUTHN_MOCK__?: WebAuthnMockAdapter }).__CC_WEBAUTHN_MOCK__ = mock;
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  setWebAuthnMock(undefined);
  vi.useRealTimers();
});

describe('S-32 iOS str0m LAN Direct Upgrade & Client-Local WebAuthn / Face ID Lock Gate', () => {
  it('promotes Tier-3 WSS -> str0m LAN direct with 0 VPS relay traffic, handles AP isolation 1.5s budget silently, and falls back to WSS seamlessly', async () => {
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
      ctrl.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      await Promise.resolve();
    });

    // Starts on Tier-3 WSS
    expect(screen.getByTestId('host-connection-pill').textContent).toContain('中继加密 · 46 ms');

    // Open diagnostics -> click [重新探测局域网直连] -> upgrades to str0m WebRTC LAN direct
    fireEvent.click(screen.getByTestId('host-switcher-btn'));
    expect(screen.getByTestId('diag-relay-mode-notice').textContent).toContain(
      '当前经中继通道加密连接',
    );
    expect(screen.getByTestId('diag-probe-lan-btn')).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByTestId('diag-probe-lan-btn'));
      vi.advanceTimersByTime(100);
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByTestId('host-connection-pill').textContent).toContain(
      '局域网直连 (str0m · 1.4 ms)',
    );
    expect(screen.getByTestId('diag-str0m-active-banner').textContent).toContain(
      '当前实时数据流不经 VPS 中继',
    );
    expect(screen.getByTestId('diag-relay-offloaded').textContent).toContain('100%');

    // Simulate 5G handover -> falls back silently to WSS with continuous events, fallback notice, and zero red error banner
    await act(async () => {
      ctrl.transitionS32LanState('fallback_5g_wss');
      await Promise.resolve();
    });
    expect(screen.getByTestId('host-connection-pill').textContent).toContain('中继加密 · 44 ms');
    expect(screen.getByTestId('diag-relay-mode-notice').textContent).toContain(
      '已无缝切回加密中继通道，事件序号连续无丢包',
    );
    expect(screen.queryByTestId('connection-status-error-banner')).toBeNull();

    // AP isolation (> 1,500 ms probe budget) -> converges at 1.5s without red error banner
    await act(async () => {
      ctrl.transitionS32LanState('ap_isolated_timeout');
      await Promise.resolve();
    });
    fireEvent.click(screen.getByTestId('diag-probe-lan-btn'));
    await act(async () => {
      vi.advanceTimersByTime(1_550);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId('diag-relay-mode-notice').textContent).toContain(
      '已静默维持加密中继通道',
    );
    expect(screen.queryByTestId('connection-status-error-banner')).toBeNull();

    // Legacy host without supportsStr0mLan -> hides probe button & shows upgrade hint in Diagnostics + Host Doctor
    await act(async () => {
      ctrl.transitionS32LanState('legacy_no_str0m');
      await Promise.resolve();
    });
    expect(screen.queryByTestId('diag-probe-lan-btn')).toBeNull();
    expect(screen.getByTestId('diag-str0m-legacy-notice').textContent).toContain(
      '暂不支持 str0m 局域网直连',
    );
  });

  it('enables Client-Local WebAuthn without Host SSoT dirty side-effects, hides business plaintext & blocks Cmd+K while locked, preserves draft, handles failure/stalled/disable & Arm-to-Confirm vault reset', async () => {
    let shouldFailNextVerify = false;
    let stallVerifyForever = false;

    setWebAuthnMock({
      isSupported: () => true,
      register: async () => ({
        credentialId: 'cred-s32-local-passkey-01',
        authenticatorLabel: 'Face ID / Touch ID',
      }),
      verify: async (_credId, signal) => {
        if (stallVerifyForever) {
          return new Promise<void>((_resolve, reject) => {
            signal?.addEventListener('abort', () => reject(new Error('aborted')));
          });
        }
        if (shouldFailNextVerify) {
          shouldFailNextVerify = false;
          throw new Error('user cancelled biometric prompt');
        }
      },
    });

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
      ctrl.runScenarioS32WebauthnFaceIdLockAndDraftPreservation();
      await Promise.resolve();
    });

    // Type an uncommitted Composer draft before locking
    const composer = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    fireEvent.change(composer, {
      target: { value: '草稿防丢失验证：切后台锁屏并解锁后必须原样保留' },
    });
    expect(composer.value).toBe('草稿防丢失验证：切后台锁屏并解锁后必须原样保留');

    // Topbar lock button is hidden while biometric gate is disabled
    expect(screen.queryByTestId('topbar-lock-now-btn')).toBeNull();

    // Open Settings -> General tab -> Client-Local Biometric section
    fireEvent.click(screen.getByTestId('topbar-doctor-settings-btn'));
    fireEvent.click(screen.getByTestId('settings-tab-general'));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByTestId('settings-section-biometric-lock').textContent).toContain(
      '仅对当前设备生效，不同步至宿主机',
    );

    // Enable biometric lock via WebAuthn register
    await act(async () => {
      fireEvent.click(screen.getByTestId('biometric-enable-btn'));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId('biometric-enabled-badge')).toBeTruthy();
    expect(readBiometricLockConfig().enabled).toBe(true);
    expect(localStorage.getItem(BIOMETRIC_LOCK_STORAGE_KEY)).toContain('cred-s32-local-passkey-01');

    // Change timeout strategy to 0s (Client-Local instant < 16ms) -> MUST NOT dirty Host SSoT save button!
    fireEvent.click(screen.getByTestId('biometric-timeout-0'));
    expect(readBiometricLockConfig().timeoutSec).toBe(0);
    const saveHostBtn = screen.getByTestId('settings-save-btn') as HTMLButtonElement;
    expect(saveHostBtn.disabled).toBe(true);

    // Trigger immediate lock verification -> workspace DOM & sensitive plaintext completely unmounted!
    fireEvent.click(screen.getByTestId('biometric-lock-now-btn'));
    const lockScreen = screen.getByTestId('biometric-lock-screen');
    expect(lockScreen.textContent).toContain('应用已锁定 · 请验证身份后查看');
    expect(lockScreen.textContent).not.toContain('iOS str0m 局域网零中继直连');
    expect(lockScreen.textContent).not.toContain('MacBook-Pro-M4');
    expect(screen.queryByTestId('stream-composer-textarea')).toBeNull();

    // Global Cmd+K shortcut MUST be blocked while locked
    fireEvent.keyDown(window, { key: 'k', metaKey: true });
    expect(screen.queryByTestId('global-command-palette')).toBeNull();

    // Simulate WebAuthn verification failure -> stacked ErrorBanner + stays locked
    shouldFailNextVerify = true;
    await act(async () => {
      fireEvent.click(screen.getByTestId('biometric-unlock-btn'));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId('biometric-lock-error-banner')).toBeTruthy();
    expect(screen.getByTestId('biometric-lock-screen')).toBeTruthy();

    // Simulate > 5s stalled verification -> stalled escape hatch appears & cancels cleanly
    vi.useFakeTimers();
    stallVerifyForever = true;
    fireEvent.click(screen.getByTestId('biometric-unlock-btn'));
    await act(async () => {
      vi.advanceTimersByTime(5_100);
      await Promise.resolve();
    });
    expect(screen.getByTestId('biometric-unlock-phase-stalled')).toBeTruthy();
    fireEvent.click(screen.getByTestId('biometric-unlock-stalled-cancel'));
    expect(screen.queryByTestId('biometric-unlock-phase-stalled')).toBeNull();
    stallVerifyForever = false;
    vi.useRealTimers();

    // Successful unlock -> restores workspace & uncommitted Composer draft verbatim!
    await act(async () => {
      fireEvent.click(screen.getByTestId('biometric-unlock-btn'));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByTestId('biometric-lock-screen')).toBeNull();
    const restoredComposer = screen.getByTestId('stream-composer-textarea') as HTMLTextAreaElement;
    expect(restoredComposer.value).toBe('草稿防丢失验证：切后台锁屏并解锁后必须原样保留');
    expect(screen.getByTestId('topbar-lock-now-btn')).toBeTruthy();

    // Lock again from topbar quick button -> verify Arm-to-Confirm zero-dead-end reset returns to empty pairing state
    fireEvent.click(screen.getByTestId('topbar-lock-now-btn'));
    expect(screen.getByTestId('biometric-lock-screen')).toBeTruthy();
    const resetBtn = screen.getByTestId('biometric-reset-vault-btn');
    fireEvent.click(resetBtn); // 1st click arms
    expect(resetBtn.textContent).toContain('再次点击确认清除本机缓存并重新配对');
    await act(async () => {
      fireEvent.click(resetBtn); // 2nd click confirms
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByTestId('biometric-lock-screen')).toBeNull();
    expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    expect(readBiometricLockConfig().enabled).toBe(false);
  });

  it('guards biometric toggle cleanly when platform authenticator is unsupported (WEBAUTHN_UNSUPPORTED)', async () => {
    setWebAuthnMock({
      isSupported: () => false,
      register: async () => {
        throw new Error('unsupported');
      },
      verify: async () => {
        throw new Error('unsupported');
      },
    });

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
      ctrl.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      await Promise.resolve();
    });

    fireEvent.click(screen.getByTestId('topbar-doctor-settings-btn'));
    fireEvent.click(screen.getByTestId('settings-tab-general'));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByTestId('biometric-unsupported-notice').textContent).toContain(
      '当前浏览器环境不支持本机 WebAuthn 生物识别认证器',
    );
    const enableBtn = screen.getByTestId('biometric-enable-btn') as HTMLButtonElement;
    expect(enableBtn.disabled).toBe(true);

    // Pre-existing enabled config under unsupported browser MUST also guard biometric-disable-btn
    act(() => {
      writeBiometricLockConfig({
        enabled: true,
        credentialId: 'cred-preexisting',
        timeoutSec: 60,
        registeredAtMs: Date.now(),
        authenticatorLabel: 'Face ID / Touch ID',
      });
    });
    const disableBtn = screen.getByTestId('biometric-disable-btn') as HTMLButtonElement;
    expect(disableBtn.disabled).toBe(true);
  });

  it('synchronizes biometric lock shield and vault reset atomically into QuickApprovalStandaloneWindow', async () => {
    setWebAuthnMock({
      isSupported: () => true,
      register: async () => ({
        credentialId: 'cred-s32-cross-window',
        authenticatorLabel: 'Touch ID / Face ID',
      }),
      verify: async () => {},
    });

    writeBiometricLockConfig({
      enabled: true,
      credentialId: 'cred-s32-cross-window',
      timeoutSec: 0,
      registeredAtMs: Date.now(),
      authenticatorLabel: 'Touch ID / Face ID',
    });
    broadcastBiometricLockedState(true);

    const bridge = createFixtureBridge();
    const ctrl = getController();
    ctrl.runScenarioS31DesktopVibrancyTrayAndQuickApproval();

    render(
      <ThemeProvider>
        <BridgeProvider bridge={bridge}>
          <OverlayStackProvider>
            <QuickApprovalStandaloneWindow />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    // Standalone window opening while locked MUST boot directly behind biometric shield (0 approval text leaked)
    const lockScreen = screen.getByTestId('biometric-lock-screen');
    expect(lockScreen.textContent).toContain('应用已锁定 · 请验证身份后查看');
    expect(lockScreen.textContent).not.toContain('cargo test');
    expect(screen.queryByTestId('quick-approval-standalone-window')).toBeNull();

    // Resetting local vault from standalone window MUST also wipe bridge hosts so refreshAll cannot resurrect them
    const resetBtn = screen.getByTestId('biometric-reset-vault-btn');
    fireEvent.click(resetBtn);
    await act(async () => {
      fireEvent.click(resetBtn);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(await bridge.listHosts()).toEqual([]);
    expect(readBiometricLockConfig().enabled).toBe(false);
  });

  it('prevents in-flight reconnectHostNow/probeLanDirect from resurrecting state after local vault reset and invokes resetLocalDeviceCache once', async () => {
    setWebAuthnMock({
      isSupported: () => true,
      register: async () => ({
        credentialId: 'cred-s32-inflight-reset',
        authenticatorLabel: 'Face ID / Touch ID',
      }),
      verify: async () => {},
    });

    const baseBridge = createFixtureBridge();
    let resolvePendingReconnect: ((snap: Awaited<ReturnType<typeof baseBridge.reconnectHostNow>>) => void) | null =
      null;
    const resetSpy = vi.fn(async () => {
      await baseBridge.resetLocalDeviceCache?.();
      resolvePendingReconnect?.({
        hostId: 'host-mac-studio-01',
        hostAlias: 'MacBook-Pro-M4',
        phase: 'offline',
        routeTier: 'offline',
        rttUs: null,
        clientProtocolMajor: 2,
        clientProtocolMinor: 0,
        capabilities: {
          protocolMajor: 2,
          protocolMinor: 0,
          supportsTurnRollback: true,
          supportsRemoteClone: true,
          supportsRmcpTeam: true,
          supportsStr0mLan: true,
        },
        relayReachable: false,
        offlineQueuedCount: 0,
        offlineUsedBytes: 0,
        offlineQuotaBytes: 8 * 1024 * 1024,
        lastEventSeq: 0,
        statusError: null,
      });
    });

    const wrappedBridge = {
      ...baseBridge,
      reconnectHostNow: vi.fn(
        () =>
          new Promise<Awaited<ReturnType<typeof baseBridge.reconnectHostNow>>>((resolve) => {
            resolvePendingReconnect = resolve;
          }),
      ),
      resetLocalDeviceCache: resetSpy,
    };

    render(
      <ThemeProvider>
        <BridgeProvider bridge={wrappedBridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const ctrl = getController();
    await act(async () => {
      ctrl.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      await Promise.resolve();
    });

    // Enable biometric lock and start an in-flight reconnectHostNow from diagnostics popover
    act(() => {
      writeBiometricLockConfig({
        enabled: true,
        credentialId: 'cred-s32-inflight-reset',
        timeoutSec: 0,
        registeredAtMs: Date.now(),
        authenticatorLabel: 'Face ID / Touch ID',
      });
    });

    fireEvent.click(screen.getByTestId('host-switcher-btn'));
    fireEvent.click(screen.getByTestId('diag-reconnect-now-btn'));
    expect(wrappedBridge.reconnectHostNow).toHaveBeenCalledTimes(1);

    // Lock now and confirm Arm-to-Confirm vault reset while reconnectHostNow is still pending
    fireEvent.click(screen.getByTestId('topbar-lock-now-btn'));
    const resetBtn = screen.getByTestId('biometric-reset-vault-btn');
    fireEvent.click(resetBtn);
    await act(async () => {
      fireEvent.click(resetBtn);
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(resetSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    expect(screen.queryByTestId('host-connection-pill')).toBeNull();
  });

  it('prevents in-flight foreground catchup (online/visibilitychange) from resurrecting wiped state on cross-window vault reset', async () => {
    const baseBridge = createFixtureBridge();
    const pendingResolvers: Array<
      (snap: Awaited<ReturnType<typeof baseBridge.reconnectHostNow>>) => void
    > = [];
    const listQueueSpy = vi.fn(async () => []);

    const wrappedBridge = {
      ...baseBridge,
      reconnectHostNow: vi.fn(
        () =>
          new Promise<Awaited<ReturnType<typeof baseBridge.reconnectHostNow>>>((resolve) => {
            pendingResolvers.push(resolve);
          }),
      ),
      listOfflineQueue: listQueueSpy,
      resetLocalDeviceCache: vi.fn(async () => {
        await baseBridge.resetLocalDeviceCache?.();
        // Simulate live-bridge synchronously aborting/resolving the pending handshake before React re-renders
        for (const resolve of pendingResolvers.splice(0)) {
          resolve({
            hostId: 'host-mac-studio-01',
            hostAlias: 'MacBook-Pro-M4',
            phase: 'offline',
            routeTier: 'offline',
            rttUs: null,
            clientProtocolMajor: 2,
            clientProtocolMinor: 0,
            capabilities: {
              protocolMajor: 2,
              protocolMinor: 0,
              supportsTurnRollback: true,
              supportsRemoteClone: true,
              supportsRmcpTeam: true,
              supportsStr0mLan: true,
            },
            relayReachable: false,
            offlineQueuedCount: 0,
            offlineUsedBytes: 0,
            offlineQuotaBytes: 8 * 1024 * 1024,
            lastEventSeq: 0,
            statusError: null,
          });
        }
      }),
    };

    render(
      <ThemeProvider>
        <BridgeProvider bridge={wrappedBridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const ctrl = getController();
    await act(async () => {
      ctrl.runScenarioS32Str0mLanDirectUpgradeAnd5gFallback();
      await Promise.resolve();
    });

    const queueCallsBefore = listQueueSpy.mock.calls.length;
    // Trigger foreground catchup via window 'online' event -> leaves reconnectHostNow pending
    act(() => {
      window.dispatchEvent(new Event('online'));
    });
    expect(wrappedBridge.reconnectHostNow).toHaveBeenCalledTimes(1);

    // Cross-window vault reset fires while triggerForegroundCatchup is mid-flight
    await act(async () => {
      clearLocalDeviceCacheForReset();
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    expect(screen.queryByTestId('host-connection-pill')).toBeNull();
    // triggerForegroundCatchup MUST bail before fetching listOfflineQueue or resurrecting snapshot
    expect(listQueueSpy.mock.calls.length).toBe(queueCallsBefore);
  });

  it('wipes in-memory streamCachesByHostRef on local vault reset so re-pairing the same hostId+taskId never resurrects pre-wipe stream plaintext and re-hydrates cold events', async () => {
    setWebAuthnMock({
      isSupported: () => true,
      register: async () => ({
        credentialId: 'cred-s32-stream-wipe',
        authenticatorLabel: 'Face ID / Touch ID',
      }),
      verify: async () => {},
    });

    const baseBridge = createFixtureBridge();
    let afterVaultReset = false;
    const fetchEventsSpy = vi.fn(
      async (hostId: string, taskId: string, beforeSeq: number, limit: number) => {
        if (!afterVaultReset) {
          return [
            {
              hostId,
              eventSeq: 1,
              projectId: 'proj-s32-mac',
              taskId,
              sessionId: 'sess-pre-wipe',
              tsMs: 1_760_000_001_000,
              causalityCmdId: null,
              event: {
                kind: 'message_delta' as const,
                text: 'PRE_WIPE_STREAM_PLAINTEXT_8842',
              },
            },
          ];
        }
        const _unused = beforeSeq + limit;
        void _unused;
        return [
          {
            hostId,
            eventSeq: 101,
            projectId: 'proj-s32-mac',
            taskId,
            sessionId: 'sess-post-repair',
            tsMs: 1_760_000_099_000,
            causalityCmdId: null,
            event: {
              kind: 'message_delta' as const,
              text: 'POST_REPAIR_FRESH_STREAM_9917',
            },
          },
        ];
      },
    );

    const wrappedBridge = {
      ...baseBridge,
      fetchEventsBefore: fetchEventsSpy,
    };

    render(
      <ThemeProvider>
        <BridgeProvider bridge={wrappedBridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const ctrl = getController();
    await act(async () => {
      ctrl.runScenarioS32WebauthnFaceIdLockAndDraftPreservation();
      await Promise.resolve();
      await Promise.resolve();
    });

    // Pre-wipe stream plaintext is rendered & hydrated into streamCachesByHostRef
    expect(document.body.textContent).toContain('PRE_WIPE_STREAM_PLAINTEXT_8842');
    const fetchesBeforeReset = fetchEventsSpy.mock.calls.length;
    expect(fetchesBeforeReset).toBeGreaterThanOrEqual(1);

    // Seed a colon-prefixed Goal 2.0 contract draft in localStorage alongside the hydrated stream
    const goalDraftKey = 'cc-agent:goal-draft:host-mac-studio-01:task-s32-mac-01';
    localStorage.setItem(goalDraftKey, JSON.stringify({ objective: 'SECRET_GOAL_DRAFT_S32' }));

    // Enable lock, lock now, and trigger Arm-to-Confirm vault reset
    act(() => {
      writeBiometricLockConfig({
        enabled: true,
        credentialId: 'cred-s32-stream-wipe',
        timeoutSec: 0,
        registeredAtMs: Date.now(),
        authenticatorLabel: 'Face ID / Touch ID',
      });
    });
    fireEvent.click(screen.getByTestId('topbar-lock-now-btn'));
    const resetBtn = screen.getByTestId('biometric-reset-vault-btn');
    fireEvent.click(resetBtn);
    await act(async () => {
      fireEvent.click(resetBtn);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    expect(localStorage.getItem(goalDraftKey)).toBeNull();

    // Re-pair / re-enter the exact same hostId + taskId in the same mounted workspace
    afterVaultReset = true;
    await act(async () => {
      ctrl.runScenarioS32WebauthnFaceIdLockAndDraftPreservation();
      await Promise.resolve();
      await Promise.resolve();
    });

    // Must NOT show pre-wipe stream plaintext & MUST perform fresh cold hydration via fetchEventsBefore
    expect(fetchEventsSpy.mock.calls.length).toBeGreaterThan(fetchesBeforeReset);
    expect(document.body.textContent).toContain('POST_REPAIR_FRESH_STREAM_9917');
    expect(document.body.textContent).not.toContain('PRE_WIPE_STREAM_PLAINTEXT_8842');
  });

  it('prevents an in-flight mutation (create_task) from writing cc-agent-pending-offline-tasks-v1 after vault reset', async () => {
    const baseBridge = createFixtureBridge();
    let resolvePendingSend: ((res: { clientCmdId: string; queuedOffline: boolean }) => void) | null =
      null;
    const wrappedBridge = {
      ...baseBridge,
      sendCommand: vi.fn(
        (hostId: string, command: Parameters<typeof baseBridge.sendCommand>[1], opts?: { preferOfflineMailbox?: boolean }) => {
          if (command.type === 'create_task') {
            return new Promise<{ clientCmdId: string; queuedOffline: boolean }>((resolve) => {
              resolvePendingSend = resolve;
            });
          }
          return baseBridge.sendCommand(hostId, command, opts);
        },
      ),
    };

    render(
      <ThemeProvider>
        <BridgeProvider bridge={wrappedBridge}>
          <OverlayStackProvider>
            <PairingWorkspaceView />
          </OverlayStackProvider>
        </BridgeProvider>
      </ThemeProvider>,
    );

    const ctrl = getController();
    await act(async () => {
      ctrl.runScenarioS32WebauthnFaceIdLockAndDraftPreservation();
      await Promise.resolve();
      await Promise.resolve();
    });

    // Open New Task modal from sidebar button and start an in-flight create_task command
    fireEvent.click(screen.getByTestId('project-new-task-btn-proj-s32-mac'));
    fireEvent.change(screen.getByTestId('create-task-title-input'), {
      target: { value: 'Pre-Reset Inflght Task' },
    });
    fireEvent.click(screen.getByTestId('create-task-submit-btn'));
    expect(resolvePendingSend).not.toBeNull();

    // Trigger cross-window vault reset while create_task sendCommand is still pending
    await act(async () => {
      clearLocalDeviceCacheForReset();
      resolvePendingSend?.({ clientCmdId: 'cmd-stale-create-01', queuedOffline: true });
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(screen.getByTestId('home-empty-state')).toBeTruthy();
    expect(localStorage.getItem('cc-agent-pending-offline-tasks-v1')).toBeNull();
  });

  it('QuickApprovalStandaloneWindow emits approval_mutated during normal event-driven refreshAll but suppresses broadcast/refresh on concurrent vault reset', async () => {
    const broadcastSpy = vi.spyOn(nativeShellModel, 'postNativeShellBroadcast');
    try {
      const baseBridge = createFixtureBridge();
      const ctrl = getController();
      ctrl.runScenarioS31DesktopVibrancyTrayAndQuickApproval();

      let deferNextResolve = false;
      let resolveDeferredApproval:
        | ((res: { clientCmdId: string; queuedOffline: boolean }) => void)
        | null = null;
      const listInboxSpy = vi.fn(baseBridge.listUnifiedInbox.bind(baseBridge));
      const wrappedBridge = {
        ...baseBridge,
        listUnifiedInbox: listInboxSpy,
        sendCommand: vi.fn(
          (
            hostId: string,
            command: Parameters<typeof baseBridge.sendCommand>[1],
            opts?: { preferOfflineMailbox?: boolean },
          ) => {
            if (command.type === 'resolve_approval' && deferNextResolve) {
              return new Promise<{ clientCmdId: string; queuedOffline: boolean }>((resolve) => {
                resolveDeferredApproval = resolve;
              });
            }
            return baseBridge.sendCommand(hostId, command, opts);
          },
        ),
      };

      render(
        <ThemeProvider>
          <BridgeProvider bridge={wrappedBridge}>
            <OverlayStackProvider>
              <QuickApprovalStandaloneWindow />
            </OverlayStackProvider>
          </BridgeProvider>
        </ThemeProvider>,
      );

      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
      });

      // 1. Normal approval: FixtureBridge emits approval_resolved (triggering subscribeEvents -> refreshAll)
      //    BEFORE sendCommand returns; dedicated vaultResetEpochRef MUST still broadcast approval_mutated!
      broadcastSpy.mockClear();
      await act(async () => {
        fireEvent.click(screen.getByTestId('quick-approval-approve-btn'));
        await new Promise((r) => setTimeout(r, 80));
      });
      expect(broadcastSpy).toHaveBeenCalledWith(
        expect.objectContaining({ type: 'approval_mutated' }),
      );

      // 2. Concurrent vault reset during pending resolve_approval: MUST suppress broadcast & post-reset refresh!
      await act(async () => {
        ctrl.runScenarioS31DesktopVibrancyTrayAndQuickApproval();
        await Promise.resolve();
        await Promise.resolve();
      });
      broadcastSpy.mockClear();
      deferNextResolve = true;
      fireEvent.click(screen.getByTestId('quick-approval-approve-btn'));
      expect(resolveDeferredApproval).not.toBeNull();
      const inboxCallsBeforeReset = listInboxSpy.mock.calls.length;

      await act(async () => {
        clearLocalDeviceCacheForReset();
        resolveDeferredApproval?.({ clientCmdId: 'cmd-stale-appr', queuedOffline: false });
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();
      });

      expect(broadcastSpy).not.toHaveBeenCalledWith(
        expect.objectContaining({ type: 'approval_mutated' }),
      );
      expect(listInboxSpy.mock.calls.length).toBe(inboxCallsBeforeReset);
      expect(await wrappedBridge.listHosts()).toEqual([]);
    } finally {
      broadcastSpy.mockRestore();
    }
  });
});
