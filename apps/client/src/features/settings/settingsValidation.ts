import type {
  DisposalPolicy,
  EffectiveSettings,
  EffortLevel,
  EquivalenceGroup,
  HarnessKind,
  HostDoctorReport,
  HostSettingsPatch,
  HostToolKind,
  HostToolProbeItem,
  PermissionLevel,
} from '../../bridge/generated';
import {
  DEFAULT_QUOTA_WARNING_PCT,
  MAX_QUOTA_WARNING_PCT,
  MIN_QUOTA_WARNING_PCT,
  clampEffortForHarness,
  cloneBuiltinEquivalenceGroups,
} from '../quota/quotaResolution';

export interface HostSettingsFormState {
  relayUrl: string;
  managedCloneRoot: string;
  harness: HarnessKind;
  modelId: string;
  effort: EffortLevel;
  permissionLevel: PermissionLevel;
  disposalPolicy: DisposalPolicy;
  dndStartHhmm: string;
  dndEndHhmm: string;
  dndTimezone: string;
  quotaWarningPct: string;
  equivalenceGroups: EquivalenceGroup[];
}

export type HostSettingsFieldKey =
  | 'relayUrl'
  | 'managedCloneRoot'
  | 'modelId'
  | 'dndStartHhmm'
  | 'dndEndHhmm'
  | 'dndTimezone'
  | 'quotaWarningPct'
  | 'equivalenceGroups';

export interface HostSettingsValidationResult {
  valid: boolean;
  relayUrlError: string | null;
  managedCloneRootError: string | null;
  modelIdError: string | null;
  dndStartError: string | null;
  dndEndError: string | null;
  dndTimezoneError: string | null;
  quotaWarningPctError: string | null;
  equivalenceGroupsError: string | null;
  firstInvalidField: HostSettingsFieldKey | null;
  primaryReason: string | null;
}

function cloneGroups(groups: readonly EquivalenceGroup[]): EquivalenceGroup[] {
  return groups.map((g) => ({
    ...g,
    members: g.members.map((m) => ({ ...m })),
  }));
}

function normalizeGroupsForCompare(groups: readonly EquivalenceGroup[]): EquivalenceGroup[] {
  return groups.map((g) => ({
    id: g.id.trim(),
    displayName: g.displayName.trim(),
    builtin: Boolean(g.builtin) || g.id.trim().toLowerCase() === 'opus-5.5',
    members: g.members.map((m) => ({
      harness: m.harness,
      modelId: m.modelId.trim(),
      effort: clampEffortForHarness(m.harness, m.modelId.trim(), m.effort, null),
    })),
  }));
}

function sameEquivalenceGroups(
  a: readonly EquivalenceGroup[],
  b: readonly EquivalenceGroup[],
): boolean {
  return (
    JSON.stringify(normalizeGroupsForCompare(a)) === JSON.stringify(normalizeGroupsForCompare(b))
  );
}

const HHMM_RE = /^([01]\d|2[0-3]):([0-5]\d)$/;
const TIMEZONE_RE = /^[A-Za-z0-9_/+.:-]{1,64}$/;

export function isValidRelayUrl(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return true;
  if (trimmed.length > 512 || /[\s\u0000-\u001f]/.test(trimmed)) return false;
  let rest: string;
  if (trimmed.startsWith('wss://')) {
    rest = trimmed.slice(6);
  } else if (trimmed.startsWith('https://')) {
    rest = trimmed.slice(8);
  } else {
    return false;
  }
  const authority = rest.split('/')[0] ?? '';
  const hostPart = (authority.split('@').pop() ?? '').split(':')[0] ?? '';
  return hostPart.length > 0;
}

export function isValidHhmm(raw: string): boolean {
  return HHMM_RE.test(raw.trim());
}

