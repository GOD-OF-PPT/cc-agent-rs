import type {
  ConnectionPhase,
  HostCapabilities,
  HostConnectionSnapshot,
  OfflineSkipReason,
  RouteTier,
} from '../../bridge/generated';

export function formatRouteTierLabel(tier: RouteTier, lanTransportKind?: string): string {
  switch (tier) {
    case 'tier0_ipc':
      return '本机 IPC';
    case 'tier1_lan_quic':
      return lanTransportKind === 'str0m_webrtc' ? '局域网直连 (str0m)' : '局域网 QUIC';
    case 'tier2_p2p_quic':
      return 'P2P 直连';
    case 'tier3_relay_wss':
      return '中继加密';
    case 'offline':
      return '离线';
  }
}

export function formatCompactRouteTierLabel(tier: RouteTier, lanTransportKind?: string): string {
  switch (tier) {
    case 'tier0_ipc':
      return 'IPC';
    case 'tier1_lan_quic':
      return lanTransportKind === 'str0m_webrtc' ? '局域网直连' : 'LAN';
    case 'tier2_p2p_quic':
      return 'P2P';
    case 'tier3_relay_wss':
      return 'WSS';
    case 'offline':
      return '离线';
  }
}

/**
 * Formats microsecond RTT into crisp tabular-nums text
 * (`100` -> `0.1 ms`, `1_400` -> `1.4 ms`, `18_000` -> `18 ms`).
 */
export function formatRttUs(rttUs: number | null): string | null {
  if (rttUs === null || !Number.isFinite(rttUs) || rttUs < 0) return null;
  if (rttUs < 1000) {
    const tenths = Math.max(0.1, Math.round((rttUs / 1000) * 10) / 10);
    return `${tenths.toFixed(1)} ms`;
  }
  if (rttUs < 10_000 && rttUs % 1000 !== 0) {
    const tenths = Math.round((rttUs / 1000) * 10) / 10;
    return `${tenths.toFixed(1)} ms`;
  }
  return `${Math.round(rttUs / 1000)} ms`;
}

export function formatBytesAsMiB(bytes: number): string {
  const mib = Math.max(0, bytes) / (1024 * 1024);
  if (mib === 0) return '0';
  if (mib >= 7.95) return Math.round(mib).toString();
  return mib.toFixed(1);
}

export function formatQuotaRatioMiB(usedBytes: number, quotaBytes: number): string {
  const capMiB = Math.max(1, Math.round(quotaBytes / (1024 * 1024)));
  return `${formatBytesAsMiB(usedBytes)} / ${capMiB} MiB`;
}

export function formatByteSizeCompact(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

export function formatOfflineSkipReason(reason: OfflineSkipReason): string {
  switch (reason) {
    case 'approval_already_resolved':
      return '离线期间该审批已在其他终端完成裁决，已安全跳过并销毁中继密文。';
    case 'plan_already_decided':
      return '离线期间该执行计划已完成确认或修改，已安全跳过陈旧指令。';
    case 'agents_md_sync_already_decided':
      return '离线期间该 AGENTS.md 规则同步提案已在其他终端完成裁决，已安全跳过并销毁中继密文。';
    case 'escalation_already_resolved':
      return '离线期间该监督升级告警已在其他终端完成处置，已安全跳过并销毁中继密文。';
    case 'cron_job_not_found':
      return '离线期间该本地定时任务已被其他终端删除，已安全跳过并销毁中继密文。';
    case 'task_terminal':
      return '离线期间目标任务已完结或取消，为防误操作已自动跳过该指令。';
    case 'task_not_terminal':
      return '离线期间目标任务仍处于执行或待批活跃态，为防误归档已自动跳过并销毁中继密文。';
    case 'turn_seq_stale':
      return '离线期间宿主机轮次已推进，为防上下文错位已安全跳过陈旧指令并销毁中继密文。';
  }
}

export interface PendingCapabilityItem {
  key: keyof Pick<
    HostCapabilities,
    'supportsTurnRollback' | 'supportsRemoteClone' | 'supportsRmcpTeam' | 'supportsStr0mLan'
  >;
  label: string;
  supported: boolean;
}

/**
 * Projects negotiated `HostCapabilities` for diagnostics (`S-05` + `S-32` unlocked `supportsStr0mLan`).
 */
export function describeHostCapabilities(caps: HostCapabilities): PendingCapabilityItem[] {
  return [
    {
      key: 'supportsTurnRollback',
      label: 'Turn 单轮快照回滚',
      supported: caps.supportsTurnRollback,
    },
    {
      key: 'supportsRemoteClone',
      label: '远程 Git URL 流式克隆',
      supported: caps.supportsRemoteClone,
    },
    {
      key: 'supportsRmcpTeam',
      label: '本地 rmcp 5 角色团队编排',
      supported: caps.supportsRmcpTeam,
    },
    {
      key: 'supportsStr0mLan',
      label: 'str0m WebRTC 局域网直连',
      supported: caps.supportsStr0mLan,
    },
  ];
}

export function hasMinorVersionLag(snapshot: HostConnectionSnapshot): boolean {
  if (snapshot.phase === 'incompatible_major') return false;
  if (snapshot.capabilities.protocolMajor !== snapshot.clientProtocolMajor) return false;
  if (snapshot.capabilities.protocolMinor < snapshot.clientProtocolMinor) return true;
  return (
    !snapshot.capabilities.supportsTurnRollback ||
    !snapshot.capabilities.supportsRemoteClone ||
    !snapshot.capabilities.supportsRmcpTeam ||
    !snapshot.capabilities.supportsStr0mLan
  );
}

export function formatRelayOffloadSummary(snapshot: HostConnectionSnapshot): {
  isStr0mDirect: boolean;
  savedPctLabel: string;
  offloadedBytesLabel: string;
} {
  const isStr0mDirect =
    snapshot.routeTier === 'tier1_lan_quic' && snapshot.lanTransportKind === 'str0m_webrtc';
  const bytes = Math.max(0, snapshot.relayBytesOffloaded ?? 0);
  return {
    isStr0mDirect,
    savedPctLabel: isStr0mDirect ? '100%' : bytes > 0 ? '局域网阶段已节省' : '0%',
    offloadedBytesLabel: formatByteSizeCompact(bytes),
  };
}

export function badgeToneForConnection(
  phase: ConnectionPhase,
  tier: RouteTier,
): 'success' | 'warning' | 'danger' | 'neutral' {
  if (phase === 'incompatible_major') return 'danger';
  if (phase === 'reconnecting' || phase === 'offline' || tier === 'offline') return 'warning';
  if (phase === 'syncing') return 'warning';
  return 'success';
}
