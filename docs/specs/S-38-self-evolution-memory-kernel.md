# 微切片规格卡：`S-38 · System 1 个人自进化记忆内核、无感脱敏采集、首轮 14 槽挂载与白名单落盘同步`

- **切片编号**：`S-38`
- **覆盖主流场景（`UC`）**：`UC-18`（System 1 个人自进化记忆底座内核：`Host SSoT` 双层五类记忆、`learning_episodes` 无感脱敏与孤立斜杠全角中和采集、语义合并与跨项目晋升、贝叶斯效用与 RSI 版本树回滚、Turn-1 `14` 槽 `<= 3,200` 字 + `domain_triggered` 动态挂载、`~/.agents/{rules,skills}` 白名单防逃逸落盘与受控 `AGENTS.md`/`CLAUDE.md`/`GEMINI.md` 锚点区块同步，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/functional-details-spec.md](../functional-details-spec.md) `FD-8`）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-08`, `CS-02`, `CS-09`, `CS-10`, `SR-11`（不做 LLM 权重微调或外置向量库；严禁在 `cc-relay` 存储或解密任何记忆明文；严禁每条对话同步阻塞跑洗炼；严禁向第三方项目静默散落未跟踪 `.agents/` 碎片污染 `git status`；`S-38` 为纯底座切片，0% 渲染任何 `M7` UI 入口；保持 `cc-client-wasm` `WASM_GZIP_BYTES < 409,600`）
- **切片类型（`CS-11` / `Q5` 门禁）**：`Headless-Foundation`（Tier-1 Rust/TS 定向单测 + `build:wasm` `SR-11` 检查 + 并行双轴 `/review`）
- **所属里程碑**：`M7`（1/5）
- **前置依赖切片**：`S-35`, `S-36`, `S-37`
- **状态**：`Signed-Off (Auto /goal · 38/42)`
- **预计代码增量**：`~1,200 LoC`（`crates/cc-protocol/src/{error.rs,domain.rs,envelope.rs}`、`crates/cc-db/{migrations/0001_host_init.sql,src/host_store.rs}`、`crates/cc-engine/src/{memory_kernel.rs,stream_pump.rs,daemon_runtime.rs,lib.rs}`、`crates/cc-client-core/`、`apps/client/src-tauri/`、`apps/client/src/bridge/generated/`）
- **本切片新增显露的 UI 控件（100% 闭环）**：无（`Headless-Foundation` 纯底座切片；所有 System 1 控制台与 Composer *MGM* 胶囊归属 `S-39`，本切片在生产 DOM 中 0% 渲染）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：`S-39`「自进化记忆」独立控制台与 Composer *MGM* 推荐胶囊、`S-42`「项目 / CC-AGENT 自优化」控制台、三级功能树与 6 角色步骤条均保持 0% 渲染。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **零延迟无感物料采集与防劫持清洗（`FD-8 §8.1`）**：当用户在任意项目中触发 `TurnRollback`/`InterruptRedirect`（权重 `5`）、`MidTurnSteer`/`PlanRejected`/`ApprovalDeniedWithNote`/`DiffBatchRework`（权重 `4`）、`GoldenOneShot`（权重 `3`）或 `ManualExecutorOverride`/`UserCorrection`（权重 `2`）时，宿主机自动过滤“好/继续/确认/1”等低信息确认短句与系统唤醒词，100% 先经 `SecretRedactor` 脱敏再执行 `neutralize_embedded_slash_commands`（将非 URL / 非文件路径中的孤立 `/handoff`、`/learn`、`/goal` 等斜杠前缀替换为全角 `／`），异步写入 `host.db` `learning_episodes` 并累计 `harness_routing_priors`。
2. **双层五类记忆、语义合并、跨项目晋升与 RSI 版本树回滚（`FD-8 §8.3`）**：在 `Host SSoT`（`host.db`）持久化 `learning_items`、`learning_episodes`、`learning_revisions`、`session_learning_attributions`、`harness_routing_priors`、`self_evolution_config` 及 `tasks.system_hidden`（对用户可见任务树与看板 100% 透明隐藏）。同作用域同分类新增条目文本相似度 `>= 0.52` 自动走 `semantic_merge` 修订防碎片；`>= 2` 个独立项目验证同构的规则自动剥离项目路径晋升至 `Global`；每次 `Create/Revise/Merge/Promote/Rollback` 均留存 `learning_revisions` 支持任意条目一键回滚；会话结算更新贝叶斯效用分 `U_i = (P_i + 3) / (P_i + N_i + 5)` 并自动降级低效用条目。
3. **Turn-1 硬预算 `14` 槽挂载与白名单安全落盘（`FD-8 §8.3` & `B-08`）**：新建底层会话首轮严格按 `persona_style <= 4`、`expression_defect <= 5`、`defect_guardrail <= 5`（总计 `<= 14` 槽、`<= 3,200` 字符）拼装 `[PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]` Preamble（附加按 `trigger_globs`/任务域匹配的 `domain_triggered` 条目，且仅在 4 类高风险触发器下输出 `<= 5` 行边界提示），严禁污染用户可见 `event_log`；`Global` 规则/技能仅允许写入宿主机 `~/.agents/rules/<slug>.md` 与 `~/.agents/skills/<slug>/(SKILL|REFERENCE).md`（严格校验 `[a-z0-9-]+` 与父目录软链防逃逸，越界返回 `LEARNING_PATH_OUTSIDE_WHITELIST`）；项目级 `AGENTS.md`/`CLAUDE.md`/`GEMINI.md` 仅增量维护 `<!-- CC-AGENT-MANAGED:START --> ... <!-- CC-AGENT-MANAGED:END -->` 受控区块，100% 保留用户手写规范且不向第三方仓库散落未跟踪 `.agents/` 碎片。
4. **保持 `SR-11` WASM 体积红线**：将 `ErrorCode` 派生 `Serialize`/`Deserialize` 优化为 `#[inline(never)]` 紧凑表驱动实现（保留 `#[ts(export, rename_all = "SCREAMING_SNAKE_CASE")]` 零漂移），为整个 `M7` 预留充裕 gzip 空间（`< 409,600 B`）。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

