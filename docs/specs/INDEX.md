# CC-AGENT-RS 场景驱动原子微切片总索引与渐进式 UI 显露计划（`S-01` ~ `S-34`）

- **文档版本**：v4.2（场景驱动 + `FD-1`–`FD-7` 细则锁版 + `M0` `6/6`、`M1` `11/11`、`M2` `5/5`、`M3` `6/6`、`M4` `4/4` 及 `M5` `2/2`（`S-33`–`S-34`）全量签收收官 —— **全项目 `34/34` 100% 交付闭环**）
- **治理基线**：[CODING_STANDARDS.md](../../CODING_STANDARDS.md)（`CS-01`–`CS-12`）｜ [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)（`UC-01`–`UC-16` & `B-01`–`B-07`）｜ [docs/functional-details-spec.md](../functional-details-spec.md)（`FD-1`–`FD-7` 深层细则与 `ErrorCode`）｜ [docs/specs/_TEMPLATE.md](_TEMPLATE.md)
- **上游蓝图**：[docs/roadmap-rs.md](../roadmap-rs.md)（`v2.0` 冻结契约与 `M0`–`M5`）｜ [docs/domain-spec.md](../domain-spec.md)（`v2.0` 与 `GAS-01`–`GAS-04`）｜ [docs/ui-design-spec.md](../ui-design-spec.md)（`D2-11`）

> **核心纪律**：严禁以整块 `M0`–`M5` 粗粒度直接编码，也严禁在微规格卡仍为“一句话标题”时盲写代码。所有开发以本表 **34 张场景驱动原子微切片（`S-01` ~ `S-34`）** 为唯一施工单元，实行 **「按里程碑整批前置写全规格卡」**（当前 **`M0` `S-01`–`S-06` 已 `6/6` 签收收官**；**`M1` `S-07`–`S-17` 已 `11/11` 签收收官**；**`M2` `S-18`–`S-22` 已 `5/5` 签收收官（闭环 `GAS-02` & `SR-10-CPU`）**；**`M3` `S-23`–`S-28` 已 `6/6` 签收收官（闭环 `GAS-01`、`SR-09`、`GAS-03` 与本地 Cron 零雪崩补偿）**；**`M4` `S-29`–`S-32` 已 `4/4` 签收收官（闭环 `DG-3` 跨机 0 脑裂、脏 Worktree 0 误删、`SR-04` `<10ms` FTS5、`D2-11` 原生托盘/Vibrancy 与 `SR-03` iOS `str0m` 局域网零 VPS 流量 + Face ID 本地门禁）**；**`M5` `S-33`–`S-34` 已 `2/2` 签收收官（闭环 `CS-10` & `CS-12` 全栈对抗安全、四象限 WCAG 2.1 AA 无障碍总检、`D2-01` 严格只读 v1 导入与 7 天双轨影子压测切流及 `GAS-01`–`GAS-04` 终签，全项目 `34/34` 100% 签收闭环）**），并严格执行 **Zero-Stub（`CS-02`）** 与 **双轴独立审查门禁（`CS-12`）**。

---

## 一、 全项目微切片依赖主干图（`S-01` → `S-34`）

