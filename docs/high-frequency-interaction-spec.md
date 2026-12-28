# CC-AGENT-RS 全链路高频核心交互架构与设计稿全局对齐规范（v2.1）

- **状态**：实施基准（SSoT · v2.1 主界面会话侧边栏与正文会话信息层次/可读性/精致度专项升级）
- **适用范围**：Desktop 原生端（Windows 10/11 WebView2、macOS WebKit）与 Mobile iOS PWA（`390×844` Standalone）
- **对齐基准**：[ui-design-spec.md](ui-design-spec.md)（`D2-11`）｜设计画板 `01`–`06`（[design/index.html](../design/index.html) / [design/styles.css](../design/styles.css)）｜[scenarios-and-boundaries.md](scenarios-and-boundaries.md)｜[CODING_STANDARDS.md](../CODING_STANDARDS.md)｜[roadmap-rs.md](roadmap-rs.md)

---

## 一、 功能分层边界：8 条日常高频主链路（`HF-01`–`HF-08`）vs 渐进披露（`LF-01`–`LF-06`）

为彻底根治“多阶段功能平铺堆叠、交互链路断层、桌面本地状态失步、双端页面偏离设计稿”的系统性问题，将全量能力严格划分为 **8 条端到端高频核心链路** 与 **6 项低频渐进披露能力**：

