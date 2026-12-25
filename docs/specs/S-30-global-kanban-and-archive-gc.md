# 微切片规格卡：`S-30 · 跨机 7 列全局看板、全局额度大盘与历史任务归档 / Worktree 脏保护垃圾回收`

- **切片编号**：`S-30`
- **覆盖主流场景（`UC`）**：`UC-16`（跨 Win11 + Mac 多宿主机「7 列全局看板」与「全局额度大盘」缓存 `< 2 ms` 秒切俯瞰全局；对终态任务执行可逆归档 `ArchiveTask`，并在「归档与空间治理」面板经 `previewWorktreeGc` 安全扫描过期 Worktree、大附件与私有检查点引用，对含未提交/未推送改动的脏目录强制默认排除保护，强删必走 `Arm-to-Confirm`，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/functional-details-spec.md](../functional-details-spec.md) `FD-4` §4.1 & `FD-7` §7.2）
- **受控功能边界（Non-Goals 红线）**：`B-07`, `DG-3`, `FD-4` §4.1, `CS-02`, `CS-10`（严禁静默自动删除任何含未提交变更或未推送分支提交的脏 Worktree；批量清理 `force_dirty: false` 必须 100% 跳过所有 `dirty_protected == true` 项，强删单个脏目录必经独立 `Arm-to-Confirm`（3 秒复位）且明示不可逆数据风险；归档任务绝不执行 `DELETE FROM event_log`，历史事件保持只追加可反查；严禁对运行中/待批/规划中的活跃任务执行归档或目录回收；本切片严禁提前渲染 `S-31` `⌘/Ctrl+K` 全局 FTS5 检索与桌面系统托盘/悬浮窗、`S-32` iOS `str0m` 局域网直连指示与 Face ID 门禁、`S-33` 安全基线自检卡或 `S-34` v1 导入/切流面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单）
- **所属里程碑**：`M4`（2/4，闭环 **跨机 7 列看板、全局额度大盘与脏 Worktree 0 误删 GC**）
- **前置依赖切片**：`S-09`, `S-16`, `S-20`, `S-29`
- **状态**：`Signed-Off`
- **预计代码增量**：`~1,300 LoC`（`crates/cc-engine/src/worktree_gc.rs`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/stream_pump.rs`、`apps/client/src/features/kanban/`、`apps/client/src/features/gc/`、`apps/client/e2e/s30-global-kanban-and-archive-gc.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/{worktree_gc.rs,stream_pump.rs,offline_guard.rs,lib.rs}`、`crates/cc-adapters/src/{claude.rs,mock.rs}`、`crates/cc-client-wasm/src/lib.rs`、`apps/client/src/bridge/`、`apps/client/src/features/{kanban,gc,pairing,projects,connection}/`、`apps/client/e2e/s30-global-kanban-and-archive-gc.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **跨宿主机「7 列全局看板（`GlobalKanbanView`）」**（桌面顶栏视图切换 `[会话流]` / `[全局看板]`；移动端 iOS 根底栏解锁 **③ `看板与主机`**，提供 7 列水平状态过滤胶囊 + 宿主机在线卡）：
    - 严格将 9 个 `TaskStatus` 确定性映射至 7 列：**① 排队就绪（`Queued`）｜ ② 规划编排（`Planning`）｜ ③ 等待决策（`AwaitingApproval`）｜ ④ 执行中（`Running`）｜ ⑤ 挂起待命（`PausedStandby`）｜ ⑥ 待审阅交付（`UnderReview`）｜ ⑦ 已完结 / 异常（`Completed` / `Failed` / `Cancelled`）**；
    - 支持按宿主机、项目、Harness 筛选与 `[显示已归档]` 开关；单列超 `50` 张卡片自动切 `<VirtualList />`（`min-width: 0`）；卡片展示宿主机徽标、项目与任务标题（`<MiddleTruncate />` + `translate="no"`）、执行器徽标与更新时间（`tabular-nums`），点击 `< 16 ms` 直达对应宿主机任务会话，终态列卡片直接提供 `[归档]` / `[取消归档]`；
  - **跨宿主机「全局额度大盘（`GlobalQuotaDashboard`）」**（桌面顶栏/左栏额度区 `[全局额度大盘]` 入口打开 `<ResponsiveOverlay desktopSize="medium" />`；移动端 iOS 根底栏解锁 **④ `额度与设置`** 总览）：
    - 聚合全部已配对宿主机的 `QuotaSnapshotDto`，按 `Equivalence Group (opus-5.5)` 与 `Harness × Channel` 分组呈现进度条、健康徽标（`< 80%` 健康 / `>= 80%` 共享额度保护降频 / `100%` 耗尽）、重置倒计时（`tabular-nums`）与离线宿主机缓存采样时间；
  - **「归档与空间治理（Worktree / 大附件 GC）」面板（`WorktreeGcOverlay`）**（入口位于全局看板顶栏与 `Host Doctor & Settings` 空间治理区）：
    - 调用 `ClientBridge::previewWorktreeGc(hostId)` 扫描终态/已归档任务，列出每项候选的分支名与 `worktree_path`（`<MiddleTruncate />` + `translate="no"`）、预计回收体积（`tabular-nums`）与保护态徽标（`安全可回收` 翡翠 vs `含未合并/未推送改动 · 默认排除` 琥珀）；
    - 提供 **`[一键回收 N 项安全空间]`**（固定 `force_dirty: false`，绝不触碰任何脏项）与单行脏项显式强删按钮 **`[强制清理脏 Worktree]`**（强制经 `<Button armToConfirm />` 3 秒复位，`force_dirty: true`）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：`⌘/Ctrl+K` 全局 FTS5 检索面板与桌面系统托盘/悬浮审批窗（`S-31`）、iOS `str0m` 局域网直连指示与 Face ID 门禁（`S-32`）、安全基线自检卡（`S-33`）、v1 导入助手与 7 天影子压测切流核对单（`S-34`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **缓存 `< 2 ms` 跨机 7 列全局看板与全局额度大盘**：桌面用户一键从单任务工程流切入「7 列全局看板」或在 iPhone 点击底栏 `看板与主机` / `额度与设置`，直接从多主机本地副本（`< 2 ms`）俯瞰 `Win11-Workstation` + `MacBook-Pro` 上全部任务的生命周期分布与四大 Harness 多订阅额度态势；点击任意看板卡片 `< 16 ms` 跳转目标宿主机任务流。
