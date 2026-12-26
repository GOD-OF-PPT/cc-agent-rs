# 微切片规格卡：`S-35 · cc-daemon run 真机常驻服务主循环、持久化宿主机身份与全通道实时引擎装配`

- **切片编号**：`S-35`
- **覆盖主流场景（`UC`）**：`UC-17`（宿主机运行 `cc-daemon run` 或用户态服务后，持久化复用宿主机 `Ed25519`/`X25519` 身份并与 `cc-daemon pair` 共享一次性配对槽，常驻挂载 `SqliteHostStore`、`MinimalTaskStreamPump<SqliteHostStore, MultiHarnessAdapter>`、`PtySessionManager<PortablePtySpawner>`、`Tier0IpcServer`、可选 `IrohQuicServer` 与 `RelayWssHostServer` 及离线密文信箱拉取与本地 `croner` 定时循环，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-10`, `D2-01`, `CS-02`, `CS-10`（严格禁止读取或修改旧版 `~/.cc-agent/`；`DualTrackIsolationConfig::verify_isolation()` 启动前硬拦截任何碰撞旧目录或旧 Socket 的路径；不新增外部数据库、不引入 `cmake`/`git2`/`openssl-sys`；不修改任何前端生产 UI，保留 0 假控件）
- **切片类型（`CS-11` / `Q5` 门禁）**：`Headless-Foundation`（Tier-1 Rust 垂直 TDD + `clippy -D warnings` + `ts-rs` 零漂移 + 双轴 `/review` 全绿连贯推进）
- **所属里程碑**：`M6`（1/3，闭环真机宿主机常驻服务运行装配）
- **前置依赖切片**：`S-04`, `S-05`, `S-10`, `S-15`, `S-19`, `S-28`, `S-34`
- **状态**：`Implemented & Signed Off`（Auto `/goal` · `M6 1/3` · Spec & Standards R5 双轴 PASS）
- **预计代码增量**：`~950 LoC`（`crates/cc-engine/src/daemon_runtime.rs`、`crates/cc-engine/src/pairing.rs`、`crates/cc-protocol/src/{envelope.rs,error.rs}`、`bins/cc-daemon/src/main.rs`、`crates/cc-engine/tests/s35_daemon_live_runtime.rs`）
- **涉及包与目录**：`crates/cc-protocol/`、`crates/cc-adapters/`、`crates/cc-client-wasm/`、`crates/cc-engine/`、`bins/cc-daemon/`、`apps/client/src/bridge/generated/`
- **本切片新增显露的 UI 控件（100% 闭环）**：无（纯后端守护运行时与单源协议契约增量）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：Web/iOS PWA WASM 运行时错误横幅（归属 `S-36`）、桌面端本机守护进程一键直连按钮（归属 `S-37`）、`M7` 自进化记忆与自优化控制台（归属 `S-39` / `S-42`）均不在本切片渲染。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **跨进程持久化宿主机身份与共享配对槽**：用户在终端执行 `cc-daemon run` 启动常驻守护进程，并在另一终端执行 `cc-daemon pair` 生成二维码/8 位短码；两者在 `<data_dir>`（默认 `~/.cc-agent-rs`）下共享 `0o600` 权限的 `host_identity.json` 与持久化于 `host.db` 的活跃一次性配对槽，避免原先每次 `pair` 生成临时密钥导致无法连入运行中守护进程的问题。
2. **四通道真机常驻引擎泵（`LiveHostDaemonRuntime`）**：`cc-daemon run` 启动时先核验 `D2-01` 双轨隔离并收割孤儿孙进程组，打开 `SqliteHostStore` 加载已授权设备白名单与历史事件日志，实例化 `MinimalTaskStreamPump`（默认挂载 `MultiHarnessAdapter::system_default()` 四大 CLI）、`ProjectManager`、`HostSettingsController`、`HostPairingCoordinator`、`SecurityPostureAuditor` 与 `PtySessionManager<PortablePtySpawner>`；双向桥接 `Tier0IpcServer`（Unix UDS / Win11 NamedPipe）、可选 `IrohQuicServer`（`--iroh`）与可选 `RelayWssHostServer`（`--relay <WS_URL>`），支持在线命令执行、实时流式 `EventEnvelope` 推送、双向 60fps PTY、启动/周期离线密文信箱拉取即焚与每 `15 s` 本地 `croner` 定时任务巡检。
3. **同机无感发现描述符与优雅停机**：运行期写入 `0o600` 权限的 `<data_dir>/local_host.json` 并支持 `--print-ready-json` 输出结构化就绪信息供桌面壳与集成测试探测；收到 `SIGINT`/`SIGTERM` 后有序关闭监听器、清理 `daemon.sock` 与 `local_host.json` 并释放防休眠守卫。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

本切片为 `Headless-Foundation`，不新增前端界面；CLI 与守护运行时全状态如下：

| 状态 | 触发条件 | 精确 CLI / 运行时表现 | 精确输出文案 / 错误码 | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 全新 `--data-dir` 首次运行 | 自动创建 `0o700` 数据目录、`0o600` `host_identity.json` 与 `host.db` | `--print-ready-json` 输出就绪 JSON | `cc-daemon pair` 或本机桌面壳接入 |
| **2. `Loading`** | 启动收割孤儿进程、加载数据库与绑定监听 | 顺序初始化并打印就绪行（零挂死） | `cc-daemon running (...)` | 进入常驻事件循环 |
| **3. `Ready`** | IPC / 可选 QUIC / 可选 Relay WSS 就绪 | 持续接受 E2EE 握手、配对、命令、PTY 与 Cron 定时 | JSON `{ hostId, alias, ipcSocket, pubkeyEd25519, pubkeyX25519, ... }` | 正常处理客户端请求 |
| **4. `Optimistic / Streaming`** | 活跃 Turn 流式输出与 PTY 数据泵 | 后台任务实时把 `MinimalTaskStreamPump` 广播事件推入 `HostEndpointState` | 单调递增 `event_seq` 帧流 | Turn 完成或中断 |
| **5. `Offline-Queued`** | 宿主机重连 `cc-relay` | 自动拉取 `Sealed Offline Mailbox` 经因果前置校验执行并回签 ACK 即焚 | `OfflineCommandSkipped` 或正常执行事件 | 信箱清空归零 |
| **6. `Error-Recoverable`** | 配对码过期、未授权公钥、Relay 瞬断 | 返回结构化 `AppError`（`PAIRING_TOKEN_EXPIRED` / `DEVICE_REVOKED`）且 Relay 退避重连 | 结构化 `AppError` | 重新生成配对码或等待重连 |
| **7. `Guarded / Disabled`** | `--data-dir` 或 `--ipc-socket` 碰撞 `.cc-agent` | 启动前硬拒绝退出非零状态码（绝不触碰旧目录） | `cc-daemon error: D2-01 isolation violation...` | 修正为 `~/.cc-agent-rs` |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

本切片为纯后端/CLI 守护进程切片，前端无新增控件；CLI 子命令与核心协议命令映射如下：

| 入口 / 命令 | 所属模块 | 前置校验 | 触发的引擎逻辑 | 实时行为与幂等性 | 失败 / 异常回滚 |
|---|---|---|---|---|---|
| `cc-daemon run [FLAGS]` | `bins/cc-daemon` | `D2-01` 路径隔离校验 + 参数非空校验 | `LiveHostDaemonRuntime::start` | 绑定 IPC/QUIC/WSS，后台转发事件流与 Cron 巡检 | 失败不留残缺 socket 或 `local_host.json` |
| `cc-daemon pair [FLAGS]` | `bins/cc-daemon` | 参数校验与 DB 目录创建 | `generate_cli_pairing_offer` | 复用持久 `host_identity.json`，持久化配对槽至 `host.db` | 返回结构化错误，不覆盖已有身份文件 |
| `ClientCommand::CompletePairingHandshake` | `HostEndpointState` + `HostPairingCoordinator` | 校验 `pairing_slot_id` + 一次性 `one_time_token`（5 分钟 TTL、3 错即焚） | 核验/登记 `AuthorizedClient` 并更新实时白名单 | 幂等写入 `host.db` 并发射 `AuthorizedClientUpdated` | 失败返回 `PAIRING_TOKEN_EXPIRED` / `PAIRING_SAS_MISMATCH` 且不授权 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 接入差异
- 本切片不涉及前端布局；传输层同时向桌面端提供 `Tier0IpcServer`（`< 1 ms` 同机 UDS/NamedPipe）与可选 `IrohQuicServer`，向移动端/远程桌面提供 `RelayWssHostServer`（`/ws/e2ee` 盲中继与离线密文信箱）。

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与平滑表现 |
|---|---|
| `cc-daemon pair` 与 `cc-daemon run` 并发运行在不同进程 | 双方通过 SQLite WAL 单写事务共享 `host_settings["active_pairing_slots_json"]` 与只读复用同一 `host_identity.json`；`run` 收到 `CompletePairingHandshake` 时实时重载最新配对槽并原子消费即焚 |
| 桌面端通过 `RevokeAuthorizedClient` 吊销丢失手机时，手机仍连在 WSS/IPC 上 | 宿主机持久化吊销并广播 `AuthorizedClientUpdated { revoked: true }`，触发 `HostEndpointState::revoke_client` 在 `< 100 ms` 内强制断开该公钥一切活跃流 |
| 客户端在宿主机离线时发送 `ClientCommand` 入离线信箱，宿主机重启上线 | `LiveHostDaemonRuntime` 连接 `cc-relay` 后立即拉取密文包，经 `process_offline_mailbox_batch` 幂等与因果校验后执行或发射 `OfflineCommandSkipped`，并向 `cc-relay` 回签 `MailboxAckBurn` |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **Workspace 依赖增量**：零新增外部 Crate（100% 复用既有 `cc-engine`、`cc-transport`、`cc-adapters`、`cc-db`、`cc-crypto`、`cc-protocol`）。
- **新增 Rust `cc-protocol` 类型与枚举（自动 `ts-rs` 导出，保持 `#[serde(default)]` 向后兼容）**：
  - `ErrorCode` 新增 `WasmRuntimeUnavailable`（`WASM_RUNTIME_UNAVAILABLE`）与 `DaemonIpcUnreachable`（`DAEMON_IPC_UNREACHABLE`）；
  - `ClientCommand` 新增 `CompletePairingHandshake { request: PairingHandshakeRequest, #[serde(default)] auto_confirm_sas: bool }`（配对槽校验通过前豁免已授权白名单，校验失败一律拒绝）；
  - 同步更新全部 4 处 `SecretRedactor` 与 `s33_adversarial_security_audit.rs` 穷举匹配。
