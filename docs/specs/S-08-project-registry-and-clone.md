# 微切片规格卡：`S-08 · Project 本地路径注册与远程 Git URL 流式 Clone / Init`

- **切片编号**：`S-08`
- **覆盖主流场景（`UC`）**：`UC-03`（零配置本地仓库注册与远程 Git URL 托管克隆，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-02`（严禁代管、收集或存储 GitHub/GitLab PAT、SSH 私钥或浏览器登录密码，100% 复用宿主机本机 `git` 凭据助手与 `ssh-agent`；严禁实现内置可视化 Git 分支图、Stash 管理器或通用代码仓库浏览器）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`
- **前置依赖切片**：`S-07`
- **状态**：`✅ 已签收收官 (M1 2/11 · /goal 自动签收)`
- **预计代码增量**：`~750 LoC`（`crates/cc-engine/src/project_manager.rs`、`crates/cc-protocol/`、`apps/client/src/features/projects/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/`、`crates/cc-engine/src/project_manager.rs`、`crates/cc-client-core/`、`apps/client/src/features/projects/`、`apps/client/e2e/s08-project-registry-clone.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 正式显露左侧 `240px` `<SplitPane />` 侧栏骨架（`Cmd/Ctrl+B` 可折叠，iOS 通过顶栏菜单钮唤起抽屉），当前仅承载 **`Project` 项目列表区**、**`+ 添加项目`** 按钮、进行中的远程 Clone 实时进度卡片（含 **`[取消并清理]`**）以及每个项目的 **`项目设置`** 入口；
  - **`添加项目` `<ResponsiveOverlay />`** 双模式表单：
    1. **`本地已有目录`**：输入路径（桌面同机可调用原生目录选择器）触发 `200 ms` 实时预检——合法 Git 仓直接显示检测到的仓库名、默认分支与归一化路径；若目录存在但非 Git 仓则显露明确引导 **`[在此目录执行 git init 并注册]`**；若已注册则显露 `PROJECT_PATH_ALREADY_EXISTS` 与 **`[跳转至已有项目]`**；
    2. **`远程 URL 克隆`**：输入 `https://...` 或 `git@...` 仓库地址与可选目标目录名，提示将克隆至 `host_meta.managed_clone_root`（受 `HostCapabilities.supports_remote_clone` 能力位控制），提交后在侧栏流式展示 `ProjectCloneProgress` 阶段与百分比进度；
  - **`项目设置` 抽屉**：配置项目级 `default_branch`、`safe_commands` 白名单列表、`deploy_command`（可选部署命令）与 `max_concurrent` 并行上限（灰字标明从 `Host SSoT` 继承的默认来源，遵循 `FD-7` §7.1）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 项目下的 `Task` 子列表与 `+ 新建任务`（`S-09`）、左栏底部额度条（`S-20`）、外部 CLI 会话区（`S-22`）、待办收件箱角标（`S-13`/`S-29`）、跨机 7 列看板与归档 GC（`S-30`）、`Cmd+K`（`S-31`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **双平台路径归一化零重复（`D2-08`）**：用户在 macOS 或 Windows 11 宿主机注册本地路径时，宿主机经 `dunce::simplified` 剥离 Windows `\\?\` UNC 前缀、统一盘符大小写并解析符号链接（如 `/var` → `/private/var`）后再比对 `projects.repo_path UNIQUE`，彻底消除同一仓库被重复注册为两个项目导致的 Worktree/互斥锁分裂。
2. **远程 Git URL 流式 Clone 与原子清理（`UC-03`）**：用户在手机或桌面粘贴远端 Git URL 发起托管克隆，`cc-daemon` 在 `managed_clone_root` 下拉起 `git clone --progress`（附带 `GIT_TERMINAL_PROMPT=0` 防无头阻塞挂死）并持续推送 `DomainEvent::ProjectCloneProgress`；中途点击「取消并清理」立即回收子进程并原子删除半成品目录，磁盘零残留；鉴权失败返回结构化 `GIT_AUTH_FAILED` 并一键跳转 `S-07` `Host Doctor`（恪守 `B-02` 零凭据采集）。
3. **项目级配置闭环落库**：为每个已注册项目提供 `default_branch`、`safe_commands` 白名单与 `deploy_command` 持久化配置，直接供 `S-09`（创建 Worktree 默认分支）、`S-13`（`SafeCommandAstEvaluator`）与 `S-16`（`merge_push_deploy`）无缝消费。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（零已注册项目）** | 宿主机尚未注册任何 Git 项目 | 左侧栏 `<EmptyState />` + 单一主按钮 `[添加首个项目]` | 标题：`暂无已注册项目`；说明：`注册宿主机本地 Git 仓库或直接克隆远程 URL 开始编码。` | 注册或克隆首个项目进入 `Ready` |
| **2. `Loading`（预检与列表加载）** | 首载项目列表，或路径输入停顿 `200 ms` 触发远程预检 | 列表首载用 3 行 `<Skeleton />`；路径输入框右侧呈现轻量行内校验提示（不锁输入） | `正在检查路径与 Git 状态…` | 预检返回就绪态或告警态 |
| **3. `Ready`（项目列表就绪）** | 至少存在 1 个已注册项目 | 左侧 `240px` 紧凑项目行（项目名 + 默认分支 `<Badge />` + 归一化路径 `<MiddleTruncate />` + `项目设置` 图标钮） | `添加项目` / `项目设置` / `默认分支：main` | 选中项目、打开设置或继续添加 |
| **4. `Optimistic / Streaming`** | 远程 `git clone --progress` 执行中，或提交注册/改设置 | 侧栏顶部渲染流式克隆进度行（阶段文案 + `tabular-nums` 百分比进度条 + `[取消并清理]`）；普通写提交遵守 `0–150 ms / 150 ms–5 s / > 5 s` 包络 | `正在克隆仓库 · 接收对象 64%…` / `正在注册项目…` | 克隆完成自动转为正式项目行并选中，或取消清理后移除 |
| **5. `Offline-Queued`** | 宿主机离线时提交项目注册或项目设置修改 | 琥珀黄 `<Badge tone="warning" />` 提示条；**实时预检与远程 Clone 按钮在离线时置 `Guarded`** | `宿主机离线 · 项目设置修改已入离线信箱` + `[查看离线队列]` | 宿主机上线执行或用户撤回 |
| **6. `Error-Recoverable`** | `GIT_AUTH_FAILED`、`PROJECT_PATH_ALREADY_EXISTS`、URL 非法或磁盘不足 | `<ErrorBanner />`（三要素）并完整保留用户输入的路径/URL | `宿主机 Git 凭据鉴权失败，请检查本机 SSH 或 gh auth status（MacBook-Pro）` + `[打开环境体检]` / `该 Git 仓库已在当前宿主机注册` + `[跳转至已有项目]` | 一键跳转体检、跳转已有项目或修正重试 |
| **7. `Guarded / Disabled`** | 路径不存在、目录无 `.git` 且未勾选 Init、URL 协议非法、或宿主机 `supports_remote_clone == false` | 提交按钮 `<Button disabledReason="..." />` 置灰；若目录存在且无 `.git` 显露显式引导操作按钮 | `目录尚非 Git 仓库，可点击下方初始化` / `仅支持 https://、ssh:// 或 git@ 仓库地址` / `当前宿主机版本不支持远程克隆` | 勾选初始化、修正输入或升级宿主机 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `+ 添加项目` | 左侧 `240px` 侧栏顶 | 已连宿主机 | 打开 `添加项目` `<ResponsiveOverlay />` | `< 16 ms` 打开并聚焦模式首项（桌面）；iOS 禁 `autoFocus` | `Esc` 触发 `isDirty` 保护 |
| `路径输入框` + `原生选择目录`（仅桌面同机） | `添加项目 · 本地` | `200 ms` 防抖调用 `preflightProjectPath(hostId, rawPath)` | `preflightProjectPath` 只读校验（存在性、`.git`、规范化去重、默认分支） | `< 150 ms` 无转圈；`> 150 ms` 行内轻量状态提示 | 网络异常降级允许提交由后端最终权威校验 |
| `注册本地项目` / `执行 git init 并注册` | `添加项目 · 本地` | 路径存在且（为 Git 仓或用户显式确认 `init_if_missing: true`） | `sendCommand(hostId, RegisterProject)` | `< 150 ms` 静默锁；`150 ms–5 s` `正在注册项目…`；`> 5 s` 双逃生舱 | 失败完整保留表单字段并呈 `<ErrorBanner />` |
| `开始克隆` | `添加项目 · 远程` | `200 ms` 校验合法 Git URL（拒绝 `file://`、`-` 开头防选项注入与空字节）且宿主机在线 | `sendCommand(hostId, CloneProject)` | 关闭弹层并在侧栏插入流式进度卡接收 `ProjectCloneProgress` | 克隆失败自动删半成品目录并保留原 URL 供 `[重试克隆]` 或 `[打开环境体检]` |
| `取消并清理` | 侧栏克隆进度卡 | `clone_job_id` 活跃中 | `sendCommand(hostId, CancelCloneProject)` | `< 16 ms` 置文案 `正在取消并清理目录…` 禁连击 | 清理确认后移除进度卡；失败呈明确残留目录路径提示 |
| `保存项目设置` | `项目设置` 抽屉 | `200 ms` 校验 `max_concurrent`（`1..=16`）、`safe_commands` 每条非空且不命中第 0 层高危红线 | `sendCommand(hostId, UpdateProjectSettings)` | `< 150 ms` 静默锁；`150 ms–5 s` `正在保存项目设置…`；`> 5 s` 双逃生舱 | 失败无损保留所有待保存条目 |
| `折叠/展开左侧栏`（`⌘B` / `Ctrl+B`） | 顶栏 / 侧栏边 | 无 | 写入本机 `Client-Local` 侧栏宽度与折叠偏好 | `< 16 ms` `<SplitPane />` 平滑折叠并持久化 | — |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 左侧常驻 `240px` 可拖拽/折叠 `<SplitPane />`（`180–360px`）；`添加项目` 为居中 Modal；同机宿主机提供 OS 原生目录选择器按钮 | 左侧栏收纳为顶栏汉堡按钮唤起的滑出抽屉；`添加项目` 为 Bottom Sheet（默认聚焦推荐「远程 URL 克隆」，仍可手输宿主机路径，隐藏本机 OS 文件夹选择按钮） |
| **键盘 / 焦点 / 软键盘** | `⌘B` / `Ctrl+B` 切侧栏；`:focus-visible` 2px 环；`Esc` 栈顶退出 | 禁 `autoFocus`；路径/URL 输入 `>= 16px`；项目行热区 `>= 48px` |
| **破坏性确认** | `取消并清理` 正在克隆的半成品目录直接执行（不含用户已有工作） | 同左，取消按钮独立置右且宽度 `>= 44px` |
| **草稿隔离与脏表单保护（`CS-07`）** | `添加项目` 与 `项目设置` 的未提交修改在 `isDirty` 时受 `Esc`/遮罩二次确认保护 | 同左，下滑抽屉受内联 `[继续编辑]/[放弃修改]` 保护 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与手机端几乎同时注册同一本地路径（或克隆同一目标目录名） | 宿主机单写 Actor 经归一化路径 + `UNIQUE(repo_path)` 原子仲裁：先到者成功发射 `ProjectRegistered`，后到者收到幂等/冲突 `PROJECT_PATH_ALREADY_EXISTS` 并引导一键跳转已建项目，0 脏行 |
| 远程克隆到 `70%` 时手机切后台/断网再恢复 | `git clone` 在宿主机独立持续推进不受客户端断连影响；手机重连经 `since_seq` 追平收到最新 `ProjectCloneProgress` 或完成后的 `ProjectRegistered` 立即同步最终状态 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `ProjectSummary { project_id: String, name: String, repo_path: String, #[serde(default)] github_repo: Option<String>, default_branch: String, #[serde(default)] safe_commands: Vec<String>, #[serde(default)] deploy_command: Option<String>, max_concurrent: u32, created_at_ms: i64 }`；
  - 新增 `ProjectPathPreflight { normalized_path: String, exists: bool, is_git_repo: bool, #[serde(default)] detected_branch: Option<String>, #[serde(default)] existing_project_id: Option<String>, #[serde(default)] suggested_name: Option<String> }`；
  - `ClientCommand::RegisterProject` 增量追加 `#[serde(default)] pub init_if_missing: bool`；新增 `ClientCommand::UpdateProjectSettings { project_id: String, #[serde(default)] default_branch: Option<String>, #[serde(default)] safe_commands: Option<Vec<String>>, #[serde(default)] deploy_command: Option<Option<String>>, #[serde(default)] max_concurrent: Option<u32> }`；
  - `DomainEvent` 新增 `ProjectRegistered { project: ProjectSummary }`、`ProjectUpdated { project: ProjectSummary }`（复用既有 `ProjectCloneProgress`、`ClientCommand::CloneProject`、`ClientCommand::CancelCloneProject`）；
  - `ClientBridge` 新增 `listProjects(hostId: string): Promise<ProjectSummary[]>` 与 `preflightProjectPath(hostId: string, rawPath: string): Promise<ProjectPathPreflight>`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，完全复用 `0001_host_init.sql` 既有 `projects` 表与桌面副本 `replica_projects(host_id, project_id)`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `PROJECT_PATH_NOT_GIT_REPO` | 注册目录存在但无 `.git` 且未指定 `init_if_missing` | `该目录尚未初始化 Git 仓库，可直接初始化后注册` | `[初始化 Git 并注册]` |
