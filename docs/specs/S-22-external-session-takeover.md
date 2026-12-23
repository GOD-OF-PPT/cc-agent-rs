# 微切片规格卡：`S-22 · 本机外部终端 CLI 会话增量发现、零拷贝脱敏预览、活跃锁防护与一键接管/释放`

- **切片编号**：`S-22`
- **覆盖主流场景（`UC`）**：`UC-11`（在电脑终端或 IDE 中跑起来的四大 CLI 原生会话，离开电脑前或通勤时在手机/桌面零拷贝脱敏只读预览，确认原终端无活跃写锁后一键接管为受控任务续写，回到电脑可随时释放回原终端并在后续重挂时按游标差量追平零消息断层，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/domain-spec.md](../domain-spec.md) §2.3）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `CS-10`, `SR-10-CPU`（解析大体积外部 CLI JSONL 日志**严禁逐行反序列化为 `serde_json::Value`**，必须使用强类型零拷贝 `#[serde(borrow)] Cow<'a, str>` + `SecretRedactor` 达实测 `> 300 MiB/s` 与 `5 MiB < 40 ms`；检测到原终端/IDE 仍持有活跃进程或文件写锁时**严禁强行并发写入**，必须返回 `EXTERNAL_SESSION_LOCKED` 仅开放只读预览；绝不触碰或同步外部 CLI 账号 Token/Cookie 文件；本切片为 **`M2` 里程碑收官节点（5/5）**，严禁提前渲染 `M3` 的 Goal 2.0 HUD、`rmcp` 计划卡、团队/设计稿 Tab 或 Cron 面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单；**`M2` 里程碑收官总签收节点**）
- **所属里程碑**：`M2`（闭环 **`SR-10-CPU` 零拷贝扫描** 与 **`M2` 5/5 里程碑收官**）
- **前置依赖切片**：`S-10`, `S-18`, `S-19`, `S-21`
- **状态**：`Signed-Off`（Auto `/goal` 签收；**`M2` 5/5 里程碑收官**）
- **预计代码增量**：`~1,200 LoC`（`crates/cc-adapters/src/external_scanner.rs`、`crates/cc-engine/src/{external_takeover.rs,stream_pump.rs}`、`apps/client/src/features/external-sessions/`、`apps/client/e2e/s22-external-session-takeover.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs}`、`crates/cc-adapters/src/external_scanner.rs`、`crates/cc-engine/src/{external_takeover.rs,stream_pump.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{external-sessions,tasks,stream}/`、`apps/client/e2e/s22-external-session-takeover.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **左栏可折叠「外部会话」区块**：列出本机增量扫描发现的外部 `Codex` / `Claude` / `Droid` / `AGY` 原生终端会话（自动过滤 cc-agent-rs 自管会话与探测空噪音），每行显示执行器微标、仓库名与 Git 分支（`<MiddleTruncate />` + `translate="no"`）、消息条数/日志体积与相对更新时间（全部动态数字设置 `tabular-nums`）以及实时锁态徽标（`活跃占用中` vs `可接管`），带手动 `[刷新扫描]` 图标钮；
  - **外部会话零拷贝脱敏预览抽屉 / Sheet**：经 `<ResponsiveOverlay />` 展示最近脱敏对话切片（零明文密钥泄露）、工作区路径、活跃锁状态与主动作 **`[一键接管为受管任务]`**（原终端仍活跃时切换为 `Guarded` 态并呈 `EXTERNAL_SESSION_LOCKED` `<ErrorBanner />` + `[刷新锁状态]`）；
  - **已接管任务顶栏「释放回本地终端」控制**：一键触发 `ReleaseExternalSession`，弹出含官方原终端续跑命令（如 `claude --resume <id>` / `codex resume <id>`、`translate="no"`）的复制按钮与桌面 `[在内置终端打开]`，以及再次挂载/外部追加后的 **`[同步外部增量]`** 差量追平反馈条。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：`32px` Goal 2.0 棘轮 HUD 与 `/goal` 斜杠指令（`S-23`）、DAG 计划确认卡（`S-24`）、右栏「团队与监督」Tab（`S-25`）、右栏「设计稿」Tab（`S-27`）、定时自动化 Cron 面板（`S-28`）、多机统一收件箱与 7 列全局看板（`S-29`–`S-30`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **四大 CLI 本地增量扫描与零拷贝高速脱敏引擎（`SR-10-CPU` / `CS-10`）**：`crates/cc-adapters/src/external_scanner.rs` 增量扫描 `~/.codex/sessions`、`~/.claude/projects`、`~/.factory/sessions` 与 `~/.gemini/antigravity/brain`（支持可注入根目录做隔离测试），基于文件 `mtime + byte_len` 跳过未变化文件，自动过滤已被本宿主机托管的 `external_thread_id` 与 `< 1` 条用户消息的系统探测空会话，并解析所属仓库路径与 Git 分支；读取预览切片与增量追平时，采用 `64 KiB` `BufReader` + 强类型零拷贝 `#[serde(borrow)] Cow<'a, str>` 结构体 + `SecretRedactor`，实测吞吐 `> 300 MiB/s`（`5 MiB` JSONL `< 40 ms`、0 `serde_json::Value`、0 密钥泄露）。
