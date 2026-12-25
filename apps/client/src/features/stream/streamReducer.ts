import type {
  AgentsMdSyncProposalDto,
  AppError,
  ApprovalResolution,
  AssetState,
  ContextMention,
  EventEnvelope,
  ExecutorTriple,
  ExternalPreviewEntry,
  GoalRunStatus,
  HarnessKind,
  PlanDagSnapshot,
  PlanStepNode,
  RiskLevel,
  RoleSlot,
  SteerMode,
  SupervisorEscalationDto,
  SupervisorTrigger,
  ToolCategory,
} from '../../bridge/generated';

export interface UserPromptBlock {
  kind: 'user_prompt';
  id: string;
  eventSeq: number | null;
  turnSeq: number | null;
  causalityCmdId: string | null;
  clientCmdId: string | null;
  prompt: string;
  mentions: ContextMention[];
  assetHashes: string[];
  missingMentions: string[];
  hostAlias: string;
  harness: HarnessKind;
  modelId: string;
  tsMs: number;
  offlineQueued: boolean;
}

export interface ThinkingBlockItem {
  kind: 'thinking';
  id: string;
  eventSeq: number;
  turnSeq: number | null;
  text: string;
  lineCount: number;
  startedAtMs: number;
  durationMs: number | null;
  completed: boolean;
  expanded: boolean;
  /** Once user manually clicks toggle (`userToggled = true`), streaming updates NEVER auto-collapse it (`Q3`). */
  userToggled: boolean;
}

export interface SteerAnchorItem {
  kind: 'steer';
  id: string;
  eventSeq: number | null;
  turnSeq: number | null;
  causalityCmdId: string | null;
  mode: SteerMode;
  text: string;
  tsMs: number;
  optimistic: boolean;
  waitingToolCallId: string | null;
  waitingStartedAtMs: number | null;
}

export interface AssistantMessageBlock {
  kind: 'assistant_message';
  id: string;
  eventSeq: number;
  turnSeq: number | null;
  text: string;
  streaming: boolean;
  startedAtMs: number;
  tps: number | null;
}

export interface TurnErrorBlock {
  kind: 'turn_error';
  id: string;
  eventSeq: number;
  turnSeq: number;
  prompt: string;
  mentions: ContextMention[];
  assetHashes: string[];
  error: AppError;
  retryable: boolean;
  tsMs: number;
  resolvedByResume?: boolean;
  resolvedBySwitch?: {
    to: ExecutorTriple;
    channelId: string;
  };
}

export interface ReadOnlyToolCallEntry {
  callId: string;
  eventSeq: number;
  title: string;
  summary: string;
  output: string;
  completed: boolean;
  ok: boolean;
  durationMs: number | null;
  outputTruncated: boolean;
}

export interface ReadOnlyToolGroupBlock {
  kind: 'readonly_tool_group';
  id: string;
  eventSeq: number;
  turnSeq: number | null;
  items: ReadOnlyToolCallEntry[];
  startedAtMs: number;
  totalDurationMs: number;
  streaming: boolean;
  expanded: boolean;
  /** CS-05: Once manually toggled (`userToggled = true`), streaming updates NEVER auto-collapse it. */
  userToggled: boolean;
}

export interface FileEditRowBlock {
  kind: 'file_edit_row';
  id: string;
  callId: string | null;
  eventSeq: number;
  turnSeq: number | null;
  relPath: string;
  title: string;
  summary: string;
  output: string;
  additions: number | null;
  deletions: number | null;
  completed: boolean;
  ok: boolean;
  durationMs: number | null;
  outputTruncated: boolean;
  expanded: boolean;
  userToggled: boolean;
}

export interface ShellExecRowBlock {
  kind: 'shell_exec_row';
  id: string;
  callId: string;
  category: Extract<ToolCategory, 'shell_exec' | 'mcp_call'>;
  eventSeq: number;
  turnSeq: number | null;
  title: string;
  command: string;
  output: string;
  startedAtMs: number;
  durationMs: number | null;
  exitCode: number | null;
  completed: boolean;
  ok: boolean;
  outputTruncated: boolean;
  expanded: boolean;
  userToggled: boolean;
}

export interface ApprovalCardBlock {
  kind: 'approval_card';
  id: string;
  approvalId: string;
  eventSeq: number;
  turnSeq: number | null;
  risk: RiskLevel;
  toolName: string;
  inputJson: string;
  supportsUpdatedInput: boolean;
  sessionTrustPrefix: string | null;
  hibernated: boolean;
  status: 'pending' | 'approved' | 'rejected';
  decision: ApprovalResolution | null;
  decidedBy: string | null;
  updatedInputJson: string | null;
  offlineQueuedCmdId: string | null;
  tsMs: number;
}

export interface PlanApprovalBlock {
  kind: 'plan_card';
  id: string;
  planId: string;
  eventSeq: number;
  turnSeq: null;
  plan: PlanDagSnapshot;
  offlineQueuedCmdId: string | null;
  /** CS-05: Pending plan cards NEVER auto-collapse; resolved cards honor `userToggled`. */
  expanded: boolean;
  userToggled: boolean;
  tsMs: number;
}

export interface HandoffDividerBlock {
  kind: 'handoff_divider';
  id: string;
  eventSeq: number;
  turnSeq: number | null;
  from: ExecutorTriple | null;
  to: ExecutorTriple | null;
  channelId: string;
  authoritativeVerbatim: boolean;
  artifactPath: string | null;
  previewMarkdown: string | null;
  lineageCount: number;
  expanded: boolean;
  /** CS-05 / S-21 §三 row 3: once manually toggled, streaming updates NEVER auto-collapse it. */
  userToggled: boolean;
  tsMs: number;
}

export interface ExternalSyncBannerBlock {
  kind: 'external_sync_banner';
  id: string;
  eventSeq: number;
  turnSeq: null;
  externalId: string;
  harness: HarnessKind;
  lockedByExternal: boolean;
  deltaItems: number;
  released: boolean;
  /** True only when this event represents the transition into released state (not a subsequent 0-delta sync). */
  releaseTransition: boolean;
  resumeCommand: string | null;
  appendedEntries: ExternalPreviewEntry[];
  tsMs: number;
}

export interface GoalIterationBlock {
  kind: 'goal_iteration';
  id: string;
  eventSeq: number;
  turnSeq: null;
  iteration: number;
  maxIterations: number | null;
  lockedAcCount: number;
  totalAcCount: number;
  verifyExitCode: number | null;
  verifyOutputExcerpt: string | null;
  rotated: boolean;
  circuitBroken: boolean;
  goalStatus: GoalRunStatus | null;
  statusReason: string | null;
  contextUsagePct: number | null;
  contextRotatePercent: number;
  tsMs: number;
}

export interface RolledBackAttemptBlock {
  kind: 'rolled_back_group';
  id: string;
  eventSeq: number;
  targetTurnSeq: number;
  restoredFilesCount: number;
  keptExternalFilesCount: number;
  originalBlocks: StreamBlock[];
  expanded: boolean;
  userToggled: boolean;
  tsMs: number;
}

export interface AgentsMdSyncBlock {
  kind: 'agents_md_sync';
  id: string;
  proposalId: string;
  eventSeq: number;
  turnSeq: null;
  proposal: AgentsMdSyncProposalDto;
  offlineQueuedCmdId: string | null;
  expanded: boolean;
  userToggled: boolean;
  tsMs: number;
}

export interface SupervisorNoteBlock {
  kind: 'supervisor_note';
  id: string;
  eventSeq: number;
  turnSeq: null;
  trigger: SupervisorTrigger;
  note: string;
  escalated: boolean;
  escalation: SupervisorEscalationDto | null;
  /** CS-05: escalated notes NEVER collapse; normal notes honor `userToggled = true`. */
  expanded: boolean;
  userToggled: boolean;
  tsMs: number;
}

