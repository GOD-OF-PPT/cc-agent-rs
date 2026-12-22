# CC-AGENT-RS 全栈工程规范与防缝合红线（`CODING_STANDARDS.md`）

- **文档版本**：v1.1（`/grill-me` `Q1`–`Q5` 终审锁版）
- **适用范围**：`cc-agent-rs` 全仓 Rust Workspace（`crates/`、`bins/`）与双态前端（`apps/client/`）
- **执法主体**：CI 自动化脚本 + `/review` 并行双轴子 Agent 中的 **Standards Reviewer**（审查报告必须直接引用下方规则编号，如 `CODING_STANDARDS.md#CS-02`）
- **上游基线**：[CONTEXT.md](CONTEXT.md) ｜ [docs/scenarios-and-boundaries.md](docs/scenarios-and-boundaries.md)（`UC-01`–`UC-16` & `B-01`–`B-07`）｜ [docs/functional-details-spec.md](docs/functional-details-spec.md)（`FD-1`–`FD-7` 深层细则与 `ErrorCode`）｜ [docs/ui-design-spec.md](docs/ui-design-spec.md) ｜ [docs/adr-v2.md](docs/adr-v2.md) ｜ [docs/roadmap-rs.md](docs/roadmap-rs.md)（`v2.0`）

---

## 一、 反缝合与切片完整性红线（`CS-01` ~ `CS-03`）

### `CS-01` 无微规格卡不写代码与边界红线守卫（No Micro-Spec, No Code & Strict Boundaries）
- 任何业务功能与 UI 改动必须锚定一张已审核的原子微切片规格卡（[docs/specs/INDEX.md](docs/specs/INDEX.md) 登记的 `docs/specs/S-xx-*.md`），并在规格卡头部显式声明承接的 [主流场景 `UC-xx` 与边界红线 `B-xx`](docs/scenarios-and-boundaries.md)。
- 严禁在未登记的新字段、新页面或未批准的额外需求上“顺手多写一点”（Scope Creep），尤其严禁违背 `B-01`–`B-07` 明确不做清单（如自造残缺代码编辑器、三路冲突合并器、SSH/OAuth 鉴权弹窗或脱离统一设置中心的零碎设置孤岛）；凡发现规格卡遗漏的边界，必须先回写微规格卡再修改代码。

### `CS-02` 零假控件铁律（Zero-Stub Iron Law）
- **严禁在生产视图 DOM 中渲染任何尚未 100% 端到端闭环的按钮、Tab、开关、右键菜单项、链接或快捷键提示**。
- “100% 闭环”指：真实调用 `ClientBridge` / `HostEngine` 命令 + 本地 `< 16 ms` 乐观视觉反馈 + 失败/超时回滚 + 键盘与触控交互 + 自动化测试覆盖。
- 明确禁止以下缝合反模式：
  - `onClick={() => {}}`、`console.log("TODO")`、弹出 `敬请期待 / Coming soon` Toast；
  - 永久置灰 `disabled` 的未来功能占位按钮或空 Tab；
  - 后续切片才交付的入口，在当前切片 DOM 中**必须完全隐藏不渲染**（严格遵循 [docs/specs/INDEX.md](docs/specs/INDEX.md) 中的「渐进式 UI 显露时间表」）；
  - **实验室零泄露打包红线（`Q1`）**：开发与验收路由 `/__lab` 及其在 `/` 的进入按钮必须严格包裹在 `import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1'` 门控下，生产 Release 构建树摇为 **0 字节、0 路由、0 开发态死按钮**。

