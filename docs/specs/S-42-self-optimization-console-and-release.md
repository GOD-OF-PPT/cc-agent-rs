# 微切片规格卡：`S-42 · System 2 双端自优化控制台、收件箱合入提案、/feedback 与 M7 Tier-3 全量发版总检`

- **切片编号**：`S-42`
- **覆盖主流场景（`UC`）**：`UC-19`（交付「项目 / CC-AGENT 自优化」桌面/iOS 双端独立控制台、System 1 `FoundationBridge` 连接态徽标、三级功能树与 L2 整批微规格卡 Deck、6 角色实时步骤条与按角色模型覆盖抽屉、扫修分离问题池、三级离线 Diff 回看、内联沙箱权限审批、`review_ready` 统一待办收件箱合入提案卡与 Composer `/feedback` 常驻入口，并完成 **`M7` 里程碑 Tier-3 全量总检与刷新版 macOS `.app`/`.dmg` 打包，实现全项目 `42/42` 总收官**，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/functional-details-spec.md](../functional-details-spec.md) `FD-9`）
- **受控功能边界（Non-Goals 红线）**：`B-08`, `B-09`, `B-10`, `CS-02`, `CS-03`, `SR-10`, `SR-11`（所有控件 100% 端到端闭环零空壳；批准合入与丢弃均经安全保护与失败回滚；`cc-client-wasm` 保持 `< 409,600 B` gzip；刷新版 `CC-AGENT-RS.app` 保持 `--self-check` `< 80 MiB` RSS；严禁将 `.app`/`.dmg` 提交至 Git）
- **切片类型（`CS-11` / `Q5` 门禁）**：`UI-Visible`（**`M7` 里程碑 Tier-3 总检 & 全项目 `42/42` 总收官**：全量 Rust 工作区测试 + Vitest + 四象限 Playwright 回归与高清 `@2x` 视觉抽检 + 刷新版 `scripts/package-macos-app.sh` 实机打包验收 + 并行双轴 `/review`）
- **所属里程碑**：`M7`（5/5，全项目 `42/42` 最终收官）
- **前置依赖切片**：`S-38`, `S-39`, `S-40`, `S-41`
- **状态**：`Signed-Off (Auto /goal · 42/42 · M7 Tier-3 Exit)`
- **预计代码增量**：`~1,400 LoC`（`apps/client/src-tauri/`、`apps/client/src/bridge/`、`apps/client/src/features/optimizer/`、`apps/client/src/features/inbox/`、`apps/client/src/features/pairing/PairingWorkspaceView.tsx`、`apps/client/e2e/s42-m7-self-evolution-and-optimizer.spec.ts`）
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 顶栏/移动导航新增「自优化」控制台入口（与「自进化记忆」清晰区分定位，顶部明确展示 `已桥接 System 1 个人自进化记忆底座` 状态胶囊）；
  - 控制台核心区：
    1. **三级功能树与 L2 整批微规格卡 Deck**：支持初始化/推导 3 级树、查看 `surface_kind`（`UiUx` / `BackendState` / `HostRuntime`）与冷却状态、一键启动单切片巡检或自动冷区调度；
    2. **6 角色实时步骤条与角色模型覆盖抽屉**：展示 `Scanner → Architect → Implementer ⇄ Reviewer ⇄ Tester → Evolver` 实时进度、返工轮次与心跳状态，支持逐角色配置 `ExecutorTriple` 覆盖；
    3. **扫修分离问题池（`Findings Backlog`）**：按状态筛选、查看源码实证与尝试次数、支持提交新反馈；
    4. **三级离线 Unified Diff 回看器与内联沙箱权限审批卡**：无损切换 Tier 1 实时 / Tier 2 离线快照 / Tier 3 合并提交 Diff；活跃沙箱触发工具审批时在控制台内联呈现 3 秒审批卡；
    5. **统一待办收件箱联动 `review_ready` 合入提案卡**：跨机置顶聚合 `review_ready` 提案，展示 6 角色回执、四重门禁绿灯、Diff 摘要与 **`[一键批准合入]`** / **`[丢弃并写负向反馈]`**；
  - Composer `/` 斜杠菜单新增 **`/feedback`** 常驻入口，快速将当前工作流缺陷写入目标项目问题池。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：无（`42/42` 全部规划切片至此 100% 端到端闭环，零未来空壳占位）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **双端独立「项目 / CC-AGENT 自优化」控制台**：用户在桌面或 iOS PWA 打开自优化控制台，顶部一眼可见 `FoundationBridge` 与 System 1 记忆底座的连接态及摩擦信号计数；浏览硬封顶 3 级功能树与 L2 整批七态微规格卡 Deck，一键启动全自动冷区巡检或指定 L3 切片运行 6 角色隔离流水线，按需在抽屉内为 6 个角色独立指定 `ExecutorTriple`。