export interface DesignAssetBlock {
  kind: 'design_asset';
  id: string;
  blake3Hex: string;
  eventSeq: number;
  turnSeq: null;
  role: RoleSlot;
  mime: string;
  relPath: string;
  byteLen: number;
  width: number;
  height: number;
  state: AssetState;
  prompt: string | null;
  offlineQueuedCmdId: string | null;
  /** CS-05: Pending design cards NEVER auto-collapse; resolved cards honor `userToggled`. */
  expanded: boolean;
  userToggled: boolean;
  tsMs: number;
}

export type StreamBlock =
  | UserPromptBlock
  | ThinkingBlockItem
  | ReadOnlyToolGroupBlock
  | FileEditRowBlock
  | ShellExecRowBlock
  | ApprovalCardBlock
  | PlanApprovalBlock
  | AgentsMdSyncBlock
  | SupervisorNoteBlock
  | DesignAssetBlock
  | SteerAnchorItem
  | AssistantMessageBlock
  | TurnErrorBlock
  | HandoffDividerBlock
  | ExternalSyncBannerBlock
  | GoalIterationBlock
  | RolledBackAttemptBlock;

export interface StreamTimelineState {
  blocks: StreamBlock[];
  seenSeqs: number[];
  earliestEventSeq: number | null;
  latestEventSeq: number;
  lastTurnSeq: number;
  running: boolean;
  activeTurnSeq: number | null;
  activeTurnPrompt: string;
  /** Calm inline notice during bounded transient-network backoff retry (0 rate-limit error, 0 switch — S-20). */
  transientRetryNotice: string | null;
  /** Monotonic counter incremented ONLY on live streaming events (not upward backfill) to drive unread pill `N`. */
  actionSeq: number;
}

export function createEmptyStreamState(): StreamTimelineState {
  return {
    blocks: [],
    seenSeqs: [],
    earliestEventSeq: null,
    latestEventSeq: 0,
    lastTurnSeq: 0,
    running: false,
    activeTurnSeq: null,
    activeTurnPrompt: '',
    transientRetryNotice: null,
    actionSeq: 0,
  };
}

function countNonEmptyLines(text: string): number {
  if (!text) return 0;
  return text.split('\n').filter((line) => line.length > 0).length;
}

function estimateStreamingTps(text: string, startedAtMs: number, nowMs: number): number {
  const approxTokens = Math.max(1, text.length / 3.2);
  const elapsedSec = Math.max(0.25, (nowMs - startedAtMs) / 1000);
  return Math.round((approxTokens / elapsedSec) * 10) / 10;
}