2. **活跃进程/文件锁防护（`Active Lock Guard` · `EXTERNAL_SESSION_LOCKED`）**：接管前严格检测目标外部会话是否存在活跃 CLI 进程锁（PID 存活 + 启动时间签名、原生 `.lock` 文件或近期活跃写入锁）；只要原终端仍持有活跃锁，宿主机硬性拒绝并发接管并返回 `ErrorCode::ExternalSessionLocked`，前端自动保持只读预览模式并提示用户在原终端退出后点击 `[刷新锁状态]`。
3. **无损双向接管、释放与游标差量追平（`syncReleasedTaskDelta` · `UC-11`）**：
   - **接管（`ClientCommand::TakeoverExternalSession`）**：确认无活跃锁后，自动匹配或注册所属本地 Git 仓库，创建 `sessions.session_kind = "external_takeover"`、`external_thread_id = Some(external_id)` 的受管 `Task`，记录当前日志字节游标，写入脱敏预览摘要并发射 `TaskCreated` + `ExternalSessionSynced { external_id, harness, locked_by_external: false, delta_items }`，用户在桌面或 iPhone 即刻继续对话（且完全兼容 `S-21` 跨执行器 `/handoff`）；
   - **释放与增量追平（`ClientCommand::ReleaseExternalSession`）**：释放受管占锁并展示官方原终端恢复命令；当用户回原终端继续写入新对话后，重新同步或接管时从上次记录的精确字节游标增量读取新增条目并发射 `ExternalSessionSynced { delta_items: N }`，保证 **0 重复、0 消息断层**，正式收官 **`M2` 四大执行器与多工具互通里程碑**。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（未发现外部会话）** | 四大 CLI 原生目录暂无可接管外部会话 | 展开左栏「外部会话」区块时显示轻量 `<EmptyState />` | `暂未发现本机外部终端会话，在终端启动 Codex / Claude / Droid / AGY 后点击刷新即可接管` | 点击 `[刷新扫描]` 或终端新开会话后自动发现 |
