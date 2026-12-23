# 微切片规格卡：`S-18 · CodexAdapter app-server 生产适配器、双向审批、effort 能力钳制与实时配额采集`

- **切片编号**：`S-18`
- **覆盖主流场景（`UC`）**：`UC-09`（接入第三个真实生产执行器 `Codex app-server`，落地双向 NDJSON JSON-RPC 2.0 驱动、原生 `NativeLive` 运行中插话引导、双向命令/补丁审批、模型 `effort` 能力边界钳制与实时 `account/rateLimits/updated` 配额采集，并为后续 `S-20`/`S-21` 承接 `UC-10` 额度治理与热切夯实底层原语，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `FD-2` §2.1 & §2.3 & §2.4, `FD-3` §3.1–§3.3, `FD-6` §6.3, `domain-spec.md` §3.2, `SR-06`（绝不读取、代存或跨网传输用户 ChatGPT / OpenAI OAuth 凭据或 API Key，完全复用本机已登录的 `codex` CLI；绝不绕过第 0 层 `CommandSafetyGuard`，即使 `PermissionLevel::FullAuto` 也必须拦停 30+ 高危命令与 PowerShell UTF-16LE Base64 混淆变体；绝不将瞬时网络/代理/5xx 误判为 `RateLimitExhausted`；本切片为 `Headless-Foundation`，**严禁提前在前端渲染 `Codex`/`Droid` 假选项、额度条或热切器壳**）
- **切片类型（`Q5` 门禁）**：`Headless-Foundation`（无新增前端 UI 控件；严格执行五维规格卡、垂直 TDD、`clippy`/`cargo test`/`WASM < 400 KiB` 门禁与双轴独立 `/review` 全绿后连贯推进至相邻 `UI-Visible` 切片 `S-19`）
- **所属里程碑**：`M2`（闭环 **`SR-06` Codex `app-server` 生产驱动**，1/5）
- **前置依赖切片**：`S-07`, `S-10`, `S-11`, `S-12`, `S-13`, `S-17`
- **状态**：`Verified`
- **预计代码增量**：`~1,200 LoC`（`crates/cc-adapters/src/codex.rs`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-adapters/src/{lib.rs,doctor.rs,mock.rs}`、`crates/cc-engine/src/stream_pump.rs` 与全量垂直集成测试）
- **涉及包与目录**：`Cargo.toml`、`crates/cc-protocol/src/{domain.rs,error.rs}`、`apps/client/src/bridge/generated/`、`crates/cc-db/src/{lib.rs,host_store.rs,replica_store.rs}`、`crates/cc-adapters/src/{codex.rs,lib.rs,doctor.rs,mock.rs}`、`crates/cc-adapters/tests/s18_codex_adapter.rs`、`crates/cc-engine/src/stream_pump.rs`、`crates/cc-engine/tests/s18_codex_quota_and_steer.rs`
- **本切片新增显露的 UI 控件（100% 闭环）**：无新增前端 UI 控件（本切片为 `Headless-Foundation`；前端执行器选择器继续仅显露已闭环的 `Claude Code` 与 `Antigravity (AGY)`，直到 `S-19` 完成 `DroidAcpAdapter` 后一次性端到端解锁全部 4 大执行器）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：前端 `Codex` / `Droid` 选择器与多订阅 `Channel` 下拉（`S-19`）、左栏底部额度健康条与等价模型组/降级链设置（`S-20`）、跨执行器热切 Popover / Bottom Sheet 与 `/handoff` 斜杠命令（`S-21`）、左栏「外部会话」区（`S-22`）、Goal 2.0 HUD（`S-23`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **生产级 `codex app-server --stdio` NDJSON JSON-RPC 2.0 驱动（`SR-06`）**：`crates/cc-adapters/src/codex.rs` 拉起本机 `codex app-server --stdio`（全生命周期绑定 `S-10` `ProcessTreeGuard` 且 fail-closed `attach`、清理逻辑置于 `timeout` 外防孤儿进程），严格执行 `initialize` → `initialized` 通知 → `thread/start`（新会话）或 `thread/resume`（断点续跑，`excludeTurns: true`）→ `turn/start`，将 `item/reasoning/*`、`item/agentMessage/delta`、`item/started` / `item/completed`（`commandExecution` / `fileChange` / `mcpToolCall` / `dynamicToolCall` / `webSearch`）、`item/commandExecution/outputDelta`、`item/fileChange/outputDelta` 与 `thread/tokenUsage/updated` 零 `serde_json::Value` 强类型映射为标准 `DomainEvent`（4 MiB `BoundedLineReader` 防 OOM、`16 KiB` stderr 环形缓存、全量 `SecretRedactor` 脱敏）；同时按 `FD-2` §2.3 将任务截图以 `{"type":"localImage","path":...}` 与 `.agents/task/assets/input-<blake3>.<ext>` 双轨投喂。
2. **双向审批（含 `FullAuto` 第 0 层硬拦截）与 `NativeLive` 运行中改向**：为了确保第 0 层 `CommandSafetyGuard` 在 `PermissionLevel::FullAuto` 下同样不可绕过（`CS-10`），向 `codex app-server` 统一声明 `approvalPolicy: "on-request"` 与 `approvalsReviewer: "user"`，接管全部双向审批回调（v2 `item/commandExecution/requestApproval`、`item/fileChange/requestApproval` 及兼容 `execCommandApproval`、`applyPatchApproval`）：先过第 0 层 `CommandSafetyGuard`（命中高危即刻回复 `decline` 阻断）→ `FullAuto` 自动放行或 `Supervised` 过第 1 层 `SafeCommandAstEvaluator` → 第 2 层 `TurnApprovalHandler`（支持 `AllowOnce` → `"accept"`、`AllowSession` → `"acceptForSession"`、`Reject` → `"decline"` 及 `30 分钟` 温休眠 `ProcessTreeGuard` 回收 + `thread/resume` 唤醒）；在 Turn 运行中收到 `steer_rx` 时，不杀进程而直接发送 `turn/steer`（携带 `expectedTurnId`）并发射 `DomainEvent::TurnSteered { mode: SteerMode::NativeLive, waiting_tool_call_id: None }`。
3. **模型 `effort` 能力钳制、实时配额持久化与精准错误分级**：通过 `model/list` 与内置兜底目录（含 `gpt-6.2-sol`、`gpt-5.4`、`o3`）动态发现 Codex 模型及其 `supportedReasoningEfforts`，`clamp_codex_effort` 按模型能力边界确定性钳制不合法档位（如 `Max` 自动钳制为 `Xhigh`，或对仅支持至 `High` 的模型将 `Xhigh` 钳制为 `High`），同时透传未知上游新模型名不崩溃；实时消费 `account/rateLimits/updated` 与主动 `probe_quota()`（`account/rateLimits/read`）计算 `< 80%` `Healthy` / `>= 80%` `Warning` / `>= 100%` `Exhausted` 与 `resets_at_ms`，发射 `DomainEvent::QuotaUpdated` 并经 `cc-db` 原子持久化至 `quota_snapshots` 与桌面 `replica_quotas`；严格按 `CodexErrorInfo` 区分 `RateLimitExhausted`、`AuthExpired`（保留 `external_thread_id` 与 `paused_standby` 供 `S-17`/`S-19` 重登恢复）、`ContextWindowExceeded` 与 `TransientNetwork`（5xx/连接断开绝不误判为限流）；同步实现 `extract_authoritative_handoff` 只读提取钩子与 `MultiHarnessAdapter` 三路分发。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

> **Headless-Foundation 说明**：本切片不新增前端视觉组件；下表登记 `CodexAdapter` 后端产出的规范事件、状态与结构化 `AppError` 经既有/后续视图消费时的精确映射，确保零裸异常与文案一致性。

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（Codex 未就绪）** | 宿主机未安装 `codex` 或尚未登录 | 复用 `S-07` `Host Doctor` `Codex` 工具行状态徽标与官方命令复制按钮 | `未检测到 codex CLI，请执行官方安装命令后复检` / `需执行 codex login 完成登录` | 安装或登录后点击「重新检测」 |
| **2. `Loading`（app-server 握手预热）** | 启动 `codex app-server --stdio` 执行 `initialize` → `initialized` → `thread/start` | 不适用（无新 UI；后端 `10 s` 默认冷启动预算，超时转 `HARNESS_BOOT_TIMEOUT`） | 后端阶段事件对应：`正在启动 Codex app-server 会话…`（`S-19` 前端显露） | 握手完成进入流式思考/工具输出 |
| **3. `Ready`（会话与配额就绪）** | Turn 完成且 `external_thread_id`、`quota_snapshots` 已落盘 | 不适用（`S-19` 解锁 4 执行器选择器、`S-20` 解锁左栏额度条消费该持久化数据） | `Codex · gpt-6.2-sol · xhigh`（`translate="no"`） | 继续对话、原生改向或交接 |
| **4. `Optimistic / Streaming`** | 流式输出思考/正文/工具，或运行中收到 `SteerTurn` | 复用既有时间线事件流；`TurnSteered { mode: NativeLive }` 立即插行锚点 | `⚡ 已实时注入引导` | Turn 完成、继续插话或 `turn/interrupt` 中断 |
| **5. `Offline-Queued`** | 宿主机离线时发送 Codex 任务指令 | 复用 `S-05` / `S-06` 离线密文信箱排队与撤回契约 | `宿主机离线，指令已加密暂存至离线信箱` | 宿主机上线幂等消费或撤回 |
| **6. `Error-Recoverable`** | `RATE_LIMIT_EXHAUSTED` / `HARNESS_AUTH_EXPIRED` / `HARNESS_BOOT_TIMEOUT` / `COMMAND_BLOCKED_BY_HOST_GUARD` / `TransientNetwork` | 复用 `<ErrorBanner />` 三要素（人话摘要 + `Host` / `Codex` 标识 + 一键恢复动作）；严禁裸抛 JSON-RPC 原始错误堆栈 | `当前执行器订阅配额已耗尽，任务已安全挂起` / `当前执行器订阅登录已过期，任务已安全挂起` / `执行器启动超时，本地工作区未受影响` | 等待重置/重登恢复/重试本轮（`S-20` 叠加一键切等价组） |
| **7. `Guarded / Disabled`** | 请求的 `EffortLevel` 超出所选 Codex 模型能力边界，或命令命中第 0 层护栏 | 后端确定性钳制至模型最高合法 `effort` 并在日志中记录；高危命令直接拒止不弹放行按钮 | `系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）` | 按安全能力边界继续或修改指令 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

> **Headless-Foundation 契约映射**：本切片无新增前端按钮，登记全部 Rust 公开 Seam、RPC 协议映射与持久化入口，确保 100% 闭环无空壳：

| 入口 / 协议方法 | 所属模块 | 前置校验 | 内部执行与原子保障 | 延迟与资源预算 | 失败 / 超时回滚与零残留保障 |
|---|---|---|---|---|---|
| `CodexAdapter::run_turn` | `crates/cc-adapters/src/codex.rs` | 二进制存在、Worktree 路径合法、`effort` 经 `clamp_codex_effort` 钳制 | 绑定 `ProcessTreeGuard` 启动 `codex app-server --stdio` → `initialize` → `initialized` → `thread/start|resume` → `turn/start` → 流式事件与双向审批 | 握手默认 `10 s`，单行上限 `4 MiB`，stderr 尾缓存 `16 KiB` | 超时/取消/异常一律在 `timeout` 外执行 `ProcessTreeGuard::terminate_tree()` 零孤儿残留；保留 `external_thread_id` |
| `CodexAdapter` 反向审批 (`item/commandExecution/requestApproval` 等) | `crates/cc-adapters/src/codex.rs` | 先经第 0 层 `CommandSafetyGuard` 校验，再判 `PermissionLevel` 与第 1 层 `SafeCommandAstEvaluator` | `Block` 即复 `"decline"`；`Supervised` 升级 `TurnApprovalHandler`（支持 `biased; cancel.cancelled()` 与温休眠） | 第 0/1 层 `< 1 ms`；温休眠 `30 min` 回收子进程 | 取消时立即发 `turn/interrupt` 并收割进程树；温休眠持久化 `external_thread_id` 供 `thread/resume` 唤醒 |
| `CodexAdapter` 原生 `SteerTurn` (`turn/steer`) | `crates/cc-adapters/src/codex.rs` | `steer_rx` 收到有效非空引导且存在 `active_turn_id`（启动窗口先暂存，拿到 `turn.id` 立即冲刷） | 向活体 `codex app-server` stdin 发送 `turn/steer`，并发射 `TurnSteered { mode: NativeLive, waiting_tool_call_id: None }` | `< 50 ms` 原位注入，0 进程重启 | 写入失败不吞错，记录错误并维持流状态机一致 |
| `CodexAdapter::probe_quota` & `account/rateLimits/updated` | `crates/cc-adapters/src/codex.rs` & `crates/cc-db/` | 解析 `primary` / `secondary` `usedPercent`（钳制 `0..=100`）、`resetsAt`（秒/毫秒归一化）与 `spendControlReached` | 更新内存缓存、发射 `DomainEvent::QuotaUpdated`；`cc-db` 写入 `event_log` 同事务 `UPSERT quota_snapshots` / `replica_quotas` | 实时通知 `< 1 ms`；主动探测 `<= 3 s` | 上游缺少字段时保守保留最近有效值不崩溃；探测失败降级返回缓存快照 |
| `CodexAdapter::extract_authoritative_handoff` | `crates/cc-adapters/src/codex.rs` | 有效 `session_anchor` (`threadId`) 与 `worktree` | 短期只读 `codex app-server` (`sandbox: "read-only"`) 执行 `thread/resume` + 权威交接提示，拒止任何写/命令请求 | `<= 30 s` 且受 `ProcessTreeGuard` 约束 | 失败或空输出返回结构化错误/None，保证 `S-21` 可无缝降级本地合成 |
| `HostDoctorProber` Codex 模型发现 | `crates/cc-adapters/src/doctor.rs` | `HostToolKind::Codex` 已安装且 `auth_state == Ready` 时调用 `probe_codex_models_fast` | 预算 `<= 1800 ms` 调 `model/list`；离线/超时自动兜底 `default_codex_fallback_models()` | `<= 1800 ms`，严守整体 `10 s` 预算 | 进程清理位于 `timeout` 外，零孤儿进程 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 不适用（`Headless-Foundation`；桌面 `client-replica.db` 自动通过 `replica_quotas` 投影 `QuotaUpdated`） | 不适用（`Headless-Foundation`；`cc-client-wasm` 体积经纯 Rust `opt-level = "z"` 保持远低于 `400 KiB gzip` 红线） |
| **键盘 / 焦点 / 软键盘** | 不适用 | 不适用 |
| **破坏性确认** | 第 0 层 `CommandSafetyGuard` 凌驾 `FullAuto`，命中高危命令即刻硬拒绝，绝不弹审批放行按钮 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | `AuthExpired` / `RateLimitExhausted` 挂起时宿主机保留原 `external_thread_id` 与挂起轮次 Prompt/附件 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| `turn/start` 刚发出、`turn.id` 尚未回传的毫秒级窗口内，另一端立即发来 `SteerTurn` | `CodexAdapter` 在内存队列暂存早到的 `MidTurnSteerSignal`，一旦收到 `turn/start` 响应或 `turn/started` 通知拿到 `active_turn_id`，立即顺序派发 `turn/steer` 并发射 `TurnSteered { mode: NativeLive }`，零丢引导、零协议乱序 |
| `codex app-server` 正在等待反向审批回调期间，用户同时点击「中断任务」或触发 30 分钟温休眠 | `handle_reverse_approval` 内以 `tokio::select! { biased; _ = cancel.cancelled() => ..., res = approval_fut => ... }` 优先响应取消并立即发送 `turn/interrupt` + 回收 `ProcessTreeGuard`；温休眠则在回收子进程前持久化 `external_thread_id`，双端状态 100% 一致无僵尸进程 |
| 上游代理抖动返回 `502`/`503` 或 `httpConnectionFailed` / `serverOverloaded` | 错误分类器严格映射为 `TurnErrorCategory::TransientNetwork`（`retryable: true`），**绝不**发射 `QuotaHealth::Exhausted` 或 `ErrorCode::RateLimitExhausted`，确保后续 `S-20` 假限流 0 误切 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，零破坏性增量）**：
  - `ErrorCode` 新增枚举项：`RateLimitExhausted`（序列化为 `"RATE_LIMIT_EXHAUSTED"`，用于 `S-18`/`S-20`/`S-21` 真实配额耗尽统一错误码）；
  - `TurnErrorCategory` 新增枚举项：`ContextWindowExceeded`（序列化为 `"context_window_exceeded"`，供 `CodexErrorInfo::contextWindowExceeded` 与后续 `S-23` 上下文轮转精准区分）；
  - 复用既有 `DomainEvent::QuotaUpdated`、`DomainEvent::TurnSteered`、`SteerMode::NativeLive`、`HarnessModelDescriptor`、`ErrorCode::{HarnessAuthExpired, HarnessBootTimeout, CommandBlockedByHostGuard, TurnExecutionFailed}`；
  - 同步刷新 `apps/client/src/bridge/generated/{ErrorCode.ts,TurnErrorCategory.ts}` 保持 `ts-rs` 零漂移。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**（复用 `0001_host_init.sql` 既有的 `quota_snapshots(harness, channel_id, usage_pct, health, resets_at_ms, raw_meta_json, updated_at_ms)` 与 `0001_client_replica_init.sql` 既有的 `replica_quotas`；严禁向 `event_log` 加同步 FTS5 触发器）。`crates/cc-db` 增量定义 `StoredQuotaSnapshotRecord { harness: HarnessKind, channel_id: String, usage_pct: f32, health: QuotaHealth, resets_at_ms: Option<i64>, raw_meta_json: String, updated_at_ms: i64 }`，在 `HostStore` 增量公开 `list_quota_snapshots() -> Result<Vec<StoredQuotaSnapshotRecord>, DbError>`、在 `ClientReplicaStore` 增量公开 `list_quotas(host_id) -> Result<Vec<StoredQuotaSnapshotRecord>, DbError>`（供 `S-20` 映射为 `QuotaSnapshotDto` 暴露给 `ClientBridge`），并在提交 `DomainEvent::QuotaUpdated` 时同事务 `UPSERT`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `RATE_LIMIT_EXHAUSTED` | 真实捕获订阅配额耗尽（`usageLimitExceeded` / `rateLimitExceeded` / `sessionBudgetExceeded` 或 `100%` 限额） | `当前执行器订阅配额已耗尽，任务已安全挂起` | `open_host_doctor` / `[打开环境体检]`（遵守 `CS-02` 零假按钮；`S-20` 上线额度面板与互通组后升级为 `[一键切换同等价组执行器]` / `[查看配额与重置时间]`） |
| `HARNESS_AUTH_EXPIRED` | （既有码覆盖 Codex）`unauthorized` / 401 登录失效 | `当前执行器订阅登录已过期，任务已安全挂起` | `[打开环境体检]`（`S-19` 叠加桌面 PTY 预填 `codex login`） |
| `HARNESS_BOOT_TIMEOUT` | （既有码覆盖 Codex）`codex app-server` `initialize` 超过冷启动预算 | `执行器启动超时，本地工作区未受影响` | `[重试启动]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` 与 Rust 伪 `codex` 集成测试）
- [x] `scenario-18-codex-happy-steer-and-quota`：验证 `initialize` → `initialized` → `thread/start` → `turn/start`、`effort` 能力钳制（`Max → xhigh` / `o3: Xhigh → high`）、双轨 `localImage` 附件、流式 `reasoning`/`agentMessage`/`commandExecution`/`fileChange`、`turn/steer`（`NativeLive`）、`account/rateLimits/updated`（`72% Healthy → 85% Warning`）持久化与 `SecretRedactor` 全链路脱敏；
- [x] `scenario-18-codex-approval-and-layer0-block`：验证 `FullAuto` 下第 0 层 `CommandSafetyGuard` 仍 100% 拦停 `shutdown -h now` 与 PowerShell UTF-16LE Base64 混淆命令（含省略 `command` 时 fail-closed 与单次 `ToolCallCompleted`）；`Supervised` 下只读与 `safe_commands` 自动放行、受控写命令与 `FileEdit` 走真实 `ApprovalManager`（`AllowSession → acceptForSession`、敏感路径 `.env.local` fail-closed、`Reject → decline`、`Hibernated → ProcessTreeGuard 回收 + thread/resume` 与审批等待中 `cancel.cancel()` 毫秒响应）；
- [x] `scenario-18-codex-rate-limit-vs-transient-network`：验证 `rateLimitExceeded` 精准输出 `TurnErrorCategory::RateLimitExhausted` + `ErrorCode::RateLimitExhausted` + `QuotaUpdated(Exhausted)` + `paused_standby`；`httpConnectionFailed` / `serverOverloaded`（503）严格输出 `TurnErrorCategory::TransientNetwork`（0 误判限流）；`unauthorized` 严格输出 `AuthExpired` 并保留 `external_thread_id` 支持 `ResumeSuspendedTurn` 经 `thread/resume` 恢复；`boot_timeout` 精准输出 `TurnErrorCategory::BootTimeout` + `HARNESS_BOOT_TIMEOUT`；以及 `extract_authoritative_handoff` 只读交接原文提取。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `s18_codex_adapter` 4/4、`s18_codex_quota_and_steer` 2/2、`s18_quota_snapshots` 1/1、cancel-safe `BoundedLineReader` 与 `.codex/commands/*.md` 斜杠命令隔离）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（0 警告）+ `ZERO_BANNED_CRATES_PASS`（`cargo tree --workspace | grep -E "cmake|git2|libgit2|openssl-sys|aws-lc"` 为空）+ `cc-client-wasm --release` `gzip -9 = 370,917 B`（`362.22 KiB < 409,600 B`，原生 `-O3` 完整保留）+ `ts-rs` 零漂移 + `SECRET_HYGIENE_PASS`
- [x] 前端回归基线：`node apps/client/scripts/check-ui-standards.mjs`（0 违规）+ `npm --prefix apps/client run typecheck` + `npm --prefix apps/client run test:unit`（18/18 文件，109/109 用例）+ `npm --prefix apps/client run build` + `ZERO_PROD_LEAK_PASS`（且确认生产 DOM 仍无 `Codex`/`Droid` 假壳，严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`1177def`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round 4 · `cdf4e4cb-2e6a-4015-b901-31ce88a25e9f`，0 缺陷；全量核验 `CodexAdapter` 协议/审批/`AllowSession` 真实 `ApprovalManager` 闭环/`effort` 钳制/实时配额原子持久化/零前端假壳）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round 4 · `fe3932ca-53a9-4584-bb15-ca68d519795b`，0 违规；全量核验零 `unsafe`、零热路径 `serde_json::Value`、cancel-safe `BoundedLineReader`、`ProcessTreeGuard` 超时外清理、全链路 `SecretRedactor`、原生 `-O3` 与 WASM `370,917 B gzip` 合规）
- **视觉截图抽检结论（4 象限）**：`Not Applicable (Headless-Foundation · 既有前端门禁与单测零退化)`
