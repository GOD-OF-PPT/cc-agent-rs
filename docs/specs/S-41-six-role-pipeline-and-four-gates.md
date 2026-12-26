# 微切片规格卡：`S-41 · System 2 单隔离 Worktree 六角色流水线、防死锁四重门禁与三级离线 Diff 快照`

- **切片编号**：`S-41`
- **覆盖主流场景（`UC`）**：`UC-19`（System 2 核心执行引擎：单隔离 Worktree 六角色关注点分离流水线 `Scanner → Architect → Implementer ⇄ Reviewer ⇄ Tester → Evolver`、按角色独立 `ExecutorTriple` 覆盖与三层额度轮转、只读角色 `BLAKE3` 零修改校验与非空输出守卫、`<= 4` 生产文件白名单、增量复审防移动球门、活动心跳动态超时、未转义引号容错 JSON 解析、`surface_kind` 防死锁四重门禁、根因日志摘录、双轨合入与三级离线 Diff 快照，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/functional-details-spec.md](../functional-details-spec.md) `FD-9 §9.3`）
- **受控功能边界（Non-Goals 红线）**：`B-08`, `B-09`, `CS-02`, `CS-09`, `CS-10`（严禁在 `main_dir` 直接跑写任务；严禁 `② Architect` 放开 `> 4` 生产文件；严禁对 `BackendState`/`HostRuntime` 强索前端 UI 文件导致 Catch-22 死锁；严禁 `0` 字节空输出误判为 `HEALTHY_NOOP` 或 `PASS`；门禁失败必立即丢弃回收沙箱 0 残留；`S-41` 为纯底座切片，0% 渲染 System 2 UI）
- **切片类型（`CS-11` / `Q5` 门禁）**：`Headless-Foundation`（Tier-1 Rust/TS 定向单测 + `build:wasm` `SR-11` 检查 + 并行双轴 `/review`）
- **所属里程碑**：`M7`（4/5）
- **前置依赖切片**：`S-40`
- **状态**：`Signed-Off (Auto /goal · 41/42)`
- **预计代码增量**：`~1,350 LoC`（`crates/cc-protocol/`、`crates/cc-db/`、`crates/cc-engine/src/optimizer_pipeline.rs`、`crates/cc-engine/src/optimizer_gates.rs`、`apps/client/src/bridge/generated/`）
- **本切片新增显露的 UI 控件（100% 闭环）**：无（`Headless-Foundation` 纯底座切片；控制台 UI 与收件箱合入卡归属 `S-42`）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：`S-42`「项目 / CC-AGENT 自优化」控制台、6 角色步骤条、三级 Diff 查看器与 `review_ready` 合入提案卡在生产 DOM 中 0% 渲染。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **单隔离 Worktree 六角色流水线与只读 `BLAKE3` 铁律（`FD-9 §9.3`）**：每次运行创建 `1` 个共享隔离 Worktree（`cc/opt-<run_id>`），依次以新鲜上下文会话驱动 `① Scanner → ② Architect → ③ Implementer ⇄ ④ Reviewer ⇄ ⑤ Tester → ⑥ Evolver`，每角色支持独立 `ExecutorTriple` 与三层额度轮转。只读角色（`①/②/④`）执行前后由宿主机校验工作树 `BLAKE3` 快照——任何擅自写文件立即判 `OPTIMIZER_READONLY_ROLE_MUTATED` 中止并回收沙箱；且 `0` 字节空输出严禁误判为 `HEALTHY_NOOP` 或 `PASS`。内置容错 JSON 状态机修复未转义双引号，稳健提取 `<SCAN_REPORT_JSON>` / `<ARCH_PLAN_JSON>` / `<EVOLVER_FEEDBACK_JSON>`，正交发现转存 `<DEFERRED_FINDINGS_JSON>` 写入问题池。
2. **增量复审防移动球门与活动心跳动态超时（`FD-9 §9.3`）**：`② Architect` 生产文件白名单硬上限 `<= 4` 个；返工环硬上限 `max_rework_rounds = 2`；若 `④ Reviewer` 已 `PASS` 仅因 `⑤ Tester` 或 Gate 4 失败返工，下一轮复审仅注入本轮增量修复 Hunks 范围防移动球门，且 `⑤ Tester` 返回 `REWORK` 时跳过冗余 Gate 4 直返 `③ Implementer`。阶段超时按活跃心跳动态判定：静默 `>= 8 m` 按 `35 m` 软超时回收，持续流式输出宽限至 `60 m` 硬上限（整轮 `120 m` 软 / `160 m` 硬）。
3. **防死锁四重门禁、双轨处置与三级离线 Diff 回看（`FD-9 §9.3`）**：
   - **Gate 1**：白名单与敏感文件守卫（前端路径自动放行同模块 `.css`）；
   - **Gate 2**：声明式不变量、`SecretRedactor` 零密钥泄漏与 **`surface_kind` 感知 UI 守卫**（`BackendState` / `HostRuntime` 强制豁免前端生产文件改动，彻底消除 Catch-22 死锁；仅 `UiUx` 要求 `>= 1` 个非测试前端生产文件防纯测充数）；
   - **Gate 3**：生产净增行数与文件数预算（测试文件行数豁免生产净增卡点，受 `3×` 宽松总上限保护）；
   - **Gate 4**：宿主机在隔离 Worktree 内实跑定向编译/单测，失败优先提取含 `FAIL` / `error[E` / `AssertionError` 的根因行而非截断末尾字节；门禁失败返回 `OPTIMIZER_GATE_FAILED` 并立即丢弃回收沙箱 0 残留。
   - **双轨处置与三级 Diff**：后端低风险全绿且基线未分叉可按 `auto_merge_low_risk` 自动合入（主目录同文件脏冲突自动降级 `review_ready`）；显性 `UiUx` / `arch_consolidation` / `diverged` 必入 `review_ready` 提案卡等待人工确认合入或丢弃；结算持久化 `<= 256 KiB` 脱敏 `diff_snapshot`，支持「Tier 1 活跃沙箱实时 Diff → Tier 2 离线快照秒开 → Tier 3 合并提交 `git log -n 1 -m --first-parent -p` 回填缓存」三级零丢失回看，且 `⑥ Evolver` 知识蒸馏结果自动反哺 System 1 `learning_episodes`。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