```mermaid
flowchart TD
    subgraph M0["M0 骨架、受控原语与 E2EE 通信底座 (S-01 ~ S-06)"]
        S01["S-01 Workspace 与 10 大受控原语实验室"]
        S02["S-02 L0 36B 线缆帧、AEAD 与 WASM Worker"]
        S03["S-03 cc-db 单写 Actor 与异步 FTS5"]
        S04["S-04 设备配对 SAS 核验与秒级吊销"]
        S05["S-05 四级路由、cc-relay 信箱与防轰炸 VAPID"]
        S06["S-06 剧本回放剧场与最小无气泡流"]
        S01 --> S02 --> S03 --> S04 --> S05 --> S06
    end

    subgraph M1["M1 环境体检、日常 1v1 编码闭环与 Win11 对等 (S-07 ~ S-17)"]
        S07["S-07 Host Doctor 体检与统一设置中心壳"]
        S08["S-08 Project 本地注册与远程 URL Clone/Init"]
        S09["S-09 Task 生命周期、Worktree 与写互斥"]
        S10["S-10 30+ 护栏、进程树强杀与 Win11 服务"]
        S11["S-11 Claude 适配器与工具归并微胶囊"]
        S12["S-12 @file / Slash 与截图附件精准投喂"]
        S13["S-13 3 秒审批卡、原地改写与多端抢批"]
        S14["S-14 两阶段视口万行 Diff、行内评论与外跳 IDE"]
        S15["S-15 portable-pty 60fps 应急终端"]
        S16["S-16 Turn 快照单轮回滚与 PR/合并冲突消解"]
        S17["S-17 AGY ACP 适配器与登录过期恢复联动"]
        S06 --> S07 --> S08 --> S09 --> S10 --> S11 --> S12 --> S13 --> S14 --> S15 --> S16 --> S17
    end

    subgraph M2["M2 四大 Harness、额度治理与无损热切 (S-18 ~ S-22)"]
        S18["S-18 Codex app-server 适配器与配额采集"]
        S19["S-19 Droid ACP 15s 预算与双池 Channel"]
        S20["S-20 opus-5.5 互通组与防假限流引擎"]
        S21["S-21 权威 /handoff 热切与安全点切回"]
        S22["S-22 外部会话增量发现、锁保护与无损接管"]
        S17 --> S18 --> S19 --> S20 --> S21 --> S22
    end

    subgraph M3["M3 Goal 2.0、5 角色本地 rmcp、生图与独立 Cron (S-23 ~ S-28)"]
        S23["S-23 Goal 2.0 棘轮、Verify Gate 与 HUD"]
        S24["S-24 本地 rmcp 隔离服务与 DAG 计划卡"]
        S25["S-25 5 角色 Team Template 与派发拓扑"]
        S26["S-26 只读监督者无状态唤醒与单飞行锁"]
        S27["S-27 零 Key 多模态设计稿生成与读图还原"]
        S28["S-28 宿主机本地 Cron 独立面板与离线补偿"]
        S22 --> S23 --> S24 --> S25 --> S26 --> S27 --> S28
    end

    subgraph M45["M4-M5 多机掌控、归档 GC、局域网与切流 (S-29 ~ S-34)"]
        S29["S-29 多 Host 连接池、统一收件箱与静音免打扰"]
        S30["S-30 跨机 7 列看板、额度大盘与归档/Worktree GC"]
        S31["S-31 Cmd+K FTS5 检索与桌面原生托盘/Vibrancy"]
        S32["S-32 iOS 局域网 str0m 直连与 Face ID"]
        S33["S-33 全栈对抗安全审计与四象限无障碍总检"]
        S34["S-34 v1 导入助手、7 天影子压测与切流"]
        S28 --> S29 --> S30 --> S31 --> S32 --> S33 --> S34
    end
```

---

## 二、 34 张场景驱动原子微切片完整目录（`S-01` ~ `S-34`）

### `M0` 骨架、受控原语与四级 E2EE 通信底座（`S-01` ~ `S-06`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 驱动场景 / 边界 | 门禁类型（`Q5`） | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|---|
| **`S-01`** | [S-01-design-system-primitives.md](S-01-design-system-primitives.md) | 11 包 Cargo Workspace 骨架、`.cargo/config.toml`、`deny.toml`、`tokens.css`、10 大受控原语、CI 静态检查脚本与开发门控 `/__lab` 实验室 | `UC-01`–`UC-16` / `B-01`, `B-04` | `UI-Visible` | `D2-11`, `CS-04`–`CS-07` | ✅ 已签收收官 (`M0 6/6`) |
| **`S-02`** | [S-02-protocol-crypto-wasm.md](S-02-protocol-crypto-wasm.md) | 36B 明文路由头 + `ChaCha20-Poly1305` + named `rmp-serde` + `zstd`/`ruzstd` + `SecretRedactor` + `ts-rs` 零漂移校验 + `cc-client-wasm` Worker & iOS 48MiB LRU | `UC-01`, `UC-05`, `UC-16` / `B-04`, `B-07` | `Headless-Foundation` | `SR-01`, `SR-11` (`<400KB gz`) | ✅ 已签收收官 (`M0 6/6`) |
| **`S-03`** | [S-03-db-actor-async-fts.md](S-03-db-actor-async-fts.md) | `cc-db` 单写线程 Actor、`v2.0` 全量 `0001_init.sql` Host SSoT & 桌面多主机副本、`cmd_dedup_log` UUIDv7 幂等、单调 `event_seq` 与后台 `FtsIndexerWorker` | `UC-01`, `UC-16` / `B-04`, `B-07` | `Headless-Foundation` | `SR-04` (`BUSY==0`, 异步 FTS) | ✅ 已签收收官 (`M0 6/6`) |
| **`S-04`** | [S-04-device-pairing-sas.md](S-04-device-pairing-sas.md) | 首次启动空态引导 → `cc-daemon pair` 全网二维码/8 位短码 → 桌面与 iOS PWA 6 位 SAS 核验 → `AuthorizedClient` 登记与 `Arm-to-Confirm` 吊销即断流 | `UC-01` / `B-04` | `UI-Visible` | `D2-05`, `CS-07`, `FD-6` | ✅ 已签收收官 (`M0 6/6`) |
| **`S-05`** | [S-05-transport-relay-mailbox-vapid.md](S-05-transport-relay-mailbox-vapid.md) | `cc-transport` 四级自动路由 + `bins/cc-relay`（静态 `musl`、`redb` `8 MiB` 离线信箱排队/撤回/ACK 即焚/陈旧跳过 + VAPID `15s` 合并防轰炸）+ 顶栏连接态徽标 | `UC-01`, `UC-06`, `UC-16` / `B-04`, `B-07` | `UI-Visible` | 闭环 **`SR-02` VPS `<30MB`**, **`SR-03`/`SR-11` iPhone 真机** | ✅ 已签收收官 (`M0 6/6`) |
| **`S-06`** | [S-06-scenario-replay-and-stream.md](S-06-scenario-replay-and-stream.md) | `ScriptedMockHarness` + `PlaywrightFixtureBridge` 6 套极端剧本回放剧场 + 最小无气泡工程流（5 行思考折叠、`userToggled` 免疫、`<32px` 粘性追底、IME 双守卫与 Steer/Interrupt） | `UC-05` / `B-01`, `B-04` | `UI-Visible` | `CS-05`, `CS-11`（6 套极端剧本全绿） | ✅ 已签收收官 (`M0 6/6`) |

