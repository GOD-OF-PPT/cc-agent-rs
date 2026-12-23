import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type {
  EffectiveSettings,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  HostToolProbeItem,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  HostDoctorSettingsOverlay,
  buildHostSettingsPatch,
  effectiveSettingsToForm,
  formatToolVersion,
  hasDoctorEnvironmentWarning,
  mergeLocalDraftOntoRemote,
  validateHostSettingsForm,
} from '..';

const HOST: HostSummary = {
  hostId: 'host-mac-01',
  alias: 'MacBook-Pro-M4',
  osKind: 'macos',
  online: true,
  rttMs: 0,
  routeTier: 'tier0_ipc',
  lastEventSeq: 48,
  authorizedDeviceCount: 2,
};

const SNAPSHOT_ONLINE: HostConnectionSnapshot = {
  hostId: 'host-mac-01',
  hostAlias: 'MacBook-Pro-M4',
  phase: 'ready',
  routeTier: 'tier0_ipc',
  rttUs: 100,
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
  lastEventSeq: 48,
  statusError: null,
};

const BASE_SETTINGS: EffectiveSettings = {
  hostId: 'host-mac-01',
  defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: 'wss://relay.cc-agent.local/ws/e2ee',
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: '23:00',
  dndEndHhmm: '08:00',
  dndTimezone: 'Asia/Shanghai',
  equivalenceGroups: [],
  quotaWarningPct: 80,
};

const PARTIAL_TOOLS: HostToolProbeItem[] = [
  {
    tool: 'claude',
    installed: true,
    binaryPath: '/opt/homebrew/bin/claude',
    version: '2.1.40',
    authState: 'ready',
    installHint: null,
    authHint: null,
  },
  {
    tool: 'codex',
    installed: false,
    binaryPath: null,
    version: null,
    authState: 'auth_required',
    installHint: 'npm install -g @openai/codex',
    authHint: 'codex login',
  },
  {
    tool: 'agy',
    installed: false,
    binaryPath: null,
    version: null,
    authState: 'auth_required',
    installHint: 'brew install --cask antigravity',
    authHint: 'agy acp --login',
  },
  {
    tool: 'droid',
    installed: false,
    binaryPath: null,
    version: null,
    authState: 'auth_required',
    installHint: 'curl -fsSL https://app.factory.ai/cli | sh',
    authHint: 'droid login',
  },
  {
    tool: 'git',
    installed: true,
    binaryPath: '/opt/homebrew/bin/git',
    version: '2.49.0',
    authState: 'not_applicable',
    installHint: null,
    authHint: null,
  },
  {
    tool: 'gh',
    installed: true,
    binaryPath: '/opt/homebrew/bin/gh',
    version: '2.67.0',
    authState: 'auth_required',
    installHint: null,
    authHint: 'gh auth login',
  },
];