export function effectiveSettingsToForm(settings: EffectiveSettings): HostSettingsFormState {
  return {
    relayUrl: settings.relayUrl ?? '',
    managedCloneRoot: settings.managedCloneRoot || '~/.cc-agent-rs/repos',
    harness: settings.defaultTriple.harness,
    modelId: settings.defaultTriple.modelId,
    effort: settings.defaultTriple.effort,
    permissionLevel: settings.permissionLevel,
    disposalPolicy: settings.disposalPolicy,
    dndStartHhmm: settings.dndStartHhmm ?? '',
    dndEndHhmm: settings.dndEndHhmm ?? '',
    dndTimezone: settings.dndTimezone ?? '',
    quotaWarningPct: String(settings.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT),
    equivalenceGroups:
      settings.equivalenceGroups && settings.equivalenceGroups.length > 0
        ? cloneGroups(settings.equivalenceGroups)
        : cloneBuiltinEquivalenceGroups(),
  };
}

const HARNESS_TOOL_SET: ReadonlySet<HostToolKind> = new Set(['claude', 'codex', 'agy', 'droid']);

function getProbedUninstalledHarnesses(
  doctorReport?: HostDoctorReport | null,
): ReadonlySet<HarnessKind> {
  if (!doctorReport || doctorReport.checkedAtMs === 0) return new Set();
  let probes: HostToolProbeItem[] = [];
  try {
    const parsed = JSON.parse(doctorReport.toolsJson) as unknown;
    if (Array.isArray(parsed)) probes = parsed as HostToolProbeItem[];
  } catch {
    return new Set();
  }
  const harnessProbes = probes.filter((p) => HARNESS_TOOL_SET.has(p.tool));
  // Only enforce uninstalled-executor guard when the host actually has at least 1 installed harness,
  // so `allHarnessesMissing` hosts can still configure Relay URL / clone root in S-07.
  if (!harnessProbes.some((p) => p.installed)) return new Set();
  const uninstalled = new Set<HarnessKind>();
  for (const p of harnessProbes) {
    if (!p.installed) {
      uninstalled.add(p.tool as HarnessKind);
    }
  }
  return uninstalled;
}