### `M1` 环境体检、日常 1v1 深度编码闭环、回滚收尾与 Win11 对等（`S-07` ~ `S-17`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 驱动场景 / 边界 | 门禁类型（`Q5`） | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|---|
| **`S-07`** | [S-07-host-doctor-and-settings.md](S-07-host-doctor-and-settings.md) | **宿主机环境体检（Host Doctor）与全局唯一设置中心壳**：探测四大 CLI/`git`/`gh` 安装版本与登录就绪态、未装复制安装命令、配置 `Relay URL`、外跳 IDE（`Zed/Cursor/VS Code`）与通知免打扰 | `UC-02` / `B-01`, `B-03`, `B-07` | `UI-Visible` | 统一设置入口防缝合 | ✅ 已签收收官 (`M1 1/11`) |
| **`S-08`** | [S-08-project-registry-and-clone.md](S-08-project-registry-and-clone.md) | **`Project` 本地路径注册 + 远程 Git URL 流式 Clone / 空仓 Init**：macOS/Win11 UNC 路径规范化、`200 ms` `.git` 预检、远程 URL 克隆至 `managed_clone_root` 流式进度与取消清理、`safe_commands`/`deploy_command` | `UC-03` / `B-02` | `UI-Visible` | `D2-08` 路径归一化 | ✅ 已签收收官 (`M1 2/11`) |
| **`S-09`** | [S-09-task-worktree-mutex.md](S-09-task-worktree-mutex.md) | `Task` 生命周期状态机、隔离 Git Worktree 自动建删、`main_dir` 同目录并发写互斥守卫、`.agents/task/` 布局与左栏 `240px` 项目/任务树正式显露 | `UC-04` / `B-05` | `UI-Visible` | 同目录互斥硬守卫 | ✅ 已签收收官 (`M1 3/11`) |
| **`S-10`** | [S-10-safety-guard-proc-tree-service.md](S-10-safety-guard-proc-tree-service.md) | 30+ 高危命令护栏（含 PowerShell UTF-16LE Base64 解码）+ `ProcessTreeGuard`（macOS `killpg` / Win11 `JobObject`）+ `launchd` / 用户态 `windows-service` | `UC-02`, `UC-05` / `B-03` | `Headless-Foundation` | 闭环 **`SR-07` Win11 真机** & **`GAS-04`** | ✅ 已签收收官 (`M1 4/11`) |
| **`S-11`** | [S-11-claude-adapter-tool-pills.md](S-11-claude-adapter-tool-pills.md) | `ClaudeAdapter`（`stream-json` 双向管道 + `>4 MiB` 超长行防 OOM）+ 连续只读工具自动归并微胶囊、命令执行行与文件修改锚点行 | `UC-05`, `UC-09` / `B-03` | `UI-Visible` | `SR-06`, 零气泡工程流 | ✅ 已签收收官 (`M1 5/11`) |
| **`S-12`** | [S-12-context-mentions-and-attachments.md](S-12-context-mentions-and-attachments.md) | **日常上下文精准投喂**：Worktree 文件索引驱动 Composer `@文件/@目录` `<20 ms` 模糊补全、`/` 本地 Skill 与快捷动作面板、粘贴/选图报错截图转为附件芯片直传 Harness | `UC-05` / `B-01` | `UI-Visible` | IME + `@`/`/` 防冲突 | ✅ 已签收收官 (`M1 6/11`) |
| **`S-13`** | [S-13-approval-card-rewrite-race.md](S-13-approval-card-rewrite-race.md) | “3 秒决策”审批卡全状态机（流内锚定 + 上滚吸顶横幅 + `updatedInput` `200 ms` 预检原地改写 + 本会话信任前缀 + 双端抢批平滑消解 + 离线信箱审批） | `UC-06` / `B-01`, `B-07` | `UI-Visible` | `CS-07` 多端并发消解 | ✅ 已签收收官 (`M1 7/11`) |
| **`S-14`** | [S-14-viewport-diff-inline-review-ide.md](S-14-viewport-diff-inline-review-ide.md) | **`notify`/`WalkParallel` 脏快照 + 启动预热 `SyntaxSet` 两阶段视口万行 Diff（首屏 `<20 ms`）+ 行内评论攒批返工 + 一键外跳 `Zed/Cursor/VS Code/Finder/Explorer`**（右栏检查器正式显露） | `UC-07` / `B-01` | `UI-Visible` | `SR-08` 首屏 `<20ms` | ✅ 已签收收官 (`M1 8/11`) |
| **`S-15`** | [S-15-pty-terminal-60fps.md](S-15-pty-terminal-60fps.md) | `portable-pty` 拆线程读写/`resize` + 右栏 `xterm.js` / 移动终端分段 + `localhost:PORT` 链接点击外跳系统浏览器 + `tauri::ipc::Channel` 60fps 洪流压测 | `UC-07` / `B-01`, `B-06` | `UI-Visible` | 闭环 **`SR-10` Tauri 60fps & `<80MB` RSS** | ✅ 已签收收官 (`M1 9/11`) |
| **`S-16`** | [S-16-turn-checkpoint-and-disposal-pr.md](S-16-turn-checkpoint-and-disposal-pr.md) | **Turn 级文件快照一键回滚（Undo Last Turn + 原 Prompt 恢复，披露 `B-05`）+ 5 种 `DisposalPolicy` 交付收尾（`gh pr create` / 无 `gh` 自动降级 Compare PR URL / 合并遇冲突一键派执行器自动解冲突跑测试）** | `UC-08` / `B-02`, `B-05` | `UI-Visible` | 交付闭环零死胡同 | ✅ 已签收收官 (`M1 10/11` · Auto `/goal`) |
| **`S-17`** | [S-17-agy-acp-adapter.md](S-17-agy-acp-adapter.md) | `AgyAcpAdapter`（`acp-schema 1.26` + `_meta` 透传 + 动态模型目录 + ACP 原生 `image` 块读取 + `auth_expired` 联动桌面 PTY 重登恢复） | `UC-02`, `UC-09` / `B-03` | `UI-Visible` | `SR-05` AGY 实驱 | ✅ 已签收收官 (`M1 11/11` · Auto `/goal`) |

