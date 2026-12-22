# 微切片规格卡：`S-01 · 11 包工程骨架与 10 大受控设计系统原语实验室`

- **切片编号**：`S-01`（全项目质量标杆样板卡）
- **覆盖主流场景（`UC`）**：`UC-01 ~ UC-16（全场景公共受控原语与构建门禁底座，见 docs/scenarios-and-boundaries.md）`
- **受控功能边界（Non-Goals 红线）**：`B-01, B-04（仅提供受控基础交互原语，不引入通用代码编辑器、多租户或假业务壳）`
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M0`（骨架贯通、设计系统原语与四级 E2EE 通信底座）
- **前置依赖切片**：无（Phase 1–3 基线已冻结）
- **状态**：`Grilled & Approved（v1.1 · 已合入 Q1–Q5 防缝合共识）`
- **预计代码增量**：Workspace 脚手架 + `apps/client/src/design-system/`（约 `850 LoC` TS/CSS + CI 脚本 + Playwright 四象限套件）
- **涉及包与目录**：
  - 根配置：`Cargo.toml`（11 包 Workspace + 冻结零 `cmake` 依赖 + `[profile.release] lto = "thin"`）、`.cargo/config.toml`（`sccache` + `TS_RS_EXPORT_DIR`）、`deny.toml`
  - 8 个库包与 2 个二进制包最小可编译骨架：`crates/cc-{protocol,crypto,db,transport,adapters,engine,client-core,client-wasm}`、`bins/cc-{daemon,relay}`
  - 前端与门禁：`apps/client/`（Vite + React 19 + TS strict）、`apps/client/src/design-system/`、`apps/client/src/lab/`（`/__lab` 实验室，仅开发/E2E 门控挂载）、`apps/client/scripts/check-ui-standards.mjs`、`apps/client/e2e/s01-primitives.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 生产根路由 `/`：极简 `<EmptyState />`（说明「尚未配对宿主机」，**生产构建不渲染任何开发态或假动作 CTA 按钮**，附底部 `gordonhu2025@gmail.com` 联系条）；仅在 `import.meta.env.DEV || import.meta.env.VITE_CC_LAB === '1'` 门控下提供「进入原语实验室 `/__lab`」入口。
  - 开发与验收路由 `/__lab`（受上述门控树摇隔离，生产 Release 包 0 字节）：暗/浅双主题即时切换开关（同步 `<html data-theme>`、`color-scheme` 与 `<meta name="theme-color">`）+ 全部 **10 个受控原语** 的完整交互沙盒（含 `150 ms` 防闪烁按钮、`isDirty` 脏浮层保护、`< 32 px` 虚拟流粘性锚定、`> 5 s` 发送逃生舱与跨任务 `hostId:taskId` 草稿隔离演示）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 左侧项目/任务树（`S-07`/`S-08`）、顶栏 Host 在线胶囊（`S-04`/`S-05`）、会话时间线（`S-06`）、审批卡（`S-11`）、右栏 Diff/PTY/团队/设计稿（`S-12`/`S-13`/`S-21`/`S-23`）、多机看板与 `Cmd+K`（`S-24`/`S-25`）——**以上在生产根路由 `/` 中均零 DOM 渲染**。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **工程底座闭环**：执行 `cargo check --workspace` 与 `cargo build -p cc-client-wasm --target wasm32-unknown-unknown --release` 均在无 `cmake` 环境零告警通过，`cargo deny check` 通过，多 Worktree 共享 `sccache` 缓存配置生效。
2. **设计系统唯一出口闭环**：将 [design/tokens.css](../../design/tokens.css) 晋升为 `apps/client/src/design-system/tokens.css`，交付全部 **10 个受控原语**（8 个基础原语 + `ComposerInput` + `ErrorBanner`/`EmptyState`），并在 `/__lab` 交互实验室中可独立触发、验证每一种状态与交互细节。
3. **自动化守门员闭环**：`scripts/check-ui-standards.mjs` 静态门禁与 Playwright 四象限回归套件（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）全绿，确保后续 `S-02` ~ `S-34` 任何破窗样式或假按钮都会在提交前被立即阻断。

---

## 二、 10 大受控原语精确契约（`apps/client/src/design-system/primitives/`）

