# 微切片规格卡：`S-11 · Claude 生产适配器与时间线工具归并微胶囊`

- **切片编号**：`S-11`
- **覆盖主流场景（`UC`）**：`UC-05`, `UC-09`（接入首个真实生产执行器 Claude Code 并在无气泡工程流内结构化呈现探索/改文件/跑命令三类工具调用，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-03`（零 API Key 代理、100% 调用本机 `claude` CLI 既有订阅；严禁修改用户 `~/.claude/` 全局设置文件；绝不提前在界面渲染 `AGY`/`Codex`/`Droid` 假选项或未接通的审批/Diff 壳）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`（闭环 **`SR-06` Claude `stream-json` 实驱**）
- **前置依赖切片**：`S-06`, `S-09`, `S-10`
- **状态**：`✅ 已签收收官（/goal 自动签收 · 双轴 /review PASS）`
- **预计代码增量**：`~800 LoC`（`crates/cc-adapters/src/claude.rs` + `apps/client/src/features/stream/` 工具胶囊与行组件）
- **涉及包与目录**：`crates/cc-adapters/src/claude.rs`、`crates/cc-engine/`、`apps/client/src/features/stream/`、`apps/client/e2e/s11-claude-tool-pills.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 任务创建与任务顶栏执行器列表中正式显露 **`Claude Code`** 真实生产驱动（从 `HostDoctor` 与探测到的模型能力动态填充；开发/测试模式保留 `Mock`）；
  - 无气泡工程流内三类结构化工具原语（零聊天气泡、`tabular-nums` 耗时与退出码）：
    1. **`ReadOnlyToolGroupCapsule`（只读探索自动归并微胶囊）**：连续的 `ToolCategory::ReadOnly` 工具（`Read`、`Glob`、`Grep`、`LS`）自动合并为紧凑单行胶囊（流式进行中显示当前探索项，完成后归并为 `已探索 N 处代码 · 1.2s ▸`；点击展开详情打标 `userToggled = true` 永久不被流式合上，严格遵守 `CS-05`）；
    2. **`FileEditRow`（文件修改独立锚点行）**：独立渲染修改文件 `<MiddleTruncate />` 路径 + 等宽 `+add / -del` 徽标（点击展开行内精简变更摘要；在 `S-14` 中平滑升级为一键定位右栏 Diff hunk，本切片零假按钮）；
    3. **`ShellExecRow`（命令执行独立行）**：单行展示状态圆点、等宽命令摘要、`tabular-nums` 耗时与退出码 `<Badge />`，点击展开/收起流式 `ToolCallOutputDelta` 等宽输出日志（`exit_code != 0` 或 `!ok` 强制自动展开且**永不自动折叠**，遵守 `CS-05`）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - Composer `@file`/`/`/图片附件菜单（`S-12`）、`Supervised` 交互式审批卡与原地改写（`S-13`——本切片 `ClaudeAdapter` 先打通 `ReadOnly` / `FullAuto` 及安全自动放行路径并把审批挂钩接缝预留给 `S-13`）、右栏 Diff 与 PTY 检查器（`S-14`/`S-15`）、Turn 回滚与 PR 交付（`S-16`）、`AGY`/`Codex`/`Droid` 执行器选项（`S-17`/`S-18`/`S-19`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **首个真实生产 Harness 全链路跑通（`SR-06`）**：用户在任务中选择 `Claude Code`，输入真实编码指令后，`cc-daemon` 在任务隔离 Worktree 内经 `ClaudeAdapter` 拉起 `claude -p --verbose --input-format stream-json --output-format stream-json`（续跑自动附带 `--resume <external_thread_id>`），全过程绑定 `S-10` `ProcessTreeGuard` 与第 0 层 `CommandSafetyGuard`，运行中发「插入引导」走 **`NativeLive`** 直接向 `stdin` 注入用户消息帧（`FD-2` §2.1），按「中断」`<= 300 ms` 原子收割整棵孙进程树。
2. **超大单行 NDJSON 零 OOM 防护**：Claude Code 偶尔在单条 `tool_result` JSON 行吐出数兆字节终端输出；`ClaudeAdapter` 使用受限流式行读取器，对 `> 4 MiB` 的超长单行安全截断并附 `[内容超过 4 MiB 已截断]` 标记，同时经 `SecretRedactor` 全量脱敏后再入 `event_log`，杜绝 OOM 崩溃与秘钥落盘。
3. **高信噪比工具归并工程流（`Q3 = A`）**：Agent 连续执行 8 次 `Read`/`Grep`/`Glob` 探索仓库时，时间线绝不刷出 8 个庞大卡片，而是平滑聚合为 1 枚 `已探索 8 处代码 · 1.4s ▸` 微胶囊；而改文件（`FileEdit`）与跑测试命令（`ShellExec`）独立凸显，失败命令自动展开高亮错误输出且永不被新事件自动折叠。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（本轮无工具调用）** | Claude 纯文本问答，未调用任何工具 | 不渲染任何空工具占位条，仅呈现 `ThinkingBlock` 与 `MarkdownMessage` | — | 后续轮次出现工具调用时动态插入 |
| **2. `Loading`（拉起 CLI 握手）** | 发送首轮指令后 `claude` 进程启动期 | 遵循 `0–150 ms` 无转圈 / `150 ms–5 s` 行内阶段文案 | `正在启动 Claude Code 会话…` | 收到首个流事件立即切换至流式渲染 |
| **3. `Ready`（工具执行完结）** | 连续只读探索、文件修改或命令退出码 `0` 完结 | 只读组折叠为单行微胶囊；`FileEdit` 显示绿/红 `+add / -del`；`ShellExec` 显示绿色圆点与 `exit 0` | `已探索 6 处代码 · 1.1s ▸` / `已修改 src/lib.rs (+24 -8)` / `cargo test · exit 0 · 2.4s` | 点击任意微胶囊/行展开详情（打标 `userToggled = true`） |
| **4. `Optimistic / Streaming`** | 工具正在运行、`ToolCallOutputDelta` 持续涌入、或用户注入 `NativeLive` Steer | 当前运行工具圆点脉冲；只读组胶囊显示动态计数与当前动作；流内 `< 32 px` 追底；Steer 立即插行 | `正在探索代码（已查 4 处）：读取 crates/cc-engine/src/lib.rs…` / `正在执行 cargo nextest…` / `⚡ 已实时注入引导` | 工具落定后按类型归并或固定结果态 |
| **5. `Offline-Queued`** | 宿主机离线时发送任务指令或 Steer | 复用 `S-06` 琥珀黄信箱徽标与 `[撤回]` | `宿主机离线，指令已加密暂存至离线信箱` | 宿主机上线执行或撤回 |
| **6. `Error-Recoverable`** | Shell 命令返回非零退出码、`Claude` 登录过期（`AuthExpired`）、限流（`RateLimitExhausted`）或命中第 0 层护栏（`GuardBlocked`） | 失败的 `ShellExecRow` 强制展开红色左边框日志且**永不折叠**；Turn 失败渲染 `<ErrorBanner />`（三要素） | `命令执行失败（exit 101）` / `Claude Code 订阅登录已过期，请在本机重新登录（MacBook-Pro · Claude）` + `[打开环境体检]` / `[重试本轮]` | 排查日志修复、重登或点击一键重试 |
| **7. `Guarded / Disabled`** | 宿主机未安装或未登录 `claude` CLI | 新建任务与执行器选择中 `Claude Code` 标为不可用并附原因，引导一键去 `Host Doctor` 复制安装/登录命令 | `宿主机未检测到已登录的 Claude Code，请先在环境体检中完成配置` + `[打开环境体检]` | 本机完成安装登录并复检后自动启用 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `已探索 N 处代码` 微胶囊 | 工程流时间线 | 无 | 本地切换展开/折叠并写入 **`userToggled = true`** | `< 16 ms` 展开逐条只读工具列表及输出摘要；手动展开后后续流式增量绝不自动合上 | — |
| `FileEditRow` 文件修改行 | 工程流时间线 | 无 | 本地切换展开行内编辑摘要（`S-14` 升级为直跳右栏 Diff） | `< 16 ms` 响应，路径采用 `<MiddleTruncate />` | — |
| `ShellExecRow` 命令执行行 | 工程流时间线 | 无 | 切换展开/折叠等宽 stdout/stderr 区块（失败行默认展开，需手动点击才可折叠） | `< 16 ms` 响应；内置 `[复制输出]` 按钮 | — |
| `插入引导（Steer）`（`Enter`） | 运行态 Composer | 双重 IME 守卫 `false` 且非空 | `sendCommand(hostId, SteerTurn)` → `ClaudeAdapter` 写 `stream-json` stdin 帧 | `< 16 ms` 插入 `⚡ 已实时注入引导` 锚点 | 若进程已退出则平滑转为开启下一轮或逐字保留草稿并呈 `<ErrorBanner />` |
| `重试本轮` | 失败 `<ErrorBanner />` | `retryable == true` | 复用原 `prompt` 发起 `sendCommand(hostId, SendTurn)` | `< 150 ms` 静默锁防连击；进入新一轮流式渲染 | 再次失败仍保留原指令供 `[恢复草稿]` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 居中 `max-width: 860px` 单栏工程流，微胶囊单行高 `28–32px`，命令输出区块支持横向滚条 | `100%` 满宽流，微胶囊与工具行触控高度 `>= 44px`，长路径自动 `<MiddleTruncate />` 杜绝横向撑爆 |
| **键盘 / 焦点 / 软键盘** | 工具胶囊支持 `Tab` 聚焦 + `Enter`/`Space` 展开，`:focus-visible` 2px 环 | 无悬浮依赖，全部操作显式可点击 |
| **破坏性确认** | 复用 `S-06` 中断逻辑与 `S-10` 护栏拦截 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | `userToggled` 展开状态按 `taskId + groupId` 驻留内存，切换任务再切回不重置已展开报错日志 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| `ToolCallOutputDelta` 高频洪流（如 `cargo test` 连续打印 2,000 行）期间手机切后台再亮屏 | 宿主机对单条超长行施加 `4 MiB` 截断上限并将增量日志落盘；客户端重连经 `since_seq` 追平并由 `streamReducer` 幂等聚合同一 `call_id` 输出，无重复行、无卡顿 |
| 同一 Turn 内只读工具与改文件工具交替穿插（如 `Read × 3 → FileEdit → Read × 2`） | `streamReducer` 严格仅归并**连续相邻**的 `ToolCategory::ReadOnly` 工具（形成 `3 处` 微胶囊 → 独立 `FileEditRow` → `2 处` 微胶囊），保证因果时间顺序 100% 忠实于真实执行轨迹 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出）**：
  - 完整复用既有 `DomainEvent::{ToolCallStarted, ToolCallOutputDelta, ToolCallCompleted, FileEdited, TurnSteered, TurnFailed}`、`ToolCategory`、`SteerMode::NativeLive`、`TurnErrorCategory` 与 `sessions.external_thread_id`；
  - `ToolCallCompleted` 增量新增 `#[serde(default)] pub output_truncated: bool`（标记后端 `4 MiB` 截断，供前端显示 `已截断超长输出` 微标）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，复用 `sessions(external_thread_id, context_usage_pct, status)` 与 `event_log`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `HARNESS_AUTH_EXPIRED` | （既有码接入）Claude CLI 返回登录失效 / OAuth token 过期 | `当前执行器订阅登录已过期，任务已安全挂起` | `[打开环境体检]`（`S-17` 升级为内置终端直登恢复） |
