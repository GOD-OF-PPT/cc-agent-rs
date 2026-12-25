import type {
  HostConnectionSnapshot,
  HostSummary,
  NativeTrayBadgeState,
  UnifiedInboxItem,
} from '../../bridge/generated';

export const NATIVE_SHELL_BROADCAST_CHANNEL = 'cc-agent-native-shell-v2';

export const NATIVE_SHELL_WINDOW_ID =
  typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID()
    : `win-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;

export type NativeShellBroadcastMessage =
  | {
      type: 'tray_badge_updated';
      senderId: string;
      state: NativeTrayBadgeState;
    }
  | {
      type: 'approval_mutated';
      senderId: string;
      hostId: string;
      approvalId?: string;
    };

export function trayBadgeEquals(
  a: NativeTrayBadgeState | null | undefined,
  b: NativeTrayBadgeState | null | undefined,
): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return (
    a.pendingCount === b.pendingCount &&
    a.urgentEscalationCount === b.urgentEscalationCount &&
    a.onlineHostCount === b.onlineHostCount &&
    a.totalHostCount === b.totalHostCount &&
    a.tooltip === b.tooltip
  );
}

/**
 * Creates a browser/WebView `BroadcastChannel` safely, skipping Node's incompatible
 * `BroadcastChannel` shim inside jsdom unit test environments.
 */
export function createSafeBroadcastChannel(name: string): BroadcastChannel | null {
  if (typeof window === 'undefined' || typeof window.BroadcastChannel !== 'function') {
    return null;
  }
  if (typeof navigator !== 'undefined' && /jsdom/i.test(navigator.userAgent)) {
    return null;
  }
  try {
    return new window.BroadcastChannel(name);
  } catch {
    return null;
  }
}

export function postNativeShellBroadcast(message: NativeShellBroadcastMessage): void {
  const ch = createSafeBroadcastChannel(NATIVE_SHELL_BROADCAST_CHANNEL);
  if (!ch) return;
  try {
    ch.postMessage(message);
  } catch {
    // Ignore restricted BroadcastChannel environments
  } finally {
    ch.close();
  }
}

/**
 * Deterministic TS mirror of `crates/cc-client-core/src/native_shell.rs::synthesize_native_tray_badge_state`
 * (`S-31` §五 / `D2-11`): counts ONLY unmuted pending inbox items so Desktop System Tray,
 * Unified Inbox, and Floating Quick-Approval Window stay 100% consistent (0 split-brain).
 */
export function synthesizeNativeTrayBadgeState(
  hosts: readonly HostSummary[],
  snapshotsByHost: Readonly<Record<string, HostConnectionSnapshot | null | undefined>>,
  inboxItems: readonly UnifiedInboxItem[],
): NativeTrayBadgeState {
  let pendingCount = 0;
  let urgentEscalationCount = 0;

  for (const item of inboxItems) {
    if (item.muted) continue;
    pendingCount += 1;
    if (item.kind === 'supervisor_escalation') {
      urgentEscalationCount += 1;
    }
  }

  const totalHostCount = hosts.length;
  let onlineHostCount = 0;
  for (const host of hosts) {
    const snap = snapshotsByHost[host.hostId];
    const isOnline = snap
      ? snap.routeTier !== 'offline' && snap.phase !== 'offline'
      : host.online;
    if (isOnline) {
      onlineHostCount += 1;
    }
  }

  let tooltip: string;
  if (totalHostCount === 0) {
    tooltip = 'CC-AGENT · 尚未配对宿主机';
  } else if (pendingCount === 0) {
    tooltip = `CC-AGENT · ${onlineHostCount}/${totalHostCount} 台宿主机在线 · 无待办项`;
  } else if (urgentEscalationCount > 0) {
    tooltip = `CC-AGENT · 待处理 ${pendingCount} 项（含 ${urgentEscalationCount} 项监督升级） · ${onlineHostCount}/${totalHostCount} 台在线`;
  } else {
    tooltip = `CC-AGENT · 待处理 ${pendingCount} 项 · ${onlineHostCount}/${totalHostCount} 台宿主机在线`;
  }

  return {
    pendingCount,
    urgentEscalationCount,
    onlineHostCount,
    totalHostCount,
    tooltip,
  };
}

/**
 * Deterministic TS mirror of `crates/cc-client-core/src/native_shell.rs::filter_quick_approval_queue`:
 * returns pending tool approval items across all paired Hosts, unmuted first, chronological order.
 */
export function filterQuickApprovalQueue(
  inboxItems: readonly UnifiedInboxItem[],
): UnifiedInboxItem[] {
  return inboxItems
    .filter((item) => item.kind === 'approval')
    .slice()
    .sort((a, b) => {
      if (a.muted !== b.muted) return a.muted ? 1 : -1;
      if (a.createdAtMs !== b.createdAtMs) return a.createdAtMs - b.createdAtMs;
      if (a.hostId !== b.hostId) return a.hostId.localeCompare(b.hostId);
      return a.itemId.localeCompare(b.itemId);
    });
}
