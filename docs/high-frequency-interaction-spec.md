# CC-AGENT-RS 高频核心功能边界与分步交互规范（v1.0）

- **状态**：实施基准（SSoT）
- **适用范围**：Desktop 原生端（Windows 10/11 WebView2、macOS WebKit）与 Mobile iOS PWA
- **关联基线**：[ui-design-spec.md](ui-design-spec.md)｜[scenarios-and-boundaries.md](scenarios-and-boundaries.md)｜[CODING_STANDARDS.md](../CODING_STANDARDS.md)｜[roadmap-rs.md](roadmap-rs.md)

---

## 一、 功能分层边界：高频核心 vs 低频渐进披露

为彻底消除多阶段功能叠加导致的“入口平铺、主次不分、操作链路冗长”问题，将全量能力严格划分为 **6 项日常高频核心链路（`HF-01`–`HF-06`）** 与 **6 项低频渐进披露能力（`LF-01`–`LF-06`）**：

| 编号 | 类别 | 功能域 | 明确边界（In-Scope） | 非目标 / 越界禁止（Out-of-Scope） |
|---|---|---|---|---|
| **`HF-01`** | 高频核心 | 宿主机连接、切换与顶栏信息层级 | 宿主机在线/路由状态一目了然；激活态与非激活态点击意图显式可辨；顶栏按「视图切换 \| 待办审批 \| 演进与系统工具」3 组清晰分隔并标明 `收件箱` 与 `快捷审批` 职责边界 | 不隐藏/删除既有稳定 `data-testid`；不在顶栏塞入次级文本墙或两行折行 |
| **`HF-02`** | 高频核心 | 项目接入与本地目录选择 | 本机 Tier-0 宿主机打开弹窗首帧即可点击 `[选择本地目录]`（支持 Windows `FolderBrowserDialog` 与 macOS 原生选目录）；自动读取 `.git/HEAD`（含 gitfile）真实默认分支 | 不静默修改用户仓库 `.git` 配置；非本机远程宿主机不展示误导性的本机目录选择按钮 |
| **`HF-03`** | 高频核心 | 任务发起：零弹窗直发与高级新建 | 选中空项目时，中栏直接提供 **零弹窗直发输入区（`ProjectQuickStartComposer`）**，行内选定 `[隔离 Worktree/主目录]`、`[执行器·模型·强度]`、`[权限]` 后按 `Enter` 自动推导标题、创建任务并立即发送首轮指令；高级弹窗支持选填首条指令与免填标题自动推导 | 不移除 `project-tasks-empty-state` 与 `[+ 新建任务]` 高级入口；不绕过主目录并发写互斥护栏 |
| **`HF-04`** | 高频核心 | 编码对话流、引导/中断、`@` 文件引用与原位切换 | 输入框自动随多行内容平滑增高（`52px–220px`，零原生 `resize` 拖角）；左下角执行器胶囊可**直接点击热切执行器/模型**并同排显式展示工作区隔离与权限模式；桌面端 `@` 文件模糊检索与 `.agents/task/` 产物读取打通真实本机文件系统 | 运行中绝不隐藏 `[中断]`；绝不绕过双重中文 IME 守卫（`isComposing \|\| keyCode === 229`）；不突破 `worktree_root` 路径防越权护栏 |
| **`HF-05`** | 高频核心 | 审批裁决闭环（一键裁决 + 附言拒绝） | 保留一键 `[修改参数]`、`[拒绝]`、`[本会话信任]`、`[允许本次]` 顺序与键盘快捷键；新增 `[附言拒绝]` 内联输入指导意见，经脱敏后直接喂给运行中/休眠中的 CLI Harness 并沉淀学习信号，不污染已决卡片的 JSON 参数预览 | 绝不对 `27` 类高危命令/敏感路径放开 `[本会话信任]`；拒绝附言绝不触发 JSON 参数 Schema 误报 |
| **`HF-06`** | 高频核心 | 代码 Diff 审阅、内置 PTY 终端与任务生命周期收尾 | 本机桌面端打开任意已有任务即可通过 `WorkspaceInspector` 实时读取真实 Git 变更文件列表与 `imara-diff` + `syntect` 高亮 Diff，首帧通过 `local-query doctor` 读取真实 CLI 登录态；任务头 `[交付收尾]` 仅在有代码变更或已完成轮次时高亮为主行动按钮，空任务降级为次级按钮；`[取消任务]` 常态安静降噪，首次点击二次确认才高亮警示 | `cc-desktop` 绝不直接依赖 `cc-engine`（严守 `roadmap-rs.md §1.2` 无环依赖图，本机只读查询统一走 `cc-daemon local-query`）；不强制阻塞用户在空任务上查看交付策略 |
| `LF-01`–`LF-06` | 低频渐进披露 | 自进化记忆、项目自优化、定时 Cron、Worktree GC、设备授权管理、v1 迁移与切流报告 | 保留明确入口（顶栏工具组 / 侧栏底部 / 设置中心 / 移动端「设置与额度」Tab），不抢占主编码画布与主 CTA 权重 | 不在首次进入空白项目时强制弹出低频控制台 |

