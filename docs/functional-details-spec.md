# CC-AGENT-RS 深层功能细则、物理边界与异常判据手册（`FD-1` ~ `FD-7` · v1.0）

- **文档版本**：v1.0（`/grill-me` `FD-1`–`FD-7` 全部锁版终审稿）
- **定位**：消除从“目录清单”到“代码实现”之间的全部模糊猜测区，为 [docs/roadmap-rs.md](roadmap-rs.md)（`v2.0` 冻结契约）与 [docs/specs/INDEX.md](specs/INDEX.md)（34 张场景驱动微切片 `S-01`–`S-34`）提供唯一精确的行为阈值、状态转移、安全边界与错误码判据。
- **上游基线**：[CONTEXT.md](../CONTEXT.md) ｜ [CODING_STANDARDS.md](../CODING_STANDARDS.md) ｜ [docs/scenarios-and-boundaries.md](scenarios-and-boundaries.md)（`UC-01`–`UC-16`, `B-01`–`B-07`）｜ [docs/domain-spec.md](domain-spec.md)（`v2.0`）

---

## `FD-1` · 双端本地存储、iOS PWA 容量配额淘汰与跨端检索契约

### 1.1 桌面原生端（Tauri v2 · `cc-client-core`）
- **存储介质**：本地原生 SQLite WAL 副本 `~/.cc-agent-rs/client-replica.db`（所有实体表采用 `(host_id, entity_id)` 复合主键，同步游标表 `sync_cursors(host_id, last_event_seq)`）。
- **数据边界**：全量镜像已配对 `Host` 的结构化项目、任务、审批、额度与历史事件；已缓存视图切换 `< 2 ms`；本地异步 `replica_events_fts USING fts5(..., tokenize='trigram')` 支撑离线/在线 `< 10 ms` `Cmd+K` 全量检索。

### 1.2 移动端主屏幕 PWA（iOS Safari Standalone · `cc-client-wasm` + IndexedDB）
受 Safari WebKit 存储配额与 `< 400 KiB gzip` WASM 体积红线约束，iOS PWA **不引入 `sqlite-wasm`**，强制实施 **三表隔离 + `48 MiB` 硬水位 LRU**：

| IndexedDB 对象仓库 | 容积上限 | 淘汰策略 | 存储内容与生命周期不变量 |
|---|---|---|---|
| **`pinned_vault`** | `< 1 MiB` | **永不淘汰** | 设备 `Ed25519`/`X25519` 密钥对、已配对 `Host` 清单、按 `hostId + taskId` 隔离的**未提交 Composer 草稿 / 附件引用 / 未提交行内 Diff 评论 / 会话滚动偏移**、以及已入队待撤回的离线信箱指令；应用启动即调用 `navigator.storage.persist()` 请求持久配额。 |
| **`hot_projection`** | `<= 16 MiB` 或 `<= 15,000` 条事件 | **任务级 LRU**（绝不裁剪当前打开的 `taskId`） | 全部 `Project`/`Task` 元数据摘要、100% 未决 `Approval`/`Plan`、`QuotaSnapshot`，以及活跃与最近访问任务的事件窗口。 |
| **`asset_blobs`** | `<= 32 MiB` | **访问时间 LRU** | 按 `blake3_hex` 键控的已解密设计稿与粘贴截图 Blob（含 `last_accessed_ms`）。 |

- **冷启动与重连同步窗口（`SyncBootstrapSnapshot`）**：
  - 新配对手机或切后台唤醒时，**严禁全量拉取 10 万条历史**；仅同步全量 `Project`/`Task` 摘要 + 100% 待办 `Approval`/`Plan` + **当前活跃及最近更新 Top-`20` 任务各自最新的 `200` 条事件**（保证 5G 弱网下 `< 300 ms` 完成追平）。
  - 用户向上滚动历史触顶时，经 `ClientBridge::fetchEventsBefore(hostId, taskId, beforeSeq, 100)` 每次向前懒加载 `100` 条事件并合入 `hot_projection`。
- **总水位自动修剪**：当 `hot_projection + asset_blobs > 48 MiB`（或事件条数 `> 15,000`）时，在 `cc-client-wasm` Web Worker 后台按任务 `last_accessed_ms` 由旧到新淘汰冷图片 Blob 与冷任务历史事件（被裁剪的历史在宿主机在线时向上翻页仍可无缝重新拉取）。

