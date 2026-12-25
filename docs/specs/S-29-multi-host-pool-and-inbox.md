# 微切片规格卡：`S-29 · 多 Host 并发连接池（Win11 + Mac 0 脑裂）、跨机统一待办收件箱与单任务静音 / 免打扰治理`

- **切片编号**：`S-29`
- **覆盖主流场景（`UC`）**：`UC-16`（同时连接 `Win11-Workstation`、`MacBook-Pro` 等多台自有宿主机，经 `(host_id, event_seq)` 严格隔离的并发连接池实现单机断网不影响他机及 `< 2 ms` 本地缓存切换；在「统一待办收件箱」集中清零跨机审批、DAG 计划确认、`AGENTS.md` 同步、设计稿采用与监督升级告警，支持原地一键决策与 `< 16 ms` 跳转目标宿主机任务；提供 `SetTaskMute` 单任务静音与全局 VAPID 免打扰联动，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)、[docs/functional-details-spec.md](../functional-details-spec.md) `FD-1` & `FD-7` 及 [docs/domain-spec.md](../domain-spec.md) §1.1）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-07`, `DG-3`, `CS-02`, `CS-10`（严守 **`DG-3` 单任务单宿主机闭环**：跨宿主机待办聚合严格由客户端只读视图合成，每个写指令携带目标 `hostId` 直达归属宿主机 SSoT 或其独立离线密文信箱，绝不跨宿主机分发单个 Task 或引入中心化账号/团队 SaaS；严守 `B-07`：单任务静音仅抑制 VAPID 远程推送与红点噪音，绝不隐藏或静默自动批准待决项；本切片严禁提前渲染 `S-30` 跨机 7 列全局看板、全局额度大盘与归档/Worktree GC 面板、`S-31` `⌘/Ctrl+K` 全局 FTS5 检索与桌面系统托盘悬浮窗、`S-32` iOS `str0m` 局域网直连指示与 Face ID 门禁、`S-33` 安全基线自检或 `S-34` v1 导入/切流面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单）
- **所属里程碑**：`M4`（1/4，闭环 **`DG-3` 跨机 0 脑裂多 Host 池与统一待办收件箱**）
- **前置依赖切片**：`S-04`, `S-05`, `S-13`, `S-24`, `S-25`, `S-26`, `S-27`, `S-28`
- **状态**：`Signed-Off`
- **预计代码增量**：`~1,250 LoC`（`crates/cc-client-core/src/pool.rs`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/{stream_pump.rs,supervisor_scheduler.rs,offline_guard.rs}`、`apps/client/src/features/inbox/`、`apps/client/e2e/s29-multi-host-pool-and-inbox.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,lib.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/{stream_pump.rs,supervisor_scheduler.rs,offline_guard.rs}`、`crates/cc-client-core/src/{pool.rs,connection.rs,lib.rs}`、`crates/cc-client-wasm/src/lib.rs`、`crates/cc-adapters/src/{claude.rs,mock.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{inbox,pairing,projects,tasks}/`、`apps/client/e2e/s29-multi-host-pool-and-inbox.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **顶栏 / 左栏顶部「多宿主机切换与状态条（`MultiHostSwitcher`）」**：并行展示全部已配对宿主机（如 `MacBook-Pro` + `Win11-Workstation`），每台宿主机胶囊显示 OS 标识、别名（`<MiddleTruncate />` + `translate="no"`）、在线/路由层级与 RTT（`tabular-nums`）及该机未静音待办计数角标，支持 `< 2 ms` 切换当前激活宿主机与 `[+ 配对新宿主机]`；单台宿主机离线仅该机胶囊转灰，另一台在线宿主机 100% 正常流式工作；
  - **跨宿主机「统一待办收件箱（`UnifiedInboxOverlay`）」**（桌面顶栏 / 左栏顶部入口打开 `640px` `<ResponsiveOverlay desktopVariant="modal" desktopSize="medium" />`；移动端 iOS PWA 解锁根底部拇指导航栏首个常驻入口 **① `收件箱`（含未静音红点计数）** + **② `会话`** 切换）：
    - 按紧急度（`监督升级告警` → `权限审批` → `DAG 计划确认` → `AGENTS.md 同步` → `设计稿待采用`）与时间排序聚合全部宿主机未决项，超过 `50` 项自动切 `<VirtualList />`（`min-width: 0`）；
    - 支持按宿主机筛选（`全部宿主机` / 单台宿主机）、按类型筛选与 `[包含已静音任务]` 开关；
    - 每条待办行清晰标明归属宿主机徽标、项目/任务名（`<MiddleTruncate />` + `translate="no"`）、等待时长（`tabular-nums`）、静音徽标，提供 **原地一键决策按钮**（严格遵循 **拒绝居左、放行居右**，移动端 `>= 48px`、桌面 `⌘↵`）与 **`[跳转任务会话]`**（`< 16 ms` 跨机切换 `selectedHostId + projectId + taskId` 直达工程流）；
  - **单任务静音菜单（`TaskMuteControl`）与收件箱顶栏全局免打扰状态条**：在任务顶栏与收件箱待办行提供 `[静音通知 ▾]`（`静音 1 小时` / `静音 24 小时` / `永久静音` / `恢复通知`），收件箱顶栏展示当前宿主机 VAPID 免打扰时段摘要并提供一键跳转设置中心调整免打扰。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：跨机 7 列全局看板、全局额度大盘与归档/Worktree GC 面板（`S-30`）、`⌘/Ctrl+K` 全局 FTS5 检索与桌面系统托盘/全局悬浮审批窗（`S-31`）、iOS `str0m` 局域网直连指示与 Face ID 解锁门禁（`S-32`）、安全基线自检卡（`S-33`）、v1 导入助手与 7 天影子压测切流核对单（`S-34`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **多 Host 并发连接池与 `(host_id, event_seq)` 零脑裂隔离（`MultiHostConnectionPool`）**：在 `crates/cc-client-core/src/pool.rs` 落地多宿主机并发连接池，同时管理多台已配对宿主机（如 `MacBook-Pro` 与 `Win11-Workstation`），每台宿主机独占独立 `HostTransport`、`sync_cursors(host_id)` 与事件订阅协程，经 `ClientBridge::subscribeEvents('*', onBatch)` 合并推送；单台宿主机休眠、断网或被吊销时，其余在线宿主机事件流与写指令 0 阻塞、0 串台，且离线主机已缓存视图 `< 2 ms` 秒开只读。
2. **跨机统一待办收件箱原地清零与 `< 16 ms` 跨机跳转**：用户在桌面打开「统一待办收件箱」或在 iPhone 底部点击 `收件箱` Tab，一屏俯瞰所有宿主机上积压的监督升级、权限审批、DAG 计划、规则同步与设计稿待采用项；可直接原地点击批准/拒绝/采用（自动按 `item.hostId` 发送至对应宿主机或离线密文信箱），或点击 `[跳转任务会话]` `< 16 ms` 切换宿主机并直达对应工程流；任意终端裁决后，其余终端收件箱 `< 100 ms` 实时消解该条目。
3. **单任务静音（`SetTaskMute`）与全局免打扰防轰炸闭环（`B-07`）**：完整闭环 `ClientCommand::SetTaskMute { task_id, muted_until_ms }` 写入 `tasks.muted_until_ms`（零 Schema 迁移），宿主机发射 `DomainEvent::TaskMuteUpdated` 并同步桌面副本；宿主机 VAPID 推送调度器对已静音任务（`muted_until_ms == -1` 或 `> now_ms`）及全局免打扰时段内非致命告警执行静默抑制，同时保留任务在应用内收件箱的可见性（标示 `已静音` 徽标），彻底防刷屏又不漏单。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（收件箱已清零）** | 所有已配对宿主机均无待决项（或当前筛选下为 0） | 收件箱内呈 `<EmptyState />`（若仅被静音过滤隐藏，显示一键 `[显示 N 条已静音待办]`） | `全部宿主机待办已清零，所有运行中的任务当前无需人工干预` | 切换筛选或等待新事件到达 |
| **2. `Loading`（多主机聚合同步 / 原地决策中）** | 打开收件箱或原地点击批准/拒绝/静音 | 已缓存副本 `< 2 ms` 直出；写提交遵守 `0–150 ms` 静默锁 / `150 ms–5 s` 行内阶段文案 / `> 5 s` 双逃生舱 | `正在向 Win11-Workstation 提交审批决策…` / `正在更新任务静音状态…` | 确认后条目平滑移出收件箱并更新角标 |
| **3. `Ready`（跨机待办队列就绪）** | 存在 `>= 1` 条跨机未决项 | 多宿主机胶囊条 + 统一收件箱列表（`min-width: 0`、`> 50` 项切 `<VirtualList />`），每行带宿主机徽标、类型徽标、等待时长（`tabular-nums`）、拒绝居左 / 放行居右动作与 `[跳转任务会话]` | `Win11-Workstation · 权限审批 · 等待 2m · 拒绝 / 批准并执行` | 原地决策、静音任务或跳转会话 |
| **4. `Optimistic / Streaming`（多机实时涌入与跨端并发消解）** | 新待办从任意宿主机到达或另一终端刚刚完成裁决 | 新条目按紧急度平滑插入、不打断用户当前阅读滚位；他端已裁决条目 `< 100 ms` 转为淡色已消解态并自动移出，不弹红框 | `已由 MacBook-Pro 批准并执行，收件箱已自动同步` | 自动移出或点击跳转查看结果 |
| **5. `Offline-Queued`** | 对离线宿主机上的待办原地执行决策或设置静音 | 经 `S-05` 路由至目标宿主机的 `Sealed Offline Mailbox` 加密排队，行内显示离线排队徽标与 `[撤回]` | `Win11-Workstation 当前离线，决策已加密暂存至该机离线信箱` + `[撤回]` | 目标宿主机上线执行或点击 `[撤回]` |
| **6. `Error-Recoverable`** | 目标待办已被他端裁决（`APPROVAL_ALREADY_RESOLVED` / `PLAN_ALREADY_DECIDED`）、目标任务终态或网络写失败 | 收件箱顶部呈 `<ErrorBanner stacked />`（三要素：摘要 + 归属宿主机名 + 一键动作） | `该审批已由其他设备处理，收件箱将自动刷新最新状态` + `[同步最新状态]` | 点击一键同步或重试 |
| **7. `Guarded / Disabled`** | 对已完结/已取消任务尝试设置静音，或某宿主机处于 `IncompatibleMajor` 主版本不兼容态 | 对应操作置 `<Button disabledReason="..." />` | `已完结任务无需设置通知静音` / `宿主机主版本不兼容，请升级后再操作` | 切换其他活跃任务或升级宿主机 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `多宿主机切换胶囊` | 顶栏 / 移动抽屉顶部 | 已配对 `>= 1` 台宿主机 | 切换激活 `selectedHostId` 并按需触发 `listProjects` / `listTasks` / `listQuotas` / `listPendingApprovals` | `< 2 ms` 直接切出本地多机副本缓存，无全屏闪烁 | 单机刷新失败保留缓存并局部提示 |
| `[+ 配对新宿主机]` 按钮 | `MultiHostSwitcher` 尾部 | 始终可用 | 打开现有 `PairingWizardOverlay` 发起新宿主机二维码/短码 SAS 配对（`S-04`） | `< 16 ms` 打开并聚焦，关闭后焦点归还触发钮 | 配对失败沿用 `S-04` 错误恢复 |
| `统一待办收件箱` 入口（桌面顶栏 / iOS 底栏 ① `收件箱`） | 顶栏 / 移动根底栏 | 已配对 `>= 1` 台宿主机 | 打开 `UnifiedInboxOverlay`（桌面 Modal / 移动主视图），调用 `ClientBridge::listUnifiedInbox()` 读取全量跨机未决投影 | `< 16 ms` 直出，焦点锁定、`Esc` 关闭归还触发钮 | 加载失败保留缓存并呈 `<ErrorBanner />` |
| `iOS 根底栏 ② 会话` 切换钮 | 移动根底栏 | 已配对 `>= 1` 台宿主机 | 本地切换回当前激活宿主机的活跃/最近任务会话列表视图 | `< 16 ms` 切换，保留全部草稿与滚位 | 无副作用 |
| `宿主机 / 类型筛选胶囊` & `[包含已静音]` 开关 | `UnifiedInboxOverlay` 顶栏 | 面板打开 | 纯本地内存过滤跨机未决队列 | `< 16 ms` 切换过滤结果 | 无副作用 |
| `原地一键批准 / 采用 / 拒绝`（桌面 `⌘↵`） | `UnifiedInboxOverlay` 待办行 | 目标项仍为 `pending` 且归属宿主机非 `IncompatibleMajor` | 按类型经 `sendCommand(item.hostId, ResolveApproval \| DecidePlan \| DecideAgentsMdSync \| AdoptAsset \| ResolveSupervisorEscalation)` | `< 150 ms` 静默锁；`150 ms–5 s` 行内阶段文案；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]` | 失败恢复按钮态并呈 `<ErrorBanner />`（含目标宿主机名） |
| `跳转任务会话` | `UnifiedInboxOverlay` 待办行 | 存在 `(item.hostId, item.projectId, item.taskId)` | 切换 `selectedHostId = item.hostId` + 选中 `projectId` / `taskId` 并关闭收件箱浮层 | `< 16 ms` 直达目标宿主机工程流 | 目标任务不可用时呈温和提示 |
| `单任务静音菜单` (`1 小时` / `24 小时` / `永久静音` / `恢复通知`) | 任务顶栏 / 收件箱待办行 | 任务非终态且目标宿主机非 `IncompatibleMajor` | `sendCommand(hostId, SetTaskMute { task_id, muted_until_ms })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在更新任务静音状态…`；`> 5 s` 双逃生舱 | 失败回滚原静音徽标并呈 `<ErrorBanner />` |
| `调整全局免打扰` | 收件箱顶栏 DND 状态条 | 已选中宿主机 | 打开 `HostDoctorSettingsOverlay` 并定位至「通知与免打扰」区 | `< 16 ms` 打开，关闭后焦点归还 | 无副作用 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 顶栏展示紧凑多宿主机切换胶囊（`28/32px`）+ `[收件箱 N]` 触发按钮；点击打开 `640px` `<ResponsiveOverlay desktopVariant="modal" desktopSize="medium" />`（`min-width: 0`、`> 50` 项切 `<VirtualList />`） | 根视图底部常驻 `56px + env(safe-area-inset-bottom)` 拇指导航栏（本切片先显露已闭环的 **① `收件箱`** 与 **② `会话`** 两大入口，绝不渲染 `S-30` 看板空壳！）；收件箱每行操作按钮 **拒绝居左、放行居右 `>= 48px`**，所有热区 `>= 44×44px` |
| **键盘 / 焦点 / 软键盘** | `:focus-visible` `2px` `--ring-focus`；`Esc` 关闭收件箱并归还焦点至触发钮（绝不中断运行中任务）；聚焦待办项支持 `⌘↵` 快速批准 | 禁用 `autoFocus`；进入具体任务详情流时自动隐藏根底栏释放垂直空间；返回根视图恢复底栏 |
| **破坏性确认** | 静音与原地拒绝均无不可逆数据毁坏；静音随时可一键恢复通知 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 多主机切换严格按 `hostId + taskId` 隔离所有 Composer、Diff 评论与审批改写草稿，切换宿主机 0 串写 | 同左，所有未提交草稿锁存于 `pinned_vault` 永不淘汰 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| `Win11-Workstation` 突然断网离线，同时 `MacBook-Pro` 持续高速流式输出与产生审批 | `MultiHostConnectionPool` 隔离两机 transport 与 `sync_cursors`；`MacBook-Pro` 延迟与吞吐 0 抖动；`Win11` 缓存任务与待办保持可读，对其操作自动路由至 `Win11` 独立离线密文信箱 |
| 桌面端打开「统一待办收件箱」准备批准 `Win11` 审批，iPhone 提前 50ms 完成批准 | `Win11` 单写 Actor 原子落定并发射 `ApprovalResolved`；桌面端经 `subscribeEvents('*')` `< 100 ms` 平滑消解该行并递减角标，0 报错、0 重复执行 |
| 桌面端与 iPhone 同时对同一 `task_id` 切换静音时长（1 小时 vs 永久静音） | 宿主机按 `client_cmd_id` 顺序提交最新 `muted_until_ms` 并广播 `TaskMuteUpdated`，双端 `< 100 ms` 收敛一致 |
| 离线期间入队的 `SetTaskMute` 在重连时目标任务已完结 | `offline_guard.rs` 命中 `OfflineSkipReason::TaskTerminal`，正常 ACK 销毁离线密文并广播 `OfflineCommandSkipped`，0 报错 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，严守 `CS-09` 单真源与 Workspace DAG，全量 `#[serde(default)]`）**：
  - 完整闭环既有 `ClientCommand::SetTaskMute { task_id: String, #[serde(default)] muted_until_ms: Option<i64> }`（`None` 取消静音、`-1` 永久静音、`> 0` 到期毫秒时间戳）；
  - `TaskDetail` 以 `#[serde(default)]` 新增 `muted_until_ms: Option<i64>`；
  - `DomainEvent` 新增 `TaskMuteUpdated { muted_until_ms: Option<i64> }`（同步覆盖全部 4 处 `SecretRedactor` 脱敏匹配分支）；
  - 在 **`crates/cc-protocol/src/domain.rs`**（`#[derive(TS)] #[ts(export)]`，经 `cc-protocol/src/lib.rs` 统一导出供桌面与 WASM 共享，零手写重复 TS）新增：
    - `PendingApprovalSummary { approval_id: String, task_id: String, session_id: String, risk: RiskLevel, tool_name: String, input_json: String, supports_updated_input: bool, #[serde(default)] session_trust_prefix: Option<String>, #[serde(default)] hibernated: bool, created_at_ms: i64 }`；
    - `UnifiedInboxKind`（`SupervisorEscalation` / `Approval` / `Plan` / `AgentsMdSync` / `DesignAsset`）；
    - `UnifiedInboxItem { item_id: String, host_id: String, host_alias: String, project_id: String, task_id: String, task_title: String, kind: UnifiedInboxKind, urgency_rank: u8, summary: String, muted: bool, created_at_ms: i64, #[serde(default)] approval_id: Option<String>, #[serde(default)] plan_id: Option<String>, #[serde(default)] proposal_id: Option<String>, #[serde(default)] asset_blake3_hex: Option<String>, #[serde(default)] escalation_id: Option<String> }`（强类型携带 5 类原地裁决所需实体目标 ID）；
  - `crates/cc-db/src/host_store.rs` 与 `crates/cc-db/src/replica_store.rs` 新增只读查询 `list_pending_approvals`（直读既有 `approvals` 与 `replica_approvals` 表，支撑非活跃宿主机及刷新后的原地审批与 `S-31` 悬浮审批窗）；
  - `ClientBridge`（`apps/client/src/bridge/types.ts`）新增只读查询 `listPendingApprovals(hostId: string): Promise<PendingApprovalSummary[]>` 与 `listUnifiedInbox(hostId?: string): Promise<UnifiedInboxItem[]>`；
  - `crates/cc-engine/src/offline_guard.rs` 注册 `SetTaskMute` 终态前置校验（`OfflineSkipReason::TaskTerminal`）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**（`SUPPORTED_USER_VERSION` 维持 `2`），直接读写 `0001_host_init.sql` 已冻结的 `tasks.muted_until_ms` 字段，并在桌面 `SqliteClientReplicaStore` 通过 `replica_events` 投影最新 `TaskMuteUpdated` 状态（不修改 `0001_client_replica_init.sql`）。
