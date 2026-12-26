# 微切片规格卡：`S-39 · System 1 三层模型轮转洗炼、Composer MGM 推荐胶囊与「自进化记忆」双端控制台`

- **切片编号**：`S-39`
- **覆盖主流场景（`UC`）**：`UC-18`（System 1 完整端到端闭环：隐形载体任务异步批洗炼、独立三层模型额度轮转链 + `0` 写回零丢弃守卫、`>= 8` 轮自动便携交接、多宿主机 E2EE 全局记忆同步、Composer *MGM* 跨引擎胜率推荐胶囊与「自进化记忆」桌面/iOS 双端独立控制台，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/functional-details-spec.md](../functional-details-spec.md) `FD-8`）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-08`, `CS-02`, `CS-03`（严禁每条对话同步阻塞洗炼；`mcp_write_count == 0 && !explicitly_triaged` 严禁把 `pending` 物料标为 `skipped`；临时兜底接管绝不篡改用户主绑定配置；隐形载体任务 `system_hidden = true` 在左栏任务树与 7 列看板中 0% 显露；`S-39` 严禁提前渲染 `S-42` System 2「项目自优化」入口）
- **切片类型（`CS-11` / `Q5` 门禁）**：`UI-Visible`（Tier-1 快内环：Rust + Vitest/Fake-Timer 七态与三段延迟包络回归 + 并行双轴 `/review`；四象限浏览器总检于 `M7` 收官切片 `S-42` 批处理）
- **所属里程碑**：`M7`（2/5）
- **前置依赖切片**：`S-38`
- **状态**：`Signed-Off (Auto /goal · 39/42)`
- **预计代码增量**：`~1,300 LoC`（`crates/cc-protocol/`、`crates/cc-db/`、`crates/cc-engine/src/memory_distiller.rs`、`apps/client/src-tauri/`、`apps/client/src/bridge/`、`apps/client/src/features/memory/`、`apps/client/src/features/stream/`、`apps/client/src/features/pairing/PairingWorkspaceView.tsx`）
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 顶栏/移动导航新增「自进化记忆」入口，打开双端独立控制台（Desktop Modal / Drawer + iOS Bottom Sheet / Tab）：
    - 顶部摘要卡：Turn-1 `14` 槽（`4/5/5`）与 `3,200` 字预算进度条、待洗炼物料计数与 **`[立即洗炼]`** 按钮；
    - 独立三层洗炼模型轮转链编辑器（主模型 + 最多 `5` 个备选 `ExecutorTriple` + 同机富余池开关 + `croner` 周期配置 `30 * * * *`）；
    - 五类记忆分页视图（`个人风格` / `表达缺陷转译` / `盲区护栏` / `跨项目技能` / `项目规范`），支持新建/编辑/删除（`Arm-to-Confirm`）、版本树展开与 **`[回滚至此版本]`**、以及多宿主机 **`[E2EE 同步全局记忆]`**；
    - 「近期采集物料」抽屉（展示脱敏后信号、权重与状态）；
  - Composer 上方非侵入式 ***MGM* 路由推荐胶囊**（基于 `harness_routing_priors` 历史胜率给出轻量推荐，支持 `[切换为推荐执行器]` 与 `[忽略本次]`）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：System 2「项目 / CC-AGENT 自优化」控制台、三级功能树、6 角色步骤条、扫修问题池与 `/feedback` 入口（归属 `S-42`）在生产 DOM 中 0% 渲染。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **非打扰批量洗炼与隐形载体任务（`FD-8 §8.2`）**：宿主机仅在三大时机触发洗炼——① 任务进入终态（`Completed`/`Disposed`）；② 单任务 `pending` 物料累积权重 `>= 5` 且空闲满 `90 s`；③ 宿主机本地 `croner` 定时（默认 `30 * * * *`）或用户点击 `[立即洗炼]`。洗炼通过 `system_hidden = true` 内部载体任务在独立会话中执行（左栏任务树与 7 列看板 0 显露），同一洗炼线程达 `>= 8` 轮自动便携交接换新窗口防上下文漂移。
2. **独立三层模型轮转兜底链 + 零产出零丢弃守卫（`FD-8 §8.2`）**：洗炼模型按 `Tier 1 主模型（额度 < 95% 且健康） → Tier 2 最多 5 个预设备选 ExecutorTriple → Tier 3 同机富余订阅池（可选）` 自动轮转，临时兜底永不篡改主绑定配置；若单轮结算 `mcp_write_count == 0 && !explicitly_triaged`，严禁将 `pending` 物料标为 `skipped`，自动切换下一槽重试，全链耗尽时原样保留 `pending` 并返回 `DISTILLATION_ALL_MODELS_EXHAUSTED`。
3. **双端「自进化记忆」控制台与 Composer *MGM* 胶囊**：用户在桌面或 iOS PWA 可透明检视个人风格、人类表达缺陷转译、盲区护栏、跨项目技能与项目规范，实时观察 `14` 槽/`3,200` 字预算、展开任意条目 `learning_revisions` 版本树一键回滚、触发 E2EE 多宿主机全局记忆同步，并在 Composer 获享基于真实胜率的 *MGM* 非侵入式执行器推荐。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 宿主机尚无已洗炼记忆条目 | `<EmptyState />` + 引导 CTA `[手动新增规则]` / `[立即洗炼]` | `尚未沉淀个人自进化记忆，日常纠偏与回滚将在后台自动无感采集并批量洗炼。` | 新增规则或触发洗炼 |
| **2. `Loading`** | 首次打开面板拉取 `SelfEvolutionSnapshot` | 缓存 `< 2 ms` 直出；冷拉取 `> 150 ms` 展示行内骨架/文案 | `正在同步宿主机自进化记忆与槽位预算…` | 数据到达切 `Ready` |
| **3. `Ready`** | 正常展示五类记忆、槽位条与三层轮转链 | 受控原语卡片 + `tabular-nums` 槽位条（`X / 14 槽 · Y / 3,200 字`）+ 版本树列表 | 完整可编辑、可回滚、可筛选视图 | 编辑、洗炼、回滚或同步 |
| **4. `Optimistic / Streaming`** | 点击 `[立即洗炼]` / `[保存]` / `[回滚至此版本]` | `0–150 ms` 静默锁 → `150 ms–5 s` 行内阶段文案（如 `正在经备选槽位 #2 洗炼 4 条物料…`）→ `> 5 s` 双逃生舱 | `正在异步洗炼待处理物料…` | 收到 `DistillationCompleted` 刷新列表 |
| **5. `Offline-Queued`** | 宿主机离线时提交编辑/回滚/洗炼 | 入离线密文信箱并展示离线排队徽标与 `[撤回]` | `宿主机离线，记忆变更已入离线队列等待重连` | 撤回或宿主机上线同步 |
| **6. `Error-Recoverable`** | 洗炼三层轮转链全耗尽或路径越界 | `<ErrorBanner />` 三要素（`DISTILLATION_ALL_MODELS_EXHAUSTED` / `LEARNING_PATH_OUTSIDE_WHITELIST`） | `自进化洗炼主备模型额度均已耗尽，待处理物料已无损保留` + `[配置轮转备选链]` | 调整轮转链后重试 |
| **7. `Guarded / Disabled`** | 已有洗炼在途（单飞锁）或表单 `200 ms` 预检失败（非法 slug / 备选链 `> 5`） | 按钮置禁用并展示精确原因 | `正在进行一轮洗炼，请等待当前轮次结算` / `备选轮转链最多配置 5 个模型槽位` | 修正后自动解锁 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200 ms` 行内预检） | 触发的 `ClientBridge` / `ClientCommand` | 本地乐观态与三段延迟包络 | 失败 / 超时回滚 |
|---|---|---|---|---|---|
| `[立即洗炼]` | 自进化记忆控制台顶栏 | 无在途洗炼且存在待处理物料（或允许空跑提示） | `triggerMemoryDistillation(hostId)` → `TriggerMemoryDistillation` | `<150 ms` 静默锁 → `>150 ms` 行内阶段文案 → `>5 s` 逃生舱 | 保留全部 `pending` 物料，呈 `<ErrorBanner />` |
| 三层模型轮转链编辑器 `[保存洗炼配置]` | 自进化记忆配置抽屉 | 主模型合法、备选链 `<= 5`、Cron 合法 | `updateSelfEvolutionConfig(hostId, cfg)` → `UpdateSelfEvolutionConfig` | `isDirty` 关闭防丢确认 + 三段延迟包络 | 保留用户输入不清空，呈行内错误 |
| `[新增/保存记忆]` | 五类记忆视图 | slug `[a-z0-9-]+`、标题与内容非空 | `upsertLearningItem(hostId, input)` → `UpsertLearningItem` | 乐观刷新条目并重算 `14` 槽预算 | 失败还原表单并呈 `ErrorBanner` |
| `[回滚至此版本]` | 条目版本树展开区 | 目标 `revisionNo` 不同于当前版本 | `rollbackLearningRevision(hostId, itemId, rev)` → `RollbackLearningRevision` | `Arm-to-Confirm` 确认 + 三段延迟包络 | 失败保持原内容并恢复按钮 |
| `[删除条目]` | 五类记忆卡片 | 条目存在 | `deleteLearningItem(hostId, itemId)` → `DeleteLearningItem` | `Arm-to-Confirm`（3s 自动复位） | 失败恢复卡片 |
| `[E2EE 同步全局记忆]` | 控制台顶栏（`pairedHosts.length >= 2` 时显示） | 至少 2 台已配对宿主机 | `syncGlobalMemoryAcrossHosts(sourceHostId, targetHostId)` → `SyncGlobalMemoryBundle` | 展示跨主机同步进度 | 失败保留两端原有条目不变 |
| Composer *MGM* 胶囊 `[切换为推荐执行器]` / `[忽略]` | 会话 Composer 上方 | 目标域胜率样本 `>= 3` 且推荐执行器健康可用 | 复用既有 `switchHarness` / 本地 dismiss | 瞬时切换或关闭胶囊，不清空 Composer 草稿 | 切换失败保留草稿并提示 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 宽屏 Modal/Drawer（左侧分类导航 + 右侧条目与版本树），`28/32px` 紧凑控件 | 全高 Bottom Sheet（`overscroll-behavior: contain`），分段选择器切换五类记忆，触控热区 `>= 44×44px` |
| **数据体积（`FD-1` / `FD-8`）** | 本地 `client-replica.db` 缓存完整快照 | 仅同步记忆摘要与统计元数据（`< 256 KiB`，严守 `48 MiB` 配额） |
| **表单保护** | `isDirty` 触发 `[继续编辑]/[放弃修改]`；`Esc` 仅关浮层不中断会话 | `>= 16px` 输入防缩放；禁用 `autoFocus`；`Arm-to-Confirm` 防误删 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 定时 `croner` 与用户手动点击 `[立即洗炼]` 同时触发 | 宿主机单飞锁（Single-Flight）合并并发请求，复用同一在途洗炼轮次并同步广播进度，绝不产生重复洗炼与重复写回 |
| 洗炼轮转中途某槽返回 `0` 写回或配额耗尽 | 严禁将 `pending` 标为 `skipped`；自动切换下一健康槽重试，全链耗尽回退 `pending` 并广播 `DistillationCompleted { status: "exhausted" }` |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增 Rust `cc-protocol` 类型（`ts-rs` 自动导出）**：
  - `ErrorCode::DistillationAllModelsExhausted`；
  - DTO：`DistillationRunSummaryDto`、`SelfEvolutionSnapshotDto`、`MgmRoutingSuggestionDto`；
  - `ClientCommand`：`UpdateSelfEvolutionConfig`、`TriggerMemoryDistillation`；
  - `DomainEvent`：`SelfEvolutionConfigUpdated`、`MemoryDistillationStarted`、`MemoryDistillationCompleted`。
- **SQLite 变更**：复用 `S-38` 已建表 `self_evolution_config`、`learning_episodes`、`learning_items`、`learning_revisions`、`harness_routing_priors` 与 `tasks.system_hidden`，无破坏性迁移。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `DISTILLATION_ALL_MODELS_EXHAUSTED` | 自进化洗炼主模型、最多 5 个备选槽与富余池全部无可用额度 | `自进化洗炼主备模型额度均已耗尽，待处理物料已无损保留` | `[配置轮转备选链]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` Tier-1）

### 6.1 确定性剧本与单测覆盖
- [x] Rust 垂直 TDD：三层轮转链选槽、临时兜底不改写主绑定、`mcp_write_count == 0` 严禁标 `skipped` 并自动切槽、全耗尽返回 `DISTILLATION_ALL_MODELS_EXHAUSTED`、`>= 8` 轮自动便携交接、3 类触发时机（终态 / `weight>=5 && idle>=90s` / `croner`）与 `system_hidden` 任务过滤。
- [x] Vitest + Fake-Timer 组件单测（`s39-self-evolution-memory.test.tsx`）：覆盖全部 7 态、三段延迟包络（`0–150ms` / `150ms–5s` / `>5s`）、`14` 槽 `3,200` 字预算条、五类记忆切换与 `Arm-to-Confirm` 删除/回滚、三层轮转链 `<= 5` 校验与 `isDirty` 关闭保护、Composer *MGM* 胶囊切换/忽略、以及 0% System 2 DOM 渲染断言。

### 6.2 自动化验收命令与断言
- [x] `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p cc-protocol -p cc-db -p cc-engine -p cc-desktop -- --test-threads=2`
- [x] `npm --prefix apps/client run build:wasm`（`WASM_GZIP_BYTES = 292,371 < 409,600`）
- [x] `node apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `npm --prefix apps/client run typecheck` + `(cd apps/client && npx vitest run --maxWorkers=4)`（38/38 文件、247/247 用例全通过）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`fc918bd`
- **Spec Reviewer（对照本规格卡）**：`PASS (R3 · 0 阻塞缺陷)` — [S-39 Spec Reviewer R3](conversation://0283d636-0c8b-41a7-9612-231b9529d5a9)
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS (R3 · 0 阻塞违规)` — [S-39 Standards Reviewer R3](conversation://de650d9a-1ffb-447e-b25d-ec5ba8932ccb)
- **视觉截图抽检结论（4 象限）**：`Deferred to M7 Tier-3 Exit (S-42) per CS-11 v1.2`
