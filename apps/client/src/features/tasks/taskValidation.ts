import type {
  EffortLevel,
  HarnessModelDescriptor,
  HostDoctorReport,
  HostToolProbeItem,
  PermissionLevel,
  TaskDetail,
  TaskStatus,
  WorkMode,
} from '../../bridge/generated';
import type { BadgeTone } from '../../design-system';
import { validateBranchName } from '../projects/projectValidation';

export interface TaskStatusMeta {
  label: string;
  tone: BadgeTone;
  pulse: boolean;
}

/**
 * Supported M1 production harnesses (`CS-02` Zero-Stub redline:
 * strictly `Claude Code` & `Antigravity (AGY)` in `S-17`; `Codex` / `Droid` remain hidden until `S-18`/`S-19`).
 */
export type SupportedTaskHarness = 'claude' | 'agy';

export const CLAUDE_MODEL_OPTIONS: ReadonlyArray<{ id: string; label: string }> = [
  { id: 'claude-sonnet-4-6', label: 'claude-sonnet-4-6' },
  { id: 'claude-opus-4-6', label: 'claude-opus-4-6' },
];

export const CLAUDE_FALLBACK_MODELS: ReadonlyArray<HarnessModelDescriptor> = [
  {
    harness: 'claude',
    canonicalId: 'claude-sonnet-4-6',
    displayName: 'Claude Sonnet 4.6',
    aliases: ['sonnet', 'claude-sonnet'],
    supportedEfforts: ['low', 'medium', 'high', 'max'],
    supportsImages: true,
  },
  {
    harness: 'claude',
    canonicalId: 'claude-opus-4-6',
    displayName: 'Claude Opus 4.6',
    aliases: ['opus', 'claude-opus'],
    supportedEfforts: ['low', 'medium', 'high', 'max'],
    supportsImages: true,
  },
];

export const AGY_FALLBACK_MODELS: ReadonlyArray<HarnessModelDescriptor> = [
  {
    harness: 'agy',
    canonicalId: 'claude-opus-4-6',
    displayName: 'Antigravity · Claude Opus 4.6',
    aliases: ['opus', 'claude-4.6-opus'],
    supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
    supportsImages: true,
  },
  {
    harness: 'agy',
    canonicalId: 'gemini-2.5-pro',
    displayName: 'Antigravity · Gemini 2.5 Pro',
    aliases: ['gemini-pro'],
    supportedEfforts: ['low', 'medium', 'high', 'xhigh', 'max'],
    supportsImages: true,
  },
  {
    harness: 'agy',
    canonicalId: 'gemini-2.5-flash',
    displayName: 'Antigravity · Gemini 2.5 Flash',
    aliases: ['gemini-flash'],
    supportedEfforts: ['low', 'medium', 'high'],
    supportsImages: true,
  },
];

export const EFFORT_OPTIONS: ReadonlyArray<{ value: EffortLevel; label: string }> = [
  { value: 'low', label: '低' },
  { value: 'medium', label: '中' },
  { value: 'high', label: '高' },
  { value: 'xhigh', label: '极高' },
  { value: 'max', label: '极限' },
];

export const PERMISSION_LEVEL_OPTIONS: ReadonlyArray<{
  value: PermissionLevel;
  label: string;
  desc: string;
}> = [
  { value: 'read_only', label: '只读审查', desc: '仅分析与读取代码，不执行写入，不受主目录写互斥阻断' },
  { value: 'supervised', label: '受控审批', desc: '默认推荐：写操作与危险命令由人工确认' },
  { value: 'full_auto', label: '全自动执行', desc: '隔离 Worktree 内自动执行，仍受 Layer-0 硬护栏保护' },
];

export function validateTaskTitle(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return '请输入任务标题';
  }
  if (trimmed.length > 120) {
    return '任务标题不能超过 120 个字符';
  }
  return null;
}

export function validateTaskBaseBranch(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return '基线分支不能为空';
  }
  return validateBranchName(trimmed);
}

export function isTerminalTaskStatus(status: TaskStatus): boolean {
  return status === 'completed' || status === 'cancelled' || status === 'failed';
}

/**
 * Tasks may be cancelled unless already in final immutable terminal state (`S-09` §三 row 5:
 * `Completed | Cancelled`; `Failed` tasks remain cancellable cleanly).
 */
export function isCancellableTaskStatus(status: TaskStatus): boolean {
  return status !== 'completed' && status !== 'cancelled';
}

export function isActiveMainDirWriteTask(task: TaskDetail): boolean {
  return (
    task.workMode === 'main_dir' &&
    task.permissionLevel !== 'read_only' &&
    !isTerminalTaskStatus(task.status)
  );
}

export function findActiveMainDirWriteTask(
  tasks: readonly TaskDetail[],
  projectId: string,
): TaskDetail | null {
  return tasks.find((t) => t.projectId === projectId && isActiveMainDirWriteTask(t)) ?? null;
}

