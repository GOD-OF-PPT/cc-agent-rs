# CC-AGENT-RS 分层细化调研与技术预研方案

- **文档版本**：v1.5（`✅ Phase 1 ~ Phase 3 调研、实测与契约冻结全部收官，具备 M0 编码启动条件`）
- **创建日期**：2026-12-21（收官更新：2026-12-22）
- **上游基线**：[Rust项目重写调研](conversation://d92179ef-a0b7-4fbe-b41d-145c220d7906)（已完成宏观痛点诊断、11 款竞品架构拆解、护城河校验与「独立建仓」决策）；**Phase 1–3 收官全套基线**：[CONTEXT.md](../CONTEXT.md) ｜ [domain-spec.md](domain-spec.md)（`✅ v1.0`）｜ [adr-v2.md](adr-v2.md)（`✅ v2.1 / D2-01 ~ D2-11`）｜ [ui-design-spec.md](ui-design-spec.md)（`✅ v1.0 + 6 张 @2x 画板`）｜ [spike-report-rs.md](spike-report-rs.md)（`✅ v1.0 本机全量实测`）｜ [roadmap-rs.md](roadmap-rs.md)（`✅ v1.0 契约冻结与 M0–M5 切片`）
- **文档定位**：将宏观架构方向拆解为 **7 个正交技术层（`L0`–`L6`）** 的细化选型调研、深水区陷阱清单、**11 项量化技术预研验证（`SR-01`–`SR-11`）**、**4 大架构分叉点拍板门禁（`DG-1`–`DG-4`）** 与 **三阶段调研执行计划**，在正式编写生产代码前将技术不确定性清零。

---

## 一、 调研基线、北极星量化指标与分层总览

### 1.1 已确认的架构铁律与护城河边界

承接上游调研结论，本项目的本质不是重写一个简陋的 CLI 包装器，而是完成 **“算力与状态大挪移”**：从 **厚云端（海外 VPS Node.js + PostgreSQL 16 + 薄 Host + 浏览器 PWA）** 彻底转向 **“宿主机重核（`cc-daemon`）+ 智能客户端（`cc-client-core` / Tauri v2）+ 零知识超薄中继（`cc-relay`）”**。

全链路研发必须死守 **三条架构铁律**：

1. **状态必下沉**：主状态库（SQLite WAL）与全部编排大脑（Session / Goal 2.0 / Workflow / Supervisor / Quota / 本地 MCP / Cron）全部贴着代码仓库和 CLI 运行在宿主机 `cc-daemon` 内，VPS 彻底移除数据库与业务状态机。
2. **通信必分级**：客户端内置 `Tier-0 同机 IPC → Tier-1 局域网 mDNS QUIC 直连 → Tier-2 外网 iroh QUIC P2P 打洞直连 → Tier-3 VPS 超薄中继密文盲转发兜底` 四级自动路由，叠加客户端本地 SQLite 单调 `seq` 增量副本。
3. **护城河必全保**：以下 5 项独有能力必须在 v2 中 100% 无损保留并提纯增强：
   - **跨 Harness 等价模型组与额度热切换**：支持 `opus-5.5` 等跨 Claude Code / Factory Droid / Antigravity 互通组，携带权威 `/handoff` 快照与跨跳 MCP/Skill 血统桥接的热切换与安全点切回；
   - **Goal Mode 2.0**：测试棘轮（Test-Ratchet）AC 清单、Verify Gate 本地验收门禁、上下文占比阈值自动交接轮转；
   - **5 角色团队模板与无状态 `resume` 唤醒**：编排者 DAG 派发与独立只读监督者（事件驱动 + 15 分钟增量巡检 + 20 分钟卡死检测），空闲期零子进程驻留；
   - **零 API Key 多模态设计稿链路**：复用 Codex 订阅内置生图能力落盘任务资产，经 ACP 多模态块直传下游 Antigravity / Droid 实施；
   - **Windows 11 与 macOS 双宿主机一等公民对等支持**：ConPTY、防休眠、PowerShell UTF-16LE Base64 混淆关机命令硬拦截、用户态 Windows Service 凭据继承。

### 1.2 北极星量化验收指标

每一层的技术选型与预研验证（Spike）都必须围绕以下三组硬指标给出实测数据：

| 验收维度 | 核心指标项 | 量化目标门禁 | 对应层级 |
|---|---|---|---|
| **VPS 极致减负** | `cc-relay` 常驻内存（RSS） | 空载 `< 15 MB`，10 路活跃并发流 `< 30 MB`（无 PostgreSQL、无 GC） | `L1`, `L6` |
| **VPS 极致减负** | VPS 业务解析与加解密开销 | `0%`（纯密文盲转发，不解密、不解析 JSON/JSONL） | `L0`, `L1` |
| **VPS 极致减负** | 外网 P2P 直连率与带宽削减 | 非严格对称 NAT 穿透直连率 `>= 85%`，公网中转流量削减 `85%–95%` | `L1` |
| **VPS 极致减负** | 最低服务器承载规格 | `1C / 256–512 MB` 单静态二进制稳定运行 | `L1`, `L6` |
| **系统稳定性** | 断 VPS / 断外网本地可用率 | 同机与同局域网 `100%` 完整可用（不受 VPS 重启或跨境网络抖动影响） | `L1`, `L2`, `L4` |
| **系统稳定性** | 云-端状态脑裂事故 | `0`（宿主机单写 SSoT + 客户端按 `(host_id, seq)` 增量追平） | `L2`, `L4` |
| **系统稳定性** | 移动端切网与前后台唤醒恢复 | iOS Wi-Fi ⇄ 5G 切换及锁屏唤起恢复增量同步 `< 300 ms` | `L1`, `L5` |
| **系统稳定性** | 跨平台子进程树回收 | 任务中断或切换 Harness 后 Win11 / macOS 孤儿孙进程残留 `0` | `L3` |
| **客户端原生质感** | 冷启动与已缓存视图切换 | 客户端冷启动首屏 `< 500 ms`；已缓存项目/线程切换 `< 2 ms`（零白屏闪烁） | `L2`, `L5` |
| **客户端原生质感** | 本地全文检索延迟 | 10 万条中英代码混排消息 FTS5 检索 `< 10 ms` | `L2` |
| **客户端原生质感** | 终端与大载荷交互流畅度 | 本机 PTY 回显 `< 2 ms` / 局域网 `< 5 ms`；`2–5 MiB` JSONL 与万行 Diff 主线程掉帧 `0`（60/120fps） | `L3`, `L5` |
| **客户端原生质感** | 操作系统原生融合 | 桌面毛玻璃/托盘待审批徽标/全局快捷键；iOS 主屏幕 E2EE PWA 离线秒开、VAPID 推送深链直达与本地 Face ID 门禁 | `L5` |

### 1.3 七层架构拓扑总览（`L0`–`L6`）

```mermaid
flowchart TB
    subgraph L6["L6 工程化底座与双轨切流 (11 包 Cargo Workspace / sccache / nextest / CI)"]
        direction TB
        subgraph ClientSide["智能客户端双态产物 (apps/client + cc-client-core + cc-client-wasm)"]
            L5["L5 智能客户端双态壳 (桌面 Tauri v2 原生 + iOS 主屏幕轻量 E2EE PWA)"]
            L2C["L2 本地缓存副本 (桌面 rusqlite WAL+FTS5 / 移动 OPFS+IndexedDB 多主机聚合)"]
        end

        subgraph RelaySide["超薄无数据库 VPS 产物 (bins/cc-relay, 静态 musl < 30MB)"]
            L1R["L1 私有鉴权 iroh-relay + 静态 PWA + E2EE WSS 盲转发 + redb 密文信箱 + VAPID web-push"]
        end

        subgraph HostSide["宿主机常驻守护产物 (bins/cc-daemon: Win11 Service / macOS launchd)"]
            L4["L4 核心编排大脑 (Goal 2.0 / Workflow / Supervisor / Quota 热切 / rmcp 本地 MCP / Cron)"]
            L3["L3 CLI 适配器与 OS 运行时 (ACP / Codex RPC / Claude stream-json / ConPTY + JobObject / Git)"]
            L2H["L2 宿主机主库 SQLite SSoT (单写线程 Actor + 单调 event_seq)"]
        end

        L1T["L1 四级智能传输引擎 (cc-transport: Local IPC / LAN mDNS / iroh QUIC P2P / 443 WSS 回退)"]
        L0["L0 统一协议契约与双层零知识加密 (cc-protocol / cc-crypto: specta / rmp-serde+zstd / Ed25519+X25519)"]
    end

    L5 --> L2C
    L5 --> L1T
    L1T <--> L1R
    L1T <--> L4
    L4 --> L3
    L4 --> L2H
    L2C -.-> L0
    L2H -.-> L0
    L1T -.-> L0
    L1R -.-> L0
```

---

## 二、 七层架构纵向细化调研（`L0`–`L6`）

---

### `L0` 协议契约、零知识密码学与跨语言类型层（`cc-protocol`、`cc-crypto`）

#### 1. 职责边界
- 定义全栈唯一的领域数据结构（Host、Project、Task、Session、EventEnvelope、Approval、GoalContract、QuotaSnapshot、HandoffPayload 等）。
- 维护两条边界的零漂移类型契约：① Rust 客户端核心 ↔ 前端 TypeScript（Tauri IPC）；② Client ↔ `cc-daemon` / `cc-relay` 跨节点线缆帧。
- 提供设备身份认证与在线/离线双层端到端加密（E2EE）原语，确保中继层绝对零明文。

#### 2. 细化调研结论与候选 Crate 对比

| 子领域 | 候选方案 | 核心优势 | 局限 / 成本 | 推荐结论 |
|---|---|---|---|---|
| **Tauri IPC TS 类型生成** | **`specta` v2 + `tauri-specta`** | 原生支持 `#[tauri::command]` 函数签名与高吞吐流式 `tauri::ipc::Channel<T>` 自动导出强类型 TS SDK | 依赖 `specta` v2 RC 生态对齐，Channel 不可嵌套在普通 Struct 内部 | **首选**（专治前端与 Rust 核心 IPC 漂移） |
| **Tauri IPC TS 类型生成** | `ts-rs` | 纯数据结构导出成熟稳定、编译轻量 | 不生成 Tauri invoke/channel 绑定函数，仍需手写胶水层 | 备选（仅在放弃 `tauri-specta` 时使用） |
| **跨节点线缆编码** | **`rmp-serde` (named mode) + `zstd`** | 紧凑二进制、保留字段名从而天然支持新旧版本字段增删向前/向后兼容；大载荷 `> 4 KiB` 触发 `zstd` 压缩 | 比无字段名的位置编码略大数个字节（但压缩后几乎无差异） | **首选**（兼顾性能与滚动升级安全） |
| **跨节点线缆编码** | `postcard` | 极致小巧与零分配反序列化 | 强位置依赖，客户端与多台宿主机版本不同步时增删字段极易反序列化崩溃 | 仅限内部固定帧头，**不用于业务载荷** |
| **身份与双层 E2EE** | **`ed25519-dalek` + `x25519-dalek` + `chacha20poly1305`** | 主 `Ed25519` 公钥直接作为 `iroh` 的 `EndpointId`（在线 QUIC 流由 TLS 1.3 原生双向公钥认证）；静态 `X25519` Sealed Box 加密离线信箱与推送摘要 | 需妥善设计配对指纹核验与密钥安全存储（OS Keychain / iOS Keychain / Windows DPAPI） | **首选**（在线+离线 100% 零知识闭环） |

#### 3. 已识别深水区陷阱（Gotchas）
- **滚动升级协议错配陷阱**：用户在 Mac / Win11 升级了 `cc-daemon`，但 iPhone 客户端尚未更新（或反之）。若线缆层采用无字段名的二进制位置编码，单次字段扩充就会导致旧客户端断流。必须采用 **固定明文路由帧头（`protocol_major`, `protocol_minor`, `stream_kind`, `seq`）+ 带字段名的向后兼容载荷（`#[serde(default)]` + 未知字段忽略）**。
- **`tauri-specta` Channel 约束**：`tauri::ipc::Channel<T>` 必须直接作为 `#[tauri::command]` 的顶层参数声明，不能包裹在嵌套配置对象内。

#### 4. 待实测子课题
- 一次性短配对码（类 PAKE 或经 Relay 交换带短指纹 SAS 核对的公钥握手）防中间人替换方案设计；
- `rmp-serde (named) + zstd` 与 `JSON + zstd` 在真实高频 Agent 事件流与大 Diff 载荷下的序列化延迟、压缩率与跨版本演进实测（对应 `SR-01`）。

---

### `L1` 智能分级传输、P2P 穿透与零状态薄中继层（`cc-transport`、`cc-relay`）

#### 1. 职责边界
- `cc-transport`：向上层提供统一的逻辑连接抽象（`HostConnection`），向下自动完成四级路径探测、切换、多路复用流隔离（控制 RPC 流 / `seq` 增量事件流 / PTY 低延迟流 / 大文件与图片块流）以及断线无缝迁移。
- `cc-relay`：部署在廉价公网 VPS 上的超薄纯 Rust 静态二进制，仅承担 **私有鉴权打洞信令 + 对称 NAT/移动端 E2EE WSS 密文盲转发 + 静态 PWA 托管 + 微型加密离线信箱 + VAPID Web Push 唤醒网关**。

#### 2. 细化调研结论与候选 Crate 对比

| 子领域 | 候选方案 | 核心优势 | 局限 / 成本 | 推荐结论 |
|---|---|---|---|---|
| **桌面端 P2P 穿透与中继底座** | **`iroh`（1.0 稳定演进线）+ `iroh-relay`** | 内置 QUIC Address Discovery (QAD) 打洞、mDNS 局域网发现、QUIC 多流复用无队头阻塞，且 UDP 受阻时自动 Happy Eyeballs 回退 **TCP 443 WSS** | 需严格对齐 `iroh` 模块版本并自托管私有鉴权 `iroh-relay` | **首选主方案**（桌面端） |
| **移动端 iOS PWA 传输栈** | **E2EE Binary WSS 盲管道 + 可选 `str0m`（Sans-I/O WebRTC DataChannel）** | WSS 基线在任意网络 100% 可达且 VPS 零解密零解析；家庭 Wi-Fi 下可经加密信令自动升级为 `str0m` UDP 局域网直连（免 HTTPS Mixed-Content 报错） | 蜂窝严格对称 NAT 仍走 E2EE WSS 盲转发（移动流量体量小，不影响 VPS 减负目标） | **已锁定主方案**（`DG-2`） |
| **P2P 穿透与中继底座（备选排除）** | 自研 `quinn` + STUN/TURN / 强依赖 Tailscale | 自控或组网稳 | 自研工程量巨大；Tailscale 在国内与代理软件存在 TUN 冲突 | 排除（仅自动复用用户已开启的局域网直连红利） |
| **离线密文信箱存储** | **`redb`（纯 Rust 嵌入式 KV）** 或内存+WAL定长文件 | 零 C 依赖、静态编译进 `cc-relay`、`x86_64-unknown-linux-musl` 极简部署、按设备设配额上限（如 `8 MiB`）+ TTL 自动清理 | 仅适合极轻 KV 信箱，不承载复杂查询 | **已锁定**（`DG-4`，彻底告别 VPS 数据库容器） |
| **唤醒推送网关** | **`web-push`（强制 `>= 0.10.3` / `0.11.x`）**；预留 `a2`（APNs）接口 | 免费覆盖 iOS 主屏幕 PWA VAPID 推送且已修复 `RUSTSEC-2025-0015` DoS 漏洞；无须 Apple 99 美元/年签名；保留抽象 Trait 以便未来按需接入原生 APNs | iOS 要求用户先「添加到主屏幕」并通过显式点击触发授权 | **已锁定**（`DG-2`） |

**四级自动路由优先级（`cc-transport` 状态机）**：
1. **Tier-0 同机 IPC（`0 ms`，0 网络开销）**：macOS/Linux 使用 Unix Domain Socket（`~/.cc-agent-rs/daemon.sock`），Windows 使用 Named Pipe（`\\.\pipe\cc-agent-rs`）。
2. **Tier-1 局域网直连（`1–3 ms`，0 VPS 流量）**：局域网 mDNS / 本地接口候选地址直接建立 QUIC 连接。
3. **Tier-2 外网 QUIC P2P 打洞直连（≈ 85%–90% 流量不经 VPS）**：经自建 `cc-relay` 完成 QAD 候选地址交换与打洞后，手机 ↔ 宿主机直通传输 PTY、大 Diff 与设计稿原图。
4. **Tier-3 `cc-relay` 密文盲转发兜底（≈ 10% 严格对称 NAT / 禁 UDP 网络）**：保留在 `cc-relay` 上经 UDP 443 或 TCP 443 WSS 盲转发端到端加密的 QUIC 帧。

#### 3. 已识别深水区陷阱（Gotchas）
- **Cloudflare 橙云代理阻断 UDP 陷阱（极其关键）**：Cloudflare 标准免费/Pro 橙云 CDN 仅代理 HTTP/WSS（TCP），**会丢弃所有非标准 UDP QUIC 打洞与 QAD 包**！因此部署 `cc-relay` 时，中继子域名（如 `relay.example.com`）**必须设为 DNS-Only（灰云直连 VPS 公网 IP）**，由 `iroh-relay` 内置 ACME / Let's Encrypt 自动签发 TLS 证书，确保同一公网 IP 同时开放 UDP 443（QUIC/QAD）与 TCP 443（HTTPS/WSS 降级）。
- **私有中继防公网白嫖**：自建 `iroh-relay` 必须启用访问鉴权（`RelayConfig` 预共享 Token 或校验请求头 `X-Iroh-Endpoint-Id` 白名单），杜绝公网扫描节点白嫖 VPS 流量。
- **中国大陆运营商 NAT 与双栈差异**：蜂窝 5G 往往拥有公网 IPv6 地址而 IPv4 位于多层 CGNAT 后方，需在打洞测试中重点验证 IPv6 直连优先级与 IPv4 严格对称 NAT 回退的无缝衔接。

#### 4. 待实测子课题
- `iroh` + 自建鉴权 `iroh-relay` 在国内 5G ⇄ 家庭宽带（跨运营商、含企业禁 UDP 模拟环境）的四级路由切换耗时与直连率实测（对应 `SR-02`）；
- iOS 主屏幕 E2EE PWA 经 `cc-relay` Binary WSS 切网（Wi-Fi ⇄ 5G）快速 `since_seq` 追平、VAPID `web-push` 唤醒与家庭局域网 `str0m` WebRTC DataChannel 直连升级可行性实测（对应 `SR-03`）。

---

### `L2` 本地持久化、CJK 全文检索与多主机无脑裂同步层（`cc-db`）

#### 1. 职责边界
- 在宿主机 `cc-daemon` 中充当 **主状态库（Single Source of Truth）**，存储本项目/任务/会话/事件流/审批/额度/Goal 契约/团队模板的权威状态。
- 在客户端 `cc-client-core` 中充当 **多主机只读投影副本 + 离线全文检索引擎**，保障零网秒开与 `< 10 ms` 本地检索。
- 承载基于单调 `(host_id, seq)` 游标的无脑裂增量追平协议。

#### 2. 细化调研结论与候选 Crate 对比

| 对比维度 | `rusqlite`（`bundled` + `fts5`） | `sqlx`（SQLite 后端） | 选型裁决 |
|---|---|---|---|
| **SQLite 版本与 FTS5 一致性** | 静态打包锁定版本的 SQLite C 源码，Win11 / macOS / iOS 100% 保证具备 `FTS5` 与 `trigram` 分词器 | 默认依赖平台动态库或需额外编译脚本，跨平台版本易漂移 | **`rusqlite` 胜出** |
| **WAL 并发与防锁饥饿** | 原生适合手建 **“1 专属写线程 Actor（Bounded Channel 攒批事务）+ N 只读连接池”**，从根源消灭 `SQLITE_BUSY` | 通用异步连接池在多任务并发写入 SQLite 时极易发生单写锁争抢与超时饥饿 | **`rusqlite` 胜出** |
| **写入延迟与体积** | WAL 模式下单批提交 `< 0.4 ms`，二进制增量极小 | 附带宏展开与多数据库抽象层，体量较重 | **`rusqlite` 胜出** |
| **异步集成 Ergonomics** | 写走单线程 Actor Channel，读走 `tokio::task::spawn_blocking` + 只读连接池，清晰可控 | 原生 `async/await` + 编译期 `query!` 校验 | `rusqlite` 配合强类型 DAO 模块足够清晰且更安全 |

**关键机制设计结论**：
- **CJK + 代码混合全文检索**：直接使用 SQLite FTS5 内置 **`tokenize = 'trigram'`**。无需引入体积庞大且对代码驼峰命名切分不良的外部中文分词库（如 `jieba-rs`），`trigram` 按 3 字符滑窗天然同时覆盖中文短语和代码标识符/文件路径的子串精确检索。
- **无脑裂多主机增量同步（SSoT + Monotonic `seq`）**：
  - 宿主机对每条业务状态变更在同一个 SQLite 事务内写入实体表与 `event_log(seq INTEGER PRIMARY KEY AUTOINCREMENT, ...)`；
  - 客户端本地副本以 `(host_id, entity_id)` 为复合主键隔离不同宿主机数据，并维护 `sync_cursors(host_id, last_seq)`；
  - 客户端发起的所有变更操作携带幂等键 `client_cmd_id`（UUIDv7），发往目标宿主机顺序裁决落库后，再沿 `seq` 增量流回推给所有在线客户端；**彻底摒弃复杂的 CRDT 双主合并，100% 根治状态脑裂**。

#### 3. 已识别深水区陷阱（Gotchas）
- **流式 Token Delta 写放大陷阱**：若模型每吐出 1 个 Token 就向宿主机或客户端 SQLite 提交一次事务并更新 FTS5，会产生严重磁盘 IOPS 抖动。必须实行 **分层落盘**：实时 Token Delta 仅走内存广播直达客户端渲染；SQLite 按 `100–250 ms` 批量合并落盘或在 `ItemCompleted` 时固化完整文本并异步更新 FTS5 索引。
- **`trigram` 超短词检索边界**：`trigram` 索引对 `< 3` 个字符的搜索词（如单字“错”或 2 字母“PR”）无法命中倒排树，查询层必须自动分流为带时间窗口上限的受控 `LIKE` 查询。
- **iOS Safari 离线缓存驱逐防线**：iOS PWA 在 Web Worker 内结合 OPFS / IndexedDB 缓存最近会话快照与游标；添加至主屏幕后主动调用 `navigator.storage.persist()` 抵御 Safari 7 天未访问清理策略，且即使本地缓存被清空也可凭密钥按 `since_seq` 从宿主机全量秒级重建。

#### 4. 待实测子课题
- `rusqlite` 单写 Actor（含 `100 ms` 攒批窗口）+ 只读连接池在 10 并发流式会话压测下的 `SQLITE_BUSY` 发生率与 P99 延迟；
- 10 万条中英代码混排消息在 FTS5 `trigram` 下的索引体积膨胀率、写入开销与查询耗时（对应 `SR-04`）。

---

### `L3` 宿主机 CLI 适配器、PTY 进程树管控与 OS 系统运行时层（`cc-adapters`）

#### 1. 职责边界
- 统一抽象四大 AI CLI 驱动（Codex / Claude Code / Factory Droid / Antigravity），归一化为 `cc-protocol` 统一事件流与权限审批回调。
- 跨平台（macOS + Windows 11）托管交互式 PTY 终端、子进程树零泄漏回收、Git Worktree 隔离、文件脏状态快照与高速 Diff、以及 OS 服务化自启、防休眠与危险命令硬拦截。

#### 2. 细化调研结论与候选 Crate 对比

| 子领域 | 候选方案 | 核心优势 | 局限 / 成本 | 推荐结论 |
|---|---|---|---|---|
| **ACP 协议驱动（Antigravity & Droid）** | **`agent-client-protocol` crate (`v3.x`)** | Zed 主导维护的官方 Rust ACP SDK，覆盖 `session/new`、`session/load`、`session/request_permission` 与多模态块 | 需实测校验厂商扩展字段（如 `agy` 模型元数据 / `droid` 协议扩展）是否会被严格 Schema 拒绝 | **优先验证**（不兼容则用薄自定义 JSON-RPC 壳保留其核心类型） |
| **Codex / Claude 驱动** | `tokio::process` + `tokio_util::codec::LinesCodec` + `serde_json` | 零拷贝按行异步拆帧，完全适配 Codex NDJSON `app-server` 与 Claude `stream-json`（含审批 `updatedInput` 改写） | 需显式处理超长单行（如大工具输出超过默认缓冲区上限） | **首选**（设置自定义大行上限与截断保护） |
| **跨平台 PTY + 进程树强杀** | **`portable-pty` + Win32 Job Object (`windows-sys`) / Unix `process_group(0)`** | Windows 通过 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 由内核原子级收割整棵孙进程树；Unix 通过 `-pgid` 回收 | ConPTY 读写必须拆分独立线程防阻塞死锁 | **首选硬性方案** |
| **Git 操作与 Diff 计算** | **混合策略：`git` CLI（写/Worktree）+ `gix` / `ignore` + `blake3` + `imara-diff`（读/快照/Diff）** | 彻底剔除 `git2`（无 CMake/libgit2 C 交叉编译痛点）；写操作 100% 兼容用户 `.gitconfig`/SSH Agent/Hooks；读快照与万行 Histogram Diff 纯 Rust 毫秒级完成 | 需同时维护命令封装与内存 Diff 两条路径（但边界极清晰） | **首选黄金组合** |
| **OS 服务、防休眠与命令护栏** | `windows-service` + macOS `launchd` + `keepawake` + Rust 纯逻辑防关机拦截器 | `windows-service` 支持指定登录用户运行，继承 `%USERPROFILE%` 下四大 CLI 登录态与代理；防关机拦截器零外部依赖、单测覆盖全部混淆变体 | Windows 服务安装需管理员权限且密码需安全处理不落日志 | **首选** |

#### 3. 已识别深水区陷阱（Gotchas）
- **Windows 孤儿孙进程泄漏（高发致命坑）**：在 Windows 上直接调用 `child.kill()` 仅终止直接子进程（如 `cmd.exe` 或 `powershell.exe`），其启动的 `cargo` / `node` / `vite` 孙进程会继续锁死 Worktree 目录文件导致 `git worktree remove` 失败。**必须对所有 Agent 与 PTY 子进程强制绑定 Win32 Job Object**。
- **Windows ConPTY 死锁与路径归一化**：ConPTY 的 `resize` 与高吞吐 `read/write` 若共用互斥锁会触发死锁；同时 Windows 路径存在盘符大小写、`\` 与 `/` 混用及 `\\?\` UNC 前缀差异，在匹配外部会话与 Worktree 锚点时必须经过统一的规范化函数。
- **单行巨型 JSON 导致 `LinesCodec` OOM**：某次工具输出单行 JSON 达数十 MB 时，需在读取层设置安全上限与流式截断，避免撑爆宿主机内存。

#### 4. 待实测子课题
- `agent-client-protocol` (`v3.x`) 实驱本机 `agy acp --stdio` 与 `droid exec --output-format acp` 的完整握手、审批与多模态读图实测（对应 `SR-05`）；
- Codex `app-server` / Claude `stream-json` 双向管道与 26 类防关机/Base64 混淆命令硬拦截器 Rust 移植单测（对应 `SR-06`）；
- Windows 11 真机验证 `portable-pty` ConPTY + Job Object 强杀多层孙进程树与用户态 `windows-service` 凭据继承（对应 `SR-07`）；
- `git` CLI + `gix`/`ignore` + `blake3` + `imara-diff` 在 macOS 与 Win11 大仓库下的耗时基准（对应 `SR-08`）。

---

### `L4` 核心编排大脑下沉与本地零绕路 MCP 层（`cc-engine`）

#### 1. 职责边界
- 完整承接原云端厚控制面的业务状态机，使其以单一高内聚 Tokio 异步引擎运行在宿主机 `cc-daemon` 内部，直接操作本地 `cc-db` 与 `cc-adapters`。
- 提供本地零公网绕路的平台编排 MCP Server，支撑多角色团队模板、Goal Mode 2.0、额度热切换与无状态监督者。

#### 2. 细化调研结论与核心子引擎设计

| 核心子引擎 | 选型与架构模式 | 相对 v1 的质变收益 |
|---|---|---|
| **Task / Session 状态机** | **Tokio Actor 模型**（每个活跃 Task 一个 `TaskSupervisorActor` + `CancellationToken` + `TaskTracker`） | 强类型枚举禁止非法状态迁移；进程与状态同机同进程，彻底告别启动僵尸任务兜底清扫 |
| **本地平台编排 MCP** | 官方 Rust MCP SDK **`rmcp`**（`server` + `transport-io`），提供 `cc-daemon mcp-stdio --task <id>` 桥接本机 IPC Socket | 经理 Agent 调 `submit_plan` / `dispatch` / `generate_image` 延迟从跨洋 `200 ms+` 降至 **`< 1 ms`**，VPS 零流量 |
| **Quota & 跨 Harness 热切引擎** | 宿主机本地周期/事件采集四大 CLI 额度与速率限制 + 等价模型组（`opus-5.5` 等）映射 + 权威 `/handoff` 与 MCP/Skill 血统桥接器 | 限流触发毫秒级在宿主机本地完成安全暂停、交接快照生成与目标执行器拉起，断外网仍可自动切替 |
| **Goal Engine 2.0** | 事件驱动闭环状态机：AC 测试棘轮锁定 + 本地直接运行 Verify Gate 命令 + 上下文占用超阈值自动交接轮转 | Verify Gate 无需经云端来回 RPC 轮询，测试结果直接落库并驱动下一轮迭代 |
| **Supervisor & 团队模板引擎** | 独立只读监督者三触发器（事件驱动 / 15m 增量巡检 / 20m 卡死检测），空闲零子进程，触发时按锚点无状态 `resume` / `session/load` | 既保留高阶自主巡检纠偏能力，又做到零后台空转内存与零 Token 浪费 |
| **本地 Cron 与外部会话发现** | `croner` 本地定时调度（支持关机错过后的 `queue / skip / run_once` 补偿）+ `notify` 本地文件监听 + 活跃文件锁检测 | 外部大会话直接在宿主机本地按需扫描、解析并仅按客户端视口分页增量加密传输，消除 `1.5 MiB` 云端反复拉取 |

#### 3. 已识别深水区陷阱（Gotchas）
- **多宿主机编排复杂度边界**：若用户同时接入 Win11 与 Mac，是否允许“Mac 上的经理 Agent 派发子任务到 Win11 跑同一个 Worktree”？由于 Git Worktree 与 `.agents/task/assets/` 强绑定单机物理磁盘，跨机共享 Worktree 会引入灾难级文件同步复杂度。**明确收口**：单 Task 及其 5 角色团队锚定在单台宿主机 `cc-daemon` 内闭环执行；客户端 `cc-client-core` 负责跨多台宿主机的全局聚合视图、统一收件箱与额度总览（纳入 `DG-3` 拍板）。
- **无状态 `resume` 并发重入冲突**：若监督者事件触发与 15m 定时巡检几乎同时抵达，可能并发拉起两个针对同一会话锚点的 `resume` 进程。Actor 内部必须为每个角色槽位维护单飞行锁（Single-Flight Gate）与事件合并队列。

#### 4. 待实测子课题
- `rmcp` Server 同时承载 10 个并发本地 CLI 子进程 `mcp-stdio` 桥接调用的 P99 延迟、权限隔离（按 `--task` 限定可访问作用域）与异常断开回收实测（对应 `SR-09`）。

---

### `L5` 智能客户端内核、高吞吐流式 IPC 与双态原生/PWA 质感层（`cc-client-core`、`cc-client-wasm`、`apps/client`）

#### 1. 职责边界
- `cc-client-core`（桌面原生）：运行于 macOS / Windows 11 Tauri v2 壳内的纯 Rust 客户端内核，负责多主机四级连接池调度、本地 `rusqlite`（WAL + FTS5）副本与检索、大文本/JSONL/Diff/语法高亮后台多线程预处理、媒体内容寻址缓存。
- `cc-client-wasm`（移动 E2EE PWA）：由 `cc-protocol` + `cc-crypto` 编译为 `wasm32` 运行于 iOS Safari 独立 Web Worker 中，负责端到端 `ChaCha20-Poly1305` 加解密、`zstd` 解压、敏感信息脱敏与增量状态归约，确保零知识与 UI 主线程零阻塞。
- `apps/client`：一套全新模块化的 React 19 + TypeScript 视图层（严格遵循 [ui-design-spec.md](ui-design-spec.md) 的三层设计 Token、中英代码混排排版体系、结构化无气泡工程流与双端分治交互规范），经统一 `ClientBridge` 接口同时输出 **桌面 Tauri v2 原生应用** 与 **iOS 主屏幕轻量 E2EE PWA**（并保留未来零重写切换至 Tauri v2 原生 iOS 的兼容能力）。

#### 2. 细化调研结论与关键选型对比

| 子领域 | 候选方案 | 核心优势 | 局限 / 成本 | 推荐结论 |
|---|---|---|---|---|
| **跨端客户端形态** | **桌面 Tauri v2 原生（macOS / Win11）+ 移动轻量 E2EE Web PWA（iOS 主屏幕）** | 共享同一套 React 19 UI；桌面 `< 15 MB` 享全套原生能力与 `iroh` P2P；iOS 零 99 美元/年签名门槛即可运行主屏幕 PWA + 免费 VAPID Web Push | iOS PWA 需由 `cc-client-wasm` Web Worker 扛加解密与解析，并调用 `navigator.storage.persist()` 防缓存清理 | **已锁定主路线**（`DG-1`, `DG-2`） |
| **桌面高吞吐 IPC 传输** | **`tauri::ipc::Channel<T>`（配合 `tauri-specta`）** | 命令级定向二进制/批次流，彻底规避 `app.emit()` 全局广播 JSON 序列化导致的主线程卡死 | 必须作为命令顶层参数传递，前端按批次消费 | **强制标准**（PTY/流式消息/大列表唯一通道） |
| **重计算卸载至后台线程** | 桌面：`rayon` / `spawn_blocking` + `aho-corasick` + `imara-diff` + `syntect`；移动：Web Worker + `cc-client-wasm` | `5 MiB` JSONL 脱敏解析与万行 Diff 词级高亮全部离主线程完成，只吐轻量行 DTO 给前端虚拟滚动列表 | 移动 WASM 包须严格控制体积（gzip `< 400 KB`）并避免触发 Safari Worker 内存上限 | **核心质感支柱** |
| **本地图片/设计稿渲染** | 桌面：**自定义异步 URI 协议（`cc-asset://<blake3>`）**；移动：OPFS / Blob URL 缓存 | 桌面零 Base64 拷贝直读本地解密缓存；移动按需解密后以 `URL.createObjectURL` 渲染并及时释放 | Windows WebView2 自定义协议映射为 `http://cc-asset.localhost/`，需统一 helper 适配 | **首选**（消灭 Base64 内存翻倍） |
| **OS 原生质感与移动体验** | 桌面：`window-vibrancy`、系统托盘动态角标、`tauri-plugin-global-shortcut`；iOS PWA：Standalone 全屏安全区适配、WebAuthn/Face ID 本地解锁门禁、VAPID 通知深链直达 | 桌面获得菜单栏待审批徽标与全局悬浮审批窗；iOS 免签名即可获得类原生全屏收件箱、审批推送直达与本地缓存秒开 | 未来若启用 Apple 开发者账号，只需接入 `TauriBridge` 即可无缝升级原生 Haptics 与 APNs | **已锁定**（`DG-1`, `DG-2`） |

#### 3. 已识别深水区陷阱（Gotchas）
- **iOS Safari 后台挂起与存储驱逐陷阱**：切后台或锁屏后 Safari 会挂起页面与 WebSocket，返回前台时 `PwaWasmBridge` 必须监听 `visibilitychange` / `pageshow` 瞬时重连并发送 `since_seq` 追平增量（目标 `< 300 ms`）；同时在主屏幕安装引导后调用 `navigator.storage.persist()` 保护 IndexedDB/OPFS 密钥与缓存，且提供随时导出/备份设备恢复密钥的能力以防系统极端清盘。
- **iOS Web Push 强制前置条件**：iOS Safari 仅对 **添加到主屏幕（Add to Home Screen）** 的 PWA 开放 VAPID Push，且通知权限弹窗必须由用户显式点击按钮（User Gesture）触发。
- **WebView2 与 WKWebView 行为差异**：自定义 URI 协议在 macOS 为 `cc-asset://...`，在 Windows WebView2 中默认走 `http://cc-asset.localhost/...`，前端需通过统一 helper 适配。

#### 4. 待实测子课题
- 桌面端 Tauri v2 `ipc::Channel` 在 60fps 持续 PTY 洪流 + `5 MiB` JSONL 脱敏解析 + 万行 Diff 虚拟滚动下的内存、CPU 与主线程帧率压测（对应 `SR-10`）；
- iOS 真机 Safari 主屏幕 PWA 加载 `cc-client-wasm` Web Worker 解密解压、OPFS/IndexedDB 持久化与连续 20 次锁屏/切后台状态恢复实测（对应 `SR-11`）。

---

### `L6` Cargo Workspace 工程拓扑、编译提速与 v1→v2 平滑切流层

#### 1. 职责边界
- 定义清晰的 Cargo Workspace 单向依赖图（DAG），防止循环依赖与“巨石包”腐化。
- 建立适配多 Git Worktree 并发开发的 Rust 编译缓存与自动化测试/安全门禁体系。
- 制定 v1 与 v2 双轨并存、真机对比验证与一键零风险切流规范。

#### 2. 推荐 Workspace 目录与单向依赖规划

```text
cc-agent-rs/
├── Cargo.toml                  # Workspace 根配置 + 统一 [workspace.dependencies]
├── docs/                       # 调研方案、领域规格、ADR 与 Spike 实测报告
├── spikes/                     # 独立预研验证包（Phase 2 实测完不污染主 Crate）
├── crates/
│   ├── cc-protocol/            # L0: 统一事件、RPC、状态枚举、specta 类型导出
│   ├── cc-crypto/              # L0: Ed25519 身份、X25519 Sealed Box、配对指纹校验
│   ├── cc-db/                  # L2: rusqlite(bundled+fts5) 单写 Actor、迁移、seq 同步游标
│   ├── cc-transport/           # L1: 四级路由(IPC/LAN/iroh QUIC/WSS 回退)与多流复用
│   ├── cc-adapters/            # L3: 四大 CLI 驱动、portable-pty+JobObject、Git/Diff、防关机护栏
│   ├── cc-engine/              # L4: Actor 编排、Goal 2.0、Quota 热切、Supervisor、rmcp 本地 MCP、Cron
│   ├── cc-client-core/         # L5: 桌面原生内核（多主机聚合、后台 JSONL/Diff/高亮线程池、离线缓存）
│   └── cc-client-wasm/         # L5: iOS E2EE PWA Web Worker WASM 包（加解密/zstd/脱敏，仅依赖 L0）
├── bins/
│   ├── cc-daemon/              # 宿主机单二进制服务（Win11 Service / macOS launchd）
│   └── cc-relay/               # VPS 超薄静态二进制（musl < 30MB，零外部数据库，含静态 PWA 托管）
└── apps/
    └── client/                 # 统一 React 19 UI + ClientBridge（编译为桌面 Tauri v2 & 移动 E2EE PWA）
```

#### 3. 编译防爆仓、质量门禁与双轨并存策略
- **防 Worktree `target/` 膨胀**：在 `cc-agent-rs` 根目录提供标准 `.cargo/config.toml` 模板与 `sccache` 配置指引，确保多 Agent 开 5 个并行 Worktree 时共享编译产物缓存，不重复占用数十 GB 磁盘。
- **质量与安全门禁**：
  - `cargo nextest run`：并发进程级隔离单测与集成测试；
  - `cargo clippy --workspace --all-targets -- -D warnings`：零告警门禁；
  - `cargo deny check`：阻断已知漏洞依赖（如自动拦截受 `RUSTSEC-2025-0015` 影响的旧版 `web-push`）与许可证冲突；
  - **GitHub Actions 四端矩阵**：Ubuntu（静态 `musl` 编 `cc-relay` + 全量单测）、Windows 11（实跑 ConPTY + Job Object 孙进程清理测试）、macOS（桌面端与本地适配器测试）。
- **v1 ↔ v2 零干扰并行共存红线**：
  - 数据与配置目录隔离：`~/.cc-agent-rs/`（不触碰旧版 `~/.cc-agent/`）；
  - 系统服务名隔离：`com.ccagent.rs.daemon`（macOS）/ `CCAgentRsDaemon`（Windows）；
  - 网络端点隔离：独立中继子域名与端口，确保现役 v1 全程稳定运行，并可直接驱动 v1 多 Agent 并行构建 v2。

---

## 三、 11 项关键技术预研验证矩阵（Spike Plan `SR-01` ~ `SR-11`）

在正式拉起生产级 Workspace 业务代码前，所有高风险假设必须在独立 `spikes/` 目录中以最小可运行代码实测过关。**数据不达标绝不带病进入主干，立即启用预设降级方案（Fallback）。**

### 3.1 预研总览矩阵

| 编号 | 所属层级 | 验证目标 | 核心实验方法 | 量化通过门禁（Pass Criteria） | 未达标降级备选（Fallback） |
|---|---|---|---|---|---|
| **`SR-01`** | `L0` | 协议演进与 `specta` 流式类型生成 | 构造 v1/v2 字段增删互发测试 + `rmp-serde` vs `JSON` 叠加 `zstd` 基准；验证 `tauri-specta` 导出 `ipc::Channel<T>` | 增删可选字段双端互通 `100%`；压缩后事件流体积较明文 JSON 降 `>= 60%`；TS 类型编译零错误 | 若 `tauri-specta` RC 遇阻则回退 `ts-rs` + 薄手写 Channel 包装器 |
| **`SR-02`** | `L1` | `iroh` 四级路由与私有鉴权 `cc-relay` | 跨本机、局域网、国内 5G ⇄ 家宽及禁 UDP 防火墙模拟环境实测连接建立与带宽吞吐，监控 VPS 进程 RSS | 同机 `< 0.5 ms`，局域网 `< 5 ms`，5G⇄家宽打洞 `< 1.5 s`，禁 UDP `< 2 s` 回退 TCP 443 WSS；`cc-relay` RSS `< 30 MB` | 若特定运营商对 UDP 限速严重，开放手动/自动策略优先 TCP 443 WSS 密文中继通道 |
| **`SR-03`** | `L1`/`L5` | iOS PWA E2EE WSS 盲中继 + `str0m` WebRTC 局域网直连与 VAPID 唤醒 | iPhone 主屏幕 PWA 经 `cc-relay` E2EE Binary WSS 通信、Wi-Fi ⇄ 5G 切网 `since_seq` 追平、`web-push` VAPID 唤醒，并验证同局域网 `str0m` WebRTC DataChannel 直连升级 | 切网/锁屏唤起同步恢复 `< 300 ms`；VAPID 推送抵达率 `100%`；`cc-relay` 零明文零 JSON 解析 | 若特定网络下 WebRTC ICE 失败，100% 无感维持 E2EE Binary WSS 盲转发通道 |
| **`SR-04`** | `L2` | `rusqlite` 单写 Actor + FTS5 `trigram` 压测 | 模拟 10 并发会话每秒高频写入 + 并发 UI 查询；灌入 10 万条中英代码消息测试 `trigram` 检索 | `SQLITE_BUSY` 次数 `0`；单批写事务 `< 1 ms`；10 万条消息检索 P95 `< 10 ms` | 若 `trigram` 索引体积超出预期，仅对用户可见正文与标题建索引，工具原始输出不入 FTS |
| **`SR-05`** | `L3` | `agent-client-protocol` crate 实驱 `agy` / `droid` | 用官方 `v3.x` crate 直连本机真实 `agy acp --stdio` 与 `droid exec --output-format acp` 跑完整会话周期 | 模型枚举、`session/load`、`session/request_permission`、图片多模态块 `100%` 跑通 | 保留官方 Schema 基础类型，外层改用薄自定义 `serde_json::Value` 扩展槽透传厂商字段 |
| **`SR-06`** | `L3` | Codex / Claude 双向管道与 26 类防关机护栏 | 用 `tokio::process` + `LinesCodec` 跑通 Codex RPC 与 Claude `stream-json` 审批改写；移植全套防关机单测 | 双向审批 `updatedInput` 保真、断点恢复及 26 类关机/Base64 混淆拦截 `100%` 通过 | 超长单行改用自定义流式字节帧读取器替代 `LinesCodec` |
| **`SR-07`** | `L3` | Win11 ConPTY + Job Object 孙进程强杀与服务凭据 | 在 Windows 11 实测多层嵌套 `pwsh → node → child` 强杀及登录用户级 `windows-service` 读取 CLI 凭据 | 终止任务后孤儿孙进程残留 `0`、Worktree 目录可立即删除；服务态 `100%` 继承用户 CLI 登录态 | 若服务态代理环境变量缺失，支持在 `cc-daemon` 配置中显式声明代理与 PATH 补全 |
| **`SR-08`** | `L3` | `git` CLI + `gix`/`ignore` + `blake3` + `imara-diff` 基准 | 在 5 万文件级大仓库上对比 macOS & Win11 脏状态指纹耗时及万行代码 Diff + `syntect` 高亮耗时 | 5 万文件脏状态指纹 `< 80 ms`；万行 Diff + 高亮 `< 50 ms` | Windows 极端大仓若 `gix` 慢于原生 `git status --porcelain=v2 -z`，只读状态回退调用 `git` 并加目录监听缓存 |
| **`SR-09`** | `L4` | `rmcp` 本地 MCP Server 多并发桥接压测 | 10 个并发子进程运行 `mcp-stdio` 通过本地 IPC Socket 并发调用 `cc-daemon` 模拟编排工具 | P99 响应 `< 3 ms`；公网流量 `0`；异常断开零句柄泄漏；跨任务越权调用 `100%` 拒绝 | 若 IPC Socket 复用遇 Windows 权限坑，本地回环 `127.0.0.1` + 一次性随机 Bearer Token 替代 |
| **`SR-10`** | `L5` | Tauri v2 `ipc::Channel` 高频 PTY 与大文件满帧压测 | 模拟 60fps 高频 PTY 刷屏 + 后台线程池解析脱敏 `5 MiB` JSONL 并驱动前端虚拟列表滚动 | `5 MiB` JSONL 脱敏解析 `< 40 ms`；前端长任务 `> 16 ms` 次数 `0`；空闲客户端 RSS `< 80 MB` | 引入前端 `requestAnimationFrame` 帧合并缓冲（`16 ms` 合并一次终端写入） |
| **`SR-11`** | `L5` | iOS Safari 主屏幕 PWA `cc-client-wasm` Worker + OPFS/IndexedDB 实测 | 将 `cc-protocol` + `cc-crypto` 编译 `wasm32` 在 iOS Safari Web Worker 内流式解密、`zstd` 解压与脱敏，验证 `navigator.storage.persist()` 与 20 次锁屏/切后台恢复 | WASM 包 gzip `< 400 KB`；解密解压 `2 MiB` 载荷主线程零掉帧；20 次前后台切换零状态丢失与 `< 300 ms` 追平 | 若 OPFS 在低内存设备受限，降级纯 IndexedDB 分片缓存 + 增量 `since_seq` 重建 |

### 3.2 预研验证执行卡（`SR-01` ~ `SR-11`）

1. **`SR-01`（协议演进与 `specta` 导出）**
   - **实验范围**：在 `spikes/sr01-protocol` 定义模拟的 `EventEnvelope`、`ApprovalRequest` 与 `StreamChunk`，分别构造旧端结构体与新增可选字段的新端结构体。
   - **实测产出**：`rmp-serde (named) + zstd` vs `JSON + zstd` 在 10,000 条模拟事件上的编码/解码耗时与字节压缩率对比表；`tauri-specta` 导出的 `.ts` 绑定经 `tsc --noEmit` 零报错验证。
2. **`SR-02`（`iroh` 四级路由与 `cc-relay` 资源压测）**
   - **实验范围**：在海外廉价 VPS 裸 IP（灰云 DNS）部署最小 `spikes/sr02-relay`（含 `EndpointId` 白名单鉴权 + `redb` 密文信箱），分别用本机、同局域网双机、中国大陆 5G 热点与禁用 UDP 的模拟防火墙客户端连入测试。
   - **实测产出**：四级路径建连耗时、直连升级成功率、10 路并行流传输 `10 MiB` 模拟 Diff 时的 `cc-relay` 峰值 RSS 与 CPU 占用截图/日志。
3. **`SR-03`（iOS PWA E2EE WSS + `str0m` WebRTC 局域网直连与 VAPID 唤醒）**
   - **实验范围**：iPhone 添加至主屏幕的最小 PWA 经 `spikes/sr02-relay` 走 E2EE Binary WSS 通道连入宿主机，测试 Wi-Fi ⇄ 5G 切换、锁屏 5 分钟后由 `web-push >= 0.10.3` 触发 VAPID 推送唤醒，并在家庭 Wi-Fi 下测试 `str0m` WebRTC DataChannel 直连升级。
   - **实测产出**：切网/锁屏唤起 `since_seq` 追平耗时分布、VAPID 推送送达延迟、以及同局域网 `str0m` 直连升级成功率与吞吐对照。
4. **`SR-04`（`rusqlite` 单写 Actor + FTS5 `trigram`）**
   - **实验范围**：在 `spikes/sr04-db` 实现 1 个专属写线程 Actor（`100 ms` 攒批事务）+ 4 个只读连接池；注入 10 万条包含中文对话、Rust/TS 代码块与错误堆栈的记录，同时开启 10 路写流与并发检索。
   - **实测产出**：写事务 P50/P99、零 `SQLITE_BUSY` 证明、数据库文件与 FTS5 索引体积占比、短词（`< 3` 字符）降级 `LIKE` 策略耗时对比。
5. **`SR-05`（`agent-client-protocol` crate 实驱 `agy` / `droid`）**
   - **实验范围**：在 `spikes/sr05-acp` 引入 `agent-client-protocol` crate，拉起本机真实 `agy acp --stdio` 与 `droid exec --output-format acp`，完整执行 `initialize → session/new → prompt(含图片块) → session/request_permission(allow_once) → session/load` 闭环。
   - **实测产出**：两个真实 CLI 的 JSON-RPC 原始报文差异清单，以及是否需要外层自定义扩展包装层的明确结论。
6. **`SR-06`（Codex / Claude 异步管道与防关机护栏）**
   - **实验范围**：在 `spikes/sr06-cli-guard` 验证 `codex app-server` NDJSON 双向审批、`claude -p --input-format stream-json --output-format stream-json` 的 `updatedInput` 改写，并编写包含 `shutdown`、`reboot`、`Stop-Computer`、`cmd /c` 及 `powershell -EncodedCommand` UTF-16LE Base64 变体在内的 26+ 单测用例。
   - **实测产出**：单测全绿报告与超长单行输出（`> 4 MiB`）防 OOM 截断实测记录。
7. **`SR-07`（Win11 ConPTY + Job Object 强杀与用户态服务）**
   - **实验范围**：在 Windows 11 实机运行 `spikes/sr07-win-pty`，经 `portable-pty` 拉起嵌套子进程树并绑定 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`，在高频输出与窗口 `resize` 中途强制终止任务；同时测试 `windows-service` 登录用户态读取 `%USERPROFILE%` CLI 登录凭据。
   - **实测产出**：`tasklist` 进程树零残留证明、Worktree 立即删除成功证明、服务态四大 CLI 探测结果。
8. **`SR-08`（Git 混合引擎与大 Diff 基准）**
   - **实验范围**：在 5 万文件级测试仓库（macOS 与 Windows 11 双平台）对比 `gix` / `ignore` + `blake3` 与 `git status --porcelain=v2 -z` 的脏状态采集耗时；对 10,000 行变更文件运行 `imara-diff` + `syntect` 高亮。
   - **实测产出**：双平台耗时基准对照表与 `cc-adapters` Git 读写职责最终分界线。
9. **`SR-09`（`rmcp` 本地 MCP Server 多并发桥接）**
   - **实验范围**：在 `spikes/sr09-mcp` 实现内嵌于守护进程的 `rmcp` Server 与 `mcp-stdio` 桥接子命令，同时拉起 10 个并发客户端各调用 100 次模拟编排工具并测试异常 kill 清理。
   - **实测产出**：并发 P50/P99 延迟、任务作用域隔离拦截用例结果与跨平台 IPC Socket 稳定性结论。
10. **`SR-10`（Tauri v2 `ipc::Channel` 洪流与后台计算满帧压测）**
    - **实验范围**：构建最小 Tauri v2 桌面壳 `spikes/sr10-tauri-perf`，通过 `ipc::Channel` 持续注入 60fps PTY 字符洪流，同时后台线程池解析脱敏 `5 MiB` JSONL 经虚拟列表渲染，并测试 `cc-asset://` 异步协议加载多张 4K PNG 设计稿。
    - **实测产出**：DevTools Performance 帧率与长任务记录、空载与峰值进程内存快照。
11. **`SR-11`（iOS Safari 主屏幕 PWA `cc-client-wasm` Web Worker 与持久化实测）**
    - **实验范围**：构建 `spikes/sr11-pwa-wasm`，将 `cc-protocol` + `cc-crypto` 编译为 `wasm32` 运行在 iOS Safari 主屏幕 PWA 的独立 Web Worker 中，实测流式 `ChaCha20-Poly1305` 解密、`zstd` 解压、脱敏、`navigator.storage.persist()` 持久化以及连续 20 次锁屏/切后台状态恢复。
    - **实测产出**：`wasm32` gzip 体积报告、Safari 主线程帧率记录、OPFS/IndexedDB 持久性验证结果与前后台 `< 300 ms` 恢复时延曲线。

---

## 四、 四大架构分叉点拍板清单（Decision Gates `DG-1` ~ `DG-4` — ✅ 已全部锁定）

> 以下四大架构分叉点已于 2026-12-21 由用户正式拍板并沉淀为正式决策基线（`D2-01` ~ `D2-10`），详见 [adr-v2.md](adr-v2.md)。

| 门禁编号 | 核心决策分叉点 | 状态 | 已锁定路线 | 对应 ADR 与验证依赖 |
|---|---|---|---|---|
| **`DG-1`** | **客户端 UI 技术载体与前端构建策略** | ✅ 已锁定 | **Tauri v2 + 全新模块化 React 19 / TypeScript 视图层**（纯本地优先 Rust IPC/Bridge 数据层，保留三栏工作台/移动收件箱核心交互范式并升级原生质感，杜绝旧云端耦合数据层迁入） | `D2-03`（`SR-10`, `SR-11`） |
| **`DG-2`** | **iOS 移动端交付形态与签名成本** | ✅ 已锁定 | **桌面原生（Tauri v2：macOS + Win11）+ 移动先走轻量 E2EE Web PWA**（暂不走 Apple 99 美元/年开发者签名，通过薄中继静态托管端到端加密 PWA + `cc-client-wasm` Web Worker + VAPID `web-push` + 可选 `str0m` WebRTC 局域网直连，保留未来一键开启 Tauri v2 iOS 原生壳兼容） | `D2-03`, `D2-04`, `D2-10`（`SR-03`, `SR-11`） |
| **`DG-3`** | **多宿主机（Win11 + Mac）任务编排边界** | ✅ 已锁定 | **客户端多主机全局聚合 + 单任务单宿主机内闭环**：客户端 UI 合并呈现全部主机的收件箱/看板/额度，单个 Task 的 Worktree 与 5 角色团队固定在同一台宿主机 `cc-daemon` 内执行 | `D2-06`, `D2-07`（`SR-04`, `SR-09`） |
| **`DG-4`** | **`cc-relay` 离线信箱与 Cron 归属边界** | ✅ 已锁定 | **VPS 零外部数据库 + 微型密文离线信箱**：Cron 100% 下沉宿主机 `cc-daemon`；`cc-relay` 仅用嵌入式 `redb` 暂存配额受限的离线密文指令（宿主机上线签名 ACK 即焚）+ 无明文 VAPID 推送唤醒信令 | `D2-02`, `D2-05`, `D2-07`（`SR-02`, `SR-03`） |

---

## 五、 三阶段调研执行编排与交付节奏

为保证调研既快又扎实，拆分为 **3 个顺序衔接、内部高度并行** 的阶段，每阶段输出明确的可落盘交付物：

```mermaid
flowchart LR
    P1["Phase 1: 领域规格、架构与设计规范锁定\n(domain-spec.md + adr-v2.md + ui-design-spec.md)"]
    P2A["Phase 2 Track A: 网络与穿透\n(SR-02 / SR-03)"]
    P2B["Phase 2 Track B: 契约与存储\n(SR-01 / SR-04)"]
    P2C["Phase 2 Track C: 宿主机运行时\n(SR-05 ~ SR-09)"]
    P2D["Phase 2 Track D: 客户端与 iOS\n(SR-10 / SR-11)"]
    P3["Phase 3: Workspace 蓝图与路线图\n(spike-report-rs.md + roadmap-rs.md)"]

    P1 --> P2A
    P1 --> P2B
    P1 --> P2C
    P1 --> P2D
    P2A --> P3
    P2B --> P3
    P2C --> P3
    P2D --> P3
```

### Phase 1：领域规格提炼与架构决策锁定（✅ 已 100% 完成）
- **核心原则**：只提炼“**必须做什么（行为契约与护城河规格）**”，彻底剥离旧仓库“怎么做（厚云端架构假设）”。
- **具体行动**：
  1. ✅ 梳理并固化 v2 必须继承的全部功能边界与五大护城河行为契约（统一术语表、四大 CLI 协议与模型归一化矩阵、等价模型组与额度热切换状态图、Goal Mode 2.0 棘轮与门禁规格、5 角色与无状态监督者 MCP 工具契约、26 类危险命令硬拦截规则及 4 条黄金验收场景），已输出 [CONTEXT.md](../CONTEXT.md) 与 [docs/domain-spec.md](domain-spec.md)。
  2. ✅ 与用户逐一拍板 `DG-1` ~ `DG-4` 并细化生成 v2 架构决策基线（`D2-01` ~ `D2-11`），已输出 [docs/adr-v2.md](adr-v2.md)。
  3. ✅ 制定跨桌面（Tauri v2）与移动端（iOS 主屏幕 E2EE PWA）的统一交互、排版与三层设计 Token 规范并完成 6 张 `@2x` 高保真设计稿定稿，已输出 [docs/ui-design-spec.md](ui-design-spec.md) 与 `design/`。

### Phase 2：核心深水区 Spike 四轨并行实测（`spikes/` 沙盒 — ✅ Mac 本机全量实测过关，跨机/真机项纳入 `M0` 联调）
- **核心原则**：所有高风险选型必须用真机/真实 CLI/真实网络跑出量化基准，绝不纸上谈兵。
- **四条并行预研轨道实测结果**（完整原始数据见 [docs/spike-report-rs.md](spike-report-rs.md)）：
  - **Track A（网络、穿透与薄中继）**：✅ 完成 `SR-02` / `SR-03` Mac 本机全闭环（Tier-0 UDS `P99 = 0.1228 ms`、`iroh 1.7` 直连 `4.48 ms` / `76.1 MiB/s`、`redb 5.0` 零明文信箱与 Ed25519 ACK 销毁、E2EE WSS 200 条事件 `17.76 ms` 追平、`str0m 0.26` 局域网 DataChannel `60.61 ms` 握手、`web-push 0.11` 230 B 零明文 VAPID 包）；⏳ 海外 VPS musl RSS 与 5G⇄家宽/iPhone 真机推送纳入 `M0`。
  - **Track B（协议、加密与本地数据库）**：✅ 完成 `SR-01` / `SR-04` 全项实测（`rmp-serde (named)+zstd(3)` 压缩降幅 `95.41%`、Native `zstd`⇄WASM `ruzstd` 互通、`specta 2.0` 因 Rust 1.95 MSRV 启用预设 Fallback `ts-rs 12.0.1`；`rusqlite 0.44` 10 万条并发零 `SQLITE_BUSY`、解耦 WAL 微批 `P50 = 0.033 ms`、FTS5 `trigram` `P95 = 6.556 ms`）。
  - **Track C（宿主机 CLI、ConPTY 与本地 MCP）**：✅ 完成 `SR-05` / `SR-06` / `SR-07-Mac` / `SR-08` / `SR-09` 本机实测（本机真实 `agy 1.6.1` 与 `droid 0.228.0` 通过官方 `acp-schema 1.26`、`codex 0.171` & `claude 2.1.220` 探活、30 类防关机/Base64 混淆 `100%` 拦截且 `0%` 误报、`portable-pty` `P99 = 0.087 ms` + `killpg` 零孙进程残留、5 万文件增量脏扫描 `86.89 ms` + 万行 `imara-diff` `1.05 ms` & 视口首屏 `16.02 ms`、`rmcp 3.16` 10×100 并发 UDS RPC `P99 = 0.464 ms` 且跨任务 `100%` 隔离）；⏳ Win11 ConPTY + JobObject 纳入 `M0` Win11 实机校验。
  - **Track D（Tauri v2 桌面与 iOS PWA 满帧质感）**：✅ 完成 `SR-10-CPU`（`5.06 MiB` 强类型 `Cow<str>` JSONL 脱敏解析 `16.40 ms` / `308.8 MiB/s`，零泄漏）与 `SR-11`（`sr-wasm` `wasm32` `gzip -9` 仅 `167.85 KiB`，远低于 `400 KB` 门禁）；⏳ Tauri WebView 60fps UI 压测与 iPhone Safari 真机前后台切换纳入 `M0`。
- **阶段交付物**：✅ [docs/spike-report-rs.md](spike-report-rs.md)（含全部 11 项预研实测数据、6 大架构反哺发现与冻结的 2026 Crate 依赖清单）及可复现沙盒 [spikes/](../spikes/)。

### Phase 3：Workspace 蓝图与垂直切片路线图定稿（✅ 已 100% 完成）
- **具体行动**：
  1. ✅ 基于 [docs/spike-report-rs.md](spike-report-rs.md) 揭示的 6 大实测工程发现完成 [docs/adr-v2.md](adr-v2.md)（v2.1）回写固化（`ts-rs 12.0.1` 预设 Fallback、零 `cmake` 纯 Rust 特性锁、禁止同步 FTS5 触发器、Droid ACP `>= 15 s` 握手超时、`SyntaxSet` 启动后台预热与两阶段视口万行 Diff、零拷贝 `Cow<str>` JSONL 解析）。
  2. ✅ 按深模块接缝原则冻结 11 包 Workspace DAG、36 字节 E2EE 线缆帧布局、宿主机 SSoT / 客户端副本完整 SQLite DDL、五大核心 Rust Trait 与双态前端 `ClientBridge` 接口。
  3. ✅ 定稿按 `M0 → M5` 六阶段切分的垂直切片路线图、多 Worktree `sccache` 并行开发规范、四端 CI/CD 门禁矩阵与 v1↔v2 零干扰切流核对表，已输出 [docs/roadmap-rs.md](roadmap-rs.md)。

---

## 六、 调研阶段收官验收清单与启动入口

在正式把 `cc-agent-rs` 从预研推入 `M0` 编码前，必须满足以下 6 条收官门禁：

- [x] `DG-1` ~ `DG-4` 四大架构分叉点全部完成用户确认并落盘 [docs/adr-v2.md](adr-v2.md)（`v2.1` / `D2-01` ~ `D2-11`）；
- [x] 交互、排版与双端视觉设计系统规范已定稿落盘 [docs/ui-design-spec.md](ui-design-spec.md) 与 6 张 `@2x` 高清画板；
- [x] 五大护城河核心业务行为契约沉淀为独立、无旧架构耦合的 [docs/domain-spec.md](domain-spec.md)（及根级术语表 [CONTEXT.md](../CONTEXT.md)）；
- [x] `SR-01` ~ `SR-11` 本机可验证项全部形成可复现实测数据，每一项明确标注「通过」或「已切换预设 Fallback」并汇总至 [docs/spike-report-rs.md](spike-report-rs.md)；
- [x] 垂直切片路线图 [docs/roadmap-rs.md](roadmap-rs.md) 冻结，明确核心 Trait / Schema / 线缆协议、`M0`–`M5` 独立可运行验收标准与四端 CI 门禁；
- [ ] 跨机/真机专项联调补测（海外 VPS `cc-relay` musl RSS `< 30 MB` + 国内 5G ⇄ 家宽 `iroh` 穿透 + iPhone 主屏幕 PWA 真实 VAPID 推送 + Win11 Job Object 回收验证，已作为硬性出口门禁显式绑定至 `M0` 与 `M1` 切片）。

### 推荐下一步动作
1. **提交 Phase 3 收官文档至 `origin/main`**：将更新后的 [docs/adr-v2.md](adr-v2.md)（v2.1）、[docs/roadmap-rs.md](roadmap-rs.md)（v1.0）、[docs/research-plan.md](research-plan.md)（v1.5）与 [README.md](../README.md) 固化入库；
2. **正式启动 `M0`（骨架贯通、设计系统原语与四级 E2EE 通信底座）**：搭建 11 包 Cargo Workspace、`.cargo/config.toml`（`sccache`）、`cc-protocol`/`cc-crypto`/`cc-db`/`cc-transport` 基础实现、`apps/client/src/design-system/` 原语库与可运行的 `cc-daemon` + `cc-relay` + `cc-client-wasm` 最小闭环。
