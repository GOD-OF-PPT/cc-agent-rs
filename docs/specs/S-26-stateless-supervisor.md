# 微切片规格卡：`S-26 · 独立只读监督者无状态唤醒（空闲零进程、事件/15m 增量/20m 卡死三触发器、Single-Flight 合并锁与 escalate_to_user 置顶告警）`

- **切片编号**：`S-26`
- **覆盖主流场景（`UC`）**：`UC-13`（编排篇下半场：独立只读 `Supervisor` `Stateless Wakeup`、空闲 0 驻留进程、事件 / 15m 增量 / 20m 卡死三触发器、`(task_id, RoleSlot::Supervisor)` Single-Flight 并发合并锁、`Shared Quota Guard` `>= 80%` 共享额度自动降频、`record_supervisor_note` / `request_changes` / `escalate_to_user` 置顶告警，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/domain-spec.md](../domain-spec.md) §3.2 & §5.1–§5.3）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-07`, `FD-5`, `domain-spec.md` §5.3（`Supervisor` 角色强制锁定 `PermissionLevel::ReadOnly` + `SharedReader` 租约，绝不可直接改写源码；两次巡检之间宿主机**严禁常驻后台监督子进程（空闲进程数恒为 `0`）**；`15m` 增量巡检若距上次巡检水位 `last_inspected_event_seq` 没有任何新进展事件，**必须零唤醒、零 Token 消耗**；`escalate_to_user` 移动端推送必须经 `S-05` `15 s` 突发合并并遵守全局免打扰时段；本切片严禁提前渲染 `S-27` 右栏「设计稿」Tab、`S-28` 定时自动化 Cron 面板或 `S-29` 跨宿主机统一待办收件箱）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单）
- **所属里程碑**：`M3`（4/6，监督零常驻进程）
- **前置依赖切片**：`S-20`, `S-24`, `S-25`
- **状态**：`Signed-Off`（Auto `/goal` · 双轴 `/review` R2 全绿签收）
- **预计代码增量**：`~1,050 LoC`（`crates/cc-engine/src/{supervisor_scheduler.rs,mcp_server.rs}`、`apps/client/src/features/team/`、`apps/client/e2e/s26-stateless-supervisor.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/{supervisor_scheduler.rs,mcp_server.rs,team_orchestrator.rs,stream_pump.rs,offline_guard.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{team,stream,projects,pairing,connection}/`、`apps/client/e2e/s26-stateless-supervisor.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **右栏「团队与监督」Tab 解锁完整「无状态监督巡检（`Stateless Supervisor`）」专区**：全部动态行容器声明 `min-width: 0`，展示监督者实时态（`空闲 · 0 驻留进程` vs `正在无状态巡检…`）、上次巡检事件水位线与下次 `15m` 增量检查 / `20m` 卡死看门狗倒计时（全部 `tabular-nums`）、`Shared Quota Guard` 共享额度自动降频徽标（共用订阅 `>= 80%` 时显示 `共享额度保护 · 已自动降频至 45m / Low`）、用户按需触发的 **`[立即唤醒监督巡检]`** 按钮，以及按时间倒序展示的 `.agents/task/supervisor.md`（`<MiddleTruncate />` + `translate="no"`）结构化巡检笔记流（附触发源 `<Badge>`：`事件触发` / `15m 增量巡检` / `20m 卡死看门狗`，超过 `50` 条自动切 `<VirtualList />`）；
  - **时间线 `SupervisorNoted` 巡检微胶囊**：普通笔记为低噪可展开巡检摘要行（点击展开标记 `userToggled = true` 永不自动合拢），升级告警笔记（`escalated: true`）**永不自动折叠（`CS-05`）**；
  - **任务顶栏 `--z-hud` 置顶「监督升级告警横幅（`SupervisorEscalationBanner`）」与左栏任务行升级徽标**：当 `Supervisor` 或 `Orchestrator` 调用 `escalate_to_user`（`SupervisorNoted { escalated: true }`）时，立即在任务顶栏与左栏对应任务行置顶高亮呈现风险摘要、`Host` / `Harness` / 发起角色标识（`translate="no"`）与建议操作，并提供一键 **`[采纳建议注入引导]`** / **`[暂停任务人工介入]`** / **`[标记已知晓]`** 闭环按钮。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：右栏「设计稿」Tab（`S-27`）、定时自动化 Cron 面板（`S-28`）、跨宿主机统一待办收件箱与单任务静音入口（`S-29`）、跨机 7 列全局看板与归档 GC（`S-30`）、`⌘K` 全局检索面板（`S-31`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **三触发器无状态监督调度器（可注入 `Clock`，空闲 `0` 常驻进程）**：
   - **触发器 1 · `SupervisorTrigger::Event`（事件驱动）**：子任务终态（完成/失败）、审批挂起超时、Turn 连续报错或发生跨 Harness `/handoff` 热切换时自动投递事件摘要；
   - **触发器 2 · `SupervisorTrigger::Periodic15m`（15 分钟增量巡检 + 共享额度降频）**：默认每 `15` 分钟检查一次；当监督者与主执行器共用订阅账号且处于 `S-20` `QuotaHealth::Warning >= 80%` 时，严格复用 `S-20` `quota_router::evaluate_role_quota_policy` 既定契约，将 `Supervisor` 巡检间隔自动降频至 **`45` 分钟（`15m × 3`）并降级推理档位至 `EffortLevel::Low`**（或改走角色备选轻量模型）；**严格核对 `current_task_event_seq > last_inspected_event_seq`**——若无新增进展事件则直接跳过，**`0` 唤醒、`0` Token 消耗**；
   - **触发器 3 · `SupervisorTrigger::Stall20m`（20 分钟卡死看门狗）**：当任务处于活跃态（`Running` / `Planning`）且连续 `20` 分钟无任何新事件推进时，强制无状态唤醒监督者诊断卡死原因并按需升级人工告警。
2. **`(task_id, RoleSlot::Supervisor)` Single-Flight 并发合并锁**：当某次监督巡检正在执行中时，同时到达的事件触发与定时/卡死触发绝不并发拉起第二个监督子进程，而是全部合并入 `pending_digest` 队列，待在途巡检退出释放进程后按需合并执行单次 `--resume` / `session/load` 唤醒；巡检落定后子进程立即退出归零（`zero_resident_process == true`），彻底杜绝会话锚点覆写与空闲内存泄漏。
3. **本地 `rmcp` 监督与升级工具闭环（对齐 `domain-spec.md` §5.2 角色白名单）**：
   - `record_supervisor_note`（限 `Supervisor`）：脱敏追加 `.agents/task/supervisor.md` + 发射 `SupervisorNoted { escalated: false }`；
   - `request_changes`（扩展 `S-25` 既有 `Reviewer` 白名单至 **`Reviewer | Supervisor`**）：自动将纠偏指令回注实施者触发返工；
   - `escalate_to_user`（开放给 **`Supervisor | Orchestrator`**）：持久化升级告警 + 发射 `SupervisorNoted { escalated: true }` + 触发 `S-05` `15 s` 防轰炸 VAPID 唤醒通知；用户可在桌面或 iPhone 顶栏告警横幅一键采纳建议注入 `Steer`、暂停任务或标记知晓。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（尚无巡检笔记）** | 已绑定团队模板，但任务尚未触发首次监督巡检 | 右栏「团队与监督」Tab 监督区呈 `<EmptyState />` 状态说明 + 倒计时与 `[立即唤醒监督巡检]` | `监督者当前处于空闲零进程待命状态，将在关键事件、15 分钟新进展或 20 分钟无进展时自动唤醒` | 等待自动触发或点击 `[立即唤醒监督巡检]` |
| **2. `Loading`（无状态唤醒巡检中）** | 自动三触发器或用户点击 `[立即唤醒监督巡检]` | `0–150 ms` 静默锁；`150 ms–5 s` 监督区呈行内阶段文案（绝不锁屏）；`> 5 s` 显露 `[取消并恢复]` | `正在以只读权限无状态唤醒监督者巡检进度…` | 巡检完成输出笔记并立即退出子进程归零 |
| **3. `Ready`（空闲 0 进程待命 / 笔记就绪）** | 巡检落定释放子进程且无待处理升级告警 | 显示 `<Badge tone="success">空闲 · 0 驻留进程</Badge>`、巡检水位线与倒计时（`tabular-nums`）、以及倒序 `supervisor.md` 巡检笔记流 | `空闲 · 0 驻留进程 · 已巡检至事件 #142 · 下次增量检查 14:30` | 自动周期复查或手动唤醒 |
| **4. `Optimistic / Streaming`（并发合并待飞 / 共享额度降频 / 流式巡检）** | 巡检在途收到额外触发器合入 Single-Flight 队列、共用订阅达 `>= 80%` 预警，或用户上滚时新 `SupervisorNoted` 到达 | 行内展示 `已合并 2 条待巡检事件（Single-Flight 防并发冲突）` 或 `<Badge tone="warning">共享额度保护 · 已自动降频至 45m / Low</Badge>`；用户上滚 `>= 32 px` 收到新 `SupervisorNoted` **绝不强拽视口**（升级告警联动顶栏 `--z-hud` 置顶横幅） | `已合并新到达的触发摘要，本轮巡检完成后自动统一汇总…` | 单飞合并执行后恢复空闲 0 进程 |
| **5. `Offline-Queued`** | 宿主机离线时在桌面端或移动端点击 `[采纳建议注入引导]` / `[暂停任务人工介入]` / `[标记已知晓]` | 告警处置指令经 `S-05` 加密入离线密文信箱排队并呈离线 `<Badge />` 与 `[撤回]`；`[立即唤醒监督巡检]` 需宿主机在线（离线置 `Guarded`） | `宿主机离线，告警处置指令已加密暂存至离线信箱` + `[撤回]` | 宿主机上线消费（终态或已处置经 `offline_guard.rs` 跳过）或撤回 |
| **6. `Error-Recoverable`（置顶升级告警 / 命令失败恢复）** | `Supervisor` 或 `Orchestrator` 调用 `escalate_to_user`，或 `TriggerSupervisorNow` / `ResolveSupervisorEscalation` 执行失败 | 置顶 `SupervisorEscalationBanner`（`--z-hud`，左侧 `3px` `--status-danger` 竖边 + `Host` / `Harness` / 发起角色 `<Badge />` + 风险摘要 + 建议操作）及命令失败 `<ErrorBanner stacked />`（强制三要素：人话故障摘要 + `Host` / `Harness` 标识 + 下一步一键恢复动作） | `监督者升级告警（20 分钟无进展）：检测到构建持续卡在依赖锁，建议暂停并切换执行器` + `[采纳建议注入引导]` / `[暂停任务人工介入]` / `[标记已知晓]`；失败态：`唤醒监督者失败，已保留原任务态` + `[重试操作]` | 任一处置动作落定后收起置顶告警条或点击重试恢复 |
| **7. `Guarded / Disabled`** | 任务处于终态（`Completed`/`Cancelled`）、宿主机离线或已有 Single-Flight 巡检在途 | `[立即唤醒监督巡检]` 置 `<Button disabledReason="..." />` | `已有监督巡检正在执行中，新增触发将自动单飞合并` / `宿主机离线，恢复在线后可手动唤醒巡检` | 在途巡检落定或宿主机上线后解锁 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `立即唤醒监督巡检` | 右栏「团队与监督」Tab 监督区 | 宿主机在线、任务已绑定团队模板且非终态、当前无 Single-Flight 在途 | `sendCommand(hostId, TriggerSupervisorNow { task_id })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在以只读权限无状态唤醒监督者巡检进度…`；`> 5 s` 显露 `[取消并恢复]`（需宿主机在线即时唤醒，不盲入离线信箱） | 失败恢复按钮态并呈 `<ErrorBanner />` |
| `采纳建议注入引导` | `SupervisorEscalationBanner`（`--z-hud`） | 存在未确认 `active_escalation` 且有 `suggested_action` | `sendCommand(hostId, ResolveSupervisorEscalation { task_id, escalation_id, steer_prompt: suggested_action, pause_task: false })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在采纳建议并注入执行引导…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]` | 失败保留告警条并呈 `<ErrorBanner />` |
| `暂停任务人工介入` | `SupervisorEscalationBanner` | 存在未确认 `active_escalation` | `sendCommand(hostId, ResolveSupervisorEscalation { task_id, escalation_id, steer_prompt: null, pause_task: true })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在暂停任务并移交人工介入…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；任务转 `PausedStandby` | 失败保留告警条并呈 `<ErrorBanner />` |
| `标记已知晓` | `SupervisorEscalationBanner` | 存在未确认 `active_escalation` | `sendCommand(hostId, ResolveSupervisorEscalation { task_id, escalation_id, steer_prompt: null, pause_task: false })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在确认告警状态…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]`；收起顶栏告警条与左栏告警徽标 | 失败恢复告警条并呈 `<ErrorBanner />` |
| `展开/收起监督巡检笔记` | 时间线 `SupervisorNoted` 胶囊 / 右栏笔记流 | 存在笔记内容 | 本地展开并标记 `userToggled = true` 永不自动收起 | `< 16 ms` 切换 | 无副作用 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 右栏「团队与监督」Tab 下半区展示监督状态、倒计时与笔记流（全部容器 `min-width: 0`，`.agents/task/supervisor.md` 经 `<MiddleTruncate />` + `translate="no"` 展示，`Host`/`Harness` 标识标 `translate="no"`，`> 50` 条笔记切 `<VirtualList />`）；升级告警横幅吸顶于中栏顶部（`--z-hud`）且时间线 `escalated: true` 笔记永不自动折叠 | 移动任务顶部分段「团队」页内嵌监督专区（`min-width: 0` + `<MiddleTruncate />` + `<VirtualList />`）；升级告警横幅置顶且操作按钮采用 `>= 44×44px` 舒适热区（主建议动作 `>= 48px`），绝不溢出 `390px` 视口 |
| **键盘 / 焦点 / 软键盘** | 告警横幅支持键盘 Tab 依次聚焦与 `:focus-visible` `2px` 环；`Esc` 绝不误关未确认的紧急升级告警，且绝不误中断运行中的 Agent Turn | 禁用 `autoFocus`；全热区 `>= 44×44px`；全部倒计时与事件序号设 `tabular-nums` |
| **破坏性确认** | `[暂停任务人工介入]` 走安全暂停（不强删未保存代码、可随时恢复），无不可逆数据销毁 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 采纳建议注入引导不会清空用户已在 Composer 中编辑的未发送草稿（按 `hostId + taskId` 完整保留） | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| `Supervisor` 正在执行一次 `Event` 巡检时，`15m` 定时器与子任务失败事件同时到达 | Single-Flight 合并锁拒绝并发拉起第二个监督进程，将两路摘要合并至 `pending_digest`，待本次巡检进程退出后按单次 `resume` 统一消化，保证最多只有 1 个监督进程且空闲即归 `0` |
| 桌面端与手机端同时看到同一 `SupervisorEscalationBanner`，手机端先点击了 `[暂停任务人工介入]` | 宿主机幂等受理并广播最新 `TeamTopologyUpdated`（`active_escalation.acknowledged = true`）与 `TaskStatusChanged(PausedStandby)`；桌面端 `< 100 ms` 平滑收起置顶告警条并显示任务已暂停，零报错 |
| 连续 `15` 分钟内任务处于空闲等待且 `event_seq` 未增长 | 增量检查器比对 `current_task_event_seq == last_inspected_event_seq`，直接跳过不唤醒监督者，`0` 子进程启动、`0` Token 消耗 |
| 宿主机离线期间入队的 `ResolveSupervisorEscalation` 在重连时任务已终态或该 `escalation_id` 已被他端处置 | `crates/cc-engine/src/offline_guard.rs` 分别命中 `OfflineSkipReason::TaskTerminal` 或 `OfflineSkipReason::EscalationAlreadyResolved`，正常 ACK 销毁密文并发射 `OfflineCommandSkipped { restored_draft: steer_prompt }`，前端温和同步零报错 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `SupervisorEscalationSeverity`（`Warning` / `Critical`）；
  - 新增 `SupervisorEscalationDto { escalation_id: String, task_id: String, #[serde(default)] raised_by: Option<RoleSlot>, trigger: SupervisorTrigger, severity: SupervisorEscalationSeverity, summary: String, #[serde(default)] suggested_action: Option<String>, acknowledged: bool, created_at_ms: i64 }`；
  - 新增 `SupervisorNoteEntry { note_id: String, trigger: SupervisorTrigger, summary: String, escalated: bool, created_at_ms: i64 }`；
  - 新增 `SupervisorStatusSnapshot { active_flight: bool, zero_resident_process: bool, last_inspected_event_seq: u64, #[serde(default)] last_wakeup_at_ms: Option<i64>, #[serde(default)] next_periodic_check_at_ms: Option<i64>, #[serde(default)] stall_deadline_at_ms: Option<i64>, shared_quota_throttled: bool, #[serde(default)] coalesced_pending_triggers: u32, #[serde(default)] active_escalation: Option<SupervisorEscalationDto>, #[serde(default)] recent_notes: Vec<SupervisorNoteEntry> }`（`recent_notes` 保留最近 `200` 条滑动窗口，UI 超过 `50` 条自动切 `<VirtualList />`）；
  - `TaskTeamTopologySnapshot`（`S-25`）以 `#[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)]` 增量补齐 `supervisor: Option<SupervisorStatusSnapshot>`；
  - `DomainEvent::SupervisorNoted` 以 `#[serde(default)]` 增量补齐 `escalation: Option<SupervisorEscalationDto>`（`note`、`escalation.summary`、`escalation.suggested_action` 与 `recent_notes[].summary` 全部出站文本强制经 `SecretRedactor` 脱敏，`CS-10`）；
  - `ClientCommand` 新增 `TriggerSupervisorNow { task_id: String }` 与 `ResolveSupervisorEscalation { task_id: String, escalation_id: String, #[serde(default)] steer_prompt: Option<String>, #[serde(default)] pause_task: bool }`；`OfflineSkipReason` 新增 `EscalationAlreadyResolved`（自动 `ts-rs` 导出并补齐 `apps/client/src/features/connection/routeFormatting.ts::formatOfflineSkipReason` 映射），`crates/cc-engine/src/offline_guard.rs` 的 `CausalityWorldSnapshot::from_host_store` 水合已处置告警集合，命中 `TaskTerminal` / `EscalationAlreadyResolved` 时将 `steer_prompt` 作为 `restored_draft` 随 `OfflineCommandSkipped` 无损退回；
  - 复用既有冻结契约：`SupervisorTrigger`（`Event` / `Periodic15m` / `Stall20m`）、`DomainEvent::SupervisorNoted { trigger, note, escalated }`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，增量扩展 `S-24`/`S-25` 统一的 `StoredTaskOrchestrationState`（存于 `tasks.team_template_json` 第 67 行，读写合并严格保留 `active_plan` / `template` / `subtasks` / `agents_md_proposals` 并增补 `supervisor` 字段），同步记录于 `sessions(task_id, role_slot = 'supervisor')`、`.agents/task/supervisor.md` 与权威 `event_log`；桌面 `SqliteClientReplicaStore` 从 `replica_events` 投影 `TeamTopologyUpdated` 与 `SupervisorNoted` 自动水合 `TaskDetail.team_topology.supervisor`。
- **新增结构化 `ErrorCode` 映射**：无新增错误码（复用既有 `TASK_ALREADY_IDLE`、`INTERNAL_ERROR` 及 `rmcp` 层的 `ROLE_DENIED` / `SCOPE_DENIED` 隔离拦截）。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-26-stateless-three-triggers-zero-idle-proc`：使用可注入确定性 `Clock` 推进 `15m`（无新事件时断言 `0` 唤醒、`0` 子进程、`0` Token）、写入新子任务事件后推进 `15m`（断言单次无状态唤醒记录笔记后子进程立即退出归 `0`），并注入共用订阅 `>= 80%` `Warning` 验证 `Shared Quota Guard` 严格按 `S-20` 契约降频至 `45m (15m × 3)` + `EffortLevel::Low` 并在右栏显露降频徽标，同时验证 `Supervisor` 调 `request_changes` 与 `Orchestrator` 调 `escalate_to_user` 白名单均放行；
- [x] `scenario-26-single-flight-coalesce-and-20m-stall-escalation`：在一次监督巡检在途期间并发投递 `Event` + `Periodic15m`（断言 Single-Flight 合并仅拉起 1 次后续 `resume`、峰值监督子进程数恒 `<= 1`），随后推进 `20m` 零事件触发 `Stall20m` 看门狗调用 `escalate_to_user`；
- [x] `scenario-26-escalation-banner-steer-and-dismiss`：前端渲染顶栏 `SupervisorEscalationBanner` 与左栏告警角标，验证 `[采纳建议注入引导]`、`[暂停任务人工介入]` 与双端抢先 `[标记已知晓]` 平滑收起，且 Composer 既有未发送草稿零丢失。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含可注入 `Clock` 三触发器、无进展零唤醒、Single-Flight 并发合并锁、`Shared Quota Guard` 降频与 `PausedQuotaExhausted` 暂停、空闲 `0` 常驻进程断言、`Supervisor` 强制 `read_only` 源码写拦截与 `escalate_to_user` VAPID 合并触发）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 = 371,751 B < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`（主建议动作 `>= 48px`）
  - [x] 验证右栏监督状态与笔记流、`SupervisorNoted` 胶囊 `userToggled` 免疫、顶栏升级告警横幅处置闭环，且 0% `S-27` 设计稿 Tab / `S-28` Cron / `M4` 未来 UI 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`e29c344`
- **Spec Reviewer（对照本规格卡）**：`PASS`（R2 `da4f3171-4409-4f1a-830f-84f789ad00a2`：0 Blocker / 0 Major / 0 Minor；已复核 R1 4 项改进闭环）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（R2 `fa45753e-5f5f-4465-a802-ea748d470c91`：0 违规；`check-ui-standards.mjs` 0 违规、`WASM_GZIP=371,751 B`、`SUPPORTED_USER_VERSION=2` 零迁移）
- **视觉截图抽检结论（4 象限）**：`PASS`（Desktop `1440×900` Dark/Light 与 iOS `390×844` Dark/Light 共 8 张 `@2x` 截图高分实检通过，已修复 Desktop `.cc-team-role-ctx` 换行、iOS 告警横幅 `flex-shrink: 0` 折叠与规范 `Claude` Harness 徽标）
