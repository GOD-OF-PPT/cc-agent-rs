import type {
  AppError,
  EffortLevel,
  ExecutorTriple,
  HarnessKind,
  OptimizationConsoleSnapshotDto,
  OptimizationDiffTier,
  OptimizationFindingDto,
  OptimizationFindingSeverity,
  OptimizationFindingStatus,
  OptimizationRole,
  OptimizationRoleReceiptDto,
  OptimizationRoleStatus,
  OptimizationRunDisposition,
  OptimizationRunDto,
  OptimizationSurfaceKind,
  ProjectFeatureNodeDto,
  RemoteBaselineState,
} from '../../bridge/generated';
import type { BadgeTone } from '../../design-system';

export interface OptimizationInboxProposal {
  hostId: string;
  hostAlias: string;
  projectId: string;
  projectName: string;
  run: OptimizationRunDto;
}

export interface OptimizationSettledPeerNotice {
  runId: string;
  hostId: string;
  hostAlias: string;
  projectName: string;
  nodeKey: string;
  disposition: 'merged' | 'auto_merged' | 'discarded';
  actorLabel: string;
  settledAtMs: number;
}

export interface FeatureTreeDomainGroup {
  l1: ProjectFeatureNodeDto;
  l2Groups: Array<{
    l2: ProjectFeatureNodeDto;
    l3Children: ProjectFeatureNodeDto[];
  }>;
}

export const OPTIMIZATION_ROLES_ORDER: readonly OptimizationRole[] = [
  'scanner',
  'architect',
  'implementer',
  'reviewer',
  'tester',
  'evolver',
];

export const OPTIMIZATION_ROLE_META: Record<
  OptimizationRole,
  { label: string; shortLabel: string; readOnly: boolean; summary: string }
> = {
  scanner: {
    label: 'Scanner',
    shortLabel: '① 扫描',
    readOnly: true,
    summary: '只读巡检 + BLAKE3 守卫 + 认领问题池',
  },
  architect: {
    label: 'Architect',
    shortLabel: '② 架构',
    readOnly: true,
    summary: '只读规划 + 最多 4 生产文件白名单',
  },
  implementer: {
    label: 'Implementer',
    shortLabel: '③ 实现',
    readOnly: false,
    summary: '隔离 Worktree 内实施定向修改',
  },
  reviewer: {
    label: 'Reviewer',
    shortLabel: '④ 审查',
    readOnly: true,
    summary: '只读增量 Hunk 复审 + BLAKE3 校验',
  },
  tester: {
    label: 'Tester',
    shortLabel: '⑤ 验证',
    readOnly: false,
    summary: '补齐单测 + 四重门禁快检',
  },
  evolver: {
    label: 'Evolver',
    shortLabel: '⑥ 沉淀',
    readOnly: true,
    summary: '验证提交后回写 System 1 记忆底座',
  },
};

export const HARNESS_OPTIONS: readonly HarnessKind[] = ['claude', 'codex', 'agy', 'droid'];
export const EFFORT_OPTIONS: readonly EffortLevel[] = ['low', 'medium', 'high'];

export const HARNESS_LABELS: Record<HarnessKind, string> = {
  claude: 'Claude',
  codex: 'Codex',
  agy: 'AGY',
  droid: 'Droid',
};

export const EFFORT_LABELS: Record<EffortLevel, string> = {
  low: '低',
  medium: '中',
  high: '高',
  xhigh: '极高',
  max: '最大',
};

export const DEFAULT_TRIPLE_BY_HARNESS: Record<HarnessKind, ExecutorTriple> = {
  claude: { harness: 'claude', modelId: 'claude-sonnet-4-6', effort: 'high' },
  codex: { harness: 'codex', modelId: 'gpt-5.4', effort: 'high' },
  agy: { harness: 'agy', modelId: 'gemini-3-pro', effort: 'medium' },
  droid: { harness: 'droid', modelId: 'droid-sonnet-4-6', effort: 'medium' },
};

const ZH_NUM = new Intl.NumberFormat('zh-CN');
const ZH_DATETIME = new Intl.DateTimeFormat('zh-CN', {
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
});

export function formatZhNumber(value: number): string {
  return ZH_NUM.format(value);
}

export function formatZhTimestamp(ms: number | null | undefined): string {
  if (!ms || !Number.isFinite(ms)) return '—';
  return ZH_DATETIME.format(new Date(ms));
}

