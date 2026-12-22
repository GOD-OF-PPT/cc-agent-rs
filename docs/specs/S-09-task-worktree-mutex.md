# 微切片规格卡：`S-09 · Task 生命周期、隔离 Git Worktree 与同目录写互斥守卫`

- **切片编号**：`S-09`
- **覆盖主流场景（`UC`）**：`UC-04`（任务创建、隔离 Worktree 自动建删与主目录并发写防踩踏，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-05`（严格遵循 `FD-5` 单任务最多 `1` 个隔离 Worktree，禁止嵌套孙级 Sub-Worktree；仅负责本地 Git Worktree 与 `.agents/task/` 隔离管理，不代管云端 Issue/工单系统）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`
- **前置依赖切片**：`S-06`, `S-08`
- **状态**：`✅ 已签收收官 (M1 3/11 · /goal 自动签收)`
- **预计代码增量**：`~800 LoC`（`crates/cc-engine/src/task_manager.rs`、`crates/cc-engine/src/worktree.rs`、`apps/client/src/features/tasks/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/`、`crates/cc-engine/src/{task_manager.rs,worktree.rs,lease.rs}`、`apps/client/src/features/tasks/`、`apps/client/src/features/stream/`、`apps/client/e2e/s09-task-worktree-mutex.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 左侧 `240px` 侧栏正式展开完整 **`Project → Task` 两级树**（每个 `Project` 下展示 `+ 新建任务` 按钮与活跃/历史任务列表，含状态圆点、分支 `<MiddleTruncate />` 与 `Worktree / 主目录` 微标）；
  - **`新建任务` `<ResponsiveOverlay />`**：配置任务标题、工作模式（默认推荐 **`隔离 Worktree`** vs **`主目录 main_dir`**——若该仓 `main_dir` 已有活跃写任务实时标示占用并引导切回 `Worktree`）、基线分支（灰字标注 `继承自项目默认：main`）、执行器与权限级别（灰字标注继承来源，遵循 `FD-7` §7.1；单任务修改 `PermissionLevel` 绝不污染 `Project` 默认值）；
  - **主视图任务顶栏**：展示当前任务标题、状态 `<Badge />`、工作分支/模式标签、权限级别徽标与 **`取消任务`**（`Arm-to-Confirm` 防误点）；
  - **真多任务切换**：点击不同任务 `< 2 ms` 切换已缓存的无气泡工程流，并严格按 `hostId + taskId` 隔离 Composer 未发草稿与滚动位置（`Q4` / `FD-1`）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 审批待办红点与审批卡（`S-13`）、右栏 `380px` Diff/PTY 检查器（`S-14`/`S-15`）、Turn 回滚与交付收尾菜单（`S-16`）、未接入的 `AGY`/`Codex`/`Droid` 执行器选项（`S-17`/`S-18`/`S-19`）、左栏额度条（`S-20`）、外部会话区（`S-22`）、Goal HUD（`S-23`）、跨机看板与归档 GC（`S-30`）、`Cmd+K`（`S-31`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **一键隔离编码零污染（`UC-04`）**：用户在左侧栏点击某项目旁的 `+ 新建任务`，选择默认的「隔离 Worktree」，`cc-daemon` 自动从 `base_branch` 派生分支 `cc/<slug>-<short_id>` 与独立目录（统一位于 `<managed_worktree_root>/<project_id>/<task_id>`），初始化 `.agents/task/` 运行态工作目录并写入 `.git/info/exclude` 保持 `git status` 100% 干净，随后将当前无气泡工程流无缝绑定至该 `task_id`。
2. **主目录并发写硬互斥与 Worktree 租约基石（`FD-5`）**：若同一仓库的 `main_dir` 已存在活跃写任务（状态非 `Completed | Cancelled | Failed` 且非 `ReadOnly`），用户或另一设备再尝试于 `main_dir` 启动写任务时，宿主机原子拒单并返回 `WORKSPACE_MAIN_DIR_BUSY`，前端 `<ErrorBanner />` 一键提供 **`[改为隔离 Worktree 启动]`** 直接复用已填表单秒建成功；同时在 `cc-engine` 落地 `WorktreeAccessLease`（`1` `ExclusiveWriter` + `N` `SharedReader`），为 `M3` 五角色并发奠定不可破坏的写互斥底座。
3. **多任务切换 `< 2 ms` 零串草稿（`Q4`）**：在多个 `Task` 间切换时，每个 `Task` 拥有完全独立的事件流窗口、Composer 未发草稿与阅读滚动位（按 `hostId + taskId` 持久化于本地副本 / `pinned_vault`），刷新或重连后丝毫不丢失。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（项目下无任务）** | 选中某项目但其任务数为 0 | 中栏 `<EmptyState />` + 单一主按钮 `[在此项目新建任务]` | 标题：`cc-agent-rs 暂无任务`；说明：`每个任务默认在独立 Git Worktree 中运行，互不踩踏改动。` | 创建首个任务进入会话流 |
| **2. `Loading`（创建 Worktree / 切任务拉史）** | 提交 `CreateTask` 执行 `git worktree add` 或切换至未缓存老任务 | 新建弹层遵循 `0–150 ms` 静默锁 / `150 ms–5 s` 行内阶段文案；切换冷任务显示流内轻量 `<Skeleton />` | `正在准备隔离 Worktree 与任务分支…` / `正在载入任务历史…` | 收到 `TaskCreated` 自动切换并聚焦新任务 |
| **3. `Ready`（任务树与会话就绪）** | 任务已创建并处于 `Queued` / `PausedStandby` / `Completed` 等稳态 | 侧栏两级树高亮选中项；任务顶栏显示 `分支名 · Worktree` 与状态 `<Badge />` | `隔离 Worktree` / `主目录` / `空闲就绪` / `已完成` / `已取消` | 发送首条指令、切换任务或取消任务 |
| **4. `Optimistic / Streaming`** | 任务 `Running` 或取消任务请求在途 | 侧栏任务行点亮 `--accent-primary` 脉冲圆点；任务顶栏状态切为 `执行中`；取消钮使用 `Arm-to-Confirm` + `loadingDelayMs={150}` | `执行中` / `再次点击确认取消任务` / `正在取消任务…` | 终态事件落盘刷新状态 |
| **5. `Offline-Queued`** | 宿主机离线时在已有任务发指令，或尝试离线排队建任务 | 离线建任务显示琥珀黄信箱徽标与待同步占位行；支持 `[撤回]` | `宿主机离线 · 新建任务指令已加密入队（上线后自动建 Worktree）` + `[撤回]` | 宿主机上线执行或撤回 |
| **6. `Error-Recoverable`** | 触发 `WORKSPACE_MAIN_DIR_BUSY` 或 `GIT_WORKTREE_CREATE_FAILED` | `<ErrorBanner />`（三要素）并完整保留用户所填任务标题与参数 | `当前主目录已有活跃写任务，为防文件踩踏已阻断启动（MacBook-Pro）` + `[改为隔离 Worktree 启动]` | 点击一键切模式即刻重试建任务 |
| **7. `Guarded / Disabled`** | 标题空白、基线分支为空、或选定 `main_dir` 已被占用未切换 | 提交按钮 `<Button disabledReason="..." />` 置灰并给出内联一键切换链接 | `请输入任务标题` / `主目录正被「修复构建」占用，请切换隔离 Worktree` | 补全标题或切换至 `Worktree` |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `+ 新建任务`（`⌘N` / `Ctrl+N`） | 侧栏项目行 | 已选定有效 `Project` | 打开 `新建任务` `<ResponsiveOverlay />`，并加载 `getEffectiveSettings(hostId, projectId)` | `< 16 ms` 呈现表单并填充继承来源灰字 | `Esc` 触发 `isDirty` 保护 |
| `创建并开始` | `新建任务` 弹层 | `200 ms` 校验 `title.trim().length > 0`、`base_branch` 非空；若 `main_dir` 已有活跃写任务置 `Guarded` | `sendCommand(hostId, CreateTask)` | `< 150 ms` 静默锁；`150 ms–5 s` `正在准备隔离 Worktree…`；`> 5 s` 双逃生舱 | 失败（含 `WORKSPACE_MAIN_DIR_BUSY`）完整保留已填表单并呈 `<ErrorBanner />` |
| `改为隔离 Worktree 启动` | `WORKSPACE_MAIN_DIR_BUSY` 横幅 | 原表单参数有效 | 自动将 `work_mode` 覆写为 `Worktree` 并重新 `sendCommand(hostId, CreateTask)` | 同上 | 失败回退至表单并保留字段 |
| `任务列表项` | 左侧 `Project → Task` 树 | 无 | 切换 `activeTaskId`，读取本地缓存事件流与 `hostId + taskId` 专属草稿/滚动位 | `< 2 ms` 瞬时切换，零白闪、零串任务草稿 | 冷任务按 `fetchEventsBefore` 补齐 |
| `取消任务` | 任务顶栏（非终态任务） | 任务非 `Completed \| Cancelled` | 二次武装 `Arm-to-Confirm`（3s 复位）后 `sendCommand(hostId, CancelTask)` | `< 150 ms` 静默锁；`> 150 ms` `正在取消任务…` | 失败恢复原任务状态并呈 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 左侧常驻 `240px` `<SplitPane />` 展示 `Project → Task` 树；`新建任务` 为居中 Modal | 侧栏为左滑/顶栏按钮唤起的全高抽屉，选中任务后自动收起抽屉聚焦主对话流；`新建任务` 为 Bottom Sheet |
| **键盘 / 焦点 / 软键盘** | `⌘N`/`Ctrl+N` 新建任务，`⌘B`/`Ctrl+B` 折侧栏；树节点支持 `↑`/`↓`/`Enter` 键盘切换 | 禁 `autoFocus`；任务树每行热区 `>= 48px`；输入框 `>= 16px` |
| **破坏性确认** | `取消任务` 使用 `Arm-to-Confirm`（3s 复位） | `取消任务` 使用 `Arm-to-Confirm`（大触控热区） |
| **草稿隔离与脏表单保护（`CS-07`）** | 切换任务自动将当前 Composer 文本与滚动位写入 `hostId + taskId` 槽；`新建任务` `isDirty` 受 `Esc` 保护 | 同左，持久化入 iOS `pinned_vault`（永不淘汰） |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与手机端在同一毫秒向同一仓库的 `main_dir` 发起 `CreateTask` | 宿主机单写 Actor 事务内串行校验活跃 `main_dir` 写任务：先到者原子落库并获取主目录互斥位，后到者立即返回 `WORKSPACE_MAIN_DIR_BUSY` 且 0 半成品状态，前端一键转 `Worktree` |
| 某端正在某任务下编辑草稿，另一端将该任务取消（`Cancelled`） | 收到 `TaskStatusChanged { status: Cancelled }` 后本端任务状态更新为 `已取消`，Composer 保留未发草稿并在顶部呈现温和提示，同时提供 `[复制草稿新建任务]` 防止心血白费 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - `TaskDetail` 以 `#[serde(default)]` 增补 `branch_name: Option<String>`、`base_branch: Option<String>`、`worktree_path: Option<String>`、`created_at_ms: i64`、`updated_at_ms: i64`；
  - 新增 `ClientCommand::CancelTask { task_id: String }`；
  - `DomainEvent` 新增 `TaskCreated { task: TaskDetail }` 与 `TaskStatusChanged { status: TaskStatus, #[serde(default)] reason: Option<String> }`（`event_envelope.task_id` 携带目标任务 ID）；
  - `ClientBridge` 新增 `listTasks(hostId: string, projectId?: string): Promise<TaskDetail[]>`（复用既有 `getTaskDetail`）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，完全复用 `0001_host_init.sql` 既有 `tasks` 表、`idx_tasks_project_status` 索引与桌面副本 `replica_tasks(host_id, task_id)`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `WORKSPACE_MAIN_DIR_BUSY` | （既有码接入闭环）同仓库 `main_dir` 已有活跃写任务 | `当前主目录已有活跃写任务，为防文件踩踏已阻断启动` | `[改为隔离 Worktree 启动]` |
