# 微切片规格卡：`S-36 · Web / iOS PWA cc-client-wasm 自动引导、离线壳与 cc-relay 真机实时配对闭环`

- **切片编号**：`S-36`
- **覆盖主流场景（`UC`）**：`UC-17`（零全局工具依赖构建 `cc-client-wasm` ES 模块胶水，生产浏览器与 iOS 主屏幕 PWA 启动时自动初始化 `window.__CC_WASM_RUNTIME__`、加载 `manifest.webmanifest` 与 `sw.js`，通过 `cc-relay --pwa-dir apps/client/dist` 完成真机扫码/短码配对、在线 E2EE WSS 命令收发与离线密文信箱入队/撤回，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-10`, `CS-02`, `CS-10`, `SR-11`（`cc-client-wasm` release `gzip -9` 严守 `< 409,600 B`；零 `cmake`/`git2`/`openssl-sys` 依赖；生产包保持 `ZERO_PROD_LEAK_PASS`，绝不打包任何 Fixture 或 `/__lab` 代码；`sw.js` 绝不缓存 `/ws/e2ee` 或含敏感密文的动态响应）
- **切片类型（`CS-11` / `Q5` 门禁）**：`UI-Visible`（Tier-1 快内环 + Tier-2 单 Spec 真实浏览器 WASM & `cc-relay` + `cc-daemon` 联调冒烟 + 双轴 `/review`）
- **所属里程碑**：`M6`（2/3，闭环 Web / iOS E2EE PWA 生产构建与真机实时配对）
- **前置依赖切片**：`S-02`, `S-04`, `S-05`, `S-35`
- **状态**：`Implemented & Signed Off`（Auto `/goal` · `M6 2/3`）
- **预计代码增量**：`~750 LoC`（`bins/cc-wasm-gen/`、`crates/cc-client-wasm/src/lib.rs`、`scripts/build-pwa-wasm.mjs`、`apps/client/src/bridge/{wasm-bootstrap.ts,live-bridge.ts}`、`apps/client/public/{manifest.webmanifest,sw.js}`、`apps/client/e2e/s36-pwa-live-wasm.spec.ts`）
- **涉及包与目录**：`Cargo.toml`、`bins/cc-wasm-gen/`、`crates/cc-client-wasm/`、`scripts/build-pwa-wasm.mjs`、`apps/client/`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 生产非 Tauri 浏览器/PWA 模式下，当 `cc-client-wasm` 运行时加载失败时在根视图渲染 `<ErrorBanner />`（`WASM_RUNTIME_UNAVAILABLE` 三要素 + `[重新加载运行时]` 一键重试按钮），正常运行态零多余视觉噪音；
  - 既有配对向导与工作台控件在生产 PWA 模式下 100% 接通真实 `cc-client-wasm` + `cc-relay` `/ws/e2ee` 握手、在线命令发送与离线密文信箱入队。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：桌面端本机 `cc-daemon` 一键直连按钮（归属 `S-37`）、`M7` 自进化记忆与自优化控制台（归属 `S-39` / `S-42`）均 0% 渲染。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **零全局依赖可复现 WASM 胶水构建**：新增轻量工作区构建工具 `bins/cc-wasm-gen`（依赖 `wasm-bindgen-cli-support = "=0.2.130"`，纯 Rust 零 `cmake`/`openssl-sys`）与 `scripts/build-pwa-wasm.mjs`（挂载至 `apps/client/package.json` `build:wasm` 与 `prebuild`），自动编译 `cc-client-wasm`、断言 `gzip -9 < 409,600 B` 并输出 ES 模块胶水与 `.wasm` 至 `apps/client/public/wasm/`。
2. **浏览器/PWA 端完整 E2EE WSS RPC 与配对导出**：在 `crates/cc-client-wasm/src/lib.rs` 补充 4 个轻量 `#[wasm_bindgen]` 编解码函数（与 `crates/cc-transport/src/wss.rs` `RelayWssRpcEnvelope` 字节级一致），并由 `apps/client/src/bridge/wasm-bootstrap.ts` 在生产浏览器/PWA 启动时自动初始化并挂载 `window.__CC_WASM_RUNTIME__`，同步注册 `manifest.webmanifest` 与 `sw.js`（支持主屏幕 standalone 安装与 Web Push 唤醒跳转）。
3. **端到端真机配对与命令闭环**：在 `apps/client/src/bridge/live-bridge.ts` 补齐 `mobile_pwa` 模式下真实的 `startPairingHandshake`（经 `/ws/e2ee` 与在线 `cc-daemon run` 完成 `CompletePairingHandshake` 与 6 位 SAS 校验）以及在线 `sendCommand` / 离线 `MailboxEnqueue`；经 `cc-relay --pwa-dir apps/client/dist` 托管后，在真实 Chromium 浏览器打开即可加载编译产出的 Rust WASM 并完成与真实 `cc-daemon run` 的配对与在线状态同步。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 生产 PWA 首次打开且 `wasm` 已就绪、尚无已配对宿主机 | 既有 `<EmptyState />`（`尚未配对宿主机` + `[扫码或输入配对码]`） | `连接一台运行 cc-daemon 的 Mac 或 Win11 宿主机即可开始编排。` | 点击配对向导完成 SAS 配对 |
| **2. `Loading`** | 生产 PWA 冷启动初始化 `.wasm`（通常 `< 100 ms`） | `0–150 ms` 静默无闪烁；超 `150 ms` 显示轻量阶段行内提示 | `正在初始化端到端加密运行时…` | WASM 就绪进入工作台 |
| **3. `Ready`** | `window.__CC_WASM_RUNTIME__` 初始化成功且已配对宿主机在线 | 顶栏连接态徽标 `在线 · Relay WSS` + 全量工作台功能可用 | `已通过端到端加密通道连接至 <HostAlias>` | 正常编排项目与任务 |
| **4. `Optimistic / Streaming`** | 在线发送命令或实时接收 WSS `EventEnvelope` | 三段延迟包络 + 实时解密脱敏事件渲染 | `正在通过加密通道同步指令…` | 收到 Host `CommandAck` 与实时事件 |
| **5. `Offline-Queued`** | 宿主机离线时发送支持排队的指令 | 自动调用 `encode_relay_mailbox_enqueue_packet` 入队 `cc-relay` 并展示离线队列徽标 | `指令已加密入离线信箱（上限 8 MiB），可随时撤回` | 宿主机上线消费或手动撤回 |
| **6. `Error-Recoverable`** | `.wasm` 资源缺失/损坏或浏览器禁用 WebAssembly | `<ErrorBanner />`（`WASM_RUNTIME_UNAVAILABLE` 三要素） | `浏览器加密运行时加载失败，请刷新页面或检查静态资源完整性` + `[重新加载运行时]` | 点击 `[重新加载运行时]` 重新初始化 |
| **7. `Guarded / Disabled`** | WASM 未就绪或缺少宿主机加密公钥时尝试发命令 | 按钮置 `Guarded` 或返回结构化 `AppError` | `加密运行时未就绪，暂不可建立端到端连接` | 重新加载运行时恢复 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 入口 | 所属视图 | 前置校验 | 触发的 `ClientBridge` / WASM 方法 | 本地乐观态与三段延迟包络 | 失败 / 超时回滚 |
|---|---|---|---|---|---|
| `[重新加载运行时]` | `App` 根级 `WASM_RUNTIME_UNAVAILABLE` `<ErrorBanner />` | WASM 启动报错态 | `ensurePwaWasmRuntime({ forceReload: true })` | `< 150 ms` 静默锁；`> 150 ms` 行内阶段文案 | 再次失败保持 `<ErrorBanner />` 并保留诊断摘要 |
| 配对确认（生产 PWA 模式） | `PairingWizardOverlay` | `cc-agent://pair?v=2&...` URI 合法性 `200 ms` 预检 | `live-bridge::startPairingHandshake` → `cc-client-wasm` ECDH/SAS + `/ws/e2ee` `CompletePairingHandshake` | 展示 6 位 SAS 核验并在 Host 确认后切换在线 | 失败呈 `<ErrorBanner />` 且不污染已存宿主机列表 |
| 在线/离线指令发送（生产 PWA 模式） | 全站 Composer / 审批 / 设置 | 宿主机已配对且 WASM 就绪 | `live-bridge::sendCommand` → `encode_relay_wss_command_packet` / `encode_relay_mailbox_enqueue_packet` | 三段延迟包络与草稿零丢失 | 失败或拒签还原草稿并呈结构化 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面浏览器（`1440×900`） | iOS 主屏幕 PWA（`390×844`） |
|---|---|---|
| **启动引导** | 若检测 `window.__TAURI_INTERNALS__` 则跳过浏览器 WASM 引导直接走原生 IPC；纯浏览器访问自动加载 `/wasm/cc_client_wasm_bg.wasm` | 经 `manifest.webmanifest` standalone 启动，自动加载 WASM 与 `sw.js`（避让 `safe-area-inset-*`） |
| **错误横幅交互** | `<ErrorBanner />` 按钮紧凑 `32px` + `:focus-visible` 焦点环 | `<ErrorBanner />` `[重新加载运行时]` 按钮热区 `>= 44×44px` |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| `ensurePwaWasmRuntime()` 在 React 19 StrictMode 下被并发调用两次 | 单飞行 Promise 缓存确保只下载/编译一次 `.wasm`，重复调用共享结果 |
| PWA 配对成功后刷新页面或重开 App | 持久化设备密钥与 `StoredLiveHostRecord` 自动从 `localStorage` 恢复并经 `since_seq` 无缝重连 `/ws/e2ee` |
| `cc-relay --pwa-dir` 升级静态构建后旧 Service Worker 仍在运行 | `sw.js` 采用 `network-first` 处理导航与 `/wasm/` 清单，旧缓存自动清理不卡死新版本 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **Workspace 依赖增量**：仅新增 `bins/cc-wasm-gen` 使用 `wasm-bindgen-cli-support = "=0.2.130"`（严格校验 `ZERO_BANNED_CRATES_PASS`：0 `cmake` / 0 `git2` / 0 `openssl-sys`）。
- **新增 `cc-client-wasm` 导出函数**：
  - `encode_relay_wss_handshake_packet`
  - `encode_relay_wss_command_packet`
  - `decode_relay_wss_rpc_reply_json`
  - `encode_relay_mailbox_enqueue_packet`
