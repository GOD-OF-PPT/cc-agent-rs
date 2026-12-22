# CC-AGENT-RS 原子垂直微切片总索引与渐进式 UI 显露计划（`S-01` ~ `S-28`）

- **文档版本**：v1.1（`/grill-me` `Q1`–`Q5` 终审锁版）
- **治理基线**：[CODING_STANDARDS.md](../../CODING_STANDARDS.md)（`CS-01`–`CS-12`）｜ [docs/specs/_TEMPLATE.md](_TEMPLATE.md)
- **上游蓝图**：[docs/roadmap-rs.md](../roadmap-rs.md)（`M0`–`M5`）｜ [docs/domain-spec.md](../domain-spec.md)（`GAS-01`–`GAS-04`）｜ [docs/ui-design-spec.md](../ui-design-spec.md)（`D2-11`）

> **核心纪律**：严禁以整块 `M0`–`M5` 粗粒度直接编码。所有开发必须以本表中的 **28 张原子微切片（`S-01` ~ `S-28`）** 为唯一施工单元；每张切片动工前必须落盘对应的五维穷举规格卡 `docs/specs/S-XX-*.md`，且严格遵循 **Zero-Stub 零假控件铁律（`CS-02`）** 与 **双轴独立审查门禁（`CS-12`）**。

---

## 一、 全项目微切片依赖主干图（`S-01` → `S-28`）

```mermaid
flowchart TD
    subgraph M0["M0 骨架、受控原语与 E2EE 通信底座 (S-01 ~ S-06)"]
        S01["S-01 Workspace 与 10 大受控原语实验室"]
        S02["S-02 L0 36B 线缆帧、AEAD 与 WASM Worker"]
        S03["S-03 cc-db 单写 Actor 与异步 FTS5"]
        S04["S-04 设备配对 SAS 核验与吊销闭环"]
        S05["S-05 四级路由、cc-relay 信箱与 VAPID"]
        S06["S-06 剧本回放剧场与最小无气泡流"]
        S01 --> S02 --> S03 --> S04 --> S05 --> S06
    end

    subgraph M1["M1 单机深度编码闭环与 Win11 对等 (S-07 ~ S-13)"]
        S07["S-07 Project 注册与路径规范化"]
        S08["S-08 Task 生命周期与 Worktree 互斥守卫"]
        S09["S-09 30+ 护栏、进程树强杀与 Win11 服务"]
        S10["S-10 Claude 适配器与工具归并微胶囊"]
        S11["S-11 3 秒审批卡、原地改写与多端抢批"]
        S12["S-12 AGY ACP 与两阶段视口万行 Diff"]
        S13["S-13 portable-pty 60fps 低延迟终端"]
        S06 --> S07 --> S08 --> S09 --> S10 --> S11 --> S12 --> S13
    end

    subgraph M2["M2 四大 Harness、额度治理与无损热切 (S-14 ~ S-18)"]
        S14["S-14 Codex app-server 适配器与配额"]
        S15["S-15 Droid ACP 15s 预算与双池 Channel"]
        S16["S-16 opus-5.5 互通组与防假限流引擎"]
        S17["S-17 权威 /handoff 热切与安全点切回"]
        S18["S-18 外部会话发现、锁保护与无损接管"]
        S13 --> S14 --> S15 --> S16 --> S17 --> S18
    end

    subgraph M3["M3 Goal 2.0、5 角色本地 rmcp 与多模态 (S-19 ~ S-23)"]
        S19["S-19 Goal 2.0 棘轮、Verify Gate 与 HUD"]
        S20["S-20 本地 rmcp 隔离服务与 DAG 计划卡"]
        S21["S-21 5 角色 Team Template 与派发拓扑"]
        S22["S-22 只读监督者无状态唤醒与单飞行锁"]
        S23["S-23 零 Key 生图读图与本地 Cron 补偿"]
        S18 --> S19 --> S20 --> S21 --> S22 --> S23
    end

    subgraph M45["M4-M5 多机聚合、局域网直连与切流 (S-24 ~ S-28)"]
        S24["S-24 多 Host 收件箱、看板与全局额度"]
        S25["S-25 Cmd+K 检索与桌面原生托盘/Vibrancy"]
        S26["S-26 iOS 局域网 str0m 直连与 Face ID"]
        S27["S-27 全栈对抗安全审计与故障注入"]
        S28["S-28 7 天双轨影子压测与 v1 切流"]
        S23 --> S24 --> S25 --> S26 --> S27 --> S28
    end
```