---

## 二、 高频核心功能逐步交互状态机与 7 态矩阵

### `HF-01` 宿主机连接、切换与顶栏信息层级

- **触发前置条件**：至少存在 1 台已连接或本机自动挂载的宿主机（`activeHost !== null`）。
- **分步交互序列**：
  1. **多宿主机胶囊（`MultiHostSwitcher`）**：
     - *User Action（点击非激活宿主机）*：`title` 明确提示 `"点击切换至宿主机 <alias>"` -> 立即切换 `selectedHostId`，刷新项目/任务/快照与连接状态；
     - *User Action（点击当前激活宿主机）*：激活胶囊右侧展示轻量诊断指示符 `▾` 且 `title` 提示 `"当前宿主机 · 点击查看连接与路由诊断"` -> 打开 `ConnectionDiagnosticsOverlay` 查看四级路由、RTT、LAN 探针与离线队列。
  2. **桌面顶栏右侧 3 组视觉分隔**：
     - **组 1（主视图切换）**：`[会话 | 看板]`（Segmented Tablist）；
     - **分割线 `.cc-topbar-divider`**；
     - **组 2（高频待办与快捷审批）**：
       - `[收件箱 (N)]`（`title="跨宿主机待办收件箱 · 集中处理审批、计划、升级告警与优化提案"`）-> 打开多机聚合 `UnifiedInboxOverlay`；
       - `[审批 (N)]`（`title="快捷审批浮窗 (⌘⇧A) · 不离开当前会话流一键裁决待审批项"`）-> 打开轻量浮窗 `QuickApprovalOverlay`；
     - **分割线 `.cc-topbar-divider`**；
     - **组 3（演进与系统工具）**：`[记忆]`、`[自优化]`、`分割线`、`[⚙ 环境体检与设置]`、`[已授权设备]`、`[+ 配对新设备]`、`[主题切换]`、`[◫ 右栏检查器 ⌘\]`。
- **7 态覆盖**：
  - `Empty`：0 宿主机时显示 `home-empty-state`（本机 `cc-daemon` 存活时一键直连）；
  - `Loading`：切换宿主机期间保留上次列表并在 `>150ms` 展示温和状态；
  - `Ready`：绿色在线点 + 路由标签 + 毫秒级 RTT（`tabular-nums`）；
  - `Streaming`：切换主机不丢弃原主机内存流缓存；
  - `Offline-Queued`：离线显示琥珀色离线标记与待同步队列计数；
  - `Error-Recoverable`：断连/吊销显示可一键恢复 `ErrorBanner`；
  - `Guarded`：协议主版本不兼容时显示红色 `版本不兼容` 标记并锁定写命令。

---

### `HF-02` 项目接入与本地目录选择

