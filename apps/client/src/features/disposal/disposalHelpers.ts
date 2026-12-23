import type { DisposalPolicy } from '../../bridge/generated';

export interface DisposalPolicyOptionMeta {
  policy: DisposalPolicy;
  label: string;
  shortCode: string;
  description: (baseBranch: string, deployCommand: string | null) => string;
}

export const DISPOSAL_POLICY_OPTIONS: readonly DisposalPolicyOptionMeta[] = [
  {
    policy: 'create_pr',
    label: '创建 Pull Request',
    shortCode: 'create_pr',
    description: () =>
      '推送任务分支至远端并创建 PR；本机未登录 gh 时自动生成预填 Compare PR 链接，绝不卡死。',
  },
  {
    policy: 'merge',
    label: '合并回基线分支',
    shortCode: 'merge',
    description: (baseBranch) =>
      `将任务分支本地合并回 ${baseBranch}；若遇代码冲突或主仓脏改动自动安全中止合并。`,
  },
  {
    policy: 'merge_and_push',
    label: '合并并推送',
    shortCode: 'merge_and_push',
    description: (baseBranch) =>
      `本地合并回 ${baseBranch} 并推送至远端 origin/${baseBranch}。`,
  },
  {
    policy: 'merge_push_deploy',
    label: '合并、推送并部署',
    shortCode: 'merge_push_deploy',
    description: (baseBranch, deployCommand) =>
      deployCommand
        ? `合并并推送 ${baseBranch} 后执行项目部署命令：${deployCommand}`
        : `合并并推送 ${baseBranch} 后执行项目部署命令（需先在项目设置配置 deploy_command）。`,
  },
  {
    policy: 'keep_worktree',
    label: '仅保留 Worktree',
    shortCode: 'keep_worktree',
    description: () => '将任务标记为已完成，保留独立隔离 Worktree 目录供继续手工验证。',
  },
];

export function getDisposalPolicyLabel(policy: DisposalPolicy): string {
  const found = DISPOSAL_POLICY_OPTIONS.find((item) => item.policy === policy);
  return found ? found.label : policy;
}

export function getDisposalLoadingCopy(policy: DisposalPolicy, baseBranch: string): string {
  switch (policy) {
    case 'create_pr':
      return '正在推送分支并创建 Pull Request…';
    case 'merge':
      return `正在合并至 ${baseBranch}…`;
    case 'merge_and_push':
      return `正在合并至 ${baseBranch} 并推送远端…`;
    case 'merge_push_deploy':
      return `正在合并至 ${baseBranch} 并运行部署命令…`;
    case 'keep_worktree':
      return '正在完成任务收尾…';
  }
}

export function buildMergeConflictResolutionPrompt(
  baseBranch: string,
  conflictFiles: readonly string[],
): string {
  const lines = [
    `尝试合并至基线分支 \`${baseBranch}\` 时发生代码冲突（已安全中止合并）。`,
    `请在当前任务 Worktree 中执行 \`git rebase ${baseBranch}\`，逐一消解以下冲突文件并保持业务逻辑完整：`,
  ];
  if (conflictFiles.length === 0) {
    lines.push('- 请先运行 `git status` 检查冲突文件列表');
  } else {
    for (const file of conflictFiles) {
      lines.push(`- \`${file}\``);
    }
  }
  lines.push(
    '',
    '完成 rebase 后请运行本项目完整测试与静态检查，确认全部通过且 `git status` 干净后汇报结果。',
  );
  return lines.join('\n');
}