---

## 二、 28 张原子垂直微切片完整目录（`S-01` ~ `S-28`）

### `M0` 骨架、受控原语与四级 E2EE 通信底座（`S-01` ~ `S-06`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 主要涉及包 | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|
| **`S-01`** | [S-01-design-system-primitives.md](S-01-design-system-primitives.md) | 11 包 Cargo Workspace 骨架、`.cargo/config.toml`、`deny.toml`、`tokens.css`、10 大受控原语、CI 静态检查脚本与 `/__lab` 四象限实验室 | 根 Workspace、`apps/client` | `D2-11`, `CS-04`–`CS-07` | ✅ 已通过 /grill-me 终审 |
| **`S-02`** | `S-02-protocol-crypto-wasm.md` | 36B 明文路由头 + `ChaCha20-Poly1305` + named `rmp-serde` + `zstd`/`ruzstd` + `SecretRedactor` + `ts-rs` 零漂移校验 + `cc-client-wasm` Worker | `cc-protocol`, `cc-crypto`, `cc-client-wasm` | `SR-01`, `SR-11` (`<400KB gz`) | ⏳ 待写卡 |
| **`S-03`** | `S-03-db-actor-async-fts.md` | `cc-db` 单写线程 Actor、`0001_init.sql` Host SSoT & 桌面多主机副本、`cmd_dedup_log` UUIDv7 幂等、单调 `event_seq` 与后台 `FtsIndexerWorker` | `cc-db` | `SR-04` (`BUSY==0`, 异步 FTS) | ⏳ 待写卡 |
| **`S-04`** | `S-04-device-pairing-sas.md` | 首次启动空态引导 → `cc-daemon` 一次性二维码/短配对码 → 桌面与 iOS PWA SAS 短指纹核验 → `AuthorizedClient` 登记与 Arm-to-Confirm 吊销即断流 | `cc-crypto`, `cc-db`, `cc-daemon`, `apps/client` | `D2-05`, `CS-07` | ⏳ 待写卡 |
| **`S-05`** | `S-05-transport-relay-mailbox-vapid.md` | `cc-transport` 四级自动路由 + `bins/cc-relay`（`musl` 静态、`redb` `8 MiB` 离线密文信箱排队/撤回/签名 ACK 即焚 + VAPID `web-push`）+ 顶栏连接态徽标 | `cc-transport`, `cc-relay`, `cc-client-core`, `cc-client-wasm` | 闭环 **`SR-02` VPS `<30MB`**, **`SR-03`/`SR-11` iPhone 真机** | ⏳ 待写卡 |
| **`S-06`** | `S-06-scenario-replay-and-stream.md` | `ScriptedMockHarness` + `PlaywrightFixtureBridge` 剧本回放剧场 + 最小无气泡工程流（用户锚点、流式思考折叠、IME 草稿防丢 Composer、Steer/Interrupt 双模） | `cc-adapters`, `cc-engine`, `apps/client` | `CS-05`, `CS-11`（6 套极端剧本全绿） | ⏳ 待写卡 |

