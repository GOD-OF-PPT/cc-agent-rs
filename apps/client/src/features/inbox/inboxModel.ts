import type {
  ClientCommand,
  EffectiveSettings,
  HostSummary,
  PendingApprovalSummary,
  TaskAssetSummary,
  TaskDetail,
  UnifiedInboxItem,
  UnifiedInboxKind,
} from '../../bridge/generated';

export const INBOX_VIRTUALIZE_THRESHOLD = 50;
export const MUTE_ONE_HOUR_MS = 60 * 60 * 1000;
export const MUTE_TWENTY_FOUR_HOURS_MS = 24 * 60 * 60 * 1000;
export const MUTE_PERMANENT_SENTINEL = -1;
export const DEFAULT_PLAN_REJECT_FEEDBACK = '收件箱打回修订：请重新调整执行步骤';

export function urgencyRankForInboxKind(kind: UnifiedInboxKind): number {
  switch (kind) {
    case 'supervisor_escalation':
      return 0;
    case 'approval':
      return 1;
    case 'plan':
      return 2;
    case 'agents_md_sync':
      return 3;
    case 'design_asset':
      return 4;
  }
}

export function getInboxKindMeta(kind: UnifiedInboxKind): {
  label: string;
  tone: 'danger' | 'warning' | 'accent' | 'neutral';
  approveLabel: string;
  rejectLabel: string;
  approveActionVerb: string;
  rejectActionVerb: string;
} {
  switch (kind) {
    case 'supervisor_escalation':
      return {
        label: '监督升级告警',
        tone: 'danger',
        approveLabel: '确认并继续',
        rejectLabel: '暂停任务',
        approveActionVerb: '确认监督告警',
        rejectActionVerb: '暂停任务',
      };
    case 'approval':
      return {
        label: '权限审批',
        tone: 'warning',
        approveLabel: '批准并执行',
        rejectLabel: '拒绝',
        approveActionVerb: '批准审批',
        rejectActionVerb: '拒绝审批',
      };
    case 'plan':
      return {
        label: 'DAG 计划确认',
        tone: 'accent',
        approveLabel: '批准计划',
        rejectLabel: '打回修订',
        approveActionVerb: '批准计划',
        rejectActionVerb: '打回计划',
      };
    case 'agents_md_sync':
      return {
        label: 'AGENTS.md 同步',
        tone: 'accent',
        approveLabel: '同意写入',
        rejectLabel: '拒绝同步',
        approveActionVerb: '同意写入 AGENTS.md',
        rejectActionVerb: '拒绝同步 AGENTS.md',
      };
    case 'design_asset':
      return {
        label: '设计稿待采用',
        tone: 'warning',
        approveLabel: '采用设计稿',
        rejectLabel: '淘汰',
        approveActionVerb: '采用设计稿',
        rejectActionVerb: '淘汰设计稿',
      };
  }
}

/**
 * Evaluates whether `TaskDetail.mutedUntilMs` actively suppresses VAPID alerts at `nowMs` (`B-07`).
 * `-1` means permanently muted; `> nowMs` means timed mute active; `null`/`undefined`/`<= nowMs` means unmuted.
 */
export function isTaskMuteActive(
  mutedUntilMs: number | null | undefined,
  nowMs: number = Date.now(),
): boolean {
  if (mutedUntilMs === null || mutedUntilMs === undefined) return false;
  if (mutedUntilMs === MUTE_PERMANENT_SENTINEL) return true;
  return mutedUntilMs > nowMs;
}

export function formatMuteBadgeLabel(
  mutedUntilMs: number | null | undefined,
  nowMs: number = Date.now(),
): string | null {
  if (!isTaskMuteActive(mutedUntilMs, nowMs)) return null;
  if (mutedUntilMs === MUTE_PERMANENT_SENTINEL) {
    return '已永久静音';
  }
  const remainMs = Math.max(0, (mutedUntilMs as number) - nowMs);
  const remainMin = Math.ceil(remainMs / 60_000);
  if (remainMin < 60) {
    return `已静音（剩 ${remainMin}m）`;
  }
  const remainHours = Math.ceil(remainMin / 60);
  return `已静音（剩 ${remainHours}h）`;
}

