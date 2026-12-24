# 微切片规格卡：`S-28 · 宿主机本地 Cron 定时自动化独立面板（croner 引擎、创建/编辑/启停/立即试跑/历史跳转）与关机错过窗口零雪崩补偿`

- **切片编号**：`S-28`
- **覆盖主流场景（`UC`）**：`UC-15`（在独立「定时自动化（Cron）」抽屉/面板中按 `Project` 创建、编辑、启停、立即试跑或删除宿主机本地 `CronJob`，支持标准 5 段 Cron 表达式、一次性 `run_at`、`max_runs` 上限与执行历史一键跳转生成的 `Task`，宿主机关机或休眠错过窗口恢复开机后按 `queue(合并补跑 1 次)` / `skip` / `run_once` 确定性补偿零雪崩，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/domain-spec.md](../domain-spec.md) §7.3）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-07`, `CS-10`, `domain-spec.md` §7.3（100% 运行在宿主机本地纯 Rust 零 `cmake` `croner 5.1.2` 引擎，**零云端定时服务依赖**；关机/休眠错过 `N` 次（无论 `2` 次还是 `100` 次）后开机，`queue` 策略**必须严格合并为仅补跑 `1` 次**，严禁按错过次数雪崩式连发耗尽订阅额度；定时派发的 `Task` 强制服从第 0 层 `CommandSafetyGuard`、项目 `max_concurrent` 并发槽与 `main_dir` 互斥守卫；本切片为 **`M3` 里程碑收官节点（6/6）**，严禁提前渲染 `M4` 的跨宿主机统一待办收件箱、跨机 7 列全局看板、全局额度大盘、归档/Worktree GC 面板或 `⌘/Ctrl+K` 全局检索面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单；**`M3` 里程碑收官总签收节点**）
- **所属里程碑**：`M3`（6/6，闭环 **关机补偿零雪崩** 与 **`M3` 6/6 里程碑收官**）
- **前置依赖切片**：`S-08`, `S-09`, `S-10`, `S-23`, `S-25`
- **状态**：`✅ Signed-Off`
- **预计代码增量**：`~1,200 LoC`（`crates/cc-engine/src/cron_scheduler.rs`、`crates/cc-db/src/host_store.rs`、`apps/client/src/features/cron/`、`apps/client/e2e/s28-local-cron-automation.spec.ts`）
- **涉及包与目录**：`Cargo.toml`、`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/Cargo.toml`、`crates/cc-engine/src/{cron_scheduler.rs,stream_pump.rs,offline_guard.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{cron,projects,pairing,connection}/`、`apps/client/e2e/s28-local-cron-automation.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **左栏项目区（移动端收口于侧栏抽屉项目区底部）正式解锁独立「定时自动化」入口与管理面板（`CronAutomationOverlay`，`<ResponsiveOverlay />`）**：
    - 按 `Project` 筛选展示当前宿主机全部本地 `CronJob`（全部列表行声明 `min-width: 0`，`> 50` 项自动切 `<VirtualList />`），每行展示任务名称、所属项目名（`<MiddleTruncate />` + `translate="no"`）、5 段 Cron 表达式或一次性触发时间（`translate="no"`）、下次触发时间与运行次数 `run_count / max_runs`（全部 `tabular-nums`）、错过补偿策略 `<Badge />`（`合并补跑 1 次 (queue)` / `跳过过期 (skip)` / `有效期内补跑一次 (run_once)`）、启停切换开关、**`[立即试跑]`**、**`[编辑]`** 与 **`[删除]`**（`Arm-to-Confirm` 3 秒复位）；
    - 展开任意 `CronJob` 的「最近执行历史」列表（展开即标记 `userToggled = true` 免疫 `CronJobsUpdated` / `CronJobFired` 刷新自动收起），展示历次触发时间（`Intl.DateTimeFormat`）、触发源徽标（`准点触发` / `开机合并补偿 · 错过 N 次合并为 1 次` / `手动立即试跑`）与关联 `task_id`（`<MiddleTruncate />` + `translate="no"`），提供 **`[跳转任务会话]`** 按钮 `< 16 ms` 直达对应 `Task` 工程流；
  - **`CronJob` 新建 / 编辑表单（`<ResponsiveOverlay isDirty />` + `200 ms` 行内预检）**：选择所属 `Project`、标题与执行指令 Prompt、调度模式（**标准 5 段 Cron** 表达式输入在桌面与移动端均声明 `spellCheck={false}` + `translate="no"`，附常用快捷预设芯片 `每日 09:00` / `工作日每小时` + `200 ms` 语法预检并实时展示未来 3 次触发时间 `tabular-nums`；或 **一次性定时 `run_at`**）、工作模式（默认推荐隔离 `Worktree` 防 `main_dir` 互斥冲突）、可选 `ExecutorTriple` / `TeamTemplate` / `PermissionLevel`、可选最大执行次数 `max_runs` 与关机错过补偿策略（`queue` / `skip` / `run_once`）；脏表单按 `Esc` / 点遮罩触发内联 `[继续编辑]` / `[放弃修改]` 保护。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：跨宿主机统一待办收件箱与单任务静音入口（`S-29`）、跨机 7 列全局看板与全局额度大盘（`S-30`）、已完成任务归档与过期 Worktree/大附件 GC 面板（`S-30`）、`⌘/Ctrl+K` 全局 FTS5 检索与桌面系统托盘悬浮窗（`S-31`）、iOS `str0m` 局域网直连指示与 Face ID 门禁（`S-32`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **纯 Rust 零 `cmake` `croner 5.1.2` + `chrono 0.4` 本地引擎与可注入 `Clock`**：在根 `Cargo.toml` 与 `crates/cc-engine/Cargo.toml` 增量引入 `croner = { version = "5.1.2", default-features = false, features = ["std", "chrono"] }`（MIT 许可证，MSRV `1.85`）与直连日期类型 `chrono = { version = "0.4", default-features = false, features = ["std", "clock"] }`（MIT OR Apache-2.0，零 `cmake`，已解析为 `0.4.46`），100% 运行在宿主机本地 `cc-daemon` 内，离线断网零云端依赖；提供 `previewCronSchedule` 支撑前端 `200 ms` 语法校验并计算未来 3 次准确触发时间。
2. **关机/休眠错过窗口零雪崩补偿状态机（`reconcile_missed_windows(now_ms)`）**：当宿主机重启或唤醒恢复后发现 `enabled == true && next_fire_at_ms <= now_ms`：
   - **`CronMissedPolicy::Queue`（默认）**：统计 `[next_fire_at_ms, now_ms]` 区间内错过的窗口数 `K >= 1`（无论错过 1 次还是 100 次），**严格合并仅派发 `1` 个受控 `Task`**（记录 `CronTriggerKind::MissedCoalesced` 与 `coalesced_missed_count = K`），并将 `next_fire_at_ms` 推进至严格 `> now_ms` 的下一个未来点，彻底杜绝开机雪崩；
   - **`CronMissedPolicy::Skip`**：不派生任何补跑任务，直接将 `next_fire_at_ms` 推进至 `> now_ms` 的下一个未来点；
   - **`CronMissedPolicy::RunOnce`**：面向一次性 `run_at` 定时，若 `now_ms - run_at_ms <= grace_window_ms`（默认 `24h`）则立即补执行 `1` 次并自动置 `enabled = false` 完结；若超出容忍期则安全停用归档不误跑。
3. **独立面板闭环、手动试跑、历史直达与 `M3 6/6` 里程碑收官**：每次触发（准点、开机合并补偿或手动 `[立即试跑]` `TriggerCronNow`）原子更新 `cron_jobs`（`run_count` 达 `max_runs` 自动停用）、通过 `TaskManager` 派生受控 `Task`（默认隔离 `Worktree` 并受 `max_concurrent` / 第 0 层安全护栏保护）并写入 `recent_runs`（保留最近 20 条）广播 `CronJobFired` + `CronJobsUpdated`；用户在历史列表一键直达对应 `Task` 工程流，正式收官 **`M3`（6/6）自主闭环与团队编排里程碑**。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（暂无定时任务）** | 当前宿主机（或筛选项目下）尚无任何 `CronJob` | 「定时自动化」面板内呈 `<EmptyState />` + 唯一主引导按钮 `[新建定时任务]` | `当前宿主机暂无本地定时任务，可按项目配置 5 段 Cron 或一次性定时，关机错过自动防雪崩补偿` | 点击 `[新建定时任务]` 打开配置表单 |
| **2. `Loading`（加载列表 / 校验表达式 / 提交操作）** | 打开面板拉取列表、触发 `[立即试跑]` 或保存定时配置 | 已缓存列表 `< 2 ms` 直出；写提交遵守 `0–150 ms` 静默锁 / `150 ms–5 s` 行内阶段文案 / `> 5 s` 双逃生舱 | `正在校验 Cron 表达式并计算未来触发时间…` / `正在宿主机派生定时试跑任务…` | 渲染更新后列表或跳转新生成的试跑任务 |
| **3. `Ready`（定时任务列表就绪）** | 存在 `>= 1` 条 `CronJob` | 列表清晰展示 5 段表达式（`translate="no"`）、下次触发时间与 `run_count / max_runs`（`tabular-nums`）、补偿策略 `<Badge />` 与历史展开 | `0 9 * * 1-5 · 下次触发 明日 09:00 · 已运行 4/30 次 · 合并补跑 1 次` | 启停、编辑、立即试跑、删除或跳转历史任务 |
| **4. `Optimistic / Streaming`（开机合并补偿已触发 / 试跑中）** | 刚完成开机合并补偿或点击 `[立即试跑]` | 对应任务行展示 `开机合并补偿（错过 24 次已合并为 1 次）` 徽标与新建 `Task` 直达按钮 | `已触发立即试跑并创建任务，点击立即查看执行流` + `[跳转任务会话]` | 点击 `[跳转任务会话]` 直达对应工程流 |
| **5. `Offline-Queued`** | 宿主机离线时新建/编辑/启停/删除或试跑 `CronJob` | 经 `S-05` 加密入 `Sealed Offline Mailbox` 排队，面板顶部呈现离线排队条与 `[撤回]`（表单 `200 ms` 表达式预检可降级本地基础格式预检并标注离线） | `宿主机离线，定时任务变更已加密暂存至离线信箱` + `[撤回]` | 宿主机上线执行或点击 `[撤回]` 恢复表单草稿 |
| **6. `Error-Recoverable`** | 非法 5 段 Cron 表达式（`INVALID_CRON_SCHEDULE`）、目标定时任务已不存在（`CRON_JOB_NOT_FOUND`）或派生任务受阻 | 表单字段下方精确标错或顶部呈 `<ErrorBanner stacked />`（三要素），逐字保留所有表单输入 | `Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）` + `[查看常用示例]` | 修正表达式或一键选用快捷预设芯片 |
| **7. `Guarded / Disabled`** | 表单 `200 ms` 预检未通过（未选项目、空标题/Prompt、非法 Cron、`run_at` 早于当前时间、`max_runs == 0`），或所属项目尚无注册仓库 | `[保存定时任务]` 置 `<Button disabledReason="..." />` | `请先输入有效的 5 段 Cron 表达式或未来执行时间` / `请先在左栏注册至少 1 个本地项目仓库` | 补全合法字段后解锁提交 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `定时自动化` 入口按钮 | 左栏项目区（移动侧栏抽屉项目区底部） | 已配对宿主机 | 打开 `CronAutomationOverlay` 并调用 `ClientBridge::listCronJobs(hostId)` | `< 16 ms` 打开并直出缓存，桌面焦点锁定、`Esc` 关闭归还焦点 | 失败保留缓存并呈 `<ErrorBanner />` |
| `按 Project 筛选` 选择器 | `CronAutomationOverlay` 顶栏 | 已加载项目列表 | 本地过滤当前宿主机列表并按需调用 `ClientBridge::listCronJobs(hostId, projectId)` | `< 16 ms` 切换筛选视图 | 失败保留当前列表并呈温和提示 |
| `新建定时任务` / `编辑` 按钮 | `<EmptyState />` / 面板顶栏 / `CronJob` 行 | 宿主机已注册 `>= 1` 项目（`编辑` 限存在 `cron_id`） | 打开新建或预填充编辑表单（`<ResponsiveOverlay isDirty />`） | `< 16 ms` 弹出，桌面焦点锁定、关闭归还至对应触发按钮 | 脏表单关闭触发内联 `[继续编辑]` / `[放弃修改]` |
| `调度模式切换` (`标准 5 段 Cron` / `一次性 run_at`) | 新建/编辑 `CronJob` 表单 | 表单打开 | 纯本地表单模式切换（保留已填草稿不丢失）并重新运行 `200 ms` 预检 | `< 16 ms` 切换 | 无副作用 |
| `常用快捷预设芯片` (`每日 09:00` / `工作日每小时`) | 新建/编辑 `CronJob` 表单 | 处于 5 段 Cron 模式 | 填入对应标准 5 段表达式并触发 `200 ms` `previewCronSchedule` 预览 | `< 16 ms` 回填并刷新未来 3 次触发时间 | 无副作用 |
| `Cron 表达式输入框` | 新建/编辑 `CronJob` 表单 | `200 ms` 防抖调用 `ClientBridge::previewCronSchedule(hostId, expr)`（宿主机离线时自动降级本地基础 5 段格式预检并标示离线态） | 只读预检并实时回显未来 3 次触发时间（`tabular-nums`） | `< 150 ms` 无转圈直出；`150 ms–5 s` 行内显示 `正在校验 Cron 表达式并计算未来触发时间…` | 表达式非法时行内精确定位原因并置保存钮 `Guarded` |
| `保存定时任务` | 新建/编辑 `CronJob` 表单（`<ResponsiveOverlay isDirty />`） | `200 ms` 预检通过（项目、标题、Prompt、调度、补偿策略、`max_runs` 均合法） | `sendCommand(hostId, UpsertCronJob { job_json })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在保存宿主机本地定时任务…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败或取消逐字保留表单全部草稿并呈 `<ErrorBanner />` |
| `启停开关` | `CronJob` 列表行 | `cron_id` 存在 | `sendCommand(hostId, SetCronJobEnabled { cron_id, enabled })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在更新定时任务启停状态…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]` | 失败回滚原开关态并呈 `<ErrorBanner />` |
| `立即试跑` | `CronJob` 列表行 | `cron_id` 存在 | `sendCommand(hostId, TriggerCronNow { cron_id })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在宿主机派生定时试跑任务…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；成功后在历史顶部插入试跑记录与 `[跳转任务会话]` | 失败保持列表不变并呈 `<ErrorBanner />` |
| `删除定时任务` | `CronJob` 列表行 | `cron_id` 存在；强制经 `<Button armToConfirm />` 二次武装（3s 复位） | `sendCommand(hostId, DeleteCronJob { cron_id })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在删除本地定时任务…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；不删除历史已创建的 `Task` | 失败恢复列表项并呈 `<ErrorBanner />` |
| `展开/收起最近执行历史` | `CronJob` 列表行 | `cron_id` 存在 | 本地展开历史列表并标记 `userToggled = true`（免疫 `CronJobsUpdated` / `CronJobFired` 流式更新自动折叠） | `< 16 ms` 切换 | 无副作用 |
| `跳转任务会话` | `CronJob` 展开历史行 | 存在 `run.task_id` | 关闭定时抽屉并选中对应 `projectId` + `taskId` 切入工程流 | `< 16 ms` 切换 | 目标任务不可用时呈温和提示 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | `<ResponsiveOverlay desktopVariant="modal" />` 宽 `640px` 管理面板 + 项目筛选条（列表项 `min-width: 0` + 长项目/任务名 `<MiddleTruncate />` + `translate="no"`）；编辑表单支持左右分栏预览未来 3 次触发时间 | `定时自动化` 入口收口于移动侧栏抽屉（`mobile-projects-drawer`）项目区底部（不挤占顶栏）；Bottom Sheet（`overscroll-behavior: contain`）全宽单列卡片（`min-width: 0` + `<MiddleTruncate />`）；启停/试跑/编辑/删除热区均 `>= 44×44px`，表单主保存按钮 `>= 48px` |
| **键盘 / 焦点 / 软键盘** | 所有交互控件具备 `:focus-visible` `2px` `--ring-focus`；新建/编辑表单关闭后焦点精确归还触发按钮；`Esc` 栈顶关闭表单（脏表单触发内联 `[继续编辑]` / `[放弃修改]`）绝不中断后台运行任务；Cron 表达式输入声明 `spellCheck={false}` + `translate="no"`；Prompt 与标题框启用中文 IME 双守卫（`isComposingRef.current \|\| e.nativeEvent.isComposing \|\| e.keyCode === 229`） | 禁用 `autoFocus`；所有输入框字号 `>= 16px` 贴合 `visualViewport` 并启用中文 IME 双守卫（`isComposingRef.current \|\| e.nativeEvent.isComposing \|\| e.keyCode === 229`）；Cron 表达式输入关闭拼写检查 `spellCheck={false}` 并标 `translate="no"` |
| **破坏性确认** | 删除定时任务强制 `Arm-to-Confirm`（3s 自动复位），明示仅移除定时规则、保留历史已生成的任务与代码 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 新建/编辑表单按 `hostId + (cronId ?? "new")` 持久化草稿，`isDirty === true` 防误关 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 宿主机关机或合盖休眠 24 小时，错过每小时定时任务共 `24` 个触发窗口后开机 | `reconcile_missed_windows(now_ms)` 对 `queue` 任务仅合并派生 **`1`** 个补偿 `Task`（标记 `coalesced_missed_count = 24`）并将 `next_fire_at_ms` 推进至下个未来整点；对 `skip` 任务派生 `0` 个；对 `run_once` 有效容忍期内派生 `1` 个并置 `enabled = false`，零任务雪崩 |
| 桌面端与手机端同时编辑或停用同一条 `cron_id` | 宿主机单写 Actor 经 `client_cmd_id` 顺序原子提交并广播 `CronJobsUpdated`；双端 `< 100 ms` 收敛至同一权威状态，零状态分裂 |
| 定时任务在主目录已有活跃写任务时触发，且配置为 `main_dir` 模式 | 严格复用 `S-09` 同目录并发写互斥守卫与项目 `max_concurrent` 排队机制（默认表单推荐隔离 `Worktree`），绝不踩踏正在手工开发的 `main_dir` 工作区 |
| 桌面端正打开 `isDirty` 的 `CronJob` 编辑表单时，移动端修改或删除了同一 `cron_id` | 绝不静默清空编辑中表单：保留草稿并在表单顶部提示远端已更新或已删除，提供 5 秒可复制草稿摘要及另存为新定时任务入口（严守 `CS-07`） |
| 宿主机离线期间入队的 `TriggerCronNow` / `SetCronJobEnabled` / `DeleteCronJob` 在重连时目标 `cron_id` 已被他端删除 | `crates/cc-engine/src/offline_guard.rs` 命中 `OfflineSkipReason::CronJobNotFound`，正常 ACK 销毁离线密文并发射 `OfflineCommandSkipped { reason: CronJobNotFound }` 同步刷新列表，不留幽灵条目（在线直调则正常返回结构化 `AppError(CRON_JOB_NOT_FOUND)`） |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **Workspace 依赖增量（零 `cmake` / `deny.toml` 合规）**：
  - 根 `Cargo.toml` 与 `crates/cc-engine/Cargo.toml` 新增纯 Rust `croner = { version = "5.1.2", default-features = false, features = ["std", "chrono"] }`（MIT 许可证，MSRV `1.85`）与 `chrono = { version = "0.4", default-features = false, features = ["std", "clock"] }`（MIT OR Apache-2.0，与 `Cargo.lock` 既有 `0.4.46` 对齐），均通过 `deny.toml` 与 `ZERO_BANNED_CRATES_PASS`（仅限 `cc-engine`，零 WASM 体积影响）。
- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `CronMissedPolicy`（`Queue` / `Skip` / `RunOnce`）与 `CronTriggerKind`（`Scheduled` / `MissedCoalesced` / `ManualTrial`）；
  - 新增 `CronRunRecord { run_id: String, cron_id: String, task_id: String, trigger_kind: CronTriggerKind, #[serde(default)] coalesced_missed_count: u32, fired_at_ms: i64 }`；
  - 新增 `CronJobPayload { title: String, prompt: String, work_mode: WorkMode, #[serde(default)] triple: Option<ExecutorTriple>, #[serde(default)] permission_level: Option<PermissionLevel>, #[serde(default)] team_template_id: Option<String>, #[serde(default)] grace_window_ms: Option<i64>, #[serde(default)] recent_runs: Vec<CronRunRecord> }`；
  - 新增 `CronJobSummary { cron_id: String, project_id: String, #[serde(default)] schedule_expr: Option<String>, #[serde(default)] run_at_ms: Option<i64>, missed_policy: CronMissedPolicy, #[serde(default)] max_runs: Option<u32>, #[serde(default)] run_count: u32, enabled: bool, payload: CronJobPayload, #[serde(default)] last_fired_at_ms: Option<i64>, #[serde(default)] next_fire_at_ms: Option<i64> }`；
  - 新增 `CronSchedulePreview { valid: bool, #[serde(default)] error_reason: Option<String>, #[serde(default)] next_fire_times_ms: Vec<i64> }`；
  - `ClientCommand` 完整闭环既有 `UpsertCronJob { job_json: String }`（接受 `CronJobSummary` 序列化 JSON；编辑既有 `cron_id` 时宿主机强制忽略客户端传入的运行计数并保留权威 `run_count`、`last_fired_at_ms` 与 `recent_runs`，同时由 `croner` 重新计算权威 `next_fire_at_ms`）与 `TriggerCronNow { cron_id: String }`，并新增 `DeleteCronJob { cron_id: String }` 与 `SetCronJobEnabled { cron_id: String, enabled: bool }`；
  - `OfflineSkipReason` 新增 `CronJobNotFound`（自动 `ts-rs` 导出并补齐 `apps/client/src/features/connection/routeFormatting.ts::formatOfflineSkipReason` 映射），`crates/cc-engine/src/offline_guard.rs` 的 `CausalityWorldSnapshot::from_host_store` 水合现有 `cron_ids` 集合，使离线信箱中指向已删 `cron_id` 的 `TriggerCronNow` / `SetCronJobEnabled` / `DeleteCronJob` 确定性发射 `OfflineCommandSkipped { reason: CronJobNotFound }`；
  - `DomainEvent` 新增 `CronJobsUpdated { jobs: Vec<CronJobSummary> }` 与 `CronJobFired { cron_id: String, run: CronRunRecord }`（`prompt` 与 `title` 经 `SecretRedactor` 脱敏）；
  - `ClientBridge` 新增只读查询 `listCronJobs(hostId: string, projectId?: string): Promise<CronJobSummary[]>` 与 `200 ms` 预检 `previewCronSchedule(hostId: string, scheduleExpr: string): Promise<CronSchedulePreview>`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，直接启用 `0001_host_init.sql` 第 167–179 行已冻结的 `cron_jobs` 表（`payload_json` 存储强类型 `CronJobPayload`，含最近 `20` 条 `recent_runs` 滑动窗口）；桌面 `SqliteClientReplicaStore` 通过 `replica_events` 投影最新 `CronJobsUpdated` / `CronJobFired` 支撑离线 `< 2 ms` 直出缓存 `listCronJobs`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `INVALID_CRON_SCHEDULE` | 5 段 Cron 语法非法、一次性时间早于当前时刻或 `max_runs == 0` | `定时规则无效，请检查 5 段 Cron 表达式或目标执行时间` | `[定位错误字段]` |
| `CRON_JOB_NOT_FOUND` | 尝试编辑、启停、试跑或删除不存在的 `cron_id` | `目标定时任务已不存在或已被其他设备删除` | `[刷新定时列表]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-28-cron-crud-200ms-preview-and-manual-trial`：打开独立「定时自动化」面板 → 输入非法 Cron 触发 `200 ms` 行内预检阻断 → 选用 `每日 09:00` 预设实时展示未来 3 次触发时间 → 保存新建 → 点击 `[立即试跑]` 派生真实受控 `Task` 并通过历史列表 `[跳转任务会话]` 直达工程流 → 验证启停、编辑脏表单保护与 `Arm-to-Confirm` 删除；
- [x] `scenario-28-missed-window-coalesce-zero-avalanche`：使用可注入 `Clock` 模拟宿主机关机 24 小时错过每小时定时任务共 `24` 个窗口后开机，断言：① `queue` 策略**仅合并派生 `1` 个 `Task`**（`coalesced_missed_count == 24`）且下一次触发推进至未来整点；② `skip` 策略派生 `0` 个；③ `run_once` 容忍期内补跑 `1` 次即自动停用、超容忍期安全停用不乱跑；④ `max_runs` 达上限自动置 `enabled = false`；
- [x] `scenario-28-m3-milestone-exit-audit`（**`M3` 6/6 里程碑出口总检**）：校验 Goal 2.0 HUD（`GAS-01`）、本地 `rmcp` DAG 计划卡（`SR-09`）、5 角色团队拓扑与只读监督者、零 Key 设计稿采用与读图（`GAS-03`）及独立本地 Cron 面板全部闭环，且 `M4` 跨机收件箱、7 列全局看板、全局额度大盘、归档 GC 与 `⌘K` 面板 **0% 渲染**（严守 `CS-02`）。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `croner 5.1.2` 5 段解析与未来 3 次预览、24h 休眠 `queue`/`skip`/`run_once` 零雪崩补偿、`max_runs` 自动停用、手动试跑与历史跳转关联测试）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`、输入字号 `>= 16px`
  - [x] **`M3` 里程碑出口总检**：`S-23`–`S-28` 全部功能 100% 真闭环，且 `M4` 跨机收件箱、7 列全局看板、全局额度大盘、归档 GC 与 `⌘K` 0% 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`e0adc88`
- **Spec Reviewer（对照本规格卡）**：`✅ PASS (R3, 0 defects — conv 5aeb49f5-1f91-4a83-89ed-8ccf61ea4562)`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`✅ PASS (R3, 0 violations — conv 7ae0cdc8-5057-4852-b35f-0f5b20f266c1)`
- **视觉截图抽检结论（4 象限）**：`✅ PASS`（4 象限 × 3 场景共 12 张 `@2x` 高清截图逐张核验通过：`640px` 桌面模态宽与嵌套 `altitude="overlay"` 层叠、桌面/iOS 吸底编辑栏无留白、3 次 `tabular-nums` 预览卡片、24h 合并补偿历史卡片移动端竖排零重叠、暗/浅高对比度、0% `M4` 占位泄露；**`M3` 6/6 里程碑正式收官**）