| `GIT_WORKTREE_CREATE_FAILED` | 基线分支不存在、磁盘空间不足或 `.git/worktrees` 元数据冲突 | `无法为任务创建隔离 Worktree，请检查基线分支或磁盘空间` | `[更换基线分支重试]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-09-worktree-create-and-switch`：在两项目下新建 3 个 Worktree 任务，验证 `Project → Task` 树渲染、每任务独立 `hostId + taskId` 草稿与滚动位切换（零串草稿）及 `Arm-to-Confirm` 取消任务；
- [x] `scenario-09-main-dir-mutex-recovery`：已有 1 个 `main_dir` 活跃任务时尝试再建 `main_dir` 任务，验证 `WORKSPACE_MAIN_DIR_BUSY` 横幅与一键 `[改为隔离 Worktree 启动]` 闭环；
- [x] `scenario-09-offline-create-and-remote-cancel`：宿主机离线提交建任务进入离线信箱并可撤回；另一端取消任务时保留当前未发草稿。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test -p cc-protocol -p cc-db -p cc-engine -p cc-client-core -p cc-client-wasm -p cc-adapters` 100% 通过（覆盖真实 `git worktree add` + `.agents/task/` 目录在 `<git-common-dir>/info/exclude` 隐藏后 `git status --porcelain` 为空 + 双并发 `main_dir` 请求恰有 `1` 胜 `1` 报 `WORKSPACE_MAIN_DIR_BUSY` + `ReadOnly` 豁免 + `Failed` 复活互斥 + `B-05` 规范路径双向防嵌套与孙级 Worktree 拦截 + 完整回滚删分支与 `worktree prune` + 标题脱敏先于分支派生 + `WorktreeAccessLease` `1` 写 `N` 读并发验证 + 9 态单源原子状态机合法/非法迁移）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `cc-client-wasm --release` `gzip -9` = `355,414 B`（`< 400 KiB`）+ `apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `tsc --noEmit`（0 错误）+ `ts-rs` 零漂移 + `vitest run` `58/58` PASS + 生产包 `ZERO_PROD_LEAK_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，全量 `S-01`–`S-09` `41/41` PASS）：
  - [x] 零横向溢出、零 `console.error`、生产包零 fixture 泄漏
  - [x] 任务切换后 `Composer` 文本与滚动位置 100% 独立保留；iOS 选中任务自动收起侧栏抽屉且热区 `>= 44×44px`、任务行 `>= 48px`
  - [x] 严格校验 DOM 中 0 个未实现的右栏 Diff/PTY、额度条、外部会话、审批卡或 `AGY`/`Codex`/`Droid` 假壳

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`0a9dd0c8952d0740b7db22dc7bf459813f839ff8`
- **Spec Reviewer（对照本规格卡）**：`PASS`（`fa589075-6679-449d-897c-38cef3dd1588` · Round-3 复审 0 遗留）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（`49607a59-1555-4d85-9b64-0a11ad7073a8` · Round-3 复审 0 硬违规）
- **视觉截图抽检结论（4 象限）**：`PASS`（全部 8 张 `@2x` 截图人工目视抽检通过：侧栏两级树 `cc/worktree-0001` 零裁切、主视图任务顶栏/无气泡流层次清晰、iOS Bottom Sheet 报错自动滚顶直达 `[改为隔离 Worktree 启动]`、`>= 44×44px` 触控热区、零溢出、零未来控件假壳）
