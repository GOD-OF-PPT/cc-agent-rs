# 微切片规格卡：`S-40 · System 2 三级功能树、L2 整批微规格卡、扫修分离问题池与冷区退避调度引擎`

- **切片编号**：`S-40`
- **覆盖主流场景（`UC`）**：`UC-19`（System 2 底座与调度层：桥接 System 1 `FoundationBridge`、硬封顶 3 级功能树与 `cc-agent-rs` 内置全栈树 + L2 整批七态微规格卡 + 第三方 Git 仓自动推导、隔离只读广度扫描 `Findings Backlog`（Jaccard `>= 0.62` 去重与 `attempt_count >= 3` 防毒丸跳过）、运行前远端基线五态无损对齐与冷区/两级失败退避/防分支碰撞调度器，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/functional-details-spec.md](../functional-details-spec.md) `FD-9 §9.1–9.2`）
- **受控功能边界（Non-Goals 红线）**：`B-08`, `B-09`, `CS-02`, `CS-09`, `CS-10`（严禁将功能树拆至 4–5 级单文件/单按钮；严禁在主工作区 `main_dir` 直接写盘或执行 `git reset --hard`；广度扫描临时 Worktree 扫完必 `discard` 0 残留；严禁对连续失败节点无冷却空转；`S-40` 为纯底座切片，0% 渲染 System 2 UI）
- **切片类型（`CS-11` / `Q5` 门禁）**：`Headless-Foundation`（Tier-1 Rust/TS 定向单测 + `build:wasm` `SR-11` 检查 + 并行双轴 `/review`）
- **所属里程碑**：`M7`（3/5）
- **前置依赖切片**：`S-38`, `S-39`
- **状态**：`Signed-Off (Auto /goal · 40/42)`
- **预计代码增量**：`~1,100 LoC`（`crates/cc-protocol/`、`crates/cc-db/`、`crates/cc-engine/src/optimizer_catalog.rs`、`crates/cc-engine/src/optimizer_scheduler.rs`、`apps/client/src/bridge/generated/`）
- **本切片新增显露的 UI 控件（100% 闭环）**：无（`Headless-Foundation` 纯底座切片；所有 System 2 控制台 UI 归属 `S-42`，本切片在生产 DOM 中 0% 渲染）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：`S-42`「项目 / CC-AGENT 自优化」控制台、三级功能树面板、6 角色步骤条与 `/feedback` 入口保持 0% 渲染。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **System 1 → System 2 `FoundationBridge` 显式桥接（`UC-19`）**：自优化引擎通过只读 `FoundationBridge` 读取 System 1 的个人风格、表达缺陷转译、工程盲区护栏以及按项目聚合的报错/纠偏摩擦信号权重，驱动后续问题扫描与冷区调度优先级。
2. **硬封顶 3 级功能树与 L2 整批七态微规格卡（`FD-9 §9.1`）**：在 `Host SSoT` 落地 `project_feature_nodes`、`project_optimization_configs`、`project_optimization_findings`、`project_optimization_runs` 四表；严格校验节点深度 `1 <= level <= 3`（拒绝 `>= 4` 级碎切片）。内置 `cc-agent-rs` 全栈三级树（`L1 功能域 → L2 垂直模块 → L3 原子全栈切片`，每个 `L2` 锚定 `2–4` 张七态 `Zero-Stub` 微规格卡，显式声明 `surface_kind: UiUx | BackendState | HostRuntime`、允许路径白名单、邻卡不变量与 `< 10 s` Tier-1 快测命令，硬性剥离慢速 Playwright E2E），并支持对任意第三方 Git 仓库基于顶层目录与构建清单自动合成 3 级功能树。
3. **隔离广度扫描 `Findings Backlog` 与五态基线对齐 + 冷区退避调度（`FD-9 §9.2`）**：广度扫描在只读临时 Worktree 中产出问题项，经 `SecretRedactor`、斜杠中和、指纹 + 同文件 Jaccard `>= 0.62` 去重后落库并立即 `discard` 临时 Worktree；调度器运行前先执行无损 `git fetch` 判定五态（`synced | fast_forwarded | branched_from_origin | local_ahead | diverged`，绝不 `git reset --hard`），按「未覆盖冷区优先 → System 1 摩擦信号 + open 问题池加权 → 健康度」选点，实施 `HEALTHY_NOOP` `24 h` 冷静期、两级 `gate_failed` 退避（首次带 `failure_blacklist` 重试 `1` 次，连续 `2` 次失败写 `12 h–24 h` 冷却，问题池 `attempt_count >= 3` 自动跳过无人值守轮询）、同节点连续修补 `>= 3` 次升级 `arch_consolidation`、以及同 `L1/L2` 存在 `review_ready` 提案时自动降权轮换防分支碰撞。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

