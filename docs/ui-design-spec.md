# CC-AGENT-RS 交互、排版与视觉设计系统规范（v1.0）

- **文档版本**：v1.0
- **锁定日期**：2026-12-21
- **状态**：`✅ 四大设计支柱已由用户拍板定稿`（`M0` 阶段须与协议契约同步落地，先建 `tokens.css` 与 `primitives/` 再写业务页面）
- **关联文档**：[adr-v2.md](adr-v2.md)（对应 `D2-03`、`D2-11`）｜ [research-plan.md](research-plan.md)

---

## 一、 设计哲学与四大质感红线

本规范面向 `apps/client` 同一套 React 19 + TypeScript 视图层，同时约束 **桌面端原生应用（Tauri v2：macOS / Windows 11）** 与 **移动端主屏幕 E2EE PWA（iOS Safari Standalone）**，彻底杜绝零散硬编码样式、中英混排错位、中文输入法误发送以及 PC/移动体验割裂。

### 1.1 已锁定的四大设计支柱
1. **精密工程暗色优先 + 浅色对等**：对标 Linear / Zed / Conductor 的工业级克制审美——低饱和高对比石板灰阶、`1px` 微透明发丝分割线、桌面端侧边栏原生毛玻璃材质（macOS Vibrancy / Win11 Mica）；全界面严禁装饰性渐变与高饱和色块，彩色严格保留给 **四大 Harness 身份标识、紧急审批、风险告警与代码 Diff 增删**。
2. **双端自适应信息密度**：桌面端（`@media (pointer: fine)`）采用紧凑高密度工作台尺度（`13.5px` 正文、`12px` 等宽代码、`28–32px` 控件高度），最大化同屏代码与上下文；移动端（iOS 主屏幕 PWA）自动切换触控舒适密度（`15px` 正文、输入控件强制 `>= 16px` 根治 Safari 聚焦自动缩放、一切可点击热区 `>= 44×44px`）。
3. **结构化无气泡工程流**：废除 IM 聊天气泡；思考过程与连续低风险只读工具调用自动折叠为单行微胶囊摘要，将 90% 的视觉权重留给 **核心结论、高对比待审批卡片、跨执行器交接里程碑与代码 Diff**。
4. **双端原生分治交互**：桌面端全键盘驱动（`Cmd/Ctrl+K` 命令面板、三栏焦点循环、就地 Popover、`Esc` 栈式退出）；移动端拇指区优先（底部导航栏、底部抽屉 Bottom Sheet 替代居中弹窗、大热区快捷审批、零 `hover-only` 隐藏按钮）。

### 1.2 四条质感硬红线
- **红线 1（低噪高信）**：用 `1px` 发丝边框与四级表面明度阶梯表达层级，拒绝厚重卡片外阴影与嵌套盒中盒。
- **红线 2（瞬时确定性反馈）**：任何用户点击、按键与切线程必须在 `< 16 ms` 内给出本地乐观视觉响应（已缓存内容 `< 2 ms` 直出，零白屏、零全屏阻塞转圈）。
- **红线 3（Token 唯一真理）**：业务组件源码中严禁出现硬编码 Hex/RGB 色值、任意魔法像素间距、裸写 `z-index` 或 `transition: all`，100% 消费三层 CSS Token 与受控基础原语。
- **红线 4（零回退无障碍与防呆）**：中文 IME 组字绝不误发、键盘焦点环绝不丢失、iOS 安全区与软键盘绝不遮挡输入栏、破坏性操作绝不一键静默执行。

---

## 二、 三层设计 Token 架构与色彩/材质体系

采用严格的 **三层 Token 分离架构**，确保暗/浅双主题与桌面/移动双态无痛切换：

```text
Layer 1: Primitive Tokens   (--slate-950, --indigo-500, --space-2 ...)   # 原始色板与尺度，严禁业务组件直接引用
Layer 2: Semantic Tokens    (--bg-surface, --fg-primary, --border-hairline) # 暗/浅主题在此层一次性映射切换
Layer 3: Component Tokens   (--composer-bg, --approval-danger-border)     # 仅用于高频复杂组件的局部语义绑定
```

### 2.1 表面、文本、边框与语义色标准表（`tokens.css` 唯一真源）

