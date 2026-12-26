import type {
  EventEnvelope,
  HostSummary,
  SearchHit,
} from '../../bridge/generated';

export interface PaletteQuickCommand {
  id: string;
  label: string;
  description: string;
  keywords: readonly string[];
  shortcut?: readonly string[];
  badgeText?: string;
  badgeTone?: 'neutral' | 'accent' | 'warning' | 'success' | 'danger';
  hostId?: string;
  action:
    | { kind: 'switch_host'; hostId: string }
    | { kind: 'open_inbox' }
    | { kind: 'set_main_view'; view: 'stream' | 'kanban' }
    | { kind: 'open_quota_dashboard' }
    | { kind: 'open_cron' }
    | { kind: 'open_worktree_gc' }
    | { kind: 'open_optimizer' }
    | { kind: 'open_settings' }
    | { kind: 'open_quick_approval' }
    | { kind: 'toggle_theme' };
}

export interface HighlightSegment {
  text: string;
  matched: boolean;
}

export function extractSearchableEventText(env: EventEnvelope): string {
  const ev = env.event;
  switch (ev.kind) {
    case 'turn_started':
      return ev.prompt;
    case 'message_completed':
      return ev.full_text;
    case 'message_delta':
    case 'thinking_delta':
      return ev.text;
    case 'tool_call_started':
      return `${ev.title} ${ev.summary}`;
    case 'tool_call_output_delta':
      return ev.chunk;
    case 'approval_requested':
      return `${ev.tool_name} ${ev.input_json}`;
    case 'plan_submitted':
      return `${ev.summary ?? ''} ${ev.steps_json}`.trim();
    case 'supervisor_noted':
      return `${ev.note} ${ev.escalation?.summary ?? ''}`.trim();
    case 'agents_md_sync_proposed':
      return `${ev.proposal.rationale} AGENTS.md`;
    case 'handoff_prepared':
      return `${ev.preview_markdown ?? ''} ${ev.artifact_path}`.trim();
    case 'goal_iterated':
      return ev.verify_output_excerpt ?? '';
    case 'task_created':
      return `${ev.task.title} ${ev.task.branchName ?? ''}`.trim();
    case 'project_registered':
    case 'project_updated':
      return `${ev.project.name} ${ev.project.repoPath}`.trim();
    case 'turn_steered':
      return ev.text;
    case 'asset_produced':
      return `${ev.prompt ?? ''} ${ev.rel_path ?? ''}`.trim();
    case 'turn_failed':
      return ev.error.summary;
    default:
      return '';
  }
}

export function buildMatchedSnippet(text: string, query: string, maxChars = 140): string {
  const normalized = text.replace(/\s+/g, ' ').trim();
  const trimmedQuery = query.trim();
  if (!normalized) return '';
  if (normalized.length <= maxChars) return normalized;
  if (!trimmedQuery) return `${normalized.slice(0, maxChars)}…`;

  const lowerText = normalized.toLowerCase();
  const lowerQuery = trimmedQuery.toLowerCase();
  const idx = lowerText.indexOf(lowerQuery);
  if (idx < 0) {
    return `${normalized.slice(0, maxChars)}…`;
  }

  const half = Math.floor(Math.max(0, maxChars - trimmedQuery.length) / 2);
  const initialStart = Math.max(0, idx - half);
  const end = Math.min(normalized.length, initialStart + maxChars);
  const start = Math.max(0, end - maxChars);
  const slice = normalized.slice(start, end);
  return `${start > 0 ? '…' : ''}${slice}${end < normalized.length ? '…' : ''}`;
}

export function splitHighlightSegments(snippet: string, query: string): HighlightSegment[] {
  const trimmed = query.trim();
  if (!trimmed || !snippet) {
    return snippet ? [{ text: snippet, matched: false }] : [];
  }
  const lowerSnippet = snippet.toLowerCase();
  const lowerQuery = trimmed.toLowerCase();
  const segments: HighlightSegment[] = [];
  let cursor = 0;

  while (cursor < snippet.length) {
    const matchIdx = lowerSnippet.indexOf(lowerQuery, cursor);
    if (matchIdx < 0) {
      segments.push({ text: snippet.slice(cursor), matched: false });
      break;
    }
    if (matchIdx > cursor) {
      segments.push({ text: snippet.slice(cursor, matchIdx), matched: false });
    }
    segments.push({
      text: snippet.slice(matchIdx, matchIdx + trimmed.length),
      matched: true,
    });
    cursor = matchIdx + trimmed.length;
  }

  return segments;
}

