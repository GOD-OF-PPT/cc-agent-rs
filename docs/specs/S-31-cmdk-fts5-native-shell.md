# 微切片规格卡：`S-31 · ⌘/Ctrl+K 全局命令与异步 FTS5 trigram (< 10 ms) 检索面板 + 桌面原生 Vibrancy / 系统托盘角标与悬浮审批窗`

- **切片编号**：`S-31`
- **覆盖主流场景（`UC`）**：`UC-16`（在任意视图按下 `⌘/Ctrl+K` 唤醒全局命令与异步 FTS5 `trigram` 毫秒级检索面板，桌面端本地检索 10 万条跨机历史 `< 10 ms`、iOS PWA 在线合并本地热缓存 + 宿主机 FTS5 全量检索、离线检索本机热缓存并淡色标注；同时交付桌面端原生质感精修——侧栏 OS Vibrancy/Mica 半透明材质、系统托盘实时待办角标状态同步与全局快捷键悬浮审批窗，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)、[docs/functional-details-spec.md](../functional-details-spec.md) `FD-1` §1.1 & §1.3 及 [docs/ui-design-spec.md](../ui-design-spec.md) §2.1 & §4）
- **受控功能边界（Non-Goals 红线）**：`B-01`, `SR-04`, `CS-02`, `CS-10`（**严禁向 `event_log` 或 `replica_events` 挂载任何同步 `AFTER INSERT` FTS5 触发器**——100% 沿用 `S-03` 异步 `FtsIndexerWorker` 批量追平，确保高吞吐写流 `SQLITE_BUSY == 0`；仅左栏使用 OS Vibrancy/Mica 半透明材质，主阅读/代码/Diff 区必须保持 `100%` 不透明以保证高对比可读性；`Cmd+K` 严禁做成代码文件自由编辑器；本切片严禁提前渲染 `S-32` iOS `str0m` 局域网直连指示与 Face ID 门禁、`S-33` 安全基线自检卡或 `S-34` v1 导入/切流面板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单）
- **所属里程碑**：`M4`（3/4，闭环 **`SR-04` `< 10 ms` `⌘K` 全局检索与 `D2-11` 桌面原生融合**）
- **前置依赖切片**：`S-03`, `S-29`, `S-30`
- **状态**：`Signed-Off`
- **预计代码增量**：`~1,150 LoC`（`crates/cc-client-core/src/native_shell.rs`、`crates/cc-db/src/replica_store.rs`、`apps/client/src/features/palette/`、`apps/client/src/features/native-shell/`、`apps/client/e2e/s31-cmdk-fts5-native-shell.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,lib.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-client-core/src/{native_shell.rs,pool.rs,lib.rs}`、`apps/client/src/App.tsx`、`apps/client/src/bridge/`、`apps/client/src/design-system/tokens.css`、`apps/client/src/features/{palette,native-shell,pairing,projects}/`、`apps/client/e2e/s31-cmdk-fts5-native-shell.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **`⌘/Ctrl+K` 全局命令与 FTS5 检索面板（`GlobalCommandPalette`，`<ResponsiveOverlay altitude="palette" desktopVariant="modal" desktopSize="medium" />`）**：
    - 顶栏正式显露 `[检索与命令 ⌘K]` 触发按钮（移动端顶部采用受控原语 `<IconButton aria-label="打开全局检索与命令面板" />`，热区 `>= 44×44px`）；
    - 顶部搜索框声明桌面 `autoFocusDesktop`（移动端禁 `autoFocus`）、`>= 16px` 移动防缩放、中文 IME 双守卫（`isComposingRef.current || e.nativeEvent.isComposing || e.keyCode === 229`），支持宿主机范围切换胶囊（`全部宿主机` / 单台宿主机）；
    - 分区展示：① **快捷命令与视图跳转**（切换宿主机、打开统一收件箱 / 7 列全局看板 / 全局额度大盘 / 定时自动化 / 归档与空间治理 / 环境体检与设置、切换暗浅主题）；② **跨机任务与事件 FTS5 检索结果**（`200 ms` 防抖调用 `ClientBridge::searchGlobal(query, hostId?)`，超过 `50` 条自动切 `<VirtualList />`；展示宿主机徽标、匹配高亮摘录、时间戳 `tabular-nums` 与路径 `<MiddleTruncate />` + `translate="no"`）；
    - 底栏低噪展示键盘提示（`↑↓ 选择 · ↵ 跳转 · Esc 关闭`）与联系反馈入口 `gordonhu2025@gmail.com`（`translate="no"`，支持 `mailto:` 与一键复制，`docs/ui-design-spec.md` §4.2）；
  - **桌面原生质感与悬浮快捷审批窗（`NativeShellChrome` & `QuickApprovalFloatingWindow`）**：
    - 桌面端左栏正式启用 `--bg-sidebar` OS Vibrancy/Mica 半透明材质光学类（Web/PWA 与 `prefers-reduced-transparency: reduce` 下自动回退至 `#0D0F12` / `#F0F2F5` 实色底，主阅读/代码区恒定 100% 不透明）；
    - 桌面端同步实时系统托盘待办角标计数（`NativeTrayBadgeState`），并开放全局悬浮快捷审批视图（桌面顶栏/快捷键 `⌘⇧A` 或独立窗路由 `?window=quick-approval` 呼出），支持 3 秒 `⌘↵` 原地批准 / `Esc` 瞬时隐退（`0–80 ms`），与主窗口共享权威状态 0 脑裂。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：iOS `str0m` 局域网直连指示与 Face ID 门禁（`S-32`）、安全基线自检卡（`S-33`）、v1 导入助手与 7 天影子压测切流核对单（`S-34`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **双端毫秒级 `⌘/Ctrl+K` 检索与命令调度（`FD-1` §1.3 & `SR-04`）**：用户在桌面端任意位置按 `⌘K`/`Ctrl+K`（或在 iPhone 点击搜索钮），无需离开当前上下文即可通过键鼠完成视图跳转与跨机历史检索；桌面端直接命中 `client-replica.db` 异步 `replica_events_fts`（`>= 3` 字符走 `trigram` 实测 10 万条 `< 10 ms`；`< 3` 字符走最近 `5,000` 条受控 `LIKE` + 任务/项目标题匹配）；iOS PWA 在线并发合并本地 `hot_projection` 与在线宿主机 `HostStore::search_events` 按 `(host_id, event_seq)` 去重，离线则无缝检索本机热缓存并标注 `宿主机离线 · 当前展示本机已缓存结果`；选中任意命中项 `< 16 ms` 跳转至精确 `(hostId, projectId, taskId, eventSeq)` 位置并高亮锚点。