### `M2` 四大 Harness 全满贯、额度治理与外部会话接管（`S-18` ~ `S-22`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 驱动场景 / 边界 | 门禁类型（`Q5`） | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|---|
| **`S-18`** | [S-18-codex-app-server.md](S-18-codex-app-server.md) | `CodexAdapter`（`codex app-server` NDJSON 双向审批、`effort` 能力钳制与 `account/rateLimits/updated` 实时配额采集） | `UC-09` / `B-03` | `Headless-Foundation` | `SR-06` Codex 实驱 | ✅ 已签收收官 (`M2 1/5` · Auto `/goal`) |
| **`S-19`** | [S-19-droid-acp-dual-channel.md](S-19-droid-acp-dual-channel.md) | `DroidAcpAdapter`（强制 `>= 15 s` 冷启动超时 + 行内阶段反馈 + 双订阅 `Channel` 独立额度监控与池内零交接直切 + 四执行器全面解锁） | `UC-09` / `B-03` | `UI-Visible` | `SR-05` Droid 实驱 | ✅ 已签收收官 (`M2 2/5` · Auto `/goal`) |
| **`S-20`** | [S-20-quota-equivalence-guard.md](S-20-quota-equivalence-guard.md) | `Equivalence Group`（`opus-5.5`）与 `Fallback Chain` 分离解析、`<80%/80%/100%` 健康态、`Shared Quota Guard` 低优降频、假限流精准过滤、左栏额度条与设置中心互通组配置 | `UC-02`, `UC-10` / `B-03` | `UI-Visible` | 假限流 0 误切 | ✅ 已签收收官 (`M2 3/5` · Auto `/goal`) |
| **`S-21`** | [S-21-lossless-handoff-switchback.md](S-21-lossless-handoff-switchback.md) | 暂停 + Preflight `BLAKE3` + Verbatim 权威 `/handoff` + 跨跳 `Lineage Bridge` + 桌面 Popover/移动 Bottom Sheet 切换器 + 交接分界线 + `Safe Point` 自动切回 | `UC-10` / `B-03` | `UI-Visible` | 闭环 **`GAS-02`** | ✅ 已签收收官 (`M2 4/5` · Auto `/goal` · `GAS-02`) |
| **`S-22`** | [S-22-external-session-takeover.md](S-22-external-session-takeover.md) | 四大 CLI 外部会话本地增量扫描、零拷贝 `Cow<str>` 脱敏预览（`>300 MiB/s`）、活跃文件锁只读阻断、无损接管与释放差量追平 | `UC-11` / `B-03` | `UI-Visible` | `SR-10-CPU`, 活跃锁零破坏 | ✅ 已签收收官 (`M2 5/5` · Auto `/goal` · `SR-10-CPU`) |