| **2. `Loading`（增量扫描/预览加载）** | 首次扫描或点击大体积外部会话预览 | `0–150 ms` 静默；`150 ms–5 s` 行内阶段文案（5 MiB `< 40 ms` 通常瞬间直出） | `正在零拷贝扫描并脱敏外部会话日志…` | 渲染脱敏预览切片 |
| **3. `Ready`（可接管 / 已接管就绪）** | 外部会话无活跃写锁（`locked_by_external == false`） | 左栏行展示 `<Badge tone="success">可接管</Badge>`、分支 `<MiddleTruncate />`（`translate="no"`）与 `tabular-nums` 统计（`message_count`、`byte_len`、更新时间）；预览浮层主按钮 `[一键接管为受管任务]` 可点击 | `可接管 · feat/auth-refresh · 18 条消息 · 最近更新 3 分钟前` | 点击接管进入受管任务流 |
| **4. `Optimistic / Streaming`（接管/释放/追平中）** | 触发接管、释放或差量追平 | 接管/扫描因需宿主机实时验证活跃写锁，`> 5 s` 仅显露 `[取消并恢复]`（严禁在锁态未核实前盲目入离线信箱）；释放与差量追平走完整三段包络；追平完成在时间线插温和同步横条（计数 `tabular-nums`） | `正在接管外部会话并同步上下文…` / `已从原终端差量追平 4 条新增对话，无消息断层` | 进入受管任务流、展示续跑命令或取消恢复 |
| **5. `Offline-Queued`** | 宿主机离线时查看或尝试操作外部会话 | 左栏保留缓存列表并标示离线态；外部会话接管与锁校验必须在线执行（离线时不入信箱、按钮置 `Guarded`） | `宿主机离线，需待宿主机恢复在线后校验外部终端锁状态再接管` | 宿主机上线后刷新锁状态接管 |
| **6. `Error-Recoverable`** | 原终端仍占用活跃写锁（`EXTERNAL_SESSION_LOCKED`） | 预览抽屉顶部渲染 `<ErrorBanner stacked />`（三要素），下方保留完整脱敏只读对话预览 | `原终端仍在使用该会话，已切换为只读预览以防冲突` + `[刷新锁状态]` | 在原终端退出 CLI 后点 `[刷新锁状态]`，解锁一键接管 |
| **7. `Guarded / Disabled`** | `locked_by_external == true` 或宿主机离线 | `[一键接管为受管任务]` 按钮置为 `<Button disabledReason="..." />` | `检测到原终端进程仍在运行，退出后即可一键接管` | 退出外部终端并刷新锁状态 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `刷新扫描` | 左栏「外部会话」区块头 | 宿主机在线 | `ClientBridge::listExternalSessions(hostId)` | `< 150 ms` 静默防闪烁；`150 ms–5 s` 行内刷新态；`> 5 s` 显露 `[取消并恢复]` | 失败保留上次缓存列表并呈温和提示 |
| `点击外部会话条目` | 左栏「外部会话」列表 | 无 | `ClientBridge::previewExternalSession(hostId, externalId, harness)` 打开 `<ResponsiveOverlay />` 预览抽屉 | `< 40 ms` 零拷贝脱敏切片直出；`> 5 s` 显露 `[取消并恢复]` | 读取异常在抽屉内呈 `<ErrorBanner />` |
| `刷新锁状态` | 外部会话预览浮层（`EXTERNAL_SESSION_LOCKED` 横幅） | 宿主机在线 | 重新调用 `ClientBridge::previewExternalSession(hostId, externalId, harness)` 实时重检原终端 PID/文件锁 | `< 150 ms` 静默锁；`150 ms–5 s` `正在复检外部终端锁状态…`；`> 5 s` 显露 `[取消并恢复]` | 若仍锁定保持只读预览；解锁后立即可点接管 |
| `一键接管为受管任务` | 外部会话预览浮层 | `locked_by_external == false` 且宿主机在线 | `sendCommand(hostId, TakeoverExternalSession { external_id, harness })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在接管外部会话并同步上下文…`；`> 5 s` 仅显露 `[取消并恢复]`（锁校验需在线，严禁盲入离线信箱） | 命中竞态加锁返回 `EXTERNAL_SESSION_LOCKED`，立即转只读预览并呈 `<ErrorBanner />` |
| `释放回本地终端 CLI` | 已接管任务顶栏 | `task.externalTakeover != null && !released` 且空闲无运行中 Turn | `sendCommand(hostId, ReleaseExternalSession { task_id })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在释放回本地终端…`；`> 5 s` 浮现双逃生舱；成功后展示官方续跑命令卡片 | 失败保持受管状态不丢数据并呈 `<ErrorBanner />` |
| `复制命令` / `复制终端续跑命令` | 已释放外部任务卡片 | 存在 `resume_command` | 写入系统剪贴板 `navigator.clipboard.writeText(resume_command)`（`translate="no"`） | `< 16 ms` 切换为 `已复制` 轻量反馈 `2 s` 后复位 | 剪贴板权限受限时选中只读命令文本供手动复制 |
| `在内置终端打开`（仅桌面） | 已释放外部任务卡片 | 桌面端且宿主机在线 | 展开 `S-15` 右栏 `终端 PTY` 并向提示符写入 `resume_command`（不盲发回车，交用户确认） | `< 16 ms` 切换并聚焦 PTY | PTY 未就绪自动触发 `openPty` |
| `同步外部增量` | 已接管/已释放外部任务横条 | 宿主机在线且 `task.externalTakeover != null` | `sendCommand(hostId, SyncExternalSessionDelta { task_id })`（经 UUIDv7 幂等提交，遵守 `domain-spec.md` §1.1 #3） | `< 150 ms` 静默锁；`150 ms–5 s` `正在按游标追平外部新增对话…`；`> 5 s` 双逃生舱 | 失败保持原字节游标不变，0 重复、0 漏条 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 左栏 `240px` 可折叠「外部会话」区；预览以 `<ResponsiveOverlay desktopVariant="modal" />` 呈现；释放后提供 `[复制命令]` 与 `[在内置终端打开]` | 移动端侧栏抽屉内「外部会话」区；预览以 Bottom Sheet（`overscroll-behavior: contain`）呈现；主按钮 `[一键接管为受管任务]` 高度 `>= 48px`；释放后提供大热区 `[复制终端续跑命令]` |
| **键盘 / 焦点 / 软键盘** | `Esc` 栈顶关闭预览浮层并归还焦点至对应列表行；`:focus-visible` `2px` 环 | 禁 `autoFocus`；全可点热区 `>= 44×44px`；路径与会话 ID 强制 `min-width: 0` + `<MiddleTruncate />` |
| **破坏性确认** | 释放回本地终端不删任何代码与历史日志，可随时重新接管追平；有在途 Turn 时禁止释放（需先中断或等待落定） | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 接管后新建受管 `taskId` 独立按 `hostId + taskId` 隔离草稿与滚动位置 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 用户在预览浮层看到 `可接管`，点击 `[一键接管为受管任务]` 的瞬间原终端重新启动并写入了该会话 | 宿主机在接管提交前执行原子二次锁检查（TOCTOU 防护），立即拦截并返回 `EXTERNAL_SESSION_LOCKED`；前端无缝切换为只读预览并弹出 `[刷新锁状态]`，绝不损坏外部日志文件 |
| 桌面端与手机端几乎同时点击接管同一个外部会话 `external_id` | 宿主机以 `external_id` 单写去重与 `cmd_dedup_log` 保证仅创建 1 个受管 `Task`，后到端自动幂等跳转至已创建的同一任务，零重复任务 |
| 任务释放回本地终端后，用户在外部终端新对话 5 轮，再回到手机端重新同步/接管 | 宿主机从已持久化的字节偏移游标增量读取后 5 轮 JSONL（零拷贝脱敏）并单调追加至时间线（`ExternalSessionSynced { delta_items: 5 }`），0 重复、0 漏消息 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `ExternalSessionSummary { external_id: String, harness: HarnessKind, repo_path: String, #[serde(default)] branch_name: Option<String>, #[serde(default)] title: String, message_count: u32, byte_len: u64, updated_at_ms: i64, locked_by_external: bool, #[serde(default)] taken_over_task_id: Option<String> }`；
  - 新增 `ExternalPreviewEntry { role: String, text: String, #[serde(default)] ts_ms: Option<i64> }` 与 `ExternalSessionPreview { summary: ExternalSessionSummary, entries: Vec<ExternalPreviewEntry>, truncated: bool, resume_command: String }`；
  - 新增 `ExternalTakeoverInfo { external_id: String, harness: HarnessKind, released: bool, resume_command: String, #[serde(default)] synced_cursor_bytes: u64 }`，并在 `TaskDetail` 以 `#[serde(default)]` 增量补齐 `external_takeover: Option<ExternalTakeoverInfo>`（供 `TaskWorkspaceHeader` 精准区分受管/已释放状态与续跑命令）；
  - `ClientCommand` 新增 `SyncExternalSessionDelta { task_id: String }`（走 UUIDv7 `client_cmd_id` 与 `cmd_dedup_log` 单写幂等提交）；
  - `DomainEvent::ExternalSessionSynced` 以 `#[serde(default)]` 增量补齐 `released: bool`、`resume_command: Option<String>` 与 `appended_entries: Vec<ExternalPreviewEntry>`（脱敏后的差量对话条目直接投影渲染至时间线，保证 0 重复、0 断层）；
  - `ClientBridge` 增量公开只读方法 `listExternalSessions(hostId: string): Promise<ExternalSessionSummary[]>` 与 `previewExternalSession(hostId: string, externalId: string, harness: HarnessKind): Promise<ExternalSessionPreview>`；
  - 复用既有冻结契约：`ClientCommand::TakeoverExternalSession { external_id, harness }`、`ClientCommand::ReleaseExternalSession { task_id }`、`ErrorCode::ExternalSessionLocked`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，复用 `sessions(session_kind = 'external_takeover', external_thread_id, lineage_bridge_json)` 持久化 `ExternalTakeoverInfo`（外部日志路径、释放状态、官方续跑命令与精确字节同步游标）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `EXTERNAL_SESSION_LOCKED` | （既有码闭环）原终端/IDE 仍持有外部 CLI 会话活跃进程或写锁 | `原终端仍在使用该会话，已切换为只读预览以防冲突` | `[刷新锁状态]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-22-external-discovery-and-lock-guard`：左栏「外部会话」区发现多条四大 CLI 外部会话（含 1 条 `活跃占用中` 与 1 条 `可接管`），点击活跃会话触发 `EXTERNAL_SESSION_LOCKED` 只读脱敏预览（确认脱敏后 0 密钥原文、主按钮置 `Guarded`），释放外部锁点击 `[刷新锁状态]` 后解锁；