### 1.3 双端全局检索边界（`ClientBridge::searchGlobal`）
- **桌面端**：100% 检索本地 `client-replica.db` 异步 FTS5 `trigram`（`< 3` 字符自动降级最近 `5,000` 条受控 `LIKE`）。
- **iOS PWA**：
  - 目标 `Host` 在线时：并发执行「本地 `hot_projection` 瞬时匹配 + 委托在线 `Host` `search_events` FTS5 全量检索」，按 `(host_id, event_seq)` 合并去重呈现；
  - 目标 `Host` 离线时：检索本机缓存的全部任务标题与 `hot_projection` 内 `15,000` 条热事件，并在搜索栏顶部淡色提示 `宿主机离线 · 当前展示本机已缓存结果`。

---

## `FD-2` · Composer `Steer`、`@文件/@目录`、`/` 斜杠菜单与图片附件跨 CLI 物理边界

### 2.1 `Steer（运行中插入引导）` 双模自适应状态机
当任务处于 `Running` 态时，Composer 主按钮显式切为「插入引导」，旁侧保留独立红色「中断」按钮。宿主机按当前 `Harness` 的真实协议能力执行两种确定性路径：

| 协议能力分级 | 适用 Harness | 精确执行语义与时间线反馈 |
|---|---|---|
| **`NativeMidTurnSteer`** | `codex`（`app-server` 活跃 Turn 追加输入）、`claude`（`stream-json` stdin 追加用户帧） | 原位注入当前活跃会话流，立即发射 `TurnSteered { mode: "native_live", text }`，时间线插入轻量锚点 `⚡ 已实时注入引导`。 |
| **`SoftPreemptResume`** | `agy`、`droid`（ACP `session/prompt` 单飞阻塞 RPC） | ① 若当前处于 `Thinking` 或纯文本 `MessageDelta`（无在途变更工具）：立即发送 `session/cancel` 软停止半截输出，并在同一 `external_thread_id` 自动紧接发起携带引导语的新 Turn（`TurnSteered { mode: "soft_preempt", text }`）；② 若当前正有变更型工具（`file_edit` / `shell_exec`）执行中：等待该单个原子工具落定（上限 **`10 s`**），期间流内展示 `⏳ 等待当前工具落定后注入引导` 并提供行内 **`[立即强断并改向]`** 按钮（点击则经 `ProcessTreeGuard` 强杀当前工具并立即续跑）。 |

### 2.2 `@文件` 与 `@目录` 引用预算护栏（防上下文爆仓）
- **检索性能**：`ClientBridge::searchWorkspaceFiles(hostId, taskId, query, limit = 30)` 复用 `WorkspaceInspector` 的 `.gitignore`-感知内存索引，`< 20 ms` 返回模糊匹配结果（按路径深度与最近修改加权排序）。
- **`@文件`（支持可选 `:Lstart-Lend` 行段）**：单条消息最多挂载 **`10` 个 `@` 芯片**；单文件内联注入硬上限 **`128 KiB`**（按 UTF-8 字符边界安全截断）。若文件 `> 128 KiB`，宿主机自动仅注入前 `64` 行 + 结构概要 + 总行数，并提示 Agent 按需调用 `Read` 工具分段读取。
- **`@目录`**：**严禁递归塞入目录下全部文件源码**；宿主机固定展开为受 `.gitignore` 过滤的 **最多 `2` 层深、上限 `200` 项** 的精简目录树文本清单。

### 2.3 图片/截图附件体积上限与双轨投递契约
- **前端与传输上限**：单条消息最多 **`4` 张图片**（仅允许 `image/png`、`image/jpeg`、`image/webp`），单张上限 **`10 MiB`**；经独立通道 `stream_kind = 4 (AssetChunk)` 按 **`256 KiB`** 分片加密上传（不阻塞 `stream_kind = 1` RPC 帧），前端呈现分片上传进度并支持未发前移除芯片。
- **宿主机双轨落盘与投递**：宿主机校验 `BLAKE3` 后写入 `.agents/task/assets/input-<blake3>.<ext>` 并登记至 `task_assets` 表；调用 `HarnessAdapter::run_turn` 时，**同时**投递原生协议多模态图片块（如 ACP `ContentBlock::Image`）与工作区相对路径 `.agents/task/assets/input-<blake3>.<ext>`，保证跨 `Harness` `/handoff` 后下游工具依然 100% 可读。