### `M3` Goal Mode 2.0、五角色本地 `rmcp`、零 Key 生图与独立本地 Cron（`S-23` ~ `S-28`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 驱动场景 / 边界 | 门禁类型（`Q5`） | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|---|
| **`S-23`** | [S-23-goal-ratchet-verify-hud.md](S-23-goal-ratchet-verify-hud.md) | `GoalContract` 六原语、`Acceptance Ratchet` 不可篡改锁、独立 `Verify Gate`、安全点 `75%` 自动 `/handoff` 轮转、空转熔断与 `32px` 吸顶棘轮 HUD | `UC-12` / `B-05` | `UI-Visible` | 闭环 **`GAS-01`** | ✅ 已签收收官 (`M3 1/6` · Auto `/goal` · `GAS-01`) |
| **`S-24`** | [S-24-local-rmcp-plan-dag.md](S-24-local-rmcp-plan-dag.md) | 本地 UDS/Named-Pipe `rmcp 3.16` Server、`mcp-stdio --task <id>` 作用域强隔离与 `submit_plan` 4 步 DAG 计划确认/批注卡 | `UC-13` / `B-04` | `UI-Visible` | 闭环 **`SR-09`** (`P99=0.736ms<1ms`, 100% 隔离) | ✅ 已签收收官 (`M3 2/6` · Auto `/goal` · `SR-09`) |
| **`S-25`** | [S-25-five-role-team-dispatch.md](S-25-five-role-team-dispatch.md) | 5 角色 `Team Template` 解耦配置与派发（`dispatch` / `request_changes` / `propose_agents_md_sync` Diff 确认卡）及右栏「团队与监督」拓扑 Tab | `UC-13` / `B-04` | `UI-Visible` | 角色与 Harness 100% 解耦 | ✅ 已签收收官 (`M3 3/6` · Auto `/goal`) |
| **`S-26`** | [S-26-stateless-supervisor.md](S-26-stateless-supervisor.md) | 独立只读监督者 `Stateless Wakeup`（空闲 0 进程、事件/15m 增量/20m 卡死三触发器、Single-Flight 并发合并锁与 `escalate_to_user` 置顶告警） | `UC-13` / `B-04` | `UI-Visible` | 监督零常驻进程 | ✅ 已签收收官 (`M3 4/6` · Auto `/goal`) |
| **`S-27`** | [S-27-zero-key-design-pipeline.md](S-27-zero-key-design-pipeline.md) | **零 Key 多模态设计稿闭环**：Codex 订阅 `generate_image` → `BLAKE3` 落盘 → 右栏「设计稿」Tab 双端预览与点击「采用」→ ACP `image` 块直传下游还原 | `UC-14` / `B-03` | `UI-Visible` | 闭环 **`GAS-03`** | ✅ 已签收收官 (`M3 5/6` · Auto `/goal` · `GAS-03`) |
| **`S-28`** | [S-28-local-cron-automation.md](S-28-local-cron-automation.md) | **宿主机本地 Cron 定时自动化独立闭环**：`croner` 本地引擎 + 独立定时任务创建/编辑/启停/立即试跑/历史跳转面板 + 关机错过窗口 `queue(合并补跑1次)/skip/run_once` 补偿 | `UC-15` / `B-07` | `UI-Visible` | 关机补偿零雪崩 | ✅ 已签收收官 (`M3 6/6` · Auto `/goal` · `M3` 里程碑收官) |

### `M4` ~ `M5` 多宿主机掌控、归档垃圾回收、局域网直连与切流（`S-29` ~ `S-34`）

