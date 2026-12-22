# CC-AGENT-RS 核心领域模型与五大护城河行为契约（v2.0）

- **文档版本**：v2.0（已同步 `UC-01`–`UC-16` 场景、`B-01`–`B-07` 边界与 `FD-1`–`FD-7` 深层功能细则）
- **创建日期**：2026-12-21（v2.0 修订：2026-12-22）
- **状态**：`✅ 领域契约、主流场景与深层功能细则全量锁版`（零旧云端架构假设，纯领域行为与不变量契约）
- **关联文档**：[CONTEXT.md](../CONTEXT.md)（统一领域术语表）｜ [scenarios-and-boundaries.md](scenarios-and-boundaries.md)（`UC-01`–`UC-16`, `B-01`–`B-07`）｜ [functional-details-spec.md](functional-details-spec.md)（`FD-1`–`FD-7`）｜ [adr-v2.md](adr-v2.md)（`D2-01`–`D2-11`）｜ [ui-design-spec.md](ui-design-spec.md) ｜ [roadmap-rs.md](roadmap-rs.md)（`v2.0`）

---

## 一、 领域边界、核心实体与单一事实来源不变量

### 1.1 系统边界与核心不变量（Invariants）
CC-AGENT-RS 将“状态裁决”与“远程通道”彻底解耦。以下五条领域不变量在任何网络或硬件条件下均不可违背：

1. **单宿主机单一事实来源（Host SSoT）**：每一台 `Host` 对其名下的 `Project`、`Task`、`Managed Session`、审批状态及事件序号 `event_seq` 拥有唯一裁决权；当公网中断或 `Relay` 完全停机时，同机与同局域网内的全部领域行为必须 `100%` 照常闭环。
2. **单任务单宿主机闭环（Single-Host Task Closure，对应 `DG-3`）**：每个 `Task` 及其隔离 Git Worktree、`.agents/task/` 共享资产、五个 `Role Slot` 子会话严格锚定在同一台 `Host` 上执行；跨多台宿主机（如 `Win11-Workstation` + `MacBook-Pro`）的收件箱、看板与额度汇总由 `Client` 侧只读聚合完成。
3. **写指令幂等与单调事件回放**：来自 `Client`（含桌面原生端、iOS 主屏幕 E2EE PWA 及离线恢复信箱）的一切写操作必须携带全局唯一幂等键 `client_cmd_id`（UUIDv7）；`Host` 顺序执行并在同一本地原子事务内分配严格单调递增的 `(host_id, event_seq)`，彻底消灭双主冲突与状态脑裂。
4. **安全护栏凌驾权限档位**：无论任务权限是 `supervised` 还是 `full_auto`，26 类系统级高危命令硬拦截与敏感凭据脱敏契约均强制生效、不可绕过。
5. **中继零业务知识（Zero-Knowledge Relay，对应 `DG-4`）**：领域逻辑绝不依赖 `Relay` 读懂任何业务字段；所有状态机、定时调度与多角色编排均运行在 `Host` 上。

### 1.2 核心领域实体契约

| 领域实体 | 标识与归属 | 关键属性与不变量 |
|---|---|---|
| **`Host`** | `host_id`（`Ed25519` 公钥指纹） | 别名、操作系统（`windows` / `macos` / `linux`）、默认托管 Clone 根目录、已探测的 `Harness` 清单、单调递增 `last_event_seq`、授权客户端列表 `AuthorizedClient[]` |
| **`AuthorizedClient`** | `(host_id, client_pubkey)` | 设备别名、形态（`desktop_native` / `mobile_pwa`）、配对时间、静默/吊销状态；吊销后立即拒绝新连接与离线指令验签 |
| **`Project`** | `(host_id, project_id)` | 规范化绝对路径 `repo_path`、可选 `github_repo`（`owner/repo`）、`default_branch`、项目级 `safe_commands` 白名单、`deploy_command`、并发任务上限 `max_concurrent_tasks`、项目级 `Fallback Chain` |
| **`Task`** | `(host_id, task_id)` | 所属 `project_id`、工作模式（`worktree` 隔离分支 vs `main_dir` 主目录）、`branch_name`、`base_branch`、`worktree_path`、`TaskStatus`、单调 `last_turn_seq`、`session_trust_rules_json`、绑定 `TeamTemplate` / 默认 `ExecutorTriple`、可选 `GoalContract`、完结处置契约 `DisposalPolicy`、可选 `muted_until_ms` 与 `archived_at_ms` |
| **`TurnCheckpoint`** | `(task_id, turn_seq)` | 私有 Git 引用 `refs/cc-agent/checkpoints/<task_id>/turn-<seq>-{pre,post}` 对应的树 OID、受影响文件 `BLAKE3` 指纹（外部手改漂移保护）、超大未跟踪跳过清单与原始用户输入快照（最近 10 轮滑动窗口，见 `FD-4`） |
| **`TaskAsset` / `DiffComment`** | `(task_id, blake3_hex)` / `comment_id` | 多模态输入截图与设计稿内容寻址元数据；按 `(host_id, task_id)` 隔离存储的未提交/已发回行内 Diff 审查评论 |
| **`HostSettings` / `TeamTemplate`** | `key` / `template_id` | 归属宿主机 SSoT 的全局设置（`Relay URL`、`Equivalence Groups`、免打扰时段、默认权限与全局白名单）及可复用 5 角色团队模板（遵循 `FD-7` 三级继承优先级） |
| **`Session`** | `(host_id, session_id)` | 归属 `task_id`、承担的 `RoleSlot`、类型（`managed` / `external_takeover`）、`ExecutorTriple` + `ChannelId` + `PermissionLevel`、底层 CLI 恢复锚点 `external_thread_id`、当前上下文窗口占比 `context_usage_pct`、跨跳 `LineageBridge`、双向切换链指针 `switched_from / switched_to` |
| **`EventEnvelope`** | `(host_id, event_seq)` | `task_id`、`session_id`、RFC 3339 时间戳、归一化事件种类 `EventKind`、脱敏后载荷、关联 `client_cmd_id`（若由客户端指令触发） |

