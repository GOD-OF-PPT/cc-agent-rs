# 微切片规格卡模板：`S-XX · <切片名称>`

> **使用铁律（`CODING_STANDARDS.md#CS-01`）**：每个原子微切片在动工写第一行代码前，必须复制本模板至 `docs/specs/S-XX-<slug>.md` 并完整填满 7 个章节（无适用项须显式写明“不适用及原因”，禁止留空）。

- **切片编号**：`S-XX`
- **覆盖主流场景（`UC`）**：`UC-XX（见 docs/scenarios-and-boundaries.md）`
- **受控功能边界（Non-Goals 红线）**：`B-XX（明确本切片严格不越界做的事）`
- **切片类型（`Q5` 门禁）**：`UI-Visible（需呈交四象限截图待用户签收） | Headless-Foundation（双轴 /review 全绿连贯推进）`
- **所属里程碑**：`M0 / M1 / M2 / M3 / M4 / M5`
- **前置依赖切片**：`S-XX, ...`
- **状态**：`Draft | Grilled | In Progress | Verified`
- **预计代码增量**：`~300–800 LoC`
- **涉及包与目录**：`crates/...`, `bins/...`, `apps/client/...`
- **本切片新增显露的 UI 控件（100% 闭环）**：列出本切片首次出现在 DOM 中的按钮、面板、Tab、快捷键
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：列出画板上有、但本切片绝不可渲染假壳的入口（注明归属后续哪张 `S-YY`）

---

## 一、 用户旅程与完成定义（User Journey & Goal）

用 3–5 句话描述用户从触发到闭环的完整可观测旅程，以及本切片合入后系统获得的**真实可验证新能力**（而非内部代码重构描述）。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（空态）** | | `<EmptyState />` | | |
| **2. `Loading`（首载/预热）** | | 本地缓存直出 / 阶段提示 | | |
| **3. `Ready`（就绪态）** | | | | |
| **4. `Optimistic / Streaming`** | | 三段延迟包络（`0–150ms` 无转圈防连击 / `150ms–5s` 行内阶段文案 / `>5s` 双逃生舱）+ 流式 `<32px` 粘性追底与 `userToggled` 免疫 | | 确认上屏、入信箱或取消逐字还原草稿 |
| **5. `Offline-Queued`** | 宿主机离线 | 离线密文信箱徽标 + 撤回按钮 | | 撤回或宿主机上线 ACK |
| **6. `Error-Recoverable`** | | `<ErrorBanner />`（三要素） | 摘要 + 宿主机/执行器 + 一键动作 | |
| **7. `Guarded / Disabled`** | 权限/互斥锁阻断 | 禁用态 + 明确原因说明 | | |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

界面上渲染的**每一个**可交互控件均须登记在此表；未登记或未接通闭环者严禁渲染：

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| 示例：`批准并执行` (`⌘↵`) | 审批卡 | `updatedInput` JSON `200ms` 预检合法且未过时 | `sendCommand(hostId, ApproveCommand)` | `<150ms` 静默锁防连击；`150ms-5s` 行内阶段文案；`>5s` 显露 `[转入离线信箱]/[取消并恢复草稿]` | 恢复按钮、逐字保留草稿并呈现 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 紧凑 `28/32px` · Popover / Modal | `>= 44/48px` · Bottom Sheet (`overscroll-behavior: contain`) |
| **键盘 / 焦点 / 软键盘** | `:focus-visible` 2px 环 · `Esc` 栈顶退出 · 焦点归还触发器 | 禁用 `autoFocus` · `>= 16px` 输入防缩放 · `visualViewport` 贴合 |
| **破坏性确认** | `Arm-to-Confirm`（3s 复位） | `Arm-to-Confirm` 或底部确认抽屉（拒绝居左、放行居右） |
| **草稿隔离与脏表单保护（`CS-07`）** | `hostId + taskId` 持久化隔离；`isDirty` 浮层按 `Esc`/点遮罩触发内联 `[继续编辑]/[放弃修改]` | `hostId + taskId` 持久化隔离；`isDirty` 抽屉下滑或点遮罩同样触发内联确认防误丢 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 场景 A（例如双端同时操作同一实体） | |
| 场景 B（例如操作中途断网或重连乱序回放） | |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出）**：列出新增 `ClientCommand` / `DomainEvent` / DTO 字段（遵循 `#[serde(default)]`）。
- **新增/变更 SQLite 表或索引**：说明是否触及迁移脚本（严禁向 `event_log` 加同步 FTS5 触发器）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `EXAMPLE_CODE` | | | |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [ ] `scenario-xx-happy`：完整正常主路径
- [ ] `scenario-xx-empty-and-error`：空态、报错三要素与一键恢复
- [ ] `scenario-xx-offline-and-race`：离线排队/撤回与双端并发消解（如适用）

### 6.2 自动化验收命令与断言
- [ ] Rust 垂直 TDD：`cargo nextest run -p <crates>` 100% 通过（仅测公开接口）
- [ ] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs` + `ts-rs` 零漂移
- [ ] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [ ] 零横向溢出（`scrollWidth <= clientWidth`）、零 `console.error` / `pageerror`
  - [ ] 移动端交互热区 `>= 44×44px`、输入字号 `>= 16px`
  - [ ] 关键交互断言（IME 组字不误发 / `Esc` 栈顶关闭 / 焦点归还 / `Arm-to-Confirm` 等）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`<sha>`
- **Spec Reviewer（对照本规格卡）**：`Pending | PASS (0 missing, 0 stubs, 0 scope creep)`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`Pending | PASS (0 hard violations)`
- **视觉截图抽检结论（4 象限）**：`Pending | PASS`
