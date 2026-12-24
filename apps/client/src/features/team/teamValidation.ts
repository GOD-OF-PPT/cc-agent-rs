import type {
  AppError,
  EffortLevel,
  ExecutorTriple,
  HarnessKind,
  PermissionLevel,
  RoleSlot,
  RoleSlotBinding,
  TeamTemplateDto,
} from '../../bridge/generated';
import type { BadgeTone } from '../../design-system';
import { clampEffortForHarness } from '../quota/quotaResolution';

export function isStructuredAppError(err: unknown): err is AppError {
  if (!err || typeof err !== 'object') return false;
  const candidate = err as Partial<AppError>;
  return (
    typeof candidate.code === 'string' &&
    typeof candidate.summary === 'string' &&
    Boolean(candidate.recovery) &&
    typeof candidate.recovery?.label === 'string'
  );
}

export const BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID = 'builtin-flagship-5-role';
export const TEAM_TEMPLATE_MIN_NAME_CHARS = 2;
export const TEAM_TEMPLATE_MAX_NAME_CHARS = 64;
export const TEAM_TEMPLATE_MAX_FALLBACKS = 8;

export const CORE_FIVE_ROLES: readonly RoleSlot[] = [
  'orchestrator',
  'designer',
  'implementer',
  'reviewer',
  'supervisor',
];

export function isForcedReadOnlyRole(role: RoleSlot): boolean {
  return role === 'reviewer' || role === 'supervisor';
}

export function roleSlotKey(role: RoleSlot): string {
  if (typeof role === 'string') return role;
  return `custom:${role.custom}`;
}

export function formatTeamRoleLabel(role: RoleSlot): string {
  if (typeof role !== 'string') {
    return role.custom;
  }
  switch (role) {
    case 'orchestrator':
      return 'Orchestrator · 编排者';
    case 'designer':
      return 'Designer · 设计师';
    case 'implementer':
      return 'Implementer · 实施者';
    case 'reviewer':
      return 'Reviewer · 审查者';
    case 'supervisor':
      return 'Supervisor · 监督者';
  }
}

export function formatTeamRoleShort(role: RoleSlot): string {
  if (typeof role !== 'string') {
    return role.custom;
  }
  switch (role) {
    case 'orchestrator':
      return 'Orchestrator';
    case 'designer':
      return 'Designer';
    case 'implementer':
      return 'Implementer';
    case 'reviewer':
      return 'Reviewer';
    case 'supervisor':
      return 'Supervisor';
  }
}

/**
 * Semantic non-harness tones for RoleSlot badges (`docs/ui-design-spec.md` §1.1/§2.2).
 * NEVER uses `--harness-*` tokens (`codex`/`claude`/`droid`/`agy`), which are strictly
 * reserved for the 4 Harnesses (`ExecutorTriple`).
 */
export function getTeamRoleBadgeTone(role: RoleSlot): BadgeTone {
  if (typeof role !== 'string') return 'neutral';
  switch (role) {
    case 'orchestrator':
      return 'accent';
    case 'designer':
      return 'accent';
    case 'implementer':
      return 'success';
    case 'reviewer':
      return 'warning';
    case 'supervisor':
      return 'neutral';
  }
}

export function getHarnessBadgeTone(harness: HarnessKind): BadgeTone {
  switch (harness) {
    case 'codex':
      return 'codex';
    case 'claude':
      return 'claude';
    case 'agy':
      return 'agy';
    case 'droid':
      return 'droid';
  }
}

export function formatHarnessShortLabel(harness: HarnessKind): string {
  switch (harness) {
    case 'codex':
      return 'Codex';
    case 'claude':
      return 'Claude';
    case 'agy':
      return 'AGY';
    case 'droid':
      return 'Droid';
  }
}

export function formatTripleSummary(triple: ExecutorTriple): string {
  return `${formatHarnessShortLabel(triple.harness)} · ${triple.modelId} · ${triple.effort}`;
}

export function formatPermissionLabel(level: PermissionLevel): string {
  switch (level) {
    case 'read_only':
      return '只读';
    case 'supervised':
      return '监督审批';
    case 'full_auto':
      return '全自动';
  }
}

