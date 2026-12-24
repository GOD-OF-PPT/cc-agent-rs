# 微切片规格卡：`S-25 · 五角色 Team Template 解耦配置、异步角色派发（dispatch / request_changes / AGENTS.md Diff 确认卡）与右栏「团队与监督」拓扑 Tab`

- **切片编号**：`S-25`
- **覆盖主流场景（`UC`）**：`UC-13`（编排篇中场：5 角色 `Team Template` 与底层 `Harness` 100% 解耦配置、单 Worktree `1 ExclusiveWriter + N SharedReader` 租约调度、非阻塞 `dispatch` 异步派发与 `Orchestrator` 空闲零进程无状态唤醒、`Reviewer` 强制只读独立审查与 `request_changes` 自动返工、`propose_agents_md_sync` 仓库根 `AGENTS.md` Diff 确认卡，以及右栏「团队与监督」拓扑 Tab 正式显露，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)、[docs/functional-details-spec.md](../functional-details-spec.md) `FD-5` & `FD-7` 与 [docs/domain-spec.md](../domain-spec.md) §5.1–§5.2）
- **受控功能边界（Non-Goals 红线）**：`B-01`, `B-04`, `FD-5`, `FD-7`（`Reviewer` 与 `Supervisor` 槽位在宿主机引擎层**强制锁定 `PermissionLevel::ReadOnly`**，任何模板编辑或父任务 `full_auto` 均不可解除其源码只读红线；单个 `Task` 最多仅允许 `1` 个权威 Worktree，**严禁在单任务内派生嵌套孙级 Sub-Worktree**；`propose_agents_md_sync` **严禁静默覆盖仓库根 `AGENTS.md`**，必须生成 Unified Diff 确认卡经用户批准后才原子落盘；所有团队模板管理必须收口于 `S-07` 统一设置中心内，严禁另建零碎设置孤岛；本切片尚未启用 `S-26` 监督者三触发器后台看门狗与置顶 `escalate_to_user` 告警，亦严禁提前渲染 `S-27` 右栏「设计稿」Tab 或 `S-28` 定时自动化面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单）
- **所属里程碑**：`M3`（3/6，角色与 Harness 100% 解耦）
- **前置依赖切片**：`S-09`, `S-20`, `S-24`
- **状态**：`Signed-Off`
- **预计代码增量**：`~1,350 LoC`（`crates/cc-engine/src/{team_orchestrator.rs,mcp_server.rs,task_manager.rs}`、`crates/cc-db/src/host_store.rs`、`apps/client/src/features/team/`、`apps/client/e2e/s25-five-role-team-dispatch.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/{team_orchestrator.rs,mcp_server.rs,task_manager.rs,stream_pump.rs,offline_guard.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{team,settings,tasks,stream,pairing,connection}/`、`apps/client/e2e/s25-five-role-team-dispatch.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **`Host Doctor & Settings` 统一设置中心解锁「团队模板（`Team Templates`）」分页**（`<ResponsiveOverlay isDirty />`，所有列表与表单容器声明 `min-width: 0`，超过 `50` 条模板自动切 `<VirtualList />` `docs/ui-design-spec.md` §7.2）：展示内置默认 5 角色模板与自定义模板（长模板名经 `<MiddleTruncate />` 展示），支持新建、复制、编辑、删除（非内置删除强制 `Arm-to-Confirm`），为每个 `RoleSlot`（`Orchestrator` / `Designer` / `Implementer` / `Reviewer` / `Supervisor`）独立绑定主 `ExecutorTriple`（`translate="no"`）、可选 `channel_id` 与角色备选链增删；`Reviewer` 与 `Supervisor` 行显式锁定 `<Badge>强制只读</Badge>`；
  - **`CreateTaskOverlay` 新建任务浮层正式显露可选「团队模板」选择器**：不选即常规 1v1 单执行器模式，选择模板后任务以多角色团队模式启动（`TaskStatus::Planning`）；
  - **右栏检查器（及移动端任务详情顶部分段胶囊）正式新增「团队与监督」Tab（`TeamTopologyPanel`）**：桌面与移动行容器均声明 `min-width: 0`，实时展示当前任务 5 角色槽位绑定与运行态矩阵（实时解析的 `ExecutorTriple` `<MiddleTruncate />` + `translate="no"`、权限徽标、`空闲 · 0 驻留进程` / `运行中` / `等待写租约 (WaitingWriteLease)` 状态、上下文占比 `tabular-nums`）、`dispatch` 子任务拓扑列表（超过 `50` 项自动切 `<VirtualList />`，标明 `ExclusiveWriter` 串行 vs `SharedReader` 并行租约）、以及可展开的 `.agents/task/review.md`（`<MiddleTruncate />` + `translate="no"`）脱敏审查结论与 `request_changes` 返工计数（`tabular-nums`）；
  - **流内锚定 + 吸顶联动「`AGENTS.md` 规则同步 Diff 确认卡（`AgentsMdSyncCard`）」**：容器声明 `min-width: 0`，路径 `AGENTS.md` 经 `<MiddleTruncate />` + `translate="no"` 展示变更理由与 Unified Diff 预览（`translate="no"`，`--font-mono`），底部提供 **`[拒绝更改]`**（左）与 **`[批准写入 AGENTS.md]`**（右，`>= 48px` 移动热区，支持双端并发裁决平滑消解）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：三触发器自动监督倒计时、`Shared Quota Guard` 监督降频徽标与置顶 `escalate_to_user` 告警横幅（`S-26`）、右栏「设计稿」Tab（`S-27`）、定时自动化 Cron 面板（`S-28`）、多主机统一收件箱与 7 列看板（`S-29`–`S-30`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **5 角色 `Team Template` 解耦配置与 `CreateTask` 挂载**：用户在「宿主机环境体检与统一设置中心 → 团队模板」管理可复用的 5 角色绑定方案（出厂内置 1 套旗舰 5 角色模板，所有角色槽与具体 `Harness` 100% 解耦，同一 `Harness` 可兼任多个槽位且各持独立隔离 `Managed Session`），新建任务时可选绑定模板进入 `Planning` 态。
2. **非阻塞 `dispatch`、空闲零进程 `Orchestrator` 唤醒与 `FD-5` 单 Worktree `1 写 N 读` 租约**：
   - 编排者通过本地 `rmcp` 调用 `dispatch { role, instruction, step_no }` 时仅传入抽象 `RoleSlot`，引擎实时结合模板绑定与 `S-20` `QuotaRouter` 额度健康状态解析最优可用 `ExecutorTriple`，**非阻塞立即返回 `subtask_id`** 并将子会话投入执行，随后 `Orchestrator` 子进程退出进入 **`空闲 · 0 驻留进程`** 态；
   - 写角色（`Implementer`）执行前必须获取 `WorktreeLeaseManager::acquire_exclusive_writer`（并发派发多路写步骤自动入 `WaitingWriteLease` FIFO 排队串行接力，零 `.git/index.lock` / 源码互踩）；读角色（`Reviewer`、`Supervisor`）强制锁定 `PermissionLevel::ReadOnly` 并获取 `acquire_shared_reader`，可与写者或彼此真并行且仅能写 `.agents/task/review.md`；
   - 当被派发子会话进入终态或 `Reviewer` 调用 `request_changes` 时，引擎自动将结构化摘要或纠偏意见路由回 `Implementer` 返工，并在单飞锁 `(task_id, RoleSlot::Orchestrator)` 保护下无状态 `--resume` / `session/load` 唤醒 `Orchestrator` 推进下一步。
3. **`propose_agents_md_sync` 受控 Diff 审批落盘**：当 `Orchestrator` 或 `Implementer` 经 `rmcp` 提议沉淀长期规则至仓库根 `AGENTS.md` 时，宿主机记录文件基线 `BLAKE3` 并生成 Unified Diff 确认卡等待人工批准（`ClientCommand::DecideAgentsMdSync`）；批准时原子复核基线防覆盖用户手改，落盘后自动同步刷新 `LineageBridge` 规则锚点。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（单执行器模式无团队绑定）** | 当前任务未绑定 `TeamTemplate` | 打开右栏「团队与监督」Tab 时由 `<EmptyState />` 呈现温和说明与跳转新建任务/模板设置引导 | `当前任务运行在 1v1 单执行器模式，新建任务时选择 5 角色团队模板即可启用多角色协作` | 点击 `[管理团队模板]` 或新建团队任务 |
| **2. `Loading`（加载模板或提交派发/规则裁决）** | 首载模板列表或提交 `UpsertTeamTemplate` / `DecideAgentsMdSync` | 本地缓存 `< 2 ms` 直出；写提交走 `0–150 ms` 静默锁 / `150 ms–5 s` 行内阶段文案 / `> 5 s` 双逃生舱 | `正在保存 5 角色团队模板…` / `正在校验基线并写入 AGENTS.md…` | 同步最新模板与拓扑快照 |
| **3. `Ready`（多角色协同就绪）** | 任务绑定模板且各槽位/子任务状态实时投影，或收到未决 `AgentsMdSyncProposed` | 右栏「团队与监督」Tab 展示 5 角色卡片、实时解析三元组（`translate="no"`）、`空闲 · 0 驻留进程` / `共享只读并行` / `等待写租约` `<Badge />` 与 `tabular-nums` 统计；待决 `AgentsMdSyncCard` **永不自动折叠（`CS-05`）**，滚出视口时联动 `--z-hud` 吸顶待确认规则横幅 | `Orchestrator · 空闲（0 驻留进程）` / `Implementer · 持有独占写租约` / `Reviewer · 强制只读并行审查` / `待确认仓库根 AGENTS.md 规则同步` | 实时随事件刷新、展开 `review.md` 或裁决 `AGENTS.md` Diff 卡 |
| **4. `Optimistic / Streaming`（子任务并发派发与返工中）** | 多个写子任务在单 Worktree 排队、`Reviewer` 触发 `request_changes` 返工，或用户上滚时新 `AgentsMdSyncProposed` 到达 | 拓扑列表行内呈现 `等待写租约（队列第 2 位）` 徽标与 `已打回返工 1 次` 计数（`tabular-nums`）；展开 `review.md` 标记 `userToggled = true` 永不自动合拢；用户上滚 `>= 32 px` 收到新 `AgentsMdSyncProposed` **绝不强拽视口**，仅联动 `--z-hud` 吸顶待确认规则横幅 | `等待单 Worktree 独占写租约释放后自动串行接力…` / `Reviewer 提出 2 项审查修改意见，已自动发回 Implementer 返工` | 写租约释放顺次执行或审查通过 |
| **5. `Offline-Queued`** | 宿主机离线时保存/删除自定义团队模板（`UpsertTeamTemplate` / `DeleteTeamTemplate`）或批准/拒绝 `AGENTS.md` Diff 卡（`DecideAgentsMdSync`） | 经 `S-05` 加密入 `Sealed Offline Mailbox` 排队，卡片/设置区展示离线 `<Badge />` 与 `[撤回]` | `宿主机离线，团队模板或 AGENTS.md 变更指令已加密暂存至离线信箱` + `[撤回]` | 宿主机上线幂等执行（陈旧/终态经 `offline_guard.rs` 跳过）或点击 `[撤回]` |
| **6. `Error-Recoverable`** | 保存非法模板（`INVALID_TEAM_TEMPLATE`）、删除内置模板（`BUILTIN_TEMPLATE_IMMUTABLE`）或 `AGENTS.md` 已被外部修改（`AGENTS_MD_BASELINE_CONFLICT`） | 浮层/卡片呈现 `<ErrorBanner stacked />`（三要素），无损保留全部表单编辑内容 | `仓库根 AGENTS.md 在审批期间已被外部修改，已中止覆写以防丢改` + `[同步最新状态]` | 刷新最新 Diff 或修正模板后重试 |
| **7. `Guarded / Disabled`** | 模板编辑中 `Reviewer` / `Supervisor` 权限选择框、内置模板删除按钮，或 `200 ms` 预检失败（空模板名/缺少必需核心槽位） | 对应控件置 `<Button disabledReason="..." />` / 只读锁定态 | `审查者与监督者槽位受架构安全约束强制只读，不可授予写权限` / `内置旗舰模板不可删除，可复制新建自定义模板` | 填写合法模板名或新建自定义模板 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `团队模板` 设置分页 / `管理团队模板` (`EmptyState` CTA) | `HostDoctorSettingsOverlay` / `TeamTopologyPanel` | 宿主机已配对 | 打开设置中心「团队模板」分页并调用 `ClientBridge::listTeamTemplates(hostId)` 加载宿主机 SSoT 模板列表 | `< 2 ms` 本地缓存直出，桌面焦点锁定、关闭归还触发器 | 失败保留上次缓存并呈 `<ErrorBanner />` |
| `新建自定义模板` / `复制为新模板` / `编辑模板` | 设置中心 → 团队模板列表 | 存在已加载模板（`编辑` 限可编辑模板） | 进入模板编辑表单（`<ResponsiveOverlay isDirty />`，`Reviewer`/`Supervisor` 锁定只读） | `< 16 ms` 预填表单并聚焦名称输入（移动端禁 `autoFocus`） | 脏表单关闭触发内联 `[继续编辑]` / `[放弃修改]` |
| `角色槽位主三元组 / channel_id 与角色备选链增删控件` | 设置中心 → 团队模板编辑区 | 已安装执行器目录可用；`Reviewer` 与 `Supervisor` 权限选择器强制只读锁定（`<Button disabledReason="..." />`） | 纯本地表单字段编辑并立即标记 `isDirty = true` 与运行 `200 ms` 预检 | `< 16 ms` 本地更新预览 | 脏表单关闭不丢角色配置草稿 |
| `保存团队模板` | 设置中心 → 团队模板编辑区 | `200 ms` 预检：模板名非空（`2..=64` 字符）、5 个标准槽位均绑定有效三元组、`Reviewer`/`Supervisor` 恒定 `read_only` | `sendCommand(hostId, UpsertTeamTemplate { template })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在保存 5 角色团队模板…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败保留编辑表单不丢字并呈 `<ErrorBanner />` |
| `删除自定义模板` | 设置中心 → 团队模板列表 | `is_builtin == false`；强制 `<Button armToConfirm />`（3s 复位） | `sendCommand(hostId, DeleteTeamTemplate { template_id })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在删除自定义团队模板…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败恢复列表项并呈 `<ErrorBanner />` |
| `选择团队模板` 下拉框 | `CreateTaskOverlay` | 存在可用模板 | 随 `ClientCommand::CreateTask { ..., team_template_id }` 提交 | `< 16 ms` 本地预览 5 角色绑定摘要 | 创建失败逐字保留任务标题与配置 |
| `团队与监督` 右栏 Tab / 移动分段 | 右栏检查器 / 移动任务顶部分段 | 当前选中任务 | 切换至 `TeamTopologyPanel` 渲染 5 角色矩阵与 `subtasks` 拓扑（`> 50` 项切 `<VirtualList />`） | `< 16 ms` 切换 | 无副作用 |
| `展开/收起 .agents/task/review.md 审查结论` | `TeamTopologyPanel` | 任务存在 `review.md` 审查产物 | 按需调用 `ClientBridge::readTaskArtifact(hostId, taskId, ".agents/task/review.md")` 并标记 `userToggled = true` 永不自动合拢 | `< 16 ms` 切换展开态；首次拉取走 `< 150 ms` 静默 / `150 ms–5 s` 行内加载 | 读取失败呈温和行内重试提示，不清空原拓扑视图 |
| `跳转至待确认 AGENTS.md 提案` | 吸顶待办提醒横幅（`--z-hud`） | `AgentsMdSyncCard` 已滚出可视视口 | 平滑滚动定位至流内 `AgentsMdSyncCard` 并高亮焦点（或原地点击批准） | `< 16 ms` 跳转 | 无副作用 |
| `批准写入 AGENTS.md` (`⌘↵`) / `拒绝更改` (`Esc`) | `AgentsMdSyncCard` / 吸顶待办提醒横幅 | 提案处于 `PendingApproval` 且任务非终态 | `sendCommand(hostId, DecideAgentsMdSync { task_id, proposal_id, approved })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在校验基线并写入 AGENTS.md…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 命中 `AGENTS_MD_BASELINE_CONFLICT` 绝不静默覆盖，呈 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 右栏 `380px`（`< 1100px` 自动退化为右侧抽屉）新增第 3 个 Tab「团队与监督」（所有行容器 `min-width: 0`，`.agents/task/review.md`、`AGENTS.md` 与长模板/模型名经 `<MiddleTruncate />` + `translate="no"` 展示，`> 50` 项 `subtasks` / `team_templates` 切 `<VirtualList />`）；模板编辑内嵌于设置 Modal（`<ResponsiveOverlay isDirty />`） | 任务详情页顶部分段胶囊新增「团队」分段（`min-width: 0` + `<VirtualList />`）；模板编辑与详情以 Bottom Sheet（`overscroll-behavior: contain`）呈现；`AGENTS.md` 确认卡底部双按钮 `>= 48px`（拒绝居左、批准居右） |
| **键盘 / 焦点 / 软键盘** | `<ResponsiveOverlay isDirty />` 打开捕获焦点、关闭精确归还触发按钮；模板名称与表单文本输入启用中文 IME 双守卫（`isComposingRef.current \|\| e.nativeEvent.isComposing \|\| e.keyCode === 229`）；`AgentsMdSyncCard` 获焦支持 `⌘↵` 批准 / `Esc` 拒绝或收起（绝不中断活跃 Turn）；Tab 列表支持方向键切换与 `:focus-visible` `2px` `--ring-focus` | 禁用 `autoFocus`；模板编辑输入框字号 `>= 16px`、贴合 `visualViewport` 避让安全区并启用 IME 双守卫；全热区 `>= 44×44px`；模型名与路径强制 `min-width: 0` + `<MiddleTruncate />` + `translate="no"` |
| **破坏性确认** | 删除非内置自定义团队模板强制 `Arm-to-Confirm`（3s 自动复位）；删除模板不影响已创建任务快照（已拷入 `tasks.team_template_json`） | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 模板编辑草稿按 `hostId` 隔离，未保存关闭必触发脏表单二次确认 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| `Orchestrator` 一次性并发 `dispatch` 两个 `Implementer` 写步骤（`step-2` 与 `step-3`）和一个 `Reviewer` 读步骤 | `WorktreeAccessLease` 保证仅 `step-2` 立即持有 `ExclusiveWriter`，`step-3` 自动入 `WaitingWriteLease` 队列串行等待零文件踩踏；同时 `Reviewer` 持有 `SharedReader` 真正并行运行，互不阻塞 |
| 桌面端与手机端同时打开同一 `AgentsMdSyncCard`，一端先点批准写入 | 宿主机单写事务幂等裁决并发射 `AgentsMdSyncDecided { approved: true, decided_by }`；另一端 `< 100 ms` 平滑收起按钮并显示 `已由桌面端批准写入 AGENTS.md`，零重复写入与零红框报错 |
| 某角色槽的主 `Harness` 在 `dispatch` 瞬间额度已达 `100%`（`Exhausted`） | 引擎自动依据该角色槽位绑定的 `fallback_triples` 与 `S-20` 同等价互通组实时解析健康 `ExecutorTriple` 拉起子会话，并在拓扑卡片如实展示实际生效三元组 |
| 宿主机离线期间入队的 `DecideAgentsMdSync` 在重连时目标任务已终态或提案已被他端决断 | `crates/cc-engine/src/offline_guard.rs` 分别命中 `OfflineSkipReason::TaskTerminal` 或 `OfflineSkipReason::AgentsMdSyncAlreadyDecided`，正常 ACK 销毁离线密文并发射 `OfflineCommandSkipped`，前端温和提示零重复覆写 |
| 桌面端正打开 `isDirty` 的自定义团队模板编辑器时，另一端修改或删除了同一 `template_id` | 绝不静默清空编辑中草稿：顶部呈现温和变更提示并保留未保存表单内容与 5 秒可复制摘要，支持另存为新自定义模板或放弃重读（严守 `CS-07`） |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `RoleSlotBinding { role: RoleSlot, primary_triple: ExecutorTriple, #[serde(default)] channel_id: Option<String>, #[serde(default)] fallback_triples: Vec<ExecutorTriple>, permission_level: PermissionLevel }`；
  - 新增 `TeamTemplateDto { template_id: String, name: String, bindings: Vec<RoleSlotBinding>, #[serde(default)] is_builtin: bool, updated_at_ms: i64 }`；
  - 新增 `RoleSessionRuntimeSummary { role: RoleSlot, resolved_triple: ExecutorTriple, permission_level: PermissionLevel, active_process: bool, waiting_write_lease: bool, #[serde(default)] context_usage_pct: f32, updated_at_ms: i64 }`；
  - 新增 `SubtaskDispatchSummary { subtask_id: String, #[serde(default)] step_no: Option<u32>, role: RoleSlot, resolved_triple: ExecutorTriple, lease_kind: String, status: PlanStepStatus, #[serde(default)] rework_count: u32, #[serde(default)] summary: Option<String>, updated_at_ms: i64 }`；
  - 新增 `AgentsMdSyncProposalDto { proposal_id: String, task_id: String, proposed_by: RoleSlot, rationale: String, baseline_blake3: String, unified_diff: String, proposed_content: String, status: PlanDecisionStatus, #[serde(default)] decided_by: Option<String>, created_at_ms: i64 }`；
  - 新增 `TaskTeamTopologySnapshot { template_id: String, template_name: String, roles: Vec<RoleSessionRuntimeSummary>, #[serde(default)] subtasks: Vec<SubtaskDispatchSummary>, #[serde(default)] agents_md_proposals: Vec<AgentsMdSyncProposalDto> }`；
  - `TaskDetail`（已在 `S-23` 放宽为 `PartialEq` 兼容 `f32`）以 `#[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)]` 增量补齐 `team_topology: Option<Box<TaskTeamTopologySnapshot>>`；
  - `ClientCommand` 新增 `UpsertTeamTemplate { template: TeamTemplateDto }`、`DeleteTeamTemplate { template_id: String }`、`DecideAgentsMdSync { task_id: String, proposal_id: String, approved: bool }`；`OfflineSkipReason` 新增 `AgentsMdSyncAlreadyDecided`（自动 `ts-rs` 导出并补齐 `apps/client/src/features/connection/routeFormatting.ts::formatOfflineSkipReason` 映射），`crates/cc-engine/src/offline_guard.rs` 的 `CausalityWorldSnapshot::from_host_store` 水合已决提案集合以执行 `TaskTerminal` / `AgentsMdSyncAlreadyDecided` 离线前置校验；
  - `DomainEvent` 新增 `TeamTemplatesUpdated { templates: Vec<TeamTemplateDto> }`、`TeamTopologyUpdated { topology: Box<TaskTeamTopologySnapshot> }`、`AgentsMdSyncProposed { proposal: Box<AgentsMdSyncProposalDto> }`、`AgentsMdSyncDecided { proposal_id: String, approved: bool, #[serde(default)] decided_by: Option<String> }`；**所有出站 `TeamTemplateDto.name`、`TaskTeamTopologySnapshot.template_name`、`SubtaskDispatchSummary.summary`、`AgentsMdSyncProposalDto { rationale, unified_diff, proposed_content }` 与 `.agents/task/review.md` 文本强制经 `SecretRedactor` 脱敏（`CS-10`）**；
  - `ClientBridge` 新增只读方法 `listTeamTemplates(hostId: string): Promise<TeamTemplateDto[]>`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，直接启用 `0001_host_init.sql` 已冻结的 `team_templates` 表（第 34–40 行）、`tasks.team_template_json`（第 67 行，增量扩展 `S-24` 引入的 `StoredTaskOrchestrationState` 统一包装结构：读写合并保留既有 `active_plan` 并增补 `template`、`subtasks`、`agents_md_proposals`）与 `sessions(task_id, role_slot)`（第 79–97 行）；桌面 `SqliteClientReplicaStore` 经 `replica_events` 投影 `TeamTemplatesUpdated` / `TeamTopologyUpdated` / `AgentsMdSyncProposed` 实现 `< 2 ms` 缓存直出。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `INVALID_TEAM_TEMPLATE` | 模板名称非法、缺少核心角色或尝试为 `Reviewer`/`Supervisor` 授予写权限 | `团队模板配置无效：审查者与监督者槽位必须保持只读` | `[定位错误字段]` |