| 编号 | 类别 | 功能域 | 明确职责边界（In-Scope） | 越界禁止 / 渐进披露边界（Out-of-Scope） |
| :--- | :--- | :--- | :--- | :--- |
| **`HF-01`** | 高频核心 | 冷启动、本机 `cc-daemon` 自动直连与多宿主机清晰切换 | `cc-desktop` 启动与 `list_hosts()` 共用单一幂等自举挂载门禁，杜绝二次启动竞态与旧 Socket/密钥失配；顶栏宿主机胶囊采用画板 `02`/`03` 克制单行样式（`● Alias  路由 · RTT`），点击激活主机打开连接诊断、点击其他主机秒切；`+` 配对入口仅保留单点（不左右重复）；环境设置与主题图标严格区分 | 禁止在桌面已连宿主机时在顶栏右侧重复渲染第二个无标注 `+`；禁止在移动端展示桌面本机 `Tier-0` 直连按钮（`CS-02`） |
| **`HF-02`** | 高频核心 | 零项目三步引导接入与本地/远端项目注册 | 当 `activeProjects.length === 0` 时，中栏展示清晰的 **三步引导卡片**（`① 宿主机已就绪` → `② 接入本地/远程 Git 仓库` → `③ 输入需求自动建隔离 Worktree`），提供一键 `[+ 添加本地项目]` 与 `[克隆远程仓库]`；**Live 生产模式下阻断向不存在的 `task-default` 盲发指令**，引导先接入项目；本机 `tier0_ipc` 首帧支持 Windows `FolderBrowserDialog` / macOS `osascript` 选目录与 `.git/HEAD`（含 gitfile）真实分支预检 | 保留 `dev_fixture` 模式对 `s06` 既有用例的直通兼容；绝不静默篡改用户仓库 `.git`；远程宿主机隐藏本机选目录按钮 |
| **`HF-03`** | 高频核心 | 全程可达的零弹窗任务发起（Quick-Start）与高级新建协同 | 选中任意项目后，`ProjectQuickStartComposer` **不仅在 0 任务空项目出现，而且在已有任务的项目中也全程可达**（点击侧栏已选项目头，或点击任务头 `[+ 新任务]`，切入「项目快速发起视图」，展示最近任务一键回跳 + 零弹窗直发输入框）；高级弹窗 `CreateTaskOverlay` 同步支持选填首条指令与免填标题自动推导（`<= 48` 字符），落地后自动切至会话流立即发出首轮指令 | 首次加载/切换至其他项目时默认选中该项目最近活跃任务，确保既有跳转习惯与回归契约稳定；绝不绕过主目录并发写互斥护栏 |
| **`HF-04`** | 高频核心 | 桌面本机 `host.db` 权威 SSoT 一致性与只读查询桥 | 本机 `Tier-0 IPC` 场景下，`cc-desktop` 读取 `get_task_detail`、`list_projects`、`list_tasks`、`get_effective_settings`、`list_pending_approvals`、`list_quotas`、`list_team_templates`、`list_cron_jobs`、`list_task_assets`、`list_diff_comments`、`list_authorized_clients` **优先读取同机 `SqliteHostStore`（`host.db`）权威真相源**（并与本地乐观副本去重合并），彻底根治旧 replica 行遮蔽新任务、遮蔽 `worktree_path` 导致 Diff/PTY/`@` 搜索失效的问题；本机只读 Git/Doctor/文件检索走 `cc-daemon local-query` | 严守 `roadmap-rs.md §1.2` 无环依赖图：`cc-desktop` 绝不直接依赖 `cc-engine`；Windows 子进程强制附带 `CREATE_NO_WINDOW` |
| **`HF-05`** | 高频核心 | 结构化无气泡工程流、单行输入栏、`@` 引用与引导/中断 | 用户指令锚点对齐画板 `02`（`你 · 派发至 <host> · <branch>` + `[● Harness · Model]` + 时间戳）；`Button` 禁用原因自动映射到原生 `title` 悬浮提示，且在 `.cc-composer-footer` / `.cc-task-header-actions` 中通过 `sr-only` 收起 `.cc-btn-reason` 视觉占位，彻底根治底部 `"请输入指令内容"` / `"宿主机离线时..."` 导致的双行错位换行；输入框 `52px–220px` 平滑增高无 `resize` 拖角，左下角执行器胶囊可点击原地热切 | 保留 `.cc-btn-reason` DOM 与 `aria-describedby` 无障碍语义；绝不破坏双重中文 IME 守卫（`isComposing \|\| keyCode === 229`）；运行中固定显示 `[中断]` |
| **`HF-06`** | 高频核心 | 3 秒权限审批、DAG 计划确认与内联附言拒绝闭环 | 审批卡片三要素对齐画板 `02`/`05`（左 `3px` 风险边 + 顶栏风险/主机作用域 + 紧凑高亮命令区 + 底部范围说明与右对齐操作组；单命令省略多余 `"命令"` 子标题行）；支持一键 `[修改参数]`、`[附言拒绝]`、`[拒绝]`、`[本会话信任 ⌥↵]`、`[允许本次 ⌘↵]`；附言经脱敏直接指导运行中/休眠中的执行器且不污染参数 JSON 预览；移动端底部 `>= 48px` 左拒右批双大按钮 | 绝不对 `27` 类高危命令/敏感路径放开 `[本会话信任]`；拒绝分支跳过 JSON 参数校验且保持 `approvals.updated_input_json = NULL` |
| **`HF-07`** | 高频核心 | 右栏上下文检查器（Diff + 行内评审 + 分屏停靠 PTY）与直达交付 PR | 右栏 `380px` 贴边 `38px` 下划线 Tab（`Diff 审阅 \| 终端 PTY \| 团队与监督 \| 设计稿`）；桌面端新增一键 **`[分屏终端]`** 开关，在 `Diff 审阅` 下方原位停靠实时 PTY 终端（1:1 复刻画板 `02` 右栏双区域检视）；桌面 Diff 工具栏与 iOS 移动 Diff 底栏直接提供 **`[交付 / 建 PR]`** 快捷入口（复刻画板 `02` 与 `06B`）；任务头 `[交付收尾]` 仅在有代码变更或已完成轮次时升格为主行动按钮 | 保持默认 4 Tab 独立切换逻辑零破坏；运行中/离线/无变更态明确给出禁用原因且不触发破坏性静默操作 |
| **`HF-08`** | 高频核心 | 多宿主机统一待办收件箱、`Cmd+K` 全局检索与多机看板 | 移动端嵌入收件箱采用画板 `05A` 单行紧凑免打扰条与水平单行可滑动筛选胶囊，确保首张审批/提案卡片直接落在首屏拇指区；桌面 `Cmd+K` 保持无标题栏 Spotlight 体验与 FTS5 毫秒检索；全局看板顶部保持多机直连率与互通额度遥测条 | 不在移动端 `收件箱`/`会话`/`看板` 根页底栏上方重复堆叠 `110px` 联系底栏（统一收口至「额度与设置 → 关于与反馈」） |
| **`LF-01`–`LF-06`** | 渐进披露 | 自进化记忆、项目自优化、定时 Cron、Worktree GC、设备授权管理、v1 迁移与安全体检 | 保留清晰可发现的次级入口（顶栏克制工具组 / 侧栏底部 / 设置中心 / 移动端「额度与设置」页 / `Cmd+K`），不抢占主编码画布与主 CTA 权重 | 不在首次进入空白项目时强制弹出低频控制台 |