| `HARNESS_NOT_INSTALLED` | 目标宿主机未安装选定的 CLI 可执行文件 | `宿主机未检测到目标执行器 CLI，请先完成安装` | `[打开环境体检]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-11-readonly-collapse-and-user-toggle`：依次发射 5 个连续 `ReadOnly` 工具 → `FileEdit` → 2 个 `ReadOnly` → `ShellExec(exit 0)`，验证精确归并数量、手动展开 `userToggled = true` 面对后续流事件永不自动合上；
- [x] `scenario-11-shell-fail-and-truncated-output`：演示 `ShellExec(exit 101)` 自动展开红色错误日志且后续新消息抵达后仍保持展开、以及 `output_truncated: true` 截断徽标；
- [x] `scenario-11-native-steer-and-auth-expired`：运行中注入 `NativeLive` 引导语呈现 `⚡ 已实时注入引导`；另设剧本触发 `TurnErrorCategory::AuthExpired` 渲染三要素 `<ErrorBanner />`。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（`s11_claude_adapter` 7/7 + `s11_claude_stream_resume` 1/1，覆盖完整 `stream-json` 协议解析、`--resume` 参数透传、stdin 实时 Steer、`6 MiB` 超长单行防 OOM 截断、第 0 层护栏阻断与 `SecretRedactor` 脱敏、`ProcessTreeGuard` 中断零残留、关闭 `steer_rx` 零活锁）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `WASM_GZIP_BYTES=355963 < 409600` + `ZERO_PROD_LEAK_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、移动端所有胶囊/行热区 `>= 44×44px`
  - [x] 断言 `userToggled = true` 永久免疫折叠与 `exit_code != 0` 强制展开不折叠（含运行期手动折叠后失败复位展开）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`12c223549235c1af5aa370a0a3b5d7173ea8ed4b`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（第 2 轮复审 0 项问题；首轮 4 项问题与 2 项建议全部闭环修复）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（第 2 轮复审 0 项违规；首轮 3 项硬性违规与 2 项建议全部闭环修复）
- **视觉截图抽检结论（4 象限）**：`PASS`（8 张 `@2x` 实机截图全量人工自检通过，修复并验证移动端 `ShellExecRow` 折行无裁切与 `<Button>` 内部弹性间距）