- **触发前置条件**：用户点击左侧栏 `[+ 添加项目]`（`sidebar-add-project-btn`）或空项目页 `[添加首个项目]`。
- **分步交互序列**：
  1. **Step 1（打开弹窗）**：当宿主机为本机 Tier-0（`snapshot?.routeTier === 'tier0_ipc' || (!snapshot && host?.routeTier === 'tier0_ipc')`）且非移动端时，路径输入行旁稳定显示 `[选择本地目录]`；
  2. **Step 2（选择目录或粘贴路径）**：
     - Windows 调用隐藏控制台的 `FolderBrowserDialog`（`CREATE_NO_WINDOW`）；
     - macOS 调用原生 `osascript` `choose folder` 对话框；
     - 选中路径后立即写入输入框并触发 `200ms` 防抖 `preflightProjectPath`；
  3. **Step 3（实时预检真实分支）**：桌面后端直接读取目标目录 `.git/HEAD`（同时解析标准目录与 gitfile `gitdir:` 指向），提取真实分支名（如 `master`/`main`/`develop`），返回目录存在性、是否 Git 仓库、默认分支及是否已重复注册；
  4. **Step 4（注册落地）**：点击 `[确认注册]`（若非 Git 目录则提供 `[初始化 Git 并注册]`）-> `0–150ms` 静默锁 -> `150ms–5s` 行内提示 -> `>5s` 离线排队/取消恢复 -> 成功后自动选中新项目进入 `HF-03`。
- **7 态覆盖**：`Empty`（路径为空禁用提示）、`Loading`（`>150ms` 预检/提交态）、`Ready`（显示真实检测分支胶囊）、`Offline-Queued`（离线入队清草稿提示）、`Error-Recoverable`（重复注册一键跳转已有项目 / 路径不存在原位聚焦）、`Guarded`（远程宿主机隐藏本地目录选择，避免误选本机路径）。

---

### `HF-03` 任务发起：零弹窗直发（Quick-Start）与高级新建协同

- **触发前置条件**：已选中宿主机与项目（`activeProject !== null`）。
- **分步交互序列**：
  - **路径 A — 零弹窗直发（`activeProject && !activeTask`）**：
    1. 中栏上方保留精简项目引导区（`data-testid="project-tasks-empty-state"`，展示 `"${project.name} 暂无任务"` 与 `[高级新建任务…]`），中栏底部直接停靠 **`ProjectQuickStartComposer`（`data-testid="project-quick-start-composer"`）**；
    2. 输入框上方/左下角直接提供 3 个高频行内配置胶囊：
       - **工作模式**：`[隔离 Worktree ▾]` / `[主目录]`（切至主目录时实时检测同项目是否有活跃主目录写任务，冲突则给出禁用说明并引导回 Worktree）；
       - **执行器与模型**：`[● Claude · claude-sonnet-4-6 · 高 ▾]`（点击弹出锚定浮层/Sheet 切换 `Claude / AGY / Codex / Factory Droid`、模型与推理强度，并按医生报告高亮未登录态）；
       - **权限模式**：`[权限: 受控审批 ▾]`（`受控审批` / `全自动执行` / `只读审查`）；
       - **高级配置入口**：`[高级配置…]`（打开完整 `CreateTaskOverlay` 配置自定义基线分支或 5 角色团队模板）；
    3. 用户输入首条需求文本（按 `quickstart:${hostId}:${projectId}` 持久化草稿）-> 按 `Enter`（受 `isComposing || keyCode === 229` 双重守卫保护）或点击 `[创建并发送]`；
    4. 前端通过 `deriveTaskTitleFromPrompt(prompt)` 自动推导 `<= 48` 字符标题 -> 进入三段式提交（`0–150ms` 静默锁 -> `150ms–5s` `"正在创建隔离 Worktree 并发送首条指令…"` -> `>5s` 离线排队/取消无损恢复草稿）；
    5. 宿主机返回 `TaskCreated`（或刷新任务列表命中新任务）-> 自动切入该任务会话流 -> 通过 `autoSubmitTurnInjection` 立即投递首轮 `send_turn`，清空对应 `quickstart` 草稿。
  - **路径 B — 高级新建弹窗（`CreateTaskOverlay`，侧栏 `[+ 新建任务]` / `⌘N` / `[高级配置…]`）**：
    1. 新增可选多行输入 **`首条指令（选填，创建后立即发送）`**（`data-testid="create-task-initial-prompt-input"`）；
    2. 当 `title` 留空但 `initialPrompt` 非空时，自动展示推导标题预览并允许提交（按钮文案切换为 `创建并立即发送`）；
    3. 创建落地后同样自动跳入该任务并触发 `autoSubmitTurnInjection` 发出首轮对话；若 `title` 与 `initialPrompt` 均为空则保持 `请输入任务标题` 阻断提示。