### `M1` 单宿主机深度编码闭环与 Win11 一等公民对等（`S-07` ~ `S-13`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 主要涉及包 | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|
| **`S-07`** | `S-07-project-registry-paths.md` | `Project` 注册、macOS/Win11 UNC 路径规范化、默认分支与 `safe_commands` 白名单配置、项目空态与切换 | `cc-db`, `cc-engine`, `apps/client` | `D2-08` 路径归一化 | ⏳ 待写卡 |
| **`S-08`** | `S-08-task-worktree-mutex.md` | `Task` 生命周期状态机、隔离 Git Worktree 自动建删、`main_dir` 同目录并发写互斥守卫、`.agents/task/` 布局与左栏项目/任务树 | `cc-adapters`, `cc-engine`, `apps/client` | 同目录互斥硬守卫 | ⏳ 待写卡 |
| **`S-09`** | `S-09-safety-guard-proc-tree-service.md` | 30+ 高危命令护栏（含 PowerShell UTF-16LE Base64 解码）+ `ProcessTreeGuard`（macOS `killpg` / Win11 `JobObject`）+ `launchd` / 用户态 `windows-service` | `cc-adapters`, `cc-daemon` | 闭环 **`SR-07` Win11 真机** & **`GAS-04`** | ⏳ 待写卡 |
| **`S-10`** | `S-10-claude-adapter-tool-pills.md` | `ClaudeAdapter`（`stream-json` 双向管道 + `>4 MiB` 超长行防 OOM）+ 连续只读工具自动归并微胶囊、命令执行行与文件修改锚点行 | `cc-adapters`, `cc-engine`, `apps/client` | `SR-06`, 零气泡工程流 | ⏳ 待写卡 |
| **`S-11`** | `S-11-approval-card-rewrite-race.md` | “3 秒决策”审批卡全状态机（流内锚定 + 滚动吸顶提醒横幅 + `updatedInput` 原地改写与校验 + 多端抢批平滑消解 + 离线排队审批） | `cc-engine`, `apps/client` | `CS-07` 多端并发消解 | ⏳ 待写卡 |
| **`S-12`** | `S-12-agy-acp-viewport-diff-pr.md` | `AgyAcpAdapter`（`acp-schema 1.26` + `_meta`）+ `notify`/`WalkParallel` 脏快照 + 启动预热 `SyntaxSet` 两阶段视口万行 Diff + 行内评论修复 + `DisposalPolicy`（一键建 PR） | `cc-adapters`, `cc-client-core`, `apps/client` | `SR-05`, `SR-08` 首屏 `<20ms` | ⏳ 待写卡 |
| **`S-13`** | `S-13-pty-terminal-60fps.md` | `portable-pty` 拆线程读写/`resize` + 桌面右栏 `xterm.js` / 移动终端分段 + `tauri::ipc::Channel` 60fps 洪流压测 | `cc-adapters`, `cc-client-core`, `apps/client` | 闭环 **`SR-10` Tauri 60fps & `<80MB` RSS** | ⏳ 待写卡 |

### `M2` 四大 Harness 全满贯、额度治理与无损热切换（`S-14` ~ `S-18`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 主要涉及包 | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|
| **`S-14`** | `S-14-codex-app-server.md` | `CodexAdapter`（`codex app-server` NDJSON 双向审批、effort 钳制与 `account/rateLimits/updated` 采集） | `cc-adapters`, `cc-engine` | `SR-06` Codex 实驱 | ⏳ 待写卡 |
| **`S-15`** | `S-15-droid-acp-dual-channel.md` | `DroidAcpAdapter`（强制 `>= 15 s` 冷启动超时 + `Booting Harness...` 细粒度阶段反馈 + 双订阅 `Channel` 独立额度与池内零交接直切） | `cc-adapters`, `cc-engine`, `apps/client` | `SR-05` Droid 实驱 | ⏳ 待写卡 |
| **`S-16`** | `S-16-quota-equivalence-guard.md` | `Equivalence Group`（`opus-5.5`）与 `Fallback Chain` 分离解析、`<80%/80%/100%` 健康态、`Shared Quota Guard` 降频、假限流精准过滤与侧栏实时额度条 | `cc-engine`, `apps/client` | 假限流 0 误切 | ⏳ 待写卡 |
| **`S-17`** | `S-17-lossless-handoff-switchback.md` | 暂停 + Preflight `BLAKE3` + Verbatim 权威 `/handoff` + 跨跳 `Lineage Bridge` + 桌面 Popover/移动 Bottom Sheet 切换器 + 交接分界线 + `Safe Point` 切回 | `cc-engine`, `apps/client` | 闭环 **`GAS-02`** | ⏳ 待写卡 |
| **`S-18`** | `S-18-external-session-takeover.md` | 四大 CLI 外部会话本地增量扫描、零拷贝 `Cow<str>` 脱敏预览（`>300 MiB/s`）、活跃文件锁只读阻断、无损接管与释放差量追平 | `cc-adapters`, `cc-engine`, `apps/client` | `SR-10-CPU`, 活跃锁零破坏 | ⏳ 待写卡 |

