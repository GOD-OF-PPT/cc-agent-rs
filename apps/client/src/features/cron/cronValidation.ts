import type {
  CronJobSummary,
  CronMissedPolicy,
  CronSchedulePreview,
  CronTriggerKind,
  WorkMode,
} from '../../bridge/generated';

export const CRON_DEFAULT_RUN_ONCE_GRACE_MS = 24 * 60 * 60 * 1000;
export const CRON_MAX_TITLE_CHARS = 120;
export const CRON_MAX_PROMPT_CHARS = 16_000;
export const CRON_MAX_RECENT_RUNS = 20;

export interface CronQuickPreset {
  id: string;
  label: string;
  expr: string;
  description: string;
}

export const CRON_QUICK_PRESETS: readonly CronQuickPreset[] = [
  {
    id: 'daily-9am',
    label: '每日 09:00',
    expr: '0 9 * * *',
    description: '每天上午 09:00 触发',
  },
  {
    id: 'weekday-hourly',
    label: '工作日每小时',
    expr: '0 * * * 1-5',
    description: '周一至周五每整点触发',
  },
];

export const CRON_SYNTAX_EXAMPLES: readonly { expr: string; desc: string }[] = [
  { expr: '0 9 * * *', desc: '每日 09:00（分=0, 时=9）' },
  { expr: '0 * * * 1-5', desc: '工作日每小时整点（周一至周五）' },
  { expr: '*/30 9-18 * * 1-5', desc: '工作日 09:00–18:30 每 30 分钟' },
  { expr: '0 22 * * 0', desc: '每周日 22:00（0 或 7 表示周日）' },
];

const MONTH_NAMES: Record<string, number> = {
  JAN: 1,
  FEB: 2,
  MAR: 3,
  APR: 4,
  MAY: 5,
  JUN: 6,
  JUL: 7,
  AUG: 8,
  SEP: 9,
  OCT: 10,
  NOV: 11,
  DEC: 12,
};

const DOW_NAMES: Record<string, number> = {
  SUN: 0,
  MON: 1,
  TUE: 2,
  WED: 3,
  THU: 4,
  FRI: 5,
  SAT: 6,
};

const INVALID_CRON_MSG = 'Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）';

function parseCronTokenValue(
  raw: string,
  min: number,
  max: number,
  names?: Record<string, number>,
  mapSevenToZero = false,
): number | null {
  const upper = raw.trim().toUpperCase();
  if (!upper) return null;
  if (names && upper in names) {
    return names[upper] ?? null;
  }
  if (!/^\d+$/.test(upper)) return null;
  const num = Number.parseInt(upper, 10);
  if (!Number.isFinite(num)) return null;
  if (mapSevenToZero && num === 7) return 0;
  if (num < min || num > max) return null;
  return num;
}

function parseCronField(
  field: string,
  min: number,
  max: number,
  names?: Record<string, number>,
  mapSevenToZero = false,
): { values: Set<number>; wildcard: boolean } | null {
  const trimmed = field.trim();
  if (!trimmed) return null;
  const values = new Set<number>();
  const wildcard = trimmed === '*';
  const parts = trimmed.split(',');

  for (const part of parts) {
    if (!part) return null;
    const stepSplit = part.split('/');
    if (stepSplit.length > 2) return null;
    const rangeExpr = stepSplit[0] ?? '';
    const stepStr = stepSplit[1];
    let step = 1;
    if (stepStr !== undefined) {
      if (!/^\d+$/.test(stepStr)) return null;
      step = Number.parseInt(stepStr, 10);
      if (!Number.isFinite(step) || step <= 0 || step > max - min + 1) return null;
    }

    if (rangeExpr === '*') {
      for (let v = min; v <= max; v += step) {
        values.add(mapSevenToZero && v === 7 ? 0 : v);
      }
      continue;
    }

    const dashIdx = rangeExpr.indexOf('-');
    if (dashIdx >= 0) {
      const startStr = rangeExpr.slice(0, dashIdx);
      const endStr = rangeExpr.slice(dashIdx + 1);
      if (endStr.includes('-')) return null;
      const start = parseCronTokenValue(startStr, min, max, names, false);
      const endRaw = parseCronTokenValue(endStr, min, max, names, false);
      if (start === null || endRaw === null) return null;
      const effStart = mapSevenToZero && start === 7 ? 0 : start;
      const effEnd = mapSevenToZero && endRaw === 7 ? 7 : endRaw;
      if (effStart > effEnd) return null;
      for (let v = effStart; v <= effEnd; v += step) {
        values.add(mapSevenToZero && v === 7 ? 0 : v);
      }
      continue;
    }

    if (stepStr !== undefined) {
      // Standard Vixie/croner rejects bare single-value/step without range unless strict range/wildcard
      return null;
    }

    const single = parseCronTokenValue(rangeExpr, min, max, names, mapSevenToZero);
    if (single === null) return null;
    values.add(single);
  }

  return values.size > 0 ? { values, wildcard } : null;
}

