# 微切片规格卡：`S-19 · Droid ACP 生产适配器（15s 冷启动预算）、多订阅 Channel 池化与四执行器全面解锁`

- **切片编号**：`S-19`
- **覆盖主流场景（`UC`）**：`UC-09`（接入第四个也是最后一个生产执行器 `Factory Droid ACP`，落地强制 `>= 15 s` 冷启动预算与非阻塞阶段进度反馈、同执行器多订阅 `Channel` 独立额度池化与池内零交接直切，正式在前端全面解锁全部四大生产 `Harness`，并为 `S-20`/`S-21` 承接 `UC-10` 提供多通道原语，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `CS-02`, `CS-03` `Q2`, `SR-05`（绝不读取、代存或跨网中转用户 Factory Droid / OpenAI / Anthropic / Google 原始 OAuth 凭据或 Cookie，多订阅 `Channel` 池化严格通过本机官方 CLI Profile / 配置目录隔离实现；绝不在 Droid `5.7–8.3 s` 冷启动期间用全屏遮罩锁死界面，侧栏与历史流始终 100% 可交互；本切片严禁提前渲染 `S-20` 左栏额度条、等价模型组配置、`S-21` 跨执行器 `/handoff` 热切 Popover 或 `S-22` 外部会话区）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单）
- **所属里程碑**：`M2`（闭环 **`SR-05` Droid ACP 实驱**，2/5）
- **前置依赖切片**：`S-17`, `S-18`
- **状态**：`Verified`（自动签收 `/goal`）
- **预计代码增量**：`~1,050 LoC`（`crates/cc-adapters/src/droid_acp.rs`、`crates/cc-adapters/src/{lib.rs,doctor.rs}`、`crates/cc-engine/` Channel 路由与 4 执行器重登恢复、`apps/client/src/features/{tasks,stream}/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs}`、`crates/cc-adapters/src/{droid_acp.rs,lib.rs,doctor.rs,mock.rs}`、`crates/cc-engine/src/stream_pump.rs`、`apps/client/src/bridge/`、`apps/client/src/features/{tasks,stream}/`、`apps/client/e2e/s19-four-harnesses-droid-channel.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - `CreateTaskOverlay` 交互式执行器选择器正式全面解锁 **4 大生产执行器**：`Claude Code`、`Antigravity (AGY)`、`Codex`、`Factory Droid`，动态加载各执行器探测模型目录并按模型能力实时钳制 `EffortLevel` 选项（如 `Codex · gpt-6.2-sol · xhigh`、`Droid · claude-opus-5-5 · high`）；`TaskWorkspaceHeader` 同步升级其**只读**执行器 `<Badge />` 以准确呈现 4 大执行器标识（交互式跨执行器 `/handoff` 热切 Popover 严守 `CS-02` 留待 `S-21`）；
  - **多订阅 `Channel` 选择器**：当宿主机为某 `Harness`（如 `Factory Droid`）配置了 `>= 2` 个订阅 `Channel`（如 `default`、`sub-b`）时，在新建任务与任务顶栏显露紧凑 `Channel` 切换控件，支持同执行器池内零 `/handoff` 直切；仅 `1` 个默认通道时不渲染多余噪音控件；
  - **Droid 慢冷启动行内透明阶段提示（`CS-03` `Q2`）**：`0–150 ms` 静默锁，`150 ms–15 s` 在流内展示非阻塞阶段文案 `正在启动 Factory Droid ACP 会话（冷启动约 6–8s）…`，不锁侧栏与滚动；
  - **`HARNESS_AUTH_EXPIRED` 四执行器重登全闭环**：桌面端 `[打开内置终端重新登录]` 完整覆盖全部 4 条官方登录命令（`claude login`、`agy login`、`codex login`、`droid login`），预填至 `S-15` PTY 待用户确认回车。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：左栏底部 `opus-5.5` 额度条、`Host Doctor & Settings` 等价模型组 / 项目降级链编辑器、`RATE_LIMIT_EXHAUSTED` 一键切同等价组按钮（`S-20`）；任务顶栏跨执行器 `/handoff` 热切 Popover / Bottom Sheet 与 `/handoff` 斜杠命令（`S-21`）；左栏「外部会话」区（`S-22`）；Goal 2.0 HUD（`S-23`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **生产级 `DroidAcpAdapter` 与 `>= 15 s` 冷启动硬预算（`SR-05`）**：`crates/cc-adapters/src/droid_acp.rs` 驱动本机 `droid exec --output-format acp`（标准 ACP 1.26 JSON-RPC 2.0，全生命周期绑定 `ProcessTreeGuard`、`4 MiB` `BoundedLineReader`、`16 KiB` stderr 环与全量 `SecretRedactor`），冷启动握手超时硬保底 **`>= 15 s`**（覆盖实测 `5.7–8.3 s` 冷启动波动，绝不误判为超时失败）；支持动态模型目录发现与 `opus-5.5` ↔ `claude-opus-5-5` 别名双向归一化、原生 ACP `ContentBlock::Image` 双轨读图、反向 `session/request_permission`（第 0 层 `CommandSafetyGuard` → 第 1 层 `SafeCommandAstEvaluator` → `ApprovalCard` + 30 分钟温休眠 `session/load` 唤醒）以及 `SoftPreempt` 双分支改向。
2. **多订阅 `Channel` 池化与池内零交接直切（`UC-09`）**：允许宿主机为同一 `Harness`（重点 `Factory Droid` 与 `Claude` / `Codex`）声明多个独立隔离的配置目录 `Channel`（`channel_id`，如 `default` / `sub-b`，仅传官方 CLI 环境变量如 `FACTORY_CONFIG_DIR` / `CODEX_HOME`，严格遵守 `B-03` 绝不触碰明文 Token）；各 `(HarnessKind, channel_id)` 独立采集与持久化 `quota_snapshots`，当在同执行器内切换 `Channel` 时直接复用当前 Worktree 与会话锚点实现零 `/handoff` 损耗池内直切。
3. **四大执行器正式全满贯解锁（`UC-09`）**：`MultiHarnessAdapter` 正式完成 `Claude`、`AGY`、`Codex`、`Droid` 四路分发；前端新建任务浮层与任务顶栏全面解锁四大执行器选择，完整闭环四套模型目录、思考档位钳制、Droid 慢启动行内透明反馈与四执行器 `HARNESS_AUTH_EXPIRED` 终端重登恢复。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（执行器未就绪）** | 宿主机未安装或未登录 `codex` / `droid` 等执行器 | 执行器选项带状态 `<Badge />`（未安装 / 需登录），不可盲目提交并附一键跳转 `Host Doctor` | `宿主机未检测到已登录的 Factory Droid CLI，请前往环境体检查看官方安装与登录命令` | 完成本机安装/登录并复检后即刻可选 |
| **2. `Loading`（Droid 慢冷启动）** | 宿主机已 ACK 后首次拉起 `droid exec --output-format acp` 握手（`150 ms ~ 15 s`）；注：若宿主机 ACK 前即超时 `> 5 s`，按 `Q2` 浮现双逃生舱 | `0–150 ms` 静默防闪烁；`150 ms–15 s` 流内行内阶段提示且提供 `[中断]`，**零全屏遮罩**，侧栏与历史滚动始终可用 | `正在启动 Factory Droid ACP 会话（冷启动约 6–8s）…` | 握手成功转流式输出；点 `[中断]` 立即回收进程树；超 `15 s` 转 `HARNESS_BOOT_TIMEOUT` |
| **3. `Ready`（四执行器就绪）** | 四大执行器均可选、任务空闲待命 | 任务顶栏展示 `<Badge />` 标识 `Harness · model_id · effort`（及多通道时的 `Channel` 徽标），数字与模型 ID 标 `translate="no"` | `Factory Droid · claude-opus-5-5 · high` / `Codex · gpt-6.2-sol · xhigh` | 发送指令、切换同池 `Channel` 或审 Diff |
| **4. `Optimistic / Streaming`** | Codex 原生 `NativeLive` 改向，Droid `SoftPreempt` 改向，或指令发送未获宿主机 ACK 超 `5 s` | Codex 流内瞬间插 `⚡ 已实时注入引导`；Droid 变更工具在途时插 `⏳ 等待当前工具落定后注入引导（剩余 Ns）` + `[立即强断并改向]`（`tabular-nums`）；宿主机 ACK 前 `> 5 s` 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | `⚡ 已实时注入引导` / `⏳ 等待当前工具落定后注入引导（剩余 8s）` | 工具落定、点击强断、入信箱或取消无损还原草稿 |
| **5. `Offline-Queued`** | 宿主机离线时发送任务/指令 | 复用 `S-05` / `S-06` 离线信箱徽标与 `[撤回]` | `宿主机离线，指令已加密暂存至离线信箱` | 宿主机上线消费或撤回 |
| **6. `Error-Recoverable`** | `HARNESS_BOOT_TIMEOUT`（超过 `15 s` 预算）或 `HARNESS_AUTH_EXPIRED` | `<ErrorBanner stacked />`（三要素） | `执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响` + `[重试启动]`；`当前执行器订阅登录已过期，任务已安全挂起` + `[打开内置终端重新登录]`（`droid login`/`codex login`）`[已登录，验证并恢复本轮]` | 重试启动或完成官方 CLI 重登一键原位恢复 |
| **7. `Guarded / Disabled`** | 选中不支持 `max` 档位的 Codex 模型（如 `gpt-6.2-sol` / `o3`）或尝试选择未就绪执行器 | 不支持的 `EffortLevel` 选项隐藏或禁用并自动钳制至最高合法档位；未就绪执行器提交钮 `<Button disabledReason="..." />` | `当前模型最高支持 xhigh 推理档位，已自动对齐` / `请先在宿主机完成对应 CLI 登录` | 选择合法档位或就绪执行器 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `四执行器与模型/档位选择器` | `CreateTaskOverlay` | 实时对照 `HostDoctorReport` 探测态与 `supported_efforts` 能力表自动钳制 `EffortLevel` | `sendCommand(hostId, CreateTask { ..., triple, channel_id })` | `< 16 ms` 切换高亮与模型列表；提交走三段包络 | 宿主机未安装/未登录时置 `Guarded` 并引导体检；失败保留全部表单输入 |
| `同执行器 Channel 池切换`（仅 `>= 2` 通道时渲染） | `CreateTaskOverlay` / `TaskWorkspaceHeader` | 目标 `channel_id` 在宿主机已配置且非当前通道，且当前无正在执行的 Turn | 池内直切 `sendCommand(hostId, SwitchExecutor { task_id, target: current_triple, channel_id: Some(next_ch), enable_safe_switchback: false })` | `< 150 ms` 静默锁；`150 ms–5 s` 行内提示 `正在切换至订阅通道 sub-b…`；`> 5 s` 双逃生舱 | 失败回滚原 `channel_id` 徽标并呈 `<ErrorBanner />`，零上下文丢失 |
| `打开内置终端重新登录`（四执行器全覆盖） | `HARNESS_AUTH_EXPIRED` 横幅（仅桌面） | 桌面端且宿主机在线 | 切至 `S-15` 右栏 `终端 PTY` 并预填对应官方命令（`claude login` / `agy login` / `codex login` / `droid login`，不盲发回车） | `< 16 ms` 展开并聚焦 PTY | PTY 未启动自动调用 `openPty` |
| `已登录，验证并恢复本轮` | `HARNESS_AUTH_EXPIRED` 横幅 | `sessions.status == "paused_standby"` | `RunHostDoctor` 验证 `Ready` → `ResumeSuspendedTurn { task_id }` | `< 150 ms` 静默锁；`150 ms–5 s` `正在验证登录态并恢复会话…`；`> 5 s` 未获 ACK 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 未通过仍保持 `PausedStandby` 并明确提示对应 CLI 登录命令 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 4 执行器与模型/Channel 选择使用 `<ResponsiveOverlay desktopVariant="popover" altitude="overlay" />`；顶栏 `28/32px` 紧凑胶囊 | 使用 Bottom Sheet（`overscroll-behavior: contain`，每行选项高度 `>= 48px`）；长模型名/通道名 `min-width: 0` + `<MiddleTruncate />` |
| **键盘 / 焦点 / 软键盘** | 方向键/Tab 遍历四大执行器、`Esc` 栈顶关闭并归还焦点、`:focus-visible` `2px` 环 | 禁用 `autoFocus`；所有操作按钮热区 `>= 44×44px` |
| **破坏性确认** | 同池 `Channel` 直切无文件破坏性；强断在途工具同 `S-17` | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | `CreateTaskOverlay` `isDirty` 关闭保护；切换执行器时保留已输入的任务标题与草稿 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 用户发起 Droid Turn 后在 `6 s` 冷启动握手期间，于另一端点击「中断任务」或切换到别的任务 | `DroidAcpAdapter` 握手 `select!` 优先响应 `cancel.cancelled()`，立即通过 `ProcessTreeGuard` 回收正在冷启动的 `droid` 子进程树返回 `Interrupted`；切换查看其他任务绝不中断后台正在启动的 Droid 会话 |
| 双端同时对同一 Droid 任务发起池内 `Channel` 切换（`default → sub-b`） | 宿主机单写 Actor 经 `cmd_dedup_log` 与会话状态锁串行化，同目标通道第二次请求幂等收敛，双端顶栏徽标同步更新为 `sub-b` |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `HarnessChannelDescriptor { harness: HarnessKind, channel_id: String, display_name: String, #[serde(default)] is_default: bool }`；
  - `HostDoctorReport` 与 `DomainEvent::HostDoctorUpdated` 均以 `#[serde(default)]` 增量补齐 `channels: Vec<HarnessChannelDescriptor>`（保证静态快照与实时推送一致同步多订阅通道目录）；
  - `ClientCommand::CreateTask`、`TaskDetail` 与 `DomainEvent::ExecutorSwitched` 均以 `#[serde(default)]` 增量补齐 `channel_id: Option<String>`（缺省视为 `"default"`，保证双端实时同步池内通道切换徽标）；
  - 复用 `ClientCommand::SwitchExecutor`（当 `target.harness == current.harness` 且仅变更 `channel_id` 时走同池零 `/handoff` 直切快路径）、`ErrorCode::{HarnessBootTimeout, HarnessAuthExpired, HarnessNotInstalled}`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，直接复用 `sessions.channel_id`（`0001_host_init.sql` 第 87 行已冻结）与 `quota_snapshots(harness, channel_id)`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `HARNESS_BOOT_TIMEOUT` | （既有码闭环 Droid `>= 15 s`）`droid exec --output-format acp` 握手超 15 秒冷启动预算 | `执行器启动超时（已超 15s 冷启动预算），本地工作区未受影响` | `[重试启动]` |
| `HARNESS_AUTH_EXPIRED` | （既有码覆盖四大执行器）任一 CLI 订阅登录失效 | `当前执行器订阅登录已过期，任务已安全挂起` | 桌面 `[打开内置终端重新登录]` + `[已登录，验证并恢复本轮]`；移动 `[验证宿主机登录状态并恢复]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-19-droid-slow-boot-and-four-harnesses`：演示全部 4 大执行器可选、Codex `gpt-6.2-sol · xhigh` 档位钳制、Droid 冷启动 `150 ms ~ 15 s` 非阻塞行内阶段文案（验证期间侧栏切换与滚动流畅不锁屏）与完成流式输出；
- [x] `scenario-19-dual-channel-zero-handoff-switch`：为 `Factory Droid` 配置 `default` 与 `sub-b` 双订阅 `Channel`，验证同执行器池内零 `/handoff` 直切与独立 `quota_snapshots` 记录；
- [x] `scenario-19-droid-boot-timeout-and-codex-auth-recovery`：验证 Droid 超 `15 s` 冷启动超时呈现 `<ErrorBanner />` 一键 `[重试启动]`，以及 Codex/Droid 登录过期联动桌面 PTY 预填 `codex login` / `droid login` 并原位恢复。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `s19_droid_acp_adapter` 5/5 与 `s19_dual_channel_switch` 2/2，覆盖 `>= 15 s` 预算、`_meta.quota` 透传、双向别名、`SoftPreempt`、双 `Channel` 非秘钥目录隔离与池内零交接直切）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 = 372,505 B < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，`20/20` 通过）：
  - [x] 零横向溢出、零 `console.error`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`
  - [x] 执行器列表准确呈现 4 大执行器，且 `S-20` 额度条、`S-21` 热切 Popover、`S-22` 外部会话区在 DOM 中 0% 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`e9e9f9f`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（0 defects · Round-3 独立评审员 `60998dd1-a030-4ec2-9659-0f5cf3a6304c`；历经 R1/R2 问题全量清零闭环）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（0 violations · Round-3 独立评审员 `264cd3aa-4869-497a-a3c9-e6d20559a4de`；`CS-01`–`CS-12`、零违规 UI 门禁、零 `Value`/零禁库/零明文秘钥全通过）
- **视觉截图抽检结论（4 象限）**：`PASS` — 已人工自检 `Desktop 1440×900`（Dark/Light）与 `iOS 390×844`（Dark/Light）`@2x` 实机截图（`s19-four-harnesses-droid-boot-*` 与 `s19-dual-channel-recovery-*`）：四执行器选择器、Droid 非阻塞行内冷启动阶段条、顶栏 `Factory Droid · claude-opus-5-5 · high` / `claude-sonnet-4-6 · high` 徽章间距与截断、双通道 `通道: sub-b ▾` 控件、`15s` 超时横幅及页脚联系方式均清晰无溢出，零未来切片占位元素。