- **同目录互斥守卫（Workspace Conflict Guard）**：当多个任务选择 `main_dir` 模式指向同一 `repo_path` 时，同一时刻仅允许 `1` 个任务处于活跃写执行状态；若用户尝试并发启动第二个 `main_dir` 任务，必须阻断并引导切换为隔离 `worktree` 模式。
- **三层上下文资产契约（`.agents/task/`）**：每个活跃 `Task` 在其工作区下维护标准化文件布局——`handoff.md`（交接摘要）、`ledger.md`（进度账本）、`goal.json`（Goal 2.0 棘轮状态）、`review.md`（交叉审查结论）、`supervisor.md`（监督者巡检笔记）与 `assets/`（设计稿等多模态产物）。

### 1.3 Task 生命周期状态机

```mermaid
stateDiagram-v2
    [*] --> Queued: 创建任务(受项目并发槽限制)
    Queued --> Planning: 绑定编排者 / 团队模板
    Queued --> Running: 单执行器直接启动
    Planning --> AwaitingApproval: 编排者提交 submit_plan DAG
    AwaitingApproval --> Running: 用户确认计划或审批放行
    Running --> AwaitingApproval: 触发工具权限审批
    Running --> PausedStandby: 用户暂停 / 触发跨 Harness 交接待命
    PausedStandby --> Running: 手动恢复 / 切换目标执行器继续
    Running --> UnderReview: 实施完成 / Verify Gate 通过待人工审 Diff
    UnderReview --> Running: 行内评论发回修复 / 监督者 request_changes
    UnderReview --> Completed: 执行 DisposalPolicy(建 PR / 合并交付)
    Running --> Failed: 不可恢复故障且备选链耗尽
    Failed --> Running: 人工重试 / 手动切换执行器
    Queued --> Cancelled: 用户取消
    Planning --> Cancelled: 用户取消
    Running --> Cancelled: 用户强中断(触发进程树回收)
    AwaitingApproval --> Cancelled: 用户取消
    PausedStandby --> Cancelled: 用户取消
    Completed --> [*]
    Cancelled --> [*]
```