- **SQLite Schema 变更**：无（零迁移）。
- **结构化 `ErrorCode`**：复用 `S-35` 新增的 `WASM_RUNTIME_UNAVAILABLE`（已由 `ts-rs` 导出）。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` Tier-1 + Tier-2）

### 6.1 单元测试与实机冒烟剧本
- [x] `s36-pwa-wasm-bootstrap.test.tsx`（Tier-1 Vitest，`5/5` 全绿）：覆盖 WASM 初始化成功挂载 `window.__CC_WASM_RUNTIME__`、失败态渲染 `WASM_RUNTIME_UNAVAILABLE` `<ErrorBanner />` 及点击 `[重新加载运行时]` 恢复、`0–150 ms` 静默/`> 150 ms` 行内提示、State 7 缺失运行时/公钥防护、`mobile_pwa` 真实 `startPairingHandshake` + 在线 `sendCommand` + 离线 `MailboxEnqueue` 往返与重叠重连防竞态；
- [x] `e2e/s36-pwa-live-wasm.spec.ts`（Tier-2 单视口真实浏览器冒烟，`2.9s` 全绿）：拉起真实编译的 `cc-relay --pwa-dir apps/client/dist` 与 `cc-daemon run --relay`，用 Chromium 打开 `http://<relay>/` 验证真实 Rust `.wasm` 加载（`protocol_major() === 2`）、通过 UI 配对向导输入真实 `cc-daemon pair` URI 完成配对并验证宿主机上线 `Ready` 及重载重连！

### 6.2 自动化验收命令与断言
- [x] `npm --prefix apps/client run build`（含 `build:wasm`、`WASM_RAW_BYTES=1,836,770`、`WASM_GZIP_BYTES=409,327 < 409,600`、`tsc --noEmit`、`vite build`、`ZERO_PROD_LEAK_PASS`）
- [x] `node apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `(cd apps/client && npx vitest run --maxWorkers=4)`（`36/36` 文件，`232/232` 用例全绿）
- [x] `cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `cargo test -p cc-protocol -p cc-client-wasm -p cc-wasm-gen`（`146 + 7 + 2` 全绿）+ `ZERO_BANNED_CRATES_PASS`
- [x] Tier-2 单 Spec 冒烟：`(cd apps/client && npx playwright test e2e/s36-pwa-live-wasm.spec.ts)`（`1/1` 通过）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`ec1969c`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（R3 独立审查，`0` 缺陷）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（R3 独立审查，`0` 违规）
- **视觉截图抽检结论**：`Tier-2 实机冒烟通过（四象限全量视觉抽检汇总至 M6 收官 S-37 Tier-3 执行）`