- **新增结构化 `ErrorCode` 映射**：复用既有 `APPROVAL_ALREADY_RESOLVED`、`PLAN_ALREADY_DECIDED`、`TASK_ALREADY_IDLE`、`PROTOCOL_MAJOR_MISMATCH`、`DEVICE_REVOKED`（零多余错误码膨胀）。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-29-dual-host-pool-zero-split-brain`：同时挂载 `MacBook-Pro`（在线 IPC）与 `Win11-Workstation`（在线 P2P → 中途断网离线）两台宿主机，验证切换宿主机 `< 2 ms`、`Win11` 离线不阻塞 `MacBook-Pro` 流式输出，且 `hostId + taskId` 草稿 100% 隔离；
- [x] `scenario-29-unified-inbox-cross-host-decision-and-jump`：双机并发产生审批、DAG 计划、监督升级与设计稿待采用项 → 在「统一待办收件箱」原地批准 `Win11` 审批、跳转 `MacBook-Pro` 计划任务、他端并发裁决 `< 100 ms` 自动消解、离线机决策入离线信箱并可撤回；
- [x] `scenario-29-task-mute-and-dnd-suppression`：对活跃任务设置 `静音 1 小时` / `永久静音` → 断言宿主机 VAPID 推送抑制生效、收件箱默认归入静音筛选并支持一键恢复通知。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace -- --test-threads=2` 100% 通过（含 `cc-client-core` 多 Host 连接池并发事件合并与离线隔离测试、`cc-engine` `SetTaskMute` + VAPID 抑制 + 离线终态守卫测试）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B`（实测 `385,554 B`）+ `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`（放行/拒绝主钮 `>= 48px`）、输入字号 `>= 16px`
  - [x] Zero-Stub 断言：`S-30`–`S-34` 未来 UI（`全局看板`、`全局额度大盘`、`归档与清理`、`⌘K` 面板、`str0m`、`Face ID`、`导入 v1`）**0% 渲染**

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`7544cfc`
- **Spec Reviewer（对照本规格卡）**：`PASS`（R4 独立核验 `0` 缺陷，覆盖 `UC-16`/`B-04`/`B-07`/`DG-3`/`FD-1`/`FD-6.2`/`FD-7`/`domain-spec.md` §1.1 & §1.3）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（R4 独立核验 `0` 违规，`check-ui-standards.mjs` 0 违规、81/81 CSS 类 0 死样式、全量生命周期与连接清理 0 泄漏）
- **视觉截图抽检结论（4 象限）**：`PASS`（高清抽检 12 张 `@2x` 截图：`s29-{multi-host-inbox,offline-host-isolation,task-mute-dnd}-{desktop-dark,desktop-light,ios-dark,ios-light}.png`，深浅双色、双机胶囊、统一收件箱、离线隔离排队与单任务静音底部表单 0 溢出 0 裁剪 0 未来空壳）