### 1.4 统一领域事件流契约（18 类归一化事件原语）
四大 `Harness` 的异构协议输出与宿主机编排生命周期事件在离开宿主机边界时，必须全部归一化为以下 18 类标准事件（按 `(host_id, event_seq)` 单调只追加有序发出，严禁物理删库）：
1. `TurnStarted` / `TurnCompleted` / `TurnFailed`（含结构化错误分类：`rate_limit_exhausted`、`transient_network`、`auth_expired`、`guard_blocked`、`process_crashed`、`cancelled`）
2. `TurnSteered` / `TurnRolledBack`（记录 `native_live` / `soft_preempt` 运行中插话引导，以及只追加的 Turn 文件快照回滚事件，详见 `FD-2` & `FD-4`）
3. `ThinkingDelta` / `ThinkingCompleted`（含耗时毫秒与行数摘要，供前端 5 行渐隐折叠与 `userToggled` 免疫）
4. `MessageDelta` / `MessageCompleted`（含实时 TPS 与本次 Turn Token 用量）
5. `ToolCallStarted` / `ToolCallOutputDelta` / `ToolCallCompleted`（带只读/写/命令分类标签 `read_only` / `file_edit` / `shell_exec` / `mcp_call`，供前端自动归并连续只读调用）
6. `FileEdited`（规范化相对路径、`additions` / `deletions`、工作区脏摘要）
7. `ApprovalRequested` / `ApprovalResolved`（审批 ID、风险等级、待执行命令/参数、是否支持 `updatedInput` 原地编辑、会话信任规范前缀、`hibernated` 温休眠态与最终裁决人）
8. `PlanSubmitted` / `PlanDecided`（多步 DAG 结构、依赖关系、用户确认或修订意见）
9. `QuotaUpdated`（分 `Harness` / `Channel` 的窗口使用率、重置时间戳、健康级别）
10. `HandoffPrepared` / `ExecutorSwitched`（权威 `/handoff` 原文或合成摘要、源/目标三元组、继承的 `LineageBridge` 清单）
11. `GoalIterated`（当前轮次、棘轮锁定 AC 快照、Verify Gate 退出码与日志摘要、上下文轮转事件）
12. `SupervisorNoted`（触发器类型、精简巡检笔记、纠偏或升级人工决策）
13. `AssetProduced`（`BLAKE3` 内容哈希、尺寸、来源角色、采用状态 `pending / adopted / rejected`）
14. `ExternalSessionSynced`（外部会话发现、锁状态变化、接管/释放增量同步）
15. `OfflineCommandSkipped`（离线信箱指令经状态前置校验跳过时的原因码与原始草稿无损退回载荷，见 `FD-6`）
16. `ProjectCloneProgress`（远程 Git URL 流式 Clone 阶段、百分比、取消清理或完成后的 `project_id`）
17. `HostDoctorUpdated`（四大 CLI / `git` / `gh` 路径、版本、登录就绪态与守护服务状态体检快照）
18. `TaskDisposed`（`DisposalPolicy` 完结结果：`pr_url`、无 `gh` 降级 `compare_url` 或 `conflict_files` 冲突清单）

---

## 二、 四大执行器（Harness）归一化契约与外部会话无损接管

### 2.1 执行器三元组与权限档位契约
- **执行器三元组**：`ExecutorTriple = (harness, model_id, effort_level)`，可选叠加 `channel_id` 指定多订阅账号池。
- **三档权限模型（`PermissionLevel`）**：
  - `read_only`：仅允许读取文件、检索代码与只读 Git 查询；禁止写入文件、禁止非只读命令（`Reviewer` 与 `Supervisor` 角色默认强制此档位）。
  - `supervised`（默认）：读操作与命中项目 `safe_commands` 白名单的安全命令自动放行；写操作或白名单外命令必须触发 `ApprovalRequested` 挂起等待用户决策。
  - `full_auto`：自动放行常规代码修改、依赖安装与测试构建命令；**但 26 类系统级危险命令硬护栏（第七章）依然无条件拦截，绝不放行**。

### 2.2 四大 Harness 能力归一化矩阵

| Harness | 协议与驱动边界 | 模型与别名归一化规则 | 审批与参数保真 | 无状态恢复与独特能力 |
|---|---|---|---|---|
| **`codex`** | `codex app-server` 双向 NDJSON JSON-RPC 2.0（`Thread → Turn → Item`） | 保留标准模型名与推理档位（如 `gpt-6.2-sol · xhigh`）；按官方能力边界自动钳制不合法 `effort` | 支持命令与文件写入双向审批回调 | 断点恢复锚点；实时提取 `account/rateLimits/updated`；**独占 ChatGPT 订阅内置 `ImageGenerationThreadItem` 生图能力** |
| **`claude`** | `claude -p --input-format stream-json --output-format stream-json` 双向管道 | 支持 `opus-5.5` 等旗舰模型归一化映射 | **强制支持审批通过时将用户修改后的 `updatedInput` 原样回传生效**，绝不静默丢弃改写参数 | `--resume <thread_id>` 锚点无状态唤醒；原生 `/handoff` 技能输出支持 |
| **`agy`** | `agy acp --stdio` 标准 ACP JSON-RPC 2.0 | 动态读取 `session/new` 模型目录；内置双向别名归一化（如 `gemini4-carbon` ↔ `gemini-4-carbon`、`opus-5.5` ↔ `claude-opus-5-5-high`） | 反向 RPC `session/request_permission`（`allow_once` / `allow_session` / `reject`） | `session/load` 精确无状态恢复；**原生支持 ACP `image` 多模态块直接读图实施**；实时 `usage_update` |
| **`droid`** | `droid exec --output-format acp`（兼容 `stream-jsonrpc`） | `opus-5.5` ↔ `claude-opus-5-5` 归一化映射 | `session/request_permission` 反向审批回调 | `loadSession` 无状态恢复；多模态图片输入；**支持多订阅 `Channel` 双池独立额度监控与零交接池内直切** |