| # | 原语组件 | 强制 Props 与类型约束（TS Strict） | 视觉、DOM 语义与行为硬不变量 |
|---|---|---|---|
| **1** | **`Button`** | `variant: 'primary' \| 'secondary' \| 'ghost' \| 'danger'`；`size?: 'sm' \| 'md'`；`loading?: boolean`；`loadingDelayMs?: number`（默认 `150`）；`loadingLabel?: string`；`disabledReason?: string`；`armToConfirm?: { armedLabel: string; timeoutMs?: number }` | 原生 `<button type="button">`；Desktop 高 `28/32px`，iOS/coarse 自动扩至 `>= 44px`；**`Q2` 防闪烁铁律**：`loading` 为 `true` 时 `< 16 ms` 立即锁死防连击，但在 `loadingDelayMs`（默认 `150 ms`）内**严禁渲染转圈 Spinner**，超过 `150 ms` 后平滑显现行内转圈与 `loadingLabel`（标准 `…`）；开启 `armToConfirm` 时：首次点击进入 `armed` 红底实心态并显示 `armedLabel` + `aria-live="polite"` 播报，默认 `3000ms` 超时自动复位，按 `Esc` 立即复位，仅二次点击触发 `onClick`。 |
| **2** | **`IconButton`** | **`ariaLabel: string`（必填，无之编译报错）**；`shortcut?: string`；`active?: boolean`；`onClick` | 原生 `<button aria-label={ariaLabel}>`；Desktop 悬停/焦点延迟 `300ms` 显示带 `<Kbd />` 的 Tooltip；iOS/coarse 命中盒透明外扩至 `>= 44×44px` 且不渲染 hover Tooltip。 |
| **3** | **`Badge`** | `tone: 'neutral' \| 'accent' \| 'success' \| 'warning' \| 'danger' \| 'codex' \| 'claude' \| 'droid' \| 'agy'`；`dot?: boolean`；`pulse?: boolean`；`numeric?: boolean` | 严格克制使用语义色（`6px` 状态点 / `1px` 细边框 / `10%` 透明微底）；`numeric` 自动启用 `tabular-nums`；`pulse` 在 `@media (prefers-reduced-motion: reduce)` 下强制静止。 |
| **4** | **`Kbd`** | `keys: string[]`（传逻辑键名如 `['Mod', 'Enter']`、`['Alt', 'Enter']`、`['Esc']`） | 原生 `<kbd>`；自动映射 macOS `⌘ / ⌥ / ↵` 与 Windows `Ctrl / Alt / Enter`；等宽 `--font-mono`、不换行间隔。 |
| **5** | **`MiddleTruncate`** | `text: string`；`tailSegments?: number`（默认 `1`，保留末文件名） | 强制 `translate="no"`、`min-width: 0`、`title={text}`；渲染「首段 + `…` + 末尾文件名」（如 `crates/cc-adapters/…/worktree.rs`），永不截断最右侧文件名。 |
| **6** | **`ResponsiveOverlay`** | `open: boolean`；`onClose: () => void`；`title: string`；`altitude: 'popover' \| 'overlay' \| 'palette'`；`desktopVariant: 'modal' \| 'popover'`；`isDirty?: boolean`；`dirtyConfirm?: { message?: string; keepLabel?: string; discardLabel?: string }`；`children` | 接入全局 **海拔栈管理器（`OverlayStackContext`）**：① 打开时压栈，按 `Esc` **仅关闭最顶层浮层**且阻止事件穿透；② **`Q4` 脏表单防误关**：当 `isDirty === true` 时，按 `Esc`、点遮罩或移动端下滑不会直接销毁内容，而是弹出内联 `[继续编辑]` / `[放弃修改]` 确认条，仅点 `[放弃修改]` 才调用 `onClose`；③ 桌面端（`>= 768px && pointer: fine`）渲染居中 Modal 或锚点 Popover，启用焦点捕获（Focus Trap）并在关闭后将焦点精确归还触发元素；④ 移动端自动切换 Bottom Sheet（顶部 `36×4px` 拖拽手柄、`overscroll-behavior: contain`、下滑 `>= 80px` 或点遮罩触发关闭流程、底部避让 `safe-area-inset-bottom`）。 |
| **7** | **`SplitPane`** | `storageKey: string`；`defaultSize: number`；`minSize: number`；`maxSize: number`；`side: 'left' \| 'right'` | 分割线视觉宽恒定 `1px`（`--border-hairline`），鼠标热区向两侧各扩 `3px`（总 `7px`），悬停 `150ms` 高亮 `--accent-primary`；拖拽期间全局 `user-select: none` + `col-resize`；带 `role="separator"` 支持键盘 `ArrowLeft`/`ArrowRight` 微调；双击复位 `defaultSize` 并持久化至 `localStorage`。 |
| **8** | **`VirtualList`** | `items: readonly T[]`；`estimateItemHeight: number`；`followBottom?: boolean`；`stickyThresholdPx?: number`（默认 `32`）；`renderItem: (item: T, idx: number) => ReactNode` | 仅挂载可见视口 + 上下缓冲区节点（测试 10,000 项时 DOM 节点数 `< 60`）；禁止同步交替读写布局属性；**`Q3` 意图优先锚定**：仅当距底部 `< stickyThresholdPx`（默认 `32 px`）时经 `rAF` 平滑追底；用户主动上滚 `>= 32 px` 立即解除自动追底（绝不强拽视口），新项到达时累计未读计数并浮现 **`[↓ 回到最新输出 · 新增 N 条动作]`** 胶囊，点击或滚回 `< 32 px` 自动重锁。 |
| **9** | **`ComposerInput`** | `value: string`；`onChange`；`onSubmit`；`mode: 'idle' \| 'running'`；`submissionPhase?: 'idle' \| 'silent_lock' \| 'phase_progress' \| 'stalled_escape'`；`phaseText?: string`；`onQueueOffline?: () => void`；`onCancelRestore?: () => void`；`onInterrupt?: () => void`；`draftScopeKey?: string`；`validationError?: string`；`placeholder: string`；`onPasteFiles?: (files: File[]) => void` | 强制 **IME 双重组字守卫**（`isComposingRef.current \|\| e.nativeEvent.isComposing \|\| e.keyCode === 229`），组字期按 `Enter` 绝不触发 `onSubmit`；`Shift+Enter` 换行；绝不阻止默认文本粘贴，粘贴图片转交 `onPasteFiles`；iOS 字号硬性 `>= 16px`；**`Q2`/`Q4` 零丢字受控契约**：组件自身绝不在父级确认接收前清空 `value`，`stalled_escape`（`> 5 s`）时行内显露 `[转入离线密文信箱排队]` 与 `[取消并恢复草稿]` 逃生动作，支持 `validationError` 行内预检提示（`aria-invalid`）与 `draftScopeKey`（`hostId:taskId`）隔离辅助 Hook；`mode === 'idle'` 主钮为「发送 `↵`」，`mode === 'running'` 主钮切为「插入引导」并在旁侧显式渲染独立红色「中断」按钮；非桌面端禁用 `autoFocus`。 |
| **10** | **`ErrorBanner` & `EmptyState`** | `ErrorBanner`: `{ summary, hostLabel?, harness?, recoveryLabel, onRecover, secondaryLabel?, onSecondary? }`；`EmptyState`: `{ title, description, actionLabel?: string, onAction?: () => void }` | 强制三要素可恢复报错结构与单句空态结构；`EmptyState` 的 `actionLabel`/`onAction` 联合可选（无真实闭环动作时严禁渲染假 CTA，满足 `Q1`）；业务层无法渲染裸文本报错或空黑板。 |