| Token 分组 | Semantic Token | Dark 主题（默认首选） | Light 主题（对等精调） | 使用场景与对比度门禁 |
|---|---|---|---|---|
| **光学表面（4 级）** | `--bg-app` | `#090A0C` | `#F7F8FA` | 应用最底层画布、标题栏底层与极深槽位 |
| **光学表面（4 级）** | `--bg-sidebar` | 桌面 Tauri：`rgba(13, 15, 18, 0.72)` 叠加 OS Vibrancy；降级/PWA：`#0D0F12` | 桌面 Tauri：`rgba(240, 242, 245, 0.76)` 叠加 OS Vibrancy；降级/PWA：`#F0F2F5` | 左栏宿主机/项目导航树（仅侧栏使用半透明毛玻璃，主阅读/代码区保持 100% 不透明以保清晰度） |
| **光学表面（4 级）** | `--bg-surface` | `#0F1115` | `#FFFFFF` | 中栏会话时间线、右栏 Diff / 终端工作区 |
| **光学表面（4 级）** | `--bg-elevated` | `#161920` | `#FFFFFF`（叠加微边框 + 轻投影） | 命令面板 `Cmd+K`、Popover、Bottom Sheet、待审批卡片、悬浮提示 |
| **交互态微底** | `--bg-hover` | `rgba(255, 255, 255, 0.04)` | `rgba(15, 23, 42, 0.04)` | 列表项/按钮鼠标悬停底色 |
| **交互态微底** | `--bg-active` | `rgba(255, 255, 255, 0.07)` | `rgba(15, 23, 42, 0.07)` | 当前选中线程、按下态、折叠胶囊激活底色 |
| **文本对比阶梯** | `--fg-primary` | `#ECEEF2` | `#111318` | 正文、标题、核心命令（对比度 `>= 12:1`，超越 WCAG AAA） |
| **文本对比阶梯** | `--fg-secondary` | `#9BA1AE` | `#4B5262` | 展开后的思考内容、文件摘要、次级描述（对比度 `>= 5.5:1`，满足 WCAG AA） |
| **文本对比阶梯** | `--fg-muted` | `#68707E` | `#7A8292` | 时间戳、折叠工具胶囊、快捷键提示（仅作辅助元信息） |
| **文本对比阶梯** | `--fg-disabled` | `#454B57` | `#B0B7C3` | 禁用控件与不可交互占位 |
| **发丝线与焦点** | `--border-hairline` | `rgba(255, 255, 255, 0.07)` | `rgba(15, 23, 42, 0.08)` | 三栏分割线、卡片边界、表格行线（固定 `1px`） |
| **发丝线与焦点** | `--border-strong` | `rgba(255, 255, 255, 0.14)` | `rgba(15, 23, 42, 0.16)` | 聚焦输入框边框、悬浮审批卡强调边框 |
| **发丝线与焦点** | `--ring-focus` | `0 0 0 2px #5E6AD2` | `0 0 0 2px #4F5BD5` | `:focus-visible` 唯一键盘焦点环（严禁无替代方案的 `outline: none`） |
| **功能语义色** | `--accent-primary` | `#5E6AD2` | `#4F5BD5` | 主操作按钮、激活态指示条、焦点环 |
| **功能语义色** | `--status-success` | `#22A06B` | `#15803D` | Verify Gate 通过、连接健康、Diff 新增行高亮基底（`10%` 透明） |
| **功能语义色** | `--status-warning` | `#E09112` | `#B45309` | 额度 `>= 80%` 预警、中危审批、断网离线排队态 |
| **功能语义色** | `--status-danger` | `#E5484D` | `#DC2626` | 高危命令拦截、限流耗尽、错误告警、中断按钮、Diff 删除行基底（`10%` 透明） |
| **功能语义色** | `--status-running` | `#3B82F6` | `#2563EB` | Agent 运行中微脉冲点、思考流式进行中指示 |

### 2.2 四大 Harness 专属语义识别色（克制使用规范）

> **使用边界**：Harness 颜色仅用于 **`6px` 圆形状态点、`1px` 细徽标边框、交接分界线图标与 `10%` 透明微底色**，绝不允许整块按钮或大卡片铺满彩色。

| 执行器 | Semantic Token | Dark 主题色值 | Light 主题色值 | 胶囊短标 |
|---|---|---|---|---|
| **Codex** | `--harness-codex` | `#10B981`（翡翠绿） | `#059669` | `Codex` |
| **Claude Code** | `--harness-claude` | `#E07A47`（陶土橙） | `#C85A28` | `Claude` |
| **Factory Droid** | `--harness-droid` | `#A855F7`（电光紫） | `#7E22CE` | `Droid` |
| **Antigravity** | `--harness-agy` | `#38BDF8`（晴空青） | `#0284C7` | `AGY` |