### 2.3 外部会话发现与无冲突接管契约（External Takeover）
1. **本地增量扫描与降噪**：`Host` 仅在本地增量扫描四大 CLI 原生会话目录（`~/.codex`、`~/.claude`、`~/.factory`、`~/.gemini/antigravity/brain`），自动过滤系统内部探测产生的空会话，并识别桌面 IDE 分叉产生的独立会话分支。
2. **活跃进程/文件锁冲突保护（Active Lock Guard）**：在将 `External Session` 转为托管接管状态前，`Host` 必须检测原终端或 IDE 是否仍持有活跃进程锁/写入句柄；若检测到活跃锁，**必须拒绝强行并发写入**，仅允许只读预览并提示用户先在原终端退出或释放。
3. **接管与释放双向无损**：用户可随时将已接管会话「释放回原终端」；若用户在原终端继续对话后再从 CC-AGENT-RS 重新挂载，宿主机自动以游标差量追平外部新增对话记录（`syncReleasedTaskDelta`），零消息断层。

---

## 三、 护城河一：等价模型互通组、额度治理与跨 Harness 无损热切

### 3.1 等价模型互通组（Equivalence Groups）与项目备选链（Fallback Chain）
两者在领域中职责严格分离、不可混为一谈：
- **等价模型互通组**：代表同代同能力层级的跨厂商互通映射（默认内置旗舰组 `opus-5.5`：`Claude Code · Opus 5.5` ↔ `Factory Droid · claude-opus-5-5` ↔ `Antigravity · claude-opus-5-5-high`，支持用户声明更多自定义互通组）。
- **项目备选链**：当同一等价组内所有执行器均不可用或额度耗尽时启用的降级/换代序列（默认 `gpt-6.2-sol · xhigh` → `gemini-4-carbon · high`）。

### 3.2 额度健康分级、共享额度保护与防误切红线
1. **三级健康状态**：
   - **健康（`healthy`）**：窗口占用 `< 80%`；
   - **预警（`warning`）**：窗口占用 `>= 80%`（阈值可配置），触发界面预警提示与 **共享额度保护（Shared Quota Guard）**——若同一订阅账号被任务内多个角色共用（例如 `Orchestrator` 与 `Supervisor` 共用 Claude 订阅），自动对低优先级角色（默认 `Supervisor`）实施轮询降频或降级轻量模型，优先保全核心角色；
   - **耗尽（`exhausted`）**：明确捕获真实配额耗尽错误或窗口达 `100%`。
2. **严禁假限流误切换**：适配器必须严格区分 `rate_limit_exhausted`（真实订阅配额用尽）与瞬时网络抖动、代理超时、上游 5xx 服务异常；瞬时故障只执行有限指数退避重试，**绝不误触发跨 Harness 切换**。
3. **切流目标三级优先排序**：
   1. **优先级 1（同 Harness 备用订阅池）**：若当前 Harness 存在其他健康 `Channel`（如 Droid 双订阅池），优先同工具内无缝直切（零上下文交接损耗）；
   2. **优先级 2（同 `Equivalence Group` 异构 Harness）**：按剩余额度健康度从高到低推荐/选择同互通组其他 Harness；
   3. **优先级 3（项目 `Fallback Chain`）**：按项目配置的备选链顺序解析第一个额度健康的可用执行器。

### 3.3 统一暂停 + 权威 `/handoff` + 跨跳血统桥接热切协议

```mermaid
sequenceDiagram
    participant U as 用户 / 自动策略
    participant H as Host 宿主机引擎
    participant S as 源 Harness 会话
    participant T as 目标 Harness 新会话

    U->>H: 发起热切换(手动或限流触发)
    H->>S: 1. 若运行中则安全暂停并等待进程落定
    H->>H: 2. 捕获 Worktree 脏文件 BLAKE3 快照(Preflight)
    alt 源执行器仍可用且具备权威 /handoff
        H->>S: 3a. 触发权威 /handoff 技能提取原文(Verbatim 保留)
        S-->>H: 返回权威 handoff.md
    else 源执行器已限流或不可用
        H->>H: 3b. 基于本地事件流 + Git Diff 动态合成 handoff.md 与 ledger.md
    end
    H->>H: 4. 汇总跨跳 LineageBridge(已挂载 MCP / Skills / AGENTS.md 锚点)
    H->>T: 5. 在同一 Worktree 启动全新干净会话并注入交接包
    H->>H: 6. 标记源会话已切换、写入双向时间线链接与 Handoff 分界线
    H-->>U: 披露私有缓存不迁移边界并推送新会话就绪事件
```