### `CS-03` 七态穷举完备铁律（7-State Exhaustiveness）
- 所有数据驱动或交互视图必须按所属 `S-xx.md` 显式实现全部适用状态，绝不允许出现空白白板、无限转圈或静默吞错：
  1. **`Empty`（空态）**：精准一句现状说明 + 唯一高价值引导 CTA（由 `<EmptyState />` 原语渲染）；
  2. **`Loading`（加载/预热态）**：已缓存数据 `< 2 ms` 直出零白屏；仅在首次冷拉取或慢握手（如 Droid ACP）时显示明确阶段文案（使用标准省略号 `…`，如 `正在启动 Droid ACP…`）；
  3. **`Ready`（正常就绪态）**：完整信息层级与键盘焦点顺序；
  4. **`Optimistic / Streaming`（乐观提交 / 高频流式态）**：遵循下方统一「三段式确定性反馈包络」；
  5. **`Offline-Queued`（离线入信箱态）**：宿主机离线时指令自动进入 `Sealed Offline Mailbox`，清晰展示离线排队徽标并提供一键「撤回」动作；
  6. **`Error-Recoverable`（可恢复报错态）**：必须由 `<ErrorBanner />` 渲染三要素（人话故障摘要 + 涉及 `Host` / `Harness` 标识 + 下一步一键恢复动作）；
  7. **`Guarded / Disabled`（受守卫/互斥禁用态）**：明确标明禁用原因（如“同一主目录已有活跃写任务，请切换为隔离 Worktree”）。
- **三段式确定性反馈包络与零丢字回滚（`Q2` 铁律）**：全局所有用户触发异步动作（发送指令、审批裁决、创建 Worktree、切换 Harness 等）强制遵守同一时间状态机：
  1. **`0 ~ 150 ms`（静默乐观锁定期）**：`< 16 ms` 立即加锁防重复提交并切轻量乐观态；**`150 ms` 内严禁渲染转圈 Spinner**，彻底消灭本地高速 IPC 的视觉闪烁。
  2. **`150 ms ~ 5 s`（行内阶段透明期）**：仅在触发控件或目标行内展示真实后端阶段文案（标准 `…`，如 `正在创建隔离 Worktree…`、`正在启动 Droid ACP（冷启动约 6s）…`），**严禁全屏遮罩锁死界面**，侧栏切换任务与历史滚动始终 100% 可交互。
  3. **`> 5 s` 或网络半开失联（主动逃生舱 + 零丢字回滚）**：超过 `5 s` 未获 `Host` 确认时，行内自动浮现双逃生动作 **`[转入离线密文信箱排队]` / `[取消并恢复草稿]`**（已知宿主机离线时直接进入 `Offline-Queued` 并提供一键 `[撤回]`）；**任何失败、拒绝或主动取消路径，必须将用户原始输入与改写参数逐字无损退回输入框，严禁在确认接收前静默清空草稿**。

---

## 二、 前端原语、排版与双端交互红线（`CS-04` ~ `CS-07`）

### `CS-04` 唯一受控原语与三层 Token 出口（Primitives-Only & Token-Only）
- `apps/client/src/features/` 业务功能目录下**硬性禁止**出现：
  - 裸 `<button>`、裸 `<input>` / `<textarea>`、裸手写 Modal / Drawer / Popover 遮罩；
  - 给 `<div>` 或 `<span>` 绑定 `onClick` 替代原生交互语义；
  - 非 Token 的硬编码 `#RGB` / `#RRGGBB` / `rgb()` / `rgba()` 色值与魔法间距；
  - 裸数字 `z-index`（必须使用 `--z-base` ~ `--z-critical`）；
  - `transition: all` 或 Tailwind `transition-all`（仅允许显式动画化 `transform`、`opacity`、`color`、`background-color`、`border-color`）。
- 所有业务页面只能组合 `apps/client/src/design-system/primitives/` 受控原语与 `tokens.css` 语义变量，由 `scripts/check-ui-standards.mjs` 在 CI 硬阻断。

