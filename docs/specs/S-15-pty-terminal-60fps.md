# 微切片规格卡：`S-15 · portable-pty 拆线程应急终端与 60fps 洪流压测`

- **切片编号**：`S-15`
- **覆盖主流场景（`UC`）**：`UC-07`（随时在任务隔离 Worktree 中手跑命令、查日志、以及点击开发服地址在系统原生浏览器实时预览，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-01`, `B-06`（定位为轻量应急终端而非替代完整 iTerm2/WezTerm/Ghostty 多分屏终端；点击 `http://localhost:PORT` 或局域网地址**一律调用 OS 原生浏览器打开**，严禁内嵌重型无头 iframe / 自研 WebView 预览器与内网端口穿透）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`（闭环 **`SR-10` Tauri 60fps 洪流压测 & 空闲 `< 80 MB` RSS**）
- **前置依赖切片**：`S-10`, `S-14`
- **状态**：`Signed-Off (Auto /goal)`
- **预计代码增量**：`~700 LoC`（`crates/cc-adapters/src/pty.rs`、`crates/cc-client-core/` `tauri::ipc::Channel`、`apps/client/src/features/terminal/`）
- **涉及包与目录**：`crates/cc-adapters/src/pty.rs`、`crates/cc-transport/`、`crates/cc-client-core/`、`apps/client/src/features/terminal/`、`apps/client/e2e/s15-pty-terminal-60fps.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 右侧 `380px` 上下文检查器顶栏正式显露两个 100% 闭环的 Tab：**`Diff 审阅`** 与 **`终端 PTY`**（iOS 顶部分段切换器同步扩展为 **`会话流 | Diff 审阅 | 终端`**）；
  - **`TerminalPane`（`xterm.js` 主题联动终端）**：采用 `JetBrains Mono` 等宽字体与三层语义 Token 同步暗/浅配色，支持 `ResizeObserver` 防抖动态 `resize(cols, rows)`、滚动回溯、选区复制、以及 **`[重启终端]`** 与 **`[清屏]`** 按钮；
  - **可点击本机/局域网 URL 识别器**：自动识别终端输出中的 `http://localhost:PORT`、`http://127.0.0.1:PORT` 与局域网 `http://192.168.x.x:PORT` / `http://10.x.x.x:PORT` 链接，桌面点击一键唤起系统原生浏览器（`B-06`），移动端提供复制或本局域网尝试打开；
  - **移动端快捷按键条**（仅 iOS PWA 渲染，贴合 `visualViewport` 上沿）：提供 `Esc`、`Tab`、`Ctrl+C`、`↑`、`↓` 5 枚 `>= 44×44px` 触控辅助键。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 右栏 `团队与监督` Tab（`S-25`）、右栏 `设计稿` Tab（`S-27`）、Turn 回滚与 PR 交付（`S-16`）、`AGY` 执行器（`S-17`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **双平台零死锁 `portable-pty` 拆线程引擎（`Win11 ConPTY` & `macOS UNIX PTY`）**：`crates/cc-adapters/src/pty.rs` 使用 `portable-pty 0.9.0` 在任务 Worktree 根目录拉起用户默认 Shell（macOS `$SHELL` / Win11 `pwsh.exe` 或 `powershell.exe`），严格分离 **专用阻塞读取线程**、**非阻塞有界写入通道** 与 **独立 `resize` 控制路径**（根治 Windows ConPTY 同步读写与 `resize` 互锁）；每个 PTY 子进程强制绑定 `S-10` `ProcessTreeGuard`，关闭终端或取消任务时 `0` 残留后台开发服或孙进程。