### 2.3 主题与原生环境同步铁律
- 切换暗/浅主题时必须同步更新 `<html data-theme="dark|light">`、CSS `color-scheme: dark | light` 以及 `<meta name="theme-color" content="...">`（使 iOS 顶部状态栏与系统原生滚动条无缝融合）。
- 针对 Windows 暗色模式下的原生 `<select>` / `<option>`，显式声明 `background-color: var(--bg-elevated); color: var(--fg-primary);`，杜绝白底白字故障。

---

## 三、 中英代码混排精密排版规范（CJK + Latin + Monospace）

### 3.1 双字体栈标准
- **界面与正文无衬线栈（`--font-sans`）**：
  ```css
  --font-sans: 'Inter Variable', 'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text',
    'PingFang SC', 'Hiragino Sans GB', 'Microsoft YaHei UI', sans-serif;
  ```
  启用 `font-feature-settings: 'cv01' 1, 'ss03' 1;`，优化拉丁字母数字（`1/l/I`、`0/O`）与几何清晰度；中文自动回落至平台最高清原生黑体（macOS/iOS 苹方、Windows 微软雅黑 UI），零额外数十 MB 中文字体网络包。
- **代码、Diff、终端与元数据等宽栈（`--font-mono`）**：
  ```css
  --font-mono: 'JetBrains Mono', 'SF Mono', 'Cascadia Mono', 'Menlo', 'Consolas',
    'PingFang SC', monospace;
  ```
  默认设置 `font-variant-ligatures: none;`（确保 Diff 评审时 `!==`、`===`、`=>`、`->` 逐字符精准可读，避免连字误判；设置页允许用户按偏好手动开启）。

### 3.2 双端自适应字阶、行高与控件尺寸矩阵

| 语义层级 Token | 桌面紧凑态（`pointer: fine`） | 移动触控态（iOS PWA） | 字重 | 字距 | 典型用途 |
|---|---|---|---|---|---|
| `--text-title-lg` | `18px / 1.30` | `19px / 1.30` | `600` | `-0.015em` | 模态框/页面主标题、空状态主标题 |
| `--text-title-panel` | `14px / 1.35` | `15px / 1.35` | `600` | `-0.01em` | 面板顶栏标题、审批卡片标题、任务标题 |
| `--text-body` | `13.5px / 1.55` | `15px / 1.60` | `400` | `0` | Agent Markdown 正文、规划描述、审查意见 |
| `--text-composer` | `14px / 1.50` | **`16px / 1.50`（硬性红线）** | `400` | `0` | **消息输入框与搜索框（移动端 `>= 16px` 彻底禁止 iOS Safari 聚焦自动放大视口）** |
| `--text-body-sm` | `12.5px / 1.45` | `13.5px / 1.45` | `400` | `0` | 侧栏线程项、次级摘要、展开的思考正文 |
| `--text-label` | `12px / 1.35` | `13px / 1.35` | `500` | `+0.01em` | 表单标签、状态胶囊、表格列头、分段切换 |
| `--text-caption` | `11px / 1.30` | `12px / 1.30` | `400` | `+0.015em` | 时间戳、工具批次计数、快捷键 `Kbd` 提示 |
| `--text-mono` | `12px / 1.50` | `12.5px / 1.50` | `400` | `0` | 代码块、Unified/Split Diff、`xterm.js`、命令预览、Git SHA |
| `--control-h-sm` | `28px` | **`44px`（热区兜底）** | — | — | 工具栏微按钮、列表行快捷按钮 |
| `--control-h-md` | `32px` | **`44px`–`48px`** | — | — | 标准按钮、表单输入框、审批主操作按钮 |

### 3.3 中英数与代码混排五条硬性细则
1. **动态数字强制等宽（`tabular-nums`）**：凡出现额度百分比（`84.2%`）、实时 TPS、Token 统计、运行秒表（`01:24`）、Diff `+/-` 行数、页码与序号列，必须附加 `font-variant-numeric: tabular-nums;`，杜绝高频流式刷新时数字左右抖动。
2. **断行美学与标准标点**：主标题使用 `text-wrap: balance;`，长说明段落使用 `text-wrap: pretty;`；加载态与截断统一使用标准省略号 `…`（如 `正在恢复会话…`），严禁三个英文句点 `...`；数值与单位、修饰键与键帽间保留不换行间隔（如 `12 MB`、`⌘ K`）。
3. **长路径中间省略与 Flex 防撑破**：所有包含可变文本的 Flex/Grid 子容器强制附加 `min-w-0`；文件路径与长分支名采用 **「保留首段 + `…` + 末尾文件名」的中间截断组件**（如 `crates/cc-adapters/…/worktree.rs`），绝不允许用普通 `text-overflow: ellipsis` 把最关键的文件名切掉；代码标识符、分支名、品牌/模型名标注 `translate="no"` 防止浏览器自动翻译破坏原文。
4. **内联代码胶囊视觉对齐**：正文中的内联 `` `code` `` 统一字号 `0.9em`、`padding: 1px 5px`、`border-radius: var(--radius-xs)`、`background: var(--bg-active)`、`border: 1px solid var(--border-hairline)`，保持与中文字形垂直中心光学对齐且不撑裂行距。
5. **本地化格式**：所有日期、相对时间与千分位数字统一通过 `Intl.DateTimeFormat` / `Intl.NumberFormat` 输出，禁止手拼硬编码日期字符串。