### 2.4 `/` 斜杠菜单两级作用域过滤
- **分组 1 · 平台通用内置指令（4 大 Harness 100% 一致）**：`/handoff`（手动发起热切）、`/undo`（回滚最近一轮文件改动）、`/goal`（开启/编辑 Goal 2.0 契约）、`/doctor`（打开宿主机环境体检）、`/new`（在同一 Worktree 开启干净新会话）。
- **分组 2 · 仓库与当前 Harness 技能**：宿主机扫描 `.agents/skills/*/SKILL.md`（通用）与当前活跃 `Harness` 专属目录（如 `.claude/commands/*.md` 仅在 `claude` 激活时返回）；**不属于当前选中 `Harness` 的专属命令严禁渲染在菜单中**（严格遵守 `CS-02`）。

---

## `FD-3` · `safe_commands` 原子子命令校验、`⌥↵ 本会话信任` 粒度与 `30 分钟` 温休眠契约

### 3.1 命令执行双层安检管道
1. **第 0 层：`CommandSafetyGuard`（宪法级不可绕过，凌驾 `full_auto`）**：递归剥离 `sh -c` / `bash -lc` / `zsh -c` / `cmd /c` / `pwsh -c` 及 PowerShell `-EncodedCommand`（`-enc` / `-ec`）UTF-16LE Base64 混淆包装，硬性拦截 30+ 关机、重启、休眠、注销与系统盘毁坏变体（返回 `COMMAND_BLOCKED_BY_HOST_GUARD`）。
2. **第 1 层：`SafeCommandAstEvaluator`（`supervised` 档位白名单自动放行校验）**：
   - **强制升级人工审批的危险语法特征**：凡命令包含命令替换（`$(...)`、反引号）、进程替换（`<(...)` / `>(...)`）、`eval` / `exec` 动态求值包装、或指向 Task Worktree 外部 / `.env*` / `.git/**` / `.github/workflows/**` / `~/.ssh/` / `~/.cc-agent-rs/` 的写重定向（`>`、`>>`、`&>`、`tee`），**一律禁止自动放行**，必须弹出审批卡；
   - **复合命令全原子命中**：按 `&&`、`||`、`;`、`|`、换行拆解出全部原子子命令，**必须 100% 的原子子命令** 的 `(program, first_subcommand)` 均命中有效白名单或会话信任规则，且 `cwd` 锁定在当前 Task Worktree 内，方可自动放行。

### 3.2 `⌥↵ 本会话信任（Session Trust）` 精确粒度、高危禁信表与一键撤销
- **Shell 工具粒度**：锁定为规范化 **`program + first_subcommand`**（审批按钮文案明确回显，例如 `⌥↵ 本会话信任 "cargo nextest"`）。命中以下高敏感命令族时，**前端隐藏「本会话信任」按钮**，仅允许 `⌘↵ 允许本次`：
  `rm`、`rmdir`、`mv`、`dd`、`chmod`、`chown`、`sudo`、`su`、`git push`、`git reset`、`git clean`、`git checkout --`、`git branch -D`、`curl`、`wget`、`ssh`、`scp`、`rsync`、`nc`、`docker`、`kubectl`、`kill`、`pkill`、`launchctl`、`sc.exe`、`reg.exe`。
- **文件修改工具粒度（`Edit` / `Write`）**：仅覆盖当前 Task Worktree 内常规源码文件；修改 `.env*`、`.git/**`、`.github/workflows/**` 或工作区外绝对路径**永不继承会话信任**，每次必审。
- **可见可撤销**：临时信任规则存于 `tasks.session_trust_rules_json`；当条数 `>= 1` 时，会话顶栏权限胶囊旁实时显露 `已临时信任 N 项 ▾`，点开 Popover / Bottom Sheet 可逐条点击 `×` 立即撤销或「全部撤销」。

### 3.3 长挂起审批的 `30 分钟` 热转温休眠机制
- **`0 ~ 30 分钟`（热等待期）**：CLI 子进程保持热态挂起等待，`approvals.hibernated = 0`，用户批准后 `< 50 ms` 瞬时续跑。
- **`> 30 分钟` 无人响应（温休眠释放期）**：宿主机持久化待批审批快照与 `sessions.external_thread_id`，通过 `ProcessTreeGuard` 干净回收空闲 CLI 子进程并释放并发槽，置 `approvals.hibernated = 1`（审批卡保持 `pending` 可点击状态）；待用户数小时后在手机或离线信箱完成裁决时，宿主机自动以 `--resume` / `session/load` 唤醒会话继续执行，0 僵尸进程残留。