---

## 二、 高频核心链路分步交互状态机与 7 态矩阵

### `HF-01` 冷启动、本机守护自举与多宿主机切换
1. **桌面冷启动 / 二次启动**：`cc-desktop` 在 `start_background_tasks()` 与 `list_hosts()` 中共享单一 `ensure_workspace_bootstrapped_and_attached()` 互斥门禁：
   - 若本机无存活 `cc-daemon`，隐藏控制台自动拉起同目录 `cc-daemon run --data-dir <dir> --auto-sync-local`（Windows 附带 `CREATE_NO_WINDOW`）并轮询最多 `5s`；
   - 若 `local_host.json` 已存在：未配对则执行 `Tier-0 IPC` 一次握手配对；已配对则核对 `ipc_socket_path` / 公钥 / 别名并在 `cc-daemon` 重启或 `DeviceRevoked` 时自动同步修复；
   - 在释放锁返回 `list_hosts()` 前，完成所有已保存宿主机的 `pool.attach_host` 与路由状态监听挂载，彻底消除“二次启动首帧空屏/假离线”。
2. **多宿主机胶囊交互**：
   - 桌面端移除胶囊内冗余的 `macOS`/`Win11` 前缀文本（移入 `title` 提示），呈现 `● MacBook-Pro  IPC · 0.1ms ▾`；
   - 点击非激活主机 -> `< 16ms` 切换 `selectedHostId`；点击激活主机（含 `▾`）-> 打开 `ConnectionDiagnosticsOverlay`；
   - 主机胶囊旁单点 `+`（`multi-host-pair-new-btn`）配对新主机；顶栏设置图标采用清晰调节滑杆/齿轮轮廓，与主题太阳/月亮图标一眼区分。
- **7 态**：`Empty`（0 宿主机引导配对/一键直连本机）｜`Loading`（`>150ms` 内联直连提示、`>5s` 取消）｜`Ready`（绿点 + 路由 + `tabular-nums` RTT）｜`Streaming`（切机保留原机内存流）｜`Offline-Queued`（琥珀离线与排队计数）｜`Error-Recoverable`（断连/吊销一键恢复）｜`Guarded`（协议主版本不兼容锁写）。

### `HF-02` 零项目三步引导与项目接入
1. **零项目中心画布**：`activeProjects.length === 0` 时，中栏 `stream-empty-state` 显示 3 步引导进度条（`① 已连接 <host>` → `② 添加 Git 项目仓库` → `③ 输入需求自动建隔离 Worktree`）及双行动按钮 `[+ 添加本地项目]`（`stream-empty-add-project-btn`）与 `[克隆远程仓库]`（`stream-empty-clone-project-btn`）。
2. **Live 生产防盲发**：当 `!task && !project && bridge.mode !== 'dev_fixture'` 时，底部 `stream-composer` 自动置为受护禁用态（`submitDisabledReason="请先点击上方「+ 添加本地项目」接入代码仓库后再发送指令"`），杜绝向 `task-default` 盲发报错；`dev_fixture` 模式维持直通兼容既有 `s06` 场景测试。
3. **项目接入弹窗（`AddProjectOverlay`）**：本机 `tier0_ipc` 首帧可用 `[选择目录]`；实时解析 `.git/HEAD`（含 worktree `.git` gitfile）真实默认分支；非 Git 目录提供 `[初始化 Git 并注册]`；重复路径提供 `[跳转至已有项目]`；成功后自动选中新项目进入 `HF-03`。
- **7 态**：`Empty`（三步引导 + 空路径阻断）｜`Loading`（三段式 `0–150ms / 150ms–5s / >5s`）｜`Ready`（真实分支绿标）｜`Streaming`（克隆实时进度条 + 取消并清理）｜`Offline-Queued`（离线注册入队）｜`Error-Recoverable`（重复跳转 / 鉴权失败跳体检 / 清理失败显式确认）｜`Guarded`（远程主机隐藏本机选目录，Live 0 项目阻断盲发）。