> 本切片为 `Headless-Foundation` 纯后端/流水线/门禁底座切片（0% UI DOM 增量）；七态渲染于 `S-42` 交付。

| 状态 | 触发条件 | 协议 / 流水线状态表现 | 精确结构化文案 / 字段 | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 项目尚未执行过自优化流水线 | `list_optimization_runs()` 返回空 | 无界面占位 | 手动或定时触发首轮 |
| **2. `Loading`** | 启动远端基线对齐与隔离 Worktree | 发射 `OptimizationRunUpdated { stage: "preparing" }` | 含 `baseline_state` | 进入 `Scanner` |
| **3. `Ready`** | 轮次完成（`auto_merged` / `review_ready` / `healthy_noop`） | 持久化 6 角色回执与 `<= 256 KiB` 脱敏 `diff_snapshot` | 完整四重门禁明细与根因摘录 | 批准合入、丢弃或查看 Diff |
| **4. `Optimistic / Streaming`** | 6 角色流水线流式推进与返工环 | 实时发射阶段事件、心跳时间戳与增量返工轮次 | 含当前角色、`ExecutorTriple` 与心跳态 | 进入四重门禁结算 |
| **5. `Offline-Queued`** | 离线触发 `ApproveOptimizationMerge` / `DiscardOptimizationRun` | 走 UUIDv7 离线密文信箱 | 遵循 `S-05` 机制 | 宿主机上线执行 |
| **6. `Error-Recoverable`** | 只读角色写脏沙箱或未通过四重门禁 | 立即丢弃回收沙箱并返回 `OPTIMIZER_READONLY_ROLE_MUTATED` / `OPTIMIZER_GATE_FAILED` | 附精准 `FAIL`/`error[E` 根因摘录与脱敏 Diff 快照 | 查看根因或下轮带黑名单重试 |
| **7. `Guarded / Disabled`** | 沙箱命中受控工具审批或同项目并发写互斥 | 挂起透传审批至收件箱/控制台；同节点互斥拒绝重复启动 | 零盲改主分支 | 审批放行或等待前序结束 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