interface ParsedFiveFieldCron {
  minutes: Set<number>;
  hours: Set<number>;
  dom: Set<number>;
  domWildcard: boolean;
  months: Set<number>;
  dow: Set<number>;
  dowWildcard: boolean;
}

function parseFiveFieldCronLocal(expr: string): ParsedFiveFieldCron | null {
  const trimmed = expr.trim();
  if (!trimmed) return null;
  const fields = trimmed.split(/\s+/);
  if (fields.length !== 5) return null;

  const minutes = parseCronField(fields[0] ?? '', 0, 59);
  const hours = parseCronField(fields[1] ?? '', 0, 23);
  const dom = parseCronField(fields[2] ?? '', 1, 31);
  const months = parseCronField(fields[3] ?? '', 1, 12, MONTH_NAMES);
  const dow = parseCronField(fields[4] ?? '', 0, 7, DOW_NAMES, true);

  if (!minutes || !hours || !dom || !months || !dow) return null;
  return {
    minutes: minutes.values,
    hours: hours.values,
    dom: dom.values,
    domWildcard: dom.wildcard,
    months: months.values,
    dow: dow.values,
    dowWildcard: dow.wildcard,
  };
}

function matchesDay(parsed: ParsedFiveFieldCron, date: Date): boolean {
  const domMatch = parsed.dom.has(date.getDate());
  const dowMatch = parsed.dow.has(date.getDay());
  if (parsed.domWildcard && parsed.dowWildcard) return true;
  if (parsed.domWildcard) return dowMatch;
  if (parsed.dowWildcard) return domMatch;
  return domMatch || dowMatch;
}

export function findNextLocalCronFireMs(expr: string, afterMs: number): number | null {
  const parsed = parseFiveFieldCronLocal(expr);
  if (!parsed) return null;

  const cursor = new Date(afterMs);
  cursor.setSeconds(0, 0);
  cursor.setMinutes(cursor.getMinutes() + 1);

  const maxDateMs = afterMs + 4 * 366 * 24 * 60 * 60 * 1000;
  let guard = 0;
  while (cursor.getTime() <= maxDateMs && guard < 200_000) {
    guard += 1;
    const month = cursor.getMonth() + 1;
    if (!parsed.months.has(month)) {
      cursor.setMonth(cursor.getMonth() + 1, 1);
      cursor.setHours(0, 0, 0, 0);
      continue;
    }
    if (!matchesDay(parsed, cursor)) {
      cursor.setDate(cursor.getDate() + 1);
      cursor.setHours(0, 0, 0, 0);
      continue;
    }
    if (!parsed.hours.has(cursor.getHours())) {
      cursor.setHours(cursor.getHours() + 1, 0, 0, 0);
      continue;
    }
    if (!parsed.minutes.has(cursor.getMinutes())) {
      cursor.setMinutes(cursor.getMinutes() + 1, 0, 0);
      continue;
    }
    if (cursor.getTime() > afterMs) {
      return cursor.getTime();
    }
    cursor.setMinutes(cursor.getMinutes() + 1, 0, 0);
  }
  return null;
}

/**
 * Pure local 5-field standard Cron syntax validator & next-3 occurrence calculator (`S-28` §二 State 5 & §三).
 * Used as offline fallback when Host IPC is unreachable and inside deterministic Playwright fixtures.
 */
export function evaluateLocalFiveFieldCronPreview(
  expr: string,
  nowMs: number = Date.now(),
): CronSchedulePreview {
  const parsed = parseFiveFieldCronLocal(expr);
  if (!parsed) {
    return {
      valid: false,
      errorReason: INVALID_CRON_MSG,
      nextFireTimesMs: [],
    };
  }
  const times: number[] = [];
  let cursor = nowMs;
  for (let i = 0; i < 3; i += 1) {
    const next = findNextLocalCronFireMs(expr, cursor);
    if (next === null) {
      return {
        valid: false,
        errorReason: '该 Cron 表达式在可预见时间范围内无法匹配任何触发点',
        nextFireTimesMs: [],
      };
    }
    times.push(next);
    cursor = next;
  }
  return {
    valid: true,
    errorReason: null,
    nextFireTimesMs: times,
  };
}

