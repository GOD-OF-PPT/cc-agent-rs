# 微切片规格卡：`S-37 · Tauri v2 桌面原生壳、全量 IPC/Channel 桥接、本机守护一键直连与 macOS .app/.dmg 试用打包（M6 Tier-3 总检）`

- **切片编号**：`S-37`
- **覆盖主流场景（`UC`）**：`UC-17`（交付完整 Tauri v2 桌面原生工程壳 `apps/client/src-tauri`（`cc-desktop`），桥接 `cc-client-core` 全部 `cc_*` 命令、`tauri::ipc::Channel` 实时事件/PTY 推送、`cc-asset://` 协议、系统托盘角标与快捷审批悬浮窗、以及同机 `cc-daemon` 一键 `Tier-0 IPC` 直连入口，并提供 `scripts/package-macos-app.sh` 一键产出 Ad-hoc 签名 `CC-AGENT-RS.app` 与 `CC-AGENT-RS-0.1.0-macos.dmg` 试用安装包，收官 **`M6` 里程碑（3/3）**，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-10`, `CS-02`, `CS-10`, `SR-10`（严禁引入 `cmake`/`git2`/`openssl-sys`；不在源码仓内硬编码商业签名私钥，开箱支持本机 Ad-hoc 签名并允许环境变量可选注入公证身份；严禁将大型二进制 `.app`/`.dmg` 提交至 Git；桌面本机直连入口仅在 `desktop_tauri` 真实检测到本机 `<data_dir>/local_host.json` + `daemon.sock` 时显露，在 `FixtureBridge` 或未启动守护时 0% 渲染，不破坏既有 `S-01`–`S-34` 断言）
- **切片类型（`CS-11` / `Q5` 门禁）**：`UI-Visible`（**`M6` 里程碑 Tier-3 总检**：全量工作区测试 + 真实 `.app`/`.dmg` 构建与 `--self-check` RSS `< 80 MB` 实测 + 四象限 Playwright 回归与高清实机截图抽检 + 双轴 `/review`）
- **所属里程碑**：`M6`（3/3，`M6` 里程碑总收官）
- **前置依赖切片**：`S-31`, `S-35`, `S-36`
- **状态**：`Implemented & Signed Off`
- **预计代码增量**：`~1,400 LoC`（`apps/client/src-tauri/`、`apps/client/src/bridge/{types.ts,live-bridge.ts,fixture-bridge.ts}`、`apps/client/src/features/pairing/PairingWorkspaceView.tsx`、`scripts/package-macos-app.sh`、`apps/client/e2e/s37-desktop-local-attach.spec.ts`）
- **涉及包与目录**：`Cargo.toml`、`.gitignore`、`apps/client/src-tauri/`、`apps/client/src/bridge/`、`apps/client/src/features/pairing/`、`scripts/package-macos-app.sh`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 仅在桌面原生 Tauri v2 模式且 `ClientBridge::detectLocalDaemon()` 探测到同机在线 `cc-daemon` 时，在空态引导卡与配对入口旁显露 **`[一键直连本机 cc-daemon（Tier-0 IPC）]`** 主按钮（调用 `cc_attach_local_daemon`），当本机未启动守护时点击重测给出 `DAEMON_IPC_UNREACHABLE` 三要素 `<ErrorBanner />` 与 `[复制启动命令]`；
  - 桌面原生托盘菜单（`打开主工作台` / `快捷审批悬浮窗` / `退出 CC-AGENT-RS`）与实时角标同步（`cc_sync_native_tray_badge`）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：`M7` 个人「自进化记忆」页签、Composer *MGM* 推荐胶囊与「项目 / CC-AGENT 自优化」控制台（归属 `S-39` / `S-42`）在生产 DOM 中 0% 渲染。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **完整 Tauri v2 桌面原生工程壳（`apps/client/src-tauri`）**：以零 `cmake`/`openssl-sys`/`git2` 依赖组合接入 `tauri 2.11`（`wry` + `tray-icon`）与 `tauri-build 2.6`，启动时后台预热 `WarmedSyntaxHighlighter`、打开本地 `~/.cc-agent-rs/client-replica.db` 与 `0o600` `client_identity.json`，注册全部 `cc_*` Tauri 命令与两条 `tauri::ipc::Channel` 实时推送通道（`cc_subscribe_desktop_events` 与 `cc_open_pty`），接通系统托盘实时角标与快捷审批悬浮窗（`?window=quick-approval`）。
2. **同机零配置开箱体验 + 跨机 SAS 配对并行**：用户在本机运行 `cc-daemon run` 后双击打开 `CC-AGENT-RS.app`，应用通过 `cc_detect_local_daemon` 自动识别本机 `<data_dir>/local_host.json` 与 `daemon.sock`，提供一键 `[一键直连本机 cc-daemon（Tier-0 IPC）]` 毫秒级连入，同时也完整支持扫描/粘贴远程 Mac 或 Win11 的 `cc-daemon pair` 二维码与 6 位 SAS 核验。
3. **一键打包可分发 macOS 试用包并实测 `SR-10` 内存红线**：提供 `scripts/package-macos-app.sh` 一键完成前端生产构建（含 WASM）、Release 编译 `cc-daemon` / `cc-relay` / `cc-desktop`、组装 `CC-AGENT-RS.app`（含内嵌 `cc-daemon` 与 `.icns` 图标）、Ad-hoc 代码签名验签与 `hdiutil` 生成 `CC-AGENT-RS-0.1.0-macos.dmg`，并通过 `cc-desktop --self-check` 实测空闲 RSS `< 80 MB`（`SR-10`）。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 桌面端尚无已配对宿主机 | `<EmptyState />`（若探测到本机守护，额外呈现主按钮 `[一键直连本机 cc-daemon（Tier-0 IPC）]` + 次按钮 `[扫码或输入配对码]`） | `检测到本机 cc-daemon（<Alias>）正在运行，可一键毫秒级直连或配对其他远程宿主机。` | 点击直连或进入配对向导 |
| **2. `Loading`** | 点击 `[一键直连本机 cc-daemon]` 建立本地 IPC 握手 | 三段延迟包络：`0–150 ms` 静默锁 / `150 ms–5 s` 行内阶段文案 / `> 5 s` 取消逃生舱 | `正在通过本机 Tier-0 IPC 连接 cc-daemon…` | 连接成功进入工作台 |
| **3. `Ready`** | 已通过 `Tier-0 IPC` 连入本机或远程宿主机 | 顶栏连接徽标 `Tier-0 IPC · <1ms` + 完整工作台 + 系统托盘角标实时同步 | `本机直连 · Tier-0 IPC` | 正常编排项目、任务与 PTY |
| **4. `Optimistic / Streaming`** | 桌面端经 `tauri::ipc::Channel` 实时接收流式事件与 60fps PTY | 零轮询直推，主线程长任务 `> 16 ms == 0` | 实时渲染流式消息、工具微胶囊与审批卡 | Turn 结束或关闭 PTY |
| **5. `Offline-Queued`** | 本机或远程宿主机停止运行 | 顶栏切换离线态，离线信箱排队指令保留并可撤回 | `宿主机已断开，指令已入离线队列等待重连` | 重新启动 `cc-daemon run` 自动追平 |
| **6. `Error-Recoverable`** | 本机 `daemon.sock` 已失效或守护中途退出 | `<ErrorBanner />`（`DAEMON_IPC_UNREACHABLE` 三要素） | `未连接到本机 cc-daemon 守护服务，请启动服务后重试` + `[复制启动命令]` / `[立即重连]` | 启动守护后重连 |
| **7. `Guarded / Disabled`** | 正在连接本机守护防重复点击 | 按钮锁定（`< 150 ms` 零转圈） | `正在连接本机守护进程…` | 完成或失败复位 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 入口 | 所属视图 | 前置校验 | 触发的 `ClientBridge` / Tauri IPC | 本地乐观态与三段延迟包络 | 失败 / 超时回滚 |
|---|---|---|---|---|---|
| `[一键直连本机 cc-daemon（Tier-0 IPC）]` | 桌面空态引导 & 宿主机切换器 | `detectLocalDaemon() !== null` | `attachLocalDaemon()` → `cc_attach_local_daemon` | `< 150 ms` 静默锁；`> 150 ms` 阶段文案；`> 5 s` 取消逃生舱 | 失败呈 `DAEMON_IPC_UNREACHABLE` `<ErrorBanner />` 并可复制启动命令 |
| 系统托盘菜单「快捷审批悬浮窗」 | macOS 原生系统托盘 | 主应用运行中 | Tauri Tray 事件切换 `quick-approval` 窗口显示/聚焦 | `< 16 ms` 弹出/聚焦悬浮窗 | 窗口关闭后点击再次新建或显示 |
| 桌面实时事件/连接/配对订阅 | `live-bridge.ts`（`desktop_tauri`） | `window.__TAURI_INTERNALS__` 存在 | `cc_subscribe_desktop_events`（`tauri::ipc::Channel`） | 实时推送事件批次更新本地投影与托盘角标 | 通道断开时自动重订阅 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **本机守护直连** | 探测 `~/.cc-agent-rs/local_host.json` 显露 `[一键直连本机 cc-daemon]` 并走 `Tier-0 IPC` | 移动端无本机 `cc-daemon`，0% 渲染本机直连按钮（严守 `CS-02`） |
| **系统托盘与悬浮窗** | 启用原生系统托盘实时角标与全局置顶快捷审批窗 | 移动端使用 Web Push + 应用内底部导航「收件箱」Tab |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端本地直连与 iPhone 远程 PWA 同时操作同一宿主机 | 双方均通过 `HostEndpointState` 接入同一 `SqliteHostStore` 单写 Actor，事件按单调 `event_seq` 广播至全部桌面 Channel 与 PWA WSS 连接，`< 100 ms` 零分歧收敛 |
| `local_host.json` 残留但旧 `cc-daemon` 进程已崩溃退出 | `cc_detect_local_daemon` 探测 Unix Socket 可连通性（或 PID 存活）；失效时静默忽略陈旧文件不误显幽灵按钮，若直连瞬间掉线则返回 `DAEMON_IPC_UNREACHABLE` |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **Workspace 依赖增量**：仅在 `apps/client/src-tauri` 引入 `tauri = { version = "2.11", default-features = false, features = ["wry", "tray-icon"] }` 与 `tauri-build = "2.6"`（严格校验 `ZERO_BANNED_CRATES_PASS`：0 `cmake` / 0 `git2` / 0 `openssl-sys`）。
- **新增 `ClientBridge` 可选本机探测方法**：
  - `LocalDaemonDescriptor { hostId: string; hostAlias: string; ipcSocketPath: string; pubkeyEd25519Hex: string }`
  - `detectLocalDaemon?(): Promise<LocalDaemonDescriptor | null>`
  - `attachLocalDaemon?(): Promise<HostSummary>`
- **SQLite Schema 变更**：无（桌面端直接打开既有 `SqliteClientReplicaStore` `client-replica.db`）。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11` M6 Tier-3 总检）