### `M3` Goal Mode 2.0、五角色本地 `rmcp` 与零 Key 多模态设计链路（`S-19` ~ `S-23`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 主要涉及包 | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|
| **`S-19`** | `S-19-goal-ratchet-verify-hud.md` | `GoalContract` 六原语、`Acceptance Ratchet` 不可篡改锁、独立 `Verify Gate`、安全点 `75%` 自动 `/handoff` 轮转与 `32px` 吸顶棘轮 HUD | `cc-engine`, `apps/client` | AC 棘轮防删改 100% | ⏳ 待写卡 |
| **`S-20`** | `S-20-local-rmcp-plan-dag.md` | 本地 UDS/Named-Pipe `rmcp 3.16` Server、`mcp-stdio --task <id>` 作用域强隔离与 `submit_plan` 4 步 DAG 计划确认卡 | `cc-engine`, `cc-daemon`, `apps/client` | `SR-09` (`P99<1ms`, 100% 隔离) | ⏳ 待写卡 |
| **`S-21`** | `S-21-five-role-team-dispatch.md` | 5 角色 `Team Template` 解耦派发（`dispatch` / `request_changes` / `propose_agents_md_sync` Diff 确认卡）与右栏角色拓扑面板 | `cc-engine`, `apps/client` | 角色与 Harness 100% 解耦 | ⏳ 待写卡 |
| **`S-22`** | `S-22-stateless-supervisor.md` | 独立只读监督者 `Stateless Wakeup`（空闲 0 进程、事件/15m 增量/20m 卡死三触发器、Single-Flight 并发合并锁与 `escalate_to_user` 置顶告警） | `cc-engine`, `apps/client` | 闭环 **`GAS-01`** | ⏳ 待写卡 |
| **`S-23`** | `S-23-zero-key-design-and-cron.md` | Codex 订阅 `generate_image` → `BLAKE3` 落盘 → `cc-asset://`/PWA 预览采用 → ACP `image` 直传下游实施 + 本地 `croner` 离线补偿（`queue/skip/run_once`） | `cc-adapters`, `cc-engine`, `cc-client-core`, `apps/client` | 闭环 **`GAS-03`** | ⏳ 待写卡 |

### `M4` ~ `M5` 多宿主机聚合、局域网 WebRTC 直连与切流（`S-24` ~ `S-28`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 主要涉及包 | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|
| **`S-24`** | `S-24-multi-host-inbox-kanban.md` | 跨 Win11 + Mac 并发连接池、统一待办收件箱、跨机 7 列看板与全局额度大盘（已缓存切换 `< 2 ms`） | `cc-client-core`, `cc-client-wasm`, `apps/client` | `DG-3` 跨机 0 脑裂 | ⏳ 待写卡 |
| **`S-25`** | `S-25-cmdk-fts5-native-shell.md` | `⌘/Ctrl+K` 全局命令与 FTS5 `trigram` `< 10 ms` 检索面板 + 桌面 OS Vibrancy/Mica、系统托盘实时角标与全局悬浮审批窗 | `cc-client-core`, `apps/client` | `SR-04` `<10ms`, `D2-11` | ⏳ 待写卡 |
| **`S-26`** | `S-26-ios-str0m-lan-webauthn.md` | iOS 主屏幕 PWA 家庭 Wi-Fi 下自动升级 `str0m` WebRTC DataChannel 局域网直连（失败无感维持 WSS）+ WebAuthn / Face ID 本地解锁门禁 | `cc-transport`, `cc-daemon`, `cc-client-wasm`, `apps/client` | `SR-03` 局域网零 VPS 流量 | ⏳ 待写卡 |
| **`S-27`** | `S-27-adversarial-security-a11y.md` | 全栈对抗安全与故障注入回归（帧篡改/重放、信箱满额洪水、路径穿越、吊销秒踢、Playwright 双视口无障碍总检） | 全仓 | `CS-10`, `CS-12` 零高危 | ⏳ 待写卡 |
| **`S-28`** | `S-28-shadow-burnin-cutover.md` | 只读 v1 项目清单导入助手、7 天双轨影子压测遥测与 `GAS-01`–`GAS-04` 最终签收及 v1 退役清单 | `cc-daemon`, `cc-relay`, `apps/client` | `D2-01` 零停机切流 | ⏳ 待写卡 |

---

## 三、 渐进式 UI 显露时间表（Zero-Stub 纪律保障 · `CS-02`）

任何时候打开应用，界面上看到的**每一个像素和按钮都 100% 真实可用**——绝不提前渲染未接通的空壳 Tab 或假按钮：

