import type {
  EffortLevel,
  EquivalenceGroup,
  EffectiveSettings,
  ExecutorTriple,
  HarnessKind,
  HostDoctorReport,
  HostToolKind,
  HostToolProbeItem,
  QuotaHealth,
  QuotaSnapshotDto,
} from '../../bridge/generated';

export const MIN_QUOTA_WARNING_PCT = 50;
export const MAX_QUOTA_WARNING_PCT = 95;
export const DEFAULT_QUOTA_WARNING_PCT = 80;

const OPUS_55_EQUIVALENT_IDS = ['opus-5.5', 'claude-opus-5-5', 'claude-opus-5-5-high'] as const;

export const BUILTIN_OPUS_55_GROUP: EquivalenceGroup = {
  id: 'opus-5.5',
  displayName: 'Opus 5.5 旗舰互通组',
  members: [
    { harness: 'claude', modelId: 'claude-opus-5-5', effort: 'high' },
    { harness: 'droid', modelId: 'claude-opus-5-5', effort: 'high' },
    { harness: 'agy', modelId: 'claude-opus-5-5-high', effort: 'high' },
  ],
  builtin: true,
};

export const DEFAULT_PROJECT_FALLBACK_CHAIN: ExecutorTriple[] = [
  { harness: 'codex', modelId: 'gpt-6.2-sol', effort: 'xhigh' },
  { harness: 'agy', modelId: 'gemini-4-carbon', effort: 'high' },
];

export function cloneBuiltinEquivalenceGroups(): EquivalenceGroup[] {
  return [
    {
      ...BUILTIN_OPUS_55_GROUP,
      members: BUILTIN_OPUS_55_GROUP.members.map((m) => ({ ...m })),
    },
  ];
}

export function cloneDefaultProjectFallbackChain(): ExecutorTriple[] {
  return DEFAULT_PROJECT_FALLBACK_CHAIN.map((step) => ({ ...step }));
}

export function normalizeChannelId(raw: string | null | undefined): string {
  const trimmed = raw?.trim();
  return trimmed && trimmed.length > 0 ? trimmed : 'default';
}

export function clampEffortForHarness(
  harness: HarnessKind,
  modelId: string,
  effort: EffortLevel,
  doctorReport: HostDoctorReport | null,
): EffortLevel {
  const desc = doctorReport?.discoveredModels.find(
    (m) =>
      m.harness === harness &&
      (m.canonicalId.toLowerCase() === modelId.toLowerCase() ||
        m.aliases.some((a) => a.toLowerCase() === modelId.toLowerCase())),
  );
  if (desc && desc.supportedEfforts.length > 0) {
    if (desc.supportedEfforts.includes(effort)) return effort;
    const order: EffortLevel[] = ['low', 'medium', 'high', 'xhigh', 'max'];
    const idx = order.indexOf(effort);
    for (let i = idx >= 0 ? idx : 2; i >= 0; i -= 1) {
      if (desc.supportedEfforts.includes(order[i]!)) return order[i]!;
    }
    return desc.supportedEfforts[0]!;
  }
  if (harness === 'codex' && effort === 'max') return 'xhigh';
  return effort;
}

export function computeEffectiveQuotaHealth(
  usagePct: number,
  reportedHealth: QuotaHealth,
  warningPct: number,
  resetsAtMs: number | null,
  updatedAtMs: number,
  nowMs: number,
): QuotaHealth {
  if (resetsAtMs !== null && updatedAtMs < resetsAtMs && resetsAtMs <= nowMs) {
    return 'healthy';
  }
  const cleanPct = Number.isFinite(usagePct) ? Math.min(100, Math.max(0, usagePct)) : 0;
  const clampedWarn = Math.min(
    MAX_QUOTA_WARNING_PCT,
    Math.max(MIN_QUOTA_WARNING_PCT, Math.round(warningPct || DEFAULT_QUOTA_WARNING_PCT)),
  );
  if (reportedHealth === 'exhausted' || cleanPct >= 100) return 'exhausted';
  if (cleanPct >= clampedWarn) return 'warning';
  return 'healthy';
}