- **SQLite Schema 变更**：**零 Schema 迁移**（`SUPPORTED_USER_VERSION` 维持 `2`），活跃配对槽与宿主机持久化配置复用既有 `host_settings` 表。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `WASM_RUNTIME_UNAVAILABLE` | PWA `cc-client-wasm` 加载或初始化失败 | `浏览器加密运行时加载失败，请刷新页面或检查静态资源完整性` | `[重新加载运行时]` |
| `DAEMON_IPC_UNREACHABLE` | 桌面端未检测到本机 `cc-daemon run` 本地 IPC | `未连接到本机 cc-daemon 守护服务，请启动服务后重试` | `[复制启动命令]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` Tier-1）

### 6.1 集成测试场景（`crates/cc-engine/tests/s35_daemon_live_runtime.rs`）
- [ ] `s35_persistent_identity_and_shared_pairing_slot`：验证 `0o600` `host_identity.json` 跨进程复用、`generate_cli_pairing_offer` 写入配对槽、`LiveHostDaemonRuntime` 受理 `CompletePairingHandshake` 授权并实时执行 `RegisterProject` / `CreateTask` / `SendTurn` 与流式事件回传、双向 `PtyControlFrame` 通信；
- [ ] `s35_relay_wss_online_rpc_and_offline_mailbox_drain`：拉起进程内真实 `cc-relay` 服务器与 `LiveHostDaemonRuntime --relay`，验证在线 WSS RPC 执行与离线密文信箱自动拉取消费即焚；
- [ ] `s35_isolation_guard_and_binary_subprocess_lifecycle`：验证 `.cc-agent` 隔离硬拒绝，并拉起真实编译的 `cc-daemon run --data-dir <tmp> --print-ready-json` 子进程校验就绪 JSON、UDS Socket、`local_host.json` 及 `SIGTERM` 优雅清理。

### 6.2 自动化验收命令与断言（Tier-1）
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`（0 警告）
- [ ] `cargo test -p cc-protocol -p cc-db -p cc-engine -p cc-daemon -- --test-threads=2`（100% 通过）
- [ ] `npm --prefix apps/client run typecheck`（`ts-rs` 零漂移）+ `ZERO_BANNED_CRATES_PASS` + `ZERO_SECRET_PREFIX_PASS`

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`<pending>`
- **Spec Reviewer（对照本规格卡）**：`Pending`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`Pending`
- **视觉截图抽检结论**：`N/A（Headless-Foundation 切片）`