- **7 态覆盖**：`Empty`（空输入禁用且提示原因）、`Loading`（`0–150ms` 静默 + `150ms–5s` 阶段文案）、`Ready`（默认继承宿主机/项目有效配置）、`Streaming`（创建完成无缝衔接首轮流式输出）、`Offline-Queued`（宿主机离线时入队建任务，并保留用户首条指令草稿不丢失）、`Error-Recoverable`（`WORKSPACE_MAIN_DIR_BUSY` 一键切 Worktree 重试；`GIT_WORKTREE_CREATE_FAILED` 一键打开高级配置调基线分支；草稿 100% 保留）、`Guarded`（所选 Harness 未登录时展示一键打开环境体检提示）。

---

### `HF-04` 编码对话流、运行中引导/中断、`@` 文件引用与原位模型切换

- **触发前置条件**：当前处于某任务的 `EngineeringStreamView`。
- **分步交互序列**：
  1. **原位查看与切换执行器/模型**：输入框左下角不再是死标签，而是可点击胶囊按钮 `[● Harness · Model · Effort ▾]`（`data-testid="composer-executor-switch-btn"`）+ `[Worktree / 主目录]` + `[受控审批 / 全自动 / 只读]`；点击执行器胶囊直接打开 `ExecutorHandoffOverlay` 进行无损热切；
  2. **多行输入与 `@` / `/` 辅助**：
     - `<textarea>` 随文本行数在 `52px–220px` 间自动伸缩，移除原生 `resize` 拖角；
     - 输入 `@` 在桌面端通过 `cc_search_workspace_files` -> `cc-daemon local-query workspace-files` 实时返回 `.gitignore` 过滤后的工作区文件与目录列表；
     - 输入 `/` 调出内置斜杠命令（`/doctor`、`/new`、`/undo`、`/handoff`、`/goal`、`/feedback`）；
  3. **发送 vs 运行中引导与中断**：
     - 空闲态：底部快捷键提示 `"Enter 发送 · Shift+Enter 换行 · @ 引用文件 · / 命令"`，主按钮为 `[发送]`；
     - 运行态：提示切换为 `"运行中 · Enter 插入引导"`，主按钮为 `[插入引导]`，左侧固定展示 `[中断]` 按钮（`5s` 超时兜底错误恢复）。
- **7 态覆盖**：完整沿用既有 `EngineeringStreamView` 7 态流式状态机，且已取消/已完结任务上原位切换按钮自动降级为只读展示胶囊。

---

### `HF-05` 审批裁决闭环（一键批准/拒绝 + 附言拒绝）

- **触发前置条件**：任务流中出现 `status === 'pending'` 的 `ApprovalCard`。
- **分步交互序列**：
  1. **快速路径（零破坏既有操作）**：
     - `[修改参数]`（展开内联 JSON 编辑器，200ms 实时校验）；
     - `[拒绝]`（1 键立即拒绝，零额外点击）；
     - `[本会话信任 "<prefix>"]`（`Alt+Enter`，仅对非高危命令显示）；
     - `[允许本次]`（`⌘/Ctrl+Enter`）。
  2. **附言拒绝路径（精准修正 Agent 行为）**：
     - 点击 **`[附言拒绝]`**（`data-testid="approval-reject-note-toggle-${approvalId}"`）展开内联附言面板（`data-testid="approval-reject-note-panel-${approvalId}"`）；
     - 在受控 `TextField`（`data-testid="approval-reject-note-input-${approvalId}"`）输入修正意见（如 `"不要删 dist，请改用 cargo check"`），草稿按 `reject-note:${hostId}:${taskId}:${approvalId}` 独立持久化；
     - 按 `Esc`（拦截冒泡，绝不误关外层弹窗）收起面板，或按 `⌘/Ctrl+Enter`（经中文 IME 守卫）/ 点击 `[确认拒绝并附言]`（`data-testid="approval-reject-with-note-submit-${approvalId}"`）提交；
     - 前端发送 `ResolveApproval { approval_id, decision: 'reject', updated_input_json: trimmedNote, trust_prefix: null }`；
     - 引擎 `ApprovalManager::resolve_approval` 识别 `Reject` 分支：跳过 JSON 参数校验 -> 截断 `<= 1000` 字并经 `SecretRedactor` 脱敏 -> 写入 `ApprovalWaitOutcome::Rejected { reason: "用户已拒绝执行该操作，附言指导：<note>" }`（以及休眠唤醒提示词）-> 触发 `ApprovalDeniedWithNote` 被动学习捕获 -> 数据库 `approvals.updated_input_json` 保持 `NULL`，确保已决卡片仍准确预览原命令，并在下方温和显示已提交的拒绝附言。
