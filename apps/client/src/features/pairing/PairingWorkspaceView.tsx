import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type MemoExoticComponent,
} from 'react';
import type {
  AppError,
  AuthorizedClientSummary,
  BurnInCutoverReport,
  ChangedFileSummary,
  CronJobSummary,
  DiffCommentItem,
  EffectiveSettings,
  ExecutorTriple,
  ExternalSessionSummary,
  GoalControlAction,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  OfflineQueueItem,
  OfflineSkippedNotice,
  OptimizationConsoleSnapshotDto,
  PairingRevokedNotice,
  PendingApprovalSummary,
  ProjectPathPreflight,
  ProjectSummary,
  QuotaSnapshotDto,
  SearchHit,
  SecurityPostureReport,
  SelfEvolutionSnapshotDto,
  TaskAssetSummary,
  TaskDetail,
  TaskTeamTopologySnapshot,
  TeamTemplateDto,
  UnifiedInboxItem,
} from '../../bridge/generated';
import { useClientBridge } from '../../bridge/BridgeContext';
import type { LocalDaemonDescriptor } from '../../bridge/types';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  IconButton,
  Kbd,
  MiddleTruncate,
  QuietContactFooter,
  ResponsiveOverlay,
  SplitPane,
  useTheme,
} from '../../design-system';
import {
  ConnectionDiagnosticsOverlay,
  ConnectionErrorBanners,
  HostConnectionPill,
  OfflineMailboxOverlay,
  OfflineQueuedBanner,
  OfflineSkippedBanner,
  UpgradeGuideOverlay,
} from '../connection';
import {
  EngineeringStreamView,
  createStreamHostCache,
  type AutoSubmitTurnInjection,
  type InlineOfflineRevokeOutcome,
  type RestoredDraftInjection,
  type StreamHostCache,
} from '../stream';
import { TaskDisposalOverlay } from '../disposal';
import { V1ProjectImportOverlay } from '../cutover';
import { GoalContractOverlay, writePersistedGoalDraft, goalContractDtoToDraft } from '../goal';
import {
  HostDoctorSettingsOverlay,
  hasDoctorEnvironmentWarning,
  type SettingsTabKey,
} from '../settings';
import {
  AddProjectOverlay,
  ProjectSettingsOverlay,
  ProjectSidebar,
  type ActiveCloneJobView,
  type AddProjectMode,
  type PendingOfflineTaskView,
  type ProjectSettingsPatchPayload,
} from '../projects';
import {
  CreateTaskOverlay,
  ProjectQuickStartComposer,
  TaskWorkspaceHeader,
  getTaskStatusMeta,
  type CreateTaskSubmitPayload,
} from '../tasks';
import {
  DiffInspectorPanel,
  readStoredInspectorCollapsed,
  writeStoredInspectorCollapsed,
} from '../diff';
import { TerminalPane, type TerminalPrefillCommand } from '../terminal';
import { ExternalSessionPreviewOverlay } from '../external-sessions';
import { GlobalQuotaDashboard, normalizeChannelId } from '../quota';
import { GlobalKanbanView } from '../kanban';
import { WorktreeGcOverlay, type WorktreeGcExecutionSummary } from '../gc';
import { GlobalCommandPalette, type PaletteQuickCommand } from '../palette';
import {
  createSafeBroadcastChannel,
  QuickApprovalFloatingOverlay,
  filterQuickApprovalQueue,
  NATIVE_SHELL_BROADCAST_CHANNEL,
  NATIVE_SHELL_WINDOW_ID,
  postNativeShellBroadcast,
  synthesizeNativeTrayBadgeState,
  trayBadgeEquals,
  type NativeShellBroadcastMessage,
} from '../native-shell';
import { TeamTopologyPanel } from '../team';
import { DesignGalleryPanel } from '../design';
import {
  CRON_MAX_RECENT_RUNS,
  CronAutomationOverlay,
  sortCronJobsForDisplay,
} from '../cron';
import { MgmRoutingPill, SelfEvolutionMemoryOverlay } from '../memory';
import {
  ProjectOptimizationOverlay,
  collectReviewReadyProposals,
  type OptimizationSettledPeerNotice,
} from '../optimizer';
import {
  MobileRootTabBar,
  MobileSessionsRootView,
  MultiHostSwitcher,
  UnifiedInboxOverlay,
  buildInlineDecisionCommand,
  countUnmutedInboxItemsByHost,
  synthesizeUnifiedInboxItems,
  type MobileRootTab,
} from '../inbox';
import {
  AppBiometricLockScreen,
  broadcastBiometricLockedState,
  clearLocalDeviceCacheForReset,
  readBiometricLockConfig,
  readBiometricLockedState,
  subscribeBiometricCrossWindowSync,
  writeBiometricLockConfig,
  type BiometricLockConfig,
} from '../security';
import { WEBRTC_LAN_PROBE_BUDGET_MS } from '../../bridge/webrtc-lan';
import { AuthorizedDevicesOverlay } from './AuthorizedDevicesOverlay';
import { PairingWizardOverlay } from './PairingWizardOverlay';
import './PairingWorkspaceView.css';

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';
const NARROW_DESKTOP_QUERY = '(max-width: 1099px)';
const SIDEBAR_COLLAPSED_KEY = 'cc-agent-left-sidebar-collapsed';
const PENDING_OFFLINE_TASKS_KEY = 'cc-agent-pending-offline-tasks-v1';

function readStoredPendingOfflineTasks(): Record<string, PendingOfflineTaskView[]> {
  try {
    const raw = localStorage.getItem(PENDING_OFFLINE_TASKS_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    return parsed && typeof parsed === 'object'
      ? (parsed as Record<string, PendingOfflineTaskView[]>)
      : {};
  } catch {
    return {};
  }
}

function writeStoredPendingOfflineTasks(next: Record<string, PendingOfflineTaskView[]>): void {
  try {
    localStorage.setItem(PENDING_OFFLINE_TASKS_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage quota errors
  }
}

function detectMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
}

function detectNarrowDesktopViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return !window.matchMedia(MOBILE_MEDIA_QUERY).matches && window.matchMedia(NARROW_DESKTOP_QUERY).matches;
}

function readStoredSidebarCollapsed(): boolean {
  try {
    return localStorage.getItem(SIDEBAR_COLLAPSED_KEY) === 'true';
  } catch {
    return false;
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

const MAX_PROJECT_QUICKSTART_RECENT_TASKS = 5;
const PROJECT_QUICKSTART_SENTINEL = '__project_quickstart__';

const EMPTY_OFFLINE_QUEUE: OfflineQueueItem[] = [];
const EMPTY_QUOTAS: QuotaSnapshotDto[] = [];
const EMPTY_TEAM_TEMPLATES: TeamTemplateDto[] = [];
const EMPTY_PROJECTS: ProjectSummary[] = [];
const EMPTY_TASKS: TaskDetail[] = [];
const EMPTY_EXTERNAL_SESSIONS: ExternalSessionSummary[] = [];
const EMPTY_PENDING_OFFLINE_TASKS: PendingOfflineTaskView[] = [];
const EMPTY_CLONE_JOBS: ActiveCloneJobView[] = [];
const EMPTY_CRON_JOBS: CronJobSummary[] = [];
const EMPTY_TASK_ASSETS: TaskAssetSummary[] = [];

const TOPBAR_ICON_SIDEBAR = (
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <rect x="1.75" y="2.5" width="12.5" height="11" rx="1.75" stroke="currentColor" strokeWidth="1.3" />
    <path d="M5.75 2.5V13.5" stroke="currentColor" strokeWidth="1.3" />
  </svg>
);
const TOPBAR_ICON_SEARCH_13 = (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <circle cx="7" cy="7" r="4.75" stroke="currentColor" strokeWidth="1.4" />
    <path d="M10.75 10.75L14 14" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
  </svg>
);
const TOPBAR_ICON_SEARCH_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <circle cx="7" cy="7" r="4.75" stroke="currentColor" strokeWidth="1.5" />
    <path d="M10.75 10.75L14 14" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
  </svg>
);
const TOPBAR_ICON_OPTIMIZER_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M8 2L9.4 6.2L13.5 7.5L9.4 8.8L8 13L6.6 8.8L2.5 7.5L6.6 6.2L8 2Z"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinejoin="round"
    />
  </svg>
);
const TOPBAR_ICON_MEMORY_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M8 2.25L13.5 5.25L8 8.25L2.5 5.25L8 2.25Z"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinejoin="round"
    />
    <path d="M2.5 8.25L8 11.25L13.5 8.25" stroke="currentColor" strokeWidth="1.35" strokeLinejoin="round" />
    <path d="M2.5 11L8 14L13.5 11" stroke="currentColor" strokeWidth="1.35" strokeLinejoin="round" />
  </svg>
);
const TOPBAR_ICON_INBOX_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M2.25 9.25L3.75 3.75H12.25L13.75 9.25V12.25C13.75 12.8 13.3 13.25 12.75 13.25H3.25C2.7 13.25 2.25 12.8 2.25 12.25V9.25Z"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinejoin="round"
    />
    <path d="M2.25 9.25H5.5L6.5 10.75H9.5L10.5 9.25H13.75" stroke="currentColor" strokeWidth="1.35" strokeLinejoin="round" />
  </svg>
);
const TOPBAR_ICON_LOCK_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <rect x="3.25" y="7" width="9.5" height="6.5" rx="1.5" stroke="currentColor" strokeWidth="1.35" />
    <path d="M5.5 7V5.25C5.5 3.87 6.62 2.75 8 2.75C9.38 2.75 10.5 3.87 10.5 5.25V7" stroke="currentColor" strokeWidth="1.35" />
  </svg>
);
const TOPBAR_ICON_LOCK_14 = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <rect x="3.25" y="7" width="9.5" height="6.5" rx="1.5" stroke="currentColor" strokeWidth="1.35" />
    <path d="M5.5 7V5.25C5.5 3.87 6.62 2.75 8 2.75C9.38 2.75 10.5 3.87 10.5 5.25V7" stroke="currentColor" strokeWidth="1.35" />
  </svg>
);
const TOPBAR_ICON_SLIDERS_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M2.5 4.25H6.25M9.75 4.25H13.5M2.5 8H10M13 8H13.5M2.5 11.75H4.75M8.25 11.75H13.5"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinecap="round"
    />
    <circle cx="8" cy="4.25" r="1.5" stroke="currentColor" strokeWidth="1.35" />
    <circle cx="11.5" cy="8" r="1.5" stroke="currentColor" strokeWidth="1.35" />
    <circle cx="6.5" cy="11.75" r="1.5" stroke="currentColor" strokeWidth="1.35" />
  </svg>
);
const TOPBAR_ICON_SLIDERS_14 = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M2.5 4.25H6.25M9.75 4.25H13.5M2.5 8H10M13 8H13.5M2.5 11.75H4.75M8.25 11.75H13.5"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinecap="round"
    />
    <circle cx="8" cy="4.25" r="1.5" stroke="currentColor" strokeWidth="1.35" />
    <circle cx="11.5" cy="8" r="1.5" stroke="currentColor" strokeWidth="1.35" />
    <circle cx="6.5" cy="11.75" r="1.5" stroke="currentColor" strokeWidth="1.35" />
  </svg>
);
const TOPBAR_ICON_DEVICES_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <rect x="2" y="3" width="8.5" height="6.25" rx="1.25" stroke="currentColor" strokeWidth="1.35" />
    <path d="M4.5 11.75H8" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    <rect x="10.25" y="6.25" width="3.75" height="6.75" rx="1" stroke="currentColor" strokeWidth="1.35" />
  </svg>
);
const TOPBAR_ICON_DEVICES_14 = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <rect x="2" y="3" width="8.5" height="6.25" rx="1.25" stroke="currentColor" strokeWidth="1.35" />
    <path d="M4.5 11.75H8" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    <rect x="10.25" y="6.25" width="3.75" height="6.75" rx="1" stroke="currentColor" strokeWidth="1.35" />
  </svg>
);
const TOPBAR_ICON_PLUS_16 = (
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path d="M8 3.25V12.75M3.25 8H12.75" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
  </svg>
);
const TOPBAR_ICON_SUN_15 = (
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <circle cx="8" cy="8" r="3" stroke="currentColor" strokeWidth="1.35" />
    <path
      d="M8 2V3.25M8 12.75V14M2 8H3.25M12.75 8H14M3.76 3.76L4.64 4.64M11.36 11.36L12.24 12.24M12.24 3.76L11.36 4.64M4.64 11.36L3.76 12.24"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinecap="round"
    />
  </svg>
);
const TOPBAR_ICON_MOON_15 = (
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M12.75 9.85A5.25 5.25 0 0 1 6.15 3.25A5.5 5.5 0 1 0 12.75 9.85Z"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinejoin="round"
    />
  </svg>
);
const TOPBAR_ICON_SUN_14 = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <circle cx="8" cy="8" r="3" stroke="currentColor" strokeWidth="1.35" />
    <path
      d="M8 2V3.25M8 12.75V14M2 8H3.25M12.75 8H14M3.76 3.76L4.64 4.64M11.36 11.36L12.24 12.24M12.24 3.76L11.36 4.64M4.64 11.36L3.76 12.24"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinecap="round"
    />
  </svg>
);
const TOPBAR_ICON_MOON_14 = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <path
      d="M12.75 9.85A5.25 5.25 0 0 1 6.15 3.25A5.5 5.5 0 1 0 12.75 9.85Z"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinejoin="round"
    />
  </svg>
);
const TOPBAR_ICON_INSPECTOR_14 = (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
    <rect x="1.75" y="2.5" width="12.5" height="11" rx="1.75" stroke="currentColor" strokeWidth="1.3" />
    <path d="M10.25 2.5V13.5" stroke="currentColor" strokeWidth="1.3" />
  </svg>
);

function memoWhenClosed<P extends { open: boolean }>(
  Component: ComponentType<P>,
): MemoExoticComponent<ComponentType<P>> {
  return memo(Component, (prev, next) => !prev.open && !next.open);
}

const ClosedMemoAddProjectOverlay = memoWhenClosed(AddProjectOverlay);
const ClosedMemoV1ProjectImportOverlay = memoWhenClosed(V1ProjectImportOverlay);
const ClosedMemoProjectSettingsOverlay = memoWhenClosed(ProjectSettingsOverlay);
const ClosedMemoCreateTaskOverlay = memoWhenClosed(CreateTaskOverlay);
const ClosedMemoGoalContractOverlay = memoWhenClosed(GoalContractOverlay);
const ClosedMemoTaskDisposalOverlay = memoWhenClosed(TaskDisposalOverlay);
const ClosedMemoExternalSessionPreviewOverlay = memoWhenClosed(ExternalSessionPreviewOverlay);
const ClosedMemoPairingWizardOverlay = memoWhenClosed(PairingWizardOverlay);
const ClosedMemoAuthorizedDevicesOverlay = memoWhenClosed(AuthorizedDevicesOverlay);
const ClosedMemoConnectionDiagnosticsOverlay = memoWhenClosed(ConnectionDiagnosticsOverlay);
const ClosedMemoOfflineMailboxOverlay = memoWhenClosed(OfflineMailboxOverlay);
const ClosedMemoUpgradeGuideOverlay = memoWhenClosed(UpgradeGuideOverlay);
const ClosedMemoHostDoctorSettingsOverlay = memoWhenClosed(HostDoctorSettingsOverlay);
const ClosedMemoGlobalQuotaDashboard = memoWhenClosed(GlobalQuotaDashboard);
const ClosedMemoWorktreeGcOverlay = memoWhenClosed(WorktreeGcOverlay);
const ClosedMemoCronAutomationOverlay = memoWhenClosed(CronAutomationOverlay);
const ClosedMemoSelfEvolutionMemoryOverlay = memoWhenClosed(SelfEvolutionMemoryOverlay);
const ClosedMemoProjectOptimizationOverlay = memoWhenClosed(ProjectOptimizationOverlay);
const ClosedMemoGlobalCommandPalette = memoWhenClosed(GlobalCommandPalette);
const ClosedMemoQuickApprovalFloatingOverlay = memoWhenClosed(QuickApprovalFloatingOverlay);

