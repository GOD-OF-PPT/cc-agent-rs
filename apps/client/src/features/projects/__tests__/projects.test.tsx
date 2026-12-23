import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type {
  EffectiveSettings,
  HostConnectionSnapshot,
  HostSummary,
  ProjectPathPreflight,
  ProjectSummary,
} from '../../../bridge/generated';
import { OverlayStackProvider, ThemeProvider } from '../../../design-system';
import {
  AddProjectOverlay,
  ProjectSettingsOverlay,
  buildProjectSettingsPatch,
  deriveDefaultCloneDirName,
  hitsLayer0DangerGuard,
  mergeLocalProjectDraftOntoRemote,
  normalizeDisplayRepoPath,
  projectToSettingsForm,
  validateCloneRepoUrl,
  validateDeployCommand,
  validateMaxConcurrent,
  validateSafeCommandEntry,
  validateTargetDirName,
} from '..';

const HOST_A: HostSummary = {
  hostId: 'host-mac-01',
  alias: 'MacBook-Pro-M4',
  osKind: 'macos',
  online: true,
  rttMs: 0,
  routeTier: 'tier0_ipc',
  lastEventSeq: 48,
  authorizedDeviceCount: 2,
};

const HOST_B: HostSummary = {
  ...HOST_A,
  hostId: 'host-win-02',
  alias: 'Win11-Workstation',
  osKind: 'windows',
  routeTier: 'tier2_relay',
  rttMs: 24,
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

const SNAPSHOT_OFFLINE: HostConnectionSnapshot = {
  ...SNAPSHOT_ONLINE,
  phase: 'offline',
  routeTier: 'offline',
  rttUs: null,
};

const EFFECTIVE_SETTINGS: EffectiveSettings = {
  hostId: 'host-mac-01',
  defaultTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
  permissionLevel: 'supervised',
  disposalPolicy: 'create_pr',
  relayUrl: 'wss://relay.cc-agent.local/ws/e2ee',
  managedCloneRoot: '~/.cc-agent-rs/repos',
  dndStartHhmm: null,
  dndEndHhmm: null,
  dndTimezone: null,
  equivalenceGroups: [],
  quotaWarningPct: 80,
};

const SAMPLE_PROJECT: ProjectSummary = {
  projectId: 'proj-001',
  name: 'cc-agent-rs',
  repoPath: '/Users/gordon/workspace/cc-agent-rs',
  githubRepo: 'GOD-OF-PPT/cc-agent-rs',
  defaultBranch: 'main',
  safeCommands: ['cargo check'],
  deployCommand: 'pnpm deploy',
  maxConcurrent: 3,
  fallbackChain: [],
  createdAtMs: 1_735_000_000_000,
};

function renderWithProviders(ui: React.ReactElement) {
  return render(
    <ThemeProvider>
      <OverlayStackProvider>{ui}</OverlayStackProvider>
    </ThemeProvider>,
  );
}

afterEach(() => {
  cleanup();
});

describe('S-08 projectValidation pure helpers', () => {
  it('validates remote Git clone URLs and blocks unsafe schemes and option injection', () => {
    expect(validateCloneRepoUrl('https://github.com/GOD-OF-PPT/cc-agent-rs.git')).toBeNull();
    expect(validateCloneRepoUrl('ssh://git@github.com/GOD-OF-PPT/cc-agent-rs.git')).toBeNull();
    expect(validateCloneRepoUrl('git@github.com:GOD-OF-PPT/cc-agent-rs.git')).toBeNull();

    expect(validateCloneRepoUrl('file:///etc/passwd')).not.toBeNull();
    expect(validateCloneRepoUrl('http://github.com/org/repo.git')).not.toBeNull();
    expect(validateCloneRepoUrl('git://github.com/org/repo.git')).not.toBeNull();
    expect(validateCloneRepoUrl('--upload-pack=evil')).not.toBeNull();
    expect(validateCloneRepoUrl('-oProxyCommand=evil')).not.toBeNull();
    expect(validateCloneRepoUrl('https://github.com/org/repo.git --config=a')).not.toBeNull();
  });

  it('normalizes Windows verbatim/UNC paths and Unix trailing slashes (D2-08)', () => {
    expect(normalizeDisplayRepoPath('\\\\?\\c:\\Users\\Gordon\\Repo\\')).toBe(
      'C:\\Users\\Gordon\\Repo',
    );
    expect(normalizeDisplayRepoPath('\\\\?\\UNC\\nas\\share\\repo\\')).toBe('\\\\nas\\share\\repo');
    expect(normalizeDisplayRepoPath('d:/work/project///')).toBe('D:\\work\\project');
    expect(normalizeDisplayRepoPath('/Users/gordon//workspace/repo/')).toBe(
      '/Users/gordon/workspace/repo',
    );
  });

  it('derives default clone folder name and rejects path traversal target names', () => {
    expect(deriveDefaultCloneDirName('https://github.com/GOD-OF-PPT/cc-agent-rs.git')).toBe(
      'cc-agent-rs',
    );
    expect(deriveDefaultCloneDirName('git@github.com:org/my-service.git')).toBe('my-service');
    expect(validateTargetDirName('my-repo')).toBeNull();
    expect(validateTargetDirName('../escape')).not.toBeNull();
    expect(validateTargetDirName('a/b')).not.toBeNull();
    expect(validateTargetDirName('-dash')).not.toBeNull();
  });

  it('enforces Layer-0 danger guard and atomic safe_commands rules', () => {
    expect(validateSafeCommandEntry('cargo test')).toBeNull();
    expect(validateSafeCommandEntry('pnpm lint')).toBeNull();
    expect(hitsLayer0DangerGuard('rm -rf /')).toBe(true);
    expect(hitsLayer0DangerGuard('shutdown -h now')).toBe(true);
    expect(hitsLayer0DangerGuard('sh -c "rm -rf /"')).toBe(true);
    expect(hitsLayer0DangerGuard("bash -lc 'shutdown -h now'")).toBe(true);
    expect(hitsLayer0DangerGuard('rm -rf "/"')).toBe(true);
    expect(hitsLayer0DangerGuard('pnpm build;shutdown -h now')).toBe(true);
    expect(validateSafeCommandEntry('rm -rf /')).not.toBeNull();
    expect(validateSafeCommandEntry('sh -c "rm -rf /"')).not.toBeNull();
    expect(validateSafeCommandEntry('cargo test && rm -rf target')).not.toBeNull();
    expect(validateSafeCommandEntry('eval echo ok')).not.toBeNull();
    expect(validateDeployCommand('pnpm build && rm -rf dist && pnpm deploy')).toBeNull();
    expect(validateDeployCommand('shutdown -r now')).not.toBeNull();
    expect(validateDeployCommand('pnpm build;shutdown -h now')).not.toBeNull();
  });

  it('validates max_concurrent range 1..=16 and merges remote conflicts without clobbering sibling fields', () => {
    expect(validateMaxConcurrent('1')).toBeNull();
    expect(validateMaxConcurrent('16')).toBeNull();
    expect(validateMaxConcurrent('0')).not.toBeNull();
    expect(validateMaxConcurrent('17')).not.toBeNull();
    expect(validateMaxConcurrent('abc')).not.toBeNull();

    const baseline = projectToSettingsForm(SAMPLE_PROJECT);
    const localDraft = { ...baseline, defaultBranch: 'develop' };
    const remote = { ...baseline, deployCommand: 'make release', maxConcurrent: '6' };

    const merged = mergeLocalProjectDraftOntoRemote(baseline, localDraft, remote);
    expect(merged.defaultBranch).toBe('develop');
    expect(merged.deployCommand).toBe('make release');
    expect(merged.maxConcurrent).toBe('6');

    const { patch, isDirty } = buildProjectSettingsPatch(remote, merged);
    expect(isDirty).toBe(true);
    expect(patch).toEqual({ default_branch: 'develop' });
  });
});

describe('S-08 AddProjectOverlay interactions', () => {
  it('runs 200ms debounced preflight, shows git init CTA for non-git dir, and jumps on duplicate', async () => {
    const preflightMock = vi.fn(async (rawPath: string): Promise<ProjectPathPreflight> => {
      if (rawPath.includes('plain-dir')) {
        return {
          normalizedPath: '/Users/gordon/workspace/plain-dir',
          exists: true,
          isGitRepo: false,
          detectedBranch: null,
          existingProjectId: null,
          suggestedName: 'plain-dir',
        };
      }
      return {
        normalizedPath: '/Users/gordon/workspace/cc-agent-rs',
        exists: true,
        isGitRepo: true,
        detectedBranch: 'main',
        existingProjectId: 'proj-001',
        suggestedName: 'cc-agent-rs',
      };
    });
    const onRegisterProject = vi.fn(async () => ({ queuedOffline: false }));
    const onJumpToExistingProject = vi.fn();

    renderWithProviders(
      <AddProjectOverlay
        open
        onClose={vi.fn()}
        host={HOST_A}
        snapshot={SNAPSHOT_ONLINE}
        effectiveSettings={EFFECTIVE_SETTINGS}
        initialMode="local"
        onPreflightPath={preflightMock}
        onRegisterProject={onRegisterProject}
        onStartClone={vi.fn(async () => {})}
        onJumpToExistingProject={onJumpToExistingProject}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    const pathInput = screen.getByTestId('project-local-path-input');
    fireEvent.change(pathInput, { target: { value: '/Users/gordon/workspace/plain-dir' } });

    await waitFor(() => {
      expect(screen.getByTestId('project-preflight-not-git')).toBeTruthy();
    });

    const initBtn = screen.getByTestId('project-init-and-register-btn');
    fireEvent.click(initBtn);

    await waitFor(() => {
      expect(onRegisterProject).toHaveBeenCalledWith(
        expect.objectContaining({
          repoPath: '/Users/gordon/workspace/plain-dir',
          initIfMissing: true,
        }),
        { preferOfflineMailbox: false },
      );
    });

    // Now test duplicate path jump
    fireEvent.change(screen.getByTestId('project-local-path-input'), {
      target: { value: '/Users/gordon/workspace/cc-agent-rs' },
    });

    await waitFor(() => {
      expect(screen.getByTestId('project-already-exists-banner')).toBeTruthy();
    });

    fireEvent.click(screen.getByRole('button', { name: '跳转至已有项目' }));
    expect(onJumpToExistingProject).toHaveBeenCalledWith('proj-001');
  });

  it('isolates unsaved drafts per hostId and guards clone when supportsRemoteClone is false', async () => {
    const noCloneSnap: HostConnectionSnapshot = {
      ...SNAPSHOT_ONLINE,
      capabilities: { ...SNAPSHOT_ONLINE.capabilities, supportsRemoteClone: false },
    };

    const { rerender } = renderWithProviders(
      <AddProjectOverlay
        open
        onClose={vi.fn()}
        host={HOST_A}
        snapshot={noCloneSnap}
        effectiveSettings={EFFECTIVE_SETTINGS}
        initialMode="clone"
        onPreflightPath={vi.fn(async () => ({
          normalizedPath: '',
          exists: false,
          isGitRepo: false,
          detectedBranch: null,
          existingProjectId: null,
          suggestedName: null,
        }))}
        onRegisterProject={vi.fn(async () => ({ queuedOffline: false }))}
        onStartClone={vi.fn(async () => {})}
        onJumpToExistingProject={vi.fn()}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    const urlInput = screen.getByTestId('project-clone-url-input') as HTMLInputElement;
    fireEvent.change(urlInput, { target: { value: 'https://github.com/org/repo-a.git' } });
    expect(urlInput.value).toBe('https://github.com/org/repo-a.git');

    // Clone submit is guarded because supportsRemoteClone === false
    const startBtn = screen.getByTestId('project-start-clone-btn') as HTMLButtonElement;
    expect(startBtn.disabled).toBe(true);
    expect(screen.getByText('当前宿主机版本不支持远程克隆')).toBeTruthy();

    // Switch to HOST_B -> draft must be isolated (clean)
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <AddProjectOverlay
            open
            onClose={vi.fn()}
            host={HOST_B}
            snapshot={SNAPSHOT_ONLINE}
            effectiveSettings={EFFECTIVE_SETTINGS}
            initialMode="clone"
            onPreflightPath={vi.fn(async () => ({
              normalizedPath: '',
              exists: false,
              isGitRepo: false,
              detectedBranch: null,
              existingProjectId: null,
              suggestedName: null,
            }))}
            onRegisterProject={vi.fn(async () => ({ queuedOffline: false }))}
            onStartClone={vi.fn(async () => {})}
            onJumpToExistingProject={vi.fn()}
            onOpenOfflineQueue={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect((screen.getByTestId('project-clone-url-input') as HTMLInputElement).value).toBe('');
  });

  it('clears stale preflight immediately on localPath edit and displays detected repository name when ready', async () => {
    const preflightMock = vi.fn(async (rawPath: string): Promise<ProjectPathPreflight> => {
      if (rawPath.includes('cc-agent-rs')) {
        return {
          normalizedPath: '/Users/gordon/workspace/cc-agent-rs',
          exists: true,
          isGitRepo: true,
          detectedBranch: 'main',
          existingProjectId: null,
          suggestedName: 'cc-agent-rs',
        };
      }
      return {
        normalizedPath: '/Users/gordon/workspace/missing',
        exists: false,
        isGitRepo: false,
        detectedBranch: null,
        existingProjectId: null,
        suggestedName: null,
      };
    });

    renderWithProviders(
      <AddProjectOverlay
        open
        onClose={vi.fn()}
        host={HOST_A}
        snapshot={SNAPSHOT_ONLINE}
        effectiveSettings={EFFECTIVE_SETTINGS}
        initialMode="local"
        onPreflightPath={preflightMock}
        onRegisterProject={vi.fn(async () => ({ queuedOffline: false }))}
        onStartClone={vi.fn(async () => {})}
        onJumpToExistingProject={vi.fn()}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    const pathInput = screen.getByTestId('project-local-path-input');
    fireEvent.change(pathInput, { target: { value: '/Users/gordon/workspace/cc-agent-rs' } });
    await waitFor(() => {
      expect(screen.getByTestId('project-preflight-git-ready').textContent).toContain('cc-agent-rs');
    });

    // Editing localPath must immediately clear the previous preflight card (no stale UI window)
    fireEvent.change(pathInput, { target: { value: '/Users/gordon/workspace/missing' } });
    expect(screen.queryByTestId('project-preflight-git-ready')).toBeNull();
    await waitFor(() => {
      expect(screen.getByTestId('project-preflight-missing')).toBeTruthy();
    });
  });

  it('honors Q2 150ms inline phase copy and >5s stalled escape hatch with verbatim URL restore in clone mode', async () => {
    vi.useFakeTimers();
    try {
      const neverResolvingClone = vi.fn(() => new Promise<void>(() => {}));
      renderWithProviders(
        <AddProjectOverlay
          open
          onClose={vi.fn()}
          host={HOST_A}
          snapshot={SNAPSHOT_ONLINE}
          effectiveSettings={EFFECTIVE_SETTINGS}
          initialMode="clone"
          onPreflightPath={vi.fn(async () => ({
            normalizedPath: '',
            exists: false,
            isGitRepo: false,
            detectedBranch: null,
            existingProjectId: null,
            suggestedName: null,
          }))}
          onRegisterProject={vi.fn(async () => ({ queuedOffline: false }))}
          onStartClone={neverResolvingClone}
          onJumpToExistingProject={vi.fn()}
          onOpenOfflineQueue={vi.fn()}
        />,
      );

      const urlInput = screen.getByTestId('project-clone-url-input') as HTMLInputElement;
      fireEvent.change(urlInput, {
        target: { value: 'https://github.com/GOD-OF-PPT/slow-repo.git' },
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(220);
      });

      fireEvent.click(screen.getByTestId('project-start-clone-btn'));
      expect(neverResolvingClone).toHaveBeenCalledTimes(1);

      // 150 ms -> inline phase copy (`正在发起远程克隆…`)
      await act(async () => {
        await vi.advanceTimersByTimeAsync(160);
      });
      expect(screen.getByTestId('project-clone-phase').textContent).toContain('正在发起远程克隆…');

      // > 5 s -> stalled escape hatch & cancel-restore preserves URL verbatim
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5_000);
      });
      expect(screen.getByTestId('project-clone-stalled-escape')).toBeTruthy();
      fireEvent.click(screen.getByTestId('project-clone-stalled-cancel-restore'));
      expect(screen.queryByTestId('project-clone-stalled-escape')).toBeNull();
      expect(urlInput.value).toBe('https://github.com/GOD-OF-PPT/slow-repo.git');
      expect(
        (screen.getByTestId('project-start-clone-btn') as HTMLButtonElement).disabled,
      ).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('S-08 ProjectSettingsOverlay interactions', () => {
  it('shows Host SSoT inheritance, adds/removes safe_commands, clears deploy_command with null patch, and supports offline badge', async () => {
    const onSave = vi.fn(async () => ({
      queuedOffline: false,
      project: {
        ...SAMPLE_PROJECT,
        safeCommands: ['cargo check', 'cargo test'],
        deployCommand: null,
      },
    }));

    const { rerender } = renderWithProviders(
      <ProjectSettingsOverlay
        open
        onClose={vi.fn()}
        host={HOST_A}
        snapshot={SNAPSHOT_ONLINE}
        effectiveSettings={EFFECTIVE_SETTINGS}
        project={SAMPLE_PROJECT}
        onSaveProjectSettings={onSave}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    expect(screen.getByTestId('project-inherited-host-defaults').textContent).toContain(
      'Host SSoT',
    );
    expect(screen.getByTestId('project-inherited-host-defaults').textContent).toContain(
      'claude-sonnet-4-6',
    );

    fireEvent.change(screen.getByTestId('project-safe-cmd-input'), {
      target: { value: 'cargo test' },
    });
    fireEvent.click(screen.getByTestId('project-safe-cmd-add-btn'));

    fireEvent.change(screen.getByTestId('project-settings-deploy-input'), {
      target: { value: '' },
    });

    await waitFor(() => {
      expect(
        (screen.getByTestId('project-settings-save-btn') as HTMLButtonElement).disabled,
      ).toBe(false);
    });

    fireEvent.click(screen.getByTestId('project-settings-save-btn'));

    await waitFor(() => {
      expect(onSave).toHaveBeenCalledWith(
        'proj-001',
        {
          safe_commands: ['cargo check', 'cargo test'],
          deploy_command: null,
        },
        { preferOfflineMailbox: false },
      );
    });
    expect(screen.getByTestId('project-settings-success-banner')).toBeTruthy();

    // Offline indicator renders cleanly when host is offline
    rerender(
      <ThemeProvider>
        <OverlayStackProvider>
          <ProjectSettingsOverlay
            open
            onClose={vi.fn()}
            host={HOST_A}
            snapshot={SNAPSHOT_OFFLINE}
            effectiveSettings={EFFECTIVE_SETTINGS}
            project={SAMPLE_PROJECT}
            onSaveProjectSettings={onSave}
            onOpenOfflineQueue={vi.fn()}
          />
        </OverlayStackProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId('project-settings-offline-badge')).toBeTruthy();
  });

  it('guards unsaved text in safe_commands input on Escape and restores focus to safe_commands input', async () => {
    const onClose = vi.fn();
    renderWithProviders(
      <ProjectSettingsOverlay
        open
        onClose={onClose}
        host={HOST_A}
        snapshot={SNAPSHOT_ONLINE}
        effectiveSettings={EFFECTIVE_SETTINGS}
        project={SAMPLE_PROJECT}
        onSaveProjectSettings={vi.fn(async () => ({ queuedOffline: false }))}
        onOpenOfflineQueue={vi.fn()}
      />,
    );

    const safeInput = screen.getByTestId('project-safe-cmd-input');
    fireEvent.change(safeInput, { target: { value: 'pnpm test' } });

    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.getByTestId('overlay-dirty-guard')).toBeTruthy();
    });
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId('overlay-dirty-keep'));
    expect(screen.queryByTestId('overlay-dirty-guard')).toBeNull();
    await waitFor(() => {
      expect(document.activeElement).toBe(safeInput);
    });
  });
});