- **核心保真约束**：
  1. **权威 `/handoff` 原文不篡改**：显式调用 `/handoff` 技能生成的交接文档必须一字不差（Verbatim）保留并作为最高优先级上下文注入目标会话，禁止二次摘要导致细节丢失；
  2. **多跳血统不断链（Multi-Hop Lineage Bridge）**：经历 `Codex → Antigravity → Claude` 多轮接力时，历次生效的 MCP Server、自定义 Skill 列表与规则文件锚点持续累积传承，不因中途换壳而丧失工具权限；
  3. **默认干净会话（Fresh Session Default）**：跨 Harness 切换始终在同一 Worktree / 分支开启全新目标会话，并在切换确认提示中如实告知用户“不迁移原工具私有内部 todo/缓存”；
  4. **安全点切回（Safe-Point Switchback）**：开启安全点切回后，当首选执行器额度窗口重置恢复健康，系统登记「待切回意图」，**必须等待当前目标执行器的 Turn 完整结束且无挂起审批的安全点**才执行反向交接切回，严禁在代码写到一半时强行切回。

---

## 四、 护城河二：Goal Mode 2.0 自主闭环引擎

### 4.1 `GoalContract` 契约结构与控制原语
任何 `Task` 均可挂载一份 `GoalContract`，支持六种显式控制动作：`arm`（启用）、`update`（调整目标/AC）、`pause`（挂起自动续跑）、`resume`（恢复）、`stop`（终止 Goal 模式但保留普通会话）、`verify_now`（立即手工触发一次验收门禁）：
- `objective`：清晰的可验收最终目标描述；
- `acceptance_criteria[]`：每条含 `id`、`title`、`passes: bool`、`evidence: string`、`locked: bool`；
- `verify_command`：可选宿主机独立验证命令（如 `cargo nextest run`）；
- `max_iterations`：最大自主迭代轮次上限（默认带安全上限，防止死循环空烧额度）；
- `auto_rotate_context` & `context_rotate_percent`：上下文阈值自动轮转开关与触发百分比（默认 `75%`）；
- `completion_promise`：Agent 声明任务完结时使用的哨兵标记。

### 4.2 三大核心闭环机制
1. **Acceptance Ratchet（AC 测试棘轮）**：
   - Agent 每轮更新 `.agents/task/goal.json` 时，引擎按棘轮规则合并状态：**任何在前序轮次已经通过验证并置为 `locked = true` 的 AC 项，后续轮次一律禁止被删除、篡改描述或重置为未锁定**；若新改动导致回归，必须由 `Verify Gate` 真实失败结果触发返工修复，杜绝 Agent “悄悄删掉通不过的验收项来交差”。
2. **Verify Gate（独立验收门禁）**：
   - 仅凭 Agent 文本输出 `completion_promise` **绝不放行完结**；
   - Turn 结算时，宿主机引擎独立在 Worktree 内运行 `verify_command`：只有当退出码为 `0` **且** 全部 AC `passes == true` 时，才将任务推进至 `UnderReview` 并向客户端发完成通知；
   - 若验证失败或仍有未通过 AC，引擎自动截取失败日志与未完成 AC 列表拼装为下一轮续跑指令唤醒执行器（受 `max_iterations` 与连续空转熔断约束）。
3. **Auto-Handoff Context Rotation（上下文阈值自动交接轮转）**：
   - 当某轮迭代在结算安全点检测到 `context_usage_pct >= context_rotate_percent` 且任务尚未完结时，引擎自动执行权威 `/handoff` 提取（保留 `goal.json` 棘轮状态与最新 Diff），在同 Harness 启动全新干净上下文窗口无缝接力下一轮，避免超长对话注意力衰减。

---

## 五、 护城河三：五角色团队模板、本地编排 MCP 与无状态 `resume` 唤醒

### 5.1 五大标准角色槽位与团队解耦契约

