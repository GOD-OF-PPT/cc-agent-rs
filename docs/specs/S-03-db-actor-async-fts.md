# 微切片规格卡：`S-03 · cc-db 单写 Actor、v2.0 全量 Schema 与异步 FTS5 索引器`

- **切片编号**：`S-03`
- **覆盖主流场景（`UC`）**：`UC-01`, `UC-16`（及全部 34 切片底层持久化真源，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-07`（100% 本地 SQLite WAL，严禁引入外部数据库进程；严禁在 `event_log` 主表挂载同步 `AFTER INSERT` FTS5 触发器）
- **切片类型（`Q5` 门禁）**：`Headless-Foundation`（双轴 `/review` 全绿可连贯推进至相邻 UI 签收节点）
- **所属里程碑**：`M0`
- **前置依赖切片**：`S-02`
- **状态**：`Grilled & Approved（v1.0）`
- **预计代码增量**：`~780 LoC` Rust（`crates/cc-db/`）+ `0001_init.sql`（Host SSoT & Desktop Client Replica）
- **涉及包与目录**：`crates/cc-db/src/`、`crates/cc-db/migrations/0001_host_init.sql`、`crates/cc-db/migrations/0001_client_replica_init.sql`
- **本切片新增显露的 UI 控件（100% 闭环）**：无新增生产界面控件（纯宿主机 SSoT 与桌面多主机副本存储底座）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：全部业务视图、配对界面（`S-04`）与 `Cmd+K` 面板（`S-31`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **一次到位建全 `v2.0` 宿主机 SSoT 表结构**：落盘完整 `0001_host_init.sql`（含 `host_meta`、`authorized_clients`、`host_settings`、`team_templates`、`projects`、`tasks`、`sessions`、`approvals`、`turn_checkpoints`、`task_assets`、`diff_comments`、`quota_snapshots`、`cron_jobs`、`cmd_dedup_log`、`event_log`、`fts_index_state`、`events_fts`），彻底消除后续 `M1`–`M5` 频繁改库返工。
2. **单写线程 Actor 零锁竞争与严格单调幂等**：所有写操作经有界通道汇入唯一 `DbWriterActor` 微批提交（`WAL` + `synchronous=NORMAL` + `busy_timeout=5000`），在同一 SQLite 事务内完成 `cmd_dedup_log` UUIDv7 幂等校验、状态变更与 `event_log` 单调递增 `event_seq` 分配（`SQLITE_BUSY == 0`），严禁物理删除 `event_log`（守卫 `FD-4`）。
3. **后台异步 FTS5 `trigram` 与桌面多主机副本**：独立 `FtsIndexerWorker` 依据 `fts_index_state(last_indexed_seq)` 水位线批量追平 `events_fts`（10 万条检索 `< 10 ms`，`< 3` 字符自动降级最近 `5,000` 条受控 `LIKE`）；同步交付桌面端 `SqliteClientReplicaStore`（全表 `(host_id, entity_id)` 复合主键 + `sync_cursors`），支持 `replay_since` 与 `fetch_events_before` 双向游标分页。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

本切片为 `Headless-Foundation` 纯存储层，以下为 `HostStore` / `ClientReplicaStore` 向上层引擎与 `DesktopCore` 暴露的确定性状态契约：

| 状态 | 触发条件 | 精确底层表现 | 精确错误码 / 契约 | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 首次打开 `~/.cc-agent-rs/host.db` 或 `client-replica.db` | 自动执行幂等迁移并初始化 `fts_index_state(last_indexed_seq = 0)` | 无错，返回空集合 | 正常写入 |
| **2. `Loading`** | 后台 `FtsIndexerWorker` 尚在追平大批量导入事件 | 主写入链路与任务读取 `< 1 ms` 零阻塞；搜索标注 `fts_lag_count` | — | 追平 `last_indexed_seq == last_event_seq` |
| **3. `Ready`** | 并发读连接池 + 单写 Actor 稳态运行 | 写入 `P99 < 1 ms`，10 万条 `trigram` 检索 `P95 < 10 ms` | — | — |
| **4. `Optimistic / Streaming`** | 10 路并发流高频追加 `MessageDelta` / `ToolCallOutputDelta` | Bounded Channel 微批合入单事务，零 `SQLITE_BUSY` | — | 自动刷盘并通知订阅者 |
| **5. `Offline-Queued`** | 重连批量回放离线信箱指令 | 相同 `client_cmd_id` 命中 `cmd_dedup_log` 返回 `CommitOutcome::Duplicate { result_seq }` | 幂等零重复副作用 | — |
| **6. `Error-Recoverable`** | 磁盘满、文件权限拒绝或只读文件系统 | 映射为结构化 `AppError`（`DB_WRITE_FAILED` / `DB_CORRUPTED`） | 人话摘要 + 数据目录路径提示 | 清理空间或修复权限后重启恢复 |
| **7. `Guarded / Disabled`** | 违反外键、唯一约束（如重复 `repo_path`）或 `main_dir` 互斥 | 事务原子回滚，返回精确领域 `DbError` | `PROJECT_PATH_ALREADY_EXISTS` / `WORKSPACE_MAIN_DIR_BUSY` | 引导用户选择现有项目或切 Worktree |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

不适用前端 UI 控件（`Headless-Foundation`）；以下登记 `HostStore` 与 `ClientReplicaStore` 窄接缝（Seam）公开契约：

| 公开方法（Seam Interface） | 所属 Trait | 前置校验 | 原子行为语义 | 性能门禁（`SR-04`） | 失败回滚策略 |
|---|---|---|---|---|---|
| `commit_idempotent(cmd_id, pubkey, mutation)` | `HostStore` | `cmd_id` 为合法 UUIDv7 | 单事务查 `cmd_dedup_log` → 变更业务表 → 追加 `event_log` 分配单调 `event_seq` | 微批 `P99 < 1 ms`，`SQLITE_BUSY == 0` | 事务完整 `ROLLBACK`，不留下半截状态 |
| `replay_since(since_seq, limit)` | `HostStore` | `limit <= 2000` | 按 `event_seq > since_seq ORDER BY event_seq ASC` 返回增量信封 | `< 5 ms` / 1,000 条 | — |
| `fetch_events_before(task_id, before_seq, limit)` | `HostStore` & `ClientReplicaStore` | `limit <= 200` | 按 `task_id` 与 `event_seq < before_seq ORDER BY event_seq DESC` 支撑 `FD-1` 向上懒加载 | `< 2 ms` | — |
| `search_events(query, task_id, limit)` | `HostStore` & `ClientReplicaStore` | 去除首尾空白 | `chars().count() >= 3` 走 `events_fts` `trigram`；`< 3` 字符降级最近 `5,000` 条 `LIKE` | 10 万条 `P95 < 10 ms` | 非法 FTS 符号自动转义为字面量引号查询，绝不报 SQL 语法错 |
| `apply_replica_batch(host_id, events)` | `ClientReplicaStore` | 按 `(host_id, event_seq)` 单调递增 | 原子更新多主机投影表与 `sync_cursors(host_id, last_event_seq)` | 切换视图查询 `< 2 ms` | 事务回滚保留旧游标，下次重连继续追平 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 宿主机 SSoT vs 桌面多主机副本差异

| 维度 | `SqliteHostStore`（`~/.cc-agent-rs/host.db`） | `SqliteClientReplicaStore`（`~/.cc-agent-rs/client-replica.db`） |
|---|---|---|
| **主键设计** | 单宿主机自然主键（`task_id`, `event_seq`） | 全表复合主键 `(host_id, entity_id)` / `(host_id, event_seq)` 防多机碰撞 |
| **写入口** | 唯一 `DbWriterActor`（处理 `ClientCommand` 与 `Harness` 事件） | 唯一 `ReplicaWriterActor`（仅消费来自各 `Host` 的只读同步投影帧） |
| **全文索引** | 异步 `FtsIndexerWorker` → `events_fts` | 异步 `ReplicaFtsIndexerWorker` → `replica_events_fts` |

### 4.2 并发与故障竞态规则

| 竞态场景 | 系统裁决与确定性表现 |
|---|---|
| 10 个并发客户端同时提交含相同 `client_cmd_id` 的重传写指令 | 单写 Actor 串行过 `cmd_dedup_log`，仅第 1 次执行状态变更并分配 `event_seq`，其余 9 次零副作用返回同一 `result_seq` |
| 突发 `20,000` 条事件写入期间用户触发 `search_events` | 主写入与 `FtsIndexerWorker` 完全解耦，写链路保持 `< 1 ms` 不抖动；检索立即可查已建索引部分无锁阻塞 |
| 进程崩溃重启时 `fts_index_state.last_indexed_seq < MAX(event_seq)` | 启动后 `FtsIndexerWorker` 自动从水位线增量追平至最新 `event_seq`，零索引丢失 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **SQLite 迁移脚本**：
  - `crates/cc-db/migrations/0001_host_init.sql`：100% 落地 [docs/roadmap-rs.md](../roadmap-rs.md) `v2.0` §2.2 全部 17 张表/虚拟表（含 `host_settings`、`team_templates`、`turn_checkpoints`、`task_assets`、`diff_comments`、`tasks.{last_turn_seq, session_trust_rules_json, muted_until_ms, archived_at_ms}`、`approvals.hibernated`），**严禁创建任何同步 `AFTER INSERT` FTS5 触发器**。
  - `crates/cc-db/migrations/0001_client_replica_init.sql`：落地 `(host_id, entity_id)` 多主机投影副本表、`sync_cursors` 与异步 `replica_events_fts`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `DB_WRITE_FAILED` | 本地 SQLite 磁盘满或 IO 错误 | `本地数据库写入失败，请检查磁盘剩余空间` | `[重试操作]` |
| `DB_MIGRATION_FAILED` | 本地库版本高于当前二进制支持范围 | `本地数据库版本较新，请升级 cc-daemon / 客户端` | `[查看升级指引]` |
| `PROJECT_PATH_ALREADY_EXISTS` | 重复注册同一规范化 `repo_path` | `该 Git 仓库已在当前宿主机注册` | `[跳转至已有项目]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性集成测试集（全部穿透 `HostStore` / `ClientReplicaStore` 公开 Seam）
- [x] `test-03-idempotent-concurrency`：8 个并发 Tokio Task 疯狂写入 `5,000` 条事件 + 重复 `client_cmd_id` 压测，断言 `SQLITE_BUSY == 0`、事件序号严格连续 `1..=N`、重复指令仅生效 1 次；
- [x] `test-03-async-fts5-and-short-query`：灌入 `100,000` 条中英代码混合事件，验证 `FtsIndexerWorker` 异步追平后中文/英文/标识符 `>= 3` 字符检索 `P95 < 10 ms`，`< 3` 字符（如 `"rs"`、`"缓存"`）平滑降级 `LIKE` 命中且特殊符号（`"foo:bar*"`）不报错；
- [x] `test-03-before-seq-pagination`：验证 `fetch_events_before(task_id, before_seq, 100)` 严密倒序分页无漏无重；
- [x] `test-03-multi-host-replica-isolation`：向 `SqliteClientReplicaStore` 同时灌入 `host-mac` 与 `host-win11` 含相同 `task_id` / `event_seq` 的数据，断言零主键冲突、独立游标追平且全局检索同时命中两台主机。

### 6.2 自动化验收命令与断言
- [x] `cargo test -p cc-db`（debug `6/6`）与 `cargo test -p cc-db --release`（release `6/6`，`1.78s`，100k FTS5 `P95 < 10 ms`）100% 通过
- [x] 静态检查 `migrations/*.sql` 确认 **0 个 `CREATE TRIGGER`** 挂载于 `event_log` / `replica_events`
- [x] `cargo clippy --workspace --all-targets -- -D warnings` 零警告

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`181ef85837cbcc2f9d5382be34cd70e0905a1d76`（`181ef85`）
- **Spec Reviewer（对照本规格卡）**：`PASS (0 Missing/Stubbed, 0 Scope Creep, 0 Incorrect)` — 独立子 Agent `d2563fcb-51b8-46b3-a9f7-0a4ff1fc2340`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/roadmap-rs.md` v2.0）**：`PASS (0 Hard Violations, 0 Judgement Calls)` — 独立子 Agent `8edd4198-7ae4-4fd5-b751-12daef3259af`
- **视觉截图抽检结论**：`N/A（Headless-Foundation，与 S-04 联合呈交 Q5 签收）`