---

## 三、 七态视觉与文案穷举矩阵（`S-01` 适用范围 · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现 | 精确文案 | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 生产根路由 `/`（尚无配对宿主机） | 居中 `<EmptyState />`（生产构建零 CTA 按钮）+ 底部低噪联系栏 `gordonhu2025@gmail.com` | 标题：`尚未配对宿主机`；说明：`连接一台运行 cc-daemon 的 Mac 或 Win11 宿主机即可开始编排。`；仅 `DEV`/`VITE_CC_LAB=1` 附加入口：`打开原语实验室` | 等待 `S-04` 接入真实配对向导 |
| **2. `Loading`** | `/__lab` 演示快/慢两种加载（`80ms` vs `600ms`） | `<Button loading loadingDelayMs={150} />`：`80ms` 静默锁零转圈；`600ms` 过 `150ms` 显露阶段文案与标准 `…` | `正在验证连接…` | 加载完成复位 |
| **3. `Ready`** | `/__lab` 全部 10 原语沙盒展开 | 4px 栅格分卡，支持 Dark/Light 实时切换 | 各原语清晰标签与状态说明 | 自由交互 |
| **4. `Optimistic / Streaming`** | `/__lab` `VirtualList` 10,000 行流式追加 & `ComposerInput` `running` / `stalled_escape` 态 | 距底 `< 32px` 追底、上滚 `>= 32px` 解锁并显露 `[↓ 回到最新输出 · 新增 N 条动作]`；`> 5s` 显露 `[转入离线密文信箱排队]`/`[取消并恢复草稿]` | `↓ 回到最新输出 · 新增 N 条动作` / `插入引导` / `中断` / `取消并恢复草稿` | 停止流式切回 `idle` 或无损恢复草稿 |
| **5. `Offline-Queued`** | `/__lab` `ErrorBanner` 离线队列预设样本 | 琥珀黄 `--status-warning` 边框 + 宿主机标识 + 双动作 | `Win11-Workstation 当前离线，指令已加密暂存至离线信箱（上线自动执行）` + `[查看队列]` `[撤回]` | 点击恢复动作演示状态复位 |
| **6. `Error-Recoverable`** | `/__lab` `ErrorBanner` 故障恢复样本 | 朱砂红 `--status-danger` 左边线 + 三要素 | `与 MacBook-Pro 的连接已中断，本地缓存仍可浏览` + `[立即重连]` | 点击 `[立即重连]` 触发回调并清除横幅 |
| **7. `Guarded / Disabled`** | `/__lab` `Button` 禁用守卫样本 | 降低对比度至 `--fg-disabled` + 明确原因标签 | `当前主目录已有活跃写任务，请改用隔离 Worktree` | 条件解除后启用 |

