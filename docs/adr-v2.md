# CC-AGENT-RS 架构决策记录基线（ADR v2.0）

- **文档版本**：v2.0
- **锁定日期**：2026-12-21
- **状态**：`✅ DG-1 ~ DG-4 已由用户拍板锁定`（后续由 Phase 2 `SR-01`–`SR-11` 实测数据按需微调细节参数）
- **关联文档**：[research-plan.md](research-plan.md) ｜ 上游调研：[Rust项目重写调研](conversation://d92179ef-a0b7-4fbe-b41d-145c220d7906)

---

## 一、 四大架构分叉点拍板总表（`DG-1` ~ `DG-4`）

| 门禁编号 | 决策主题 | 锁定结论 | 状态 | 核心决策理由 |
|---|---|---|---|---|
| **`DG-1`** | 客户端 UI 载体与前端策略 | **Tauri v2 + 全新模块化 React 19 / TypeScript**（纯本地优先 Rust IPC/Bridge 数据层，保留三栏工作台/移动收件箱核心交互范式并升级原生质感，杜绝旧云端耦合数据层迁入） | ✅ 已锁定 | 桌面端与移动端 100% 共享 React 19 UI、无痛承载 `xterm.js` / Mermaid / 完美中文 IME，同时借 Rust 原生内核彻底根治卡顿与延迟 |
| **`DG-2`** | iOS 移动端交付与签名路线 | **桌面原生（Tauri v2：macOS + Windows 11）+ 移动端先走轻量 E2EE Web PWA**（暂不走 Apple 99 美元/年开发者签名，先通过薄中继静态托管端到端加密 PWA + VAPID `web-push`，并保留未来一键编译 Tauri v2 原生 iOS 的接口兼容） | ✅ 已锁定 | 零年费与零 7 天重签摩擦即可在 iPhone 主屏幕运行完整收件箱、审批、审 Diff 与免费 VAPID 推送，同时借 Rust WASM Web Worker 保障零知识端到端加密与主线程流畅度 |
| **`DG-3`** | 多宿主机协同与编排边界 | **客户端多主机全局聚合 + 单任务单宿主机内闭环**（客户端统一汇总 Win11 / Mac 收件箱、看板与额度，单个 Task 的 Worktree 与五角色子会话固定在同一台宿主机 `cc-daemon` 执行） | ✅ 已锁定 | 既实现跨 Win11/Mac 全局掌控，又彻底避免跨机实时同步 Git Worktree 磁盘文件带来的复杂度与脑裂隐患 |
| **`DG-4`** | VPS 薄中继存储与 Cron 归属 | **零外部数据库 + 微型密文离线信箱**：Cron 100% 下沉宿主机 `cc-daemon`；`cc-relay` 仅用嵌入式 `redb` 暂存配额受限的离线密文指令（宿主机上线签名 ACK 即焚）+ 无明文 VAPID 推送唤醒信令 | ✅ 已锁定 | 彻底砍掉 VPS PostgreSQL 与业务状态机，将 VPS 压至 `< 30 MB` 静态单二进制且 100% 零业务明文，同时保障宿主机休眠期间手机仍可安全派单排队 |

---

## 二、 锁定态全系统端到端架构拓扑

```mermaid
flowchart LR
    subgraph Desktop["桌面原生客户端 (Tauri v2: macOS / Win11)"]
        DUI["React 19 统一视图层 (三栏工作台 / Diff / xterm.js)"]
        DBridge["TauriBridge (tauri::ipc::Channel + specta)"]
        DCore["cc-client-core (rusqlite WAL+FTS5 / rayon / cc-asset://)"]
        DUI <--> DBridge
        DBridge <--> DCore
    end

    subgraph Mobile["移动端客户端 (iOS 主屏幕轻量 E2EE PWA)"]
        MUI["React 19 统一视图层 (移动端收件箱 / 审批 / 审 Diff)"]
        MBridge["PwaWasmBridge (Web Worker RPC)"]
        MWasm["cc-client-wasm (ChaCha20-Poly1305 / zstd / 脱敏) + OPFS/IndexedDB"]
        MUI <--> MBridge
        MBridge <--> MWasm
    end

    subgraph Relay["VPS 超薄无数据库薄中继 (bins/cc-relay, 静态 musl < 30MB)"]
        RPWA["静态压缩 PWA 托管 + E2EE Binary WSS 盲转发管道"]
        RIroh["私有鉴权 iroh-relay (QAD 打洞信令 + 对称 NAT 密文转发)"]
        RBox["redb 微型密文离线信箱 (配额上限 8MiB + ACK 即焚)"]
        RPush["VAPID web-push 网关 (无明文唤醒信令)"]
    end

    subgraph Hosts["宿主机集群 (bins/cc-daemon: Win11 Service / macOS launchd)"]
        HEngine["cc-engine (Tokio Actor / Goal 2.0 / Quota 热切 / 5 角色+监督者 / rmcp 本地 MCP / Cron)"]
        HAdapters["cc-adapters (ACP crate / Codex RPC / Claude stream-json / ConPTY+JobObject / Git+imara-diff)"]
        HDB["cc-db 主库 SSoT (rusqlite 单写 Actor + 单调 event_seq)"]
        HEngine --> HAdapters
        HEngine --> HDB
    end

    DCore <==>|"1. Local IPC / LAN mDNS / iroh QUIC P2P 直连 (0 VPS 带宽)"| HEngine
    DCore -.->|"2. 仅打洞握手 / 10% 对称 NAT 密文回退 / 离线指令"| RIroh
    MWasm <==>|"A. 基线: E2EE Binary WSS 盲转发 (0 明文)"| RPWA
    MWasm -.->|"B. 可选增强: str0m WebRTC DataChannel 局域网直连"| HEngine
    RPWA <--> HEngine
    RIroh <--> HEngine
    RBox <--> HEngine
    RPush -.->|"VAPID 唤醒推送"| Mobile
```

---

## 三、 十项正式架构决策明细（`D2-01` ~ `D2-10`）

### `D2-01` 独立仓库与 v1 / v2 零干扰双轨共存
- **决策结论**：以独立仓库 `cc-agent-rs` 构建全新 Rust Workspace，与现役 v1 彻底隔离并支持双轨长期共存。
- **技术约束与细节**：
  - 全新本地数据与配置目录：`~/.cc-agent-rs/`（不触碰旧版 `~/.cc-agent/`）；
  - 全新系统服务标识：macOS LaunchAgent `com.ccagent.rs.daemon`、Windows Service `CCAgentRsDaemon`；
  - 全新本机 IPC 路径（`~/.cc-agent-rs/daemon.sock` / `\\.\pipe\cc-agent-rs`）与独立 VPS 中继子域名/端口。
- **规避风险**：杜绝重写周期中断现役生产工作流，允许直接用稳定运行的 v1 多 Agent 全速并行开发 v2，待真机对比全面超越后再一键切流停用 v1。

### `D2-02` 三节点职责翻转与 VPS 零数据库铁律（对应 `DG-4`）
- **决策结论**：彻底移除 VPS 上的 PostgreSQL 16、Node.js 控制面与全部有状态业务编排，将 `cc-relay` 收敛为纯 Rust 静态单二进制。
- **技术约束与细节**：
  - 编译目标：`x86_64-unknown-linux-musl` 静态链接单文件，目标常驻内存空载 `< 15 MB`、10 路活跃流 `< 30 MB`；
  - 严格限定四项极简职责：① 静态压缩托管 iOS E2EE PWA 资源（零 SSR、零后端业务 API）；② 私有鉴权 `iroh-relay`（`EndpointId` 白名单或预共享 Token，防公网白嫖）；③ E2EE 二进制 WSS 盲转发管道 + `redb` 微型密文离线信箱（单设备配额上限 `8 MiB` + TTL 自动清理 + 宿主机签名 ACK 即焚）；④ VAPID `web-push` 网关（强制 `web-push >= 0.10.3` / `0.11.x` 规避 `RUSTSEC-2025-0015` DoS 漏洞）。
- **规避风险**：消除 90%–98% 的 VPS CPU/内存/磁盘 IOPS 消耗与数据库运维包袱，使 `1C / 256–512 MB` 最廉价 VPS 即可稳定常年运行。

### `D2-03` 统一 React 19 UI +「桌面 Tauri v2 / 移动 E2EE Web PWA」双态交付（对应 `DG-1`, `DG-2`）
- **决策结论**：`apps/client` 维护一套模块化 React 19 + TypeScript 界面，保留三栏桌面工作台与移动收件箱核心交互范式，通过单一 `ClientBridge` 接口同时编译输出桌面原生应用与 iOS 主屏幕 E2EE PWA。
- **技术约束与细节**：
  - **桌面态（`TauriBridge` — macOS / Windows 11）**：通过 `tauri::ipc::Channel<T>` 与 `tauri-specta` 直连原生 `cc-client-core`；启用 `window-vibrancy` 原生材质窗体、系统托盘实时待审批角标、`tauri-plugin-global-shortcut` 全局呼出快捷键与 `cc-asset://` 异步零拷贝媒体协议。
  - **移动态（`PwaWasmBridge` — iOS 主屏幕 PWA）**：免除 Apple 99 美元/年开发者签名；在独立 Web Worker 内运行由 Rust 编译的 **`crates/cc-client-wasm`**，将 `ChaCha20-Poly1305` 加解密、`zstd` 解压、正则脱敏与增量事件归约移出 Safari UI 主线程；按需在未来启用付费开发者账号时，无需重写 UI 即可直接套入 Tauri v2 原生 iOS 壳并切换至 `TauriBridge`。
- **规避风险**：彻底抛弃旧云端轮询/重连耦合代码，同时避免为了省签名费而维护两套分裂的前端代码库。

### `D2-04` 分端智能传输架构与灰云部署约束
- **决策结论**：桌面端与移动端按运行环境能力采用差异化最优传输栈，共享同一套宿主机端到端加密协议帧。
- **技术约束与细节**：
  - **桌面客户端（`cc-transport`）**：四级自动路由 `Tier-0 Local IPC (0 ms)` → `Tier-1 LAN mDNS QUIC (1–3 ms)` → `Tier-2 iroh WAN QUIC P2P 打洞 (≈ 85%–90% 流量不经 VPS)` → `Tier-3 cc-relay UDP/TCP 443 密文回退`。
  - **iOS E2EE PWA**：
    - **稳定基线**：经 `cc-relay` 的 **E2EE Binary WebSocket 多路复用盲管道**（`wss://relay.<domain>/ws/e2ee`），VPS 仅按路由头转发不透明密文二进制帧，零解密、零 JSON 解析；
    - **局域网/直连增强（`SR-03` 验证）**：评估在 `cc-daemon` 内嵌纯 Rust Sans-I/O **`str0m` WebRTC DataChannel**，经 E2EE WSS 通道交换加密 SDP 与局域网 ICE Host Candidate，在 iOS Safari HTTPS 安全上下文内合法免自签名证书告警建立局域网 UDP 直连（`1–3 ms`，零 VPS 带宽）。
  - **DNS 部署铁律**：`relay.<domain>` 必须设为 **DNS-Only（灰云直连 VPS 公网 IP）**，由 `cc-relay` 自动管理 ACME TLS 443 证书，严禁开启 Cloudflare 橙云代理阻断 UDP QUIC 打洞流量。
- **规避风险**：桌面高频编程/PTY/大 Diff 流量 90%–100% 绕开 VPS，移动端兼顾任何公网环境 100% 可达性与家庭 Wi-Fi 下的低延迟升级潜力。

### `D2-05` 零信任公钥身份、免账号配对与双层 E2EE
- **决策结论**：彻底废除云端用户账号表、密码与服务端 Session Cookie，采用设备公钥身份与端到端信封加密。
- **技术约束与细节**：
  - 每台宿主机、桌面客户端、iOS 主屏幕 PWA 均在本地生成 `Ed25519` 身份密钥对与静态 `X25519` 加密密钥对（桌面存 OS Keychain / Windows DPAPI；iOS PWA 存持久化 IndexedDB 并支持本地 WebAuthn / Face ID 门禁解锁）；
  - **配对流程**：桌面端或宿主机终端展示一次性配对二维码 / 短配对码（含短指纹 SAS 核验防中间人），新客户端扫描后直接与 `cc-daemon` 交换公钥并在宿主机本地 SQLite `authorized_clients` 表中登记授权；吊销设备时 `cc-daemon` 立即剔除公钥并通知 `cc-relay` 断开路由；
  - **双层加密**：在线双向流走会话密钥 AEAD（`ChaCha20-Poly1305` / QUIC TLS 1.3）；离线信箱指令走 `X25519` Sealed Box 加密；VAPID 推送载荷仅含不含代码与敏感标题的唤醒信令（如事件类型与脱敏任务 ID）。
- **规避风险**：即使 VPS 被完全攻陷，攻击者也无法获取任何代码、会话日志、审批指令或 CLI 订阅凭据。

### `D2-06` 本地持久化、CJK `trigram` 检索与无脑裂多主机聚合（对应 `DG-3`）
- **决策结论**：以宿主机本地 SQLite 为权威单一事实来源（SSoT），客户端以多主机增量副本实现零网秒开与全局聚合。
- **技术约束与细节**：
  - **宿主机 & 桌面客户端**：选用 **`rusqlite`（`bundled` + `fts5`）** 搭配 **「1 专属写线程 Actor（流式 Delta 按 `100–250 ms` 攒批提交事务）+ N 只读连接池（WAL 模式，`synchronous = NORMAL`）」**；全文索引使用 FTS5 原生 **`tokenize = 'trigram'`** 覆盖中文与代码子串检索（`< 3` 字符查询自动降级为带范围限制的 `LIKE`）；
  - **iOS PWA 客户端**：在 `cc-client-wasm` Web Worker 内使用 **OPFS / IndexedDB** 缓存最近活跃线程快照、待审批队列与 `(host_id, last_seq)` 同步游标，安装到主屏幕后主动请求 `navigator.storage.persist()` 抵御 Safari 7 天清理策略；
  - **同步与多主机边界**：宿主机在单事务内原子递增 `event_seq`，客户端断网重连发送 `{ host_id, since_seq }` 毫秒级补齐缺口；写操作带 UUIDv7 `client_cmd_id` 发往目标宿主机幂等执行；客户端全局聚合 Win11 / Mac 的收件箱、看板与额度，但单个 Task 及其 Worktree、五角色子会话严格锚定在单台宿主机内闭环。
- **规避风险**：根治 `sqlx` SQLite 写锁饥饿（`SQLITE_BUSY`）、跨网状态脑裂与跨机共享 Worktree 文件同步灾难。

### `D2-07` 核心编排大脑与 Cron 100% 下沉宿主机（对应 `DG-3`, `DG-4`）
- **决策结论**：将全部五大护城河编排引擎、平台 MCP Server 与定时任务下沉至宿主机 `cc-daemon` 的 `cc-engine` crate 内单进程闭环运行。
- **技术约束与细节**：
  - **结构化并发状态机**：每个活跃 Task 对应独立 Tokio `TaskSupervisorActor` + `CancellationToken` + `TaskTracker`，杜绝孤儿协程与状态竞态；
  - **零绕路本地 MCP**：采用官方 Rust MCP SDK **`rmcp`**（`server` + `transport-io`），提供 `cc-daemon mcp-stdio --task <id>` 直连本机 IPC Socket，实现 `< 1 ms` 编排/监督工具调用与按任务作用域权限隔离；
  - **五大护城河保真**：本地闭环实现 Goal Mode 2.0（测试棘轮 AC + Verify Gate + 上下文阈值自动轮转）、跨三大 Harness 等价模型组（`opus-5.5` 等）额度采集与携带权威 `/handoff` + MCP/Skill 血统热切/安全切回、5 角色团队与按事件/15m/20m 无状态 `resume` 监督者（带单飞行锁防重入）、Codex 生图落盘 `BLAKE3` 资产管道、以及 `croner` 本地定时调度（支持宿主机开机 `queue / skip / run_once` 补偿）。
- **规避风险**：彻底消除本机 CLI 调用海外云端 MCP 的跨洋往返与单点故障，宿主机断外网时本地自动化任务与 Goal 循环仍照常运转。

### `D2-08` 四大 CLI 适配器、进程树零泄漏回收与混合 Git 引擎
- **决策结论**：在 `cc-adapters` 中以统一 `HarnessAdapter` Trait 完整覆盖四大 CLI 与双平台 OS 原生守护能力。
- **技术约束与细节**：
  - **协议驱动**：优先基于官方 **`agent-client-protocol` (`v3.x`)** 驱动 Antigravity（`agy acp --stdio`）与 Factory Droid（`droid exec --output-format acp`），辅以非标扩展字段容错槽；基于 `tokio::process` 异步双向管道驱动 Codex（`codex app-server` NDJSON）与 Claude Code（`stream-json`，完整保留审批 `updatedInput` 改写与超大单行防 OOM 截断）；
  - **进程树原子回收**：`portable-pty` 托管交互式 PTY（读写与 `resize` 严格拆线程防 ConPTY 死锁）；Windows 强制绑定 **Win32 Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`）**，macOS/Linux 绑定独立进程组（`-pgid`），确保终止/热切任务时孙进程残留为 `0`；
  - **系统服务与安全护栏**：`windows-service` 支持指定当前登录用户运行以继承 `%USERPROFILE%` 下四大 CLI 登录凭据与代理；`keepawake` 跨平台防休眠；完整移植 26 类防关机/重启与 PowerShell `-EncodedCommand` UTF-16LE Base64 混淆命令硬拦截器；
  - **混合 Git 引擎**：完全摒弃 `git2`（消除 CMake/C 交叉编译负担）；采用 **`git` CLI 执行 Worktree 创建/删除、提交与推送**（100% 兼容本地 Hooks、SSH Agent 与 `.gitconfig`）+ **`gix`/`ignore` + `blake3` + `imara-diff` + `syntect` 执行高频内存级脏状态快照与后台语法高亮 Diff**。
- **规避风险**：消除 Windows 孙进程锁死 Worktree、服务态丢失 CLI 订阅登录态以及 C 库交叉编译构建失败等高频硬伤。

### `D2-09` 向前/向后兼容线缆协议与端到端类型生成
- **决策结论**：建立“编译期零漂移 + 运行期可滚动升级”的双重契约保障。
- **技术约束与细节**：
  - 桌面端 Tauri IPC 与前端共享契约使用 `specta` v2 + `tauri-specta` 自动生成 TypeScript 类型及 `ipc::Channel<T>` 流式绑定；
  - 跨节点与 WASM Worker 线缆采用 **「固定明文路由头（`protocol_major`, `protocol_minor`, `target_endpoint_id`, `stream_kind`, `seq`）+ AEAD 密文内 `rmp-serde (named mode)`（所有可选字段标注 `#[serde(default)]` 并忽略未知字段）+ 单帧 `> 4 KiB` 自动启用 `zstd` 压缩」**。
- **规避风险**：允许桌面端、iOS PWA 与多台宿主机 `cc-daemon` 按不同节奏独立升级，杜绝位置编码反序列化崩溃。

### `D2-10` 11 包无环 Cargo Workspace 与工程质量门禁
- **决策结论**：采用严格单向依赖 DAG 的 11 包 Rust Workspace（含独立 `cc-client-wasm`），确保纯逻辑层跨 Native 与 `wasm32` 无缝复用。
- **依赖分层拓扑**：
  - `L0 纯逻辑无 OS 依赖层`：`cc-protocol`、`cc-crypto`（可同时编译至 Native 与 `wasm32-unknown-unknown`）
  - `L1/L2 底座层`：`cc-db`、`cc-transport`
  - `L3/L4/L5 领域与内核层`：`cc-adapters`、`cc-engine`、`cc-client-core`（Native 桌面）、`cc-client-wasm`（iOS E2EE PWA Web Worker）
  - `交付产物层`：`bins/cc-daemon`、`bins/cc-relay`、`apps/client`（Tauri v2 桌面壳 + 静态 PWA 构建目标）
- **质量与构建门禁**：`sccache` 防多 Worktree 编译膨胀、`cargo-nextest` 并行测试、`cargo clippy -- -D warnings`、`cargo-deny` 安全漏洞阻断（拦截 `RUSTSEC` 风险版本）、GitHub Actions 覆盖 Linux `musl` / Windows 11 ConPTY / macOS / `wasm32` 四目标验证矩阵。

---

## 四、 与 Phase 2 预研验证的追踪映射

| ADR 决策 | 直接关联的 Spike 验证项 | 验收通过后冻结的产物 |
|---|---|---|
| `D2-09`（协议演进与 `specta`） | `SR-01` | `cc-protocol` 帧格式与 `tauri-specta` 导出流水线 |
| `D2-02`, `D2-04`, `D2-05`（分级传输、`cc-relay`、PWA E2EE & `str0m`） | `SR-02`, `SR-03` | `cc-transport` 四级路由、`cc-relay` 架构与 iOS PWA 传输栈 |
| `D2-06`（`rusqlite` 单写 Actor + FTS5 `trigram`） | `SR-04` | `cc-db` Schema 与增量同步协议 |
| `D2-08`（ACP、Codex/Claude、ConPTY+JobObject、混合 Git） | `SR-05`, `SR-06`, `SR-07`, `SR-08` | `cc-adapters` 适配矩阵与 Windows 实机兼容基线 |
| `D2-07`（`rmcp` 本地 MCP 与编排下沉） | `SR-09` | `cc-engine` Actor 与本地 MCP 工具协议 |
| `D2-03`, `D2-10`（Tauri v2 满帧压测 + iOS PWA `cc-client-wasm` Worker） | `SR-10`, `SR-11` | `apps/client` `ClientBridge` 契约与双态打包流水线 |