---

## `FD-4` · Turn 单轮文件快照回滚、外部手改漂移守卫与只追加事件契约

### 4.1 零历史污染的私有 Git Tree 快照
- **实现机制**：严禁在用户工作分支制造临时 commit 或触碰 `git stash`。每轮 Turn 开始前与落定后，宿主机以临时索引文件 `GIT_INDEX_FILE=.git/cc-agent-ckpt-<task_id>.idx` 执行 `git write-tree`，写入私有命名空间 `refs/cc-agent/checkpoints/<task_id>/turn-<seq>-pre` 与 `-post`，并记录于 `turn_checkpoints` 表。
- **滑动窗口与大文件护栏**：每个 `Task` 仅保留最近 **`10` 轮**检查点（更旧引用自动修剪，任务归档/Worktree 删除时清空整个 `<task_id>` 命名空间）；严格遵循 `.gitignore`，对未忽略且体积 **`> 10 MiB`** 的未跟踪大二进制文件跳过入树并记入 `oversized_untracked_json`（保证建快照耗时 `< 40 ms`）。

### 4.2 外部 IDE 手改漂移守卫（External Drift Guard）
- 用户点击回滚至第 `K` 轮前时，宿主机计算第 `K..N` 轮受影响文件当前磁盘 `BLAKE3`，并与最新 `post_files_blake3_json` 比对：
  - **无外部漂移**：经 `Arm-to-Confirm`（明示 `B-05` 仅还原 Worktree 文件、不回滚外部网络/DB/已推送远端副作用）后原子检出 `pre_tree_oid`、删除 `K..N` 轮新建的受控未跟踪小文件，并将第 `K` 轮原始 `user_prompt` 及附件芯片**100% 退回 Composer**。
  - **检测到 `M` 个文件曾被用户在外部 IDE 手改**：阻断盲目覆盖，明确列出冲突文件清单，提供两种显式策略：
    - `RollbackStrategy::KeepExternalEdits`（`[仅回滚其余文件（保留我的手改）]`）
    - `RollbackStrategy::ForceOverwriteAll`（`[强制全量回滚（放弃我的手改）]`）

### 4.3 单调事件流零删库铁律
- 回滚动作**严禁执行 `DELETE FROM event_log`**；宿主机在原子事务内追加标准事件 `DomainEvent::TurnRolledBack { target_turn_seq, strategy, restored_files, kept_external_files }`。所有客户端收到后将第 `K..N` 轮渲染为淡色折叠条 `已回滚的尝试（点击展开原记录）`，保证多端 `(host_id, event_seq)` 单调追平 0 脑裂。

---

## `FD-5` · 五角色 DAG 单 Worktree「`1` 写 `N` 读租约」与跨任务真并行契约

- **单一权威 Worktree 原则**：每个 `Task` 最多拥有 `1` 个隔离 Worktree，严禁在单 `Task` 内再派生嵌套孙级 Sub-Worktree 引发内部二次合并冲突。
- **`WorktreeAccessLease` 并发控制**：
  - **独占写租约（`ExclusiveWriter`，容量 = `1`）**：`Implementer` 或任意具备源码写权限的角色执行前必须获取该租约；若 `Orchestrator` 并发 `dispatch` 多个写步骤，后到者自动进入 `WaitingWriteLease` 队列串行接力（零 `.git/index.lock` / `Cargo.lock` 争抢与文件互踩）。
  - **共享读租约（`SharedReader`，容量 = `N`）**：`Reviewer`（`read_only` 仅写 `.agents/task/review.md`）、`Supervisor`（`read_only` 仅写 `.agents/task/supervisor.md`）与 `Designer`（`generate_image` 仅写 `.agents/task/assets/<blake3>.png`）可与写者或彼此真并行。
- **跨任务真并行写边界**：多路并行编码统一在 `Project` 下开启多个独立 `Task`（独立分支与 Worktree，受 `max_concurrent` 控制，共享 `.cargo/config.toml` `sccache` 缓存）。

---

## `FD-6` · 全网零信任配对寻址、离线信箱陈旧指令消解与版本偏斜契约

