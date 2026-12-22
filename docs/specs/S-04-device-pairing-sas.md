# 微切片规格卡：`S-04 · 首次启动配对向导、全网 SAS 指纹核验与设备秒级吊销`

- **切片编号**：`S-04`
- **覆盖主流场景（`UC`）**：`UC-01`（见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-04`（纯点对点 `Ed25519` 公钥 SAS 信任，严禁引入中心化账号/邮箱密码登录体系）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M0`
- **前置依赖切片**：`S-01`, `S-02`, `S-03`
- **状态**：`Grilled & Approved（v1.0）`
- **预计代码增量**：`~750 LoC`（`cc-daemon pair` CLI、配对协议状态机、`apps/client/src/features/pairing/`）
- **涉及包与目录**：`bins/cc-daemon/`、`crates/cc-client-core/`、`apps/client/src/features/pairing/`、`apps/client/e2e/s04-pairing.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - 生产根路由 `/` 无配对空态新增真实主 CTA **`[配对第一台宿主机]`**；
  - 配对向导浮层（`<ResponsiveOverlay />`：桌面居中 Modal / iOS Bottom Sheet）：支持粘贴/扫描 `cc-agent://pair?v=2&...` URI 或输入 8 位短配对码 + 设备别名输入 + 6 位 SAS 指纹核对态；
  - 顶栏已配对 `Host` 下拉与「已授权设备管理」抽屉：展示本机与全部已配对 `AuthorizedClient` 列表，提供 **`[吊销此设备]`**（`<Button armToConfirm />` 二次武装）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - 离线密文信箱队列与四级 RTT 路由细则（`S-05`）、无气泡会话流（`S-06`）、环境体检与统一设置（`S-07`）、左栏项目树（`S-08`/`S-09`）、右栏检查器（`S-14`）、看板与 `Cmd+K`（`S-30`/`S-31`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **冷启动零门槛配对（`UC-01` / `FD-6`）**：用户在 Mac 或 Win11 终端执行 `cc-daemon pair`，终端输出二维码（内含 `cc-agent://pair?v=2&...`）、8 位一次性短码与 `5 分钟` 倒计时；用户在桌面客户端或 iPhone 主屏幕 PWA 点击 `[配对第一台宿主机]`，扫码或输入短码后双端完成临时 `X25519` ECDH 握手，同步展示 `tabular-nums` **6 位大号 SAS 数字指纹**；**宿主机端人工按下确认后**，写入 `authorized_clients` 并进入已配对状态。