> 本切片为 `Headless-Foundation` 纯后端/协议/调度底座切片（0% UI DOM 增量）；其状态机契约由 `S-42` 控制台完整映射渲染。

| 状态 | 触发条件 | 协议 / 调度契约表现 | 精确结构化文案 / 字段 | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 项目尚未初始化功能树或问题池为空 | 返回空树/空问题池，支持一键触发内置树加载或第三方 3 级推导 | 无界面占位 | 初始化功能树或执行只读扫描 |
| **2. `Loading`** | 执行 3 级树推导或只读广度扫描 | 后台异步作业推进 | 不适用（`S-42` 呈现） | 写入 `project_feature_nodes` / `findings` |
| **3. `Ready`** | 功能树与调度配置就绪 | `select_next_optimization_node()` 返回确定性候选节点与原因 | 含 `surface_kind`、`baseline_state` 与加权分 | 供 `S-41` 6 角色流水线执行 |
| **4. `Optimistic / Streaming`** | 批量导入扫描发现或提交 `/feedback` | 单写 Actor 幂等去重落库并广播 `OptimizationFindingUpserted` | 零主工作区修改 | 落库就绪 |
| **5. `Offline-Queued`** | 离线配置自优化策略或提交反馈 | 走标准 UUIDv7 离线密文信箱 | 遵循 `S-05` 离线队列机制 | 宿主机上线重放 |
| **6. `Error-Recoverable`** | 手动选中处于冷静/退避冷却期的节点 | 返回 `AppError(ErrorCode::OptimizerNodeInCooldown)` | `该功能切片当前处于退避冷却期，避免重复空转消耗额度` + `[切换冷区切片]` | 强制巡检或切冷区切片 |
| **7. `Guarded / Disabled`** | 试图创建 `level > 3` 节点或 `attempt_count >= 3` 毒丸项 | 拒绝超深节点；自动轮询跳过毒丸项 | 返回明确原因防止空转 | 归并到合法 `L3` 切片 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

本切片为 `Headless-Foundation`，新增 `0` 个 UI 控件；底层 `ClientCommand` 均 100% 端到端闭环至 `SqliteHostStore` 与 `cc-engine`：

| 命令 / 入口 | 所属层 | 前置校验 | 触发行为 | 原子持久化 | 失败回滚 |
|---|---|---|---|---|---|
| `ClientCommand::InitOptimizationFeatureTree` | `cc-protocol` → `cc-engine` → `cc-db` | 校验 `project_id` 存在且硬封顶 `level <= 3` | 为 `cc-agent-rs` 加载内置全栈三级树 + L2 微规格卡，或为第三方仓自动合成 3 级树 | 单事务写入 `project_feature_nodes` + `DomainEvent::OptimizationFeatureTreeUpdated` | 失败回滚事务不留残缺树 |
| `ClientCommand::UpdateOptimizationConfig` | `cc-protocol` → `cc-engine` → `cc-db` | 校验 Cron、冷却时长与 `auto_merge_low_risk` 合法 | 更新 `project_optimization_configs` | 落库并发射 `OptimizationConfigUpdated` | 原配置不变 |
| `ClientCommand::SubmitOptimizationFeedback` | `cc-protocol` → `cc-engine` → `cc-db` | `SecretRedactor` + 斜杠中和 + Jaccard `>= 0.62` 去重 | 将用户 `/feedback` 写入对应 `L3` 问题池高优条目 | 落库并发射 `OptimizationFindingUpserted` | 失败返回 `AppError` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异
- 本切片为 `Headless-Foundation`，桌面与 iOS PWA UI 零改动；协议类型经 `ts-rs` 单源导出且维持 `SR-11` `< 409,600 B`。

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与平滑表现 |
|---|---|
| 广度扫描与用户手动提交 `/feedback` 同时命中同一源码问题 | 单写 Actor 按指纹与同文件 Jaccard `>= 0.62` 原子合并去重，保留更高严重度与关联证据，绝不产生重复问题卡 |
| 同一 `L1/L2` 已有 `review_ready` 提案时定时器再次触发调度 | 调度器自动对同父模块节点施加防碰撞降权并轮换至其他冷区功能域；所有模块均冷却时安全返回 `None` 零空转 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增 Rust `cc-protocol` 类型（`ts-rs` 自动导出）**：
  - `ErrorCode::OptimizerNodeInCooldown`；
  - 枚举：`OptimizationSurfaceKind`（`UiUx | BackendState | HostRuntime`）、`RemoteBaselineState`（`Synced | FastForwarded | BranchedFromOrigin | LocalAhead | Diverged`）、`OptimizationFindingStatus`（`Open | Claimed | Resolved | SkippedPoisonPill`）、`OptimizationRunDisposition`、`OptimizationRole`（`Scanner | Architect | Implementer | Reviewer | Tester | Evolver`）；
  - DTO：`FeatureMicroSpecCardDto`、`ProjectFeatureNodeDto`、`ProjectOptimizationConfigDto`、`OptimizationFindingDto`、`ScheduleSelectionDto`；
  - `ClientCommand`：`InitOptimizationFeatureTree`、`UpdateOptimizationConfig`、`SubmitOptimizationFeedback`；
  - `DomainEvent`：`OptimizationFeatureTreeUpdated`、`OptimizationConfigUpdated`、`OptimizationFindingUpserted`。