export function validateHostSettingsForm(
  form: HostSettingsFormState,
  doctorReport?: HostDoctorReport | null,
  baselineForm?: HostSettingsFormState | null,
): HostSettingsValidationResult {
  const probedUninstalled = getProbedUninstalledHarnesses(doctorReport);
  let relayUrlError: string | null = null;
  let managedCloneRootError: string | null = null;
  let modelIdError: string | null = null;
  let dndStartError: string | null = null;
  let dndEndError: string | null = null;
  let dndTimezoneError: string | null = null;
  let quotaWarningPctError: string | null = null;
  let equivalenceGroupsError: string | null = null;

  if (!isValidRelayUrl(form.relayUrl)) {
    relayUrlError = '中继地址格式无效：须以 wss:// 或 https:// 开头且不含空格';
  }

  const cloneRoot = form.managedCloneRoot.trim();
  if (!cloneRoot || /[\u0000-\u001f]/.test(cloneRoot)) {
    managedCloneRootError = '托管克隆根目录不能为空且不可包含控制字符';
  }

  const modelId = form.modelId.trim();
  if (!modelId || /[\u0000-\u001f]/.test(modelId)) {
    modelIdError = '默认模型 ID 不能为空';
  } else if (
    baselineForm &&
    form.harness !== baselineForm.harness &&
    probedUninstalled.has(form.harness)
  ) {
    modelIdError = '不可将未安装的执行器设为默认唯一目标，请先在环境体检中安装';
  }

  const start = form.dndStartHhmm.trim();
  const end = form.dndEndHhmm.trim();
  if (start && !end) {
    dndEndError = '免打扰开始与结束时间须成对填写（格式 HH:MM）';
  } else if (!start && end) {
    dndStartError = '免打扰开始与结束时间须成对填写（格式 HH:MM）';
  } else if (start && end) {
    if (!isValidHhmm(start)) {
      dndStartError = '开始时间格式无效，请使用 24 小时制 HH:MM（如 23:00）';
    }
    if (!isValidHhmm(end)) {
      dndEndError = '结束时间格式无效，请使用 24 小时制 HH:MM（如 08:00）';
    }
    if (!dndStartError && !dndEndError && start === end) {
      dndEndError = '免打扰开始时间与结束时间不可相同';
    }
  }

  const tz = form.dndTimezone.trim();
  if (tz && !TIMEZONE_RE.test(tz)) {
    dndTimezoneError = '时区格式无效（示例：Asia/Shanghai 或 UTC）';
  }

  const warnStr = form.quotaWarningPct.trim();
  if (!/^\d+$/.test(warnStr)) {
    quotaWarningPctError = `额度预警阈值须为 ${MIN_QUOTA_WARNING_PCT}–${MAX_QUOTA_WARNING_PCT} 的整数`;
  } else {
    const parsedWarn = Number.parseInt(warnStr, 10);
    if (parsedWarn < MIN_QUOTA_WARNING_PCT || parsedWarn > MAX_QUOTA_WARNING_PCT) {
      quotaWarningPctError = `额度预警阈值须在 ${MIN_QUOTA_WARNING_PCT}% 到 ${MAX_QUOTA_WARNING_PCT}% 之间`;
    }
  }

  const seenGroupIds = new Set<string>();
  const baselineGroupSnapshots = baselineForm
    ? new Set(baselineForm.equivalenceGroups.map((g) => JSON.stringify(g)))
    : null;
  let hasBuiltinOpus = false;
  for (const group of form.equivalenceGroups) {
    const gid = group.id.trim();
    const gname = group.displayName.trim();
    if (!gid || /[\s\u0000-\u001f]/.test(gid)) {
      equivalenceGroupsError = '等价组至少需要 2 个不同执行器成员，且组标识不可重复';
      break;
    }
    if (!gname || /[\u0000-\u001f]/.test(gname)) {
      equivalenceGroupsError = '等价组显示名称不能为空';
      break;
    }
    const lowerId = gid.toLowerCase();
    if (seenGroupIds.has(lowerId)) {
      equivalenceGroupsError = '等价组至少需要 2 个不同执行器成员，且组标识不可重复';
      break;
    }
    seenGroupIds.add(lowerId);
    if (lowerId === 'opus-5.5') hasBuiltinOpus = true;
    const distinctHarnesses = new Set<HarnessKind>();
    const seenTriples = new Set<string>();
    let invalidMember = false;
    for (const m of group.members) {
      const mid = m.modelId.trim();
      if (!mid || /[\u0000-\u001f]/.test(mid)) {
        invalidMember = true;
        break;
      }
      const eff = clampEffortForHarness(m.harness, mid, m.effort, null);
      const tKey = `${m.harness}:${mid.toLowerCase()}:${eff}`;
      if (seenTriples.has(tKey)) {
        invalidMember = true;
        break;
      }
      seenTriples.add(tKey);
      distinctHarnesses.add(m.harness);
    }
    if (invalidMember || group.members.length < 2 || distinctHarnesses.size < 2) {
      equivalenceGroupsError = '等价组至少需要 2 个不同执行器成员，且组标识不可重复';
      break;
    }
    const groupWasTouched =
      baselineGroupSnapshots === null || !baselineGroupSnapshots.has(JSON.stringify(group));
    if (
      groupWasTouched &&
      probedUninstalled.size > 0 &&
      group.members.every((m) => probedUninstalled.has(m.harness))
    ) {
      equivalenceGroupsError =
        '不可将未安装的执行器设为唯一目标，等价组须至少包含 1 个宿主机已安装的执行器';
      break;
    }
  }
  if (!equivalenceGroupsError && !hasBuiltinOpus) {
    equivalenceGroupsError = '内置 opus-5.5 支持重置默认，不可误删为空';
  }

  let firstInvalidField: HostSettingsFieldKey | null = null;
  let primaryReason: string | null = null;
  if (relayUrlError) {
    firstInvalidField = 'relayUrl';
    primaryReason = '中继地址格式无效';
  } else if (managedCloneRootError) {
    firstInvalidField = 'managedCloneRoot';
    primaryReason = '托管克隆根目录无效';
  } else if (modelIdError) {
    firstInvalidField = 'modelId';
    primaryReason = modelIdError;
  } else if (dndStartError) {
    firstInvalidField = 'dndStartHhmm';
    primaryReason = '免打扰时间格式无效';
  } else if (dndEndError) {
    firstInvalidField = 'dndEndHhmm';
    primaryReason = '免打扰时间格式无效';
  } else if (dndTimezoneError) {
    firstInvalidField = 'dndTimezone';
    primaryReason = '免打扰时区格式无效';
  } else if (quotaWarningPctError) {
    firstInvalidField = 'quotaWarningPct';
    primaryReason = quotaWarningPctError;
  } else if (equivalenceGroupsError) {
    firstInvalidField = 'equivalenceGroups';
    primaryReason = equivalenceGroupsError;
  }

  return {
    valid: firstInvalidField === null,
    relayUrlError,
    managedCloneRootError,
    modelIdError,
    dndStartError,
    dndEndError,
    dndTimezoneError,
    quotaWarningPctError,
    equivalenceGroupsError,
    firstInvalidField,
    primaryReason,
  };
}

