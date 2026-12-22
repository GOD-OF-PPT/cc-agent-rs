# 微切片规格卡：`S-07 · 宿主机环境体检（Host Doctor）与全局统一设置中心壳`

- **切片编号**：`S-07`
- **覆盖主流场景（`UC`）**：`UC-02`（宿主机 CLI 环境体检与日常设置统一入口，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-01`, `B-03`, `B-07`（绝不内置或代下载任何上游 CLI 二进制、绝不索取或存储上游模型 API Key / 订阅密码、绝不在此切片提前塞入未闭环的 `M2+` 互通组/团队/定时任务表单；严格遵守 `FD-7` §7.1 的 `Client-Local` 与 `Host SSoT` 物理归属隔离）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`
- **前置依赖切片**：`S-04`, `S-05`, `S-06`
- **状态**：`✅ 已签收收官 (S-07 Signed Off)`
- **预计代码增量**：`~650 LoC`（`crates/cc-protocol/`、`crates/cc-adapters/src/doctor.rs`、`bins/cc-daemon/`、`apps/client/src/features/settings/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,error.rs}`、`crates/cc-adapters/src/doctor.rs`、`crates/cc-engine/`、`bins/cc-daemon/`、`crates/cc-client-core/`、`apps/client/src/features/settings/`、`apps/client/e2e/s07-doctor-settings.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 顶栏 **`环境体检与设置`** 入口按钮（当 `git` 未装或四大 Harness 均未就绪时点亮琥珀黄告警圆点 `--status-warning`）；
  - 全局唯一设置中心 `<ResponsiveOverlay />`（桌面居中 Modal，iOS 底部 Bottom Sheet），仅含两个 100% 闭环 Tab：
    1. **`环境体检` Tab**：展示 `cc-daemon` 常驻服务状态、6 项依赖（`claude`、`codex`、`agy`、`droid`、`git`、`gh`）的二进制路径 `<MiddleTruncate />`、语义化版本、登录就绪态 `<Badge />`、未安装/未登录时的官方安装或登录命令一键 **`[复制命令]`**、以及顶栏 **`[重新体检]`** 按钮；
    2. **`通用与宿主机设置` Tab**：显式分区呈现 **`本机偏好（Client-Local）`**（主题模式 `跟随系统 / 暗色 / 浅色`、代码连字开关、桌面专属外部 IDE 偏好 `Zed / Cursor / VS Code`——iOS PWA 严格不渲染外跳 IDE 项）与 **`宿主机全局设置（Host SSoT）`**（`Relay URL`、`managed_clone_root` 托管克隆根目录展示/配置、默认 `ExecutorTriple`、默认 `PermissionLevel`、默认 `DisposalPolicy`、全局 VAPID 免打扰时段 `dnd_start_hhmm`–`dnd_end_hhmm` 与时区）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 左栏 `240px` 项目与任务树（`S-08`/`S-09`）、`Equivalence Group`（`opus-5.5`）与 `Fallback Chain` 配置区（`S-20`）、5 角色 `Team Template` 编辑器（`S-25`）、本地 `Cron` 定时规则面板（`S-28`）、WebAuthn / Face ID 锁屏开关（`S-32`）、只读 v1 导入助手（`S-34`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **宿主机依赖零猜测诊断（`UC-02`）**：用户点击顶栏「环境体检与设置」（或后续由 `S-12` `/` 菜单输入 `/doctor` 唤起），无需 SSH 登宿主机即可在 `< 200 ms` 看到本地缓存的上次体检报告，点击「重新体检」触发 `cc-daemon` 并发探测本机 `PATH` 与常见安装目录中的 `claude`、`codex`、`agy`、`droid`、`git`、`gh` 版本及订阅/凭据登录状态；缺失或未登录项直接提供官方安装/登录命令的一键复制按钮（严格遵守 `B-03` 不代装、不索要密码）。
2. **双归属唯一设置中心防缝合（`FD-7` §7.1）**：在同一设置中心内清晰区分「本机偏好（立即本地持久化，不污染其他设备）」与「宿主机全局设置（写入 `host.db` `host_settings`，通过事件流自动同步至该宿主机配对的全部桌面端与 iPhone PWA）」，为 `S-08`（默认克隆目录与继承）、`S-14`（外跳 IDE）与 `S-05/S-29`（VAPID 免打扰时段）建立唯一配置真源。
3. **三段延迟包络与脏表单防误关（`Q2` / `Q4`）**：`Relay URL` 与免打扰时间窗输入停顿 `200 ms` 即执行本地预检；未保存修改按 `Esc` 或点击遮罩触发内联 `[继续编辑]` / `[放弃修改]` 确认，杜绝设置项静默丢失。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（首次未体检）** | 新配对宿主机尚未生成体检快照 | `环境体检` Tab 内 `<EmptyState />` + 单一主按钮 `[立即运行环境体检]` | 标题：`尚未体检此宿主机环境`；说明：`检测本机 Git、GitHub CLI 与可用 AI 执行器版本及登录态。` | 点击按钮立即执行首检进入 `Ready` |
| **2. `Loading`（首载/复检中）** | 打开设置中心且本地无缓存，或点击 `[重新体检]` | 首载用等高 `<Skeleton />` 占 6 行；复检保留旧列表并仅在 `[重新体检]` 应用 `<Button loading loadingDelayMs={150} />` | `正在检测宿主机 CLI 与服务状态…` | 收到 `HostDoctorUpdated` 刷新表格并更新检测时间戳 |
| **3. `Ready`（就绪态）** | 体检报告与设置项均已加载 | `env-table` 6 行紧凑卡片（`tabular-nums` 版本号 + `<Badge tone="success\|warning\|neutral" />`）+ 两分区设置表单 | `已就绪` / `未登录` / `未安装` / `服务运行中` / `服务未注册` / `保存宿主机设置` | 复制安装命令、改项保存或 `Esc` 关闭 |
| **4. `Optimistic / Streaming`** | 点击 `[保存宿主机设置]` 或切换 `Client-Local` 项 | `Client-Local` `< 16 ms` 生效；`Host SSoT` 提交遵循 `0–150 ms` 静默锁 / `150 ms–5 s` 行内文案 `正在保存宿主机设置…` / `> 5 s` 显露 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | `正在保存宿主机设置…` / `已保存并同步至已配对设备` | 确认落盘清除脏态，或取消保留表单草稿 |
| **5. `Offline-Queued`** | 宿主机离线时保存 `Host SSoT` 设置 | 顶栏与设置底部展示琥珀黄 `<Badge tone="warning" />`；`[重新体检]` 置为 `Guarded` | `宿主机离线 · 设置变更已加密暂存至离线信箱，上线后自动生效` + `[查看离线队列]` | 宿主机上线执行或用户撤回 |
| **6. `Error-Recoverable`** | 后端返回 `INVALID_HOST_SETTINGS` 或体检子进程超时 | 抽屉顶部 `<ErrorBanner />`（三要素）并完整保留用户已填表单值 | `保存设置失败：中继地址须以 wss:// 或 https:// 开头（MacBook-Pro）` + `[定位错误字段]` / `体检超时，请确认宿主机负载正常` + `[重试体检]` | 修正字段重试或一键重检 |
| **7. `Guarded / Disabled`** | 表单 `200 ms` 预检非法、`!isDirty` 或宿主机离线点击复检 | 保存/复检按钮 `<Button disabledReason="..." />` 置灰并附清晰原因 | `中继地址格式无效` / `当前没有未保存修改` / `宿主机离线，暂无法实时探测本机环境` | 修正合法输入或恢复连接 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `环境体检与设置`（`⌘,` / `Ctrl+,`） | 顶栏 | 已选择至少一个已配对 `Host` | 并行读取 `getHostDoctor(hostId)` 与 `getEffectiveSettings(hostId)` | `< 16 ms` 用本地缓存打开 `<ResponsiveOverlay />`，零整屏白闪 | 缓存缺失时展示 `<Skeleton />` 与重试按钮 |
| `重新体检` | `环境体检` Tab | 宿主机在线（离线置 `Guarded`） | `sendCommand(hostId, RunHostDoctor)` | `< 150 ms` 静默锁防连击；`150 ms–5 s` 显露 `正在检测…`；`> 5 s` 显露 `[取消等待]`（体检不入离线信箱） | 保留上次有效报告并呈现 `<ErrorBanner />` |
| `复制安装/登录命令` | 依赖行（未装或未登录） | 存在官方命令字符串 | `navigator.clipboard.writeText`（无剪贴板权限降级 `textarea`） | `< 16 ms` 文案切 `已复制` 并 `1.5 s` 复位 | 降级弹窗选中态供手工复制 |
| `本机偏好（主题/连字/外跳 IDE）` | `通用与宿主机设置` Tab | 无（iOS 隐藏外跳 IDE 选项） | 写入本机 `localStorage` / `pinned_vault` | `< 16 ms` 实时生效（切换 `data-theme` 与字体特性），不发网络请求 | 本地写入失败呈温和提示并恢复原态 |
| `保存宿主机设置` | `通用与宿主机设置` Tab | `200 ms` 校验 `Relay URL`（空或合法 `wss://`/`https://`）、DND `HH:MM` 成对合法、`managed_clone_root` 非空且无空字节 | `sendCommand(hostId, UpdateHostSettings { patch_json })` | `< 150 ms` 静默锁；`150 ms–5 s` 显露 `正在保存宿主机设置…`；`> 5 s` 浮现双逃生舱 | 失败/取消 100% 保留表单修改并标红对应字段 |
| `关闭设置` / `Esc` / 点遮罩 | `<ResponsiveOverlay />` | 检测 `isDirty` 脏表单标志 | 无脏态直接关闭并归还焦点；脏态展示内联 `[继续编辑]` / `[放弃修改]` | `< 16 ms` 切换内联确认条 | 选择 `[继续编辑]` 聚焦首个修改项 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 居中双栏或宽 Modal（`max-width: 720px`），紧致 `32px` 行高与表格式体检清单 | 全高 Bottom Sheet（`overscroll-behavior: contain`），体检项改为堆叠卡片，`>= 44×44px` 触控热区 |
| **键盘 / 焦点 / 软键盘** | `⌘,` / `Ctrl+,` 唤起，`:focus-visible` 2px 环，`Esc` 栈顶退出并归还顶栏按钮焦点 | 禁用 `autoFocus`；所有输入框字号 `>= 16px` 防 Safari 自动缩放；`visualViewport` 贴合底部保存栏 |
| **本机专属字段过滤** | 渲染「本机外跳 IDE（`Zed / Cursor / VS Code`）」单选组 | **严格不渲染**「本机外跳 IDE」项（遵循 `FD-7` §7.1 与 `CS-02`） |
| **草稿隔离与脏表单保护（`CS-07`）** | 表单脏草稿按 `hostId` 临时保留；`isDirty` 按 `Esc`/点遮罩触发内联 `[继续编辑]/[放弃修改]` | `isDirty` 抽屉下滑或点遮罩同样触发内联确认，防止误滑动清空免打扰或 Relay 配置 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与 iPhone 同时打开同一宿主机设置并先后提交保存 | 宿主机按单写 Actor 顺序执行 `UpdateHostSettings` 合并局部补丁（`patch_json` 仅覆盖提交的键）并广播最新 `EffectiveSettings`；另一端若表单处于干净态自动静默刷新，若正处于 `isDirty` 编辑态则展示顶部提示 `另一台设备已更新宿主机设置` + `[载入最新值]` / `[保留我的草稿]`，绝不静默覆盖用户输入 |
| 体检期间宿主机突然切网或休眠 | 子进程探测受每项 `3 s` 独立超时保护；切网重连后客户端通过 `since_seq` 追平收到 `HostDoctorUpdated` 自动收敛为最新快照，无卡死转圈 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `HostToolKind`（`Claude | Codex | Agy | Droid | Git | Gh`）、`HostToolAuthState`（`Ready | AuthRequired | Unknown | NotApplicable`）、`HostToolProbeItem { tool: HostToolKind, installed: bool, #[serde(default)] binary_path: Option<String>, #[serde(default)] version: Option<String>, auth_state: HostToolAuthState, #[serde(default)] install_hint: Option<String>, #[serde(default)] auth_hint: Option<String> }`——作为 `HostDoctorReport.tools_json` 与 `DomainEvent::HostDoctorUpdated.tools_json` 的唯一强类型 JSON 负载结构；
  - 新增 `HostSettingsPatch { #[serde(default)] relay_url: Option<Option<String>>, #[serde(default)] managed_clone_root: Option<String>, #[serde(default)] default_triple: Option<ExecutorTriple>, #[serde(default)] permission_level: Option<PermissionLevel>, #[serde(default)] disposal_policy: Option<DisposalPolicy>, #[serde(default)] dnd_start_hhmm: Option<Option<String>>, #[serde(default)] dnd_end_hhmm: Option<Option<String>>, #[serde(default)] dnd_timezone: Option<Option<String>> }`，并在 `EffectiveSettings` 中以 `#[serde(default)]` 增量补齐 `managed_clone_root`、`dnd_start_hhmm`、`dnd_end_hhmm`、`dnd_timezone` 字段（保持 `v2.0` 向前兼容）；
  - 复用既有 `ClientCommand::RunHostDoctor`、`ClientCommand::UpdateHostSettings`、`DomainEvent::HostDoctorUpdated` 与 `ClientBridge::{getHostDoctor, getEffectiveSettings}`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，直接复用 `0001_host_init.sql` 既有 `host_settings(key, value_json, updated_at_ms)` 与 `host_meta.managed_clone_root`（严禁向 `event_log` 加同步 FTS5 触发器）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `INVALID_HOST_SETTINGS` | `Relay URL` 协议非法、DND 时间窗 `HH:MM` 格式错或 `managed_clone_root` 含非法字符 | `宿主机设置参数校验未通过，请检查标注字段后重试` | `[定位错误字段]` |