export function formatWaitingDuration(createdAtMs: number, nowMs: number = Date.now()): string {
  const diffSec = Math.max(0, Math.floor((nowMs - createdAtMs) / 1000));
  if (diffSec < 60) return `${Math.max(1, diffSec)}s`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m`;
  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) return `${diffHours}h`;
  const diffDays = Math.floor(diffHours / 24);
  return `${diffDays}d`;
}

export function formatGlobalDndSummary(settings: EffectiveSettings | null | undefined): string {
  if (!settings?.dndStartHhmm || !settings?.dndEndHhmm) {
    return '全局免打扰：未启用';
  }
  const tz = settings.dndTimezone ? `（${settings.dndTimezone}）` : '';
  return `全局免打扰：${settings.dndStartHhmm} – ${settings.dndEndHhmm}${tz}`;
}

export function formatHostOsBadge(osKind: string): string {
  const norm = osKind.trim().toLowerCase();
  if (norm.includes('mac') || norm.includes('darwin')) return 'macOS';
  if (norm.includes('win')) return 'Win11';
  if (norm.includes('linux')) return 'Linux';
  return osKind || 'Host';
}

export function formatRouteTierCompact(
  routeTier: string | null | undefined,
  online: boolean,
  lanTransportKind?: string,
): string {
  if (!online || !routeTier || routeTier === 'offline') return '离线';
  switch (routeTier) {
    case 'tier0_ipc':
      return 'IPC';
    case 'tier1_lan_quic':
      return lanTransportKind === 'str0m_webrtc' ? '局域网直连 (str0m)' : 'LAN';
    case 'tier2_p2p_quic':
      return 'P2P';
    case 'tier3_relay_wss':
      return 'WSS';
    default:
      return '在线';
  }
}

function compactApprovalSummary(toolName: string, inputJson: string): string {
  const trimmed = inputJson.trim();
  if (!trimmed) return toolName;
  try {
    const parsed = JSON.parse(trimmed) as { command?: unknown; path?: unknown; rel_path?: unknown };
    if (typeof parsed.command === 'string' && parsed.command.trim()) {
      const cmd = parsed.command.trim();
      return `${toolName} · ${cmd.length > 72 ? `${cmd.slice(0, 72)}…` : cmd}`;
    }
    if (typeof parsed.path === 'string' && parsed.path.trim()) {
      return `${toolName} · ${parsed.path.trim()}`;
    }
    if (typeof parsed.rel_path === 'string' && parsed.rel_path.trim()) {
      return `${toolName} · ${parsed.rel_path.trim()}`;
    }
  } catch {
    // Non-JSON or partial preview string
  }
  return `${toolName} · ${trimmed.length > 72 ? `${trimmed.slice(0, 72)}…` : trimmed}`;
}

function isTerminalTaskStatus(status: TaskDetail['status']): boolean {
  return status === 'completed' || status === 'cancelled';
}

export interface UnifiedInboxSynthesisInput {
  hosts: readonly HostSummary[];
  tasksByHost: Readonly<Record<string, readonly TaskDetail[]>>;
  pendingApprovalsByHost: Readonly<Record<string, readonly PendingApprovalSummary[]>>;
  taskAssetsByScope: Readonly<Record<string, readonly TaskAssetSummary[]>>;
  hostFilter?: string | null;
  nowMs?: number;
}

/**
 * Pure read-only cross-Host Unified Inbox synthesizer (`DG-3` / `S-29` §一 #2 & §五).
 * Matches `crates/cc-client-core/src/pool.rs::list_unified_inbox` ordering verbatim:
 * `(urgencyRank, createdAtMs, hostId, itemId)`.
 */
export function synthesizeUnifiedInboxItems(
  input: UnifiedInboxSynthesisInput,
): UnifiedInboxItem[] {
  const nowMs = input.nowMs ?? Date.now();
  const items: UnifiedInboxItem[] = [];

  for (const host of input.hosts) {
    if (input.hostFilter && host.hostId !== input.hostFilter) {
      continue;
    }
    const tasks = input.tasksByHost[host.hostId] ?? [];
    const taskById = new Map<string, TaskDetail>();
    for (const task of tasks) {
      taskById.set(task.taskId, task);
    }

    const approvals = input.pendingApprovalsByHost[host.hostId] ?? [];
    for (const appr of approvals) {
      const owningTask = taskById.get(appr.taskId);
      if (owningTask && (isTerminalTaskStatus(owningTask.status) || Boolean(owningTask.archivedAtMs))) {
        continue;
      }
      const muted = owningTask ? isTaskMuteActive(owningTask.mutedUntilMs, nowMs) : false;
      items.push({
        itemId: `${host.hostId}:approval:${appr.approvalId}`,
        hostId: host.hostId,
        hostAlias: host.alias,
        projectId: owningTask?.projectId ?? '',
        taskId: appr.taskId,
        taskTitle: owningTask?.title ?? appr.taskId,
        kind: 'approval',
        urgencyRank: urgencyRankForInboxKind('approval'),
        summary: compactApprovalSummary(appr.toolName, appr.inputJson),
        muted,
        createdAtMs: appr.createdAtMs,
        approvalId: appr.approvalId,
        planId: null,
        proposalId: null,
        assetBlake3Hex: null,
        escalationId: null,
      });
    }

    for (const task of tasks) {
      if (isTerminalTaskStatus(task.status) || Boolean(task.archivedAtMs)) {
        continue;
      }
      const muted = isTaskMuteActive(task.mutedUntilMs, nowMs);

      const escalation = task.teamTopology?.supervisor?.activeEscalation;
      if (escalation && !escalation.acknowledged) {
        items.push({
          itemId: `${host.hostId}:escalation:${escalation.escalationId}`,
          hostId: host.hostId,
          hostAlias: host.alias,
          projectId: task.projectId,
          taskId: task.taskId,
          taskTitle: task.title,
          kind: 'supervisor_escalation',
          urgencyRank: urgencyRankForInboxKind('supervisor_escalation'),
          summary: escalation.summary,
          muted,
          createdAtMs: escalation.createdAtMs,
          approvalId: null,
          planId: null,
          proposalId: null,
          assetBlake3Hex: null,
          escalationId: escalation.escalationId,
        });
      }

      const plan = task.activePlan;
      if (plan && plan.status === 'pending_approval') {
        const planSummary =
          plan.summary && plan.summary.trim().length > 0
            ? plan.summary.trim()
            : `${plan.steps.length} 步 DAG 执行计划待确认`;
        items.push({
          itemId: `${host.hostId}:plan:${plan.planId}`,
          hostId: host.hostId,
          hostAlias: host.alias,
          projectId: task.projectId,
          taskId: task.taskId,
          taskTitle: task.title,
          kind: 'plan',
          urgencyRank: urgencyRankForInboxKind('plan'),
          summary: planSummary,
          muted,
          createdAtMs: plan.createdAtMs,
          approvalId: null,
          planId: plan.planId,
          proposalId: null,
          assetBlake3Hex: null,
          escalationId: null,
        });
      }

      const proposals = task.teamTopology?.agentsMdProposals ?? [];
      for (const prop of proposals) {
        if (prop.status !== 'pending_approval') continue;
        items.push({
          itemId: `${host.hostId}:agents_md:${prop.proposalId}`,
          hostId: host.hostId,
          hostAlias: host.alias,
          projectId: task.projectId,
          taskId: task.taskId,
          taskTitle: task.title,
          kind: 'agents_md_sync',
          urgencyRank: urgencyRankForInboxKind('agents_md_sync'),
          summary: prop.rationale,
          muted,
          createdAtMs: prop.createdAtMs,
          approvalId: null,
          planId: null,
          proposalId: prop.proposalId,
          assetBlake3Hex: null,
          escalationId: null,
        });
      }

      const assets = input.taskAssetsByScope[`${host.hostId}:${task.taskId}`] ?? [];
      for (const asset of assets) {
        if (asset.state !== 'pending') continue;
        const assetSummary =
          asset.prompt && asset.prompt.trim().length > 0
            ? asset.prompt.trim()
            : `${asset.width}×${asset.height} 视觉设计稿待采用`;
        items.push({
          itemId: `${host.hostId}:asset:${asset.blake3Hex}`,
          hostId: host.hostId,
          hostAlias: host.alias,
          projectId: task.projectId,
          taskId: task.taskId,
          taskTitle: task.title,
          kind: 'design_asset',
          urgencyRank: urgencyRankForInboxKind('design_asset'),
          summary: assetSummary,
          muted,
          createdAtMs: asset.createdAtMs,
          approvalId: null,
          planId: null,
          proposalId: null,
          assetBlake3Hex: asset.blake3Hex,
          escalationId: null,
        });
      }
    }
  }

  items.sort((a, b) => {
    if (a.urgencyRank !== b.urgencyRank) return a.urgencyRank - b.urgencyRank;
    if (a.createdAtMs !== b.createdAtMs) return a.createdAtMs - b.createdAtMs;
    if (a.hostId !== b.hostId) return a.hostId < b.hostId ? -1 : 1;
    if (a.itemId !== b.itemId) return a.itemId < b.itemId ? -1 : 1;
    return 0;
  });

  return items;
}

export function countUnmutedInboxItemsByHost(
  items: readonly UnifiedInboxItem[],
): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const item of items) {
    if (item.muted) continue;
    counts[item.hostId] = (counts[item.hostId] ?? 0) + 1;
  }
  return counts;
}

export function buildInlineDecisionCommand(
  item: UnifiedInboxItem,
  action: 'approve' | 'reject',
): ClientCommand | null {
  switch (item.kind) {
    case 'supervisor_escalation':
      if (!item.escalationId) return null;
      return {
        type: 'resolve_supervisor_escalation',
        task_id: item.taskId,
        escalation_id: item.escalationId,
        steer_prompt: null,
        pause_task: action === 'reject',
      };
    case 'approval':
      if (!item.approvalId) return null;
      return {
        type: 'resolve_approval',
        approval_id: item.approvalId,
        decision: action === 'approve' ? 'allow_once' : 'reject',
        updated_input_json: null,
        trust_prefix: null,
      };
    case 'plan':
      if (!item.planId) return null;
      return {
        type: 'decide_plan',
        plan_id: item.planId,
        approved: action === 'approve',
        feedback: action === 'reject' ? DEFAULT_PLAN_REJECT_FEEDBACK : null,
      };
    case 'agents_md_sync':
      if (!item.proposalId) return null;
      return {
        type: 'decide_agents_md_sync',
        task_id: item.taskId,
        proposal_id: item.proposalId,
        approved: action === 'approve',
      };
    case 'design_asset':
      if (!item.assetBlake3Hex) return null;
      return {
        type: 'adopt_asset',
        task_id: item.taskId,
        blake3_hex: item.assetBlake3Hex,
        adopt: action === 'approve',
      };
  }
}