本切片为 `Headless-Foundation`，新增 `0` 个 UI 控件；底层 `ClientCommand` 100% 闭环至 `cc-engine::optimizer_pipeline` 与 `SqliteHostStore`：

| 命令 / 入口 | 所属层 | 前置校验 | 触发行为 | 原子持久化 | 失败回滚 |
|---|---|---|---|---|---|
| `ClientCommand::StartOptimizationRun` | `cc-protocol` → `cc-engine` → `cc-db` | 校验节点非冷却（除非 `force: true`）与基线可用 | 派生隔离 Worktree 跑 6 角色流水线与四重门禁，失败自动回收沙箱 | 更新 `project_optimization_runs` + `findings` + `DomainEvent::OptimizationRunUpdated` | 异常/门禁失败立即回收沙箱，主分支 0 变更 |
| `ClientCommand::ApproveOptimizationMerge` | `cc-protocol` → `cc-engine` → `cc-db` | 校验 `status == ReviewReady` 且沙箱分支有效 | 将隔离分支合入目标分支、关闭关联 `touched_paths` 问题池项、释放其余项、回填合并提交哈希并清理沙箱 | 落库更新为 `Merged` 并发射 `OptimizationRunUpdated` | 合入冲突自动 `git merge --abort`，返回 `DISPOSAL_MERGE_CONFLICT` 保持主工作区干净 |
| `ClientCommand::DiscardOptimizationRun` | `cc-protocol` → `cc-engine` → `cc-db` | 校验轮次未合并 | 回收隔离 Worktree、释放认领的问题项回 `open`、按需写入负向反馈至 System 1 `learning_episodes` | 更新为 `Discarded` 并发射 `OptimizationRunUpdated` | 失败返回 `AppError` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异
- 本切片为 `Headless-Foundation`，UI 零改动；三级 Diff 查询接口支持桌面与 iOS 按需读取 `<= 256 KiB` 脱敏快照，遵守 `FD-1` 移动端内存上限。

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与平滑表现 |
|---|---|
| 双端同时点击 `ApproveOptimizationMerge` 与 `DiscardOptimizationRun` | 单写 Actor 串行裁决先到者，后到者以幂等/终态非破坏性提示消解，绝不双重合并或误删已合入提交 |
| 沙箱已被清理后用户仍请求查看历史轮次 Diff | 自动降级走 Tier 2 `diff_snapshot` 离线秒开；若快照缺失且已合入则走 Tier 3 `git log -n 1 -m --first-parent -p <merge_sha>` 实时回填并缓存 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增 Rust `cc-protocol` 类型（`ts-rs` 自动导出）**：
  - `ErrorCode::OptimizerReadonlyRoleMutated`、`ErrorCode::OptimizerGateFailed`；
  - DTO：`OptimizationRoleReceiptDto`、`FourGateEvaluationDto`、`OptimizationRunDto`、`OptimizationDiffResultDto`；
  - `ClientCommand`：`StartOptimizationRun`、`ApproveOptimizationMerge`、`DiscardOptimizationRun`；
  - `DomainEvent`：`OptimizationRunUpdated`。
- **SQLite 变更**：复用 `S-40` `project_optimization_runs` 表持久化角色回执、四重门禁 JSON、`diff_snapshot`（`<= 256 KiB`）、`merge_commit_sha` 与 `baseline_state`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `OPTIMIZER_READONLY_ROLE_MUTATED` | 只读角色（`Scanner`/`Architect`/`Reviewer`）擅自修改沙箱文件 | `只读角色违反不可变契约修改了工作区，已中止本轮并回收沙箱` | `[查看门禁报告]` |
| `OPTIMIZER_GATE_FAILED` | 沙箱补丁未通过四重组合验收门禁 | `沙箱补丁未通过四重验收门禁，已自动丢弃沙箱保护主分支干净` | `[查看根因摘要与 Diff]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` Tier-1）