| `HOST_DOCTOR_TIMEOUT` | 本机 CLI 版本或登录探测超过 `10 s` 总体预算 | `宿主机环境体检超时，未影响正在运行的任务` | `[重试体检]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-07-doctor-partial-missing`：模拟 `git`/`claude` 就绪、`gh` 未登录、`agy`/`codex`/`droid` 未安装，验证顶栏告警点、复制安装命令、`[重新体检]` 刷新至全部就绪（已实测于 [s07-doctor-settings.spec.ts](../../apps/client/e2e/s07-doctor-settings.spec.ts) 与 [fixture-bridge.ts](../../apps/client/src/bridge/fixture-bridge.ts)）；
- [x] `scenario-07-settings-split-and-dirty-guard`：验证桌面显示外跳 IDE 而 iOS 严格隐藏（0 个 DOM 元素）、代码连字默认关闭（`D2-11` §3.1）；修改 `Relay URL` 触发 `200 ms` 非法预检与 `isDirty` `Esc` 防误关（`[继续编辑]` 聚焦首个修改字段）；提交合法补丁同步生效；
- [x] `scenario-07-offline-settings-queue-and-race`：宿主机离线保存设置进入离线信箱且设置底部呈琥珀黄 `<Badge tone="warning" />`、`[重新体检]` 呈 `Guarded`；模拟另一端并发改写设置弹出温和冲突选择条，`[保留我的草稿]` 合并对端未改字段且绝不覆盖本地脏草稿；`> 5 s` 慢保存双逃生舱与 `HOST_DOCTOR_TIMEOUT` 恢复验证通过。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `cc-protocol` 67 项、`cc-adapters` 6 项含 `binary_path` 脱敏与单工具 `version + auth` 统一超时、`cc-engine` 含并发 `tokio::join!` 不相交补丁合并与密钥脱敏持久化、`cc-daemon` `doctor [--json]` 4 项）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` 0 警告 + `scripts/check-ui-standards.mjs` 0 违规 + `ts-rs` 零漂移 + `cc-client-wasm` `--release` **`341,727 B`（`333.7 KiB < 400 KiB`）`gzip -9`** + Vitest **`8/8` 文件、`42/42` 测试通过**
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，全套 **`33/33`** 通过）：
  - [x] 零横向溢出（`scrollWidth <= clientWidth`）、零 `console.error` / `pageerror`
  - [x] 移动端交互热区 `>= 44×44px`、输入字号 `>= 16px`、iOS DOM 中 0 个外跳 IDE 控件
  - [x] `Esc` 脏表单保护与焦点归还、生产包 `ZERO_PROD_LEAK_PASS`

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`90509054e0762e93e736a320dff58b7679df2704`（`9050905`）
- **Spec Reviewer（对照本规格卡）**：**`PASS`**（Round 2：[S-07 Spec Reviewer](conversation://9265eca1-6ab3-4338-9f5f-c5ee9db0e040) — `Missing/Stubbed: 0`、`Scope Creep: 0`、`Incorrect: 0`）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：**`PASS`**（Round 2：[S-07 Standards Reviewer](conversation://47875cc5-d453-4070-9a1c-2811279fa850) — `Hard Violations: 0`、`Judgement Calls: 0`）
- **视觉截图抽检结论（4 象限）**：✅ 8 张 `@2x` 四象限实机截图（Desktop `1440×900` Dark/Light & iOS `390×844` Dark/Light）经用户人工检视签收通过
