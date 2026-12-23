import type {
  ClientCommand,
  ExecutorTriple,
  HarnessKind,
  HostDoctorReport,
  HostToolKind,
  HostToolProbeItem,
  ProjectSummary,
} from '../../bridge/generated';
import { clampEffortForHarness } from '../quota/quotaResolution';

export interface ProjectSettingsFormState {
  defaultBranch: string;
  maxConcurrent: string;
  safeCommands: string[];
  deployCommand: string;
  fallbackChain: ExecutorTriple[];
}

export type ProjectSettingsFieldKey =
  | 'defaultBranch'
  | 'maxConcurrent'
  | 'safeCommands'
  | 'deployCommand'
  | 'fallbackChain';

export interface ProjectSettingsValidationResult {
  valid: boolean;
  defaultBranchError: string | null;
  maxConcurrentError: string | null;
  safeCommandsError: string | null;
  deployCommandError: string | null;
  fallbackChainError: string | null;
  firstInvalidField: ProjectSettingsFieldKey | null;
  primaryReason: string | null;
}

/** Single-source patch payload derived directly from ts-rs `ClientCommand` (`CS-09`). */
export type ProjectSettingsPatchPayload = Omit<
  Extract<ClientCommand, { type: 'update_project_settings' }>,
  'type' | 'project_id'
>;

const LAYER0_DIRECT_PATTERNS = [
  'diskutil erasedisk',
  'diskutil partitiondisk',
  'stop-computer',
  'restart-computer',
  'reg delete hklm',
  'reg.exe delete hklm',
  'del /f /s /q c:\\',
  'rd /s /q c:\\',
  'rmdir /s /q c:\\',
  'format c:',
  'cipher /w',
  'bcdedit',
  ':(){',
  'rm --no-preserve-root',
] as const;

const LAYER0_BLOCKED_BINS = new Set([
  'shutdown',
  'shutdown.exe',
  'reboot',
  'poweroff',
  'halt',
  'fdisk',
  'parted',
  'diskpart',
  'mke2fs',
  'logoff',
]);

const FORBIDDEN_SAFE_CMD_META = ['&&', '||', ';', '|', '$(', '`', '<(', '>(', '>', '<'] as const;

/**
 * Pure cross-platform path normalizer mirroring Rust `simplify_verbatim_and_drive_path` (`D2-08`).
 */
export function normalizeDisplayRepoPath(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return '';

  if (trimmed.startsWith('\\\\?\\')) {
    const rest = trimmed.slice(4);
    if (/^unc[\\/]/i.test(rest)) {
      const parts = rest.slice(4).split(/[\\/]+/).filter(Boolean);
      return parts.length > 0 ? `\\\\${parts.join('\\')}` : '\\\\';
    }
    if (/^[a-zA-Z]:([\\/]|$)/.test(rest)) {
      const drive = rest[0]!.toUpperCase();
      const parts = rest.slice(2).split(/[\\/]+/).filter(Boolean);
      return parts.length > 0 ? `${drive}:\\${parts.join('\\')}` : `${drive}:\\`;
    }
  }

  if (trimmed.startsWith('\\\\')) {
    const parts = trimmed.slice(2).split(/[\\/]+/).filter(Boolean);
    return parts.length > 0 ? `\\\\${parts.join('\\')}` : '\\\\';
  }

  if (/^[a-zA-Z]:([\\/]|$)/.test(trimmed)) {
    const drive = trimmed[0]!.toUpperCase();
    const parts = trimmed.slice(2).split(/[\\/]+/).filter(Boolean);
    return parts.length > 0 ? `${drive}:\\${parts.join('\\')}` : `${drive}:\\`;
  }

  const collapsed = trimmed.replace(/\/+/g, '/');
  return collapsed.length > 1 ? collapsed.replace(/\/+$/, '') : collapsed;
}