export function formatDurationMs(ms: number): string {
  const safe = Math.max(0, ms);
  if (safe < 1_000) return `${formatZhNumber(Math.round(safe))} ms`;
  return `${(safe / 1_000).toFixed(1)} s`;
}

export function getSurfaceKindMeta(kind: OptimizationSurfaceKind): {
  label: string;
  tone: BadgeTone;
} {
  switch (kind) {
    case 'ui_ux':
      return { label: 'UiUx', tone: 'accent' };
    case 'backend_state':
      return { label: 'BackendState', tone: 'warning' };
    case 'host_runtime':
      return { label: 'HostRuntime', tone: 'neutral' };
  }
}

export function getBaselineStateMeta(state: RemoteBaselineState): {
  label: string;
  tone: BadgeTone;
} {
  switch (state) {
    case 'synced':
      return { label: '远端基线已对齐', tone: 'success' };
    case 'fast_forwarded':
      return { label: '远端快进对齐', tone: 'success' };
    case 'branched_from_origin':
      return { label: '远端分支切出', tone: 'accent' };
    case 'local_ahead':
      return { label: '本地领先基线', tone: 'warning' };
    case 'diverged':
      return { label: '远端分叉（强制审阅）', tone: 'warning' };
  }
}

export function getDispositionMeta(disposition: OptimizationRunDisposition): {
  label: string;
  tone: BadgeTone;
} {
  switch (disposition) {
    case 'preparing':
      return { label: '准备沙箱', tone: 'accent' };
    case 'running':
      return { label: '6 角色运行中', tone: 'accent' };
    case 'review_ready':
      return { label: '待审阅合入', tone: 'warning' };
    case 'merged':
      return { label: '已批准合入', tone: 'success' };
    case 'auto_merged':
      return { label: '低风险自动合入', tone: 'success' };
    case 'healthy_noop':
      return { label: '健康无需修改', tone: 'neutral' };
    case 'discarded':
      return { label: '已丢弃并回写反馈', tone: 'neutral' };
    case 'gate_failed':
      return { label: '四重门禁拦截', tone: 'danger' };
    case 'readonly_mutated':
      return { label: '只读篡改已回滚', tone: 'danger' };
  }
}

export function getRoleStatusMeta(status: OptimizationRoleStatus): {
  label: string;
  tone: BadgeTone;
} {
  switch (status) {
    case 'pending':
      return { label: '等待中', tone: 'neutral' };
    case 'running':
      return { label: '执行中', tone: 'accent' };
    case 'passed':
      return { label: '通过', tone: 'success' };
    case 'rework_requested':
      return { label: '返工复审', tone: 'warning' };
    case 'healthy_noop':
      return { label: '健康跳过', tone: 'neutral' };
    case 'failed':
      return { label: '失败', tone: 'danger' };
    case 'mutated_violation':
      return { label: '只读违例', tone: 'danger' };
  }
}

export function getDiffTierMeta(tier: OptimizationDiffTier): {
  label: string;
  shortLabel: string;
  tone: BadgeTone;
} {
  switch (tier) {
    case 'live_worktree':
      return {
        label: 'Tier 1 实时 · 隔离 Worktree',
        shortLabel: 'Tier 1 实时',
        tone: 'accent',
      };
    case 'offline_snapshot':
      return {
        label: 'Tier 2 快照 · 离线脱敏 Diff',
        shortLabel: 'Tier 2 快照',
        tone: 'success',
      };
    case 'merge_commit_backfill':
      return {
        label: 'Tier 3 提交回填 · 合并提交还原',
        shortLabel: 'Tier 3 提交回填',
        tone: 'warning',
      };
  }
}

export function getFindingStatusMeta(status: OptimizationFindingStatus): {
  label: string;
  tone: BadgeTone;
} {
  switch (status) {
    case 'open':
      return { label: '待认领', tone: 'warning' };
    case 'claimed':
      return { label: '沙箱修复中', tone: 'accent' };
    case 'resolved':
      return { label: '已结项', tone: 'success' };
    case 'skipped_poison_pill':
      return { label: '毒丸隔离', tone: 'danger' };
  }
}