| `BUILTIN_TEMPLATE_IMMUTABLE` | 尝试删除内置默认 5 角色模板 | `内置旗舰 5 角色模板不可删除，可基于其新建自定义模板` | `[复制为新模板]` |
| `AGENTS_MD_BASELINE_CONFLICT` | 批准写入前仓库根 `AGENTS.md` 磁盘哈希已相对提案基线发生变化 | `仓库根 AGENTS.md 在审批期间已被修改，已中止覆写以防丢失改动` | `[同步最新状态]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-25-five-role-decoupled-dispatch-and-write-lease`：在统一设置中心新建自定义 5 角色模板（角色绑定不同 Harness）→ 新建任务套用模板 → `Orchestrator` 并发 `dispatch` 2 个 `Implementer` 写步骤 + 1 个 `Reviewer` 读步骤，验证单 Worktree `1 写 N 读`（后到写步骤入 `WaitingWriteLease` 串行、读步骤真并行）与 `Orchestrator` 等待期间 `0` 驻留进程、子任务终态后无状态唤醒；
- [x] `scenario-25-reviewer-request-changes-and-readonly-lock`：验证即使父任务为 `full_auto`，`Reviewer` 仍被硬锁为 `read_only`（企图写源码被拦截，写 `.agents/task/review.md` 与调 `request_changes` 自动触发 `Implementer` 返工，右栏「团队与监督」Tab 展示返工计数与 `review.md` 脱敏展开）；
- [x] `scenario-25-agents-md-diff-proposal-approve-reject`：`Orchestrator` 调用 `propose_agents_md_sync` 弹出 Diff 确认卡（验证未批准前仓库根 `AGENTS.md` 字节未变）→ 验证外部改动触发 `AGENTS_MD_BASELINE_CONFLICT` 保护，无冲突批准后原子落盘并刷新 `LineageBridge`。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 5 角色解耦解析、额度耗尽自动切换角色备选、`FD-5` `1 写 N 读` 并发排队、`Reviewer`/`Supervisor` 硬只读锁、`Orchestrator` 空闲 0 进程与单飞唤醒、`AGENTS.md` 基线冲突保护）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`、`AGENTS.md` 确认卡主钮 `>= 48px`（拒左放右）
  - [x] 验证设置中心团队模板分页、新建任务模板选择器、右栏「团队与监督」Tab 拓扑与 `AGENTS.md` Diff 卡全部闭环，且 0% `S-26` 监督告警 / `S-27` 设计稿 Tab / `S-28` Cron / `M4` 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`265916e`
- **Spec Reviewer（对照本规格卡）**：`PASS (0 defects, R6 — 5-role decoupled templates SSoT, FD-5 synchronous FIFO 1W+NR lease, Reviewer/Supervisor ReadOnly lock + request_changes + ChangesRequested, 0-idle Orchestrator Single-Flight wakeup, AGENTS.md baseline-checked atomic apply + LineageBridge refresh + offline guard, live-bridge offline mailbox & sas_confirmed/CreateTaskOverlay hydration)`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS (0 violations, R6 — CS-01..CS-12, 0 check-ui-standards violations, 0 clippy warnings, WASM gzip-9 = 364,447 B < 409,600 B, ZERO_BANNED_CRATES_PASS, ZERO_PROD_LEAK_PASS, 0 SQLite migrations)`
- **视觉截图抽检结论（4 象限）**：`PASS — Desktop 1440×900 Dark/Light & iOS 390×844 Dark/Light @2x High-Res Visual Audit (12 screenshots: Team Templates Settings, Team Topology & review.md, AGENTS.md Diff Card + floating --z-hud StickyAgentsMdBanner; zero clipping/overflow, zero future stubs)`
- **签收方式**：`Auto-Signed-Off (/goal unattended progression)`