/**
 * Parses `YYYY-MM-DD HH:mm` or `YYYY-MM-DDTHH:mm` in local wall-clock time.
 */
export function parseLocalRunAtInput(raw: string): number | null {
  const trimmed = raw.trim();
  const match = /^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2})$/.exec(trimmed);
  if (!match) return null;
  const year = Number.parseInt(match[1] ?? '', 10);
  const month = Number.parseInt(match[2] ?? '', 10);
  const day = Number.parseInt(match[3] ?? '', 10);
  const hour = Number.parseInt(match[4] ?? '', 10);
  const minute = Number.parseInt(match[5] ?? '', 10);
  if (month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 || minute > 59) {
    return null;
  }
  const dt = new Date(year, month - 1, day, hour, minute, 0, 0);
  if (
    dt.getFullYear() !== year ||
    dt.getMonth() !== month - 1 ||
    dt.getDate() !== day ||
    dt.getHours() !== hour ||
    dt.getMinutes() !== minute
  ) {
    return null;
  }
  return dt.getTime();
}

export function formatLocalRunAtInput(tsMs: number): string {
  const dt = new Date(tsMs);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${dt.getFullYear()}-${pad(dt.getMonth() + 1)}-${pad(dt.getDate())} ${pad(dt.getHours())}:${pad(dt.getMinutes())}`;
}

export function formatCronTimestamp(tsMs: number | null | undefined): string {
  if (tsMs === null || tsMs === undefined || !Number.isFinite(tsMs)) {
    return '—';
  }
  try {
    return new Intl.DateTimeFormat('zh-CN', {
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    }).format(new Date(tsMs));
  } catch {
    return formatLocalRunAtInput(tsMs);
  }
}

export function formatCronFullTimestamp(tsMs: number): string {
  try {
    return new Intl.DateTimeFormat('zh-CN', {
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
      hour12: false,
    }).format(new Date(tsMs));
  } catch {
    return formatLocalRunAtInput(tsMs);
  }
}

export function formatMissedPolicyLabel(policy: CronMissedPolicy): string {
  switch (policy) {
    case 'queue':
      return '合并补跑 1 次 (queue)';
    case 'skip':
      return '跳过过期 (skip)';
    case 'run_once':
      return '有效期内补跑一次 (run_once)';
  }
}

export function getMissedPolicyTone(
  policy: CronMissedPolicy,
): 'accent' | 'neutral' | 'warning' {
  switch (policy) {
    case 'queue':
      return 'accent';
    case 'skip':
      return 'neutral';
    case 'run_once':
      return 'warning';
  }
}

export function formatTriggerKindBadge(
  kind: CronTriggerKind,
  coalescedMissedCount: number,
): { label: string; tone: 'neutral' | 'warning' | 'accent' } {
  switch (kind) {
    case 'scheduled':
      return { label: '准点触发', tone: 'neutral' };
    case 'missed_coalesced':
      return {
        label: `开机合并补偿 · 错过 ${Math.max(1, coalescedMissedCount)} 次合并为 1 次`,
        tone: 'warning',
      };
    case 'manual_trial':
      return { label: '手动立即试跑', tone: 'accent' };
  }
}

export function formatWorkModeLabel(mode: WorkMode): string {
  return mode === 'worktree' ? '隔离 Worktree' : '主目录 main_dir';
}

export function parseMaxRunsInput(raw: string): {
  valid: boolean;
  value: number | null;
  error: string | null;
} {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { valid: true, value: null, error: null };
  }
  if (!/^\d+$/.test(trimmed)) {
    return {
      valid: false,
      value: null,
      error: '最大执行次数须为大于等于 1 的正整数，或留空表示不限次数',
    };
  }
  const num = Number.parseInt(trimmed, 10);
  if (!Number.isFinite(num) || num <= 0) {
    return {
      valid: false,
      value: null,
      error: '最大执行次数不得为 0，请输入大于等于 1 的正整数或留空',
    };
  }
  if (num > 1_000_000) {
    return {
      valid: false,
      value: null,
      error: '最大执行次数不能超过 1,000,000',
    };
  }
  return { valid: true, value: num, error: null };
}

export function sortCronJobsForDisplay(jobs: readonly CronJobSummary[]): CronJobSummary[] {
  return [...jobs].sort((a, b) => {
    if (a.enabled !== b.enabled) return a.enabled ? -1 : 1;
    const aNext = a.nextFireAtMs ?? Number.MAX_SAFE_INTEGER;
    const bNext = b.nextFireAtMs ?? Number.MAX_SAFE_INTEGER;
    if (aNext !== bNext) return aNext - bNext;
    return a.cronId.localeCompare(b.cronId);
  });
}
