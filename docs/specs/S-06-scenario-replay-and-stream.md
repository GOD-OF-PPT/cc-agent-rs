# 微切片规格卡：`S-06 · 确定性剧本回放剧场与最小无气泡工程流`

- **切片编号**：`S-06`
- **覆盖主流场景（`UC`）**：`UC-05`（及 `M0` 端到端可视化体验闭环，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-01`, `B-04`（仅交付无气泡结构化工程流与受控 Composer；严禁提前渲染未闭环的左侧项目树、右栏 Diff、审批卡或假按钮）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认；**`M0` 里程碑收官总签收节点**）
- **所属里程碑**：`M0`
- **前置依赖切片**：`S-01`, `S-02`, `S-03`, `S-04`, `S-05`
- **状态**：`Signed Off & Completed (M0 Finale)`
- **预计代码增量**：`~850 LoC`（`ScriptedMockHarness`、`PlaywrightFixtureBridge`、`apps/client/src/features/stream/`）
- **涉及包与目录**：`crates/cc-adapters/src/mock.rs`、`crates/cc-engine/`（最小事件泵）、`apps/client/src/bridge/fixture.ts`、`apps/client/src/features/stream/`、`apps/client/e2e/s06-stream-scenarios.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 单栏居中无气泡工程流（桌面最大正文宽 `860px`，移动端 `100%` 满宽）：用户指令锚点块（左侧 `2px` 竖线 + 时间/模型元信息）、流式 `ThinkingBlock`（进行中 `5` 行渐隐预览 + `tabular-nums` 秒表 → 完成后自动折叠为单行摘要，手动展开打标 `userToggled = true` 永不被流式合上）、`MessageDelta` Markdown/代码块流（含等宽代码拷贝按钮与实时 `tabular-nums` TPS）；
  - `< 32 px` 粘性追底锁与上滚浮现胶囊 **`[↓ 回到最新输出 · 新增 N 条动作]`**；
  - 底部双守卫 IME `<ComposerInput />`（空闲态「发送 `↵`」；运行态显式切为「插入引导（Steer）」+ 独立红色「中断（Interrupt）」按钮；`> 5 s` 无确认浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]`）；
  - 底部低噪联系栏 `gordonhu2025@gmail.com`；
  - 6 套确定性剧本回放底座（`ScriptedMockHarness` + `PlaywrightFixtureBridge`，仅在测试/开发注入，生产零泄露）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - `Host Doctor` 与统一设置（`S-07`）、左栏 `240px` 项目/任务树（`S-08`/`S-09`）、工具归并微胶囊（`S-11`）、`@file`/`/` 补全与图片上传（`S-12`）、3 秒审批卡（`S-13`）、右栏 Diff/PTY（`S-14`/`S-15`）、Turn 回滚与 PR（`S-16`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **端到端真链路首次贯通（`M0` 里程碑闭环）**：用户在桌面 Tauri 或 iPhone 主屏幕 PWA 打开已配对的宿主机（驱动 `ScriptedMockHarness`），在底部 Composer 使用中文输入法键入指令并发送 → 指令经 36B AEAD 帧直达 `cc-daemon` → `cc-db` 单写 Actor 分配单调 `event_seq` 落盘 → 前端 `< 16 ms` 乐观上屏并丝滑流式渲染思考折叠、Markdown/代码块与实时 TPS；断外网停 VPS 后同机/局域网 100% 照常跑通。
2. **三大防缝合体验状态机实战验收**：
   - `Q2` 三段式延迟包络（`0–150 ms` 无转圈防连击 / `150 ms–5 s` 行内阶段文案 / `> 5 s` 双逃生舱与零丢字恢复）；
   - `Q3` `< 32 px` 粘性追底锁 + 上滚浮现未读计数胶囊 + 手动展开 `userToggled = true` 永久免疫；
   - `Q4` & `FD-1` 按 `hostId + taskId` 持久化隔离草稿与滚动偏移（刷新或切回不丢失），支持向上翻页 `fetchEventsBefore` 懒加载更早历史。
3. **6 套极端剧本回放底座就绪**：后续 `S-07` ~ `S-34` 全部 UI 切片复用本切片建好的 `PlaywrightFixtureBridge` 剧本剧场，实现全自动确定性 7 态与竞态回归。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（标准 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（空会话流）** | 刚建立连接但尚未发送首条指令 | 居中 `<EmptyState />`（上方留白，下方即 Composer，无冗余假卡片） | 标题：`已连接 MacBook-Pro`；说明：`在下方输入指令即可验证端到端加密流式对话。` | 发送首条指令即进入流式时间线 |
| **2. `Loading`（首载/上滚翻页）** | 上滚触顶触发 `fetchEventsBefore` 懒加载 | 列表顶部轻量单行加载条（不抖动当前 `scrollTop` 锚点） | `正在加载更早记录…` | 新历史前插并保持当前阅读行静止 |
| **3. `Ready`（空闲就绪态）** | Turn 完结 | 思考块自动折叠为单行摘要（`思考了 3.2s · 18 行 ▸`），正文完整呈现，Composer 为「发送 `↵`」 | `发送` / `复制代码` / `已复制` | 发送下一轮指令 |
| **4. `Optimistic / Streaming`** | 发送中及 Agent 流式输出期 | `<150ms` 静默锁定防连击；流式 `Thinking` 限高 `5 行` 底部渐隐 + 秒表；Composer 切为「插入引导」+ 红色「中断」；上滚 `>=32px` 浮出未读胶囊 | `正在思考… 00:04` / `↓ 回到最新输出 · 新增 N 条动作` / `插入引导` / `中断` | Turn 完结或点击「中断」回 `Ready` |
| **5. `Offline-Queued`** | 宿主机离线发送或 `> 5 s` 点逃生舱入信箱 | 用户锚点右上角显示琥珀黄 `<Badge tone="warning">已入离线信箱</Badge>` + 行内 `[撤回]` | `宿主机离线，指令已加密暂存至离线信箱` + `[撤回]` | 宿主机上线执行或点击 `[撤回]` 退回草稿 |
| **6. `Error-Recoverable`** | Turn 执行失败（`TurnFailed`）或 `> 5 s` 超时 | 流末渲染 `<ErrorBanner />`（三要素），失败消息绝不自动折叠 | `本次执行中断：模拟网络波动（MacBook-Pro · Mock）` + `[重试本轮]` `[恢复草稿]` | 点击一键重试或将原指令退回输入框 |
| **7. `Guarded / Disabled`** | 输入框空白或处于 `> 5 s` 逃生等待态 | 发送钮置灰并标明原因；`> 5 s` 显露 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | `请输入指令内容` / `响应较慢（已等待 5s）` | 键入内容或选择逃生动作 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验 | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络 | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `发送` (`Enter`) | Composer (`idle`) | 双重 IME 守卫 `false` 且 `trim().length > 0` | `sendCommand(hostId, SendTurn)` | `<150ms` 静默锁防连击，确认接收后清空输入并上屏用户锚点；`150ms–5s` 显露 `正在投递指令…`；`>5s` 显露双逃生舱 | 任何失败或点击 `[取消并恢复草稿]` 逐字无损保留输入框原文 |
| `插入引导` (`Enter`) | Composer (`running`) | 同上 | `sendCommand(hostId, SteerTurn)` | `<16ms` 插入 `⚡ 已实时注入引导` / `⏳ 已排队引导` 轻量行 | 失败逐字退回引导文本并呈 `<ErrorBanner />` |
| `中断` | Composer (`running`) | 任务处于 `Running` | `sendCommand(hostId, InterruptTask)` | `<16ms` 置按钮为 `正在中断…` 禁连击 | 宿主机确认停止后切回 `idle`；超时提示重连 |
| `思考折叠摘要` | `ThinkingBlock` | 无 | 切换展开态并写入 **`userToggled = true`** | `<16ms` 展开/收起；**手动展开后流式增量永不再自动合上** | — |
| `↓ 回到最新输出 · 新增 N 条动作` | `VirtualList` 悬浮胶囊 | 距底 `>= 32px` | 平滑滚回底部并恢复粘性锁、清零 `N` | 瞬时定位最新事件 | — |
| `复制代码` | Markdown 代码块头 | `navigator.clipboard` | 复制源码文本 | `<16ms` 文案切 `已复制` 并 `1.5s` 复位 | 无剪贴板权限降级 `textarea` 选中复制 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（`1440×900`） | 移动端（iOS PWA `390×844`） |
|---|---|---|
| **正文行宽与排版** | 居中 `max-width: 860px`，正文 `13.5px`，代码 `12px` | `100%` 宽度（左右 `16px` 内距），正文 `15px`，输入框硬性 `>= 16px` |
| **键盘与软键盘** | `Enter` 发送 / `Shift+Enter` 换行；`Esc` 绝不误中断运行中的 Agent | 监听 `window.visualViewport` 贴合软键盘高度与 `safe-area-inset-bottom`，禁 `autoFocus` |
| **代码块横向滚动** | 容器内部独立横向滚动，不撑破外层 `860px` | 内部独立触控横滑，页面全局严格满足 `scrollWidth <= clientWidth` |

### 4.2 多端并发与流式竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 用户上滚阅读旧代码期间每秒涌入 60 条 `MessageDelta` | `< 32 px` 锁定已解除，`scrollTop` 保持 100% 纹丝不动，仅更新底部悬浮胶囊未读计数 `N` |
| 用户在思考流进行中手动点击展开 `ThinkingBlock` | 立即打标 `userToggled = true`，即便随后到达 `ThinkingCompleted` 也严禁自动折叠 |
| 桌面发完指令后立刻打开 iOS 同一任务 | 依据单调 `event_seq` 实时同步同一流，iOS 自动切至 `running` 态呈现「插入引导 + 中断」 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **复用 `v2.0` 契约**：`ClientCommand::{SendTurn, SteerTurn, InterruptTask}`、`DomainEvent::{TurnStarted, TurnSteered, ThinkingDelta, ThinkingCompleted, MessageDelta, MessageCompleted, TurnCompleted, TurnFailed}`、`ClientBridge::fetchEventsBefore`。
- **结构化 `ErrorCode` 映射**：`TURN_SEND_TIMEOUT`、`TURN_EXECUTION_FAILED`、`TASK_ALREADY_IDLE`。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 六套内置极端剧本（同时驱动 Rust 集成测试与 Playwright 四象限验收）
- [x] `scenario-06-happy-stream`：完整思考（5 行渐隐→自动折叠）+ 代码块流式输出 + 实时 TPS + `Steer` 引导 + `Interrupt` 中断（含 `TurnFailed` 恢复与 5s 中断超时重连）；
- [x] `scenario-06-slow-5s-escape`：模拟网络半开 `> 5 s` 未确认，验证 `0–150ms` 无转圈、`150ms–5s` 阶段文案、`>5s` 禁用主发送钮并浮现双逃生舱，点 `[取消并恢复草稿]` 逐字无损、点 `[转入离线密文信箱排队]` 经 `ClientBridge` 真实入队；
- [x] `scenario-06-scroll-lock-and-manual-toggle`：流式期间上滚 `>= 32px` 断言 `scrollTop` 不被拽回、胶囊计数精准递增 `新增 60 条动作`；手动展开思考块后完成 Turn 断言**不被自动折叠**；同步验证多端并发自动切至 `running` 态；
- [x] `scenario-06-ime-and-draft-persistence`：中文 IME 组字期按 `Enter` 0 误发；刷新页面断言按 `hostId + taskId` 持久化的草稿 100% 原地恢复；
- [x] `scenario-06-offline-mailbox-and-skip`：离线发送进入信箱队列、撤回恢复草稿，以及上线 `OfflineCommandSkipped` 自动消解陈旧离线锚点并温和退回草稿；
- [x] `scenario-06-long-stream-backfill`：`10,000` 条历史下 `VirtualList` 实际挂载节点 `< 60`，上滚触顶 `fetchEventsBefore` 零跳屏前插历史。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 全绿（含 `crates/cc-engine/tests/s06_scenario_replay_and_stream.rs` 36B AEAD 断 VPS 直连、`AdapterError` 脱敏与 10,000 条 WAL 翻页），`cc-client-wasm` `--release` `gzip -9 = 338,619 B`（`330.7 KiB < 400 KiB`）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + 零 `cmake`/`git2`/`openssl-sys`/`aws-lc` + `npm run check:standards`（`0` 违规）+ `ts-rs` 零漂移 + Vitest `35/35` + 生产构建 `ZERO_PROD_LEAK_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）`28/28`（含 `S-06` 全部 6 套极端剧本）全绿，断言零横向溢出、零 `console.error` / `pageerror`、热区 `>= 44×44px`、iOS 输入 `>= 16px`、Zero-Stub 零未闭环假控件

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`3bfe7eb40ef490187095bc2768fb9f56f22bf9b0`（`S-05`）
- **Spec Reviewer（对照本规格卡）**：**`PASS`**（[S-06 Spec Reviewer](conversation://c3988d26-e774-4c1b-9fed-ff8a60f4c9b3) — Round-2：`Missing/Stubbed: 0`、`Scope Creep: 0`、`Incorrect: 0`；全部 7 态、Zero-Stub 映射、双端竞态与 6 套极端剧本 100% 闭环）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：**`PASS`**（[S-06 Standards Reviewer](conversation://9209667c-9832-481e-97d2-f1e0eaa53b12) — Round-2：`Hard Violations: 0`、`Judgement Calls: 1` 已于发布前随手收敛为 `0`；全量 `SecretRedactor` 穷举脱敏、`Q1` 生产零泄露、`Q2` 0–150ms 无转圈、`Q3`/`Q4` 全部合规）
- **四象限视觉截图抽检结论**：**`PASS`**（已逐张人工抽检 8 张 `@2x` 截图 `s06-streaming-{desktop,ios}-{dark,light}.png` 与 `s06-completed-{desktop,ios}-{dark,light}.png`，确认 860px/100% 无气泡版式、精准 5 行思考渐隐、折叠胶囊、Rust 代码块内部横滑与复制、TPS 徽标、运行态「中断 + 插入引导」顶边对齐及 `gordonhu2025@gmail.com` 底栏清晰无溢出）