### `HF-03` 全程可达的零弹窗任务发起（Quick-Start）与高级新建
1. **触发入口（双入口全程可达）**：
   - **入口 A（空项目）**：选中 0 任务项目时自动呈现 `project-tasks-empty-state` + 底部停靠 `ProjectQuickStartComposer`；
   - **入口 B（已有任务的项目）**：点击侧栏中**已选中的项目标题行**，或点击 `TaskWorkspaceHeader` 右侧 **`[+ 新任务]`**（`task-header-quickstart-btn`），将 `activeTaskIdByHost[hostId]` 切至 `'__project_quickstart__'` -> 中栏呈现 **项目快速发起视图**（`project-quickstart-overview`，含项目名、`[高级新建任务…]`、最近最多 5 条任务一键回跳芯片）+ 底部常驻 `ProjectQuickStartComposer`！
   - **入口 C（高级弹窗）**：点击侧栏 `[+ 新建任务]`、`⌘/Ctrl+N` 或 `[高级配置…]` 打开 `CreateTaskOverlay`，支持自定义分支、5 角色团队模板与可选首条指令（标题留空时由首条指令自动推导 `<= 48` 字符标题）。
2. **一步发单收敛**：输入首条需求 -> 经双重中文 IME 守卫按 `Enter` 或 `[创建并发送]` -> 推导 `<= 48` 字符标题 -> 三段式创建任务 -> 自动切入桌面 `'stream'` 视图与该新建任务 -> 通过 `autoSubmitTurnInjection` 立即投递首轮指令。
- **7 态**：`Empty`（空输入受护）｜`Loading`（`0–150ms` 静默锁 / `150ms–5s` 阶段文案 / `>5s` 逃生）｜`Ready`（继承有效设置并尊重用户手动覆盖）｜`Streaming`（无缝衔接首轮流式回复）｜`Offline-Queued`（离线入队建任务且保留首条草稿）｜`Error-Recoverable`（主目录互斥一键切 Worktree / 建 Worktree 失败跳高级调分支，零草稿丢失）｜`Guarded`（未登录 Harness 提示一键打开环境体检）。

### `HF-04` 桌面本机 `host.db` 权威 SSoT 与只读查询桥
- 同机 `Tier-0 IPC` 下（`local_daemon_host_db_path(host_id)` 命中真实 `host.db`）：
  - **结构化表查询**（`get_task_detail`、`list_projects`、`list_tasks`、`get_effective_settings`、`list_pending_approvals`、`list_quotas`、`list_team_templates`、`list_cron_jobs`、`list_task_assets`、`list_diff_comments`、`list_authorized_clients`）优先读取 `SqliteHostStore` 权威数据，并与本地乐观副本按主键去重合并，杜绝 `replica` 缺字段（如 `worktree_path = None`）或旧快照遮蔽真相；
  - **Git / 环境探测 / 文件检索** 继续通过 `cc-daemon local-query {doctor|changed-files|diff-viewport|workspace-files|external-sessions|external-preview|v1-preview}` 执行（0-based `start_line`，严格按任务 `worktree_path` / `MainDir` 项目隔离，严禁跨项目回退与越权路径）。

