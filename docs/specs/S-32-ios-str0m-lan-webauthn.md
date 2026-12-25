# 微切片规格卡：`S-32 · iOS 局域网 str0m WebRTC DataChannel 直连升级（零 VPS 流量）与 WebAuthn / Face ID 本地解锁门禁`

- **切片编号**：`S-32`
- **覆盖主流场景（`UC`）**：`UC-16`（iPhone 主屏幕 PWA 在家庭 Wi-Fi 下经由既已鉴权的 E2EE 通道与宿主机纯 Rust `str0m 0.26.0` ICE-lite 端点自动完成 WebRTC DataChannel 局域网直连升级，切通后公网 VPS 中继流量降至 `0`、失败或切 5G 无感维持/秒级回落 WSS 零断流；同时提供归属 `Client-Local` 的 WebAuthn / Face ID 生物识别本地锁屏门禁，正式收官 **`M4` 里程碑（4/4）**，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)、[docs/functional-details-spec.md](../functional-details-spec.md) `FD-6` §6.3 & `FD-7` §7.1 及 [docs/roadmap-rs.md](../roadmap-rs.md) §3 `M4`）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-06`, `B-07`, `SR-03`, `CS-02`, `CS-10`（纯 Rust `str0m = { version = "0.26.0", default-features = false, features = ["rust-crypto"] }` **严格仅运行于原生宿主机侧 `cc-transport`，绝不编入 `cc-client-wasm`**，确保 WASM `gzip -9 < 409,600 B` 且零 `cmake`；DataChannel 上承载的所有业务消息仍强制经 `cc-client-wasm` L0 36B 路由头 + `ChaCha20-Poly1305` 双层加密；WebAuthn / Face ID 门禁严格属于 `Client-Local` 本地配置（存于本机 `pinned_vault` / `localStorage`，绝不同步至宿主机或中继，也不引入云端账号密码）；本切片为 **`M4` 里程碑收官节点（4/4）**，严禁提前渲染 `S-33` 安全基线自检卡或 `S-34` v1 导入/切流面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单；**`M4` 里程碑收官总签收节点**）
- **所属里程碑**：`M4`（4/4，闭环 **`SR-03` 局域网零 VPS 流量与 `M4` 里程碑收官**）
- **前置依赖切片**：`S-02`, `S-04`, `S-05`, `S-29`, `S-30`, `S-31`
- **状态**：`Signed-Off`（Auto `/goal` 自动签收 · `M4` 4/4 里程碑正式收官）
- **预计代码增量**：`~1,100 LoC`（`crates/cc-transport/src/webrtc_lan.rs`、`crates/cc-client-core/src/connection.rs`、`apps/client/src/features/security/`、`apps/client/src/bridge/webrtc-lan.ts`、`apps/client/e2e/s32-ios-str0m-lan-webauthn.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,frame.rs,error.rs}`、`crates/cc-transport/Cargo.toml`、`crates/cc-transport/src/{webrtc_lan.rs,router.rs,types.rs,lib.rs}`、`crates/cc-client-core/src/connection.rs`、`apps/client/src/bridge/`、`apps/client/src/features/{security,connection,settings,pairing}/`、`apps/client/e2e/s32-ios-str0m-lan-webauthn.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **顶栏连接状态胶囊与连接详情 Popover 升级解锁 `str0m` 局域网直连指示**：
    - 当 iOS PWA 成功在局域网切通 `str0m` WebRTC DataChannel 时，顶栏路由徽标显露 `局域网直连 (str0m · <RTT> ms)`（翡翠绿语义 Token、`tabular-nums`），连接详情浮层展示当前直连模式、本会话已节省的中继流量占比（`tabular-nums`）与 `[重新探测局域网直连]` 按钮；
    - 在 `cc-client-core::list_pending_upgrade_capabilities` 正式解除 `supports_str0m_lan` 保留位，旧版未支持 `str0m` 的宿主机在 `Host Doctor` 温和提示升级；
  - **「本机安全与 Face ID 门禁（`BiometricLockSettings`）」与全屏隐私锁屏层（`AppBiometricLockScreen`）**（位于「环境体检与设置中心 → 本机安全」独立 `Client-Local` 区，明确标注 `仅对当前设备生效，不同步至宿主机`）：
    - 启用/停用本机 WebAuthn / Face ID（Touch ID）锁屏开关、超时策略单选组（`切后台立即锁定` / `离开 1 分钟` / `离开 5 分钟`）与 `[立即锁定验证]` 按钮；
    - 锁屏时卸载/遮蔽全部敏感工程流与审批 DOM，呈现简洁高对比锁屏界面，提供主按钮 **`[使用 Face ID / 生物识别解锁]`**（移动端 `>= 48px`）、错误恢复重试与零死胡同兜底逃生舱 **`[清除本机缓存并重新配对]`**（强制经 `<Button armToConfirm />` 3 秒复位，以防设备通行密钥被系统移除后永锁）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：安全基线自检卡（`S-33`）、只读 v1 项目清单导入助手与 7 天影子压测切流核对单（`S-34`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **纯 Rust `str0m 0.26.0` Make-Before-Break 局域网直连升级（零 VPS 流量）**：宿主机 `crates/cc-transport/src/webrtc_lan.rs` 基于 `str0m`（`default-features = false, features = ["rust-crypto"]`）监听局域网 ICE-lite UDP 端点并广播 `HostCapabilities.supports_str0m_lan = true`；iOS Safari PWA 在已鉴权的 Tier-3 WSS 会话内后台发起 E2EE 签名的 `WebRtcLanOffer` / `WebRtcLanAnswer` SDP 交换（单次探测预算 `<= 1,500 ms`，绝不阻塞主连接），经浏览器标准 `RTCPeerConnection` + 有序二进制 `RTCDataChannel` 完成首帧 L0 AEAD Ping/Pong 校验后原子切换至 `Tier-1 LAN (str0m WebRTC)`，后续流式事件与审批直走家庭 Wi-Fi 局域网（公网 VPS 流量为 `0`），按 `since_seq` 零丢包衔接；切出 Wi-Fi 进 5G 或 UDP 被阻断时 `< 2 s` 静默无感维持/回落至 Tier-3 WSS，不弹红框不丢字。