- **新增 SQLite 表（`0001_host_init.sql`，零 `event_log` 同步 FTS 触发器）**：
  - `project_feature_nodes`、`project_optimization_configs`、`project_optimization_findings`、`project_optimization_runs`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `OPTIMIZER_NODE_IN_COOLDOWN` | 目标切片处于 `24h` 健康冷静期或 `12h–24h` 连续失败退避期 | `该功能切片当前处于退避冷却期，避免重复空转消耗额度` | `[切换冷区切片]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` Tier-1）

### 6.1 确定性验证场景（Rust 垂直 TDD）
- [x] 硬封顶 3 级功能树校验：内置 `cc-agent-rs` 全栈树通过全部 `L1/L2/L3` 及 `surface_kind` 校验；尝试写入 `level == 4` 被硬拒绝；第三方临时 Git 仓自动推导合法 3 级树（含碰撞目录名去重）且绝不夹带慢速 Playwright 命令。
- [x] 扫修分离问题池：隔离只读扫描完 `discard` 临时 Worktree 0 残留；入库前敏感词脱敏 + 斜杠中和（`list_optimization_findings` / `replay_since` / FTS5 0 泄露）；指纹与同文件 Jaccard `>= 0.62` 精准去重；`attempt_count >= 3` 自动标为跳过不进入无人值守调度；结项仅按精确规范路径关闭与 `touched_paths` 有交集的条目并释放其余项回 `open`。
- [x] 远端基线五态无损对齐：`synced` / `fast_forwarded` / `branched_from_origin` / `local_ahead` / `diverged` 全部在真实本地临时 Git 仓（含脏主工作区与非默认功能分支场景）验证，主目录脏改动与功能分支 HEAD 100% 原样完好，选项注入分支名被硬拒绝。
- [x] 冷区退避与防碰撞调度：验证冷区优先 + System 1 `FoundationBridge` 摩擦加权、`HEALTHY_NOOP` `24h` 冷静期、首次失败重试 1 次 + 连续 2 次失败 `12h–24h` 退避（手动选中返回 `OPTIMIZER_NODE_IN_COOLDOWN`）、`>= 3` 次修补升级 `arch_consolidation`、同模块 `review_ready` 自动降权轮换与 `UpdateOptimizationConfig` 端到端生效。

### 6.2 自动化验收命令与断言
- [x] `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p cc-protocol --lib` (181/181) + `cc-client-wasm --lib` (8/8) + `cc-db --lib` (2/2) + `cc-adapters --lib` (35/35) + `cc-engine --lib --test s38_... --test s39_... --test s40_... --test s33_...` (41/41) + `cc-client-core --lib` (4/4) + `cc-desktop --bins` (8/8)
- [x] `npm --prefix apps/client run build:wasm`（`WASM_GZIP_BYTES = 297,708 < 409,600`，`SR-11` PASS）
- [x] `node apps/client/scripts/check-ui-standards.mjs`（0 violations） + `npm --prefix apps/client run typecheck`（0 errors） + `ZERO_BANNED_CRATES_PASS` + `ZERO_SECRET_PREFIX_PASS`

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`370429b`
- **Spec Reviewer（对照本规格卡）**：`PASS`（R1 [0e8519ae](conversation://0e8519ae-18a4-4f1e-aa22-25e8e5c748f5) 暴露 3 项阻塞缺口并全部修复；R2 [b5b84352](conversation://b5b84352-5d81-4e97-974a-dd477820d177) **`VERDICT: PASS`**，0 缺陷）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（R1 [28082d5c](conversation://28082d5c-9929-42df-bdb6-831110cd2933) 暴露 5 项阻塞违规并全部修复；R2 [6ffa027b](conversation://6ffa027b-1a43-40a9-b286-f7ff8f847552) **`VERDICT: PASS`**，0 违规）
- **视觉截图抽检结论（4 象限）**：`N/A（Headless-Foundation 纯底座切片，UI 显露于 S-42）`