### `CS-05` 中英代码精密排版、IME 双守卫与流式折叠锚定状态机
- **动态数字零抖动**：所有百分比、额度、TPS、Token 数、耗时秒表、Diff `+/-` 行数、序号列必须设置 `tabular-nums`。
- **路径与容器防撑破**：所有含动态文本的 Flex / Grid 子项强制声明 `min-width: 0`；文件路径与 Git 分支名强制使用 `<MiddleTruncate />`（保留首段 + `…` + 末尾文件名）并标注 `translate="no"`；加载态与截断统一用标准 `…`（禁用 `...`）。
- **中文输入法（IME）双守卫**：一切监听 `Enter` 提交的输入组件（含 Composer、搜索框、行内评论框）必须同时守卫 `isComposingRef.current || e.nativeEvent.isComposing || e.keyCode === 229`，组字期间按 `Enter` 绝不触发发送或误换行；严禁阻断 `onPaste` 粘贴图片/多行代码；iOS 视口输入字号强制 `>= 16px`（绝不使用 `user-scalable=no`）。
- **高频流式密度、手动展开免疫与粘性锚定（`Q3` 铁律）**：
  1. **底部粘性锚定（`< 32 px`）**：仅当滚动容器距底部 `< 32 px` 时以 `requestAnimationFrame` 节流 `60fps` 平滑追底；一旦用户主动上滚或上滑 `>= 32 px`，**立即解除自动追底（绝不强拽视口）**，并在 Composer 上方浮现轻量胶囊 **`[↓ 回到最新输出 · 新增 N 条动作]`**（点击或滚回 `< 32 px` 自动恢复锁定）。
  2. **手动展开永久免疫（`userToggled = true`）**：默认规则下，进行中的 `Thinking` 限高 `5 行` 底部渐隐预览、完成后自动收拢为单行耗时摘要，连续只读工具（`Read` / `Grep` / `Glob`）实时归并为 `已探索 N 处代码` 微胶囊；**但凡用户手动点击展开过任意块或微胶囊，必须标记 `userToggled = true`，后续任何流式增量严禁再次将其自动折叠**。
  3. **报错与决策强制显露**：任何非零退出码报错工具、以及待人工裁决的 `ApprovalCard` / `PlanCard` 一律禁止归并或自动折叠，并在滚出视口时联动顶部吸顶提醒条。

### `CS-06` 双端分治原生交互（Desktop 全键盘 vs iOS 拇指区）
- **桌面端（`@media (pointer: fine)`）**：
  - 任何交互元素严禁无替代方案的 `outline: none`，键盘焦点必须呈现 `2px` `--ring-focus`；
  - 所有浮层（Modal / Popover / `Cmd+K`）打开时捕获焦点，关闭后必须将焦点精确归还给原始触发按钮；
  - `Esc` 严格按全局海拔栈弹出最顶层浮层（`Tooltip/Popover → Modal/Cmd+K → 搜索过滤`），**严禁在关闭浮层时误触中断运行中的 Agent Turn**。
- **移动端（iOS 主屏幕 PWA / `< 768px` / `pointer: coarse`）**：
  - 所有可点击元素最小命中热区 `>= 44×44px`；审批与核心决策主按钮高度 `>= 48px`，且强制 **拒绝居左、放行居右**；
  - 一律以 Bottom Sheet（顶部 `36×4px` 拖拽手柄 + `overscroll-behavior: contain`）替代桌面居中 Modal；
  - 严禁设计“仅鼠标 `hover` 才显示”的操作按钮；严禁移动端 `autoFocus` 意外弹起软键盘；输入页必须监听 `window.visualViewport` 贴合软键盘高度并避让 `env(safe-area-inset-*)`。