2. **极速键盘体验与零误断（`D2-11`）**：面板按 `↑`/`↓` 循环移动焦点、`Enter` 执行命令或跳转（IME 组字态绝不误触）、`Esc` 在 `0–80 ms` 内瞬间关闭并把焦点归还至先前元素，严禁穿透触发后台运行中任务的 `InterruptTask`。
3. **桌面原生 Vibrancy/Mica、系统托盘角标与全局悬浮审批窗**：落地 `crates/cc-client-core/src/native_shell.rs` 聚合多主机未静音待办计数驱动系统托盘实时角标与菜单摘要，并开放轻量全局悬浮快捷审批窗（`?window=quick-approval` / 桌面快捷唤起），让开发者在 IDE 编码时一键完成跨机审批、绝不打断心流。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（初始推荐 / 无匹配命中）** | 输入框为空时展示全部快捷命令；输入关键词无结果时呈 `<EmptyState />` | 命令分组列表或 `<EmptyState />` | `未找到与“{query}”匹配的历史事件、任务或快捷命令` | 清空输入或放宽宿主机范围 |
| **2. `Loading`（检索查询中 / 悬浮审批提交中）** | `searchGlobal` 请求或悬浮窗批准执行中 | `0–150 ms` 无转圈防闪烁；`150 ms–5 s` 行内温和状态行；悬浮审批 `> 5 s` 呈双逃生舱 | `正在跨宿主机检索历史事件…` / `正在提交快捷审批决策…` | 渲染命中列表或关闭悬浮窗 |
| **3. `Ready`（命令与 FTS5 命中结果就绪）** | 存在快捷动作或 `>= 1` 条 `SearchHit` | 分组结果列表（`min-width: 0`、`> 50` 项切 `<VirtualList />`），高亮命中词、宿主机徽标、时间戳 `tabular-nums` 与底部 `gordonhu2025@gmail.com` 低噪入口 | `历史事件命中 18 条（本地 FTS5 · 4.2 ms）` | `Enter` 或点击直达目标事件锚点 |
| **4. `Optimistic / Streaming`（悬浮审批实时更新）** | 悬浮审批窗开启期间有新审批进入或他端已裁决 | 队列计数与当前卡片 `< 100 ms` 实时推进至下一条未决审批，清零后自动显示已清零态 | `剩余 2 项跨机待审批 · ⌘↵ 批准并执行` | 逐条清零或 `Esc` 隐藏 |
| **5. `Offline-Queued` / `Offline-Partial`** | iOS PWA 检索时目标宿主机离线，或悬浮审批向离线宿主机提交裁决 | 检索面板顶栏淡色徽标提示 `offlinePartial: true`；悬浮审批决策经 `S-05` 入目标机离线信箱排队并呈 `[撤回]` | `宿主机离线 · 当前展示本机已缓存结果` / `宿主机离线，快捷审批决策已加密暂存至离线信箱` + `[撤回]` | 宿主机重连解锁全量历史；离线审批可撤回或等待宿主机上线 ACK |
| **6. `Error-Recoverable`** | `searchGlobal` 查询异常或悬浮审批提交失败 | 面板内呈 `<ErrorBanner stacked />`（三要素）并保留当前搜索词 | `历史检索暂时不可用，已保留输入关键词` + `[重试检索]` | 点击一键重试 |
| **7. `Guarded / Disabled`** | 全局悬浮审批窗当前 0 待批项，或目标宿主机处于 `IncompatibleMajor` 主版本不兼容态 | 0 待批时呈 `<EmptyState />`；主版本不兼容时审批操作置 `<Button disabledReason="..." />` | `当前全部宿主机无待审批项` / `宿主机主版本不兼容，快捷审批写操作已禁用，请先升级两端` + `[查看升级指引]` | `Esc` 隐退或升级宿主机与客户端 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `⌘K` / `Ctrl+K` / 顶栏检索钮 | 全局窗口 / 顶栏 | 已进入主工作台（输入法组字时不误触） | 打开 `GlobalCommandPalette`（`altitude="palette"`，`--z-palette: 60`） | `< 16 ms` 打开，`Esc` `0–80 ms` 关闭归还焦点 | 无副作用 |
| `全局检索输入框` | `GlobalCommandPalette` | 中文 IME 双守卫；`200 ms` 防抖触发（`< 3` 字符走标题+近 5000 LIKE，`>= 3` 字符走 FTS5 `trigram`） | `ClientBridge::searchGlobal(query, selectedScopeHostId)` | `< 150 ms` 无转圈直出；`150 ms–5 s` 行内检索提示；`> 5 s` iOS 远程 FTS5 自动降级呈现本机 `hot_projection` 结果（`offlinePartial = true`），或浮现 `[取消并重试检索]` 且逐字保留输入词 | 失败保留输入词并呈 `<ErrorBanner />` |
| `宿主机范围筛选胶囊` | `GlobalCommandPalette` 顶栏 | 面板打开 | 切换 `searchGlobal` 的 `hostId` 参数并立即重查 | `< 16 ms` 切换 | 同上 |
| `命令项 / 检索命中行` (`↑`/`↓` + `↵`) | `GlobalCommandPalette` 列表 | 条目存在 | 执行对应视图跳转/主题切换，或定位至 `(hit.hostId, hit.projectId, hit.taskId, hit.eventSeq)` 并高亮锚点 | `< 16 ms` 关闭面板并直达目标 | 目标事件不可用呈温和提示 |
| `低噪反馈邮箱 (gordonhu2025@gmail.com)` | `GlobalCommandPalette` 底栏 | 始终可用 | 一键复制邮箱并支持 `mailto:gordonhu2025@gmail.com` | `< 16 ms` 反馈 `已复制` | 无副作用 |
| `全局悬浮快捷审批窗` (`⌘⇧A` / `?window=quick-approval`) | 桌面顶栏 / 桌面原生悬浮窗 | 桌面端模式 | 展示跨机待审批队列，支持 `⌘↵` 经 `sendCommand(item.hostId, ResolveApproval)` 一键批准或拒绝 | 三段延迟包络（`0–150 ms` / `150 ms–5 s` / `> 5 s` 双逃生舱） | 失败恢复按钮态并呈 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | `GlobalCommandPalette` 居顶居中 `640px` Modal（`altitude="palette"` `--z-palette: 60`）；左栏启用 `--bg-sidebar` OS Vibrancy/Mica 半透明材质（主区 100% 不透明）；支持系统托盘实时角标与全局悬浮快捷审批窗 | 顶栏检索按钮打开 Bottom Sheet 形态 `GlobalCommandPalette`（`overscroll-behavior: contain`）；侧栏使用实色高对比 `--bg-sidebar`（无不稳定毛玻璃）；不渲染桌面专属系统托盘/全局悬浮窗控件；列表行热区 `>= 44px` |
| **键盘 / 焦点 / 软键盘** | 打开自动聚焦搜索框（`autoFocusDesktop`）；`↑`/`↓`/`↵` 全键盘操控；`Esc` `0–80 ms` 瞬时关闭归还焦点，绝不触发 `InterruptTask`；中文 IME 双守卫 | 禁用 `autoFocus`；搜索框字号 `>= 16px` 贴合 `visualViewport` 并启用中文 IME 双守卫 |
| **破坏性确认** | 命令面板仅执行导航、检索与非破坏性切换（破坏性操作进入各自面板经 `Arm-to-Confirm` 执行） | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | `⌘K` 打开/跳转与悬浮审批窗操作绝不覆盖或清空正在编辑的 Composer / Diff 草稿 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 高吞吐事件写入期间用户连续敲击 `⌘K` 检索 10 万条历史 | 异步 `FtsIndexerWorker` 独立批量写索引（0 同步触发器），`client-replica.db` WAL 读写分离，查询耗时稳定 `< 10 ms` 且 `SQLITE_BUSY == 0` |
| 在悬浮审批窗点击批准的同一瞬间，主窗口或 iPhone 也批准了同一 `approval_id` | 宿主机单写 Actor 幂等仲裁，另一窗口 `< 100 ms` 接收 `ApprovalResolved` 自动推进至下一条审批，系统托盘角标实时同步递减至准确值 |
| iOS PWA 在线检索过程中宿主机突然断网 | 远程 FTS5 请求超时或失败后自动无缝降级返回本地 `hot_projection` 结果并置 `offlinePartial = true`，展示温和提示而不报错白屏 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 完整闭环既有 `SearchHit { host_id, event_seq, project_id, task_id, kind, ts_ms, snippet }` 与 `ClientBridge::searchGlobal(query, hostId?)`；
  - `SearchHit` 可选以 `#[serde(default)]` 增量扩展 `task_title: Option<String>`、`host_alias: Option<String>`（向后兼容 100%）；
  - 在 **`crates/cc-protocol/src/domain.rs`**（`#[derive(TS)] #[ts(export)]`，经 `cc-protocol/src/lib.rs` 单真源导出，严守 `CS-09`）新增只读原生壳状态 DTO `NativeTrayBadgeState { pending_count: u32, urgent_escalation_count: u32, online_host_count: u32, total_host_count: u32, tooltip: String }`，其多机聚合与系统托盘同步逻辑实现于 `crates/cc-client-core/src/native_shell.rs`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**（`SUPPORTED_USER_VERSION` 维持 `2`），100% 复用 `0001_host_init.sql` 的 `events_fts` 与 `0001_client_replica_init.sql` 的 `replica_events_fts`（`tokenize='trigram'`）及异步 `FtsIndexerWorker`（0 同步触发器）。
