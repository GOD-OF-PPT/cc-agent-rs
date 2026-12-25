import type {
  HarnessKind,
  HostConnectionSnapshot,
  HostSummary,
  ProjectSummary,
  TaskDetail,
  TaskStatus,
} from '../../bridge/generated';

export type KanbanColumnKey =
  | 'queued'
  | 'planning'
  | 'awaiting_approval'
  | 'running'
  | 'paused_standby'
  | 'under_review'
  | 'concluded';

export interface KanbanColumnDefinition {
  key: KanbanColumnKey;
  indexLabel: string;
  title: string;
  shortLabel: string;
  statuses: readonly TaskStatus[];
  tone: 'neutral' | 'accent' | 'warning' | 'success' | 'danger';
}

export const KANBAN_COLUMN_VIRTUALIZE_THRESHOLD = 50;

/**
 * Deterministic 9-status -> 7-column Global Kanban mapping (`S-30` header & `UC-16`).
 */
export const GLOBAL_KANBAN_COLUMNS: readonly KanbanColumnDefinition[] = [
  {
    key: 'queued',
    indexLabel: '①',
    title: '排队就绪',
    shortLabel: '排队',
    statuses: ['queued'],
    tone: 'neutral',
  },
  {
    key: 'planning',
    indexLabel: '②',
    title: '规划编排',
    shortLabel: '规划',
    statuses: ['planning'],
    tone: 'accent',
  },
  {
    key: 'awaiting_approval',
    indexLabel: '③',
    title: '等待决策',
    shortLabel: '待批',
    statuses: ['awaiting_approval'],
    tone: 'warning',
  },
  {
    key: 'running',
    indexLabel: '④',
    title: '执行中',
    shortLabel: '执行',
    statuses: ['running'],
    tone: 'accent',
  },
  {
    key: 'paused_standby',
    indexLabel: '⑤',
    title: '挂起待命',
    shortLabel: '挂起',
    statuses: ['paused_standby'],
    tone: 'neutral',
  },
  {
    key: 'under_review',
    indexLabel: '⑥',
    title: '待审阅交付',
    shortLabel: '审阅',
    statuses: ['under_review'],
    tone: 'success',
  },
  {
    key: 'concluded',
    indexLabel: '⑦',
    title: '已完结 / 异常',
    shortLabel: '完结',
    statuses: ['completed', 'failed', 'cancelled'],
    tone: 'neutral',
  },
] as const;

export function mapTaskStatusToKanbanColumn(status: TaskStatus): KanbanColumnKey {
  switch (status) {
    case 'queued':
      return 'queued';
    case 'planning':
      return 'planning';
    case 'awaiting_approval':
      return 'awaiting_approval';
    case 'running':
      return 'running';
    case 'paused_standby':
      return 'paused_standby';
    case 'under_review':
      return 'under_review';
    case 'completed':
    case 'failed':
    case 'cancelled':
      return 'concluded';
  }
}

export function isArchivableTerminalStatus(status: TaskStatus): boolean {
  return status === 'completed' || status === 'failed' || status === 'cancelled';
}

export interface KanbanCardItem {
  key: string;
  hostId: string;
  hostAlias: string;
  hostOsKind: string;
  hostOnline: boolean;
  projectId: string;
  projectName: string;
  task: TaskDetail;
  columnKey: KanbanColumnKey;
  archived: boolean;
  archivable: boolean;
}

export interface KanbanFilterState {
  hostId: string; // 'all' | hostId
  projectKey: string; // 'all' | `${hostId}:${projectId}`
  harness: HarnessKind | 'all';
  showArchived: boolean;
}

export interface ProjectedKanbanColumn {
  def: KanbanColumnDefinition;
  cards: KanbanCardItem[];
}

export interface GlobalKanbanProjection {
  columns: ProjectedKanbanColumn[];
  totalVisibleCards: number;
  totalArchivedCount: number;
  projectOptions: Array<{
    key: string;
    hostId: string;
    hostAlias: string;
    projectId: string;
    projectName: string;
  }>;
}

export interface ProjectGlobalKanbanInput {
  hosts: readonly HostSummary[];
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot | undefined>>;
  projectsByHost: Readonly<Record<string, readonly ProjectSummary[] | undefined>>;
  tasksByHost: Readonly<Record<string, readonly TaskDetail[] | undefined>>;
  filter: KanbanFilterState;
}

