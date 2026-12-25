import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AppError,
  BurnInCutoverReport,
  DisposalPolicy,
  EffectiveSettings,
  EffortLevel,
  EquivalenceGroup,
  HarnessKind,
  HostConnectionSnapshot,
  HostDoctorReport,
  HostSummary,
  HostToolKind,
  HostToolProbeItem,
  PermissionLevel,
  SecurityPostureReport,
} from '../../bridge/generated';
import {
  DEFAULT_QUOTA_WARNING_PCT,
  clampEffortForHarness,
  cloneBuiltinEquivalenceGroups,
} from '../quota/quotaResolution';
import {
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  MiddleTruncate,
  ResponsiveOverlay,
  Skeleton,
  TextField,
  useTheme,
  type ExternalIdeKind,
  type ThemePreference,
} from '../../design-system';
import type { TeamTemplateDto } from '../../bridge/generated';
import {
  TeamTemplatesSettingsPane,
  readTeamTemplateDraftStorage,
  writeTeamTemplateDraftStorage,
} from '../team';
import {
  BiometricLockSettingsSection,
  readBiometricLockConfig,
  writeBiometricLockConfig,
  type BiometricLockConfig,
} from '../security';
import { SecurityPostureSection } from './SecurityPostureSection';
import { CutoverReadinessPanel } from '../cutover';
import {
  buildHostSettingsPatch,
  effectiveSettingsToForm,
  getFirstDirtySettingKey,
  mergeLocalDraftOntoRemote,
  validateHostSettingsForm,
  type HostSettingsFieldKey,
  type HostSettingsFormState,
} from './settingsValidation';
import './HostDoctorSettings.css';

export type SettingsTabKey = 'doctor' | 'security' | 'cutover' | 'settings' | 'team_templates';

export interface HostDoctorSettingsOverlayProps {
  open: boolean;
  onClose: () => void;
  host: HostSummary | null;
  snapshot: HostConnectionSnapshot | null;
  doctorReport: HostDoctorReport | null;
  doctorLoading: boolean;
  doctorError: AppError | null;
  effectiveSettings: EffectiveSettings | null;
  settingsLoading: boolean;
  settingsLoadError?: AppError | null;
  initialTab?: SettingsTabKey;
  initialFocusSection?: 'dnd' | null;
  focusSectionSeq?: number;
  onRunDoctor: () => Promise<void>;
  onRetryLoadDoctor?: () => void;
  onRetryLoadSettings?: () => void;
  onSaveHostSettings: (
    patchJson: string,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean; effectiveSettings?: EffectiveSettings }>;
  onOpenOfflineQueue: () => void;
  onOpenWorktreeGc?: () => void;
  /** Optional S-33 Host Security Posture props (`S-33` §二/§三/§五). */
  securityReport?: SecurityPostureReport | null;
  securityLoading?: boolean;
  securityError?: AppError | null;
  onRunSecurityAudit?: () => Promise<SecurityPostureReport | void>;
  onTightenDataDirPermissions?: () => Promise<SecurityPostureReport | void>;
  onOpenAuthorizedDevices?: () => void;
  onOpenUpgradeGuide?: () => void;
  /** Optional S-34 Shadow Burn-In Telemetry, Cutover Sign-Off & Read-Only v1 Import (`S-34` §五). */
  burnInReport?: BurnInCutoverReport | null;
  burnInLoading?: boolean;
  burnInError?: AppError | null;
  onRefreshBurnInReport?: () => Promise<BurnInCutoverReport | void>;
  onRecordCutoverSignOff?: (
    checklistDigestBlake3: string,
    note: string | null,
  ) => Promise<BurnInCutoverReport | void>;
  onOpenV1Import?: () => void;
  /** Optional S-32 Client-Local biometric lock settings wiring (falls back to localStorage if omitted). */
  biometricConfig?: BiometricLockConfig;
  onChangeBiometricConfig?: (next: BiometricLockConfig) => void;
  onTriggerBiometricLockNow?: () => void;
  /** Optional S-25 Team Templates management props (optional for backward compatibility with older unit tests). */
  teamTemplates?: readonly TeamTemplateDto[];
  teamTemplatesLoading?: boolean;
  teamTemplatesError?: AppError | null;
  onRetryLoadTeamTemplates?: () => void;
  onUpsertTeamTemplate?: (
    template: TeamTemplateDto,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean; templates?: TeamTemplateDto[] }>;
  onDeleteTeamTemplate?: (
    templateId: string,
    options?: { preferOfflineMailbox?: boolean },
  ) => Promise<{ queuedOffline: boolean; templates?: TeamTemplateDto[] }>;
}

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';
const INLINE_PHASE_DELAY_MS = 150;
const STALLED_ESCAPE_DELAY_MS = 5_000;
const PREFLIGHT_DEBOUNCE_MS = 200;

const TOOL_LABELS: Record<HostToolKind, string> = {
  claude: 'Claude Code',
  codex: 'Codex CLI',
  agy: 'Antigravity (AGY)',
  droid: 'Factory Droid',
  git: 'Git',
  gh: 'GitHub CLI (gh)',
};

const HARNESS_OPTIONS: ReadonlyArray<{ value: HarnessKind; label: string }> = [
  { value: 'claude', label: 'Claude Code' },
  { value: 'codex', label: 'Codex' },
  { value: 'agy', label: 'AGY' },
  { value: 'droid', label: 'Droid' },
];

const EFFORT_OPTIONS: ReadonlyArray<{ value: EffortLevel; label: string }> = [
  { value: 'low', label: 'Low' },
  { value: 'medium', label: 'Medium' },
  { value: 'high', label: 'High' },
  { value: 'xhigh', label: 'XHigh' },
  { value: 'max', label: 'Max' },
];

const PERMISSION_OPTIONS: ReadonlyArray<{ value: PermissionLevel; label: string }> = [
  { value: 'read_only', label: '只读' },
  { value: 'supervised', label: '监督审批' },
  { value: 'full_auto', label: '全自动' },
];

const DISPOSAL_OPTIONS: ReadonlyArray<{ value: DisposalPolicy; label: string }> = [
  { value: 'create_pr', label: '创建 PR' },
  { value: 'merge', label: '仅合并' },
  { value: 'merge_and_push', label: '合并并推送' },
  { value: 'merge_push_deploy', label: '合并推送并部署' },
  { value: 'keep_worktree', label: '保留 Worktree' },
];

const THEME_PREF_OPTIONS: ReadonlyArray<{ value: ThemePreference; label: string }> = [
  { value: 'system', label: '跟随系统' },
  { value: 'dark', label: '暗色' },
  { value: 'light', label: '浅色' },
];

const EXTERNAL_IDE_OPTIONS: ReadonlyArray<{ value: ExternalIdeKind; label: string }> = [
  { value: 'zed', label: 'Zed' },
  { value: 'cursor', label: 'Cursor' },
  { value: 'vscode', label: 'VS Code' },
];

function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export function parseDoctorTools(toolsJson: string | undefined): HostToolProbeItem[] {
  if (!toolsJson) return [];
  try {
    const parsed = JSON.parse(toolsJson) as unknown;
    return Array.isArray(parsed) ? (parsed as HostToolProbeItem[]) : [];
  } catch {
    return [];
  }
}

/**
 * Returns true when the topbar warning dot (`--status-warning`) should be lit (`S-07` metadata):
 * `git` is uninstalled OR none of the four CLI Harnesses are installed & auth-ready.
 */
export function hasDoctorEnvironmentWarning(report: HostDoctorReport | null): boolean {
  if (!report || report.checkedAtMs === 0) return false;
  const items = parseDoctorTools(report.toolsJson);
  if (items.length === 0) return false;
  const git = items.find((i) => i.tool === 'git');
  if (git && !git.installed) return true;
  const harnesses = items.filter(
    (i) => i.tool === 'claude' || i.tool === 'codex' || i.tool === 'agy' || i.tool === 'droid',
  );
  if (harnesses.length === 0) return false;
  return !harnesses.some((h) => h.installed && h.authState === 'ready');
}

export function formatToolVersion(version: string | null): string {
  if (!version) return '未检测到版本';
  return /^\d/.test(version) ? `v${version}` : version;
}

function formatCheckedAt(tsMs: number): string {
  if (!tsMs) return '尚未检测';
  try {
    return new Date(tsMs).toLocaleTimeString('zh-CN', {
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
      hour12: false,
    });
  } catch {
    return String(tsMs);
  }
}

async function copyTextWithFallback(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fallback below
    }
  }
  if (typeof document === 'undefined') return false;
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', 'true');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

function detectMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
}

function makeDefaultForm(): HostSettingsFormState {
  return {
    relayUrl: '',
    managedCloneRoot: '~/.cc-agent-rs/repos',
    harness: 'claude',
    modelId: 'claude-sonnet-4-6',
    effort: 'high',
    permissionLevel: 'supervised',
    disposalPolicy: 'create_pr',
    dndStartHhmm: '',
    dndEndHhmm: '',
    dndTimezone: '',
    quotaWarningPct: String(DEFAULT_QUOTA_WARNING_PCT),
    equivalenceGroups: cloneBuiltinEquivalenceGroups(),
  };
}