function applySingleEnvelope(
  blocks: StreamBlock[],
  ev: EventEnvelope,
  hostAlias: string,
  ctx: {
    running: boolean;
    activeTurnSeq: number | null;
    activeTurnPrompt: string;
    lastTurnSeq: number;
    transientRetryNotice: string | null;
    isBackfill: boolean;
  },
): void {
  const domain = ev.event;

  if (domain.kind === 'task_status_changed') {
    if (!ctx.isBackfill) {
      if (domain.status === 'running' && domain.reason && domain.reason.includes('退避重试')) {
        ctx.transientRetryNotice = domain.reason;
      } else if (domain.status !== 'running') {
        ctx.transientRetryNotice = null;
      }
    }
    return;
  }

  if (domain.kind === 'external_session_synced') {
    ctx.transientRetryNotice = null;
    let prevReleased = false;
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const b = blocks[i];
      if (b && b.kind === 'external_sync_banner' && b.externalId === domain.external_id) {
        prevReleased = b.released;
        break;
      }
    }
    blocks.push({
      kind: 'external_sync_banner',
      id: `ext-sync-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: null,
      externalId: domain.external_id,
      harness: domain.harness,
      lockedByExternal: domain.locked_by_external,
      deltaItems: domain.delta_items,
      released: domain.released,
      releaseTransition: domain.released && !prevReleased && domain.delta_items === 0,
      resumeCommand: domain.resume_command ?? null,
      appendedEntries: (domain.appended_entries ?? []).map((entry) => ({ ...entry })),
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'handoff_prepared') {
    ctx.transientRetryNotice = null;
    blocks.push({
      kind: 'handoff_divider',
      id: `handoff-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: null,
      from: domain.from,
      to: null,
      channelId: 'default',
      authoritativeVerbatim: domain.authoritative_verbatim,
      artifactPath: domain.artifact_path,
      previewMarkdown: domain.preview_markdown ?? null,
      lineageCount: 0,
      expanded: false,
      userToggled: false,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'executor_switched') {
    ctx.transientRetryNotice = null;
    const targetChannel = domain.channel_id?.trim() ? domain.channel_id.trim() : 'default';
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const candidate = blocks[i];
      if (
        candidate &&
        candidate.kind === 'turn_error' &&
        !candidate.resolvedByResume &&
        !candidate.resolvedBySwitch &&
        (candidate.error.code === 'RATE_LIMIT_EXHAUSTED' ||
          candidate.error.code === 'HARNESS_AUTH_EXPIRED')
      ) {
        blocks[i] = {
          ...candidate,
          resolvedBySwitch: { to: domain.to, channelId: targetChannel },
        };
      }
    }
    // Pair with a preceding `handoff_prepared` divider if present; otherwise create a cross-harness
    // divider ONLY when switching sessions (`from_session_id !== to_session_id`, preserving S-19
    // zero-handoff in-pool channel switches without a cross-harness divider).
    let paired = false;
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'handoff_divider' && item.to === null) {
        blocks[i] = {
          ...item,
          to: domain.to,
          channelId: targetChannel,
          lineageCount: domain.lineage_count,
        };
        paired = true;
        break;
      }
    }
    if (!paired && domain.from_session_id !== domain.to_session_id) {
      blocks.push({
        kind: 'handoff_divider',
        id: `handoff-switch-seq-${ev.eventSeq}`,
        eventSeq: ev.eventSeq,
        turnSeq: null,
        from: null,
        to: domain.to,
        channelId: targetChannel,
        authoritativeVerbatim: false,
        artifactPath: null,
        previewMarkdown: null,
        lineageCount: domain.lineage_count,
        expanded: false,
        userToggled: false,
        tsMs: ev.tsMs,
      });
    }
    return;
  }

  if (domain.kind === 'turn_started') {
    ctx.transientRetryNotice = null;
    ctx.lastTurnSeq = Math.max(ctx.lastTurnSeq, domain.turn_seq);
    ctx.activeTurnPrompt = domain.prompt;
    if (!ctx.isBackfill) {
      ctx.running = true;
      ctx.activeTurnSeq = domain.turn_seq;
    }

    // Any previously suspended `HARNESS_AUTH_EXPIRED` / `HARNESS_BOOT_TIMEOUT` banner is resolved once a turn resumes
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const candidate = blocks[i];
      if (
        candidate &&
        candidate.kind === 'turn_error' &&
        !candidate.resolvedByResume &&
        (candidate.error.code === 'HARNESS_AUTH_EXPIRED' ||
          candidate.error.code === 'HARNESS_BOOT_TIMEOUT')
      ) {
        blocks[i] = { ...candidate, resolvedByResume: true };
      }
    }

    // Reconcile optimistic or previously offline-queued user prompt block seamlessly on execution
    const matchIdx = blocks.findIndex(
      (b) =>
        b.kind === 'user_prompt' &&
        b.eventSeq === null &&
        ((ev.causalityCmdId !== null && b.causalityCmdId === ev.causalityCmdId) ||
          (!b.offlineQueued && b.prompt === domain.prompt)),
    );
    if (matchIdx >= 0) {
      const prev = blocks[matchIdx] as UserPromptBlock;
      blocks[matchIdx] = {
        ...prev,
        eventSeq: ev.eventSeq,
        turnSeq: domain.turn_seq,
        causalityCmdId: ev.causalityCmdId,
        harness: domain.triple.harness,
        modelId: domain.triple.modelId,
        prompt: domain.prompt || prev.prompt,
        mentions: (domain.mentions?.length ?? 0) > 0 ? domain.mentions : prev.mentions,
        assetHashes:
          (domain.asset_hashes?.length ?? 0) > 0 ? domain.asset_hashes : prev.assetHashes,
        missingMentions:
          (domain.missing_mentions?.length ?? 0) > 0
            ? domain.missing_mentions
            : prev.missingMentions,
        offlineQueued: false,
      };
      return;
    }

    blocks.push({
      kind: 'user_prompt',
      id: `user-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: domain.turn_seq,
      causalityCmdId: ev.causalityCmdId,
      clientCmdId: ev.causalityCmdId,
      prompt: domain.prompt,
      mentions: domain.mentions ?? [],
      assetHashes: domain.asset_hashes ?? [],
      missingMentions: domain.missing_mentions ?? [],
      hostAlias,
      harness: domain.triple.harness,
      modelId: domain.triple.modelId,
      tsMs: ev.tsMs,
      offlineQueued: false,
    });
    return;
  }

  if (domain.kind === 'thinking_delta') {
    ctx.transientRetryNotice = null;
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const candidate = blocks[i];
      if (
        candidate &&
        candidate.kind === 'thinking' &&
        !candidate.completed &&
        candidate.turnSeq === ctx.activeTurnSeq
      ) {
        const nextText = `${candidate.text}${domain.text}`;
        blocks[i] = {
          ...candidate,
          text: nextText,
          lineCount: countNonEmptyLines(nextText),
        };
        return;
      }
      if (candidate && candidate.kind === 'user_prompt') {
        break;
      }
    }
    blocks.push({
      kind: 'thinking',
      id: `thinking-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: ctx.activeTurnSeq,
      text: domain.text,
      lineCount: countNonEmptyLines(domain.text),
      startedAtMs: ev.tsMs,
      durationMs: null,
      completed: false,
      expanded: false,
      userToggled: false,
    });
    return;
  }

  if (domain.kind === 'thinking_completed') {
    // Locate the most recent open thinking block
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'thinking' && !item.completed) {
        blocks[i] = {
          ...item,
          lineCount: Math.max(domain.summary_lines, item.lineCount),
          durationMs: domain.duration_ms,
          completed: true,
          // Q3 invariant: NEVER auto-collapse if user manually toggled!
          expanded: item.userToggled ? item.expanded : false,
        };
        return;
      }
    }
    blocks.push({
      kind: 'thinking',
      id: `thinking-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: ctx.activeTurnSeq,
      text: '',
      lineCount: domain.summary_lines,
      startedAtMs: ev.tsMs - domain.duration_ms,
      durationMs: domain.duration_ms,
      completed: true,
      expanded: false,
      userToggled: false,
    });
    return;
  }

  if (domain.kind === 'tool_call_started') {
    ctx.transientRetryNotice = null;
    if (domain.category === 'read_only') {
      const entry: ReadOnlyToolCallEntry = {
        callId: domain.call_id,
        eventSeq: ev.eventSeq,
        title: domain.title,
        summary: domain.summary,
        output: '',
        completed: false,
        ok: true,
        durationMs: null,
        outputTruncated: false,
      };
      // Strictly merge ONLY contiguous adjacent `ReadOnly` calls in the same turn (`S-11` §4.2)
      const last = blocks[blocks.length - 1];
      if (
        last &&
        last.kind === 'readonly_tool_group' &&
        last.turnSeq === ctx.activeTurnSeq
      ) {
        if (last.items.some((item) => item.callId === domain.call_id)) {
          return;
        }
        blocks[blocks.length - 1] = {
          ...last,
          items: [...last.items, entry],
          streaming: true,
          expanded: last.userToggled ? last.expanded : false,
        };
        return;
      }
      blocks.push({
        kind: 'readonly_tool_group',
        id: `ro-group-seq-${ev.eventSeq}`,
        eventSeq: ev.eventSeq,
        turnSeq: ctx.activeTurnSeq,
        items: [entry],
        startedAtMs: ev.tsMs,
        totalDurationMs: 0,
        streaming: true,
        expanded: false,
        userToggled: false,
      });
      return;
    }

    if (domain.category === 'file_edit') {
      // Avoid duplicate row if same call_id replayed
      if (blocks.some((b) => b.kind === 'file_edit_row' && b.callId === domain.call_id)) {
        return;
      }
      blocks.push({
        kind: 'file_edit_row',
        id: `file-edit-seq-${ev.eventSeq}`,
        callId: domain.call_id,
        eventSeq: ev.eventSeq,
        turnSeq: ctx.activeTurnSeq,
        relPath: domain.summary || domain.title,
        title: domain.title,
        summary: domain.summary,
        output: '',
        additions: null,
        deletions: null,
        completed: false,
        ok: true,
        durationMs: null,
        outputTruncated: false,
        expanded: false,
        userToggled: false,
      });
      return;
    }

    // ShellExec or McpCall -> independent row
    if (blocks.some((b) => b.kind === 'shell_exec_row' && b.callId === domain.call_id)) {
      return;
    }
    blocks.push({
      kind: 'shell_exec_row',
      id: `shell-seq-${ev.eventSeq}`,
      callId: domain.call_id,
      category: domain.category === 'mcp_call' ? 'mcp_call' : 'shell_exec',
      eventSeq: ev.eventSeq,
      turnSeq: ctx.activeTurnSeq,
      title: domain.title,
      command: domain.summary || domain.title,
      output: '',
      startedAtMs: ev.tsMs,
      durationMs: null,
      exitCode: null,
      completed: false,
      ok: true,
      outputTruncated: false,
      expanded: false,
      userToggled: false,
    });
    return;
  }

  if (domain.kind === 'tool_call_output_delta') {
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (!item) continue;
      if (item.kind === 'shell_exec_row' && item.callId === domain.call_id) {
        blocks[i] = {
          ...item,
          output: `${item.output}${domain.chunk}`,
        };
        return;
      }
      if (item.kind === 'file_edit_row' && item.callId === domain.call_id) {
        blocks[i] = {
          ...item,
          output: `${item.output}${domain.chunk}`,
        };
        return;
      }
      if (item.kind === 'readonly_tool_group') {
        const entryIdx = item.items.findIndex((entry) => entry.callId === domain.call_id);
        if (entryIdx >= 0) {
          const nextItems = [...item.items];
          const prevEntry = nextItems[entryIdx]!;
          nextItems[entryIdx] = {
            ...prevEntry,
            output: `${prevEntry.output}${domain.chunk}`,
          };
          blocks[i] = {
            ...item,
            items: nextItems,
          };
          return;
        }
      }
    }
    return;
  }

  if (domain.kind === 'file_edited') {
    // Enrich matching FileEditRow in current turn instead of duplicating rows
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (!item) continue;
      if (item.kind === 'user_prompt') break;
      if (
        item.kind === 'file_edit_row' &&
        (item.relPath === domain.rel_path || (!item.completed && item.additions === null))
      ) {
        blocks[i] = {
          ...item,
          relPath: domain.rel_path,
          additions: domain.additions,
          deletions: domain.deletions,
        };
        return;
      }
    }
    blocks.push({
      kind: 'file_edit_row',
      id: `file-edit-seq-${ev.eventSeq}`,
      callId: null,
      eventSeq: ev.eventSeq,
      turnSeq: ctx.activeTurnSeq,
      relPath: domain.rel_path,
      title: 'Edit',
      summary: domain.rel_path,
      output: `已修改 ${domain.rel_path} (+${domain.additions} -${domain.deletions})`,
      additions: domain.additions,
      deletions: domain.deletions,
      completed: true,
      ok: true,
      durationMs: null,
      outputTruncated: false,
      expanded: false,
      userToggled: false,
    });
    return;
  }

  if (domain.kind === 'tool_call_completed') {
    // Clear any `SoftPreempt` waiting bar anchored to this mutating tool once it settles (`S-17` §二 row 4)
    for (let j = blocks.length - 1; j >= 0; j -= 1) {
      const steerItem = blocks[j];
      if (
        steerItem &&
        steerItem.kind === 'steer' &&
        steerItem.waitingToolCallId === domain.call_id
      ) {
        blocks[j] = {
          ...steerItem,
          waitingToolCallId: null,
          waitingStartedAtMs: null,
        };
      }
    }
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (!item) continue;
      if (item.kind === 'readonly_tool_group') {
        const entryIdx = item.items.findIndex((entry) => entry.callId === domain.call_id);
        if (entryIdx >= 0) {
          const nextItems = [...item.items];
          const prevEntry = nextItems[entryIdx]!;
          nextItems[entryIdx] = {
            ...prevEntry,
            completed: true,
            ok: domain.ok,
            durationMs: domain.duration_ms,
            outputTruncated: prevEntry.outputTruncated || domain.output_truncated,
          };
          const totalDurationMs = nextItems.reduce(
            (sum, entry) => sum + (entry.durationMs ?? 0),
            0,
          );
          const stillStreaming = nextItems.some((entry) => !entry.completed);
          blocks[i] = {
            ...item,
            items: nextItems,
            totalDurationMs,
            streaming: stillStreaming,
            // CS-05 invariant: NEVER auto-collapse when `userToggled === true`
            expanded: item.userToggled ? item.expanded : false,
          };
          return;
        }
      }
      if (item.kind === 'file_edit_row' && item.callId === domain.call_id) {
        blocks[i] = {
          ...item,
          completed: true,
          ok: domain.ok,
          durationMs: domain.duration_ms,
          outputTruncated: item.outputTruncated || domain.output_truncated,
          expanded: item.userToggled ? item.expanded : false,
        };
        return;
      }
      if (item.kind === 'shell_exec_row' && item.callId === domain.call_id) {
        const failed = !domain.ok || (domain.exit_code !== null && domain.exit_code !== 0);
        blocks[i] = {
          ...item,
          completed: true,
          ok: domain.ok,
          durationMs: domain.duration_ms,
          exitCode: domain.exit_code,
          outputTruncated: item.outputTruncated || domain.output_truncated,
          // CS-05 / S-11 §17: non-zero exit code or !ok FORCES auto-expand & NEVER auto-collapses
          expanded: failed ? true : item.userToggled ? item.expanded : false,
          userToggled: failed ? false : item.userToggled,
        };
        return;
      }
    }
    return;
  }

  if (domain.kind === 'approval_requested') {
    const existingIdx = blocks.findIndex(
      (b) => b.kind === 'approval_card' && b.approvalId === domain.approval_id,
    );
    if (existingIdx >= 0) {
      const prev = blocks[existingIdx] as ApprovalCardBlock;
      blocks[existingIdx] = {
        ...prev,
        risk: domain.risk,
        toolName: domain.tool_name,
        inputJson: domain.input_json,
        supportsUpdatedInput: domain.supports_updated_input,
        sessionTrustPrefix: domain.session_trust_prefix,
        hibernated: prev.hibernated || domain.hibernated,
      };
      return;
    }
    blocks.push({
      kind: 'approval_card',
      id: `approval-${domain.approval_id}`,
      approvalId: domain.approval_id,
      eventSeq: ev.eventSeq,
      turnSeq: ctx.activeTurnSeq,
      risk: domain.risk,
      toolName: domain.tool_name,
      inputJson: domain.input_json,
      supportsUpdatedInput: domain.supports_updated_input,
      sessionTrustPrefix: domain.session_trust_prefix,
      hibernated: domain.hibernated,
      status: 'pending',
      decision: null,
      decidedBy: null,
      updatedInputJson: null,
      offlineQueuedCmdId: null,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'approval_hibernated') {
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'approval_card' && item.approvalId === domain.approval_id) {
        blocks[i] = {
          ...item,
          hibernated: true,
        };
        return;
      }
    }
    return;
  }

  if (domain.kind === 'approval_resolved') {
    const nextStatus = domain.decision === 'reject' ? 'rejected' : 'approved';
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'approval_card' && item.approvalId === domain.approval_id) {
        blocks[i] = {
          ...item,
          status: nextStatus,
          decision: domain.decision,
          decidedBy: domain.decided_by,
          updatedInputJson: domain.updated_input_json ?? item.updatedInputJson,
          offlineQueuedCmdId: null,
        };
        return;
      }
    }
    return;
  }

  if (domain.kind === 'plan_submitted') {
    let parsedPlan: PlanDagSnapshot | null = null;
    if (domain.plan) {
      parsedPlan = {
        ...domain.plan,
        steps: domain.plan.steps.map((s) => ({ ...s, dependsOn: [...s.dependsOn] })),
      };
    } else {
      try {
        const rawSteps = JSON.parse(domain.steps_json) as unknown;
        const steps: PlanStepNode[] = Array.isArray(rawSteps)
          ? rawSteps.map((raw, idx) => {
              const obj =
                typeof raw === 'object' && raw !== null ? (raw as Record<string, unknown>) : {};
              return {
                stepNo:
                  typeof obj.stepNo === 'number'
                    ? obj.stepNo
                    : typeof obj.step_no === 'number'
                      ? obj.step_no
                      : idx + 1,
                title: typeof obj.title === 'string' ? obj.title : `步骤 ${idx + 1}`,
                role: (obj.role as PlanStepNode['role']) ?? 'implementer',
                goal: typeof obj.goal === 'string' ? obj.goal : '',
                dependsOn: Array.isArray(obj.dependsOn)
                  ? obj.dependsOn.filter((n): n is number => typeof n === 'number')
                  : Array.isArray(obj.depends_on)
                    ? obj.depends_on.filter((n): n is number => typeof n === 'number')
                    : [],
                designArtifactId:
                  typeof obj.designArtifactId === 'string'
                    ? obj.designArtifactId
                    : typeof obj.design_artifact_id === 'string'
                      ? obj.design_artifact_id
                      : null,
                status: (obj.status as PlanStepNode['status']) ?? 'pending',
              };
            })
          : [];
        parsedPlan = {
          planId: domain.plan_id,
          taskId: ev.taskId ?? '',
          summary: domain.summary ?? null,
          steps,
          status: 'pending_approval',
          feedback: null,
          decidedBy: null,
          createdAtMs: ev.tsMs,
          decidedAtMs: null,
        };
      } catch {
        parsedPlan = {
          planId: domain.plan_id,
          taskId: ev.taskId ?? '',
          summary: domain.summary ?? null,
          steps: [],
          status: 'pending_approval',
          feedback: null,
          decidedBy: null,
          createdAtMs: ev.tsMs,
          decidedAtMs: null,
        };
      }
    }

    const existingIdx = blocks.findIndex(
      (b) => b.kind === 'plan_card' && b.planId === domain.plan_id,
    );
    if (existingIdx >= 0) {
      const prev = blocks[existingIdx] as PlanApprovalBlock;
      const isPending = parsedPlan.status === 'pending_approval';
      blocks[existingIdx] = {
        ...prev,
        plan: parsedPlan,
        expanded: isPending ? true : prev.userToggled ? prev.expanded : false,
      };
      return;
    }

    blocks.push({
      kind: 'plan_card',
      id: `plan-${domain.plan_id}`,
      planId: domain.plan_id,
      eventSeq: ev.eventSeq,
      turnSeq: null,
      plan: parsedPlan,
      offlineQueuedCmdId: null,
      expanded: parsedPlan.status === 'pending_approval',
      userToggled: false,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'plan_decided') {
    const nextDecisionStatus = domain.approved
      ? ('approved' as const)
      : ('revision_requested' as const);
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'plan_card' && item.planId === domain.plan_id) {
        blocks[i] = {
          ...item,
          plan: {
            ...item.plan,
            status: nextDecisionStatus,
            feedback: domain.feedback ?? item.plan.feedback,
            decidedBy: domain.decided_by ?? item.plan.decidedBy,
            decidedAtMs: ev.tsMs,
          },
          offlineQueuedCmdId: null,
          // CS-05: honor `userToggled` immunity; otherwise converge to calm low-noise resolved summary bar
          expanded: item.userToggled ? item.expanded : false,
        };
        return;
      }
    }
    return;
  }

  if (domain.kind === 'agents_md_sync_proposed') {
    const proposal = { ...domain.proposal };
    const existingIdx = blocks.findIndex(
      (b) => b.kind === 'agents_md_sync' && b.proposalId === proposal.proposalId,
    );
    if (existingIdx >= 0) {
      const prev = blocks[existingIdx] as AgentsMdSyncBlock;
      const isPending = proposal.status === 'pending_approval';
      blocks[existingIdx] = {
        ...prev,
        proposal,
        expanded: isPending ? true : prev.userToggled ? prev.expanded : false,
      };
      return;
    }
    blocks.push({
      kind: 'agents_md_sync',
      id: `amd-${proposal.proposalId}`,
      proposalId: proposal.proposalId,
      eventSeq: ev.eventSeq,
      turnSeq: null,
      proposal,
      offlineQueuedCmdId: null,
      expanded: proposal.status === 'pending_approval',
      userToggled: false,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'agents_md_sync_decided') {
    const nextDecisionStatus = domain.approved
      ? ('approved' as const)
      : ('revision_requested' as const);
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'agents_md_sync' && item.proposalId === domain.proposal_id) {
        blocks[i] = {
          ...item,
          proposal: {
            ...item.proposal,
            status: nextDecisionStatus,
            decidedBy: domain.decided_by ?? item.proposal.decidedBy,
          },
          offlineQueuedCmdId: null,
          expanded: item.userToggled ? item.expanded : false,
        };
        return;
      }
    }
    return;
  }

  if (domain.kind === 'supervisor_noted') {
    const escalated = Boolean(domain.escalated);
    blocks.push({
      kind: 'supervisor_note',
      id: `sup-note-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: null,
      trigger: domain.trigger,
      note: domain.note,
      escalated,
      escalation: domain.escalation ?? null,
      expanded: escalated,
      userToggled: false,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'turn_steered') {
    const waitingToolCallId = domain.waiting_tool_call_id ?? null;
    const optIdx = blocks.findIndex(
      (b) =>
        b.kind === 'steer' &&
        b.optimistic &&
        ((ev.causalityCmdId !== null && b.causalityCmdId === ev.causalityCmdId) ||
          b.text === domain.text),
    );
    if (optIdx >= 0) {
      const prev = blocks[optIdx] as SteerAnchorItem;
      blocks[optIdx] = {
        ...prev,
        eventSeq: ev.eventSeq,
        turnSeq: domain.turn_seq,
        mode: domain.mode,
        optimistic: false,
        waitingToolCallId,
        waitingStartedAtMs: waitingToolCallId ? (prev.waitingStartedAtMs ?? ev.tsMs) : null,
      };
      return;
    }
    if (waitingToolCallId === null) {
      // Settle / force-preempt follow-up transitions existing waiting (or just-settled) steer row in-place -> `⚡ 已改向并续跑`
      for (let i = blocks.length - 1; i >= 0; i -= 1) {
        const candidate = blocks[i];
        if (!candidate) continue;
        if (candidate.kind === 'user_prompt') break;
        if (
          candidate.kind === 'steer' &&
          (candidate.waitingToolCallId !== null ||
            (candidate.mode === 'soft_preempt' &&
              candidate.turnSeq === domain.turn_seq &&
              candidate.text === domain.text))
        ) {
          blocks[i] = {
            ...candidate,
            eventSeq: ev.eventSeq,
            turnSeq: domain.turn_seq,
            mode: domain.mode,
            text: domain.text || candidate.text,
            optimistic: false,
            waitingToolCallId: null,
            waitingStartedAtMs: null,
          };
          return;
        }
      }
    }
    blocks.push({
      kind: 'steer',
      id: `steer-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: domain.turn_seq,
      causalityCmdId: ev.causalityCmdId,
      mode: domain.mode,
      text: domain.text,
      tsMs: ev.tsMs,
      optimistic: false,
      waitingToolCallId,
      waitingStartedAtMs: waitingToolCallId ? ev.tsMs : null,
    });
    return;
  }

  if (domain.kind === 'message_delta') {
    ctx.transientRetryNotice = null;
    const last = blocks[blocks.length - 1];
    if (last && last.kind === 'assistant_message' && last.streaming) {
      const nextText = `${last.text}${domain.text}`;
      blocks[blocks.length - 1] = {
        ...last,
        text: nextText,
        tps: estimateStreamingTps(nextText, last.startedAtMs, ev.tsMs),
      };
      return;
    }
    blocks.push({
      kind: 'assistant_message',
      id: `msg-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: ctx.activeTurnSeq,
      text: domain.text,
      streaming: true,
      startedAtMs: ev.tsMs,
      tps: estimateStreamingTps(domain.text, ev.tsMs - 250, ev.tsMs),
    });
    return;
  }

  if (domain.kind === 'message_completed') {
    ctx.transientRetryNotice = null;
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'assistant_message' && item.streaming) {
        blocks[i] = {
          ...item,
          text: domain.full_text,
          streaming: false,
          tps: domain.tps,
        };
        return;
      }
    }
    blocks.push({
      kind: 'assistant_message',
      id: `msg-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: ctx.activeTurnSeq,
      text: domain.full_text,
      streaming: false,
      startedAtMs: ev.tsMs,
      tps: domain.tps,
    });
    return;
  }

  if (domain.kind === 'turn_completed') {
    ctx.transientRetryNotice = null;
    ctx.lastTurnSeq = Math.max(ctx.lastTurnSeq, domain.turn_seq);
    if (!ctx.isBackfill) {
      ctx.running = false;
      ctx.activeTurnSeq = null;
    }
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'thinking' && !item.completed) {
        blocks[i] = {
          ...item,
          completed: true,
          durationMs: item.durationMs ?? Math.max(200, ev.tsMs - item.startedAtMs),
          expanded: item.userToggled ? item.expanded : false,
        };
      }
      if (item && item.kind === 'readonly_tool_group' && item.streaming) {
        blocks[i] = {
          ...item,
          streaming: false,
          expanded: item.userToggled ? item.expanded : false,
        };
      }
      if (item && item.kind === 'assistant_message' && item.streaming) {
        blocks[i] = { ...item, streaming: false };
      }
      if (item && item.kind === 'steer' && item.waitingToolCallId !== null) {
        blocks[i] = { ...item, waitingToolCallId: null, waitingStartedAtMs: null };
      }
    }
    return;
  }

  if (domain.kind === 'turn_failed') {
    ctx.transientRetryNotice = null;
    ctx.lastTurnSeq = Math.max(ctx.lastTurnSeq, domain.turn_seq);
    if (!ctx.isBackfill) {
      ctx.running = false;
      ctx.activeTurnSeq = null;
    }
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'thinking' && !item.completed) {
        blocks[i] = {
          ...item,
          completed: true,
          durationMs: item.durationMs ?? Math.max(200, ev.tsMs - item.startedAtMs),
          expanded: item.userToggled ? item.expanded : false,
        };
      }
      if (item && item.kind === 'readonly_tool_group' && item.streaming) {
        blocks[i] = {
          ...item,
          streaming: false,
          expanded: item.userToggled ? item.expanded : false,
        };
      }
      if (item && item.kind === 'assistant_message' && item.streaming) {
        blocks[i] = { ...item, streaming: false };
      }
      if (item && item.kind === 'steer' && item.waitingToolCallId !== null) {
        blocks[i] = { ...item, waitingToolCallId: null, waitingStartedAtMs: null };
      }
    }
    // Failed turns render <ErrorBanner /> and NEVER auto-collapse (Q3 / S-06 §2 row 6)
    let matchedPromptBlock: UserPromptBlock | undefined;
    for (let i = blocks.length - 1; i >= 0; i -= 1) {
      const item = blocks[i];
      if (item && item.kind === 'user_prompt' && item.turnSeq === domain.turn_seq) {
        matchedPromptBlock = item;
        break;
      }
    }
    blocks.push({
      kind: 'turn_error',
      id: `err-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: domain.turn_seq,
      prompt: matchedPromptBlock?.prompt || ctx.activeTurnPrompt,
      mentions: matchedPromptBlock ? [...matchedPromptBlock.mentions] : [],
      assetHashes: matchedPromptBlock ? [...matchedPromptBlock.assetHashes] : [],
      error: domain.error,
      retryable: domain.retryable,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'asset_produced') {
    const ext =
      domain.mime === 'image/jpeg'
        ? 'jpg'
        : domain.mime === 'image/webp'
          ? 'webp'
          : 'png';
    const resolvedRelPath =
      domain.rel_path && domain.rel_path.trim().length > 0
        ? domain.rel_path
        : `.agents/task/assets/${domain.blake3_hex}.${ext}`;
    const existingIdx = blocks.findIndex(
      (b) => b.kind === 'design_asset' && b.blake3Hex === domain.blake3_hex,
    );
    if (existingIdx >= 0) {
      const prev = blocks[existingIdx] as DesignAssetBlock;
      const isPending = domain.state === 'pending';
      blocks[existingIdx] = {
        ...prev,
        eventSeq: ev.eventSeq,
        role: domain.role,
        mime: domain.mime || prev.mime,
        relPath: domain.rel_path || prev.relPath,
        byteLen: domain.byte_len > 0 ? domain.byte_len : prev.byteLen,
        width: domain.width > 0 ? domain.width : prev.width,
        height: domain.height > 0 ? domain.height : prev.height,
        state: domain.state,
        prompt: domain.prompt ?? prev.prompt,
        offlineQueuedCmdId:
          domain.state === 'adopted' || domain.state === 'rejected'
            ? null
            : prev.offlineQueuedCmdId,
        expanded: isPending ? true : prev.userToggled ? prev.expanded : true,
        tsMs: ev.tsMs,
      };
      return;
    }
    blocks.push({
      kind: 'design_asset',
      id: `design-asset-${domain.blake3_hex}`,
      blake3Hex: domain.blake3_hex,
      eventSeq: ev.eventSeq,
      turnSeq: null,
      role: domain.role,
      mime: domain.mime,
      relPath: resolvedRelPath,
      byteLen: domain.byte_len ?? 0,
      width: domain.width,
      height: domain.height,
      state: domain.state,
      prompt: domain.prompt ?? null,
      offlineQueuedCmdId: null,
      expanded: true,
      userToggled: false,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'goal_iterated') {
    const gs = domain.goal_state ?? null;
    blocks.push({
      kind: 'goal_iteration',
      id: `goal-iter-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      turnSeq: null,
      iteration: domain.iteration,
      maxIterations: gs?.contract.maxIterations ?? null,
      lockedAcCount: domain.locked_ac_count,
      totalAcCount: domain.total_ac_count,
      verifyExitCode: domain.verify_exit_code,
      verifyOutputExcerpt: domain.verify_output_excerpt ?? gs?.lastVerifyOutputExcerpt ?? null,
      rotated: domain.rotated,
      circuitBroken: domain.circuit_broken,
      goalStatus: gs?.status ?? null,
      statusReason: gs?.statusReason ?? null,
      contextUsagePct: gs ? gs.contextUsagePct : null,
      contextRotatePercent: gs?.contract.contextRotatePercent ?? 75,
      tsMs: ev.tsMs,
    });
    return;
  }

  if (domain.kind === 'turn_rolled_back') {
    ctx.transientRetryNotice = null;
    // Append-only monotonic causal barrier (`FD-4` §4.3): mirror Host `last_turn_seq + 1`
    ctx.lastTurnSeq = Math.max(ctx.lastTurnSeq, domain.target_turn_seq) + 1;
    if (!ctx.isBackfill) {
      ctx.running = false;
      ctx.activeTurnSeq = null;
    }

    const firstRolledIdx = blocks.findIndex(
      (b) =>
        b.kind !== 'rolled_back_group' &&
        b.turnSeq !== null &&
        b.turnSeq >= domain.target_turn_seq,
    );
    const rolledSlice =
      firstRolledIdx >= 0 ? blocks.splice(firstRolledIdx) : [];

    blocks.push({
      kind: 'rolled_back_group',
      id: `rolled-back-seq-${ev.eventSeq}`,
      eventSeq: ev.eventSeq,
      targetTurnSeq: domain.target_turn_seq,
      restoredFilesCount: domain.restored_files,
      keptExternalFilesCount: domain.kept_external_files,
      originalBlocks: rolledSlice,
      expanded: false,
      userToggled: false,
      tsMs: ev.tsMs,
    });
  }
}

export function applyLiveEventBatch(
  state: StreamTimelineState,
  events: readonly EventEnvelope[],
  hostAlias: string,
): StreamTimelineState {
  if (events.length === 0) return state;
  const seen = new Set(state.seenSeqs);
  const fresh = events
    .filter((ev) => !seen.has(ev.eventSeq))
    .sort((a, b) => a.eventSeq - b.eventSeq);
  if (fresh.length === 0) return state;

  const nextBlocks = [...state.blocks];
  const ctx = {
    running: state.running,
    activeTurnSeq: state.activeTurnSeq,
    activeTurnPrompt: state.activeTurnPrompt,
    lastTurnSeq: state.lastTurnSeq,
    transientRetryNotice: state.transientRetryNotice,
    isBackfill: false,
  };

  let earliest = state.earliestEventSeq;
  let latest = state.latestEventSeq;
  const nextSeen = [...state.seenSeqs];

  for (const ev of fresh) {
    seen.add(ev.eventSeq);
    nextSeen.push(ev.eventSeq);
    earliest = earliest === null ? ev.eventSeq : Math.min(earliest, ev.eventSeq);
    latest = Math.max(latest, ev.eventSeq);
    applySingleEnvelope(nextBlocks, ev, hostAlias, ctx);
  }

  return {
    blocks: nextBlocks,
    seenSeqs: nextSeen,
    earliestEventSeq: earliest,
    latestEventSeq: latest,
    lastTurnSeq: ctx.lastTurnSeq,
    running: ctx.running,
    activeTurnSeq: ctx.activeTurnSeq,
    activeTurnPrompt: ctx.activeTurnPrompt,
    transientRetryNotice: ctx.transientRetryNotice,
    actionSeq: state.actionSeq + fresh.length,
  };
}

/**
 * Prepends older historical events returned by `fetchEventsBefore` (`FD-1` §1.2)
 * without incrementing `actionSeq` or disturbing live `running` state.
 */
export function prependBackfillEvents(
  state: StreamTimelineState,
  olderEvents: readonly EventEnvelope[],
  hostAlias: string,
): StreamTimelineState {
  if (olderEvents.length === 0) return state;
  const seen = new Set(state.seenSeqs);
  const fresh = olderEvents
    .filter((ev) => !seen.has(ev.eventSeq))
    .sort((a, b) => a.eventSeq - b.eventSeq);
  if (fresh.length === 0) return state;

  const prependedBlocks: StreamBlock[] = [];
  const ctx = {
    running: false,
    activeTurnSeq: null as number | null,
    activeTurnPrompt: '',
    lastTurnSeq: state.lastTurnSeq,
    transientRetryNotice: null as string | null,
    isBackfill: true,
  };

  let earliest = state.earliestEventSeq;
  const nextSeen = [...state.seenSeqs];

  for (const ev of fresh) {
    seen.add(ev.eventSeq);
    nextSeen.push(ev.eventSeq);
    earliest = earliest === null ? ev.eventSeq : Math.min(earliest, ev.eventSeq);
    applySingleEnvelope(prependedBlocks, ev, hostAlias, ctx);
  }

  const needsChronoMerge =
    state.earliestEventSeq !== null &&
    fresh.some((ev) => ev.eventSeq > state.earliestEventSeq!);
  const nextBlocks = needsChronoMerge
    ? [...prependedBlocks, ...state.blocks].sort((a, b) => {
        const aSeq = a.eventSeq ?? Number.MAX_SAFE_INTEGER;
        const bSeq = b.eventSeq ?? Number.MAX_SAFE_INTEGER;
        return aSeq - bSeq;
      })
    : [...prependedBlocks, ...state.blocks];

  return {
    ...state,
    blocks: nextBlocks,
    seenSeqs: nextSeen,
    earliestEventSeq: earliest,
  };
}

export function appendOptimisticUserPrompt(
  state: StreamTimelineState,
  opts: {
    clientCmdId: string;
    prompt: string;
    mentions?: ContextMention[];
    assetHashes?: string[];
    hostAlias: string;
    tsMs: number;
    offlineQueued: boolean;
    harness?: HarnessKind;
    modelId?: string;
  },
): StreamTimelineState {
  // Deduplicate if `turn_started` already arrived synchronously before command promise resolved
  if (
    !opts.offlineQueued &&
    state.blocks.some(
      (b) => b.kind === 'user_prompt' && b.causalityCmdId === opts.clientCmdId,
    )
  ) {
    return state;
  }

  const block: UserPromptBlock = {
    kind: 'user_prompt',
    id: opts.offlineQueued ? `offline-${opts.clientCmdId}` : `opt-user-${opts.clientCmdId}`,
    eventSeq: null,
    turnSeq: null,
    causalityCmdId: opts.clientCmdId,
    clientCmdId: opts.clientCmdId,
    prompt: opts.prompt,
    mentions: opts.mentions ?? [],
    assetHashes: opts.assetHashes ?? [],
    missingMentions: [],
    hostAlias: opts.hostAlias,
    harness: opts.harness ?? 'claude',
    modelId: opts.modelId ?? 'claude-sonnet-4-6',
    tsMs: opts.tsMs,
    offlineQueued: opts.offlineQueued,
  };

  return {
    ...state,
    blocks: [...state.blocks, block],
    activeTurnPrompt: opts.offlineQueued ? state.activeTurnPrompt : opts.prompt,
    actionSeq: state.actionSeq + 1,
  };
}

export function appendOptimisticSteer(
  state: StreamTimelineState,
  opts: { clientCmdId: string; text: string; tsMs: number; mode?: SteerMode },
): StreamTimelineState {
  if (
    state.blocks.some((b) => b.kind === 'steer' && b.causalityCmdId === opts.clientCmdId)
  ) {
    return state;
  }
  const block: SteerAnchorItem = {
    kind: 'steer',
    id: `opt-steer-${opts.clientCmdId}`,
    eventSeq: null,
    turnSeq: state.activeTurnSeq,
    causalityCmdId: opts.clientCmdId,
    mode: opts.mode ?? 'native_live',
    text: opts.text,
    tsMs: opts.tsMs,
    optimistic: true,
    waitingToolCallId: null,
    waitingStartedAtMs: null,
  };
  return {
    ...state,
    blocks: [...state.blocks, block],
    actionSeq: state.actionSeq + 1,
  };
}

export function removeOfflineQueuedPrompt(
  state: StreamTimelineState,
  clientCmdId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: state.blocks.filter(
      (b) => !(b.kind === 'user_prompt' && b.offlineQueued && b.clientCmdId === clientCmdId),
    ),
  };
}

/**
 * Reconciles offline-queued user prompt blocks against the authoritative host offline queue
 * (handles external revoke from `OfflineMailboxOverlay`/`OfflineQueuedBanner`, `OfflineCommandSkipped`,
 * or host reconnect drain without leaving stale offline badges in the stream).
 */
export function markApprovalOfflineQueued(
  state: StreamTimelineState,
  approvalId: string,
  clientCmdId: string | null,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (block.kind !== 'approval_card' || block.approvalId !== approvalId) return block;
    if (block.offlineQueuedCmdId === clientCmdId) return block;
    changed = true;
    return {
      ...block,
      offlineQueuedCmdId: clientCmdId,
    };
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function reconcileOfflineQueuedApprovals(
  state: StreamTimelineState,
  activeQueueCmdIds: ReadonlySet<string>,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (
      block.kind === 'approval_card' &&
      block.offlineQueuedCmdId !== null &&
      !activeQueueCmdIds.has(block.offlineQueuedCmdId)
    ) {
      changed = true;
      return {
        ...block,
        offlineQueuedCmdId: null,
      };
    }
    return block;
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function markPlanOfflineQueued(
  state: StreamTimelineState,
  planId: string,
  clientCmdId: string | null,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (block.kind !== 'plan_card' || block.planId !== planId) return block;
    if (block.offlineQueuedCmdId === clientCmdId) return block;
    changed = true;
    return {
      ...block,
      offlineQueuedCmdId: clientCmdId,
    };
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function reconcileOfflineQueuedPlans(
  state: StreamTimelineState,
  activeQueueCmdIds: ReadonlySet<string>,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (
      block.kind === 'plan_card' &&
      block.offlineQueuedCmdId !== null &&
      !activeQueueCmdIds.has(block.offlineQueuedCmdId)
    ) {
      changed = true;
      return {
        ...block,
        offlineQueuedCmdId: null,
      };
    }
    return block;
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function markAgentsMdOfflineQueued(
  state: StreamTimelineState,
  proposalId: string,
  clientCmdId: string | null,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (block.kind !== 'agents_md_sync' || block.proposalId !== proposalId) return block;
    if (block.offlineQueuedCmdId === clientCmdId) return block;
    changed = true;
    return {
      ...block,
      offlineQueuedCmdId: clientCmdId,
    };
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function reconcileOfflineQueuedAgentsMd(
  state: StreamTimelineState,
  activeQueueCmdIds: ReadonlySet<string>,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (
      block.kind === 'agents_md_sync' &&
      block.offlineQueuedCmdId !== null &&
      !activeQueueCmdIds.has(block.offlineQueuedCmdId)
    ) {
      changed = true;
      return {
        ...block,
        offlineQueuedCmdId: null,
      };
    }
    return block;
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function markDesignAssetOfflineQueued(
  state: StreamTimelineState,
  blake3Hex: string,
  clientCmdId: string | null,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (block.kind !== 'design_asset' || block.blake3Hex !== blake3Hex) return block;
    if (block.offlineQueuedCmdId === clientCmdId) return block;
    changed = true;
    return {
      ...block,
      offlineQueuedCmdId: clientCmdId,
    };
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function reconcileOfflineQueuedDesignAssets(
  state: StreamTimelineState,
  activeQueueCmdIds: ReadonlySet<string>,
): StreamTimelineState {
  let changed = false;
  const nextBlocks = state.blocks.map((block) => {
    if (
      block.kind === 'design_asset' &&
      block.offlineQueuedCmdId !== null &&
      !activeQueueCmdIds.has(block.offlineQueuedCmdId)
    ) {
      changed = true;
      return {
        ...block,
        offlineQueuedCmdId: null,
      };
    }
    return block;
  });
  return changed ? { ...state, blocks: nextBlocks } : state;
}

export function reconcileOfflineQueuedPrompts(
  state: StreamTimelineState,
  activeQueueCmdIds: ReadonlySet<string>,
): StreamTimelineState {
  const hasStale = state.blocks.some(
    (b) =>
      b.kind === 'user_prompt' &&
      b.offlineQueued &&
      b.clientCmdId !== null &&
      !activeQueueCmdIds.has(b.clientCmdId),
  );
  if (!hasStale) return state;
  return {
    ...state,
    blocks: state.blocks.filter(
      (b) =>
        !(
          b.kind === 'user_prompt' &&
          b.offlineQueued &&
          b.clientCmdId !== null &&
          !activeQueueCmdIds.has(b.clientCmdId)
        ),
    ),
  };
}

function mapThinkingToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (block.kind === 'thinking' && block.id === blockId) {
      const currentlyExpanded = block.completed
        ? block.expanded
        : block.userToggled
          ? block.expanded
          : false;
      return {
        ...block,
        expanded: !currentlyExpanded,
        userToggled: true,
      };
    }
    if (block.kind === 'rolled_back_group') {
      const nextChildren = mapThinkingToggle(block.originalBlocks, blockId);
      if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
        return { ...block, originalBlocks: nextChildren };
      }
    }
    return block;
  });
}

export function toggleThinkingBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapThinkingToggle(state.blocks, blockId),
  };
}

function mapToolToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (
      block.id === blockId &&
      (block.kind === 'readonly_tool_group' ||
        block.kind === 'file_edit_row' ||
        block.kind === 'shell_exec_row')
    ) {
      return {
        ...block,
        expanded: !block.expanded,
        userToggled: true,
      };
    }
    if (block.kind === 'rolled_back_group') {
      const nextChildren = mapToolToggle(block.originalBlocks, blockId);
      if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
        return { ...block, originalBlocks: nextChildren };
      }
    }
    return block;
  });
}

export function toggleToolBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapToolToggle(state.blocks, blockId),
  };
}

function mapRolledBackToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (block.kind !== 'rolled_back_group') return block;
    if (block.id === blockId) {
      return {
        ...block,
        expanded: !block.expanded,
        userToggled: true,
      };
    }
    const nextChildren = mapRolledBackToggle(block.originalBlocks, blockId);
    if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
      return { ...block, originalBlocks: nextChildren };
    }
    return block;
  });
}

export function toggleRolledBackBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapRolledBackToggle(state.blocks, blockId),
  };
}

function mapHandoffDividerToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (block.kind === 'handoff_divider' && block.id === blockId) {
      return {
        ...block,
        expanded: !block.expanded,
        userToggled: true,
      };
    }
    if (block.kind === 'rolled_back_group') {
      const nextChildren = mapHandoffDividerToggle(block.originalBlocks, blockId);
      if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
        return { ...block, originalBlocks: nextChildren };
      }
    }
    return block;
  });
}

export function toggleHandoffDividerBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapHandoffDividerToggle(state.blocks, blockId),
  };
}

function mapPlanCardToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (block.kind === 'plan_card' && block.id === blockId) {
      // CS-05: pending plan cards NEVER collapse
      if (block.plan.status === 'pending_approval') {
        return block;
      }
      return {
        ...block,
        expanded: !block.expanded,
        userToggled: true,
      };
    }
    if (block.kind === 'rolled_back_group') {
      const nextChildren = mapPlanCardToggle(block.originalBlocks, blockId);
      if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
        return { ...block, originalBlocks: nextChildren };
      }
    }
    return block;
  });
}

export function togglePlanCardBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapPlanCardToggle(state.blocks, blockId),
  };
}

function mapAgentsMdCardToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (block.kind === 'agents_md_sync' && block.id === blockId) {
      // CS-05: pending AGENTS.md confirmation cards NEVER collapse
      if (block.proposal.status === 'pending_approval') {
        return block;
      }
      return {
        ...block,
        expanded: !block.expanded,
        userToggled: true,
      };
    }
    if (block.kind === 'rolled_back_group') {
      const nextChildren = mapAgentsMdCardToggle(block.originalBlocks, blockId);
      if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
        return { ...block, originalBlocks: nextChildren };
      }
    }
    return block;
  });
}

export function toggleAgentsMdCardBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapAgentsMdCardToggle(state.blocks, blockId),
  };
}

function mapSupervisorNoteToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (block.kind === 'supervisor_note' && block.id === blockId) {
      // CS-05: escalated SupervisorNoted alerts NEVER auto-collapse or collapse on click
      if (block.escalated) {
        return { ...block, expanded: true };
      }
      return {
        ...block,
        expanded: !block.expanded,
        userToggled: true,
      };
    }
    if (block.kind === 'rolled_back_group') {
      const nextChildren = mapSupervisorNoteToggle(block.originalBlocks, blockId);
      if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
        return { ...block, originalBlocks: nextChildren };
      }
    }
    return block;
  });
}

export function toggleSupervisorNoteBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapSupervisorNoteToggle(state.blocks, blockId),
  };
}

function mapDesignAssetCardToggle(blocks: StreamBlock[], blockId: string): StreamBlock[] {
  return blocks.map((block) => {
    if (block.kind === 'design_asset' && block.id === blockId) {
      // CS-05: Pending design cards NEVER collapse
      if (block.state === 'pending') {
        return { ...block, expanded: true };
      }
      return {
        ...block,
        expanded: !block.expanded,
        userToggled: true,
      };
    }
    if (block.kind === 'rolled_back_group') {
      const nextChildren = mapDesignAssetCardToggle(block.originalBlocks, blockId);
      if (nextChildren.some((c, idx) => c !== block.originalBlocks[idx])) {
        return { ...block, originalBlocks: nextChildren };
      }
    }
    return block;
  });
}

export function toggleDesignAssetCardBlock(
  state: StreamTimelineState,
  blockId: string,
): StreamTimelineState {
  return {
    ...state,
    blocks: mapDesignAssetCardToggle(state.blocks, blockId),
  };
}

export function isFailedShellExecBlock(block: StreamBlock | undefined): boolean {
  return (
    block?.kind === 'shell_exec_row' &&
    block.completed &&
    (!block.ok || (block.exitCode !== null && block.exitCode !== 0))
  );
}

/**
 * Clears any pre-failure saved toggle for a `shell_exec_row` that just transitioned
 * into a failed completed state (`exit_code != 0 || !ok`), ensuring forced auto-expand
 * is never suppressed by a collapse toggle made while the command was still running
 * (`S-11` §17 & §二 State 6), while preserving manual toggles made after failure.
 */
export function prunePreFailureShellToggles(
  prev: StreamTimelineState,
  rawNext: StreamTimelineState,
  savedToggles: Map<string, boolean>,
): void {
  if (savedToggles.size === 0) return;
  for (const block of rawNext.blocks) {
    if (!isFailedShellExecBlock(block)) continue;
    const prevBlock = prev.blocks.find((b) => b.id === block.id);
    if (!isFailedShellExecBlock(prevBlock)) {
      savedToggles.delete(block.id);
    }
  }
}

function applySavedTogglesToList(
  blocks: StreamBlock[],
  toggles: ReadonlyMap<string, boolean>,
): { blocks: StreamBlock[]; changed: boolean } {
  let changed = false;
  const nextBlocks = blocks.map((block) => {
    let updated = block;
    if (updated.kind === 'rolled_back_group') {
      const childRes = applySavedTogglesToList(updated.originalBlocks, toggles);
      if (childRes.changed) {
        changed = true;
        updated = { ...updated, originalBlocks: childRes.blocks };
      }
    }
    const saved = toggles.get(updated.id);
    if (saved === undefined) return updated;
    if (
      updated.kind === 'readonly_tool_group' ||
      updated.kind === 'file_edit_row' ||
      updated.kind === 'shell_exec_row' ||
      updated.kind === 'thinking' ||
      updated.kind === 'handoff_divider' ||
      updated.kind === 'rolled_back_group' ||
      (updated.kind === 'plan_card' && updated.plan.status !== 'pending_approval') ||
      (updated.kind === 'agents_md_sync' && updated.proposal.status !== 'pending_approval') ||
      (updated.kind === 'supervisor_note' && !updated.escalated) ||
      (updated.kind === 'design_asset' && updated.state !== 'pending')
    ) {
      if (updated.expanded === saved && updated.userToggled) return updated;
      changed = true;
      return {
        ...updated,
        expanded: saved,
        userToggled: true,
      };
    }
    return updated;
  });
  return { blocks: nextBlocks, changed };
}

export function applySavedBlockToggles(
  state: StreamTimelineState,
  toggles: ReadonlyMap<string, boolean>,
): StreamTimelineState {
  if (toggles.size === 0) return state;
  const res = applySavedTogglesToList(state.blocks, toggles);
  return res.changed ? { ...state, blocks: res.blocks } : state;
}
