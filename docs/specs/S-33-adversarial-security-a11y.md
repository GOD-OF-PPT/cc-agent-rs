# 微切片规格卡：`S-33 · 全栈对抗安全审计、故障注入回归套件、宿主机安全基线自检与四象限无障碍总检`

- **切片编号**：`S-33`
- **覆盖主流场景（`UC`）**：`UC-01`–`UC-16`（全系统对抗性安全与容错防线终检：涵盖 L0/L1 E2EE 帧篡改/截断/重放、中继 `8 MiB` 密文信箱洪水与零明文审计、已吊销设备 `< 100 ms` 强制断流与离线拒收、文件/Diff/资产路径穿越与符号链接逃逸、`rmcp` 跨任务越权、30+ 混淆高危命令护栏、`SecretRedactor` 全事件类型覆盖检查，以及「宿主机安全基线自检」诊断面板与覆盖全部 `M0`–`M4` 界面的四象限无障碍/键盘/IME 回归总检，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/roadmap-rs.md](../roadmap-rs.md) §3 `M5`）
- **受控功能边界（Non-Goals 红线）**：`B-01`–`B-07`, `CS-10`, `CS-12`（安全自检仅做宿主机本地权限与加密/护栏健康核验及一键收紧数据目录权限，绝不引入云端安全扫描代理或上传任何用户数据；所有对抗测试用例中的模拟敏感凭据必须采用拆段拼接构造，**严禁在源码、测试或日志中遗留任何完整字面量密钥前缀**；本切片严禁提前渲染 `S-34` 只读 v1 项目清单导入助手与 7 天影子压测切流核对单）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限无障碍与安全自检实机截图及双轴 `/review` 签收单）
- **所属里程碑**：`M5`（1/2，闭环 **`CS-10` & `CS-12` 零高危对抗安全与四象限无障碍总检**）
- **前置依赖切片**：`S-02`, `S-04`, `S-05`, `S-10`, `S-24`, `S-29`, `S-30`, `S-31`, `S-32`
- **状态**：`Signed-Off`
- **预计代码增量**：`~1,100 LoC`（`crates/cc-transport/tests/s33_wire_adversarial.rs`、`bins/cc-relay/tests/s33_relay_mailbox_adversarial.rs`、`crates/cc-engine/src/security_audit.rs`、`crates/cc-engine/tests/s33_adversarial_security_audit.rs`、`apps/client/src/features/settings/SecurityPostureSection.tsx`、`apps/client/e2e/s33-adversarial-security-a11y.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-adapters/src/{claude.rs,mock.rs}`、`crates/cc-client-wasm/src/lib.rs`、`crates/cc-transport/tests/s33_wire_adversarial.rs`、`bins/cc-relay/tests/s33_relay_mailbox_adversarial.rs`、`crates/cc-engine/src/{security_audit.rs,stream_pump.rs,lib.rs}`、`crates/cc-engine/tests/s33_adversarial_security_audit.rs`、`apps/client/src/bridge/`、`apps/client/src/features/settings/`、`apps/client/e2e/s33-adversarial-security-a11y.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **`Host Doctor & Settings` 统一设置中心正式解锁「安全基线自检（`SecurityPostureSection`）」**：
    - 展示宿主机实时 6 项安全体征卡片（全部行容器 `min-width: 0`，计数与时间戳 `tabular-nums`）：① 第 0 层高危命令护栏（30+ 规则，不可关闭）；② 敏感凭据脱敏引擎（`SecretRedactor` 自检通过）；③ 本地数据目录与密钥文件权限（Unix `0700`/`0600`；Windows 11 `%USERPROFILE%\.cc-agent-rs` 用户独占 ACL，过宽时呈琥珀预警并提供一键 **`[一键收紧目录权限]`**）；④ E2EE 零知识中继验证态；⑤ 已授权与已吊销设备审计计数（直跳已授权设备管理）；⑥ `rmcp` 任务作用域与 Worktree 路径隔离守卫；
    - 顶栏提供 **`[重新运行安全自检]`** 按钮（走标准三段延迟包络）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：只读 v1 项目清单导入助手与 7 天双轨影子压测切流核对单（`S-34`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **全栈对抗安全与故障注入自动化红蓝回归套件（零高危漏洞）**：按 Workspace DAG 分别在 `cc-transport`（`s33_wire_adversarial.rs`）、`bins/cc-relay`（`s33_relay_mailbox_adversarial.rs`）与 `cc-engine`（`s33_adversarial_security_audit.rs`）落地覆盖全链路攻击面的自动化对抗测试集：
   - **线缆与密码学攻击（`cc-transport`）**：翻转 36B 路由头、密文体或 Poly1305 标签任意比特 → 100% 返回 `FrameIntegrityFailed` 且 0 panic；超限帧（`> MAX_FRAME_CIPHERTEXT_LEN` `4 MiB` 或解压超 `MAX_DECOMPRESSED_PAYLOAD_LEN` `16 MiB`）在内存分配前即拒止防 OOM；重复 `client_cmd_id` 重放幂等去重；伪造 `host_id` / 未授权公钥信封拒收；
   - **中继信箱洪水与零明文审计（`bins/cc-relay`）**：单宿主机离线密文洪水超 `8 MiB` 精确命中 `MAILBOX_QUOTA_EXCEEDED` 且 0 影响同中继其他宿主机、0 `redb` 损坏；对 `redb` 原始磁盘文件字节与 VAPID 推送载荷执行全量明文扫描，断言 `0` 条业务标题/指令/密钥明文；
   - **秒级吊销与离线拦截**：吊销 `AuthorizedClient` 后 `< 100 ms` 切断其全部活跃流（`DeviceRevoked`）并永久拒收该公钥预埋在离线信箱中的一切待执行密文；
   - **宿主机沙箱、路径穿越与跨任务越权（`cc-engine`）**：对 `readTaskArtifact`、本地 MCP `read_artifact` / `write_artifact`（`mcp_server.rs`）、`uploadAsset`、`getDiffViewport`、`registerProject` 注入 `../`、`..\\`、绝对路径、NUL 字节与符号链接逃逸 → 100% 拦截；`mcp-stdio --task <A>` 试图读取/派发/升级 `<B>` → 100% 拒绝；30+ 混淆危险命令（含多层 `sh -c`、`$()`、反引号、PowerShell UTF-16LE `-EncodedCommand`）在 `FullAuto`、Goal Mode 与 Cron 下 100% 硬拦截（`COMMAND_BLOCKED_BY_HOST_GUARD`）；遍历全部 `DomainEvent` 变体与 FTS5 `searchable_text` 断言 `SecretRedactor` 0 泄漏。
2. **宿主机安全基线自检面板与跨平台一键权限收紧**：用户在「环境体检与设置中心」实时查验宿主机安全体征；若本地 `~/.cc-agent-rs`（Windows 11 为 `%USERPROFILE%\.cc-agent-rs`）数据目录权限过宽，点击 `[一键收紧目录权限]` 立即通过 `TightenDataDirPermissions` 原子收紧（Unix 设为 `0700` / `0600`；Windows 11 收紧为当前用户独占 ACL 并于失败时提供 `icacls` 手动修正命令复制），即时刷新核验通过。
3. **四象限全界面无障碍与交互合规终检**：Playwright 自动化遍历 `Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light` 四象限下的全部已解锁视图（配对、体检设置、项目/任务树、工程流、审批、Diff、PTY、团队/监督、设计稿、Cron、统一收件箱、7 列看板、`⌘K`、Face ID 锁屏），验证 WCAG AA 对比度、`:focus-visible` 焦点环、纯键盘 Tab/方向键、`Esc` 栈式关闭 0 误断、ARIA 角色标签、iOS `>= 44×44px` 热区与 `>= 16px` 输入框及中文 IME 组字零误发。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（尚未执行安全自检）** | 首次加载设置且尚无缓存安全体征快照 | 呈现 `<EmptyState />` + 单主钮 `[运行安全基线自检]` | `点击立即核验宿主机安全护栏、脱敏引擎、目录权限与设备授权状态` | 点击运行自检 |
| **2. `Loading`（执行安全自检 / 收紧目录权限中）** | 触发 `getSecurityPosture` 或 `TightenDataDirPermissions` | `<Skeleton />` 或行内三段延迟包络（`0–150 ms` 静默锁 / `150 ms–5 s` 阶段文案 / `> 5 s` 逃生舱） | `正在核验宿主机安全基线与文件权限…` / `正在收紧本地数据目录权限至用户独占…` | 渲染最新 6 项体征结果 |
| **3. `Ready`（6 项安全基线全部通过 / 含权限预警）** | 返回 `SecurityPostureReport` | 6 项检查卡片（`min-width: 0`）：全绿呈 `<Badge tone="success">安全基线已通过 (6/6)</Badge>`；目录权限过宽呈琥珀 `<Badge tone="warning">建议收紧权限</Badge>` + `[一键收紧目录权限]` | `6/6 项宿主机安全基线核验通过（第 0 层护栏已强制启用）` | 重新运行自检或一键收紧权限 |
| **4. `Optimistic / Streaming`（权限收紧收敛）** | 点击 `[一键收紧目录权限]` 宿主机执行完成 | 卡片平滑转为通过态并更新时间（`tabular-nums`） | `已将本地数据目录收紧为用户独占权限（Unix 0700/0600 或 Win11 独占 ACL）` | 自动刷新体征快照 |
| **5. `Offline-Queued`（离线只读缓存）** | 宿主机离线时打开安全自检区 | 展示上次缓存体征并标注离线时间；`[重新运行安全自检]` 与 `[一键收紧目录权限]` 置 `Guarded`（需宿主机在线实检） | `宿主机离线，当前展示上次核验缓存（恢复在线后可重新执行自检）` | 宿主机上线后解锁 |
| **6. `Error-Recoverable`** | 收紧权限因 OS 权限不足失败（`DATA_DIR_CHMOD_FAILED`）或查询失败 | 呈 `<ErrorBanner stacked />`（三要素）+ 按 OS 给出手动终端修正命令一键复制（macOS/Linux `chmod 700`；Win11 `icacls`） | `无法自动修改数据目录权限，请在宿主机终端执行推荐修正命令后重检` + `[复制修正命令]` | 手动修正后重检 |
| **7. `Guarded / Disabled`** | 宿主机离线或处于 `IncompatibleMajor` 主版本不兼容态 | 按钮置 `<Button disabledReason="..." />` | `宿主机离线，恢复在线后可执行实时安全基线核验` / `宿主机主版本不兼容，请先升级两端后再执行安全基线核验` + `[查看升级指引]` | 宿主机上线或升级两端后解锁 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `重新运行安全基线自检` | 设置中心「安全基线」区 | 宿主机在线 | `ClientBridge::getSecurityPosture(hostId)` | `< 150 ms` 无转圈直出；`150 ms–5 s` 行内阶段文案；`> 5 s` 浮现 `[取消并保留上次核验缓存]` / `[重试自检]` | 失败保留上次缓存并呈 `<ErrorBanner />` |
| `一键收紧目录权限` | 目录权限预警卡片 | 宿主机在线且 `dataDirPermissionsTight === false` | `sendCommand(hostId, TightenDataDirPermissions)` | `< 150 ms` 静默锁；`150 ms–5 s` `正在收紧本地数据目录权限…`；`> 5 s` 取消逃生舱 | 失败呈 `<ErrorBanner />` 与手动命令复制 |
| `管理已授权与已吊销设备` | 设备审计计数卡片 | 已选定宿主机 | 跳转打开 `AuthorizedDevicesOverlay` | `< 16 ms` 打开并聚焦 | 无副作用 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 统一设置中心内双列/紧凑检查项列表（`min-width: 0`、路径经 `<MiddleTruncate />` + `translate="no"`） | 设置 Bottom Sheet 内单列卡片（`min-width: 0`），所有动作按钮热区 `>= 44×44px`，无水平溢出 |
| **键盘 / 焦点 / 软键盘** | 全部 6 项卡片与操作按钮具备 `:focus-visible` `2px` 焦点环与语义 `aria-label` | 禁用 `autoFocus`；全页面通过 iOS 触摸与字号自动总检 |
| **破坏性确认** | 安全自检与权限收紧均为保护性增强操作，无数据破坏风险 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 运行安全自检绝不影响设置中心其他未保存表单的 `isDirty` 草稿 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与 iPhone 同时点击 `[一键收紧目录权限]` | 宿主机单写 Actor 按 `client_cmd_id` 顺序幂等执行，第二次调用观测权限已为 `0700/0600` 平滑收敛返回通过态并同步更新双端 |
| 安全自检页面开启期间另一终端吊销某旧设备 | 监听 `AuthorizedClientUpdated` 实时刷新已授权/已吊销计数，0 陈旧残留 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `SecurityCheckStatus`（`Pass` / `Warn` / `Fail`）、`SecurityCheckItem { id: String, title: String, status: SecurityCheckStatus, detail: String, #[serde(default)] remediation_cmd: Option<String> }` 与 `SecurityPostureReport { host_id: String, checked_at_ms: i64, passed_count: u32, total_count: u32, data_dir_path: String, data_dir_permissions_tight: bool, active_device_count: u32, revoked_device_count: u32, checks: Vec<SecurityCheckItem> }`；
  - `ClientCommand` 新增 `TightenDataDirPermissions`；
  - `DomainEvent` 新增 `SecurityPostureUpdated { report: Box<SecurityPostureReport> }`（同步覆盖全部 4 处 `SecretRedactor` 脱敏匹配分支）；
  - `ClientBridge` 新增只读查询 `getSecurityPosture(hostId: string): Promise<SecurityPostureReport>`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**（`SUPPORTED_USER_VERSION` 维持 `2`）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `DATA_DIR_CHMOD_FAILED` | OS 文件系统拒绝自动修改数据目录权限 | `无法自动收紧本地数据目录权限，请在宿主机手动调整` | `[复制修正命令]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-33-security-posture-warn-and-tighten`：打开「环境体检与设置中心 → 安全基线」展示目录权限过宽预警 → 点击 `[一键收紧目录权限]` → 断言 `6/6` 项全部绿灯通过，离线态正确置 `Guarded`；
- [x] `scenario-33-full-surface-a11y-and-escape-isolation`：在四象限依次遍历主工作台、统一收件箱、7 列看板、`⌘K` 面板、设置与安全基线面板，断言 WCAG 对比度、ARIA 语义、`:focus-visible`、纯键盘导航、`Esc` LIFO 关闭 0 误断运行中任务、中文 IME 组字 0 误发、iOS 热区 `>= 44×44px` 与输入 `>= 16px`。

### 6.2 自动化验收命令与断言
- [x] Rust 对抗安全套件：`cargo test --workspace -- --test-threads=2` 100% 通过（含 `s33_wire_adversarial`、`s33_relay_mailbox_adversarial` 与 `s33_adversarial_security_audit` 覆盖帧篡改、超限帧拒止、重放、8 MiB 洪水、零明文、秒级吊销、文件及 MCP `read_artifact`/`write_artifact` 路径/符号链接逃逸、`rmcp` 越权、30+ 混淆危险命令与全事件 `SecretRedactor` 审计）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B` + `ZERO_BANNED_CRATES_PASS` + `ZERO_SECRET_PREFIX_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 全界面零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 热区 `>= 44×44px`、输入字号 `>= 16px`
  - [x] Zero-Stub 断言：`S-34` 未来入口（`导入 v1 项目清单`、`7 天影子压测与切流`）**0% 渲染**

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`22fc61dfbcb0b27870b9a55b26c610dce8d196eb`
- **Spec Reviewer（对照本规格卡）**：`PASS`（`0` 缺陷，[S-33 Spec Reviewer R2](conversation://d30f048a-3ab5-459b-b13a-67da9d4450a5)）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（`0` 违规，[S-33 Standards Reviewer R2](conversation://b4710e33-0cd6-4ef8-87d3-704fa0ea3399)）
- **视觉截图抽检结论（4 象限）**：`PASS`（已高分辨率目视核验全部 12 张 `@2x` 截图：`s33-security-warn-{desktop,ios}-{dark,light}.png`、`s33-security-pass-{desktop,ios}-{dark,light}.png`、`s33-a11y-sweep-{desktop,ios}-{dark,light}.png`；暗/浅双主题 WCAG 2.1 AA 对比度 `>= 4.5:1`、6 项安全体征卡布局清晰、`tabular-nums` 与 `<MiddleTruncate />` 排版无裁切无溢出、移动端热区 `>= 44×44px`、`S-34` 未来入口 0% 渲染）
- **签收模式**：用户授权 `/goal` 自动签收并持续推进（`33/34`）