export function getTaskStatusMeta(status: TaskStatus): TaskStatusMeta {
  switch (status) {
    case 'planning':
      return { label: '规划中', tone: 'accent', pulse: true };
    case 'running':
      return { label: '执行中', tone: 'accent', pulse: true };
    case 'awaiting_approval':
      return { label: '等待审批', tone: 'warning', pulse: true };
    case 'paused_standby':
      return { label: '空闲就绪', tone: 'success', pulse: false };
    case 'under_review':
      return { label: '待审阅', tone: 'accent', pulse: false };
    case 'completed':
      return { label: '已完成', tone: 'success', pulse: false };
    case 'failed':
      return { label: '执行失败', tone: 'danger', pulse: false };
    case 'cancelled':
      return { label: '已取消', tone: 'neutral', pulse: false };
    case 'queued':
      return { label: '空闲就绪', tone: 'neutral', pulse: false };
  }
}

export function getPermissionLevelLabel(level: PermissionLevel): string {
  switch (level) {
    case 'read_only':
      return '只读审查';
    case 'supervised':
      return '受控审批';
    case 'full_auto':
      return '全自动执行';
  }
}

export function getWorkModeLabel(mode: WorkMode): string {
  return mode === 'worktree' ? '隔离 Worktree' : '主目录';
}

export function slugifyTaskTitle(title: string): string {
  let slug = '';
  let lastHyphen = false;
  for (const ch of title.trim()) {
    if (/^[a-zA-Z0-9]$/.test(ch)) {
      slug += ch.toLowerCase();
      lastHyphen = false;
    } else if (!lastHyphen && slug.length > 0) {
      slug += '-';
      lastHyphen = true;
    }
    if (slug.length >= 28) break;
  }
  const cleaned = slug.replace(/-+$/, '');
  return cleaned.length > 0 ? cleaned : 'task';
}

export function deriveBranchPreview(title: string, shortId = 'xxxxxx'): string {
  return `cc/${slugifyTaskTitle(title)}-${shortId}`;
}

export const LAB_MOCK_ENABLED =
  import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1';

export const MOCK_DEV_MODEL_ID = LAB_MOCK_ENABLED ? 'mock-scripted' : '';

export interface HarnessDoctorReadiness {
  /** True when CLI is installed and authenticated (`authState === 'ready'`), or when doctorReport is not provided yet. */
  ready: boolean;
  installed: boolean;
  authState: HostToolProbeItem['authState'];
  version: string | null;
}

export type ClaudeDoctorReadiness = HarnessDoctorReadiness;

export function parseHarnessDoctorReadiness(
  doctorReport: HostDoctorReport | null | undefined,
  harness: SupportedTaskHarness,
): HarnessDoctorReadiness {
  if (!doctorReport || !doctorReport.toolsJson) {
    return { ready: true, installed: true, authState: 'ready', version: null };
  }
  try {
    const items = JSON.parse(doctorReport.toolsJson) as HostToolProbeItem[];
    if (!Array.isArray(items) || items.length === 0) {
      return { ready: true, installed: true, authState: 'ready', version: null };
    }
    const found = items.find((item) => item.tool === harness);
    if (!found) {
      return { ready: false, installed: false, authState: 'auth_required', version: null };
    }
    return {
      ready: found.installed && found.authState === 'ready',
      installed: found.installed,
      authState: found.authState,
      version: found.version,
    };
  } catch {
    return { ready: true, installed: true, authState: 'ready', version: null };
  }
}

export function parseClaudeDoctorReadiness(
  doctorReport?: HostDoctorReport | null,
): ClaudeDoctorReadiness {
  return parseHarnessDoctorReadiness(doctorReport, 'claude');
}

export function resolveHarnessModels(
  doctorReport: HostDoctorReport | null | undefined,
  harness: SupportedTaskHarness,
): HarnessModelDescriptor[] {
  const discovered = (doctorReport?.discoveredModels ?? []).filter(
    (entry) => entry.harness === harness && entry.canonicalId.trim().length > 0,
  );
  if (discovered.length > 0) {
    return discovered;
  }
  return harness === 'agy' ? [...AGY_FALLBACK_MODELS] : [...CLAUDE_FALLBACK_MODELS];
}

export function resolveSupportedHarnessModel(
  doctorReport: HostDoctorReport | null | undefined,
  harness: SupportedTaskHarness,
  modelId?: string | null,
): string {
  const catalog = resolveHarnessModels(doctorReport, harness);
  const trimmed = modelId?.trim();
  if (trimmed) {
    const lower = trimmed.toLowerCase();
    const matched = catalog.find(
      (entry) =>
        entry.canonicalId.toLowerCase() === lower ||
        entry.aliases.some((alias) => alias.toLowerCase() === lower),
    );
    if (matched) {
      return matched.canonicalId;
    }
  }
  return catalog[0]!.canonicalId;
}

export function resolveSupportedEffortsForModel(
  models: readonly HarnessModelDescriptor[],
  modelId: string,
): EffortLevel[] {
  const matched = models.find((m) => m.canonicalId === modelId) ?? models[0];
  if (matched && matched.supportedEfforts.length > 0) {
    return [...matched.supportedEfforts];
  }
  return ['low', 'medium', 'high', 'max'];
}

export function clampEffortToSupported(
  effort: EffortLevel,
  supported: readonly EffortLevel[],
): EffortLevel {
  if (supported.includes(effort)) return effort;
  if (supported.includes('high')) return 'high';
  return supported[supported.length - 1] ?? 'high';
}

export function resolveSupportedClaudeModel(modelId?: string | null): string {
  return resolveSupportedHarnessModel(null, 'claude', modelId);
}
