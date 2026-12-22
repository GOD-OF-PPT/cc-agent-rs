# 微切片规格卡：`S-05 · 四级自动路由、cc-relay 离线密文信箱与防轰炸 VAPID`

- **切片编号**：`S-05`
- **覆盖主流场景（`UC`）**：`UC-01`, `UC-06`, `UC-16`（见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-07`（`cc-relay` 严禁安装任何外部数据库、严禁解密或读取业务明文、单主机信箱硬上限 `8 MiB / 7d TTL`、VAPID 同任务 `15 s` 突发合并防刷屏）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M0`
- **前置依赖切片**：`S-04`
- **状态**：`Signed Off & Completed`
- **预计代码增量**：`~850 LoC` Rust（`crates/cc-transport/`、`bins/cc-relay/`）+ 前端连接态徽标与离线队列条（`apps/client/src/features/connection/`）
- **涉及包与目录**：`crates/cc-transport/`、`bins/cc-relay/`、`crates/cc-client-core/`、`crates/cc-client-wasm/`、`apps/client/src/features/connection/`、`apps/client/e2e/s05-connection-mailbox.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 顶栏 **`Host` 连接态 / 路由层级 / RTT 实时徽标**（展示 `本机 IPC` / `局域网 QUIC` / `P2P 直连` / `中继加密` / `离线` + `tabular-nums` RTT 毫秒，点击展开连接诊断与版本能力详情 Popover / Bottom Sheet）；
  - **离线密文信箱排队横幅与队列抽屉**：当宿主机离线并有排队指令时，展示待发条数、占用配额进度与逐条 **`[撤回]`** 按钮（调用 `RevokeOfflineCommand`）；
  - 收到 `OfflineCommandSkipped` 事件时的温和恢复横幅（说明跳过原因并提供 **`[恢复原草稿至输入框]`**）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 完整无气泡工程流（`S-06`）、`Host Doctor` 与设置中心（`S-07`）、左栏项目树（`S-08`/`S-09`）、iOS `str0m` WebRTC 升级指示（`S-32`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **四级自动路由与断 VPS 零干扰闭环**：`crates/cc-transport` 实现统一 `HostTransport` 接缝——桌面自动按 `Tier-0 UDS/NamedPipe → Tier-1 LAN QUIC → Tier-2 iroh 1.7.0 WAN QUIC → Tier-3 E2EE Binary WSS` 无感探测切换；主动停掉海外 VPS 后，同机与局域网通信 100% 照常畅通。
2. **超薄静态 `cc-relay` 与离线密文信箱（`SR-02` / `FD-6`）**：`bins/cc-relay` 交叉编译为 `x86_64-unknown-linux-musl` 单静态二进制（空载 `< 15 MB`、10 路流 `< 30 MB` RSS），内嵌 `iroh-relay`、静态 PWA 托管、Binary WSS 盲转发、`redb 5.0` `8 MiB / 7d TTL` 密文信箱（宿主机上线验签拉取并提交 `Ed25519` 签名 ACK 后立即永久销毁）及 `Stale Causality Guard`（陈旧指令跳过发射 `OfflineCommandSkipped`）。
3. **无明文 VAPID 突发合并唤醒（`SR-03` / `SR-11` / `B-07`）**：使用纯 Rust `web-push 0.11.0`（`default-features = false`）构造 `230 B` 零明文唤醒包，针对同一 `task_id` 的连续突发唤醒在 **`15 s` 窗口内自动合并为 1 条推送**，并遵守宿主机免打扰时段设置。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（标准 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（信箱空）** | 离线信箱抽屉打开但无待发指令 | `<EmptyState />`（无假按钮） | `当前没有等待宿主机上线的离线指令。` | 关闭抽屉 |
| **2. `Loading`（切网重连中）** | 锁屏唤醒或 Wi-Fi ⇄ 5G 切换 | 顶栏 `<Badge tone="warning" dot />`（`0–150ms` 静默切，`>150ms` 显露重连文案） | `正在重连 MacBook-Pro…` | `< 300 ms` `since_seq` 追平回 `Ready` |
| **3. `Ready`（在线稳态）** | 任一级路由已就绪且握手通过 | 顶栏 `<Badge tone="success" dot numeric />` | `MacBook-Pro · 本机 IPC · 0.1 ms` / `P2P 直连 · 18 ms` / `中继加密 · 46 ms` | 点击展开连接与 `HostCapabilities` 详情 |
| **4. `Optimistic / Streaming`** | 切网瞬间断流追平或正在发送离线撤回 | 队列条目 `<Button loading loadingDelayMs={150} />` 禁重入 | `正在同步最新事件…` / `正在撤回离线指令…` | ACK 确认后移出队列 |
| **5. `Offline-Queued`** | 目标宿主机离线且用户提交指令 | 琥珀黄 `--status-warning` 顶栏徽标 + 排队横幅（显示配额与撤回按钮） | `Win11-Workstation 当前离线 · 2 条指令已加密暂存信箱（0.4 / 8 MiB）` + `[查看队列]` `[撤回]` | 宿主机上线自动执行并焚毁，或用户手动撤回 |
| **6. `Error-Recoverable`** | 信箱满 `8 MiB`、主协议版本不兼容或中继全断 | `<ErrorBanner />`（三要素） | `离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线` + `[管理离线队列]`；版本不兼容：`客户端 (v2.1) 与宿主机 (v1.0) 主版本不兼容` + `[查看升级指引]` | 释放队列或升级后自动恢复 |
| **7. `Guarded / Disabled`** | 宿主机 `minor` 版本落后导致某高阶能力位为 `false` | 对应高阶入口按 `FD-6` 隐藏不渲染；连接详情页标明受限能力清单 | `宿主机版本较旧（v2.0），部分新能力待升级后启用` | 宿主机升级重连自动解锁 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验 | 触发的 `ClientBridge` / `HostTransport` 动作 | 本地乐观态与三段延迟包络 | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `Host 连接态胶囊` | 顶栏 | 无 | 打开连接详情与路由切换遥测 `<ResponsiveOverlay />` | `160ms` 展露实时路由层级、RTT、协议版本与 `HostCapabilities` | `Esc` 关闭并归还焦点 |
| `立即重连` | 连接详情 / 断连 `<ErrorBanner />` | 当前处于离线或降级态 | 触发 `HostTransport::reconnect_now()` 立即重探测四级路由 | `<150ms` 静默锁定防连击；`>150ms` 展示 `正在重连…` | 失败维持离线态并保留最新离线信箱可用 |
| `撤回离线指令` | 离线信箱队列抽屉 | 指令尚未被宿主机拉取 ACK | `sendCommand(hostId, RevokeOfflineCommand)`（直发 `cc-relay` 签名删除） | `<16ms` 置条目为撤回中；成功即刻移出并释放配额 | 若宿主机恰在毫秒前已拉取执行，平滑转为「宿主机已上线接收」非错误提示 |
| `恢复原草稿` | `OfflineCommandSkipped` 通知条 | `restored_draft` 非空 | 将跳过的原离线草稿写入当前任务草稿槽 | `<16ms` 回填原文并聚焦 | — |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（`1440×900`） | 移动端（iOS PWA `390×844`） |
|---|---|---|
| **顶栏连接徽标** | 完整展示 `主机别名 · 路由层级 · RTT ms`（Popover 展开） | 紧凑圆点 + 短标签（点击底部 Bottom Sheet 展开完整诊断与信箱队列） |
| **传输路径栈** | `Tier-0 IPC → Tier-1 LAN QUIC → Tier-2 iroh QUIC → Tier-3 WSS` | `Tier-3 E2EE Binary WSS`（`S-32` 叠加 `str0m` 局域网直连）+ VAPID 唤醒 |
| **后台恢复体验** | 休眠唤醒 `< 200 ms` 重建流并 `since_seq` 追平 | `visibilitychange` 锁屏亮屏 `< 300 ms` `SyncBootstrapSnapshot` / `since_seq` 追平 |

### 4.2 多端并发与断网竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 手机离线期间往信箱塞入已过期的审批或过时轮次指令 | 宿主机上线验签解密后经 `Stale Causality Guard` 识别过时，签发 ACK 销毁中继密文并追加 `OfflineCommandSkipped`，手机端无红框报错且可一键恢复原草稿 |
| 用户点击「撤回」瞬间宿主机刚好上线拉走密文 | `cc-relay` 返回 `ALREADY_CONSUMED`，客户端同步拉取最新 `event_seq` 平滑显示“宿主机已上线接收执行”，绝不弹异常报错 |
| 禁 UDP 防火墙环境下连接家里宿主机 | `iroh` P2P 探测超时 `< 2 s` 自动无缝降级至 `Tier-3 TCP 443 Binary WSS`，应用层事件流零丢帧 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **协议与存储**：复用 `v2.0` `ClientCommand::RevokeOfflineCommand`、`DomainEvent::OfflineCommandSkipped`、`HostCapabilities`；`cc-relay` 使用独立轻量嵌入 `redb 5.0` 文件仅存 `(host_pubkey_prefix, cmd_id) -> SealedEnvelope` 与配额统计，零 SQLite / 零外部 DB。
- **结构化 `ErrorCode` 映射**：`MAILBOX_QUOTA_EXCEEDED`、`PROTOCOL_MAJOR_MISMATCH`、`RELAY_UNREACHABLE`、`OFFLINE_CMD_ALREADY_CONSUMED`。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `PlaywrightFixtureBridge`）
- [x] `scenario-05-tier-switch-and-offline-vps`：演示 `Tier-0 IPC` → `Tier-2 P2P` → `Tier-3 WSS` 路由徽标切换与停 VPS 零中断；
- [x] `scenario-05-mailbox-queue-revoke-and-full`：宿主机离线排队 2 条指令、撤回 1 条、`ALREADY_CONSUMED` 竞态平滑过渡、配额满 `8 MiB` 触发 `<ErrorBanner />`；
- [x] `scenario-05-offline-skipped-and-version-skew`：宿主机上线触发 `OfflineCommandSkipped` 无损恢复原草稿；模拟 `major` 不兼容升级横幅与 `minor` 落后隐藏能力（严格隐藏 `S-32` WebRTC 指示）。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 与 `cargo test -p cc-relay -p cc-transport --release` 全量通过（覆盖真嵌 `iroh-relay 1.7.0` `/ping` + `/relay`、`redb 5.0` `8 MiB` 配额溢出与服务器时钟 `7d TTL`/防伪造时间偏斜、`Ed25519` 签名 ACK 立即物理销毁、0 明文字节盘扫、纯 Rust RFC 8291/8292 `aes128gcm` HTTP `POST` `15 s` VAPID 突发合并与跨夜 DND 时段、`Stale Causality` 帧级隔离及 `cmd_dedup_log` 先提交后销毁、连续事件流与 Tier-3 在线 WSS 握手/指令路径、零 `cmake`/`git2`/`openssl-sys`/`aws-lc` 依赖、`cc-client-wasm` `330.1 KiB` gzip `< 400 KiB`）
- [ ] 真机/实网跨机补测门禁（外部硬件部署项）：本地 `--release` 已闭环单进程 `cc-relay` 空闲 `3.32 MiB` / 10 路流 `5.04 MiB` RSS（`< 30 MiB`）、禁 UDP `< 2 s` 降级 Tier-3 WSS、20 次切网 `< 300 ms` `since_seq` 追平及本地 Mock Web Push HTTP `POST` 加密投递；远端海外 VPS `x86_64-unknown-linux-musl` 实机部署与物理 iPhone 主屏幕真实 APNs/蜂窝切网待外部真机环境补测
- [x] Playwright 四象限回归（`19/19` 全绿）：`s01`（`5/5`）+ `s04`（`9/9`）+ `s05`（`5/5`），零横向溢出、零 `console.error`、生产产物零 fixture 泄漏（`ZERO_PROD_LEAK_PASS`）、iOS 队列与诊断底抽屉热区全部 `>= 44×44px`

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`ae1a248cb88a47c933125ee9da37481dccee8749` (`ae1a248`)
- **Spec Reviewer（对照本规格卡）**：`PASS` — [S-05 Spec Reviewer](conversation://7c17b20f-a163-42f7-8199-d48a2b6dd56a)（两轮审查闭环：`Missing/Stubbed: 0` 本地代码项 + `1` 外部硬件环境项、`Scope Creep: 0`、`Incorrect: 0`）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS` — [S-05 Standards Reviewer](conversation://bcc7f8b5-8309-4de0-8440-2b9d3e2fa3b7)（两轮审查闭环：`Hard Violations: 0`、`Judgement Calls: 0`，新增 CI Rule 6 `CS-04/no-undefined-css-token` 永久门禁）
- **四象限视觉截图抽检结论**：`PASS（待用户签收）` — 详见 `s05-connection-mailbox-review.md`（Desktop `1440×900` & iOS `390×844` × Dark & Light 共 8 张 `@2x` 实机截图均已完成人工目视复查）
