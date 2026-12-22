# CC-AGENT-RS 架构决策记录基线（ADR v2.1）

- **文档版本**：v2.1（Phase 2 Spike 实测反哺定稿版）
- **锁定日期**：2026-12-22
- **状态**：`✅ DG-1 ~ DG-4 已拍板锁定，且 Phase 2 Spike 六大实测发现已回写固化`
- **关联文档**：[CONTEXT.md](../CONTEXT.md)（领域术语表）｜ [domain-spec.md](domain-spec.md)（五大护城河领域行为契约）｜ [research-plan.md](research-plan.md) ｜ [ui-design-spec.md](ui-design-spec.md)（交互、排版与设计系统规范）｜ [spike-report-rs.md](spike-report-rs.md)（`SR-01`–`SR-11` 实测报告）｜ [roadmap-rs.md](roadmap-rs.md)（契约冻结与 `M0`–`M5` 垂直切片路线图）｜ 上游调研：[Rust项目重写调研](conversation://d92179ef-a0b7-4fbe-b41d-145c220d7906)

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
        DBridge["TauriBridge (tauri::ipc::Channel + ts-rs)"]
        DCore["cc-client-core (rusqlite WAL+FTS5 / rayon / cc-asset://)"]
        DUI <--> DBridge
        DBridge <--> DCore
    end

    subgraph Mobile["移动端客户端 (iOS 主屏幕轻量 E2EE PWA)"]
        MUI["React 19 统一视图层 (移动端收件箱 / 审批 / 审 Diff)"]
        MBridge["PwaWasmBridge (Web Worker RPC)"]
        MWasm["cc-client-wasm (ChaCha20-Poly1305 / ruzstd / 脱敏) + OPFS/IndexedDB"]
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

## 三、 十一项正式架构决策明细（`D2-01` ~ `D2-11`）

### `D2-01` 独立仓库与 v1 / v2 零干扰双轨共存
- **决策结论**：以独立仓库 `cc-agent-rs` 构建全新 Rust Workspace，与现役 v1 彻底隔离并支持双轨长期共存。
- **技术约束与细节**：
  - 全新本地数据与配置目录：`~/.cc-agent-rs/`（不触碰旧版 `~/.cc-agent/`）；
  - 全新系统服务标识：macOS LaunchAgent `com.ccagent.rs.daemon`、Windows Service `CCAgentRsDaemon`；
  - 全新本机 IPC 路径（`~/.cc-agent-rs/daemon.sock` / `\\.\pipe\cc-agent-rs`）与独立 VPS 中继子域名/端口。
- **规避风险**：杜绝重写周期中断现役生产工作流，允许直接用稳定运行的 v1 多 Agent 全速并行开发 v2，待真机对比全面超越后再一键切流停用 v1。

### `D2-02` 三节点职责翻转与 VPS 零数据库铁律（对应 `DG-4`，`SR-02`/`SR-03` 实测固化）
- **决策结论**：彻底移除 VPS 上的 PostgreSQL 16、Node.js 控制面与全部有状态业务编排，将 `cc-relay` 收敛为纯 Rust 零 `cmake` 静态单二进制。
- **技术约束与细节**：
  - 编译目标：`x86_64-unknown-linux-musl` 静态链接单文件，目标常驻内存空载 `< 15 MB`、10 路活跃流 `< 30 MB`；
  - **零 `cmake` 纯 Rust/ring 特性锁**（已在无 `cmake` 环境 `rustc 1.94.0` 实测编译通过）：`iroh = { version = "1.7.0", default-features = false, features = ["tls-ring", "fast-apple-datapath"] }`（禁用默认 `tls-ring-ml-kem` 避免拉入 `aws-lc-rs`）、`redb = "5.0.1"`、`web-push = { version = "0.11.0", default-features = false }`（禁用默认 C `isahc`/`curl`，仅用纯 Rust RFC 8291 `aes128gcm` + ES256 VAPID 构造 `230 B` 零明文唤醒包，彻底规避 `RUSTSEC-2025-0015`）；
  - 严格限定四项极简职责：① 静态压缩托管 iOS E2EE PWA 资源（零 SSR、零后端业务 API）；② 私有鉴权 `iroh-relay`（`EndpointId` 白名单或预共享 Token，防公网白嫖）；③ E2EE 二进制 WSS 盲转发管道 + `redb` 微型密文离线信箱（`SR-02` 已验证落盘 0 明文、单设备 `8 MiB` 配额硬拦截、`RevokeOfflineCommand` 撤销与宿主机 `Ed25519` 签名 ACK 原子即焚）；④ VAPID `web-push` 网关。
- **规避风险**：消除 90%–98% 的 VPS CPU/内存/磁盘 IOPS 消耗、数据库运维包袱与 `musl` 交叉编译 C 依赖雷区，使 `1C / 256–512 MB` 最廉价 VPS 即可稳定常年运行。

### `D2-03` 统一 React 19 UI +「桌面 Tauri v2 / 移动 E2EE Web PWA」双态交付（对应 `DG-1`, `DG-2`，`SR-01`/`SR-10`/`SR-11` 实测固化）
- **决策结论**：`apps/client` 维护一套模块化 React 19 + TypeScript 界面，保留三栏桌面工作台与移动收件箱核心交互范式，通过单一 `ClientBridge` 接口同时编译输出桌面原生应用与 iOS 主屏幕 E2EE PWA。
- **技术约束与细节**：
  - **桌面态（`TauriBridge` — macOS / Windows 11）**：通过 `tauri::ipc::Channel<Vec<u8>>` + 统一 `ts-rs 12.0.1` 强类型绑定层直连原生 `cc-client-core`（因 `specta 2.0.0-rc.29` 强依赖 Rust `1.95` MSRV，已在 `SR-01` 切换为预设 Fallback `ts-rs 12.0.1`）；启用 `window-vibrancy` 原生材质窗体、系统托盘实时待审批角标、`tauri-plugin-global-shortcut` 全局呼出快捷键与 `cc-asset://` 异步零拷贝媒体协议；启动后台预热常用语言 `syntect` 语法并采用两阶段视口优先 Diff 渲染（见 `D2-08`）；
  - **移动态（`PwaWasmBridge` — iOS 主屏幕 PWA）**：免除 Apple 99 美元/年开发者签名；在独立 Web Worker 内运行由 Rust 编译的 **`crates/cc-client-wasm`**（`SR-11` 实测含 `X25519` + `BLAKE3` + `ChaCha20-Poly1305` + `Ed25519` + 纯 Rust `ruzstd 0.9.1` + `rmp-serde` + `AhoCorasick` 完整链路，零 C 依赖、`wasm32 --release` `gzip -9` 仅 **`167.85 KiB`**，远低于 `400 KB` 预算），将加解密、解压、敏感脱敏与增量状态归约移出 Safari UI 主线程；未来启用付费开发者账号时，无需重写 UI 即可切换至 Tauri v2 原生 iOS `TauriBridge`。
- **规避风险**：彻底抛弃旧云端轮询/重连耦合代码，双端共享同一份 `ts-rs` 契约与 React 19 视图层，避免两套分裂前端。

### `D2-04` 分端智能传输架构与灰云部署约束（`SR-02`/`SR-03` 实测固化）
- **决策结论**：桌面端与移动端按运行环境能力采用差异化最优传输栈，共享同一套宿主机端到端加密协议帧（36 字节明文路由头 + `ChaCha20-Poly1305` 密文）。
- **技术约束与细节**：
  - **桌面客户端（`cc-transport`）**：四级自动路由 `Tier-0 Local IPC`（`SR-02` UDS 实测 `P50 = 0.0494 ms / P99 = 0.1228 ms`，10 MiB `219.2 MiB/s`）→ `Tier-1 LAN mDNS QUIC` → `Tier-2 iroh 1.7.0 WAN QUIC P2P 打洞`（`tls-ring` 实测本地直连握手 `4.48 ms`，10 MiB BiStream `76.1 MiB/s`）→ `Tier-3 cc-relay UDP/TCP 443 密文回退`；
  - **iOS E2EE PWA**：
    - **稳定基线**：经 `cc-relay` 的 **E2EE Binary WebSocket 多路复用盲管道**（`wss://relay.<domain>/ws/e2ee`），`SR-03` 实测 200 条积压密文事件 `since_seq` 追平 + AEAD 解密 + `ruzstd` 解压 + 脱敏总耗时 **`17.76 ms`**（远低于 `< 300 ms` 门禁），VPS 解析载荷 `0 B`；
    - **局域网直连增强（`SR-03` 已验证可行）**：在 `cc-daemon` 内嵌纯 Rust 零 `cmake` 的 Sans-I/O **`str0m 0.26.0`（`default-features = false, features = ["rust-crypto"]`）WebRTC DataChannel**，经 E2EE WSS 通道交换加密 SDP 与局域网 ICE Host Candidate（`SR-03` 实测 ICE+DTLS+SCTP 握手 `60.61 ms`、帧回显 `3.178 ms`），在 iOS Safari HTTPS 上下文内免自签名证书告警建立局域网 UDP 直连；
  - **DNS 部署铁律**：`relay.<domain>` 必须设为 **DNS-Only（灰云直连 VPS 公网 IP）**，由 `cc-relay` 自动管理 ACME TLS 443 证书，严禁开启 Cloudflare 橙云代理阻断 UDP QUIC 打洞流量。
- **规避风险**：桌面高频编程/PTY/大 Diff 流量 90%–100% 绕开 VPS，移动端兼顾任何公网环境 100% 可达性与家庭 Wi-Fi 下的低延迟升级能力。

### `D2-05` 零信任公钥身份、免账号配对与双层 E2EE
- **决策结论**：彻底废除云端用户账号表、密码与服务端 Session Cookie，采用设备公钥身份与端到端信封加密。
- **技术约束与细节**：
  - 每台宿主机、桌面客户端、iOS 主屏幕 PWA 均在本地生成 `Ed25519` 身份密钥对与静态 `X25519` 加密密钥对（桌面存 OS Keychain / Windows DPAPI；iOS PWA 存持久化 IndexedDB 并支持本地 WebAuthn / Face ID 门禁解锁）；
  - **配对流程**：桌面端或宿主机终端展示一次性配对二维码 / 短配对码（含短指纹 SAS 核验防中间人），新客户端扫描后直接与 `cc-daemon` 交换公钥并在宿主机本地 SQLite `authorized_clients` 表中登记授权；吊销设备时 `cc-daemon` 立即剔除公钥并通知 `cc-relay` 断开路由；
  - **双层加密**：在线双向流走会话密钥 AEAD（`ChaCha20-Poly1305` / QUIC TLS 1.3）；离线信箱指令走 `X25519` Sealed Box 加密；VAPID 推送载荷仅含不含代码与敏感标题的唤醒信令（如事件类型与脱敏任务 ID）。
- **规避风险**：即使 VPS 被完全攻陷，攻击者也无法获取任何代码、会话日志、审批指令或 CLI 订阅凭据。

### `D2-06` 本地持久化、异步 FTS5 `trigram` 检索与无脑裂多主机聚合（对应 `DG-3`，`SR-04` 实测固化）
- **决策结论**：以宿主机本地 SQLite 为权威单一事实来源（SSoT），客户端以多主机增量副本实现零网秒开与全局聚合，并强制实行「WAL 主写入与 FTS5 索引异步解耦」。
- **技术约束与细节**：
  - **宿主机 & 桌面客户端**：选用 **`rusqlite 0.44.0`（`features = ["bundled"]`）**（已内置 FTS5 与 `trigram`，无独立 `fts5` feature），搭配 **「1 专属写线程 Actor（Bounded Channel 攒批提交）+ 4 只读连接池（WAL 模式，`synchronous = NORMAL`，`busy_timeout = 5000`）」**（`SR-04` 10 写 + 8 读 10 万条压测证实 `SQLITE_BUSY = 0`、库+索引总计 `38.65 MiB`、`trigram` 检索 `P50 = 2.389 ms / P95 = 6.556 ms`、`< 3` 字符受控 `LIKE` `P95 = 3.851 ms`、游标追平 `P95 = 0.264 ms`）；
  - **严禁同步 FTS5 触发器铁律（`SR-04` 核心实证）**：实测在 `event_log` 上挂载同步 `AFTER INSERT` FTS5 触发器会导致 240 行批提交膨胀至 `43.79 ms`（P99 `77.92 ms`），而解耦写入原始 WAL 微批仅需 **`P50 = 0.033 ms / P99 = 0.254 ms`（相差 1,300×）**。因此强制禁止在 `event_log` 建同步 FTS 触发器，改由后台低优先级 `FtsIndexerWorker` 维护 `fts_index_state(last_indexed_seq)` 水位线，在 `MessageCompleted` / `ThinkingCompleted` 或空闲窗口批量写入 `events_fts`；
  - **iOS PWA 客户端**：在 `cc-client-wasm` Web Worker 内使用 **OPFS / IndexedDB** 缓存最近活跃线程快照、待审批队列与 `(host_id, last_seq)` 同步游标，安装到主屏幕后主动请求 `navigator.storage.persist()` 抵御 Safari 7 天清理策略；
  - **同步与多主机边界**：宿主机在单事务内原子递增 `event_seq`，客户端断网重连发送 `{ host_id, since_seq }` 毫秒级补齐缺口；写操作带 UUIDv7 `client_cmd_id` 经 `cmd_dedup_log` 幂等执行；客户端全局聚合 Win11 / Mac 的收件箱、看板与额度，单个 Task 及其 Worktree、五角色子会话严格锚定在单台宿主机内闭环。
- **规避风险**：根治 `sqlx` SQLite 写锁饥饿（`SQLITE_BUSY`）、同步 FTS5 写放大、跨网状态脑裂与跨机共享 Worktree 文件同步灾难。

### `D2-07` 核心编排大脑与 Cron 100% 下沉宿主机（对应 `DG-3`, `DG-4`，`SR-09` 实测固化）
- **决策结论**：将全部五大护城河编排引擎、平台 MCP Server 与定时任务下沉至宿主机 `cc-daemon` 的 `cc-engine` crate 内单进程闭环运行。
- **技术约束与细节**：
  - **结构化并发状态机**：每个活跃 Task 对应独立 Tokio `TaskSupervisorActor` + `CancellationToken` + `TaskTracker`，杜绝孤儿协程与状态竞态；
  - **零绕路本地 MCP**：锁定官方 Rust MCP SDK **`rmcp 3.16.0`**（`server`, `client`, `macros`, `transport-io`, `transport-async-rw`），提供 `cc-daemon mcp-stdio --task <id>` 桥接按任务作用域绑定的本机 UDS / Named Pipe（`SR-09` 实测 10 并发客户端 × 100 次 = 1,000 次 RPC 总计 `19.01 ms`、`P50 = 0.147 ms / P99 = 0.464 ms`、跨任务越权 `50/50` 全部拒绝）；
  - **五大护城河保真**：本地闭环实现 Goal Mode 2.0（测试棘轮 AC + Verify Gate + 上下文阈值自动轮转）、跨三大 Harness 等价模型组（`opus-5.5` 等）额度采集与携带权威 `/handoff` + MCP/Skill 血统热切/安全切回、5 角色团队与按事件/15m/20m 无状态 `resume` 监督者（带单飞行锁防重入）、Codex 生图落盘 `BLAKE3` 资产管道、以及 `croner` 本地定时调度（支持宿主机开机 `queue / skip / run_once` 补偿）。
- **规避风险**：彻底消除本机 CLI 调用海外云端 MCP 的跨洋往返与单点故障，宿主机断外网时本地自动化任务与 Goal 循环仍照常运转。

### `D2-08` 四大 CLI 适配器、进程树零泄漏回收、零拷贝日志与两阶段 Diff 引擎（`SR-05`–`SR-08`/`SR-10` 实测固化）
- **决策结论**：在 `cc-adapters` 中以统一 `HarnessAdapter` Trait 完整覆盖四大 CLI 与双平台 OS 原生守护能力，并按 Phase 2 实测结果锁定超时预算、零拷贝解析与两阶段渲染架构。
- **技术约束与细节**：
  - **协议驱动与超时底线**：锁定官方 **`agent-client-protocol-schema = "1.26.0"`**（`SR-05` 实测本机真实 `agy 1.6.1` `241.8 ms` 与 `droid 0.228.0` 均可直接反序列化至 `v1::InitializeResponse` 且完整透传 `_meta`）。因实测 **`droid` ACP 冷启动耗时 `5.7–8.3 s`**，强制锁定 `cc-adapters` 的 ACP 初始化握手超时下限为 **`>= 15 s`**，并向客户端发送 `Booting Harness...` 细粒度阶段事件；基于 `tokio::process` 异步双向管道驱动 `codex app-server`（`codex-cli 0.171.0` 实测 `329–930 ms`）与 `claude 2.1.220` `stream-json`（完整保真 `updatedInput` 改写与超大单行防 OOM 截断）；
  - **外部大会话零拷贝解析铁律（`SR-10-CPU` 实证）**：严禁使用动态 `serde_json::Value` 解析大体积外部 JSONL 日志；强制使用强类型零拷贝 `#[serde(borrow)] Cow<'a, str>` 结构体 + `aho-corasick 1.1.5` 脱敏管道（`5.06 MiB` / 26,614 行实测 `12.07–16.40 ms`、`308–419 MiB/s`、7,986 处密钥 0 泄漏，较 `serde_json::Value` 提速 2.5–3.5×）；
  - **进程树原子回收**：`portable-pty 0.9.0` 托管交互式 PTY（`SR-07-Mac` 实测 200 次往返 `P50 = 0.011 ms / P99 = 0.087 ms`，读写与 `resize` 拆线程防 ConPTY 死锁）；Windows 强制绑定 **Win32 Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`）**，macOS/Linux 绑定 `process_group(0)` + `killpg`（实测 3 层嵌套 `sh → sh → sleep 30` 孙进程残留 `0`）；
  - **系统服务与安全护栏**：`windows-service` 支持指定当前登录用户运行以继承 `%USERPROFILE%` 下四大 CLI 登录凭据与代理；`keepawake` 跨平台防休眠；纯 Rust 确定性命令护栏已在 `SR-06` 实测通过 30 类高危向量（含 UTF-16LE Base64 PowerShell `-EncodedCommand`/`-ec`/`-enc` 递归解码）`30/30` 拦截与 8 类良性命令 `0%` 误报；
  - **混合 Git 引擎 + 两阶段视口优先 Diff（`SR-08` 实证）**：彻底摒弃 `git2`；写操作与 Worktree 生命周期交由 `git` CLI；高频脏状态监控采用 **`notify` 文件监听脏路径缓存 + `ignore::WalkParallel` `(len, mtime_ns)` + 选择性 `BLAKE3`**（5 万文件冷增量扫描实测 `86.89 ms`，快于 `git status --porcelain=v2 -z` `121.89 ms` 28.7%，叠加 `notify` 脏路径稳态 `< 5 ms`；`git status -v2 -z` 仅用于显式刷新与 Worktree 写后校准）；万行 Diff 采用 **`imara-diff 0.2.0`（Histogram，`1.05 ms`）+ `syntect 5.3.0`（`default-fancy` 零 `cmake`）**，并强制 **`cc-client-core` 启动时后台预热常用语言 `SyntaxSet`（消除 `41.86 ms` 一次性 `OnceCell` 正则编译毛刺）+ 两阶段渲染（Stage 1 万行 Diff + 80 行可见视口 `16.02 ms` 首屏 → Stage 2 后台 `rayon` 异步高亮离屏 Hunks）**。
- **规避风险**：消除 Windows 孙进程锁死 Worktree、Droid 冷启动误判超时、大日志 OOM/卡顿与首次点开 Diff 的 40ms 正则冷编译掉帧。

### `D2-09` 向前/向后兼容线缆协议与端到端类型生成（`SR-01`/`SR-11` 实测固化）
- **决策结论**：建立“编译期双端零漂移 + 运行期可滚动升级 + Native/WASM 跨端互通”的三重契约保障。
- **技术约束与细节**：
  - **跨语言类型导出（启用预设 Fallback）**：因 `specta 2.0.0-rc.29` 强依赖 Rust `1.95` MSRV，在 `rustc 1.94.0` 工具链下锁定 **`ts-rs 12.0.1`**（MSRV `1.88`，通过 `Config::default()` 程序化导出全部领域 DTO 与联合事件类型），同时服务桌面 `TauriBridge` 与移动 `PwaWasmBridge`（待团队统一升级 Rust `1.95+` 后再按需评估是否迁入 `tauri-specta`）；
  - **跨节点与 WASM 线缆编码**：采用 **「36 字节固定明文路由头（`magic`, `proto_major`, `proto_minor`, `flags`, `stream_kind`, `target_key_prefix`, `seq_or_req_id`, `ciphertext_len`, `reserved`）+ 12 字节 Nonce + `ChaCha20-Poly1305` 密文（以 36 字节路由头为 AAD）」**；密文内部强制使用 **`rmp-serde (named mode)`**（`SR-01` 实测验证 V1⇄V2 100% 向前/向后兼容，位置编码 V2→V1 必败）+ 载荷 `> 4 KiB` 自动启用 **Native `zstd 0.13 (level=3)` 压缩 / WASM `ruzstd 0.9.1` 纯 Rust 解压**（10,000 事件实测较明文 JSON 压缩降幅 **`95.41%`** 且 Native⇄WASM 字节级一致）。
- **规避风险**：允许桌面端、iOS PWA 与多台宿主机 `cc-daemon` 按不同节奏独立滚动升级，零 C 依赖支持浏览器 WASM 侧实时解压解密。

### `D2-10` 11 包无环 Cargo Workspace 与工程质量门禁
- **决策结论**：采用严格单向依赖 DAG 的 11 包 Rust Workspace（含独立 `cc-client-wasm`），确保纯逻辑层跨 Native 与 `wasm32` 无缝复用。
- **依赖分层拓扑**：
  - `L0 纯逻辑无 OS 依赖层`：`cc-protocol`、`cc-crypto`（可同时编译至 Native 与 `wasm32-unknown-unknown`）
  - `L1/L2 底座层`：`cc-db`、`cc-transport`
  - `L3/L4/L5 领域与内核层`：`cc-adapters`、`cc-engine`、`cc-client-core`（Native 桌面）、`cc-client-wasm`（iOS E2EE PWA Web Worker）
  - `交付产物层`：`bins/cc-daemon`、`bins/cc-relay`、`apps/client`（Tauri v2 桌面壳 + 静态 PWA 构建目标）
- **质量与构建门禁**：`sccache` 防多 Worktree 编译膨胀、`cargo-nextest` 并行测试、`cargo clippy -- -D warnings`、`cargo-deny` 安全漏洞阻断（拦截 `RUSTSEC` 风险版本）、GitHub Actions 覆盖 Linux `musl` / Windows 11 ConPTY / macOS / `wasm32` 四目标验证矩阵。

### `D2-11` 统一交互、排版与三层设计系统先行规范（Design-System-First）
- **决策结论**：将 [ui-design-spec.md](ui-design-spec.md) 确立为与协议契约同等权重的开篇工程门禁，在 `M0` 阶段先完成 `apps/client/src/design-system/`（三层 `tokens.css` 与 `primitives/` 受控原语库）的双端验收，再拼装业务页面。
- **技术约束与细节**：
  - **视觉基调与材质**：精密工程暗色优先 + 浅色对等（石板灰阶 + `1px` 发丝分割线 + 桌面端侧栏 OS Vibrancy/Mica 半透明材质，语义色严格克制用于 Harness 身份、审批紧急度与 Diff 增删）；
  - **排版与双端密度**：`Inter Variable` + 平台原生中文黑体 + `JetBrains Mono`（默认禁用编程连字），动态数字强制 `tabular-nums`、长路径中间省略；桌面紧凑密度（`13.5px` 正文、`28–32px` 控件），iOS PWA 自动切换触控舒适密度（正文 `15px`、输入框强制 `>= 16px` 防 Safari 自动放大、触控热区 `>= 44×44px`）；
  - **结构化工程流与双端分治交互**：无聊天气泡，思考过程与连续只读工具自动折为单行微胶囊；桌面全键盘驱动（`Cmd+K` / 焦点循环 / `Esc` 栈式退出），移动端拇指区优先（底部导航 + Bottom Sheet 替代居中弹窗 + `visualViewport` 软键盘贴合 + 零 `hover-only` 按钮）；
  - **防呆与 CI 门禁**：Composer 强制双重组字守卫（`isComposing || keyCode === 229`）根治中文 IME 选词误发；仅动画化 `transform`/`opacity`（严禁 `transition: all`）；CI 强制阻断硬编码色值、裸 `outline-none`、无 `aria-label` 图标按钮及 Playwright 双视口溢出/热区/IME 回归失败。
- **规避风险**：彻底根治 v1 后期反复返工调整边距、弹窗、移动端触控热区、思考流可读性与中文输入法误发送的体验技术债。

---

## 四、 与 Phase 2 预研验证及 Phase 3 契约冻结的追踪映射

| ADR 决策 | 关联 Spike | 实测结论与回写状态（详见 [spike-report-rs.md](spike-report-rs.md)） | Phase 3 冻结落点（详见 [roadmap-rs.md](roadmap-rs.md)） |
|---|---|---|---|
| `D2-09`（协议演进与类型导出） | `SR-01` | ✅ 通过（`rmp-serde (named)+zstd` 降幅 `95.41%`；因 Rust `1.95` MSRV 启用预设 Fallback `ts-rs 12.0.1`） | §2.1 36B 线缆帧格式、`ClientCommandEnvelope` 与 `ts-rs` 导出规范 |
| `D2-02`, `D2-04`, `D2-05`（传输、`cc-relay`、PWA E2EE & `str0m`） | `SR-02`, `SR-03` | ✅ Mac 本机全过（UDS `P99 = 0.12 ms`、`iroh` `4.48 ms`、`redb` 零明文、WSS 追平 `17.76 ms`、`str0m` `60.61 ms`、VAPID `230 B`）；⏳ VPS `musl` RSS & iPhone 真机推送纳入 `M0` | §2.1 加密帧、§2.3 `HostTransport` 接缝、§3 `M0` 验收门禁 |
| `D2-06`（`rusqlite` 单写 Actor + 异步 FTS5 `trigram`） | `SR-04` | ✅ 全项通过（零 `SQLITE_BUSY`、解耦 WAL `P50 = 0.033 ms`、FTS5 `P95 = 6.556 ms`；回写禁止同步 FTS 触发器） | §2.2 完整 Host SSoT & Client Replica SQLite DDL、`HostStore` Trait |
| `D2-08`（ACP、Codex/Claude、ConPTY+JobObject、混合 Git/Diff） | `SR-05`–`SR-08` | ✅ Mac 本机全过（`agy`/`droid` 通过 `acp-schema 1.26`、30 类护栏 100%、PTY `P99 = 0.087 ms` + `killpg` 0 残留、万行 Diff 首屏 `16.02 ms`）；⏳ Win11 真机纳入 `M1` | §2.3 `HarnessAdapter` / `ProcessTreeGuard` / `CommandSafetyGuard` 接缝与 `M1`/`M2` |
| `D2-07`（`rmcp 3.16` 本地 MCP 与编排下沉） | `SR-09` | ✅ 全项通过（1,000 并发 UDS RPC `19.01 ms`、`P99 = 0.464 ms`、跨任务 `100%` 隔离） | §2.3 作用域校验契约与 `M3` Goal 2.0 / 5 角色团队切片 |
| `D2-03`, `D2-10`, `D2-11`（双态前端 + `cc-client-wasm` + 设计系统原语） | `SR-10`, `SR-11` | ✅ `5 MiB` `Cow<str>` 日志解析 `16.40 ms`、`sr-wasm` `gzip` 仅 `167.85 KiB`；⏳ Tauri 60fps UI & iPhone Safari 前后台纳入 `M0`/`M1` | §1 Workspace DAG、§2.4 `ClientBridge` 接口与 §5 四端 CI 门禁 |
