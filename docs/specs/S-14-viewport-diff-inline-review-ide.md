# 微切片规格卡：`S-14 · 两阶段视口万行 Diff、行内评论返工与一键外跳 IDE`

- **切片编号**：`S-14`
- **覆盖主流场景（`UC`）**：`UC-07`（高密度 Diff 审阅、按行写批注攒批返工以及桌面一键移交专业 IDE 深度编辑，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-01`（本应用只做极速审阅、行内批注与一键外跳，**严禁引入 Monaco / CodeMirror / LSP / 文件树重度源码编辑器**；移动端 iOS PWA **严禁渲染**「外跳本地 IDE / Finder」按钮）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`（闭环 **`SR-08` 万行 Diff 首屏 `< 20 ms`**）
- **前置依赖切片**：`S-07`, `S-09`, `S-11`
- **状态**：`Implemented & Signed Off`（`M1 8/11`，`/goal` 自动签收，双轴 R3 独立审查 `VERDICT: PASS`）
- **预计代码增量**：`~850 LoC`（`crates/cc-engine/src/workspace_inspector.rs`、`crates/cc-client-core/` `syntect` 预热与高亮、`apps/client/src/features/diff/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-engine/src/workspace_inspector.rs`、`crates/cc-client-core/src/syntax.rs`、`apps/client/src/features/diff/`、`apps/client/src/features/stream/`、`apps/client/e2e/s14-diff-inline-review-ide.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **正式显露右侧 `380px` 上下文检查器**（`<SplitPane />` 可拖拽 `300–640px`、`Cmd/Ctrl+\` 开关、`< 1100px` 视口自动收拢为滑出抽屉；iOS PWA 顶部显露分段切换器 **`会话流 | Diff 审阅`**）；当前**仅含 100% 闭环的 `Diff 审阅` 单一主视图**（不画空 Tab 壳！待 `S-15` 接入 PTY 时正式出现 `Diff 审阅 | 终端 PTY` 两 Tab）；
  - **变更文件清单与虚拟化万行 Diff 视口**：顶部紧凑变更文件列表（状态微标 `M/A/D`、`<MiddleTruncate />`、`tabular-nums` `+add / -del`；二进制文件、快照与锁文件默认折叠并提供 `[展开查看差异]`），下方 `<VirtualList />` 两阶段视口渲染高亮代码行；点击工程流中的 `FileEditRow` 直接跳转并滚动至对应文件 hunk；
  - **行内评论批注与一键攒批提交**：鼠标悬停/点击任一 Diff 代码行号旁 `+` 展开内联评论框，草稿按 `hostId + taskId` 持久保存（支持编辑/删除）；有未提交评论时底部吸顶呈现 **`已批注 N 处 · [打包发给执行器返工]`**；
  - **桌面一键外跳专业 IDE 按钮组**（仅桌面端渲染，尊重 `S-07` 本机偏好）：检查器顶栏提供 **`在 Zed / Cursor / VS Code 中打开`**（支持带 `:lineNo` 精确定位）与 **`在 Finder / 资源管理器中显示`**。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 右栏 `终端 PTY` Tab（`S-15`）、右栏 `团队与监督` Tab（`S-25`）、右栏 `设计稿` Tab（`S-27`）、Turn 回滚与 PR 交付按钮（`S-16`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **零卡顿脏路径缓存与万行 Diff `< 20 ms` 首屏（`SR-08`）**：宿主机 `WorkspaceInspector` 结合 `notify 8.2.0` 实时监听任务 Worktree 变更路径、`ignore::WalkParallel` 并行扫描、`BLAKE3` 内容哈希缓存与 `imara-diff 0.2.0` 柱状图算法，做到仅重算脏文件；客户端启动时在后台线程预热 `syntect` `SyntaxSet`（规避首次打开 Diff 的 `120 ms` 冷启动抖动），请求 `getDiffViewport` 时 Stage 1 立即返回当前可见 `80` 行语法高亮视口（实测首屏 `< 20 ms`），滚动时由 `<VirtualList />` Stage 2 按需流式拉取剩余区段。
2. **行内精确代码审阅闭环（`UC-07`）**：审阅者在 Diff 任意增删行旁留下多条精确到 `rel_path:line_no (old|new)` 的审查意见，草稿自动持久化于 `diff_comments` 与本地 `pinned_vault`（切任务或刷新零丢失）；点击「打包发给执行器返工」后，宿主机将所有选定评论整合成结构化返工指令开启新一轮 Turn，并将已提交评论标记为 `submitted`。
3. **1 秒无摩擦外跳本地专业 IDE（`B-01`）**：需要手工精调复杂重构时，桌面用户一键在自己配置的 `Zed`、`Cursor` 或 `VS Code` 中直接定位到当前 Worktree 的对应文件与行号，改完保存后 `notify` 监听毫秒级刷新本端 Diff 视图。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（工作区干净）** | 当前任务 Worktree 尚无文件改动 | 右栏检查器 `<EmptyState />`（零假按钮） | 标题：`当前工作区暂无代码变更`；说明：`执行器修改文件或你在外部编辑器保存后，差异将实时呈现在此处。` | 文件产生改动后自动刷新 |
| **2. `Loading`（Stage 1 视口拉取）** | 首次切换至某大文件且未命中本地缓存 | 变更文件树保留，代码区 8 行等宽 `<Skeleton />` | `正在计算文件差异…` | `< 20 ms` 渲染 Stage 1 `80` 行视口 |
| **3. `Ready`（Diff 就绪态）** | 变更文件清单与可见 hunk 高亮就绪 | `<VirtualList />` 渲染双栏行号 + 红/绿语义色行 + 语法高亮；二进制/锁文件默认折叠带 `[展开查看差异]` | `已变更 4 个文件 (+128 -34)` / `二进制文件（已默认折叠）` / `在 Zed 中打开` | 滚动浏览、行内加评论或一键外跳 IDE |
| **4. `Optimistic / Streaming`** | 新增/删除行内评论，或点击 `[打包发给执行器返工]` | 评论保存 `< 16 ms` 本地乐观落行；打包提交遵循 `0–150 ms / 150 ms–5 s / > 5 s` 包络 | `正在打包 3 条审阅意见发给执行器…` | Turn 启动后评论切为已提交灰标并自动跳转/聚焦流内新轮次 |
| **5. `Offline-Queued`** | 宿主机离线时浏览已缓存 Diff 或提交行内评论批注 | 允许在本地写草稿评论并持久化至 `pinned_vault`；点击打包提交进入离线密文信箱 | `宿主机离线 · 已展示上次同步快照，审阅意见可在上线后打包提交` | 宿主机上线后自动追平最新 Diff 并投递 |
| **6. `Error-Recoverable`** | 外跳配置 IDE 未找到可执行文件（`EXTERNAL_IDE_NOT_FOUND`）或文件已删除 | 检查器顶部 `<ErrorBanner />`（三要素） | `未在本机找到已配置的 Zed，请检查安装路径或更换默认编辑器` + `[前往设置更换 IDE]` / `[在 Finder 中显示]` | 更换编辑器或打开目录 |
| **7. `Guarded / Disabled`** | 评论输入框空白、未勾选任何待提交评论、或桌面当前连接的为远端宿主机（非本机路径） | 按钮 `<Button disabledReason="..." />` 置灰；桌面连接远端 Host 时明确告知本机无对应路径 | `请输入审阅意见内容` / `该工作区位于远端宿主机 Win11-Workstation，无法用本机 IDE 直接打开` | 输入内容或改用本地宿主机 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `展开/收起右栏`（`⌘\` / `Ctrl+\`） | 顶栏 / 右栏边 | 已选中任务 | 写入 `Client-Local` 右栏宽度与折叠偏好 | `< 16 ms` `<SplitPane />` 切换（`< 1100px` 视口滑出抽屉） | — |
| `变更文件项` / 流内 `FileEditRow` | 变更树 / 工程流 | 文件存在差异 | `getDiffViewport(hostId, taskId, relPath, 0, 80)` | `< 20 ms` 首屏渲染 Stage 1 高亮视口；滚动触边按需拉取后续区段 | 文件已被 revert 时自动刷新文件清单并提示 |
| `行号旁 + 写评论` → `保存批注` | Diff 代码行 | `body.trim().length > 0` | `sendCommand(hostId, AddDiffComment)` + 同步写 `PinnedDraft.inline_comments_json` | `< 16 ms` 乐观插入行内评论卡片，底部显现打包条 | 失败保留评论输入框原文并呈 `<ErrorBanner />` |
| `删除草稿评论` | 行内评论卡 | 状态为 `draft` | `sendCommand(hostId, DeleteDiffComment)` | `< 16 ms` 移除并更新待提交计数 | 失败还原卡片 |
| `打包发给执行器返工` | 检查器底吸顶条 | 待提交 `draft` 评论数 `>= 1` | `sendCommand(hostId, SubmitDiffCommentsBatch { task_id, comment_ids })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在打包 N 条审阅意见…`；`> 5 s` 双逃生舱 | 失败 100% 保留全部 `draft` 评论不丢失 |
| `在 <IDE> 中打开` / `在 Finder 中显示` | 检查器顶栏（仅桌面同机） | 桌面端且为本机宿主机 | `openInExternalIde(hostId, worktreePath, relPath?, lineNo?)` | `< 50 ms` 唤起对应原生 IDE 跳至精确行号 | 未找到应用返回 `EXTERNAL_IDE_NOT_FOUND` 并提供一键去 `S-07` 换 IDE |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 右侧 `380px` `<SplitPane />`（`>= 1100px` 并排常驻，`< 1100px` 自动退化为右滑抽屉）；上方变更文件列表 + 下方高亮 Diff | 顶部原生风格分段切换器 `会话流 \| Diff 审阅`；满宽单栏 Diff，文件切换用顶部紧凑下拉芯片（Bottom Sheet） |
| **键盘 / 焦点 / 软键盘** | `⌘\` / `Ctrl+\` 显隐右栏；支持 `Esc` 关闭展开的行内评论编辑框（`isDirty` 触发保护） | 禁 `autoFocus`；点击整行触发底部评论编辑 Sheet（输入框 `>= 16px`），**严格隐藏外跳 IDE / Finder 按钮** |
| **破坏性确认** | 删除已写草稿评论仅需单点（轻量可重写）；打包提交为追加指令非破坏性 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 未提交行内评论按 `hostId + taskId` 持久存于 `PinnedDraft.inline_comments_json` 及后端 `diff_comments`；`isDirty` 评论框按 `Esc` 保护 | 同左，落入永不淘汰的 `pinned_vault` |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 审阅者在右栏看 Diff 并写评论时，Agent 或外部 IDE 刚好修改了同一文件 | 宿主机 `notify` 检测到变化发射 `WorkspaceDiffUpdated`；前端自动刷新无编辑焦点的文件区段，对用户正在写的评论输入框**不强制销毁焦点**，仅在顶部显示温和条 `文件内容已更新 · [刷新差异]` |
| 桌面端添加了 2 条行内评论，手机端补充了 1 条后点击「打包发给执行器返工」 | `diff_comments` 表以宿主机 SSoT 为准同步至双端；打包提交后 3 条评论统一转 `submitted`，两端同时清空待发条且零重复发单 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `ChangedFileSummary { rel_path: String, status: String, additions: u32, deletions: u32, is_binary: bool, collapsed_by_default: bool, blake3_hex: String }`；
  - 新增 `DiffCommentItem { comment_id: String, task_id: String, rel_path: String, line_no: u32, side: DiffSide, body: String, status: String, created_at_ms: i64 }`；
  - `DiffViewport` 以 `#[serde(default)]` 增量补齐 `highlighted_tokens_json: Option<String>`（携带预热 `syntect` 高亮 token span 供 60fps 渲染）；
  - 新增 `ClientCommand::DeleteDiffComment { task_id: String, comment_id: String }` 与 `DomainEvent::WorkspaceDiffUpdated { changed_files: Vec<ChangedFileSummary> }`、`DomainEvent::DiffCommentsUpdated { comments: Vec<DiffCommentItem> }`；
  - `ClientBridge` 新增 `listChangedFiles(hostId: string, taskId: string): Promise<ChangedFileSummary[]>` 与 `listDiffComments(hostId: string, taskId: string): Promise<DiffCommentItem[]>`（复用既有 `getDiffViewport`、`openInExternalIde`、`AddDiffComment`、`SubmitDiffCommentsBatch`）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，复用 `0001_host_init.sql` 既有 `diff_comments(comment_id, task_id, rel_path, line_no, side, body, status, created_at_ms)`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `EXTERNAL_IDE_NOT_FOUND` | 桌面端配置的外跳 IDE（Zed/Cursor/VS Code）未安装或 CLI 不可达 | `未在本机找到已配置的外部编辑器，请检查安装状态或更换偏好` | `[前往设置更换 IDE]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-14-10k-line-diff-and-collapse`：注入含 10,000 行大文件、`Cargo.lock`（默认折叠）与二进制 `.png` 的变更集，验证 Stage 1 首屏渲染 `< 20 ms`、DOM 节点数受 `<VirtualList />` 约束（`< 80` 行）且 60fps 无卡顿；