---

## 四、 4px 空间栅格、圆角海拔与双端布局骨架

### 4.1 空间、圆角与全局 `z-index` 海拔契约
- **4px 基准空间 Token**：`--space-0-5: 2px`（仅限微胶囊/Kbd 极窄内衬），其余一律落入 `4 / 8 / 12 / 16 / 20 / 24 / 32px`（`--space-1` ~ `--space-8`）。
- **克制工程圆角 Token**：
  - `--radius-xs: 4px`（Kbd 键帽、内联代码、微徽标）
  - `--radius-sm: 6px`（标准按钮、输入框、下拉菜单项）
  - `--radius-md: 8px`（审批卡片、工具展开卡、内嵌代码容器）
  - `--radius-lg: 12px`（桌面 Modal、命令面板 `Cmd+K`、移动 Bottom Sheet 顶部圆角）
  - `--radius-pill: 9999px`（仅限状态点与极窄状态胶囊）
- **全局 `z-index` 图层海拔表（严禁随意写 `z-9999`）**：

| 图层 Token | 数值 | 对应组件 |
|---|---|---|
| `--z-base` | `0` | 普通文档流与三栏主内容 |
| `--z-sticky` | `10` | 吸顶面板头、Diff 文件吸顶头、日期分组吸顶条 |
| `--z-sash` | `20` | 桌面可拖拽分栏分割线（Split Sash） |
| `--z-hud` | `30` | Goal Mode 2.0 顶栏 HUD、Composer 悬浮待审批提醒条、移动底部导航栏 |
| `--z-popover` | `40` | 下拉菜单、模型/额度浮层、`@` / `/` 补全列表、Tooltip |
| `--z-overlay` | `50` | 桌面居中 Modal、移动端 Bottom Sheet、窄屏侧滑抽屉 |
| `--z-palette` | `60` | `Cmd/Ctrl+K` 全局命令与快速跳转面板 |
| `--z-critical` | `70` | 紧急安全告警 Toast、连接吊销或不可恢复阻断提示 |

### 4.2 桌面端（Tauri v2 macOS & Windows 11）三栏精密工作台骨架

```mermaid
flowchart TB
    Titlebar["38px 沉浸式标题栏 (macOS 左侧 76px 红绿灯安全区 | 全局 Cmd+K 触发 | 多主机在线指示 | 右栏切换)"]
    subgraph Body["主工作区 (calc(100vh - 38px), 1px 发丝线分割)"]
        direction LR
        Left["左栏: 240px (200-320px 可调, Cmd+B 折叠)\nOS Vibrancy 半透明材质\n收件箱角标 / 多主机项目树 / 活跃与外部会话"]
        Center["中栏: flex 1 (min 480px)\nGoal 2.0 32px 吸顶 HUD\n结构化无气泡会话流 (正文最大行宽 860px)\n待审批悬浮条 + Composer (IME 防呆)"]
        Right["右栏: 380px (320-640px 可调, Cmd+\\ 折叠)\n上下文检查器: Worktree Diff / 行内评论 / xterm.js PTY / 5 角色 DAG / 设计稿画廊"]
    end
    Titlebar --> Body
```

- **沉浸式标题栏铁律（`38px` 固定高度）**：
  - macOS 配置 `titleBarStyle: "Transparent"`，左侧预留 `76px` 红绿灯安全内距；Windows 11 右侧预留 `138px` 原生最小化/最大化/关闭按钮区；
  - 标题栏空白背景标注 `-webkit-app-region: drag`（并支持双击最大化/还原），内部所有按钮、搜索槽、主机切换胶囊必须显式标注 `-webkit-app-region: no-drag`。