2. **60fps 洪流背压护栏与 `< 80 MB` 空闲内存（`SR-10`）**：终端二进制流经协议 `stream_kind = 3 (PtyData)` 独立传输（桌面走 `tauri::ipc::Channel` 零 JSON 序列化开销；移动端走 E2EE 二进制 WSS 帧），在宿主机与前端侧均设 **`16 ms` 帧合并环形缓冲（背压限流）**，确保面对 `yes` 或 `cargo build -vv` 洪流刷屏时：① 不阻塞 `stream_kind = 1` 的审批与对话流；② Tauri WebView 持续 60fps 滚动且主线程 `> 16 ms` 长任务次数为 `0`；③ 空闲常驻 RSS 严格 `< 80 MB`。
3. **开发服链接零内嵌一键外跳（`B-06`）**：用户在应急终端运行 `pnpm dev` 输出 `http://localhost:5173` 后，直接点击链接即可调用操作系统原生浏览器预览；为 `S-17` CLI 订阅过期直跳本终端运行 `agy login` / `claude login` 奠定现成交互承载面。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（按需未启态）** | 尚未点开当前任务的终端 Tab（懒启动零常驻开销） | 首次切换至 `终端 PTY` 自动启动；若主动关闭会话则呈现 `<EmptyState />` + `[启动工作区终端]` | 标题：`工作区终端已关闭`；说明：`将在当前任务 Worktree 根目录启动隔离 Shell，关闭时自动清理全部子进程。` | 点击 `[启动工作区终端]` 即刻拉起 |
| **2. `Loading`（PTY 初始化）** | 首次切换至 `终端 PTY` 正在绑定 `portable-pty` 与首帧 `cols×rows` | 终端容器内居中轻量单行提示（遵循 `0–150 ms` 无转圈 / `> 150 ms` 显露） | `正在启动任务工作区终端…` | 收到首字节输出进入交互态 |
| **3. `Ready`（交互就绪态）** | Shell 提示符就绪，光标可输入 | 暗/浅主题联动 `xterm.js` 画布 + 顶栏工作目录 `<MiddleTruncate />`、`[清屏]`、`[重启终端]` | `终端运行中` / `清屏` / `重启终端` | 键入命令、点击 `localhost` 链接或切回 Diff Tab |
| **4. `Optimistic / Streaming`** | 命令高速持续输出或正在窗口拖拽 `resize` | `16 ms` 批量刷入 `xterm.js`，高吞吐时顶栏显示轻量背压指示不掉帧 | `正在输出…` | 输出停止回稳，CPU 回归 `0%` |
| **5. `Offline-Queued`** | 宿主机离线时查看 `终端 PTY` Tab | 终端进入只读保留最后屏幕缓冲，顶部呈琥珀黄状态条且禁输入（PTY 不进入离线密文信箱） | `宿主机当前离线 · 交互式终端需要实时连接，恢复在线后可点击重连` + `[立即重连]` | 宿主机重连后点击恢复或自动重连 |
| **6. `Error-Recoverable`** | Shell 启动失败（`PTY_SPAWN_FAILED`）或子进程非零退出 | 终端顶部 `<ErrorBanner />`（三要素） | `终端进程启动失败：未找到默认 Shell（MacBook-Pro）` + `[重新启动终端]` / `终端会话已退出（exit 130）` + `[重启终端]` | 点击 `[重启终端]` 重新绑定新 PTY |
| **7. `Guarded / Disabled`** | 宿主机离线或任务已归档/Worktree 已删除 | 终端输入禁用并明确标明原因 | `任务工作区已清理，无法启动终端` / `宿主机离线，暂不可交互输入` | 恢复连接或切换至活跃任务 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `终端 PTY` Tab | 右栏检查器 / iOS 顶分段 | 选中活跃任务 | 懒调用 `openPty(hostId, taskId, onData)` 建立 `stream_kind = 3` 通道并发送初始 `resize(cols, rows)` | `< 150 ms` 静默建立；`> 150 ms` 显露 `正在启动任务工作区终端…` | 失败呈现 `PTY_SPAWN_FAILED` `<ErrorBanner />` 与 `[重启终端]` |
| `xterm.js` 键盘与粘贴输入 | `TerminalPane` | 通道就绪且在线 | `ptyHandle.write(utf8Bytes)` | `< 16 ms` 本地发帧由远端 PTY 回显 | 断流提示重连不丢已展示回溯缓冲 |
| `容器尺寸变化` | `ResizeObserver` | 通道就绪且 `cols >= 10 && rows >= 4` | `50 ms` 防抖调用 `ptyHandle.resize(cols, rows)` | 平滑重排无 ConPTY 死锁 | — |
| `可点击 URL（localhost / LAN）` | `xterm.js` 链接插件 | 匹配 `http(s)://(localhost\|127.0.0.1\|局域网IP):PORT` | 桌面调原生 OS 浏览器打开；移动提供 `[复制链接]` / 尝试浏览器打开 | `< 16 ms` 触发系统浏览器（绝不内嵌 iframe，`B-06`） | 失败回退复制至剪贴板 |
| `清屏` | `TerminalPane` 顶栏 | 无 | 调用 `xterm.clear()` | `< 16 ms` 清空本地屏幕视图 | — |
| `重启终端` | `TerminalPane` 顶栏 | 宿主机在线 | 关闭旧 `ptyHandle`（触发宿主机 `ProcessTreeGuard` 原子回收）并重新 `openPty` | `< 150 ms` 静默重建 | 失败呈现 `<ErrorBanner />` |
| `Esc / Tab / Ctrl+C / ↑ / ↓` | iOS 快捷按键条（仅移动） | 通道就绪 | 发送对应 VT100 控制字节（`\x1b`, `\t`, `\x03`, `\x1b[A`, `\x1b[B`） | `< 16 ms` 触达远端 Shell | — |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 右栏 `380px` `<SplitPane />` 内与 `Diff 审阅` 共用 Tab 栏（支持拖拽拉宽至 `640px`）；`tauri::ipc::Channel` 零开销二进制帧 | 顶部分段 `会话流 \| Diff 审阅 \| 终端` 满宽呈现，底部紧贴 `visualViewport` 附 5 枚 `>= 44×44px` 快捷辅助键条 |
| **键盘 / 焦点 / 软键盘** | 点击画布即聚焦终端输入，`Cmd/Ctrl+C` 在有选区时复制、无选区时发 `SIGINT`；`Cmd/Ctrl+\` 仍可随时折右栏 | 切换至终端 Tab 禁 `autoFocus` 防误弹软键盘；轻触终端画布弹出键盘，输入层字号 `>= 16px` 禁页面缩放 |
| **资源与省电策略** | 切换至其他 Tab 时按 `10 分钟` 空闲策略保活当前任务 PTY；任务取消即刻 `ProcessTreeGuard` 回收 | 切后台 `visibilitychange` 自动暂停终端字节流推送（服务端保留环形回溯缓冲 `64 KiB`），亮屏恢复流省流量省电 |
| **草稿隔离与脏表单保护（`CS-07`）** | 切回 `Diff 审阅` 或其他任务不销毁正在运行的前台 PTY（按 `taskId` 索引托管） | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与手机端同时打开同一 `taskId` 的 `终端 PTY` Tab | 宿主机按 `taskId` 维护共享 PTY 会话与最近 `64 KiB` 屏幕回放环形缓冲；后接入端立即回放最近屏幕并实时同步镜像输入输出，尺寸以当前最新聚焦输入端为准并附轻量 `多端共享终端` 提示 |
| 终端运行 `yes` 制造每秒 `10 MB` 字符洪流时，用户收到需要立刻批复的 `ApprovalCard` | `stream_kind = 3 (PtyData)` 采用独立低优先级背压通道与 `16 ms` 合并发送，超过单帧水位自动跳帧保留尾端最新输出，绝不阻塞 `stream_kind = 1` 审批帧（`< 50 ms` 照常抵达） |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 完整复用既有 `ClientBridge::openPty` 与 `cc-protocol` 36B 线缆帧 `stream_kind = 3 (PtyData)`；
  - 新增 `PtyControlFrame` 内部控制信令（`Open { task_id, cols, rows }`、`Input { bytes }`、`Resize { cols, rows }`、`Close`、`Exited { exit_code: Option<i32> }`），走 `stream_kind = 3` 零 SQLite 落盘（PTY 字节流绝不写进 `event_log` 污染数据库！）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**（PTY 仅驻留内存环形缓冲，不入库）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `PTY_SPAWN_FAILED` | Worktree 目录已不存在、默认 Shell 不可执行或 OS PTY 句柄耗尽 | `工作区终端启动失败，请确认任务目录存在或重试` | `[重启终端]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-15-pty-interactive-and-url-link`：演示打开 `终端 PTY` Tab、执行命令输出 `http://localhost:5173` 可点击链接、主题暗/浅联动切换、`[清屏]` 与 `[重启终端]`；