> 本切片为 `Headless-Foundation` 纯后端/协议/引擎底座切片，不在生产界面新增任何 UI 组件（0% DOM 增量）；以下记录其向前端暴露的协议态与结构化错误语义，具体双端七态视觉呈现于 `S-39` 交付。

| 状态 | 触发条件 | 协议 / 引擎契约表现 | 精确结构化文案 / 字段 | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 宿主机尚无记忆条目或未采集物料 | `list_learning_items()` 返回空集，`assemble_turn1_memory_preamble()` 返回 `preamble_text: ""` | 无用户态干扰 | 日常交互自动无感采集 |
| **2. `Loading`** | 首轮会话启动装配记忆 Preamble | 内存/本地 SQLite WAL `< 5 ms` 同步装配 | 不适用（无前端加载态） | 直接随首轮系统提示下发 |
| **3. `Ready`** | 存在已生效核心/域触发记忆 | `Turn1MemoryBundleDto` 精确汇报 `4/5/5` 槽位与字符计数 | `[PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]` | 会话结算按归因更新贝叶斯效用 |
| **4. `Optimistic / Streaming`** | 交互事件触发无感采集 | 后台单写 Actor 异步落盘，发射 `DomainEvent::LearningEpisodeCaptured` | 零阻塞主交互流 | 待 `S-39` 批洗炼消费 |
| **5. `Offline-Queued`** | 离线客户端下发 `UpsertLearningItem` / `RollbackLearningRevision` | 走标准 `ClientCommandEnvelope` UUIDv7 幂等落盘 | 遵循既有 `S-05` 离线信箱机制 | 宿主机上线后有序重放 |
| **6. `Error-Recoverable`** | 白名单落盘命中非法 slug / `..` / 软链逃逸 | 返回 `AppError(ErrorCode::LearningPathOutsideWhitelist)` | `目标路径越出受控学习目录白名单，已安全拦截写入` + `[查看允许路径]` | 修正 slug 后重试 |
| **7. `Guarded / Disabled`** | 命中低信息确认短句（`好`/`继续`/`1`）或重复语义条目 | 噪声直接跳过不落库；相似度 `>= 0.52` 自动转为 `Merge` 修订 | 零碎片、零重复告警 | 保持记忆库高信噪比 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