- **分割拖拽条（Split Sash）**：视觉宽度恒定 `1px`（`var(--border-hairline)`），鼠标捕获热区向两侧各外扩 `3px`（总 `7px` 易抓握）；悬停 `150ms` 后高亮为 `var(--accent-primary)`；拖拽期间全局禁用文本选中并锁定 `col-resize` 光标；双击分割条一键复原默认列宽并持久化至本地配置。
- **自适应退化阈值**：窗口宽度 `< 1100px` 时，右栏自动切换为右侧滑入抽屉（`--z-overlay`），保证中栏正文永不低于 `480px` 最小舒适宽；Diff 全屏审阅模式一键释放正文 `860px` 限制至 `100%` 满宽。
- **左栏低噪底栏与联系入口**：左栏最底部（额度/遥测卡正下方，以 `1px` `--border-hairline` 分割）常驻单行低噪元数据底栏，展示版本号与维护者联系邮箱 `gordonhu2025@gmail.com`（`10.5–11px` `--font-mono`、`translate="no"`、点击支持 `mailto:` 与一键复制），同时在 `Cmd+K` 命令面板底栏提供直达反馈入口，不侵占主编码区视觉焦点。

### 4.3 移动端（iOS 主屏幕 Standalone PWA）单栈拇指区骨架
- **视口与安全区铁律**：
  - `index.html` 固定 `<meta name="viewport" content="width=device-width, initial-scale=1.0, viewport-fit=cover">`（**绝对禁止 `user-scalable=no` 或 `maximum-scale=1`**，靠 `16px` 输入字号防 Safari 聚焦放大，完整保留无障碍缩放）。
  - 顶栏设置 `padding-top: max(8px, env(safe-area-inset-top))` 避让灵动岛/刘海；底栏设置 `padding-bottom: max(8px, env(safe-area-inset-bottom))` 避让 Home Indicator，并设定最小实色背景兜底防御 WebKit 冷启动首帧 `safe-area` 为 `0px` 的闪烁怪癖。
- **单栈信息架构与底部四大拇指入口**：
  - 废除三栏并排，根视图底部常驻 `56px + safe-area-bottom` 拇指导航栏：**① 收件箱（高亮待审批/计划确认计数角标）｜ ② 会话（活跃与跨机最近线程）｜ ③ 看板与主机（7 列状态过滤与 Win11/Mac 在线态）｜ ④ 额度与设置**。
  - 进入任务详情页后自动隐藏根底栏，顶部以紧凑分段胶囊零刷新切换 **「会话流 / Diff 审阅 / 终端 / 计划与团队」**，将全部垂直空间让给内容与底部贴合软键盘的 Composer。

---

## 五、 核心业务组件视觉与交互契约

### 5.1 结构化无气泡会话流（Timeline Engineering Stream）
1. **用户指令锚点块**：取消 IM 右侧气泡，采用全宽（最大 `860px`）左侧 `2px` 强调竖线 + 极浅表面背景锚点，右上角以 `caption` 紧凑标明目标宿主机别名、Harness/模型短标与发送时间，下方横向排布 `@文件` / 附件图片微芯片。
2. **思考过程块（Thinking Block）**：
   - *流式进行中*：呈现单行微脉冲青蓝状态点 + 动态截断滚动的最新思考末行预览 + `tabular-nums` 实时秒表；
   - *思考落定后*：自动平滑折叠为单行低噪微胶囊（`思考了 6.4s · 42 行 ▸`），点击原地展开（左侧 `2px` 灰阶细线引导，`--fg-secondary` 字色），不干扰主回答阅读动线。
3. **工具调用智能归并胶囊（Tool Batch Pill）**：
   - 连续出现的低风险只读操作（`read_file`、`grep`、`glob`、`list_dir`、`git status`）自动归并为单行横向紧凑摘要（如 `查阅了 5 个文件 · 搜索 2 次 ▸`），点击展开逐条明细；
   - **文件修改（Edit/Write）** 独立成行：展示中间截断文件路径 + 等宽绿红行数微徽标（`+18 / -4`），点击直接定位右栏（移动端跳 Diff 分段）对应文件与变更行；
   - **命令执行（Run Command）** 独立成行：展示退出码圆点（绿 `0` / 红非零）、单行截断命令与耗时，默认折叠长输出，点击按需拉取/订阅完整滚动输出窗。
4. **跨 Harness 交接分界线（Handoff Milestone Divider）**：跨执行器热切或安全点切回时，在时间线插入一条全宽居中分界横线：
   `[Claude · Opus 5.5 (额度 84%)] ── /handoff 已交接 ──▶ [AGY · Opus 5.5 High]`
   点击可原地展开本次交接注入的 `handoff.md` 摘要、工作区快照状态以及跨跳继承的 MCP/Skill 清单。