export function effectiveQuotaUsagePct(snapshot: QuotaSnapshotDto, nowMs: number): number {
  if (
    snapshot.resetsAtMs !== null &&
    snapshot.updatedAtMs < snapshot.resetsAtMs &&
    snapshot.resetsAtMs <= nowMs
  ) {
    return 0;
  }
  return Number.isFinite(snapshot.usagePct)
    ? Math.min(100, Math.max(0, snapshot.usagePct))
    : 0;
}

export interface SharedQuotaGuardSummary {
  active: boolean;
  warningPct: number;
  highestUsagePct: number;
  overallHealth: QuotaHealth;
  affectedCount: number;
}

export function evaluateSharedQuotaGuard(
  quotas: readonly QuotaSnapshotDto[],
  warningPct: number,
  nowMs: number,
): SharedQuotaGuardSummary {
  const clampedWarn = Math.min(
    MAX_QUOTA_WARNING_PCT,
    Math.max(MIN_QUOTA_WARNING_PCT, Math.round(warningPct || DEFAULT_QUOTA_WARNING_PCT)),
  );
  let highestUsagePct = 0;
  let overallHealth: QuotaHealth = 'healthy';
  let affectedCount = 0;

  for (const q of quotas) {
    const pct = effectiveQuotaUsagePct(q, nowMs);
    const health = computeEffectiveQuotaHealth(
      q.usagePct,
      q.health,
      clampedWarn,
      q.resetsAtMs,
      q.updatedAtMs,
      nowMs,
    );
    if (pct > highestUsagePct) highestUsagePct = pct;
    if (health === 'exhausted') {
      overallHealth = 'exhausted';
      affectedCount += 1;
    } else if (health === 'warning') {
      if (overallHealth !== 'exhausted') overallHealth = 'warning';
      affectedCount += 1;
    }
  }

  return {
    active: affectedCount > 0,
    warningPct: clampedWarn,
    highestUsagePct,
    overallHealth,
    affectedCount,
  };
}

export function formatResetCountdown(resetsAtMs: number | null, nowMs: number): string {
  if (resetsAtMs === null) return '稍后窗口刷新';
  const remainingSec = Math.max(0, Math.ceil((resetsAtMs - nowMs) / 1000));
  if (remainingSec === 0) return '即将重置';
  if (remainingSec >= 3600) {
    const hours = Math.floor(remainingSec / 3600);
    const mins = Math.floor((remainingSec % 3600) / 60);
    return `${hours} 小时 ${String(mins).padStart(2, '0')} 分`;
  }
  if (remainingSec >= 60) {
    const mins = Math.floor(remainingSec / 60);
    const secs = remainingSec % 60;
    return `${mins} 分 ${String(secs).padStart(2, '0')} 秒`;
  }
  return `${remainingSec} 秒`;
}

export interface PrimaryQuotaBarSummary {
  label: string;
  usagePct: number;
  health: QuotaHealth;
  earliestResetAtMs: number | null;
  sharedGuardActive: boolean;
  latestUpdatedAtMs: number;
}