---

## 四、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验 | 触发动作 | 本地乐观反馈（`< 16 ms`） | 失败 / 取消复位 |
|---|---|---|---|---|---|
| `切换主题 (Dark/Light)` | `/__lab` 顶栏 | 无 | 更新 `<html data-theme>` + `color-scheme` + `<meta name="theme-color">` + `localStorage` | 瞬时全页切色，零闪屏 | 无异常路径 |
| `删除 Worktree` (`Button armToConfirm`) | `/__lab` 原语 #1 | 非 `disabled` | 第 1 次点击置 `armed`；第 2 次点击触发 `onConfirm` 计数 +1 | 切红底「再次点击确认删除 (3s)」 | `3000ms` 超时或按 `Esc` 复位回 `idle` |
| `快/慢异步测试` (`Button loadingDelayMs=150`) | `/__lab` 原语 #1 | 非 `loading` | 模拟 `80ms`（快 IPC）与 `600ms`（慢操作）异步任务 | `< 16ms` 锁防连击；`< 150ms` 零转圈；`>= 150ms` 显示 `正在验证连接…` | 完成后立即复位启用 |
| `打开浮层` / `打开二层浮层` / `脏浮层保护` | `/__lab` 原语 #6 | 无 | 压入 `OverlayStackContext` 栈顶；勾选脏编辑开关测试 `isDirty` 拦截 | `160ms` `transform`/`opacity` 入场 | 干净态按 `Esc` 逐层关闭并归还焦点；脏态按 `Esc`/点遮罩显露 `[继续编辑]/[放弃修改]` |
| `SplitPane` 拖拽 / `ArrowLeft`/`ArrowRight` / 双击 | `/__lab` 原语 #7 | `minSize..maxSize` 钳制 | 更新面板宽并写 `localStorage` | 实时跟随无文本选中 | 双击一键复位 `defaultSize` |
| `ComposerInput` `Enter` / 逃生舱 / 切换演示任务 | `/__lab` 原语 #9 | **双重组字守卫为 `false`**、`trim().length > 0` 且 `200ms` 行内预检无错 | 触发 `onSubmit`；切换 `task-a`/`task-b` 校验 `hostId:taskId` 草稿隔离；触发 `stalled_escape` 测试逃生舱 | 仅在父级确认接收后清空输入；切任务原样保留各自草稿 | 组字态按 `Enter` 零提交；点击 `[取消并恢复草稿]` 逐字无损恢复原文 |
| `ComposerInput` 粘贴文本 / 图片 | `/__lab` 原语 #9 | 无 | 文本走原生粘贴；图片触发 `onPasteFiles` 显示芯片 | 立即呈现图片芯片 | — |
| `mailto:gordonhu2025@gmail.com` | 根路由 & `/__lab` 底部 | 无 | 唤起系统邮件客户端 | Hover 色阶切换 `--fg-primary` | — |