| 切片 | 规格卡文件 | 聚焦的单一端到端闭环 | 驱动场景 / 边界 | 门禁类型（`Q5`） | 关联硬门禁 / 补测 | 状态 |
|---|---|---|---|---|---|---|
| **`S-29`** | [S-29-multi-host-pool-and-inbox.md](S-29-multi-host-pool-and-inbox.md) | **跨 Win11 + Mac 多 Host 并发连接池、统一待办收件箱（审批/计划/采用/监督告警跨机置顶聚合）与单任务静音/全局免打扰控制** | `UC-16` / `B-04`, `B-07` | `UI-Visible` | `DG-3` 跨机 0 脑裂 | ✅ 已签收收官 (`M4 1/4` · Auto `/goal` · `DG-3`) |
| **`S-30`** | [S-30-global-kanban-and-archive-gc.md](S-30-global-kanban-and-archive-gc.md) | **跨机 7 列全局看板与全局额度大盘（缓存切换 `<2 ms`）+ 已完成任务归档与过期 Worktree/大附件安全垃圾回收面板（未合并脏改动默认排除保护）** | `UC-16` / `B-07` | `UI-Visible` | 脏 Worktree 0 误删 | ✅ 已签收收官 (`M4 2/4` · Auto `/goal` · 脏 Worktree 0 误删) |
| **`S-31`** | [S-31-cmdk-fts5-native-shell.md](S-31-cmdk-fts5-native-shell.md) | `⌘/Ctrl+K` 全局命令与 FTS5 `trigram` `< 10 ms` 检索面板 + 桌面 OS Vibrancy/Mica、系统托盘实时角标与全局悬浮审批窗 | `UC-16` / `B-01` | `UI-Visible` | `SR-04` `<10ms`, `D2-11` | ✅ 已签收收官 (`M4 3/4` · Auto `/goal` · `SR-04` `<10ms` & `D2-11`) |
| **`S-32`** | [S-32-ios-str0m-lan-webauthn.md](S-32-ios-str0m-lan-webauthn.md) | iOS 主屏幕 PWA 家庭 Wi-Fi 下自动升级 `str0m` WebRTC DataChannel 局域网直连（失败无感维持 WSS）+ WebAuthn / Face ID 本地解锁门禁 | `UC-16` / `B-06`, `B-07` | `UI-Visible` | `SR-03` 局域网零 VPS 流量 | ✅ 已签收收官 (`M4 4/4` · Auto `/goal` · `SR-03` 局域网零 VPS 流量 & `M4` 里程碑收官) |
| **`S-33`** | [S-33-adversarial-security-a11y.md](S-33-adversarial-security-a11y.md) | 全栈对抗安全与故障注入总检（帧篡改/重放、信箱满额洪水、路径穿越、吊销秒踢、Playwright 四象限无障碍回归） | `UC-01`–`UC-16` / `B-01`–`B-07` | `UI-Visible` | `CS-10`, `CS-12` 零高危 | ✅ 已签收收官 (`M5 1/2` · Auto `/goal` · `CS-10` & `CS-12` 零高危) |
| **`S-34`** | [S-34-shadow-burnin-cutover.md](S-34-shadow-burnin-cutover.md) | 只读 v1 项目清单导入助手、7 天双轨影子压测遥测、`GAS-01`–`GAS-04` 最终签署与 v1 退役清单 | `UC-03`, `UC-16` / `B-02`, `B-04` | `UI-Visible` | `D2-01` 零停机切流 | ✅ 已签收收官 (`M5 2/2` · Auto `/goal` · `D2-01` 零停机切流 & 全项目 `34/34` 总收官) |

---

## 三、 渐进式 UI 显露时间表（Zero-Stub 纪律保障 · `CS-02`）

任何时候打开应用，界面上看到的**每一个像素和按钮都 100% 真实可用**——绝不提前渲染未接通的空壳 Tab 或假按钮：