2. **设备本地 WebAuthn / Face ID 生物识别锁屏门禁（`Client-Local`）**：用户在 iPhone 或 Mac 的「设置 → 本机安全」开启 Face ID / Touch ID 解锁门禁（调用 `navigator.credentials.create` 注册设备绑定平台认证器凭证并仅存于本机 `pinned_vault` / `localStorage`）；当 PWA 切后台超时返回或点击 `[立即锁定]` 时，立即展示全屏锁屏遮罩隐藏所有源码与审批上下文，同时后台 E2EE 同步游标保持增量追平，通过 `navigator.credentials.get({ userVerification: "required" })` 瞬时解锁复原原页面与未提交草稿。
3. **`M4` 里程碑（4/4）总收官验证**：验证多主机并发连接池、统一待办收件箱、单任务静音、7 列全局看板、全局额度大盘、归档与脏保护 Worktree GC、`⌘/Ctrl+K` FTS5 `< 10 ms` 检索、桌面 Vibrancy/托盘/悬浮审批窗以及 iOS `str0m` 局域网直连 + Face ID 门禁 100% 闭环，且 `M5` 未来 UI 0% 渲染。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（未启用生物识别门禁 / 非局域网环境）** | 设备未开启 Face ID 门禁，或当前在 5G 蜂窝网络 | 设置区展示说明与单主开关 `[启用 Face ID / 生物识别锁屏]`；连接详情温和显示 `当前经中继通道加密连接` | `开启后，切后台或超过空闲时长返回时需验证本机 Face ID / Touch ID 解锁（仅本机生效）` | 开启开关或回家连入 Wi-Fi 自动探测 |
| **2. `Loading`（局域网 `str0m` 探测中 / Face ID 唤起中）** | 点击 `[重新探测局域网直连]` 或触发 WebAuthn 生物识别弹窗 | `str0m` 探针严格后台静默执行不中断当前 WSS 流（`0–150 ms` 静默锁 / `150 ms–1.5 s` 行内阶段文案 / 达 `1.5 s` 硬预算自动回落 WSS）；WebAuthn 验证走标准三段包络（`0–150 ms` 静默锁 / `150 ms–5 s` 行内提示 / `> 5 s` `[取消并重试]` 逃生舱） | `正在后台探测局域网 str0m 直连通道…` / `正在等待系统 Face ID / 生物识别验证…` | 自动升级直连 / 静默维持 WSS，或完成/取消验证 |
| **3. `Ready`（`str0m` 局域网直连生效 & 门禁就绪）** | 局域网 DataChannel 握手并完成 E2EE Ping/Pong 校验，门禁已开启 | 顶栏展示翡翠绿 `<Badge tone="success">局域网直连 · 1.4 ms</Badge>`（`tabular-nums`）；设置区显示已绑定本机平台通行密钥与超时策略 | `局域网直连已生效（str0m WebRTC），当前实时数据流不经 VPS 中继` | 切 5G 无感回落 WSS，或点击 `[立即锁定验证]` |
| **4. `Optimistic / Streaming`（Make-Before-Break 无感切换 / 锁屏后台追平）** | Wi-Fi ⇄ 5G 切网触发路由升降级，或锁屏期间新事件到达 | 路由徽标平滑切换，工程流与滚位 0 闪烁、0 断流；锁屏界面的低噪角标仅展示通用计数（**绝不泄露业务明文标题**） | `已无缝切回加密中继通道，事件序号连续无丢包` / `应用已锁定 · 请验证身份后查看` | 自动稳定或解锁进入 |
| **5. `Offline-Queued`** | 宿主机离线时查看本地锁屏或切网状态 | Face ID 锁屏 100% 离线可用（零网络依赖）；离线期间待发指令照常经 `S-05` 离线信箱排队 | `宿主机离线，本机生物识别门禁照常工作，待发指令已暂存离线信箱` | 解锁查看缓存或等待宿主机上线 |
| **6. `Error-Recoverable`** | 用户取消 Face ID 弹窗、系统生物识别失败、或浏览器不支持平台认证器（`WEBAUTHN_UNSUPPORTED` / `WEBAUTHN_VERIFICATION_FAILED`） | 锁屏/设置区呈 `<ErrorBanner stacked />`（三要素）+ `[重试生物识别解锁]`；若系统密钥丢失则提供 `Arm-to-Confirm` 兜底重置 | `生物识别验证未完成，请重试或检查系统 Face ID 权限` + `[重试生物识别解锁]` | 重试解锁或经 `Arm-to-Confirm` 清除重置 |
| **7. `Guarded / Disabled`** | 设备浏览器不支持 `PublicKeyCredential` 平台认证器，或旧宿主机 `supports_str0m_lan == false` | 开关置 `<Button disabledReason="..." />`；旧宿主机不显示直连探测按钮并在体检提示升级 | `当前浏览器环境不支持本机 WebAuthn 生物识别认证器` / `当前宿主机版本暂不支持 str0m 局域网直连，请升级 cc-daemon` | 在支持的设备使用或升级宿主机 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `重新探测局域网直连` | 连接详情浮层（当 `capabilities.supportsStr0mLan === true`） | 宿主机在线（非离线） | `ClientBridge::probeLanDirect(hostId)` 触发后台 `str0m` SDP Offer/Answer 探针（`1,500 ms` 硬预算，Make-Before-Break 不中断 WSS） | `< 150 ms` 静默锁；`150 ms–1.5 s` 行内阶段文案；达到 `1.5 s` 硬预算自动超时收敛并无感维持 WSS（绝不卡死进入 `> 5 s` 挂起） | 探针失败无感维持 WSS 并展示温和说明（非阻断错误） |
| `启用 / 关闭 Face ID 锁屏开关` | 设置中心「本机安全」区（`Client-Local`） | 浏览器支持平台认证器（`isUserVerifyingPlatformAuthenticatorAvailable()`） | 开启时调用 `navigator.credentials.create` 注册本机平台凭据并写入 `pinned_vault` / `localStorage`；关闭前需先完成一次生物识别验证 | `< 150 ms` 静默锁；`150 ms–5 s` 行内提示 `正在等待系统 Face ID / 生物识别验证…`；`> 5 s` 浮现 `[取消并恢复原开关态]` | 取消或失败保持原开关状态并呈 `<ErrorBanner />` |
| `空闲自动锁定超时单选组` | 设置中心「本机安全」区 | 已开启生物识别锁屏 | 纯本地持久化超时策略（`0s` 切后台即锁 / `60s` / `300s`）至 `pinned_vault` / `localStorage` | `< 16 ms` 生效 | 无副作用 |
| `立即锁定验证` | 设置中心「本机安全」区 / 顶栏快捷入口（开启后） | 已开启生物识别锁屏 | 立即切入 `<AppBiometricLockScreen />` 遮蔽工作台 DOM（保留未提交草稿与同步连接） | `< 16 ms` 锁定 | 无副作用 |
| `使用 Face ID / 生物识别解锁` | `<AppBiometricLockScreen />` | 已注册本机凭证 | 调用 `navigator.credentials.get({ userVerification: 'required' })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在验证本机生物识别凭证…`；`> 5 s` 浮现 `[取消并重试验证]`（同时保留底部 `Arm-to-Confirm` 兜底重置入口）；通过后 `< 16 ms` 恢复原视图与全部草稿 | 取消/失败停留锁屏并呈 `<ErrorBanner />` 与一键重试 |
| `清除本机缓存并重新配对`（`Arm-to-Confirm` 3s 复位） | `<AppBiometricLockScreen />` 底部兜底区 | 强制 3 秒二次武装确认 | 清除本机锁屏配置、本地副本与配对密钥，安全退回初始配对空态（绝不留永锁死胡同） | `< 16 ms` 重置 | 无副作用 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 桌面端已优先直连 Tier-0 IPC / Tier-1 `iroh` QUIC，连接详情可观测宿主机 `str0m` 能力就绪态；支持可选 Touch ID / Windows Hello 本地锁屏设置（居中 `420px` 锁屏卡片） | iOS PWA 在同 Wi-Fi 下自动发起 `str0m` WebRTC 局域网直连升级，顶栏紧凑呈现 `局域网直连` 翡翠绿胶囊；全屏 Face ID 锁屏严格避让 `env(safe-area-inset-top/bottom)`，解锁主按钮全宽 `>= 48px`，兜底重置按钮 `>= 44px` |
| **键盘 / 焦点 / 软键盘** | 锁屏期间拦截全部全局快捷键（`⌘K`、`⌘↵` 等严禁穿透执行后台审批！）；解锁后焦点安全恢复 | 锁屏期间禁 `autoFocus`、拦截触摸穿透，确保隐私零泄露 |
| **破坏性确认** | 兜底重置强制 `<Button armToConfirm />`（3s 自动复位） | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 锁定/解锁循环 100% 保留所有 `hostId + taskId` 未提交 Composer、Diff 与表单草稿 | 同左（草稿持久于 `pinned_vault`） |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| iPhone 从家庭 Wi-Fi 走出门切入 5G 蜂窝网络，`str0m` UDP 通道中断 | 客户端监测 DataChannel 关闭/心跳超时 `< 2 s` 原子回落 Tier-3 WSS 并携带本地最大 `last_event_seq` 发起 `since_seq` 补发，0 丢失事件、0 重复消息、0 红框报错 |
| 家庭 Wi-Fi 存在客户端隔离（AP Isolation）或企业防火墙阻断局域网 UDP | `str0m` 探针在 `1,500 ms` 预算内静默放弃，连接全程由既有 Tier-3 WSS 承载，用户零感知中断 |
| 锁屏状态下后台持续收到新审批与流式事件 | `cc-client-wasm` Worker 照常按 `(host_id, event_seq)` 增量解密落库，锁屏界面严禁渲染任何业务明文（仅显示中性锁图标与总计数），解锁后 `< 16 ms` 呈现最新权威状态 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **Workspace 依赖确认（零新增 `cmake` / `deny.toml` 合规）**：
  - 复用根 `Cargo.toml` 已冻结的 `str0m = { version = "0.26.0", default-features = false, features = ["rust-crypto"] }`，**仅添加至 `crates/cc-transport/Cargo.toml`**（严禁加入 `cc-protocol` 或 `cc-client-wasm`，确保 WASM `gzip -9 < 409,600 B` 与 `ZERO_BANNED_CRATES_PASS`）。