2. **全透明沙箱可观测、内联审批与收件箱一键合入**：运行中实时观测 6 角色步骤条、心跳计时、四重门禁明细与扫修分离问题池；当沙箱内工具需要人工放行时直接在控制台内联审批（无需切离上下文）；`review_ready` 提案同步浮现于跨机「统一待办收件箱」，用户审阅三级离线可查 Unified Diff 后点击 `[一键批准合入]` 即安全合入主分支并自动结项对应问题池条目，或点击 `[丢弃并写负向反馈]` 清理沙箱并向 System 1 写入负向学习物料；日常编码随时输入 `/feedback` 即可一键沉淀问题到问题池。
3. **`M7` 里程碑 Tier-3 总检与刷新版客户端包交付**：一次性跑通全量工作区 Rust 测试、Vitest、四象限（Desktop `1440×900` Dark/Light + iOS `390×844` Dark/Light）Playwright 回归（覆盖 `S-39` System 1 记忆控制台 + *MGM* 胶囊与 `S-42` System 2 自优化控制台 + 收件箱合入提案）及高清 `@2x` 视觉抽检，并重新执行 `scripts/package-macos-app.sh` 交付含完整 `M0`–`M7` 能力的 `CC-AGENT-RS.app` 与 `CC-AGENT-RS-0.1.0-macos.dmg`。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 当前项目尚未初始化 3 级功能树 | `<EmptyState />` + `[加载内置全栈功能树]` / `[自动推导三级功能树]` | `当前项目尚未建立三级功能树，一键初始化即可开启 6 角色隔离沙箱自优化。` | 初始化树进入 `Ready` |
| **2. `Loading`** | 初始化树或拉取三级 Diff 快照 | 缓存直出；`> 150 ms` 展示行内阶段文案 | `正在加载三级功能树与问题池状态…` | 数据到达切 `Ready` |
| **3. `Ready`** | 展示功能树、微规格卡、问题池与历史运行 | 受控原语卡片 + `tabular-nums` 统计 + 6 角色步骤条 + 三级 Diff 面板 | 完整可巡检、可审阅、可合入视图 | 触发巡检或审阅合入 |
| **4. `Optimistic / Streaming`** | 6 角色流水线运行中或点击 `[一键批准合入]` | `0–150 ms` 静默锁 → `150 ms–5 s` 行内阶段文案（含当前角色与心跳耗时）→ `> 5 s` 逃生舱 | `正在隔离 Worktree 中执行「Implementer」阶段…` | 进入 `review_ready` / `merged` |
| **5. `Offline-Queued`** | 宿主机离线时提交 `/feedback` 或合入/丢弃决策 | 入离线密文信箱并展示离线排队徽标与 `[撤回]` | `宿主机离线，自优化指令已入离线队列等待重连` | 撤回或宿主机上线执行 |
| **6. `Error-Recoverable`** | 命中冷却期、只读角色写脏或四重门禁失败 | `<ErrorBanner />` 三要素（`OPTIMIZER_NODE_IN_COOLDOWN` / `OPTIMIZER_READONLY_ROLE_MUTATED` / `OPTIMIZER_GATE_FAILED`） | 精准中文摘要 + 根因日志摘录 + `[切换冷区切片]` / `[查看根因摘要与 Diff]` | 切换冷区或审阅根因 |
| **7. `Guarded / Disabled`** | 沙箱处于内联权限审批等待态或已达冷却退避 | 禁用重复启动按钮并内联展示待批审批卡 / 冷却剩余时长 | `该功能切片当前处于退避冷却期（剩余 Xh），可切换冷区切片或强制巡检` | 完成审批或切换节点 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200 ms` 行内预检） | 触发的 `ClientBridge` / `ClientCommand` | 本地乐观态与三段延迟包络 | 失败 / 超时回滚 |
|---|---|---|---|---|---|
| `[加载/推导三级功能树]` | 自优化控制台空态 & 顶栏 | 已选中有效 `projectId` | `initOptimizationFeatureTree(hostId, projectId)` → `InitOptimizationFeatureTree` | 三段延迟包络 | 保留空态并呈 `ErrorBanner` |
| `[自动冷区巡检]` / `[巡检此切片]` | 功能树与微规格卡 Deck | 节点非冷却（或用户显式确认强制巡检） | `startOptimizationRun(hostId, input)` → `StartOptimizationRun` | 立即切入 6 角色步骤条乐观态 | 冷却返回 `OPTIMIZER_NODE_IN_COOLDOWN` 并提供 `[切换冷区切片]` |
| 6 角色模型覆盖抽屉 `[保存配置]` | 自优化配置抽屉 | 每角色 `ExecutorTriple` 合法、Cron 合法 | `updateOptimizationConfig(hostId, cfg)` → `UpdateOptimizationConfig` | `isDirty` 关闭防丢保护 + 三段延迟包络 | 保留编辑态并提示行内校验 |
| `[查看三级 Diff]` | 运行历史与提案卡 | 运行存在 | `getOptimizationDiff(hostId, runId)` | 优先本地/快照秒开，标注 `Tier 1 实时 / Tier 2 快照 / Tier 3 提交回填` | 失败呈 `ErrorBanner` |
| `[一键批准合入]` | 提案卡 & 统一待办收件箱 | `status === 'review_ready'` | `approveOptimizationMerge(hostId, runId)` → `ApproveOptimizationMerge` | `Arm-to-Confirm` + 三段延迟包络 | 合入冲突返回 `DISPOSAL_MERGE_CONFLICT` 保持主工作区干净 |
| `[丢弃并写负向反馈]` | 提案卡 & 统一待办收件箱 | `status === 'review_ready'` | `discardOptimizationRun(hostId, runId, feedback)` → `DiscardOptimizationRun` | `Arm-to-Confirm`（3s 复位） | 失败恢复提案卡 |
| Composer `/feedback <内容>` | 会话流 Composer | 内容非空 | `submitOptimizationFeedback(hostId, projectId, body)` → `SubmitOptimizationFeedback` | `<150 ms` 静默锁并提示已入问题池 | 失败逐字还原 Composer 草稿 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 双栏布局（左栏 3 级功能树 + 右栏微规格卡 Deck / 6 角色步骤条 / 问题池 / 三级 Diff），`28/32px` 紧凑控件 | 顶部分段切换（`功能树` / `流水线` / `问题池` / `Diff`），抽屉采用 Bottom Sheet（`overscroll-behavior: contain`），所有热区 `>= 44×44px` |
| **收件箱提案合入** | 桌面收件箱 Modal 内联预览 Diff 并 `Arm-to-Confirm` 合入 | iOS 收件箱 Tab 主按钮 `>= 48px`（丢弃居左、批准合入居右） |
| **键盘与表单** | `Esc` 逐层关闭浮层不中断会话；`isDirty` 触发内联确认 | 禁用 `autoFocus`，输入 `>= 16px` 防缩放 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与平滑表现 |
|---|---|
| 桌面与 iPhone 同时打开统一收件箱中的同一 `review_ready` 提案 | 任一端点击批准合入或丢弃后，另一端 `< 100 ms` 平滑转为只读已处置态（如 `已由 Mac 批准合入`），零红框报错 |
| 活跃沙箱触发工具审批同时用户正在查看 Diff | 控制台顶部与统一收件箱双处联动内联审批卡，批准后沙箱无缝续跑，当前 Diff 滚动位置零丢失 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增 `ClientBridge` / Tauri IPC 方法**（全部复用 `S-40`–`S-41` 导出的 `ts-rs` 强类型，零手写重复 DTO）：
  - `getOptimizationConsoleSnapshot(hostId, projectId)`
  - `initOptimizationFeatureTree(hostId, projectId)`
  - `updateOptimizationConfig(hostId, config)`
  - `startOptimizationRun(hostId, input)`
  - `getOptimizationDiff(hostId, runId)`
  - `approveOptimizationMerge(hostId, runId)`
  - `discardOptimizationRun(hostId, runId, reason?)`
  - `submitOptimizationFeedback(hostId, projectId, body)`
- **SQLite 变更**：无（完全复用 `S-38`–`S-41` 已建表）。
- **新增 `ErrorCode`**：无（完整覆盖 `FD-8`/`FD-9` 全部 5 个错误码：`LEARNING_PATH_OUTSIDE_WHITELIST`、`DISTILLATION_ALL_MODELS_EXHAUSTED`、`OPTIMIZER_READONLY_ROLE_MUTATED`、`OPTIMIZER_NODE_IN_COOLDOWN`、`OPTIMIZER_GATE_FAILED`）。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` `M7` Tier-3 总检）