### 6.1 全网通吃的一次性配对载荷与 SAS 核验
- **二维码 URI 与短码**：`cc-daemon pair` 输出 `cc-agent://pair?v=2&...` 及 8 位 Crockford Base32 一次性短码，携带 `{ host_ed25519_pub, host_x25519_pub, iroh_node_id, lan_addrs[], relay_url, pairing_slot_id, one_time_token }`（**`5` 分钟 TTL、单次消费即焚、连续错误 `3` 次立即作废**）。
- **寻址与防劫持**：客户端按 `lan_addrs → iroh → Relay 受限配对槽` 建立临时 `X25519` ECDH 通道，双端独立派生 **6 位十进制 SAS 指纹** `BLAKE3("cc-sas-v2" || host_pub || client_pub || ecdh_shared)`；**仅当宿主机侧（终端或已授权桌面端）人工确认匹配后**才写入 `authorized_clients` 白名单。

### 6.2 离线信箱恢复的「陈旧指令因果前置校验（Stale Causality Guard）」
宿主机重连拉取 `Sealed Offline Mailbox` 密文包后，经验签与 `cmd_dedup_log` 幂等去重，执行状态前置校验：
- 审批/计划裁决类指令：若目标 `approval_id` / `plan_id` 已非 `pending` → 跳过；
- 会话续写/插话类指令：若目标 `task_id` 已处于 `Completed | Cancelled`，或客户端携带的 `expected_last_turn_seq < tasks.last_turn_seq`（离线期间另一端已推进了新轮次）→ 跳过；
- **统一善后动作**：宿主机正常向 `Relay` 回签 ACK 销毁该密文，并向 `event_log` 追加 `DomainEvent::OfflineCommandSkipped { client_cmd_id, reason, restored_draft }`；客户端收到后弹出温和可恢复提示并将 `restored_draft` 原样退回 Composer，零报错、零丢字、零幽灵乱跑。

### 6.3 三端版本偏斜与能力协商（Version Skew）
- 建连握手交换 `ProtocolVersion { major: 2, minor }` 与 `HostCapabilities` 位图：
  - **同 `major` 不同 `minor`**：依赖 named `rmp-serde` + `#[serde(default)]` 无缝互通；客户端根据 `HostCapabilities` 自动隐藏旧宿主机未实现的新入口（严守 `CS-02`），并在 `Host Doctor` 呈现温和升级提示；
  - **`major` 不匹配**：拒绝一切写操作，渲染结构化 `<ErrorBanner />` 明示双端版本与升级指令（`PROTOCOL_MAJOR_MISMATCH`）。

---

## `FD-7` · 配置归属隔离、三级继承矩阵与交付/GC 确定性判据

### 7.1 配置物理归属与 `Host → Project → Task` 继承表

| 配置项 | 物理存储归属 | 覆盖优先级 | 特殊不变量 |
|---|---|---|---|
| 暗/浅主题、三栏 `SplitPane` 宽度、字体连字、本机外跳 IDE、本机 Face ID 锁屏、本机静音 | **`Client-Local`**（本机 `localStorage` / `pinned_vault`） | 仅当前设备生效 | 换设备独立适配（Mac 用 Zed、Win11 用 VS Code、iPhone 无外跳 IDE）。 |
| `Relay URL`、`managed_clone_root`、`Equivalence Groups`、`Team Templates`、全局 VAPID 免打扰时段 | **`Host SSoT`**（`host.db` `host_settings` / `team_templates`） | 宿主机全局唯一 | 配对新手机或桌面端自动同步一致。 |
| 默认 `ExecutorTriple`、`Fallback Chain`、`DisposalPolicy` | **`Host SSoT`** | **`Task ?? Project ?? Host`** | 下级表单灰字标明继承来源（如 `继承自项目默认：create_pr`）。 |
| `PermissionLevel` | **`Host SSoT`** | `Task ?? Project ?? Host`（出厂默认 `supervised`） | 单任务切 `full_auto` **仅限当前 Task，绝不反向污染 Project 默认值**。 |
| `safe_commands` 白名单 | **`Host SSoT`** | `Host` 全局基础并集 + `Project` 增补/显式排除项 | 严格经 `FD-3` 原子子命令校验。 |
| 30+ 系统高危命令硬护栏 & 全链路敏感凭据脱敏 | **第 0 层宪法级** | **不可覆盖、无关闭开关** | 凌驾 `full_auto`，全仓硬编码强制生效。 |