### `CS-07` 破坏性二次武装、多端并发消解与草稿/表单防丢铁律
- **Arm-to-Confirm 防误毁**：删除 Worktree、吊销 `Authorized Client`、丢弃未提交改动、强制终止运行中 `Task` 等不可逆操作，必须经 `<Button armToConfirm={...} />` 内联二次武装（首次点击变为确认态，`3s` 无确认自动复位，`Esc` 立即取消）或明确列出影响范围的确认抽屉。
- **多端并发消解**：当桌面端与 iOS PWA 同时打开同一待审批卡片或计划确认卡片，若其中一端先完成裁决并推送 `ApprovalResolved` / `PlanDecided` 事件，另一端必须：
  1. 立即禁用/收起本地输入与提交按钮（避免重复提交报错）；
  2. 平滑切换为非错误的已处理状态条（例如 `已由 iPhone 批准并执行`）；
  3. 若用户正在编辑 `updatedInput`，保留草稿只读摘要 5 秒提示或允许复制，绝不直接崩溃或弹红框报错。
- **跨任务草稿隔离、行内预检与脏编辑防误关（`Q4` 铁律）**：
  1. **`hostId + taskId` 级持久隔离**：Composer 草稿、未提交的行内 Diff 评论及会话流滚动位置全部以 `hostId + taskId` 为键持久化至本地缓存；切换任务、切换宿主机或重启应用切回时 **100% 原地恢复且跨任务 0 串台**。
  2. **`200 ms` 行内即时预检**：凡可静态或本地校验的字段（`updatedInput` JSON 语法、本地项目路径合法性与 `.git` 存在性、分支命名规范），停顿 `200 ms` 内在字段下方精确定位原因，未通过前主提交按钮置为带明确原因的 `Guarded` 态，绝不等点击提交后才弹泛化报错或清空表单。
  3. **脏表单防误关（`isDirty === true`）**：当 Modal / Bottom Sheet / 行内改写区存在未保存编辑时，误点背景遮罩或按 `Esc` **绝不静默销毁内容**——轻量输入（行内评论 / `updatedInput`）自动保留暂存草稿；重量配置浮层（`GoalContract` / `Team Template` 等）经 `<ResponsiveOverlay isDirty />` 触发内联 **`[继续编辑]` / `[放弃修改]`** 二次确认。

---

## 三、 Rust 深模块、单源契约与系统安全红线（`CS-08` ~ `CS-10`）

### `CS-08` 深模块接缝与统一领域语言
- 严格遵循 [CONTEXT.md](CONTEXT.md) 22 项领域术语命名（使用 `Host` / `Relay` / `Client` / `Harness` / `Executor Triple` / `Role Slot` / `Goal Contract` 等标准词，避免 `Server` / `VPS backend` / `Model preset` 等旧词混用）。
- Crate 间依赖严格遵守 [docs/roadmap-rs.md](docs/roadmap-rs.md) §1.2 无环 DAG 与 §1.3 深模块 Seam 设计：
  - 不为仅有一个实现且无需测试隔离的内部辅助类发明多余 Trait；
  - 凡对外暴露的 Seam（`HostStore`、`HostTransport`、`HarnessAdapter`、`ProcessTreeGuard`、`CommandSafetyGuard`、`ClientBridge`）必须同时交付生产 Adapter 与确定性内存 Fake Adapter；
  - 单元测试与集成测试仅穿过公开 Interface，不耦合私有字段或内部表结构。

### `CS-09` `ts-rs` 单一类型真源与结构化 `AppError`
- 前端 `apps/client/src/` 严禁手写任何与 Rust 重复的业务实体、指令或事件 TypeScript `interface`/`type`；100% 由 `crates/cc-protocol` 通过 `ts-rs 12.0.1` 生成至 `apps/client/src/bridge/generated/`，CI 以 `git diff --exit-code` 校验零漂移。
- 跨 Rust → `ClientBridge` 的一切错误必须归一化为结构化 `AppError`：
  `{ code: ErrorCode, hostId?: string, harness?: HarnessKind, summary: string, recovery: RecoveryAction }`，严禁将 `anyhow::Error` 原始调试堆栈裸抛到前端界面。