### 6.1 确定性剧本与端到端回归
- [x] `s42-m7-self-evolution-and-optimizer.spec.ts`：四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）完整覆盖 System 1「自进化记忆」控制台（`14` 槽预算、五类记忆、版本树回滚、三层轮转链、Composer *MGM* 胶囊）与 System 2「项目自优化」控制台（`FoundationBridge` 徽标、三级功能树 + L2 微规格卡 Deck、6 角色实时步骤条、扫修问题池、三级离线 Diff、内联沙箱审批、`review_ready` 收件箱合入提案、`/feedback` 指令、`OPTIMIZER_GATE_FAILED` / `OPTIMIZER_NODE_IN_COOLDOWN` 错误恢复），零横向溢出、iOS 触控热区 `>= 44×44px`、零 `console.error` / `pageerror`。
- [x] `scripts/package-macos-app.sh` 刷新版实机打包验收：产出包含 `M0`–`M7` 完整 `42/42` 能力的 `CC-AGENT-RS.app`（`51M`，`codesign --verify --deep --strict` 通过、`--self-check` `idleRssBytes=30,482,432 < 83,886,080` = `29.1 MiB`）与 `CC-AGENT-RS-0.1.0-macos.dmg`（`25M`，`hdiutil verify` 通过）。

### 6.2 `M7` Tier-3 全量自动化验收门禁
- [x] `cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `cargo test --workspace -- --test-threads=1`（`464/464` 100% 通过）
- [x] `ZERO_BANNED_CRATES_PASS` + `WASM_GZIP_BYTES=300109 < 409,600` (`SR-11`) + `ZERO_SECRET_PREFIX_PASS` + `ZERO_PROD_LEAK_PASS`
- [x] `node apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `npm --prefix apps/client run typecheck`（0 错误）+ Vitest 全量 `39/39` 文件（`100%` 通过，含 `s42` 11/11 与 `live-bridge` 10/10）
- [x] Playwright 四象限回归（`s42-m7-self-evolution-and-optimizer.spec.ts` 4/4、`s37-desktop-local-attach.spec.ts` 4/4、`s36-pwa-live-wasm.spec.ts` 1/1）+ 高清 `@2x` 四象限 10 张视觉截图抽检通过

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`aca0b0ee79f8280a1485ed14c6b5568937e7f49b` (`aca0b0e`)
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（`S-42 Spec Reviewer R5` · `06736b3c-0b5d-47b5-86b5-f040491c2180`，0 缺失、0 越界、0 实现偏差）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（`S-42 Standards Reviewer R5` · `5c8015ee-346f-4a60-9e6c-2fc629518b15`，0 硬违规）
- **视觉截图抽检结论（4 象限）**：`PASS`（桌面 `1440×900` 深/浅 + iOS `390×844` 深/浅共 10 张 `@2x` 截图零横向溢出、WCAG AA 对比度达标、iOS 分段栏 `>= 44px` 与内联审批/收件箱提案主按钮 `>= 48px`）