2. **终态任务可逆归档（`ArchiveTask`）**：对 `Completed` / `Failed` / `Cancelled` 终态任务点击 `[归档]`，宿主机原子写入 `tasks.archived_at_ms` 并广播 `DomainEvent::TaskArchived`（零 Schema 迁移、零 `DELETE FROM event_log`）；归档后默认从日常侧栏与看板隐藏保持清爽，随时勾选 `[显示已归档]` 可查阅与一键 `[取消归档]`；尝试归档活跃任务被后端结构化拒止（`TASK_NOT_TERMINAL_FOR_ARCHIVE`）。
3. **脏改动零误删的 Worktree 与大附件空间回收（`previewWorktreeGc` + `ExecuteWorktreeGc`）**：宿主机在 `crates/cc-engine/src/worktree_gc.rs` 遍历已归档/终态 `Worktree` 任务，实跑 `git status --porcelain` 与未推送/未合并提交检查计算 `dirty_protected` 与总占用字节（Worktree + `.agents/task/assets/`）；安全批量回收仅清理 `dirty_protected == false` 的目录并同步修剪私有检查点命名空间 `refs/cc-agent/checkpoints/<task_id>/*`（`FD-4` §4.1）；含未合并改动的脏 Worktree 后端在 `force_dirty == false` 下硬拒（`WORKTREE_DIRTY_PROTECTED`），仅在用户逐条完成 3 秒 `Arm-to-Confirm` 显式授权 `force_dirty: true` 后方可执行删除并汇报释放字节数。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（看板无任务 / 暂无可回收空间）** | 当前筛选下 0 任务，或 `previewWorktreeGc` 返回 0 候选 | `<EmptyState />` | `当前筛选条件下暂无任务` / `当前宿主机所有历史 Worktree 与大附件均已整洁，无需空间回收` | 放宽筛选条件或关闭面板 |
| **2. `Loading`（扫描 Worktree 脏状态 / 执行清理或归档）** | 打开 GC 面板扫描或点击回收/归档 | 看板 `< 2 ms` 直出缓存；GC 扫描呈 `<Skeleton />`；写提交遵守 `0–150 ms` / `150 ms–5 s` / `> 5 s` 三段包络 | `正在扫描历史 Worktree 脏状态与大附件占用…` / `正在回收安全 Worktree 并修剪私有检查点…` | 渲染扫描结果或回收完成释放摘要 |
| **3. `Ready`（7 列看板、额度大盘与 GC 清单就绪）** | 存在任务/额度/GC 候选 | 7 列看板（单列 `> 50` 切 `<VirtualList />`）+ 额度健康进度条（`tabular-nums`）+ GC 清单（安全项默认勾选、脏项琥珀徽标默认排除） | `共扫描 6 项历史 Worktree：4 项安全可回收（约 312.4 MiB），2 项含未合并改动已默认保护` | 跳转任务、归档或执行安全回收 |
| **4. `Optimistic / Streaming`（多机状态流转与回收完成反馈）** | 任务跨列迁移或 GC 完成释放空间 | 卡片随 `EventEnvelope` 实时跨列更新；GC 完成后顶部展示释放统计条（`tabular-nums`） | `已完成空间回收：清理 4 个过期 Worktree，释放 312.4 MiB，跳过 2 个脏改动目录` | 自动刷新剩余候选列表 |
| **5. `Offline-Queued`** | 对离线宿主机任务执行 `ArchiveTask`（注：`ExecuteWorktreeGc` 需在线实扫脏状态，离线置 `Guarded`） | `ArchiveTask` 经 `S-05` 加密入目标主机离线信箱排队并可 `[撤回]`；离线主机看板/额度正常展示缓存并标注 `离线缓存` | `Win11-Workstation 当前离线，任务归档指令已加密暂存至离线信箱` + `[撤回]` | 目标宿主机上线执行或点击 `[撤回]` |
| **6. `Error-Recoverable`** | 归档活跃任务（`TASK_NOT_TERMINAL_FOR_ARCHIVE`）、未经 `force_dirty` 清理脏目录（`WORKTREE_DIRTY_PROTECTED`）或文件锁占用删除失败 | `<ErrorBanner stacked />`（三要素：摘要 + 宿主机 + 一键动作） | `该 Worktree 存在未提交或未推送的代码改动，已拒绝批量删除以防代码丢失` + `[重新扫描]` | 重新扫描或逐条经 `Arm-to-Confirm` 处理 |
| **7. `Guarded / Disabled`** | 活跃任务禁归档、宿主机离线禁执行 GC、或安全可回收项为 0 时批量回收钮禁用 | `<Button disabledReason="..." />` | `请先完结或取消任务后再归档` / `宿主机离线，恢复在线后可执行 Worktree 实时脏检与清理` / `当前无安全可回收项（脏改动目录需逐条确认）` | 满足条件后解锁 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `会话流 / 全局看板` 切换（桌面顶栏 / iOS 底栏 ③） | 顶栏 / 移动根底栏 | 已配对 `>= 1` 台宿主机 | 本地切换视图，直接读取多主机副本缓存 | `< 2 ms` 秒切，无重拉卡顿 | 无副作用 |
| `看板宿主机 / 项目 / Harness / 已归档` 筛选 | `GlobalKanbanView` 顶栏 | 看板激活 | 纯本地多维过滤 7 列卡片 | `< 16 ms` 更新列计数与卡片 | 无副作用 |
| `7 列水平状态过滤胶囊` & `宿主机在线卡`（移动端） | iOS 根底栏 ③ `看板与主机` | 移动端看板视图激活 | 纯本地切换单列展示的 7 个状态分区，或点击宿主机卡快速按该机筛选并查在线/RTT 状态 | `< 16 ms` 切换过滤，零横向溢出 | 无副作用 |
| `看板任务卡片` | `GlobalKanbanView` 各列 | 存在 `(hostId, projectId, taskId)` | 切换激活宿主机与任务并切回工程流视图 | `< 16 ms` 直达任务会话 | 目标不可用呈温和提示 |
| `归档 / 取消归档` | 看板终态列卡片 / 侧栏终态任务 | 任务处于 `Completed \| Failed \| Cancelled` | `sendCommand(hostId, ArchiveTask { task_id, archive })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在更新任务归档状态…`；`> 5 s` 双逃生舱 | 失败恢复原归档状态并呈 `<ErrorBanner />` |
| `全局额度大盘`（桌面入口 / iOS 底栏 ④） | 顶栏 / 左栏 / 移动根底栏 | 已配对 `>= 1` 台宿主机 | 读取全部宿主机 `QuotaSnapshotDto` 聚合渲染（在线按需刷新 `listQuotas`） | `< 2 ms` 缓存直出，分组呈现等价组与倒计时 | 单机拉取失败保留缓存并标明采样时间 |
| `归档与空间治理 (Worktree GC)` 入口 & `[重新扫描]` | 看板顶栏 / 设置中心 | 已选定宿主机 | `ClientBridge::previewWorktreeGc(hostId)` | `< 150 ms` 无转圈直出；`150 ms–5 s` 扫描骨架；`> 5 s` 行内浮现 `[取消并保留上次结果]` / `[重试扫描]` | 失败呈 `<ErrorBanner />` 与 `[重试扫描]` |
| `安全候选行勾选复选框` | `WorktreeGcOverlay` 列表行 | 仅对 `dirty_protected === false` 项开放批量勾选（脏项强制不可加入批量回收） | 纯本地切换 `selectedSafeTaskIds` 集合并实时汇总待释放字节数（`tabular-nums`） | `< 16 ms` 更新勾选态与主按钮计数 | 无副作用 |
| `一键回收 N 项安全空间` | `WorktreeGcOverlay` 底栏 | 宿主机在线且已选安全项数 `>= 1`（自动排除所有 `dirty_protected == true` 项） | `sendCommand(hostId, ExecuteWorktreeGc { task_ids, force_dirty: false })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在回收安全 Worktree…`；`> 5 s` 取消逃生舱（GC 需实时脏检，不盲入离线信箱） | 失败保持清单不变并呈 `<ErrorBanner />` |
| `强制清理脏 Worktree`（`Arm-to-Confirm` 3s 复位） | `WorktreeGcOverlay` 脏保护行 | 宿主机在线；强制二次武装明示将永久丢失未合并/未推送改动 | `sendCommand(hostId, ExecuteWorktreeGc { task_ids: [taskId], force_dirty: true })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在强制清理指定 Worktree…`；`> 5 s` 取消逃生舱 | 失败呈 `<ErrorBanner />` 并建议检查进程/文件锁 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 主区横向 7 列看板（可横向平滑滚动、列宽紧凑一致、每列独立垂直滚轴且 `> 50` 项切 `<VirtualList />`）；全局额度大盘与 Worktree GC 以 `640px` `<ResponsiveOverlay desktopVariant="modal" desktopSize="medium" />` 呈现 | 根底栏 4 入口全部闭环（**① 收件箱 ｜ ② 会话 ｜ ③ 看板与主机 ｜ ④ 额度与设置**）；移动端看板采用顶部 7 状态横向胶囊切换单列全宽卡片（0 水平溢出、`min-width: 0`）；GC 面板为 Bottom Sheet（`overscroll-behavior: contain`），全部按钮 `>= 44px`、主清理钮 `>= 48px` |
| **键盘 / 焦点 / 软键盘** | `:focus-visible` `2px` `--ring-focus`；`Esc` 栈顶关闭 GC/额度浮层并归还焦点至触发钮 | 禁用 `autoFocus`；输入框与筛选控件字号 `>= 16px` 防 Safari 聚焦放大，贴合 `visualViewport` 并启用中文 IME 双守卫 |
| **破坏性确认** | 安全批量回收仅删已验证干净目录；脏 Worktree 强删强制 `<Button armToConfirm />`（3s 自动复位）并高亮分支与未合并警告 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 看板与会话流来回切换绝不清空任意任务正在编写的 Composer 草稿 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| `previewWorktreeGc` 扫描时某 Worktree 为干净，但在用户点击「一键回收」前外部 IDE 写入了未提交新文件 | 宿主机在 `ExecuteWorktreeGc` 写锁内**执行二次实时脏检（TOCTOU 防护）**：检测到新变脏且 `force_dirty == false` 时立即跳过该项并归入 `skipped_dirty_task_ids`（或全部脏则返回 `WORKTREE_DIRTY_PROTECTED`），绝不误删用户新改动 |
| 桌面端与 iPhone 同时点击归档同一终态任务或同时触发 GC | 宿主机单写 Actor 按 `client_cmd_id` 顺序幂等落定，第二次执行对已清理目录平滑收敛无崩溃，双端 `< 100 ms` 同步最新 `TaskArchived` / `WorktreeGcExecuted` 状态 |
| 某宿主机离线时在看板切换至该主机筛选或查看全局额度大盘 | 100% 读取本地副本缓存 `< 2 ms` 秒显，明确展示离线徽标与最后同步时间；禁止对离线主机发起实时 Worktree GC |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 完整闭环既有 `ClientCommand::ArchiveTask { task_id, archive }`, `ClientCommand::ExecuteWorktreeGc { task_ids, force_dirty }`, `WorktreeGcCandidate { task_id, branch_name, worktree_path, dirty_protected, approx_bytes }` 与 `ClientBridge::previewWorktreeGc(hostId)`；
  - `TaskDetail` 以 `#[serde(default)]` 新增 `archived_at_ms: Option<i64>`；
  - `WorktreeGcCandidate` 以 `#[serde(default)]` 增量扩展 `task_title: Option<String>`、`dirty_reason: Option<String>`、`archived: bool`、`asset_bytes: u64`（向后兼容 100%）；
  - `DomainEvent` 新增 `TaskArchived { archived: bool, archived_at_ms: Option<i64> }` 与 `WorktreeGcExecuted { cleaned_task_ids: Vec<String>, skipped_dirty_task_ids: Vec<String>, freed_bytes: u64 }`（覆盖全部 4 处 `SecretRedactor` 脱敏分支）；
  - `OfflineSkipReason` 新增 `TaskNotTerminal`（自动 `ts-rs` 导出并补齐 `apps/client/src/features/connection/routeFormatting.ts::formatOfflineSkipReason` 映射），`crates/cc-engine/src/offline_guard.rs` 注册 `ArchiveTask` 因果前置校验（离线入队归档时若目标任务仍处于非终态活跃态则发射 `OfflineCommandSkipped { reason: TaskNotTerminal }` 并正常 ACK 销毁密文）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**（`SUPPORTED_USER_VERSION` 维持 `2`），直接复用 `0001_host_init.sql` 已冻结的 `tasks.archived_at_ms` 与 `idx_tasks_archived` 索引，桌面副本经 `replica_events` 投影 `TaskArchived` / `WorktreeGcExecuted`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `TASK_NOT_TERMINAL_FOR_ARCHIVE` | 尝试归档或 GC 仍处于活跃非终态的任务 | `任务尚未完结，请先完成或取消后再归档与清理` | `[跳转任务会话]` |