| 标准角色槽位（`RoleSlot`） | 领域职责 | 默认权限档位 | 关键约束 |
|---|---|---|---|
| **`Orchestrator`**（编排者/经理） | 拆解需求、提交计划 DAG、按角色派发子任务、汇聚成果 | 继承任务主档位 | 空闲等子任务时**不驻留进程**，子任务终态事件唤醒 |
| **`Designer`**（设计者） | 产出界面/架构视觉设计稿与交互规范 | `supervised` / 能力调用 | 可直接绑定 Codex 订阅内置生图能力工具 |
| **`Implementer`**（实施者） | 在隔离 Worktree 内编写代码、单测与修复审查意见 | 继承父任务权限（含 `full_auto` 透传） | 支持读取已采用的多模态设计稿原图 |
| **`Reviewer`**（审查者） | 独立上下文交叉审查变更并产出 `.agents/task/review.md` | **强制 `read_only`** | 绝不复用实施者上下文，保持独立客观视角 |
| **`Supervisor`**（监督者） | 宏观巡检进度、记录 `supervisor.md`、纠偏或升级人工 | **强制 `read_only`** | 不直接改代码；空闲零进程；受共享额度优先降频约束 |

- **解耦原则与单 Worktree 写租约（`FD-5`）**：工作流步骤只引用抽象 `RoleSlot`（支持用户扩展自定义角色），不写死具体 `Harness`；`TeamTemplate` 负责将每个 `RoleSlot` 映射到主 `ExecutorTriple` 及角色专属备选列表。同一 `Harness` 可在同一 `Task` 内兼任多个角色，各角色拥有独立 `Managed Session` 且上下文严格隔离；**单个 `Task` 的权威 Worktree 同一时刻强制执行「`1` 写 `N` 读租约（`WorktreeAccessLease`）」——只读角色（`Reviewer`/`Supervisor`）与生图角色（`Designer`）可随时真并行，写角色（`Implementer`）并发派发时自动在单 Worktree 内串行排队零踩踏，真并行写代码通过同项目多 `Task` 隔离 Worktree 实现**。

### 5.2 本地零绕路平台编排 MCP 工具契约（Host `rmcp`）
每个编排者或监督者子进程通过本机 `mcp-stdio --task <task_id>` 接入宿主机本地 MCP Server；**服务端强制校验调用者的 `task_id` 与 `RoleSlot` 作用域，100% 阻断跨任务越权操作**：

| MCP 工具名 | 允许调用角色 | 核心输入与领域行为语义 | 返回与副作用 |
|---|---|---|---|
| `submit_plan` | `Orchestrator` | 提交含 `step_no`, `title`, `role`, `goal`, `depends_on[]`, `design_artifact_id` 的有向无环图（DAG） | 将 Task 置为 `AwaitingApproval` 并向所有客户端推送计划确认通知（阻塞派发直至人工确认） |
| `dispatch` | `Orchestrator` | 按 `role`（非硬编码 Harness）派发子任务，结合实时额度自动解析可用执行器并继承父任务权限档位 | **非阻塞立即返回 `subtask_id`**；在同宿主机异步拉起子会话，终态后回注入完成事件唤醒编排者 |
| `generate_image` | `Orchestrator` / `Designer` | 传入设计提示词与参考资产 ID，调度宿主机 Codex 订阅内置生图链路 | 资产以 `BLAKE3` 落盘 `.agents/task/assets/`，向客户端推送预览等待人工标记「采用」 |
| `get_task_status` | 全部角色 | 查询本 Task 下各子任务状态、最新 Diff 统计、Goal AC 进度与最近事件摘要 | 返回精简结构化 JSON，不倾倒巨量原始日志 |
| `read_artifact` / `write_artifact` | 读写按角色隔离 | 读写 `.agents/task/` 作用域内受限相对路径（防路径穿越）；`read_only` 角色仅可读或写指定笔记文件 | 变更同步记录事件流与审计日志 |
| `propose_agents_md_sync` | `Orchestrator` / `Implementer` | 提议更新项目根 `AGENTS.md` 长期记忆规则 | **绝不静默覆盖仓库根 `AGENTS.md`**，必须产出 Diff 卡片经用户确认后方可落盘 |
| `record_supervisor_note` | `Supervisor` | 将本次巡检观察与风险评估追加写入 `.agents/task/supervisor.md` | 发射 `SupervisorNoted` 事件供时间线展示 |
| `request_changes` | `Supervisor` / `Reviewer` | 指定目标子任务与具体纠偏意见 | 自动将纠偏意见作为新指令发回实施者或触发返工轮次 |
| `escalate_to_user` | `Supervisor` / `Orchestrator` | 传入紧急级别与人工决策建议 | 立即推送高优先级通知并在客户端收件箱置顶告警 |

### 5.3 无状态按事件 `resume` 唤醒与 Single-Flight 门控
- **空闲零进程**：`Orchestrator` 在派发完并等待子任务期间、`Supervisor` 在两次巡检间隔期间，**宿主机不保持常驻后台 CLI 子进程**。
- **监督者三触发器**：
  1. **事件驱动**：子任务完成/失败、权限审批挂起、错误重试或发生跨 Harness 热切换时触发；
  2. **增量定时巡检**：默认每 `15` 分钟检查一次，**仅当距上次巡检存在新进展事件时才唤醒**（无新事件零 Token 消耗）；
  3. **卡死检测（Stall Watchdog）**：任务处于活跃态但连续 `20` 分钟无任何新进展事件时强制唤醒巡检并按需升级告警。