| 完成至切片 | 当时生产界面可见区域（100% 真功能闭环） | 此时刻意**不渲染**的未来入口 |
|---|---|---|
| **`S-01`** | 生产根路由干净 `<EmptyState />`（零假按钮）+ 底部 `gordonhu2025@gmail.com`；仅开发/E2E 门控挂载 `/__lab` 10 原语实验室 | 全部业务侧栏、设置、Tab、看板、命令面板 |
| **`S-04`–`S-05`** | 顶栏 `Host` 连接态/RTT 徽标 + 设备配对向导 + 已授权设备管理与吊销 + 离线密文信箱排队/撤回条 | 环境体检、项目树、审批卡、Diff、终端 |
| **`S-06`–`S-07`** | 单栏无气泡工程流 + 思考折叠胶囊 + IME Composer + 顶栏「环境体检与统一设置」抽屉（`Host Doctor`、外跳 IDE 与免打扰） | 左侧项目树、右栏检查器、`Cmd+K`、看板、额度条 |
| **`S-08`–`S-09`** | 左侧 `240px` 侧栏正式显露（`Project` 本地注册 + 远程 Git URL Clone/Init + `Task` 树 + Worktree 状态） | 待办收件箱角标、全局看板、额度条、外部会话区 |
| **`S-11`–`S-13`** | 工具归并微胶囊 + Composer `@file`/`/`/截图附件投喂 + 3 秒审批卡（含 `updatedInput` 改写）+ 吸顶提醒横幅 + 待办角标 | 右栏 Diff/终端、单轮回滚/建 PR、热切器、Goal HUD |
| **`S-14`–`S-16`** | 右栏 `380px` 检查器正式显露（仅含「Diff 审阅」+「终端 PTY」两个已闭环 Tab）+ 外跳本地 IDE + Turn 单轮回滚 + PR/合并冲突闭环 | `AGY`/`Codex`/`Droid` 执行器、额度条、热切器、外部会话、团队/设计稿 Tab、Cron |
| **`S-17`** | 执行器选择器并列解锁 `Claude Code` 与 `Antigravity (AGY)` + `SoftPreempt` 改向等待条与强断钮 + `HARNESS_AUTH_EXPIRED` 联动桌面 PTY 重登恢复 | `Codex`/`Droid` 选项、多订阅 `Channel`、额度条、跨执行器热切器、外部会话、Goal HUD |
| **`S-19`**（含 `S-18` 底座） | 新建任务正式解锁全部 4 大执行器（`Claude` / `AGY` / `Codex` / `Factory Droid`）与 `effort` 能力钳制 + 顶栏四执行器只读徽标 + 多订阅 `Channel` 池直切 + Droid `15s` 非阻塞慢启动反馈 + 四执行器 PTY 重登恢复 | 左栏额度健康条、等价模型组/降级链配置、跨执行器 `/handoff` 热切 Popover、外部会话区 |
| **`S-20`** | 左栏底部额度健康条与明细浮层 + `Host Doctor & Settings` 等价模型组（`opus-5.5`）配置 + 项目设置降级链编辑器 + `RATE_LIMIT_EXHAUSTED` / `HARNESS_AUTH_EXPIRED` 一键切换同等价组/降级链横幅 | 任务顶栏任意手动跨执行器 `/handoff` 热切 Popover、`/handoff` 斜杠命令、`Safe-Point Switchback` 开关、外部会话区 |
| **`S-21`** | 任务顶栏跨执行器 `/handoff` 热切 Popover / Bottom Sheet + Composer `/` 解锁 `/handoff` + 时间线交接分界线（权威/兜底徽标与摘要展开）+ `Safe-Point Switchback` 待回切胶囊 | 左栏「外部会话」区、Goal 2.0 HUD、团队/设计稿 Tab、Cron 面板、全局看板 |
| **`S-22`** | 左栏「外部会话」增量发现区 + 零拷贝脱敏只读预览抽屉/Sheet + 活跃锁防护 + 一键接管/释放与差量追平（`M2` 收官） | Goal 2.0 HUD、团队/设计稿 Tab、Cron 面板、全局看板 |
| **`S-23`** | Composer `/` 解锁 `/goal` + 顶栏 `[Goal 2.0]` 入口 + `GoalContract` 配置浮层 + 会话顶栏 `32px` 吸顶棘轮 HUD + 时间线 `GoalIterated` 轮次行（闭环 `GAS-01`） | DAG 计划确认卡、团队模板分页与选择器、右栏「团队与监督」「设计稿」Tab、监督告警条、定时自动化 Cron 面板、多主机统一收件箱与 7 列看板 |
| **`S-24`** | 流内锚定 + 上滚吸顶联动 4 步 DAG 计划确认/修订批注卡（`PlanApprovalCard`，闭环 `SR-09`） | 右栏「团队与监督」Tab、团队模板分页与选择器、监督告警条、右栏「设计稿」Tab、Cron 面板、多主机收件箱与看板 |
| **`S-25`** | 统一设置中心「团队模板」分页 + 新建任务团队模板选择器 + 右栏「团队与监督」拓扑 Tab + 流内锚定与吸顶联动 `AGENTS.md` Diff 确认卡 | 监督者三触发器自动巡检区与置顶升级告警条、右栏「设计稿」Tab、Cron 面板、多主机收件箱与看板 |
| **`S-26`** | 右栏「团队与监督」Tab 完整无状态监督巡检专区（空闲 0 进程、倒计时、降频徽标、笔记流）+ 时间线 `SupervisorNoted` 巡检微胶囊 + 顶栏置顶 `SupervisorEscalationBanner` 与左栏升级徽标 | 右栏「设计稿」Tab、定时自动化 Cron 面板、多主机统一收件箱、7 列看板、归档 GC、`Cmd+K` |
| **`S-27`** | 右栏「设计稿」Tab（零 Key Codex 生图 + 上传参考图 + 双端高清预览与采用）+ 流内锚定与吸顶联动 `DesignAssetStreamCard`（闭环 `GAS-03`） | 定时自动化 Cron 面板、多主机统一收件箱、7 列看板、归档 GC、`Cmd+K` |
| **`S-28`** | 独立「定时自动化（Cron）」管理面板与新建/编辑表单（`200 ms` 未来 3 次预览、立即试跑、历史跳转、`queue/skip/run_once` 零雪崩补偿，`M3` 收官） | 多主机统一收件箱、单任务静音、7 列看板、全局额度大盘、归档 GC、`Cmd+K`、iOS `str0m` 局域网直连指示与 Face ID 门禁 |
| **`S-29`** | 多宿主机切换状态条 + 跨机「统一待办收件箱」（桌面 Modal / iOS 根底栏 ① `收件箱` + ② `会话`）+ 单任务静音（`SetTaskMute`）与全局免打扰状态联动 | 7 列全局看板、全局额度大盘、归档与 Worktree GC 面板、`⌘K` 全局检索、桌面托盘悬浮审批窗、iOS `str0m` 直连指示、Face ID 门禁、安全基线自检、v1 导入与影子切流 |
| **`S-30`** | 跨机 7 列全局看板（桌面切换 / iOS 根底栏 ③ `看板与主机`）+ 全局额度大盘（iOS 根底栏 ④ `额度与设置`）+ 终态任务归档（`ArchiveTask`）与脏保护 Worktree/大附件 GC 面板 | `⌘K` 全局 FTS5 检索、桌面 Vibrancy/托盘角标与悬浮审批窗、iOS `str0m` 局域网直连指示、Face ID 门禁、安全基线自检、v1 导入与影子切流 |
| **`S-31`** | `⌘/Ctrl+K` 全局命令与 FTS5 `trigram` `< 10 ms` 检索面板（`altitude="palette"`，含底栏 `gordonhu2025@gmail.com`）+ 桌面左栏 OS Vibrancy/Mica、系统托盘实时角标与全局悬浮快捷审批窗 | iOS `str0m` 局域网直连指示、本机 WebAuthn / Face ID 解锁门禁、安全基线自检、v1 导入与影子切流 |
| **`S-32`** | iOS 局域网 `str0m 0.26.0` WebRTC DataChannel 直连指示与探测 + 本机 `Client-Local` WebAuthn / Face ID 生物识别锁屏门禁（`M4` 收官） | 安全基线自检卡、只读 v1 项目清单导入助手、7 天影子压测遥测与切流核对单 |
| **`S-33`** | `Host Doctor & Settings`「安全基线自检（6 项体征 + 一键收紧数据目录权限）」+ 全站对抗安全与四象限无障碍回归总检 | 只读 v1 项目清单导入助手、7 天影子压测遥测与 v1 切流退役核对单 |
| **`S-34`** | 只读 v1 项目清单导入助手（严格 `O_RDONLY` 零改 `~/.cc-agent/`）+ 7 天影子压测遥测与 `GAS-01`–`GAS-04` 切流退役核对单（`M5` 与全项目 `34/34` 收官） | —（全项目 34 张微切片 100% 闭环，零空壳占位） |