- **7 态覆盖**：`Empty`（附言为空禁用 `[确认拒绝并附言]` 并给出原因提示）、`Loading`（`0–150ms / 150ms–5s / >5s` 三段式与离线逃生舱）、`Ready`（附言收起/展开平滑切换）、`Offline-Queued`（宿主机离线自动入离线信箱并支持一键撤回）、`Error-Recoverable`（提交失败 100% 保留附言草稿）、`Guarded`（已决态隐藏操作栏并展示温和已附言摘要）。

---

### `HF-06` 代码 Diff 审阅、内置 PTY 终端与任务生命周期收尾层级

- **触发前置条件**：进入某任务工作区（含已有任务与 v1 导入任务）。
- **分步交互序列**：
  1. **首帧真实数据直通（本机桌面端）**：
     - 启动/连接本机 `cc-daemon` 时，`get_host_doctor` 自动回退 `cc-daemon local-query doctor` 获取真实 CLI 登录态与模型列表；
     - 打开任务时，`list_changed_files` 与 `get_diff_viewport` 若内存事件投影尚未收到新推送，自动回退 `cc-daemon local-query changed-files` 与 `diff-viewport`（基于 `WorkspaceInspector` + `imara-diff` + `syntect`），立即呈现真实 `A/M/D` 文件变更数与 `+/-` 高亮代码行；
  2. **任务头部生命周期权重收敛（`TaskWorkspaceHeader`）**：
     - 定义 `isReadyForDelivery = !isTerminalTask && !isTurnRunning && (diffChangedFileCount > 0 || task.lastTurnSeq > 0)`；
     - **阶段 1（新建空任务：`lastTurnSeq === 0 && diffChangedFileCount === 0`）**：`[交付收尾]` 显示为 `variant="secondary"`（温和次级按钮，可点查看策略但不抢视觉焦点）；`[取消任务]` 显示为安静幽灵危险按钮（`.cc-task-cancel-quiet-btn`）；
     - **阶段 2（执行中）**：`[交付收尾]` 自动禁用并给出原因 `"任务正在执行中，请先中断后再回滚或交付"`；
     - **阶段 3（有变更或已完成轮次，就绪待收尾）**：`[交付收尾]` 升级为 `variant="primary"` 主行动按钮，并在 `diffChangedFileCount > 0` 时附带变更文件数 `<Badge>`，清晰引导进入 5 策略交付弹窗（`TaskDisposalOverlay`）；
     - **阶段 4（取消任务二次确认）**：首次点击 `[取消任务]` 触发 `armToConfirm` 变更为红色警示态 `"再次点击确认取消任务"`（`3s` 自动复原）。

---

## 三、 桌面本机桥接与架构依赖边界

严格遵循 [`docs/roadmap-rs.md`](roadmap-rs.md) §1.2 无环依赖图：**`apps/client/src-tauri`（`cc-desktop`）不直接依赖 `cc-engine`**。本机只读查询统一复用 `bins/cc-daemon` 的 `local-query` 子命令（Windows 下强制附带 `CREATE_NO_WINDOW = 0x0800_0000` 避免闪烁黑窗）：