本切片为 `Headless-Foundation`，新增 `0` 个 UI 控件；底层 `ClientCommand` 契约均 100% 端到端闭环至 `SqliteHostStore` 与 `cc-engine::memory_kernel`：

| 命令 / 入口 | 所属层 | 前置校验 | 触发的 `HostStore` / `memory_kernel` 行为 | 原子持久化与事件 | 失败回滚语义 |
|---|---|---|---|---|---|
| `ClientCommand::UpsertLearningItem` | `cc-protocol` → `cc-engine` → `cc-db` | `SecretRedactor` + 斜杠中和 + slug `[a-z0-9-]+` | 相似度 `>= 0.52` 自动 `Merge`，否则 `Create`/`Revise`；达到 `>= 2` 独立项目自动 `Promote` 至 `Global` | 单事务写 `learning_items` + `learning_revisions` + `DomainEvent::LearningItemUpserted`；全局项同步 `~/.agents/{rules,skills}` | 白名单越界直接拒绝并返回 `LEARNING_PATH_OUTSIDE_WHITELIST`，数据库零污染 |
| `ClientCommand::RollbackLearningRevision` | `cc-protocol` → `cc-engine` → `cc-db` | 校验目标 `revision_no` 属于 `item_id` | 恢复 `target_revision` 内容并追加一条 `LearningRevisionOp::Rollback` 版本节点 | 单事务更新 `learning_items` + `learning_revisions` + `DomainEvent::LearningRevisionRolledBack` | 修订号不存在返回结构化 `AppError` |
| `ClientCommand::DeleteLearningItem` | `cc-protocol` → `cc-engine` → `cc-db` | 校验 `item_id` 存在 | 归档/删除条目并清理对应受控白名单文件（校验白名单内路径） | 单事务删除并追加 `DomainEvent::LearningItemDeleted` | 失败保持原状态不变 |
| `ClientCommand::SyncGlobalMemoryBundle` | `cc-protocol` → `cc-engine` → `cc-db` | 仅接受 `scope == Global` 条目，全量再过 `SecretRedactor` + 斜杠中和 | 多宿主机间经客户端 E2EE 通道按 `(slug, updated_at_ms)` 幂等合并全球记忆 | 落库并刷新 `~/.agents/{rules,skills}` 白名单 | 任一非法条目整体事务回滚 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异
- 本切片为 `Headless-Foundation`，桌面与 iOS PWA UI 零改动（0% DOM 增量）；`cc-client-wasm` 体积经 `ErrorCode` 紧凑 serde 优化后双端共享零漂移 `ts-rs` 契约，且 `cc-relay` 保持 0 明文零改动。

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与平滑表现 |
|---|---|
| 双端并发编辑或回滚同一 `learning_item` | 经 `SqliteHostStore` 单写 Actor + `cmd_dedup_log` UUIDv7 幂等串行落盘，每次变更均递增 `current_revision` 并追加 `learning_revisions`，永不静默丢版本 |
| 同一任务高频连发 `Steer` / `Rollback` 与 Turn-1 启动交错 | 采集仅异步追加 `learning_episodes`，不阻塞流式事件泵；Turn-1 Preamble 只读取已提交 `learning_items` 快照，绝不与在途洗炼锁死 |
| 已有 v2.0 `host.db` 升级打开 | `run_host_migration` 幂等执行 `CREATE TABLE IF NOT EXISTS` 与 `pragma_table_info` 检查补齐 `tasks.system_hidden INTEGER NOT NULL DEFAULT 0`，保持 `SUPPORTED_USER_VERSION == 2` 零破坏升级 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出至 `apps/client/src/bridge/generated/`）**：
  - `ErrorCode` 改为 `#[ts(export, rename_all = "SCREAMING_SNAKE_CASE")]` + `#[inline(never)]` 手写 `Serialize`/`Deserialize`，新增 `LearningPathOutsideWhitelist`；
  - 新增枚举：`LearningScope`、`LearningCategory`、`LearningMountTier`、`LearningEpisodeSignal`、`LearningEpisodeStatus`、`LearningRevisionOp`、`ProactiveGuardrailTrigger`；
  - 新增 DTO：`LearningItemDto`、`LearningEpisodeDto`、`LearningRevisionDto`、`SessionLearningAttributionDto`、`HarnessRoutingPriorDto`、`SelfEvolutionConfigDto`、`Turn1MemoryBundleDto`；
  - 新增 `ClientCommand`：`UpsertLearningItem`、`RollbackLearningRevision`、`DeleteLearningItem`、`SyncGlobalMemoryBundle`；
  - 新增 `DomainEvent`：`LearningEpisodeCaptured`、`LearningItemUpserted`、`LearningRevisionRolledBack`、`LearningItemDeleted`。