/**
 * Validates remote Git clone URL matching Rust `validate_clone_repo_url` 1:1 (`S-08` §三/§五).
 * Rejects `file://`, `http://`, `git://`, leading `-` option injection, and whitespace.
 */
export function validateCloneRepoUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return '请输入远程 Git 仓库地址';
  }
  if (
    trimmed.length > 1024 ||
    trimmed.startsWith('-') ||
    /[\s\u0000-\u001f]/.test(trimmed)
  ) {
    return '仅支持 https://、ssh:// 或 git@ 仓库地址';
  }

  if (trimmed.startsWith('https://') || trimmed.startsWith('ssh://')) {
    const rest = trimmed.startsWith('https://') ? trimmed.slice(8) : trimmed.slice(6);
    const slashIdx = rest.indexOf('/');
    if (slashIdx <= 0) {
      return '仅支持 https://、ssh:// 或 git@ 仓库地址';
    }
    const authority = rest.slice(0, slashIdx);
    const repoPath = rest.slice(slashIdx + 1);
    const host = (authority.split('@').pop() ?? '').split(':')[0] ?? '';
    if (!host || host.startsWith('-') || !repoPath || repoPath.startsWith('-')) {
      return '仅支持 https://、ssh:// 或 git@ 仓库地址';
    }
    return null;
  }

  if (trimmed.startsWith('git@')) {
    const rest = trimmed.slice(4);
    const colonIdx = rest.indexOf(':');
    if (colonIdx <= 0) {
      return '仅支持 https://、ssh:// 或 git@ 仓库地址';
    }
    const host = rest.slice(0, colonIdx);
    const repoPath = rest.slice(colonIdx + 1);
    if (
      !host ||
      host.startsWith('-') ||
      !/^[A-Za-z0-9._-]+$/.test(host) ||
      !repoPath ||
      repoPath.startsWith('-') ||
      repoPath.startsWith('/')
    ) {
      return '仅支持 https://、ssh:// 或 git@ 仓库地址';
    }
    return null;
  }

  return '仅支持 https://、ssh:// 或 git@ 仓库地址';
}

