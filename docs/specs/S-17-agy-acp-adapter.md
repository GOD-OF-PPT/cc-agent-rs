# 微切片规格卡：`S-17 · AGY ACP 生产适配器、SoftPreempt 改向与登录过期终端恢复联动`

- **切片编号**：`S-17`
- **覆盖主流场景（`UC`）**：`UC-02`, `UC-09`（接入第二个真实生产执行器 Antigravity ACP，验证统一 `HarnessAdapter` 抽象、原生 ACP 多模态读图、`SoftPreempt` 运行中改向以及 `HARNESS_AUTH_EXPIRED` 端到端重登恢复，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `FD-2` §2.1 & §2.3（绝不硬编码写死易漂移的私有模型名列表，动态发现并双向归一化模型别名；绝不代收或持久化 Antigravity/Claude 订阅账号密码，登录过期一律引导回官方本机 CLI 完成重登再恢复会话；本切片为 **`M1` 里程碑收官节点**，严禁提前渲染 `M2` 的 `Codex`/`Droid` 假选项或热切器壳）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认；**`M1` 里程碑收官总签收节点**）
- **所属里程碑**：`M1`（闭环 **`SR-05` AGY ACP 实驱**，与 `S-07`–`S-16` 共同完成 `M1` 日常 1v1 深度编码全闭环）
- **前置依赖切片**：`S-10`, `S-11`, `S-12`, `S-13`, `S-15`
- **状态**：`Signed Off`（`M1` 里程碑收官 `11 / 11` 自动签收）
- **预计代码增量**：`~800 LoC`（`crates/cc-adapters/src/agy_acp.rs`、`crates/cc-engine/` 登录挂起恢复流、`apps/client/src/features/stream/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs}`、`crates/cc-adapters/src/agy_acp.rs`、`crates/cc-engine/`、`apps/client/src/features/tasks/`、`apps/client/src/features/stream/`、`apps/client/e2e/s17-agy-acp-auth-recovery.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 任务创建与任务顶栏执行器选择器正式并列显露 **`Antigravity (AGY)`** 与 **`Claude Code`**（动态加载 `AgyAcpAdapter::probe_capabilities()` 发现的可用模型目录与思考档位）；
  - **`SoftPreempt` 运行中改向状态条（`FD-2` §2.1）**：当 `AGY` 执行器正有变更型工具（`FileEdit`/`ShellExec`）运行且用户发出「插入引导」时，时间线流内实时展示 **`⏳ 等待当前工具落定后注入引导（上限 10s）`** + 行内紧急操作钮 **`[立即强断并改向]`**（触发 `SteerTurn { force_preempt: true }` 经 `ProcessTreeGuard` 强杀当前工具并立即续跑）；纯思考/文本态则瞬间软停并无感续跑，插行 `⚡ 已改向并续跑`；
  - **`HARNESS_AUTH_EXPIRED` 重登恢复闭环横幅（`UC-02` / `B-03`）**：无论是 `AGY` 还是 `Claude` 遇到订阅登录过期，任务安全进入 `PausedStandby` 并渲染三要素 `<ErrorBanner />`：
    - 桌面端显露 **`[打开内置终端重新登录]`**（自动切到 `S-15` 右栏 `终端 PTY` 并预填对应官方登录命令 `agy login` / `claude login` 待用户确认回车）+ **`[已登录，验证并恢复本轮]`**（重检 `HostDoctor` 登录态并通过 `session/load` / `--resume` 原位续跑）；
    - 移动端显露 **`[验证宿主机登录状态并恢复]`** 与本机重登提示（`S-20` 落地后再叠加「一键切同等价组执行器」）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 未接入的 `Codex`（`S-18`）与 `Droid`（`S-19`）执行器选项、左栏 `opus-5.5` 额度条（`S-20`）、跨执行器无损 `/handoff` 热切器 Popover（`S-21`）、外部会话接管区（`S-22`）、Goal 2.0 HUD（`S-23`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **标准 ACP 1.26 协议生产级驱动（`SR-05`）**：`crates/cc-adapters/src/agy_acp.rs` 基于 `agent-client-protocol-schema 1.26.0` 拉起 `agy acp --stdio`（全生命周期绑定 `S-10` `ProcessTreeGuard`），执行标准 JSON-RPC 2.0 `initialize` → `session/new`（或 `session/load` 续跑）→ `session/prompt`，全程无损透传 `_meta` 扩展字段；从 `session/new` 响应动态获取可用模型目录并执行双向模型别名归一化，绝不因上游模型版本更迭而硬编码崩溃；将 `S-12` 落盘的截图附件同时以原生 ACP `ContentBlock::Image` 与 `.agents/task/assets/input-<blake3>.<ext>` 路径投喂给 AGY（`FD-2` §2.3）。
2. **反向 `session/request_permission` 与 `SoftPreemptResume` 闭环**：AGY 发起的反向权限回调统一经第 0 层 `CommandSafetyGuard` → 第 1 层 `SafeCommandAstEvaluator` → `S-13` `ApprovalCard` 裁决（支持 `AllowOnce`/`AllowSession`/`Reject` 及 `30 分钟` 温休眠 + `session/load` 唤醒）；在 AGY 单飞阻塞 `session/prompt` 期间，严格实现 `FD-2` §2.1 的 `SoftPreemptResume` 双分支状态机（无变更工具立即 `session/cancel` 改向续跑；有变更工具最多等 `10 s` 并提供 `[立即强断并改向]`）。
3. **订阅过期零惊慌自救收官 `M1`（`UC-02` / `B-03`）**：遇到上游 OAuth 过期时绝不丢失任务上下文或强迫退出应用，而是安全挂起至 `PausedStandby` 并联动 `S-15` 应急终端完成官方 CLI 登录，随后一键校验恢复原会话，正式画上 `M1` 日常 1v1 深度编码闭环句号。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（AGY 未就绪）** | 宿主机未安装 `agy` 或未登录 | 执行器选择器中 `Antigravity (AGY)` 标示状态微标，点击提示跳转 `Host Doctor` | `宿主机未检测到已登录的 AGY CLI，请先前往环境体检查看安装与登录命令` | 安装登录后复检即刻可选 |
| **2. `Loading`（ACP 握手冷启动）** | 首次拉起 `agy acp --stdio` 执行 `initialize` + `session/new` | `0–150 ms` 静默；`150 ms–5 s` 行内阶段文案（超过 `15 s` 预算转 `HARNESS_BOOT_TIMEOUT`） | `正在启动 Antigravity ACP 会话…` | 握手成功进入流式思考/输出 |
| **3. `Ready`（AGY 会话就绪）** | Turn 完成，时间线与 `S-11`/`S-13`/`S-14`/`S-16` 完全一致 | 任务顶栏显示 `AGY · <model_id>` `<Badge />`，模型别名与能力动态呈现 | `Antigravity · claude-opus-4-6` / `空闲就绪` | 继续对话、审 Diff、回滚或交付 |
| **4. `Optimistic / Streaming`** | AGY 思考/工具流式输出，或运行中收到用户 `SoftPreempt` 引导 | 纯思考/文本态 `< 200 ms` 软停续跑插 `⚡ 已改向并续跑`；有变更工具在途时插 `⏳ 等待当前工具落定后注入引导` + 行内 `[立即强断并改向]`（10s 倒计时 `tabular-nums`） | `⏳ 等待当前工具落定后注入引导（剩余 7s）` + `[立即强断并改向]` | 工具落定或点击强断后无缝续跑新指令 |
| **5. `Offline-Queued`** | 宿主机离线时在 AGY 任务发送指令 | 复用 `S-06` 离线信箱徽标与 `[撤回]` | `宿主机离线，指令已加密暂存至离线信箱` | 宿主机上线执行或撤回 |
| **6. `Error-Recoverable`** | `HARNESS_AUTH_EXPIRED`（登录过期）或 `HARNESS_BOOT_TIMEOUT`（ACP 启动超时） | 流末 `<ErrorBanner />`（三要素）+ 任务转 `PausedStandby` | `当前执行器订阅登录已过期，任务已安全挂起（MacBook-Pro · AGY）` + `[打开内置终端重新登录]` `[已登录，验证并恢复本轮]`；`执行器启动超时，本地工作区未受影响` + `[重试启动]` | 完成官方登录一键恢复原会话，或重试启动 |
| **7. `Guarded / Disabled`** | 尝试在未安装 `agy` 的宿主机启动 AGY 任务，或重登验证未通过仍点恢复 | 按钮 `<Button disabledReason="..." />` 置灰并给出清晰引导 | `仍未检测到有效 AGY 登录态，请确认终端中已完成 agy login` | 完成登录后再点验证恢复 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `执行器与模型选择（AGY / Claude）` | `新建任务` / 任务顶栏 | 动态校验 `HostDoctor` 就绪态与发现的模型目录 | 选用 `ExecutorTriple { harness: Agy, model_id, effort }` 创建任务 | `< 16 ms` 切换并按探测能力钳制可用 `EffortLevel` | 宿主机缺失该执行器时阻断提交并引导去体检 |
| `插入引导（Steer）`（AGY 运行态） | Composer | 双重 IME 守卫 `false` 且非空 | `sendCommand(hostId, SteerTurn { task_id, text, force_preempt: false })` | 若在思考/正文态即刻 `session/cancel` 续跑；若在变更工具态显示 `⏳ 等待当前工具落定后注入引导` + `[立即强断并改向]` | 失败逐字恢复引导文本并呈 `<ErrorBanner />` |
| `立即强断并改向` | 流内等待条 | `SoftPreempt` 等待态活跃中 | `sendCommand(hostId, SteerTurn { task_id, text, force_preempt: true })` | `< 150 ms` 静默锁；宿主机经 `ProcessTreeGuard` 强杀在途工具并立刻用引导语续跑 | 失败呈 `<ErrorBanner />` 且不丢引导文本 |
| `打开内置终端重新登录` | `HARNESS_AUTH_EXPIRED` 横幅（仅桌面） | 桌面端且宿主机在线 | 展开右栏并切至 `S-15` `终端 PTY` Tab，向提示符写入 `agy login` / `claude login`（不自动盲按回车，交由用户确认） | `< 16 ms` 切换并聚焦终端 | 终端未就绪时自动触发 `openPty` |
| `已登录，验证并恢复本轮` | `HARNESS_AUTH_EXPIRED` 横幅 | 任务处于 `PausedStandby` | 先触发 `RunHostDoctor` 验证 `auth_state == Ready`，通过后派发 `sendCommand(hostId, ResumeSuspendedTurn { task_id })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在验证登录态并恢复会话…` | 若仍未登录则保持 `PausedStandby` 并明确提示请先完成终端登录，零数据丢失 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 执行器/模型选择为紧凑下拉 Popover；`HARNESS_AUTH_EXPIRED` 提供 `[打开内置终端重新登录]` 与 `[已登录，验证并恢复本轮]` | 执行器/模型选择为 Bottom Sheet（选项 `>= 48px`）；`HARNESS_AUTH_EXPIRED` 隐藏桌面自动聚焦提示并明确说明「在宿主机终端重登后点击下方恢复」，提供 `[验证宿主机登录状态并恢复]`（及可选切到移动端 `终端` 分段） |
| **键盘 / 焦点 / 软键盘** | `Esc` 关闭模型选择 Popover 并归还焦点；`:focus-visible` 2px 环 | 禁 `autoFocus`；`[立即强断并改向]` 按钮热区 `>= 44×44px` |
| **破坏性确认** | `[立即强断并改向]` 直接触发单步工具中断并续跑（不删已写源码，文件可由 `S-16` 回滚） | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 登录过期挂起期间保留原始被中断轮次的 Prompt、附件芯片与会话上下文 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 用户发出 `SoftPreempt` 引导后，在 `10 s` 倒计时第 `3 s` 时工具自行落定，但用户第 `3.05 s` 刚好点击了 `[立即强断并改向]` | 宿主机按 `turn_seq` 与在途工具原子标志位去重：发现工具已落定并已自动启动续跑 Turn 时，幂等忽略冗余 `force_preempt` 信号，零重复执行、零红框报错 |
| 桌面端正在内置终端里敲 `agy login` 完成认证，手机端提前点了 `[验证宿主机登录状态并恢复]` | 认证未完成前探针返回 `AuthRequired` 仅温和提示继续完成登录；认证完成后任一端点击恢复，宿主机单写 Actor 经 `cmd_dedup_log` 与状态锁仅恢复一次，双端同步切入活跃续跑流 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `HarnessModelDescriptor { harness: HarnessKind, canonical_id: String, display_name: String, #[serde(default)] aliases: Vec<String>, supported_efforts: Vec<EffortLevel>, supports_images: bool }`；
  - `HostDoctorReport` 以 `#[serde(default)]` 增量补齐 `discovered_models: Vec<HarnessModelDescriptor>`；
  - 新增 `ClientCommand::ResumeSuspendedTurn { task_id: String }`；
  - `DomainEvent::TurnSteered` 以 `#[serde(default)]` 增量补齐 `waiting_tool_call_id: Option<String>`（驱动 `SoftPreempt` 10s 等待条与 `[立即强断并改向]` 按钮精确渲染）；
  - 复用既有 `SteerMode::SoftPreempt`、`TurnErrorCategory::{AuthExpired, BootTimeout}`、`ErrorCode::{HarnessAuthExpired, HarnessBootTimeout}`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，复用 `sessions(harness, model_id, effort_level, external_thread_id, status)` 与 `event_log`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `HARNESS_AUTH_EXPIRED` | （既有码闭环）AGY 或 Claude 订阅登录失效 | `当前执行器订阅登录已过期，任务已安全挂起` | 桌面 `[打开内置终端重新登录]` + `[已登录，验证并恢复本轮]`；移动 `[验证宿主机登录状态并恢复]` |
| `HARNESS_BOOT_TIMEOUT` | （既有码闭环）`agy acp --stdio` 握手超过冷启动预算 | `执行器启动超时，本地工作区未受影响` | `[重试启动]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-17-agy-acp-happy-and-image`：选择 `Antigravity (AGY)` 动态发现模型，携带 1 张截图附件发送指令，演示原生图片块投喂、只读工具微胶囊、`session/request_permission` 审批卡与完整回复；
- [x] `scenario-17-soft-preempt-wait-and-force`：在 AGY 纯思考态发送引导立即软停续跑；在 AGY `ShellExec` 工具运行中发送引导显露 `⏳ 等待当前工具落定后注入引导` 与 `[立即强断并改向]`，验证点击强断立即改向续跑；
- [x] `scenario-17-auth-expired-pty-relogin-resume`：触发 `HARNESS_AUTH_EXPIRED` 挂起任务 → 桌面点击 `[打开内置终端重新登录]` 跳 `S-15` PTY 预填 `agy login` → 点击 `[已登录，验证并恢复本轮]` 经 `session/load` 原位恢复完成本轮。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `s17_agy_acp_adapter` 5/5 与 `s17_agy_soft_preempt_and_auth_resume` 1/1，使用可编程伪 `agy` ACP JSON-RPC 2.0 进程与真实 Git 仓库验证 `initialize`/`session/new`/`session/load`/`session/set_model`/`session/prompt`/`session/cancel`、`_meta` 原样透传、动态模型别名双向归一化、反向 `session/request_permission` + 第 0 层护栏阻断 + 取消中断、原生 ACP `ContentBlock::Image` 载荷、`SoftPreempt` 10s 超时与 `force_preempt` `ProcessTreeGuard` 强杀及双窗口竞态去重、`AuthExpired` 保留 `external_thread_id` 挂起与 `ResumeSuspendedTurn` 单飞恢复 + `SaveHostDoctorReport` 持久化 + 晚到重放拦截）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 = 399,170 B < 400 KiB` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、生产包 `ZERO_PROD_LEAK_PASS`
  - [x] 执行器列表仅含已闭环的 `Claude Code` 与 `Antigravity (AGY)`（0 个 `Codex`/`Droid` 或 `M2` 热切器假壳，严格遵守 `CS-02`）
  - [x] **`M1` 里程碑出口总检**：桌面 + iOS 贯通 `S-07`–`S-17` 完整 1v1 日常编码闭环（`s17` 8/8、`s09` 4/4、`s11` 8/8、`s06` 9/9 及全量 `109/109` Vitest 均 100% 通过）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`f225b43`（基线）→ `S-17` 签收提交
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round 4 独立审查，0 defects；验证 `session/load` 恢复、`SoftPreempt` 双分支与竞态去重、反向权限取消、单飞 `sessions.status == "paused_standby"` 守卫、3 项 Mock 剧本与 `M1` Zero-Stub 出口全量闭环）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round 4 独立审查，0 violations；验证零 `unsafe`、零热路径 `Value`、全量 `SecretRedactor`、受控 `<ErrorBanner stacked />` 与 `<ResponsiveOverlay desktopVariant="popover" />`、Flex `min-width: 0`、零生产泄露与原子预 `tokio::spawn` 状态清理）
- **视觉截图抽检结论（4 象限）**：`PASS` — 已逐张目视核验 8 张 `@2x` 四象限截图（`s17-agy-soft-preempt-*.png` 与 `s17-auth-relogin-recovery-*.png`），确认 `SoftPreempt` 等待条与 `[立即强断并改向]` 贴底显露清晰、桌面端挂起横幅与右侧 PTY `agy login` 预填无空白/无盲发回车、移动端 `>= 48px`/`>= 44×44px` 触控热区与暗亮双主题对比度一致且零横向溢出。