export function summarizePrimaryQuotaBar(
  quotas: readonly QuotaSnapshotDto[],
  effectiveSettings: EffectiveSettings | null,
  nowMs: number,
): PrimaryQuotaBarSummary | null {
  if (quotas.length === 0) return null;
  const warningPct = effectiveSettings?.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT;
  const groups =
    effectiveSettings && effectiveSettings.equivalenceGroups.length > 0
      ? effectiveSettings.equivalenceGroups
      : cloneBuiltinEquivalenceGroups();
  const guard = evaluateSharedQuotaGuard(quotas, warningPct, nowMs);

  let latestUpdatedAtMs = 0;
  let earliestResetAtMs: number | null = null;
  for (const q of quotas) {
    if (q.updatedAtMs > latestUpdatedAtMs) latestUpdatedAtMs = q.updatedAtMs;
    if (q.resetsAtMs !== null && q.resetsAtMs > nowMs) {
      earliestResetAtMs =
        earliestResetAtMs === null ? q.resetsAtMs : Math.min(earliestResetAtMs, q.resetsAtMs);
    }
  }

  // Prefer the active primary Equivalence Group (default `opus-5.5`) when any of its harnesses has quota telemetry
  const primaryGroup = groups[0] ?? BUILTIN_OPUS_55_GROUP;
  const groupHarnesses = new Set(primaryGroup.members.map((m) => m.harness));
  const groupQuotas = quotas.filter((q) => groupHarnesses.has(q.harness));
  if (groupQuotas.length > 0) {
    const groupGuard = evaluateSharedQuotaGuard(groupQuotas, warningPct, nowMs);
    return {
      label: primaryGroup.id,
      usagePct: groupGuard.highestUsagePct,
      health: groupGuard.overallHealth,
      earliestResetAtMs,
      sharedGuardActive: guard.active,
      latestUpdatedAtMs,
    };
  }

  // Otherwise show the highest-utilization observed channel
  let top = quotas[0]!;
  let topPct = effectiveQuotaUsagePct(top, nowMs);
  for (const q of quotas.slice(1)) {
    const p = effectiveQuotaUsagePct(q, nowMs);
    if (p > topPct) {
      top = q;
      topPct = p;
    }
  }
  const ch = normalizeChannelId(top.channelId);
  return {
    label: ch === 'default' ? top.harness : `${top.harness}/${ch}`,
    usagePct: topPct,
    health: computeEffectiveQuotaHealth(
      top.usagePct,
      top.health,
      warningPct,
      top.resetsAtMs,
      top.updatedAtMs,
      nowMs,
    ),
    earliestResetAtMs,
    sharedGuardActive: guard.active,
    latestUpdatedAtMs,
  };
}

export type QuotaSwitchTrigger = 'rate_limit_exhausted' | 'auth_expired';

export type QuotaResolutionTier =
  | { kind: 'standby_channel' }
  | { kind: 'equivalence_group'; groupId: string; groupName: string }
  | { kind: 'project_fallback_chain'; stepIndex: number };

export type QuotaRecoveryRecommendation =
  | {
      kind: 'switch_target';
      tier: QuotaResolutionTier;
      target: ExecutorTriple;
      channelId: string;
      usagePct: number;
      health: QuotaHealth;
    }
  | {
      kind: 'all_exhausted';
      earliestResetAtMs: number | null;
    };

function parseDoctorProbes(report: HostDoctorReport | null): HostToolProbeItem[] {
  if (!report || report.checkedAtMs === 0) return [];
  try {
    const parsed = JSON.parse(report.toolsJson) as unknown;
    return Array.isArray(parsed) ? (parsed as HostToolProbeItem[]) : [];
  } catch {
    return [];
  }
}

function isHarnessReady(harness: HarnessKind, probes: readonly HostToolProbeItem[]): boolean {
  if (probes.length === 0) return true;
  const tool: HostToolKind = harness;
  const item = probes.find((p) => p.tool === tool);
  if (!item) return true;
  return item.installed && item.authState === 'ready';
}

function modelsMatchInGroup(
  groupId: string,
  memberModel: string,
  currentModel: string,
  harness: HarnessKind,
  doctorReport: HostDoctorReport | null,
): boolean {
  const cur = currentModel.trim().toLowerCase();
  const mem = memberModel.trim().toLowerCase();
  if (cur === mem) return true;
  const isOpus55 =
    groupId.toLowerCase() === 'opus-5.5' ||
    (OPUS_55_EQUIVALENT_IDS as readonly string[]).includes(mem);
  if (isOpus55 && (OPUS_55_EQUIVALENT_IDS as readonly string[]).includes(cur)) {
    return true;
  }
  const models = doctorReport?.discoveredModels.filter((m) => m.harness === harness) ?? [];
  for (const desc of models) {
    const matchMem =
      desc.canonicalId.toLowerCase() === mem ||
      desc.aliases.some((a) => a.toLowerCase() === mem);
    const matchCur =
      desc.canonicalId.toLowerCase() === cur ||
      desc.aliases.some((a) => a.toLowerCase() === cur);
    if (matchMem && matchCur) return true;
  }
  return false;
}

function healthRank(h: QuotaHealth): number {
  return h === 'healthy' ? 0 : h === 'warning' ? 1 : 2;
}