| 子命令 | 引擎权威实现 | 桌面端消费场景 |
|---|---|---|
| `cc-daemon local-query doctor --data-dir <dir> --host-id <id>` | `cc_engine::local_query_host_doctor`（`SystemHostDoctorProber`） | 首帧真实 CLI 安装/登录态与可用模型发现 |
| `cc-daemon local-query changed-files --worktree <path>` | `cc_engine::local_query_changed_files`（`WorkspaceInspector`） | 已有任务/重启恢复后的真实 Git 变更列表 |
| `cc-daemon local-query diff-viewport --worktree <path> --rel-path <rel> --start-line <n> --count <c>` | `cc_engine::local_query_diff_viewport`（`imara-diff` + `syntect`） | 真实 `+`/`-` 统一 Diff 与语法高亮（含已删除文件） |
| `cc-daemon local-query workspace-files --worktree <path> --query <q> --limit <n>` | `cc_engine::local_query_workspace_files`（`WorkspaceFileIndex`） | 输入框 `@file`/`@dir` `< 20ms` 模糊自动补全 |

---

## 四、 Windows WebView2 滚动条与原生控件样式规范

1. **语义 Token（`apps/client/src/design-system/tokens.css`）**：
   - Dark：`--scrollbar-thumb: rgba(255, 255, 255, 0.16)`、`--scrollbar-thumb-hover: rgba(255, 255, 255, 0.28)`、`--scrollbar-thumb-active: rgba(255, 255, 255, 0.38)`、`--scrollbar-track: transparent`；
   - Light：`--scrollbar-thumb: rgba(15, 23, 42, 0.16)`、`--scrollbar-thumb-hover: rgba(15, 23, 42, 0.28)`、`--scrollbar-thumb-active: rgba(15, 23, 42, 0.38)`、`--scrollbar-track: transparent`。
2. **Chromium 121+ / Windows WebView2 全局规则（`apps/client/src/design-system/base.css`）**：
   - **禁止**在 `*` / `html` / `body` 声明标准 `scrollbar-width` 或 `scrollbar-color`（Chromium 121+ 会因此停用 `::-webkit-scrollbar` 胶囊圆角与隐藏箭头按钮）；
   - 全局使用 `6px` 宽/高 `::-webkit-scrollbar`，强制 `::-webkit-scrollbar-button { display: none; width: 0; height: 0; }`，强制 `::-webkit-scrollbar-track`、`::-webkit-scrollbar-corner`、`::-webkit-resizer` 全透明，拇指圆角 `var(--radius-pill)`，悬停高亮仅在 `@media (hover: hover)` 下生效；
   - 保留横向胶囊条显式 `scrollbar-width: none` + `::-webkit-scrollbar { display: none }`。
3. **关联控件顺手修正**：
   - `.cc-pty-xterm-host .xterm-viewport` 改为 `overflow-y: auto`，消除终端未满屏时的常驻空滚动槽；
   - `.cc-composer-textarea` 改为 `resize: none; overflow-y: auto` 并在 `ComposerInput.tsx` 中实现 `52px–220px` 内容自适应增高，彻底消除 Windows 文本域右下角灰白缩放三角。

---

## 五、 兼容性与验收矩阵

- **既有 `data-testid` 零破坏**：完整保留 `project-tasks-empty-state`、`topbar-self-evolution-memory-btn`、`topbar-project-optimizer-btn`、`topbar-quick-approval-btn`、`topbar-unified-inbox-btn`、`topbar-view-kanban-btn`、`topbar-cmdk-trigger-btn`、`open-devices-btn`、`topbar-pair-new-btn`、`task-header-dispose-btn`、`task-header-cancel-btn`、`approval-reject-btn-*` 等全部既有契约；
- **验收门禁**：`check-ui-standards.mjs`（0 violations）、`tsc --noEmit`（0 errors）、`vitest run` 全绿、`cargo test --workspace` 全绿、`ZERO_PROD_LEAK_PASS`、Playwright 关键链路 + Chromium 滚动条双主题核验全绿、独立双轴 `/review` 达成 `VERDICT: PASS`、重打 Windows x64 与 macOS 桌面包。