- [x] `scenario-14-inline-comments-batch-rework`：在 2 个不同文件添加 3 条行内评论，切任务再切回验证草稿评论 100% 持久保留，点击 `[打包发给执行器返工]` 触发新一轮 Turn 并清空待提交条；
- [x] `scenario-14-external-ide-and-responsive`：验证桌面显示 `在 Zed 中打开`（含 `EXTERNAL_IDE_NOT_FOUND` 错误恢复），`< 1100px` 视口右栏自动滑出抽屉，iOS 分段切换器渲染正常且 0 个外跳 IDE 按钮。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` + `--release` `s14_sr08_10k_line_imara_diff_and_warmed_syntect_stage1_viewport_fast` 100% 通过（验证 `WorkspaceInspector` `notify` 脏缓存命中、`imara-diff 0.2.0` 10,000 行基准 `< 20 ms` 闭环 **`SR-08`**、后台预热 `syntect` `SyntaxSet`、嵌套 `.gitignore` / 链接 Worktree 过滤、行内评论原子单写批量构造与防并发重复发单）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs` + `ts-rs` 零漂移 + `ZERO_BANNED_CRATES_PASS` + `WASM_GZIP_BYTES=366936 < 409600` + `ZERO_PROD_LEAK_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、移动端分段切换器与行点击热区 `>= 44×44px`
  - [x] 10,000 行 Diff 首屏打开至首帧渲染 `< 20 ms`（性能标记断言）；DOM 中 0 个未实现的 `终端 PTY` / `团队与监督` / `设计稿` 假 Tab

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`9d973da`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round-3：[S-14 Spec Reviewer R3](conversation://53ff169f-d87a-412a-9b1d-6e4ec70f0b86)，0 缺口）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round-3：[S-14 Standards Reviewer R3](conversation://138695d5-38d8-4f67-bfc5-7d50e0f5ea1e)，0 违规）
- **视觉截图抽检结论（4 象限）**：8/8 `@2x` PNG 逐张目视抽检通过（Desktop 贴边 `--bg-surface` 右栏、左对齐 hunk 标题、语义语法着色、`编辑`/`删除` 草稿批注卡与吸顶返工条；iOS `会话流 | Diff 审阅` 分段切换且严格 `0` 外跳 IDE 按钮、零溢出）