export function createBuiltinFlagshipTemplate(): TeamTemplateDto {
  return {
    templateId: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID,
    name: '旗舰 5 角色全栈团队（默认）',
    isBuiltin: true,
    updatedAtMs: 0,
    bindings: [
      {
        role: 'orchestrator',
        primaryTriple: { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
        channelId: 'default',
        fallbackTriples: [{ harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' }],
        permissionLevel: 'supervised',
      },
      {
        role: 'designer',
        primaryTriple: { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'high' },
        channelId: 'default',
        fallbackTriples: [],
        permissionLevel: 'supervised',
      },
      {
        role: 'implementer',
        primaryTriple: { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' },
        channelId: 'default',
        fallbackTriples: [
          { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
          { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' },
        ],
        permissionLevel: 'supervised',
      },
      {
        role: 'reviewer',
        primaryTriple: { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
        channelId: 'default',
        fallbackTriples: [{ harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' }],
        permissionLevel: 'read_only',
      },
      {
        role: 'supervisor',
        primaryTriple: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'medium' },
        channelId: 'default',
        fallbackTriples: [],
        permissionLevel: 'read_only',
      },
    ],
  };
}

export function cloneTeamTemplate(
  source: TeamTemplateDto,
  overrides?: { templateId?: string; name?: string; isBuiltin?: boolean },
): TeamTemplateDto {
  return {
    templateId: overrides?.templateId ?? source.templateId,
    name: overrides?.name ?? source.name,
    isBuiltin: overrides?.isBuiltin ?? source.isBuiltin,
    updatedAtMs: source.updatedAtMs,
    bindings: source.bindings.map((b) => ({
      role: typeof b.role === 'string' ? b.role : { custom: b.role.custom },
      primaryTriple: { ...b.primaryTriple },
      channelId: b.channelId ?? null,
      fallbackTriples: (b.fallbackTriples ?? []).map((fb) => ({ ...fb })),
      permissionLevel: isForcedReadOnlyRole(b.role) ? 'read_only' : b.permissionLevel,
    })),
  };
}

export function createNewCustomTemplateDraft(
  base?: TeamTemplateDto | null,
): TeamTemplateDto {
  const seed = base ?? createBuiltinFlagshipTemplate();
  const suffix = Math.random().toString(36).slice(2, 8);
  const baseName = base
    ? `${base.name.replace(/（内置默认）$/, '').slice(0, 48)} 副本`
    : '自定义 5 角色团队';
  return cloneTeamTemplate(seed, {
    templateId: `tpl-${Date.now().toString(36)}-${suffix}`,
    name: baseName,
    isBuiltin: false,
  });
}

export interface TeamTemplateValidationResult {
  valid: boolean;
  nameError: string | null;
  roleErrors: Record<string, string>;
  firstError: string | null;
}

export function validateTeamTemplateDraft(
  draft: TeamTemplateDto,
): TeamTemplateValidationResult {
  const roleErrors: Record<string, string> = {};
  const trimmedName = draft.name.trim();
  let nameError: string | null = null;
  if (trimmedName.length < TEAM_TEMPLATE_MIN_NAME_CHARS) {
    nameError = `模板名称至少需要 ${TEAM_TEMPLATE_MIN_NAME_CHARS} 个字符`;
  } else if (trimmedName.length > TEAM_TEMPLATE_MAX_NAME_CHARS) {
    nameError = `模板名称不得超过 ${TEAM_TEMPLATE_MAX_NAME_CHARS} 个字符`;
  }

  const presentKeys = new Set<string>();
  for (const binding of draft.bindings) {
    const key = roleSlotKey(binding.role);
    presentKeys.add(key);
    if (isForcedReadOnlyRole(binding.role) && binding.permissionLevel !== 'read_only') {
      roleErrors[key] = '审查者与监督者槽位受架构安全约束强制只读，不可授予写权限';
      continue;
    }
    if (!binding.primaryTriple.modelId.trim()) {
      roleErrors[key] = '请填写有效的主执行模型名称';
      continue;
    }
    if ((binding.fallbackTriples ?? []).length > TEAM_TEMPLATE_MAX_FALLBACKS) {
      roleErrors[key] = `角色备选链最多支持 ${TEAM_TEMPLATE_MAX_FALLBACKS} 项`;
      continue;
    }
    for (const fb of binding.fallbackTriples ?? []) {
      if (!fb.modelId.trim()) {
        roleErrors[key] = '角色备选链存在空模型名称，请补充或移除';
        break;
      }
    }
  }

  for (const core of CORE_FIVE_ROLES) {
    const key = roleSlotKey(core);
    if (!presentKeys.has(key)) {
      roleErrors[key] = `缺少必需核心槽位 ${formatTeamRoleShort(core)}`;
    }
  }

  const firstRoleErr = Object.values(roleErrors)[0] ?? null;
  const firstError = nameError ?? firstRoleErr;
  return {
    valid: firstError === null,
    nameError,
    roleErrors,
    firstError,
  };
}

export function sanitizeTemplateForSubmit(draft: TeamTemplateDto): TeamTemplateDto {
  return {
    templateId: draft.templateId.trim(),
    name: draft.name.trim(),
    isBuiltin: false,
    updatedAtMs: Date.now(),
    bindings: draft.bindings.map((b): RoleSlotBinding => {
      const clampedPrimary: ExecutorTriple = {
        harness: b.primaryTriple.harness,
        modelId: b.primaryTriple.modelId.trim(),
        effort: clampEffortForHarness(
          b.primaryTriple.harness,
          b.primaryTriple.modelId.trim(),
          b.primaryTriple.effort,
          null,
        ),
      };
      const cleanChannel = b.channelId?.trim() || null;
      const cleanFallbacks: ExecutorTriple[] = (b.fallbackTriples ?? []).map((fb) => ({
        harness: fb.harness,
        modelId: fb.modelId.trim(),
        effort: clampEffortForHarness(fb.harness, fb.modelId.trim(), fb.effort, null),
      }));
      return {
        role: b.role,
        primaryTriple: clampedPrimary,
        channelId: cleanChannel,
        fallbackTriples: cleanFallbacks,
        permissionLevel: isForcedReadOnlyRole(b.role) ? 'read_only' : b.permissionLevel,
      };
    }),
  };
}

export function buildDraftCopySummary(draft: TeamTemplateDto): string {
  const lines = [`团队模板草稿：${draft.name.trim() || '(未命名)'}`];
  for (const b of draft.bindings) {
    lines.push(
      `- ${formatTeamRoleShort(b.role)}: ${formatTripleSummary(b.primaryTriple)}${b.channelId ? ` [${b.channelId}]` : ''} (${formatPermissionLabel(b.permissionLevel)})`,
    );
  }
  return lines.join('\n');
}

export function defaultModelForHarness(harness: HarnessKind): {
  modelId: string;
  effort: EffortLevel;
} {
  switch (harness) {
    case 'codex':
      return { modelId: 'gpt-5.4', effort: 'xhigh' };
    case 'claude':
      return { modelId: 'claude-sonnet-4-6', effort: 'high' };
    case 'agy':
      return { modelId: 'gemini-3.1-pro-preview', effort: 'high' };
    case 'droid':
      return { modelId: 'droid-sonnet-4-6', effort: 'high' };
  }
}

export interface TeamTemplateDraftStorageRecord {
  draft: TeamTemplateDto;
  isNew: boolean;
  sourceUpdatedAtMs: number | null;
}

export function readTeamTemplateDraftStorage(
  hostId: string,
): TeamTemplateDraftStorageRecord | null {
  try {
    const raw = localStorage.getItem(`cc-agent-team-template-draft:${hostId}`);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== 'object') return null;
    const rec = parsed as Partial<TeamTemplateDraftStorageRecord> & Partial<TeamTemplateDto>;
    if (
      rec.draft &&
      typeof rec.draft.templateId === 'string' &&
      Array.isArray(rec.draft.bindings)
    ) {
      return {
        draft: rec.draft,
        isNew: Boolean(rec.isNew),
        sourceUpdatedAtMs:
          typeof rec.sourceUpdatedAtMs === 'number' ? rec.sourceUpdatedAtMs : null,
      };
    }
    if (typeof rec.templateId === 'string' && Array.isArray(rec.bindings)) {
      return {
        draft: rec as TeamTemplateDto,
        isNew: false,
        sourceUpdatedAtMs: typeof rec.updatedAtMs === 'number' ? rec.updatedAtMs : null,
      };
    }
    return null;
  } catch {
    return null;
  }
}

export function writeTeamTemplateDraftStorage(
  hostId: string,
  draft: TeamTemplateDto | TeamTemplateDraftStorageRecord | null,
  meta?: { isNew?: boolean; sourceUpdatedAtMs?: number | null },
): void {
  try {
    const key = `cc-agent-team-template-draft:${hostId}`;
    if (draft === null) {
      localStorage.removeItem(key);
    } else if ('draft' in draft) {
      localStorage.setItem(key, JSON.stringify(draft));
    } else {
      const record: TeamTemplateDraftStorageRecord = {
        draft,
        isNew: Boolean(meta?.isNew),
        sourceUpdatedAtMs: meta?.sourceUpdatedAtMs ?? null,
      };
      localStorage.setItem(key, JSON.stringify(record));
    }
  } catch {
    // Ignore storage quota errors
  }
}