function collectChannelsForHarness(
  harness: HarnessKind,
  doctorReport: HostDoctorReport | null,
  quotas: readonly QuotaSnapshotDto[],
): Array<{ channelId: string; isDefault: boolean }> {
  const out: Array<{ channelId: string; isDefault: boolean }> = [];
  const seen = new Set<string>();
  for (const ch of doctorReport?.channels ?? []) {
    if (ch.harness !== harness) continue;
    const norm = normalizeChannelId(ch.channelId);
    if (!seen.has(norm)) {
      seen.add(norm);
      out.push({ channelId: norm, isDefault: ch.isDefault });
    }
  }
  for (const q of quotas) {
    if (q.harness !== harness) continue;
    const norm = normalizeChannelId(q.channelId);
    if (!seen.has(norm)) {
      seen.add(norm);
      out.push({ channelId: norm, isDefault: norm === 'default' });
    }
  }
  if (out.length === 0) {
    out.push({ channelId: 'default', isDefault: true });
  }
  return out;
}

function bestAvailableChannel(
  harness: HarnessKind,
  excludeChannel: string | null,
  doctorReport: HostDoctorReport | null,
  quotas: readonly QuotaSnapshotDto[],
  warningPct: number,
  nowMs: number,
): { channelId: string; usagePct: number; health: QuotaHealth } | null {
  const channels = collectChannelsForHarness(harness, doctorReport, quotas);
  const candidates: Array<{
    channelId: string;
    isDefault: boolean;
    usagePct: number;
    health: QuotaHealth;
  }> = [];

  for (const ch of channels) {
    if (excludeChannel !== null && ch.channelId === excludeChannel) continue;
    const snap = quotas.find(
      (q) => q.harness === harness && normalizeChannelId(q.channelId) === ch.channelId,
    );
    const pct = snap ? effectiveQuotaUsagePct(snap, nowMs) : 0;
    const health: QuotaHealth = snap
      ? computeEffectiveQuotaHealth(
          snap.usagePct,
          snap.health,
          warningPct,
          snap.resetsAtMs,
          snap.updatedAtMs,
          nowMs,
        )
      : 'healthy';
    if (health === 'exhausted') continue;
    candidates.push({ channelId: ch.channelId, isDefault: ch.isDefault, usagePct: pct, health });
  }

  candidates.sort((a, b) => {
    const r = healthRank(a.health) - healthRank(b.health);
    if (r !== 0) return r;
    if (a.usagePct !== b.usagePct) return a.usagePct - b.usagePct;
    if (a.isDefault !== b.isDefault) return a.isDefault ? -1 : 1;
    return a.channelId.localeCompare(b.channelId);
  });

  const best = candidates[0];
  return best ? { channelId: best.channelId, usagePct: best.usagePct, health: best.health } : null;
}

/**
 * Deterministic 3-tier recovery target resolver mirroring Rust `cc-engine::quota_router::resolve_quota_recovery_target` 1:1 (`S-20` §一.3).
 */
