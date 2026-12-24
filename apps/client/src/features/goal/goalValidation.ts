import type {
  GoalAcceptanceCriterion,
  GoalContractDto,
  GoalRunStatus,
  GoalStateSnapshot,
} from '../../bridge/generated';

export const GOAL_MIN_ITERATIONS = 1;
export const GOAL_MAX_ITERATIONS = 50;
export const GOAL_DEFAULT_MAX_ITERATIONS = 10;
export const GOAL_MIN_ROTATE_PERCENT = 50;
export const GOAL_MAX_ROTATE_PERCENT = 95;
export const GOAL_DEFAULT_ROTATE_PERCENT = 75;
export const GOAL_DEFAULT_COMPLETION_PROMISE = 'GOAL_CONTRACT_SATISFIED';
export const GOAL_MAX_OBJECTIVE_CHARS = 4_000;
export const GOAL_MAX_AC_COUNT = 50;

export interface GoalContractDraft {
  objective: string;
  acceptanceCriteria: GoalAcceptanceCriterion[];
  verifyCommand: string;
  maxIterations: string;
  autoRotateContext: boolean;
  contextRotatePercent: string;
  completionPromise: string;
}

export type GoalFieldKey =
  | 'objective'
  | 'acceptanceCriteria'
  | 'verifyCommand'
  | 'maxIterations'
  | 'contextRotatePercent';

export interface GoalValidationResult {
  valid: boolean;
  fieldErrors: {
    objective?: string;
    acceptanceCriteria?: string;
    criterionById: Record<string, string>;
    verifyCommand?: string;
    maxIterations?: string;
    contextRotatePercent?: string;
    ratchet?: string;
  };
  firstErrorField: GoalFieldKey | null;
  summaryReason: string | null;
}