### 5.2 权限审批与计划确认卡（“3 秒决策” 规范）
- **三处联动可达**：① 会话流内原位锚定；② 当用户向上翻看历史时，Composer 正上方自动吸顶一条高对比紧凑待办横幅（点击直跳或原地决策）；③ 桌面系统托盘角标 / 移动端收件箱红点同步更新。
- **卡片三要素固定结构**：
  1. **顶栏身份与风险**：左侧 `3px` 风险语义竖边（中危琥珀黄 / 高危朱砂红）+ 执行宿主机 + 相对路径 + 风险说明标签；
  2. **主体高亮命令/参数区**：等宽代码块完整呈现待审批命令（含高危关键词高亮）；若适配器支持（如 Claude `updatedInput`），提供内联「编辑参数」开关；
  3. **防误触操作栏**：桌面端右对齐明确标示快捷键（`Esc 拒绝并附言` ｜ `⌥↵ 本会话信任` ｜ `⌘↵ 允许本次`）；移动端底部并排两个 `>= 48px` 高大按钮（**拒绝居左、放行居右**，避免单手操作误点高危放行）。

### 5.3 Goal Mode 2.0 棘轮 HUD
- 启用 Goal Mode 2.0 的任务在会话顶栏固定展示一条 `32px` 紧凑状态条（`--z-hud`）：
  `● Goal 2.0 · AC 5/7 已锁定 · 第 3/10 轮 · 上下文 62%/75% · Verify 通过 ▾`
- 上下文占比以微型 `4px` 进度条可视化（达到轮转阈值前变琥珀黄），点击展开只读/可编辑的 AC 验收清单、锁定棘轮标志与最近 Verify Gate 日志。

### 5.4 输入框（Composer）与中文输入法（IME）防呆铁律
- **双重组字守卫（强制实现，写进单测与 E2E）**：
  - 组件同时维护 `isComposingRef`（响应 `onCompositionStart` / `onCompositionEnd`）并在 `onKeyDown` 中联合检查 `isComposingRef.current || e.nativeEvent.isComposing || e.keyCode === 229`；
  - 组字期间按下 `Enter` 仅完成候选词上屏，**100% 禁止触发提交或换行误操作**。
- **表单友好性**：严禁对 `onPaste` 调用 `preventDefault()` 阻断粘贴（支持直接粘贴截图/多行代码并自动转为附件芯片）；非认证类输入框声明 `autocomplete="off"`，命令/路径类输入关闭拼写检查 `spellCheck={false}`。
- **实时草稿防丢**：按 `(host_id, task_id)` 键防抖持久化未发送文本、挂载附件与临时切换的模型选项，切换线程或关闭重开零丢失。
- **运行态双模显式切换**：Agent 空闲时主按钮为「发送（`↵`）」；Agent 运行中主按钮明确切换为「插入引导（Steer）」并在旁侧独立放置红色「中断（Interrupt）」按钮，消除语义含糊。

---

## 六、 双端分治交互规范：桌面全键盘 vs 移动拇指区

### 6.1 桌面端标准快捷键契约（macOS `⌘` / Windows `Ctrl` 自动映射）

