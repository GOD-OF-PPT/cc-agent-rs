# CC-AGENT-RS Workspace 架构蓝图、核心契约冻结与垂直切片路线图（v2.0）

- **文档版本**：v2.0（已同步 `UC-01`–`UC-16` 场景、`B-01`–`B-07` 边界、`FD-1`–`FD-7` 深层细则与 34 张切片全量契约）
- **创建日期**：2026-12-22
- **状态**：`✅ 全套架构、领域、场景边界、深层细则、v2.0 协议/SQLite DDL 与 M0 全部 6 张微规格卡已完备`
- **关联基线**：[CONTEXT.md](../CONTEXT.md)（统一领域术语表）｜ [CODING_STANDARDS.md](../CODING_STANDARDS.md)（`CS-01`–`CS-12` 防缝合红线）｜ [scenarios-and-boundaries.md](scenarios-and-boundaries.md)（`UC-01`–`UC-16` 场景与 `B-01`–`B-07` 边界红线）｜ [functional-details-spec.md](functional-details-spec.md)（`FD-1`–`FD-7` 功能细则与边界判据）｜ [docs/specs/INDEX.md](specs/INDEX.md)（34 张场景驱动原子微切片施工索引）｜ [domain-spec.md](domain-spec.md)（`v2.0` 五大护城河与 `GAS-01`–`GAS-04`）｜ [adr-v2.md](adr-v2.md)（`v2.1` 架构决策）｜ [ui-design-spec.md](ui-design-spec.md)（`D2-11` 视觉与交互规范）｜ [spike-report-rs.md](spike-report-rs.md)（`SR-01`–`SR-11` 实测数据与依赖锁）｜ [research-plan.md](research-plan.md)

---

## 一、 11 包无环 Cargo Workspace 拓扑与深模块接缝（Seam）设计

本项目严格遵循 **深模块（Deep Module）** 工程原则：每个 crate 都是一个高内聚 **Module**，只在真实存在多适配器变化或跨边界测试需求的 **Seam（接缝）** 处暴露极窄的 **Interface（接口）**，将协议细节、并发锁、加密状态与平台差异彻底封装在 **Implementation（实现）** 内部；生产调用方与集成测试穿过完全相同的 Seam，不制造无意义的浅层透传包装器。

### 1.1 Workspace 标准目录布局

```text
cc-agent-rs/
├── Cargo.toml                      # 11 包 Workspace 根配置 + 冻结的 [workspace.dependencies]
├── .cargo/config.toml              # sccache + 快速链接器 + TS_RS_EXPORT_DIR 防多 Worktree 爆仓
├── deny.toml                       # cargo-deny 漏洞(RUSTSEC)/许可证门禁
├── CONTEXT.md                      # 22 项统一领域术语表 (Host / Relay / Client / Harness / ...)
├── docs/                           # 全套定稿架构、领域、设计、实测与路线图文档
├── design/                         # D2-11 设计系统参考 Token 与 6 张 @2x 高保真画板
├── spikes/                         # Phase 2 独立预研验证沙盒 (独立 Cargo.toml, 不纳入主 Workspace)
├── crates/
│   ├── cc-protocol/                # L0: 领域 DTO、36B 线缆帧头、15 类事件原语、ts-rs 导出 (Native + wasm32)
│   ├── cc-crypto/                  # L0: Ed25519/X25519/BLAKE3/ChaCha20-Poly1305、SAS 配对与脱敏 (Native + wasm32)
│   ├── cc-db/                      # L2: rusqlite 0.44 单写 Actor、Host SSoT / Client 副本 Schema、异步 FTS5 索引器
│   ├── cc-transport/               # L1: 四级自动路由 (IPC/LAN/iroh QUIC/WSS 回退)、str0m 局域网升级与多流复用
│   ├── cc-adapters/                # L3: 四大 Harness 驱动、portable-pty+进程树回收、30+ 命令护栏、混合 Git/Diff
│   ├── cc-engine/                  # L4: TaskSupervisorActor、Goal 2.0、额度热切、5 角色+监督者、rmcp 本地 MCP、Cron
│   ├── cc-client-core/             # L5: 桌面原生内核 (多 Host 连接池、后台预热 syntect+两阶段 Diff、cc-asset://)
│   └── cc-client-wasm/             # L5: iOS E2EE PWA Web Worker WASM 包 (解密/ruzstd/脱敏/增量状态归约, < 400KB gz)
├── bins/
│   ├── cc-daemon/                  # Host 常驻守护单二进制 (macOS launchd / Win11 windows-service + mcp-stdio 子命令)
│   └── cc-relay/                   # VPS 超薄无库静态单二进制 (musl < 30MB: iroh-relay + PWA + WSS + redb + web-push)
└── apps/
    └── client/                     # 统一 React 19 + TS 前端 (design-system/ 原语库 + ClientBridge -> Tauri v2 & PWA)
```

### 1.2 严格无环依赖图（DAG）与编译目标矩阵

```mermaid
flowchart TD
    subgraph L0["L0 纯逻辑与零知识密码学 (Native + wasm32)"]
        PROTO["cc-protocol (DTO / 36B 帧 / ts-rs)"]
        CRYPTO["cc-crypto (Ed25519 / X25519 / AEAD / 脱敏)"]
        CRYPTO --> PROTO
    end

    subgraph L12["L1 / L2 底座层 (Native)"]
        DB["cc-db (rusqlite 单写 Actor + 异步 FTS5)"]
        TRANS["cc-transport (IPC / iroh 1.7 / WSS / str0m)"]
        DB --> PROTO
        TRANS --> PROTO
        TRANS --> CRYPTO
    end

    subgraph L34["L3 / L4 宿主机领域层 (macOS / Win11 / Linux)"]
        ADAPT["cc-adapters (4 CLI / PTY+JobObject / 护栏 / Git+Diff)"]
        ENGINE["cc-engine (Actor / Goal 2.0 / 热切 / 团队 / rmcp / Cron)"]
        ADAPT --> PROTO
        ADAPT --> CRYPTO
        ENGINE --> PROTO
        ENGINE --> CRYPTO
        ENGINE --> DB
        ENGINE --> ADAPT
    end

    subgraph L5["L5 双态客户端内核"]
        CORE["cc-client-core (桌面多 Host 聚合 / 预热 syntect)"]
        WASM["cc-client-wasm (iOS PWA Web Worker / ruzstd)"]
        CORE --> PROTO
        CORE --> CRYPTO
        CORE --> DB
        CORE --> TRANS
        WASM --> PROTO
        WASM --> CRYPTO
    end

    subgraph BINS["最终交付产物层"]
        DAEMON["bins/cc-daemon (Host 守护二进制)"]
        RELAY["bins/cc-relay (VPS 静态 musl 二进制)"]
        APP["apps/client (Tauri v2 桌面 + 静态 E2EE PWA)"]
        DAEMON --> ENGINE
        DAEMON --> TRANS
        RELAY --> PROTO
        RELAY --> CRYPTO
        APP --> CORE
        APP --> WASM
    end
```

| 产物 / Crate 组 | `macOS (aarch64/x86_64)` | `Windows 11 (x86_64)` | `Linux musl (x86_64)` | `wasm32-unknown-unknown` | `cmake` 依赖 |
|---|---|---|---|---|---|
| `cc-protocol`, `cc-crypto` | ✅ | ✅ | ✅ | ✅ | **无** |
| `cc-client-wasm` | 测试 | 测试 | 测试 | ✅（生产目标） | **无** |
| `bins/cc-relay` | 开发测试 | — | ✅（静态生产目标） | — | **无** |
| `cc-db`, `cc-transport`, `cc-adapters`, `cc-engine`, `bins/cc-daemon` | ✅（`launchd`） | ✅（`windows-service`） | ✅（可选 Linux Host） | — | **无** |
| `cc-client-core`, `apps/client` | ✅（Tauri v2 + PWA） | ✅（Tauri v2 + PWA） | CI 测试 | PWA 静态产物 | **无** |