/**
 * Computes a minimal partial `HostSettingsPatch` containing ONLY fields changed relative to
 * `baseline` so multi-device concurrent updates merge cleanly at key granularity (`S-07` §4.2).
 */
export function buildHostSettingsPatch(
  baseline: HostSettingsFormState,
  current: HostSettingsFormState,
): { patch: HostSettingsPatch; isDirty: boolean } {
  const patch: HostSettingsPatch = {};
  let isDirty = false;

  const baseRelay = baseline.relayUrl.trim();
  const nextRelay = current.relayUrl.trim();
  if (baseRelay !== nextRelay) {
    patch.relayUrl = nextRelay ? nextRelay : null;
    isDirty = true;
  }

  const baseRoot = baseline.managedCloneRoot.trim();
  const nextRoot = current.managedCloneRoot.trim();
  if (baseRoot !== nextRoot) {
    patch.managedCloneRoot = nextRoot;
    isDirty = true;
  }

  const baseModel = baseline.modelId.trim();
  const nextModel = current.modelId.trim();
  if (
    baseline.harness !== current.harness ||
    baseModel !== nextModel ||
    baseline.effort !== current.effort
  ) {
    patch.defaultTriple = {
      harness: current.harness,
      modelId: nextModel,
      effort: current.effort,
    };
    isDirty = true;
  }

  if (baseline.permissionLevel !== current.permissionLevel) {
    patch.permissionLevel = current.permissionLevel;
    isDirty = true;
  }

  if (baseline.disposalPolicy !== current.disposalPolicy) {
    patch.disposalPolicy = current.disposalPolicy;
    isDirty = true;
  }

  const baseStart = baseline.dndStartHhmm.trim();
  const nextStart = current.dndStartHhmm.trim();
  if (baseStart !== nextStart) {
    patch.dndStartHhmm = nextStart ? nextStart : null;
    isDirty = true;
  }

  const baseEnd = baseline.dndEndHhmm.trim();
  const nextEnd = current.dndEndHhmm.trim();
  if (baseEnd !== nextEnd) {
    patch.dndEndHhmm = nextEnd ? nextEnd : null;
    isDirty = true;
  }

  const baseTz = baseline.dndTimezone.trim();
  const nextTz = current.dndTimezone.trim();
  if (baseTz !== nextTz) {
    patch.dndTimezone = nextTz ? nextTz : null;
    isDirty = true;
  }

  const baseWarn = Number.parseInt(baseline.quotaWarningPct.trim(), 10);
  const nextWarn = Number.parseInt(current.quotaWarningPct.trim(), 10);
  if (
    baseline.quotaWarningPct.trim() !== current.quotaWarningPct.trim() ||
    baseWarn !== nextWarn
  ) {
    if (Number.isFinite(nextWarn)) {
      patch.quotaWarningPct = nextWarn;
    }
    isDirty = true;
  }

  if (!sameEquivalenceGroups(baseline.equivalenceGroups, current.equivalenceGroups)) {
    patch.equivalenceGroups = normalizeGroupsForCompare(current.equivalenceGroups);
    isDirty = true;
  }

  return { patch, isDirty };
}