| 完成至切片 | 当时生产界面可见区域（100% 真功能闭环） | 此时刻意**不渲染**的未来入口 |
|---|---|---|
| **`S-01`** | `/__lab` 10 大受控原语互动实验室 + 生产根路由干净 `<EmptyState />` | 全部业务侧栏、Tab、看板、命令面板 |
| **`S-04`–`S-05`** | 顶栏 `Host` 连接态/RTT 徽标 + 设备配对向导 + 已授权设备管理与吊销 + 离线密文信箱排队/撤回条 | 业务项目树、审批卡、Diff、终端 |
| **`S-06`** | 单栏结构化无气泡流 + 思考折叠胶囊 + 双守卫 IME Composer + 底部联系栏 `gordonhu2025@gmail.com` | 右栏检查器、`Cmd+K`、看板、额度条 |
| **`S-07`–`S-08`** | 左侧 `240px` 侧栏正式显露（`Project` 注册 + `Task` 树 + Worktree 状态） | 侧栏待办收件箱角标、全局看板入口、额度条、外部会话区 |
| **`S-10`–`S-11`** | 会话流工具归并微胶囊 + 3 秒审批卡（含 `updatedInput` 编辑）+ 吸顶待审批提醒横幅 + 待办角标 | 右栏 Diff/终端、模型热切、Goal HUD |
| **`S-12`–`S-13`** | 右栏 `380px` 检查器正式显露（仅含「Diff 审阅」+「终端 PTY」两个已闭环 Tab）+ 一键建 PR | 右栏「团队与监督」「设计稿」Tab、热切器 |
| **`S-16`–`S-18`** | 左栏底部 `opus-5.5` 额度条 + 外部活跃会话接管区 + 跨 Harness 热切 Popover / Bottom Sheet + 交接分界线 | Goal 2.0 HUD、团队/设计稿 Tab、全局看板 |
| **`S-19`–`S-23`** | `32px` Goal 2.0 棘轮 HUD + DAG 计划确认卡 + 右栏「团队与监督」「设计稿」Tab 显露 + 本地 Cron 调度 | 多主机看板、`Cmd+K` 全局面板 |
| **`S-24`–`S-26`** | 完整形态达成：多 Host 收件箱 + 7 列看板 + `⌘K` 全局 FTS5 面板 + 托盘角标 + iOS `str0m` 局域网直连指示 | —（全功能 100% 闭环） |

---

## 四、 施工推进与分级人工签收节奏（`Q1`–`Q5` `/grill-me` 锁版共识）

以下五条铁律已同步写入 [CODING_STANDARDS.md](../../CODING_STANDARDS.md)（`v1.1`），对全部 28 张微切片刚性生效：

1. **严格渐进式显露与 `/__lab` 零泄露（`Q1 = A`）**：未端到端闭环的栏位/Tab/入口在生产 DOM 中 0% 渲染；`/__lab` 仅在 `import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1'` 下存在，生产包树摇清零。
2. **三段式异步反馈包络与零丢字回滚（`Q2 = A`）**：`0–150 ms` 静默锁定零转圈 → `150 ms–5 s` 行内阶段文案不锁屏 → `> 5 s` 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]`，任何失败或取消逐字还原草稿。
3. **意图优先流式锚定与手动展开免疫（`Q3 = A`）**：仅距底部 `< 32 px` 时 `rAF` 追底，上滚即解锁并浮现 `[↓ 回到最新输出 · 新增 N 条动作]`；手动展开打标 `userToggled = true` 永不自动合上；报错与审批卡永不折叠。
4. **任务级草稿隔离、`200 ms` 行内预检与脏表单防误关（`Q4 = A`）**：草稿与滚动位置按 `hostId + taskId` 持久隔离；可本地校验字段停顿 `200 ms` 内行内提示并置提交为 `Guarded`；`isDirty` 浮层按 `Esc`/点遮罩触发内联 `[继续编辑]` / `[放弃修改]` 保护。
5. **分级人工签收门禁（`Q5 = A`）**：
   - **UI 四象限截图人工签收节点（24 张：`UI-Visible`）**：`S-01`、`S-04`、`S-05`、`S-06`、`S-07`、`S-08`、`S-10`、`S-11`、`S-12`、`S-13`、`S-15` ~ `S-28` —— 每完成一张，均呈交 Playwright 四象限实机截图与双轴 `/review` 签收单，经用户确认后再执行 Git 提交并推进下一张 UI 切片。
   - **纯后端/协议/存储全绿连贯节点（4 张：`Headless-Foundation`）**：`S-02`、`S-03`、`S-09`、`S-14` —— 同样严格先写五维规格卡、垂直 TDD、`clippy`/`nextest` 零警告并通过双轴 `/review`，契约无歧义全绿时直接连贯推进至相邻 UI 签收节点一并汇报与确认提交。