- **Single-Flight 并发合并**：每个 `(task_id, role_slot)` 维护唯一执行锁；若事件触发与定时巡检同时到达，待处理摘要自动合并至单次 `resume` / `session/load` 唤醒包，杜绝并发拉起两个相同角色进程互相覆写会话锚点。

---

## 六、 护城河四：零 API Key 多模态设计稿生产与交付链路

1. **零外部 API Key 原则**：图像生成能力完全复用宿主机已登录的 ChatGPT Plus / Pro 订阅下的 Codex 会话内置能力，无需用户单独购买或配置 OpenAI Image API Key。
2. **标准生产—采用—实施闭环**：
   - **生产**：编排者调用 `generate_image`（或用户在客户端主动发起设计稿生成）→ 宿主机启动受控 Codex 会话捕获 `ImageGenerationThreadItem` 原图字节；
   - **内容寻址存储**：计算 `BLAKE3` 哈希写入 `.agents/task/assets/<hash>.png` 并生成轻量缩略图元数据；
   - **双端预览与采用**：桌面客户端经 `cc-asset://<hash>` 零拷贝直读渲染，iOS E2EE PWA 经加密通道按需拉取缓存；用户审阅后点击 **「采用（Adopt）」**；
   - **跨工具多模态交付**：下游 `Implementer` 启动时，若目标为 `agy` / `droid`（ACP 协议），宿主机直接以标准 ACP `image` 内容块喂入高保真原图；若为其他支持本地图路径的工具，则同时附带工作区绝对路径与资产摘要，实现“Codex 出图 → Antigravity / Droid 读图精准还原代码”的无缝跨工具协同。

---

## 七、 护城河五：跨平台安全硬护栏、全链路脱敏、离线信箱与 Cron 契约

### 7.1 26 类系统级高危命令硬拦截契约（凌驾 `full_auto`）
所有准备在宿主机 Shell / PTY 或 CLI 工具中执行的命令，**在派发前必须通过纯确定性命令护栏解析器**。解析器必须递归剥离所有外壳包装（`sh -c`、`bash -lc`、`zsh -c`、`cmd /c`、`cmd /k`、`powershell -Command`、`pwsh -c`、以及 **PowerShell `-EncodedCommand` / `-enc` / `-ec` 的 UTF-16LE Base64 解码与大小写/引号混淆剥离**），硬性阻断以下高危命令族（合计覆盖 26+ 跨平台变体）：
- **关机与断电类**：`shutdown`（含 `/s`, `/p`, `-h`, `now`）、`poweroff`、`halt`、`init 0`、`telinit 0`、`systemctl poweroff/halt`、`Stop-Computer`、`wmic os where ... call shutdown`、`osascript ... shut down`；
- **重启与休眠类**：`reboot`、`init 6`、`systemctl reboot/suspend/hibernate`、`Restart-Computer`、`rundll32.exe powrprof.dll,SetSuspendState`、`pmset sleepnow`、`osascript ... restart/sleep`；
- **注销与强断桌面会话类**：`logoff`、`shutdown /l`、`tsdiscon`、`rundll32.exe user32.dll,LockWorkStation`、`pkill -KILL -u <owner>`；
- **不可逆系统盘破坏类**：根分区/系统盘递归删除（`rm -rf /`、`rm -rf /*`、`Remove-Item C:\ -Recurse -Force`）、`mkfs.*`、`format C:`、`diskpart` 磁盘清空指令。

命中拦截时：立即阻断执行、记录结构化安全审计事件、向客户端发出高危阻断提示，并向调用方 Agent 返回明确原因码 `COMMAND_BLOCKED_BY_HOST_GUARD`。

### 7.2 全链路敏感信息自动脱敏契约（Secret Redaction）
凡进入客户端预览、外部会话切片渲染、跨 Harness `handoff.md` 导出、日志落盘或推送元数据的文本，必须经过统一脱敏管道掩码以下敏感模式：
- AI / 云厂商 / 代码托管密钥（`sk-*`、`sk-ant-*`、`AIza*`、`ghp_*` / `gho_*` / `github_pat_*`、`AKIA*`、`xoxb-*` / `xoxp-*`）；
- HTTP 鉴权头（`Authorization: Bearer ...`、`Cookie:`、`Set-Cookie:`）；
- 完整 PEM 私钥块（`-----BEGIN ... PRIVATE KEY-----` 至 `END`）；
- 数据库与代理连接串内嵌密码（`postgres://user:PASS@`、`https://user:PASS@`）。