export function getFindingSeverityMeta(severity: OptimizationFindingSeverity): {
  label: string;
  tone: BadgeTone;
} {
  switch (severity) {
    case 'high':
      return { label: '高优', tone: 'danger' };
    case 'medium':
      return { label: '常规', tone: 'warning' };
    case 'low':
      return { label: '建议', tone: 'neutral' };
  }
}

export function isReceiptBlake3Clean(receipt: OptimizationRoleReceiptDto): boolean {
  if (!receipt.blake3Before || !receipt.blake3After) return true;
  if (OPTIMIZATION_ROLE_META[receipt.role].readOnly) {
    return receipt.blake3Before === receipt.blake3After;
  }
  return true;
}

export function computeCooldownRemainingHours(
  node: ProjectFeatureNodeDto,
  nowMs: number,
): number | null {
  const candidates = [node.failureCooldownUntilMs, node.healthyCooldownUntilMs].filter(
    (v): v is number => typeof v === 'number' && v > nowMs,
  );
  if (candidates.length === 0) return null;
  const maxUntil = Math.max(...candidates);
  return Math.max(1, Math.ceil((maxUntil - nowMs) / 3_600_000));
}

export function buildFeatureTreeHierarchy(
  nodes: readonly ProjectFeatureNodeDto[],
): FeatureTreeDomainGroup[] {
  const l1Nodes = nodes.filter((n) => n.level === 1);
  const l2Nodes = nodes.filter((n) => n.level === 2);
  const l3Nodes = nodes.filter((n) => n.level === 3);

  return l1Nodes.map((l1) => {
    const l2Children = l2Nodes.filter((n) => n.parentKey === l1.nodeKey);
    return {
      l1,
      l2Groups: l2Children.map((l2) => ({
        l2,
        l3Children: l3Nodes.filter((n) => n.parentKey === l2.nodeKey),
      })),
    };
  });
}

export function validateFiveFieldCron(expr: string): string | null {
  const parts = expr.trim().split(/\s+/).filter(Boolean);
  if (parts.length !== 5) {
    return '请填写标准 5 段 Cron 表达式（例如：0 3 * * *）';
  }
  const fieldRe = /^[0-9*,/-]+$/;
  for (const part of parts) {
    if (!fieldRe.test(part)) {
      return `Cron 字段「${part}」包含非法字符`;
    }
  }
  return null;
}

export function isStructuredAppError(err: unknown): err is AppError {
  return (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    'summary' in err &&
    'recovery' in err
  );
}

export function normalizeOptimizerError(err: unknown, hostLabel?: string): AppError {
  if (isStructuredAppError(err)) return err;
  const msg =
    typeof err === 'object' && err !== null && 'message' in err && typeof err.message === 'string'
      ? err.message
      : '自优化操作失败，请稍后重试';
  return {
    code: 'INTERNAL_ERROR',
    hostId: hostLabel ?? null,
    harness: null,
    summary: msg,
    recovery: { kind: 'retry_operation', label: '重试操作' },
  };
}

export function collectReviewReadyProposals(
  snapshotsByHostProject: Readonly<Record<string, OptimizationConsoleSnapshotDto>>,
  hostAliasById: Readonly<Record<string, string>>,
  projectNameByHostProject: Readonly<Record<string, string>>,
): OptimizationInboxProposal[] {
  const proposals: OptimizationInboxProposal[] = [];
  for (const [key, snap] of Object.entries(snapshotsByHostProject)) {
    const sepIdx = key.indexOf(':');
    if (sepIdx <= 0) continue;
    const hostId = key.slice(0, sepIdx);
    const projectId = key.slice(sepIdx + 1);
    const hostAlias = hostAliasById[hostId] ?? hostId;
    const projectName = projectNameByHostProject[key] ?? projectId;
    for (const run of snap.recentRuns) {
      if (run.disposition === 'review_ready') {
        proposals.push({
          hostId,
          hostAlias,
          projectId,
          projectName,
          run,
        });
      }
    }
  }
  proposals.sort((a, b) => b.run.startedAtMs - a.run.startedAtMs);
  return proposals;
}

export function filterFindingsByStatus(
  findings: readonly OptimizationFindingDto[],
  statusFilter: OptimizationFindingStatus | 'all',
): OptimizationFindingDto[] {
  if (statusFilter === 'all') return [...findings];
  return findings.filter((f) => f.status === statusFilter);
}
