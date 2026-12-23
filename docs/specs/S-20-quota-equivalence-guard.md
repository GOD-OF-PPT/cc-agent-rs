# 微切片规格卡：`S-20 · 等价模型组（Equivalence Group）、项目级降级链、防假限流误判与额度警戒守卫`

- **切片编号**：`S-20`
- **覆盖主流场景（`UC`）**：`UC-02`, `UC-10`（构建跨厂商等价模型互通组 `opus-5.5` 与项目级降级链双轨解耦解析引擎、`< 80% / >= 80% / 100%` 三级额度健康与共享额度保护降频、严防瞬时网络/代理/5xx 假限流误切换，并显露左栏实时额度健康条与统一设置中心策略配置，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `FD-6` §6.3, `FD-7` §7.1, `domain-spec.md` §3.1–§3.2（`Equivalence Group` 与项目级 `Fallback Chain` 概念与配置 UI 必须严格分离，绝不混为一谈；瞬时网络抖动、代理超时或上游 5xx 只走有限指数退避重试，**假限流误切换率必须为 0%**；配置入口必须归属于 `S-07` 唯一统一设置中心与项目设置，绝不另起零碎设置孤岛；本切片尚未上线 `S-21` 跨执行器 `/handoff` 完整热切管线前，一键切换按钮在同 Harness 备用 `Channel` 走池内直切，在跨 Harness 场景下通过受控目标切换命令完成切换并预留 `S-21` 完整 `Verbatim /handoff + Lineage Bridge` 增强；严禁提前渲染 `S-21` 顶栏任意手动热切 Popover、`Safe-Point Switchback` 开关或 `S-22` 外部会话区）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单）
- **所属里程碑**：`M2`（闭环假限流 0 误切与额度治理引擎，3/5）
- **前置依赖切片**：`S-07`, `S-08`, `S-18`, `S-19`
- **状态**：`Signed-Off`（自动签收，`/goal` 无人值守推进）
- **预计代码增量**：`~1,100 LoC`（`crates/cc-engine/src/quota_router.rs`、`crates/cc-protocol/src/domain.rs`、`crates/cc-db/src/host_store.rs`、`apps/client/src/bridge/`、`apps/client/src/features/{quota,settings,projects,stream}/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs}`、`crates/cc-db/src/host_store.rs`、`crates/cc-engine/src/{quota_router.rs,stream_pump.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{quota,settings,projects,stream}/`、`apps/client/e2e/s20-quota-equivalence-guard.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **左栏底部紧凑额度健康条（Quota Health Bar）**：实时展示活跃等价组（默认 `opus-5.5`）及全部已观测 `(Harness, Channel)` 的窗口占用率（`tabular-nums`）、三级语义状态灯（`< 80%` `--status-success`、`>= 80%` `--status-warning` 叠加 `共享额度保护已激活` 徽标、`100%` `--status-danger` + `resets_at_ms` 重置倒计时）；所有模型 ID、组名与 `channel_id` 强制标 `translate="no"` 且具 `min-width: 0` + `<MiddleTruncate />` 防撑破 `240px` 左栏；点击经 `<ResponsiveOverlay />`（桌面 Popover / 移动 Bottom Sheet）展开各执行器/通道明细；
  - **`Host Doctor & Settings` 等价模型互通组配置段**：展示内置旗舰互通组 `opus-5.5`（`Claude Code · claude-opus-5-5` ↔ `Factory Droid · claude-opus-5-5` ↔ `Antigravity · claude-opus-5-5-high`，模型 ID 均标 `translate="no"` 与 `min-width: 0`），支持增删改自定义等价组与预警阈值（默认 `80%`），受 `<ResponsiveOverlay isDirty />` 防误关保护；
  - **项目设置「项目级降级链（Fallback Chain）」有序列表编辑器**：独立于等价组，支持为每个项目配置降级序列（默认 `Codex · gpt-6.2-sol · xhigh` → `Antigravity · gemini-4-carbon · high`，`translate="no"` + `min-width: 0`），支持上下移动、增删与 `isDirty` 保护；
  - **`RATE_LIMIT_EXHAUSTED` 与 `HARNESS_AUTH_EXPIRED` 横幅升级**：在 `<ErrorBanner stacked />` 中依据三级目标解析器动态显露一键动作 **`[一键切换同等价组执行器 · <Target>]`**（若同 Harness 有健康备用 `Channel` 则优先显示 `[切换备用订阅通道]`；等价组均耗尽时显示 `[按项目降级链切换 · <Target>]`；全部耗尽时显示最早 `resets_at_ms` 重置倒计时）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：任务顶栏任意手动跨执行器 `/handoff` 热切 Popover / Bottom Sheet、`/handoff` 斜杠菜单项与 `Safe-Point Switchback` 开关（`S-21`）；左栏「外部会话」区（`S-22`）；Goal 2.0 HUD（`S-23`）；全局额度大盘页（`S-30`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **等价模型互通组与项目降级链严格解耦（`domain-spec.md` §3.1）**：在宿主机 SSoT `host_settings` 持久化 `EquivalenceGroup[]`（出厂内置 `opus-5.5` 互通组与可配置 `quota_warning_pct = 80`）并在 `projects.fallback_chain_json` 持久化项目级有序 `ExecutorTriple[]` 降级链；两套策略独立配置、清晰标注继承来源（`FD-7` §7.1）。
2. **三级额度健康态、`Shared Quota Guard` 与假限流 0 误判引擎（`domain-spec.md` §3.2）**：`crates/cc-engine/src/quota_router.rs` 聚合 `quota_snapshots` 实时维护三级健康度：`< 80%` `Healthy`、`>= 80%` `Warning`（自动激活 `Shared Quota Guard`，对低优先级后台 `Supervisor` 角色发出降频/节流约束以优先保全当前手动 1v1 编码额度）、`>= 100%` `Exhausted`；当底层适配器上报 `TurnErrorCategory::TransientNetwork`（代理超时、连接重置、502/503/504）时，执行有限指数退避重试（默认最多 2 次，如 `1s → 2s`），**绝不将其升级为 `RATE_LIMIT_EXHAUSTED` 或误触发执行器切换**。
3. **确定性三级切流目标解析器与透明可见额度条（`UC-10`）**：真实触发 `RATE_LIMIT_EXHAUSTED` 或 `HARNESS_AUTH_EXPIRED` 时，解析器严格按以下三级顺序给出唯一最优推荐目标：① 同 `Harness` 健康备用 `Channel`（`usage_pct < 80%` 优先，其次最低 `< 100%`）；② 同 `EquivalenceGroup` 其余已就绪且额度最健康的异构 `Harness`；③ 项目 `Fallback Chain` 中首个就绪且未耗尽的 `ExecutorTriple`；若全部耗尽则安全停留在 `PausedStandby` 并展示最早的 `resets_at_ms` 倒计时。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（暂无配额采样）** | 宿主机尚未收到任何 CLI 配额事件 | 左栏底部额度条展示轻量就绪占位，点击展开明细使用 `<EmptyState />` | `暂未采集到订阅额度数据，发起对话或运行环境体检后自动更新` | 收到首次 `QuotaUpdated` 即刻刷新 |
| **2. `Loading`（读取/保存策略）** | 打开策略编辑或提交 `UpdateHostSettings` / `UpdateProjectSettings` | 遵循 `Q2`：`0–150 ms` 静默锁，`150 ms–5 s` 行内文案 `正在保存额度与降级策略…`，`> 5 s` 未获 ACK 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | `正在保存额度与降级策略…` | 宿主机 ACK、入信箱或取消保留原表单草稿 |
| **3. `Ready`（健康 `< 80%`）** | 活跃执行器/等价组额度 `< 80%` | 左栏底部条显示绿色 `--status-success` 圆点 + `tabular-nums` 百分比（如 `42%`） | `opus-5.5 · 42% · 健康` | 实时随 `QuotaUpdated` 平滑更新 |
| **4. `Optimistic / Streaming`（预警 `>= 80%` / 瞬时重试 / 切换等待）** | 额度进入 `80% ~ 99%`、捕获 `TransientNetwork` 退避重试，或点击一键切换等待 ACK | 左栏条转琥珀 `--status-warning` + `共享额度保护` 微标；瞬时网络抖动在流内显露温和退避提示（**0 切换、0 限流告警**）；写动作 `> 5 s` 未获 ACK 自动浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | `opus-5.5 · 84% · 预警（共享额度保护已开启）` / `网络瞬时波动，正在原位退避重试（第 1/2 次）…` | 额度回落、重试成功、入信箱或取消恢复草稿 |
| **5. `Offline-Queued`** | 宿主机离线时修改等价组或项目降级链 | 遵循 `S-05` 离线信箱排队徽标与 `[撤回]` | `宿主机离线，策略更新已加密暂存至离线信箱` | 宿主机上线应用或撤回 |
| **6. `Error-Recoverable`** | 真实 `RATE_LIMIT_EXHAUSTED`（`100%`）或 `HARNESS_AUTH_EXPIRED` | `<ErrorBanner stacked />`（三要素）+ 动态三级推荐一键切换按钮；全部耗尽时显示最早重置倒计时（`tabular-nums`） | `当前执行器订阅配额已耗尽，任务已安全挂起（MacBook-Pro · Claude）` + `[一键切换同等价组执行器 · Antigravity]`；全耗尽：`同互通组与项目降级链配额均已耗尽，预计 18 分 40 秒后重置` | 点击一键切换目标执行器，或待重置后重试 |
| **7. `Guarded / Disabled`** | 试图保存空名称/重复 ID 的等价组、或将未安装的执行器设为唯一目标 | `200 ms` 行内校验标红原因，保存钮 `<Button disabledReason="..." />` | `等价组至少需要 2 个不同执行器成员，且组标识不可重复` | 修正配置后启用保存 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `左栏底部额度健康条` | 左侧栏底部（桌面）/ 顶栏抽屉入口（iOS） | 本地缓存 `listQuotas` `< 2 ms` 直出 | 打开 `<ResponsiveOverlay />` 展示全通道明细与 `Shared Quota Guard` 状态 | `< 16 ms` 弹出，无网络阻塞 | 宿主机离线时明确标示上次同步时间戳 |
| `保存等价模型组与预警阈值` | `Host Doctor & Settings` | `200 ms` 校验组名非空、无重复 ID、`quota_warning_pct` 位于 `50..=95` | `sendCommand(hostId, UpdateHostSettings { patch_json })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在保存额度与降级策略…`；`> 5 s` 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败或取消原样保留全部表单编辑并呈 `<ErrorBanner />` |
| `保存项目降级链（Fallback Chain）` | 项目设置抽屉 | `200 ms` 校验列表内无重复 `ExecutorTriple` | `sendCommand(hostId, UpdateProjectSettings { project_id, fallback_chain: Some(...) })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在保存项目降级链…`；`> 5 s` 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败或取消原样保留编辑草稿并呈 `<ErrorBanner />` |
| `一键切换同等价组执行器` / `按项目降级链切换` | `RATE_LIMIT_EXHAUSTED` / `HARNESS_AUTH_EXPIRED` 横幅 | 三级目标解析器存在可用健康目标 | `sendCommand(hostId, SwitchExecutor { task_id, target, channel_id, enable_safe_switchback: false })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在切换至推荐执行器…`；`> 5 s` 浮现 `[转入离线密文信箱排队]` / `[取消并恢复草稿]` | 失败保持 `PausedStandby` 不丢原上下文与 Composer 草稿并呈 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 额度健康条固定于左栏 `240px` 底部，点击弹出 `<ResponsiveOverlay desktopVariant="popover" />`；配置在 `Host Doctor & Settings` 抽屉内分节展示 | 移动端左栏抽屉底部与横幅内均可展开额度明细 Bottom Sheet（`overscroll-behavior: contain`）；横幅一键切换钮高度 `>= 48px` |
| **键盘 / 焦点 / 软键盘** | `Esc` 栈顶关闭额度 Popover 并归还焦点；阈值数字输入与百分比使用 `tabular-nums` | 阈值输入框字号 `>= 16px`、禁 `autoFocus`、全热区 `>= 44×44px` |
| **破坏性确认** | 删除自定义等价组使用内联 `Arm-to-Confirm`（内置 `opus-5.5` 支持重置默认，不可误删为空） | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 等价组/降级链表单启用 `<ResponsiveOverlay isDirty />` 防误关确认（`[继续编辑]` / `[放弃修改]`）；点击横幅一键切换执行器前后按 `hostId + taskId` 100% 保留未发送 Composer 草稿与未提交 Diff 评论 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与手机端同时看到 `RATE_LIMIT_EXHAUSTED` 横幅并几乎同时点击 `[一键切换同等价组执行器]` | 宿主机单写 Actor 经状态锁与 `cmd_dedup_log` 保证仅执行一次切换；第二端收到 `ExecutorSwitched` 后立即平滑收起过期报错横幅并同步切至新执行器流，零重复建会话 |
| 某 `Channel` 额度处于 `82% Warning` 触发 `Shared Quota Guard`，随后窗口重置回落到 `10% Healthy` | 收到新的 `QuotaUpdated` 后宿主机立即解除 `Shared Quota Guard` 节流标志，左栏条由琥珀平滑回绿，零需重启 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `EquivalenceGroup { id: String, display_name: String, members: Vec<ExecutorTriple>, #[serde(default)] builtin: bool }`；
  - 新增 `QuotaSnapshotDto { harness: HarnessKind, channel_id: String, usage_pct: f32, health: QuotaHealth, #[serde(default)] resets_at_ms: Option<i64>, updated_at_ms: i64 }`（由 `S-18` `StoredQuotaSnapshotRecord` 映射）；
  - `EffectiveSettings` 增量补齐 `#[serde(default)] equivalence_groups: Vec<EquivalenceGroup>` 与 `#[serde(default = "default_quota_warning_pct")] quota_warning_pct: u8`（缺省返回 `80`，绝不退化为 `0`）；
  - `HostSettingsPatch` 按既有局部补丁规范增量补齐 `#[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)] equivalence_groups: Option<Vec<EquivalenceGroup>>` 与 `#[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)] quota_warning_pct: Option<u8>`（确保 `S-07` 旧补丁不误清空等价组或归零阈值）；
  - `ProjectSummary` 增量补齐 `#[serde(default)] fallback_chain: Vec<ExecutorTriple>`；`ClientCommand::UpdateProjectSettings` 增量补齐 `#[serde(default, skip_serializing_if = "Option::is_none")] #[ts(optional)] fallback_chain: Option<Vec<ExecutorTriple>>`（确保 `S-08` 局部更新不覆盖降级链）；
  - `ClientBridge` 增量公开只读查询 `listQuotas(hostId: string): Promise<QuotaSnapshotDto[]>`；
  - 复用 `DomainEvent::QuotaUpdated`、`ErrorCode::{RateLimitExhausted, HarnessAuthExpired, InvalidHostSettings, InvalidProjectConfig}`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，直接复用 `projects.fallback_chain_json`（`0001_host_init.sql` 第 51 行已冻结）、`host_settings` 与 `quota_snapshots` / `replica_quotas`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `RATE_LIMIT_EXHAUSTED` | （`S-18` 引入，本切片全闭环）真实配额 100% 耗尽 | `当前执行器订阅配额已耗尽，任务已安全挂起` | `[一键切换同等价组执行器]` / `[按项目降级链切换]`（全耗尽时展示重置倒计时） |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-20-quota-tiers-and-shared-guard`：演示 `< 80% Healthy` → `85% Warning`（触发 `Shared Quota Guard` 节流并显露左栏琥珀态与明细 Popover/Sheet）→ `100% Exhausted` 完整三态跃迁；
- [x] `scenario-20-false-rate-limit-zero-switch`：注入上游 `503` / 代理抖动（`TransientNetwork`），断言系统仅执行有限退避重试、**0 次误发 `RATE_LIMIT_EXHAUSTED`、0 次误切换执行器**；
- [x] `scenario-20-three-tier-resolution-and-settings`：验证三级目标解析器（同池备用 `Channel` → 同 `opus-5.5` 等价组最健康 `Harness` → 项目 `Fallback Chain` → 全耗尽倒计时）以及设置中心 `Equivalence Group` 与项目 `Fallback Chain` 独立编辑与 `isDirty` 保护。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `quota_router` 三级解析、`Shared Quota Guard` 降频判定、假限流 0 误切退避矩阵、`host_settings` & `projects.fallback_chain_json` 持久化、双端并发单赢家收敛 `record_converged_dedup`）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（0 warnings）+ `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移（75/75 绑定与 barrel 完整对齐）+ `cc-client-wasm` `gzip -9 = 375,596 B < 409,600 B` + `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，`s07`/`s08`/`s19`/`s20` 共 25/25 实机用例全部通过）：
  - [x] 零横向溢出、零 `console.error`、`ZERO_PROD_LEAK_PASS`、所有百分比与倒计时具 `tabular-nums`
  - [x] 严格隐藏 `S-21` 顶栏手动热切 Popover / `/handoff`、`S-22` 外部会话区、`S-23` Goal 2.0 HUD 与 `S-30` 全局额度大盘（`CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`71bcd8b`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（0 缺陷 · [S-20 Spec Reviewer R3](conversation://51df83a4-b974-4387-867b-b62c238bc534)；历次修复闭环 R1 `73f97337` / R2 `ca0add2a` 全部 9 项规格问题）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（0 违规 · [S-20 Standards Reviewer R3](conversation://f4fd0273-9d82-4cb0-95a3-27a9407099d2)；历次修复闭环 R1 `9eb00db7` 全部 5 项规范问题及 R2 `60c56c7c` 建议优化）
- **视觉截图抽检结论（4 象限）**：`PASS` — 已高清复检 8 张 `@2x` 实机截图（`s20-quota-bar-and-settings-{desktop,ios}-{dark,light}.png` 与 `s20-rate-limit-switch-recovery-{desktop,ios}-{dark,light}.png`）：桌面端左栏底部 `240px` 紧凑额度条与向上翻转 Popover 完整落于视口内、零裁剪、零溢出；iOS Bottom Sheet 手柄、双主题对比度、`tabular-nums` 倒计时、`>= 48px` 主切换钮与未发草稿 100% 保留均达标，零未来占位桩。