### `HF-05` 无气泡工程流、单行输入栏与运行态控制
1. **用户锚点块**：全宽左侧 `2px` `--accent-primary` 竖线 + `--bg-subtle` 底色，顶栏左示 `你 · 派发至 <host> · <branch>`，顶栏右示 `[● Harness · Model]` + 等宽时间戳 + 紧凑 `[回滚至此轮前]`。
2. **思考与工具归并**：思考落定自动折叠为单行微胶囊；只读工具归并为单行胶囊；文件编辑行独立成行并一键定位右栏 Diff；Shell 命令独立成行。
3. **单行整齐 `ComposerInput` 底栏**：`.cc-composer-footer` 左侧 `.cc-composer-meta`（`[图片]`、`[● Harness · Model · Effort ▾]` 可点击热切、`[Worktree/主目录]`、`[权限]`、快捷键提示）与右侧 `.cc-composer-actions`（运行中 `[中断]` + `[发送/插入引导 ↵]`）始终水平齐平；禁用原因以 `title` 悬浮 + `sr-only` 语义节点呈现，零双行错位。

### `HF-06` 3 秒审批、计划确认与附言拒绝
1. **三处联动**：流内原位锚定 + 上翻吸顶横幅 + 统一收件箱 / `⌘⇧A` 快捷浮窗。
2. **卡片结构**：左 `3px` 风险色边 + 顶栏左 `[风险徽标] + 标题` / 右 `hostAlias · toolName` + 中部紧凑深色命令框（单命令不叠冗余 `"命令"` 文本行）+ 底部左范围提示 / 右操作组（`[修改参数]` `[附言拒绝]` `[拒绝]` `[本会话信任 ⌥↵]` `[允许本次 ⌘↵]`）。
3. **附言拒绝闭环**：`[附言拒绝]` 展开 `Escape` 隔离面板（阻断 `Alt+Enter` 误触信任、IME 守卫 `⌘/Ctrl+Enter` 提交），引擎 `ApprovalManager::resolve_approval` 脱敏注入指导意见并触发被动学习信号，保持 `updated_input_json = NULL`。

### `HF-07` 上下文检查器（Diff + 分屏停靠 PTY + 直达交付 PR）
1. **桌面分屏停靠 PTY（复刻画板 `02`）**：右栏 Tab 条右侧提供 **`[分屏终端]`**（`inspector-split-pty-toggle`）切换按钮；激活且位于 `Diff 审阅` 时，上方展示虚拟滚动 Diff 与行内评审，下方停靠 `240px` 实时 `TerminalPane`（`1px` 分割线），同时保留点击 `终端 PTY` Tab 全高检视终端的原有行为。
2. **直达交付 PR（复刻画板 `02` & `06B`）**：当任务存在变更文件且未取消时，桌面 `DiffInspectorPanel` 工具栏直接提供 `[交付 / 建 PR]`（`diff-open-dispose-btn`），iOS 移动 Diff 页底部固定 `>= 48px` 主操作条 `[一键交付 / 创建 PR]`（`diff-mobile-dispose-btn`），点击直开 `TaskDisposalOverlay`。
3. **任务头收尾权重**：`TaskWorkspaceHeader` 桌面端收敛为紧凑单条/双区布局；有变更或已完成轮次时 `[交付收尾]` 升格为 `primary` 主按钮并附文件数徽标，空任务保持 `secondary`；`[取消任务]` 常态幽灵危险态，二次武装才高亮警示。

### `HF-08` 多宿主机统一收件箱、`Cmd+K` 与全局看板
1. **移动收件箱首屏密度（复刻画板 `05A`）**：免打扰状态栏压缩为单行紧凑条（`<= 44px`），宿主机筛选与类型筛选改为水平单行可滑动胶囊条（`flex-wrap: nowrap; overflow-x: auto`），首张审批/提案卡片直接呈现在首屏拇指区。
2. **桌面与移动分工**：桌面 `Cmd+K` 无标题栏 Spotlight 检索（FTS5 耗时 + `gordonhu2025@gmail.com` 底栏）；全局看板顶置多机直连率与互通额度遥测条。

---

## 三、 设计画板 `01`–`06` 逐表面视觉对齐清单