### 6.1 确定性剧本与打包验收
- [x] `s37-desktop-local-attach.spec.ts`：覆盖桌面空态探测本机 `cc-daemon` 显露一键直连按钮、点击直连进入就绪态、`DAEMON_IPC_UNREACHABLE` 错误三要素与一键复制启动命令、以及 iOS 视口 0% 渲染本机直连入口；
- [x] `scripts/package-macos-app.sh` 实机打包验收：产出 `target/release/bundle/macos/CC-AGENT-RS.app`（`47M`，`codesign --verify` 通过、`cc-desktop --self-check` 退出码 `0` 且 `idleRssBytes=30,769,152 < 83,886,080`，`29.34 MiB`）与 `target/release/bundle/dmg/CC-AGENT-RS-0.1.0-macos.dmg`（`24M`，`hdiutil verify` 通过）。

### 6.2 `M6` Tier-3 全量自动化验收门禁
- [x] `cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `cargo test --workspace -- --test-threads=2`（100% 通过）
- [x] `ZERO_BANNED_CRATES_PASS` + `WASM_GZIP_BYTES=409,327 < 409,600` + `ZERO_SECRET_PREFIX_PASS`
- [x] `node apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `npm --prefix apps/client run typecheck` + `(cd apps/client && npx vitest run --maxWorkers=4)`（37/37 文件，239/239 用例）+ `npm --prefix apps/client run build` (`ZERO_PROD_LEAK_PASS`)
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）并行回归（`s36-pwa-live-wasm.spec.ts`、`s37-desktop-local-attach.spec.ts`、`s34-shadow-burnin-cutover.spec.ts` `10/10` 通过）+ 高清 `@2x` 四象限视觉抽检通过

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`3c2bfa4`
- **Spec Reviewer（对照本规格卡）**：`PASS (0 defects)` — 终审 [S-37 Spec Reviewer R4](conversation://76fb3603-bb05-41ba-be03-42098b64d9fc)（历经 [R1](conversation://b35b4910-1084-4f80-982f-fcddc20848b1) / [R2](conversation://2baa79b6-e58c-44d7-87ab-61848d41b1bc) / [R3](conversation://63a4d6e8-17db-4246-a8c0-1f7152107108) 全量闭环整改）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS (0 blocking violations)` — 终审 [S-37 Standards Reviewer R4](conversation://3e656d4b-3c7b-428e-a8a3-d6692dd9282b)（历经 [R1](conversation://44e499a0-9f53-49c1-bd24-7195ddba7222) / [R2](conversation://d0741af4-fcfa-4f33-b543-9b82cb2b6e80) / [R3](conversation://9aab8d4c-1ae7-4012-83d0-86469683ae26) 全量闭环整改）
- **视觉截图抽检结论（4 象限）**：`PASS`（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light` `@2x` 6 张截图目视审检通过；`CC-AGENT-RS.app=47M`、`CC-AGENT-RS-0.1.0-macos.dmg=24M`、`idleRssBytes=30,769,152` `29.34 MiB < 80 MiB`）