### `CS-10` 零 `cmake`、热路径零 `Value` 与分层落盘安全铁律
- **零 `cmake` 构建红线**：严禁向 `Cargo.toml` 引入依赖 `cmake` 或 `git2` 的 crate/feature（维持 `iroh` `tls-ring`、`str0m` `rust-crypto`、`web-push` 无默认 `isahc`、`syntect` `default-fancy`、`rusqlite` `bundled`）。
- **热路径零动态 `Value`**：解析大体积外部会话 JSONL 日志必须使用强类型零拷贝 `#[serde(borrow)] Cow<'a, str>`（实测 `> 300 MiB/s`），严禁逐行反序列化为 `serde_json::Value`。
- **SQLite 分层落盘**：`cc-db` 的 `event_log` 主表严禁挂载同步 `AFTER INSERT` FTS5 触发器，FTS5 `trigram` 索引必须由后台 `FtsIndexerWorker` 异步批量推进水位线。
- **不可绕过安全底线**：一切出站预览/交接文本必经 `SecretRedactor`；一切宿主机命令执行必经 `CommandSafetyGuard`（覆盖 30+ 关机与 PowerShell UTF-16LE Base64 混淆变体）与 `ProcessTreeGuard`（Unix `killpg` / Win11 `JobObject`），凌驾 `full_auto` 档位。

---

## 四、 剧本回放、垂直 TDD 与双轴独立审查门禁（`CS-11` ~ `CS-12`）

### `CS-11` 垂直曳光弹 TDD 与四象限实机浏览器验收
- 严禁“先一口气写完所有测试再写代码”或“先铺满半成品 UI 最后补测”的水平切片开发；必须按公开接口执行 **单条行为 `RED → GREEN → REFACTOR`** 垂直循环。
- 凡涉及 UI 变更的微切片，必须：
  1. 在确定性剧本回放底座（`PlaywrightFixtureBridge` / `ScriptedMockHarness`）中注册覆盖本切片全部 7 态与异常竞态的回放剧本；
  2. 运行 Playwright 四象限回归（**Desktop `1440×900` Dark/Light + iOS `390×844` Dark/Light**），断言 `scrollWidth <= clientWidth`、触控热区 `>= 44×44px`、零未捕获 `console.error` / `pageerror`、并目视抽检关键状态截图。

### `CS-12` 合入前强制双轴独立子 Agent 审查（`/review`）与分级人工签收门禁
- 每个微切片 `S-xx` 宣称完成前，必须以独立上下文并行运行两路只读审查子 Agent：
  - **Spec Reviewer**：逐行对照 `docs/specs/S-xx-*.md` 核验：① 有无漏做或残缺的状态/控件（Zero-Stub 检查）；② 有无未获批准的越界功能（Scope Creep）；③ 实现是否与契约语义偏差。
  - **Standards Reviewer**：逐行对照本文件 `CS-01` ~ `CS-12`、[CONTEXT.md](CONTEXT.md) 与 [docs/ui-design-spec.md](docs/ui-design-spec.md) 核验代码规范与视觉/无障碍一致性。
- 仅当两路审查均达成 **`0 Hard Violations` 且 `0 Missing / Stubbed Spec Items`**，并留存签收记录于对应 `S-xx.md` 文末后，才算技术完结。
- **分级人工签收与提交门禁（`Q5` 铁律）**：
  - **UI 可见切片（`UI-Visible`）**：技术完结后必须暂停，向用户呈交 **Playwright 四象限实机截图** 与双轴 `/review` 签收摘要，**经用户目视确认后方可执行 Git 提交并推进下一张 UI 切片**；
  - **纯后端/加密/数据库底座切片（`Headless-Foundation`）**：同样强制执行“先写五维规格卡 → 垂直 TDD → `clippy`/`nextest` 零警告 → 双轴 `/review` 签收”，在契约无歧义且全绿通过时可连贯推进至相邻的下一个 UI 可见切片节点一并呈交用户签收与确认提交；
  - 严禁未经用户明确确认自动 `git commit` 或 `git push`。