- [x] `scenario-15-pty-60fps-flood-no-jank`：连续 3 秒向终端灌入 `60fps` 高频日志洪流，同时触发主栏 `ApprovalCard` 到达，验证无主线程长任务阻塞且审批帧瞬时响应；
- [x] `scenario-15-pty-offline-and-exit-recovery`：模拟进程非零退出 `exit 130` 呈现 `<ErrorBanner />` 与 `[重启终端]`；宿主机离线时切换为只读保留缓冲与 `[立即重连]`。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（验证 `portable-pty` 读写/`resize` 并发 100 次无死锁、关闭 PTY 触发 `ProcessTreeGuard` 孙进程 `0` 残留、`16 ms` 背压合并器高洪流下 `stream_kind = 1` P99 `< 5 ms`、WSS `StreamKind::Pty` 零 `event_log` 写入）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `node apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm --release` `gzip -9 = 383.1 KiB < 400 KiB` + 生产包零泄漏（`PrimitivesLab` / `/__lab` / `__CC_PTY_FLUSH_STATS__` 0 残留）
- [x] 桌面 Tauri 性能与 Playwright 四象限门禁（闭环 **`SR-10`**）：
  - [x] 持续 PTY 刷屏 + 万行 Diff 滚动长任务 `> 16 ms` 次数 `== 0`（`longTasks == []`, `over16MsCount == 0`），桌面空闲 RSS `< 80 MB`
  - [x] 零横向溢出、零 `console.error`、iOS 5 枚快捷辅助键热区 `>= 44×44px` 且无 `团队与监督`/`设计稿` 假 Tab

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`cbc337d` -> `S-15` 提交（`/goal` 自动签收）
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round 6 独立 `research` 评审员 `4c5d882d`，`0` 规格缺陷）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round 6 独立 `research` 评审员 `04955400`，`0` 硬违规）
- **视觉截图抽检结论（4 象限）**：`PASS`（8 张 `@2x` Desktop/iOS × Dark/Light 实机截图已逐张核验，0 裁切/重叠，暗浅语义配色与 5 键移动辅助条完整在屏，详见 `s15-pty-terminal-60fps-review.md`）