export function mergeHybridSearchHits(
  localHits: readonly SearchHit[],
  remoteHits: readonly SearchHit[],
  limit = 80,
): SearchHit[] {
  if (limit <= 0) return [];
  const seenEventKeys = new Set<string>();
  const seenMetaKeys = new Set<string>();
  const merged: SearchHit[] = [];

  for (const hit of [...remoteHits, ...localHits]) {
    if (hit.eventSeq > 0) {
      const key = `${hit.hostId}:${hit.eventSeq}`;
      if (seenEventKeys.has(key)) continue;
      seenEventKeys.add(key);
      merged.push(hit);
    } else {
      const key = `${hit.hostId}:${hit.taskId ?? ''}:${hit.projectId ?? ''}:${hit.kind}`;
      if (seenMetaKeys.has(key)) continue;
      seenMetaKeys.add(key);
      merged.push(hit);
    }
  }

  merged.sort((a, b) => {
    if (b.tsMs !== a.tsMs) return b.tsMs - a.tsMs;
    if (b.eventSeq !== a.eventSeq) return b.eventSeq - a.eventSeq;
    return a.hostId.localeCompare(b.hostId);
  });

  return merged.slice(0, limit);
}

export function buildQuickCommands(params: {
  hosts: readonly HostSummary[];
  activeHostId: string | null;
  desktopMainView: 'stream' | 'kanban';
  isMobile: boolean;
  theme: 'dark' | 'light';
  unmutedInboxCount: number;
  quickApprovalCount: number;
}): PaletteQuickCommand[] {
  const {
    hosts,
    activeHostId,
    desktopMainView,
    isMobile,
    theme,
    unmutedInboxCount,
    quickApprovalCount,
  } = params;

  const commands: PaletteQuickCommand[] = [];

  for (const host of hosts) {
    if (host.hostId === activeHostId && hosts.length > 1) continue;
    commands.push({
      id: `cmd-switch-host-${host.hostId}`,
      label: `切换至宿主机 · ${host.alias}`,
      description: host.online
        ? `切换到 ${host.alias}（在线）`
        : `切换到 ${host.alias}（离线缓存模式）`,
      keywords: ['宿主机', '主机', 'host', 'switch', host.alias, host.hostId, host.osKind],
      badgeText: host.online ? '在线' : '离线缓存',
      badgeTone: host.online ? 'success' : 'neutral',
      hostId: host.hostId,
      action: { kind: 'switch_host', hostId: host.hostId },
    });
  }

  commands.push({
    id: 'cmd-open-inbox',
    label: '打开统一待办收件箱',
    description: '集中处理跨宿主机待审批、DAG 计划、设计稿采用与监督升级',
    keywords: ['收件箱', '待办', 'inbox', '审批', 'pending', 'approval'],
    badgeText: unmutedInboxCount > 0 ? `${unmutedInboxCount} 项待办` : undefined,
    badgeTone: unmutedInboxCount > 0 ? 'warning' : 'neutral',
    action: { kind: 'open_inbox' },
  });

  if (!isMobile && desktopMainView === 'kanban') {
    commands.push({
      id: 'cmd-view-stream',
      label: '切换至工程会话流',
      description: '返回当前激活任务的无气泡工程流与 Composer',
      keywords: ['会话流', '工程流', 'stream', 'chat', 'session'],
      action: { kind: 'set_main_view', view: 'stream' },
    });
  } else {
    commands.push({
      id: 'cmd-view-kanban',
      label: '切换至 7 列全局看板',
      description: '跨宿主机俯瞰全部任务生命周期与多维筛选',
      keywords: ['看板', '全局看板', 'kanban', 'board', '7列', '任务总览'],
      action: { kind: 'set_main_view', view: 'kanban' },
    });
  }

  commands.push(
    {
      id: 'cmd-open-quota',
      label: '打开全局额度大盘',
      description: '查看多宿主机四大 Harness 通道用量、等价模型组与重置倒计时',
      keywords: ['额度', '配额', 'quota', 'opus', 'limit', 'dashboard', '大盘'],
      action: { kind: 'open_quota_dashboard' },
    },
    {
      id: 'cmd-open-cron',
      label: '打开定时自动化（Cron）',
      description: '管理宿主机本地 5 段 Cron 定时任务与错窗补跑策略',
      keywords: ['定时', '自动化', 'cron', 'schedule', '计划任务'],
      action: { kind: 'open_cron' },
    },
    {
      id: 'cmd-open-worktree-gc',
      label: '打开归档与空间治理（Worktree GC）',
      description: '扫描历史终态 Worktree 脏状态并安全回收磁盘空间',
      keywords: ['归档', '空间', '清理', 'gc', 'worktree', 'archive', '磁盘'],
      action: { kind: 'open_worktree_gc' },
    },
    {
      id: 'cmd-open-optimizer',
      label: '打开项目自优化控制台（System 2）',
      description: '查看三级功能树、6 角色隔离流水线、扫修问题池与三级离线 Diff 合入提案',
      keywords: ['自优化', 'optimizer', 'system2', '功能树', '问题池', 'feedback', '提案'],
      action: { kind: 'open_optimizer' },
    },
    {
      id: 'cmd-open-settings',
      label: '打开环境体检与设置',
      description: '运行 Host Doctor 诊断、配置 Relay、外跳 IDE 与免打扰时段',
      keywords: ['设置', '体检', 'doctor', 'settings', 'ide', 'dnd', '免打扰'],
      shortcut: isMobile ? undefined : ['Mod', ','],
      action: { kind: 'open_settings' },
    },
  );

  if (!isMobile) {
    commands.push({
      id: 'cmd-open-quick-approval',
      label: '打开全局悬浮快捷审批窗',
      description: '以 ⌘↵ 在 3 秒内原地裁决跨宿主机待审批项',
      keywords: ['悬浮', '快捷审批', '审批窗', 'quick', 'approval', 'tray', '托盘'],
      shortcut: ['Mod', 'Shift', 'A'],
      badgeText: quickApprovalCount > 0 ? `${quickApprovalCount} 项待批` : undefined,
      badgeTone: quickApprovalCount > 0 ? 'warning' : 'neutral',
      action: { kind: 'open_quick_approval' },
    });
  }

  commands.push({
    id: 'cmd-toggle-theme',
    label: theme === 'dark' ? '切换至浅色主题' : '切换至深色主题',
    description: '在暗黑工程模式与日间高对比纸白模式之间瞬间切换',
    keywords: ['主题', '暗色', '浅色', '深色', 'theme', 'dark', 'light'],
    action: { kind: 'toggle_theme' },
  });

  return commands;
}