- **新增/变更 Rust `cc-protocol` 与 `cc-transport` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - `HostCapabilities.supports_str0m_lan` 在宿主机默认置 `true`，`cc-client-core::list_pending_upgrade_capabilities` 正式检测该位；
  - `HostConnectionSnapshot` 以 `#[serde(default)]` 新增 `lan_transport_kind: Option<String>`（如 `Some("str0m_webrtc")` / `Some("iroh_quic")` / `None`）与 `relay_bytes_offloaded: u64`；
  - 在 `crates/cc-protocol/src/frame.rs` 新增 `RtcSignalFrame::{WebRtcLanOffer { sdp: String, nonce_hex: String }, WebRtcLanAnswer { sdp: String, accepted: bool }}`，**显式绑定至已冻结的 `StreamKind::Rtc`（`stream_kind = 5`）**，严格在既有 E2EE 鉴权通道内交换，防止未授权局域网扫描；
  - `ClientBridge` 新增可选局域网探测触发接口 `probeLanDirect?(hostId: string): Promise<HostConnectionSnapshot>`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**（`SUPPORTED_USER_VERSION` 维持 `2`）；WebAuthn 锁屏配置严格为 `Client-Local`（存本机 `pinned_vault` / `localStorage`）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `WEBAUTHN_UNSUPPORTED` | 当前环境不支持平台生物识别认证器 | `当前浏览器环境不支持本机 Face ID / 生物识别锁屏` | `[关闭此提示]` |