- **新增结构化 `ErrorCode` 映射**：复用既有 `INTERNAL_ERROR`、`DB_WRITE_FAILED`、`APPROVAL_ALREADY_RESOLVED`（零多余错误码）。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-31-cmdk-fts5-100k-under-10ms-and-jump`：注入多主机历史事件（含中文词与英文代码标识符），按 `⌘/Ctrl+K` 唤醒面板 → 验证中文 IME 组字态按 `Enter` 不误触发 → 检索精确命中并按 `↵` 跳转目标 `(hostId, taskId, eventSeq)` 锚点 → 验证 `Esc` `0–80 ms` 栈顶关闭绝不中断运行中任务；
- [x] `scenario-31-ios-offline-partial-search`：移动端宿主机离线时执行 `searchGlobal`，断言展示本地缓存命中与 `宿主机离线 · 当前展示本机已缓存结果` 温和提示；
- [x] `scenario-31-desktop-vibrancy-tray-and-quick-approval`：验证桌面端侧栏 Vibrancy 类启用且主内容区 100% 不透明、`NativeTrayBadgeState` 随跨机审批实时增减、全局悬浮快捷审批窗原地 `⌘↵` 批准后主窗口与托盘角标 `< 100 ms` 同步归零。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace -- --test-threads=2` 100% 通过（含 `cc-db` 10 万条异步 `replica_events_fts` `trigram` 基准 `< 10 ms` & `SQLITE_BUSY == 0`、`cc-client-core` `NativeTrayBadgeState` 聚合测试）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`、输入字号 `>= 16px`、`Esc` 不中断运行任务、IME 组字不误触发
  - [x] Zero-Stub 断言：`S-32`–`S-34` 未来 UI（`str0m` 局域网徽标、`Face ID` 门禁、`安全基线自检`、`导入 v1`）**0% 渲染**

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`736a92a`
- **Spec Reviewer（对照本规格卡）**：`PASS`（R4 `0` defects，详见 [s31-cmdk-fts5-native-shell-review.md](file:///Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f/s31-cmdk-fts5-native-shell-review.md)）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（R4 `0` violations，详见 [s31-cmdk-fts5-native-shell-review.md](file:///Users/gordon/.gemini/antigravity/brain/6bb734ef-bb88-48a3-9fb5-8597af22374f/s31-cmdk-fts5-native-shell-review.md)）
- **视觉截图抽检结论（4 象限）**：`PASS`（12 张 `@2x` 四象限实机截图高分抽检通过：桌面暗/浅与 iOS 暗/浅 `⌘K` 命令面板、离线缓存检索、桌面 Vibrancy/实色回退与悬浮审批窗、iOS 100% 不透明抽屉均零重叠、零溢出、零透字）