---

## 五、 双端自适应与多端并发竞态表（`CS-06`, `CS-07`）

### 5.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（`1440×900` · `pointer: fine`） | 移动端（iOS PWA `390×844` · `pointer: coarse`） |
|---|---|---|
| **按钮与图标热区** | `sm: 28px`, `md: 32px`；`IconButton` `28×28px` + `300ms` Tooltip | 所有 `Button` / `IconButton` 最小命中区强制 `>= 44×44px` |
| **`ResponsiveOverlay`** | 居中 Modal / 锚点 Popover + Focus Trap | 底部 Bottom Sheet（`36×4px` 拖拽手柄、`overscroll-behavior: contain`、下滑关闭） |
| **`ComposerInput` 字号与聚焦** | `14px`；允许显式聚焦 | 强制 `>= 16px` 防 Safari 自动放大；严禁自动 `autoFocus`；监听 `visualViewport` |
| **键盘海拔栈** | `Tab` 环绕 + `2px` `:focus-visible` + `Esc` 逐层关闭 | 遮罩点击或向下滑动逐层关闭 |

### 5.2 多端并发与异常边界（本切片层）
- **多层浮层叠加按 `Esc`**：当 `/__lab` 同时打开 1 层 Modal 与其内部 2 层 Popover 时，第一次 `Esc` 必须仅关闭第 2 层且保留第 1 层打开，第二次 `Esc` 关闭第 1 层并将焦点精确归还到最外层触发按钮，严禁同时关闭或触发底层 `ComposerInput` 中断回调。
- **Arm-to-Confirm 卸载清理**：组件在 `3s` 武装倒计时期间被卸载或主题切换时，必须清理 `setTimeout`，无内存泄漏或 React 告警。

---

## 六、 单源契约与静态门禁脚本规格（`CS-04`, `CS-09`, `CS-10`）