export function HostDoctorSettingsOverlay({
  open,
  onClose,
  host,
  snapshot,
  doctorReport,
  doctorLoading,
  doctorError,
  effectiveSettings,
  settingsLoading,
  settingsLoadError = null,
  initialTab = 'doctor',
  initialFocusSection = null,
  focusSectionSeq = 0,
  onRunDoctor,
  onRetryLoadDoctor,
  onRetryLoadSettings,
  onSaveHostSettings,
  onOpenOfflineQueue,
  onOpenWorktreeGc,
  securityReport = null,
  securityLoading = false,
  securityError = null,
  onRunSecurityAudit,
  onTightenDataDirPermissions,
  onOpenAuthorizedDevices,
  onOpenUpgradeGuide,
  burnInReport = null,
  burnInLoading = false,
  burnInError = null,
  onRefreshBurnInReport,
  onRecordCutoverSignOff,
  onOpenV1Import,
  biometricConfig: externalBiometricConfig,
  onChangeBiometricConfig,
  onTriggerBiometricLockNow,
  teamTemplates = [],
  teamTemplatesLoading = false,
  teamTemplatesError = null,
  onRetryLoadTeamTemplates,
  onUpsertTeamTemplate,
  onDeleteTeamTemplate,
}: HostDoctorSettingsOverlayProps) {
  const {
    themePreference,
    setThemePreference,
    codeLigatures,
    setCodeLigatures,
    externalIde,
    setExternalIde,
    preferenceNotice,
    clearPreferenceNotice,
  } = useTheme();

  const [activeTab, setActiveTab] = useState<SettingsTabKey>(initialTab);
  const [teamTemplatesDirty, setTeamTemplatesDirty] = useState<boolean>(() =>
    Boolean(host?.hostId && readTeamTemplateDraftStorage(host.hostId)),
  );
  const [isMobile, setIsMobile] = useState<boolean>(detectMobileViewport);
  const [localBiometricConfig, setLocalBiometricConfig] = useState<BiometricLockConfig>(
    readBiometricLockConfig,
  );
  const effectiveBiometricConfig = externalBiometricConfig ?? localBiometricConfig;
  const handleChangeBiometricConfig = useCallback(
    (next: BiometricLockConfig) => {
      if (onChangeBiometricConfig) {
        onChangeBiometricConfig(next);
      } else {
        writeBiometricLockConfig(next);
        setLocalBiometricConfig(next);
      }
    },
    [onChangeBiometricConfig],
  );
  const settingsRootRef = useRef<HTMLDivElement | null>(null);

  // Per-hostId dirty draft retention (`S-07` §4.1, `HV-03`)
  const draftsByHostRef = useRef<Record<string, HostSettingsFormState>>({});
  const [baselineForm, setBaselineForm] = useState<HostSettingsFormState>(() =>
    effectiveSettings ? effectiveSettingsToForm(effectiveSettings) : makeDefaultForm(),
  );
  const [form, setForm] = useState<HostSettingsFormState>(() =>
    effectiveSettings ? effectiveSettingsToForm(effectiveSettings) : makeDefaultForm(),
  );
  const [debouncedForm, setDebouncedForm] = useState<HostSettingsFormState>(form);
  const baselineFormRef = useRef(baselineForm);
  baselineFormRef.current = baselineForm;
  const hostIdRef = useRef<string | null>(host?.hostId ?? null);
  hostIdRef.current = host?.hostId ?? null;

  // Multi-device concurrent settings update notice (`S-07` §4.2, `I-02`)
  const [remotePendingSettings, setRemotePendingSettings] = useState<EffectiveSettings | null>(
    null,
  );
  const lastAppliedSettingsRef = useRef<EffectiveSettings | null>(effectiveSettings);
  const lastHostIdRef = useRef<string | null>(host?.hostId ?? null);
  const submittedFormRef = useRef<HostSettingsFormState | null>(null);

  // Async state machines for Doctor re-check & Host SSoT save (`Q2` 3-tier envelope)
  const [doctorPhase, setDoctorPhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [doctorLocalError, setDoctorLocalError] = useState<AppError | null>(null);
  const doctorRunSeqRef = useRef(0);
  const prevDoctorStampRef = useRef<string>(
    `${host?.hostId ?? ''}:${doctorReport?.checkedAtMs ?? 0}:${doctorReport?.toolsJson ?? ''}`,
  );

  const [savePhase, setSavePhase] = useState<'idle' | 'silent' | 'inline' | 'stalled'>('idle');
  const [saveError, setSaveError] = useState<AppError | null>(null);
  const [saveSuccessNotice, setSaveSuccessNotice] = useState<string | null>(null);
  const [offlineQueuedNotice, setOfflineQueuedNotice] = useState(false);
  const saveRunSeqRef = useRef(0);

  const [copiedTool, setCopiedTool] = useState<HostToolKind | null>(null);
  const [manualCopyFallback, setManualCopyFallback] = useState<{
    tool: HostToolKind;
    command: string;
  } | null>(null);
  const manualCopyInputRef = useRef<HTMLInputElement | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  // Field input refs for `[定位错误字段]` recovery action (`S-07` §二 & §五)
  const relayUrlInputRef = useRef<HTMLInputElement | null>(null);
  const cloneRootInputRef = useRef<HTMLInputElement | null>(null);
  const modelIdInputRef = useRef<HTMLInputElement | null>(null);
  const dndStartInputRef = useRef<HTMLInputElement | null>(null);
  const dndEndInputRef = useRef<HTMLInputElement | null>(null);
  const dndTimezoneInputRef = useRef<HTMLInputElement | null>(null);
  const dndSectionRef = useRef<HTMLDivElement | null>(null);
  const quotaWarningInputRef = useRef<HTMLInputElement | null>(null);

  // S-20 custom EquivalenceGroup inline add-member draft controls (reset on host switch & close)
  const [newMemberHarnessByGroup, setNewMemberHarnessByGroup] = useState<
    Record<string, HarnessKind>
  >({});
  const [newMemberModelByGroup, setNewMemberModelByGroup] = useState<Record<string, string>>({});
  const [newMemberEffortByGroup, setNewMemberEffortByGroup] = useState<Record<string, EffortLevel>>(
    {},
  );

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia(MOBILE_MEDIA_QUERY);
    const onChange = () => setIsMobile(mq.matches);
    onChange();
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  useEffect(() => {
    if (open) {
      setActiveTab(initialTab);
      setTeamTemplatesDirty(Boolean(host?.hostId && readTeamTemplateDraftStorage(host.hostId)));
      setSaveError(null);
      setDoctorLocalError(null);
      setSaveSuccessNotice(null);
      setManualCopyFallback(null);
    }
  }, [open, initialTab, host?.hostId]);

  // S-29: Scroll/locate the global DND section when opened from Unified Inbox `[调整全局免打扰]`
  useEffect(() => {
    if (!open || activeTab !== 'settings' || settingsLoading || initialFocusSection !== 'dnd') {
      return;
    }
    const timer = window.setTimeout(() => {
      dndSectionRef.current?.scrollIntoView?.({ block: 'center' });
      if (!isMobile) {
        dndStartInputRef.current?.focus();
      }
    }, 0);
    return () => window.clearTimeout(timer);
  }, [open, activeTab, settingsLoading, initialFocusSection, focusSectionSeq, isMobile]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const { patch: currentPatch, isDirty } = useMemo(
    () => buildHostSettingsPatch(baselineForm, form),
    [baselineForm, form],
  );
  const isDirtyRef = useRef(isDirty);
  isDirtyRef.current = isDirty;

  const syncDraftForHost = useCallback(
    (
      targetHostId: string | null,
      nextBaseline: HostSettingsFormState,
      nextForm: HostSettingsFormState,
    ) => {
      if (!targetHostId) return;
      if (buildHostSettingsPatch(nextBaseline, nextForm).isDirty) {
        draftsByHostRef.current[targetHostId] = nextForm;
      } else {
        delete draftsByHostRef.current[targetHostId];
      }
    },
    [],
  );

  // Synchronize host switching and incoming EffectiveSettings (`HV-03`, `I-02`, `S-07` §4.1–§4.2)
  useEffect(() => {
    const hostId = host?.hostId ?? null;
    const switchedHost = lastHostIdRef.current !== hostId;

    if (switchedHost) {
      // Invalidate any in-flight save/doctor run from the previous host (`HV-03`)
      saveRunSeqRef.current += 1;
      doctorRunSeqRef.current += 1;
      submittedFormRef.current = null;
      setSavePhase('idle');
      setDoctorPhase('idle');
      setDoctorLocalError(null);
      setManualCopyFallback(null);

      lastHostIdRef.current = hostId;
      lastAppliedSettingsRef.current = effectiveSettings;
      const nextBaseline = effectiveSettings
        ? effectiveSettingsToForm(effectiveSettings)
        : makeDefaultForm();
      const savedDraft = hostId ? draftsByHostRef.current[hostId] : undefined;
      const nextForm = savedDraft ?? nextBaseline;
      setBaselineForm(nextBaseline);
      setForm(nextForm);
      setDebouncedForm(nextForm);
      setRemotePendingSettings(null);
      setSaveError(null);
      setSaveSuccessNotice(null);
      setOfflineQueuedNotice(false);
      setNewMemberHarnessByGroup({});
      setNewMemberModelByGroup({});
      setNewMemberEffortByGroup({});
      setTeamTemplatesDirty(Boolean(hostId && readTeamTemplateDraftStorage(hostId)));
      return;
    }

    if (!effectiveSettings || !hostId) return;

    const prevApplied = lastAppliedSettingsRef.current;
    // First EffectiveSettings arriving after host switch (transition from null -> loaded)
    if (prevApplied === null) {
      lastAppliedSettingsRef.current = effectiveSettings;
      const nextBaseline = effectiveSettingsToForm(effectiveSettings);
      const savedDraft = draftsByHostRef.current[hostId];
      const nextForm = savedDraft ?? nextBaseline;
      setBaselineForm(nextBaseline);
      setForm(nextForm);
      setDebouncedForm(nextForm);
      setRemotePendingSettings(null);
      return;
    }

    const settingsChanged = JSON.stringify(prevApplied) !== JSON.stringify(effectiveSettings);
    if (!settingsChanged) return;
    lastAppliedSettingsRef.current = effectiveSettings;

    const incomingForm = effectiveSettingsToForm(effectiveSettings);
    const matchesOurInFlightSave =
      submittedFormRef.current !== null &&
      !buildHostSettingsPatch(incomingForm, submittedFormRef.current).isDirty;

    // Converge silently ONLY if form is clean (idle) OR this event matches our own submitted save (`I-02` #1)
    if ((!isDirtyRef.current && savePhase === 'idle') || matchesOurInFlightSave) {
      setBaselineForm(incomingForm);
      setForm(incomingForm);
      setDebouncedForm(incomingForm);
      setRemotePendingSettings(null);
      delete draftsByHostRef.current[hostId];
    } else {
      // Another device updated Host SSoT while user has unsaved edits (including during slow save)
      setRemotePendingSettings(effectiveSettings);
    }
  }, [effectiveSettings, host?.hostId, savePhase]);

  // Auto-converge Doctor wait spinner if HostDoctorUpdated arrives via `since_seq` reconnect catch-up (`I-05` #3)
  useEffect(() => {
    const hostId = host?.hostId ?? '';
    const checkedAt = doctorReport?.checkedAtMs ?? 0;
    const toolsJson = doctorReport?.toolsJson ?? '';
    const stamp = `${hostId}:${checkedAt}:${toolsJson}`;
    const prevStamp = prevDoctorStampRef.current;
    const prevHostId = prevStamp.split(':')[0] ?? '';
    prevDoctorStampRef.current = stamp;

    if (prevHostId === hostId && prevStamp !== stamp && checkedAt > 0 && doctorPhase !== 'idle') {
      doctorRunSeqRef.current += 1;
      setDoctorPhase('idle');
      setDoctorLocalError(null);
    }
  }, [host?.hostId, doctorReport?.checkedAtMs, doctorReport?.toolsJson, doctorPhase]);

  // 200 ms debounced inline preflight validation (`Q4` / `S-07` §三)
  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedForm(form);
    }, PREFLIGHT_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [form]);

  const liveValidation = useMemo(
    () => validateHostSettingsForm(form, doctorReport, baselineForm),
    [form, doctorReport, baselineForm],
  );
  const debouncedValidation = useMemo(
    () => validateHostSettingsForm(debouncedForm, doctorReport, baselineForm),
    [debouncedForm, doctorReport, baselineForm],
  );

  const isOffline = snapshot?.routeTier === 'offline' || snapshot?.phase === 'offline';
  const tools = useMemo(() => parseDoctorTools(doctorReport?.toolsJson), [doctorReport?.toolsJson]);
  const isDoctorEmpty = !doctorLoading && (!doctorReport || (doctorReport.checkedAtMs === 0 && tools.length === 0));

  const updateFields = useCallback(
    (partial: Partial<HostSettingsFormState>) => {
      setSaveError(null);
      setSaveSuccessNotice(null);
      setOfflineQueuedNotice(false);
      setForm((prev) => {
        const nextForm = { ...prev, ...partial };
        syncDraftForHost(hostIdRef.current, baselineFormRef.current, nextForm);
        return nextForm;
      });
    },
    [syncDraftForHost],
  );

  const updateField = useCallback(
    <K extends keyof HostSettingsFormState>(key: K, value: HostSettingsFormState[K]) => {
      updateFields({ [key]: value } as Partial<HostSettingsFormState>);
    },
    [updateFields],
  );

  const focusField = useCallback((field: HostSettingsFieldKey | null) => {
    const map: Record<HostSettingsFieldKey, HTMLInputElement | null> = {
      relayUrl: relayUrlInputRef.current,
      managedCloneRoot: cloneRootInputRef.current,
      modelId: modelIdInputRef.current,
      dndStartHhmm: dndStartInputRef.current,
      dndEndHhmm: dndEndInputRef.current,
      dndTimezone: dndTimezoneInputRef.current,
      quotaWarningPct: quotaWarningInputRef.current,
      equivalenceGroups: quotaWarningInputRef.current,
    };
    const target = field ? map[field] : map.relayUrl;
    target?.focus();
    target?.scrollIntoView?.({ block: 'nearest' });
  }, []);

  const handleKeepEditingDirty = useCallback(() => {
    const hasSettingsDirty =
      isDirty || Object.values(newMemberModelByGroup).some((v) => v.trim().length > 0);
    if (teamTemplatesDirty && (activeTab === 'team_templates' || !hasSettingsDirty)) {
      const focusTemplateInput = () => {
        if (isMobile) return;
        const input = settingsRootRef.current?.querySelector<HTMLElement>(
          '[data-testid="team-template-name-input"]',
        );
        input?.focus();
        input?.scrollIntoView?.({ block: 'nearest' });
      };
      if (activeTab !== 'team_templates') {
        setActiveTab('team_templates');
        window.requestAnimationFrame(focusTemplateInput);
      } else {
        focusTemplateInput();
      }
      return;
    }

    const firstDirty = getFirstDirtySettingKey(baselineForm, form);
    const focusTarget = () => {
      if (!firstDirty) {
        focusField('relayUrl');
        return;
      }
      if (
        firstDirty === 'relayUrl' ||
        firstDirty === 'managedCloneRoot' ||
        firstDirty === 'modelId' ||
        firstDirty === 'dndStartHhmm' ||
        firstDirty === 'dndEndHhmm' ||
        firstDirty === 'dndTimezone' ||
        firstDirty === 'quotaWarningPct' ||
        firstDirty === 'equivalenceGroups'
      ) {
        focusField(firstDirty);
        return;
      }
      const testIdByRadioKey: Record<
        'harness' | 'effort' | 'permissionLevel' | 'disposalPolicy',
        string
      > = {
        harness: `settings-harness-${form.harness}`,
        effort: `settings-effort-${form.effort}`,
        permissionLevel: `settings-perm-${form.permissionLevel}`,
        disposalPolicy: `settings-disposal-${form.disposalPolicy}`,
      };
      const btn = settingsRootRef.current?.querySelector<HTMLElement>(
        `[data-testid="${testIdByRadioKey[firstDirty]}"]`,
      );
      btn?.focus();
      btn?.scrollIntoView?.({ block: 'nearest' });
    };

    if (activeTab !== 'settings') {
      setActiveTab('settings');
      window.requestAnimationFrame(focusTarget);
    } else {
      focusTarget();
    }
  }, [
    activeTab,
    baselineForm,
    form,
    focusField,
    isDirty,
    isMobile,
    newMemberModelByGroup,
    teamTemplatesDirty,
  ]);

  const handleRunDoctor = useCallback(async () => {
    if (isOffline || doctorPhase !== 'idle') return;
    const seq = ++doctorRunSeqRef.current;
    setDoctorLocalError(null);
    setDoctorPhase('silent');

    const inlineTimer = window.setTimeout(() => {
      if (doctorRunSeqRef.current === seq) setDoctorPhase('inline');
    }, INLINE_PHASE_DELAY_MS);
    const stalledTimer = window.setTimeout(() => {
      if (doctorRunSeqRef.current === seq) setDoctorPhase('stalled');
    }, STALLED_ESCAPE_DELAY_MS);

    try {
      await onRunDoctor();
      if (doctorRunSeqRef.current === seq) {
        setDoctorPhase('idle');
      }
    } catch (err) {
      if (doctorRunSeqRef.current === seq) {
        setDoctorPhase('idle');
        setDoctorLocalError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'HOST_DOCTOR_TIMEOUT',
                hostId: host?.alias ?? host?.hostId ?? '目标宿主机',
                harness: null,
                summary: '体检超时，请确认宿主机负载正常',
                recovery: { kind: 'retry_host_doctor', label: '重试体检' },
              },
        );
      }
    } finally {
      window.clearTimeout(inlineTimer);
      window.clearTimeout(stalledTimer);
    }
  }, [isOffline, doctorPhase, onRunDoctor, host?.alias, host?.hostId]);

  const handleCancelDoctorWait = useCallback(() => {
    doctorRunSeqRef.current += 1;
    setDoctorPhase('idle');
  }, []);

  const handleCopyCommand = useCallback(async (tool: HostToolKind, command: string) => {
    const ok = await copyTextWithFallback(command);
    if (!ok) {
      setManualCopyFallback({ tool, command });
      window.requestAnimationFrame(() => {
        manualCopyInputRef.current?.focus();
        manualCopyInputRef.current?.select();
      });
      return;
    }
    setManualCopyFallback(null);
    setCopiedTool(tool);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      setCopiedTool(null);
    }, 1_500);
  }, []);

  const handleSaveSettings = useCallback(
    async (preferOfflineMailbox = false) => {
      if (!host) return;
      // Validate immediately on submit so rapid typing before 200 ms debounce cannot bypass validation
      const immediate = validateHostSettingsForm(form, doctorReport, baselineForm);
      setDebouncedForm(form);
      if (!immediate.valid) {
        focusField(immediate.firstInvalidField);
        return;
      }
      if (!isDirty) return;

      const patchJson = JSON.stringify(currentPatch);
      submittedFormRef.current = form;
      const seq = ++saveRunSeqRef.current;
      setSaveError(null);
      setSaveSuccessNotice(null);
      setOfflineQueuedNotice(false);
      setSavePhase('silent');

      const inlineTimer = window.setTimeout(() => {
        if (saveRunSeqRef.current === seq) setSavePhase('inline');
      }, INLINE_PHASE_DELAY_MS);
      const stalledTimer = window.setTimeout(() => {
        if (saveRunSeqRef.current === seq) setSavePhase('stalled');
      }, STALLED_ESCAPE_DELAY_MS);

      try {
        const result = await onSaveHostSettings(patchJson, { preferOfflineMailbox });
        if (saveRunSeqRef.current !== seq) return;
        setSavePhase('idle');
        submittedFormRef.current = null;
        if (result.queuedOffline) {
          setBaselineForm(form);
          delete draftsByHostRef.current[host.hostId];
          setOfflineQueuedNotice(true);
        } else {
          const reconciled = result.effectiveSettings
            ? effectiveSettingsToForm(result.effectiveSettings)
            : form;
          setBaselineForm(reconciled);
          setForm(reconciled);
          setDebouncedForm(reconciled);
          delete draftsByHostRef.current[host.hostId];
          setRemotePendingSettings(null);
          setSaveSuccessNotice('已保存并同步至已配对设备');
        }
      } catch (err) {
        if (saveRunSeqRef.current !== seq) return;
        setSavePhase('idle');
        submittedFormRef.current = null;
        setSaveError(
          isStructuredAppError(err)
            ? err
            : {
                code: 'INVALID_HOST_SETTINGS',
                hostId: host.alias,
                harness: null,
                summary: '保存设置失败，请检查表单字段后重试',
                recovery: { kind: 'focus_invalid_field', label: '定位错误字段' },
              },
        );
      } finally {
        window.clearTimeout(inlineTimer);
        window.clearTimeout(stalledTimer);
      }
    },
    [host, form, doctorReport, baselineForm, isDirty, currentPatch, onSaveHostSettings, focusField],
  );

  const handleCancelStalledSave = useCallback(() => {
    saveRunSeqRef.current += 1;
    submittedFormRef.current = null;
    setSavePhase('idle');
    // Verbatim draft preserved in `form`!
  }, []);

  const handleQueueStalledSaveOffline = useCallback(() => {
    saveRunSeqRef.current += 1;
    void handleSaveSettings(true);
  }, [handleSaveSettings]);

  const handleAcceptRemoteSettings = useCallback(() => {
    if (!remotePendingSettings || !host) return;
    const next = effectiveSettingsToForm(remotePendingSettings);
    setBaselineForm(next);
    setForm(next);
    setDebouncedForm(next);
    setRemotePendingSettings(null);
    delete draftsByHostRef.current[host.hostId];
  }, [remotePendingSettings, host]);

  const handleKeepLocalDraftOverRemote = useCallback(() => {
    if (!remotePendingSettings || !host) return;
    // Adopt remote untouched fields while preserving only local dirty keys (`I-02` #2)
    const { nextBaseline, nextForm } = mergeLocalDraftOntoRemote(
      baselineForm,
      form,
      remotePendingSettings,
    );
    setBaselineForm(nextBaseline);
    setForm(nextForm);
    setDebouncedForm(nextForm);
    setRemotePendingSettings(null);
    syncDraftForHost(host.hostId, nextBaseline, nextForm);
  }, [remotePendingSettings, host, baselineForm, form, syncDraftForHost]);

  const handleOverlayClose = useCallback(() => {
    // Cancel any in-flight UI wait state and clear discarded draft so reopen reflects SSoT
    doctorRunSeqRef.current += 1;
    saveRunSeqRef.current += 1;
    submittedFormRef.current = null;
    setDoctorPhase('idle');
    setSavePhase('idle');
    if (host) {
      delete draftsByHostRef.current[host.hostId];
      if (teamTemplatesDirty) {
        writeTeamTemplateDraftStorage(host.hostId, null);
      }
    }
    setTeamTemplatesDirty(false);
    setForm(baselineForm);
    setDebouncedForm(baselineForm);
    setRemotePendingSettings(null);
    setSaveError(null);
    setDoctorLocalError(null);
    setManualCopyFallback(null);
    setNewMemberHarnessByGroup({});
    setNewMemberModelByGroup({});
    setNewMemberEffortByGroup({});
    onClose();
  }, [host, baselineForm, onClose, teamTemplatesDirty]);

  const handleConfirmDeleteGroup = useCallback(
    (groupIndex: number) => {
      updateField(
        'equivalenceGroups',
        form.equivalenceGroups.filter((_, i) => i !== groupIndex),
      );
    },
    [form.equivalenceGroups, updateField],
  );

  const handleResetBuiltinOpus55 = useCallback(() => {
    const freshBuiltin = cloneBuiltinEquivalenceGroups()[0]!;
    const hasOpus = form.equivalenceGroups.some(
      (g) => Boolean(g.builtin) || g.id.toLowerCase() === 'opus-5.5',
    );
    const nextGroups = hasOpus
      ? form.equivalenceGroups.map((g) =>
          Boolean(g.builtin) || g.id.toLowerCase() === 'opus-5.5' ? freshBuiltin : g,
        )
      : [freshBuiltin, ...form.equivalenceGroups];
    updateField('equivalenceGroups', nextGroups);
  }, [form.equivalenceGroups, updateField]);

  const handleAddCustomGroup = useCallback(() => {
    let idx = form.equivalenceGroups.length;
    let candidateId = `custom-group-${idx}`;
    while (
      form.equivalenceGroups.some((g) => g.id.toLowerCase() === candidateId.toLowerCase())
    ) {
      idx += 1;
      candidateId = `custom-group-${idx}`;
    }
    const newGroup: EquivalenceGroup = {
      id: candidateId,
      displayName: `自定义互通组 ${idx}`,
      builtin: false,
      members: [
        { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
        { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' },
      ],
    };
    updateField('equivalenceGroups', [...form.equivalenceGroups, newGroup]);
  }, [form.equivalenceGroups, updateField]);

  const handleUpdateGroupField = useCallback(
    (groupIndex: number, patch: Partial<EquivalenceGroup>) => {
      updateField(
        'equivalenceGroups',
        form.equivalenceGroups.map((g, i) => (i === groupIndex ? { ...g, ...patch } : g)),
      );
    },
    [form.equivalenceGroups, updateField],
  );

  const handleRemoveGroupMember = useCallback(
    (groupIndex: number, memberIndex: number) => {
      updateField(
        'equivalenceGroups',
        form.equivalenceGroups.map((g, i) =>
          i === groupIndex
            ? { ...g, members: g.members.filter((_, mi) => mi !== memberIndex) }
            : g,
        ),
      );
    },
    [form.equivalenceGroups, updateField],
  );

  const handleAddGroupMember = useCallback(
    (groupIndex: number, groupKey: string) => {
      const harness: HarnessKind = newMemberHarnessByGroup[groupKey] ?? 'droid';
      const rawModel = (newMemberModelByGroup[groupKey] ?? '').trim();
      if (!rawModel) return;
      const effort: EffortLevel = clampEffortForHarness(
        harness,
        rawModel,
        newMemberEffortByGroup[groupKey] ?? 'high',
        doctorReport,
      );
      updateField(
        'equivalenceGroups',
        form.equivalenceGroups.map((g, i) =>
          i === groupIndex
            ? { ...g, members: [...g.members, { harness, modelId: rawModel, effort }] }
            : g,
        ),
      );
      setNewMemberModelByGroup((prev) => ({ ...prev, [groupKey]: '' }));
    },
    [
      doctorReport,
      form.equivalenceGroups,
      newMemberEffortByGroup,
      newMemberHarnessByGroup,
      newMemberModelByGroup,
      updateField,
    ],
  );

  const isQuotaPolicyDirty =
    currentPatch.equivalenceGroups !== undefined || currentPatch.quotaWarningPct !== undefined;
  const hasPendingNewMemberDraft = Object.values(newMemberModelByGroup).some(
    (v) => v.trim().length > 0,
  );
  const overlayIsDirty = isDirty || hasPendingNewMemberDraft;

  const effectiveDoctorError = doctorLocalError ?? doctorError;
  const saveDisabledReason =
    savePhase === 'stalled'
      ? '响应较慢，请选择转入离线信箱或取消等待'
      : !debouncedValidation.valid
        ? (debouncedValidation.primaryReason ?? '存在格式无效的字段')
        : !isDirty
          ? '当前没有未保存修改'
          : undefined;
  const isSaveDisabled =
    savePhase !== 'idle' || !isDirty || !debouncedValidation.valid || !liveValidation.valid;

  return (
    <ResponsiveOverlay
      open={open}
      onClose={handleOverlayClose}
      title="环境体检与设置"
      altitude="overlay"
      desktopVariant="modal"
      desktopSize="wide"
      isDirty={overlayIsDirty || teamTemplatesDirty}
      dirtyConfirm={{
        message:
          teamTemplatesDirty && !overlayIsDirty
            ? '当前有未保存的团队模板修改，确定放弃吗？'
            : teamTemplatesDirty && overlayIsDirty
              ? '当前有未保存的宿主机设置与团队模板修改，确定放弃吗？'
              : '当前有未保存的宿主机设置修改，确定放弃吗？',
        keepLabel: '继续编辑',
        discardLabel: '放弃修改',
      }}
      onKeepEditing={handleKeepEditingDirty}
      data-testid="doctor-settings-overlay"
    >
      <div className="cc-settings-root" ref={settingsRootRef}>
        <div
          className="cc-settings-tabs"
          role="tablist"
          aria-label="设置分区"
          onKeyDown={(e) => {
            const order: SettingsTabKey[] = [
              'doctor',
              'security',
              'cutover',
              'settings',
              'team_templates',
            ];
            const idx = order.indexOf(activeTab);
            let nextIdx: number | null = null;
            if (e.key === 'ArrowRight') nextIdx = (idx + 1) % order.length;
            else if (e.key === 'ArrowLeft') nextIdx = (idx - 1 + order.length) % order.length;
            else if (e.key === 'Home') nextIdx = 0;
            else if (e.key === 'End') nextIdx = order.length - 1;
            if (nextIdx === null) return;
            e.preventDefault();
            const nextKey = order[nextIdx]!;
            setActiveTab(nextKey);
            const testIds: Record<SettingsTabKey, string> = {
              doctor: 'settings-tab-doctor',
              security: 'settings-tab-security',
              cutover: 'settings-tab-cutover',
              settings: 'settings-tab-general',
              team_templates: 'settings-tab-team-templates',
            };
            const btn = e.currentTarget.querySelector<HTMLElement>(
              `[data-testid="${testIds[nextKey]}"]`,
            );
            btn?.focus();
          }}
        >
          <Button
            variant="secondary"
            size="sm"
            role="tab"
            aria-selected={activeTab === 'doctor'}
            className={activeTab === 'doctor' ? 'cc-settings-tab-btn--active' : undefined}
            onClick={() => setActiveTab('doctor')}
            data-testid="settings-tab-doctor"
          >
            环境体检
          </Button>
          <Button
            variant="secondary"
            size="sm"
            role="tab"
            aria-selected={activeTab === 'security'}
            className={activeTab === 'security' ? 'cc-settings-tab-btn--active' : undefined}
            onClick={() => setActiveTab('security')}
            data-testid="settings-tab-security"
          >
            安全基线
          </Button>
          <Button
            variant="secondary"
            size="sm"
            role="tab"
            aria-selected={activeTab === 'cutover'}
            className={activeTab === 'cutover' ? 'cc-settings-tab-btn--active' : undefined}
            onClick={() => setActiveTab('cutover')}
            data-testid="settings-tab-cutover"
          >
            影子压测与切流
          </Button>
          <Button
            variant="secondary"
            size="sm"
            role="tab"
            aria-selected={activeTab === 'settings'}
            className={activeTab === 'settings' ? 'cc-settings-tab-btn--active' : undefined}
            onClick={() => setActiveTab('settings')}
            data-testid="settings-tab-general"
          >
            通用与宿主机设置
          </Button>
          <Button
            variant="secondary"
            size="sm"
            role="tab"
            aria-selected={activeTab === 'team_templates'}
            className={activeTab === 'team_templates' ? 'cc-settings-tab-btn--active' : undefined}
            onClick={() => setActiveTab('team_templates')}
            data-testid="settings-tab-team-templates"
          >
            团队模板
          </Button>
        </div>

        {activeTab === 'security' ? (
          <div className="cc-settings-stack" role="tabpanel" data-testid="security-tabpanel">
            <SecurityPostureSection
              host={host}
              snapshot={snapshot}
              report={securityReport}
              loading={securityLoading}
              error={securityError}
              onRunAudit={onRunSecurityAudit ?? (async () => {})}
              onTightenPermissions={onTightenDataDirPermissions ?? (async () => {})}
              onOpenAuthorizedDevices={onOpenAuthorizedDevices}
              onOpenUpgradeGuide={onOpenUpgradeGuide}
            />
          </div>
        ) : activeTab === 'cutover' ? (
          <div className="cc-settings-stack" role="tabpanel" data-testid="cutover-tabpanel">
            <CutoverReadinessPanel
              host={host}
              snapshot={snapshot}
              report={burnInReport}
              loading={burnInLoading}
              error={burnInError}
              onRefreshReport={onRefreshBurnInReport ?? (async () => {})}
              onRecordCutoverSignOff={onRecordCutoverSignOff ?? (async () => {})}
              onOpenV1Import={onOpenV1Import}
              onOpenUpgradeGuide={onOpenUpgradeGuide}
            />
          </div>
        ) : activeTab === 'team_templates' ? (
          <div className="cc-settings-stack" role="tabpanel" data-testid="team-templates-tabpanel">
            <TeamTemplatesSettingsPane
              hostId={host?.hostId ?? 'default'}
              hostAlias={host?.alias ?? '宿主机'}
              isOffline={isOffline}
              templates={teamTemplates}
              loading={teamTemplatesLoading}
              loadError={teamTemplatesError}
              onRetryLoad={onRetryLoadTeamTemplates}
              onUpsertTemplate={
                onUpsertTeamTemplate ??
                (async () => ({ queuedOffline: false }))
              }
              onDeleteTemplate={
                onDeleteTeamTemplate ??
                (async () => ({ queuedOffline: false }))
              }
              onOpenOfflineQueue={onOpenOfflineQueue}
              onDirtyChange={setTeamTemplatesDirty}
            />
          </div>
        ) : activeTab === 'doctor' ? (
          <div className="cc-doctor-stack" role="tabpanel" data-testid="doctor-tabpanel">
            {effectiveDoctorError ? (
              <ErrorBanner
                summary={effectiveDoctorError.summary}
                hostLabel={effectiveDoctorError.hostId ?? host?.alias ?? undefined}
                recoveryLabel={effectiveDoctorError.recovery.label || '重试体检'}
                onRecover={() => {
                  if (
                    !doctorLocalError &&
                    effectiveDoctorError.recovery.kind === 'retry_load_doctor' &&
                    onRetryLoadDoctor
                  ) {
                    onRetryLoadDoctor();
                  } else {
                    void handleRunDoctor();
                  }
                }}
                data-testid="doctor-error-banner"
              />
            ) : null}

            {manualCopyFallback ? (
              <div
                className="cc-doctor-manual-copy"
                role="region"
                aria-label="手工复制命令"
                data-testid="doctor-manual-copy-fallback"
              >
                <div className="cc-doctor-manual-copy-head">
                  <span>剪贴板写入受限，请直接复制下方已选中命令：</span>
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => setManualCopyFallback(null)}
                    data-testid="doctor-manual-copy-close"
                  >
                    关闭
                  </Button>
                </div>
                <TextField
                  label={`${TOOL_LABELS[manualCopyFallback.tool]} 命令`}
                  value={manualCopyFallback.command}
                  onChange={() => {}}
                  readOnly
                  monospace
                  inputRef={manualCopyInputRef}
                  data-testid="doctor-manual-copy-input"
                />
              </div>
            ) : null}

            {doctorPhase === 'inline' ? (
              <div className="cc-doctor-phase-bar" role="status" data-testid="doctor-phase-inline">
                <span>正在检测宿主机 CLI 与服务状态…</span>
              </div>
            ) : null}

            {doctorPhase === 'stalled' ? (
              <div
                className="cc-doctor-phase-bar cc-doctor-phase-bar--stalled"
                role="status"
                data-testid="doctor-phase-stalled"
              >
                <span>检测耗时较长（已等待 5 s），可继续等待或取消等待</span>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={handleCancelDoctorWait}
                  data-testid="doctor-cancel-wait-btn"
                >
                  取消等待
                </Button>
              </div>
            ) : null}

            {doctorLoading && !doctorReport ? (
              <Skeleton
                rows={6}
                rowHeight={52}
                label="正在检测宿主机 CLI 与服务状态…"
                data-testid="doctor-skeleton"
              />
            ) : isDoctorEmpty ? (
              isOffline ? (
                <EmptyState
                  title="尚未体检此宿主机环境"
                  description="检测本机 Git、GitHub CLI 与可用 AI 执行器版本及登录态。"
                  data-testid="doctor-empty-state"
                />
              ) : (
                <EmptyState
                  title="尚未体检此宿主机环境"
                  description="检测本机 Git、GitHub CLI 与可用 AI 执行器版本及登录态。"
                  actionLabel="立即运行环境体检"
                  onAction={() => {
                    void handleRunDoctor();
                  }}
                  data-testid="doctor-empty-state"
                />
              )
            ) : (
              <>
                <div className="cc-doctor-summary-bar" data-testid="doctor-service-bar">
                  <div className="cc-doctor-summary-meta">
                    <div className="cc-doctor-summary-title">
                      <span>{host?.alias ?? '宿主机'} · cc-daemon</span>
                      <Badge
                        tone={doctorReport?.serviceActive ? 'success' : 'warning'}
                        dot
                        data-testid="doctor-service-badge"
                      >
                        {doctorReport?.serviceActive ? '服务运行中' : '服务未注册'}
                      </Badge>
                    </div>
                    <span className="cc-doctor-checked-at">
                      上次体检：{formatCheckedAt(doctorReport?.checkedAtMs ?? 0)}
                    </span>
                  </div>

                  <div className="cc-doctor-summary-actions">
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={doctorPhase === 'silent' || doctorPhase === 'inline'}
                      loadingDelayMs={INLINE_PHASE_DELAY_MS}
                      disabled={isOffline || doctorPhase !== 'idle'}
                      disabledReason={
                        isOffline ? '宿主机离线，暂无法实时探测本机环境' : undefined
                      }
                      onClick={() => {
                        void handleRunDoctor();
                      }}
                      data-testid="doctor-recheck-btn"
                    >
                      重新体检
                    </Button>
                  </div>
                </div>

                {snapshot &&
                !snapshot.capabilities.supportsStr0mLan &&
                snapshot.phase !== 'incompatible_major' ? (
                  <div
                    className="cc-doctor-phase-bar cc-doctor-phase-bar--stalled"
                    role="status"
                    data-testid="doctor-str0m-upgrade-hint"
                  >
                    <span>当前宿主机版本暂不支持 str0m 局域网直连，请升级 cc-daemon</span>
                  </div>
                ) : null}

                <div className="cc-doctor-table" data-testid="doctor-tool-list">
                  {tools.map((item) => {
                    const isReady =
                      item.installed &&
                      (item.authState === 'ready' || item.authState === 'not_applicable');
                    const statusBadge = !item.installed
                      ? { tone: 'neutral' as const, label: '未安装' }
                      : item.authState === 'ready' || item.authState === 'not_applicable'
                        ? { tone: 'success' as const, label: '已就绪' }
                        : item.authState === 'auth_required'
                          ? { tone: 'warning' as const, label: '未登录' }
                          : { tone: 'warning' as const, label: '状态未知' };
                    const copyCmd = !item.installed ? item.installHint : item.authHint;
                    const copyLabel =
                      copiedTool === item.tool
                        ? '已复制'
                        : !item.installed
                          ? '复制安装命令'
                          : '复制登录命令';

                    return (
                      <div
                        key={item.tool}
                        className={`cc-doctor-row${!isReady ? ' cc-doctor-row--warn' : ''}`}
                        data-testid={`doctor-row-${item.tool}`}
                      >
                        <div className="cc-doctor-tool-col">
                          <div className="cc-doctor-tool-head">
                            <span className="cc-doctor-tool-name">{TOOL_LABELS[item.tool]}</span>
                            <Badge
                              tone={statusBadge.tone}
                              dot
                              data-testid={`doctor-status-${item.tool}`}
                            >
                              {statusBadge.label}
                            </Badge>
                          </div>
                          <span className="cc-doctor-version">
                            {formatToolVersion(item.version)}
                          </span>
                        </div>

                        <div className="cc-doctor-detail-col">
                          {item.binaryPath ? (
                            <div className="cc-doctor-path">
                              <MiddleTruncate text={item.binaryPath} />
                            </div>
                          ) : null}
                          {copyCmd ? (
                            <code className="cc-doctor-cmd-snippet" translate="no">
                              {copyCmd}
                            </code>
                          ) : (
                            <span className="cc-doctor-version">本机凭据与环境已就绪</span>
                          )}
                        </div>

                        <div className="cc-doctor-action-col">
                          {copyCmd ? (
                            <Button
                              variant="secondary"
                              size="sm"
                              onClick={() => {
                                void handleCopyCommand(item.tool, copyCmd);
                              }}
                              data-testid={`doctor-copy-${item.tool}`}
                            >
                              {copyLabel}
                            </Button>
                          ) : null}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </>
            )}

            {isDoctorEmpty && isOffline ? (
              <div className="cc-doctor-summary-actions">
                <Button
                  variant="secondary"
                  size="sm"
                  disabled
                  disabledReason="宿主机离线，暂无法实时探测本机环境"
                  data-testid="doctor-empty-offline-guarded"
                >
                  立即运行环境体检
                </Button>
              </div>
            ) : null}
          </div>
        ) : (
          <div className="cc-settings-sections" role="tabpanel" data-testid="settings-tabpanel">
            {/* Section 1: Client-Local Preferences (instant < 16ms, zero network) */}
            <section className="cc-settings-section" data-testid="settings-section-client-local">
              <div className="cc-settings-section-head">
                <span className="cc-settings-section-title">本机偏好（Client-Local）</span>
                <span className="cc-settings-section-desc">
                  仅在当前设备立即生效，不覆盖其他已配对设备
                </span>
              </div>

              {preferenceNotice ? (
                <div
                  className="cc-settings-banner"
                  role="status"
                  data-testid="settings-local-pref-notice"
                >
                  <span>{preferenceNotice}</span>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={clearPreferenceNotice}
                    data-testid="settings-local-pref-notice-dismiss"
                  >
                    我知道了
                  </Button>
                </div>
              ) : null}

              <div className="cc-settings-group">
                <span className="cc-settings-group-label">主题模式</span>
                <div className="cc-settings-pill-row" role="radiogroup" aria-label="主题模式">
                  {THEME_PREF_OPTIONS.map((opt) => (
                    <Button
                      key={opt.value}
                      variant="secondary"
                      size="sm"
                      role="radio"
                      aria-checked={themePreference === opt.value}
                      className={
                        themePreference === opt.value ? 'cc-settings-choice--active' : undefined
                      }
                      onClick={() => setThemePreference(opt.value)}
                      data-testid={`pref-theme-${opt.value}`}
                    >
                      {opt.label}
                    </Button>
                  ))}
                </div>
              </div>

              <div className="cc-settings-group">
                <span className="cc-settings-group-label">代码字体连字（JetBrains Mono）</span>
                <div className="cc-settings-pill-row" role="radiogroup" aria-label="代码字体连字">
                  <Button
                    variant="secondary"
                    size="sm"
                    role="radio"
                    aria-checked={codeLigatures}
                    className={codeLigatures ? 'cc-settings-choice--active' : undefined}
                    onClick={() => setCodeLigatures(true)}
                    data-testid="pref-ligatures-on"
                  >
                    开启
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    role="radio"
                    aria-checked={!codeLigatures}
                    className={!codeLigatures ? 'cc-settings-choice--active' : undefined}
                    onClick={() => setCodeLigatures(false)}
                    data-testid="pref-ligatures-off"
                  >
                    关闭
                  </Button>
                </div>
              </div>

              {/* Desktop-only External IDE preference: strictly omitted from DOM on iOS/mobile (`FD-7` §7.1 & `CS-02`) */}
              {!isMobile ? (
                <div className="cc-settings-group" data-testid="pref-external-ide-group">
                  <span className="cc-settings-group-label">本机外跳 IDE（桌面端专属）</span>
                  <div className="cc-settings-pill-row" role="radiogroup" aria-label="本机外跳 IDE">
                    {EXTERNAL_IDE_OPTIONS.map((opt) => (
                      <Button
                        key={opt.value}
                        variant="secondary"
                        size="sm"
                        role="radio"
                        aria-checked={externalIde === opt.value}
                        className={
                          externalIde === opt.value ? 'cc-settings-choice--active' : undefined
                        }
                        onClick={() => setExternalIde(opt.value)}
                        data-testid={`pref-ide-${opt.value}`}
                      >
                        {opt.label}
                      </Button>
                    ))}
                  </div>
                </div>
              ) : null}
              {/* S-32 Client-Local Biometric / Face ID Lock Gate (zero Host SSoT isDirty side effect) */}
              <BiometricLockSettingsSection
                config={effectiveBiometricConfig}
                isOffline={isOffline}
                onChangeConfig={handleChangeBiometricConfig}
                onLockNow={() => {
                  onClose();
                  onTriggerBiometricLockNow?.();
                }}
              />
            </section>

            {/* Section 2: Host SSoT Global Settings */}
            <section className="cc-settings-section" data-testid="settings-section-host-ssot">
              <div className="cc-settings-section-head">
                <span className="cc-settings-section-title">宿主机全局设置（Host SSoT）</span>
                <span className="cc-settings-section-desc">
                  保存后写入 {host?.alias ?? '宿主机'} host.db 并同步至全部已配对设备
                </span>
              </div>

              {remotePendingSettings ? (
                <div
                  className="cc-settings-banner"
                  role="alert"
                  data-testid="settings-remote-conflict-banner"
                >
                  <span>另一台设备已更新宿主机设置，请选择是否载入最新值</span>
                  <div className="cc-settings-banner-actions">
                    <Button
                      variant="primary"
                      size="sm"
                      onClick={handleAcceptRemoteSettings}
                      data-testid="settings-conflict-load-latest"
                    >
                      载入最新值
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={handleKeepLocalDraftOverRemote}
                      data-testid="settings-conflict-keep-draft"
                    >
                      保留我的草稿
                    </Button>
                  </div>
                </div>
              ) : null}

              {settingsLoadError ? (
                <ErrorBanner
                  summary={settingsLoadError.summary}
                  hostLabel={settingsLoadError.hostId ?? host?.alias ?? undefined}
                  recoveryLabel={settingsLoadError.recovery.label || '重试读取'}
                  onRecover={() => {
                    onRetryLoadSettings?.();
                  }}
                  data-testid="settings-load-error-banner"
                />
              ) : null}

              {saveError ? (
                <ErrorBanner
                  summary={saveError.summary}
                  hostLabel={saveError.hostId ?? host?.alias ?? undefined}
                  recoveryLabel={saveError.recovery.label || '定位错误字段'}
                  onRecover={() => {
                    focusField(liveValidation.firstInvalidField ?? 'relayUrl');
                  }}
                  data-testid="settings-save-error-banner"
                />
              ) : null}

              {saveSuccessNotice ? (
                <div
                  className="cc-settings-banner cc-settings-banner--success"
                  role="status"
                  data-testid="settings-save-success-banner"
                >
                  <span>{saveSuccessNotice}</span>
                </div>
              ) : null}

              {settingsLoading && !effectiveSettings ? (
                <Skeleton rows={4} rowHeight={48} label="正在加载宿主机设置…" />
              ) : (
                <>
                  <TextField
                    label="中继地址（Relay URL）"
                    value={form.relayUrl}
                    onChange={(v) => updateField('relayUrl', v)}
                    placeholder="wss://relay.example.com/ws/e2ee（留空表示仅同机/局域网直连）"
                    error={debouncedValidation.relayUrlError}
                    monospace
                    inputMode="url"
                    inputRef={relayUrlInputRef}
                    data-testid="settings-relay-url-input"
                  />

                  <TextField
                    label="托管克隆根目录（managed_clone_root）"
                    value={form.managedCloneRoot}
                    onChange={(v) => updateField('managedCloneRoot', v)}
                    placeholder="~/.cc-agent-rs/repos"
                    error={debouncedValidation.managedCloneRootError}
                    monospace
                    inputRef={cloneRootInputRef}
                    data-testid="settings-clone-root-input"
                  />

                  <div className="cc-settings-group">
                    <span className="cc-settings-group-label">默认执行器（ExecutorTriple）</span>
                    <div className="cc-settings-pill-row" role="radiogroup" aria-label="默认执行器">
                      {HARNESS_OPTIONS.map((opt) => (
                        <Button
                          key={opt.value}
                          variant="secondary"
                          size="sm"
                          role="radio"
                          aria-checked={form.harness === opt.value}
                          className={
                            form.harness === opt.value ? 'cc-settings-choice--active' : undefined
                          }
                          onClick={() => updateField('harness', opt.value)}
                          data-testid={`settings-harness-${opt.value}`}
                        >
                          {opt.label}
                        </Button>
                      ))}
                    </div>
                  </div>

                  <div className="cc-settings-grid-2">
                    <TextField
                      label="默认模型 ID"
                      value={form.modelId}
                      onChange={(v) => updateField('modelId', v)}
                      placeholder="claude-sonnet-4-6"
                      error={debouncedValidation.modelIdError}
                      monospace
                      inputRef={modelIdInputRef}
                      data-testid="settings-model-id-input"
                    />
                    <div className="cc-settings-group">
                      <span className="cc-settings-group-label">默认思考强度（Effort）</span>
                      <div className="cc-settings-pill-row" role="radiogroup" aria-label="思考强度">
                        {EFFORT_OPTIONS.map((opt) => (
                          <Button
                            key={opt.value}
                            variant="secondary"
                            size="sm"
                            role="radio"
                            aria-checked={form.effort === opt.value}
                            className={
                              form.effort === opt.value ? 'cc-settings-choice--active' : undefined
                            }
                            onClick={() => updateField('effort', opt.value)}
                            data-testid={`settings-effort-${opt.value}`}
                          >
                            {opt.label}
                          </Button>
                        ))}
                      </div>
                    </div>
                  </div>

                  <div className="cc-settings-group">
                    <span className="cc-settings-group-label">默认权限级别（PermissionLevel）</span>
                    <div className="cc-settings-pill-row" role="radiogroup" aria-label="默认权限级别">
                      {PERMISSION_OPTIONS.map((opt) => (
                        <Button
                          key={opt.value}
                          variant="secondary"
                          size="sm"
                          role="radio"
                          aria-checked={form.permissionLevel === opt.value}
                          className={
                            form.permissionLevel === opt.value
                              ? 'cc-settings-choice--active'
                              : undefined
                          }
                          onClick={() => updateField('permissionLevel', opt.value)}
                          data-testid={`settings-perm-${opt.value}`}
                        >
                          {opt.label}
                        </Button>
                      ))}
                    </div>
                  </div>

                  <div className="cc-settings-group">
                    <span className="cc-settings-group-label">默认交付收尾策略（DisposalPolicy）</span>
                    <div className="cc-settings-pill-row" role="radiogroup" aria-label="默认交付策略">
                      {DISPOSAL_OPTIONS.map((opt) => (
                        <Button
                          key={opt.value}
                          variant="secondary"
                          size="sm"
                          role="radio"
                          aria-checked={form.disposalPolicy === opt.value}
                          className={
                            form.disposalPolicy === opt.value
                              ? 'cc-settings-choice--active'
                              : undefined
                          }
                          onClick={() => updateField('disposalPolicy', opt.value)}
                          data-testid={`settings-disposal-${opt.value}`}
                        >
                          {opt.label}
                        </Button>
                      ))}
                    </div>
                  </div>

                  <div
                    className="cc-settings-group"
                    ref={dndSectionRef}
                    data-testid="settings-dnd-section"
                  >
                    <div className="cc-settings-dnd-head">
                      <span className="cc-settings-group-label">
                        全局 VAPID 通知免打扰时段（支持跨夜如 23:00–08:00）
                      </span>
                      {form.dndStartHhmm || form.dndEndHhmm || form.dndTimezone ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => {
                            updateFields({
                              dndStartHhmm: '',
                              dndEndHhmm: '',
                              dndTimezone: '',
                            });
                          }}
                          data-testid="settings-dnd-clear-btn"
                        >
                          清空免打扰
                        </Button>
                      ) : null}
                    </div>

                    <div className="cc-settings-grid-3">
                      <TextField
                        label="开始时间"
                        value={form.dndStartHhmm}
                        onChange={(v) => updateField('dndStartHhmm', v)}
                        placeholder="23:00"
                        error={debouncedValidation.dndStartError}
                        monospace
                        maxLength={5}
                        inputRef={dndStartInputRef}
                        data-testid="settings-dnd-start-input"
                      />
                      <TextField
                        label="结束时间"
                        value={form.dndEndHhmm}
                        onChange={(v) => updateField('dndEndHhmm', v)}
                        placeholder="08:00"
                        error={debouncedValidation.dndEndError}
                        monospace
                        maxLength={5}
                        inputRef={dndEndInputRef}
                        data-testid="settings-dnd-end-input"
                      />
                      <TextField
                        label="时区"
                        value={form.dndTimezone}
                        onChange={(v) => updateField('dndTimezone', v)}
                        placeholder="Asia/Shanghai"
                        error={debouncedValidation.dndTimezoneError}
                        monospace
                        inputRef={dndTimezoneInputRef}
                        data-testid="settings-dnd-timezone-input"
                      />
                    </div>
                  </div>

                  {/* S-20: Equivalence Groups & Quota Warning Threshold (`Host SSoT`, strictly separate from Project Fallback Chain) */}
                  <div
                    className="cc-settings-quota-block"
                    data-testid="settings-equivalence-groups-section"
                  >
                    <div className="cc-settings-dnd-head">
                      <div className="cc-settings-group">
                        <span className="cc-settings-group-label">
                          等价模型互通组与额度预警（Equivalence Groups · Host SSoT）
                        </span>
                        <span className="cc-settings-section-desc">
                          同能力层级跨厂商互通映射（与项目设置中的降级链严格分离）；达到预警阈值自动开启共享额度保护
                        </span>
                      </div>
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={handleAddCustomGroup}
                        data-testid="settings-eq-add-group-btn"
                      >
                        + 新增等价互通组
                      </Button>
                    </div>

                    <div className="cc-settings-quota-threshold-row">
                      <TextField
                        label="额度预警阈值（50–95%，触发共享额度保护）"
                        value={form.quotaWarningPct}
                        onChange={(v) => updateField('quotaWarningPct', v)}
                        placeholder="80"
                        error={debouncedValidation.quotaWarningPctError}
                        monospace
                        inputMode="numeric"
                        maxLength={2}
                        inputRef={quotaWarningInputRef}
                        data-testid="settings-quota-warning-pct-input"
                      />
                    </div>

                    {debouncedValidation.equivalenceGroupsError ? (
                      <div
                        className="cc-settings-eq-error"
                        role="alert"
                        data-testid="settings-eq-validation-error"
                      >
                        {debouncedValidation.equivalenceGroupsError}
                      </div>
                    ) : null}

                    <div className="cc-settings-eq-list" data-testid="settings-eq-group-list">
                      {form.equivalenceGroups.map((group, gIdx) => {
                        const groupKey = `${gIdx}-${group.builtin ? 'builtin' : 'custom'}`;
                        const isBuiltinOpus = Boolean(group.builtin);
                        const addHarness = newMemberHarnessByGroup[groupKey] ?? 'droid';
                        const addModel = newMemberModelByGroup[groupKey] ?? '';
                        const addEffort = newMemberEffortByGroup[groupKey] ?? 'high';
                        return (
                          <div
                            key={groupKey}
                            className="cc-settings-eq-card"
                            data-testid={`settings-eq-card-${group.id}`}
                          >
                            <div className="cc-settings-eq-card-head">
                              <div className="cc-settings-eq-card-title-wrap">
                                <Badge tone={isBuiltinOpus ? 'accent' : 'neutral'}>
                                  <span className="cc-settings-eq-id-badge" translate="no">
                                    <MiddleTruncate text={group.id || '未命名'} />
                                  </span>
                                </Badge>
                                <span className="cc-settings-eq-card-name">
                                  {group.displayName}
                                </span>
                                {isBuiltinOpus ? (
                                  <Badge tone="neutral">内置旗舰组</Badge>
                                ) : null}
                              </div>
                              <div className="cc-settings-eq-card-actions">
                                {isBuiltinOpus ? (
                                  <Button
                                    variant="ghost"
                                    size="sm"
                                    onClick={handleResetBuiltinOpus55}
                                    data-testid="settings-eq-reset-opus-btn"
                                  >
                                    重置默认
                                  </Button>
                                ) : (
                                  <Button
                                    variant="danger"
                                    size="sm"
                                    armToConfirm={{
                                      armedLabel: '再次点击确认删除',
                                      timeoutMs: 3000,
                                    }}
                                    onClick={() => handleConfirmDeleteGroup(gIdx)}
                                    data-testid={`settings-eq-delete-${group.id}`}
                                  >
                                    删除等价组
                                  </Button>
                                )}
                              </div>
                            </div>

                            {!isBuiltinOpus ? (
                              <div className="cc-settings-grid-2">
                                <TextField
                                  label="组标识（Group ID）"
                                  value={group.id}
                                  onChange={(v) => handleUpdateGroupField(gIdx, { id: v })}
                                  placeholder="例如：sonnet-fast"
                                  monospace
                                  data-testid={`settings-eq-id-input-${gIdx}`}
                                />
                                <TextField
                                  label="显示名称"
                                  value={group.displayName}
                                  onChange={(v) =>
                                    handleUpdateGroupField(gIdx, { displayName: v })
                                  }
                                  placeholder="例如：高速日常编码互通组"
                                  data-testid={`settings-eq-name-input-${gIdx}`}
                                />
                              </div>
                            ) : null}

                            <div className="cc-settings-eq-members">
                              {group.members.map((member, mIdx) => (
                                <div
                                  key={`${member.harness}-${member.modelId}-${mIdx}`}
                                  className="cc-settings-eq-member-row"
                                  data-testid={`settings-eq-member-${group.id}-${mIdx}`}
                                >
                                  <span className="cc-settings-eq-member-id" translate="no">
                                    <Badge tone={member.harness} dot>
                                      {HARNESS_OPTIONS.find((h) => h.value === member.harness)
                                        ?.label ?? member.harness}
                                    </Badge>
                                    <span className="cc-settings-eq-model-truncate">
                                      <MiddleTruncate text={member.modelId} />
                                    </span>
                                    <span className="cc-settings-eq-effort-tag">
                                      {member.effort}
                                    </span>
                                  </span>
                                  <Button
                                    variant="ghost"
                                    size="sm"
                                    disabled={group.members.length <= 2}
                                    disabledReason={
                                      group.members.length <= 2
                                        ? '等价组至少保留 2 个不同执行器成员'
                                        : undefined
                                    }
                                    onClick={() => handleRemoveGroupMember(gIdx, mIdx)}
                                    data-testid={`settings-eq-remove-member-${group.id}-${mIdx}`}
                                  >
                                    移除
                                  </Button>
                                </div>
                              ))}
                            </div>

                            <div className="cc-settings-eq-add-member-row">
                              <div
                                className="cc-settings-pill-row"
                                role="radiogroup"
                                aria-label="新增成员执行器"
                              >
                                {HARNESS_OPTIONS.map((opt) => (
                                  <Button
                                    key={opt.value}
                                    variant="secondary"
                                    size="sm"
                                    role="radio"
                                    aria-checked={addHarness === opt.value}
                                    className={
                                      addHarness === opt.value
                                        ? 'cc-settings-choice--active'
                                        : undefined
                                    }
                                    onClick={() =>
                                      setNewMemberHarnessByGroup((prev) => ({
                                        ...prev,
                                        [groupKey]: opt.value,
                                      }))
                                    }
                                    data-testid={`settings-eq-new-harness-${group.id}-${opt.value}`}
                                  >
                                    <span translate="no">{opt.label}</span>
                                  </Button>
                                ))}
                              </div>
                              <div
                                className="cc-settings-pill-row"
                                role="radiogroup"
                                aria-label="新增成员思考强度"
                              >
                                {EFFORT_OPTIONS.map((opt) => {
                                  const codexDisallowsMax =
                                    addHarness === 'codex' && opt.value === 'max';
                                  const effectiveEffort =
                                    addHarness === 'codex' && addEffort === 'max'
                                      ? 'xhigh'
                                      : addEffort;
                                  return (
                                    <Button
                                      key={opt.value}
                                      variant="secondary"
                                      size="sm"
                                      role="radio"
                                      aria-checked={effectiveEffort === opt.value}
                                      disabled={codexDisallowsMax}
                                      disabledReason={
                                        codexDisallowsMax
                                          ? 'Codex 最高支持 xhigh，已自动向下夹紧'
                                          : undefined
                                      }
                                      className={
                                        effectiveEffort === opt.value
                                          ? 'cc-settings-choice--active'
                                          : undefined
                                      }
                                      onClick={() =>
                                        setNewMemberEffortByGroup((prev) => ({
                                          ...prev,
                                          [groupKey]: opt.value,
                                        }))
                                      }
                                      data-testid={`settings-eq-new-effort-${group.id}-${opt.value}`}
                                    >
                                      <span translate="no">{opt.label}</span>
                                    </Button>
                                  );
                                })}
                              </div>
                              <div className="cc-settings-eq-add-member-inputs">
                                <TextField
                                  label="新增成员模型 ID"
                                  value={addModel}
                                  onChange={(v) =>
                                    setNewMemberModelByGroup((prev) => ({
                                      ...prev,
                                      [groupKey]: v,
                                    }))
                                  }
                                  placeholder="例如：claude-opus-5-5"
                                  monospace
                                  data-testid={`settings-eq-new-model-${group.id}`}
                                />
                                <Button
                                  variant="secondary"
                                  size="sm"
                                  disabled={!addModel.trim()}
                                  disabledReason={!addModel.trim() ? '请先输入模型 ID' : undefined}
                                  onClick={() => handleAddGroupMember(gIdx, groupKey)}
                                  data-testid={`settings-eq-add-member-btn-${group.id}`}
                                >
                                  + 添加成员
                                </Button>
                              </div>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  </div>

                  {onOpenWorktreeGc ? (
                    <div
                      className="cc-settings-group"
                      data-testid="settings-worktree-gc-section"
                    >
                      <span className="cc-settings-group-label">归档与空间治理</span>
                      <p className="cc-settings-helper">
                        实时扫描已完结任务的历史 Worktree 目录、大附件与私有检查点引用；含未提交/未推送改动的脏目录默认受保护排除。
                      </p>
                      <div className="cc-settings-banner-actions">
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => {
                            onClose();
                            onOpenWorktreeGc();
                          }}
                          data-testid="settings-open-worktree-gc-btn"
                        >
                          打开归档与空间治理
                        </Button>
                      </div>
                    </div>
                  ) : null}

                  {savePhase === 'stalled' ? (
                    <div
                      className="cc-settings-banner"
                      role="alert"
                      data-testid="settings-save-stalled-escape"
                    >
                      <span>响应较慢（已等待 5 s），可选择安全转入离线信箱或取消保留草稿</span>
                      <div className="cc-settings-banner-actions">
                        <Button
                          variant="primary"
                          size="sm"
                          onClick={handleQueueStalledSaveOffline}
                          data-testid="settings-stalled-queue-offline"
                        >
                          转入离线密文信箱排队
                        </Button>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={handleCancelStalledSave}
                          data-testid="settings-stalled-cancel-restore"
                        >
                          取消并恢复草稿
                        </Button>
                      </div>
                    </div>
                  ) : null}

                  <div className="cc-settings-save-footer">
                    {offlineQueuedNotice ? (
                      <div
                        className="cc-settings-banner"
                        role="status"
                        data-testid="settings-offline-queued-banner"
                      >
                        <span className="cc-settings-offline-inline">
                          <Badge tone="warning" dot>
                            已入离线信箱
                          </Badge>
                          <span>宿主机离线 · 设置变更已加密暂存至离线信箱，上线后自动生效</span>
                        </span>
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={onOpenOfflineQueue}
                          data-testid="settings-view-offline-queue-btn"
                        >
                          查看离线队列
                        </Button>
                      </div>
                    ) : null}

                    <div className="cc-settings-save-row">
                      <span className="cc-settings-save-status" data-testid="settings-save-phase">
                        {isOffline ? (
                          <Badge
                            tone="warning"
                            dot
                            data-testid="settings-footer-offline-badge"
                          >
                            宿主机离线
                          </Badge>
                        ) : null}
                        <span>
                          {savePhase === 'inline'
                            ? isQuotaPolicyDirty
                              ? '正在保存额度与降级策略…'
                              : '正在保存宿主机设置…'
                            : isOffline
                              ? '保存后将加密暂存至离线信箱，上线后自动生效'
                              : isDirty
                                ? '检测到未保存修改，关闭浮层将触发防误丢确认'
                                : '所有宿主机全局设置已同步'}
                        </span>
                      </span>

                      <Button
                        variant="primary"
                        size="md"
                        loading={savePhase === 'silent' || savePhase === 'inline'}
                        loadingDelayMs={INLINE_PHASE_DELAY_MS}
                        disabled={isSaveDisabled}
                        disabledReason={saveDisabledReason}
                        onClick={() => {
                          void handleSaveSettings(false);
                        }}
                        data-testid="settings-save-btn"
                      >
                        保存宿主机设置
                      </Button>
                    </div>
                  </div>
                </>
              )}
            </section>
          </div>
        )}
      </div>
    </ResponsiveOverlay>
  );
}
