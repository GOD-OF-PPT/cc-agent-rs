# 微切片规格卡：`S-24 · 本地零绕路 rmcp 3.16 作用域隔离服务（mcp-stdio --task <id>）与 submit_plan 4 步 DAG 计划确认/批注卡`

- **切片编号**：`S-24`
- **覆盖主流场景（`UC`）**：`UC-13`（编排篇上半场：宿主机本地零公网绕路 `rmcp 3.16.0` Server、`cc-daemon mcp-stdio --task <id> --role <role>` 按连接强绑定 `(task_id, role_slot)` 作用域与 `submit_plan` 4 步有向无环图 DAG 计划确认/修订批注卡，闭环 **`SR-09`** `P99 < 1 ms` & 跨任务越权 `100%` 拒绝，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/domain-spec.md](../domain-spec.md) §5.2）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `CS-10`, `SR-09`, `domain-spec.md` §5.2（本地 MCP 100% 运行于宿主机本地 IPC，**零公网/Relay 流量**；每个 `mcp-stdio` 连接在握手层强绑定唯一 `(bound_task_id, bound_role_slot)`，任何跨 `task_id` 请求或越出 `RoleSlot` 矩阵的调用**必须 `100%` 拒绝**；`read_artifact` / `write_artifact` 严格限定在当前 Task `.agents/task/` 相对路径内，拒绝 `..`、绝对路径与符号链接逃逸，且出站必经 `SecretRedactor` 脱敏；本切片先交付 `submit_plan`、`get_task_status`、`read_artifact`、`write_artifact` 四项基础本地 MCP 工具及流内/吸顶 DAG 计划确认卡，严禁提前渲染 `S-25` 右栏「团队与监督」Tab 或新建任务团队模板选择器、`S-26` 置顶监督升级告警条、`S-27` 右栏「设计稿」Tab 或 `S-28` 定时自动化面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单；**闭环 `SR-09`**）
- **所属里程碑**：`M3`（2/6，闭环 **`SR-09`**）
- **前置依赖切片**：`S-13`, `S-23`
- **状态**：`Signed-Off`（`M3 2/6` · Auto `/goal` · 闭环 **`SR-09`**）
- **预计代码增量**：`~1,250 LoC`（`crates/cc-engine/src/{mcp_server.rs,plan_manager.rs}`、`bins/cc-daemon/src/main.rs`、`apps/client/src/features/plans/`、`apps/client/e2e/s24-local-rmcp-plan-dag.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-adapters/src/{harness.rs,claude.rs,codex.rs,agy_acp.rs,droid_acp.rs,mock.rs}`、`crates/cc-engine/Cargo.toml`、`crates/cc-engine/src/{mcp_server.rs,plan_manager.rs,stream_pump.rs,offline_guard.rs}`、`bins/cc-daemon/src/main.rs`、`apps/client/src/bridge/`、`apps/client/src/features/{plans,stream,approvals}/`、`apps/client/e2e/s24-local-rmcp-plan-dag.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **流内锚定「DAG 计划确认卡（`PlanApprovalCard`）」**（遵循 `docs/ui-design-spec.md` §5.2 “3 秒决策”与 `CS-05` 永不自动折叠铁律）：展示编排者经 `submit_plan` 提交的多步 DAG（如 4 步开发/审查计划），每步清晰呈现 `step_no`（`tabular-nums`）、`title`、目标 `RoleSlot` 微徽标、`goal`、`depends_on[]` 拓扑前置依赖徽标及可选 `design_artifact_id`（`<MiddleTruncate />` + `translate="no"`）；底部操作栏提供 **`[附修改意见退回重排]`**（左，展开 IME 双守卫批注输入框，按 `hostId + taskId + planId` 持久隔离草稿，桌面 `Esc` / 移动端 `>= 48px`）与 **`[批准计划并执行]`**（右，桌面 `⌘↵` / 移动端 `>= 48px`，严格遵循 **拒绝居左、放行居右** `CS-06`）；
  - **上滚吸顶待确认计划横幅（与 `StickyApprovalBanner` 统一接入 `--z-hud` 槽位）**：当待决 `PlanApprovalCard` 滚出可视视口时，Composer 上方自动吸顶高对比紧凑待办提醒条（支持点击直跳定位或原地一键批准）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：右栏「团队与监督」Tab、设置中心「团队模板」分页与新建任务团队模板选择器（`S-25`）、监督者三触发器巡检与置顶升级告警条（`S-26`）、右栏「设计稿」Tab（`S-27`）、定时自动化 Cron 面板（`S-28`）、多主机统一收件箱与 7 列看板（`S-29`–`S-30`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **宿主机本地零绕路 `rmcp 3.16.0` 服务与 `cc-daemon mcp-stdio` 桥接（`SR-09`）**：宿主机 `HostEngine` 为每个活跃任务启动按 `(task_id, role_slot)` 强作用域隔离的本地 IPC MCP 端点（Unix `0600` 权限 UDS Socket `mcp-<task_id>.sock`；Windows 11 受限当前用户本地 Named Pipe / 回环令牌通道），并通过 `bins/cc-daemon` 新增子命令 `cc-daemon mcp-stdio --task <task_id> --role <role_slot> [--socket <path>]` 将标准 stdio MCP 桥接注入四大 `HarnessAdapter` 的 `TurnSpec`；任何跨任务或越权角色调用 100% 拒绝并返回 `SCOPE_DENIED` / `ROLE_DENIED`，并发 10×100 RPC 实测 `P99 < 3 ms`（目标 `< 1 ms`）。
2. **DAG 拓扑防环校验与四项基础编排工具闭环**：
   - **`submit_plan`（仅限 `Orchestrator`）**：强校验步骤非空、步骤号唯一、前置依赖均存在且**拓扑排序零有向环**（含环或非法引用立即返回结构化 MCP 错误要求编排者修正，绝不将死锁环图推送至客户端）；校验通过后原子落盘 `.agents/task/plan.json` 与 `tasks.team_template_json` 扩展状态，将任务置为 `TaskStatus::AwaitingApproval` 并广播 `DomainEvent::PlanSubmitted`；
   - **`get_task_status`（全角色可读）**：返回精简结构化 JSON（任务态、当前计划状态、Goal 棘轮进度、变更文件数与最近事件摘要，绝不倾倒巨量日志）；
   - **`read_artifact` / `write_artifact`（作用域路径 + 角色隔离）**：严格限定在 `.agents/task/` 相对路径内（经 `symlink_metadata` 拒绝 `..`、绝对路径与符号链接逃逸），`read_only` 角色（`Reviewer`/`Supervisor`）仅允许写入各自专属笔记文件，所有出站内容必经 `SecretRedactor` 脱敏。
3. **双端 3 秒决策计划确认、批注退回与多端并发/离线消解**：用户在桌面或 iPhone 审查 4 步 DAG 后可一键批准（`ClientCommand::DecidePlan { approved: true }`）恢复任务执行，或填写具体修订意见退回重排（`approved: false, feedback`），宿主机原子落库并广播 `DomainEvent::PlanDecided`；双端抢批 `< 100 ms` 平滑转为只读裁决结果条（保留正在输入的批注草稿只读摘要 5 秒），宿主机离线时支持加密入离线信箱排队、撤回及重连 `OfflineSkipReason::PlanAlreadyDecided` 陈旧指令安全跳过。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（暂无待确认计划）** | 普通 1v1 任务或编排者尚未调用 `submit_plan` | 工程流中不渲染空计划占位框，保持干净无气泡时间线 | `（无空占位，收到 PlanSubmitted 后原位锚定渲染）` | 编排者提交 `submit_plan` 自动锚定出现 |
| **2. `Loading`（首载/投影水合）** | 打开含计划的任务或重连同步 `PlanSubmitted` 历史投影 | 本地缓存 `< 2 ms` 直出零白屏；首次冷拉取于卡片槽位呈轻量行内阶段文案（不锁侧栏与滚动） | `正在加载待确认执行计划…` | 完整渲染 4 步 DAG 确认卡 |
| **3. `Ready`（待人工确认 4 步 DAG）** | 收到未决 `PlanSubmitted` 事件（`status == PendingApproval`） | 流内永久展开卡片（`CS-05` 永不自动折叠，左侧 `3px` `--accent-primary` 强调边、步骤序号 `tabular-nums`、角色 `<Badge />`、`depends_on` 依赖标签、`design_artifact_id` `<MiddleTruncate />` + `translate="no"`）+ 滚出视口时 Composer 顶部 `--z-hud` 吸顶提醒条 | `待确认执行计划 · 共 4 个步骤（点击批准或附意见退回）` | 点击 `[批准计划并执行]` 或 `[附修改意见退回重排]` |
| **4. `Optimistic / Streaming`（裁决提交中 / 流式到达与并发收敛）** | 点击 `[批准计划并执行]` / `[提交退回意见]` 提交中、用户上滚时新计划到达，或他端已完成 `DecidePlan` | 写提交严格走三段包络（`0–150 ms` 静默锁防连击 / `150 ms–5 s` 行内阶段文案不锁屏 / `> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]`）；用户上滚 `>= 32 px` 收到新 `PlanSubmitted` 时**绝不强拽视口**，仅联动 `--z-hud` 吸顶提醒条；收到 `PlanDecided` 后收敛为低噪只读已决摘要条（`userToggled` 免疫，他端抢批保留 5 秒可复制批注草稿） | `正在提交计划裁决并唤醒编排者…` / `已由 iPhone 批准计划并继续执行` / `已附修改意见退回编排者重排` | 收到 `PlanDecided` 转为已决策态、转入离线信箱或取消逐字还原草稿 |
| **5. `Offline-Queued`** | 宿主机离线时在桌面或手机点击批准或退回重排 | 指令经 `Sealed Offline Mailbox` 加密入队，卡片呈现离线排队徽标与 `[撤回]`；若上线时已被他端决策，触发 `OfflineCommandSkipped { reason: PlanAlreadyDecided }` 温和提示并退回草稿 | `宿主机离线，计划裁决已加密暂存至离线信箱` + `[撤回]` | 宿主机上线 ACK 消费或点击 `[撤回]` 恢复草稿 |
| **6. `Error-Recoverable`** | 计划重复裁决（`PLAN_ALREADY_DECIDED`）、DAG 载荷异常（`INVALID_PLAN_DAG`）或通信异常 | 卡片内呈现 `<ErrorBanner stacked />`（三要素），并无损保留用户已输入的修改批注草稿 | `该计划已由其他设备完成裁决，已同步最新状态` + `[同步最新状态]` | 点击同步刷新最新计划态或重试提交 |
| **7. `Guarded / Disabled`** | 退回重排模式下批注输入框为空（`200 ms` 预检拦截空理由），或任务已处于终态（`Completed`/`Cancelled`） | `[提交退回意见]` 置 `<Button disabledReason="..." />` | `请填写至少一句具体修改意见后再退回重排` / `已完结任务不可操作历史计划` | 输入有效修改意见后解锁提交 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `批准计划并执行` (`⌘↵`) | `PlanApprovalCard` / 吸顶提醒条 | 计划处于 `PendingApproval` 且任务非终态 | `sendCommand(hostId, DecidePlan { plan_id, approved: true, feedback: null })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在提交计划裁决并唤醒编排者…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败恢复按钮态并呈 `<ErrorBanner />` |
| `附修改意见退回重排` (`Esc` 展开/收起批注区) | `PlanApprovalCard` | 计划处于 `PendingApproval` | 展开/聚焦 IME 双守卫批注输入框（按 `hostId + taskId + planId` 持久化隔离草稿，移动端禁用 `autoFocus`） | `< 16 ms` 展开输入区 | 关闭不销毁未提交批注草稿 |
| `提交退回意见` | `PlanApprovalCard` 批注区 | `200 ms` 行内预检：裁剪空白后 `feedback.length >= 2` 且 `<= 4,000` 字符 | `sendCommand(hostId, DecidePlan { plan_id, approved: false, feedback })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在发送修订意见并要求编排者重排…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败或取消逐字保留 `feedback` 草稿并呈 `<ErrorBanner />` |
| `跳转至待确认计划` | 吸顶待办提醒横幅（`--z-hud`） | `PlanApprovalCard` 已滚出可视视口 | 平滑滚动定位至时间线中对应 `PlanApprovalCard` 并高亮焦点 | `< 16 ms` 跳转 | 无副作用 |
| `展开/收起已决计划详情` | 已决策 `PlanApprovalCard` | 计划已落定（`Approved` / `RevisionRequested`） | 本地状态切换并标记 `userToggled = true` 永不自动折叠 | `< 16 ms` 切换 | 无副作用 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 流内卡片最大行宽 `860px`（`min-width: 0`），DAG 步骤表紧凑展示依赖徽标与 `<MiddleTruncate />` + `translate="no"` `design_artifact_id`；操作栏右对齐并标示 `⌘↵` / `Esc` `<Kbd />` 键帽 | 单列步骤卡片清晰换行（`min-width: 0`）；底部并排两个 `>= 48px` 大热区按钮：**`[退回重排]` 居左、`[批准计划并执行]` 居右**（`CS-06`） |
| **键盘 / 焦点 / 软键盘** | 卡片获焦时 `⌘↵` 放行；全交互元素具备 `:focus-visible` `2px` `--ring-focus`；批注输入框启用中文 IME 双守卫（组字期按 `Enter` 绝不误发）；`Esc` 先收起批注区并将键盘焦点精确归还至 `[附修改意见退回重排]` 按钮，绝不中断后台 Turn | 禁用 `autoFocus`；批注框字号 `>= 16px` 贴合 `visualViewport` 避让安全区；全可点热区 `>= 44×44px` |
| **破坏性确认** | 批准或退回均非破坏性文件删除，退回前强制校验批注非空防误点空退回 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 批注草稿以 `hostId + taskId + planId` 键持久保存，切任务/重启零丢失零串台 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端用户正在编写退回修订批注，此时 iPhone 端点击了 `[批准计划并执行]` | 宿主机单写事务先受理 iPhone `DecidePlan` 并发射 `PlanDecided { approved: true, decided_by: "iPhone" }`；桌面端 `< 100 ms` 禁用按钮转为 `已由 iPhone 批准计划`，同时保留桌面未发批注的只读可复制摘要条 5 秒，绝不弹红框报错 |
| 客户端离线时将 `DecidePlan` 投入离线密文信箱，上线前该计划已被另一端决断 | 宿主机拉取离线信箱时经 `FD-6` 因果前置校验命中 `plan.status != PendingApproval`，正常 ACK 销毁密文并发射 `OfflineCommandSkipped { reason: PlanAlreadyDecided, restored_draft }`，客户端温和提示并退回批注草稿 |
| 编排者通过 `rmcp` `submit_plan` 提交了含环路（如 `1 -> 2 -> 1`）或跨任务 `task_id` 越权调用 | 本地 `rmcp` 服务端在毫秒内直接向该子进程返回 `is_error = true`（`INVALID_PLAN_DAG` / `SCOPE_DENIED`），0 脏事件写入 `event_log`，绝不将非法或跨任务数据泄露给客户端 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `PlanStepStatus`（`Pending` / `Dispatched` / `Running` / `Completed` / `ChangesRequested` / `Failed`）与 `PlanDecisionStatus`（`PendingApproval` / `Approved` / `RevisionRequested`）；
  - 新增 `PlanStepNode { step_no: u32, title: String, role: RoleSlot, goal: String, #[serde(default)] depends_on: Vec<u32>, #[serde(default)] design_artifact_id: Option<String>, #[serde(default)] status: PlanStepStatus }`；
  - 新增 `PlanDagSnapshot { plan_id: String, task_id: String, #[serde(default)] summary: Option<String>, steps: Vec<PlanStepNode>, status: PlanDecisionStatus, #[serde(default)] feedback: Option<String>, #[serde(default)] decided_by: Option<String>, created_at_ms: i64, #[serde(default)] decided_at_ms: Option<i64> }`；
  - `TaskDetail` 以 `#[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)]` 增量补齐 `active_plan: Option<Box<PlanDagSnapshot>>`；
  - `DomainEvent::PlanSubmitted` 保持 `steps_json` 为序列化 `Vec<PlanStepNode>` 以向后兼容，并以 `#[serde(default)]` 增量补齐 `summary: Option<String>` 与 `plan: Option<Box<PlanDagSnapshot>>`（确保桌面 `SqliteClientReplicaStore` 离线回放完整保留 `summary` 与计划元数据）；`DomainEvent::PlanDecided` 以 `#[serde(default)]` 增量补齐 `decided_by: Option<String>`；**所有出站 `PlanSubmitted`（`steps_json`、`summary`、`plan.steps[].{title,goal}`）与 `PlanDecided`（`feedback`）文本字段强制经 `SecretRedactor` 脱敏（`CS-10`）**；
  - 复用既有冻结契约：`ClientCommand::DecidePlan { plan_id, approved, feedback }`、`OfflineSkipReason::PlanAlreadyDecided`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**；在 `tasks.team_template_json` 列（`0001_host_init.sql` 第 67 行）引入统一向后兼容的可扩展包装结构 **`StoredTaskOrchestrationState { #[serde(default)] active_plan: Option<PlanDagSnapshot>, ... }`**（单写 Actor 读写合并严格保留同列兄弟字段，供 `S-25` 与 `S-26` 增量复用零碰撞），并同步落盘 `.agents/task/plan.json` 与权威 `event_log`（投影至桌面 `SqliteClientReplicaStore`）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `INVALID_PLAN_DAG` | 计划步骤为空、依赖编号不存在或存在有向环路 | `提交的执行计划存在循环依赖或步骤结构无效，已要求编排者重新整理` | `[同步最新状态]` |
| `PLAN_ALREADY_DECIDED` | 重复提交已由他端或离线信箱完成裁决的 `plan_id` | `该计划已由其他设备完成裁决，已同步最新状态` | `[同步最新状态]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-24-submit-plan-4step-dag-approve-and-revise`：编排者经本地 `rmcp` 提交 4 步 DAG 计划卡 → 验证流内渲染、上滚吸顶横幅跳转、IME 组字写修订意见退回重排（`PlanDecided { approved: false }`）→ 编排者提交修订版 4 步计划 → 一键批准（`PlanDecided { approved: true }`）恢复 `Running`；
- [x] `scenario-24-dual-device-plan-race-and-offline-skip`：桌面正在编辑修订批注时模拟 iPhone 抢先批准（验证 `< 100 ms` 平滑转为只读裁决条 + 5 秒可复制草稿条零红框报错），以及宿主机离线排队 `DecidePlan` 重连命中 `PlanAlreadyDecided` 温和跳过并退回草稿；
- [x] `scenario-24-sr09-rmcp-10x100-latency-and-scope-isolation`（Rust 性能与安全门禁，闭环 **`SR-09`**）：启动 10 个任务级隔离本地 `rmcp 3.16` UDS Server，10 路并发客户端 × 100 次合法调用（1,000 次 RPC）实测 **`P50 = 0.310 ms` / `P95 = 0.512 ms` / `P99 = 0.736 ms`（`< 1 ms`）**、公网流量 `0`，50 次跨任务越权 + 越权角色 + `..`/符号链接路径穿越 + 有环 DAG 攻击 `100%` 硬拒绝。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace -- --test-threads=2` 100% 通过（含 `SR-09` `10×100` `rmcp` 并发基准与隔离测试、live `MinimalTaskStreamPump` `TurnSpec.mcp_stdio` 注入与退回重排 `RoleSlot::Orchestrator` 唤醒、`cc-daemon mcp-stdio` CLI 与桥接、DAG 拓扑防环、`.agents/task/` 防穿越与脱敏、独立 `SqliteClientReplicaStore` 状态投影与离线 `PlanAlreadyDecided` 陈旧跳过）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 = 394,755 B < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，4/4 通过）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 卡片与吸顶横幅按钮 `>= 48px`（退回居左、批准居右）、批注框 `>= 16px`
  - [x] 验证 4 步 DAG 确认卡、吸顶联动、IME 防误发、双端抢批（含并发退回与离线队列竞态）消解及 0% `S-25`–`S-28`/`M4` 未来 UI 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`655f22b`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS (0 defects)` — `S-24 Spec Reviewer R4`（`2426f8ae-b527-4963-8d6f-fd38c5b52cee`；前序 R1–R2 共 11 项全部修复并复测闭环，R3/R4 连续 0 缺陷）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS (0 violations)` — `S-24 Standards Reviewer R4`（`21aa381f-7249-4dd1-a2dc-72112af3f7f3`；前序 R1–R3 共 7 项全部修复并复测闭环）
- **视觉截图抽检结论（4 象限）**：`PASS` — 高清逐图审阅全部 8 张 `@2x` 截图（`Desktop 1440×900` & `iOS 390×844` × `Dark`/`Light`）：4 步 DAG 卡片、非 Harness 语义角色微徽标、IME 批注区与聚焦环、悬浮 `--z-hud` 吸顶横幅（iOS `>= 48px` 完整无裁切、回底按钮 token 级避让零重叠）与零 `S-25`–`S-28` 残缺存根均通过验收。
- **自动签收记录**：Unattended `/goal` Auto-Sign-Off；闭环 **`SR-09`**（`P50 = 0.310 ms`, `P95 = 0.512 ms`, `P99 = 0.736 ms < 1 ms`, `50/50` 越权/环路/穿越攻击 100% 拒绝）。
