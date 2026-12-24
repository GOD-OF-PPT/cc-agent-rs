# 微切片规格卡：`S-23 · Goal Mode 2.0 自主闭环引擎（六控制原语、AC 不可篡改棘轮、独立 Verify Gate、75% 自动轮转、空转熔断与 32px 吸顶 HUD）`

- **切片编号**：`S-23`
- **覆盖主流场景（`UC`）**：`UC-12`（闭环黄金场景 **`GAS-01`**：主动停止海外 VPS `cc-relay` 并断开外网，在同机 / 局域网本地全闭环运行带 `GoalContract` 的夜间自主编码循环，经不可篡改 `Acceptance Ratchet`、宿主机独立 `Verify Gate`、安全点 `75%` 自动 `/handoff` 窗口轮转与空转熔断推进至 `UnderReview`，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/domain-spec.md](../domain-spec.md) §4.1–§4.2）
- **受控功能边界（Non-Goals 红线）**：`B-05`, `CS-10`, `domain-spec.md` §4.1–§4.2（宿主机运行 `verify_command` 必经第 0 层 `CommandSafetyGuard` 拦截高危关机/毁盘/PowerShell Base64 混淆命令，并绑定 `ProcessTreeGuard` 原子回收孙进程树；仅凭 Agent 文本输出 `completion_promise` **绝不放行完结**；任何在前序轮次已通过验收并置为 `locked == true` 的 AC 项，后续轮次一律禁止被 Agent 删除、篡改标题或重置为未锁定；本切片严禁提前渲染 `S-24` DAG 计划确认卡、`S-25` 右栏「团队与监督」Tab、设置中心「团队模板」分页与新建任务团队模板选择器、`S-26` 置顶监督升级告警条、`S-27` 右栏「设计稿」Tab 或 `S-28` 定时自动化 Cron 面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单；**闭环黄金场景 `GAS-01`**）
- **所属里程碑**：`M3`（1/6，闭环 **`GAS-01`**）
- **前置依赖切片**：`S-10`, `S-16`, `S-21`
- **状态**：`Signed-Off`（Unattended `/goal` Auto-Sign-Off · 闭环 `GAS-01`）
- **预计代码增量**：`~1,300 LoC`（`crates/cc-engine/src/{goal_engine.rs,stream_pump.rs,slash_catalog.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`apps/client/src/features/goal/`、`apps/client/e2e/s23-goal-ratchet-verify-hud.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/{goal_engine.rs,stream_pump.rs,slash_catalog.rs,offline_guard.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{goal,tasks,stream,composer}/`、`apps/client/e2e/s23-goal-ratchet-verify-hud.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **Composer `/` 斜杠菜单正式解锁 `/goal` 平台内置指令**（`slash_catalog.rs` 新增 `/goal`，选中即打开 `GoalContract` 配置/编辑浮层）与 **`TaskWorkspaceHeader` 紧凑 `[Goal 2.0]` 入口按钮**；
  - **`GoalContract` 配置与编辑浮层（`<ResponsiveOverlay isDirty />`）**：承接 **`[启用 Goal 2.0]`（`arm`）** 与 **`[保存契约调整]`（`update`）** 提交；支持编辑目标 `objective` 与动态增删验收标准 `acceptance_criteria[]`（文本输入强制启用中文 IME 双守卫；已 `locked == true` 的 AC 行在 `update` 编辑态置只读锁定并显露 `<Badge />` 锁标禁删改）、可选宿主机独立 `verify_command`（`spellCheck={false}` + `translate="no"`，`200 ms` 行内预检经第 0 层高危命令校验）、`max_iterations`（`1..=50`，默认 `10`）、`auto_rotate_context` 开关与 `context_rotate_percent`（`50%..=95%`，默认 `75%`）以及 `completion_promise`（`spellCheck={false}` + `translate="no"`，默认 `GOAL_CONTRACT_SATISFIED`）；存在未保存编辑时按 `Esc` 或点击遮罩触发内联 `[继续编辑]` / `[放弃修改]` 保护；
  - **会话顶栏 `32px` 紧凑吸顶棘轮 HUD（`--z-hud`，遵循 `docs/ui-design-spec.md` §5.3）**：仅在任务已挂载 `GoalContract` 时渲染，桌面与移动行容器均声明 `min-width: 0`，常驻单行展示 `● Goal 2.0 · AC 5/7 已锁定 · 第 3/10 轮 · 上下文 62%/75% · Verify 通过 ▾`（全部动态计数与百分比使用 `tabular-nums`，状态与棘轮/离线标识使用 `<Badge />`，`4px` 微型上下文进度条在接近轮转阈值时切换琥珀黄 `--status-warning`）；点击展开棘轮详情面板，展示 AC 验收清单（行内 `min-width: 0` + 锁定 `<Badge />`）、`.agents/task/goal.json` 与长验证命令（`<MiddleTruncate />` + `translate="no"`）、最近一次 `Verify Gate` 退出码与脱敏日志摘要（`--font-mono`），以及 **`[调整契约]`**（打开编辑浮层）、**`[暂停自动续跑]`（`pause`）** / **`[恢复续跑]`（`resume`）** / **`[立即运行 Verify Gate]`（`verify_now`）** / **`[终止 Goal 模式]`（`stop`，`Arm-to-Confirm` 3 秒复位）**，以及 `status == Stopped` 时的 **`[重新启用 Goal 2.0]`**；
  - **时间线 `GoalIterated` 轮次结算里程碑行**：每轮迭代展示轮次号、棘轮锁定进度（`tabular-nums`）、`Verify Gate` 退出码 `<Badge />`、安全点 `75%` 自动 `/handoff` 上下文轮转标记或连续空转/达上限熔断告警提示。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：流内 DAG 计划确认卡（`S-24`）、设置中心「团队模板」分页、创建任务团队模板选择器与右栏「团队与监督」Tab（`S-25`）、置顶监督升级告警条（`S-26`）、右栏「设计稿」Tab（`S-27`）、定时自动化 Cron 面板（`S-28`）、多主机统一收件箱与 7 列全局看板（`S-29`–`S-30`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **`GoalContract` 六大控制原语与零迁移持久化（`ClientCommand::ControlGoal`）**：用户在桌面或 iPhone 通过 `/goal` 或任务顶栏 `[Goal 2.0]` 为任务挂载 `GoalContract`，宿主机执行静态合法性与第 0 层 `CommandSafetyGuard` 校验后，在单事务内持久化至 `tasks.goal_contract_json` 并同步写入受控资产 `.agents/task/goal.json`（严格执行 `symlink_metadata` 路径防逃逸检查），完整支持 `arm` / `update` / `pause` / `resume` / `stop` / `verify_now` 六大控制动作。
2. **`Acceptance Ratchet` 不可篡改锁与宿主机独立 `Verify Gate`**：每轮 Turn 结算时，宿主机引擎读取工作区 `.agents/task/goal.json` 并按棘轮规则与数据库权威快照合并——任何前序轮次已置为 `locked == true` 的 AC 严禁被删除、篡改描述或重置为未锁定（检出篡改立即恢复锁定定义并注入 `GOAL_RATCHET_VIOLATION` 纠偏）；随后绝不轻信 Agent 自报 `completion_promise`，由宿主机在 Worktree 内独立运行 `verify_command`（经 `CommandSafetyGuard` + `ProcessTreeGuard` 原子回收 + `SecretRedactor` 脱敏截取末尾 `8 KiB`）：仅当 `(verify_command.is_none() || exit_code == Some(0)) && all_acs_passed` 时推进任务至 `TaskStatus::UnderReview` 并结束循环，否则自动拼装脱敏失败日志与未通过 AC 清单唤醒下一轮执行。
3. **安全点 `75%` 自动 `/handoff` 上下文轮转、空转熔断与断外网全本地闭环（`GAS-01`）**：若某轮结算安全点（`active_turn.is_none() && pending_approvals == 0`）检测到 `context_usage_pct >= context_rotate_percent`（默认 `75%`）且 Goal 未完结，引擎复用 `S-21` `/handoff` 管线在同 Harness 开启干净上下文窗口并携带 `goal.json` 棘轮状态与最新 Diff 无缝续跑（发射 `GoalIterated { rotated: true }`）；若触达 `max_iterations` 或连续 `3` 轮既无 Worktree 文件 `BLAKE3` 变化、又无新增通过 AC 且 `Verify Gate` 同一退出码重复失败，自动触发熔断将 Goal 置为 `CircuitBroken`（`TaskStatus::PausedStandby`），防止夜间无限空烧订阅额度；全程 100% 宿主机本地驱动，关闭 VPS `cc-relay` 并断外网仍完整闭环 `GAS-01`。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（未挂载 Goal 契约）** | 当前任务尚未启用 Goal Mode 2.0 | 顶栏不占垂直空间渲染 HUD，仅展示紧凑 `[Goal 2.0]` 按钮；打开配置浮层无初始 AC 时由 `<EmptyState />` 引导添加首条验收标准 | `尚未为本任务挂载 Goal 2.0 自主闭环契约，定义验收标准与独立验证命令即可自动推进` | 填写目标与至少 1 条 AC 后点击 `[启用 Goal 2.0]` |
| **2. `Loading`（验证或上下文轮转中）** | 点击 `[立即运行 Verify Gate]` 或轮次结算自动执行验证/轮转 | `0–150 ms` 静默锁；`150 ms–5 s` 在 `32px` HUD 行内显示阶段文案（不锁侧栏与滚动）；`> 5 s` 浮现双逃生舱 | `正在宿主机独立运行 Verify Gate 验收命令…` / `上下文达 75%，正在安全点执行 /handoff 轮转…` | 渲染验证退出码、脱敏日志并推进下一轮或 `UnderReview` |
| **3. `Ready`（运行/已通过/已暂停就绪）** | `GoalStateSnapshot` 处于 `ArmedRunning` / `Paused` / `Completed` / `Stopped` | 会话顶栏常驻 `32px` 棘轮 HUD（`--z-hud`，`min-width: 0` + `tabular-nums` + `<Badge />` + `4px` 进度条），点击展开 AC 锁定清单、`<MiddleTruncate />` + `translate="no"` 路径/命令与控制钮 | `Goal 2.0 · AC 5/7 已锁定 · 第 3/10 轮 · 上下文 62%/75% · Verify 通过` / `Goal 2.0 已全部验收通过，等待审阅 Diff` | 暂停、调整契约、手工重验、重新启用或直接进入 `S-16` 建 PR 收尾 |
| **4. `Optimistic / Streaming`（多轮自主迭代中）** | Goal 处于 `ArmedRunning` 且在途 Turn 流式输出中 | 三段延迟包络保护全部控制按钮；时间线遵守 `< 32 px` 粘性追底与 `userToggled` 免疫；HUD 实时更新 `tabular-nums` 轮次与上下文占比及状态 `<Badge />` | `正在执行第 4/10 轮自主迭代…` / `已锁定 6/7 项 AC，正在自动进入下一轮修复剩余项…` | 轮次落定进入 `Verify Gate`，或点击 `[暂停自动续跑]` |
| **5. `Offline-Queued`** | 宿主机离线时提交 `ControlGoal` 指令（`arm` / `update` / `pause` / `resume` / `verify_now` / `stop`） | 遵循 `S-05` 加密入 `Sealed Offline Mailbox`，HUD 旁显露离线排队 `<Badge />` 与一键 `[撤回]`；`> 5 s` 无 ACK 同样支持转入离线信箱或取消恢复表单 | `宿主机离线，Goal 2.0 控制指令已加密暂存至离线信箱` | 宿主机上线幂等执行（终态任务经 `offline_guard.rs` 跳过退稿）或点击 `[撤回]` 恢复原草稿 |
| **6. `Error-Recoverable`** | `Verify Gate` 失败、连续空转/达上限熔断（`CircuitBroken`）、`INVALID_GOAL_CONTRACT` 或检测到 `GOAL_RATCHET_VIOLATION` | HUD 转警告/危险态，展开面板顶部及时间线呈现 `<ErrorBanner stacked />`（三要素：人话故障摘要 + 涉及 `Host` / `Harness` 标识（附退出码）+ 下一步一键恢复动作） | `连续 3 轮无有效进展，Goal 2.0 已自动熔断暂停以防空烧额度` + `[调整契约并恢复]` / `检测到已锁定 AC 被尝试篡改，棘轮锁已拦截并恢复原验收项` + `[立即运行 Verify Gate]` | 调整 AC/上限后点击 `[恢复续跑]`，或手改修复后点 `[立即运行 Verify Gate]` |
| **7. `Guarded / Disabled`** | 契约表单 `200 ms` 预检未通过（空目标、空 AC、非法阈值、`verify_command` 命中高危命令护栏），或任务处于终态（`Completed`/`Cancelled`） | 主按钮置为 `<Button disabledReason="..." />`，字段下方精确标红；已 `locked == true` 的 AC 行删除/编辑按钮置 `Guarded` | `请填写目标与至少 1 条验收标准后再启用` / `验证命令命中系统安全护栏，禁止保存` / `该 AC 已由前序轮次验收锁定，棘轮保护禁止删改` | 修正非法输入后解锁提交 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `Goal 2.0` 顶栏按钮 / `/goal` 斜杠指令 | `TaskWorkspaceHeader` / Composer | 非终态任务 | 打开 `<ResponsiveOverlay isDirty />` Goal 契约配置/编辑浮层 | `< 16 ms` 弹出，桌面捕获焦点、关闭归还触发器 | 脏表单按 `Esc` / 点遮罩触发内联 `[继续编辑]` / `[放弃修改]` |
| `调整契约` / `重新启用 Goal 2.0` | `32px` 棘轮 HUD 展开面板 | 已挂载 `GoalContract` 且非终态（`重新启用` 仅在 `status == Stopped` 时显露） | 打开预填充当前契约（含只读锁定 AC）的 `<ResponsiveOverlay isDirty />` 编辑/重新武装浮层 | `< 16 ms` 弹出，桌面焦点锁定、关闭归还至 HUD 触发按钮 | 脏表单按 `Esc` / 点遮罩触发内联 `[继续编辑]` / `[放弃修改]` |
| `添加验收标准` / `删除验收标准` | Goal 契约浮层（含 `<EmptyState />` 首条引导 CTA） | 删除仅允许未锁定项（`locked == false`；已 `locked == true` 的 AC 行置只读与 `<Button disabledReason="..." />`）；输入框启用中文 IME 双守卫 | 纯本地动态表单列表增删，立即标记 `isDirty = true` 并触发 `200 ms` 行内预检 | `< 16 ms` 本地响应 | 脏表单误关不丢已编辑 AC 项 |
| `自动上下文轮转开关 (auto_rotate_context)` | Goal 契约浮层 | 开启时 `200 ms` 预检 `context_rotate_percent ∈ [50, 95]` | 纯本地表单开关切换并标记 `isDirty = true`（随 `arm`/`update` 提交） | `< 16 ms` 切换并显示/禁用阈值输入 | 脏表单误关保留开关与阈值草稿 |
| `启用 Goal 2.0` (`arm`) | Goal 契约浮层 | `200 ms` 预检：`objective` 非空、`acceptance_criteria.length >= 1`、`max_iterations ∈ [1, 50]`、`context_rotate_percent ∈ [50, 95]`、`verify_command` 未命中第 0 层高危命令护栏 | `sendCommand(hostId, ControlGoal { task_id, action: { action: "arm", contract_json } })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在武装 Goal 2.0 棘轮契约…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败或取消逐字保留全部表单内容与 AC 草稿，并呈现 `<ErrorBanner />` |
| `保存契约调整` (`update`) | Goal 契约编辑浮层 | 同 `arm` 预检，且所有 `locked == true` 的历史 AC 保留原 `id` 与 `title` 不变 | `sendCommand(hostId, ControlGoal { task_id, action: { action: "update", contract_json } })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在更新 Goal 2.0 契约并同步 goal.json…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 命中 `GOAL_RATCHET_VIOLATION` 或校验错误保持浮层打开与草稿不丢，行内高亮冲突项 |
| `暂停自动续跑` (`pause`) | `32px` 棘轮 HUD 展开面板 | `goalState.status == "armed_running"` | `sendCommand(hostId, ControlGoal { task_id, action: { action: "pause" } })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在挂起 Goal 2.0 自动续跑…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；不强杀正在落定的原子操作，本轮结束后停止自动续跑 | 失败恢复原 HUD 按钮态并呈 `<ErrorBanner />` |
| `恢复续跑` (`resume`) | `32px` 棘轮 HUD 展开面板 | `goalState.status ∈ {"paused", "circuit_broken"}` | `sendCommand(hostId, ControlGoal { task_id, action: { action: "resume" } })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在恢复 Goal 2.0 自主闭环…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；重置连续空转计数器并触发下一轮校验/迭代 | 失败保持暂停态并呈 `<ErrorBanner />` |
| `立即运行 Verify Gate` (`verify_now`) | `32px` 棘轮 HUD 展开面板 | 已挂载 `GoalContract` 且未处于终态 | `sendCommand(hostId, ControlGoal { task_id, action: { action: "verify_now" } })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在宿主机独立运行 Verify Gate 验收命令…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；回显退出码与脱敏日志摘要 | 失败保留上次日志并呈 `<ErrorBanner />` |
| `终止 Goal 模式` (`stop`) | `32px` 棘轮 HUD 展开面板 | 已挂载且未处于 `stopped`；强制经 `<Button armToConfirm />` 二次武装（3 秒复位） | `sendCommand(hostId, ControlGoal { task_id, action: { action: "stop" } })` | `< 150 ms` 静默锁防连击；`150 ms–5 s` `正在终止 Goal 2.0 模式并保留普通会话…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；保留已有代码改动与事件历史 | 失败恢复原 Goal 状态并呈 `<ErrorBanner />` |
| `展开/收起棘轮详情` | `32px` 吸顶 HUD 栏 | 已挂载 `GoalContract` | 纯本地视口交互（标记 `userToggled = true` 免疫流式刷新自动收起） | `< 16 ms` 切换展开态 | 无副作用 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 顶栏固定 `32px` 单行 HUD（`--z-hud`，容器与子项均声明 `min-width: 0`）；契约配置以 `<ResponsiveOverlay desktopVariant="modal" isDirty />` 呈现；展开面板内联下展不挤占侧栏，长命令与 `.agents/task/goal.json` 路径经 `<MiddleTruncate />` + `translate="no"` 展示 | 顶栏紧凑 HUD（关键计数 `AC X/Y · 轮次 · 上下文%` 强制 `min-width: 0` + `tabular-nums`，点开 Bottom Sheet 查看完整 AC 清单与全部控制钮）；核心控制按钮高度 `>= 48px` |
| **键盘 / 焦点 / 软键盘** | `Esc` 栈顶关闭配置浮层（脏表单触发二次确认）绝不误中断正在自主迭代的 Turn；关闭后焦点精确归还触发按钮；`:focus-visible` `2px` 环；`objective` 与 `acceptance_criteria[]` 启用中文 IME 双守卫（`isComposingRef.current \|\| e.nativeEvent.isComposing \|\| e.keyCode === 229`）；`verify_command` 与 `completion_promise` 声明 `spellCheck={false}` + `translate="no"` | 禁用 `autoFocus`；所有输入框字号 `>= 16px` 贴合 `visualViewport` 并启用 IME 双守卫；全可点热区 `>= 44×44px` |
| **破坏性确认** | `终止 Goal 模式 (stop)` 强制 `Arm-to-Confirm`（3s 自动复位，`Esc` 取消），明确告知仅结束自动循环、不删除代码或事件历史与会话历史 | 同左，移动端底部确认按钮保持大热区防误触 |
| **草稿隔离与脏表单保护（`CS-07`）** | Goal 契约编辑表单按 `hostId + taskId` 持久隔离未保存草稿；`isDirty === true` 时误关触发 `[继续编辑]` / `[放弃修改]` | 同左，Bottom Sheet 下滑或点遮罩同样触发内联确认防误丢 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端正在运行第 4 轮 Goal 迭代时，用户在手机端点击 `[暂停自动续跑]` 或 `[调整契约]` | 宿主机单写 Actor 经 UUIDv7 `client_cmd_id` 顺序落库并广播 `GoalIterated`；两端 `32px` HUD 在 `< 100 ms` 内同步收敛为最新状态，绝不出现双端状态分裂 |
| Goal 第 5 轮结算时同时满足 `context_usage_pct >= 75%` 与用户刚提交了一笔 `pause` 或存在未决 `ApprovalCard` | 引擎在安全点严格检查 `status == ArmedRunning && active_turn.is_none() && pending_approvals == 0`：若已暂停或有未决审批，立即顺延上下文轮转直至恢复且安全点就绪，绝不并发拉起两路冲突会话 |
| 宿主机断外网（海外 VPS `cc-relay` 停机）期间，客户端处于离线态随后经同局域网重连 | 宿主机本地 Goal 2.0 迭代、棘轮锁定、`Verify Gate` 与 `75%` 自动 `/handoff` 100% 不受断外网影响照常运行；客户端重连后按 `(host_id, since_seq)` 单调追平全部 `GoalIterated` 事件与最新 `TaskDetail.goal_state` |
| 客户端离线时入队的 `ControlGoal` 在重连时目标任务已处于终态（`Completed`/`Cancelled`） | 宿主机 `crates/cc-engine/src/offline_guard.rs` 命中 `OfflineSkipReason::TaskTerminal`，正常 ACK 销毁离线密文并广播 `OfflineCommandSkipped { reason: TaskTerminal, restored_draft }`，前端温和提示并退回原契约草稿，绝不唤醒终态任务 |
| 桌面端正打开 `isDirty` 的 `GoalContract` 编辑浮层时，另一端提交了 `update`/`stop` 或一轮结算新锁定了 AC | 绝不静默清空用户未保存编辑：保留表单草稿，将新锁定 AC 增量标为只读锁定并在浮层顶部呈现温和远端变更提示与 5 秒可复制草稿摘要（供继续合并提交或放弃重读，严守 `CS-07`） |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `GoalRunStatus` 枚举（`ArmedRunning` / `Paused` / `CircuitBroken` / `Completed` / `Stopped`）；
  - 新增 `GoalAcceptanceCriterion { id: String, title: String, #[serde(default)] passes: bool, #[serde(default)] evidence: String, #[serde(default)] locked: bool }`；
  - 新增 `GoalContractDto { objective: String, acceptance_criteria: Vec<GoalAcceptanceCriterion>, #[serde(default)] verify_command: Option<String>, max_iterations: u32, #[serde(default)] auto_rotate_context: bool, context_rotate_percent: u8, #[serde(default)] completion_promise: String }`；
  - 新增 `GoalStateSnapshot { contract: GoalContractDto, status: GoalRunStatus, current_iteration: u32, #[serde(default)] context_usage_pct: f32, #[serde(default)] last_verify_exit_code: Option<i32>, #[serde(default)] last_verify_output_excerpt: Option<String>, #[serde(default)] consecutive_stalled_turns: u32, #[serde(default)] status_reason: Option<String> }`；
  - `TaskDetail` 放宽 Rust derive 为 `#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]`（移除 `Eq`，与 `DomainEvent` 及 `QuotaSnapshotDto` 一致、线缆与 TS 契约零变更）以承载 `context_usage_pct: f32`，并以 `#[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)]` 增量补齐 `goal_state: Option<Box<GoalStateSnapshot>>`；
  - `DomainEvent::GoalIterated` 以 `#[serde(default)]` 增量补齐 `verify_output_excerpt: Option<String>`、`goal_state: Option<Box<GoalStateSnapshot>>`、`circuit_broken: bool`（**所有出站文本字段——含 `verify_output_excerpt`、`GoalStateSnapshot.{last_verify_output_excerpt, status_reason}`、`GoalContractDto.{objective, verify_command}` 与 `GoalAcceptanceCriterion.{title, evidence}`——均强制经 `SecretRedactor` 脱敏，`CS-10`**）；
  - `crates/cc-engine/src/offline_guard.rs` 注册 `ClientCommand::ControlGoal` 终态前置校验（`OfflineSkipReason::TaskTerminal`）；
  - 复用既有冻结契约：`ClientCommand::ControlGoal { task_id, action: GoalControlAction }`（覆盖 `Arm` / `Update` / `Pause` / `Resume` / `Stop` / `VerifyNow`）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，直接启用 `0001_host_init.sql` 第 69 行已冻结的 `tasks.goal_contract_json` 持久化 `GoalStateSnapshot`，并在 Worktree 同步维护 `.agents/task/goal.json`（与桌面 `SqliteClientReplicaStore` 零漂移投影同步）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `INVALID_GOAL_CONTRACT` | 目标或 AC 为空、轮次/轮转阈值越界，或 `verify_command` 命中高危系统命令护栏 | `Goal 2.0 契约参数无效或验证命令未通过安全校验，请检查标注字段` | `[定位错误字段]` |
| `GOAL_RATCHET_VIOLATION` | 试图删除、篡改描述或解锁已由前序轮次验收通过的 `locked` 验收项 | `检测到已锁定验收项被尝试篡改，棘轮保护已拦截并维持原锁定标准` | `[查看锁定清单]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-23-gas01-offline-goal-ratchet-and-rotation`（**闭环 `GAS-01`**）：模拟停用 VPS `cc-relay` 并断外网纯本地/局域网模式，通过 `/goal` 挂载含 3 条 AC 与独立 `verify_command` 的 `GoalContract` → 第 1 轮通过 2 条 AC 自动锁定棘轮、Verify 失败自动续跑 → 第 2 轮上下文达 `78% >= 75%` 在安全点自动执行 `/handoff` 轮转新窗口并完整保留已锁 AC → 第 3 轮 Verify 退出码 `0` 且 3/3 AC 全过，自动推进至 `UnderReview`；
- [x] `scenario-23-ratchet-tamper-and-stall-breaker`：注入恶意/幻觉 Agent 在 `.agents/task/goal.json` 中尝试删改已锁定 AC（断言硬拦截触发 `GOAL_RATCHET_VIOLATION` 并维持原 AC 锁定不降级），随后注入连续 3 轮零文件改动与同一非零退出码（断言自动熔断进入 `CircuitBroken` 并呈现 `<ErrorBanner />` 一键恢复）；
- [x] `scenario-23-six-controls-and-offline-queue`：验证 `arm` / `update` / `pause` / `resume` / `verify_now` / `stop`（`Arm-to-Confirm`）全部 6 个控制原语、`200 ms` 表单预检、`isDirty` 防误关、宿主机离线排队与撤回及双端并发同步。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace -- --test-threads=2` 100% 通过（`goal_engine` 4/4、`s23_goal_ratchet_verify_hud` 4/4、`s06_scenario_replay_and_stream` 4/4、`cc-protocol` 100/100，含 `GAS-01` 零外网闭环、AC 棘轮防篡改、独立 `Verify Gate` + `CommandSafetyGuard` / `ProcessTreeGuard` + 脱敏先于 8 KiB 截断、`75%` 自动 `/handoff` 轮转、连续 3 轮空转熔断与 `goal.json` 符号链接防逃逸测试）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `node apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `tsc --noEmit`（0 错误）+ `vitest`（23/23 文件、139/139 用例全绿）+ `ts-rs` 零漂移 + `cc-client-wasm` `389,021 B` `gzip -9 < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，`e2e/s23-goal-ratchet-verify-hud.spec.ts` `4/4` 全绿）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`（主操作钮 `>= 48px`）、输入字号 `>= 16px`
  - [x] 验证 `32px` 吸顶棘轮 HUD、`/goal` 解锁、`GoalContract` 脏表单保护、`Arm-to-Confirm` 终止、折叠态与时间线 `<ErrorBanner stacked />` 及 0% `S-24`–`S-28`/`M4` 未来 UI 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`eb9844a`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（0 defects · R4 Conversation `7b93a8ad-263a-4f5d-8c02-1b0035d2aa13`；前序 R1 `b7f294b8` 9 缺陷、R2 `d075496d` 3 缺陷均已闭环，R3 `86e4c90e` & R4 `7b93a8ad` 连续双轮 0 缺陷通过）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（0 violations · R4 Conversation `2649e345-2a31-4885-bd3e-979c0c005a2d`；前序 R1 `f6cd9a95` 8 违规、R2 `624cc8bd` 5 违规、R3 `a46f858e` 1 违规均已清零）
- **视觉截图抽检结论（4 象限）**：`PASS`（`@2x` 高分实检全部 8 张四象限截图 `s23-goal-contract-and-ratchet-hud-{desktop,ios}-{dark,light}.png` 与 `s23-gas01-rotation-and-circuit-breaker-{desktop,ios}-{dark,light}.png`：明暗对比清晰、HUD 32px 单行零截断、右对齐折叠箭头、`scaleX()` 合成层进度条、桌面展开面板 `<= 34vh` 不遮挡流与输入框、时间线与折叠态 `<ErrorBanner stacked />` 三要素完整、iOS Bottom Sheet 按钮 `>= 48px`、零未来切片桩 UI）
- **自动签收说明（`/goal`）**：按用户授权的无人值守 `/goal` 流程于 `2026-12-24` 自动签收并推进 `S-24`。
