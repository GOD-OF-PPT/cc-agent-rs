import type { PlanDecisionStatus, RoleSlot } from '../../bridge/generated';
import type { BadgeTone } from '../../design-system';

export const PLAN_FEEDBACK_MIN_CHARS = 2;
export const PLAN_FEEDBACK_MAX_CHARS = 4_000;
const PLAN_DRAFT_STORAGE_PREFIX = 'cc-agent-plan-draft:';

export interface PlanFeedbackValidation {
  valid: boolean;
  trimmedLength: number;
  message: string | null;
}

export function formatRoleSlotLabel(role: RoleSlot): string {
  if (typeof role === 'string') {
    switch (role) {
      case 'orchestrator':
        return '编排者';
      case 'designer':
        return '设计师';
      case 'implementer':
        return '开发者';
      case 'reviewer':
        return '审查者';
      case 'supervisor':
        return '监督者';
    }
  }
  const customName = role.custom.trim();
  return customName.length > 0 ? customName : '自定义角色';
}

/**
 * Maps abstract `RoleSlot` values strictly to non-Harness semantic `BadgeTone` tokens
 * (`docs/ui-design-spec.md` §1.1/§2.2 & `CS-08`: `--harness-*` colors are exclusive to the 4 Harnesses).
 */
export function getRoleBadgeTone(role: RoleSlot): BadgeTone {
  if (typeof role === 'string') {
    switch (role) {
      case 'orchestrator':
        return 'accent';
      case 'designer':
        return 'neutral';
      case 'implementer':
        return 'success';
      case 'reviewer':
        return 'warning';
      case 'supervisor':
        return 'neutral';
    }
  }
  return 'neutral';
}

export function formatPlanDecisionHeading(
  status: PlanDecisionStatus,
  decidedBy: string | null,
  stepCount: number,
): string {
  if (status === 'pending_approval') {
    return `待确认执行计划 · 共 ${stepCount} 个步骤（点击批准或附意见退回）`;
  }
  if (status === 'approved') {
    return decidedBy
      ? `已由 ${decidedBy} 批准计划并继续执行`
      : '已批准计划并继续执行';
  }
  return decidedBy
    ? `已由 ${decidedBy} 附修改意见退回编排者重排`
    : '已附修改意见退回编排者重排';
}

export function validatePlanFeedback(text: string): PlanFeedbackValidation {
  const trimmed = text.trim();
  if (trimmed.length < PLAN_FEEDBACK_MIN_CHARS) {
    return {
      valid: false,
      trimmedLength: trimmed.length,
      message: '请填写至少一句具体修改意见后再退回重排',
    };
  }
  if (trimmed.length > PLAN_FEEDBACK_MAX_CHARS) {
    return {
      valid: false,
      trimmedLength: trimmed.length,
      message: '修改意见超出 4,000 字符上限，请精简后再提交',
    };
  }
  return {
    valid: true,
    trimmedLength: trimmed.length,
    message: null,
  };
}

export function buildPlanDraftKey(hostId: string, taskId: string, planId: string): string {
  return `${PLAN_DRAFT_STORAGE_PREFIX}${hostId}:${taskId}:${planId}`;
}

export function readSavedPlanDraft(hostId: string, taskId: string, planId: string): string {
  try {
    return localStorage.getItem(buildPlanDraftKey(hostId, taskId, planId)) ?? '';
  } catch {
    return '';
  }
}

export function writeSavedPlanDraft(
  hostId: string,
  taskId: string,
  planId: string,
  value: string,
): void {
  try {
    const key = buildPlanDraftKey(hostId, taskId, planId);
    if (value.trim().length === 0) {
      localStorage.removeItem(key);
    } else {
      localStorage.setItem(key, value);
    }
  } catch {
    // Ignore restricted storage / quota mode
  }
}

export function clearSavedPlanDraft(hostId: string, taskId: string, planId: string): void {
  try {
    localStorage.removeItem(buildPlanDraftKey(hostId, taskId, planId));
  } catch {
    // Ignore restricted storage mode
  }
}