| 表面 | 对应画板 | 核心像素与结构硬门槛 |
| :--- | :--- | :--- |
| **桌面 `38px` 沉浸式标题栏** | Board `02` / `03` / `04` | 单行 `38px` 零换行；左区纯净宿主机胶囊（无冗余 OS 文本挤压别名）+ 单点 `+` + 低噪项目面包屑；中置 `⌘K` 搜索槽；右区视图切换 / 收件箱 / 快捷审批 / 低噪演进与系统图标（设置滑杆/齿轮 ≠ 主题太阳图标，无重复 `+`） |
| **桌面 `240px` 左侧导航栏** | Board `02` / `03` | 顶置 `待办收件箱` 与 `全局多机看板`；项目头单行扁平展示 `名称 + 分支`（仅选中项目展开路径）；任务行激活态 `2px` 左强调条 + `执行器 · 分支` 与语义状态徽标；最底部 `gordonhu2025@gmail.com` 100% 完整不截断（图标化复制钮 + 精简版本号） |
| **中栏任务头、工程流与输入栏** | Board `02` / `03` | 紧凑任务头零 4 行堆叠；无气泡用户锚点（`你 · 派发至 …`）；紧凑审批卡；单行齐平 `ComposerInput` 底栏（零 `"请输入指令内容"` 换行顶偏） |
| **右栏 `380px` 上下文检查器** | Board `02` / `03` | 贴边 `38px` 下划线 Tab；支持一键 `[分屏终端]` 在 Diff 下方停靠实时 PTY；Diff 工具栏直达 `[交付 / 建 PR]` |
| **iOS `390×844` 移动壳层与收件箱** | Board `05A` / `05B` / `06A` / `06B` | `48px` 单行顶栏在 `390px` 宽内零右侧裁切（所有按钮 `>= 44×44px`）；正常项目/标签页底栏上方**绝不**堆叠 `110px` 联系底栏（联系入口统一收口在 `额度与设置 → 关于与反馈`）；移动收件箱单行免打扰 + 横滑筛选条；移动任务头紧凑 3 层（返回+标题+交付 / 横滑元信息条 / 4+ 分段胶囊）；移动 Diff 底部 `48px` `[一键交付 / 创建 PR]` |
| **Windows WebView2 滚动条与表单卫生** | 全画板 | 沿用 v1.0 规范：`6px` WebKit 胶囊滑块、隐藏 `::-webkit-scrollbar-button`、透明 `track`/`corner`/`resizer`、禁止全局 `scrollbar-width`/`scrollbar-color`、xterm `overflow-y: auto`、Composer `resize: none` |

---

## 四、 兼容性与验收门禁

- **既有稳定 `data-testid` 零破坏**：完整保留既有 E2E 与单元测试契约；
- **全量验证金字塔**：`check-ui-standards.mjs`（0 violations）→ `tsc --noEmit`（0 errors）→ `vitest run`（全绿）→ `cargo test`（`cc-desktop` / `cc-daemon` / `cc-engine` 全绿）→ `vite build` + `ZERO_PROD_LEAK_PASS` → Playwright 四象限回归全绿 → 真实 `@2x` 截图逐张对照画板 `02`–`06` 视觉验收 → 独立双轴 `/review`（Standards + Spec 均 `VERDICT: PASS`）→ 重打 Windows x64 与 macOS 桌面包。

---

## 五（§7）、主界面会话列表侧边栏与正文会话面板：全场景需求矩阵、四级信息层次与精致度规范（v2.1）

针对主界面最高频的两个核心视口——**左侧会话列表侧边栏（含桌面 `ProjectSidebar` 与移动端 `MobileSessionsRootView`）**与**中央正文会话面板（含 `TaskWorkspaceHeader`、`EngineeringStreamView`、`MarkdownMessage`、工具时间线与 `ComposerInput`）**，系统沉淀完整场景覆盖、四级信息层次与工程精致度硬规则：

### 5.1 侧边栏与移动端会话列表全场景需求矩阵（`SB-01`–`SB-06`）