### 7.2 交付收尾（`DisposalPolicy`）与 Worktree GC 确定性判据
- **`create_pr` 无 `gh` 确定性降级**：先检测 `gh auth status`；若通过则执行 `git push -u origin <branch>` + `gh pr create` 返回 `pr_url`；若未装或未登录 `gh`，自动执行 `git push -u origin <branch>` 并依据远端 `origin` URL 构造带预填 `title` / `body` 的 GitHub/GitLab Compare PR URL 返回 `compare_url`，客户端一键打开或复制（绝不报错卡死）。
- **本地 `merge` 冲突自救状态机**：合入 `base_branch` 遇合并冲突或目标主目录有未提交脏改动时，宿主机立即执行 `git merge --abort` 保持仓库干净，发射 `TaskDisposed { conflict_files, ... }`，客户端 `<ErrorBanner />` 提供双一键恢复动作：**`[一键派当前执行器 rebase 并自动解冲突跑测试]`** 与 **`[在外部 IDE 中打开处理]`**（遵守 `B-02`）。
- **Worktree 垃圾回收安全判据（`B-07`）**：`previewWorktreeGc` 逐一检查已归档/终态任务的 Worktree：`git status --porcelain` 非空或存在未推送提交的分支标记为 `dirty_protected = true` 并在批量清理中**默认取消勾选**，强制清理该项必须逐条经 `Arm-to-Confirm` 二次武装。

---

## 附录：核心结构化 `ErrorCode` 总表（`CS-09` 唯一真源）

| `ErrorCode` | 触发场景 | 前端人话摘要模板 | 默认一键恢复动作 |
|---|---|---|---|
| `PAIRING_TOKEN_EXPIRED` | 配对短码超 5 分钟或 3 次输错作废 | `配对码已失效，请在宿主机重新生成` | `[重新输入配对码]` |
| `PAIRING_SAS_MISMATCH` | 双端 6 位 SAS 核验被拒绝 | `安全指纹不匹配，已终止配对以防中间人拦截` | `[重新扫码配对]` |
| `DEVICE_REVOKED` | 本设备公钥已被宿主机吊销 | `此设备授权已被宿主机吊销，连接已断开` | `[重新配对宿主机]` |
| `PROTOCOL_MAJOR_MISMATCH` | `Client` 与 `Host` 主协议版本不兼容 | `客户端与宿主机主版本不兼容，请先升级两端` | `[查看升级指引]` |
| `MAILBOX_QUOTA_EXCEEDED` | 单宿主机离线密文信箱超 `8 MiB` 上限 | `离线密文信箱已满（8 MiB），请清理待发队列或等待宿主机上线` | `[管理离线队列]` |
| `COMMAND_BLOCKED_BY_HOST_GUARD` | 命中第 0 层 30+ 关机/毁盘/混淆命令红线 | `系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）` | `[查看拦截详情]` |
| `WORKSPACE_MAIN_DIR_BUSY` | 同仓库 `main_dir` 已有活跃写任务 | `当前主目录已有活跃写任务，为防文件踩踏已阻断启动` | `[改为隔离 Worktree 启动]` |
| `GIT_AUTH_FAILED` | 远程 Clone 或 Push 鉴权失败 | `宿主机 Git / gh 凭据鉴权失败，请检查本机 SSH 或 gh auth status` | `[打开环境体检]` |
| `DISPOSAL_MERGE_CONFLICT` | 本地合并目标分支发生代码冲突 | `合并至目标分支存在冲突，已安全中止合并保持工作区干净` | `[派执行器自动解冲突]` / `[外跳 IDE]` |
| `ROLLBACK_EXTERNAL_DRIFT` | Turn 回滚检测到用户在外部 IDE 手改过受影响文件 | `检测到你在外部编辑器修改了部分文件，已暂停自动覆盖` | `[仅回滚其余文件]` / `[强制全量回滚]` |
| `HARNESS_AUTH_EXPIRED` | 底层 CLI 订阅登录过期 | `当前执行器订阅登录已过期，任务已安全挂起` | `[切换同等价组执行器]` / `[本机终端重登]` |
| `HARNESS_BOOT_TIMEOUT` | ACP/CLI 冷启动超时（含 Droid `>= 15s`） | `执行器启动超时，本地工作区未受影响` | `[重试启动]` / `[切换执行器]` |
| `EXTERNAL_SESSION_LOCKED` | 外部 CLI 会话仍被原终端/IDE 持有活跃写锁 | `原终端仍在使用该会话，已切换为只读预览以防冲突` | `[刷新锁状态]` |