describe('S-07 settingsValidation & hasDoctorEnvironmentWarning', () => {
  afterEach(() => {
    cleanup();
    localStorage.clear();
  });

  it('validates relay URL scheme, paired DND window, and builds minimal patches', () => {
    const baseForm = effectiveSettingsToForm(BASE_SETTINGS);
    expect(validateHostSettingsForm(baseForm).valid).toBe(true);
    expect(buildHostSettingsPatch(baseForm, baseForm).isDirty).toBe(false);

    const badRelay = { ...baseForm, relayUrl: 'http://bad.example.com' };
    const relayCheck = validateHostSettingsForm(badRelay);
    expect(relayCheck.valid).toBe(false);
    expect(relayCheck.firstInvalidField).toBe('relayUrl');

    const unpairedDnd = { ...baseForm, dndStartHhmm: '22:00', dndEndHhmm: '' };
    const dndCheck = validateHostSettingsForm(unpairedDnd);
    expect(dndCheck.valid).toBe(false);
    expect(dndCheck.firstInvalidField).toBe('dndEndHhmm');

    const modified = { ...baseForm, relayUrl: '', permissionLevel: 'full_auto' as const };
    const { patch, isDirty } = buildHostSettingsPatch(baseForm, modified);
    expect(isDirty).toBe(true);
    expect(patch).toEqual({
      relayUrl: null,
      permissionLevel: 'full_auto',
    });
  });

  it('lights warning dot when git is missing or all four harnesses are unready', () => {
    const partialWithClaudeReady: HostDoctorReport = {
      hostId: 'host-mac-01',
      serviceActive: true,
      toolsJson: JSON.stringify(PARTIAL_TOOLS),
      checkedAtMs: Date.now(),
      discoveredModels: [],
      channels: [],
    };
    expect(hasDoctorEnvironmentWarning(partialWithClaudeReady)).toBe(false);

    const allHarnessesMissing: HostDoctorReport = {
      hostId: 'host-mac-01',
      serviceActive: true,
      toolsJson: JSON.stringify(
        PARTIAL_TOOLS.map((t) =>
          t.tool === 'claude' ? { ...t, installed: false, authState: 'auth_required' } : t,
        ),
      ),
      checkedAtMs: Date.now(),
      discoveredModels: [],
      channels: [],
    };
    expect(hasDoctorEnvironmentWarning(allHarnessesMissing)).toBe(true);

    const gitMissing: HostDoctorReport = {
      hostId: 'host-mac-01',
      serviceActive: true,
      toolsJson: JSON.stringify(
        PARTIAL_TOOLS.map((t) => (t.tool === 'git' ? { ...t, installed: false } : t)),
      ),
      checkedAtMs: Date.now(),
      discoveredModels: [],
      channels: [],
    };
    expect(hasDoctorEnvironmentWarning(gitMissing)).toBe(true);
  });

  it('renders Empty state, copies install command, guards invalid Relay URL, and shows remote conflict bar without clobbering dirty draft', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    });

    const onRunDoctor = vi.fn().mockResolvedValue(undefined);
    const onSaveHostSettings = vi.fn().mockResolvedValue({ queuedOffline: false });

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={() => {}}
            host={HOST}
            snapshot={SNAPSHOT_ONLINE}
            doctorReport={{
              hostId: HOST.hostId,
              serviceActive: false,
              toolsJson: '[]',
              checkedAtMs: 0,
              discoveredModels: [],
      channels: [],
            }}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={BASE_SETTINGS}
            settingsLoading={false}
            onRunDoctor={onRunDoctor}
            onSaveHostSettings={onSaveHostSettings}
            onOpenOfflineQueue={() => {}}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('doctor-empty-state')).toBeTruthy();

    // Update to partial missing doctor report and verify copy install command
    const report: HostDoctorReport = {
      hostId: HOST.hostId,
      serviceActive: true,
      toolsJson: JSON.stringify(PARTIAL_TOOLS),
      checkedAtMs: Date.now(),
      discoveredModels: [],
      channels: [],
    };
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={() => {}}
            host={HOST}
            snapshot={SNAPSHOT_ONLINE}
            doctorReport={report}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={BASE_SETTINGS}
            settingsLoading={false}
            onRunDoctor={onRunDoctor}
            onSaveHostSettings={onSaveHostSettings}
            onOpenOfflineQueue={() => {}}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId('doctor-copy-codex'));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith('npm install -g @openai/codex');
      expect(screen.getByTestId('doctor-copy-codex').textContent).toContain('已复制');
    });

    // Switch to Settings tab, enter dirty valid change, then simulate sibling device update
    fireEvent.click(screen.getByTestId('settings-tab-general'));
    const relayInput = screen.getByTestId('settings-relay-url-input') as HTMLInputElement;
    fireEvent.change(relayInput, { target: { value: 'wss://custom.local/ws' } });

    const siblingUpdated: EffectiveSettings = {
      ...BASE_SETTINGS,
      permissionLevel: 'full_auto',
      relayUrl: 'wss://sibling.example.com/ws',
    };
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={() => {}}
            host={HOST}
            snapshot={SNAPSHOT_ONLINE}
            doctorReport={report}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={siblingUpdated}
            settingsLoading={false}
            onRunDoctor={onRunDoctor}
            onSaveHostSettings={onSaveHostSettings}
            onOpenOfflineQueue={() => {}}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('settings-remote-conflict-banner')).toBeTruthy();
    expect(relayInput.value).toBe('wss://custom.local/ws');

    fireEvent.click(screen.getByTestId('settings-conflict-load-latest'));
    expect(relayInput.value).toBe('wss://sibling.example.com/ws');
  });

  it('formats semantic versions with v prefix and non-numeric statuses without v prefix (I-05 #1)', () => {
    expect(formatToolVersion('2.1.40')).toBe('v2.1.40');
    expect(formatToolVersion('探测超时')).toBe('探测超时');
    expect(formatToolVersion(null)).toBe('未检测到版本');
  });

  it('merges local draft onto sibling remote update without reverting untouched fields (I-02 #2)', () => {
    const base = effectiveSettingsToForm(BASE_SETTINGS);
    const localDraft = { ...base, relayUrl: 'wss://my-local-draft.example.com/ws' };
    const remote: EffectiveSettings = {
      ...BASE_SETTINGS,
      relayUrl: 'wss://sibling.example.com/ws',
      permissionLevel: 'full_auto',
      disposalPolicy: 'merge_and_push',
    };
    const { nextBaseline, nextForm } = mergeLocalDraftOntoRemote(base, localDraft, remote);
    expect(nextForm.relayUrl).toBe('wss://my-local-draft.example.com/ws');
    expect(nextForm.permissionLevel).toBe('full_auto');
    expect(nextForm.disposalPolicy).toBe('merge_and_push');

    const { patch, isDirty } = buildHostSettingsPatch(nextBaseline, nextForm);
    expect(isDirty).toBe(true);
    expect(patch).toEqual({ relayUrl: 'wss://my-local-draft.example.com/ws' });
  });

  it('isolates unsaved drafts strictly per hostId across host switches (HV-03)', () => {
    const hostB: HostSummary = {
      ...HOST,
      hostId: 'host-win11-02',
      alias: 'Win11-Workstation',
    };
    const settingsB: EffectiveSettings = {
      ...BASE_SETTINGS,
      hostId: hostB.hostId,
      relayUrl: 'wss://win11-ssot.example.com/ws',
    };
    const report: HostDoctorReport = {
      hostId: HOST.hostId,
      serviceActive: true,
      toolsJson: JSON.stringify(PARTIAL_TOOLS),
      checkedAtMs: Date.now(),
      discoveredModels: [],
      channels: [],
    };

    const { rerender } = render(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={() => {}}
            host={HOST}
            snapshot={SNAPSHOT_ONLINE}
            doctorReport={report}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={BASE_SETTINGS}
            settingsLoading={false}
            initialTab="settings"
            onRunDoctor={vi.fn().mockResolvedValue(undefined)}
            onSaveHostSettings={vi.fn().mockResolvedValue({ queuedOffline: false })}
            onOpenOfflineQueue={() => {}}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    const relayInput = screen.getByTestId('settings-relay-url-input') as HTMLInputElement;
    fireEvent.change(relayInput, { target: { value: 'wss://host-a-dirty.example.com/ws' } });
    expect(relayInput.value).toBe('wss://host-a-dirty.example.com/ws');

    // Switch to Host B -> Host A's dirty draft MUST NOT leak into Host B!
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={() => {}}
            host={hostB}
            snapshot={{ ...SNAPSHOT_ONLINE, hostId: hostB.hostId, hostAlias: hostB.alias }}
            doctorReport={{ ...report, hostId: hostB.hostId }}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={settingsB}
            settingsLoading={false}
            initialTab="settings"
            onRunDoctor={vi.fn().mockResolvedValue(undefined)}
            onSaveHostSettings={vi.fn().mockResolvedValue({ queuedOffline: false })}
            onOpenOfflineQueue={() => {}}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect((screen.getByTestId('settings-relay-url-input') as HTMLInputElement).value).toBe(
      'wss://win11-ssot.example.com/ws',
    );

    // Switch back to Host A -> Host A's dirty draft MUST still be intact!
    rerender(
      <ThemeProvider initialTheme="dark">
        <OverlayStackProvider>
          <HostDoctorSettingsOverlay
            open
            onClose={() => {}}
            host={HOST}
            snapshot={SNAPSHOT_ONLINE}
            doctorReport={report}
            doctorLoading={false}
            doctorError={null}
            effectiveSettings={BASE_SETTINGS}
            settingsLoading={false}
            initialTab="settings"
            onRunDoctor={vi.fn().mockResolvedValue(undefined)}
            onSaveHostSettings={vi.fn().mockResolvedValue({ queuedOffline: false })}
            onOpenOfflineQueue={() => {}}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect((screen.getByTestId('settings-relay-url-input') as HTMLInputElement).value).toBe(
      'wss://host-a-dirty.example.com/ws',
    );
  });

  it('shows selectable manual-copy fallback when clipboard fails (M-01) and rolls back local pref on storage failure (M-02)', async () => {
    const writeText = vi.fn().mockRejectedValue(new Error('Clipboard denied'));
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    });
    const origExecCommand = document.execCommand;
    document.execCommand = vi.fn().mockReturnValue(false);

    const report: HostDoctorReport = {
      hostId: HOST.hostId,
      serviceActive: true,
      toolsJson: JSON.stringify(PARTIAL_TOOLS),
      checkedAtMs: Date.now(),
      discoveredModels: [],
      channels: [],
    };

    try {
      render(
        <ThemeProvider initialTheme="dark">
          <OverlayStackProvider>
            <HostDoctorSettingsOverlay
              open
              onClose={() => {}}
              host={HOST}
              snapshot={SNAPSHOT_ONLINE}
              doctorReport={report}
              doctorLoading={false}
              doctorError={null}
              effectiveSettings={BASE_SETTINGS}
              settingsLoading={false}
              onRunDoctor={vi.fn().mockResolvedValue(undefined)}
              onSaveHostSettings={vi.fn().mockResolvedValue({ queuedOffline: false })}
              onOpenOfflineQueue={() => {}}
            />
          </OverlayStackProvider>
        </ThemeProvider>,
      );

      fireEvent.click(screen.getByTestId('doctor-copy-codex'));
      await waitFor(() => {
        expect(screen.getByTestId('doctor-manual-copy-fallback')).toBeTruthy();
      });
      const manualInput = screen.getByTestId('doctor-manual-copy-input') as HTMLInputElement;
      expect(manualInput.value).toBe('npm install -g @openai/codex');
      expect(manualInput.readOnly).toBe(true);

      // Switch to Settings tab and force localStorage.setItem to throw (`M-02`)
      fireEvent.click(screen.getByTestId('settings-tab-general'));
      expect(screen.getByTestId('pref-ligatures-off').getAttribute('aria-checked')).toBe('true');

      const setItemSpy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
        throw new DOMException('QuotaExceededError');
      });
      try {
        fireEvent.click(screen.getByTestId('pref-ligatures-on'));
        expect(screen.getByTestId('settings-local-pref-notice')).toBeTruthy();
        // State MUST remain rolled back to `off` (`false`)!
        expect(screen.getByTestId('pref-ligatures-off').getAttribute('aria-checked')).toBe('true');
        expect(document.documentElement.dataset.codeLigatures).toBe('off');
      } finally {
        setItemSpy.mockRestore();
      }
    } finally {
      document.execCommand = origExecCommand;
    }
  });
});