| 快捷键 | 行为 | 作用域与细节 |
|---|---|---|
| `⌘/Ctrl + K` | 打开全局命令与快速跳转面板 | 毫秒级模糊检索项目、跨机任务、外部会话、常用动作与页面；`↑/↓` 选择、`↵` 直达、`Esc` 瞬时关闭 |
| `⌘/Ctrl + N` | 新建任务 / 快速派单 | 优先在当前选中宿主机与项目下唤起，支持一键套用团队模板 |
| `⌘/Ctrl + B` | 折叠 / 展开左侧导航栏 | 专注阅读/审查代码模式 |
| `⌘/Ctrl + \` | 折叠 / 展开右侧检查器栏 | 快速开关 Diff / 终端 / 监督者面板 |
| `F6`（或 `Ctrl + Tab`） | 左栏 → 中栏 → 右栏焦点环循环 | 配合 `:focus-visible` 清晰标示当前所在区域 |
| `Alt + 1..9` | 快速切换最近活跃会话 | 零鼠标介入在多并行 Agent 间瞬切 |
| `⌘/Ctrl + ↵` | 放行当前待审批 / 发送多行消息 | 审批焦点态优先确认审批，输入态提交消息 |
| `Esc` | **严格按图层海拔栈顶逐层关闭** | 关闭顺序：`Tooltip/Popover → Modal/Command Palette → 搜索过滤`；**严禁在关闭浮层时误触中断后台运行中的 Agent** |

- 所有纯图标按钮必须具备 `aria-label` 与延迟 `300 ms` 出现的 Tooltip（内嵌等宽 `Kbd` 快捷键提示胶囊）。
- 仅桌面端在合理场景下使用 `autoFocus`（如打开 `Cmd+K` 或新建任务标题栏）；**移动端一律禁止自动 `autoFocus`** 防止意外弹出软键盘遮挡半屏内容。

### 6.2 移动端（iOS PWA）触控、Bottom Sheet 与虚拟键盘契约
1. **触控热区与零悬停依赖**：一切按钮、列表操作、分段标签最小命中盒 `>= 44×44px`（小图标通过透明内边距扩展点击区）；全局交互元素声明 `touch-action: manipulation;` 消除双击缩放延迟；设置克制的 `-webkit-tap-highlight-color: rgba(94, 106, 210, 0.14);`；**严禁设计“仅鼠标 `hover` 才浮现”的操作按钮**，移动端所有次级操作通过常驻 `⋯` 按钮或带显式点击兜底的滑动菜单触达。
2. **Bottom Sheet 全面替代居中 Modal**：在移动端（`< 768px` 或 coarse pointer），模型/Harness 切换器、项目筛选器、任务设置、PR 创建表单、二次确认框一律切换为自底部弹起的 **Bottom Sheet**（顶部 `36×4px` 居中拖拽手柄、容器强制 `overscroll-behavior: contain` 杜绝背景列表穿透滚动、支持下滑或轻点半透明遮罩关闭）。
3. **iOS 虚拟键盘 `visualViewport` 贴合机制**：通过统一 Hook 监听 `window.visualViewport` 的 `resize` 与 `scroll` 事件，动态计算软键盘遮挡高度并贴合调整底部 Composer 与会话流可视容器高度，彻底消灭 iOS Safari 软键盘弹出时顶部标题栏被顶出屏幕或出现双层滚动条的顽疾。
4. **桌面 vs 移动橡皮筋回弹区分**：仅在 `@media (pointer: fine)`（桌面端）对 `html` 设置 `overscroll-behavior: none` 锁定原生窗口稳固感；移动端保留局部容器的顺滑回弹且在抽屉内用 `contain` 阻断链式滚动。

---

## 七、 微动效、虚拟滚动与 60/120fps 性能预算

### 7.1 动效硬性规则
- **仅动画化合成器属性**：所有 CSS 过渡与关键帧动画**仅允许操作 `transform` 与 `opacity`**（严禁动画化 `width`、`height`、`top`、`margin`、`padding`）；**全仓库禁止编写 `transition: all`**，必须显式枚举过渡属性（如 `transition: opacity 120ms ease, transform 160ms cubic-bezier(0.16, 1, 0.3, 1)`）。
- **标准时长与缓动曲线**：
  - 按钮按压 / 列表悬停：`100–120 ms`，`ease-out`
  - 浮层 / Popover / 底部抽屉入场：`160–200 ms`，`cubic-bezier(0.16, 1, 0.3, 1)`（快启稳落，干净利落无弹跳拖沓感）
  - 命令面板 `Cmd+K` 关闭：`0–80 ms`（瞬间让路）
- **减弱动态效果合规**：全局监听 `@media (prefers-reduced-motion: reduce)`，强制禁用位移动画、思考流脉冲与呼吸循环，仅保留瞬时透明度切换。

### 7.2 满帧渲染与计算卸载红线
- **强制虚拟化**：凡可能超过 `50` 项的滚动列表（会话时间线、万行 Diff、文件树、外部历史列表、命令面板检索结果）**必须使用虚拟滚动引擎**，严禁对大数组直接 `.map()` 全量挂载 DOM。
- **渲染期零同步回流**：React 渲染函数与高频 `ipc::Channel` 回调中禁止交替读写布局属性（`getBoundingClientRect` / `scrollHeight` / `offsetWidth`），所有滚动吸附判断通过 `IntersectionObserver` 或合批 `requestAnimationFrame` 完成。
- **零主线程重计算**：大体积 JSONL 解析脱敏、Diff 行/词对比与语法高亮 Token 化 100% 在桌面 `cc-client-core`（Rust 线程池）或移动 `cc-client-wasm`（Web Worker）中算完，前端只渲染轻量结构化行 DTO；图片必须显式提供 `width` / `height` 或 `aspect-ratio` 防止版面跳动（CLS），桌面经 `cc-asset://` 流式直出、折叠以下图片启用 `loading="lazy"`。

---

## 八、 文案语调、空状态、破坏性操作与可恢复报错规范