export function deriveDefaultCloneDirName(repoUrl: string): string {
  const clean = repoUrl.trim().split(/[?#]/)[0] ?? '';
  const noTrail = clean.replace(/[\\/]+$/, '');
  const seg = noTrail.split(/[\\/:]/).pop() ?? '';
  return seg.endsWith('.git') ? seg.slice(0, -4) : seg;
}

export function validateTargetDirName(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (
    trimmed.length > 128 ||
    trimmed === '.' ||
    trimmed === '..' ||
    trimmed.startsWith('-') ||
    /[\\/:]/.test(trimmed) ||
    /[\u0000-\u001f]/.test(trimmed)
  ) {
    return '目标目录名仅允许单层文件夹名，不可包含路径分隔符或以 - 开头';
  }
  return null;
}

/**
 * Checks Layer-0 constitutional destructive/shutdown guard (`FD-3` §3.1, `S-08` §三 row 6).
 * Mirrors Rust `check_layer0_dangerous_command` 1:1: strips quotes and splits on shell
 * command separators (`;`, `&`, `|`, `\n`, `(`, `)`) so `sh -c "rm -rf /"`,
 * `bash -lc 'shutdown -h now'`, `rm -rf "/"`, and `pnpm build;shutdown -h now` are all blocked
 * without false-positives across legitimate chained deploy commands like `pnpm build && rm -rf dist`.
 */
export function hitsLayer0DangerGuard(raw: string): boolean {
  const lower = raw.trim().toLowerCase();
  if (!lower) return false;
  const normalizedWs = lower.replace(/\s+/g, ' ');
  const dequotedWs = lower.replace(/["'`]/g, '').replace(/\s+/g, ' ');

  if (
    LAYER0_DIRECT_PATTERNS.some(
      (pat) => normalizedWs.includes(pat) || dequotedWs.includes(pat),
    )
  ) {
    return true;
  }

  const segments = lower.split(/[;&|\n()]+/);
  for (const segment of segments) {
    const tokens = segment
      .trim()
      .split(/\s+/)
      .map((t) => t.replace(/["'`]/g, ''))
      .filter(Boolean);
    for (let i = 0; i < tokens.length; i += 1) {
      const tok = tokens[i]!;
      const base = tok.split(/[\\/]/).pop() ?? tok;
      if (LAYER0_BLOCKED_BINS.has(base) || base.startsWith('mkfs')) {
        return true;
      }
      if (
        (base === 'init' || base === 'telinit') &&
        (tokens[i + 1] === '0' || tokens[i + 1] === '6')
      ) {
        return true;
      }
      if (tok === '-encodedcommand' || tok === '-enc' || tok === '-ec') {
        return true;
      }
      if (base === 'dd' && tokens.slice(i + 1).some((arg) => arg.startsWith('if='))) {
        return true;
      }
      if (base === 'rm') {
        let hasRecursive = false;
        let targetsRoot = false;
        for (const arg of tokens.slice(i + 1)) {
          if (arg.startsWith('-')) {
            if (arg.includes('r') || arg === '--recursive') hasRecursive = true;
            if (arg === '--no-preserve-root') targetsRoot = true;
          } else if (
            arg === '/' ||
            arg === '/*' ||
            arg === '~' ||
            arg === '~/' ||
            arg === '$home' ||
            arg === '${home}' ||
            arg === 'c:\\' ||
            arg === 'c:/'
          ) {
            targetsRoot = true;
          }
        }
        if (hasRecursive && targetsRoot) return true;
      }
    }
  }
  return false;
}

export function validateSafeCommandEntry(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return '安全命令前缀不能为空';
  if (trimmed.length > 256 || /[\u0000-\u001f]/.test(trimmed)) {
    return '安全命令前缀长度超限或包含非法控制字符';
  }
  if (hitsLayer0DangerGuard(trimmed)) {
    return '命中系统第 0 层高危安全护栏，禁止加入自动放行白名单';
  }
  if (FORBIDDEN_SAFE_CMD_META.some((op) => trimmed.includes(op))) {
    return '白名单仅允许单条原子命令前缀，不可包含管道、重定向或命令替换语法';
  }
  const firstTok = (trimmed.split(/\s+/)[0] ?? '').toLowerCase();
  if (firstTok === 'eval' || firstTok === 'exec') {
    return '安全命令白名单禁止登记 eval / exec 动态求值包装';
  }
  return null;
}

export function validateDeployCommand(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.length > 512 || /[\u0000-\u001f]/.test(trimmed)) {
    return '部署命令长度超限或包含非法控制字符';
  }
  if (hitsLayer0DangerGuard(trimmed)) {
    return '部署命令命中系统第 0 层高危安全护栏，已阻断';
  }
  return null;
}

export function validateBranchName(raw: string): string | null {
  const trimmed = raw.trim();
  if (
    !trimmed ||
    trimmed.length > 128 ||
    trimmed.startsWith('-') ||
    trimmed.includes('..') ||
    /[\s\u0000-\u001f]/.test(trimmed)
  ) {
    return '默认分支名不能为空，且不可包含空格或 ..';
  }
  return null;
}

export function validateMaxConcurrent(raw: string): string | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) {
    return '并行任务上限须为 1–16 的整数';
  }
  const parsed = Number.parseInt(trimmed, 10);
  if (!Number.isFinite(parsed) || parsed < 1 || parsed > 16) {
    return '并行任务上限须在 1 到 16 之间';
  }
  return null;
}

function normalizeFallbackChain(chain: readonly ExecutorTriple[]): ExecutorTriple[] {
  return chain.map((step) => ({
    harness: step.harness,
    modelId: step.modelId.trim(),
    effort: clampEffortForHarness(step.harness, step.modelId.trim(), step.effort, null),
  }));
}

function sameFallbackChain(a: readonly ExecutorTriple[], b: readonly ExecutorTriple[]): boolean {
  return JSON.stringify(normalizeFallbackChain(a)) === JSON.stringify(normalizeFallbackChain(b));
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
  if (!harnessProbes.some((p) => p.installed)) return new Set();
  const uninstalled = new Set<HarnessKind>();
  for (const p of harnessProbes) {
    if (!p.installed) uninstalled.add(p.tool as HarnessKind);
  }
  return uninstalled;
}

export function validateFallbackChain(
  chain: readonly ExecutorTriple[],
  doctorReport?: HostDoctorReport | null,
  checkInstalled = true,
): string | null {
  if (chain.length > 16) {
    return '项目降级链最多支持 16 项备选执行器';
  }
  const seen = new Set<string>();
  for (const step of chain) {
    const model = step.modelId.trim();
    if (!model || model.length > 128 || /[\u0000-\u001f]/.test(model)) {
      return '项目降级链中的模型 ID 不能为空且不可包含控制字符';
    }
    const effort = clampEffortForHarness(step.harness, model, step.effort, null);
    const key = `${step.harness}:${model.toLowerCase()}:${effort}`;
    if (seen.has(key)) {
      return '项目降级链中不可包含重复的执行器与模型档位组合';
    }
    seen.add(key);
  }
  if (checkInstalled && chain.length > 0) {
    const probedUninstalled = getProbedUninstalledHarnesses(doctorReport);
    if (
      probedUninstalled.size > 0 &&
      chain.every((step) => probedUninstalled.has(step.harness))
    ) {
      return '不可将未安装的执行器设为唯一降级目标，请先安装或添加宿主机已安装的备选执行器';
    }
  }
  return null;
}

export function projectToSettingsForm(project: ProjectSummary): ProjectSettingsFormState {
  return {
    defaultBranch: project.defaultBranch,
    maxConcurrent: String(project.maxConcurrent),
    safeCommands: [...project.safeCommands],
    deployCommand: project.deployCommand ?? '',
    fallbackChain: (project.fallbackChain ?? []).map((step) => ({ ...step })),
  };
}

export function validateProjectSettingsForm(
  form: ProjectSettingsFormState,
  doctorReport?: HostDoctorReport | null,
  baselineForm?: ProjectSettingsFormState | null,
): ProjectSettingsValidationResult {
  const defaultBranchError = validateBranchName(form.defaultBranch);
  const maxConcurrentError = validateMaxConcurrent(form.maxConcurrent);
  let safeCommandsError: string | null = null;
  for (const item of form.safeCommands) {
    const err = validateSafeCommandEntry(item);
    if (err) {
      safeCommandsError = err;
      break;
    }
  }
  const deployCommandError = validateDeployCommand(form.deployCommand);
  const fallbackWasTouched =
    !baselineForm || !sameFallbackChain(baselineForm.fallbackChain, form.fallbackChain);
  const fallbackChainError = validateFallbackChain(
    form.fallbackChain,
    doctorReport,
    fallbackWasTouched,
  );

  let firstInvalidField: ProjectSettingsFieldKey | null = null;
  let primaryReason: string | null = null;
  if (defaultBranchError) {
    firstInvalidField = 'defaultBranch';
    primaryReason = '默认分支名无效';
  } else if (maxConcurrentError) {
    firstInvalidField = 'maxConcurrent';
    primaryReason = '并行上限须在 1–16 之间';
  } else if (safeCommandsError) {
    firstInvalidField = 'safeCommands';
    primaryReason = '安全命令白名单存在非法项';
  } else if (deployCommandError) {
    firstInvalidField = 'deployCommand';
    primaryReason = '部署命令未通过安全校验';
  } else if (fallbackChainError) {
    firstInvalidField = 'fallbackChain';
    primaryReason = fallbackChainError;
  }

  return {
    valid: firstInvalidField === null,
    defaultBranchError,
    maxConcurrentError,
    safeCommandsError,
    deployCommandError,
    fallbackChainError,
    firstInvalidField,
    primaryReason,
  };
}

function sameStringList(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function buildProjectSettingsPatch(
  baseline: ProjectSettingsFormState,
  current: ProjectSettingsFormState,
): { patch: ProjectSettingsPatchPayload; isDirty: boolean } {
  const patch: ProjectSettingsPatchPayload = {};
  let isDirty = false;

  const baseBranch = baseline.defaultBranch.trim();
  const nextBranch = current.defaultBranch.trim();
  if (baseBranch !== nextBranch) {
    patch.default_branch = nextBranch;
    isDirty = true;
  }

  const baseConc = Number.parseInt(baseline.maxConcurrent.trim(), 10);
  const nextConc = Number.parseInt(current.maxConcurrent.trim(), 10);
  if (baseline.maxConcurrent.trim() !== current.maxConcurrent.trim() || baseConc !== nextConc) {
    if (Number.isFinite(nextConc)) {
      patch.max_concurrent = nextConc;
    }
    isDirty = true;
  }

  const baseCmds = baseline.safeCommands.map((s) => s.trim());
  const nextCmds = current.safeCommands.map((s) => s.trim());
  if (!sameStringList(baseCmds, nextCmds)) {
    patch.safe_commands = nextCmds;
    isDirty = true;
  }

  const baseDeploy = baseline.deployCommand.trim();
  const nextDeploy = current.deployCommand.trim();
  if (baseDeploy !== nextDeploy) {
    patch.deploy_command = nextDeploy ? nextDeploy : null;
    isDirty = true;
  }

  if (!sameFallbackChain(baseline.fallbackChain, current.fallbackChain)) {
    patch.fallback_chain = normalizeFallbackChain(current.fallbackChain);
    isDirty = true;
  }

  return { patch, isDirty };
}

export function getFirstDirtyProjectSettingKey(
  baseline: ProjectSettingsFormState,
  current: ProjectSettingsFormState,
): ProjectSettingsFieldKey | null {
  if (baseline.defaultBranch.trim() !== current.defaultBranch.trim()) return 'defaultBranch';
  if (baseline.maxConcurrent.trim() !== current.maxConcurrent.trim()) return 'maxConcurrent';
  if (!sameStringList(baseline.safeCommands, current.safeCommands)) return 'safeCommands';
  if (baseline.deployCommand.trim() !== current.deployCommand.trim()) return 'deployCommand';
  if (!sameFallbackChain(baseline.fallbackChain, current.fallbackChain)) return 'fallbackChain';
  return null;
}

/**
 * Merges a locally edited project draft onto a newer remote `ProjectUpdated` baseline:
 * keeps every field the user modified locally, while adopting sibling untouched fields
 * from the remote update so saving never clobbers another device's edits.
 */
export function mergeLocalProjectDraftOntoRemote(
  baseline: ProjectSettingsFormState,
  draft: ProjectSettingsFormState,
  remote: ProjectSettingsFormState,
): ProjectSettingsFormState {
  return {
    defaultBranch:
      baseline.defaultBranch.trim() !== draft.defaultBranch.trim()
        ? draft.defaultBranch
        : remote.defaultBranch,
    maxConcurrent:
      baseline.maxConcurrent.trim() !== draft.maxConcurrent.trim()
        ? draft.maxConcurrent
        : remote.maxConcurrent,
    safeCommands: !sameStringList(baseline.safeCommands, draft.safeCommands)
      ? [...draft.safeCommands]
      : [...remote.safeCommands],
    deployCommand:
      baseline.deployCommand.trim() !== draft.deployCommand.trim()
        ? draft.deployCommand
        : remote.deployCommand,
    fallbackChain: !sameFallbackChain(baseline.fallbackChain, draft.fallbackChain)
      ? draft.fallbackChain.map((s) => ({ ...s }))
      : remote.fallbackChain.map((s) => ({ ...s })),
  };
}