### 6.1 确定性验证场景（Rust 垂直 TDD）
- [x] 只读角色 `BLAKE3` 守卫与空输出守卫：`Scanner`/`Architect`/`Reviewer` 偷改文件立即触发 `OPTIMIZER_READONLY_ROLE_MUTATED` 并 0 残留回收沙箱；`0` 字节输出被拒绝不误判 `HEALTHY_NOOP`/`PASS`（支持轮转至 Tier-2 备选槽且不改写主绑定）。
- [x] `Architect` `<= 4` 文件硬上限 + 未转义引号 JSON 状态机容错解析 + `<DEFERRED_FINDINGS_JSON>` 入池 + 增量复审 Hunks + `max_rework_rounds = 2` + `Tester` `REWORK` 跳过冗余 Gate 4 + 活动心跳超时（`8m` 静默 → `35m` 软 / 活跃 `60m` 硬，整轮 `120m`/`160m`）。
- [x] 防死锁四重门禁：`BackendState`/`HostRuntime` 无前端改动通过 Gate 2（0 死锁）；`UiUx` 纯测无前端生产文件被 Gate 2 拦截；前端路径自动放行同模块 `.css`；Gate 1 闭环拦截 `../`/`.git`/`.github/workflows/`；测试 LoC 豁免生产净增（受 `3×` 总上限保护）；Gate 4 接入 `ProcessTreeGuard` 进程组收割并优先提取 `FAIL`/`error[E` 根因行；`SecretRedactor` 拦截新增 Diff 凭据与行首 `Cookie:` 及 160 字边界截断；门禁失败自动丢弃沙箱 0 残留并返回 `OPTIMIZER_GATE_FAILED`。
- [x] 双轨合入与三级 Diff：低风险后端未分叉走 `auto_merge_low_risk`（主目录脏冲突自动降级 `review_ready`）；`UiUx`/`arch_consolidation`/`diverged` 强制 `review_ready`；并发 `ApproveOptimizationMerge` 与 `DiscardOptimizationRun` 串行裁决无双重合并；Tier 1 实时 → Tier 2 `<= 256 KiB` 离线快照 → Tier 3 `git log -n 1 -m --first-parent -p` 回填缓存全绿；`Evolver` 回写反哺 System 1 `learning_episodes`。

### 6.2 自动化验收命令与断言
- [x] `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test -p cc-protocol --lib` (190/190) + `cc-client-wasm --lib` (8/8) + `cc-db --lib` (2/2) + `cc-adapters --lib` (35/35) + `cc-engine --lib --test s38_... --test s39_... --test s40_... --test s41_... --test s33_...` (45/45) + `cc-client-core --lib` (4/4) + `cc-desktop --bins` (8/8)
- [x] `npm --prefix apps/client run build:wasm`（`WASM_GZIP_BYTES = 300,109 < 409,600`，`SR-11` PASS）
- [x] `node apps/client/scripts/check-ui-standards.mjs`（0 violations） + `npm --prefix apps/client run typecheck`（0 errors） + `ZERO_BANNED_CRATES_PASS` + `ZERO_SECRET_PREFIX_PASS`

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`045f0a1`
- **Spec Reviewer（对照本规格卡）**：`PASS`（R1 [615ad970](conversation://615ad970-fab0-4768-80a3-84123401b5df) **`VERDICT: PASS`**；R2 [6f7f55cc](conversation://6f7f55cc-8b4d-472b-9b0f-ccd9856a224f) **`VERDICT: PASS`**，0 缺陷）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（R1 [3ed1bda8](conversation://3ed1bda8-54f8-4d8f-9960-34e9b7724f2c) 暴露 5 项阻塞违规并全部修复；R2 [b74cb970](conversation://b74cb970-7032-46ef-be30-9f2f96ae0577) **`VERDICT: PASS`**，0 违规）
- **视觉截图抽检结论（4 象限）**：`N/A（Headless-Foundation 纯底座切片，UI 显露于 S-42）`