const DIRECT_DANGEROUS_PATTERNS: readonly RegExp[] = [
  /(?:^|[;&|(\s])rm\s+-[a-zA-Z]*r[a-zA-Z]*f[a-zA-Z]*\s+(?:\/(?:\s|$|\*)|~(?:\/|\s|$)|--no-preserve-root)/i,
  /(?:^|[;&|(\s])rm\s+-[a-zA-Z]*f[a-zA-Z]*r[a-zA-Z]*\s+(?:\/(?:\s|$|\*)|~(?:\/|\s|$)|--no-preserve-root)/i,
  /(?:^|[;&|(\s])mkfs(?:\.[a-z0-9]+)?\b/i,
  /(?:^|[;&|(\s])dd\s+[^;&|\n]*\bof=\/dev\/(?:sd|nvme|disk|hd|vd|mmcblk)/i,
  /(?:^|[;&|(\s])(?:shutdown|reboot|poweroff|halt|init\s+[06]|telinit\s+[06]|stop-computer|restart-computer)\b/i,
  /(?:^|[;&|(\s])format\s+[a-z]:/i,
  /:\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;?\s*:/,
  /(?:^|[;&|(\s])remove-item\b[^;&|\n]*-recurse[^;&|\n]*-force[^;&|\n]*(?:[a-z]:\\|\/)(?:\s|$)/i,
];

function decodePowerShellUtf16LeBase64(b64: string): string | null {
  try {
    const clean = b64.replace(/\s+/g, '');
    if (!clean || clean.length % 4 !== 0) return null;
    const bin = typeof atob === 'function' ? atob(clean) : '';
    if (!bin || bin.length < 4 || bin.length % 2 !== 0) return null;
    let out = '';
    for (let i = 0; i + 1 < bin.length; i += 2) {
      const codeUnit = bin.charCodeAt(i) | (bin.charCodeAt(i + 1) << 8);
      out += String.fromCharCode(codeUnit);
    }
    return out;
  } catch {
    return null;
  }
}

/**
 * Client-side Layer-0 dangerous command mirror for `200 ms` inline preflight (`S-23` §二/§三).
 * The Host `CommandSafetyGuard` always remains the final authoritative enforcement gate.
 */
export function isDangerousVerifyCommand(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return false;
  if (DIRECT_DANGEROUS_PATTERNS.some((re) => re.test(trimmed))) {
    return true;
  }
  const psEncMatch = trimmed.match(
    /(?:powershell|pwsh)(?:\.exe)?\b[^\n]*?(?:-e|-en|-enc|-encodedcommand)\s+([A-Za-z0-9+/=]{8,})/i,
  );
  if (psEncMatch?.[1]) {
    const decoded = decodePowerShellUtf16LeBase64(psEncMatch[1]);
    if (decoded && DIRECT_DANGEROUS_PATTERNS.some((re) => re.test(decoded))) {
      return true;
    }
  }
  return false;
}

export function createEmptyGoalDraft(): GoalContractDraft {
  return {
    objective: '',
    acceptanceCriteria: [],
    verifyCommand: '',
    maxIterations: String(GOAL_DEFAULT_MAX_ITERATIONS),
    autoRotateContext: true,
    contextRotatePercent: String(GOAL_DEFAULT_ROTATE_PERCENT),
    completionPromise: GOAL_DEFAULT_COMPLETION_PROMISE,
  };
}

export function goalContractDtoToDraft(contract: GoalContractDto): GoalContractDraft {
  return {
    objective: contract.objective,
    acceptanceCriteria: contract.acceptanceCriteria.map((ac) => ({ ...ac })),
    verifyCommand: contract.verifyCommand ?? '',
    maxIterations: String(contract.maxIterations),
    autoRotateContext: contract.autoRotateContext,
    contextRotatePercent: String(contract.contextRotatePercent),
    completionPromise: contract.completionPromise || GOAL_DEFAULT_COMPLETION_PROMISE,
  };
}

export function draftToGoalContractDto(draft: GoalContractDraft): GoalContractDto {
  const parsedMax = Number.parseInt(draft.maxIterations.trim(), 10);
  const parsedRotate = Number.parseInt(draft.contextRotatePercent.trim(), 10);
  const trimmedVerify = draft.verifyCommand.trim();
  const trimmedPromise = draft.completionPromise.trim();

  const sanitizedRotate =
    Number.isInteger(parsedRotate) &&
    parsedRotate >= GOAL_MIN_ROTATE_PERCENT &&
    parsedRotate <= GOAL_MAX_ROTATE_PERCENT
      ? parsedRotate
      : GOAL_DEFAULT_ROTATE_PERCENT;

  return {
    objective: draft.objective.trim(),
    acceptanceCriteria: draft.acceptanceCriteria.map((ac, idx) => ({
      id: ac.id.trim() || `ac-${idx + 1}`,
      title: ac.title.trim(),
      passes: ac.passes,
      evidence: ac.evidence.trim(),
      locked: ac.locked || ac.passes,
    })),
    verifyCommand: trimmedVerify.length > 0 ? trimmedVerify : null,
    maxIterations: Number.isFinite(parsedMax) ? parsedMax : GOAL_DEFAULT_MAX_ITERATIONS,
    autoRotateContext: draft.autoRotateContext,
    contextRotatePercent: draft.autoRotateContext
      ? Number.isFinite(parsedRotate)
        ? parsedRotate
        : GOAL_DEFAULT_ROTATE_PERCENT
      : sanitizedRotate,
    completionPromise: trimmedPromise.length > 0 ? trimmedPromise : GOAL_DEFAULT_COMPLETION_PROMISE,
  };
}

export function nextCriterionId(criteria: readonly GoalAcceptanceCriterion[]): string {
  const used = new Set(criteria.map((c) => c.id));
  let idx = criteria.length + 1;
  while (used.has(`ac-${idx}`)) {
    idx += 1;
  }
  return `ac-${idx}`;
}

export function validateGoalContractDraft(
  draft: GoalContractDraft,
  existingContract?: GoalContractDto | null,
): GoalValidationResult {
  const criterionById: Record<string, string> = {};
  const fieldErrors: GoalValidationResult['fieldErrors'] = { criterionById };
  let firstErrorField: GoalFieldKey | null = null;
  const setFirst = (key: GoalFieldKey) => {
    if (firstErrorField === null) firstErrorField = key;
  };

  const trimmedObjective = draft.objective.trim();
  if (!trimmedObjective) {
    fieldErrors.objective = '请填写明确的目标描述';
    setFirst('objective');
  } else if (trimmedObjective.length > GOAL_MAX_OBJECTIVE_CHARS) {
    fieldErrors.objective = `目标描述不可超过 ${GOAL_MAX_OBJECTIVE_CHARS} 字符`;
    setFirst('objective');
  }

  if (draft.acceptanceCriteria.length === 0) {
    fieldErrors.acceptanceCriteria = '请至少添加 1 条可验证的验收标准';
    setFirst('acceptanceCriteria');
  } else if (draft.acceptanceCriteria.length > GOAL_MAX_AC_COUNT) {
    fieldErrors.acceptanceCriteria = `验收标准最多支持 ${GOAL_MAX_AC_COUNT} 条`;
    setFirst('acceptanceCriteria');
  } else {
    const seenIds = new Set<string>();
    for (const ac of draft.acceptanceCriteria) {
      if (!ac.title.trim()) {
        criterionById[ac.id] = '验收标准内容不可为空';
        setFirst('acceptanceCriteria');
      }
      if (seenIds.has(ac.id)) {
        criterionById[ac.id] = `验收标准标识 ${ac.id} 重复`;
        setFirst('acceptanceCriteria');
      }
      seenIds.add(ac.id);
    }
  }

  if (existingContract) {
    const draftById = new Map(draft.acceptanceCriteria.map((ac) => [ac.id, ac]));
    for (const prevAc of existingContract.acceptanceCriteria) {
      if (!prevAc.locked) continue;
      const candidate = draftById.get(prevAc.id);
      if (
        !candidate ||
        candidate.title.trim() !== prevAc.title.trim() ||
        !candidate.locked ||
        !candidate.passes
      ) {
        fieldErrors.ratchet = '检测到已锁定验收项被尝试篡改，棘轮保护已拦截并维持原锁定标准';
        setFirst('acceptanceCriteria');
        break;
      }
    }
  }

  if (draft.verifyCommand.trim() && isDangerousVerifyCommand(draft.verifyCommand)) {
    fieldErrors.verifyCommand = '验证命令命中系统安全护栏，禁止保存';
    setFirst('verifyCommand');
  }

  const maxIterRaw = draft.maxIterations.trim();
  const maxIter = /^\d+$/.test(maxIterRaw) ? Number.parseInt(maxIterRaw, 10) : Number.NaN;
  if (
    !Number.isInteger(maxIter) ||
    maxIter < GOAL_MIN_ITERATIONS ||
    maxIter > GOAL_MAX_ITERATIONS
  ) {
    fieldErrors.maxIterations = `最大迭代轮次须在 ${GOAL_MIN_ITERATIONS} 至 ${GOAL_MAX_ITERATIONS} 之间`;
    setFirst('maxIterations');
  }

  if (draft.autoRotateContext) {
    const rotRaw = draft.contextRotatePercent.trim();
    const rot = /^\d+$/.test(rotRaw) ? Number.parseInt(rotRaw, 10) : Number.NaN;
    if (
      !Number.isInteger(rot) ||
      rot < GOAL_MIN_ROTATE_PERCENT ||
      rot > GOAL_MAX_ROTATE_PERCENT
    ) {
      fieldErrors.contextRotatePercent = `上下文自动轮转阈值须在 ${GOAL_MIN_ROTATE_PERCENT}% 至 ${GOAL_MAX_ROTATE_PERCENT}% 之间`;
      setFirst('contextRotatePercent');
    }
  }

  const valid =
    !fieldErrors.objective &&
    !fieldErrors.acceptanceCriteria &&
    !fieldErrors.ratchet &&
    !fieldErrors.verifyCommand &&
    !fieldErrors.maxIterations &&
    !fieldErrors.contextRotatePercent &&
    Object.keys(criterionById).length === 0;

  let summaryReason: string | null = null;
  if (!valid) {
    if (fieldErrors.verifyCommand) {
      summaryReason = fieldErrors.verifyCommand;
    } else if (fieldErrors.ratchet) {
      summaryReason = fieldErrors.ratchet;
    } else if (fieldErrors.objective || fieldErrors.acceptanceCriteria) {
      summaryReason = '请填写目标与至少 1 条验收标准后再启用';
    } else if (Object.keys(criterionById).length > 0) {
      summaryReason = '请补全所有空白验收标准后再保存';
    } else {
      summaryReason =
        fieldErrors.maxIterations ??
        fieldErrors.contextRotatePercent ??
        'Goal 2.0 契约参数存在错误，请检查标注字段';
    }
  }

  return {
    valid,
    fieldErrors,
    firstErrorField,
    summaryReason,
  };
}

export function goalDraftStorageKey(hostId: string, taskId: string): string {
  return `cc-agent:goal-draft:${hostId}:${taskId}`;
}

export function readPersistedGoalDraft(hostId: string, taskId: string): GoalContractDraft | null {
  if (typeof localStorage === 'undefined') return null;
  try {
    const raw = localStorage.getItem(goalDraftStorageKey(hostId, taskId));
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<GoalContractDraft>;
    if (!parsed || typeof parsed !== 'object') return null;
    return {
      objective: typeof parsed.objective === 'string' ? parsed.objective : '',
      acceptanceCriteria: Array.isArray(parsed.acceptanceCriteria)
        ? parsed.acceptanceCriteria.map((ac, idx) => ({
            id: typeof ac?.id === 'string' && ac.id.trim() ? ac.id : `ac-${idx + 1}`,
            title: typeof ac?.title === 'string' ? ac.title : '',
            passes: Boolean(ac?.passes),
            evidence: typeof ac?.evidence === 'string' ? ac.evidence : '',
            locked: Boolean(ac?.locked),
          }))
        : [],
      verifyCommand: typeof parsed.verifyCommand === 'string' ? parsed.verifyCommand : '',
      maxIterations:
        typeof parsed.maxIterations === 'string'
          ? parsed.maxIterations
          : String(GOAL_DEFAULT_MAX_ITERATIONS),
      autoRotateContext:
        typeof parsed.autoRotateContext === 'boolean' ? parsed.autoRotateContext : true,
      contextRotatePercent:
        typeof parsed.contextRotatePercent === 'string'
          ? parsed.contextRotatePercent
          : String(GOAL_DEFAULT_ROTATE_PERCENT),
      completionPromise:
        typeof parsed.completionPromise === 'string'
          ? parsed.completionPromise
          : GOAL_DEFAULT_COMPLETION_PROMISE,
    };
  } catch {
    return null;
  }
}

export function writePersistedGoalDraft(
  hostId: string,
  taskId: string,
  draft: GoalContractDraft,
): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.setItem(goalDraftStorageKey(hostId, taskId), JSON.stringify(draft));
  } catch {
    // Ignore storage quota errors
  }
}

export function clearPersistedGoalDraft(hostId: string, taskId: string): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.removeItem(goalDraftStorageKey(hostId, taskId));
  } catch {
    // Ignore storage errors
  }
}

/**
 * Non-destructively merges remote locked-AC promotions into an unsaved dirty draft (`S-23` §4.2 row 5).
 * Preserves every unsaved edit made by the user while upgrading newly locked ACs to read-only locked.
 */
export function mergeRemoteGoalIntoDirtyDraft(
  draft: GoalContractDraft,
  remoteState: GoalStateSnapshot,
): { merged: GoalContractDraft; newlyLockedIds: string[] } {
  const remoteLockedById = new Map<string, GoalAcceptanceCriterion>();
  for (const ac of remoteState.contract.acceptanceCriteria) {
    if (ac.locked) {
      remoteLockedById.set(ac.id, ac);
    }
  }

  const newlyLockedIds: string[] = [];
  const seenIds = new Set<string>();
  const nextCriteria: GoalAcceptanceCriterion[] = draft.acceptanceCriteria.map((item) => {
    seenIds.add(item.id);
    const remoteLocked = remoteLockedById.get(item.id);
    if (remoteLocked) {
      if (!item.locked) newlyLockedIds.push(item.id);
      return {
        ...remoteLocked,
        passes: true,
        locked: true,
      };
    }
    return item;
  });

  // Restore any remotely locked AC the user had deleted before remote lock arrived
  for (const [id, remoteLocked] of remoteLockedById.entries()) {
    if (!seenIds.has(id)) {
      newlyLockedIds.push(id);
      nextCriteria.unshift({ ...remoteLocked, passes: true, locked: true });
    }
  }

  return {
    merged: {
      ...draft,
      acceptanceCriteria: nextCriteria,
    },
    newlyLockedIds,
  };
}

export function formatGoalDraftSummary(draft: GoalContractDraft): string {
  const lines: string[] = [
    `目标：${draft.objective.trim() || '(未填写)'}`,
    `验证命令：${draft.verifyCommand.trim() || '(未配置)'}`,
    `最大轮次：${draft.maxIterations} · 自动轮转：${draft.autoRotateContext ? `${draft.contextRotatePercent}%` : '关闭'}`,
    '验收标准：',
  ];
  draft.acceptanceCriteria.forEach((ac, idx) => {
    lines.push(`${idx + 1}. [${ac.locked ? '已锁定' : ac.passes ? '已通过' : '待完成'}] ${ac.title}`);
  });
  return lines.join('\n');
}

export function getGoalStatusMeta(status: GoalRunStatus): {
  label: string;
  tone: 'accent' | 'warning' | 'danger' | 'success' | 'neutral';
  pulse: boolean;
} {
  switch (status) {
    case 'armed_running':
      return { label: '自主闭环运行中', tone: 'accent', pulse: true };
    case 'paused':
      return { label: '已暂停续跑', tone: 'warning', pulse: false };
    case 'circuit_broken':
      return { label: '已熔断暂停', tone: 'danger', pulse: false };
    case 'completed':
      return { label: '已全部验收通过', tone: 'success', pulse: false };
    case 'stopped':
      return { label: '已终止 Goal', tone: 'neutral', pulse: false };
  }
}

export function countLockedCriteria(contract: GoalContractDto): {
  locked: number;
  passed: number;
  total: number;
} {
  let locked = 0;
  let passed = 0;
  for (const ac of contract.acceptanceCriteria) {
    if (ac.locked) locked += 1;
    if (ac.passes) passed += 1;
  }
  return { locked, passed, total: contract.acceptanceCriteria.length };
}

export function isRatchetViolationReason(reason: string | null | undefined): boolean {
  if (!reason) return false;
  return (
    reason.includes('GOAL_RATCHET_VIOLATION') ||
    reason.includes('棘轮锁已拦截') ||
    reason.includes('棘轮保护') ||
    reason.includes('篡改')
  );
}