/**
 * Returns the first modified setting key in visual form order so `[继续编辑]` can focus it (`M-03`).
 */
export function getFirstDirtySettingKey(
  baseline: HostSettingsFormState,
  current: HostSettingsFormState,
): keyof HostSettingsFormState | null {
  if (baseline.relayUrl.trim() !== current.relayUrl.trim()) return 'relayUrl';
  if (baseline.managedCloneRoot.trim() !== current.managedCloneRoot.trim()) {
    return 'managedCloneRoot';
  }
  if (baseline.harness !== current.harness) return 'harness';
  if (baseline.modelId.trim() !== current.modelId.trim()) return 'modelId';
  if (baseline.effort !== current.effort) return 'effort';
  if (baseline.permissionLevel !== current.permissionLevel) return 'permissionLevel';
  if (baseline.disposalPolicy !== current.disposalPolicy) return 'disposalPolicy';
  if (baseline.dndStartHhmm.trim() !== current.dndStartHhmm.trim()) return 'dndStartHhmm';
  if (baseline.dndEndHhmm.trim() !== current.dndEndHhmm.trim()) return 'dndEndHhmm';
  if (baseline.dndTimezone.trim() !== current.dndTimezone.trim()) return 'dndTimezone';
  if (baseline.quotaWarningPct.trim() !== current.quotaWarningPct.trim()) return 'quotaWarningPct';
  if (!sameEquivalenceGroups(baseline.equivalenceGroups, current.equivalenceGroups)) {
    return 'equivalenceGroups';
  }
  return null;
}

/**
 * Rebases an unsaved local draft onto a newer `EffectiveSettings` broadcast from a sibling device
 * (`I-02` #2 / `S-07` §4.2): adopts all untouched keys from `remote` while keeping only the keys
 * edited locally relative to `baseline`, so subsequent saves never revert sibling edits.
 */
export function mergeLocalDraftOntoRemote(
  baseline: HostSettingsFormState,
  draft: HostSettingsFormState,
  remote: EffectiveSettings,
): { nextBaseline: HostSettingsFormState; nextForm: HostSettingsFormState } {
  const nextBaseline = effectiveSettingsToForm(remote);
  const nextForm: HostSettingsFormState = { ...nextBaseline };

  if (draft.relayUrl.trim() !== baseline.relayUrl.trim()) {
    nextForm.relayUrl = draft.relayUrl;
  }
  if (draft.managedCloneRoot.trim() !== baseline.managedCloneRoot.trim()) {
    nextForm.managedCloneRoot = draft.managedCloneRoot;
  }
  if (draft.harness !== baseline.harness) {
    nextForm.harness = draft.harness;
  }
  if (draft.modelId.trim() !== baseline.modelId.trim()) {
    nextForm.modelId = draft.modelId;
  }
  if (draft.effort !== baseline.effort) {
    nextForm.effort = draft.effort;
  }
  if (draft.permissionLevel !== baseline.permissionLevel) {
    nextForm.permissionLevel = draft.permissionLevel;
  }
  if (draft.disposalPolicy !== baseline.disposalPolicy) {
    nextForm.disposalPolicy = draft.disposalPolicy;
  }
  if (draft.dndStartHhmm.trim() !== baseline.dndStartHhmm.trim()) {
    nextForm.dndStartHhmm = draft.dndStartHhmm;
  }
  if (draft.dndEndHhmm.trim() !== baseline.dndEndHhmm.trim()) {
    nextForm.dndEndHhmm = draft.dndEndHhmm;
  }
  if (draft.dndTimezone.trim() !== baseline.dndTimezone.trim()) {
    nextForm.dndTimezone = draft.dndTimezone;
  }
  if (draft.quotaWarningPct.trim() !== baseline.quotaWarningPct.trim()) {
    nextForm.quotaWarningPct = draft.quotaWarningPct;
  }
  if (!sameEquivalenceGroups(baseline.equivalenceGroups, draft.equivalenceGroups)) {
    nextForm.equivalenceGroups = cloneGroups(draft.equivalenceGroups);
  }

  return { nextBaseline, nextForm };
}