| `WEBAUTHN_VERIFICATION_FAILED` | 用户取消或系统生物识别验证失败 | `生物识别验证未通过，请重新验证以解锁工作台` | `[重试生物识别解锁]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-32-str0m-lan-direct-upgrade-and-5g-fallback`：模拟 iOS PWA 先经 Tier-3 WSS 建连 → 同 Wi-Fi 自动完成 `str0m` WebRTC DataChannel 局域网升级（断言顶栏切为 `局域网直连 (str0m)` 且 VPS 流量增量 `== 0`）→ 模拟切 5G 断开 UDP，断言 `< 2 s` 无感回落 Tier-3 WSS 且 `event_seq` 连续 0 丢包；
- [x] `scenario-32-webauthn-faceid-lock-and-draft-preservation`：在设置中心启用本机 WebAuthn / Face ID 锁屏 → 输入 Composer 未提交草稿 → 触发立即锁定 → 断言敏感工作台 DOM 已遮蔽且全局快捷键 `⌘K` 被拦截 → 模拟生物识别失败展示 `<ErrorBanner />` → 模拟验证成功瞬时解锁并 100% 保留未提交草稿 → 验证 `Arm-to-Confirm` 兜底重置路径；
- [x] `scenario-32-m4-milestone-exit-audit`（**`M4` 4/4 里程碑出口总检**）：校验多主机连接池、统一收件箱、单任务静音、7 列全局看板、全局额度大盘、归档与脏保护 Worktree GC、`⌘/Ctrl+K` FTS5 检索、桌面 Vibrancy/悬浮审批窗及 `str0m` + Face ID 全部闭环，且 `M5` 未来入口（`安全基线自检`、`导入 v1 项目`、`7 天影子压测`）**0% 渲染**（严守 `CS-02`）。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace -- --test-threads=2` 100% 通过（含 `cc-transport` 真实纯 Rust `str0m 0.26.0` 本地双端 UDP 回环 ICE/DTLS/SCTP DataChannel E2EE 帧收发、全双工 `StreamKind::Pty`、1-bit 篡改拦截、单预算 `1,500 ms` 探针与 `< 2 s` 断连回落测试）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 = 394,483 B < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`（解锁主钮 `>= 48px`）、输入字号 `>= 16px`
  - [x] **`M4` 里程碑出口总检**：`S-29`–`S-32` 全部功能 100% 闭环且 `M5` 未显露入口 0% 渲染

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`d2f224e`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round 10，`0` defects；验证纯 Rust 零 `cmake` `str0m 0.26.0` UDP ICE-lite/DTLS/SCTP + 双层 L0 AEAD + 全双工 `StreamKind::Pty` + `1,500 ms` 单预算 + `< 2 s` 静默回落 WSS + `SR-03` 零 VPS 流量 + Client-Local WebAuthn / Face ID 锁屏零明文遮蔽 + 跨窗同步 + 完备本地缓存清空与竞态防复活）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round 10，`0` violations；验证 `check-ui-standards.mjs` 0 违规、Vitest `33/33` 文件 `214/214` 测试全绿、WASM `394,483 B < 409,600 B`、`ZERO_BANNED_CRATES_PASS`、`ZERO_PROD_LEAK_PASS`、移动端 `>= 48px` 解锁热区与 0 未捕获 Promise 拒绝）
- **视觉截图抽检结论（4 象限）**：`PASS`（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light` 共 12 张 `@2x` 截图经高清实视审验：`str0m` 直连胶囊与连接详情浮层排版完整无截断、本机安全设置区 `Client-Local` 标识清晰、锁屏界面高对比零业务明文泄露且 `M5` 未来 UI 0% 渲染）