---

## 四、 施工推进与分级人工签收节奏（`Q1`–`Q5` `/grill-me` 锁版共识）

以下五条铁律已同步写入 [CODING_STANDARDS.md](../../CODING_STANDARDS.md)（`v1.1`），对全部 34 张微切片刚性生效：

1. **严格渐进式显露与 `/__lab` 零泄露（`Q1 = A`）**：未端到端闭环的栏位/Tab/入口在生产 DOM 中 0% 渲染；`/__lab` 仅在 `import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1'` 下存在，生产包树摇清零。
2. **三段式异步反馈包络与零丢字回滚（`Q2 = A`）**：`0–150 ms` 静默锁定零转圈 → `150 ms–5 s` 行内阶段文案不锁屏 → `> 5 s` 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]`，任何失败或取消逐字还原草稿。
3. **意图优先流式锚定与手动展开免疫（`Q3 = A`）**：仅距底部 `< 32 px` 时 `rAF` 追底，上滚即解锁并浮现 `[↓ 回到最新输出 · 新增 N 条动作]`；手动展开打标 `userToggled = true` 永不自动合上；报错与审批卡永不折叠。
4. **任务级草稿隔离、`200 ms` 行内预检与脏表单防误关（`Q4 = A`）**：草稿与滚动位置按 `hostId + taskId` 持久隔离；可本地校验字段停顿 `200 ms` 内行内提示并置提交为 `Guarded`；`isDirty` 浮层按 `Esc`/点遮罩触发内联 `[继续编辑]` / `[放弃修改]` 保护。
5. **分级人工签收门禁（`Q5 = A`）**：
   - **UI 四象限截图人工签收节点（30 张 `UI-Visible`）**：`S-01`、`S-04` ~ `S-09`、`S-11` ~ `S-17`、`S-19` ~ `S-34` —— 每完成一张，均呈交 Playwright 四象限实机截图与双轴 `/review` 签收单，经用户确认后再执行 Git 提交并推进下一张 UI 切片。
   - **纯后端/协议/存储全绿连贯节点（4 张 `Headless-Foundation`）**：`S-02`、`S-03`、`S-10`、`S-18` —— 同样严格先写五维规格卡、垂直 TDD、`clippy`/`nextest` 零警告并通过双轴 `/review`，契约无歧义全绿时直接连贯推进至相邻 UI 签收节点一并汇报与确认提交。