export function PairingWorkspaceView() {
  const bridge = useClientBridge();
  const { theme, toggleTheme } = useTheme();

  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [selectedHostId, setSelectedHostId] = useState<string | null>(null);
  const [clients, setClients] = useState<AuthorizedClientSummary[]>([]);
  const [snapshotsByHost, setSnapshotsByHost] = useState<Record<string, HostConnectionSnapshot>>(
    {},
  );
  const snapshotsByHostRef = useRef(snapshotsByHost);
  snapshotsByHostRef.current = snapshotsByHost;
  const [queueByHost, setQueueByHost] = useState<Record<string, OfflineQueueItem[]>>({});
  const [doctorByHost, setDoctorByHost] = useState<Record<string, HostDoctorReport>>({});
  const [securityPostureByHost, setSecurityPostureByHost] = useState<
    Record<string, SecurityPostureReport>
  >({});
  const [burnInReportByHost, setBurnInReportByHost] = useState<
    Record<string, BurnInCutoverReport>
  >({});
  const [settingsByHost, setSettingsByHost] = useState<Record<string, EffectiveSettings>>({});
  const [quotasByHost, setQuotasByHost] = useState<Record<string, QuotaSnapshotDto[]>>({});
  const [teamTemplatesByHost, setTeamTemplatesByHost] = useState<
    Record<string, TeamTemplateDto[]>
  >({});
  const [teamTemplatesLoading, setTeamTemplatesLoading] = useState(false);
  const [teamTemplatesError, setTeamTemplatesError] = useState<AppError | null>(null);
  const [projectsByHost, setProjectsByHost] = useState<Record<string, ProjectSummary[]>>({});
  const [tasksByHost, setTasksByHost] = useState<Record<string, TaskDetail[]>>({});
  const [externalSessionsByHost, setExternalSessionsByHost] = useState<
    Record<string, ExternalSessionSummary[]>
  >({});
  const [externalScanPhase, setExternalScanPhase] = useState<
    'idle' | 'silent' | 'inline' | 'stalled'
  >('idle');
  const [externalScanError, setExternalScanError] = useState<AppError | null>(null);
  const [previewExternalSession, setPreviewExternalSession] =
    useState<ExternalSessionSummary | null>(null);
  const [pendingOfflineTasksByHost, setPendingOfflineTasksByHost] = useState<
    Record<string, PendingOfflineTaskView[]>
  >(readStoredPendingOfflineTasks);
  const [activeProjectIdByHost, setActiveProjectIdByHost] = useState<
    Record<string, string | null>
  >({});
  const [activeTaskIdByHost, setActiveTaskIdByHost] = useState<Record<string, string | null>>({});
  const [cloneJobsByHost, setCloneJobsByHost] = useState<Record<string, ActiveCloneJobView[]>>({});
  const [doctorLoading, setDoctorLoading] = useState(false);
  const [securityLoading, setSecurityLoading] = useState(false);
  const [securityError, setSecurityError] = useState<AppError | null>(null);
  const [burnInLoading, setBurnInLoading] = useState(false);
  const [burnInError, setBurnInError] = useState<AppError | null>(null);
  const [v1ImportOpen, setV1ImportOpen] = useState(false);
  const [settingsLoading, setSettingsLoading] = useState(false);
  const [projectsLoading, setProjectsLoading] = useState(false);
  const [doctorError, setDoctorError] = useState<AppError | null>(null);
  const [settingsLoadError, setSettingsLoadError] = useState<AppError | null>(null);
  const [projectsError, setProjectsError] = useState<AppError | null>(null);
  const [isMobile, setIsMobile] = useState<boolean>(detectMobileViewport);
  const [isNarrowDesktop, setIsNarrowDesktop] = useState<boolean>(detectNarrowDesktopViewport);
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(readStoredSidebarCollapsed);
  const [inspectorCollapsed, setInspectorCollapsed] = useState<boolean>(readStoredInspectorCollapsed);
  const [narrowInspectorDrawerOpen, setNarrowInspectorDrawerOpen] = useState<boolean>(false);
  const [inspectorTab, setInspectorTab] = useState<'diff' | 'pty' | 'team' | 'design'>('diff');
  const [ptyActivatedByScope, setPtyActivatedByScope] = useState<Record<string, boolean>>({});
  const [ptyRunningByScope, setPtyRunningByScope] = useState<Record<string, boolean>>({});
  const [ptyPrefillCommand, setPtyPrefillCommand] = useState<TerminalPrefillCommand | null>(null);
  const ptyPrefillSeqRef = useRef(0);
  const [mobileActivePane, setMobileActivePane] = useState<
    'stream' | 'diff' | 'pty' | 'team' | 'design'
  >('stream');
  const [taskAssetsByScope, setTaskAssetsByScope] = useState<
    Record<string, TaskAssetSummary[]>
  >({});
  const [taskAssetsLoadingByScope, setTaskAssetsLoadingByScope] = useState<
    Record<string, boolean>
  >({});
  const [taskAssetsErrorByScope, setTaskAssetsErrorByScope] = useState<
    Record<string, AppError | null>
  >({});
  const liveTaskAssetsVerRef = useRef<Record<string, number>>({});
  const [focusedDiffTarget, setFocusedDiffTarget] = useState<{
    hostId: string;
    taskId: string;
    relPath: string;
    seq: number;
  } | null>(null);
  const [activeDiffEditorDirty, setActiveDiffEditorDirty] = useState(false);
  const [inspectorSplitPty, setInspectorSplitPty] = useState(false);
  const [workspaceDiffRevByScope, setWorkspaceDiffRevByScope] = useState<Record<string, number>>(
    {},
  );
  const [diffFilesCountByScope, setDiffFilesCountByScope] = useState<Record<string, number>>({});
  const [diffDraftCountByScope, setDiffDraftCountByScope] = useState<Record<string, number>>({});
  const [liveDiffCommentsByScope, setLiveDiffCommentsByScope] = useState<
    Record<string, DiffCommentItem[]>
  >({});
  const [mobileProjectsOpen, setMobileProjectsOpen] = useState(false);
  const [addProjectOpen, setAddProjectOpen] = useState(false);
  const [addProjectInit, setAddProjectInit] = useState<{
    initialMode?: AddProjectMode;
    initialCloneUrl?: string;
    initialTargetDir?: string;
  }>({});
  const [settingsProjectId, setSettingsProjectId] = useState<string | null>(null);
  const [createTaskProjectId, setCreateTaskProjectId] = useState<string | null>(null);
  const [carriedDraftText, setCarriedDraftText] = useState<string | null>(null);
  const [cancellingTaskId, setCancellingTaskId] = useState<string | null>(null);
  const [cancelTaskError, setCancelTaskError] = useState<{
    hostId: string;
    taskId: string;
    error: AppError;
  } | null>(null);
  const [wizardOpen, setWizardOpen] = useState(false);
  const [devicesOpen, setDevicesOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsInitialTab, setSettingsInitialTab] = useState<SettingsTabKey>('doctor');
  const [settingsFocusSection, setSettingsFocusSection] = useState<'dnd' | null>(null);
  const [settingsFocusSeq, setSettingsFocusSeq] = useState(0);
  const [hostPopoverOpen, setHostPopoverOpen] = useState(false);
  const [mailboxOpen, setMailboxOpen] = useState(false);
  const [upgradeGuideOpen, setUpgradeGuideOpen] = useState(false);
  const [disposalOpen, setDisposalOpen] = useState(false);
  const [handoffOverlayOpen, setHandoffOverlayOpen] = useState(false);
  const [goalOverlayOpen, setGoalOverlayOpen] = useState(false);
  const [cronOverlayOpen, setCronOverlayOpen] = useState(false);
  const [memoryOverlayOpen, setMemoryOverlayOpen] = useState(false);
  const [optimizerOverlayOpen, setOptimizerOverlayOpen] = useState(false);
  const [optimizerFocusTarget, setOptimizerFocusTarget] = useState<{
    projectId: string | null;
    runId: string | null;
  }>({ projectId: null, runId: null });
  const [optimizationByHostProject, setOptimizationByHostProject] = useState<
    Record<string, OptimizationConsoleSnapshotDto>
  >({});
  const [settledOptimizationNotices, setSettledOptimizationNotices] = useState<
    OptimizationSettledPeerNotice[]
  >([]);
  const localOptimizerActionRunIdsRef = useRef<Set<string>>(new Set());
  const optimizationByHostProjectRef = useRef(optimizationByHostProject);
  optimizationByHostProjectRef.current = optimizationByHostProject;
  const [selfEvolutionByHost, setSelfEvolutionByHost] = useState<
    Record<string, SelfEvolutionSnapshotDto>
  >({});
  const [dismissedMgmKeys, setDismissedMgmKeys] = useState<Record<string, boolean>>({});
  const [mgmSwitching, setMgmSwitching] = useState(false);
  const [mgmSwitchError, setMgmSwitchError] = useState<AppError | null>(null);
  const [cronJobsByHost, setCronJobsByHost] = useState<Record<string, CronJobSummary[]>>({});
  const [cronJobsLoading, setCronJobsLoading] = useState(false);
  const [pendingApprovalsByHost, setPendingApprovalsByHost] = useState<
    Record<string, PendingApprovalSummary[]>
  >({});
  const [bridgeInboxItems, setBridgeInboxItems] = useState<UnifiedInboxItem[]>([]);
  const [inboxOverlayOpen, setInboxOverlayOpen] = useState(false);
  const [inboxLoading, setInboxLoading] = useState(false);
  const [inboxLoadError, setInboxLoadError] = useState<AppError | null>(null);
  const [mobileRootTab, setMobileRootTab] = useState<MobileRootTab>('sessions');
  const [mobileTaskDetailOpen, setMobileTaskDetailOpen] = useState(false);
  const [desktopMainView, setDesktopMainView] = useState<'stream' | 'kanban'>('stream');
  const [globalQuotaOpen, setGlobalQuotaOpen] = useState(false);
  const [worktreeGcOpen, setWorktreeGcOpen] = useState(false);
  const [worktreeGcHostId, setWorktreeGcHostId] = useState<string | null>(null);
  const [lastGcSummaryByHost, setLastGcSummaryByHost] = useState<
    Record<string, WorktreeGcExecutionSummary | null>
  >({});
  const [commandPaletteOpen, setCommandPaletteOpen] = useState(false);
  const [quickApprovalOpen, setQuickApprovalOpen] = useState(false);
  const [pendingEventAnchor, setPendingEventAnchor] = useState<{
    hostId: string;
    taskId: string;
    eventSeq: number;
    nonce: number;
  } | null>(null);
  const eventAnchorSeqRef = useRef(0);
  const [restoredGoalDraftJson, setRestoredGoalDraftJson] = useState<string | null>(null);
  const [activeStreamRunning, setActiveStreamRunning] = useState(false);
  const [autoSubmitTurnInjection, setAutoSubmitTurnInjection] =
    useState<AutoSubmitTurnInjection | null>(null);
  const autoSubmitSeqRef = useRef(0);
  const [reconnecting, setReconnecting] = useState(false);
  const [probingLan, setProbingLan] = useState(false);
  const [lanProbeFeedback, setLanProbeFeedback] = useState<string | null>(null);
  const lanProbeSeqRef = useRef(0);
  const lanProbeTimerRef = useRef<number | null>(null);
  const [biometricConfig, setBiometricConfig] = useState<BiometricLockConfig>(
    readBiometricLockConfig,
  );
  const [isAppLocked, setIsAppLocked] = useState<boolean>(readBiometricLockedState);
  const isAppLockedRef = useRef(isAppLocked);
  isAppLockedRef.current = isAppLocked;
  const [lockedBackgroundUpdates, setLockedBackgroundUpdates] = useState(0);
  const hiddenSinceRef = useRef<number | null>(null);
  const [revokingPubkeys, setRevokingPubkeys] = useState<ReadonlySet<string>>(() => new Set());
  const [revokingOfflineIds, setRevokingOfflineIds] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [revokeError, setRevokeError] = useState<AppError | null>(null);
  const [connectionActionError, setConnectionActionError] = useState<AppError | null>(null);
  const [failedRevokeClient, setFailedRevokeClient] = useState<AuthorizedClientSummary | null>(
    null,
  );
  const [loadError, setLoadError] = useState<AppError | null>(null);
  const [localDaemon, setLocalDaemon] = useState<LocalDaemonDescriptor | null>(null);
  const [localAttachPhase, setLocalAttachPhase] = useState<
    'idle' | 'silent' | 'inline' | 'stalled'
  >('idle');
  const [localAttachError, setLocalAttachError] = useState<AppError | null>(null);
  const [localStartCmdCopied, setLocalStartCmdCopied] = useState(false);
  const localDaemonProbeSeqRef = useRef(0);
  const localAttachAttemptRef = useRef(0);
  const localAttachInFlightRef = useRef(false);
  const localAttachInlineTimerRef = useRef<number | null>(null);
  const localAttachStalledTimerRef = useRef<number | null>(null);
  const localCopyFeedbackTimerRef = useRef<number | null>(null);
  const [revokedNotice, setRevokedNotice] = useState<PairingRevokedNotice | null>(null);
  const [consumedNotice, setConsumedNotice] = useState<string | null>(null);
  const [skippedNotice, setSkippedNotice] = useState<OfflineSkippedNotice | null>(null);
  const [restoredDraftInjection, setRestoredDraftInjection] =
    useState<RestoredDraftInjection | null>(null);

  const hostSwitcherRef = useRef<HTMLDivElement | null>(null);
  const queuedGoalDraftByCmdIdRef = useRef<Map<string, { hostId: string; taskId: string; contractJson: string }>>(new Map());
  const draftInjectSeqRef = useRef(0);
  const selectedHostIdRef = useRef<string | null>(null);
  const activeTaskIdRef = useRef<string | null>(null);
  const hostLoadSeqRef = useRef(0);
  const workspaceResetEpochRef = useRef(0);
  const reconnectSeqRef = useRef(0);
  const handlingLocalVaultResetRef = useRef(false);
  const inboxRefreshSeqRef = useRef(0);
  const bridgeInboxSeqRef = useRef(0);
  const unknownHostRefreshSeqRef = useRef(0);
  const unmountedRef = useRef(false);
  const liveSnapshotVerRef = useRef<Record<string, number>>({});
  const liveQueueVerRef = useRef<Record<string, number>>({});
  const liveDoctorVerRef = useRef<Record<string, number>>({});
  const liveSettingsVerRef = useRef<Record<string, number>>({});
  const liveQuotasVerRef = useRef<Record<string, number>>({});
  const liveTeamTemplatesVerRef = useRef<Record<string, number>>({});
  const liveCronJobsVerRef = useRef<Record<string, number>>({});
  const liveApprovalsVerRef = useRef<Record<string, number>>({});
  const liveProjectsVerRef = useRef<Record<string, number>>({});
  const liveTasksVerRef = useRef<Record<string, number>>({});
  const liveSecurityVerRef = useRef<Record<string, number>>({});
  const liveBurnInVerRef = useRef<Record<string, number>>({});
  const hostsRef = useRef<HostSummary[]>([]);
  hostsRef.current = hosts;
  const externalScanSeqRef = useRef(0);
  const externalScanInlineTimerRef = useRef<number | null>(null);
  const externalScanStalledTimerRef = useRef<number | null>(null);
  const doctorByHostRef = useRef<Record<string, HostDoctorReport>>({});
  doctorByHostRef.current = doctorByHost;
  const securityPostureByHostRef = useRef<Record<string, SecurityPostureReport>>({});
  securityPostureByHostRef.current = securityPostureByHost;
  const burnInReportByHostRef = useRef<Record<string, BurnInCutoverReport>>({});
  burnInReportByHostRef.current = burnInReportByHost;
  const v1ImportOutcomeByCmdIdRef = useRef<
    Map<string, { importedCount: number; skippedCount: number }>
  >(new Map());
  const settingsByHostRef = useRef<Record<string, EffectiveSettings>>({});
  settingsByHostRef.current = settingsByHost;
  const teamTemplatesByHostRef = useRef<Record<string, TeamTemplateDto[]>>({});
  teamTemplatesByHostRef.current = teamTemplatesByHost;
  const projectsByHostRef = useRef<Record<string, ProjectSummary[]>>({});
  projectsByHostRef.current = projectsByHost;
  const tasksByHostRef = useRef<Record<string, TaskDetail[]>>({});
  tasksByHostRef.current = tasksByHost;
  const activeProjectIdRef = useRef<string | null>(null);
  const pendingCopiedDraftRef = useRef<{ projectId: string; text: string } | null>(null);
  const pendingInitialPromptRef = useRef<{
    hostId: string;
    projectId: string;
    prompt: string;
  } | null>(null);
  const pendingCloneDirByUrlRef = useRef<Record<string, string | null>>({});
  const streamCachesByHostRef = useRef<Map<string, StreamHostCache>>(new Map());
  const globalComposingRef = useRef(false);
  const anyOverlayOpenRef = useRef(false);
  anyOverlayOpenRef.current = Boolean(
    createTaskProjectId ||
      addProjectOpen ||
      v1ImportOpen ||
      settingsProjectId ||
      settingsOpen ||
      wizardOpen ||
      devicesOpen ||
      mailboxOpen ||
      upgradeGuideOpen ||
      disposalOpen ||
      handoffOverlayOpen ||
      cronOverlayOpen ||
      memoryOverlayOpen ||
      optimizerOverlayOpen ||
      inboxOverlayOpen ||
      globalQuotaOpen ||
      worktreeGcOpen ||
      commandPaletteOpen ||
      quickApprovalOpen ||
      Boolean(previewExternalSession),
  );
  const isMobileRef = useRef(isMobile);
  isMobileRef.current = isMobile;
  const isNarrowDesktopRef = useRef(isNarrowDesktop);
  isNarrowDesktopRef.current = isNarrowDesktop;
  const commandPaletteOpenRef = useRef(commandPaletteOpen);
  commandPaletteOpenRef.current = commandPaletteOpen;
  const quickApprovalOpenRef = useRef(quickApprovalOpen);
  quickApprovalOpenRef.current = quickApprovalOpen;
  const diffJumpSeqRef = useRef(0);

  const getHostStreamCache = useCallback((hostId: string): StreamHostCache => {
    let cache = streamCachesByHostRef.current.get(hostId);
    if (!cache) {
      cache = createStreamHostCache();
      streamCachesByHostRef.current.set(hostId, cache);
    }
    return cache;
  }, []);

  const updatePendingOfflineTasks = useCallback(
    (
      updater: (
        prev: Record<string, PendingOfflineTaskView[]>,
      ) => Record<string, PendingOfflineTaskView[]>,
    ) => {
      setPendingOfflineTasksByHost((prev) => {
        const next = updater(prev);
        if (next !== prev) {
          writeStoredPendingOfflineTasks(next);
        }
        return next;
      });
    },
    [],
  );

  const reconcilePendingOfflineTasks = useCallback(
    (hostId: string, queueItems: readonly OfflineQueueItem[]) => {
      const liveIds = new Set(queueItems.map((item) => item.clientCmdId));
      updatePendingOfflineTasks((prev) => {
        const existing = prev[hostId];
        if (!existing || existing.length === 0) return prev;
        const filtered = existing.filter((p) => liveIds.has(p.clientCmdId));
        if (filtered.length === existing.length) return prev;
        return { ...prev, [hostId]: filtered };
      });
    },
    [updatePendingOfflineTasks],
  );

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mqMobile = window.matchMedia(MOBILE_MEDIA_QUERY);
    const mqNarrow = window.matchMedia(NARROW_DESKTOP_QUERY);
    const onChange = () => {
      const mobile = mqMobile.matches;
      setIsMobile(mobile);
      setIsNarrowDesktop(!mobile && mqNarrow.matches);
    };
    onChange();
    mqMobile.addEventListener('change', onChange);
    mqNarrow.addEventListener('change', onChange);
    return () => {
      mqMobile.removeEventListener('change', onChange);
      mqNarrow.removeEventListener('change', onChange);
    };
  }, []);

  const activeHost: HostSummary | null =
    hosts.find((h) => h.hostId === selectedHostId) ?? hosts[0] ?? null;
  selectedHostIdRef.current = activeHost?.hostId ?? null;

  const activeSnapshot: HostConnectionSnapshot | null = activeHost
    ? (snapshotsByHost[activeHost.hostId] ?? null)
    : null;
  const activeQueue: OfflineQueueItem[] = activeHost
    ? (queueByHost[activeHost.hostId] ?? EMPTY_OFFLINE_QUEUE)
    : EMPTY_OFFLINE_QUEUE;
  const activeDoctor: HostDoctorReport | null = activeHost
    ? (doctorByHost[activeHost.hostId] ?? null)
    : null;
  const activeSecurityPosture: SecurityPostureReport | null = activeHost
    ? (securityPostureByHost[activeHost.hostId] ?? null)
    : null;
  const activeBurnInReport: BurnInCutoverReport | null = activeHost
    ? (burnInReportByHost[activeHost.hostId] ?? null)
    : null;
  const activeSettings: EffectiveSettings | null = activeHost
    ? (settingsByHost[activeHost.hostId] ?? null)
    : null;
  const activeQuotas: QuotaSnapshotDto[] = activeHost
    ? (quotasByHost[activeHost.hostId] ?? EMPTY_QUOTAS)
    : EMPTY_QUOTAS;
  const activeTeamTemplates: TeamTemplateDto[] = activeHost
    ? (teamTemplatesByHost[activeHost.hostId] ?? EMPTY_TEAM_TEMPLATES)
    : EMPTY_TEAM_TEMPLATES;
  const activeProjects: ProjectSummary[] = activeHost
    ? (projectsByHost[activeHost.hostId] ?? EMPTY_PROJECTS)
    : EMPTY_PROJECTS;
  const activeTasks: TaskDetail[] = activeHost
    ? (tasksByHost[activeHost.hostId] ?? EMPTY_TASKS)
    : EMPTY_TASKS;
  const activeExternalSessions: ExternalSessionSummary[] = activeHost
    ? (externalSessionsByHost[activeHost.hostId] ?? EMPTY_EXTERNAL_SESSIONS)
    : EMPTY_EXTERNAL_SESSIONS;
  const activePendingOfflineTasks: PendingOfflineTaskView[] = activeHost
    ? (pendingOfflineTasksByHost[activeHost.hostId] ?? EMPTY_PENDING_OFFLINE_TASKS)
    : EMPTY_PENDING_OFFLINE_TASKS;
  const activeProjectId: string | null = activeHost
    ? (activeProjectIdByHost[activeHost.hostId] ?? activeProjects[0]?.projectId ?? null)
    : null;
  activeProjectIdRef.current = activeProjectId;
  const activeProject: ProjectSummary | null =
    activeProjects.find((p) => p.projectId === activeProjectId) ?? null;
  const activeProjectTasks: TaskDetail[] = useMemo(
    () =>
      activeProject
        ? activeTasks.filter((t) => t.projectId === activeProject.projectId)
        : EMPTY_TASKS,
    [activeProject, activeTasks],
  );
  const activeProjectPendingOfflineTasks: PendingOfflineTaskView[] = useMemo(
    () =>
      activeProject
        ? activePendingOfflineTasks.filter((t) => t.projectId === activeProject.projectId)
        : EMPTY_PENDING_OFFLINE_TASKS,
    [activeProject, activePendingOfflineTasks],
  );
  const rawActiveTaskId: string | null = activeHost
    ? (activeTaskIdByHost[activeHost.hostId] ?? null)
    : null;
  const activeTask: TaskDetail | null = activeProject
    ? rawActiveTaskId === PROJECT_QUICKSTART_SENTINEL
      ? null
      : (activeProjectTasks.find((t) => t.taskId === rawActiveTaskId) ??
          activeProjectTasks[0] ??
          null)
    : null;
  const settingsProject: ProjectSummary | null = settingsProjectId
    ? (activeProjects.find((p) => p.projectId === settingsProjectId) ?? null)
    : null;
  const createTaskProject: ProjectSummary | null = createTaskProjectId
    ? (activeProjects.find((p) => p.projectId === createTaskProjectId) ?? null)
    : null;
  const activeCloneJobs: ActiveCloneJobView[] = activeHost
    ? (cloneJobsByHost[activeHost.hostId] ?? EMPTY_CLONE_JOBS)
    : EMPTY_CLONE_JOBS;
  const showDoctorWarningDot = hasDoctorEnvironmentWarning(activeDoctor);

  const unifiedInboxItems = useMemo(() => {
    const synthesized = synthesizeUnifiedInboxItems({
      hosts,
      tasksByHost,
      pendingApprovalsByHost,
      taskAssetsByScope,
    });
    if (bridgeInboxItems.length === 0) return synthesized;
    const hostIds = new Set(hosts.map((h) => h.hostId));
    const mergedById = new Map<string, UnifiedInboxItem>();
    for (const item of synthesized) {
      mergedById.set(item.itemId, item);
    }
    for (const item of bridgeInboxItems) {
      if (!hostIds.has(item.hostId) || mergedById.has(item.itemId)) continue;
      // Preserve Tauri SQLite / bridge-sourced items when the corresponding in-memory slice
      // is not yet hydrated, while never resurrecting items whose loaded slice already resolved them.
      if (item.kind === 'approval' && Object.prototype.hasOwnProperty.call(pendingApprovalsByHost, item.hostId)) {
        continue;
      }
      if (item.kind === 'design_asset') {
        const scope = `${item.hostId}:${item.taskId}`;
        if (Object.prototype.hasOwnProperty.call(taskAssetsByScope, scope)) {
          continue;
        }
      }
      if (
        (item.kind === 'plan' ||
          item.kind === 'agents_md_sync' ||
          item.kind === 'supervisor_escalation') &&
        Object.prototype.hasOwnProperty.call(tasksByHost, item.hostId)
      ) {
        continue;
      }
      mergedById.set(item.itemId, item);
    }
    return Array.from(mergedById.values()).sort((a, b) => {
      if (a.urgencyRank !== b.urgencyRank) return a.urgencyRank - b.urgencyRank;
      if (a.createdAtMs !== b.createdAtMs) return a.createdAtMs - b.createdAtMs;
      const hostCmp = a.hostId.localeCompare(b.hostId);
      if (hostCmp !== 0) return hostCmp;
      return a.itemId.localeCompare(b.itemId);
    });
  }, [hosts, tasksByHost, pendingApprovalsByHost, taskAssetsByScope, bridgeInboxItems]);
  const hostAliasById = useMemo(() => {
    const map: Record<string, string> = {};
    for (const h of hosts) map[h.hostId] = h.alias;
    return map;
  }, [hosts]);

  const projectNameByHostProject = useMemo(() => {
    const map: Record<string, string> = {};
    for (const [hid, projs] of Object.entries(projectsByHost)) {
      for (const p of projs) {
        map[`${hid}:${p.projectId}`] = p.name;
      }
    }
    return map;
  }, [projectsByHost]);

  const optimizationProposals = useMemo(
    () =>
      collectReviewReadyProposals(
        optimizationByHostProject,
        hostAliasById,
        projectNameByHostProject,
      ),
    [optimizationByHostProject, hostAliasById, projectNameByHostProject],
  );

  const activeHostOptimizerAlertCount = useMemo(() => {
    if (!selectedHostId) return 0;
    const prefix = `${selectedHostId}:`;
    let count = 0;
    for (const [k, snap] of Object.entries(optimizationByHostProject)) {
      if (!k.startsWith(prefix)) continue;
      for (const r of snap.recentRuns) {
        if (
          r.disposition === 'review_ready' ||
          (Boolean(r.pendingApprovalId) &&
            (r.disposition === 'running' || r.disposition === 'preparing'))
        ) {
          count += 1;
        }
      }
    }
    return count;
  }, [selectedHostId, optimizationByHostProject]);

  const unmutedInboxByHost = useMemo(() => {
    const base = countUnmutedInboxItemsByHost(unifiedInboxItems);
    const next = { ...base };
    for (const prop of optimizationProposals) {
      next[prop.hostId] = (next[prop.hostId] ?? 0) + 1;
    }
    return next;
  }, [unifiedInboxItems, optimizationProposals]);

  const totalUnmutedInboxCount = useMemo(
    () =>
      unifiedInboxItems.filter((item) => !item.muted).length + optimizationProposals.length,
    [unifiedInboxItems, optimizationProposals],
  );

  const hydrateHostTaskAssets = useCallback(
    async (
      hostId: string,
      tasks: readonly TaskDetail[],
      strict = false,
      shouldCommit?: () => boolean,
    ) => {
      const canCommit = () => !unmountedRef.current && (shouldCommit ? shouldCommit() : true);
      const activeNonTerminal = tasks.filter(
        (t) => t.status !== 'completed' && t.status !== 'cancelled',
      );
      await Promise.all(
        activeNonTerminal.map(async (t) => {
          const scope = `${hostId}:${t.taskId}`;
          const assetVerBefore = liveTaskAssetsVerRef.current[scope] ?? 0;
          const assets = strict
            ? await bridge.listTaskAssets(hostId, t.taskId)
            : await bridge.listTaskAssets(hostId, t.taskId).catch(() => null);
          if (
            assets &&
            canCommit() &&
            (liveTaskAssetsVerRef.current[scope] ?? 0) === assetVerBefore
          ) {
            setTaskAssetsByScope((prev) => ({ ...prev, [scope]: assets }));
          }
        }),
      );
    },
    [bridge],
  );

  const refreshBridgeUnifiedInbox = useCallback(async () => {
    const seq = ++bridgeInboxSeqRef.current;
    try {
      const directItems = await bridge.listUnifiedInbox();
      if (!unmountedRef.current && bridgeInboxSeqRef.current === seq) {
        setBridgeInboxItems(directItems);
      }
    } catch {
      // Non-fatal background refresh; live client state stays intact
    }
  }, [bridge]);

  const clearLocalAttachTimers = useCallback(() => {
    if (localAttachInlineTimerRef.current !== null) {
      window.clearTimeout(localAttachInlineTimerRef.current);
      localAttachInlineTimerRef.current = null;
    }
    if (localAttachStalledTimerRef.current !== null) {
      window.clearTimeout(localAttachStalledTimerRef.current);
      localAttachStalledTimerRef.current = null;
    }
  }, []);

  const resetLocalDaemonUiState = useCallback(() => {
    localDaemonProbeSeqRef.current += 1;
    localAttachAttemptRef.current += 1;
    localAttachInFlightRef.current = false;
    clearLocalAttachTimers();
    if (localCopyFeedbackTimerRef.current !== null) {
      window.clearTimeout(localCopyFeedbackTimerRef.current);
      localCopyFeedbackTimerRef.current = null;
    }
    setLocalAttachPhase('idle');
    setLocalAttachError(null);
    setLocalStartCmdCopied(false);
  }, [clearLocalAttachTimers]);

  const probeLocalDaemon = useCallback(async () => {
    if (isMobileRef.current || !bridge.detectLocalDaemon) {
      setLocalDaemon(null);
      return;
    }
    const seq = ++localDaemonProbeSeqRef.current;
    try {
      const detected = await bridge.detectLocalDaemon();
      if (!unmountedRef.current && localDaemonProbeSeqRef.current === seq) {
        setLocalDaemon(isMobileRef.current ? null : (detected ?? null));
      }
    } catch {
      if (!unmountedRef.current && localDaemonProbeSeqRef.current === seq) {
        setLocalDaemon(null);
      }
    }
  }, [bridge]);

  const handleCopyStartDaemonCmd = useCallback(() => {
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText('cc-daemon run').catch(() => {});
    }
    setLocalStartCmdCopied(true);
    if (localCopyFeedbackTimerRef.current !== null) {
      window.clearTimeout(localCopyFeedbackTimerRef.current);
    }
    localCopyFeedbackTimerRef.current = window.setTimeout(() => {
      localCopyFeedbackTimerRef.current = null;
      if (!unmountedRef.current) {
        setLocalStartCmdCopied(false);
      }
    }, 2500);
  }, []);

  const handleCancelLocalAttach = useCallback(() => {
    localAttachAttemptRef.current += 1;
    localAttachInFlightRef.current = false;
    clearLocalAttachTimers();
    setLocalAttachPhase('idle');
  }, [clearLocalAttachTimers]);

  const handleAttachLocalDaemon = useCallback(async () => {
    if (isMobileRef.current || !bridge.attachLocalDaemon) return;
    if (localAttachInFlightRef.current) return;
    localAttachInFlightRef.current = true;
    const attemptId = ++localAttachAttemptRef.current;
    const resetEpochAtStart = workspaceResetEpochRef.current;
    clearLocalAttachTimers();
    setLocalAttachError(null);
    setLocalStartCmdCopied(false);
    setLocalAttachPhase('silent');
    localAttachInlineTimerRef.current = window.setTimeout(() => {
      localAttachInlineTimerRef.current = null;
      if (
        !unmountedRef.current &&
        localAttachAttemptRef.current === attemptId &&
        workspaceResetEpochRef.current === resetEpochAtStart
      ) {
        setLocalAttachPhase('inline');
      }
    }, 150);
    localAttachStalledTimerRef.current = window.setTimeout(() => {
      localAttachStalledTimerRef.current = null;
      if (
        !unmountedRef.current &&
        localAttachAttemptRef.current === attemptId &&
        workspaceResetEpochRef.current === resetEpochAtStart
      ) {
        setLocalAttachPhase('stalled');
      }
    }, 5000);
    try {
      const attached = await bridge.attachLocalDaemon();
      if (
        unmountedRef.current ||
        localAttachAttemptRef.current !== attemptId ||
        workspaceResetEpochRef.current !== resetEpochAtStart
      ) {
        return;
      }
      clearLocalAttachTimers();
      localAttachInFlightRef.current = false;
      setLocalAttachPhase('idle');
      setLocalAttachError(null);
      setHosts((prev) =>
        prev.some((h) => h.hostId === attached.hostId) ? prev : [attached, ...prev],
      );
      setSelectedHostId(attached.hostId);
    } catch (err) {
      if (
        unmountedRef.current ||
        localAttachAttemptRef.current !== attemptId ||
        workspaceResetEpochRef.current !== resetEpochAtStart
      ) {
        return;
      }
      clearLocalAttachTimers();
      localAttachInFlightRef.current = false;
      setLocalAttachPhase('idle');
      setLocalAttachError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'DAEMON_IPC_UNREACHABLE',
              hostId: localDaemon?.hostAlias ?? '本机守护',
              harness: null,
              summary: '未连接到本机 cc-daemon 守护服务，请启动服务后重试',
              recovery: { kind: 'copy_start_daemon_cmd', label: '复制启动命令' },
            },
      );
    }
  }, [bridge, clearLocalAttachTimers, localDaemon?.hostAlias]);

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      inboxRefreshSeqRef.current += 1;
      bridgeInboxSeqRef.current += 1;
      unknownHostRefreshSeqRef.current += 1;
      localDaemonProbeSeqRef.current += 1;
      localAttachAttemptRef.current += 1;
      localAttachInFlightRef.current = false;
      clearLocalAttachTimers();
      if (localCopyFeedbackTimerRef.current !== null) {
        window.clearTimeout(localCopyFeedbackTimerRef.current);
        localCopyFeedbackTimerRef.current = null;
      }
    };
  }, [clearLocalAttachTimers]);

  useEffect(() => {
    if (isMobile) {
      resetLocalDaemonUiState();
      setLocalDaemon(null);
      return;
    }
    if (hosts.length === 0 || hostPopoverOpen) {
      void probeLocalDaemon();
    }
  }, [isMobile, hosts.length, hostPopoverOpen, probeLocalDaemon, resetLocalDaemonUiState]);

  const hydrateBackgroundHostSummary = useCallback(
    async (hostId: string, options?: { strict?: boolean; shouldCommit?: () => boolean }) => {
      const strict = Boolean(options?.strict);
      const canCommit = () =>
        !unmountedRef.current && (options?.shouldCommit ? options.shouldCommit() : true);
      const snapVerBefore = liveSnapshotVerRef.current[hostId] ?? 0;
      const queueVerBefore = liveQueueVerRef.current[hostId] ?? 0;
      const settingsVerBefore = liveSettingsVerRef.current[hostId] ?? 0;
      const quotasVerBefore = liveQuotasVerRef.current[hostId] ?? 0;
      const projectsVerBefore = liveProjectsVerRef.current[hostId] ?? 0;
      const tasksVerBefore = liveTasksVerRef.current[hostId] ?? 0;
      const approvalsVerBefore = liveApprovalsVerRef.current[hostId] ?? 0;
      const run = async () => {
        const [
          nextSnap,
          nextQueue,
          nextSettings,
          nextQuotas,
          nextProjects,
          nextTasks,
          nextApprovals,
        ] = await Promise.all([
          bridge.getConnectionSnapshot(hostId).catch(() => null),
          bridge.listOfflineQueue(hostId).catch(() => null),
          bridge.getEffectiveSettings(hostId).catch(() => null),
          bridge.listQuotas(hostId).catch(() => null),
          strict ? bridge.listProjects(hostId) : bridge.listProjects(hostId).catch(() => null),
          strict ? bridge.listTasks(hostId) : bridge.listTasks(hostId).catch(() => null),
          strict
            ? bridge.listPendingApprovals(hostId)
            : bridge.listPendingApprovals(hostId).catch(() => null),
        ]);
        if (!canCommit()) return;
        if (nextSnap && (liveSnapshotVerRef.current[hostId] ?? 0) === snapVerBefore) {
          setSnapshotsByHost((prev) => ({ ...prev, [hostId]: nextSnap }));
        }
        if (nextQueue && (liveQueueVerRef.current[hostId] ?? 0) === queueVerBefore) {
          setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
          reconcilePendingOfflineTasks(hostId, nextQueue);
        }
        if (nextSettings && (liveSettingsVerRef.current[hostId] ?? 0) === settingsVerBefore) {
          setSettingsByHost((prev) => ({ ...prev, [hostId]: nextSettings }));
        }
        if (nextQuotas && (liveQuotasVerRef.current[hostId] ?? 0) === quotasVerBefore) {
          setQuotasByHost((prev) => ({ ...prev, [hostId]: nextQuotas }));
        }
        if (nextProjects && (liveProjectsVerRef.current[hostId] ?? 0) === projectsVerBefore) {
          setProjectsByHost((prev) => ({ ...prev, [hostId]: nextProjects }));
          setActiveProjectIdByHost((prev) => {
            const cur = prev[hostId];
            if (cur && nextProjects.some((p) => p.projectId === cur)) return prev;
            return { ...prev, [hostId]: nextProjects[0]?.projectId ?? null };
          });
        }
        if (nextTasks && (liveTasksVerRef.current[hostId] ?? 0) === tasksVerBefore) {
          setTasksByHost((prev) => ({ ...prev, [hostId]: nextTasks }));
          setActiveTaskIdByHost((prev) => {
            const cur = prev[hostId];
            if (cur === PROJECT_QUICKSTART_SENTINEL) return prev;
            if (cur && nextTasks.some((t) => t.taskId === cur)) return prev;
            return { ...prev, [hostId]: nextTasks[0]?.taskId ?? null };
          });
          // Hydrate pending design assets for ALL non-terminal tasks so Unified Inbox sees all 5 kinds across Hosts
          await hydrateHostTaskAssets(hostId, nextTasks, strict, canCommit);
        }
        if (!canCommit()) return;
        if (nextApprovals && (liveApprovalsVerRef.current[hostId] ?? 0) === approvalsVerBefore) {
          setPendingApprovalsByHost((prev) => ({ ...prev, [hostId]: nextApprovals }));
        }
      };
      if (strict) {
        await run();
      } else {
        try {
          await run();
        } catch {
          // Keep cached projections intact on transient background host error
        }
      }
    },
    [bridge, hydrateHostTaskAssets, reconcilePendingOfflineTasks],
  );

  const loadHostDetails = useCallback(
    async (hostId: string, seq: number) => {
      const snapVerBefore = liveSnapshotVerRef.current[hostId] ?? 0;
      const queueVerBefore = liveQueueVerRef.current[hostId] ?? 0;
      const doctorVerBefore = liveDoctorVerRef.current[hostId] ?? 0;
      const securityVerBefore = liveSecurityVerRef.current[hostId] ?? 0;
      const burnInVerBefore = liveBurnInVerRef.current[hostId] ?? 0;
      const settingsVerBefore = liveSettingsVerRef.current[hostId] ?? 0;
      const quotasVerBefore = liveQuotasVerRef.current[hostId] ?? 0;
      const teamTemplatesVerBefore = liveTeamTemplatesVerRef.current[hostId] ?? 0;
      const projectsVerBefore = liveProjectsVerRef.current[hostId] ?? 0;
      const tasksVerBefore = liveTasksVerRef.current[hostId] ?? 0;
      const cronJobsVerBefore = liveCronJobsVerRef.current[hostId] ?? 0;
      const approvalsVerBefore = liveApprovalsVerRef.current[hostId] ?? 0;
      setDoctorLoading(true);
      setSecurityLoading(true);
      setBurnInLoading(true);
      setSettingsLoading(true);
      setProjectsLoading(true);
      setTeamTemplatesLoading(true);
      setDoctorError(null);
      setSecurityError(null);
      setBurnInError(null);
      setSettingsLoadError(null);
      setProjectsError(null);
      setTeamTemplatesError(null);
      try {
        const [
          nextClients,
          nextSnapshot,
          nextQueue,
          nextDoctor,
          nextSecurityPosture,
          nextBurnInReport,
          nextSettings,
          nextQuotas,
          nextTeamTemplates,
          nextProjects,
          nextTasks,
          nextExternalSessions,
          nextCronJobs,
          nextPendingApprovals,
        ] = await Promise.all([
          bridge.listAuthorizedClients(hostId),
          bridge.getConnectionSnapshot(hostId),
          bridge.listOfflineQueue(hostId),
          bridge.getHostDoctor(hostId),
          bridge.getSecurityPosture(hostId).catch(() => null),
          bridge.getBurnInCutoverReport(hostId).catch(() => null),
          bridge.getEffectiveSettings(hostId),
          bridge.listQuotas(hostId),
          bridge.listTeamTemplates(hostId).catch((err: unknown) => {
            if (hostLoadSeqRef.current === seq) {
              setTeamTemplatesError(
                isStructuredAppError(err)
                  ? err
                  : {
                      code: 'INTERNAL_ERROR',
                      hostId,
                      harness: null,
                      summary: '加载 5 角色团队模板失败，请重试同步。',
                      recovery: { kind: 'retry_operation', label: '重试加载' },
                    },
              );
            }
            return null;
          }),
          bridge.listProjects(hostId),
          bridge.listTasks(hostId),
          bridge.listExternalSessions(hostId).catch(() => null),
          bridge.listCronJobs(hostId).catch(() => null),
          bridge.listPendingApprovals(hostId).catch(() => null),
        ]);
        if (hostLoadSeqRef.current !== seq) return;
        setClients(nextClients);
        if (
          nextPendingApprovals !== null &&
          (liveApprovalsVerRef.current[hostId] ?? 0) === approvalsVerBefore
        ) {
          setPendingApprovalsByHost((prev) => ({ ...prev, [hostId]: nextPendingApprovals }));
        }
        if (
          nextCronJobs !== null &&
          (liveCronJobsVerRef.current[hostId] ?? 0) === cronJobsVerBefore
        ) {
          setCronJobsByHost((prev) => ({
            ...prev,
            [hostId]: sortCronJobsForDisplay(nextCronJobs),
          }));
        }
        if (
          nextTeamTemplates !== null &&
          (liveTeamTemplatesVerRef.current[hostId] ?? 0) === teamTemplatesVerBefore
        ) {
          setTeamTemplatesByHost((prev) => ({ ...prev, [hostId]: nextTeamTemplates }));
        }
        if (nextExternalSessions !== null) {
          setExternalSessionsByHost((prev) => ({ ...prev, [hostId]: nextExternalSessions }));
        }
        if ((liveSnapshotVerRef.current[hostId] ?? 0) === snapVerBefore) {
          setSnapshotsByHost((prev) => ({ ...prev, [hostId]: nextSnapshot }));
        }
        if ((liveQueueVerRef.current[hostId] ?? 0) === queueVerBefore) {
          setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
          reconcilePendingOfflineTasks(hostId, nextQueue);
        }
        if ((liveDoctorVerRef.current[hostId] ?? 0) === doctorVerBefore) {
          setDoctorByHost((prev) => ({ ...prev, [hostId]: nextDoctor }));
        }
        if (
          nextSecurityPosture !== null &&
          (liveSecurityVerRef.current[hostId] ?? 0) === securityVerBefore
        ) {
          setSecurityPostureByHost((prev) => ({ ...prev, [hostId]: nextSecurityPosture }));
        }
        if (
          nextBurnInReport !== null &&
          (liveBurnInVerRef.current[hostId] ?? 0) === burnInVerBefore
        ) {
          setBurnInReportByHost((prev) => ({ ...prev, [hostId]: nextBurnInReport }));
        }
        if ((liveSettingsVerRef.current[hostId] ?? 0) === settingsVerBefore) {
          setSettingsByHost((prev) => ({ ...prev, [hostId]: nextSettings }));
        }
        if ((liveQuotasVerRef.current[hostId] ?? 0) === quotasVerBefore) {
          setQuotasByHost((prev) => ({ ...prev, [hostId]: nextQuotas }));
        }
        if ((liveProjectsVerRef.current[hostId] ?? 0) === projectsVerBefore) {
          setProjectsByHost((prev) => ({ ...prev, [hostId]: nextProjects }));
          setActiveProjectIdByHost((prev) => {
            const cur = prev[hostId];
            if (cur && nextProjects.some((p) => p.projectId === cur)) return prev;
            return { ...prev, [hostId]: nextProjects[0]?.projectId ?? null };
          });
        }
        if ((liveTasksVerRef.current[hostId] ?? 0) === tasksVerBefore) {
          setTasksByHost((prev) => ({ ...prev, [hostId]: nextTasks }));
          setActiveTaskIdByHost((prev) => {
            const cur = prev[hostId];
            if (cur === PROJECT_QUICKSTART_SENTINEL) return prev;
            if (cur && nextTasks.some((t) => t.taskId === cur)) return prev;
            return { ...prev, [hostId]: nextTasks[0]?.taskId ?? null };
          });
          void hydrateHostTaskAssets(
            hostId,
            nextTasks,
            false,
            () => hostLoadSeqRef.current === seq,
          );
        }
      } finally {
        if (hostLoadSeqRef.current === seq) {
          setDoctorLoading(false);
          setSecurityLoading(false);
          setBurnInLoading(false);
          setSettingsLoading(false);
          setProjectsLoading(false);
          setTeamTemplatesLoading(false);
        }
      }
    },
    [bridge, hydrateHostTaskAssets],
  );

  const refreshHostState = useCallback(
    async (preferredHostId?: string | null) => {
      const seq = ++hostLoadSeqRef.current;
      try {
        setLoadError(null);
        const nextHosts = await bridge.listHosts();
        if (hostLoadSeqRef.current !== seq) return;
        setHosts(nextHosts);
        const targetId =
          preferredHostId && nextHosts.some((h) => h.hostId === preferredHostId)
            ? preferredHostId
            : (nextHosts[0]?.hostId ?? null);
        setSelectedHostId(targetId);
        if (targetId) {
          await loadHostDetails(targetId, seq);
          if (hostLoadSeqRef.current !== seq) return;
          const siblings = nextHosts.filter((h) => h.hostId !== targetId);
          if (siblings.length > 0) {
            void Promise.all(
              siblings.map((h) =>
                hydrateBackgroundHostSummary(h.hostId, {
                  shouldCommit: () => hostLoadSeqRef.current === seq,
                }),
              ),
            );
          }
          void refreshBridgeUnifiedInbox();
        } else {
          setClients([]);
          setBridgeInboxItems([]);
        }
      } catch (err) {
        if (hostLoadSeqRef.current !== seq) return;
        setLoadError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId: preferredHostId ?? '目标宿主机',
                harness: null,
                summary: '读取已配对宿主机列表失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试读取' },
              },
        );
      }
    },
    [bridge, loadHostDetails, hydrateBackgroundHostSummary, refreshBridgeUnifiedInbox],
  );

  useEffect(() => {
    void refreshHostState();
  }, [refreshHostState]);

  useEffect(() => {
    return bridge.subscribePairingEvents((event) => {
      if (event.type === 'sas_confirmed') {
        // Invalidate any stale in-flight initial listHosts() so it cannot clobber newly paired hosts
        hostLoadSeqRef.current += 1;
        const confirmedHost = event.host;
        const resetEpochAtPair = workspaceResetEpochRef.current;
        setRevokedNotice(null);
        setHosts((prev) => [
          confirmedHost,
          ...prev.filter((h) => h.hostId !== confirmedHost.hostId),
        ]);
        setSelectedHostId(confirmedHost.hostId);
        if (event.authorizedClients) {
          setClients(event.authorizedClients);
        } else {
          void bridge
            .listAuthorizedClients(confirmedHost.hostId)
            .then((nextClients) => {
              if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
              setClients(nextClients);
            })
            .catch(() => {});
        }
        const snapVerBefore = liveSnapshotVerRef.current[confirmedHost.hostId] ?? 0;
        const queueVerBefore = liveQueueVerRef.current[confirmedHost.hostId] ?? 0;
        const doctorVerBefore = liveDoctorVerRef.current[confirmedHost.hostId] ?? 0;
        const settingsVerBefore = liveSettingsVerRef.current[confirmedHost.hostId] ?? 0;
        const quotasVerBefore = liveQuotasVerRef.current[confirmedHost.hostId] ?? 0;
        const teamTemplatesVerBefore = liveTeamTemplatesVerRef.current[confirmedHost.hostId] ?? 0;
        const projectsVerBefore = liveProjectsVerRef.current[confirmedHost.hostId] ?? 0;
        const tasksVerBefore = liveTasksVerRef.current[confirmedHost.hostId] ?? 0;
        void bridge
          .getConnectionSnapshot(confirmedHost.hostId)
          .then((snap) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveSnapshotVerRef.current[confirmedHost.hostId] ?? 0) === snapVerBefore) {
              setSnapshotsByHost((prev) => ({ ...prev, [confirmedHost.hostId]: snap }));
            }
          })
          .catch(() => {});
        void bridge
          .listOfflineQueue(confirmedHost.hostId)
          .then((items) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveQueueVerRef.current[confirmedHost.hostId] ?? 0) === queueVerBefore) {
              setQueueByHost((prev) => ({ ...prev, [confirmedHost.hostId]: items }));
              reconcilePendingOfflineTasks(confirmedHost.hostId, items);
            }
          })
          .catch(() => {});
        void bridge
          .getHostDoctor(confirmedHost.hostId)
          .then((report) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveDoctorVerRef.current[confirmedHost.hostId] ?? 0) === doctorVerBefore) {
              setDoctorByHost((prev) => ({ ...prev, [confirmedHost.hostId]: report }));
            }
          })
          .catch(() => {});
        const securityVerBefore = liveSecurityVerRef.current[confirmedHost.hostId] ?? 0;
        void bridge
          .getSecurityPosture(confirmedHost.hostId)
          .then((report) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveSecurityVerRef.current[confirmedHost.hostId] ?? 0) === securityVerBefore) {
              setSecurityPostureByHost((prev) => ({ ...prev, [confirmedHost.hostId]: report }));
            }
          })
          .catch(() => {});
        const burnInVerBefore = liveBurnInVerRef.current[confirmedHost.hostId] ?? 0;
        void bridge
          .getBurnInCutoverReport(confirmedHost.hostId)
          .then((report) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveBurnInVerRef.current[confirmedHost.hostId] ?? 0) === burnInVerBefore) {
              setBurnInReportByHost((prev) => ({ ...prev, [confirmedHost.hostId]: report }));
            }
          })
          .catch(() => {});
        void bridge
          .getEffectiveSettings(confirmedHost.hostId)
          .then((settings) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveSettingsVerRef.current[confirmedHost.hostId] ?? 0) === settingsVerBefore) {
              setSettingsByHost((prev) => ({ ...prev, [confirmedHost.hostId]: settings }));
            }
          })
          .catch(() => {});
        void bridge
          .listQuotas(confirmedHost.hostId)
          .then((quotas) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveQuotasVerRef.current[confirmedHost.hostId] ?? 0) === quotasVerBefore) {
              setQuotasByHost((prev) => ({ ...prev, [confirmedHost.hostId]: quotas }));
            }
          })
          .catch(() => {});
        void bridge
          .listTeamTemplates(confirmedHost.hostId)
          .then((templates) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if (
              (liveTeamTemplatesVerRef.current[confirmedHost.hostId] ?? 0) ===
              teamTemplatesVerBefore
            ) {
              setTeamTemplatesByHost((prev) => ({ ...prev, [confirmedHost.hostId]: templates }));
              if (selectedHostIdRef.current === confirmedHost.hostId) {
                setTeamTemplatesError(null);
              }
            }
          })
          .catch(() => {});
        void bridge
          .listProjects(confirmedHost.hostId)
          .then((projects) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveProjectsVerRef.current[confirmedHost.hostId] ?? 0) === projectsVerBefore) {
              setProjectsByHost((prev) => ({ ...prev, [confirmedHost.hostId]: projects }));
              setActiveProjectIdByHost((prev) => ({
                ...prev,
                [confirmedHost.hostId]: prev[confirmedHost.hostId] ?? projects[0]?.projectId ?? null,
              }));
            }
          })
          .catch(() => {});
        void bridge
          .listTasks(confirmedHost.hostId)
          .then((tasks) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            if ((liveTasksVerRef.current[confirmedHost.hostId] ?? 0) === tasksVerBefore) {
              setTasksByHost((prev) => ({ ...prev, [confirmedHost.hostId]: tasks }));
              setActiveTaskIdByHost((prev) => ({
                ...prev,
                [confirmedHost.hostId]: prev[confirmedHost.hostId] ?? tasks[0]?.taskId ?? null,
              }));
            }
          })
          .catch(() => {});
        void bridge
          .listExternalSessions(confirmedHost.hostId)
          .then((sessions) => {
            if (workspaceResetEpochRef.current !== resetEpochAtPair) return;
            setExternalSessionsByHost((prev) => ({
              ...prev,
              [confirmedHost.hostId]: sessions,
            }));
          })
          .catch(() => {});
      } else if (event.type === 'device_revoked') {
        const notice = event.revokedNotice;
        setDevicesOpen(false);
        setSettingsOpen(false);
        setAddProjectOpen(false);
        setSettingsProjectId(null);
        setCreateTaskProjectId(null);
        setCarriedDraftText(null);
        setMobileProjectsOpen(false);
        setHostPopoverOpen(false);
        setMailboxOpen(false);
        setUpgradeGuideOpen(false);
        setDisposalOpen(false);
        setHandoffOverlayOpen(false);
        setGoalOverlayOpen(false);
        setPreviewExternalSession(null);
        setRevokeError(null);
        setRevokedNotice(notice);
        void refreshHostState();
      }
    });
  }, [bridge, refreshHostState]);

  useEffect(() => {
    return bridge.subscribeConnectionEvents((event) => {
      if (event.type === 'snapshot_updated') {
        const snap = event.snapshot;
        const prevSnap = snapshotsByHostRef.current[snap.hostId];
        const wasStr0mDirect =
          prevSnap?.routeTier === 'tier1_lan_quic' &&
          prevSnap?.lanTransportKind === 'str0m_webrtc';
        const isNowStr0mDirect =
          snap.routeTier === 'tier1_lan_quic' && snap.lanTransportKind === 'str0m_webrtc';
        if (snap.hostId === selectedHostIdRef.current) {
          if (isNowStr0mDirect) {
            setLanProbeFeedback(null);
          } else if (
            wasStr0mDirect &&
            snap.routeTier === 'tier3_relay_wss' &&
            snap.phase === 'ready' &&
            !snap.statusError
          ) {
            setLanProbeFeedback('已无缝切回加密中继通道，事件序号连续无丢包');
          }
        }
        liveSnapshotVerRef.current[snap.hostId] =
          (liveSnapshotVerRef.current[snap.hostId] ?? 0) + 1;
        setSnapshotsByHost((prev) => ({ ...prev, [snap.hostId]: snap }));
        const isUnknownHost = !hostsRef.current.some((h) => h.hostId === snap.hostId);
        setHosts((prev) => {
          const exists = prev.some((h) => h.hostId === snap.hostId);
          if (!exists) {
            return [
              ...prev,
              {
                hostId: snap.hostId,
                alias: snap.hostAlias,
                osKind: snap.hostId.toLowerCase().includes('win') ? 'windows' : 'macos',
                online: snap.phase === 'ready' || snap.phase === 'syncing',
                rttMs: snap.rttUs === null ? null : Math.max(0, Math.round(snap.rttUs / 1000)),
                routeTier: snap.routeTier,
                lastEventSeq: snap.lastEventSeq,
                authorizedDeviceCount: 1,
              },
            ];
          }
          return prev.map((h) =>
            h.hostId === snap.hostId
              ? {
                  ...h,
                  alias: snap.hostAlias,
                  online: snap.phase === 'ready' || snap.phase === 'syncing',
                  rttMs: snap.rttUs === null ? null : Math.max(0, Math.round(snap.rttUs / 1000)),
                  routeTier: snap.routeTier,
                  lastEventSeq: snap.lastEventSeq,
                }
              : h,
          );
        });
        if (isUnknownHost) {
          const unknownSeq = ++unknownHostRefreshSeqRef.current;
          void bridge
            .listHosts()
            .then((freshHosts) => {
              if (unknownHostRefreshSeqRef.current !== unknownSeq) return;
              setHosts(freshHosts);
              void hydrateBackgroundHostSummary(snap.hostId, {
                shouldCommit: () => unknownHostRefreshSeqRef.current === unknownSeq,
              });
              void refreshBridgeUnifiedInbox();
            })
            .catch(() => {});
        }
      } else if (event.type === 'queue_updated') {
        liveQueueVerRef.current[event.hostId] = (liveQueueVerRef.current[event.hostId] ?? 0) + 1;
        setQueueByHost((prev) => ({ ...prev, [event.hostId]: event.items }));
        reconcilePendingOfflineTasks(event.hostId, event.items);
      } else if (event.type === 'offline_command_consumed') {
        setConsumedNotice(event.message);
      } else if (event.type === 'offline_command_skipped') {
        setSkippedNotice(event.notice);
        if (event.notice.reason === 'cron_job_not_found') {
          const skipHostId = event.notice.hostId;
          const resetEpochAtSkip = workspaceResetEpochRef.current;
          void bridge
            .listCronJobs(skipHostId)
            .then((fresh) => {
              if (workspaceResetEpochRef.current !== resetEpochAtSkip) return;
              liveCronJobsVerRef.current[skipHostId] =
                (liveCronJobsVerRef.current[skipHostId] ?? 0) + 1;
              setCronJobsByHost((prev) => ({
                ...prev,
                [skipHostId]: sortCronJobsForDisplay(fresh),
              }));
            })
            .catch(() => {});
        }
      }
    });
  }, [bridge, hydrateBackgroundHostSummary, refreshBridgeUnifiedInbox]);

  useEffect(() => {
    return bridge.subscribeEvents('*', (batch) => {
      if (isAppLockedRef.current && batch.length > 0) {
        setLockedBackgroundUpdates((prev) => prev + batch.length);
      }
      const selfEvolutionRefreshHosts = new Set<string>();
      const optimizerRefreshScopes = new Set<string>();
      for (const env of batch) {
        if (
          env.event.kind === 'memory_distillation_completed' ||
          env.event.kind === 'self_evolution_config_updated' ||
          env.event.kind === 'learning_item_upserted' ||
          env.event.kind === 'learning_revision_rolled_back' ||
          env.event.kind === 'learning_item_deleted' ||
          env.event.kind === 'executor_switched' ||
          env.event.kind === 'turn_completed' ||
          env.event.kind === 'turn_failed' ||
          env.event.kind === 'quota_updated'
        ) {
          selfEvolutionRefreshHosts.add(env.hostId);
        }
        if (env.event.kind === 'optimization_feature_tree_updated') {
          optimizerRefreshScopes.add(`${env.hostId}:${env.event.project_id}`);
        } else if (env.event.kind === 'optimization_config_updated') {
          optimizerRefreshScopes.add(`${env.hostId}:${env.event.config.projectId}`);
        } else if (env.event.kind === 'optimization_finding_upserted') {
          optimizerRefreshScopes.add(`${env.hostId}:${env.event.finding.projectId}`);
        } else if (env.event.kind === 'optimization_run_updated') {
          const run = env.event.run;
          const scopeKey = `${env.hostId}:${run.projectId}`;
          optimizerRefreshScopes.add(scopeKey);
          if (
            run.disposition === 'merged' ||
            run.disposition === 'auto_merged' ||
            run.disposition === 'discarded'
          ) {
            const prevSnap = optimizationByHostProjectRef.current[scopeKey];
            const wasReviewReady = prevSnap?.recentRuns.some(
              (r) => r.runId === run.runId && r.disposition === 'review_ready',
            );
            if (wasReviewReady) {
              if (localOptimizerActionRunIdsRef.current.has(run.runId)) {
                localOptimizerActionRunIdsRef.current.delete(run.runId);
              } else {
                const actorMatch = run.rootCauseExcerpt?.match(/已由\s+(.+?)\s+(?:批准合入|丢弃提案)/);
                const actorLabel = actorMatch?.[1]?.trim() || '其他设备';
                const hostAlias =
                  hostsRef.current.find((h) => h.hostId === env.hostId)?.alias ?? env.hostId;
                const projectName =
                  (projectsByHostRef.current[env.hostId] ?? []).find(
                    (p) => p.projectId === run.projectId,
                  )?.name ?? run.projectId;
                setSettledOptimizationNotices((prev) => [
                  {
                    runId: run.runId,
                    hostId: env.hostId,
                    hostAlias,
                    projectName,
                    nodeKey: run.nodeKey,
                    disposition:
                      run.disposition === 'discarded'
                        ? 'discarded'
                        : run.disposition === 'auto_merged'
                          ? 'auto_merged'
                          : 'merged',
                    actorLabel,
                    settledAtMs: env.tsMs,
                  },
                  ...prev.filter((n) => n.runId !== run.runId),
                ]);
              }
            }
          }
        }
      }
      for (const scopeKey of optimizerRefreshScopes) {
        const sep = scopeKey.indexOf(':');
        if (sep <= 0) continue;
        const targetHostId = scopeKey.slice(0, sep);
        const targetProjectId = scopeKey.slice(sep + 1);
        void bridge
          .getOptimizationConsoleSnapshot(targetHostId, targetProjectId)
          .then((snap) => {
            if (snap) {
              setOptimizationByHostProject((prev) => ({ ...prev, [scopeKey]: snap }));
            }
          })
          .catch(() => {
            // ignore background refresh error
          });
      }
      for (const targetHostId of selfEvolutionRefreshHosts) {
        const isCurrent = selectedHostIdRef.current === targetHostId;
        const projScope = isCurrent ? (activeProjectIdRef.current ?? undefined) : undefined;
        const taskScope = isCurrent ? (activeTaskIdRef.current ?? undefined) : undefined;
        void bridge
          .getSelfEvolutionSnapshot(targetHostId, projScope, taskScope)
          .then((snap) => {
            setSelfEvolutionByHost((prev) => ({ ...prev, [targetHostId]: snap }));
          })
          .catch(() => {
            // ignore background refresh error while reconnecting
          });
      }
      for (const env of batch) {
        if (env.event.kind === 'host_doctor_updated') {
          const { tools_json, service_active, discovered_models, channels } = env.event;
          liveDoctorVerRef.current[env.hostId] =
            (liveDoctorVerRef.current[env.hostId] ?? 0) + 1;
          setDoctorByHost((prev) => ({
            ...prev,
            [env.hostId]: {
              hostId: env.hostId,
              serviceActive: service_active,
              toolsJson: tools_json,
              checkedAtMs: env.tsMs,
              discoveredModels: discovered_models ?? [],
              channels: channels ?? [],
            },
          }));
          if (selectedHostIdRef.current === env.hostId) {
            setDoctorError(null);
          }
        } else if (env.event.kind === 'security_posture_updated') {
          const updatedReport = env.event.report;
          liveSecurityVerRef.current[env.hostId] =
            (liveSecurityVerRef.current[env.hostId] ?? 0) + 1;
          setSecurityPostureByHost((prev) => ({
            ...prev,
            [env.hostId]: updatedReport,
          }));
          if (selectedHostIdRef.current === env.hostId) {
            setSecurityError(null);
          }
        } else if (env.event.kind === 'cutover_sign_off_updated') {
          const signedOffAtMs = env.event.signed_off_at_ms;
          const signedOffNote = env.event.note ?? null;
          const targetHostId = env.hostId;
          const resetEpochAtEvent = workspaceResetEpochRef.current;
          const verBefore = (liveBurnInVerRef.current[targetHostId] ?? 0) + 1;
          liveBurnInVerRef.current[targetHostId] = verBefore;
          if (burnInReportByHostRef.current[targetHostId]) {
            setBurnInReportByHost((prev) => {
              const existing = prev[targetHostId];
              if (!existing) return prev;
              return {
                ...prev,
                [targetHostId]: {
                  ...existing,
                  signedOffAtMs,
                  signedOffNote,
                },
              };
            });
          } else {
            void bridge
              .getBurnInCutoverReport(targetHostId)
              .then((fetched) => {
                if (
                  workspaceResetEpochRef.current === resetEpochAtEvent &&
                  (liveBurnInVerRef.current[targetHostId] ?? 0) === verBefore
                ) {
                  setBurnInReportByHost((prev) => ({
                    ...prev,
                    [targetHostId]: {
                      ...fetched,
                      signedOffAtMs,
                      signedOffNote,
                    },
                  }));
                }
              })
              .catch(() => {});
          }
          if (selectedHostIdRef.current === targetHostId) {
            setBurnInError(null);
          }
        } else if (env.event.kind === 'v1_projects_imported') {
          if (env.causalityCmdId) {
            const cache = v1ImportOutcomeByCmdIdRef.current;
            cache.set(env.causalityCmdId, {
              importedCount: env.event.imported_count,
              skippedCount: env.event.skipped_count,
            });
            if (cache.size > 32) {
              const oldest = cache.keys().next().value;
              if (oldest) cache.delete(oldest);
            }
          }
          const resetEpochAtEvent = workspaceResetEpochRef.current;
          const targetHostId = env.hostId;
          const verBefore = (liveProjectsVerRef.current[targetHostId] ?? 0) + 1;
          liveProjectsVerRef.current[targetHostId] = verBefore;
          void bridge
            .listProjects(targetHostId)
            .then((projects) => {
              if (
                workspaceResetEpochRef.current === resetEpochAtEvent &&
                (liveProjectsVerRef.current[targetHostId] ?? 0) === verBefore
              ) {
                setProjectsByHost((prev) => ({ ...prev, [targetHostId]: projects }));
              }
            })
            .catch(() => {});
        } else if (env.event.kind === 'authorized_client_updated') {
          const isRevoked = Boolean(env.event.revoked);
          liveSecurityVerRef.current[env.hostId] =
            (liveSecurityVerRef.current[env.hostId] ?? 0) + 1;
          setSecurityPostureByHost((prev) => {
            const existing = prev[env.hostId];
            if (!existing) return prev;
            const nextActive = isRevoked
              ? Math.max(0, existing.activeDeviceCount - 1)
              : existing.activeDeviceCount + 1;
            const nextRevoked = isRevoked
              ? existing.revokedDeviceCount + 1
              : existing.revokedDeviceCount;
            return {
              ...prev,
              [env.hostId]: {
                ...existing,
                activeDeviceCount: nextActive,
                revokedDeviceCount: nextRevoked,
                checks: existing.checks.map((c) =>
                  c.id === 'authorized_devices_audit'
                    ? {
                        ...c,
                        detail: `当前活跃授权设备 ${nextActive} 台 · 历史已吊销设备 ${nextRevoked} 台（吊销 < 100 ms 强制断流）`,
                      }
                    : c,
                ),
              },
            };
          });
          if (selectedHostIdRef.current === env.hostId) {
            const resetEpochAtEvent = workspaceResetEpochRef.current;
            void bridge
              .listAuthorizedClients(env.hostId)
              .then((nextClients) => {
                if (
                  workspaceResetEpochRef.current !== resetEpochAtEvent ||
                  selectedHostIdRef.current !== env.hostId
                ) {
                  return;
                }
                setClients(nextClients);
              })
              .catch(() => {});
          }
        } else if (env.event.kind === 'host_settings_updated') {
          const updated = env.event.settings;
          liveSettingsVerRef.current[env.hostId] =
            (liveSettingsVerRef.current[env.hostId] ?? 0) + 1;
          setSettingsByHost((prev) => ({
            ...prev,
            [env.hostId]: updated,
          }));
          if (selectedHostIdRef.current === env.hostId) {
            setSettingsLoadError(null);
          }
        } else if (env.event.kind === 'quota_updated') {
          const { harness, channel_id, usage_pct, health, resets_at_ms } = env.event;
          const normChannel = normalizeChannelId(channel_id);
          liveQuotasVerRef.current[env.hostId] =
            (liveQuotasVerRef.current[env.hostId] ?? 0) + 1;
          setQuotasByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            const nextItem: QuotaSnapshotDto = {
              harness,
              channelId: normChannel,
              usagePct: usage_pct,
              health,
              resetsAtMs: resets_at_ms ?? null,
              updatedAtMs: env.tsMs,
            };
            const exists = list.some(
              (q) => q.harness === harness && normalizeChannelId(q.channelId) === normChannel,
            );
            return {
              ...prev,
              [env.hostId]: exists
                ? list.map((q) =>
                    q.harness === harness && normalizeChannelId(q.channelId) === normChannel
                      ? nextItem
                      : q,
                  )
                : [...list, nextItem],
            };
          });
        } else if (
          env.event.kind === 'project_registered' ||
          env.event.kind === 'project_updated'
        ) {
          const project = env.event.project;
          const isNew = env.event.kind === 'project_registered';
          liveProjectsVerRef.current[env.hostId] =
            (liveProjectsVerRef.current[env.hostId] ?? 0) + 1;
          setProjectsByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            const exists = list.some((p) => p.projectId === project.projectId);
            return {
              ...prev,
              [env.hostId]: exists
                ? list.map((p) => (p.projectId === project.projectId ? project : p))
                : [...list, project],
            };
          });
          if (isNew) {
            setActiveProjectIdByHost((prev) => ({
              ...prev,
              [env.hostId]: project.projectId,
            }));
          }
          if (selectedHostIdRef.current === env.hostId) {
            setProjectsError(null);
          }
        } else if (env.event.kind === 'project_clone_progress') {
          const { clone_job_id, repo_url, phase, percent, finished_project_id, error } = env.event;
          if (finished_project_id) {
            setCloneJobsByHost((prev) => ({
              ...prev,
              [env.hostId]: (prev[env.hostId] ?? []).filter((j) => j.cloneJobId !== clone_job_id),
            }));
            setActiveProjectIdByHost((prev) => ({
              ...prev,
              [env.hostId]: finished_project_id,
            }));
          } else if (phase === '已取消并清理临时目录' && error === null) {
            setCloneJobsByHost((prev) => ({
              ...prev,
              [env.hostId]: (prev[env.hostId] ?? []).filter((j) => j.cloneJobId !== clone_job_id),
            }));
          } else {
            setCloneJobsByHost((prev) => {
              const list = prev[env.hostId] ?? [];
              const existing = list.find((j) => j.cloneJobId === clone_job_id);
              const nextJob: ActiveCloneJobView = {
                cloneJobId: clone_job_id,
                repoUrl: repo_url,
                targetDirName:
                  existing?.targetDirName ?? pendingCloneDirByUrlRef.current[repo_url] ?? null,
                phase,
                percent,
                cancelling: error ? false : (existing?.cancelling ?? false),
                error,
              };
              return {
                ...prev,
                [env.hostId]: existing
                  ? list.map((j) => (j.cloneJobId === clone_job_id ? nextJob : j))
                  : [nextJob, ...list],
              };
            });
          }
        } else if (env.event.kind === 'task_created') {
          const created = env.event.task;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            const exists = list.some((t) => t.taskId === created.taskId);
            return {
              ...prev,
              [env.hostId]: exists
                ? list.map((t) => (t.taskId === created.taskId ? created : t))
                : [created, ...list],
            };
          });
          setActiveProjectIdByHost((prev) => ({
            ...prev,
            [env.hostId]: created.projectId,
          }));
          setActiveTaskIdByHost((prev) => ({
            ...prev,
            [env.hostId]: created.taskId,
          }));
          setCancelTaskError(null);
          const pendingInitial = pendingInitialPromptRef.current;
          if (
            pendingInitial &&
            pendingInitial.hostId === env.hostId &&
            pendingInitial.projectId === created.projectId
          ) {
            pendingInitialPromptRef.current = null;
            setDesktopMainView('stream');
            autoSubmitSeqRef.current += 1;
            setAutoSubmitTurnInjection({
              token: autoSubmitSeqRef.current,
              prompt: pendingInitial.prompt,
              targetTaskId: created.taskId,
            });
          }
          const pendingDraft = pendingCopiedDraftRef.current;
          if (pendingDraft && pendingDraft.projectId === created.projectId) {
            pendingCopiedDraftRef.current = null;
            setCarriedDraftText(null);
            draftInjectSeqRef.current += 1;
            setRestoredDraftInjection({
              token: draftInjectSeqRef.current,
              text: pendingDraft.text,
              targetTaskId: created.taskId,
            });
          }
        } else if (env.event.kind === 'executor_switched' && env.taskId) {
          const nextTriple = env.event.to;
          const nextChannel = env.event.channel_id;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      defaultTriple: nextTriple,
                      channelId: nextChannel ?? t.channelId ?? 'default',
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'goal_iterated' && env.taskId && env.event.goal_state) {
          const nextGoalState = env.event.goal_state;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      goalState: nextGoalState,
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'plan_submitted' && env.taskId) {
          const planEv = env.event;
          let parsedPlan = planEv.plan;
          if (!parsedPlan) {
            try {
              const rawSteps = JSON.parse(planEv.steps_json) as unknown;
              if (Array.isArray(rawSteps)) {
                parsedPlan = {
                  planId: planEv.plan_id,
                  taskId: env.taskId,
                  summary: planEv.summary ?? null,
                  steps: rawSteps,
                  status: 'pending_approval',
                  feedback: null,
                  decidedBy: null,
                  createdAtMs: env.tsMs,
                  decidedAtMs: null,
                };
              }
            } catch {
              parsedPlan = undefined;
            }
          }
          if (parsedPlan) {
            const nextPlan = parsedPlan;
            liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
            setTasksByHost((prev) => {
              const list = prev[env.hostId] ?? [];
              if (!list.some((t) => t.taskId === env.taskId)) return prev;
              return {
                ...prev,
                [env.hostId]: list.map((t) => {
                  if (t.taskId !== env.taskId) return t;
                  const isTerminal = t.status === 'completed' || t.status === 'cancelled';
                  return {
                    ...t,
                    status: isTerminal ? t.status : ('awaiting_approval' as const),
                    activePlan: nextPlan,
                    updatedAtMs: env.tsMs,
                  };
                }),
              };
            });
          }
        } else if (env.event.kind === 'plan_decided' && env.taskId) {
          const decidedEv = env.event;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) => {
                if (t.taskId !== env.taskId) return t;
                const prevPlan = t.activePlan;
                const nextPlan =
                  prevPlan && prevPlan.planId === decidedEv.plan_id
                    ? {
                        ...prevPlan,
                        status: decidedEv.approved
                          ? ('approved' as const)
                          : ('revision_requested' as const),
                        feedback: decidedEv.feedback ?? prevPlan.feedback,
                        decidedBy: decidedEv.decided_by ?? prevPlan.decidedBy,
                        decidedAtMs: env.tsMs,
                      }
                    : prevPlan;
                const nextStatus =
                  t.status === 'awaiting_approval' && (t.pendingApprovalCount ?? 0) === 0
                    ? decidedEv.approved
                      ? ('running' as const)
                      : ('planning' as const)
                    : t.status;
                return {
                  ...t,
                  status: nextStatus,
                  activePlan: nextPlan,
                  updatedAtMs: env.tsMs,
                };
              }),
            };
          });
        } else if (env.event.kind === 'team_templates_updated') {
          const nextTemplates = env.event.templates;
          liveTeamTemplatesVerRef.current[env.hostId] =
            (liveTeamTemplatesVerRef.current[env.hostId] ?? 0) + 1;
          setTeamTemplatesByHost((prev) => ({
            ...prev,
            [env.hostId]: nextTemplates,
          }));
          if (selectedHostIdRef.current === env.hostId) {
            setTeamTemplatesError(null);
          }
        } else if (env.event.kind === 'team_topology_updated' && env.taskId) {
          const nextTopology = env.event.topology;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      teamTopology: nextTopology,
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'agents_md_sync_proposed' && env.taskId) {
          const proposed = env.event.proposal;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) => {
                if (t.taskId !== env.taskId) return t;
                const baseTopology: TaskTeamTopologySnapshot = t.teamTopology ?? {
                  templateId: 'builtin-flagship-5-role',
                  templateName: '旗舰 5 角色团队',
                  roles: [],
                  subtasks: [],
                  agentsMdProposals: [],
                };
                const rest = baseTopology.agentsMdProposals.filter(
                  (p) => p.proposalId !== proposed.proposalId,
                );
                return {
                  ...t,
                  teamTopology: {
                    ...baseTopology,
                    agentsMdProposals: [...rest, proposed],
                  },
                  updatedAtMs: env.tsMs,
                };
              }),
            };
          });
        } else if (env.event.kind === 'agents_md_sync_decided' && env.taskId) {
          const decidedEv = env.event;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) => {
                if (t.taskId !== env.taskId || !t.teamTopology) return t;
                return {
                  ...t,
                  teamTopology: {
                    ...t.teamTopology,
                    agentsMdProposals: t.teamTopology.agentsMdProposals.map((p) =>
                      p.proposalId === decidedEv.proposal_id
                        ? {
                            ...p,
                            status: decidedEv.approved
                              ? ('approved' as const)
                              : ('revision_requested' as const),
                            decidedBy: decidedEv.decided_by ?? p.decidedBy,
                          }
                        : p,
                    ),
                  },
                  updatedAtMs: env.tsMs,
                };
              }),
            };
          });
        } else if (env.event.kind === 'supervisor_noted' && env.taskId) {
          const notedEv = env.event;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) => {
                if (t.taskId !== env.taskId) return t;
                const baseTopology: TaskTeamTopologySnapshot = t.teamTopology ?? {
                  templateId: 'builtin-flagship-5-role',
                  templateName: '旗舰 5 角色团队',
                  roles: [],
                  subtasks: [],
                  agentsMdProposals: [],
                };
                const prevSup = baseTopology.supervisor ?? {
                  activeFlight: false,
                  zeroResidentProcess: true,
                  lastInspectedEventSeq: env.eventSeq,
                  lastWakeupAtMs: env.tsMs,
                  nextPeriodicCheckAtMs: null,
                  stallDeadlineAtMs: null,
                  sharedQuotaThrottled: false,
                  coalescedPendingTriggers: 0,
                  activeEscalation: null,
                  recentNotes: [],
                };
                const noteId = `sn-seq-${env.eventSeq}`;
                const nextNotes = prevSup.recentNotes.some((n) => n.noteId === noteId)
                  ? prevSup.recentNotes
                  : [
                      ...prevSup.recentNotes,
                      {
                        noteId,
                        trigger: notedEv.trigger,
                        summary: notedEv.note,
                        escalated: notedEv.escalated,
                        createdAtMs: env.tsMs,
                      },
                    ].slice(-200);
                return {
                  ...t,
                  teamTopology: {
                    ...baseTopology,
                    supervisor: {
                      ...prevSup,
                      lastInspectedEventSeq: Math.max(prevSup.lastInspectedEventSeq, env.eventSeq),
                      lastWakeupAtMs: env.tsMs,
                      activeEscalation:
                        notedEv.escalated && notedEv.escalation
                          ? notedEv.escalation
                          : prevSup.activeEscalation,
                      recentNotes: nextNotes,
                    },
                  },
                  updatedAtMs: env.tsMs,
                };
              }),
            };
          });
        } else if (env.event.kind === 'asset_produced' && env.taskId) {
          const assetEv = env.event;
          const scope = `${env.hostId}:${env.taskId}`;
          liveTaskAssetsVerRef.current[scope] = (liveTaskAssetsVerRef.current[scope] ?? 0) + 1;
          const ext =
            assetEv.mime === 'image/jpeg'
              ? 'jpg'
              : assetEv.mime === 'image/webp'
                ? 'webp'
                : 'png';
          const relPath =
            assetEv.rel_path && assetEv.rel_path.trim().length > 0
              ? assetEv.rel_path
              : `.agents/task/assets/${assetEv.blake3_hex}.${ext}`;
          const targetTaskId = env.taskId;
          setTaskAssetsByScope((prev) => {
            const list = prev[scope] ?? [];
            const prevMatch = list.find((a) => a.blake3Hex === assetEv.blake3_hex);
            const effectiveRelPath = assetEv.rel_path || prevMatch?.relPath || relPath;
            const isLocalRefRole =
              typeof assetEv.role === 'object' &&
              assetEv.role !== null &&
              'custom' in assetEv.role &&
              assetEv.role.custom === 'local_reference';
            const kind =
              assetEv.state === 'ready' && effectiveRelPath.includes('/input-') && !isLocalRefRole
                ? 'user_input_image'
                : 'design_mockup';
            const nextSummary: TaskAssetSummary = {
              taskId: targetTaskId,
              blake3Hex: assetEv.blake3_hex,
              kind,
              mime: assetEv.mime || prevMatch?.mime || 'image/png',
              relPath: effectiveRelPath,
              byteLen: assetEv.byte_len > 0 ? assetEv.byte_len : prevMatch?.byteLen ?? 0,
              width: assetEv.width > 0 ? assetEv.width : prevMatch?.width ?? 0,
              height: assetEv.height > 0 ? assetEv.height : prevMatch?.height ?? 0,
              role: assetEv.role,
              state: assetEv.state,
              prompt: assetEv.prompt ?? prevMatch?.prompt ?? null,
              createdAtMs: prevMatch?.createdAtMs ?? env.tsMs,
            };
            const merged = [
              nextSummary,
              ...list.filter((a) => a.blake3Hex !== assetEv.blake3_hex),
            ].sort((a, b) => b.createdAtMs - a.createdAtMs);
            return { ...prev, [scope]: merged };
          });
        } else if (env.event.kind === 'cron_jobs_updated') {
          const sorted = sortCronJobsForDisplay(env.event.jobs);
          liveCronJobsVerRef.current[env.hostId] =
            (liveCronJobsVerRef.current[env.hostId] ?? 0) + 1;
          setCronJobsByHost((prev) => ({ ...prev, [env.hostId]: sorted }));
        } else if (env.event.kind === 'cron_job_fired') {
          const fired = env.event;
          liveCronJobsVerRef.current[env.hostId] =
            (liveCronJobsVerRef.current[env.hostId] ?? 0) + 1;
          setCronJobsByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((j) => j.cronId === fired.cron_id)) return prev;
            const nextList = list.map((j) => {
              if (j.cronId !== fired.cron_id) return j;
              if (j.payload.recentRuns.some((r) => r.runId === fired.run.runId)) return j;
              const nextCount = j.runCount + 1;
              const hitMax = j.maxRuns !== null && nextCount >= j.maxRuns;
              return {
                ...j,
                runCount: nextCount,
                enabled: hitMax ? false : j.enabled,
                nextFireAtMs: hitMax ? null : j.nextFireAtMs,
                lastFiredAtMs: fired.run.firedAtMs,
                payload: {
                  ...j.payload,
                  recentRuns: [fired.run, ...j.payload.recentRuns].slice(0, CRON_MAX_RECENT_RUNS),
                },
              };
            });
            return { ...prev, [env.hostId]: sortCronJobsForDisplay(nextList) };
          });
        } else if (env.event.kind === 'safe_switchback_updated' && env.taskId) {
          const nextSb = env.event.state ?? undefined;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      safeSwitchback: nextSb,
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'task_status_changed' && env.taskId) {
          const nextStatus = env.event.status;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? { ...t, status: nextStatus, updatedAtMs: env.tsMs }
                  : t,
              ),
            };
          });
        } else if (
          (env.event.kind === 'turn_started' ||
            env.event.kind === 'turn_completed' ||
            env.event.kind === 'turn_failed') &&
          env.taskId
        ) {
          const isRecoverableSuspend =
            env.event.kind === 'turn_failed' &&
            (env.event.category === 'auth_expired' ||
              env.event.category === 'boot_timeout' ||
              env.event.category === 'rate_limit_exhausted');
          const nextStatus =
            env.event.kind === 'turn_started'
              ? ('running' as const)
              : env.event.kind === 'turn_completed' || isRecoverableSuspend
                ? ('paused_standby' as const)
                : ('failed' as const);
          const turnSeq = env.event.turn_seq;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) => {
                if (t.taskId !== env.taskId) return t;
                // Terminal states (`completed` / `cancelled`) must never be resurrected by late turn events
                if (t.status === 'completed' || t.status === 'cancelled') return t;
                const resolvedStatus =
                  nextStatus === 'paused_standby' && !isRecoverableSuspend && t.status !== 'running'
                    ? t.status
                    : nextStatus;
                return {
                  ...t,
                  status: resolvedStatus,
                  lastTurnSeq: Math.max(t.lastTurnSeq, turnSeq),
                  updatedAtMs: env.tsMs,
                };
              }),
            };
          });
        } else if (env.event.kind === 'approval_requested' && env.taskId) {
          const apprEv = env.event;
          const targetTaskId = env.taskId;
          liveApprovalsVerRef.current[env.hostId] =
            (liveApprovalsVerRef.current[env.hostId] ?? 0) + 1;
          setPendingApprovalsByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            const nextSummary: PendingApprovalSummary = {
              approvalId: apprEv.approval_id,
              taskId: targetTaskId,
              sessionId: env.sessionId ?? '',
              risk: apprEv.risk,
              toolName: apprEv.tool_name,
              inputJson: apprEv.input_json,
              supportsUpdatedInput: apprEv.supports_updated_input,
              sessionTrustPrefix: apprEv.session_trust_prefix ?? null,
              hibernated: apprEv.hibernated ?? false,
              createdAtMs: env.tsMs,
            };
            return {
              ...prev,
              [env.hostId]: [
                ...list.filter((a) => a.approvalId !== apprEv.approval_id),
                nextSummary,
              ],
            };
          });
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === targetTaskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) => {
                if (t.taskId !== targetTaskId) return t;
                if (t.status === 'completed' || t.status === 'cancelled') return t;
                return {
                  ...t,
                  status: 'awaiting_approval',
                  pendingApprovalCount: (t.pendingApprovalCount ?? 0) + 1,
                  updatedAtMs: env.tsMs,
                };
              }),
            };
          });
        } else if (env.event.kind === 'approval_hibernated') {
          const hibId = env.event.approval_id;
          liveApprovalsVerRef.current[env.hostId] =
            (liveApprovalsVerRef.current[env.hostId] ?? 0) + 1;
          setPendingApprovalsByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            return {
              ...prev,
              [env.hostId]: list.map((a) =>
                a.approvalId === hibId ? { ...a, hibernated: true } : a,
              ),
            };
          });
        } else if (env.event.kind === 'approval_resolved' && env.taskId) {
          const resolvedId = env.event.approval_id;
          const targetTaskId = env.taskId;
          liveApprovalsVerRef.current[env.hostId] =
            (liveApprovalsVerRef.current[env.hostId] ?? 0) + 1;
          setPendingApprovalsByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            return {
              ...prev,
              [env.hostId]: list.filter((a) => a.approvalId !== resolvedId),
            };
          });
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === targetTaskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) => {
                if (t.taskId !== targetTaskId) return t;
                const nextPending = Math.max(0, (t.pendingApprovalCount ?? 1) - 1);
                const nextStatus =
                  nextPending === 0 && t.status === 'awaiting_approval' ? 'running' : t.status;
                return {
                  ...t,
                  status: nextStatus,
                  pendingApprovalCount: nextPending,
                  updatedAtMs: env.tsMs,
                };
              }),
            };
          });
        } else if (env.event.kind === 'task_mute_updated' && env.taskId) {
          const mutedUntilMs = env.event.muted_until_ms;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      mutedUntilMs: mutedUntilMs ?? undefined,
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'task_archived' && env.taskId) {
          const archivedAtMs = env.event.archived
            ? (env.event.archived_at_ms ?? env.tsMs)
            : undefined;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      archivedAtMs,
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'worktree_gc_executed') {
          const cleanedIds = env.event.cleaned_task_ids;
          const skippedIds = env.event.skipped_dirty_task_ids;
          const freedBytes = env.event.freed_bytes;
          setLastGcSummaryByHost((prev) => ({
            ...prev,
            [env.hostId]: {
              cleanedCount: cleanedIds.length,
              skippedDirtyCount: skippedIds.length,
              freedBytes,
            },
          }));
          if (cleanedIds.length > 0) {
            const cleanedSet = new Set(cleanedIds);
            liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
            setTasksByHost((prev) => {
              const list = prev[env.hostId] ?? [];
              if (!list.some((t) => cleanedSet.has(t.taskId))) return prev;
              return {
                ...prev,
                [env.hostId]: list.map((t) =>
                  cleanedSet.has(t.taskId)
                    ? {
                        ...t,
                        worktreePath: null,
                        updatedAtMs: env.tsMs,
                      }
                    : t,
                ),
              };
            });
            setTaskAssetsByScope((prev) => {
              let changed = false;
              const next = { ...prev };
              for (const cid of cleanedIds) {
                const scopeKey = `${env.hostId}:${cid}`;
                if (Object.prototype.hasOwnProperty.call(next, scopeKey)) {
                  delete next[scopeKey];
                  changed = true;
                }
              }
              return changed ? next : prev;
            });
          }
        } else if (env.event.kind === 'session_trust_updated' && env.taskId) {
          const nextRules = env.event.rules;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? { ...t, sessionTrustRules: nextRules, updatedAtMs: env.tsMs }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'workspace_diff_updated' && env.taskId) {
          const scopeKey = `${env.hostId}:${env.taskId}`;
          const fileCount = env.event.changed_files.length;
          setWorkspaceDiffRevByScope((prev) => ({
            ...prev,
            [scopeKey]: (prev[scopeKey] ?? 0) + 1,
          }));
          setDiffFilesCountByScope((prev) => ({
            ...prev,
            [scopeKey]: fileCount,
          }));
        } else if (env.event.kind === 'diff_comments_updated' && env.taskId) {
          const scopeKey = `${env.hostId}:${env.taskId}`;
          const nextComments = env.event.comments;
          setLiveDiffCommentsByScope((prev) => ({
            ...prev,
            [scopeKey]: nextComments,
          }));
          setDiffDraftCountByScope((prev) => ({
            ...prev,
            [scopeKey]: nextComments.filter((c) => c.status === 'draft').length,
          }));
        } else if (env.event.kind === 'turn_rolled_back' && env.taskId) {
          const targetSeq = env.event.target_turn_seq;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      lastTurnSeq: Math.max(t.lastTurnSeq, targetSeq) + 1,
                      status:
                        t.status === 'running' || t.status === 'failed'
                          ? 'paused_standby'
                          : t.status,
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        } else if (env.event.kind === 'external_session_synced') {
          const extEv = env.event;
          if (env.taskId) {
            liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
            setTasksByHost((prev) => {
              const list = prev[env.hostId] ?? [];
              if (!list.some((t) => t.taskId === env.taskId)) return prev;
              return {
                ...prev,
                [env.hostId]: list.map((t) =>
                  t.taskId === env.taskId
                    ? {
                        ...t,
                        externalTakeover: {
                          externalId: extEv.external_id,
                          harness: extEv.harness,
                          released: extEv.released,
                          resumeCommand:
                            extEv.resume_command ?? t.externalTakeover?.resumeCommand ?? '',
                          syncedCursorBytes: t.externalTakeover?.syncedCursorBytes ?? 0,
                        },
                        updatedAtMs: env.tsMs,
                      }
                    : t,
                ),
              };
            });
          }
          setExternalSessionsByHost((prev) => {
            const list = prev[env.hostId];
            if (!list || list.length === 0) return prev;
            let touched = false;
            const nextList = list.map((s) => {
              if (s.externalId !== extEv.external_id || s.harness !== extEv.harness) return s;
              touched = true;
              return {
                ...s,
                lockedByExternal: extEv.locked_by_external,
                takenOverTaskId: env.taskId ?? s.takenOverTaskId,
                updatedAtMs: Math.max(s.updatedAtMs, env.tsMs),
              };
            });
            return touched ? { ...prev, [env.hostId]: nextList } : prev;
          });
        } else if (env.event.kind === 'task_disposed' && env.taskId) {
          const disposedPolicy = env.event.policy;
          const disposedSucceeded = !env.event.error;
          liveTasksVerRef.current[env.hostId] = (liveTasksVerRef.current[env.hostId] ?? 0) + 1;
          setTasksByHost((prev) => {
            const list = prev[env.hostId] ?? [];
            if (!list.some((t) => t.taskId === env.taskId)) return prev;
            return {
              ...prev,
              [env.hostId]: list.map((t) =>
                t.taskId === env.taskId
                  ? {
                      ...t,
                      disposalPolicy: disposedPolicy,
                      status: disposedSucceeded ? ('completed' as const) : t.status,
                      updatedAtMs: env.tsMs,
                    }
                  : t,
              ),
            };
          });
        }
      }
    });
  }, [bridge]);

  const refreshDoctorForHost = useCallback(
    (hostId: string) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const doctorVerBefore = liveDoctorVerRef.current[hostId] ?? 0;
      setDoctorError(null);
      if (!doctorByHostRef.current[hostId]) {
        setDoctorLoading(true);
      }
      void bridge
        .getHostDoctor(hostId)
        .then((report) => {
          if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
          if ((liveDoctorVerRef.current[hostId] ?? 0) === doctorVerBefore) {
            setDoctorByHost((prev) => ({ ...prev, [hostId]: report }));
          }
        })
        .catch((err: unknown) => {
          if (
            workspaceResetEpochRef.current !== resetEpochAtStart ||
            selectedHostIdRef.current !== hostId
          ) {
            return;
          }
          setDoctorError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'HOST_DOCTOR_TIMEOUT',
                  hostId,
                  harness: null,
                  summary: '读取宿主机环境体检快照失败，请重试',
                  recovery: { kind: 'retry_load_doctor', label: '重试读取' },
                },
          );
        })
        .finally(() => {
          if (
            workspaceResetEpochRef.current === resetEpochAtStart &&
            selectedHostIdRef.current === hostId
          ) {
            setDoctorLoading(false);
          }
        });
    },
    [bridge],
  );

  const refreshSettingsForHost = useCallback(
    (hostId: string) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const settingsVerBefore = liveSettingsVerRef.current[hostId] ?? 0;
      setSettingsLoadError(null);
      if (!settingsByHostRef.current[hostId]) {
        setSettingsLoading(true);
      }
      void bridge
        .getEffectiveSettings(hostId)
        .then((settings) => {
          if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
          if ((liveSettingsVerRef.current[hostId] ?? 0) === settingsVerBefore) {
            setSettingsByHost((prev) => ({ ...prev, [hostId]: settings }));
          }
        })
        .catch((err: unknown) => {
          if (
            workspaceResetEpochRef.current !== resetEpochAtStart ||
            selectedHostIdRef.current !== hostId
          ) {
            return;
          }
          setSettingsLoadError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId,
                  harness: null,
                  summary: '读取宿主机全局设置失败，请重试',
                  recovery: { kind: 'retry_load_settings', label: '重试读取' },
                },
          );
        })
        .finally(() => {
          if (
            workspaceResetEpochRef.current === resetEpochAtStart &&
            selectedHostIdRef.current === hostId
          ) {
            setSettingsLoading(false);
          }
        });
    },
    [bridge],
  );

  const refreshProjectsForHost = useCallback(
    (hostId: string) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const projectsVerBefore = liveProjectsVerRef.current[hostId] ?? 0;
      setProjectsError(null);
      if ((projectsByHostRef.current[hostId] ?? []).length === 0) {
        setProjectsLoading(true);
      }
      void bridge
        .listProjects(hostId)
        .then((nextProjects) => {
          if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
          if ((liveProjectsVerRef.current[hostId] ?? 0) === projectsVerBefore) {
            setProjectsByHost((prev) => ({ ...prev, [hostId]: nextProjects }));
            setActiveProjectIdByHost((prev) => {
              const cur = prev[hostId];
              if (cur && nextProjects.some((p) => p.projectId === cur)) return prev;
              return { ...prev, [hostId]: nextProjects[0]?.projectId ?? null };
            });
          }
        })
        .catch((err: unknown) => {
          if (
            workspaceResetEpochRef.current !== resetEpochAtStart ||
            selectedHostIdRef.current !== hostId
          ) {
            return;
          }
          setProjectsError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId,
                  harness: null,
                  summary: '读取宿主机项目列表失败，请重试',
                  recovery: { kind: 'retry_operation', label: '重试读取' },
                },
          );
        })
        .finally(() => {
          if (
            workspaceResetEpochRef.current === resetEpochAtStart &&
            selectedHostIdRef.current === hostId
          ) {
            setProjectsLoading(false);
          }
        });
    },
    [bridge],
  );

  const handleToggleSidebar = useCallback(() => {
    if (isMobileRef.current) {
      setMobileProjectsOpen((prev) => !prev);
      return;
    }
    setSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        localStorage.setItem(SIDEBAR_COLLAPSED_KEY, String(next));
      } catch {
        // Ignore storage errors
      }
      return next;
    });
  }, []);

  const handleToggleDiffInspector = useCallback(() => {
    if (isMobileRef.current) {
      setMobileActivePane((prev) => (prev === 'diff' ? 'stream' : 'diff'));
      return;
    }
    if (isNarrowDesktopRef.current) {
      setNarrowInspectorDrawerOpen((prev) => !prev);
      return;
    }
    setInspectorCollapsed((prev) => {
      const next = !prev;
      writeStoredInspectorCollapsed(next);
      return next;
    });
  }, []);

  const handleOpenDiffFile = useCallback(
    (relPath: string) => {
      const hostId = selectedHostIdRef.current;
      const taskId = hostId ? activeTaskIdByHost[hostId] : null;
      if (hostId && taskId) {
        diffJumpSeqRef.current += 1;
        setFocusedDiffTarget({ hostId, taskId, relPath, seq: diffJumpSeqRef.current });
      }
      if (isMobileRef.current) {
        setMobileActivePane('diff');
        return;
      }
      setInspectorTab('diff');
      if (isNarrowDesktopRef.current) {
        setNarrowInspectorDrawerOpen(true);
        return;
      }
      setInspectorCollapsed(false);
      writeStoredInspectorCollapsed(false);
    },
    [activeTaskIdByHost],
  );

  const refreshTeamTemplatesForHost = useCallback(
    async (hostId: string) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const verBefore = liveTeamTemplatesVerRef.current[hostId] ?? 0;
      if (selectedHostIdRef.current === hostId) {
        setTeamTemplatesError(null);
        if ((teamTemplatesByHostRef.current[hostId] ?? []).length === 0) {
          setTeamTemplatesLoading(true);
        }
      }
      try {
        const list = await bridge.listTeamTemplates(hostId);
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        if ((liveTeamTemplatesVerRef.current[hostId] ?? 0) === verBefore) {
          setTeamTemplatesByHost((prev) => ({ ...prev, [hostId]: list }));
        }
      } catch (err: unknown) {
        if (
          workspaceResetEpochRef.current === resetEpochAtStart &&
          selectedHostIdRef.current === hostId
        ) {
          setTeamTemplatesError(
            isStructuredAppError(err)
              ? err
              : {
                  code: 'INTERNAL_ERROR',
                  hostId,
                  harness: null,
                  summary: '加载 5 角色团队模板失败，请重试同步。',
                  recovery: { kind: 'retry_operation', label: '重试加载' },
                },
          );
        }
      } finally {
        if (
          workspaceResetEpochRef.current === resetEpochAtStart &&
          selectedHostIdRef.current === hostId
        ) {
          setTeamTemplatesLoading(false);
        }
      }
    },
    [bridge],
  );

  const handleOpenDoctorSettings = useCallback(
    (tab: SettingsTabKey = 'doctor') => {
      setSettingsInitialTab(tab);
      setSettingsFocusSection(null);
      setSettingsOpen(true);
      const hostId = selectedHostIdRef.current;
      if (hostId) {
        refreshDoctorForHost(hostId);
        refreshSettingsForHost(hostId);
        void refreshTeamTemplatesForHost(hostId);
      }
    },
    [refreshDoctorForHost, refreshSettingsForHost, refreshTeamTemplatesForHost],
  );

  const refreshEffectiveSettingsForProject = useCallback(
    (hostId: string, projectId: string) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const settingsVerBefore = liveSettingsVerRef.current[hostId] ?? 0;
      void bridge
        .getEffectiveSettings(hostId, projectId)
        .then((settings) => {
          if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
          if ((liveSettingsVerRef.current[hostId] ?? 0) === settingsVerBefore) {
            setSettingsByHost((prev) => ({ ...prev, [hostId]: settings }));
          }
        })
        .catch(() => {
          // Retain cached host settings cleanly on transient read failure
        });
    },
    [bridge],
  );

  // Global shortcuts: Cmd/Ctrl+, (Settings, S-07), Cmd/Ctrl+B (Sidebar, S-08), Cmd/Ctrl+N (New Task, S-09)
  useEffect(() => {
    const onCompStart = () => {
      globalComposingRef.current = true;
    };
    const onCompEnd = () => {
      globalComposingRef.current = false;
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if ((!event.metaKey && !event.ctrlKey) || event.altKey) {
        return;
      }
      if (
        isAppLockedRef.current ||
        globalComposingRef.current ||
        event.isComposing ||
        event.keyCode === 229 ||
        !selectedHostIdRef.current
      ) {
        return;
      }
      if (event.shiftKey) {
        if (!isMobileRef.current && event.key.toLowerCase() === 'a') {
          event.preventDefault();
          const next = !quickApprovalOpenRef.current;
          if (next) setCommandPaletteOpen(false);
          setQuickApprovalOpen(next);
        }
        return;
      }
      if (event.key.toLowerCase() === 'k') {
        event.preventDefault();
        const next = !commandPaletteOpenRef.current;
        if (next) setQuickApprovalOpen(false);
        setCommandPaletteOpen(next);
      } else if (event.key === ',') {
        event.preventDefault();
        setCommandPaletteOpen(false);
        setQuickApprovalOpen(false);
        handleOpenDoctorSettings('doctor');
      } else if (event.key.toLowerCase() === 'b') {
        event.preventDefault();
        handleToggleSidebar();
      } else if (event.key === '\\') {
        event.preventDefault();
        handleToggleDiffInspector();
      } else if (event.key.toLowerCase() === 'n') {
        const targetProjectId = activeProjectIdRef.current;
        const targetHostId = selectedHostIdRef.current;
        if (targetProjectId && targetHostId && !anyOverlayOpenRef.current) {
          event.preventDefault();
          setMobileProjectsOpen(false);
          setCarriedDraftText(null);
          setCreateTaskProjectId(targetProjectId);
          refreshEffectiveSettingsForProject(targetHostId, targetProjectId);
          void refreshTeamTemplatesForHost(targetHostId);
        }
      }
    };
    window.addEventListener('compositionstart', onCompStart, true);
    window.addEventListener('compositionend', onCompEnd, true);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('compositionstart', onCompStart, true);
      window.removeEventListener('compositionend', onCompEnd, true);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [
    handleOpenDoctorSettings,
    handleToggleDiffInspector,
    handleToggleSidebar,
    refreshTeamTemplatesForHost,
    refreshEffectiveSettingsForProject,
  ]);

  useEffect(() => {
    const triggerForegroundCatchup = () => {
      if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return;
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      void bridge
        .reconnectHostNow(hostId)
        .then(async (nextSnap) => {
          if (
            workspaceResetEpochRef.current !== resetEpochAtStart ||
            selectedHostIdRef.current !== hostId
          ) {
            return;
          }
          liveSnapshotVerRef.current[hostId] = (liveSnapshotVerRef.current[hostId] ?? 0) + 1;
          setSnapshotsByHost((prev) => ({ ...prev, [hostId]: nextSnap }));
          const nextQueue = await bridge.listOfflineQueue(hostId);
          if (
            workspaceResetEpochRef.current !== resetEpochAtStart ||
            selectedHostIdRef.current !== hostId
          ) {
            return;
          }
          liveQueueVerRef.current[hostId] = (liveQueueVerRef.current[hostId] ?? 0) + 1;
          setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
        })
        .catch(() => {
          // Structured error state surfaces via active snapshot or explicit user retry
        });
    };

    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', triggerForegroundCatchup);
    }
    if (typeof window !== 'undefined') {
      window.addEventListener('online', triggerForegroundCatchup);
    }
    return () => {
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', triggerForegroundCatchup);
      }
      if (typeof window !== 'undefined') {
        window.removeEventListener('online', triggerForegroundCatchup);
      }
    };
  }, [bridge]);

  // S-32 Client-Local WebAuthn / Face ID auto-lock on background timeout & cross-window sync
  const cancelPendingLanProbe = useCallback(() => {
    lanProbeSeqRef.current += 1;
    if (lanProbeTimerRef.current !== null) {
      window.clearTimeout(lanProbeTimerRef.current);
      lanProbeTimerRef.current = null;
    }
    setProbingLan(false);
  }, []);

  useEffect(() => {
    return () => {
      lanProbeSeqRef.current += 1;
      if (lanProbeTimerRef.current !== null) {
        window.clearTimeout(lanProbeTimerRef.current);
        lanProbeTimerRef.current = null;
      }
    };
  }, []);

  const clearWorkspaceLocalState = useCallback(() => {
    workspaceResetEpochRef.current += 1;
    reconnectSeqRef.current += 1;
    hostLoadSeqRef.current += 1;
    inboxRefreshSeqRef.current += 1;
    bridgeInboxSeqRef.current += 1;
    unknownHostRefreshSeqRef.current += 1;
    externalScanSeqRef.current += 1;
    selectedHostIdRef.current = null;
    activeProjectIdRef.current = null;
    activeTaskIdRef.current = null;
    hostsRef.current = [];
    snapshotsByHostRef.current = {};
    doctorByHostRef.current = {};
    securityPostureByHostRef.current = {};
    burnInReportByHostRef.current = {};
    v1ImportOutcomeByCmdIdRef.current.clear();
    settingsByHostRef.current = {};
    teamTemplatesByHostRef.current = {};
    projectsByHostRef.current = {};
    tasksByHostRef.current = {};
    streamCachesByHostRef.current.clear();
    queuedGoalDraftByCmdIdRef.current.clear();
    pendingCopiedDraftRef.current = null;
    pendingInitialPromptRef.current = null;
    pendingCloneDirByUrlRef.current = {};
    cancelPendingLanProbe();
    resetLocalDaemonUiState();
    setReconnecting(false);
    setProbingLan(false);
    setLanProbeFeedback(null);
    setConnectionActionError(null);
    setRevokeError(null);
    setRevokingPubkeys(new Set());
    setRevokingOfflineIds(new Set());
    setFailedRevokeClient(null);
    setLoadError(null);
    setConsumedNotice(null);
    setSkippedNotice(null);
    setRevokedNotice(null);
    setCarriedDraftText(null);
    setRestoredDraftInjection(null);
    setRestoredGoalDraftJson(null);
    setAutoSubmitTurnInjection(null);
    setPtyPrefillCommand(null);
    setPendingEventAnchor(null);
    setFocusedDiffTarget(null);
    setActiveDiffEditorDirty(false);
    setWorkspaceDiffRevByScope({});
    setPtyActivatedByScope({});
    setPtyRunningByScope({});
    setMobileTaskDetailOpen(false);
    setTaskAssetsLoadingByScope({});
    setTaskAssetsErrorByScope({});
    setDoctorLoading(false);
    setSecurityLoading(false);
    setBurnInLoading(false);
    setSettingsLoading(false);
    setProjectsLoading(false);
    setTeamTemplatesLoading(false);
    setCronJobsLoading(false);
    setDoctorError(null);
    setSecurityError(null);
    setBurnInError(null);
    setV1ImportOpen(false);
    setSettingsLoadError(null);
    setProjectsError(null);
    setTeamTemplatesError(null);
    setCancelTaskError(null);
    setCancellingTaskId(null);
    setWorktreeGcHostId(null);
    setExternalScanPhase('idle');
    setExternalScanError(null);
    setInboxLoading(false);
    setInboxLoadError(null);
    setBiometricConfig(readBiometricLockConfig());
    setIsAppLocked(false);
    setLockedBackgroundUpdates(0);
    setHosts([]);
    setSelectedHostId(null);
    setClients([]);
    setSnapshotsByHost({});
    setQueueByHost({});
    setDoctorByHost({});
    setSecurityPostureByHost({});
    setBurnInReportByHost({});
    setSettingsByHost({});
    setQuotasByHost({});
    setTeamTemplatesByHost({});
    setProjectsByHost({});
    setTasksByHost({});
    setExternalSessionsByHost({});
    setPendingOfflineTasksByHost({});
    setActiveProjectIdByHost({});
    setActiveTaskIdByHost({});
    setCloneJobsByHost({});
    setTaskAssetsByScope({});
    setLiveDiffCommentsByScope({});
    setDiffFilesCountByScope({});
    setDiffDraftCountByScope({});
    setCronJobsByHost({});
    setPendingApprovalsByHost({});
    setBridgeInboxItems([]);
    setLastGcSummaryByHost({});
    setWizardOpen(false);
    setDevicesOpen(false);
    setSettingsOpen(false);
    setHostPopoverOpen(false);
    setMailboxOpen(false);
    setUpgradeGuideOpen(false);
    setDisposalOpen(false);
    setHandoffOverlayOpen(false);
    setGoalOverlayOpen(false);
    setCronOverlayOpen(false);
    setMemoryOverlayOpen(false);
    setInboxOverlayOpen(false);
    setGlobalQuotaOpen(false);
    setWorktreeGcOpen(false);
    setCommandPaletteOpen(false);
    setQuickApprovalOpen(false);
    setMobileProjectsOpen(false);
    setAddProjectOpen(false);
    setSettingsProjectId(null);
    setCreateTaskProjectId(null);
    setPreviewExternalSession(null);
    setNarrowInspectorDrawerOpen(false);
  }, [cancelPendingLanProbe, resetLocalDaemonUiState]);

  useEffect(() => {
    const unsubSync = subscribeBiometricCrossWindowSync((update) => {
      if (update.config) {
        setBiometricConfig(update.config);
        if (!update.config.enabled) {
          setIsAppLocked(false);
          setLockedBackgroundUpdates(0);
        }
      }
      if (typeof update.locked === 'boolean') {
        setIsAppLocked(update.locked);
        if (!update.locked) setLockedBackgroundUpdates(0);
      }
      if (update.vaultReset) {
        if (handlingLocalVaultResetRef.current) return;
        clearWorkspaceLocalState();
        void bridge.resetLocalDeviceCache?.()?.catch(() => {});
      }
    });
    const onVisibilityAutoLock = () => {
      const cfg = readBiometricLockConfig();
      if (!cfg.enabled || !cfg.credentialId) return;
      if (document.visibilityState === 'hidden') {
        hiddenSinceRef.current = Date.now();
        if (cfg.timeoutSec === 0) {
          setIsAppLocked(true);
          broadcastBiometricLockedState(true);
        }
      } else if (hiddenSinceRef.current !== null) {
        const elapsedMs = Date.now() - hiddenSinceRef.current;
        hiddenSinceRef.current = null;
        if (elapsedMs >= cfg.timeoutSec * 1000) {
          setIsAppLocked(true);
          broadcastBiometricLockedState(true);
        }
      }
    };
    document.addEventListener('visibilitychange', onVisibilityAutoLock);
    return () => {
      unsubSync();
      document.removeEventListener('visibilitychange', onVisibilityAutoLock);
    };
  }, [bridge, clearWorkspaceLocalState]);

  const handleSelectHost = useCallback(
    async (hostId: string) => {
      const seq = ++hostLoadSeqRef.current;
      cancelPendingLanProbe();
      setLanProbeFeedback(null);
      setSelectedHostId(hostId);
      setHostPopoverOpen(false);
      setRevokeError(null);
      setConnectionActionError(null);
      setFailedRevokeClient(null);
      setConsumedNotice(null);
      try {
        await loadHostDetails(hostId, seq);
      } catch (err) {
        if (hostLoadSeqRef.current !== seq) return;
        setRevokeError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId,
                harness: null,
                summary: '读取该宿主机状态失败，请重试',
                recovery: { kind: 'retry_operation', label: '重试读取' },
              },
        );
      }
    },
    [cancelPendingLanProbe, loadHostDetails],
  );

  const handleReconnectNow = useCallback(async () => {
    if (!activeHost) return;
    const targetHostId = activeHost.hostId;
    const targetHostAlias = activeHost.alias;
    const resetEpochAtStart = workspaceResetEpochRef.current;
    const seq = ++reconnectSeqRef.current;
    setConnectionActionError(null);
    setReconnecting(true);
    try {
      const nextSnap = await bridge.reconnectHostNow(targetHostId);
      if (
        workspaceResetEpochRef.current !== resetEpochAtStart ||
        reconnectSeqRef.current !== seq
      ) {
        return;
      }
      liveSnapshotVerRef.current[targetHostId] =
        (liveSnapshotVerRef.current[targetHostId] ?? 0) + 1;
      setSnapshotsByHost((prev) => ({ ...prev, [targetHostId]: nextSnap }));
    } catch (err) {
      if (
        workspaceResetEpochRef.current !== resetEpochAtStart ||
        reconnectSeqRef.current !== seq
      ) {
        return;
      }
      if (selectedHostIdRef.current === targetHostId) {
        setConnectionActionError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'RELAY_UNREACHABLE',
                hostId: targetHostAlias,
                harness: null,
                summary: '重新探测宿主机路由失败，请检查网络或守护进程后重试',
                recovery: { kind: 'reconnect_now', label: '立即重连' },
              },
        );
      }
    } finally {
      if (
        workspaceResetEpochRef.current === resetEpochAtStart &&
        reconnectSeqRef.current === seq
      ) {
        setReconnecting(false);
      }
    }
  }, [activeHost, bridge]);

  const handleProbeLanDirect = useCallback(async () => {
    if (!activeHost || !bridge.probeLanDirect) return;
    const targetHostId = activeHost.hostId;
    const seq = ++lanProbeSeqRef.current;
    if (lanProbeTimerRef.current !== null) {
      window.clearTimeout(lanProbeTimerRef.current);
      lanProbeTimerRef.current = null;
    }
    setLanProbeFeedback(null);
    setProbingLan(true);

    let localTimerId: number | null = null;
    try {
      const budgetPromise = new Promise<'timeout'>((resolve) => {
        localTimerId = window.setTimeout(() => {
          if (lanProbeTimerRef.current === localTimerId) {
            lanProbeTimerRef.current = null;
          }
          resolve('timeout');
        }, WEBRTC_LAN_PROBE_BUDGET_MS);
        lanProbeTimerRef.current = localTimerId;
      });
      const result = await Promise.race([bridge.probeLanDirect(targetHostId), budgetPromise]);
      if (lanProbeSeqRef.current !== seq) return;
      if (result === 'timeout') {
        setLanProbeFeedback('局域网 UDP 暂不可达（1.5 s 探测预算），已静默维持加密中继通道');
        return;
      }
      liveSnapshotVerRef.current[targetHostId] =
        (liveSnapshotVerRef.current[targetHostId] ?? 0) + 1;
      setSnapshotsByHost((prev) => ({ ...prev, [targetHostId]: result }));
      if (result.routeTier === 'tier1_lan_quic' && result.lanTransportKind === 'str0m_webrtc') {
        setLanProbeFeedback(null);
      } else {
        setLanProbeFeedback('局域网直连暂不可达，已静默维持加密中继通道');
      }
    } catch {
      if (lanProbeSeqRef.current === seq) {
        setLanProbeFeedback('局域网直连暂不可达，已静默维持加密中继通道');
      }
    } finally {
      if (localTimerId !== null) {
        window.clearTimeout(localTimerId);
        if (lanProbeTimerRef.current === localTimerId) {
          lanProbeTimerRef.current = null;
        }
      }
      if (lanProbeSeqRef.current === seq) {
        setProbingLan(false);
      }
    }
  }, [activeHost, bridge]);

  const handleChangeBiometricConfig = useCallback((next: BiometricLockConfig) => {
    writeBiometricLockConfig(next);
    setBiometricConfig(next);
    if (!next.enabled) {
      setIsAppLocked(false);
      setLockedBackgroundUpdates(0);
      broadcastBiometricLockedState(false);
    }
  }, []);

  const handleLockAppNow = useCallback(() => {
    if (!biometricConfig.enabled || !biometricConfig.credentialId) return;
    setCommandPaletteOpen(false);
    setQuickApprovalOpen(false);
    setHostPopoverOpen(false);
    setIsAppLocked(true);
    broadcastBiometricLockedState(true);
  }, [biometricConfig.credentialId, biometricConfig.enabled]);

  const handleResetLocalVault = useCallback(async () => {
    handlingLocalVaultResetRef.current = true;
    try {
      workspaceResetEpochRef.current += 1;
      resetLocalDaemonUiState();
      clearLocalDeviceCacheForReset();
      clearWorkspaceLocalState();
      try {
        await bridge.resetLocalDeviceCache?.();
      } catch {
        // Best-effort bridge cache wipe
      }
      clearWorkspaceLocalState();
      resetLocalDaemonUiState();
      void probeLocalDaemon();
    } finally {
      handlingLocalVaultResetRef.current = false;
    }
  }, [bridge, clearWorkspaceLocalState, probeLocalDaemon, resetLocalDaemonUiState]);

  const handleRevokeOfflineItem = useCallback(
    async (clientCmdId: string): Promise<InlineOfflineRevokeOutcome> => {
      if (!activeHost) return 'failed';
      const targetHostId = activeHost.hostId;
      const targetHostAlias = activeHost.alias;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      setConnectionActionError(null);
      setRevokingOfflineIds((prev) => {
        const next = new Set(prev);
        next.add(clientCmdId);
        return next;
      });
      let outcome: InlineOfflineRevokeOutcome = 'failed';
      try {
        try {
          await bridge.sendCommand(targetHostId, {
            type: 'revoke_offline_command',
            target_cmd_id: clientCmdId,
          });
          if (workspaceResetEpochRef.current !== resetEpochAtStart) {
            return 'failed';
          }
          outcome = 'removed';
          const savedGoalDraft = queuedGoalDraftByCmdIdRef.current.get(clientCmdId);
          if (savedGoalDraft) {
            queuedGoalDraftByCmdIdRef.current.delete(clientCmdId);
            try {
              const parsed = JSON.parse(savedGoalDraft.contractJson) as {
                objective?: string;
                acceptanceCriteria?: unknown[];
              };
              if (parsed && typeof parsed.objective === 'string' && Array.isArray(parsed.acceptanceCriteria)) {
                writePersistedGoalDraft(
                  savedGoalDraft.hostId,
                  savedGoalDraft.taskId,
                  goalContractDtoToDraft(parsed as Parameters<typeof goalContractDtoToDraft>[0]),
                );
              }
            } catch {
              // Ignore malformed draft snapshot
            }
            if (
              selectedHostIdRef.current === savedGoalDraft.hostId &&
              activeTaskIdRef.current === savedGoalDraft.taskId
            ) {
              setRestoredGoalDraftJson(savedGoalDraft.contractJson);
              setGoalOverlayOpen(true);
            }
          }
        } catch (err) {
          if (workspaceResetEpochRef.current !== resetEpochAtStart) {
            return 'failed';
          }
          if (isStructuredAppError(err) && err.code === 'OFFLINE_CMD_ALREADY_CONSUMED') {
            // Graceful non-error transition per S-05 §3 & §4.2 (event_seq synced by bridge & refreshed below)
            setConsumedNotice('宿主机已上线接收执行');
            outcome = 'already_consumed';
          } else if (isStructuredAppError(err) && err.code === 'DEVICE_REVOKED') {
            setMailboxOpen(false);
            setRevokedNotice({
              hostId: targetHostId,
              hostAlias: targetHostAlias,
              reasonCode: 'DEVICE_REVOKED',
            });
            await refreshHostState();
            outcome = 'failed';
          } else if (selectedHostIdRef.current === targetHostId) {
            setConnectionActionError(
              isStructuredAppError(err)
                ? err
                : {
                    code: 'RELAY_UNREACHABLE',
                    hostId: targetHostAlias,
                    harness: null,
                    summary: '撤回离线指令失败，请检查与中继节点的连接后重试',
                    recovery: { kind: 'reconnect_now', label: '立即重连' },
                  },
            );
            outcome = 'failed';
          }
        }

        if (workspaceResetEpochRef.current !== resetEpochAtStart) {
          return outcome;
        }
        try {
          const snapVerBefore = liveSnapshotVerRef.current[targetHostId] ?? 0;
          const queueVerBefore = liveQueueVerRef.current[targetHostId] ?? 0;
          const [nextSnap, nextQueue] = await Promise.all([
            bridge.getConnectionSnapshot(targetHostId),
            bridge.listOfflineQueue(targetHostId),
          ]);
          if (
            workspaceResetEpochRef.current === resetEpochAtStart &&
            selectedHostIdRef.current === targetHostId
          ) {
            if ((liveSnapshotVerRef.current[targetHostId] ?? 0) === snapVerBefore) {
              setSnapshotsByHost((prev) => ({ ...prev, [targetHostId]: nextSnap }));
            }
            if ((liveQueueVerRef.current[targetHostId] ?? 0) === queueVerBefore) {
              setQueueByHost((prev) => ({ ...prev, [targetHostId]: nextQueue }));
              reconcilePendingOfflineTasks(targetHostId, nextQueue);
            }
          }
        } catch {
          // Do not mask primary outcome or leave button stuck loading if post-revoke refresh fails
        }
        return outcome;
      } finally {
        if (workspaceResetEpochRef.current === resetEpochAtStart) {
          setRevokingOfflineIds((prev) => {
            const next = new Set(prev);
            next.delete(clientCmdId);
            return next;
          });
        }
      }
    },
    [activeHost, bridge, refreshHostState],
  );

  const handleRestoreSkippedDraft = useCallback((draftText: string) => {
    try {
      const parsed = JSON.parse(draftText) as Record<string, unknown>;
      if (parsed && typeof parsed.objective === 'string' && Array.isArray(parsed.acceptanceCriteria)) {
        setRestoredGoalDraftJson(draftText);
        setGoalOverlayOpen(true);
        setSkippedNotice(null);
        return;
      }
    } catch {
      // Plain text composer draft
    }
    draftInjectSeqRef.current += 1;
    setRestoredDraftInjection({ token: draftInjectSeqRef.current, text: draftText });
    setSkippedNotice(null);
  }, []);

  const handleRevokeDevice = useCallback(
    async (client: AuthorizedClientSummary) => {
      if (!activeHost || client.isCurrentDevice) return;
      const targetHostId = activeHost.hostId;
      const targetHostAlias = activeHost.alias;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      setRevokeError(null);
      setFailedRevokeClient(null);
      setRevokingPubkeys((prev) => {
        const next = new Set(prev);
        next.add(client.clientPubkeyHex);
        return next;
      });
      try {
        await bridge.sendCommand(targetHostId, {
          type: 'revoke_authorized_client',
          client_pubkey_hex: client.clientPubkeyHex,
        });
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        const nextHosts = await bridge.listHosts();
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        setHosts(nextHosts);
        if (selectedHostIdRef.current === targetHostId) {
          const nextClients = await bridge.listAuthorizedClients(targetHostId);
          if (
            workspaceResetEpochRef.current === resetEpochAtStart &&
            selectedHostIdRef.current === targetHostId
          ) {
            setClients(nextClients);
          }
        }
      } catch (err) {
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        const mapped: AppError = isStructuredAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              hostId: targetHostAlias,
              harness: null,
              summary: '吊销设备失败，请确认宿主机在线后重试',
              recovery: { kind: 'retry_operation', label: '重试操作' },
            };
        if (mapped.code === 'DEVICE_REVOKED') {
          setDevicesOpen(false);
          setRevokedNotice({
            hostId: targetHostId,
            hostAlias: targetHostAlias,
            reasonCode: 'DEVICE_REVOKED',
          });
          await refreshHostState();
        } else if (selectedHostIdRef.current === targetHostId) {
          setRevokeError(mapped);
          setFailedRevokeClient(client);
        }
      } finally {
        if (workspaceResetEpochRef.current === resetEpochAtStart) {
          setRevokingPubkeys((prev) => {
            const next = new Set(prev);
            next.delete(client.clientPubkeyHex);
            return next;
          });
        }
      }
    },
    [activeHost, bridge, refreshHostState],
  );

  const handleRunHostDoctor = useCallback(async () => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    const resetEpochAtStart = workspaceResetEpochRef.current;
    setDoctorError(null);
    await bridge.sendCommand(hostId, { type: 'run_host_doctor' });
    if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
    const verBeforeFetch = (liveDoctorVerRef.current[hostId] ?? 0) + 1;
    liveDoctorVerRef.current[hostId] = verBeforeFetch;
    const latest = await bridge.getHostDoctor(hostId);
    if (
      workspaceResetEpochRef.current === resetEpochAtStart &&
      (liveDoctorVerRef.current[hostId] ?? 0) === verBeforeFetch
    ) {
      setDoctorByHost((prev) => ({ ...prev, [hostId]: latest }));
    }
  }, [bridge]);

  const handleRunSecurityAudit = useCallback(async () => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    const resetEpochAtStart = workspaceResetEpochRef.current;
    setSecurityError(null);
    const verBeforeFetch = (liveSecurityVerRef.current[hostId] ?? 0) + 1;
    liveSecurityVerRef.current[hostId] = verBeforeFetch;
    const latest = await bridge.getSecurityPosture(hostId);
    if (
      workspaceResetEpochRef.current === resetEpochAtStart &&
      (liveSecurityVerRef.current[hostId] ?? 0) === verBeforeFetch
    ) {
      setSecurityPostureByHost((prev) => ({ ...prev, [hostId]: latest }));
    }
    return latest;
  }, [bridge]);

  const handleTightenDataDirPermissions = useCallback(async () => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    const resetEpochAtStart = workspaceResetEpochRef.current;
    setSecurityError(null);
    await bridge.sendCommand(hostId, { type: 'tighten_data_dir_permissions' });
    if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
    const verBeforeFetch = (liveSecurityVerRef.current[hostId] ?? 0) + 1;
    liveSecurityVerRef.current[hostId] = verBeforeFetch;
    const latest = await bridge.getSecurityPosture(hostId);
    if (
      workspaceResetEpochRef.current === resetEpochAtStart &&
      (liveSecurityVerRef.current[hostId] ?? 0) === verBeforeFetch
    ) {
      setSecurityPostureByHost((prev) => ({ ...prev, [hostId]: latest }));
    }
    return latest;
  }, [bridge]);

  const handlePreviewV1ProjectImport = useCallback(
    async (manifestPath: string) => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) {
        throw {
          code: 'PAIRING_HOST_UNREACHABLE',
          hostId: null,
          harness: null,
          summary: '请先选择已配对宿主机后再执行只读导入',
          recovery: { kind: 'retry_pairing_connect', label: '重试连接' },
        } satisfies AppError;
      }
      return bridge.previewV1ProjectImport(hostId, manifestPath);
    },
    [bridge],
  );

  const handleImportV1Projects = useCallback(
    async (
      manifestPath: string,
      selectedRepoPaths: string[],
    ): Promise<{ importedCount: number; skippedCount: number }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { importedCount: 0, skippedCount: 0 };
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const beforeCount = (projectsByHostRef.current[hostId] ?? []).length;
      const ack = await bridge.sendCommand(hostId, {
        type: 'import_v1_projects',
        manifest_path: manifestPath,
        selected_repo_paths: selectedRepoPaths,
      });
      if (workspaceResetEpochRef.current !== resetEpochAtStart) {
        return { importedCount: 0, skippedCount: 0 };
      }
      const verBeforeFetch = (liveProjectsVerRef.current[hostId] ?? 0) + 1;
      liveProjectsVerRef.current[hostId] = verBeforeFetch;
      const refreshed = await bridge.listProjects(hostId);
      if (
        workspaceResetEpochRef.current === resetEpochAtStart &&
        (liveProjectsVerRef.current[hostId] ?? 0) === verBeforeFetch
      ) {
        setProjectsByHost((prev) => ({ ...prev, [hostId]: refreshed }));
      }
      const authoritative = v1ImportOutcomeByCmdIdRef.current.get(ack.clientCmdId);
      if (authoritative) {
        v1ImportOutcomeByCmdIdRef.current.delete(ack.clientCmdId);
        return authoritative;
      }
      const importedCount = Math.max(0, refreshed.length - beforeCount);
      const skippedCount = Math.max(0, selectedRepoPaths.length - importedCount);
      return { importedCount, skippedCount };
    },
    [bridge],
  );

  const handleRefreshBurnInReport = useCallback(async () => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    const resetEpochAtStart = workspaceResetEpochRef.current;
    setBurnInError(null);
    const verBeforeFetch = (liveBurnInVerRef.current[hostId] ?? 0) + 1;
    liveBurnInVerRef.current[hostId] = verBeforeFetch;
    const latest = await bridge.getBurnInCutoverReport(hostId);
    if (
      workspaceResetEpochRef.current === resetEpochAtStart &&
      (liveBurnInVerRef.current[hostId] ?? 0) === verBeforeFetch
    ) {
      setBurnInReportByHost((prev) => ({ ...prev, [hostId]: latest }));
    }
    return latest;
  }, [bridge]);

  const handleRecordCutoverSignOff = useCallback(
    async (checklistDigestBlake3: string, note: string | null) => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      setBurnInError(null);
      await bridge.sendCommand(hostId, {
        type: 'record_cutover_sign_off',
        checklist_digest_blake3: checklistDigestBlake3,
        note,
      });
      if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
      const verBeforeFetch = (liveBurnInVerRef.current[hostId] ?? 0) + 1;
      liveBurnInVerRef.current[hostId] = verBeforeFetch;
      const latest = await bridge.getBurnInCutoverReport(hostId);
      if (
        workspaceResetEpochRef.current === resetEpochAtStart &&
        (liveBurnInVerRef.current[hostId] ?? 0) === verBeforeFetch
      ) {
        setBurnInReportByHost((prev) => ({ ...prev, [hostId]: latest }));
      }
      return latest;
    },
    [bridge],
  );

  const handleSaveHostSettings = useCallback(
    async (
      patchJson: string,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ queuedOffline: boolean; effectiveSettings?: EffectiveSettings }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { queuedOffline: false };
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const res = await bridge.sendCommand(
        hostId,
        { type: 'update_host_settings', patch_json: patchJson },
        options,
      );
      if (!res.queuedOffline) {
        if (workspaceResetEpochRef.current !== resetEpochAtStart) {
          return { queuedOffline: false };
        }
        const verBeforeFetch = (liveSettingsVerRef.current[hostId] ?? 0) + 1;
        liveSettingsVerRef.current[hostId] = verBeforeFetch;
        const latest = await bridge.getEffectiveSettings(hostId);
        if (
          workspaceResetEpochRef.current === resetEpochAtStart &&
          (liveSettingsVerRef.current[hostId] ?? 0) === verBeforeFetch
        ) {
          setSettingsByHost((prev) => ({ ...prev, [hostId]: latest }));
        }
        return { queuedOffline: false, effectiveSettings: latest };
      }
      return { queuedOffline: true };
    },
    [bridge],
  );

  const handlePreflightProjectPath = useCallback(
    async (rawPath: string): Promise<ProjectPathPreflight> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) {
        throw {
          code: 'INVALID_PROJECT_CONFIG',
          hostId: null,
          harness: null,
          summary: '尚未连接宿主机',
          recovery: { kind: 'reconnect_now', label: '立即重连' },
        };
      }
      return bridge.preflightProjectPath(hostId, rawPath);
    },
    [bridge],
  );

  const handlePickLocalDirectory = useCallback(async (): Promise<string | null> => {
    const hostId = selectedHostIdRef.current;
    if (!hostId || !bridge.pickHostLocalDirectory) return null;
    return bridge.pickHostLocalDirectory(hostId);
  }, [bridge]);

  const handleRegisterProject = useCallback(
    async (
      payload: {
        repoPath: string;
        name: string | null;
        defaultBranch: string | null;
        initIfMissing: boolean;
      },
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ queuedOffline: boolean }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { queuedOffline: false };
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const res = await bridge.sendCommand(
        hostId,
        {
          type: 'register_project',
          repo_path: payload.repoPath,
          name: payload.name,
          default_branch: payload.defaultBranch,
          init_if_missing: payload.initIfMissing,
        },
        options,
      );
      if (!res.queuedOffline && workspaceResetEpochRef.current === resetEpochAtStart) {
        refreshProjectsForHost(hostId);
      }
      return { queuedOffline: res.queuedOffline };
    },
    [bridge, refreshProjectsForHost],
  );

  const handleStartCloneProject = useCallback(
    async (repoUrl: string, targetDirName: string | null) => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      pendingCloneDirByUrlRef.current[repoUrl] = targetDirName;
      await bridge.sendCommand(hostId, {
        type: 'clone_project',
        repo_url: repoUrl,
        target_dir_name: targetDirName,
      });
      if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
      if (isMobileRef.current) {
        setMobileProjectsOpen(true);
      } else if (sidebarCollapsed) {
        setSidebarCollapsed(false);
        try {
          localStorage.setItem(SIDEBAR_COLLAPSED_KEY, 'false');
        } catch {
          // Ignore storage error
        }
      }
    },
    [bridge, sidebarCollapsed],
  );

  const handleCancelCloneProject = useCallback(
    async (cloneJobId: string) => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      setCloneJobsByHost((prev) => ({
        ...prev,
        [hostId]: (prev[hostId] ?? []).map((j) =>
          j.cloneJobId === cloneJobId ? { ...j, cancelling: true } : j,
        ),
      }));
      let stallTimer: number | null = null;
      const stallPromise = new Promise<never>((_, reject) => {
        stallTimer = window.setTimeout(() => {
          reject({
            code: 'PROJECT_CLONE_FAILED',
            hostId,
            harness: null,
            summary: '取消并清理克隆目录等待超时（> 5 s），请检查宿主机连接或手动清理托管克隆目录残留',
            recovery: { kind: 'ack_cleanup_error', label: '关闭提示' },
          } satisfies AppError);
        }, 5_000);
      });
      try {
        await Promise.race([
          bridge.sendCommand(hostId, {
            type: 'cancel_clone_project',
            clone_job_id: cloneJobId,
          }),
          stallPromise,
        ]);
      } catch (err) {
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        const mapped: AppError = isStructuredAppError(err)
          ? err
          : {
              code: 'PROJECT_CLONE_FAILED',
              hostId,
              harness: null,
              summary: '取消并清理克隆目录失败，请手动核对宿主机托管克隆目录残留文件',
              recovery: { kind: 'ack_cleanup_error', label: '关闭提示' },
            };
        setCloneJobsByHost((prev) => ({
          ...prev,
          [hostId]: (prev[hostId] ?? []).map((j) =>
            j.cloneJobId === cloneJobId ? { ...j, cancelling: false, error: mapped } : j,
          ),
        }));
      } finally {
        if (stallTimer !== null) {
          window.clearTimeout(stallTimer);
        }
      }
    },
    [bridge],
  );

  const handleSaveProjectSettings = useCallback(
    async (
      projectId: string,
      patch: ProjectSettingsPatchPayload,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ queuedOffline: boolean; project?: ProjectSummary }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { queuedOffline: false };
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const res = await bridge.sendCommand(
        hostId,
        {
          type: 'update_project_settings',
          project_id: projectId,
          ...(patch.default_branch !== undefined ? { default_branch: patch.default_branch } : {}),
          ...(patch.safe_commands !== undefined ? { safe_commands: patch.safe_commands } : {}),
          ...(patch.deploy_command !== undefined ? { deploy_command: patch.deploy_command } : {}),
          ...(patch.max_concurrent !== undefined ? { max_concurrent: patch.max_concurrent } : {}),
        },
        options,
      );
      if (!res.queuedOffline) {
        if (workspaceResetEpochRef.current !== resetEpochAtStart) {
          return { queuedOffline: false };
        }
        const verBeforeFetch = (liveProjectsVerRef.current[hostId] ?? 0) + 1;
        liveProjectsVerRef.current[hostId] = verBeforeFetch;
        const latestList = await bridge.listProjects(hostId);
        if (
          workspaceResetEpochRef.current === resetEpochAtStart &&
          (liveProjectsVerRef.current[hostId] ?? 0) === verBeforeFetch
        ) {
          setProjectsByHost((prev) => ({ ...prev, [hostId]: latestList }));
        }
        return {
          queuedOffline: false,
          project: latestList.find((p) => p.projectId === projectId),
        };
      }
      return { queuedOffline: true };
    },
    [bridge],
  );

  const handleSelectProject = useCallback((projectId: string) => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    const prevProjectId = activeProjectIdRef.current;
    setActiveProjectIdByHost((prev) => ({ ...prev, [hostId]: projectId }));
    const projectTasks = (tasksByHostRef.current[hostId] ?? []).filter(
      (t) => t.projectId === projectId,
    );
    setActiveTaskIdByHost((prev) => {
      const cur = prev[hostId];
      if (
        projectId === prevProjectId &&
        projectTasks.length > 0 &&
        cur !== PROJECT_QUICKSTART_SENTINEL
      ) {
        return { ...prev, [hostId]: PROJECT_QUICKSTART_SENTINEL };
      }
      if (cur && cur !== PROJECT_QUICKSTART_SENTINEL && projectTasks.some((t) => t.taskId === cur)) {
        return prev;
      }
      return { ...prev, [hostId]: projectTasks[0]?.taskId ?? null };
    });
    setCancelTaskError(null);
    if (isMobileRef.current) {
      setMobileRootTab('sessions');
      setMobileTaskDetailOpen(true);
      setMobileProjectsOpen(false);
    }
  }, []);

  const handleOpenProjectQuickStart = useCallback(() => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    setActiveTaskIdByHost((prev) => ({ ...prev, [hostId]: PROJECT_QUICKSTART_SENTINEL }));
    setCancelTaskError(null);
    if (isMobileRef.current) {
      setMobileRootTab('sessions');
      setMobileTaskDetailOpen(true);
    }
  }, []);

  const handleSelectTask = useCallback((projectId: string, taskId: string) => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    setActiveProjectIdByHost((prev) => ({ ...prev, [hostId]: projectId }));
    setActiveTaskIdByHost((prev) => ({ ...prev, [hostId]: taskId }));
    setCancelTaskError(null);
    setMobileRootTab('sessions');
    setMobileTaskDetailOpen(true);
    if (isMobileRef.current) {
      setMobileProjectsOpen(false);
    }
  }, []);

  const handleOpenCreateTask = useCallback(
    (projectId: string, draftToCarry?: string | null) => {
      setMobileProjectsOpen(false);
      setCarriedDraftText(draftToCarry && draftToCarry.trim().length > 0 ? draftToCarry : null);
      setCreateTaskProjectId(projectId);
      const hostId = selectedHostIdRef.current;
      if (hostId) {
        refreshEffectiveSettingsForProject(hostId, projectId);
        void refreshTeamTemplatesForHost(hostId);
      }
    },
    [refreshEffectiveSettingsForProject, refreshTeamTemplatesForHost],
  );

  const handleCreateTask = useCallback(
    async (
      payload: CreateTaskSubmitPayload,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ queuedOffline: boolean }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { queuedOffline: false };
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const draftToCarry = carriedDraftText;
      if (draftToCarry && draftToCarry.trim().length > 0) {
        pendingCopiedDraftRef.current = { projectId: payload.projectId, text: draftToCarry };
      } else {
        pendingCopiedDraftRef.current = null;
      }
      const trimmedInitialPrompt = payload.initialPrompt?.trim() ?? '';
      if (trimmedInitialPrompt.length > 0) {
        pendingInitialPromptRef.current = {
          hostId,
          projectId: payload.projectId,
          prompt: trimmedInitialPrompt,
        };
      } else {
        pendingInitialPromptRef.current = null;
      }
      try {
        const res = await bridge.sendCommand(
          hostId,
          {
            type: 'create_task',
            project_id: payload.projectId,
            title: payload.title,
            work_mode: payload.workMode,
            base_branch: payload.baseBranch,
            triple: payload.triple,
            channel_id: payload.channelId ?? null,
            permission_level: payload.permissionLevel,
            team_template_id: payload.teamTemplateId ?? null,
          },
          options,
        );
        if (workspaceResetEpochRef.current !== resetEpochAtStart) {
          pendingCopiedDraftRef.current = null;
          pendingInitialPromptRef.current = null;
          return { queuedOffline: false };
        }
        if (res.queuedOffline) {
          pendingCopiedDraftRef.current = null;
          pendingInitialPromptRef.current = null;
          setCarriedDraftText(null);
          updatePendingOfflineTasks((prev) => ({
            ...prev,
            [hostId]: [
              {
                clientCmdId: res.clientCmdId,
                projectId: payload.projectId,
                title: payload.title,
                workMode: payload.workMode,
                baseBranch: payload.baseBranch,
              },
              ...(prev[hostId] ?? []),
            ],
          }));
        } else {
          setDesktopMainView('stream');
          setMobileRootTab('sessions');
          setMobileTaskDetailOpen(true);
          // Fallback convergence when a bridge acks `create_task` without pushing a live `TaskCreated` event first
          if (trimmedInitialPrompt.length > 0 && pendingInitialPromptRef.current) {
            const knownTaskIds = new Set((tasksByHostRef.current[hostId] ?? []).map((t) => t.taskId));
            void bridge
              .listTasks(hostId)
              .then((latestTasks) => {
                if (
                  workspaceResetEpochRef.current !== resetEpochAtStart ||
                  !pendingInitialPromptRef.current
                ) {
                  return;
                }
                const newlyCreated = latestTasks.find(
                  (t) =>
                    t.projectId === payload.projectId &&
                    !knownTaskIds.has(t.taskId) &&
                    t.title === payload.title,
                );
                if (!newlyCreated) return;
                const pending = pendingInitialPromptRef.current;
                if (pending.hostId !== hostId || pending.projectId !== newlyCreated.projectId) {
                  return;
                }
                pendingInitialPromptRef.current = null;
                setTasksByHost((prev) => ({ ...prev, [hostId]: latestTasks }));
                setActiveProjectIdByHost((prev) => ({ ...prev, [hostId]: newlyCreated.projectId }));
                setActiveTaskIdByHost((prev) => ({ ...prev, [hostId]: newlyCreated.taskId }));
                autoSubmitSeqRef.current += 1;
                setAutoSubmitTurnInjection({
                  token: autoSubmitSeqRef.current,
                  prompt: pending.prompt,
                  targetTaskId: newlyCreated.taskId,
                });
              })
              .catch(() => {
                // Live `TaskCreated` event path handles convergence cleanly
              });
          }
        }
        return { queuedOffline: res.queuedOffline };
      } catch (err) {
        pendingCopiedDraftRef.current = null;
        pendingInitialPromptRef.current = null;
        throw err;
      }
    },
    [bridge, carriedDraftText, updatePendingOfflineTasks],
  );

  const handleCancelTask = useCallback(
    async (taskId: string) => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const hostAlias = activeHost?.alias ?? hostId;
      setCancellingTaskId(taskId);
      setCancelTaskError((prev) =>
        prev && prev.hostId === hostId && prev.taskId === taskId ? null : prev,
      );
      try {
        await bridge.sendCommand(hostId, {
          type: 'cancel_task',
          task_id: taskId,
        });
      } catch (err) {
        if (
          workspaceResetEpochRef.current !== resetEpochAtStart ||
          selectedHostIdRef.current !== hostId
        ) {
          return;
        }
        const mapped: AppError = isStructuredAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              hostId: hostAlias,
              harness: null,
              summary: '取消任务失败，请确认宿主机连接正常后重试',
              recovery: { kind: 'retry_operation', label: '重试取消' },
            };
        setCancelTaskError({ hostId, taskId, error: mapped });
      } finally {
        if (workspaceResetEpochRef.current === resetEpochAtStart) {
          setCancellingTaskId((prev) => (prev === taskId ? null : prev));
        }
      }
    },
    [bridge, activeHost?.alias],
  );

  const handleCopyDraftToNewTask = useCallback(
    (draftText: string) => {
      const targetProjectId = activeProjectIdRef.current;
      if (!targetProjectId) return;
      handleOpenCreateTask(targetProjectId, draftText);
    },
    [handleOpenCreateTask],
  );

  const handleOpenAddProject = useCallback(
    (init?: {
      initialMode?: AddProjectMode;
      initialCloneUrl?: string;
      initialTargetDir?: string;
    }) => {
      setAddProjectInit(init ?? {});
      setMobileProjectsOpen(false);
      setAddProjectOpen(true);
    },
    [],
  );

  const handleOpenProjectSettings = useCallback((projectId: string) => {
    setMobileProjectsOpen(false);
    setSettingsProjectId(projectId);
  }, []);

  const handleDismissFailedClone = useCallback((cloneJobId: string) => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    setCloneJobsByHost((prev) => ({
      ...prev,
      [hostId]: (prev[hostId] ?? []).filter((j) => j.cloneJobId !== cloneJobId),
    }));
  }, []);

  const handleRetryClone = useCallback(
    (job: ActiveCloneJobView) => {
      handleDismissFailedClone(job.cloneJobId);
      handleOpenAddProject({
        initialMode: 'clone',
        initialCloneUrl: job.repoUrl,
        initialTargetDir: job.targetDirName ?? undefined,
      });
    },
    [handleDismissFailedClone, handleOpenAddProject],
  );

  const handleRecoverRevokeError = useCallback(() => {
    const retryTarget = failedRevokeClient;
    setRevokeError(null);
    setRevokingPubkeys(new Set());
    setRevokingOfflineIds(new Set());
    setFailedRevokeClient(null);
    if (retryTarget) {
      void handleRevokeDevice(retryTarget);
    } else if (activeHost) {
      void handleSelectHost(activeHost.hostId);
    }
  }, [failedRevokeClient, handleRevokeDevice, activeHost, handleSelectHost]);

  const latestOfflineItem: OfflineQueueItem | null =
    activeQueue.length > 0 ? (activeQueue[activeQueue.length - 1] ?? null) : null;
  const activeSkippedNotice =
    skippedNotice && activeHost && skippedNotice.hostId === activeHost.hostId
      ? skippedNotice
      : null;

  const handleSidebarOpenCreateTask = useCallback(
    (projectId: string) => handleOpenCreateTask(projectId),
    [handleOpenCreateTask],
  );
  const handleSidebarRevokeOfflineTask = useCallback(
    (clientCmdId: string) => {
      void handleRevokeOfflineItem(clientCmdId);
    },
    [handleRevokeOfflineItem],
  );
  const handleSidebarOpenAddProject = useCallback(
    () => handleOpenAddProject(),
    [handleOpenAddProject],
  );
  const handleSidebarCancelClone = useCallback(
    (cloneJobId: string) => {
      void handleCancelCloneProject(cloneJobId);
    },
    [handleCancelCloneProject],
  );
  const handleSidebarOpenHostDoctor = useCallback(() => {
    setMobileProjectsOpen(false);
    handleOpenDoctorSettings('doctor');
  }, [handleOpenDoctorSettings]);
  const handleOpenQuotaSettings = useCallback(() => {
    setMobileProjectsOpen(false);
    handleOpenDoctorSettings('settings');
  }, [handleOpenDoctorSettings]);
  const handleSidebarRetryLoadProjects = useCallback(() => {
    const targetHost = selectedHostIdRef.current;
    if (targetHost) refreshProjectsForHost(targetHost);
  }, [refreshProjectsForHost]);

  const clearExternalScanTimers = useCallback(() => {
    if (externalScanInlineTimerRef.current !== null) {
      window.clearTimeout(externalScanInlineTimerRef.current);
      externalScanInlineTimerRef.current = null;
    }
    if (externalScanStalledTimerRef.current !== null) {
      window.clearTimeout(externalScanStalledTimerRef.current);
      externalScanStalledTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    externalScanSeqRef.current += 1;
    clearExternalScanTimers();
    setExternalScanPhase('idle');
    setExternalScanError(null);
    setPreviewExternalSession(null);
  }, [activeHost?.hostId, clearExternalScanTimers]);

  useEffect(
    () => () => {
      externalScanSeqRef.current += 1;
      clearExternalScanTimers();
    },
    [clearExternalScanTimers],
  );

  const isActiveHostOffline =
    activeSnapshot?.routeTier === 'offline' || activeSnapshot?.phase === 'offline';
  const isActiveHostOfflineRef = useRef(isActiveHostOffline);
  isActiveHostOfflineRef.current = isActiveHostOffline;

  const handleRefreshExternalSessions = useCallback(() => {
    const hostId = selectedHostIdRef.current;
    if (!hostId || isActiveHostOfflineRef.current) return;
    const seq = ++externalScanSeqRef.current;
    clearExternalScanTimers();
    setExternalScanError(null);
    setExternalScanPhase('silent');

    externalScanInlineTimerRef.current = window.setTimeout(() => {
      externalScanInlineTimerRef.current = null;
      if (externalScanSeqRef.current === seq) setExternalScanPhase('inline');
    }, 150);
    externalScanStalledTimerRef.current = window.setTimeout(() => {
      externalScanStalledTimerRef.current = null;
      if (externalScanSeqRef.current === seq) setExternalScanPhase('stalled');
    }, 5_000);

    void bridge
      .listExternalSessions(hostId)
      .then((sessions) => {
        if (externalScanSeqRef.current !== seq) return;
        clearExternalScanTimers();
        setExternalScanPhase('idle');
        setExternalSessionsByHost((prev) => ({ ...prev, [hostId]: sessions }));
      })
      .catch((err: unknown) => {
        if (externalScanSeqRef.current !== seq) return;
        clearExternalScanTimers();
        setExternalScanPhase('idle');
        setExternalScanError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId,
                harness: null,
                summary: '扫描外部终端会话失败，已保留上次缓存列表，请重试',
                recovery: { kind: 'retry_operation', label: '重试扫描' },
              },
        );
      });
  }, [bridge, clearExternalScanTimers]);

  const handleCancelExternalScan = useCallback(() => {
    externalScanSeqRef.current += 1;
    clearExternalScanTimers();
    setExternalScanPhase('idle');
  }, [clearExternalScanTimers]);

  const handleSelectExternalSession = useCallback((session: ExternalSessionSummary) => {
    setMobileProjectsOpen(false);
    setPreviewExternalSession(session);
  }, []);

  const handleExternalLockStateUpdated = useCallback((updated: ExternalSessionSummary) => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    setExternalSessionsByHost((prev) => {
      const list = prev[hostId] ?? [];
      const exists = list.some(
        (s) => s.externalId === updated.externalId && s.harness === updated.harness,
      );
      return {
        ...prev,
        [hostId]: exists
          ? list.map((s) =>
              s.externalId === updated.externalId && s.harness === updated.harness ? updated : s,
            )
          : [updated, ...list],
      };
    });
    setPreviewExternalSession((prev) =>
      prev && prev.externalId === updated.externalId && prev.harness === updated.harness
        ? updated
        : prev,
    );
  }, []);

  const handleJumpToTakenOverTask = useCallback((taskId: string) => {
    const hostId = selectedHostIdRef.current;
    if (!hostId) return;
    const matched = (tasksByHostRef.current[hostId] ?? []).find((t) => t.taskId === taskId);
    if (!matched) return;
    setActiveProjectIdByHost((prev) => ({ ...prev, [hostId]: matched.projectId }));
    setActiveTaskIdByHost((prev) => ({ ...prev, [hostId]: matched.taskId }));
    setCancelTaskError(null);
    setMobileRootTab('sessions');
    setMobileTaskDetailOpen(true);
  }, []);

  const handleExternalTakeoverSucceeded = useCallback(
    (summary: ExternalSessionSummary) => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      const isNonTerminal = (t: TaskDetail) =>
        t.status !== 'completed' && t.status !== 'cancelled';
      // S-22 §4.2 row 2: auto-navigate idempotently even on concurrent duplicate convergence or re-takeover
      const existingLocal = (tasksByHostRef.current[hostId] ?? []).find(
        (t) =>
          isNonTerminal(t) &&
          ((summary.takenOverTaskId && t.taskId === summary.takenOverTaskId) ||
            (t.externalTakeover?.externalId === summary.externalId &&
              t.externalTakeover?.harness === summary.harness)),
      );
      if (existingLocal) {
        const hasProject = (projectsByHostRef.current[hostId] ?? []).some(
          (p) => p.projectId === existingLocal.projectId,
        );
        if (hasProject) {
          setActiveProjectIdByHost((prev) => ({ ...prev, [hostId]: existingLocal.projectId }));
          setActiveTaskIdByHost((prev) => ({ ...prev, [hostId]: existingLocal.taskId }));
          setCancelTaskError(null);
        }
      }
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const projectsVerBefore = liveProjectsVerRef.current[hostId] ?? 0;
      const tasksVerBefore = liveTasksVerRef.current[hostId] ?? 0;
      void Promise.all([
        bridge.listExternalSessions(hostId).catch(() => null),
        bridge.listProjects(hostId).catch(() => null),
        bridge.listTasks(hostId).catch(() => null),
      ]).then(([sessions, latestProjects, latestTasks]) => {
        if (
          workspaceResetEpochRef.current !== resetEpochAtStart ||
          selectedHostIdRef.current !== hostId
        ) {
          return;
        }
        if (sessions !== null) {
          setExternalSessionsByHost((prev) => ({ ...prev, [hostId]: sessions }));
        }
        const matchedFromServer =
          latestTasks?.find(
            (t) =>
              isNonTerminal(t) &&
              t.externalTakeover?.externalId === summary.externalId &&
              t.externalTakeover?.harness === summary.harness,
          ) ?? null;

        if (latestProjects !== null) {
          if ((liveProjectsVerRef.current[hostId] ?? 0) === projectsVerBefore) {
            setProjectsByHost((prev) => ({ ...prev, [hostId]: latestProjects }));
          } else if (matchedFromServer) {
            const matchedProj = latestProjects.find(
              (p) => p.projectId === matchedFromServer.projectId,
            );
            if (matchedProj) {
              setProjectsByHost((prev) => {
                const cur = prev[hostId] ?? [];
                return cur.some((p) => p.projectId === matchedProj.projectId)
                  ? prev
                  : { ...prev, [hostId]: [...cur, matchedProj] };
              });
            }
          }
        }
        if (latestTasks !== null) {
          if ((liveTasksVerRef.current[hostId] ?? 0) === tasksVerBefore) {
            setTasksByHost((prev) => ({ ...prev, [hostId]: latestTasks }));
          } else if (matchedFromServer) {
            setTasksByHost((prev) => {
              const cur = prev[hostId] ?? [];
              return cur.some((t) => t.taskId === matchedFromServer.taskId)
                ? prev
                : { ...prev, [hostId]: [matchedFromServer, ...cur] };
            });
          }
          if (matchedFromServer) {
            setActiveProjectIdByHost((prev) => ({
              ...prev,
              [hostId]: matchedFromServer.projectId,
            }));
            setActiveTaskIdByHost((prev) => ({ ...prev, [hostId]: matchedFromServer.taskId }));
            setCancelTaskError(null);
            setMobileRootTab('sessions');
            setMobileTaskDetailOpen(true);
          }
        }
      });
    },
    [bridge],
  );
  const handleOpenIdeSettingsForDiff = useCallback(() => {
    handleOpenDoctorSettings('settings');
  }, [handleOpenDoctorSettings]);
  const handleDiffReworkSubmitted = useCallback(() => {
    if (isMobileRef.current) {
      setMobileActivePane('stream');
    } else if (isNarrowDesktopRef.current) {
      setNarrowInspectorDrawerOpen(false);
    }
  }, []);
  const handleOpenOfflineQueueModal = useCallback(() => {
    setMailboxOpen(true);
  }, []);
  const handleOpenHostDoctorModal = useCallback(() => {
    handleOpenDoctorSettings('doctor');
  }, [handleOpenDoctorSettings]);

  const activeCronJobs = useMemo(
    () => (activeHost ? (cronJobsByHost[activeHost.hostId] ?? EMPTY_CRON_JOBS) : EMPTY_CRON_JOBS),
    [activeHost, cronJobsByHost],
  );

  const handleOpenCronAutomation = useCallback(() => {
    if (isMobileRef.current) {
      setMobileProjectsOpen(false);
    }
    setCronOverlayOpen(true);
  }, []);

  const handleRefreshCronJobs = useCallback(
    async (projectId?: string) => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const verBefore = liveCronJobsVerRef.current[hostId] ?? 0;
      setCronJobsLoading(true);
      try {
        const list = await bridge.listCronJobs(hostId, projectId);
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        if ((liveCronJobsVerRef.current[hostId] ?? 0) === verBefore) {
          setCronJobsByHost((prev) => {
            if (!projectId) {
              return {
                ...prev,
                [hostId]: sortCronJobsForDisplay(list),
              };
            }
            const remainingOtherProjects = (prev[hostId] ?? []).filter(
              (item) => item.projectId !== projectId,
            );
            return {
              ...prev,
              [hostId]: sortCronJobsForDisplay([...remainingOtherProjects, ...list]),
            };
          });
        }
      } finally {
        if (workspaceResetEpochRef.current === resetEpochAtStart) {
          setCronJobsLoading(false);
        }
      }
    },
    [bridge],
  );

  const handleJumpToCronTask = useCallback(
    (projectId: string, taskId: string): boolean => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return false;
      const hostTasks = tasksByHostRef.current[hostId] ?? [];
      if (!hostTasks.some((t) => t.taskId === taskId)) {
        return false;
      }
      setCronOverlayOpen(false);
      handleSelectTask(projectId, taskId);
      if (isMobileRef.current) {
        setMobileActivePane('stream');
      }
      return true;
    },
    [handleSelectTask],
  );

  const handleRefreshUnifiedInbox = useCallback(async () => {
    const seq = ++inboxRefreshSeqRef.current;
    const isCurrent = () => !unmountedRef.current && inboxRefreshSeqRef.current === seq;
    setInboxLoading(true);
    setInboxLoadError(null);
    try {
      const freshHosts = await bridge.listHosts();
      if (!isCurrent()) return;
      setHosts(freshHosts);
      const [, directItems] = await Promise.all([
        Promise.all(
          freshHosts.map((h) =>
            hydrateBackgroundHostSummary(h.hostId, { strict: true, shouldCommit: isCurrent }),
          ),
        ),
        bridge.listUnifiedInbox(),
      ]);
      if (!isCurrent()) return;
      setBridgeInboxItems(directItems);
    } catch (err) {
      if (!isCurrent()) return;
      setInboxLoadError(
        isStructuredAppError(err)
          ? err
          : {
              code: 'INTERNAL_ERROR',
              hostId: null,
              harness: null,
              summary: '同步跨宿主机待办收件箱失败，请重试',
              recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
            },
      );
    } finally {
      if (isCurrent()) {
        setInboxLoading(false);
      }
    }
  }, [bridge, hydrateBackgroundHostSummary]);

  const handleSetTaskMute = useCallback(
    async (
      hostId: string,
      taskId: string,
      mutedUntilMs: number | null,
      options?: { preferOfflineMailbox?: boolean },
    ) => {
      return bridge.sendCommand(
        hostId,
        {
          type: 'set_task_mute',
          task_id: taskId,
          muted_until_ms: mutedUntilMs,
        },
        options,
      );
    },
    [bridge],
  );

  const handleDecideInboxItem = useCallback(
    async (
      item: UnifiedInboxItem,
      action: 'approve' | 'reject',
      options?: { preferOfflineMailbox?: boolean },
    ) => {
      const cmd = buildInlineDecisionCommand(item, action);
      if (!cmd) {
        throw {
          code: 'INTERNAL_ERROR',
          hostId: item.hostAlias,
          harness: null,
          summary: '该待办条目缺少实体标识，请同步最新状态后重试',
          recovery: { kind: 'sync_latest_events', label: '同步最新状态' },
        } satisfies AppError;
      }
      return bridge.sendCommand(item.hostId, cmd, options);
    },
    [bridge],
  );

  const handleRevokeOfflineItemForHost = useCallback(
    async (hostId: string, clientCmdId: string) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      await bridge.sendCommand(hostId, {
        type: 'revoke_offline_command',
        target_cmd_id: clientCmdId,
      });
      if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
      const nextQueue = await bridge.listOfflineQueue(hostId).catch(() => null);
      if (nextQueue && workspaceResetEpochRef.current === resetEpochAtStart) {
        liveQueueVerRef.current[hostId] = (liveQueueVerRef.current[hostId] ?? 0) + 1;
        setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
        reconcilePendingOfflineTasks(hostId, nextQueue);
      }
    },
    [bridge, reconcilePendingOfflineTasks],
  );

  const handleJumpToInboxTask = useCallback(
    (hostId: string, projectId: string, taskId: string): boolean => {
      if (!hostId || !projectId || !taskId) return false;
      if (!hostsRef.current.some((h) => h.hostId === hostId)) return false;
      if (Object.prototype.hasOwnProperty.call(tasksByHostRef.current, hostId)) {
        const hostTasks = tasksByHostRef.current[hostId] ?? [];
        if (!hostTasks.some((t) => t.taskId === taskId)) {
          return false;
        }
      }
      setInboxOverlayOpen(false);
      setDesktopMainView('stream');
      setMobileProjectsOpen(false);
      setMobileRootTab('sessions');
      setMobileTaskDetailOpen(true);
      setMobileActivePane('stream');
      if (selectedHostIdRef.current !== hostId) {
        void handleSelectHost(hostId);
      }
      setActiveProjectIdByHost((prev) => ({ ...prev, [hostId]: projectId }));
      setActiveTaskIdByHost((prev) => ({ ...prev, [hostId]: taskId }));
      return true;
    },
    [handleSelectHost],
  );

  const handleOpenDndSettingsForHost = useCallback(
    (hostId: string) => {
      setInboxOverlayOpen(false);
      if (selectedHostIdRef.current !== hostId) {
        void handleSelectHost(hostId);
      }
      setSettingsInitialTab('settings');
      setSettingsFocusSection('dnd');
      setSettingsFocusSeq((prev) => prev + 1);
      setSettingsOpen(true);
      refreshDoctorForHost(hostId);
      refreshSettingsForHost(hostId);
      void refreshTeamTemplatesForHost(hostId);
    },
    [
      handleSelectHost,
      refreshDoctorForHost,
      refreshSettingsForHost,
      refreshTeamTemplatesForHost,
    ],
  );

  const handleOpenUnifiedInbox = useCallback(() => {
    if (isMobileRef.current) {
      setMobileProjectsOpen(false);
      setMobileTaskDetailOpen(false);
      setMobileRootTab('inbox');
    } else {
      setInboxOverlayOpen(true);
    }
    void handleRefreshUnifiedInbox();
  }, [handleRefreshUnifiedInbox]);

  const handleArchiveTask = useCallback(
    async (
      hostId: string,
      taskId: string,
      archive: boolean,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const res = await bridge.sendCommand(
        hostId,
        {
          type: 'archive_task',
          task_id: taskId,
          archive,
        },
        options,
      );
      if (res.queuedOffline && workspaceResetEpochRef.current === resetEpochAtStart) {
        const nextQueue = await bridge.listOfflineQueue(hostId).catch(() => null);
        if (nextQueue && workspaceResetEpochRef.current === resetEpochAtStart) {
          liveQueueVerRef.current[hostId] = (liveQueueVerRef.current[hostId] ?? 0) + 1;
          setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
          reconcilePendingOfflineTasks(hostId, nextQueue);
        }
      }
      return res;
    },
    [bridge, reconcilePendingOfflineTasks],
  );

  const handleSidebarArchiveTask = useCallback(
    async (
      taskId: string,
      archive: boolean,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ clientCmdId: string; queuedOffline: boolean }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) {
        throw {
          code: 'PAIRING_HOST_UNREACHABLE',
          summary: '当前未选定宿主机，无法更新任务归档状态',
          hostId: null,
          harness: null,
          recovery: { kind: 'retry_operation', label: '关闭提示' },
        } satisfies AppError;
      }
      return handleArchiveTask(hostId, taskId, archive, options);
    },
    [handleArchiveTask],
  );

  const handleSidebarRevokeOfflineArchive = useCallback(
    async (clientCmdId: string): Promise<void> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return;
      await handleRevokeOfflineItemForHost(hostId, clientCmdId);
    },
    [handleRevokeOfflineItemForHost],
  );

  const handleJumpFromKanban = useCallback(
    (hostId: string, projectId: string, taskId: string): boolean => {
      return handleJumpToInboxTask(hostId, projectId, taskId);
    },
    [handleJumpToInboxTask],
  );

  const refreshAllHostQuotasInBackground = useCallback(() => {
    const resetEpochAtStart = workspaceResetEpochRef.current;
    for (const h of hostsRef.current) {
      const hid = h.hostId;
      const verBefore = liveQuotasVerRef.current[hid] ?? 0;
      void bridge
        .listQuotas(hid)
        .then((list) => {
          if (unmountedRef.current || workspaceResetEpochRef.current !== resetEpochAtStart) return;
          if ((liveQuotasVerRef.current[hid] ?? 0) === verBefore) {
            setQuotasByHost((prev) => ({ ...prev, [hid]: list }));
          }
        })
        .catch(() => {
          // Preserve cached quotas when a host is offline or transient error occurs
        });
    }
  }, [bridge]);

  const handleOpenGlobalQuotaDashboard = useCallback(() => {
    refreshAllHostQuotasInBackground();
    if (isMobileRef.current) {
      setMobileProjectsOpen(false);
      setMobileTaskDetailOpen(false);
      setMobileRootTab('quota');
    } else {
      setGlobalQuotaOpen(true);
    }
  }, [refreshAllHostQuotasInBackground]);

  const handleOpenHostSettingsForHost = useCallback(
    (hostId: string) => {
      setGlobalQuotaOpen(false);
      if (selectedHostIdRef.current !== hostId) {
        void handleSelectHost(hostId);
      }
      setSettingsInitialTab('settings');
      setSettingsFocusSection(null);
      setSettingsOpen(true);
      refreshDoctorForHost(hostId);
      refreshSettingsForHost(hostId);
      void refreshTeamTemplatesForHost(hostId);
    },
    [
      handleSelectHost,
      refreshDoctorForHost,
      refreshSettingsForHost,
      refreshTeamTemplatesForHost,
    ],
  );

  const handleClearGcSummary = useCallback((hostId: string) => {
    setLastGcSummaryByHost((prev) => {
      if (!prev[hostId]) return prev;
      return { ...prev, [hostId]: null };
    });
  }, []);

  const handleOpenWorktreeGc = useCallback((hostId?: string) => {
    const resolvedHostId =
      hostId ?? selectedHostIdRef.current ?? hostsRef.current[0]?.hostId ?? null;
    setLastGcSummaryByHost({});
    setWorktreeGcHostId(resolvedHostId);
    setWorktreeGcOpen(true);
  }, []);

  const handlePreviewWorktreeGc = useCallback(
    (hostId: string) => bridge.previewWorktreeGc(hostId),
    [bridge],
  );

  const handleExecuteWorktreeGc = useCallback(
    (hostId: string, taskIds: string[], forceDirty: boolean) =>
      bridge.sendCommand(hostId, {
        type: 'execute_worktree_gc',
        task_ids: taskIds,
        force_dirty: forceDirty,
      }),
    [bridge],
  );

  const trayBadgeState = useMemo(
    () => synthesizeNativeTrayBadgeState(hosts, snapshotsByHost, unifiedInboxItems),
    [hosts, snapshotsByHost, unifiedInboxItems],
  );

  const quickApprovalQueue = useMemo(
    () => filterQuickApprovalQueue(unifiedInboxItems),
    [unifiedInboxItems],
  );

  const lastSyncedTrayBadgeRef = useRef<ReturnType<typeof synthesizeNativeTrayBadgeState> | null>(
    null,
  );

  useEffect(() => {
    if (isMobile) return;
    if (trayBadgeEquals(lastSyncedTrayBadgeRef.current, trayBadgeState)) return;
    lastSyncedTrayBadgeRef.current = trayBadgeState;
    void bridge.syncNativeTrayBadge?.(trayBadgeState);
  }, [bridge, isMobile, trayBadgeState]);

  useEffect(() => {
    if (isMobile) return;
    const channel = createSafeBroadcastChannel(NATIVE_SHELL_BROADCAST_CHANNEL);
    if (!channel) return;
    channel.onmessage = (event: MessageEvent<unknown>) => {
      const msg = event.data as Partial<NativeShellBroadcastMessage> | null;
      if (!msg || msg.senderId === NATIVE_SHELL_WINDOW_ID) return;
      if (msg.type === 'approval_mutated') {
        void handleRefreshUnifiedInbox();
      }
    };
    return () => {
      channel.close();
    };
  }, [handleRefreshUnifiedInbox, isMobile]);

  useEffect(() => {
    if (quickApprovalOpen) {
      void handleRefreshUnifiedInbox();
    }
  }, [quickApprovalOpen, handleRefreshUnifiedInbox]);

  const handleSearchGlobal = useCallback(
    (query: string, hostId?: string) => bridge.searchGlobal(query, hostId),
    [bridge],
  );

  const handleQuickApprovalSubmit = useCallback(
    async (
      hostId: string,
      approvalId: string,
      decision: 'allow_once' | 'deny',
      options?: { preferOfflineMailbox?: boolean },
    ) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const res = await bridge.sendCommand(
        hostId,
        {
          type: 'resolve_approval',
          approval_id: approvalId,
          decision: decision === 'allow_once' ? 'allow_once' : 'reject',
          updated_input_json: null,
          trust_prefix: null,
        },
        options,
      );
      if (workspaceResetEpochRef.current !== resetEpochAtStart) return res;
      if (res.queuedOffline) {
        const nextQueue = await bridge.listOfflineQueue(hostId).catch(() => null);
        if (nextQueue && workspaceResetEpochRef.current === resetEpochAtStart) {
          liveQueueVerRef.current[hostId] = (liveQueueVerRef.current[hostId] ?? 0) + 1;
          setQueueByHost((prev) => ({ ...prev, [hostId]: nextQueue }));
          reconcilePendingOfflineTasks(hostId, nextQueue);
        }
      }
      if (workspaceResetEpochRef.current !== resetEpochAtStart) return res;
      postNativeShellBroadcast({
        type: 'approval_mutated',
        senderId: NATIVE_SHELL_WINDOW_ID,
        hostId,
        approvalId,
      });
      void handleRefreshUnifiedInbox();
      return res;
    },
    [bridge, handleRefreshUnifiedInbox, reconcilePendingOfflineTasks],
  );

  const handleExecutePaletteCommand = useCallback(
    (action: PaletteQuickCommand['action']) => {
      switch (action.kind) {
        case 'switch_host':
          void handleSelectHost(action.hostId);
          break;
        case 'open_inbox':
          handleOpenUnifiedInbox();
          break;
        case 'set_main_view':
          if (isMobileRef.current) {
            setMobileTaskDetailOpen(false);
            setMobileRootTab(action.view === 'kanban' ? 'kanban' : 'sessions');
          } else {
            setDesktopMainView(action.view);
          }
          break;
        case 'open_quota_dashboard':
          handleOpenGlobalQuotaDashboard();
          break;
        case 'open_cron':
          handleOpenCronAutomation();
          break;
        case 'open_worktree_gc':
          handleOpenWorktreeGc();
          break;
        case 'open_optimizer':
          setOptimizerFocusTarget({ projectId: activeProjectIdRef.current ?? null, runId: null });
          setOptimizerOverlayOpen(true);
          break;
        case 'open_settings':
          handleOpenDoctorSettings('doctor');
          break;
        case 'open_quick_approval':
          if (!isMobileRef.current) {
            setCommandPaletteOpen(false);
            setQuickApprovalOpen(true);
            void handleRefreshUnifiedInbox();
          }
          break;
        case 'toggle_theme':
          toggleTheme();
          break;
      }
    },
    [
      handleOpenCronAutomation,
      handleOpenDoctorSettings,
      handleOpenGlobalQuotaDashboard,
      handleOpenUnifiedInbox,
      handleOpenWorktreeGc,
      handleRefreshUnifiedInbox,
      handleSelectHost,
      toggleTheme,
    ],
  );

  const handleJumpToSearchHit = useCallback(
    (hit: SearchHit): boolean => {
      if (!hit.hostId || !hostsRef.current.some((h) => h.hostId === hit.hostId)) {
        return false;
      }
      const hostTasks = tasksByHostRef.current[hit.hostId] ?? [];
      if (hit.taskId) {
        const matchedTask = hostTasks.find((t) => t.taskId === hit.taskId);
        const resolvedProjectId = hit.projectId ?? matchedTask?.projectId ?? null;
        if (!resolvedProjectId) return false;
        const ok = handleJumpToInboxTask(hit.hostId, resolvedProjectId, hit.taskId);
        if (!ok) return false;
        if (hit.eventSeq > 0) {
          eventAnchorSeqRef.current += 1;
          setPendingEventAnchor({
            hostId: hit.hostId,
            taskId: hit.taskId,
            eventSeq: hit.eventSeq,
            nonce: eventAnchorSeqRef.current,
          });
        }
        return true;
      }
      if (hit.projectId) {
        if (
          Object.prototype.hasOwnProperty.call(projectsByHostRef.current, hit.hostId) &&
          !projectsByHostRef.current[hit.hostId]!.some((p) => p.projectId === hit.projectId)
        ) {
          return false;
        }
        setDesktopMainView('stream');
        setMobileProjectsOpen(false);
        setMobileTaskDetailOpen(false);
        setMobileRootTab('sessions');
        if (selectedHostIdRef.current !== hit.hostId) {
          void handleSelectHost(hit.hostId);
        }
        setActiveProjectIdByHost((prev) => ({ ...prev, [hit.hostId]: hit.projectId! }));
        return true;
      }
      return false;
    },
    [handleJumpToInboxTask, handleSelectHost],
  );

  const handleConsumeFocusEventAnchor = useCallback(() => {
    setPendingEventAnchor(null);
  }, []);

  const totalActiveKanbanTasksCount = useMemo(() => {
    let count = 0;
    for (const hostTasks of Object.values(tasksByHost)) {
      if (!hostTasks) continue;
      for (const t of hostTasks) {
        if (!t.archivedAtMs) count += 1;
      }
    }
    return count;
  }, [tasksByHost]);

  const showSidebarAnchoredFooter = Boolean(
    !isMobile && activeHost && desktopMainView === 'stream' && !sidebarCollapsed,
  );

  const activeTaskIdForSidebar = activeTask?.taskId ?? null;
  const selectedExternalIdForSidebar = previewExternalSession?.externalId ?? null;
  const projectSidebarNode = useMemo(
    () =>
      activeHost ? (
        <ProjectSidebar
          hostId={activeHost.hostId}
          hostAlias={activeHost.alias}
          projects={activeProjects}
          projectsLoading={projectsLoading}
          projectsError={projectsError}
          activeProjectId={activeProjectId}
          tasks={activeTasks}
          pendingOfflineTasks={activePendingOfflineTasks}
          activeTaskId={activeTaskIdForSidebar}
          revokingOfflineIds={revokingOfflineIds}
          cloneJobs={activeCloneJobs}
          onSelectProject={handleSelectProject}
          onSelectTask={handleSelectTask}
          onOpenCreateTask={handleSidebarOpenCreateTask}
          onRevokeOfflineTask={handleSidebarRevokeOfflineTask}
          onOpenAddProject={handleSidebarOpenAddProject}
          onOpenProjectSettings={handleOpenProjectSettings}
          onCancelClone={handleSidebarCancelClone}
          onRetryClone={handleRetryClone}
          onDismissFailedClone={handleDismissFailedClone}
          onOpenHostDoctor={handleSidebarOpenHostDoctor}
          onRetryLoadProjects={handleSidebarRetryLoadProjects}
          quotas={activeQuotas}
          effectiveSettings={activeSettings}
          isOffline={isActiveHostOffline}
          onOpenQuotaSettings={handleOpenQuotaSettings}
          onOpenGlobalQuotaDashboard={handleOpenGlobalQuotaDashboard}
          onArchiveTask={handleSidebarArchiveTask}
          onRevokeOfflineArchive={handleSidebarRevokeOfflineArchive}
          onOpenOfflineQueue={handleOpenOfflineQueueModal}
          externalSessions={activeExternalSessions}
          externalScanPhase={externalScanPhase}
          externalScanError={externalScanError}
          selectedExternalId={selectedExternalIdForSidebar}
          onRefreshExternalSessions={handleRefreshExternalSessions}
          onCancelExternalScan={handleCancelExternalScan}
          onSelectExternalSession={handleSelectExternalSession}
          onReconnectHost={handleReconnectNow}
          cronJobs={activeCronJobs}
          onOpenCronAutomation={handleOpenCronAutomation}
          desktopVibrancy={!isMobile}
          unmutedInboxCount={!isMobile ? totalUnmutedInboxCount : undefined}
          totalKanbanTasksCount={!isMobile ? totalActiveKanbanTasksCount : undefined}
          desktopMainView={!isMobile ? desktopMainView : undefined}
          onOpenUnifiedInbox={!isMobile ? handleOpenUnifiedInbox : undefined}
          onSelectMainView={!isMobile ? setDesktopMainView : undefined}
          showContactFooter={showSidebarAnchoredFooter}
        />
      ) : null,
    [
      activeHost,
      activeProjects,
      projectsLoading,
      projectsError,
      activeProjectId,
      activeTasks,
      activePendingOfflineTasks,
      activeTaskIdForSidebar,
      revokingOfflineIds,
      activeCloneJobs,
      handleSelectProject,
      handleSelectTask,
      handleSidebarOpenCreateTask,
      handleSidebarRevokeOfflineTask,
      handleSidebarOpenAddProject,
      handleOpenProjectSettings,
      handleSidebarCancelClone,
      handleRetryClone,
      handleDismissFailedClone,
      handleSidebarOpenHostDoctor,
      handleSidebarRetryLoadProjects,
      activeQuotas,
      activeSettings,
      isActiveHostOffline,
      handleOpenQuotaSettings,
      handleOpenGlobalQuotaDashboard,
      handleSidebarArchiveTask,
      handleSidebarRevokeOfflineArchive,
      handleOpenOfflineQueueModal,
      activeExternalSessions,
      externalScanPhase,
      externalScanError,
      selectedExternalIdForSidebar,
      handleRefreshExternalSessions,
      handleCancelExternalScan,
      handleSelectExternalSession,
      handleReconnectNow,
      activeCronJobs,
      handleOpenCronAutomation,
      isMobile,
      totalUnmutedInboxCount,
      totalActiveKanbanTasksCount,
      desktopMainView,
      handleOpenUnifiedInbox,
      showSidebarAnchoredFooter,
    ],
  );

  const activeTaskScopeKey =
    activeHost && activeTask ? `${activeHost.hostId}:${activeTask.taskId}` : null;

  useEffect(() => {
    setMgmSwitchError(null);
    if (!activeHost) return;
    let cancelled = false;
    void bridge
      .getSelfEvolutionSnapshot(
        activeHost.hostId,
        activeProject?.projectId,
        activeTask?.taskId,
      )
      .then((snap) => {
        if (!cancelled && snap) {
          setSelfEvolutionByHost((prev) => ({ ...prev, [activeHost.hostId]: snap }));
        }
      })
      .catch(() => {
        // Offline / partial mock bridge hydration is best-effort.
      });
    return () => {
      cancelled = true;
    };
  }, [bridge, activeHost?.hostId, activeProject?.projectId, activeTask?.taskId]);

  const handleSelfEvolutionSnapshotChange = useCallback(
    (hostId: string, snap: SelfEvolutionSnapshotDto) => {
      setSelfEvolutionByHost((prev) => ({ ...prev, [hostId]: snap }));
    },
    [],
  );

  // Hydrate System 2 optimization snapshots for paired host projects so Unified Inbox
  // `review_ready` proposals & topbar badge stay accurate on launch.
  useEffect(() => {
    const pairs: Array<{ hostId: string; projectId: string }> = [];
    for (const h of hosts) {
      const hostProjs = projectsByHost[h.hostId] ?? [];
      for (const p of hostProjs.slice(0, 4)) {
        pairs.push({ hostId: h.hostId, projectId: p.projectId });
      }
    }
    if (pairs.length === 0) return;
    let cancelled = false;
    void Promise.all(
      pairs.map(async ({ hostId, projectId }) => {
        try {
          const snap = await bridge.getOptimizationConsoleSnapshot(hostId, projectId);
          if (!cancelled && snap) {
            setOptimizationByHostProject((prev) => ({
              ...prev,
              [`${hostId}:${projectId}`]: snap,
            }));
          }
        } catch {
          // Best-effort hydration on partial mock bridges
        }
      }),
    );
    return () => {
      cancelled = true;
    };
  }, [bridge, hosts, projectsByHost]);

  const handleOptimizationSnapshotChange = useCallback(
    (hostId: string, projectId: string, snap: OptimizationConsoleSnapshotDto) => {
      setOptimizationByHostProject((prev) => ({
        ...prev,
        [`${hostId}:${projectId}`]: snap,
      }));
    },
    [],
  );

  const handleApproveOptimizationProposal = useCallback(
    async (
      hostId: string,
      projectId: string,
      runId: string,
      options?: { preferOfflineMailbox?: boolean },
    ) => {
      localOptimizerActionRunIdsRef.current.add(runId);
      try {
        const res = await bridge.approveOptimizationMerge(hostId, runId, {
          projectId,
          preferOfflineMailbox: options?.preferOfflineMailbox,
        });
        if (res.queuedOffline) {
          localOptimizerActionRunIdsRef.current.delete(runId);
          void bridge
            .listOfflineQueue(hostId)
            .then((queue) => {
              setQueueByHost((prev) => ({ ...prev, [hostId]: queue }));
            })
            .catch(() => {});
        }
        void bridge
          .getOptimizationConsoleSnapshot(hostId, projectId)
          .then((snap) => {
            if (snap) {
              setOptimizationByHostProject((prev) => ({
                ...prev,
                [`${hostId}:${projectId}`]: snap,
              }));
            }
          })
          .catch(() => {});
        return res;
      } catch (err) {
        localOptimizerActionRunIdsRef.current.delete(runId);
        throw err;
      }
    },
    [bridge],
  );

  const handleDiscardOptimizationProposal = useCallback(
    async (
      hostId: string,
      projectId: string,
      runId: string,
      reason?: string,
      options?: { preferOfflineMailbox?: boolean },
    ) => {
      localOptimizerActionRunIdsRef.current.add(runId);
      try {
        const res = await bridge.discardOptimizationRun(hostId, runId, reason, {
          projectId,
          preferOfflineMailbox: options?.preferOfflineMailbox,
        });
        if (res.queuedOffline) {
          localOptimizerActionRunIdsRef.current.delete(runId);
          void bridge
            .listOfflineQueue(hostId)
            .then((queue) => {
              setQueueByHost((prev) => ({ ...prev, [hostId]: queue }));
            })
            .catch(() => {});
        }
        void bridge
          .getOptimizationConsoleSnapshot(hostId, projectId)
          .then((snap) => {
            if (snap) {
              setOptimizationByHostProject((prev) => ({
                ...prev,
                [`${hostId}:${projectId}`]: snap,
              }));
            }
          })
          .catch(() => {});
        return res;
      } catch (err) {
        localOptimizerActionRunIdsRef.current.delete(runId);
        throw err;
      }
    },
    [bridge],
  );

  const handleLoadOptimizationDiff = useCallback(
    (hostId: string, runId: string) => bridge.getOptimizationDiff(hostId, runId),
    [bridge],
  );

  const handleOpenOptimizerFromInbox = useCallback(
    (hostId: string, projectId: string, runId: string) => {
      setInboxOverlayOpen(false);
      if (selectedHostIdRef.current !== hostId) {
        void handleSelectHost(hostId);
      }
      setOptimizerFocusTarget({ projectId, runId });
      setOptimizerOverlayOpen(true);
    },
    [handleSelectHost],
  );

  const activeSelfEvolution = activeHost
    ? (selfEvolutionByHost[activeHost.hostId] ?? null)
    : null;
  const activeMgmSuggestion = activeSelfEvolution?.mgmSuggestion ?? null;
  const activeMgmDismissKey =
    activeHost && activeTask && activeMgmSuggestion
      ? `${activeHost.hostId}:${activeTask.taskId}:${activeMgmSuggestion.recommendedTriple.harness}:${activeMgmSuggestion.recommendedTriple.modelId}`
      : null;

  const handleApplyMgmSuggestion = useCallback(
    async (target: ExecutorTriple) => {
      if (!activeHost || !activeTask) return;
      setMgmSwitching(true);
      setMgmSwitchError(null);
      try {
        await bridge.sendCommand(activeHost.hostId, {
          type: 'switch_executor',
          task_id: activeTask.taskId,
          target,
          channel_id: null,
          enable_safe_switchback: false,
        });
        if (activeMgmDismissKey) {
          setDismissedMgmKeys((prev) => ({ ...prev, [activeMgmDismissKey]: true }));
        }
      } catch (err) {
        // Switching failure preserves the active Composer draft cleanly AND surfaces a recoverable ErrorBanner (`S-39 §三`).
        const normalized: AppError =
          typeof err === 'object' &&
          err !== null &&
          'code' in err &&
          'summary' in err &&
          'recovery' in err
            ? (err as AppError)
            : {
                code: 'INTERNAL_ERROR',
                hostId: activeHost.hostId,
                harness: target.harness,
                summary:
                  typeof err === 'object' &&
                  err !== null &&
                  'message' in err &&
                  typeof err.message === 'string'
                    ? err.message
                    : '切换推荐执行器失败，当前草稿已无损保留',
                recovery: { kind: 'retry_operation', label: '重试切换' },
              };
        setMgmSwitchError(normalized);
      } finally {
        setMgmSwitching(false);
      }
    },
    [bridge, activeHost, activeTask, activeMgmDismissKey],
  );
  const activeDiffFileCount = activeTaskScopeKey
    ? (diffFilesCountByScope[activeTaskScopeKey] ?? 0)
    : 0;
  const activeDiffDraftCount = activeTaskScopeKey
    ? (diffDraftCountByScope[activeTaskScopeKey] ?? 0)
    : 0;
  const activeDiffRev = activeTaskScopeKey
    ? (workspaceDiffRevByScope[activeTaskScopeKey] ?? 0)
    : 0;
  const activeLiveDiffComments = activeTaskScopeKey
    ? (liveDiffCommentsByScope[activeTaskScopeKey] ?? null)
    : null;
  const activePtyActivated = activeTaskScopeKey
    ? Boolean(ptyActivatedByScope[activeTaskScopeKey])
    : false;
  const activePtyRunning = activeTaskScopeKey
    ? Boolean(ptyRunningByScope[activeTaskScopeKey])
    : false;

  // Prevent blank void when switching to a task whose PTY has not been lazily activated (`CS-03`/`CS-07`).
  const effectiveInspectorTab: 'diff' | 'pty' | 'team' | 'design' =
    inspectorTab === 'pty' && !activePtyActivated ? 'diff' : inspectorTab;
  const effectiveMobileActivePane: 'stream' | 'diff' | 'pty' | 'team' | 'design' =
    mobileActivePane === 'pty' && !activePtyActivated ? 'stream' : mobileActivePane;

  useEffect(() => {
    if (!activeTaskScopeKey) return;
    if (!ptyActivatedByScope[activeTaskScopeKey]) {
      setInspectorTab((prev) => (prev === 'pty' ? 'diff' : prev));
      setMobileActivePane((prev) => (prev === 'pty' ? 'stream' : prev));
    }
  }, [activeTaskScopeKey, ptyActivatedByScope]);

  const handleSelectInspectorTab = useCallback(
    (nextTab: 'diff' | 'pty' | 'team' | 'design') => {
      setInspectorTab(nextTab);
      if (nextTab === 'pty' && activeTaskScopeKey) {
        setPtyActivatedByScope((prev) =>
          prev[activeTaskScopeKey] ? prev : { ...prev, [activeTaskScopeKey]: true },
        );
      }
    },
    [activeTaskScopeKey],
  );

  const handleSelectMobilePane = useCallback(
    (nextPane: 'stream' | 'diff' | 'pty' | 'team' | 'design') => {
      setMobileActivePane(nextPane);
      if (nextPane === 'pty' && activeTaskScopeKey) {
        setPtyActivatedByScope((prev) =>
          prev[activeTaskScopeKey] ? prev : { ...prev, [activeTaskScopeKey]: true },
        );
      }
    },
    [activeTaskScopeKey],
  );

  const refreshTaskAssets = useCallback(
    async (hostId: string, taskId: string) => {
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const scope = `${hostId}:${taskId}`;
      const verBefore = liveTaskAssetsVerRef.current[scope] ?? 0;
      setTaskAssetsLoadingByScope((prev) => ({ ...prev, [scope]: true }));
      setTaskAssetsErrorByScope((prev) => ({ ...prev, [scope]: null }));
      try {
        const list = await bridge.listTaskAssets(hostId, taskId);
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        if ((liveTaskAssetsVerRef.current[scope] ?? 0) === verBefore) {
          setTaskAssetsByScope((prev) => ({ ...prev, [scope]: list }));
        }
      } catch (err: unknown) {
        if (workspaceResetEpochRef.current !== resetEpochAtStart) return;
        setTaskAssetsErrorByScope((prev) => ({
          ...prev,
          [scope]: isStructuredAppError(err)
            ? err
            : {
                code: 'INTERNAL_ERROR',
                hostId,
                harness: null,
                summary: '加载任务视觉设计稿失败，请重试同步',
                recovery: { kind: 'retry_operation', label: '重试加载' },
              },
        }));
      } finally {
        if (workspaceResetEpochRef.current === resetEpochAtStart) {
          setTaskAssetsLoadingByScope((prev) => ({ ...prev, [scope]: false }));
        }
      }
    },
    [bridge],
  );

  useEffect(() => {
    if (!activeHost?.hostId || !activeTask?.taskId) return;
    void refreshTaskAssets(activeHost.hostId, activeTask.taskId);
  }, [activeHost?.hostId, activeTask?.taskId, refreshTaskAssets]);

  const handleUpsertTeamTemplate = useCallback(
    async (
      template: TeamTemplateDto,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ queuedOffline: boolean; templates?: TeamTemplateDto[] }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { queuedOffline: false };
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const ack = await bridge.sendCommand(
        hostId,
        {
          type: 'upsert_team_template',
          template,
        },
        options,
      );
      if (!ack.queuedOffline) {
        if (workspaceResetEpochRef.current !== resetEpochAtStart) {
          return { queuedOffline: false };
        }
        const verBeforeFetch = (liveTeamTemplatesVerRef.current[hostId] ?? 0) + 1;
        liveTeamTemplatesVerRef.current[hostId] = verBeforeFetch;
        const latest = await bridge.listTeamTemplates(hostId).catch(() => null);
        if (latest) {
          if (
            workspaceResetEpochRef.current === resetEpochAtStart &&
            (liveTeamTemplatesVerRef.current[hostId] ?? 0) === verBeforeFetch
          ) {
            setTeamTemplatesByHost((prev) => ({ ...prev, [hostId]: latest }));
            if (selectedHostIdRef.current === hostId) {
              setTeamTemplatesError(null);
            }
          }
          return { queuedOffline: false, templates: latest };
        }
      }
      return { queuedOffline: ack.queuedOffline };
    },
    [bridge],
  );

  const handleDeleteTeamTemplate = useCallback(
    async (
      templateId: string,
      options?: { preferOfflineMailbox?: boolean },
    ): Promise<{ queuedOffline: boolean; templates?: TeamTemplateDto[] }> => {
      const hostId = selectedHostIdRef.current;
      if (!hostId) return { queuedOffline: false };
      const resetEpochAtStart = workspaceResetEpochRef.current;
      const ack = await bridge.sendCommand(
        hostId,
        {
          type: 'delete_team_template',
          template_id: templateId,
        },
        options,
      );
      if (!ack.queuedOffline) {
        if (workspaceResetEpochRef.current !== resetEpochAtStart) {
          return { queuedOffline: false };
        }
        const verBeforeFetch = (liveTeamTemplatesVerRef.current[hostId] ?? 0) + 1;
        liveTeamTemplatesVerRef.current[hostId] = verBeforeFetch;
        const latest = await bridge.listTeamTemplates(hostId).catch(() => null);
        if (latest) {
          if (
            workspaceResetEpochRef.current === resetEpochAtStart &&
            (liveTeamTemplatesVerRef.current[hostId] ?? 0) === verBeforeFetch
          ) {
            setTeamTemplatesByHost((prev) => ({ ...prev, [hostId]: latest }));
            if (selectedHostIdRef.current === hostId) {
              setTeamTemplatesError(null);
            }
          }
          return { queuedOffline: false, templates: latest };
        }
      }
      return { queuedOffline: ack.queuedOffline };
    },
    [bridge],
  );

  const handleActivePtyStateChange = useCallback(
    (running: boolean) => {
      if (!activeTaskScopeKey) return;
      setPtyRunningByScope((prev) =>
        prev[activeTaskScopeKey] === running ? prev : { ...prev, [activeTaskScopeKey]: running },
      );
    },
    [activeTaskScopeKey],
  );

  const handleActiveDiffFilesLoaded = useCallback(
    (loadedFiles: ChangedFileSummary[]) => {
      if (!activeTaskScopeKey) return;
      setDiffFilesCountByScope((prev) =>
        prev[activeTaskScopeKey] === loadedFiles.length
          ? prev
          : { ...prev, [activeTaskScopeKey]: loadedFiles.length },
      );
    },
    [activeTaskScopeKey],
  );

  const handleActiveDiffDraftCountChange = useCallback(
    (draftCount: number) => {
      if (!activeTaskScopeKey) return;
      setDiffDraftCountByScope((prev) =>
        prev[activeTaskScopeKey] === draftCount
          ? prev
          : { ...prev, [activeTaskScopeKey]: draftCount },
      );
    },
    [activeTaskScopeKey],
  );

  const handleOpenDisposeTask = useCallback(() => {
    setDisposalOpen(true);
  }, []);

  const handleCloseDisposeTask = useCallback(() => {
    setDisposalOpen(false);
  }, []);

  const activeHostIdForMemo = activeHost?.hostId ?? null;
  const activeTaskIdForMemo = activeTask?.taskId ?? null;
  activeTaskIdRef.current = activeTaskIdForMemo;
  const activeTaskDefaultTripleRef = useRef<ExecutorTriple | null>(
    activeTask?.defaultTriple ?? null,
  );
  activeTaskDefaultTripleRef.current = activeTask?.defaultTriple ?? null;

  const handleHeaderCancelTask = useCallback(() => {
    const taskId = activeTaskIdRef.current;
    if (!taskId) return;
    void handleCancelTask(taskId);
  }, [handleCancelTask]);

  const handleHeaderRevokeSessionTrust = useCallback(
    async (ruleId: string | null) => {
      const hostId = selectedHostIdRef.current;
      const taskId = activeTaskIdRef.current;
      if (!hostId || !taskId) return;
      await bridge.sendCommand(hostId, {
        type: 'revoke_session_trust',
        task_id: taskId,
        rule_id: ruleId,
      });
    },
    [bridge],
  );

  const handleHeaderSwitchChannel = useCallback(
    async (nextChannelId: string, opts?: { preferOfflineMailbox?: boolean }) => {
      const hostId = selectedHostIdRef.current;
      const taskId = activeTaskIdRef.current;
      const target = activeTaskDefaultTripleRef.current;
      if (!hostId || !taskId || !target) {
        throw new Error('No active task for channel switch');
      }
      return bridge.sendCommand(
        hostId,
        {
          type: 'switch_executor',
          task_id: taskId,
          target,
          channel_id: nextChannelId,
          enable_safe_switchback: false,
        },
        opts,
      );
    },
    [bridge],
  );

  const handleHeaderSwitchExecutor = useCallback(
    async (
      target: ExecutorTriple,
      nextChannelId: string,
      enableSafeSwitchback: boolean,
      opts?: { preferOfflineMailbox?: boolean },
    ) => {
      const hostId = selectedHostIdRef.current;
      const taskId = activeTaskIdRef.current;
      if (!hostId || !taskId) {
        throw new Error('No active task for executor switch');
      }
      return bridge.sendCommand(
        hostId,
        {
          type: 'switch_executor',
          task_id: taskId,
          target,
          channel_id: nextChannelId,
          enable_safe_switchback: enableSafeSwitchback,
        },
        opts,
      );
    },
    [bridge],
  );

  const handleHeaderCancelSafeSwitchback = useCallback(
    async (opts?: { preferOfflineMailbox?: boolean }) => {
      const hostId = selectedHostIdRef.current;
      const taskId = activeTaskIdRef.current;
      if (!hostId || !taskId) {
        throw new Error('No active task for cancel switchback');
      }
      return bridge.sendCommand(
        hostId,
        {
          type: 'cancel_safe_switchback',
          task_id: taskId,
        },
        opts,
      );
    },
    [bridge],
  );

  const handleHeaderReleaseExternalSession = useCallback(
    async (opts?: { preferOfflineMailbox?: boolean }) => {
      const hostId = selectedHostIdRef.current;
      const taskId = activeTaskIdRef.current;
      if (!hostId || !taskId) {
        throw new Error('No active task for external release');
      }
      return bridge.sendCommand(
        hostId,
        {
          type: 'release_external_session',
          task_id: taskId,
        },
        opts,
      );
    },
    [bridge],
  );

  const handleHeaderSyncExternalSessionDelta = useCallback(
    async (opts?: { preferOfflineMailbox?: boolean }) => {
      const hostId = selectedHostIdRef.current;
      const taskId = activeTaskIdRef.current;
      if (!hostId || !taskId) {
        throw new Error('No active task for external sync');
      }
      return bridge.sendCommand(
        hostId,
        {
          type: 'sync_external_session_delta',
          task_id: taskId,
        },
        opts,
      );
    },
    [bridge],
  );

  const handleBackToMobileRoot = useCallback(() => {
    setMobileTaskDetailOpen(false);
    setMobileRootTab('sessions');
  }, []);

  useEffect(() => {
    setDisposalOpen(false);
    setHandoffOverlayOpen(false);
    setGoalOverlayOpen(false);
    setRestoredGoalDraftJson(null);
    const cachedRunning =
      activeHostIdForMemo && activeTaskScopeKey
        ? Boolean(getHostStreamCache(activeHostIdForMemo).timelines.get(activeTaskScopeKey)?.running)
        : false;
    setActiveStreamRunning(cachedRunning);
  }, [activeTaskScopeKey, activeHostIdForMemo, getHostStreamCache]);

  const handleDispatchConflictResolutionTurn = useCallback(
    (promptText: string) => {
      if (!activeTaskIdForMemo) return;
      if (isMobileRef.current) {
        setMobileActivePane('stream');
      }
      autoSubmitSeqRef.current += 1;
      setAutoSubmitTurnInjection({
        token: autoSubmitSeqRef.current,
        prompt: promptText,
        targetTaskId: activeTaskIdForMemo,
      });
    },
    [activeTaskIdForMemo],
  );
  const scopedFocusedDiffTarget = useMemo(
    () =>
      focusedDiffTarget &&
      activeHostIdForMemo &&
      activeTaskIdForMemo &&
      focusedDiffTarget.hostId === activeHostIdForMemo &&
      focusedDiffTarget.taskId === activeTaskIdForMemo
        ? { relPath: focusedDiffTarget.relPath, seq: focusedDiffTarget.seq }
        : null,
    [focusedDiffTarget, activeHostIdForMemo, activeTaskIdForMemo],
  );

  const activeTaskDisposeDisabledReason =
    activeTask &&
    (activeStreamRunning || activeTask.status === 'running' || activeTask.status === 'planning')
      ? '任务正在执行中，请先中断后再回滚或交付'
      : undefined;
  const activeDiffDisposeDisabledReason =
    activeTaskDisposeDisabledReason ??
    (isActiveHostOffline ? '宿主机当前离线，请重连后再交付或创建 PR' : undefined);

  const diffInspectorNode = useMemo(
    () =>
      activeHost && activeProject && activeTask ? (
        <DiffInspectorPanel
          host={activeHost}
          snapshot={activeSnapshot}
          task={activeTask}
          isMobile={isMobile}
          embeddedInTabs={!isMobile}
          focusedTarget={scopedFocusedDiffTarget}
          workspaceDiffRev={activeDiffRev}
          liveComments={activeLiveDiffComments}
          onOpenIdeSettings={handleOpenIdeSettingsForDiff}
          onOpenDisposeTask={handleOpenDisposeTask}
          disposeDisabledReason={activeDiffDisposeDisabledReason}
          onReworkSubmitted={handleDiffReworkSubmitted}
          onChangedFilesLoaded={handleActiveDiffFilesLoaded}
          onCommentsCountChange={handleActiveDiffDraftCountChange}
          onEditorDirtyChange={setActiveDiffEditorDirty}
        />
      ) : null,
    [
      activeHost,
      activeProject,
      activeTask,
      activeSnapshot,
      isMobile,
      scopedFocusedDiffTarget,
      activeDiffRev,
      activeLiveDiffComments,
      handleOpenIdeSettingsForDiff,
      handleOpenDisposeTask,
      activeDiffDisposeDisabledReason,
      handleDiffReworkSubmitted,
      handleActiveDiffFilesLoaded,
      handleActiveDiffDraftCountChange,
    ],
  );

  const showDesktopSideBySideInspector = Boolean(
    activeHost && activeProject && activeTask && !isMobile && !isNarrowDesktop,
  );
  const showSplitDiffPty = Boolean(
    showDesktopSideBySideInspector && inspectorSplitPty && effectiveInspectorTab === 'diff',
  );
  const diffInspectorOpenForHeader = isNarrowDesktop
    ? narrowInspectorDrawerOpen
    : !inspectorCollapsed;

  const terminalVisible = isMobile
    ? effectiveMobileActivePane === 'pty'
    : showDesktopSideBySideInspector
      ? !inspectorCollapsed && (effectiveInspectorTab === 'pty' || showSplitDiffPty)
      : narrowInspectorDrawerOpen && effectiveInspectorTab === 'pty';

  useEffect(() => {
    if (!inspectorSplitPty || !activeTaskScopeKey) return;
    setPtyActivatedByScope((p) =>
      p[activeTaskScopeKey] ? p : { ...p, [activeTaskScopeKey]: true },
    );
  }, [inspectorSplitPty, activeTaskScopeKey]);

  const handleToggleInspectorSplitPty = useCallback(() => {
    const next = !inspectorSplitPty;
    setInspectorSplitPty(next);
    if (next) {
      if (activeTaskScopeKey) {
        setPtyActivatedByScope((p) =>
          p[activeTaskScopeKey] ? p : { ...p, [activeTaskScopeKey]: true },
        );
      }
      setInspectorTab('diff');
      setInspectorCollapsed(false);
      writeStoredInspectorCollapsed(false);
    }
  }, [inspectorSplitPty, activeTaskScopeKey]);

  const handleOpenTerminalRelogin = useCallback(
    (commandText: string) => {
      if (!activeTaskScopeKey || !activeTaskIdForMemo) return;
      setPtyActivatedByScope((prev) =>
        prev[activeTaskScopeKey] ? prev : { ...prev, [activeTaskScopeKey]: true },
      );
      ptyPrefillSeqRef.current += 1;
      setPtyPrefillCommand({
        token: ptyPrefillSeqRef.current,
        text: commandText,
        targetTaskId: activeTaskIdForMemo,
      });
      if (isMobileRef.current) {
        setMobileActivePane('pty');
        return;
      }
      setInspectorTab('pty');
      if (isNarrowDesktopRef.current) {
        setNarrowInspectorDrawerOpen(true);
        return;
      }
      setInspectorCollapsed(false);
      writeStoredInspectorCollapsed(false);
    },
    [activeTaskScopeKey, activeTaskIdForMemo],
  );

  const handleOpenMobileTerminalPane = useCallback(() => {
    if (!activeTaskScopeKey) return;
    setPtyActivatedByScope((prev) =>
      prev[activeTaskScopeKey] ? prev : { ...prev, [activeTaskScopeKey]: true },
    );
    setMobileActivePane('pty');
  }, [activeTaskScopeKey]);

  const terminalPaneNode = useMemo(
    () =>
      activeHost && activeProject && activeTask && activePtyActivated ? (
        <TerminalPane
          host={activeHost}
          snapshot={activeSnapshot}
          task={activeTask}
          isMobile={isMobile}
          visible={terminalVisible}
          prefillCommand={ptyPrefillCommand}
          onReconnectHost={handleReconnectNow}
          onActiveStateChange={handleActivePtyStateChange}
        />
      ) : null,
    [
      activeHost,
      activeProject,
      activeTask,
      activePtyActivated,
      activeSnapshot,
      isMobile,
      terminalVisible,
      ptyPrefillCommand,
      handleReconnectNow,
      handleActivePtyStateChange,
    ],
  );

  const teamTopologyNode = useMemo(
    () =>
      activeHost && activeTask ? (
        <TeamTopologyPanel
          hostId={activeHost.hostId}
          hostAlias={activeHost.alias}
          task={activeTask}
          isOffline={isActiveHostOffline}
          quotas={activeQuotas}
          effectiveSettings={activeSettings}
          onManageTeamTemplates={() => handleOpenDoctorSettings('team_templates')}
          onReadTaskArtifact={(relPath) =>
            bridge.readTaskArtifact(activeHost.hostId, activeTask.taskId, relPath)
          }
          onTriggerSupervisorNow={() =>
            bridge.sendCommand(activeHost.hostId, {
              type: 'trigger_supervisor_now',
              task_id: activeTask.taskId,
            })
          }
        />
      ) : null,
    [
      activeHost,
      activeTask,
      isActiveHostOffline,
      activeQuotas,
      activeSettings,
      handleOpenDoctorSettings,
      bridge,
    ],
  );

  const activeTeamSubtaskCount = activeTask?.teamTopology?.subtasks.length ?? 0;
  const activeDesignAssets = activeTaskScopeKey
    ? (taskAssetsByScope[activeTaskScopeKey] ?? EMPTY_TASK_ASSETS)
    : EMPTY_TASK_ASSETS;
  const activeDesignMockups = useMemo(
    () => activeDesignAssets.filter((a) => a.kind === 'design_mockup'),
    [activeDesignAssets],
  );
  const activeDesignPendingCount = useMemo(
    () => activeDesignMockups.filter((a) => a.state === 'pending').length,
    [activeDesignMockups],
  );
  const activeDesignAssetCount = activeDesignMockups.length;
  const activeDesignLoading = activeTaskScopeKey
    ? Boolean(taskAssetsLoadingByScope[activeTaskScopeKey])
    : false;
  const activeDesignError = activeTaskScopeKey
    ? (taskAssetsErrorByScope[activeTaskScopeKey] ?? null)
    : null;

  const designGalleryNode = useMemo(
    () =>
      activeHost && activeTask ? (
        <DesignGalleryPanel
          hostId={activeHost.hostId}
          hostAlias={activeHost.alias}
          task={activeTask}
          assets={activeDesignAssets}
          loading={activeDesignLoading}
          loadError={activeDesignError}
          isOffline={isActiveHostOffline}
          offlineQueue={activeQueue}
          onRetryLoad={() => {
            void refreshTaskAssets(activeHost.hostId, activeTask.taskId);
          }}
          onGenerateDesign={async (prompt, referenceBlake3) => {
            await bridge.sendCommand(activeHost.hostId, {
              type: 'generate_design_asset',
              task_id: activeTask.taskId,
              prompt,
              reference_blake3: referenceBlake3,
            });
          }}
          onRegisterMockup={async (blake3Hex, title) => {
            await bridge.sendCommand(activeHost.hostId, {
              type: 'register_design_mockup',
              task_id: activeTask.taskId,
              blake3_hex: blake3Hex,
              title,
            });
          }}
          onAdoptAsset={async (blake3Hex, adopt, opts) => {
            return bridge.sendCommand(
              activeHost.hostId,
              {
                type: 'adopt_asset',
                task_id: activeTask.taskId,
                blake3_hex: blake3Hex,
                adopt,
              },
              opts,
            );
          }}
          onRevokeOfflineCmd={async (cmdId) => {
            await handleRevokeOfflineItem(cmdId);
          }}
          onOpenHostDoctor={() => handleOpenDoctorSettings('doctor')}
        />
      ) : null,
    [
      activeHost,
      activeTask,
      activeDesignAssets,
      activeDesignLoading,
      activeDesignError,
      isActiveHostOffline,
      activeQueue,
      refreshTaskAssets,
      bridge,
      handleRevokeOfflineItem,
      handleOpenDoctorSettings,
    ],
  );

  const handleOpenHandoffSwitcher = useCallback(() => {
    setHandoffOverlayOpen(true);
  }, []);

  const handleOpenGoalOverlay = useCallback(() => {
    setGoalOverlayOpen(true);
  }, []);

  const handleControlActiveGoal = useCallback(
    async (action: GoalControlAction, opts?: { preferOfflineMailbox?: boolean }) => {
      const hostId = selectedHostIdRef.current;
      const taskId = activeTaskIdRef.current;
      if (!hostId || !taskId) {
        throw new Error('No active task for goal control');
      }
      return bridge.sendCommand(
        hostId,
        {
          type: 'control_goal',
          task_id: taskId,
          action,
        },
        opts,
      );
    },
    [bridge],
  );

  const activeMgmDismissed = Boolean(activeMgmDismissKey && dismissedMgmKeys[activeMgmDismissKey]);
  const activeHostAliasForMgm = activeHost?.alias ?? '';
  const mgmComposerHeaderSlot = useMemo(
    () => (
      <MgmRoutingPill
        suggestion={activeMgmSuggestion}
        dismissed={activeMgmDismissed}
        switching={mgmSwitching}
        error={mgmSwitchError}
        hostLabel={activeHostAliasForMgm}
        onApply={(triple) => {
          void handleApplyMgmSuggestion(triple);
        }}
        onDismiss={() => {
          setMgmSwitchError(null);
          if (activeMgmDismissKey) {
            setDismissedMgmKeys((prev) => ({ ...prev, [activeMgmDismissKey]: true }));
          }
        }}
      />
    ),
    [
      activeMgmSuggestion,
      activeMgmDismissed,
      mgmSwitching,
      mgmSwitchError,
      activeHostAliasForMgm,
      handleApplyMgmSuggestion,
      activeMgmDismissKey,
    ],
  );

  const scopedFocusEventAnchor = useMemo(
    () =>
      pendingEventAnchor &&
      activeHostIdForMemo &&
      activeTaskIdForMemo &&
      pendingEventAnchor.hostId === activeHostIdForMemo &&
      pendingEventAnchor.taskId === activeTaskIdForMemo
        ? { eventSeq: pendingEventAnchor.eventSeq, nonce: pendingEventAnchor.nonce }
        : null,
    [pendingEventAnchor, activeHostIdForMemo, activeTaskIdForMemo],
  );

  const handleInspectorTabKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLDivElement>) => {
      const order: Array<'diff' | 'pty' | 'team' | 'design'> = [
        'diff',
        'pty',
        'team',
        'design',
      ];
      const idx = order.indexOf(effectiveInspectorTab);
      let nextIdx: number | null = null;
      if (e.key === 'ArrowRight') nextIdx = (idx + 1) % order.length;
      else if (e.key === 'ArrowLeft') nextIdx = (idx - 1 + order.length) % order.length;
      else if (e.key === 'Home') nextIdx = 0;
      else if (e.key === 'End') nextIdx = order.length - 1;
      if (nextIdx === null) return;
      e.preventDefault();
      const nextKey = order[nextIdx]!;
      handleSelectInspectorTab(nextKey);
      const btn = e.currentTarget.querySelector<HTMLElement>(
        `[data-testid="inspector-tab-${nextKey}"]`,
      );
      btn?.focus();
    },
    [effectiveInspectorTab, handleSelectInspectorTab],
  );

  const contextInspectorNode = useMemo(
    () =>
      activeHost && activeProject && activeTask && diffInspectorNode ? (
        <div className="cc-inspector-shell" data-testid="context-inspector-shell">
          <div className="cc-inspector-header-bar">
            <div
              className="cc-inspector-tablist"
              role="tablist"
              aria-label="上下文检查器切换"
              onKeyDown={handleInspectorTabKeyDown}
              data-testid="context-inspector-tablist"
            >
              <Button
                variant={effectiveInspectorTab === 'diff' ? 'secondary' : 'ghost'}
                size="sm"
                role="tab"
                aria-selected={effectiveInspectorTab === 'diff'}
                className="cc-inspector-tab"
                onClick={() => handleSelectInspectorTab('diff')}
                data-testid="inspector-tab-diff"
              >
                <span className="cc-inspector-tab-inner">
                  <span>Diff 审阅</span>
                  {activeDiffFileCount > 0 ? (
                    <Badge tone="neutral" numeric>
                      {activeDiffFileCount}
                    </Badge>
                  ) : null}
                  {activeDiffDraftCount > 0 ? (
                    <Badge tone="warning" numeric>
                      {activeDiffDraftCount}
                    </Badge>
                  ) : null}
                </span>
              </Button>
              <Button
                variant={effectiveInspectorTab === 'pty' ? 'secondary' : 'ghost'}
                size="sm"
                role="tab"
                aria-selected={effectiveInspectorTab === 'pty'}
                className="cc-inspector-tab"
                onClick={() => handleSelectInspectorTab('pty')}
                data-testid="inspector-tab-pty"
              >
                <span className="cc-inspector-tab-inner">
                  <span>终端 PTY</span>
                  {activePtyRunning ? (
                    <span
                      className="cc-pty-tab-live-dot"
                      aria-label="终端运行中"
                      data-testid="pty-tab-live-dot"
                    />
                  ) : null}
                </span>
              </Button>
              <Button
                variant={effectiveInspectorTab === 'team' ? 'secondary' : 'ghost'}
                size="sm"
                role="tab"
                aria-selected={effectiveInspectorTab === 'team'}
                className="cc-inspector-tab"
                onClick={() => handleSelectInspectorTab('team')}
                data-testid="inspector-tab-team"
              >
                <span className="cc-inspector-tab-inner">
                  <span>团队与监督</span>
                  {activeTeamSubtaskCount > 0 ? (
                    <Badge tone="accent" numeric>
                      {activeTeamSubtaskCount}
                    </Badge>
                  ) : null}
                </span>
              </Button>
              <Button
                variant={effectiveInspectorTab === 'design' ? 'secondary' : 'ghost'}
                size="sm"
                role="tab"
                aria-selected={effectiveInspectorTab === 'design'}
                className="cc-inspector-tab"
                onClick={() => handleSelectInspectorTab('design')}
                data-testid="inspector-tab-design"
              >
                <span className="cc-inspector-tab-inner">
                  <span>设计稿</span>
                  {activeDesignPendingCount > 0 ? (
                    <Badge tone="warning" numeric>
                      {activeDesignPendingCount}
                    </Badge>
                  ) : activeDesignAssetCount > 0 ? (
                    <Badge tone="neutral" numeric>
                      {activeDesignAssetCount}
                    </Badge>
                  ) : null}
                </span>
              </Button>
            </div>
            {showDesktopSideBySideInspector ? (
              <Button
                variant={inspectorSplitPty ? 'secondary' : 'ghost'}
                size="sm"
                aria-pressed={inspectorSplitPty}
                className="cc-inspector-split-btn"
                title="在同一栏内同时查看 Diff 审阅与底部终端 PTY"
                onClick={handleToggleInspectorSplitPty}
                data-testid="inspector-split-pty-toggle"
              >
                分屏终端
              </Button>
            ) : null}
          </div>

          <div
            className={`cc-inspector-body${showSplitDiffPty ? ' cc-inspector-body--split-pty' : ''}`}
            data-split-pty={showSplitDiffPty ? 'true' : 'false'}
          >
            <div
              className={`cc-inspector-tabpanel${
                showSplitDiffPty
                  ? ' cc-inspector-tabpanel--split-top'
                  : effectiveInspectorTab !== 'diff'
                    ? ' cc-inspector-tabpanel--inactive'
                    : ''
              }`}
              role="tabpanel"
              aria-label="Diff 审阅面板"
              aria-hidden={effectiveInspectorTab !== 'diff' || undefined}
              data-testid="inspector-panel-diff"
            >
              {diffInspectorNode}
            </div>
            {activePtyActivated ? (
              <div
                className={`cc-inspector-tabpanel${
                  showSplitDiffPty
                    ? ' cc-inspector-tabpanel--split-bottom'
                    : effectiveInspectorTab !== 'pty'
                      ? ' cc-inspector-tabpanel--inactive'
                      : ''
                }`}
                role="tabpanel"
                aria-label="终端 PTY 面板"
                aria-hidden={(!showSplitDiffPty && effectiveInspectorTab !== 'pty') || undefined}
                data-testid="inspector-panel-pty"
              >
                {terminalPaneNode}
              </div>
            ) : null}
            <div
              className={`cc-inspector-tabpanel${effectiveInspectorTab !== 'team' ? ' cc-inspector-tabpanel--inactive' : ''}`}
              role="tabpanel"
              aria-label="团队与监督拓扑面板"
              aria-hidden={effectiveInspectorTab !== 'team' || undefined}
              data-testid="inspector-panel-team"
            >
              {teamTopologyNode}
            </div>
            <div
              className={`cc-inspector-tabpanel${effectiveInspectorTab !== 'design' ? ' cc-inspector-tabpanel--inactive' : ''}`}
              role="tabpanel"
              aria-label="视觉设计稿面板"
              aria-hidden={effectiveInspectorTab !== 'design' || undefined}
              data-testid="inspector-panel-design"
            >
              {designGalleryNode}
            </div>
          </div>
        </div>
      ) : null,
    [
      activeHost,
      activeProject,
      activeTask,
      diffInspectorNode,
      handleInspectorTabKeyDown,
      effectiveInspectorTab,
      handleSelectInspectorTab,
      activeDiffFileCount,
      activeDiffDraftCount,
      activePtyRunning,
      activeTeamSubtaskCount,
      activeDesignPendingCount,
      activeDesignAssetCount,
      showDesktopSideBySideInspector,
      inspectorSplitPty,
      handleToggleInspectorSplitPty,
      showSplitDiffPty,
      activePtyActivated,
      terminalPaneNode,
      teamTopologyNode,
      designGalleryNode,
    ],
  );

  const centerTaskColumn = useMemo(
    () =>
      activeHost ? (
    <div className="cc-workspace-stream-col">
      {loadError ? (
        <div className="cc-pairing-revoked-wrap">
          <ErrorBanner
            summary={loadError.summary}
            hostLabel={loadError.hostId ?? undefined}
            recoveryLabel={loadError.recovery.label}
            onRecover={() => {
              void refreshHostState(selectedHostId);
            }}
            data-testid="pairing-load-error-banner"
          />
        </div>
      ) : null}

      {revokedNotice ? (
        <div className="cc-pairing-revoked-wrap">
          <ErrorBanner
            summary="此设备授权已被宿主机吊销，连接已断开"
            hostLabel={revokedNotice.hostAlias}
            recoveryLabel="重新配对宿主机"
            onRecover={() => {
              setRevokedNotice(null);
              setWizardOpen(true);
            }}
            data-testid="device-revoked-banner"
          />
        </div>
      ) : null}

      <div className="cc-conn-banner-stack">
        {!isMobile && (localAttachPhase === 'inline' || localAttachPhase === 'stalled') ? (
          <div
            className="cc-empty-inline-status"
            role="status"
            data-testid="local-daemon-inline-status"
          >
            <span>正在通过本机 Tier-0 IPC 连接 cc-daemon…</span>
            {localAttachPhase === 'stalled' ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={handleCancelLocalAttach}
                data-testid="local-daemon-cancel-btn"
              >
                取消直连
              </Button>
            ) : null}
          </div>
        ) : null}

        {!isMobile && localAttachError ? (
          <ErrorBanner
            summary={localAttachError.summary}
            hostLabel={localAttachError.hostId ?? localDaemon?.hostAlias ?? '本机守护'}
            data-testid="local-daemon-error-banner"
            data-error-code={localAttachError.code}
            actions={
              <>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleCopyStartDaemonCmd}
                  data-testid="local-daemon-copy-cmd-btn"
                >
                  {localStartCmdCopied ? '已复制启动命令' : '复制启动命令'}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={localAttachPhase !== 'idle'}
                  onClick={() => {
                    void handleAttachLocalDaemon();
                  }}
                  data-testid="local-daemon-retry-btn"
                >
                  立即重连
                </Button>
              </>
            }
          />
        ) : null}

        <ConnectionErrorBanners
          statusError={activeSnapshot?.statusError ?? connectionActionError}
          onManageOfflineQueue={() => setMailboxOpen(true)}
          onOpenUpgradeGuide={() => setUpgradeGuideOpen(true)}
          onReconnectNow={() => {
            void handleReconnectNow();
          }}
        />

        {activeSnapshot &&
        activeSnapshot.routeTier === 'offline' &&
        activeSnapshot.offlineQueuedCount > 0 ? (
          <OfflineQueuedBanner
            snapshot={activeSnapshot}
            latestItem={latestOfflineItem}
            revokingLatest={
              latestOfflineItem ? revokingOfflineIds.has(latestOfflineItem.clientCmdId) : false
            }
            onOpenQueue={() => setMailboxOpen(true)}
            onRevokeLatest={() => {
              if (latestOfflineItem) {
                void handleRevokeOfflineItem(latestOfflineItem.clientCmdId);
              }
            }}
          />
        ) : null}

        {activeSkippedNotice ? (
          <OfflineSkippedBanner
            notice={activeSkippedNotice}
            onRestoreDraft={handleRestoreSkippedDraft}
            onDismiss={() => setSkippedNotice(null)}
          />
        ) : null}
      </div>

      {activeProjects.length === 0 ? (
        <EngineeringStreamView
          key={activeHost.hostId}
          host={activeHost}
          snapshot={activeSnapshot}
          offlineQueue={activeQueue}
          hostCache={getHostStreamCache(activeHost.hostId)}
          quotas={activeQuotas}
          doctorReport={activeDoctor}
          effectiveSettings={activeSettings}
          project={activeProject}
          restoredDraftInjection={restoredDraftInjection}
          onRevokeOfflineCmd={handleRevokeOfflineItem}
          onReconnectHost={handleReconnectNow}
          onOpenOfflineQueue={() => setMailboxOpen(true)}
          onOpenHostDoctor={() => handleOpenDoctorSettings('doctor')}
          onOpenQuotaSettings={handleOpenQuotaSettings}
          onOpenAddProjectMode={(mode) => handleOpenAddProject({ initialMode: mode })}
        />
      ) : activeProject && activeTask ? (
        <>
          <TaskWorkspaceHeader
            task={activeTask}
            hostAlias={activeHost.alias}
            doctorReport={activeDoctor}
            quotas={activeQuotas}
            effectiveSettings={activeSettings}
            project={activeProject}
            cancelling={cancellingTaskId === activeTask.taskId}
            cancelError={
              cancelTaskError &&
              cancelTaskError.hostId === activeHost.hostId &&
              cancelTaskError.taskId === activeTask.taskId
                ? cancelTaskError.error
                : null
            }
            onCancelTask={handleHeaderCancelTask}
            onRetryCancelTask={handleHeaderCancelTask}
            onOpenHostDoctor={handleOpenHostDoctorModal}
            onRevokeSessionTrust={handleHeaderRevokeSessionTrust}
            isTurnRunning={
              activeStreamRunning ||
              activeTask.status === 'running' ||
              activeTask.status === 'planning'
            }
            isOffline={
              activeSnapshot?.routeTier === 'offline' || activeSnapshot?.phase === 'offline'
            }
            onSwitchChannel={handleHeaderSwitchChannel}
            onSwitchExecutor={handleHeaderSwitchExecutor}
            onCancelSafeSwitchback={handleHeaderCancelSafeSwitchback}
            handoffOpen={handoffOverlayOpen}
            onHandoffOpenChange={setHandoffOverlayOpen}
            onOpenOfflineQueue={handleOpenOfflineQueueModal}
            isMobile={isMobile}
            mobileActivePane={effectiveMobileActivePane}
            onSelectMobilePane={handleSelectMobilePane}
            teamSubtaskCount={activeTeamSubtaskCount}
            designPendingCount={activeDesignPendingCount}
            designAssetCount={activeDesignAssetCount}
            diffInspectorOpen={diffInspectorOpenForHeader}
            onToggleDiffInspector={handleToggleDiffInspector}
            diffChangedFileCount={activeDiffFileCount}
            diffDraftCommentCount={activeDiffDraftCount}
            ptyActive={activePtyRunning}
            onOpenQuickStart={handleOpenProjectQuickStart}
            onOpenDisposeTask={handleOpenDisposeTask}
            disposeDisabledReason={activeTaskDisposeDisabledReason}
            onReleaseExternalSession={handleHeaderReleaseExternalSession}
            onSyncExternalSessionDelta={handleHeaderSyncExternalSessionDelta}
            onOpenTerminalRelogin={handleOpenTerminalRelogin}
            onOpenGoalContract={handleOpenGoalOverlay}
            isIncompatibleMajor={activeSnapshot?.phase === 'incompatible_major'}
            offlineQueueItems={activeQueue}
            onSetTaskMute={handleSetTaskMute}
            onRevokeOfflineCommand={handleRevokeOfflineItemForHost}
            onBackToMobileRoot={isMobile ? handleBackToMobileRoot : undefined}
          />
          {isMobile && effectiveMobileActivePane === 'diff' ? (
            <div className="cc-mobile-diff-host">{diffInspectorNode}</div>
          ) : isMobile && effectiveMobileActivePane === 'team' ? (
            <div className="cc-mobile-diff-host" data-testid="mobile-team-host">
              {teamTopologyNode}
            </div>
          ) : isMobile && effectiveMobileActivePane === 'design' ? (
            <div className="cc-mobile-diff-host" data-testid="mobile-design-host">
              {designGalleryNode}
            </div>
          ) : !isMobile || effectiveMobileActivePane === 'stream' ? (
            <EngineeringStreamView
              key={activeHost.hostId}
              host={activeHost}
              snapshot={activeSnapshot}
              offlineQueue={activeQueue}
              taskId={activeTask.taskId}
              task={activeTask}
              hostCache={getHostStreamCache(activeHost.hostId)}
              quotas={activeQuotas}
              doctorReport={activeDoctor}
              effectiveSettings={activeSettings}
              project={activeProject}
              restoredDraftInjection={restoredDraftInjection}
              autoSubmitTurnInjection={autoSubmitTurnInjection}
              onRunningChange={setActiveStreamRunning}
              onCopyDraftToNewTask={handleCopyDraftToNewTask}
              onRevokeOfflineCmd={handleRevokeOfflineItem}
              onReconnectHost={handleReconnectNow}
              onOpenOfflineQueue={handleOpenOfflineQueueModal}
              onOpenHostDoctor={handleOpenHostDoctorModal}
              onOpenQuotaSettings={handleOpenQuotaSettings}
              onOpenHandoffSwitcher={handleOpenHandoffSwitcher}
              onOpenGoalContract={handleOpenGoalOverlay}
              onControlGoal={handleControlActiveGoal}
              onOpenDiffFile={handleOpenDiffFile}
              focusEventAnchor={scopedFocusEventAnchor}
              onConsumeFocusEventAnchor={handleConsumeFocusEventAnchor}
              onOpenTerminalRelogin={handleOpenTerminalRelogin}
              onOpenMobileTerminalPane={handleOpenMobileTerminalPane}
              composerHeaderSlot={mgmComposerHeaderSlot}
            />
          ) : null}
          {isMobile && activePtyActivated ? (
            <div
              className={
                effectiveMobileActivePane === 'pty'
                  ? 'cc-mobile-diff-host'
                  : 'cc-inspector-tabpanel--hidden'
              }
              aria-hidden={effectiveMobileActivePane !== 'pty' || undefined}
              data-testid="mobile-pty-host"
            >
              {terminalPaneNode}
            </div>
          ) : null}
        </>
      ) : activeProject ? (
        <div className="cc-project-tasks-empty-wrap">
          <div className="cc-project-tasks-empty-hero">
            {activeProjectPendingOfflineTasks.length > 0 ? (
              <div
                className="cc-project-banner"
                role="status"
                data-testid="project-offline-create-task-banner"
              >
                <span>
                  <Badge tone="warning" dot>
                    待同步任务
                  </Badge>{' '}
                  宿主机离线 · 新建任务指令已加密入队（上线后自动建 Worktree）
                </span>
                <Button
                  variant="secondary"
                  size="sm"
                  loading={revokingOfflineIds.has(activeProjectPendingOfflineTasks[0]!.clientCmdId)}
                  loadingDelayMs={150}
                  loadingLabel="正在撤回…"
                  onClick={() => {
                    void handleRevokeOfflineItem(activeProjectPendingOfflineTasks[0]!.clientCmdId);
                  }}
                  data-testid="project-offline-create-task-revoke"
                >
                  撤回
                </Button>
              </div>
            ) : null}
            {activeProjectTasks.length === 0 ? (
              <EmptyState
                title={`${activeProject.name} 暂无任务`}
                description="在下方直接输入指令按 Enter 即可自动新建隔离 Worktree 任务并立即开始，或点下方按钮配置自定义分支与团队模板。"
                actionLabel="高级新建任务…"
                onAction={() => handleOpenCreateTask(activeProject.projectId)}
                data-testid="project-tasks-empty-state"
              />
            ) : (
              <section
                className="cc-quickstart-overview"
                aria-label={`${activeProject.name} 快速发起新任务`}
                data-testid="project-quickstart-overview"
              >
                <div className="cc-quickstart-overview-head">
                  <div className="cc-quickstart-overview-titles">
                    <h2 className="cc-quickstart-overview-title">
                      {`${activeProject.name} · 快速发起新任务`}
                    </h2>
                    <p className="cc-quickstart-overview-desc">
                      在下方直接输入需求按 Enter，自动基于默认分支建立独立 Worktree 并派发执行器。
                    </p>
                  </div>
                  <Button
                    variant="secondary"
                    size={isMobile ? 'md' : 'sm'}
                    onClick={() => handleOpenCreateTask(activeProject.projectId)}
                    data-testid="quickstart-overview-advanced-btn"
                  >
                    高级新建任务…
                  </Button>
                </div>
                <div className="cc-quickstart-recent-section">
                  <span className="cc-quickstart-recent-label">最近任务 · 点击快速继续</span>
                  <div className="cc-quickstart-recent-list" role="list">
                    {activeProjectTasks.slice(0, MAX_PROJECT_QUICKSTART_RECENT_TASKS).map((t) => {
                      const meta = getTaskStatusMeta(t.status);
                      return (
                        <div key={t.taskId} role="listitem">
                          <Button
                            variant="secondary"
                            size={isMobile ? 'md' : 'sm'}
                            className="cc-quickstart-recent-btn"
                            onClick={() => handleSelectTask(activeProject.projectId, t.taskId)}
                            data-testid={`quickstart-recent-task-${t.taskId}`}
                          >
                            <span className="cc-quickstart-recent-btn-inner">
                              <span className="cc-quickstart-recent-title">{t.title}</span>
                              <span className="cc-quickstart-recent-meta">
                                {t.branchName ? (
                                  <span className="cc-quickstart-recent-branch" translate="no">
                                    <MiddleTruncate text={t.branchName} />
                                  </span>
                                ) : null}
                                <Badge
                                  tone={t.pendingApprovalCount > 0 ? 'warning' : meta.tone}
                                  dot
                                  numeric={t.pendingApprovalCount > 0}
                                >
                                  {t.pendingApprovalCount > 0
                                    ? `待审批 ${t.pendingApprovalCount}`
                                    : meta.label}
                                </Badge>
                              </span>
                            </span>
                          </Button>
                        </div>
                      );
                    })}
                  </div>
                </div>
              </section>
            )}
          </div>
          <ProjectQuickStartComposer
            host={activeHost}
            snapshot={activeSnapshot}
            project={activeProject}
            effectiveSettings={activeSettings}
            doctorReport={activeDoctor}
            existingTasks={activeTasks}
            isMobile={isMobile}
            onQuickCreateTask={handleCreateTask}
            onOpenAdvancedCreate={() => handleOpenCreateTask(activeProject.projectId)}
            onOpenHostDoctor={() => handleOpenDoctorSettings('doctor')}
            onOpenOfflineQueue={() => setMailboxOpen(true)}
          />
        </div>
      ) : null}
    </div>
      ) : null,
    [
      activeHost,
      loadError,
      refreshHostState,
      selectedHostId,
      revokedNotice,
      isMobile,
      localAttachPhase,
      handleCancelLocalAttach,
      localAttachError,
      localDaemon?.hostAlias,
      handleCopyStartDaemonCmd,
      localStartCmdCopied,
      handleAttachLocalDaemon,
      activeSnapshot,
      connectionActionError,
      handleReconnectNow,
      latestOfflineItem,
      revokingOfflineIds,
      handleRevokeOfflineItem,
      activeSkippedNotice,
      handleRestoreSkippedDraft,
      activeProjects.length,
      activeQueue,
      getHostStreamCache,
      activeQuotas,
      activeDoctor,
      activeSettings,
      activeProject,
      restoredDraftInjection,
      handleOpenDoctorSettings,
      handleOpenQuotaSettings,
      handleOpenAddProject,
      activeTask,
      cancellingTaskId,
      cancelTaskError,
      handleHeaderCancelTask,
      handleOpenHostDoctorModal,
      handleHeaderRevokeSessionTrust,
      activeStreamRunning,
      handleHeaderSwitchChannel,
      handleHeaderSwitchExecutor,
      handleHeaderCancelSafeSwitchback,
      handoffOverlayOpen,
      handleOpenOfflineQueueModal,
      effectiveMobileActivePane,
      handleSelectMobilePane,
      activeTeamSubtaskCount,
      activeDesignPendingCount,
      activeDesignAssetCount,
      diffInspectorOpenForHeader,
      handleToggleDiffInspector,
      activeDiffFileCount,
      activeDiffDraftCount,
      activePtyRunning,
      handleOpenProjectQuickStart,
      handleOpenDisposeTask,
      activeTaskDisposeDisabledReason,
      handleHeaderReleaseExternalSession,
      handleHeaderSyncExternalSessionDelta,
      handleOpenTerminalRelogin,
      handleOpenGoalOverlay,
      handleSetTaskMute,
      handleRevokeOfflineItemForHost,
      handleBackToMobileRoot,
      diffInspectorNode,
      teamTopologyNode,
      designGalleryNode,
      autoSubmitTurnInjection,
      handleCopyDraftToNewTask,
      handleOpenHandoffSwitcher,
      handleControlActiveGoal,
      handleOpenDiffFile,
      scopedFocusEventAnchor,
      handleConsumeFocusEventAnchor,
      handleOpenMobileTerminalPane,
      mgmComposerHeaderSlot,
      activePtyActivated,
      terminalPaneNode,
      activeProjectPendingOfflineTasks,
      activeProjectTasks,
      handleOpenCreateTask,
      handleSelectTask,
      activeTasks,
      handleCreateTask,
    ],
  );

  const hasActiveTaskForTopbar = Boolean(activeTask);
  const topbarNode = useMemo(
    () =>
      activeHost ? (
        <header
          className={`cc-pairing-topbar${isMobile ? ' cc-pairing-topbar--mobile' : ' cc-pairing-topbar--desktop'}`}
          data-testid="pairing-topbar"
        >
          <div className="cc-pairing-topbar-left" ref={hostSwitcherRef}>
            <IconButton
              ariaLabel={
                isMobile ? '打开项目抽屉' : sidebarCollapsed ? '展开项目侧栏' : '折叠项目侧栏'
              }
              shortcut={isMobile ? undefined : ['Mod', 'B']}
              onClick={handleToggleSidebar}
              data-testid="topbar-projects-toggle"
            >
              {TOPBAR_ICON_SIDEBAR}
            </IconButton>
            {!isMobile && hosts.length >= 2 ? (
              <MultiHostSwitcher
                hosts={hosts}
                activeHostId={activeHost.hostId}
                snapshotsByHost={snapshotsByHost}
                unmutedCountByHost={unmutedInboxByHost}
                onSelectHost={(hostId) => {
                  void handleSelectHost(hostId);
                }}
                onOpenDiagnostics={() => setHostPopoverOpen(true)}
                onPairNewHost={() => setWizardOpen(true)}
              />
            ) : (
              <>
                <HostConnectionPill
                  host={activeHost}
                  snapshot={activeSnapshot}
                  onClick={() => setHostPopoverOpen(true)}
                />
                {!isMobile ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="cc-multi-host-pair-btn"
                    aria-label="配对新宿主机"
                    onClick={() => setWizardOpen(true)}
                    data-testid="multi-host-pair-new-btn"
                  >
                    +
                  </Button>
                ) : null}
              </>
            )}
            {!isMobile && activeProject ? (
              <Badge
                tone="neutral"
                className="cc-topbar-project-badge"
                data-testid="topbar-active-project-badge"
              >
                <span className="cc-topbar-project-badge-inner">
                  <span>{activeProject.name}</span>
                  <span aria-hidden="true">·</span>
                  <span className="cc-topbar-branch" translate="no">
                    <MiddleTruncate text={activeProject.defaultBranch} />
                  </span>
                </span>
              </Badge>
            ) : null}
          </div>

          {!isMobile ? (
            <div className="cc-pairing-topbar-center">
              <Button
                variant="secondary"
                size="sm"
                className="cc-topbar-omni-search"
                onClick={() => {
                  setQuickApprovalOpen(false);
                  setCommandPaletteOpen(true);
                }}
                data-testid="topbar-cmdk-trigger-btn"
              >
                <span className="cc-topbar-omni-inner">
                  <span className="cc-topbar-omni-left">
                    {TOPBAR_ICON_SEARCH_13}
                    <span className="cc-topbar-omni-placeholder">
                      跳转到任务、文件、外部会话或命令…
                    </span>
                  </span>
                  <Kbd keys={['Mod', 'K']} />
                </span>
              </Button>
            </div>
          ) : null}

          <div className="cc-pairing-topbar-actions">
            {isMobile ? (
              <>
                <IconButton
                  ariaLabel="打开全局检索与命令面板"
                  onClick={() => {
                    setQuickApprovalOpen(false);
                    setCommandPaletteOpen(true);
                  }}
                  data-testid="topbar-cmdk-trigger-btn"
                >
                  {TOPBAR_ICON_SEARCH_16}
                </IconButton>
                <IconButton
                  ariaLabel={
                    activeHostOptimizerAlertCount > 0
                      ? `项目自优化（${activeHostOptimizerAlertCount}）`
                      : '项目自优化'
                  }
                  active={optimizerOverlayOpen}
                  onClick={() => {
                    setOptimizerFocusTarget({
                      projectId: activeProject?.projectId ?? activeProjects[0]?.projectId ?? null,
                      runId: null,
                    });
                    setOptimizerOverlayOpen(true);
                  }}
                  data-testid="topbar-project-optimizer-btn"
                >
                  <span className="cc-topbar-icon-badge-wrap">
                    {TOPBAR_ICON_OPTIMIZER_16}
                    {activeHostOptimizerAlertCount > 0 ? (
                      <span
                        className="cc-topbar-corner-count cc-tabular"
                        data-testid="topbar-project-optimizer-badge"
                      >
                        {activeHostOptimizerAlertCount}
                      </span>
                    ) : null}
                  </span>
                </IconButton>
                <IconButton
                  ariaLabel="自进化记忆"
                  active={memoryOverlayOpen}
                  onClick={() => setMemoryOverlayOpen(true)}
                  data-testid="topbar-self-evolution-memory-btn"
                >
                  {TOPBAR_ICON_MEMORY_16}
                </IconButton>
                <IconButton
                  ariaLabel={
                    totalUnmutedInboxCount > 0
                      ? `收件箱（${totalUnmutedInboxCount}）`
                      : '收件箱'
                  }
                  active={mobileRootTab === 'inbox'}
                  onClick={handleOpenUnifiedInbox}
                  data-testid="topbar-unified-inbox-btn"
                >
                  <span className="cc-topbar-icon-badge-wrap">
                    {TOPBAR_ICON_INBOX_16}
                    {totalUnmutedInboxCount > 0 ? (
                      <span
                        className="cc-topbar-corner-count cc-topbar-corner-count--danger cc-tabular"
                        data-testid="topbar-unified-inbox-badge"
                      >
                        {totalUnmutedInboxCount}
                      </span>
                    ) : null}
                  </span>
                </IconButton>
                {biometricConfig.enabled && biometricConfig.credentialId ? (
                  <IconButton
                    ariaLabel="锁定"
                    onClick={handleLockAppNow}
                    data-testid="topbar-lock-now-btn"
                  >
                    {TOPBAR_ICON_LOCK_16}
                  </IconButton>
                ) : null}
                <IconButton
                  ariaLabel="环境体检与设置"
                  onClick={() => handleOpenDoctorSettings('doctor')}
                  data-testid="topbar-doctor-settings-btn"
                >
                  <span className="cc-topbar-icon-badge-wrap">
                    {TOPBAR_ICON_SLIDERS_16}
                    {showDoctorWarningDot ? (
                      <span
                        className="cc-settings-topbar-dot cc-topbar-corner-dot"
                        aria-label="宿主机环境存在待处理项"
                        data-testid="topbar-doctor-warning-dot"
                      />
                    ) : null}
                  </span>
                </IconButton>
                {activeProjects.length === 0 ? (
                  <IconButton
                    ariaLabel={`已授权设备（${clients.length}）`}
                    onClick={() => setDevicesOpen(true)}
                    data-testid="open-devices-btn"
                  >
                    {TOPBAR_ICON_DEVICES_16}
                    <span className="cc-sr-only">{`已授权设备（${clients.length}）`}</span>
                  </IconButton>
                ) : null}
                {activeProjects.length === 0 ? (
                  <IconButton
                    ariaLabel="配对新设备"
                    onClick={() => setWizardOpen(true)}
                    data-testid="topbar-pair-new-btn"
                  >
                    {TOPBAR_ICON_PLUS_16}
                  </IconButton>
                ) : null}
                <IconButton
                  ariaLabel={theme === 'dark' ? '切换浅色主题' : '切换深色主题'}
                  onClick={toggleTheme}
                  data-testid="topbar-theme-toggle"
                >
                  {theme === 'dark' ? TOPBAR_ICON_SUN_15 : TOPBAR_ICON_MOON_15}
                </IconButton>
              </>
            ) : (
              <>
                <div
                  className="cc-topbar-view-switch"
                  role="tablist"
                  aria-label="主工作区视图切换"
                  data-testid="topbar-main-view-switch"
                >
                  <Button
                    variant={desktopMainView === 'stream' ? 'secondary' : 'ghost'}
                    size="sm"
                    role="tab"
                    aria-selected={desktopMainView === 'stream'}
                    className="cc-topbar-seg-btn"
                    onClick={() => setDesktopMainView('stream')}
                    data-testid="topbar-view-stream-btn"
                  >
                    会话
                  </Button>
                  <Button
                    variant={desktopMainView === 'kanban' ? 'secondary' : 'ghost'}
                    size="sm"
                    role="tab"
                    aria-selected={desktopMainView === 'kanban'}
                    className="cc-topbar-seg-btn"
                    onClick={() => setDesktopMainView('kanban')}
                    data-testid="topbar-view-kanban-btn"
                  >
                    看板
                  </Button>
                </div>
                <span className="cc-topbar-divider" aria-hidden="true" />
                <Button
                  variant={inboxOverlayOpen ? 'primary' : 'secondary'}
                  size="sm"
                  className="cc-topbar-ctrl cc-topbar-inbox-pill"
                  title="跨宿主机待办收件箱 · 集中处理审批、计划、升级告警与优化提案"
                  onClick={handleOpenUnifiedInbox}
                  data-testid="topbar-unified-inbox-btn"
                >
                  <span className="cc-topbar-inbox-btn-inner">
                    <span>收件箱</span>
                    {totalUnmutedInboxCount > 0 ? (
                      <Badge
                        tone="danger"
                        numeric
                        data-testid="topbar-unified-inbox-badge"
                      >
                        {totalUnmutedInboxCount}
                      </Badge>
                    ) : null}
                  </span>
                </Button>
                <Button
                  variant={quickApprovalOpen ? 'primary' : 'ghost'}
                  size="sm"
                  className="cc-topbar-ctrl"
                  title={`快捷审批浮窗（${typeof navigator !== 'undefined' && /Mac|iPhone|iPad/i.test(navigator.platform) ? '⌘⇧A' : 'Ctrl+Shift+A'}）· 不离开当前会话流一键裁决${trayBadgeState.pendingCount > 0 ? ` · ${trayBadgeState.tooltip}` : ''}`}
                  aria-label={
                    trayBadgeState.pendingCount > 0
                      ? `快捷审批（${trayBadgeState.pendingCount}）`
                      : '快捷审批'
                  }
                  onClick={() => {
                    setCommandPaletteOpen(false);
                    setQuickApprovalOpen(true);
                    void handleRefreshUnifiedInbox();
                  }}
                  data-testid="topbar-quick-approval-btn"
                >
                  <span
                    className="cc-topbar-tray-inner"
                    data-tray-pending={trayBadgeState.pendingCount}
                    data-tray-tooltip={trayBadgeState.tooltip}
                  >
                    <span>审批</span>
                    {trayBadgeState.pendingCount > 0 ? (
                      <Badge
                        tone={trayBadgeState.urgentEscalationCount > 0 ? 'danger' : 'warning'}
                        numeric
                        data-testid="desktop-tray-pending-badge"
                      >
                        {trayBadgeState.pendingCount}
                      </Badge>
                    ) : null}
                  </span>
                </Button>
                <span className="cc-topbar-divider" aria-hidden="true" />
                <Button
                  variant={memoryOverlayOpen ? 'primary' : 'ghost'}
                  size="sm"
                  className="cc-topbar-ctrl"
                  title="自进化记忆控制台 · 管理跨会话技能与规范记忆"
                  aria-label="自进化记忆"
                  onClick={() => setMemoryOverlayOpen(true)}
                  data-testid="topbar-self-evolution-memory-btn"
                >
                  记忆
                </Button>
                <Button
                  variant={optimizerOverlayOpen ? 'primary' : 'ghost'}
                  size="sm"
                  className="cc-topbar-ctrl"
                  title="项目自优化控制台 · 查看自动巡检与补丁提案"
                  aria-label={
                    activeHostOptimizerAlertCount > 0
                      ? `项目自优化（${activeHostOptimizerAlertCount}）`
                      : '项目自优化'
                  }
                  onClick={() => {
                    setOptimizerFocusTarget({
                      projectId: activeProject?.projectId ?? activeProjects[0]?.projectId ?? null,
                      runId: null,
                    });
                    setOptimizerOverlayOpen(true);
                  }}
                  data-testid="topbar-project-optimizer-btn"
                >
                  <span className="cc-topbar-inbox-btn-inner">
                    <span>自优化</span>
                    {activeHostOptimizerAlertCount > 0 ? (
                      <Badge
                        tone="warning"
                        numeric
                        data-testid="topbar-project-optimizer-badge"
                      >
                        {activeHostOptimizerAlertCount}
                      </Badge>
                    ) : null}
                  </span>
                </Button>
                <span className="cc-topbar-divider" aria-hidden="true" />
                {biometricConfig.enabled && biometricConfig.credentialId ? (
                  <IconButton
                    ariaLabel="锁定"
                    onClick={handleLockAppNow}
                    data-testid="topbar-lock-now-btn"
                  >
                    {TOPBAR_ICON_LOCK_14}
                  </IconButton>
                ) : null}
                <IconButton
                  ariaLabel="环境体检与设置"
                  onClick={() => handleOpenDoctorSettings('doctor')}
                  data-testid="topbar-doctor-settings-btn"
                >
                  <span className="cc-topbar-icon-badge-wrap">
                    {TOPBAR_ICON_SLIDERS_14}
                    {showDoctorWarningDot ? (
                      <span
                        className="cc-settings-topbar-dot cc-topbar-corner-dot"
                        aria-label="宿主机环境存在待处理项"
                        data-testid="topbar-doctor-warning-dot"
                      />
                    ) : null}
                  </span>
                </IconButton>
                <IconButton
                  ariaLabel={`已授权设备（${clients.length}）`}
                  onClick={() => setDevicesOpen(true)}
                  data-testid="open-devices-btn"
                >
                  {TOPBAR_ICON_DEVICES_14}
                  <span className="cc-sr-only">{`已授权设备（${clients.length}）`}</span>
                </IconButton>
                <IconButton
                  ariaLabel={theme === 'dark' ? '切换浅色主题' : '切换深色主题'}
                  onClick={toggleTheme}
                  data-testid="topbar-theme-toggle"
                >
                  {theme === 'dark' ? TOPBAR_ICON_SUN_14 : TOPBAR_ICON_MOON_14}
                </IconButton>
                {hasActiveTaskForTopbar && desktopMainView === 'stream' ? (
                  <IconButton
                    ariaLabel={diffInspectorOpenForHeader ? '收起右侧检查器' : '展开右侧检查器'}
                    active={diffInspectorOpenForHeader}
                    shortcut={['Mod', '\\']}
                    onClick={handleToggleDiffInspector}
                    data-testid="topbar-inspector-toggle"
                  >
                    {TOPBAR_ICON_INSPECTOR_14}
                  </IconButton>
                ) : null}
              </>
            )}
          </div>
        </header>
      ) : null,
    [
      activeHost,
      isMobile,
      sidebarCollapsed,
      handleToggleSidebar,
      hosts,
      snapshotsByHost,
      unmutedInboxByHost,
      handleSelectHost,
      activeSnapshot,
      activeProject,
      activeHostOptimizerAlertCount,
      optimizerOverlayOpen,
      activeProjects,
      memoryOverlayOpen,
      totalUnmutedInboxCount,
      mobileRootTab,
      handleOpenUnifiedInbox,
      biometricConfig.enabled,
      biometricConfig.credentialId,
      handleLockAppNow,
      handleOpenDoctorSettings,
      showDoctorWarningDot,
      clients.length,
      theme,
      toggleTheme,
      desktopMainView,
      inboxOverlayOpen,
      quickApprovalOpen,
      trayBadgeState,
      handleRefreshUnifiedInbox,
      hasActiveTaskForTopbar,
      diffInspectorOpenForHeader,
      handleToggleDiffInspector,
    ],
  );

  const streamWorkspaceColumn = showDesktopSideBySideInspector && contextInspectorNode ? (
    <SplitPane
      storageKey="cc-agent-right-inspector-w"
      defaultSize={380}
      minSize={300}
      maxSize={640}
      side="right"
      variant="workspace"
      collapsed={inspectorCollapsed}
      primary={contextInspectorNode}
      secondary={centerTaskColumn}
      data-testid="workspace-right-split"
    />
  ) : (
    centerTaskColumn
  );

  // S-32 Privacy Shield: unmount ALL sensitive workspace/overlay DOM while locked;
  // background useEffect event/connection subscriptions stay active for continuous catch-up
  if (isAppLocked && biometricConfig.enabled && biometricConfig.credentialId) {
    const lockedOffline =
      activeSnapshot?.routeTier === 'offline' || activeSnapshot?.phase === 'offline';
    return (
      <AppBiometricLockScreen
        credentialId={biometricConfig.credentialId}
        authenticatorLabel={biometricConfig.authenticatorLabel}
        isOffline={Boolean(lockedOffline)}
        backgroundUpdateCount={lockedBackgroundUpdates}
        onUnlocked={() => {
          setIsAppLocked(false);
          setLockedBackgroundUpdates(0);
          broadcastBiometricLockedState(false);
        }}
        onResetLocalVault={() => {
          void handleResetLocalVault();
        }}
      />
    );
  }

  return (
    <div
      className={`cc-pairing-shell${activeHost ? ' cc-pairing-shell--ready' : ''}`}
      data-testid="pairing-workspace-shell"
    >
      {topbarNode}

      <main
        className={`cc-pairing-main cc-native-main-opaque${activeHost ? ' cc-pairing-main--ready cc-pairing-main--split' : ''}`}
        data-surface-opacity="opaque"
      >
        {activeHost ? (
          isMobile ? (
            mobileRootTab === 'inbox' ? (
              <div className="cc-mobile-full-tab-col" data-testid="mobile-inbox-root-view">
                <UnifiedInboxOverlay
                  open
                  mode="embedded"
                  onClose={() => {
                    setMobileTaskDetailOpen(false);
                    setMobileRootTab('sessions');
                  }}
                  hosts={hosts}
                  activeHostId={activeHost.hostId}
                  snapshotsByHost={snapshotsByHost}
                  settingsByHost={settingsByHost}
                  items={unifiedInboxItems}
                  tasksByHost={tasksByHost}
                  offlineQueueByHost={queueByHost}
                  loading={inboxLoading}
                  loadError={inboxLoadError}
                  onRefreshInbox={handleRefreshUnifiedInbox}
                  onDecideItem={handleDecideInboxItem}
                  onSetTaskMute={handleSetTaskMute}
                  onRevokeOfflineCommand={handleRevokeOfflineItemForHost}
                  onJumpToTask={handleJumpToInboxTask}
                  onOpenDndSettings={handleOpenDndSettingsForHost}
                  onOpenOfflineQueue={(hostId) => {
                    if (selectedHostIdRef.current !== hostId) {
                      void handleSelectHost(hostId);
                    }
                    setMailboxOpen(true);
                  }}
                  optimizationProposals={optimizationProposals}
                  settledOptimizationNotices={settledOptimizationNotices}
                  onDismissSettledOptimizationNotice={(runId) =>
                    setSettledOptimizationNotices((prev) =>
                      prev.filter((n) => n.runId !== runId),
                    )
                  }
                  onApproveOptimizationProposal={handleApproveOptimizationProposal}
                  onDiscardOptimizationProposal={handleDiscardOptimizationProposal}
                  onLoadOptimizationDiff={handleLoadOptimizationDiff}
                  onOpenOptimizerConsole={handleOpenOptimizerFromInbox}
                  isMobile
                />
              </div>
            ) : mobileRootTab === 'kanban' ? (
              <div className="cc-mobile-full-tab-col" data-testid="mobile-kanban-root-view">
                <GlobalKanbanView
                  hosts={hosts}
                  snapshotsByHost={snapshotsByHost}
                  projectsByHost={projectsByHost}
                  tasksByHost={tasksByHost}
                  offlineQueueByHost={queueByHost}
                  isMobile
                  onJumpToTask={handleJumpFromKanban}
                  onArchiveTask={handleArchiveTask}
                  onRevokeOfflineCommand={handleRevokeOfflineItemForHost}
                  onOpenGlobalQuotaDashboard={handleOpenGlobalQuotaDashboard}
                  onOpenWorktreeGc={handleOpenWorktreeGc}
                  onOpenOfflineQueue={(hostId) => {
                    if (selectedHostIdRef.current !== hostId) {
                      void handleSelectHost(hostId);
                    }
                    setMailboxOpen(true);
                  }}
                />
              </div>
            ) : mobileRootTab === 'quota' ? (
              <div className="cc-mobile-full-tab-col cc-mobile-quota-scroll" data-testid="mobile-quota-root-view">
                <GlobalQuotaDashboard
                  open
                  mode="embedded"
                  onClose={() => setMobileRootTab('sessions')}
                  hosts={hosts}
                  snapshotsByHost={snapshotsByHost}
                  quotasByHost={quotasByHost}
                  settingsByHost={settingsByHost}
                  onOpenHostSettings={handleOpenHostSettingsForHost}
                  onOpenWorktreeGc={handleOpenWorktreeGc}
                />
                <section
                  className="cc-mobile-settings-hub"
                  aria-label="系统工具与设备管理"
                  data-testid="mobile-settings-hub"
                >
                  <h3 className="cc-mobile-settings-hub-title">系统工具与设备管理</h3>
                  <div className="cc-mobile-settings-hub-grid">
                    <Button
                      variant="secondary"
                      size="md"
                      className="cc-mobile-settings-hub-btn"
                      onClick={() => setMemoryOverlayOpen(true)}
                    >
                      自进化记忆
                    </Button>
                    <Button
                      variant="secondary"
                      size="md"
                      className="cc-mobile-settings-hub-btn"
                      onClick={() => {
                        setOptimizerFocusTarget({
                          projectId: activeProject?.projectId ?? activeProjects[0]?.projectId ?? null,
                          runId: null,
                        });
                        setOptimizerOverlayOpen(true);
                      }}
                    >
                      项目自优化
                    </Button>
                    <Button
                      variant="secondary"
                      size="md"
                      className="cc-mobile-settings-hub-btn cc-tabular"
                      onClick={() => setDevicesOpen(true)}
                    >
                      {`已授权设备（${clients.length}）`}
                    </Button>
                    <Button
                      variant="secondary"
                      size="md"
                      className="cc-mobile-settings-hub-btn"
                      onClick={() => setWizardOpen(true)}
                    >
                      配对新设备
                    </Button>
                    <Button
                      variant="secondary"
                      size="md"
                      className="cc-mobile-settings-hub-btn"
                      onClick={toggleTheme}
                    >
                      {theme === 'dark' ? '切换浅色外观' : '切换深色外观'}
                    </Button>
                  </div>
                </section>
                <section
                  className="cc-mobile-about-section"
                  aria-label="关于与反馈"
                  data-testid="mobile-about-section"
                >
                  <h3 className="cc-mobile-settings-hub-title">关于与反馈</h3>
                  <QuietContactFooter noSafeAreaBottom />
                </section>
              </div>
            ) : activeTask && !mobileTaskDetailOpen ? (
              <MobileSessionsRootView
                hosts={hosts}
                activeHost={activeHost}
                snapshotsByHost={snapshotsByHost}
                unmutedCountByHost={unmutedInboxByHost}
                projects={activeProjects}
                tasks={activeTasks}
                activeProjectId={activeProjectId}
                activeTaskId={activeTask.taskId}
                onSelectHost={(hostId) => {
                  void handleSelectHost(hostId);
                }}
                onOpenDiagnostics={() => setHostPopoverOpen(true)}
                onPairNewHost={() => setWizardOpen(true)}
                onSelectTask={handleSelectTask}
                onOpenProjectsDrawer={() => setMobileProjectsOpen(true)}
                onOpenCreateTask={handleOpenCreateTask}
              />
            ) : (
              streamWorkspaceColumn
            )
          ) : desktopMainView === 'kanban' ? (
            <GlobalKanbanView
              hosts={hosts}
              snapshotsByHost={snapshotsByHost}
              projectsByHost={projectsByHost}
              tasksByHost={tasksByHost}
              offlineQueueByHost={queueByHost}
              quotasByHost={quotasByHost}
              settingsByHost={settingsByHost}
              isMobile={false}
              onJumpToTask={handleJumpFromKanban}
              onArchiveTask={handleArchiveTask}
              onRevokeOfflineCommand={handleRevokeOfflineItemForHost}
              onOpenGlobalQuotaDashboard={handleOpenGlobalQuotaDashboard}
              onOpenWorktreeGc={handleOpenWorktreeGc}
              onOpenOfflineQueue={(hostId) => {
                if (selectedHostIdRef.current !== hostId) {
                  void handleSelectHost(hostId);
                }
                setMailboxOpen(true);
              }}
            />
          ) : (
            <SplitPane
              storageKey="cc-agent-left-sidebar-w"
              defaultSize={240}
              minSize={180}
              maxSize={360}
              side="left"
              variant="workspace"
              collapsed={sidebarCollapsed}
              primary={projectSidebarNode}
              secondary={streamWorkspaceColumn}
              data-testid="workspace-left-split"
            />
          )
        ) : (
          <>
            {loadError ? (
              <div className="cc-pairing-revoked-wrap">
                <ErrorBanner
                  summary={loadError.summary}
                  hostLabel={loadError.hostId ?? undefined}
                  recoveryLabel={loadError.recovery.label}
                  onRecover={() => {
                    void refreshHostState(selectedHostId);
                  }}
                  data-testid="pairing-load-error-banner"
                />
              </div>
            ) : null}

            {revokedNotice ? (
              <div className="cc-pairing-revoked-wrap">
                <ErrorBanner
                  summary="此设备授权已被宿主机吊销，连接已断开"
                  hostLabel={revokedNotice.hostAlias}
                  recoveryLabel="重新配对宿主机"
                  onRecover={() => {
                    setRevokedNotice(null);
                    setWizardOpen(true);
                  }}
                  data-testid="device-revoked-banner"
                />
              </div>
            ) : null}

            {!isMobile && localAttachError ? (
              <div className="cc-pairing-revoked-wrap">
                <ErrorBanner
                  summary={localAttachError.summary}
                  hostLabel={localAttachError.hostId ?? localDaemon?.hostAlias ?? '本机守护'}
                  data-testid="local-daemon-error-banner"
                  data-error-code={localAttachError.code}
                  actions={
                    <>
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={handleCopyStartDaemonCmd}
                        data-testid="local-daemon-copy-cmd-btn"
                      >
                        {localStartCmdCopied ? '已复制启动命令' : '复制启动命令'}
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={localAttachPhase !== 'idle'}
                        onClick={() => {
                          void handleAttachLocalDaemon();
                        }}
                        data-testid="local-daemon-retry-btn"
                      >
                        立即重连
                      </Button>
                    </>
                  }
                />
              </div>
            ) : null}

            {!isMobile && localDaemon ? (
              <EmptyState
                title="尚未配对宿主机"
                description={`检测到本机 cc-daemon（${localDaemon.hostAlias}）正在运行，可一键毫秒级直连或配对其他远程宿主机。`}
                data-testid="home-empty-state"
                actions={
                  <>
                    <div className="cc-empty-actions-row">
                      <Button
                        variant="primary"
                        size="md"
                        disabled={localAttachPhase !== 'idle'}
                        onClick={() => {
                          void handleAttachLocalDaemon();
                        }}
                        data-testid="local-daemon-attach-btn"
                      >
                        {localAttachPhase === 'inline' || localAttachPhase === 'stalled'
                          ? '正在连接本机守护进程…'
                          : '一键直连本机 cc-daemon（Tier-0 IPC）'}
                      </Button>
                      <Button
                        variant="secondary"
                        size="md"
                        onClick={() => setWizardOpen(true)}
                        data-testid="empty-state-cta"
                      >
                        扫码或输入配对码
                      </Button>
                    </div>
                    {localAttachPhase === 'inline' || localAttachPhase === 'stalled' ? (
                      <div
                        className="cc-empty-inline-status"
                        role="status"
                        data-testid="local-daemon-inline-status"
                      >
                        <span>正在通过本机 Tier-0 IPC 连接 cc-daemon…</span>
                        {localAttachPhase === 'stalled' ? (
                          <Button
                            variant="ghost"
                            size="sm"
                            onClick={handleCancelLocalAttach}
                            data-testid="local-daemon-cancel-btn"
                          >
                            取消直连
                          </Button>
                        ) : null}
                      </div>
                    ) : null}
                  </>
                }
              />
            ) : (
              <EmptyState
                title="尚未配对宿主机"
                description="在宿主机运行 cc-daemon pair 后扫码或输入 8 位短码即可建立零知识加密连接。"
                actionLabel="配对第一台宿主机"
                onAction={() => setWizardOpen(true)}
                data-testid="home-empty-state"
              />
            )}
          </>
        )}
      </main>

      {(() => {
        const hasMobileRootTabBar = Boolean(
          isMobile &&
            activeHost &&
            (mobileRootTab !== 'sessions' || !activeTask || !mobileTaskDetailOpen),
        );
        const hideShellFooter =
          showSidebarAnchoredFooter ||
          Boolean(
            isMobile &&
              activeHost &&
              (activeProjects.length > 0 ||
                mobileRootTab !== 'sessions' ||
                (activeProject && activeTask && mobileTaskDetailOpen)),
          );
        return (
          <>
            {!hideShellFooter ? (
              <QuietContactFooter noSafeAreaBottom={hasMobileRootTabBar} />
            ) : null}
            {hasMobileRootTabBar ? (
              <MobileRootTabBar
                activeTab={mobileRootTab}
                unmutedInboxCount={totalUnmutedInboxCount}
                onSelectTab={(tab) => {
                  setMobileTaskDetailOpen(false);
                  setMobileRootTab(tab);
                  if (tab === 'inbox') {
                    void handleRefreshUnifiedInbox();
                  } else if (tab === 'quota') {
                    refreshAllHostQuotasInBackground();
                  }
                }}
              />
            ) : null}
          </>
        );
      })()}

      {isMobile ? (
        <ResponsiveOverlay
          open={mobileProjectsOpen && Boolean(activeHost)}
          onClose={() => setMobileProjectsOpen(false)}
          title="项目列表"
          altitude="overlay"
          desktopVariant="modal"
          data-testid="mobile-projects-drawer"
        >
          {activeHost && hosts.length >= 1 ? (
            <div className="cc-mobile-drawer-host-bar">
              <MultiHostSwitcher
                hosts={hosts}
                activeHostId={activeHost.hostId}
                snapshotsByHost={snapshotsByHost}
                unmutedCountByHost={unmutedInboxByHost}
                onSelectHost={(hostId) => {
                  void handleSelectHost(hostId);
                }}
                onOpenDiagnostics={() => {
                  setMobileProjectsOpen(false);
                  setHostPopoverOpen(true);
                }}
                onPairNewHost={() => {
                  setMobileProjectsOpen(false);
                  setWizardOpen(true);
                }}
                isMobile
              />
            </div>
          ) : null}
          {projectSidebarNode}
        </ResponsiveOverlay>
      ) : null}

      {isNarrowDesktop && contextInspectorNode ? (
        <ResponsiveOverlay
          open={narrowInspectorDrawerOpen}
          onClose={() => {
            setActiveDiffEditorDirty(false);
            setNarrowInspectorDrawerOpen(false);
          }}
          title={
            effectiveInspectorTab === 'pty'
              ? '终端 PTY'
              : effectiveInspectorTab === 'team'
                ? '团队与监督'
                : effectiveInspectorTab === 'design'
                  ? '视觉设计稿'
                  : 'Diff 审阅'
          }
          altitude="overlay"
          desktopVariant="drawer"
          isDirty={effectiveInspectorTab === 'diff' && activeDiffEditorDirty}
          dirtyConfirm={{
            message: '当前批注尚未保存，确认放弃？',
            discardLabel: '放弃批注',
            keepLabel: '继续编辑',
          }}
          data-testid="narrow-diff-inspector-drawer"
        >
          <div className="cc-narrow-diff-drawer-body">{contextInspectorNode}</div>
        </ResponsiveOverlay>
      ) : null}

      <ClosedMemoAddProjectOverlay
        open={addProjectOpen}
        onClose={() => setAddProjectOpen(false)}
        host={activeHost}
        snapshot={activeSnapshot}
        effectiveSettings={activeSettings}
        existingProjects={activeProjects}
        initialMode={addProjectInit.initialMode}
        initialCloneUrl={addProjectInit.initialCloneUrl}
        initialTargetDir={addProjectInit.initialTargetDir}
        onPreflightPath={handlePreflightProjectPath}
        onPickLocalDirectory={bridge.pickHostLocalDirectory ? handlePickLocalDirectory : undefined}
        onRegisterProject={handleRegisterProject}
        onStartClone={handleStartCloneProject}
        onJumpToExistingProject={(projectId) => {
          handleSelectProject(projectId);
          if (isMobileRef.current) {
            setMobileProjectsOpen(true);
          } else if (sidebarCollapsed) {
            setSidebarCollapsed(false);
            try {
              localStorage.setItem(SIDEBAR_COLLAPSED_KEY, 'false');
            } catch {
              // Ignore storage errors
            }
          }
        }}
        onOpenOfflineQueue={() => {
          setAddProjectOpen(false);
          setMailboxOpen(true);
        }}
        onOpenV1Import={() => {
          setAddProjectOpen(false);
          setV1ImportOpen(true);
        }}
      />

      <ClosedMemoV1ProjectImportOverlay
        open={v1ImportOpen && Boolean(activeHost)}
        onClose={() => setV1ImportOpen(false)}
        host={activeHost}
        snapshot={activeSnapshot}
        onPreviewManifest={handlePreviewV1ProjectImport}
        onImportProjects={handleImportV1Projects}
        onOpenUpgradeGuide={() => {
          setV1ImportOpen(false);
          setUpgradeGuideOpen(true);
        }}
      />

      <ClosedMemoProjectSettingsOverlay
        open={Boolean(settingsProjectId && settingsProject)}
        onClose={() => setSettingsProjectId(null)}
        host={activeHost}
        snapshot={activeSnapshot}
        effectiveSettings={activeSettings}
        doctorReport={activeDoctor}
        project={settingsProject}
        onSaveProjectSettings={handleSaveProjectSettings}
        onOpenOfflineQueue={() => {
          setSettingsProjectId(null);
          setMailboxOpen(true);
        }}
      />

      <ClosedMemoCreateTaskOverlay
        open={Boolean(createTaskProjectId && createTaskProject)}
        onClose={() => {
          setCreateTaskProjectId(null);
          setCarriedDraftText(null);
        }}
        host={activeHost}
        snapshot={activeSnapshot}
        project={createTaskProject}
        effectiveSettings={activeSettings}
        doctorReport={activeDoctor}
        existingTasks={activeTasks}
        teamTemplates={activeTeamTemplates}
        carriedDraftText={carriedDraftText}
        onCreateTask={handleCreateTask}
        onOpenOfflineQueue={() => {
          setCreateTaskProjectId(null);
          setCarriedDraftText(null);
          setMailboxOpen(true);
        }}
        onOpenHostDoctor={() => handleOpenDoctorSettings('doctor')}
      />

      {activeHost && activeTask ? (
        <ClosedMemoGoalContractOverlay
          key={`${activeHost.hostId}:${activeTask.taskId}`}
          open={goalOverlayOpen}
          onClose={() => setGoalOverlayOpen(false)}
          task={activeTask}
          hostAlias={activeHost.alias}
          isOffline={
            activeSnapshot?.routeTier === 'offline' || activeSnapshot?.phase === 'offline'
          }
          isMobile={isMobile}
          restoredDraftJson={restoredGoalDraftJson}
          onConsumeRestoredDraft={() => setRestoredGoalDraftJson(null)}
          onSubmitAction={async (action, opts) => {
            const resetEpochAtStart = workspaceResetEpochRef.current;
            const res = await bridge.sendCommand(
              activeHost.hostId,
              {
                type: 'control_goal',
                task_id: activeTask.taskId,
                action,
              },
              opts,
            );
            if (
              workspaceResetEpochRef.current === resetEpochAtStart &&
              res.queuedOffline &&
              (action.action === 'arm' || action.action === 'update')
            ) {
              queuedGoalDraftByCmdIdRef.current.set(res.clientCmdId, {
                hostId: activeHost.hostId,
                taskId: activeTask.taskId,
                contractJson: action.contract_json,
              });
            }
            return res;
          }}
        />
      ) : null}

      {activeHost && activeProject && activeTask ? (
        <ClosedMemoTaskDisposalOverlay
          open={disposalOpen}
          onClose={handleCloseDisposeTask}
          hostId={activeHost.hostId}
          hostAlias={activeHost.alias}
          project={activeProject}
          task={activeTask}
          isOffline={
            activeSnapshot?.routeTier === 'offline' || activeSnapshot?.phase === 'offline'
          }
          isMobile={isMobile}
          streamRunning={activeStreamRunning}
          diffChangedFileCount={activeDiffFileCount}
          onOpenHostDoctor={handleOpenHostDoctorModal}
          onDispatchConflictResolutionTurn={handleDispatchConflictResolutionTurn}
        />
      ) : null}

      {activeHost ? (
        <ClosedMemoExternalSessionPreviewOverlay
          open={Boolean(previewExternalSession)}
          hostId={activeHost.hostId}
          hostAlias={activeHost.alias}
          session={previewExternalSession}
          isOffline={
            activeSnapshot?.routeTier === 'offline' || activeSnapshot?.phase === 'offline'
          }
          onClose={() => setPreviewExternalSession(null)}
          onReconnectHost={() => {
            void handleReconnectNow();
          }}
          onLockStateUpdated={handleExternalLockStateUpdated}
          onTakeoverSucceeded={handleExternalTakeoverSucceeded}
          onJumpToTakenOverTask={handleJumpToTakenOverTask}
        />
      ) : null}

      <ClosedMemoPairingWizardOverlay open={wizardOpen} onClose={() => setWizardOpen(false)} />

      <ClosedMemoAuthorizedDevicesOverlay
        open={devicesOpen}
        onClose={() => setDevicesOpen(false)}
        host={activeHost}
        clients={clients}
        revokingPubkeys={revokingPubkeys}
        revokeError={revokeError}
        onRecoverError={handleRecoverRevokeError}
        onRevoke={(client) => {
          void handleRevokeDevice(client);
        }}
        onPairNewDevice={() => setWizardOpen(true)}
      />

      <ClosedMemoConnectionDiagnosticsOverlay
        open={hostPopoverOpen}
        onClose={() => setHostPopoverOpen(false)}
        anchorRef={hostSwitcherRef}
        hosts={hosts}
        activeHost={activeHost}
        snapshot={activeSnapshot}
        reconnecting={reconnecting}
        probingLan={probingLan}
        lanProbeFeedback={lanProbeFeedback}
        onSelectHost={(hostId) => {
          setLanProbeFeedback(null);
          void handleSelectHost(hostId);
        }}
        onReconnectNow={() => {
          void handleReconnectNow();
        }}
        onProbeLanDirect={
          bridge.probeLanDirect
            ? () => {
                void handleProbeLanDirect();
              }
            : undefined
        }
        onOpenOfflineQueue={() => setMailboxOpen(true)}
        onPairNewDevice={() => setWizardOpen(true)}
        localDaemon={
          !isMobile &&
          localDaemon &&
          !hosts.some((h) => h.hostId === localDaemon.hostId)
            ? localDaemon
            : null
        }
        localDaemonAttachPhase={localAttachPhase}
        onAttachLocalDaemon={
          !isMobile && bridge.attachLocalDaemon
            ? () => {
                void handleAttachLocalDaemon();
              }
            : undefined
        }
      />

      <ClosedMemoOfflineMailboxOverlay
        open={mailboxOpen}
        onClose={() => setMailboxOpen(false)}
        snapshot={activeSnapshot}
        items={activeQueue}
        revokingIds={revokingOfflineIds}
        consumedNotice={consumedNotice}
        actionError={connectionActionError}
        onDismissConsumedNotice={() => setConsumedNotice(null)}
        onRecoverActionError={() => {
          setConnectionActionError(null);
          void handleReconnectNow();
        }}
        onRevokeItem={(cmdId) => {
          void handleRevokeOfflineItem(cmdId);
        }}
      />

      <ClosedMemoUpgradeGuideOverlay
        open={upgradeGuideOpen}
        onClose={() => setUpgradeGuideOpen(false)}
        snapshot={activeSnapshot}
      />

      <ClosedMemoHostDoctorSettingsOverlay
        open={settingsOpen}
        onClose={() => setSettingsOpen(false)}
        host={activeHost}
        snapshot={activeSnapshot}
        doctorReport={activeDoctor}
        doctorLoading={doctorLoading}
        doctorError={doctorError}
        effectiveSettings={activeSettings}
        settingsLoading={settingsLoading}
        settingsLoadError={settingsLoadError}
        initialTab={settingsInitialTab}
        initialFocusSection={settingsFocusSection}
        focusSectionSeq={settingsFocusSeq}
        onRunDoctor={handleRunHostDoctor}
        onRetryLoadDoctor={() => {
          if (activeHost) refreshDoctorForHost(activeHost.hostId);
        }}
        onRetryLoadSettings={() => {
          if (activeHost) refreshSettingsForHost(activeHost.hostId);
        }}
        onSaveHostSettings={handleSaveHostSettings}
        teamTemplates={activeTeamTemplates}
        teamTemplatesLoading={teamTemplatesLoading}
        teamTemplatesError={teamTemplatesError}
        onRetryLoadTeamTemplates={() => {
          if (activeHost) {
            void refreshTeamTemplatesForHost(activeHost.hostId);
          }
        }}
        onUpsertTeamTemplate={handleUpsertTeamTemplate}
        onDeleteTeamTemplate={handleDeleteTeamTemplate}
        onOpenOfflineQueue={() => {
          setSettingsOpen(false);
          setMailboxOpen(true);
        }}
        onOpenWorktreeGc={() => {
          handleOpenWorktreeGc(activeHost?.hostId);
        }}
        securityReport={activeSecurityPosture}
        securityLoading={securityLoading}
        securityError={securityError}
        onRunSecurityAudit={handleRunSecurityAudit}
        onTightenDataDirPermissions={handleTightenDataDirPermissions}
        onOpenAuthorizedDevices={() => {
          setSettingsOpen(false);
          setDevicesOpen(true);
        }}
        onOpenUpgradeGuide={() => {
          setSettingsOpen(false);
          setUpgradeGuideOpen(true);
        }}
        burnInReport={activeBurnInReport}
        burnInLoading={burnInLoading}
        burnInError={burnInError}
        onRefreshBurnInReport={handleRefreshBurnInReport}
        onRecordCutoverSignOff={handleRecordCutoverSignOff}
        onOpenV1Import={() => {
          setSettingsOpen(false);
          setV1ImportOpen(true);
        }}
        biometricConfig={biometricConfig}
        onChangeBiometricConfig={handleChangeBiometricConfig}
        onTriggerBiometricLockNow={handleLockAppNow}
      />

      <ClosedMemoGlobalQuotaDashboard
        open={globalQuotaOpen && !isMobile && Boolean(activeHost)}
        mode="modal"
        onClose={() => setGlobalQuotaOpen(false)}
        hosts={hosts}
        snapshotsByHost={snapshotsByHost}
        quotasByHost={quotasByHost}
        settingsByHost={settingsByHost}
        onOpenHostSettings={handleOpenHostSettingsForHost}
        onOpenWorktreeGc={handleOpenWorktreeGc}
      />

      <ClosedMemoWorktreeGcOverlay
        open={worktreeGcOpen && Boolean(activeHost)}
        onClose={() => setWorktreeGcOpen(false)}
        hosts={hosts}
        initialHostId={worktreeGcHostId ?? activeHost?.hostId ?? null}
        snapshotsByHost={snapshotsByHost}
        lastExecutionSummaryByHost={lastGcSummaryByHost}
        onClearExecutionSummary={handleClearGcSummary}
        onPreviewWorktreeGc={handlePreviewWorktreeGc}
        onExecuteWorktreeGc={handleExecuteWorktreeGc}
      />

      <ClosedMemoCronAutomationOverlay
        open={cronOverlayOpen && Boolean(activeHost)}
        onClose={() => setCronOverlayOpen(false)}
        host={activeHost}
        snapshot={activeSnapshot}
        projects={activeProjects}
        tasks={activeTasks}
        teamTemplates={activeTeamTemplates}
        effectiveSettings={activeSettings}
        doctorReport={activeDoctor}
        cronJobs={activeCronJobs}
        cronJobsLoading={cronJobsLoading}
        offlineQueueItems={activeQueue}
        onRefreshCronJobs={handleRefreshCronJobs}
        onRevokeOfflineCommand={handleRevokeOfflineItem}
        onJumpToTask={handleJumpToCronTask}
      />

      <ClosedMemoSelfEvolutionMemoryOverlay
        open={memoryOverlayOpen && Boolean(activeHost)}
        onClose={() => setMemoryOverlayOpen(false)}
        bridge={bridge}
        host={activeHost}
        pairedHosts={hosts}
        connectionSnapshot={activeSnapshot}
        activeProjectId={activeProject?.projectId ?? null}
        activeTaskId={activeTask?.taskId ?? null}
        initialSnapshot={activeSelfEvolution}
        onSnapshotChange={handleSelfEvolutionSnapshotChange}
      />

      <ClosedMemoProjectOptimizationOverlay
        open={optimizerOverlayOpen && Boolean(activeHost)}
        onClose={() => setOptimizerOverlayOpen(false)}
        bridge={bridge}
        host={activeHost}
        projects={activeProjects}
        initialProjectId={
          optimizerFocusTarget.projectId ?? activeProject?.projectId ?? activeProjects[0]?.projectId ?? null
        }
        initialRunId={optimizerFocusTarget.runId}
        connectionSnapshot={activeSnapshot}
        pendingApprovals={activeHost ? (pendingApprovalsByHost[activeHost.hostId] ?? []) : []}
        offlineQueueItems={activeQueue}
        initialSnapshot={
          activeHost && (optimizerFocusTarget.projectId ?? activeProject?.projectId ?? activeProjects[0]?.projectId)
            ? (optimizationByHostProject[
                `${activeHost.hostId}:${optimizerFocusTarget.projectId ?? activeProject?.projectId ?? activeProjects[0]?.projectId}`
              ] ?? null)
            : null
        }
        onSnapshotChange={handleOptimizationSnapshotChange}
        onRevokeOfflineCommand={handleRevokeOfflineItem}
        isMobile={isMobile}
      />

      <UnifiedInboxOverlay
        open={inboxOverlayOpen && !isMobile && Boolean(activeHost)}
        mode="modal"
        onClose={() => setInboxOverlayOpen(false)}
        hosts={hosts}
        activeHostId={activeHost?.hostId ?? null}
        snapshotsByHost={snapshotsByHost}
        settingsByHost={settingsByHost}
        items={unifiedInboxItems}
        tasksByHost={tasksByHost}
        offlineQueueByHost={queueByHost}
        loading={inboxLoading}
        loadError={inboxLoadError}
        onRefreshInbox={handleRefreshUnifiedInbox}
        onDecideItem={handleDecideInboxItem}
        onSetTaskMute={handleSetTaskMute}
        onRevokeOfflineCommand={handleRevokeOfflineItemForHost}
        onJumpToTask={handleJumpToInboxTask}
        onOpenDndSettings={handleOpenDndSettingsForHost}
        onOpenOfflineQueue={(hostId) => {
          setInboxOverlayOpen(false);
          if (selectedHostIdRef.current !== hostId) {
            void handleSelectHost(hostId);
          }
          setMailboxOpen(true);
        }}
        optimizationProposals={optimizationProposals}
        settledOptimizationNotices={settledOptimizationNotices}
        onDismissSettledOptimizationNotice={(runId) =>
          setSettledOptimizationNotices((prev) => prev.filter((n) => n.runId !== runId))
        }
        onApproveOptimizationProposal={handleApproveOptimizationProposal}
        onDiscardOptimizationProposal={handleDiscardOptimizationProposal}
        onLoadOptimizationDiff={handleLoadOptimizationDiff}
        onOpenOptimizerConsole={handleOpenOptimizerFromInbox}
        isMobile={false}
      />

      <ClosedMemoGlobalCommandPalette
        open={commandPaletteOpen && Boolean(activeHost)}
        onClose={() => setCommandPaletteOpen(false)}
        hosts={hosts}
        activeHostId={activeHost?.hostId ?? null}
        snapshotsByHost={snapshotsByHost}
        desktopMainView={desktopMainView}
        isMobile={isMobile}
        theme={theme}
        unmutedInboxCount={totalUnmutedInboxCount}
        quickApprovalCount={quickApprovalQueue.length}
        onSearchGlobal={handleSearchGlobal}
        onExecuteCommand={handleExecutePaletteCommand}
        onJumpToSearchHit={handleJumpToSearchHit}
      />

      {!isMobile ? (
        <ClosedMemoQuickApprovalFloatingOverlay
          open={quickApprovalOpen && Boolean(activeHost)}
          onClose={() => setQuickApprovalOpen(false)}
          hosts={hosts}
          snapshotsByHost={snapshotsByHost}
          inboxItems={unifiedInboxItems}
          pendingApprovalsByHost={pendingApprovalsByHost}
          onSubmitApproval={handleQuickApprovalSubmit}
          onRevokeOfflineCommand={handleRevokeOfflineItemForHost}
          onOpenUpgradeGuide={(hostId) => {
            setQuickApprovalOpen(false);
            if (selectedHostIdRef.current !== hostId) {
              void handleSelectHost(hostId);
            }
            setUpgradeGuideOpen(true);
          }}
        />
      ) : null}
    </div>
  );
}