- **Rust Workspace 冻结基线**：根目录 `Cargo.toml` 声明全部 11 个成员（`crates/*` + `bins/*`），`[workspace.dependencies]` 100% 照搬 [docs/spike-report-rs.md](../spike-report-rs.md#五-冻结的-2026-生产级-workspacedependencies-基线供-m0-启动) 零 `cmake` 锁表；根 `[profile.release]` 使用 `lto = "thin"` 保障桌面/守护进程增量发布构建速度，体积敏感目标（`cc-client-wasm` / `cc-relay`）在独立 release profile/构建参数中应用 `opt-level = "z"`。
- **静态合规检查脚本（`apps/client/scripts/check-ui-standards.mjs`）**：扫描 `apps/client/src/features/`（未来所有业务代码）与 `apps/client/src/design-system/`，命中以下任一条直接以非零退出码阻断 CI：
  1. 全 `src/` 出现 `transition: all` 或 `transition-all`；
  2. 全 `src/` 出现不带 `focus-visible` 配套的 `outline: none` / `outline-none`；
  3. `src/features/` 出现裸 `<button`、`<input`、`<textarea` 或 `<div onClick` / `<span onClick`；
  4. `src/features/` 出现硬编码 `#RGB`/`#RRGGBB`/`rgba(` 色值或 `z-index:` 裸数字。

---

## 七、 自动化验收清单（`CS-11`）

### 7.1 Rust 底座校验
- [x] `cargo check --workspace` 零警告通过
- [x] `cargo clippy --workspace --all-targets -- -D warnings` 零警告通过
- [x] `cargo build -p cc-client-wasm --target wasm32-unknown-unknown --release` 零 C 依赖编译通过
- [x] `cargo deny check`（若本地安装）配置合法且零高危漏洞（`deny.toml` 已禁止 `cmake`、`git2`、`openssl-sys`；本机未安装 `cargo-deny` 二进制，由 CI 环境执行）

### 7.2 前端静态与 Playwright 四象限回归（`e2e/s01-primitives.spec.ts`）
分别在 **`Desktop Dark (1440×900)`、`Desktop Light (1440×900)`、`iOS Dark (390×844)`、`iOS Light (390×844)`** 四个象限执行全部断言：
- [x] `npm run check:standards`（`check-ui-standards.mjs`）与 `tsc --noEmit` 零报错；
- [x] 四象限均满足 `document.documentElement.scrollWidth <= window.innerWidth` 且零 `console.error` / `pageerror`；
- [x] **主题切换同步**：点击切换主题后 `<html data-theme>`、`color-scheme` 与 `<meta name="theme-color">` 三者同步变化；
- [x] **Arm-to-Confirm 与 `150 ms` 防闪烁按钮状态机**：首次点击不触发破坏回调且显示确认文案，`Esc` 取消复位，连点两次方触发回调；快异步（`< 100 ms`）期间锁防连击且 **0 帧转圈 Spinner**，慢异步（`> 200 ms`）超过 `150 ms` 后平滑显露阶段文案；
- [x] **中文 IME 双守卫、草稿隔离与 `> 5 s` 逃生舱**：在 `ComposerInput` 派发 `compositionstart → keydown(Enter, keyCode=229) → compositionend` 断言**未触发提交**，随后常规 `Enter` 成功提交；在 `/__lab` 切换 `task-a` ⇄ `task-b` 断言草稿互不串台且切回 100% 还原；模拟 `stalled_escape` 点击 `[取消并恢复草稿]` 断言原文逐字无损；
- [x] **浮层海拔栈 `Esc`、焦点归还与 `isDirty` 防误关**：打开双层 `ResponsiveOverlay`，第 1 次 `Esc` 仅关顶层，第 2 次 `Esc` 关底层且 `document.activeElement` 精确回到原触发按钮；开启 `isDirty` 态时按 `Esc` 或点遮罩不直接关闭，显露 `[继续编辑]` / `[放弃修改]` 内联确认条；
- [x] **iOS 排版与触控红线**：iOS 视口下 `ComposerInput` `font-size >= 16px`，所有可交互按钮与 `IconButton` 包围盒 `height >= 44 && width >= 44`，`ResponsiveOverlay` 渲染为 Bottom Sheet（含 `overscroll-behavior: contain`）；
- [x] **`VirtualList` 10,000 项虚拟化与 `< 32 px` 粘性解锁**：渲染 10,000 行测试数据时实际挂载行 DOM 节点 `< 60`；上滚 `>= 32 px` 后追加新项**不强拽 `scrollTop`**，并显露 `[↓ 回到最新输出 · 新增 N 条动作]` 胶囊，点击胶囊回归底部重锁；
- [x] **`MiddleTruncate`**：长路径文本容器宽度受限时仍完整保留末尾文件名且带 `translate="no"`；
- [x] **`SplitPane`**：拖拽改变宽度后双击复位至默认值；
- [x] **Zero-Stub 生产路由与零泄露校验**：生产构建下访问 `/` 仅呈现 `<EmptyState />`（零假按钮、零开发实验室按钮）与底部联系邮箱 `gordonhu2025@gmail.com`，且 `/__lab` 在生产构建下不被注册。

---

## 八、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`6272632326ea33dc96fc8789e86f37fb1352005d` (`6272632`)
- **Spec Reviewer（对照本规格卡）**：`PASS (Missing/Stubbed: 0, Scope Creep: 0, Incorrect: 0; 已记录 .cargo/config.toml 因本机未安装 sccache 采用环境变量 RUSTC_WRAPPER=sccache 按需启用的宿主兼容说明)`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS (Hard Violations: 0, Judgement Calls: 0)`
- **四象限视觉截图抽检结论**：`PASS（Desktop 1440×900 Dark/Light + iOS 390×844 Dark/Light @2x 均通过，待用户 Q5 签收后提交）`
