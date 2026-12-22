import type {
  DisposalPolicy,
  EffectiveSettings,
  EffortLevel,
  HarnessKind,
  HostSettingsPatch,
  PermissionLevel,
} from '../../bridge/generated';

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
}

export type HostSettingsFieldKey =
  | 'relayUrl'
  | 'managedCloneRoot'
  | 'modelId'
  | 'dndStartHhmm'
  | 'dndEndHhmm'
  | 'dndTimezone';

export interface HostSettingsValidationResult {
  valid: boolean;
  relayUrlError: string | null;
  managedCloneRootError: string | null;
  modelIdError: string | null;
  dndStartError: string | null;
  dndEndError: string | null;
  dndTimezoneError: string | null;
  firstInvalidField: HostSettingsFieldKey | null;
  primaryReason: string | null;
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
  };
}

export function validateHostSettingsForm(
  form: HostSettingsFormState,
): HostSettingsValidationResult {
  let relayUrlError: string | null = null;
  let managedCloneRootError: string | null = null;
  let modelIdError: string | null = null;
  let dndStartError: string | null = null;
  let dndEndError: string | null = null;
  let dndTimezoneError: string | null = null;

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
    primaryReason = '默认模型 ID 不能为空';
  } else if (dndStartError) {
    firstInvalidField = 'dndStartHhmm';
    primaryReason = '免打扰时间格式无效';
  } else if (dndEndError) {
    firstInvalidField = 'dndEndHhmm';
    primaryReason = '免打扰时间格式无效';
  } else if (dndTimezoneError) {
    firstInvalidField = 'dndTimezone';
    primaryReason = '免打扰时区格式无效';
  }

  return {
    valid: firstInvalidField === null,
    relayUrlError,
    managedCloneRootError,
    modelIdError,
    dndStartError,
    dndEndError,
    dndTimezoneError,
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

  return { nextBaseline, nextForm };
}
