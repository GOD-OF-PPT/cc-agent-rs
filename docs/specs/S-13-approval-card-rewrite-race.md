# 微切片规格卡：`S-13 · “3 秒决策”审批卡、原地改写、本会话信任与多端抢批`

- **切片编号**：`S-13`
- **覆盖主流场景（`UC`）**：`UC-06`（桌面与 iPhone 随时随地 3 秒看清风险、原地改参、细粒度会话信任与跨端审批竞态平滑消解，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-01`, `B-07`, `FD-3`（严格执行第 1 层 `SafeCommandAstEvaluator` 防 Shell 拼接绕过、对 27 个高敏感命令族与 `.env*`/`.git/**`/`.github/workflows/**`/工作区外路径**硬禁止出现「本会话信任」按钮**；绝不因为审批卡挂起数小时而长期占用僵尸 CLI 子进程）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`
- **前置依赖切片**：`S-10`, `S-11`
- **状态**：`Implemented & Signed Off`
- **预计代码增量**：`~850 LoC`（`crates/cc-adapters/src/safe_cmd_ast.rs`、`crates/cc-engine/src/approval_manager.rs`、`apps/client/src/features/approvals/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-adapters/src/safe_cmd_ast.rs`、`crates/cc-engine/src/approval_manager.rs`、`apps/client/src/features/approvals/`、`apps/client/e2e/s13-approval-card-race.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **流内锚定 `ApprovalCard`**（左侧 `3px` 风险色条 `--status-warning`/`--status-danger`、永不自动折叠、3 秒扫读布局：工具名 + 风险 `<Badge />` + 格式化参数/命令预览 + 温休眠状态微标）：
    - 动作条：`允许本次`（`⌘↵`，移动端置右主热区）、条件显露 **`本会话信任 "<program> <subcmd>"`**（`⌥↵`，仅在 `session_trust_prefix != null` 时渲染）、**`修改参数`**（当 `supports_updated_input == true` 时原地展开等宽参数编辑器，配 `200 ms` JSON/命令实时预检）与 **`拒绝`**（移动端置左）；
  - **上滚吸顶待审批提醒横幅**：当存在 `pending` 审批且对应 `ApprovalCard` 滚出视口时，流顶吸顶浮现 **`[⚠ 有 N 项操作待你审批 · 点击定位]`**，点击瞬时平滑滚至首张待批卡；
  - **左侧栏任务待批圆点与顶栏 `已临时信任 N 项 ▾` 撤销器**：任务树上待批任务亮起琥珀圆点；当当前任务 `session_trust_rules_json` 条数 `>= 1` 时，任务顶栏权限胶囊旁实时显露 `已临时信任 N 项 ▾`，点开 `<ResponsiveOverlay />` 支持逐条 `×` 撤销或 `[全部撤销]`。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 跨多宿主机全局统一待办收件箱面板（`S-29`）、DAG 计划确认卡（`S-24`）、设计稿采用卡（`S-27`）、右栏 Diff 与 PTY（`S-14`/`S-15`）、桌面全局悬浮审批窗与系统托盘角标（`S-31`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **第 1 层 `SafeCommandAstEvaluator` 与 27 高危禁信规则（`FD-3` §3.1–§3.2）**：在 `PermissionLevel::Supervised` 模式下，通过第 0 层 `CommandSafetyGuard` 后的命令进入 `SafeCommandAstEvaluator`——若含 `$(...)`/反引号/`<(...)`/`eval`/`exec` 或指向 Worktree 外部/`.env*`/`.git/**`/`.github/workflows/**`/`~/.ssh/`/`~/.cc-agent-rs/` 的写重定向，一律升级弹出 `ApprovalCard`；仅当 `&&`/`||`/`;`/`|` 拆解后的 **100% 原子子命令** 的 `(program, first_subcommand)` 均命中白名单或本会话信任且 `cwd` 在 Worktree 内才自动放行。对于 27 个高敏感命令族（`rm`、`rmdir`、`mv`、`dd`、`chmod`、`chown`、`sudo`、`su`、`git push`、`git reset`、`git clean`、`git checkout --`、`git branch -D`、`curl`、`wget`、`ssh`、`scp`、`rsync`、`nc`、`docker`、`kubectl`、`kill`、`pkill`、`launchctl`、`sc.exe`、`reg.exe`）及敏感路径文件修改，后端下发 `session_trust_prefix: None`，前端严格隐藏「本会话信任」按钮。
2. **`30 分钟` 热转温休眠零僵尸回收（`FD-3` §3.3）**：审批发出后 `0–30 分钟` 子进程保持热挂起，批准后 `< 50 ms` 瞬时续跑；超过 `30 分钟` 无人响应时，宿主机将 `approvals.hibernated = 1` 落库并经 `ProcessTreeGuard` 干净回收空闲 CLI 子进程释放并发槽，审批卡依然保持 `pending` 可点击；待用户数小时后在 iPhone 锁屏推送或离线信箱完成裁决时，宿主机自动用 `--resume`（`S-17` 同时支持 ACP `session/load`）无感唤醒续跑。
3. **原地改写与双端抢批零报错平滑消解（`CS-07`）**：用户点击「修改参数」把 `--force` 改安全后经 `200 ms` 预检合法提交 `updated_input_json` 给 `ClaudeAdapter` 原位生效；若用户在电脑上改到一半，手机端先点了「允许本次」，电脑端 `< 100 ms` 收到 `ApprovalResolved { decided_by }` 后将审批卡平滑转为柔和已裁决态 `已由 Gordon 的 iPhone 批准并执行`，并将未发出的修改草稿保留在 5 秒可复制的只读折叠条中，0 报错、0 冲突。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（无临时信任规则）** | 打开信任列表时已全部撤销 | Popover / Bottom Sheet 内 `<EmptyState />` | `当前任务没有临时信任规则。` | 关闭浮层，顶栏自动隐藏 `已临时信任 N 项` 入口 |
| **2. `Loading`（温休眠唤醒中）** | 点击已休眠（`hibernated = 1`）审批卡的允许按钮 | 卡片保留上下文，动作条展示阶段文案 `0–150 ms` 静默 / `> 150 ms` 显露唤醒提示 | `正在唤醒已休眠会话并执行批准操作…` | 会话恢复后转已裁决态并继续流式输出 |
| **3. `Ready`（待审批卡片就绪）** | 收到 `ApprovalRequested` | 左侧 `3px` 风险色条卡片，高对比标题、代码参数块与决策按钮；若已休眠附中性 `<Badge>休眠待命</Badge>` | `待审批 · 执行 Shell 命令` / `允许本次` / `本会话信任 "cargo nextest"` / `修改参数` / `拒绝` | 点击决策或编辑参数后提交 |
| **4. `Optimistic / Streaming`** | 提交裁决（批准/信任/拒绝）或撤销某条信任规则 | `0–150 ms` 锁定按钮防连击；`150 ms–5 s` 行内阶段文案；`> 5 s` 显露 `[转入离线密文信箱排队]` / `[取消并恢复编辑]` | `正在发送审批裁决…` / `正在撤销临时信任…` | 收到 `ApprovalResolved` / `SessionTrustUpdated` 收敛终态 |
| **5. `Offline-Queued`** | 宿主机离线时点击批准/拒绝（或超 5s 入信箱） | 审批卡顶部切换琥珀黄 `<Badge tone="warning">审批已入离线信箱</Badge>` + `[撤回裁决]` | `宿主机离线 · 你的审批裁决已加密暂存信箱，上线后自动生效` + `[撤回]` | 宿主机上线校验未过期后执行，或过期触发 `OfflineCommandSkipped(ApprovalAlreadyResolved)` |
| **6. `Error-Recoverable`** | `updatedInput` 改写后触发后端第 0 层 `COMMAND_BLOCKED_BY_HOST_GUARD` 或 `INVALID_APPROVAL_INPUT_JSON` | 卡片内联 `<ErrorBanner />`（三要素），完整保留用户改写编辑器内容 | `修改后的命令命中系统安全护栏，不可执行` / `参数 JSON 语法无效，请修正后提交` | 修正参数重试或点击 `[拒绝]` |
| **7. `Guarded / Disabled`** | 原地改写 JSON `200 ms` 预检非法，或命令命中 27 高危族 | JSON 非法时 `[允许本次]` 置 `<Button disabledReason="参数 JSON 语法错误，请修正" />`；高危命令**不渲染** `[本会话信任]` 按钮 | `第 3 行语法错误：缺少闭合引号` | 修正语法立即解锁提交 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `允许本次`（`⌘↵` / `Ctrl+↵`） | `ApprovalCard` | 审批 `pending` 且若展开了改写框则 `200 ms` 预检合法 | `sendCommand(hostId, ResolveApproval { approval_id, decision: AllowOnce, updated_input_json })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在发送审批裁决…`；`> 5 s` 双逃生舱 | 失败恢复卡片可点击态并 100% 保留已修改的 `updatedInput` 文本 |
| `本会话信任 "<prefix>"`（`⌥↵`） | `ApprovalCard`（仅当 `session_trust_prefix != null`） | 同上，且非 27 高危命令族及敏感路径 | `sendCommand(hostId, ResolveApproval { approval_id, decision: AllowSession, updated_input_json, trust_prefix })` | 同上；落库后同步更新顶栏 `已临时信任 N 项 ▾` 计数 | 失败回滚且不写入信任列表 |
| `修改参数` | `ApprovalCard`（仅当 `supports_updated_input == true`） | 无 | 展开受控等宽编辑器，`200 ms` 校验 JSON 结构及非空必填键 | `< 16 ms` 展开并标记该卡 `isDirty`；关闭/切任务保留按 `hostId + taskId + approvalId` 临时草稿 | `[还原原参数]` 一键复位 |
| `拒绝` | `ApprovalCard` | 审批 `pending` | `sendCommand(hostId, ResolveApproval { approval_id, decision: Reject })` | `< 150 ms` 静默锁；确认后转柔和灰态 `已拒绝` | 失败恢复待批态并呈 `<ErrorBanner />` |
| `吸顶待审批提醒横幅` | 工程流顶部 | 待批卡片不在当前视口内 | 触发 `VirtualList` 平滑滚动锚定至首张 `pending` `ApprovalCard` 并短时高亮描边 | `< 16 ms` 定位 | — |
| `已临时信任 N 项 ▾` → `×` / `全部撤销` | 任务顶栏权限旁 | 存在 `>= 1` 条会话信任规则 | `sendCommand(hostId, RevokeSessionTrust { task_id, rule_id })` | `< 150 ms` 静默锁；确认后移除该规则，计数归零时隐藏顶栏入口 | 失败恢复规则并呈 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 卡片内横向动作条（`⌘↵ 允许`、`⌥↵ 本会话信任`、`修改参数`、`拒绝`）；信任撤销列表为顶栏 Popover | 卡片底部全宽大热区动作条（**拒绝居左、放行居右**，每钮 `>= 44×48px`）；`修改参数` 弹底部 Bottom Sheet；信任撤销列表为 Bottom Sheet |
| **键盘 / 焦点 / 软键盘** | 聚焦卡片时支持 `⌘↵` / `⌥↵` 快捷键与 `:focus-visible` 2px 环 | 禁 `autoFocus`；参数编辑器字号 `>= 16px`、`visualViewport` 贴合防遮挡 |
| **破坏性确认** | 高危操作拒绝/放行分色清晰，27 高危命令严格隐藏「本会话信任」 | 同左，防止大拇指在手机上误把 `rm` 或 `git push` 加入会话信任 |
| **草稿隔离与脏表单保护（`CS-07`）** | 原地改写草稿在卡片未裁决前不丢失；抢批时 5 秒可复制保留草稿 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端正在编辑 `updatedInput` 时，iPhone 先批准了同一 `approval_id` | 宿主机单写 Actor 事务内仅允许首个 `pending → resolved` 迁移成功并广播 `ApprovalResolved { decided_by: "Gordon 的 iPhone" }`；桌面端 `< 100 ms` 平滑转为 `已由 Gordon 的 iPhone 批准并执行`，并展示 `已保留你的未提交修改草稿（5s 内可复制）` 折叠条，零红框报错 |
| 桌面与 iPhone 同毫秒发出对同一 `approval_id` 的相反裁决（一端批准、一端拒绝） | 先落库者胜出（由 `approvals.status = 'pending'` 条件更新保证原子唯一），后到者收到已裁决结果并立即收敛至权威胜出态 |
| 审批挂起 `45 分钟` 进入温休眠后，手机经离线信箱批准 | 宿主机上线验签消费信箱，确认 `approvals.status == 'pending' && hibernated == 1`，立即写入裁决并调用 `ClaudeAdapter` `--resume` 唤醒续跑，客户端实时接收续跑流 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `SessionTrustRule { rule_id: String, kind: String, pattern: String, created_at_ms: i64 }`；
  - `DomainEvent` 新增 `SessionTrustUpdated { rules: Vec<SessionTrustRule> }` 与 `ApprovalHibernated { approval_id: String }`；
  - 完整复用既有 `ClientCommand::{ResolveApproval, RevokeSessionTrust}`、`DomainEvent::{ApprovalRequested, ApprovalResolved}`、`ApprovalResolution`、`RiskLevel`；
  - `TaskDetail` 以 `#[serde(default)]` 增量补齐 `pending_approval_count: u32` 与 `session_trust_rules: Vec<SessionTrustRule>`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，复用 `0001_host_init.sql` 既有 `approvals` 表（含 `supports_rewrite`、`session_trust_prefix`、`hibernated`、`updated_input_json`、`decided_by_client`）及 `tasks.session_trust_rules_json`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `INVALID_APPROVAL_INPUT_JSON` | 原地改写的 `updated_input_json` 非合法 JSON 或缺失必需字段 | `修改后的参数格式无效，请检查语法后重试` | `[还原原参数]` |
| `APPROVAL_ALREADY_RESOLVED` | 客户端提交时目标审批已被另一端抢先裁决 | `该操作已由其他设备完成裁决，已同步最新状态` | `[同步最新状态]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-13-approval-rewrite-and-trust`：展示常规命令审批（显示 `本会话信任 "cargo nextest"` + `修改参数` `200 ms` JSON 语法校验 + 顶栏 `已临时信任 1 项 ▾` 撤销闭环）与高危 `git push` 审批（严格隐藏「本会话信任」按钮）；
- [x] `scenario-13-dual-device-race-and-sticky-banner`：流内容上滚后审批卡出视口触发吸顶提醒横幅；打开原地改写输入草稿期间模拟手机端抢先批准，验证 `< 100 ms` 平滑转为 `已由 Gordon 的 iPhone 批准并执行` 且保留 5 秒可复制改写草稿；
- [x] `scenario-13-hibernated-and-offline-approval`：演示 `hibernated = 1` 休眠待命卡唤醒续跑，以及离线状态下审批入信箱、撤回与过期 `ApprovalAlreadyResolved` 无红框收敛。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（覆盖 `SafeCommandAstEvaluator` 对 `$(...)` / 反引号 / `tee /etc/hosts` / `.env*` & `>& file` 重定向 / `env -C/-S` / `cargo test && rm -rf /tmp/x` 复合命令 100% 升级审批；27 高危命令族 `session_trust_prefix == None`；`30 分钟` 可注入时钟触发 `hibernated = 1` + `ProcessTreeGuard` 回收 + 延迟 `--resume` 唤醒续跑；双并发裁决仅 1 胜；取消等待零泄漏）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs` + `ts-rs` 零漂移 + `WASM_GZIP_BYTES=361893 (< 409,600 B)`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、iOS 审批按钮拒绝居左放行居右且热区 `>= 44×48px`
  - [x] 审批卡永不折叠、吸顶横幅点击精准滚回审批卡、高危命令 DOM 中 0 个「本会话信任」按钮

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`a238d93771683f193955fad411b7f33c0e16ef30` (`a238d93`)
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round-3 复审 0 缺陷；已闭环 Round-1/2 发现的 `>& file`、敏感路径归一化与 `~/.cc-agent-rs/worktrees/<id>` 绝对路径、`env -C/-S`、服务端复合信任推导、`NotebookEdit` `notebook_path`、温休眠边界竞态、离线入队与收起编辑器脏草稿守卫）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round-3 复审 0 硬违规；零 `unsafe`/`.unwrap()`/`serde_json::Value`、全量 `SecretRedactor`、RAII `WaiterCleanupGuard`、OS 自适应 `<Kbd />`、双 IME 守卫、异步 `ResizeObserver` `VirtualList` 与 0 生产泄漏）
- **视觉截图抽检结论（4 象限）**：`PASS`（全部 8 张 `@2x` 截图经 `read_file` 人工审视：固体 `3px` 左侧风险色条、高对比按钮顺序、移动端双列热区与抢批草稿保留条清晰无重叠；`/goal` 自动签收通过）