| 场景编号 | 场景名称 | 核心用户目标与状态覆盖 | 四级信息层次与 UI/交互增强设计 |
| :--- | :--- | :--- | :--- |
| **`SB-01`** | 全局工作区一级导航与待办分流 | 一眼确认跨机阻塞待办数量，在收件箱与多机全局看板间 1 步直达 | **L1 主导航**：顶部独立导航组，矢量 14px 图标 + `待办收件箱`（未静音阻塞显示高信号红标）与 `全局多机看板`（中性计数），底部分割线清晰区分全局视野与项目会话树 |
| **`SB-02`** | 多项目仓库分组聚焦、项目头直达新建与 Quick-Start 切换 | 在多个本地/克隆仓库间快速定位、零跳转新建任务、随时切回项目 Quick-Start | **L2 分组锚点**：项目行展示矢量文件夹图标 + `600` 粗体项目名 + 静默等宽分支标签（仅选中项目展开路径）；将 `project-new-task-btn-*` 收口至项目行右侧 `+` 矢量图标并紧邻矢量齿轮设置图标（取代原始 Unicode `⚙` 与冗余的整行 `+ 新建任务` 占位行），桌面 `24×24px` / 移动 `44×44px` 始终可见可点 |
| **`SB-03`** | 多状态会话树与移动端会话列表 1 秒扫视 | 同时分辨运行中、待审批、升级告警、待命、已完成、失败、离线排队、静音与已归档会话 | **L3 会话条目双行层次（对齐画板 `02`/`03`）**：<br>• **首行**：`7px` 语义状态点（运行/待审批/告警带柔和脉冲外环）+ 最大宽度非等宽标题（激活态 `600` 粗体 + 左侧 `2px` `--accent-primary` 内嵌强调条），**仅高优阻塞项**（`升级告警` / `待审批 N`）占据首行右侧，释放约 `60px` 中文标题空间；<br>• **次行**（左缩进 `15px` 垂直对齐标题起点）：左侧展示带执行器语义色的短标签（`Claude`/`AGY`/`Codex`/`Droid`）`·` 等宽分支名，右侧展示低噪语义状态词（`✓ 已完成` / `运行中` / `已失败` / `已归档`）；终态任务归档按钮收敛为桌面 `20px` 紧凑内联操作；<br>• **移动端会话列表**：修复标题误用等宽 `<MiddleTruncate>` 问题，改为高可读无衬线 `15px` 粗体标题 + 状态点 + `待审批 N` 预警徽标 + 执行器语义色标签 |
| **`SB-04`** | 异步克隆进度流、离线密文排队与 5s 逃生舱自愈 | 实时追踪远程克隆进度与取消清理，离线建任务/归档即时可见且可一键撤回 | 克隆卡片展示阶段/百分比进度条与取消清理按钮；离线排队任务以琥珀色提示条 + `[待同步]` 徽标 + 一键 `[撤回]` 呈现；归档超 `5s` 展示双逃生舱 |
| **`SB-05`** | 定时自动化与外部终端活跃 CLI 会话感知接管 | 发现宿主机外部运行中的 `claude`/`codex` 等会话并安全只读预览或无损接管 | 次级折叠区块置于项目树下方，使用 13px 矢量时钟与矢量刷新图标（取代原始 Unicode `↻`），避免喧宾夺主 |
| **`SB-06`** | 底部订阅额度可视化健康条与零截断静默联系栏 | 随时掌握互通组额度水位并直达明细/大盘，底部保留清晰无截断联系入口 | `SidebarQuotaHealthBar` 新增 `4px` 圆角健康色可视化进度条轨道（绿/琥珀/红）+ `tabular-nums` 百分比（1:1 对齐画板 `02` 左下角）；最底部 `gordonhu2025@gmail.com` + 矢量图标复制钮 + `v0.1` 保持 `240px` 内 100% 不截断 |

### 5.2 主界面正文会话面板全场景需求矩阵（`MS-01`–`MS-08`）