> 全部精确 Crate 版本与零 `cmake` Feature 组合已冻结于 [spike-report-rs.md](spike-report-rs.md#五-冻结的-2026-生产级-workspacedependencies-基线供-m0-启动)。

### 1.3 深模块接缝矩阵（Deep-Module Seam Matrix）

遵循 `codebase-design` 原则——**“单适配器是假想接缝，双及以上适配器才是真实接缝”**，每个 crate 仅在其真实变化轴处设立外部 Seam：

| Module（Crate） | 外部 Seam & 窄 Interface | 内部隐藏的深度 Implementation（Locality） | 真实生产 Adapter & 确定性测试 Adapter（`>= 2`） |
|---|---|---|---|
| **`cc-protocol`** | 纯值类型 + `FrameCodec::encode/decode` | 36B 路由头、named `rmp-serde` 向前/向后演进、`> 4 KiB` 自动 `zstd`/`ruzstd` 压缩与 `ts-rs` 绑定生成 | 生产：① Native `zstd` Codec；② WASM `ruzstd` Codec |
| **`cc-crypto`** | `DeviceIdentity`、`SessionCipher`、`SecretRedactor` | `Ed25519` 验签、`X25519+BLAKE3` 密钥派生、`ChaCha20-Poly1305` AAD 绑定、SAS 短指纹配对与多模式脱敏 | 生产：① OS Keychain / DPAPI 密钥存储；② PWA IndexedDB 密钥存储；测试：③ 内存确定性 `StaticIdentity` |
| **`cc-db`** | `HostStore` / `ClientReplicaStore` | 单写线程 Actor（Bounded Channel 微批）、`cmd_dedup_log` 幂等、原子 `event_seq`、`FtsIndexerWorker` 异步水位线与 `< 3` 字符受控 `LIKE` 降级 | 生产：① `SqliteHostStore`（WAL）；② `SqliteClientReplicaStore`；测试：③ 内存 `:memory:` 隔离库 |
| **`cc-transport`** | `HostTransport` / `RelayMailboxStore` | 四级路由探测与无感切换、`iroh` Happy Eyeballs、多路流隔离、`str0m` Sans-I/O 泵与 `redb` `8 MiB` 密文信箱配额/即焚 | 生产：① `Tier0Ipc`（UDS/NamedPipe）；② `IrohQuic`；③ `WssBlindPipe`；④ `Str0mLanChannel`；测试：⑤ `InMemoryTransport` |
| **`cc-adapters`** | `HarnessAdapter`、`ProcessTreeGuard`、`CommandSafetyGuard`、`WorkspaceInspector` | 4 套异构 CLI 双向协议状态机、`>= 15s` Droid 冷启动管理、UTF-16LE Base64 递归护栏、`notify`+`WalkParallel` 增量脏快照、零拷贝 `Cow<str>` 外部日志扫描 | 生产：① `ClaudeAdapter` ② `CodexAdapter` ③ `AgyAcpAdapter` ④ `DroidAcpAdapter`；① `UnixProcessGroupGuard` ② `Win32JobObjectGuard`；测试：⑤ `ScriptedMockHarness` |
| **`cc-engine`** | `HostEngine::dispatch_command` & `subscribe_events` | `TaskSupervisorActor`、Goal 2.0 棘轮与 Verify Gate、额度健康与跨跳 `Lineage Bridge` 热切、5 角色无状态唤醒 Single-Flight、`rmcp` 作用域 Server、`croner` 补偿 | 通过构造注入 `HostStore` + `HarnessAdapter` + `WorkspaceInspector` + `Clock`，无需任何真 CLI 或磁盘即可跑完 `GAS-01`–`GAS-03` 全状态机集成测试 |
| **`cc-client-core`** | `DesktopCore`（给 Tauri 命令与 `Channel`） | 多 Host 并发连接池、跨 Host 全局聚合投影、启动后台 `SyntaxSet` 预热、两阶段万行 Diff（首屏 `< 20 ms`）、`cc-asset://<blake3>` 本地解码缓存 | 桌面 Tauri v2 原生壳调用 + Rust 端到端压测 Harness 直接驱动 |
| **`apps/client`** | `ClientBridge`（唯一前后端接缝） | 三层 `design-system/` Token 与原语、无气泡结构化工程流、桌面全键盘 & 移动底部 Sheet 分治交互、中文 IME 双重组字守卫 | 生产：① `TauriBridge`；② `PwaWasmBridge`；测试：③ `PlaywrightFixtureBridge` |

---

## 二、 冻结核心契约：线缆帧格式、SQLite Schema 与五大接缝 Trait（v2.0 Freeze）

本节冻结的线缆布局、数据库 DDL 与接口签名已完整覆盖全部 **34 张场景驱动微切片（`S-01` ~ `S-34`）** 与 **`FD-1` ~ `FD-7`** 深层细则，确保 `S-02` / `S-03` 建协议与建库一步到位零返工；后续仅允许遵循 `D2-09` 向后兼容规则增量追加可选字段（`#[serde(default)]`）。

### 2.1 跨节点 E2EE 二进制线缆帧与幂等指令信封（`cc-protocol` + `cc-crypto`）

#### 线缆二进制帧布局（Relay 仅读前 36 字节，严禁解密或解析密文）

```text
+-----------------------------------------------------------------------+
|  36-Byte Fixed Plaintext Routing Header (同时作为 AEAD Associated Data) |
+-------+-------+-------+-------+-------+-------------------------------+
| 0..2  | 2     | 3     | 4     | 5     | 6..22                         |
| magic | major | minor | flags | kind  | target_key_prefix (16B)       |
| "CC"  | 2u8   | 0u8   | bit0: | 1=RPC | Ed25519 pubkey 前 16 字节      |
|       |       |       | zstd  | 2=EVT | (Relay 路由与白名单鉴权依据)     |
|       |       |       | bit1: | 3=PTY |                               |
|       |       |       | seal  | 4=AST |                               |
|       |       |       |       | 5=RTC |                               |
+-------+-------+-------+-------+-------+-------------------------------+
| 22..30 (8B LE)        | 30..34 (4B LE)        | 34..36 (2B)           |
| seq_or_req_id (u64)   | ciphertext_len (u32)  | reserved ([0, 0])     |
+-----------------------+-----------------------+-----------------------+
| 36..48 (12B)          | 48..(48 + ciphertext_len)                     |
| AEAD Nonce (96-bit)   | ChaCha20-Poly1305 Ciphertext + 16B Poly1305   |
|                       | 内层明文: rmp_serde::to_vec_named(Payload)     |
|                       | 若 flags.bit0 == 1 则先经 zstd(3)/ruzstd 压缩  |
+-----------------------+-----------------------------------------------+
```

- **单帧大小保护**：常规控制与事件帧上限 `4 MiB`；大资产（设计稿 PNG、外部日志切片）按 `256 KiB` 分片经 `stream_kind = 4 (AssetChunk)` 流式传输，单帧不撑爆内存或 Safari Worker 堆。
- **在线会话 vs 离线信箱**：`flags.bit1 == 0` 使用在线协商的 `X25519 + BLAKE3` 会话密钥；`flags.bit1 == 1` 表示发往 `Sealed Offline Mailbox` 的 `X25519` 临时公钥 Sealed Box，密文前 32 字节携带发送方临时 `X25519` 公钥。

#### 核心 Rust 协议信封（`crates/cc-protocol/src/envelope.rs`）

```rust
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// 任何 Client（桌面原生 / iOS PWA / 离线信箱）发往 Host 的写操作指令信封
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ClientCommandEnvelope {
    /// UUIDv7 全局幂等键；Host 经 cmd_dedup_log 保证 Exactly-Once 执行
    pub client_cmd_id: Uuid,
    pub host_id: String,
    pub client_pubkey_hex: String,
    pub issued_at_ms: i64,
    pub command: ClientCommand,
    /// 对 (client_cmd_id || host_id || issued_at_ms || blake3(command)) 的 Ed25519 签名
    /// 在线 QUIC 通道可选省略，进入 Sealed Offline Mailbox 时强制必签
    #[serde(default)]
    pub ed25519_sig_hex: Option<String>,
}

/// Host 单调分配 (host_id, event_seq) 后广播并落库的统一事件信封
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub host_id: String,
    pub event_seq: u64,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    pub ts_ms: i64,
    #[serde(default)]
    pub causality_cmd_id: Option<Uuid>,
    pub event: DomainEvent,
}

/// 跨 Rust -> ClientBridge 唯一结构化错误契约（严禁裸抛 anyhow 堆栈，CS-09）
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: ErrorCode,
    #[serde(default)]
    pub host_id: Option<String>,
    #[serde(default)]
    pub harness: Option<HarnessKind>,
    pub summary: String,
    pub recovery: RecoveryAction,
}

/// 握手期交换的协议版本与宿主机能力位图（用于 minor 版本偏斜无感隐藏未支持入口，FD-6）
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct HostCapabilities {
    pub protocol_major: u8,
    pub protocol_minor: u8,
    pub supports_turn_rollback: bool,
    pub supports_remote_clone: bool,
    pub supports_rmcp_team: bool,
    pub supports_str0m_lan: bool,
}

/// 覆盖全部 34 切片的顶层客户端指令集（按领域子命令枚举，ts-rs 自动导出）
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientCommand {
    // M0: 配对、吊销与离线信箱撤回
    RevokeAuthorizedClient { client_pubkey_hex: String },
    RevokeOfflineCommand { target_cmd_id: Uuid },
    // M1: 体检设置、项目管理、任务、上下文/Turn 控制、审批、Diff 评论与交付回滚
    RunHostDoctor,
    UpdateHostSettings { patch_json: String },
    RegisterProject { repo_path: String, name: Option<String>, default_branch: Option<String> },
    CloneProject { repo_url: String, target_dir_name: Option<String> },
    CancelCloneProject { clone_job_id: String },
    CreateTask { project_id: String, title: String, work_mode: WorkMode, base_branch: Option<String>, triple: ExecutorTriple, permission_level: Option<PermissionLevel>, team_template_id: Option<String> },
    SendTurn { task_id: String, prompt: String, mentions: Vec<ContextMention>, asset_hashes: Vec<String>, #[serde(default)] expected_last_turn_seq: Option<u32> },
    SteerTurn { task_id: String, text: String, force_preempt: bool },
    InterruptTask { task_id: String },
    RollbackTurn { task_id: String, target_turn_seq: u32, strategy: RollbackStrategy },
    ResolveApproval { approval_id: String, decision: ApprovalResolution, updated_input_json: Option<String>, trust_prefix: Option<String> },
    RevokeSessionTrust { task_id: String, rule_id: Option<String> },
    AddDiffComment { task_id: String, rel_path: String, line_no: u32, side: DiffSide, body: String },
    SubmitDiffCommentsBatch { task_id: String, comment_ids: Vec<String> },
    DisposeTask { task_id: String, policy: DisposalPolicy },
    // M2-M5: 热切、外部接管、Goal 2.0、计划/团队、设计稿、Cron、归档与 Worktree GC
    SwitchExecutor { task_id: String, target: ExecutorTriple, channel_id: Option<String>, enable_safe_switchback: bool },
    TakeoverExternalSession { external_id: String, harness: HarnessKind },
    ReleaseExternalSession { task_id: String },
    ControlGoal { task_id: String, action: GoalControlAction },
    DecidePlan { plan_id: String, approved: bool, feedback: Option<String> },
    AdoptAsset { task_id: String, blake3_hex: String, adopt: bool },
    UpsertCronJob { job_json: String },
    TriggerCronNow { cron_id: String },
    SetTaskMute { task_id: String, muted_until_ms: Option<i64> },
    ArchiveTask { task_id: String, archive: bool },
    ExecuteWorktreeGc { task_ids: Vec<String>, force_dirty: bool },
}

/// 严格对应 domain-spec.md v2.0 §1.4 的 18 类归一化领域事件原语（所有扩展字段 #[serde(default)]）
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DomainEvent {
    TurnStarted { turn_seq: u32, role: RoleSlot, triple: ExecutorTriple },
    TurnCompleted { turn_seq: u32, token_in: u64, token_out: u64, context_usage_pct: f32, duration_ms: u64 },
    TurnFailed { turn_seq: u32, category: TurnErrorCategory, error: AppError, retryable: bool },
    TurnSteered { turn_seq: u32, mode: SteerMode, text: String },
    TurnRolledBack { target_turn_seq: u32, strategy: RollbackStrategy, restored_files: u32, kept_external_files: u32 },
    ThinkingDelta { text: String },
    ThinkingCompleted { summary_lines: u32, duration_ms: u64 },
    MessageDelta { text: String },
    MessageCompleted { full_text: String, tps: f32 },
    ToolCallStarted { call_id: String, category: ToolCategory, title: String, summary: String },
    ToolCallOutputDelta { call_id: String, chunk: String },
    ToolCallCompleted { call_id: String, ok: bool, duration_ms: u64, exit_code: Option<i32> },
    FileEdited { rel_path: String, additions: u32, deletions: u32 },
    ApprovalRequested {
        approval_id: String,
        risk: RiskLevel,
        tool_name: String,
        input_json: String,
        supports_updated_input: bool,
        #[serde(default)]
        session_trust_prefix: Option<String>,
        #[serde(default)]
        hibernated: bool,
    },
    ApprovalResolved { approval_id: String, decision: ApprovalResolution, decided_by: String },
    PlanSubmitted { plan_id: String, steps_json: String },
    PlanDecided { plan_id: String, approved: bool, feedback: Option<String> },
    QuotaUpdated { harness: HarnessKind, channel_id: String, usage_pct: f32, health: QuotaHealth, resets_at_ms: Option<i64> },
    HandoffPrepared { from: ExecutorTriple, authoritative_verbatim: bool, artifact_path: String },
    ExecutorSwitched { from_session_id: String, to_session_id: String, to: ExecutorTriple, lineage_count: u32 },
    GoalIterated { iteration: u32, verify_exit_code: Option<i32>, locked_ac_count: u32, total_ac_count: u32, rotated: bool },
    SupervisorNoted { trigger: SupervisorTrigger, note: String, escalated: bool },
    AssetProduced { blake3_hex: String, mime: String, width: u32, height: u32, role: RoleSlot, state: AssetState },
    ExternalSessionSynced { external_id: String, harness: HarnessKind, locked_by_external: bool, delta_items: u32 },
    OfflineCommandSkipped { client_cmd_id: Uuid, reason: OfflineSkipReason, restored_draft: Option<String> },
    ProjectCloneProgress { clone_job_id: String, repo_url: String, phase: String, percent: Option<u8>, finished_project_id: Option<String>, error: Option<AppError> },
    HostDoctorUpdated { tools_json: String, service_active: bool },
    TaskDisposed { policy: DisposalPolicy, pr_url: Option<String>, compare_url: Option<String>, conflict_files: Vec<String> },
}
```

### 2.2 宿主机 SSoT 与桌面副本 SQLite Schema（`crates/cc-db/migrations/0001_init.sql`）

以下 DDL 严格执行 `D2-06` 与 `SR-04` 实测铁律：**`event_log` 严禁挂载同步 `AFTER INSERT` FTS5 触发器**，由独立后台 `FtsIndexerWorker` 依据 `fts_index_state(last_indexed_seq)` 水位线批量写入 `events_fts`：

```sql
-- ============================================================================
-- Host SSoT Schema (运行于 bins/cc-daemon 本地 ~/.cc-agent-rs/host.db)
-- 初始化连接必设: PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
--                 PRAGMA foreign_keys=ON;  PRAGMA busy_timeout=5000;
-- ============================================================================

CREATE TABLE host_meta (
    host_id             TEXT PRIMARY KEY,          -- Ed25519 公钥指纹 (hex)
    alias               TEXT NOT NULL,
    os_kind             TEXT NOT NULL,             -- 'macos' | 'windows' | 'linux'
    managed_clone_root  TEXT NOT NULL,
    last_event_seq      INTEGER NOT NULL DEFAULT 0,
    updated_at_ms       INTEGER NOT NULL
);

CREATE TABLE authorized_clients (
    client_pubkey_hex   TEXT PRIMARY KEY,
    x25519_pubkey_hex   TEXT NOT NULL,
    device_alias        TEXT NOT NULL,
    client_form         TEXT NOT NULL,             -- 'desktop_native' | 'mobile_pwa'
    paired_at_ms        INTEGER NOT NULL,
    revoked_at_ms       INTEGER,                   -- 非 NULL 即吊销，立即拒连与拒收离线指令
    vapid_sub_json      TEXT                       -- 可选 iOS PWA PushSubscription JSON
);

-- 宿主机 SSoT 全局设置 (FD-7: relay_url, equivalence_groups, global_dnd_window, default_triple, global_safe_commands 等)
CREATE TABLE host_settings (
    key                 TEXT PRIMARY KEY,
    value_json          TEXT NOT NULL,
    updated_at_ms       INTEGER NOT NULL
);

-- 可复用 5 角色团队模板 (FD-5 / FD-7)
CREATE TABLE team_templates (
    template_id         TEXT PRIMARY KEY,
    name                TEXT NOT NULL,
    bindings_json       TEXT NOT NULL,
    is_builtin          INTEGER NOT NULL DEFAULT 0,
    updated_at_ms       INTEGER NOT NULL
);

CREATE TABLE projects (
    project_id          TEXT PRIMARY KEY,
    name                TEXT NOT NULL,
    repo_path           TEXT NOT NULL UNIQUE,      -- 经平台路径规范化后的绝对路径
    github_repo         TEXT,
    default_branch      TEXT NOT NULL DEFAULT 'main',
    safe_commands_json  TEXT NOT NULL DEFAULT '[]',
    deploy_command      TEXT,
    max_concurrent      INTEGER NOT NULL DEFAULT 3,
    fallback_chain_json TEXT NOT NULL DEFAULT '[]',
    created_at_ms       INTEGER NOT NULL
);

CREATE TABLE tasks (
    task_id                  TEXT PRIMARY KEY,
    project_id               TEXT NOT NULL REFERENCES projects(project_id),
    title                    TEXT NOT NULL,
    work_mode                TEXT NOT NULL,             -- 'worktree' | 'main_dir'
    branch_name              TEXT,
    base_branch              TEXT,
    worktree_path            TEXT,
    status                   TEXT NOT NULL,             -- 对应 domain-spec.md §1.3 TaskStatus
    last_turn_seq            INTEGER NOT NULL DEFAULT 0,-- 单调递增轮次号，用于 Turn 快照与离线信箱防过期校验 (FD-4 / FD-6)
    permission_level         TEXT NOT NULL DEFAULT 'supervised', -- 'read_only' | 'supervised' | 'full_auto'
    session_trust_rules_json TEXT NOT NULL DEFAULT '[]',-- 当前会话已授予的可撤销临时信任规则 (FD-3)
    team_template_json       TEXT,
    default_triple_json      TEXT NOT NULL,
    goal_contract_json       TEXT,
    disposal_policy          TEXT NOT NULL DEFAULT 'create_pr',
    muted_until_ms           INTEGER,                   -- 单任务静音到期时间，NULL=未静音，-1=永久静音 (B-07)
    archived_at_ms           INTEGER,                   -- 非 NULL 即已归档 (UC-16 / S-30)
    created_at_ms            INTEGER NOT NULL,
    updated_at_ms            INTEGER NOT NULL
);
CREATE INDEX idx_tasks_project_status ON tasks(project_id, status);
CREATE INDEX idx_tasks_archived ON tasks(archived_at_ms, updated_at_ms);

CREATE TABLE sessions (
    session_id          TEXT PRIMARY KEY,
    task_id             TEXT NOT NULL REFERENCES tasks(task_id),
    role_slot           TEXT NOT NULL,             -- 'orchestrator'|'designer'|'implementer'|'reviewer'|'supervisor'|custom
    session_kind        TEXT NOT NULL,             -- 'managed' | 'external_takeover'
    harness             TEXT NOT NULL,             -- 'codex' | 'claude' | 'agy' | 'droid'
    model_id            TEXT NOT NULL,
    effort_level        TEXT NOT NULL,
    channel_id          TEXT NOT NULL DEFAULT 'default',
    permission_level    TEXT NOT NULL,
    external_thread_id  TEXT,                      -- 底层 CLI resume / session/load 锚点
    context_usage_pct   REAL NOT NULL DEFAULT 0.0,
    lineage_bridge_json TEXT NOT NULL DEFAULT '{}',
    switched_from_id    TEXT REFERENCES sessions(session_id),
    switched_to_id      TEXT REFERENCES sessions(session_id),
    status              TEXT NOT NULL,
    updated_at_ms       INTEGER NOT NULL
);
CREATE INDEX idx_sessions_task_role ON sessions(task_id, role_slot);

CREATE TABLE approvals (
    approval_id          TEXT PRIMARY KEY,
    task_id              TEXT NOT NULL REFERENCES tasks(task_id),
    session_id           TEXT NOT NULL REFERENCES sessions(session_id),
    risk_level           TEXT NOT NULL,             -- 'low' | 'medium' | 'high' | 'critical'
    tool_name            TEXT NOT NULL,
    input_json           TEXT NOT NULL,
    supports_rewrite     INTEGER NOT NULL DEFAULT 0,
    session_trust_prefix TEXT,                      -- 允许本会话信任时展示的规范前缀，高危命令为 NULL (FD-3)
    hibernated           INTEGER NOT NULL DEFAULT 0,-- 超 30 分钟回收进程槽转温休眠标志 (FD-3)
    status               TEXT NOT NULL,             -- 'pending' | 'approved' | 'rejected' | 'expired'
    updated_input_json   TEXT,
    decided_by_client    TEXT,
    created_at_ms        INTEGER NOT NULL,
    resolved_at_ms       INTEGER
);
CREATE INDEX idx_approvals_pending ON approvals(status, created_at_ms);

-- Turn 级轻量 Git Tree 快照 (FD-4: 私有引用 refs/cc-agent/checkpoints/, 10 轮滑动窗口)
CREATE TABLE turn_checkpoints (
    task_id                  TEXT NOT NULL REFERENCES tasks(task_id),
    turn_seq                 INTEGER NOT NULL,
    pre_tree_oid             TEXT NOT NULL,
    post_tree_oid            TEXT,
    post_files_blake3_json   TEXT NOT NULL DEFAULT '{}',
    oversized_untracked_json TEXT NOT NULL DEFAULT '[]',
    user_prompt              TEXT NOT NULL,
    attachments_json         TEXT NOT NULL DEFAULT '[]',
    created_at_ms            INTEGER NOT NULL,
    PRIMARY KEY (task_id, turn_seq)
);

-- 任务多模态资产索引 (用户输入报错截图 & Codex 生图设计稿，按 BLAKE3 内容寻址)
CREATE TABLE task_assets (
    task_id             TEXT NOT NULL REFERENCES tasks(task_id),
    blake3_hex          TEXT NOT NULL,
    kind                TEXT NOT NULL,             -- 'user_input_image' | 'design_mockup'
    mime                TEXT NOT NULL,
    rel_path            TEXT NOT NULL,
    byte_len            INTEGER NOT NULL,
    width               INTEGER,
    height              INTEGER,
    state               TEXT NOT NULL DEFAULT 'ready', -- 'ready' | 'pending' | 'adopted' | 'rejected'
    created_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (task_id, blake3_hex)
);

-- Diff 行内审查评论 (支持按 taskId 暂存草稿与批量发回 Agent 修复，UC-07 / S-14)
CREATE TABLE diff_comments (
    comment_id          TEXT PRIMARY KEY,
    task_id             TEXT NOT NULL REFERENCES tasks(task_id),
    rel_path            TEXT NOT NULL,
    line_no             INTEGER NOT NULL,
    side                TEXT NOT NULL,             -- 'old' | 'new'
    body                TEXT NOT NULL,
    status              TEXT NOT NULL DEFAULT 'draft', -- 'draft' | 'submitted' | 'resolved'
    created_at_ms       INTEGER NOT NULL
);
CREATE INDEX idx_diff_comments_task ON diff_comments(task_id, status);

CREATE TABLE quota_snapshots (
    harness             TEXT NOT NULL,
    channel_id          TEXT NOT NULL,
    usage_pct           REAL NOT NULL,
    health              TEXT NOT NULL,             -- 'healthy' | 'warning' | 'exhausted'
    resets_at_ms        INTEGER,
    raw_meta_json       TEXT NOT NULL DEFAULT '{}',
    updated_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (harness, channel_id)
);

CREATE TABLE cron_jobs (
    cron_id             TEXT PRIMARY KEY,
    project_id          TEXT NOT NULL REFERENCES projects(project_id),
    schedule_expr       TEXT,                      -- 5 段 Cron 表达式 (NULL 表示一次性 run_at)
    run_at_ms           INTEGER,
    missed_policy       TEXT NOT NULL DEFAULT 'queue', -- 'queue' | 'skip' | 'run_once'
    max_runs            INTEGER,
    run_count           INTEGER NOT NULL DEFAULT 0,
    enabled             INTEGER NOT NULL DEFAULT 1,
    payload_json        TEXT NOT NULL,
    last_fired_at_ms    INTEGER,
    next_fire_at_ms     INTEGER
);

-- 客户端写指令幂等去重表 (防重放/断线重传重复创建任务或重复审批)
CREATE TABLE cmd_dedup_log (
    client_cmd_id       TEXT PRIMARY KEY,          -- UUIDv7
    client_pubkey_hex   TEXT NOT NULL,
    result_seq          INTEGER NOT NULL,
    applied_at_ms       INTEGER NOT NULL
);

-- 权威单调增量事件日志 (严禁挂载同步 AFTER INSERT FTS5 触发器!)
CREATE TABLE event_log (
    event_seq           INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id          TEXT,
    task_id             TEXT,
    session_id          TEXT,
    ts_ms               INTEGER NOT NULL,
    kind                TEXT NOT NULL,
    causality_cmd_id    TEXT,
    payload_rmp         BLOB NOT NULL,             -- 脱敏后的 named MessagePack
    searchable_text     TEXT                       -- 仅对需全文检索的终态事件填值(如 MessageCompleted)
);
CREATE INDEX idx_event_log_task_seq ON event_log(task_id, event_seq);

-- 异步 FTS5 索引水位线与 trigram 倒排表 (由后台 FtsIndexerWorker 批量追平)
CREATE TABLE fts_index_state (
    id                  INTEGER PRIMARY KEY CHECK (id = 1),
    last_indexed_seq    INTEGER NOT NULL DEFAULT 0
);
INSERT INTO fts_index_state(id, last_indexed_seq) VALUES (1, 0);

CREATE VIRTUAL TABLE events_fts USING fts5(
    searchable_text,
    content='event_log',
    content_rowid='event_seq',
    tokenize='trigram'
);
```

- **桌面客户端多主机投影副本（`~/.cc-agent-rs/client-replica.db`）**：
  - 所有表统一采用 `(host_id, entity_id)` 复合主键（`replica_hosts`、`replica_projects`、`replica_tasks`、`replica_approvals`、`replica_quotas`、`replica_assets`、`replica_events(host_id, event_seq)`），配 `sync_cursors(host_id TEXT PRIMARY KEY, last_event_seq INTEGER NOT NULL, last_synced_at_ms INTEGER NOT NULL)` 与本地异步 `replica_events_fts USING fts5(..., tokenize='trigram')`，保障跨 Win11/Mac 全局聚合零主键冲突与 `< 10 ms` 本地 `Cmd+K` 检索。
- **iOS 主屏幕 PWA 三表隔离 IndexedDB 契约（详见 [functional-details-spec.md](functional-details-spec.md) `FD-1`）**：
  - `pinned_vault`（`< 1 MiB` 永不淘汰：密钥对、已配对 Host、`hostId + taskId` 草稿/评论/滚动位、离线排队指令，调用 `navigator.storage.persist()`）、`hot_projection`（`<= 16 MiB` / `15,000` 条事件：全量摘要 + 待办 + 最近 20 任务最新 200 条事件，上滚按 `before_seq` 懒加载 100 条）、`asset_blobs`（`<= 32 MiB` 图片缓存），总水位 `48 MiB` 任务级 LRU 自动裁剪。

### 2.3 五大核心深模块 Rust Trait 冻结签名

```rust
// --- 1. L2 HostStore Seam (crates/cc-db/src/store.rs) ---
pub trait HostStore: Send + Sync + 'static {
    /// 单事务内完成: 校验 cmd_dedup_log 幂等 + 状态变更 + 追加 event_log 分配单调 event_seq
    fn commit_idempotent(
        &self,
        cmd_id: Uuid,
        client_pubkey: &str,
        mutation: HostMutation,
    ) -> impl Future<Output = Result<CommitOutcome, DbError>> + Send;

    /// 按单调游标批量读取增量事件（用于 Client 重连追平）
    fn replay_since(&self, since_seq: u64, limit: u32)
        -> impl Future<Output = Result<Vec<EventEnvelope>, DbError>> + Send;

    /// 全文检索: >= 3 字符走 FTS5 trigram，< 3 字符自动降级最近 5,000 条受控 LIKE
    fn search_events(&self, query: &str, task_id: Option<&str>, limit: u32)
        -> impl Future<Output = Result<Vec<SearchHit>, DbError>> + Send;
}

// --- 2. L1 HostTransport Seam (crates/cc-transport/src/lib.rs) ---
pub trait HostTransport: Send + Sync + 'static {
    /// 自动路由至 Tier-0 IPC / Tier-1 LAN / Tier-2 iroh QUIC / Tier-3 Relay WSS
    fn send_command(&self, env: ClientCommandEnvelope)
        -> impl Future<Output = Result<CommandAck, TransportError>> + Send;

    /// 订阅指定宿主机自 since_seq 起的连续事件流（切网/切层级对调用方透明）
    fn subscribe_events(&self, since_seq: u64)
        -> impl Future<Output = Result<EventStream, TransportError>> + Send;

    /// 订阅当前生效路由层级与实时 RTT 遥测（驱动界面连接状态徽标）
    fn watch_route_state(&self) -> tokio::sync::watch::Receiver<RouteState>;
}

// --- 3. L3 HarnessAdapter Seam (crates/cc-adapters/src/harness.rs) ---
pub trait HarnessAdapter: Send + Sync + 'static {
    fn kind(&self) -> HarnessKind;

    /// 探测本机 CLI 版本、可用模型与能力（Droid ACP 内部强制 >= 15s 超时预算）
    fn probe_capabilities(&self)
        -> impl Future<Output = Result<HarnessCapabilities, AdapterError>> + Send;

    /// 在隔离工作区执行单轮交互；内部管理子进程树回收、ACP/NDJSON/stream-json 解析与审批回调
    fn run_turn(
        &self,
        spec: TurnSpec,                    // 含 worktree_path, ExecutorTriple, PermissionLevel, images, mcp_socket
        sink: EventSink,                   // 归一化后的 15 类领域事件流
        approvals: ApprovalChannel,        // 支持 Allow { updated_input: Option<Value> } 原地改写
        cancel: CancellationToken,         // 触发时经 ProcessTreeGuard 原子强杀整棵孙进程树
    ) -> impl Future<Output = Result<TurnOutcome, AdapterError>> + Send;

    /// 提取权威 /handoff 原文（Verbatim 保留，严禁二次摘要）
    fn extract_authoritative_handoff(&self, session_anchor: &str, worktree: &Path)
        -> impl Future<Output = Result<Option<String>, AdapterError>> + Send;

    /// 采集本 Harness 各订阅 Channel 实时配额健康状态
    fn probe_quota(&self)
        -> impl Future<Output = Result<Vec<QuotaSample>, AdapterError>> + Send;
}

// --- 4. L3 ProcessTreeGuard Seam (crates/cc-adapters/src/process_guard.rs) ---
pub trait ProcessTreeGuard: Send + Sync {
    /// 将新拉起的 CLI / PTY 子进程绑定至 OS 原子回收域
    /// (Unix: process_group(0) + killpg; Win11: Win32 Job Object JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
    fn attach(&self, pid: u32) -> Result<(), GuardError>;

    /// 原子级收割整棵孙进程树，确保 0 残留且 Worktree 文件锁立即释放
    fn terminate_tree(&self) -> Result<(), GuardError>;
}

// --- 5. L3 CommandSafetyGuard Seam (crates/cc-adapters/src/safety_guard.rs) ---
pub trait CommandSafetyGuard: Send + Sync {
    /// 凌驾 full_auto 的纯确定性危险命令解析器
    /// 递归展开 sh -c / cmd /c / $(...) 与 PowerShell -EncodedCommand/-ec UTF-16LE Base64
    fn evaluate(&self, raw_command: &str) -> SafetyVerdict; // Allow | Block { rule_id, reason_code }
}
```

### 2.4 双态前端统一 `ClientBridge` TypeScript 接口（`apps/client/src/bridge/types.ts`）

桌面 `TauriBridge` 与 iOS 主屏幕 PWA `PwaWasmBridge` 实现完全一致的 TypeScript 接口，所有 DTO 均由 `crates/cc-protocol` 通过 `ts-rs 12.0.1` 自动导出至 `apps/client/src/bridge/generated/`：

```typescript
import type {
  ClientCommand,
  DiffViewport,
  EffectiveSettings,
  EventEnvelope,
  HostDoctorReport,
  HostSummary,
  SearchHit,
  SlashCommandItem,
  TaskDetail,
  WorkspaceFileMatch,
  WorktreeGcCandidate,
} from './generated';

export interface ClientBridge {
  readonly mode: 'desktop_tauri' | 'mobile_pwa';

  /** 多 Host 全局视图快照与环境体检/继承设置（离线零网秒开，直接读本地副本） */
  listHosts(): Promise<HostSummary[]>;
  getHostDoctor(hostId: string): Promise<HostDoctorReport>;
  getEffectiveSettings(hostId: string, projectId?: string, taskId?: string): Promise<EffectiveSettings>;
  getTaskDetail(hostId: string, taskId: string): Promise<TaskDetail>;

  /** 按 beforeSeq 向上分页懒加载更早历史（支撑 iOS 热窗口按需反查，FD-1） */
  fetchEventsBefore(hostId: string, taskId: string, beforeSeq: number, limit: number): Promise<EventEnvelope[]>;

  /** 幂等提交写指令（Bridge 自动生成 UUIDv7 client_cmd_id，离线时入 Sealed Offline Mailbox） */
  sendCommand(hostId: string, command: ClientCommand): Promise<{ clientCmdId: string; queuedOffline: boolean }>;

  /** 高吞吐增量事件订阅（桌面走 tauri::ipc::Channel，移动走 WASM Web Worker postMessage） */
  subscribeEvents(hostId: string | '*', onBatch: (events: EventEnvelope[]) => void): () => void;

  /** 日常上下文精准投喂：@文件/@目录 (<20ms 模糊检索)、/ 作用域技能列表与 256 KiB 分片图片上传 (FD-2) */
  searchWorkspaceFiles(hostId: string, taskId: string, query: string, limit?: number): Promise<WorkspaceFileMatch[]>;
  listSlashCommands(hostId: string, taskId: string): Promise<SlashCommandItem[]>;
  uploadAsset(
    hostId: string,
    taskId: string,
    file: Blob,
    mime: 'image/png' | 'image/jpeg' | 'image/webp',
    onProgress?: (pct: number) => void,
  ): Promise<{ blake3Hex: string; relPath: string }>;

  /** 两阶段视口优先万行 Diff 查询（Stage 1 立即返回 80 行高亮视口，Stage 2 后台流式补齐） */
  getDiffViewport(hostId: string, taskId: string, path: string, startLine: number, count: number): Promise<DiffViewport>;

  /** 零拷贝媒体资源 URL 解析（桌面返回 cc-asset://<blake3>，移动按需解密后返回 Blob URL） */
  resolveAssetUrl(hostId: string, blake3Hex: string): Promise<string>;

  /** 全局检索（桌面走本地 FTS5 <10ms；iOS 在线合并本地热缓存 + 宿主机 FTS5，离线查热缓存并标注，FD-1） */
  searchGlobal(query: string, hostId?: string): Promise<{ hits: SearchHit[]; offlinePartial: boolean }>;

  /** 外部专业 IDE 外跳与 Worktree 垃圾回收安全预览 (B-01 / B-07) */
  openInExternalIde(hostId: string, worktreePath: string, relPath?: string, lineNo?: number): Promise<void>;
  previewWorktreeGc(hostId: string): Promise<WorktreeGcCandidate[]>;

  /** PTY 终端双向通道（桌面低延迟直连，移动按需开启） */
  openPty(hostId: string, taskId: string, onData: (bytes: Uint8Array) => void): Promise<{
    write(data: Uint8Array): void;
    resize(cols: number, rows: number): void;
    close(): void;
  }>;
}
```

---

## 三、 六阶段垂直切片研发路线图（`M0` ~ `M5`）与可运行验收门禁

每个里程碑都是 **垂直贯通「宿主机 → 传输/中继 → 客户端 UI」的可运行切片**，且在 `M0` 与 `M1` 优先清零 Phase 2 遗留的 4 项跨机/真机补测项（`⏳`），确保风险前置清零。

> **施工细化铁律**：实际开发不得以整块 `M0`–`M5` 粗粒度推进，必须按基于 [主流场景与边界契约](scenarios-and-boundaries.md)（`UC-01`–`UC-16` / `B-01`–`B-07`）拆解的 **34 张场景驱动原子微切片（`S-01` ~ `S-34`）**（见 [docs/specs/INDEX.md](specs/INDEX.md)）逐张填写 [五维穷举微规格卡](specs/_TEMPLATE.md) 并通过 [CODING_STANDARDS.md](../CODING_STANDARDS.md) 双轴独立 `/review` 门禁后方可推进下一张切片（`M0` 排头兵样板见 [S-01](specs/S-01-design-system-primitives.md)）。

```mermaid
flowchart LR
    M0["M0 骨架、设计原语与四级 E2EE 通信底座"] --> M1["M1 单机深度编码闭环与 Win11 进程树对等"]
    M1 --> M2["M2 四大 Harness 全满贯与无损额度热切"]
    M2 --> M3["M3 Goal 2.0、5 角色本地 rmcp 与零 Key 生图"]
    M3 --> M4["M4 多宿主机聚合、str0m 局域网与原生精修"]
    M4 --> M5["M5 双轨影子压测、安全审计与 v1 切流"]
```

### `M0` — 骨架贯通、设计系统原语与四级零知识通信底座（Foundation & E2EE Slice）
- **核心目标**：拉起 11 包 Workspace、先落地 `D2-11` 设计系统原语库，并用 `MockHarness` 打通「桌面 Tauri + iOS 主屏幕 PWA ⇄ `cc-relay` ⇄ `cc-daemon`」端到端配对、断网续传、离线密文信箱与 VAPID 唤醒。
- **关键交付物**：
  - 根 Workspace `Cargo.toml`（锁定 2026 零 `cmake` 依赖）、`.cargo/config.toml`（`sccache`）、`deny.toml`、四端 GitHub Actions 骨架；
  - `cc-protocol`（36B 线缆帧 + `ts-rs 12.0.1` 自动导出流水线）+ `cc-crypto`（`Ed25519`/`X25519`/SAS 二维码配对 + `SecretRedactor`）；
  - `cc-db`（`0001_init.sql` Host SSoT + Client 副本 + 单写 Actor + 异步 `FtsIndexerWorker`）；
  - `cc-transport`（Tier-0 UDS/NamedPipe + `iroh 1.7.0` + E2EE Binary WSS）+ `bins/cc-relay`（`x86_64-unknown-linux-musl` 静态编译 + `redb 5.0` `8 MiB` 信箱 + `web-push 0.11` VAPID + 静态 PWA 托管）；
  - `crates/cc-client-wasm`（Web Worker 封装）+ `apps/client/src/design-system/`（三层 `tokens.css`、Dark/Light 主题切换、`primitives/` 受控原语、中文 IME 双重组字 Composer 与双态 `ClientBridge`）。
- **闭环跨机补测项**：
  - ✅ 补测 **`SR-02`（VPS 实测）**：独立 `cc-relay` 静态 `musl` 二进制部署至海外 VPS 灰云 IP，实测空载 `< 15 MB`、10 路活跃流 RSS `< 30 MB`、国内 5G ⇄ 家宽 `iroh` P2P 穿透率与禁 UDP `< 2 s` 回退 TCP 443 WSS；
  - ✅ 补测 **`SR-03` & `SR-11`（iPhone 主屏幕真机）**：真机 Safari 加载 `cc-client-wasm`（`gzip < 400 KB`），验证 `navigator.storage.persist()`、连续 20 次锁屏/Wi-Fi⇄5G 切网 `< 300 ms` `since_seq` 追平、离线信箱派单与 APNs/VAPID 真实锁屏推送送达。
- **硬性 DoD 门禁**：`cc-relay` 零明文审计通过；断 VPS 后同机/同局域网 `MockHarness` 对话 100% 正常；`D2-11` CSS Token 零硬编码色值门禁与中文字 IME 选词测试全绿。

### `M1` — 单宿主机深度编码闭环、Win11 进程树零残留与视口级万行 Diff（Deep Coding & Win11 Parity Slice）
- **核心目标**：接入首批两个真实生产 `Harness`（Claude Code + Antigravity），交付完整 Worktree 隔离编码、审批原地改写、万行 Diff 审阅、PTY 终端与 **Windows 11 一等公民对等能力**。
- **关键交付物**：
  - `cc-engine` 基础版：`Task` 状态机、`worktree` vs `main_dir` 同目录并发写互斥守卫、`.agents/task/` 布局、`DisposalPolicy`（`create_pr` / `merge` / `keep_worktree`）；
  - `cc-adapters` 首批生产驱动：`ClaudeAdapter`（`stream-json` 双向管道 + `updatedInput` 审批原地改写 + `> 4 MiB` 超大单行防 OOM 截断）、`AgyAcpAdapter`（`agent-client-protocol-schema 1.26.0` + `_meta` 透传）；
  - `ProcessTreeGuard` 双平台落地（macOS `process_group(0)` + `killpg`；Windows 11 `Win32JobObjectGuard` `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`）+ `portable-pty` 拆线程读写/resize + `windows-service` 登录用户态安装器与 macOS `launchd` plist + `keepawake`；
  - `CommandSafetyGuard`（30+ 危险向量 + PowerShell UTF-16LE Base64 解码硬拦截，凌驾 `full_auto`）；
  - `WorkspaceInspector`（`notify` 脏路径缓存 + `ignore::WalkParallel` + `BLAKE3` + `imara-diff 0.2.0`）+ `cc-client-core` 启动后台预热 `SyntaxSet` 与两阶段视口优先万行 Diff（首屏 `< 20 ms`）；
  - 桌面端三栏工作台 + 无气泡结构化工程流（思考/只读工具自动微胶囊折叠）+ Diff 行内审阅 + `xterm.js`；iOS PWA 审批队列与 Diff 审阅视图。
- **闭环跨机补测项 & 黄金场景**：
  - ✅ 补测 **`SR-07`（Win11 真机）**：验证登录用户态 `windows-service` 继承 `%USERPROFILE%` 四大 CLI 凭据、`pwsh → node → cargo` 三层子进程强杀后孙进程残留 `0` 且 Worktree 立即删除；
  - ✅ 补测 **`SR-10`（Tauri v2 满帧）**：桌面 Tauri WebView 60fps 持续 PTY 刷屏 + 万行 Diff 滚动长任务 `> 16 ms` 次数为 `0`，空闲 RSS `< 80 MB`；
  - ✅ 通过黄金场景 **`GAS-04`**（Win11 一等公民安全护栏、服务态凭据与孙进程零残留）。

### `M2` — 四大 Harness 全满贯、等价模型组额度治理与无损热切换（Quad-Harness & Hot-Switch Slice）
- **核心目标**：补齐 Codex 与 Factory Droid 驱动，落地护城河一（等价模型互通组、防假限流、权威 Verbatim `/handoff`、多跳 `Lineage Bridge`、`Safe Point` 自动切回）与外部会话无冲突接管。
- **关键交付物**：
  - `CodexAdapter`（`codex app-server` NDJSON 双向审批 + 实时 `account/rateLimits/updated` 采集）；
  - `DroidAcpAdapter`（`droid exec --output-format acp` 强制 `>= 15 s` 握手超时预算 + `Booting Harness...` 细粒度阶段反馈 + 多订阅 `Channel` 双池独立额度与零交接池内直切）；
  - 额度治理与热切引擎：`Equivalence Group`（默认 `opus-5.5` 跨 Claude/Droid/AGY）与项目 `Fallback Chain` 分离解析、三级健康态（`< 80%` / `>= 80%` / `100%`）、`Shared Quota Guard` 低优角色自动降频、`rate_limit_exhausted` vs 瞬时网络/5xx 精准分类器；
  - 无损热切闭环：安全暂停 → Worktree `BLAKE3` Preflight → Verbatim 权威 `/handoff`（源不可用时自动合成）→ 跨跳 `Lineage Bridge` 累积 → 同 Worktree 新建干净会话 → `Safe Point` 额度恢复自动切回；
  - `External Session` 引擎：本地四大 CLI 目录增量发现、强类型零拷贝 `Cow<str>` 日志解析脱敏（`> 300 MiB/s`）、活跃进程/文件锁冲突守卫（有锁强制只读）、接管与释放回原终端增量追平（`syncReleasedTaskDelta`）。
- **硬性 DoD 门禁**：
  - ✅ 通过黄金场景 **`GAS-02`**（`opus-5.5` 真实限流无损热切与安全点切回，多跳后 MCP/Skill 血统 0 丢失、假限流 0 误切）。

### `M3` — Goal Mode 2.0 自主棘轮、五角色本地 `rmcp` 与零 Key 多模态设计链路（Autonomous Loops & Team Slice）
- **核心目标**：在宿主机单进程内完整闭环护城河二、三、四与本地定时调度，彻底做到断外网/停 VPS 仍可自主跑通复杂工程任务。
- **关键交付物**：
  - **Goal Engine 2.0**：`GoalContract` 六大控制原语（`arm`/`update`/`pause`/`resume`/`stop`/`verify_now`）、`Acceptance Ratchet` 不可删改锁校验、宿主机独立 `Verify Gate` 命令验收、安全点 `context_usage_pct >= 75%` 自动 `/handoff` 窗口轮转与连续空转熔断；
  - **本地零绕路 `rmcp 3.16.0` MCP Server**：内置 9 大编排与监督工具（`submit_plan`、`dispatch`、`generate_image`、`get_task_status`、`read_artifact`/`write_artifact`、`propose_agents_md_sync`、`record_supervisor_note`、`request_changes`、`escalate_to_user`），通过 `cc-daemon mcp-stdio --task <id>` 按连接强绑定 `(task_id, role_slot)` 作用域（P99 `< 1 ms`，跨任务越权 `100%` 拒绝）；
  - **5 角色 `Team Template` 与 `Stateless Wakeup`**：`Orchestrator` / `Designer` / `Implementer` / `Reviewer (read_only)` / `Supervisor (read_only)` 解耦绑定，空闲期零子进程驻留；监督者三触发器（事件驱动 / 15 分钟增量巡检 / 20 分钟卡死看门狗）+ `(task_id, role_slot)` Single-Flight 合并锁；
  - **零 API Key 多模态设计稿链路**：`generate_image` 驱动 Codex 订阅捕获 `ImageGenerationThreadItem` → `BLAKE3` 落盘 `.agents/task/assets/<hash>.png` → 桌面 `cc-asset://` & 移动 PWA 预览点击「采用」→ 下游 `agy`/`droid` 经 ACP `image` 内容块原生读图实施；
  - **宿主机本地 `croner` 调度器**：支持 5 段 Cron / 一次性 `run_at` / `max_runs` 及关机错过补偿策略（`queue` 合并补跑 1 次 / `skip` / `run_once`）。
- **硬性 DoD 门禁**：
  - ✅ 通过黄金场景 **`GAS-01`**（停 VPS + 断外网本地/局域网 Goal 2.0 闭环）；
  - ✅ 通过黄金场景 **`GAS-03`**（5 角色协作 + 零 Key 生图 + iOS PWA 推送确认计划、采用设计稿、审 Diff 一键建 PR）。

### `M4` — 多宿主机全局聚合、局域网 `str0m` 直连升级与双端原生质感精修（Multi-Host & Native Polish Slice）
- **核心目标**：兑现 `DG-3` 跨 Win11 + Mac 多宿主机全局掌控能力与 `D2-11` 极致双端原生体验。
- **关键交付物**：
  - `cc-client-core` & `cc-client-wasm` 多 Host 并发连接池、统一收件箱（跨机待审批/计划/设计稿采用置顶）、跨机看板、全局额度总览与 `Cmd+K` 全局命令面板 + 异步 `trigram` FTS5 毫秒检索（`< 10 ms`）；
  - iOS 主屏幕 PWA 家庭 Wi-Fi 下自动触发 **`str0m 0.26.0` WebRTC DataChannel 局域网直连升级**（失败无感维持 E2EE Binary WSS），叠加 WebAuthn / Face ID 本地解锁门禁；
  - 桌面端原生融合：macOS Vibrancy / Windows 11 Mica 材质侧栏、系统托盘实时待审批徽标、`tauri-plugin-global-shortcut` 全局悬浮快捷审批窗；
  - 完整 Playwright 双视口自动化 UI 回归集（桌面 `1440×900` + iOS Safari `390×844`，校验暗/亮双主题对比度、触控热区 `>= 44×44px`、输入框 `>= 16px`、零横向溢出与中文 IME 选词零误发）。
- **硬性 DoD 门禁**：双宿主机同时在线压测 0 脑裂、缓存视图切换 `< 2 ms`、Playwright 双视口与无障碍回归 100% 全绿。

### `M5` — 双轨影子运行、对抗性安全审计与 v1 → v2 零停机切流（Shadow Burn-in & Cutover Slice）
- **核心目标**：以现役 v1 为安全兜底，连续 7 天用 v2 承担真实日常多仓库工程开发，完成安全审计后零风险停用 v1。
- **关键交付物**：
  - 7 天双轨影子运行遥测报告（统计真实 VPS 峰值 RSS、P2P 直连占比、客户端长任务数、故障恢复时间）；
  - 对抗性安全回归套件：E2EE 帧篡改/重放测试、离线信箱超 `8 MiB` 洪水攻击、吊销 `AuthorizedClient` 立即断流、`read_artifact` 路径穿越拦截、`rmcp` 跨任务越权与 30+ 混淆危险命令全覆盖；
  - 可选只读配置迁移工具（仅读取旧项目路径与 `safe_commands` 列表导入 `~/.cc-agent-rs/`，绝不修改旧 `~/.cc-agent/`）；
  - 全量 `GAS-01` ~ `GAS-04` 最终签署与 v1 停机退役清单。

---

## 四、 多 Worktree 并行开发组织与编译防爆仓规范

为支持在正式编码期同时开启 3–5 个隔离 Git Worktree 并行开发不同模块而不爆磁盘，仓库根目录将在 `M0` 落地统一 `.cargo/config.toml`：

```toml
# <repo-root>/.cargo/config.toml (M0 落地模板)
[build]
rustc-wrapper = "sccache"        # 多 Worktree 共享编译缓存，避免每个 Worktree 重复编译 500+ 依赖

[env]
TS_RS_EXPORT_DIR = { value = "apps/client/src/bridge/generated", relative = true }
TS_RS_LARGE_INT = "number"       # 或按需保留 bigint 策略，全仓统一

[target.x86_64-unknown-linux-musl]
linker = "rust-lld"
```

### 里程碑内并行 Agent 切分指南（零合并冲突 Seam 划分）
凭借清晰的 11 包 DAG，每个里程碑内部均可拆分为互不踩踏文件的并行轨道：
- **轨道 1（协议与存储）**：独占 `crates/cc-protocol`、`crates/cc-crypto`、`crates/cc-db`；
- **轨道 2（传输与中继）**：独占 `crates/cc-transport`、`bins/cc-relay`、`crates/cc-client-wasm`；
- **轨道 3（宿主机引擎与 CLI 适配）**：独占 `crates/cc-adapters`、`crates/cc-engine`、`bins/cc-daemon`；
- **轨道 4（双态前端与桌面壳）**：独占 `crates/cc-client-core`、`apps/client`（基于已冻结的 `bridge/generated/` 契约与 `PlaywrightFixtureBridge` 独立开发验收，无需等待宿主机实现完成）。

---

## 五、 四端 CI/CD 矩阵与硬性质量门禁

GitHub Actions 每次 PR 与 `main` 推送强制执行四条并行流水线，任一红灯禁止合入：

| CI 流水线（Runner） | 构建与验证内容 | 硬性阻断门禁 |
|---|---|---|
| **`linux-relay-audit`**（`ubuntu-latest`） | 静态交叉编译 `bins/cc-relay`（`x86_64-unknown-linux-musl`）+ 全纯 Rust 单元测试 | `cargo clippy --workspace --all-targets -- -D warnings` 零告警；`cargo nextest run` 全绿；`cargo deny check` 0 高危 `RUSTSEC` 漏洞 |
| **`macos-daemon-desktop`**（`macos-latest`） | 编译 `cc-daemon` + `cc-client-core` + 桌面 Tauri 包；跑 `SR-04` 并发 WAL、`SR-07-Mac` `killpg`、`SR-09` `rmcp` 并发隔离测试 | 零告警、零孙进程残留、零 `SQLITE_BUSY`、100% 跨任务隔离 |
| **`windows-11-parity`**（`windows-latest`） | 编译 Windows 版 `cc-daemon` + 桌面 Tauri；实跑 ConPTY 拆线程压测、`Win32JobObjectGuard` 孙进程强杀、30+ PowerShell `-EncodedCommand` 护栏与 UNC 路径归一化测试 | 孙进程残留 `0`、Worktree 目录可立即删除、护栏 `100%` 拦截且 `0%` 误报 |
| **`wasm-pwa-ui-gate`**（`ubuntu-latest`） | 编译 `crates/cc-client-wasm`（`wasm32-unknown-unknown --release`）+ `apps/client` 构建 + `tsc --noEmit` + Playwright 桌面/iOS 双视口回归 | `cc-client-wasm` `gzip -9 < 400 KB`；`ts-rs` 生成产物零漂移（`git diff --exit-code`）；`D2-11` 零硬编码色值/裸 `outline-none`/无标签图标按钮；Playwright 溢出/热区/IME 测试 100% 通过 |

---

## 六、 v1 ↔ v2 零干扰双轨并存与切流核对表

### 6.1 物理与逻辑全维度隔离边界（对应 `D2-01`）

| 隔离维度 | 现役 v1（只读不动） | 全新 v2（`cc-agent-rs`） |
|---|---|---|
| 代码仓库与目录 | 原 v1 独立目录 | `/Users/gordon/githome/cc-agent-rs` |
| 宿主机数据与配置根 | `~/.cc-agent/` | **`~/.cc-agent-rs/`**（`host.db`、`client-replica.db`、密钥、配置） |
| macOS LaunchAgent | 旧标识 | **`com.ccagent.rs.daemon`** |
| Windows Service | 旧标识 | **`CCAgentRsDaemon`** |
| 本机 Tier-0 IPC 路径 | 旧路径 | macOS/Linux: **`~/.cc-agent-rs/daemon.sock`**；Win11: **`\\.\pipe\cc-agent-rs`** |
| VPS 中继子域名与端口 | 原云端域名（橙云） | 独立子域名 **`relay.<domain>`（强制 DNS-Only 灰云）**，UDP/TCP 443 |

### 6.2 v1 退役与正式切流签收门禁（`M5` 出口条件）
- [ ] 四条黄金验收场景 **`GAS-01`、`GAS-02`、`GAS-03`、`GAS-04`** 在真实 Mac + Win11 + iPhone + 海外廉价 VPS 环境中全部端到端跑通；
- [ ] `cc-relay` 在 `1C / 512 MB` VPS 连续 7 天稳定运行，10 路活跃流峰值 RSS `< 30 MB`、零外部数据库进程、公网中继流量较 v1 削减 `>= 85%`；
- [ ] 桌面 Tauri 客户端空闲 RSS `< 80 MB`、已缓存项目切换 `< 2 ms`、10 万条本地检索 `< 10 ms`；iOS 主屏幕 PWA 锁屏唤起追平 `< 300 ms` 且 VAPID 唤醒 100% 抵达；
- [ ] 连续 7 天日常研发使用零状态脑裂、零孤儿孙进程锁目录、零密钥脱敏泄漏事件，正式停用旧版 VPS PostgreSQL 与 Node.js 后端。