2. **防爆破与防中间人安全闭环**：配对短码 `5 分钟` 自动过期、单次消费即焚、连续输错 `3` 次立即作废；核对阶段点击 `[指纹不一致，中止配对]` 立即销毁临时密钥并记录审计日志。
3. **丢失设备秒级吊销闭环**：在「已授权设备」列表对任意其他设备触发 `Arm-to-Confirm`（3 秒武装确认）吊销后，宿主机立即更新 `authorized_clients.revoked_at_ms`、强断开该设备所有活跃连接；被吊销端瞬时收到 `DEVICE_REVOKED` 提示并退回干净未配对引导态。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（标准 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（空态）** | 尚无已配对宿主机 | 居中 `<EmptyState />` + 唯一主 CTA + 底部 `gordonhu2025@gmail.com` | 标题：`尚未配对宿主机`；说明：`在宿主机运行 cc-daemon pair 后扫码或输入 8 位短码即可建立零知识加密连接。`；按钮：`配对第一台宿主机` | 点击主 CTA 打开配对向导 |
| **2. `Loading`（寻址握手）** | 提交配对码连接宿主机 | `<Button loading loadingDelayMs={150} />`：`0–150ms` 无转圈防连击，`150ms–5s` 行内阶段文案 | `正在协商端到端加密通道…` | 进入 SAS 指纹核验步 |
| **3. `Ready`（已配对设备列表）** | 至少存在 1 台已配对宿主机 | 顶栏宿主机胶囊 + 已授权设备列表卡片（标明「当前设备」`<Badge />`、形态图标、配对时间） | 设备行动作：`吊销此设备`；顶栏新增：`配对新设备` | 自由管理或进入会话 |
| **4. `Optimistic / Streaming`** | 等待宿主机人工点击确认 6 位 SAS | 居中 6 位等宽 `tabular-nums` SAS 码（如 `482 917`）+ `5 分钟` 倒计时秒表；`> 5 s` 保持非阻塞取消入口 | `请在宿主机终端确认相同指纹：482 917` ｜ `[取消配对]` | 宿主机确认 → 自动关闭向导并高亮新宿主机 |
| **5. `Offline-Queued`** | 不适用（首次配对需宿主机在线完成实时 SAS 握手） | 配对阶段宿主机不可达时直转 `Error-Recoverable` 提示确认 `cc-daemon` 已运行 | `无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通` | 检查宿主机后点击 `[重试连接]` |
| **6. `Error-Recoverable`** | 短码过期/输错 3 次作废、SAS 拒绝或本机已被吊销 | `<ErrorBanner />`（三要素：摘要 + 宿主机标识 + 一键动作） | `配对码已失效（超 5 分钟或输错达上限），请在宿主机重新运行 cc-daemon pair` + `[重新输入配对码]` | 点击清空错误保留输入框焦点重新配对 |
| **7. `Guarded / Disabled`** | 配对码格式未满 8 位/非合法 URI，或试图吊销「当前正在使用的唯一设备」 | 停顿 `200 ms` 行内预检提示；提交钮 `disabledReason` 明确标注 | `请输入 8 位短配对码或完整 cc-agent://pair 链接`；当前设备吊销禁用提示：`当前设备无法吊销自身，请使用其他已授权设备或宿主机终端吊销` | 补全合法格式后自动启用 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` / 本地命令 | 本地乐观态与三段延迟包络 | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `配对第一台宿主机` | `/` 空态 | 无 | 打开配对 `<ResponsiveOverlay />` | `160ms` 入场，桌面聚焦输入框（iOS 禁 `autoFocus`） | `Esc` 干净关闭并归还焦点 |
| `开始验证指纹` (`Enter`) | 配对向导第 1 步 | `200ms` 校验 URI / 8 位 Base32 码 + 非空设备别名 | 发起临时 ECDH 握手至宿主机 | `<150ms` 静默锁防连击；`150ms–5s` 显露 `正在协商端到端加密通道…`；`>5s` 提供 `[取消并修改配对码]` | 失败保留已填设备别名与配对码，下方渲染 `<ErrorBanner />` |
| `指纹不一致，中止配对` | 配对向导第 2 步 | 处于 SAS 等待态 | 立即中止握手并销毁临时密钥 | `<16ms` 关闭等待态并提示安全中止 | 返回第 1 步清空旧码 |
| `吊销此设备` (`Arm-to-Confirm`) | 已授权设备抽屉 | 非当前唯一设备 | `sendCommand(hostId, RevokeAuthorizedClient)` | 首次点击武装 `3s` 红底「再次点击确认吊销」；二次点击立即乐观灰化该设备行 | 失败恢复列表项并呈 `<ErrorBanner />` |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（`1440×900`） | 移动端（iOS PWA `390×844`） |
|---|---|---|
| **向导与设备管理形态** | 居中 `480px` Modal + Focus Trap | 底部 Bottom Sheet（`36×4px` 拖拽手柄、`overscroll-behavior: contain`） |
| **输入方式与字号** | 粘贴 URI / 键盘输入 8 位码（`14px`） | 支持摄像头扫码（权限拒绝自动平滑降级粘贴/手输），输入框硬性 `>= 16px`、按钮 `>= 48px` |
| **破坏性确认** | `Arm-to-Confirm`（3s 复位，`Esc` 立即取消） | `Arm-to-Confirm`（大热区 `>= 48px`，单手防误触） |
| **脏表单防误关（`CS-07`）** | 处于 SAS 等待或已输入配对信息时按 `Esc`/点遮罩触发 `[继续配对]` / `[放弃]` 确认 | 下滑抽屉或点遮罩同样触发内联确认，防止手滑打断正在核对的 SAS |

### 4.2 多端并发与安全竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 攻击者暴力猜解 8 位短码 | 宿主机计数连续失败 `3` 次立即作废该 `pairing_slot_id` 并返回 `PAIRING_TOKEN_EXPIRED` |
| A 设备正在操作，B 设备将其吊销 | 宿主机秒级掐断 A 的会话流并下发关闭码 `DEVICE_REVOKED`；A 端立即清空该 Host 在线态、保留未发草稿只读提示并展示 `<ErrorBanner />` |
| 同一配对码被两个设备同时扫码 | 宿主机单次消费原子锁，仅先完成 ECDH 握手者进入 SAS 步，后者即刻收到 `PAIRING_TOKEN_EXPIRED` |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **使用已有 `v2.0` 协议与表**：`authorized_clients`、`ClientCommand::RevokeAuthorizedClient`、配对握手载荷 `PairingOfferV2`（见 `FD-6`）。
- **新增/使用结构化 `ErrorCode`**：`PAIRING_TOKEN_EXPIRED`、`PAIRING_SAS_MISMATCH`、`DEVICE_REVOKED`、`PAIRING_HOST_UNREACHABLE`。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `PlaywrightFixtureBridge`）
- [x] `scenario-04-pair-happy`：空态 → 输入 8 位短码（`4K9M7P2X`）→ 展示 6 位 SAS `482 917` → 模拟宿主机确认 → 展示已配对主机与设备列表；
- [x] `scenario-04-pair-expired-and-sas-reject`：短码 5 分钟过期（`EXPRD008`） / 3 次错误作废 / 宿主机拒绝 SAS 的 `<ErrorBanner />` 与输入保真恢复（含 `S10W5500` `> 5s` 逃生舱）；
- [x] `scenario-04-revoke-device`：二次武装吊销另一台设备成功移出列表；模拟当前设备被远端吊销立即弹 `DEVICE_REVOKED` 并阻断后续指令。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` **`78/78`** 全绿（含 `cc-engine::s04_pairing` `4/4`、`cc-daemon` `3/3`、`cc-client-core::s04_client_pairing` `1/1`，覆盖 3 次错码作废、单次消费、SAS 一致性、吊销后即拒在线帧与离线密文验签）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings`（`0` warnings）+ `npm run typecheck`（`0` errors）+ `npm run check:standards`（`0` violations）+ `ts-rs` 49 份绑定零漂移 + 生产构建 `ZERO_PROD_LEAK_PASS` + Vitest `4/4` 文件 `23/23` 全绿
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`，全套 `14/14` 通过，终版 `s04-pairing.spec.ts` `9/9` 复跑 `26.8s` 通过）：
  - [x] 零横向溢出、`0` `console.error` / `pageerror`、iOS 输入 `>= 16px`、热区 `>= 44×44px`（破坏性按钮 `>= 48px`）
  - [x] SAS 等待态按 `Esc` 触发 `isDirty` 防误关确认；吊销按钮首次点击不触发命令，`Esc` 复位，二次点击触发吊销

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`181ef85837cbcc2f9d5382be34cd70e0905a1d76`（`181ef85`）
- **Spec Reviewer（对照本规格卡）**：`PASS (Missing/Stubbed: 0, Scope Creep: 0, Incorrect: 0)` — 独立子 Agent `56c37c2c-3164-4a29-b9ec-61b2b6c175b2`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS (Hard Violations: 0, Judgement Calls: 1 — 仅含 S-05 传输事件 `ts-rs` 演进备忘)` — 独立子 Agent `8b1add13-00de-4462-97bb-d0545dc136a0`
- **四象限视觉截图抽检结论**：`PASS（Desktop 1440×900 Dark/Light + iOS 390×844 Dark/Light 8 张 @2x 实机截图已目视复核，零溢出、按钮对齐、iOS >= 48px 热区与 >= 16px 输入字号全达标，附于 s04-pairing-review.md 待用户 Q5 签收）`