- [x] `scenario-22-takeover-release-and-delta-sync`：一键接管外部会话进入受管任务续写 → 点击 `[释放回本地终端 CLI]` 展示官方续跑命令 → 模拟外部终端追加新对话后触发差量追平，断言 `delta_items` 准确且 0 重复、0 漏消息；
- [x] `scenario-22-zero-copy-5mib-redaction-bench`（Rust 性能与安全门禁，闭环 `SR-10-CPU`）：对 `5 MiB` 含混合密钥前缀（测试中通过 `concat!` 构造）的外部 JSONL 日志执行零拷贝 `Cow<'a, str>` 扫描与脱敏，断言耗时 `< 40 ms`（`> 300 MiB/s` 级吞吐）、0 密钥泄露、0 `serde_json::Value`。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含增量扫描降噪、5 MiB 零拷贝脱敏基准、TOCTOU 活跃锁防护、接管/释放与字节游标差量追平）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B`（实测 `381,821 B`）+ `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`
  - [x] **`M2` 里程碑出口总检**：四大 Harness 全满贯、`opus-5.5` 额度治理、无损 `/handoff` + `Safe-Point Switchback` 与外部会话接管释放全部闭环，且 `M3` Goal/Team/Design/Cron 入口 0% 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`9c24b76`
- **Spec Reviewer（对照本规格卡）**：`PASS`（Final Round 4 `a98b8a4e-4d75-441f-aa24-f4e02ba1db19`：`VERDICT: PASS`，0 defects；历经 R1–R4 全量核验）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（Final Round 4 `3e247076-7986-4d1c-a016-da562059e428`：`VERDICT: PASS`，0 violations；`0` `unsafe`、`0` `#[allow(...)]`、`0` `serde_json::Value`、`WASM 381,821 B < 409,600 B`、`132/132` Vitest、`0` UI 静态违规）
- **视觉截图抽检结论（4 象限）**：`PASS`（8 张 `@2x` 实机截图经高分辨视觉抽检全量通过：`s22-external-preview-lock-guard-{desktop,ios}-{dark,light}.png` 与 `s22-takeover-release-delta-sync-{desktop,ios}-{dark,light}.png`，零溢出、零裁切、暗/亮对比清晰、iOS 热区达标、**`M2` 5/5 里程碑出口 0% `M3`/`M4` 占位 UI**）