### 7.3 离线密文信箱与宿主机本地 Cron 补偿契约
- **离线密文信箱（对应 `DG-4`）**：
  - 当目标 `Host` 处于休眠或断网状态时，`Client` 允许用户继续「新建任务」或「提交待审批决策」；指令以目标宿主机静态 `X25519` 公钥做 Sealed Box 信封加密后暂存至 `Relay`（单宿主机配额上限 `8 MiB`，默认 TTL `7` 天）；
  - 宿主机尚未上线拉取前，客户端可随时发起 `RevokeOfflineCommand` 撤回已排队指令；
  - 宿主机重新连上线后，拉取全部待处理密文包、本地验签解密并按 `client_cmd_id` 幂等入队执行，随后向 `Relay` 提交签名 ACK，**`Relay` 验签后立即永久销毁对应密文条目**。
- **宿主机本地 Cron 自动化与离线补偿**：
  - 支持标准 5 段 Cron 表达式及一次性定时（`run_at`）、最大执行次数（`max_runs`）与启停开关，100% 运行在宿主机本地；
  - 定义三种宿主机关机/休眠错过窗口后的确定性开机补偿策略：
    - `queue`（默认）：开机恢复后合并补跑 `1` 次（绝不按错过次数雪崩式连发 10 次）；
    - `skip`：丢弃已过期窗口，直接等待下一个未来触发点；
    - `run_once`：针对一次性定时任务，若在有效容忍期内开机则立即补执行一次并归档。

---

## 八、 黄金端到端验收场景（Golden Acceptance Scenarios）

以下 4 条端到端场景作为未来 `M4` 总门禁验收基线，必须全部在真实多端环境中跑通：

| 场景编号 | 验收名称 | 端到端验证链路与硬性通过标准 |
|---|---|---|
| **`GAS-01`** | **零 VPS 断外网本地/局域网全功能与 Goal 2.0 闭环** | 主动停止海外 VPS `cc-relay` 并断开外网；在 MacBook 桌面客户端通过 `Tier-0 Local IPC`（及同 Wi-Fi 下跨机 `Tier-1 LAN QUIC`）发起带 `GoalContract` 的编码任务；验证本地 `rmcp` `< 1 ms` 响应、AC 测试棘轮防篡改、`Verify Gate` 独立跑通 `cargo nextest`、上下文超 `75%` 自动 `/handoff` 轮转、客户端零卡顿满帧呈现。 |
| **`GAS-02`** | **`opus-5.5` 限流无损热切与安全点切回** | 任务使用 `Claude Code · Opus 5.5` 实施中途触达真实限流（`rate_limit_exhausted`）；验证系统精准过滤假限流、自动/一键暂停并提取权威 `/handoff`（Verbatim 原文）+ 继承跨跳 MCP/Skill 血统 → 在同一 Worktree 拉起 `Antigravity · Claude Opus 5.5 High` 无缝续写；当 Claude 额度重置恢复后，验证系统等待当前 Turn 落定安全点方执行切回，绝不中途打断。 |
| **`GAS-03`** | **五角色全链路协作 + 零 Key 生图 + iOS PWA 审 Diff 建 PR** | 桌面端选择默认 5 角色团队创建任务 → 编排者 Claude 提交 4 步 DAG → 用户在 iPhone 主屏幕 E2EE PWA 收到 VAPID 无明文唤醒推送并在 `48px` 拇指区确认计划 → 编排者调本地 MCP `generate_image` 经 Codex 订阅生图 → 手机预览设计稿点击采用 → AGY 经 ACP `image` 块读图实施 → 监督者 Claude 按事件/15m 无状态 `resume` 巡检并纠偏 → 审查者 Droid 独立只读审查产出 `review.md` → 手机在 Light/Dark 模式下审阅 Diff 并一键创建 PR。 |
| **`GAS-04`** | **Win11 一等公民安全护栏、服务态凭据与孙进程零残留** | 在 Windows 11 宿主机以登录用户态 `windows-service` 运行 `cc-daemon` 并成功继承四大 CLI 订阅凭据；在 `full_auto` 权限下注入 PowerShell `-EncodedCommand` UTF-16LE Base64 混淆关机指令，验证护栏 `100%` 硬拦截；在任务运行 `pwsh → node → cargo` 三层嵌套子进程中途点击「中断任务」，验证 Win32 Job Object 原子级收割后孙进程残留 `0` 且隔离 Worktree 目录可立即删除。 |