- **明确动宾按钮文案**：所有主/次按钮必须清晰说明动作与对象（如 `批准并执行`、`切换至 Antigravity`、`创建并推送 PR`、`撤销离线指令`），禁止泛用模糊的 `确定` / `继续` / `提交`。
- **破坏性操作防呆**：删除 Worktree、吊销宿主机授权、回滚 Checkpoint、清空历史缓存等不可逆操作，必须使用 **内联二次武装确认（Arm-to-Confirm，首次点击变为「再次点击确认删除」，3 秒超时复位）** 或明确列出受影响分支/文件清单的确认抽屉/弹窗。
- **空状态规范**：空列表、首次安装无配对主机、检索无命中均须提供精炼的一句现状说明 + 单个高价值引导动作（如 `尚未配对宿主机` + `[扫码或输入配对码]`），绝不允许呈现空白白板或孤立表头。
- **可恢复报错横幅三要素**：任何网络中断、CLI 异常或权限拒绝提示必须包含：**① 人话故障摘要 + ② 涉及宿主机/执行器标识 + ③ 下一步一键动作**（示例：`Win11-Workstation 当前离线，指令已加密暂存至离线信箱（上线自动执行） [查看队列] [撤回]`），严禁直接裸抛原始异常堆栈。
- **低噪关于与联系反馈底栏（Quiet Contact & Feedback Footer）**：桌面端统一锚定在左栏底部微底栏及 `Cmd+K` 面板底栏；移动端 iOS PWA 统一收口于根底栏 **「额度与设置 → 关于与反馈」** 底部区（`>= 44px` 触控热区，支持一键复制或唤起邮件客户端），固定展示联系邮箱 `gordonhu2025@gmail.com`（`--font-mono`，`translate="no"`，遵守低噪高信原则）。

---

## 九、 前端工程落地结构与 CI 自动化合规门禁

### 9.1 `apps/client` 设计系统模块分层（`M0` 先行落地）

```text
apps/client/src/
├── design-system/
│   ├── tokens.css              # 三层 CSS 变量唯一真源（Dark/Light + Desktop/Mobile 密度自适应）
│   ├── reset.css               # 字体渲染、tabular-nums 工具类、prefers-reduced-motion、safe-area 基础规则
│   └── primitives/             # 唯一受控基础原语库（业务模块严禁私造裸按钮/裸弹窗）
│       ├── Button.tsx          # 含 desktop/mobile 最小热区保障与加载态省略号
│       ├── IconButton.tsx      # 强制要求 aria-label 与桌面 Tooltip+Kbd 提示
│       ├── Badge.tsx           # 状态徽标、Harness 识别徽标与 tabular-nums 计数器
│       ├── Kbd.tsx             # 自动按 OS 渲染 ⌘/Ctrl 键帽胶囊
│       ├── MiddleTruncate.tsx  # 文件路径与长分支名中间省略组件
│       ├── ResponsiveOverlay.tsx # 桌面渲染 Modal/Popover、移动自动渲染 BottomSheet（含 overscroll-behavior）
│       ├── SplitPane.tsx       # 1px 视觉 + 7px 热区 + 双击复位分栏器
│       └── VirtualList.tsx     # 统一虚拟滚动封装
└── features/                   # 业务功能域（仅组合 primitives/ 与 ClientBridge）
```

### 9.2 自动化 UI 规范门禁（CI 阻断级检查）
为防止后续多 Agent 并行迭代时破坏排版与交互一致性，在 `apps/client` CI 中强制启用两道自动化守门员：

1. **静态代码与样式 Lint 门禁**：
   - 禁止业务目录出现 `transition: all` / `transition-all`；
   - 禁止出现不带 `focus-visible` 替代环的 `outline-none` / `outline: none`；
   - 禁止业务组件直接硬编码非 Token 的 `#RGB`/`#RRGGBB` 色值；
   - 禁止给 `<div>` / `<span>` 绑定 `onClick` 替代原生 `<button>` / `<a>`；
   - 强制所有 `IconButton` 传入 `aria-label`。
2. **Playwright 双视口交互回归断言（桌面 `1440×900` + iOS `390×844`）**：
   - **IME 组字防误发回归**：模拟 `compositionstart → Enter → compositionend` 断言消息未发送；
   - **iOS 排版与触控回归**：断言主输入框 `font-size >= 16px`、底部操作按钮与审批按钮包围盒 `height >= 44px && width >= 44px`、暗/浅双主题均无意外水平滚动条（`scrollWidth <= clientWidth`）；
   - **键盘栈式退出回归**：验证 `Cmd+K` 打开与 `Esc` 逐层关闭不触发后台任务中断。