| `WORKTREE_DIRTY_PROTECTED` | `force_dirty == false` 下尝试回收含未提交/未推送改动的脏 Worktree（含 TOCTOU 二次脏检命中） | `该 Worktree 含未合并或未推送改动，已默认保护防止代码丢失` | `[重新扫描]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-30-global-kanban-7-columns-and-quota-overview`：双宿主机（`MacBook-Pro` + `Win11-Workstation`）覆盖全部 7 列状态与多通道额度，验证 `< 2 ms` 缓存切换、多维筛选、`< 16 ms` 点击卡片跨机跳转会话及全局额度大盘倒计时；
- [x] `scenario-30-archive-task-and-reversible-filter`：终态任务归档与取消归档，断言活跃任务不可归档、历史 `event_log` 条数 `0` 减少；
- [x] `scenario-30-worktree-gc-dirty-protection-and-toctou`：构造 2 个干净已合并 Worktree + 1 个未提交脏 Worktree + 1 个未推送提交分支 Worktree → 断言批量 `[一键回收安全项]` 仅回收 2 个干净目录并修剪 `refs/cc-agent/checkpoints/`、2 个脏目录 100% 完好留存（含 TOCTOU 二次脏检）；随后对单条脏目录经 3 秒 `Arm-to-Confirm` 强制清理成功并汇报释放字节数。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace -- --test-threads=2` 100% 通过（含真实临时 Git 仓库 Worktree 脏检、TOCTOU 防护、私有检查点引用修剪与 `ArchiveTask` 垂直测试）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`（主钮 `>= 48px`）、输入字号 `>= 16px`
  - [x] Zero-Stub 断言：`S-31`–`S-34` 未来 UI（`⌘K` 面板、托盘悬浮窗、`str0m`、`Face ID`、`安全基线自检`、`导入 v1`）**0% 渲染**

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`227e043`
- **Spec Reviewer（对照本规格卡）**：`PASS`（R2 独立复审 `0` 缺陷：R1 3 项问题——`WorktreeGcOverlay` 跨主机状态隔离与防回弹、`ProjectSidebar` 归档三段包络/错误显式呈报与离线撤回、看板跳转切回工程流及离线不可达提示——均已 100% 修复并覆盖单测；真实 Git 仓库垂直测试验证 `ArchiveTask` 零删 `event_log`、脏 Worktree 零误删与 TOCTOU 防护）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（R2 独立复审 `0` 违规：`cargo clippy -D warnings` 0 告警、`check-ui-standards.mjs` 0 违规、零内联 `style={{}}`、零硬编码间距/色值、`(pointer: coarse)` 触控热区完整、`.cc-tabular` 全覆盖、WASM `gzip -9 = 387,829 B < 409,600 B`、`ZERO_BANNED_CRATES_PASS`、`ZERO_PROD_LEAK_PASS`）
- **视觉截图抽检结论（4 象限）**：`PASS`（12 张 `@2x` 四象限高分辨率实机截图全部抽检通过：7 列看板、全局额度大盘、脏保护 Worktree GC 面板在 Desktop `1440×900` 与 iOS `390×844` Dark/Light 均 0 裁切、0 溢流、0 未来占位 UI；已自动签收 `Auto /goal`）