export function filterQuickCommands(
  commands: readonly PaletteQuickCommand[],
  query: string,
  scopeHostId: string | null,
): PaletteQuickCommand[] {
  const trimmed = query.trim().toLowerCase();
  return commands.filter((cmd) => {
    if (scopeHostId && cmd.hostId && cmd.hostId !== scopeHostId) {
      return false;
    }
    if (!trimmed) return true;
    if (cmd.label.toLowerCase().includes(trimmed)) return true;
    if (cmd.description.toLowerCase().includes(trimmed)) return true;
    return cmd.keywords.some((kw) => kw.toLowerCase().includes(trimmed));
  });
}

const KIND_LABELS: Record<string, string> = {
  turn_started: '用户指令',
  message_completed: '助手回复',
  message_delta: '流式文本',
  thinking_delta: '思考摘要',
  tool_call_started: '工具调用',
  tool_call_output_delta: '工具输出',
  approval_requested: '权限审批',
  plan_submitted: 'DAG 计划',
  supervisor_noted: '监督巡检',
  agents_md_sync_proposed: 'AGENTS 同步',
  handoff_prepared: '热切交接',
  goal_iterated: 'Goal 轮次',
  asset_produced: '设计稿/附件',
  turn_steered: '运行插话',
  turn_failed: '执行异常',
  task_title: '任务标题',
  project_title: '项目仓库',
};

export function formatSearchHitKindLabel(kind: string): string {
  return KIND_LABELS[kind] ?? kind;
}
