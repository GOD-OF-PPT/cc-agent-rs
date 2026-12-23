# 微切片规格卡：`S-21 · 跨执行器无损接力（Authoritative /handoff + Lineage Bridge）与额度重置安全点回切`

- **切片编号**：`S-21`
- **覆盖主流场景（`UC`）**：`UC-10`（闭环黄金场景 **`GAS-02`** —— 支持任意时刻手动或限流触发的跨执行器无损热切：安全暂停 → `BLAKE3` 脏文件预检 → Verbatim 权威 `/handoff` 原文提取或本地事件流+Diff 兜底合成 → 跨跳 `Lineage Bridge` 技能/MCP/规则血统累积传承 → 同 Worktree 全新干净会话启动 → 时间线交接分界线 → 首选额度恢复后等待安全点自动切回，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/domain-spec.md](../domain-spec.md) §3.3）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `FD-2` §2.4, `domain-spec.md` §3.3（跨 Harness 热切始终在同一 Worktree 开启全新干净目标会话，**必须在切换确认界面如实披露“原 CLI 私有内部思维链/缓存不迁移，工作区源码、交接摘要与技能血统 100% 保留”**；权威 `/handoff` 原文必须 Verbatim 一字不差保留，严禁二次改写导致细节丢失；开启 `Safe-Point Switchback` 后严禁在代码写入或工具执行中途强行打断回切；本切片严禁提前渲染 `S-22` 左栏外部会话区或 `S-23` Goal 2.0 HUD）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单；**闭环 `GAS-02`**）
- **所属里程碑**：`M2`（闭环 **`GAS-02`**，4/5）
- **前置依赖切片**：`S-16`, `S-19`, `S-20`
- **状态**：`Signed-Off`
- **预计代码增量**：`~1,250 LoC`（`crates/cc-engine/src/handoff.rs`、`crates/cc-engine/src/{stream_pump.rs,slash_catalog.rs}`、`crates/cc-db/src/host_store.rs`、`apps/client/src/bridge/`、`apps/client/src/features/{handoff,stream,tasks}/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-db/src/host_store.rs`、`crates/cc-engine/src/{handoff.rs,stream_pump.rs,slash_catalog.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{handoff,stream,tasks}/`、`apps/client/e2e/s21-lossless-handoff-switchback.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **任务顶栏「切换执行器」热切入口与浮层（Desktop Popover / iOS Bottom Sheet，均由 `<ResponsiveOverlay />` 驱动）**：展示全部 4 大执行器、等价组推荐标识、实时额度健康灯（百分比使用 `tabular-nums`）与可选 `Channel`（模型 ID / `channel_id` 标 `translate="no"`），附带显式边界说明文案与 **`Safe-Point Switchback` 开关**（`首选额度恢复后，在安全点自动切回`）；
  - **Composer `/` 斜杠菜单正式解锁 `/handoff` 平台内置指令**（`slash_catalog.rs` 新增 `/handoff`，选中即唤起热切浮层）；
  - **时间线「跨执行器交接分界线」卡片**：渲染 `DomainEvent::HandoffPrepared`（明确标注 `权威 /handoff 原文交接` vs `本地事件流与 Diff 兜底合成` `<Badge />` 及可展开预览的 `.agents/task/handoff-<seq>.md` 路径 `<MiddleTruncate />` + `translate="no"`）与 `DomainEvent::ExecutorSwitched`（展示 `源三元组 → 目标三元组`（`translate="no"`）与 `Lineage Bridge · 已继承 N 项 MCP / 技能 / 规则`（计数使用 `tabular-nums`））；
  - **待回切状态微胶囊**：当 `Safe-Point Switchback` 已武装且正在等待首选额度恢复或等待当前 Turn 落定安全点时，任务顶栏展示轻量胶囊（如 `首选额度已恢复 · 本轮落定后自动切回 Claude` + 一键 `[取消自动回切]`）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：左栏「外部会话」区与外部会话接管抽屉（`S-22`）；`/goal` 斜杠指令与 `32px` Goal 2.0 HUD（`S-23`）；团队与监督 Tab（`S-25`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **四步原子无损接力管线（`ClientCommand::SwitchExecutor`）**：
   - **Step 1 · 统一暂停与脏文件 `BLAKE3` Preflight**：若当前 Turn 正在运行则先安全暂停并等待进程落定（无在途文件写操作），计算 Worktree 全部已修改/未跟踪源码文件的 `BLAKE3` 摘要快照；
   - **Step 2 · Verbatim 权威 `/handoff` 提取与兜底合成**：若源执行器处于可用态，优先调用 `HarnessAdapter::extract_authoritative_handoff` 提取原文，经 `SecretRedactor` 脱敏后原字不动写入 `.agents/task/handoff-<seq>.md`（同时更新 `.agents/task/handoff.md` 指针，`authoritative_verbatim = true`）；若源执行器已 `Exhausted` / `AuthExpired` / 不可达，则由宿主机基于最近 `event_log` 摘要 + `git diff --stat` 与变更文件清单确定性合成结构化交接文档（`authoritative_verbatim = false`）；
   - **Step 3 · 跨跳 `Lineage Bridge` 累积传承（`A → B → C` 不断链）**：扫描工作区 `AGENTS.md` / `CLAUDE.md` 规则锚点、`.agents/skills/*`、已登记 MCP Server 与前序 `sessions.lineage_bridge_json`，去重并集累积写入新会话 `lineage_bridge_json`，在 SQLite 双向链接 `prev.switched_to_id = new_id` 与 `new.switched_from_id = prev_id`；
   - **Step 4 · 完整性校验与新会话就绪**：校验 Worktree 脏文件 `BLAKE3` 100% 无损一致（若交接产物写入失败或文件校验异常则回滚保留原会话并报错 `HANDOFF_ARTIFACT_FAILED`），更新 `tasks.default_triple_json` 并顺序发射 `DomainEvent::HandoffPrepared` 与 `DomainEvent::ExecutorSwitched`，新会话首轮自动将交接包与 `Lineage Bridge` 注入目标执行器。
2. **安全点自动回切（`Safe-Point Switchback` · `domain-spec.md` §3.3 #4）**：开启 `enable_safe_switchback: true` 后，宿主机记录任务的首选主执行器 `(preferred_triple, preferred_channel_id)`；当收到 `QuotaUpdated` 显示首选主执行器回归 `Healthy`（`< 80%`）或到达重置时间后复检恢复健康时：
   - 若当前任务空闲且待决审批数 `== 0`，立即执行反向无损 `/handoff` 切回主执行器；
   - 若当前目标执行器正在执行 Turn 或存在未决 `ApprovalCard`，**绝不中途打断**，而是置为 `pending_switchback` 并在当前 Turn 完成且未决审批归零的精确安全点自动触发反向接力切回。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（无可切换备选）** | 宿主机仅安装了当前唯一 1 个 CLI 且无多通道 | 热切浮层内 `<EmptyState />` 说明并附跳转 `Host Doctor` 入口 | `当前宿主机仅检测到 1 个可用执行器，安装其他 CLI 后即可跨执行器无损接力` | 安装其他 CLI 复检后即刻可用 |
| **2. `Loading`（生成交接包与切换中）** | 点击确认切换后宿主机正在暂停、计算 `BLAKE3` 与提取 `/handoff` | `0–150 ms` 静默锁；`150 ms–5 s` 行内阶段文案（不锁侧栏与滚动）；`> 5 s` 浮现双逃生舱 | `正在提取权威 /handoff 交接包并校验工作区文件…` | 发射 `HandoffPrepared` + `ExecutorSwitched` 转就绪 |
| **3. `Ready`（切换完成与分界线呈现）** | 新目标会话在同 Worktree 就绪 | 时间线插入横向交接分界线卡片（含 `translate="no"` 源→目标、权威/合成 `<Badge />`、`tabular-nums` `Lineage Bridge` 计数与 `<MiddleTruncate />` + `translate="no"` 文件路径） | `已无损接力至 Antigravity · claude-opus-5-5-high · 权威 /handoff 原文交接 · 已桥接 4 项血统` | 直接在 Composer 继续对话，自动携带交接上下文 |
| **4. `Optimistic / Streaming`（安全点待回切）** | 首选主执行器额度已恢复，但当前 Turn 正在运行或有待审批卡 | 顶栏显示轻量待回切胶囊（无阻塞弹窗），不打断正在流式输出的 Turn | `首选 Claude 额度已恢复 · 将在本轮落定后自动切回` + `[取消自动回切]` | 本轮完成且 `0` 待审批时自动反向接力切回 |
| **5. `Offline-Queued`** | 宿主机离线时点击切换执行器 | 遵循 `S-05` 离线密文信箱排队与 `[撤回]` | `宿主机离线，切换执行器指令已加密暂存至离线信箱` | 宿主机上线执行或撤回 |
| **6. `Error-Recoverable`** | 交接产物写入失败或 Preflight 异常（`HANDOFF_ARTIFACT_FAILED`） | `<ErrorBanner stacked />`（三要素），原会话 100% 完好未破坏 | `跨执行器交接包生成失败，已安全保持原执行器会话不变` + `[重试切换]` | 重试切换或保持原执行器继续 |
| **7. `Guarded / Disabled`** | 任务处于终态（`Completed`/`Cancelled`），或存在未决挂起审批阻止立即切换 | 热切确认钮 `<Button disabledReason="..." />` 明确说明原因 | `请先处理当前待决权限审批，再执行跨执行器热切换` / `已完结任务不可切换执行器` | 裁决审批后解锁切换 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `顶栏执行器胶囊` / `/handoff` 斜杠命令 | `TaskWorkspaceHeader` / Composer | 非终态任务 | 打开 `<ResponsiveOverlay />` 执行器热切浮层（含 `Safe-Point Switchback` 勾选与私有缓存不迁移披露） | `< 16 ms` 弹出，桌面焦点锁定、关闭归还触发器 | `Esc` 或点遮罩安全关闭 |
| `确认无损切换` | 热切浮层 | 目标三元组/通道与当前不同、目标 CLI 已安装登录、无未决待批审批 | `sendCommand(hostId, SwitchExecutor { task_id, target, channel_id, enable_safe_switchback })` | 三段延迟包络（`正在提取权威 /handoff 交接包并校验工作区文件…`） | 失败原样保留原会话与顶栏状态并呈 `<ErrorBanner />` |
| `展开交接摘要` | 时间线交接分界线卡片 | 存在 `HandoffPrepared.preview_markdown` 或 `artifact_path`（`.agents/task/handoff-<seq>.md`） | 优先零延迟直显 `HandoffPrepared.preview_markdown`；按需调用 `ClientBridge::readTaskArtifact(hostId, taskId, artifact_path)` 加载全文（标记 `userToggled = true` 永不自动合拢） | `< 16 ms` 展开/收起；拉取全文走 `0–150 ms` 静默 / `150 ms–5 s` 行内加载 | 读取失败保留脱敏摘要并显示温和行内提示 |
| `取消自动回切` | 顶栏待回切胶囊 | `safe_switchback` 处于激活或待安全点状态（**允许在 Turn 运行中无中断执行**） | `sendCommand(hostId, CancelSafeSwitchback { task_id })` | `< 150 ms` 静默锁；`150 ms–5 s` 行内等待；`> 5 s` 双逃生舱；收到 `SafeSwitchbackUpdated { state: None }` 收起胶囊且绝不打断活跃 Turn | 失败恢复胶囊并呈 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 顶栏胶囊触发 `<ResponsiveOverlay desktopVariant="popover" />`（宽 `360px`）；交接分界线横向居中排布 | 顶栏胶囊触发 Bottom Sheet（`overscroll-behavior: contain`，每个执行器行 `>= 48px`）；确认按钮高度 `>= 48px` |
| **键盘 / 焦点 / 软键盘** | `Esc` 栈顶关闭热切 Popover 绝不误中断活跃 Turn；焦点精确归还顶栏按钮 | 禁 `autoFocus`；全按钮热区 `>= 44×44px` |
| **破坏性确认** | 切换浮层明确标示不迁移原 CLI 私有思维链缓存、Worktree 文件 100% 保留；不删任何代码 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 跨执行器切换前后按 `hostId + taskId` 保留 Composer 未发送草稿与未提交 Diff 评论 0 丢失 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 任务正处于 `Running` 且有文件写入在途时，首选执行器额度刚刚重置满足 `Safe-Point Switchback` 条件 | 宿主机引擎严格检查 `active_turn.is_none() && pending_approvals == 0`；不满足时仅挂起 `pending_switchback` 标志并广播提示，待当前 Turn 完整落定后方执行反向 `/handoff` 切回，绝不半途打断 |
| 经历 `Codex → Antigravity → Claude` 连续两次热切（多跳接力） | 每次切换均从前序 `sessions.lineage_bridge_json` 读取已继承清单并与当前 Worktree 规则/技能/MCP 求并集，保证第 2 跳后 `lineage_count` 单调不减、血统零断链 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - `ErrorCode` 新增枚举项：`HandoffArtifactFailed`（序列化为 `"HANDOFF_ARTIFACT_FAILED"`）；
  - 新增 `SafeSwitchbackState { preferred_triple: ExecutorTriple, #[serde(default)] preferred_channel_id: Option<String>, #[serde(default)] pending_safe_point: bool }`；
  - `TaskDetail` 以 `#[serde(default)]` 增量补齐 `safe_switchback: Option<SafeSwitchbackState>`（完整保留首选三元组与 `preferred_channel_id` 及安全点等待态）；
  - `ClientCommand` 新增非中断控制指令 `CancelSafeSwitchback { task_id: String }`（支持在 Turn 运行中随时撤销自动回切而不暂停当前会话）；
  - `DomainEvent::HandoffPrepared` 以 `#[serde(default)]` 增量补齐 `preview_markdown: Option<String>`（经 `SecretRedactor` 脱敏、上限 `8 KiB` 的预览切片，保障桌面与 iOS PWA 无本机文件系统权限亦能瞬时展开）；
  - `DomainEvent` 新增 `SafeSwitchbackUpdated { state: Option<SafeSwitchbackState> }`（向所有已连接客户端实时广播武装、首选额度恢复待安全点、回切完成或已取消状态）；
  - `ClientBridge` 增量公开受限只读 `readTaskArtifact(hostId: string, taskId: string, relPath: string): Promise<string>`（宿主机端严格限定仅可读 `.agents/task/` 下脱敏文件，防路径穿越）；
  - 复用既有冻结契约：`ClientCommand::SwitchExecutor`、`DomainEvent::ExecutorSwitched { from_session_id, to_session_id, to, lineage_count, channel_id }`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，完整启用 `sessions(lineage_bridge_json, switched_from_id, switched_to_id)`（`0001_host_init.sql` 第 91–93 行已冻结），并将 `SafeSwitchbackState` 作为结构化字段持久化于当前活跃会话的 `sessions.lineage_bridge_json` 中，确保 `cc-daemon` 重启后不丢失待回切意图。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `HANDOFF_ARTIFACT_FAILED` | Preflight `BLAKE3` 校验异常或 `.agents/task/handoff-*.md` 落盘失败 | `跨执行器交接包生成失败，已安全保持原执行器会话不变` | `[重试切换]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-21-gas02-opus-handoff-and-switchback`（**闭环 `GAS-02`**）：`Claude · opus-5.5` 实施中途触达真实限流 → 暂停 + `BLAKE3` Preflight + Verbatim 权威 `/handoff`（及限流不可用时本地兜底合成对比）+ `Lineage Bridge` → 无缝切至 `Antigravity · claude-opus-5-5-high` 渲染交接分界线 → Claude 额度重置期间当前 Turn 正在运行（验证不中断）→ Turn 落定零待审批安全点自动反向切回 `Claude`；
- [x] `scenario-21-multi-hop-lineage-and-slash-handoff`：通过 Composer `/` 唤起 `/handoff` 经历 `Codex → AGY → Claude` 两跳接力，断言 `lineage_bridge_json` 与 `switched_from_id` / `switched_to_id` 链表完整不断链、Worktree 脏文件 `BLAKE3` 字节级零损、未发送草稿零丢失；
- [x] `scenario-21-handoff-failure-rollback`：注入只读/权限异常触发 `HANDOFF_ARTIFACT_FAILED`，断言原会话零损坏且 `<ErrorBanner />` 可重试。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `GAS-02` 端到端集成测试、多跳 `Lineage Bridge`、Preflight `BLAKE3` 校验、权威 `/handoff` Verbatim 与兜底合成、`Safe-Point Switchback` 安全点锁）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`
  - [x] 桌面 Popover / 移动 Bottom Sheet、边界披露文案、交接分界线卡片、`userToggled` 免疫展开及 `/handoff` 斜杠菜单全绿，且 `S-22` 外部会话区 0% 渲染（`CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`fda19f5`
- **Spec Reviewer（对照本规格卡）**：`PASS`（0 defects · R4 `0f30d8f6-9dd7-422d-98fb-67cff4563f13`；前序 R1 `b05b8e1f` / R2 `b722eee5` / R3 `eb5b5909` 缺陷已 100% 清零闭环）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（0 violations · R4 `a477d858-413f-48ed-a93c-6a77e05ecaa0`；`WASM_GZIP_BYTES=378602` / `ZERO_BANNED_CRATES_PASS` / `ZERO_PROD_LEAK_PASS` / `check-ui-standards` 0 violations）
- **视觉截图抽检结论（4 象限）**：`PASS`（已高分辨率人工抽检 `Desktop 1440×900 Dark/Light` 与 `iOS 390×844 Dark/Light` 共 8 张 `@2x` 实机截图：桌面 360px 锚定 Popover 与 iOS Bottom Sheet、私有思维链不迁移披露、4 大执行器额度灯 `tabular-nums`、Safe-Point Switchback 微胶囊与时间线交接分界线展开态全部像素对齐、零溢流、零未来桩渲染）