/**
 * Pure `< 2 ms` cross-Host 7-column Global Kanban projection over locally cached multi-host replicas.
 */
export function projectGlobalKanbanColumns(
  input: ProjectGlobalKanbanInput,
): GlobalKanbanProjection {
  const hostById = new Map<string, HostSummary>();
  for (const h of input.hosts) {
    hostById.set(h.hostId, h);
  }
  const effectiveHostFilter =
    input.filter.hostId !== 'all' && hostById.has(input.filter.hostId)
      ? input.filter.hostId
      : 'all';

  const projectOptions: GlobalKanbanProjection['projectOptions'] = [];
  const projectNameByScope = new Map<string, string>();
  for (const host of input.hosts) {
    const projs = input.projectsByHost[host.hostId] ?? [];
    for (const proj of projs) {
      const scopeKey = `${host.hostId}:${proj.projectId}`;
      projectNameByScope.set(scopeKey, proj.name);
      if (effectiveHostFilter === 'all' || effectiveHostFilter === host.hostId) {
        projectOptions.push({
          key: scopeKey,
          hostId: host.hostId,
          hostAlias: host.alias,
          projectId: proj.projectId,
          projectName: proj.name,
        });
      }
    }
  }

  const effectiveProjectFilter =
    input.filter.projectKey !== 'all' &&
    projectOptions.some((opt) => opt.key === input.filter.projectKey)
      ? input.filter.projectKey
      : 'all';

  const buckets = new Map<KanbanColumnKey, KanbanCardItem[]>();
  for (const col of GLOBAL_KANBAN_COLUMNS) {
    buckets.set(col.key, []);
  }

  let totalArchivedCount = 0;

  for (const host of input.hosts) {
    if (effectiveHostFilter !== 'all' && host.hostId !== effectiveHostFilter) {
      continue;
    }
    const snap = input.snapshotsByHost[host.hostId];
    const hostOnline = snap
      ? snap.routeTier !== 'offline' && snap.phase !== 'offline'
      : host.online;
    const tasks = input.tasksByHost[host.hostId] ?? [];

    for (const task of tasks) {
      const projectScopeKey = `${host.hostId}:${task.projectId}`;
      if (effectiveProjectFilter !== 'all' && projectScopeKey !== effectiveProjectFilter) {
        continue;
      }
      if (
        input.filter.harness !== 'all' &&
        task.defaultTriple.harness !== input.filter.harness
      ) {
        continue;
      }
      const archived = Boolean(task.archivedAtMs);
      if (archived) {
        totalArchivedCount += 1;
        if (!input.filter.showArchived) {
          continue;
        }
      }
      const columnKey = mapTaskStatusToKanbanColumn(task.status);
      const card: KanbanCardItem = {
        key: `${host.hostId}:${task.taskId}`,
        hostId: host.hostId,
        hostAlias: host.alias,
        hostOsKind: host.osKind,
        hostOnline,
        projectId: task.projectId,
        projectName: projectNameByScope.get(projectScopeKey) ?? task.projectId,
        task,
        columnKey,
        archived,
        archivable: isArchivableTerminalStatus(task.status),
      };
      buckets.get(columnKey)?.push(card);
    }
  }

  let totalVisibleCards = 0;
  const columns: ProjectedKanbanColumn[] = GLOBAL_KANBAN_COLUMNS.map((def) => {
    const cards = buckets.get(def.key) ?? [];
    cards.sort((a, b) => {
      if (a.archived !== b.archived) return a.archived ? 1 : -1;
      if (b.task.updatedAtMs !== a.task.updatedAtMs) {
        return b.task.updatedAtMs - a.task.updatedAtMs;
      }
      return a.key.localeCompare(b.key);
    });
    totalVisibleCards += cards.length;
    return { def, cards };
  });

  return {
    columns,
    totalVisibleCards,
    totalArchivedCount,
    projectOptions,
  };
}

export function formatKanbanRelativeTime(tsMs: number, nowMs: number = Date.now()): string {
  if (!tsMs) return '刚刚';
  const diffSec = Math.max(0, Math.floor((nowMs - tsMs) / 1000));
  if (diffSec < 60) return `${Math.max(1, diffSec)}s 前`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m 前`;
  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) return `${diffHours}h 前`;
  const diffDays = Math.floor(diffHours / 24);
  return `${diffDays}d 前`;
}
