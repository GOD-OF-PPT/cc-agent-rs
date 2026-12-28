import type { ApprovalResolution, RiskLevel } from '../../bridge/generated';

export interface ApprovalJsonValidation {
  valid: boolean;
  errorLine: number | null;
  message: string | null;
}

export interface ApprovalPreviewSummary {
  heading: string;
  primaryLabel: string;
  primaryValue: string;
  prettyJson: string;
}

const SHELL_TOOL_NAMES = new Set([
  'bash',
  'shell',
  'sh',
  'powershell',
  'pwsh',
  'cmd',
  'execute_command',
  'run_command',
  'terminal',
]);

const FILE_EDIT_TOOL_NAMES = new Set([
  'edit',
  'write',
  'multiedit',
  'notebookedit',
  'str_replace',
  'create_file',
]);

export function isShellApprovalTool(toolName: string): boolean {
  return SHELL_TOOL_NAMES.has(toolName.trim().toLowerCase());
}

export function isFileEditApprovalTool(toolName: string): boolean {
  return FILE_EDIT_TOOL_NAMES.has(toolName.trim().toLowerCase());
}

export function formatApprovalToolHeading(toolName: string): string {
  if (isShellApprovalTool(toolName)) {
    return '待审批 · 执行 Shell 命令';
  }
  if (isFileEditApprovalTool(toolName)) {
    return '待审批 · 修改工作区文件';
  }
  return `待审批 · 调用工具 ${toolName || 'Tool'}`;
}

export function getRiskBadgeMeta(risk: RiskLevel): {
  label: string;
  tone: 'warning' | 'danger' | 'neutral';
  borderKind: 'warning' | 'danger';
} {
  switch (risk) {
    case 'critical':
      return { label: '极高风险', tone: 'danger', borderKind: 'danger' };
    case 'high':
      return { label: '高风险', tone: 'danger', borderKind: 'danger' };
    case 'medium':
      return { label: '中风险', tone: 'warning', borderKind: 'warning' };
    case 'low':
      return { label: '低风险', tone: 'neutral', borderKind: 'warning' };
  }
}

export function prettyFormatInputJson(rawJson: string): string {
  try {
    const parsed = JSON.parse(rawJson);
    return JSON.stringify(parsed, null, 2);
  } catch {
    return rawJson;
  }
}

export function buildApprovalPreview(toolName: string, inputJson: string): ApprovalPreviewSummary {
  const heading = formatApprovalToolHeading(toolName);
  const prettyJson = prettyFormatInputJson(inputJson);
  try {
    const parsed = JSON.parse(inputJson) as Record<string, unknown>;
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      if (isShellApprovalTool(toolName)) {
        const cmd =
          typeof parsed.command === 'string'
            ? parsed.command
            : typeof parsed.cmd === 'string'
              ? parsed.cmd
              : '';
        if (cmd.trim()) {
          return {
            heading,
            primaryLabel: '命令',
            primaryValue: cmd.trim(),
            prettyJson,
          };
        }
      }
      if (isFileEditApprovalTool(toolName)) {
        const path =
          typeof parsed.file_path === 'string'
            ? parsed.file_path
            : typeof parsed.path === 'string'
              ? parsed.path
              : typeof parsed.notebook_path === 'string'
                ? parsed.notebook_path
                : '';
        if (path.trim()) {
          return {
            heading,
            primaryLabel: '目标路径',
            primaryValue: path.trim(),
            prettyJson,
          };
        }
      }
    }
  } catch {
    // Fallback to raw JSON preview
  }
  return {
    heading,
    primaryLabel: '参数',
    primaryValue: inputJson.trim(),
    prettyJson,
  };
}

function estimateJsonErrorLine(rawText: string, errMessage: string): number {
  const lineColMatch = /line\s+(\d+)/i.exec(errMessage);
  if (lineColMatch?.[1]) {
    const parsed = Number(lineColMatch[1]);
    if (Number.isFinite(parsed) && parsed >= 1) return parsed;
  }
  const posMatch = /position\s+(\d+)/i.exec(errMessage);
  if (posMatch?.[1]) {
    const pos = Number(posMatch[1]);
    if (Number.isFinite(pos) && pos >= 0) {
      const clamped = Math.min(rawText.length, pos);
      let line = 1;
      for (let i = 0; i < clamped; i += 1) {
        if (rawText.charCodeAt(i) === 10) line += 1;
      }
      return line;
    }
  }
  // Heuristic scan for first line with an unclosed quote
  const lines = rawText.split('\n');
  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx] ?? '';
    let inStr = false;
    let escaped = false;
    for (let j = 0; j < line.length; j += 1) {
      const ch = line[j];
      if (escaped) {
        escaped = false;
        continue;
      }
      if (ch === '\\') {
        escaped = true;
        continue;
      }
      if (ch === '"') {
        inStr = !inStr;
      }
    }
    if (inStr) return idx + 1;
  }
  return Math.max(1, lines.length);
}

function describeJsonSyntaxReason(rawText: string, errMessage: string): string {
  const lower = errMessage.toLowerCase();
  if (lower.includes('unterminated string') || lower.includes('end of json') || /"[^"]*$/.test(rawText)) {
    return '缺少闭合引号或括号';
  }
  if (lower.includes('expected property name') || lower.includes('trailing comma')) {
    return '存在多余逗号或缺少属性名';
  }
  return 'JSON 格式不符合规范';
}

/**
 * Deterministic `200 ms` inline validator for `updatedInput` JSON edits (`S-13` §二 State 7 & §三).
 */
export function validateApprovalInputJson(
  toolName: string,
  rawText: string,
): ApprovalJsonValidation {
  const trimmed = rawText.trim();
  if (!trimmed) {
    return {
      valid: false,
      errorLine: 1,
      message: '第 1 行语法错误：参数 JSON 不能为空',
    };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch (err) {
    const errMsg = err instanceof Error ? err.message : String(err);
    const line = estimateJsonErrorLine(rawText, errMsg);
    const detail = describeJsonSyntaxReason(rawText, errMsg);
    return {
      valid: false,
      errorLine: line,
      message: `第 ${line} 行语法错误：${detail}`,
    };
  }

  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return {
      valid: false,
      errorLine: 1,
      message: '第 1 行语法错误：参数根节点必须为 JSON 对象 { … }',
    };
  }

  const record = parsed as Record<string, unknown>;
  if (isShellApprovalTool(toolName)) {
    const cmd = record.command ?? record.cmd;
    if (typeof cmd !== 'string' || cmd.trim().length === 0) {
      return {
        valid: false,
        errorLine: 1,
        message: '第 1 行校验失败：Shell 命令参数必须包含非空字符串字段 "command"',
      };
    }
  } else if (isFileEditApprovalTool(toolName)) {
    const path = record.file_path ?? record.path ?? record.notebook_path;
    if (typeof path !== 'string' || path.trim().length === 0) {
      return {
        valid: false,
        errorLine: 1,
        message: '第 1 行校验失败：文件修改参数必须包含非空字符串路径字段 "file_path"',
      };
    }
  }

  return { valid: true, errorLine: null, message: null };
}

export function formatResolvedSummary(
  decision: ApprovalResolution | null,
  decidedBy: string | null,
): string {
  const actor = decidedBy?.trim();
  if (decision === 'reject') {
    return actor ? `已由 ${actor} 拒绝` : '已拒绝';
  }
  if (decision === 'allow_session') {
    return actor ? `已由 ${actor} 批准并加入本会话信任` : '已批准并加入本会话信任';
  }
  return actor ? `已由 ${actor} 批准并执行` : '已批准并执行';
}