export function resolveQuotaRecoveryTarget(params: {
  currentTriple: ExecutorTriple;
  currentChannelId?: string | null;
  trigger: QuotaSwitchTrigger;
  doctorReport: HostDoctorReport | null;
  quotas: readonly QuotaSnapshotDto[];
  effectiveSettings: EffectiveSettings | null;
  projectFallbackChain: readonly ExecutorTriple[];
  nowMs: number;
}): QuotaRecoveryRecommendation {
  const {
    currentTriple,
    currentChannelId,
    trigger,
    doctorReport,
    quotas,
    effectiveSettings,
    projectFallbackChain,
    nowMs,
  } = params;
  const currentCh = normalizeChannelId(currentChannelId);
  const warningPct = effectiveSettings?.quotaWarningPct ?? DEFAULT_QUOTA_WARNING_PCT;
  const probes = parseDoctorProbes(doctorReport);

  // Tier 1: Same-Harness healthy standby `Channel`
  const curProbe = probes.find((p) => p.tool === currentTriple.harness);
  const curInstalled = !curProbe || curProbe.installed;
  if (curInstalled) {
    const standby = bestAvailableChannel(
      currentTriple.harness,
      currentCh,
      doctorReport,
      quotas,
      warningPct,
      nowMs,
    );
    if (standby) {
      return {
        kind: 'switch_target',
        tier: { kind: 'standby_channel' },
        target: {
          harness: currentTriple.harness,
          modelId: currentTriple.modelId,
          effort: clampEffortForHarness(
            currentTriple.harness,
            currentTriple.modelId,
            currentTriple.effort,
            doctorReport,
          ),
        },
        channelId: standby.channelId,
        usagePct: standby.usagePct,
        health: standby.health,
      };
    }
  }

  // Tier 2: Same `EquivalenceGroup` healthiest ready heterogeneous `Harness`
  const groups =
    effectiveSettings && effectiveSettings.equivalenceGroups.length > 0
      ? effectiveSettings.equivalenceGroups
      : cloneBuiltinEquivalenceGroups();
  const matchedGroups = groups.filter((group) =>
    group.members.some(
      (m) =>
        m.harness === currentTriple.harness &&
        modelsMatchInGroup(group.id, m.modelId, currentTriple.modelId, m.harness, doctorReport),
    ),
  );

  const tier2: Array<{
    order: number;
    groupId: string;
    groupName: string;
    target: ExecutorTriple;
    channelId: string;
    usagePct: number;
    health: QuotaHealth;
  }> = [];

  for (const group of matchedGroups) {
    group.members.forEach((member, idx) => {
      if (member.harness === currentTriple.harness) return;
      if (!isHarnessReady(member.harness, probes)) return;
      const bestCh = bestAvailableChannel(
        member.harness,
        null,
        doctorReport,
        quotas,
        warningPct,
        nowMs,
      );
      if (!bestCh) return;
      tier2.push({
        order: idx,
        groupId: group.id,
        groupName: group.displayName,
        target: {
          harness: member.harness,
          modelId: member.modelId,
          effort: clampEffortForHarness(member.harness, member.modelId, member.effort, doctorReport),
        },
        channelId: bestCh.channelId,
        usagePct: bestCh.usagePct,
        health: bestCh.health,
      });
    });
  }

  tier2.sort((a, b) => {
    const r = healthRank(a.health) - healthRank(b.health);
    if (r !== 0) return r;
    if (a.usagePct !== b.usagePct) return a.usagePct - b.usagePct;
    return a.order - b.order;
  });

  if (tier2[0]) {
    const pick = tier2[0];
    return {
      kind: 'switch_target',
      tier: {
        kind: 'equivalence_group',
        groupId: pick.groupId,
        groupName: pick.groupName,
      },
      target: pick.target,
      channelId: pick.channelId,
      usagePct: pick.usagePct,
      health: pick.health,
    };
  }

  // Tier 3: Project `Fallback Chain` strictly in configured order
  for (let i = 0; i < projectFallbackChain.length; i += 1) {
    const step = projectFallbackChain[i]!;
    if (step.harness === currentTriple.harness) continue;
    if (!isHarnessReady(step.harness, probes)) continue;
    const bestCh = bestAvailableChannel(
      step.harness,
      null,
      doctorReport,
      quotas,
      warningPct,
      nowMs,
    );
    if (!bestCh) continue;
    return {
      kind: 'switch_target',
      tier: { kind: 'project_fallback_chain', stepIndex: i },
      target: {
        harness: step.harness,
        modelId: step.modelId,
        effort: clampEffortForHarness(step.harness, step.modelId, step.effort, doctorReport),
      },
      channelId: bestCh.channelId,
      usagePct: bestCh.usagePct,
      health: bestCh.health,
    };
  }

  // Tier 4: All exhausted -> earliest future `resetsAtMs`
  const relevantHarnesses = new Set<HarnessKind>([currentTriple.harness]);
  for (const g of matchedGroups) {
    for (const m of g.members) relevantHarnesses.add(m.harness);
  }
  for (const step of projectFallbackChain) {
    relevantHarnesses.add(step.harness);
  }

  let earliestResetAtMs: number | null = null;
  for (const q of quotas) {
    if (!relevantHarnesses.has(q.harness)) continue;
    if (trigger === 'auth_expired' && q.harness === currentTriple.harness) continue;
    if (q.resetsAtMs !== null && q.resetsAtMs > nowMs) {
      earliestResetAtMs =
        earliestResetAtMs === null ? q.resetsAtMs : Math.min(earliestResetAtMs, q.resetsAtMs);
    }
  }

  return { kind: 'all_exhausted', earliestResetAtMs };
}