| `PROJECT_CLONE_INVALID_URL` | 远程 URL 含非法协议（如 `file://`）、`-` 选项注入或语法错误 | `仓库地址格式无效，仅支持 https://、ssh:// 或 git@ 地址` | `[修改仓库地址]` |
| `GIT_AUTH_FAILED` | （既有码接入闭环）`git clone` 因 SSH/HTTPS 凭据缺失被拒绝 | `宿主机 Git / gh 凭据鉴权失败，请检查本机 SSH 或 gh auth status` | `[打开环境体检]` |
| `PROJECT_PATH_ALREADY_EXISTS` | （既有码接入闭环）归一化后路径已存在 | `该 Git 仓库已在当前宿主机注册` | `[跳转至已有项目]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-08-register-local-and-init`：演示合法本地仓注册、非 Git 目录 `200 ms` 预检触发 `[在此目录执行 git init 并注册]`、以及重复路径触发 `PROJECT_PATH_ALREADY_EXISTS` 一键跳转（4 象限 Playwright + Vitest 已通过）；
- [x] `scenario-08-remote-clone-stream-and-cancel`：演示远程 URL 流式进度 `0% → 45% → 100%` 自动成项，以及另一任务在 `35%` 点击 `[取消并清理]` 原子移除（4 象限 Playwright + Rust 真实本地 bare 仓 `git clone --progress` 已通过）；
- [x] `scenario-08-clone-auth-fail-and-settings`：模拟 `GIT_AUTH_FAILED` 弹出三要素 `<ErrorBanner />` 一键跳 `Host Doctor` 并保留原 URL 与 `[重试克隆]`；配置 `safe_commands`（含第 0 层引号/分隔符拦截）与 `deploy_command` 验证 `isDirty` 保护与保存闭环（4 象限 Playwright + Vitest + Rust 已通过）。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `cc-protocol` `70/70`、`cc-db` `6/6`、`cc-engine` `s08_project_registry_and_clone` `5/5` 覆盖真实 `git init` / 本地 bare 仓 `git clone --progress` / 并发 `RegisterProject` & `CloneProject` 竞态 / 中途取消目录 0 残留与残留路径错误透传 / Windows UNC `\\?\C:\...` 与 macOS symlink 归一化去重 / `--upload-pack` 参数注入拒绝 / `GIT_TERMINAL_PROMPT=0` 不挂死 / 第 0 层引号与分隔符绕过拦截、`cc-client-core` `s08_client_projects` 断网重连追平）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `cc-client-wasm --release` `gzip -9` **`348,489 B` (`340.3 KiB < 400 KiB`)** + `scripts/check-ui-standards.mjs`（0 违规）+ `tsc --noEmit` + Vitest `53/53` + `ts-rs` 零漂移 + `ZERO_PROD_LEAK_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，全量 **`37/37` PASS**）：
  - [x] 零横向溢出、零 `console.error`、生产包零 fixture 泄漏
  - [x] 桌面 `Cmd/Ctrl+B` 折叠侧栏与 `<SplitPane />` 宽度持久化；iOS 抽屉开关热区 `>= 44×44px`、项目行 `>= 48px`、输入字体 `>= 16px` 且无本机目录选择假按钮（0 DOM 节点）
  - [x] 左侧栏中 0 个未实现的 `Task` / 额度条 / 外部会话占位节点（严格遵守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`82fc879e4428929e2c2e984af4491db43066d369`（`82fc879`，`S-07` 已签收收官基线）
- **Spec Reviewer（对照本规格卡）**：[S-08 Spec Reviewer](conversation://023c8b03-37d4-4a9f-a2f9-2a7d2c7f86d1) — Round 2 **`PASS`**（Missing / Stubbed: `0`，Scope Creep: `0`，Incorrect: `0`；首轮发现的 3 项缺失与 4 项偏差已全部闭环复核）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：[S-08 Standards Reviewer](conversation://bdaea4cd-cd5e-4e77-924e-a43e0f644276) — Round 2 **`PASS`**（Hard Violations: `0`，Actionable Defects: `0`；首轮发现的 6 项硬违规与 6 项可操作问题已全部闭环复核）
- **视觉截图抽检结论（4 象限）**：全部 8 张 `@2x` 实机截图（`s08-sidebar-{desktop,ios}-{dark,light}.png`、`s08-project-settings-{desktop,ios}-{dark,light}.png`）均逐张人工抽检通过——左侧 `240px` `<SplitPane />`、iOS 滑出抽屉、`scaleX` `4px` 流式克隆进度条、`<MiddleTruncate />` 路径与分支徽章、`Host SSoT` 继承提示与脏表单保护均清晰无溢出、暗浅双色一致，待用户视觉签收（`Q5 = A`）。