- **新增 SQLite 表（`crates/cc-db/migrations/0001_host_init.sql`，严格零 `event_log` 同步 FTS 触发器）**：
  - `learning_items`、`learning_episodes`、`learning_revisions`、`session_learning_attributions`、`harness_routing_priors`、`self_evolution_config`，以及 `tasks.system_hidden INTEGER NOT NULL DEFAULT 0`（普通 `list_tasks` 固定过滤 `system_hidden = 0`）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `LEARNING_PATH_OUTSIDE_WHITELIST` | 全局记忆写入越出 `~/.agents/{rules,skills}`、slug 含非法字符或命中父目录软链逃逸 | `目标路径越出受控学习目录白名单，已安全拦截写入` | `[查看允许路径]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` Tier-1）

### 6.1 确定性验证场景（Rust 垂直 TDD）
- [x] 脱敏与斜杠中和：动态构造敏感串经 `ingest_learning_episode` 100% 脱敏；`/handoff`、`/learn`、`/goal` 中和为 `／handoff`，同时 `https://example.com/a/b` 与 `/Users/dev/project/src/main.rs` 100% 原样保留；低信息短句（`好`/`继续`/`1`）跳过不落库。
- [x] 语义合并、跨项目晋升与 RSI 回滚：同分类文本相似度 `>= 0.52` 自动 `Merge`；`>= 2` 独立项目验证自动剥离项目路径 `Promote` 至 `Global`；`RollbackLearningRevision` 精确还原旧内容并追加 `Rollback` 版本；贝叶斯效用 `U_i = (P_i + 3)/(P_i + N_i + 5)` 低效用自动降级。
- [x] Turn-1 `14` 槽（`4/5/5`）与 `<= 3,200` 字符硬预算 + `domain_triggered` 按 glob 匹配 + 4 类触发器分级边界提示（`<= 5` 行，普通改动返回 `None`）。
- [x] 白名单防逃逸：合法 slug 正确写入 `~/.agents/rules/<slug>.md` 与 `~/.agents/skills/<slug>/SKILL.md`；`../evil`、绝对路径、符号链接逃逸 100% 返回 `LEARNING_PATH_OUTSIDE_WHITELIST`；项目 `AGENTS.md` 仅更新受控锚点区块且 100% 保留手写正文，不在无关第三方仓散落 `.agents/`。
- [x] 既有 `host.db` 零破坏升级与 `tasks.system_hidden = 1` 在用户 `list_tasks` 中不可见。

### 6.2 自动化验收命令与断言
- [x] `cargo clippy --workspace --all-targets -- -D warnings`（0 警告）
- [x] `cargo test -p cc-protocol -p cc-db -p cc-engine -p cc-client-core -p cc-desktop -- --test-threads=2`（Tier-1 定向套件 100% 通过）
- [x] `npm --prefix apps/client run build:wasm`（`WASM_GZIP_BYTES=288,912 < 409,600`，`SR-11` 留足 `120.7 KiB` 余量）
- [x] `node apps/client/scripts/check-ui-standards.mjs` + `npm --prefix apps/client run typecheck` + `cc-client-wasm` 单测
- [x] `ZERO_BANNED_CRATES_PASS` + `ZERO_SECRET_PREFIX_PASS`

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`842cb8b`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round 4，`0` 缺陷，[S-38 Spec Reviewer R4](conversation://227eaee1-118b-45d0-95e6-19c44397692c)）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round 4，`0` 阻塞违规，[S-38 Standards Reviewer R4](conversation://eea89f90-f799-4f69-9f7f-51a8e3da89e5)）
- **视觉截图抽检结论（4 象限）**：`N/A（Headless-Foundation 纯底座切片，UI 显露于 S-39）`