| 场景编号 | 场景名称 | 核心用户目标与状态覆盖 | 可读性、层次与精致度增强设计 |
| :--- | :--- | :--- | :--- |
| **`MS-01`** | 任务工作区顶栏主次降噪 | 快速识别当前任务标题、执行器、分支与交付动作，避免按钮墙压迫阅读区 | 标题 `letter-spacing: -0.01em` + 状态点作为主锚点；次级元信息以 `1px × 12px` 竖向细线分组（执行器/通道 `\|` 工作模式/分支/权限）；右侧行动区清晰区分主 CTA `[交付收尾]` 与静默工具操作 |
| **`MS-02`** | 多轮对话视觉节律与双端身份锚点 | 长会话快速定位每一轮“我的提问”与“AI 的正式回复”，并支持 1 键复制整段回答 | **节律分层**：轮次起点 `user_prompt` 顶部 `16px` 呼吸间距（左 `3px` 主色边 + 抬升卡片表面 + `14px/500` 正文）；轮次内思考/工具块采用 `4px` 紧凑链路间距；每个轮次的首个 `MarkdownMessage` 顶部展示执行器语义点 + 名称 + 等宽模型 ID + 实时 `tok/s` + 完结态一键 **`[复制]`**（`stream-assistant-copy-btn`） |
| **`MS-03`** | 工程长文富 Markdown 深度排版 | 流畅阅读 AI 输出的架构方案、对比表格、注意事项引用、任务清单、多级标题与长代码块 | 零外部依赖、零 `dangerouslySetInnerHTML`、流式安全的确定性解析器全面升级：支持 `#`–`####` 分级标题（`h1` 底部细线、`h2` 顶部留白）、`> 引用块`（左主色强调线+浅底）、**GFM 管道表格**（横向可滚容器 + 表头浅底 + `tabular-nums` 对齐）、`- [x]/[ ]` 任务勾选清单、`---` 水平分割线、`*斜体*`、`~~删除线~~`、安全协议白名单外链（仅放行 `https://`/`http://`/`mailto:`，自动中和 `javascript:`）；正文桌面 `14px / 1.68` 行高；代码块卡片头展示代码矢量图标 + 语言标签 + 行数统计 + `[复制代码]` |
| **`MS-04`** | AI 内部思考与工具时间线视觉降噪 | 区分“AI 内部探索过程”与“实际工作区修改/命令执行”，默认静默不淹没正文 | `ThinkingBlock` 与 `ReadOnlyToolGroupCapsule` 采用画板 `02` 紧凑圆角微胶囊（`--radius-sm` + 矢量思考/搜索微图标，运行中淡蓝底高亮）；`FileEditRow` 配矢量文件变更图标 + `+add/-del` 胶囊 + `[查看 Diff]`；`ShellExecRow` 配等宽 `$` 提示符 + 退出码徽标与失败红边展开 |
| **`MS-05`** | 3 秒高信号决策卡与无损交接里程碑 | 待审批命令/待确认 DAG 计划立即抓住注意力，已处理决策静默融入历史时间线 | 未决 `ApprovalCard` 赋予抬升背景（`--bg-elevated`）与柔和阴影（`--shadow-elevated`），形成清晰层次落差；已裁决态收敛为无阴影 `--bg-subtle` 扁平记录；`/handoff` 里程碑保持中置胶囊横线分割 |
| **`MS-06`** | 运行中插话引导、历史回滚与悬浮追底 | 运行中无阻塞补充要求、安全回滚到任意近 10 轮快照、上翻后一键回底 | 保留 `< 32px` 粘性追底锁与悬浮未读胶囊、回滚折叠记录与 `Esc` 非破坏性隔离 |
| **`MS-07`** | 零项目三步引导与随时可达的 Quick-Start | 首次使用 0 困惑上手，日常随时 1 步零弹窗发起隔离 Worktree 新任务 | 零项目三步引导卡片 + 已有任务项目的 `project-quickstart-overview` 最近任务速跳 + 底部停靠 Quick-Start 输入舱 |
| **`MS-08`** | 仪器级底部输入舱与柔和聚焦反馈 | 长时间输入舒适、上下文清晰、中文输入法零误触、窄屏防缩放 | 暗色 `--bg-elevated` / 亮色 `--bg-surface` 精致对比，`:focus-within` 呈现柔和主色外环光晕（`0 0 0 3px var(--accent-primary-tint)`），底部工具行单行水平齐平，禁用原因原生 `title` 悬浮 + `sr-only` 无障碍语义 |
