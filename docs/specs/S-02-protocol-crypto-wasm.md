# 微切片规格卡：`S-02 · L0 36B 线缆帧、AEAD 密码学、ts-rs 绑定与 WASM Worker`

- **切片编号**：`S-02`
- **覆盖主流场景（`UC`）**：`UC-01`, `UC-05`, `UC-16`（见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-04`, `B-07`（纯零知识密码学与跨端帧编解码底座；绝不引入 `cmake` 或 `sqlite-wasm`，iOS 端严守 `< 400 KiB gzip` 体积门禁与 `48 MiB` 三表隔离配额）
- **切片类型（`Q5` 门禁）**：`Headless-Foundation`（双轴 `/review` 全绿可连贯推进至相邻 UI 签收节点）
- **所属里程碑**：`M0`
- **前置依赖切片**：`S-01`
- **状态**：`Grilled & Approved（v1.0）`
- **预计代码增量**：`~750 LoC` Rust（`cc-protocol`、`cc-crypto`、`cc-client-wasm`）+ `ts-rs` 导出脚本与 TS Worker 封装
- **涉及包与目录**：`crates/cc-protocol/`、`crates/cc-crypto/`、`crates/cc-client-wasm/`、`apps/client/src/bridge/generated/`、`apps/client/src/bridge/wasm-worker/`
- **本切片新增显露的 UI 控件（100% 闭环）**：无新增生产界面控件（纯协议、密码学与 PWA Web Worker / IndexedDB 底座）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：全部业务视图、配对向导（`S-04`）与连接徽标（`S-05`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **单一协议真源闭环**：在 `crates/cc-protocol` 落地 `v2.0` 全套跨节点 DTO（`ClientCommandEnvelope`、`ClientCommand`、`EventEnvelope`、`DomainEvent`、`AppError`、`ErrorCode`、`HostCapabilities`、36B 明文路由头与 `256 KiB` `AssetChunk` 分片帧），经 `ts-rs 12.0.1` 自动导出至 `apps/client/src/bridge/generated/`，CI `git diff --exit-code` 验证零手写漂移。
2. **零知识端到端加解密与双端压缩互通**：`crates/cc-crypto` 交付 `DeviceIdentity`（`Ed25519` + `X25519`）、`SessionCipher`（`ChaCha20-Poly1305` AAD 绑定 36B 路由头 + `flags.bit1` Sealed Box 离线信箱封装）、6 位 `BLAKE3` SAS 指纹派生与 `SecretRedactor`（`aho-corasick` + `regex` 零漏脱敏）；Native `zstd(3)` 与 WASM `ruzstd 0.9.1` 100% 字节级互通。
3. **iOS PWA Worker 与三表存储内核闭环（`FD-1`）**：`crates/cc-client-wasm` 编译为 `wasm32-unknown-unknown --release` 且 `gzip -9 < 400 KiB`；Web Worker 侧交付 `pinned_vault`（永不淘汰）+ `hot_projection`（`<= 16 MiB / 15,000` 条）+ `asset_blobs`（`<= 32 MiB`）总 `48 MiB` 任务级 LRU 裁剪引擎。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

本切片为 `Headless-Foundation` 纯底层协议与 WASM 内核，不新增用户可见页面；以下为跨 `ClientBridge` 向未来 UI 层暴露的确定性状态与结构化错误输出契约：

| 状态 | 触发条件 | 精确底层状态输出 | 精确 `ErrorCode` / 文案契约 | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`** | 新设备未生成密钥或 `hot_projection` 无历史 | `DeviceIdentity::generate()` 写入 `pinned_vault` | 无报错，返回空投影快照 | 等待 `S-04` 配对写入 `Host` |
| **2. `Loading`** | PWA 首次拉起 `cc-client-wasm` Web Worker | `WorkerState::Initializing` | `正在初始化加密引擎…`（供上层消耗） | WASM 实例化完成（`< 80 ms`）转 `Ready` |
| **3. `Ready`** | 正常编码/解码 36B 帧、脱敏与 LRU 读写 | `FrameCodec` / `SessionCipher` 正常吞吐 | — | — |
| **4. `Optimistic / Streaming`** | 连续解码 `EventEnvelope` 批量帧或上传 `256 KiB` `AssetChunk` | 按 `stream_kind` 隔离处理，不阻塞 RPC 控制帧 | 进度百分比回调（`0..=100`） | 分片重组完成并 `BLAKE3` 一致 |
| **5. `Offline-Queued`** | `flags.bit1 = 1` Sealed Box 加密入 `pinned_vault` | 生成 `Ed25519` 签名离线信封并持久记录待撤回条目 | — | `S-05` 投递或撤回后清除 |
| **6. `Error-Recoverable`** | AEAD 验签篡改、超大帧 `> 4 MiB`、版本主号不匹配 | 返回结构化 `AppError` 绝不 `panic` | `FRAME_INTEGRITY_FAILED` / `PROTOCOL_MAJOR_MISMATCH` | 丢弃非法帧并通知上层重连或提示升级 |
| **7. `Guarded / Disabled`** | 尝试写入超出 `48 MiB` 配额 | 自动触发任务级 LRU 裁剪冷历史与冷图片，**跳过 `pinned_vault` 与活跃 `taskId`** | — | 裁剪后恢复正常写入 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

不适用前端 UI 控件（`Headless-Foundation`）；以下登记对外暴露的 Rust / WASM / Worker 公开接口契约：

| 公开接口 / Seam | 所属模块 | 前置校验 | 核心契约行为 | 性能 / 体积红线 | 失败回滚策略 |
|---|---|---|---|---|---|
| `FrameCodec::encode / decode` | `cc-protocol` | `magic == "CC"`, `major == 2`, `ciphertext_len <= 4 MiB` | 36B 明文路由头 + `> 4 KiB` 自动 `zstd(3)`/`ruzstd` + named `rmp-serde` | 100% Native ⇄ WASM 字节级兼容 | 越界或魔数错误返回 `ProtocolError::InvalidFrame` 零分配崩溃 |
| `SessionCipher::seal / open` | `cc-crypto` | 36B 路由头作 AAD；单调 nonce 防重放 | 在线 `ChaCha20-Poly1305` 与离线临时公钥 Sealed Box | `1 MiB` 加解密 `< 5 ms` | 任意 1-bit 篡改立即返回 `CryptoError::AuthFailed` |
| `derive_sas_6digit` | `cc-crypto` | 双端公钥非零 | `BLAKE3("cc-sas-v2" \|\| host_pub \|\| client_pub \|\| shared)` → 6 位十进制 | 确定性零随机依赖 | — |
| `SecretRedactor::redact` | `cc-crypto` | UTF-8 字符串输入 | 掩码 `sk-*`、`sk-ant-*`、`AIza*`、`ghp_*`、`AKIA*`、`Bearer`、PEM 私钥与连接串密码 | `> 200 MiB/s` 零正则回溯爆炸 | 永不因异常输入 panic |
| `WasmWorkerClient` (`IndexedDB`) | `cc-client-wasm` + TS Worker | `navigator.storage.persist()` | 三表隔离 + `48 MiB`（`15,000` 事件 + `32 MiB` Blob）任务级 LRU 淘汰 | `cc-client-wasm` `gzip -9 < 400 KiB` | `QuotaExceededError` 自动触发紧急 LRU 重试 1 次 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 实现差异

| 维度 | 桌面原生（`cc-client-core` · Native） | 移动端（`cc-client-wasm` · iOS PWA Web Worker） |
|---|---|---|
| **压缩编解码器** | `zstd 0.13`（压缩 + 解压） | `ruzstd 0.9.1`（纯 Rust 解压，上传默认不压缩或按需压缩） |
| **密钥持久化** | OS Keychain / Win32 DPAPI（测试用内存 `StaticIdentity`） | IndexedDB `pinned_vault`（不可导出/永不淘汰） |
| **本地缓存与淘汰** | SQLite `client-replica.db` 全量镜像（`S-03`） | 三表 IndexedDB `48 MiB` 水位 LRU 裁剪（`FD-1`） |

### 4.2 异常与并发竞态规则

| 竞态场景 | 系统裁决与确定性表现 |
|---|---|
| 1-bit 帧头路由字节篡改或密文重放 | 36B 路由头绑定为 AEAD AAD 且记录滑动重放窗口，解密 100% 拒绝并抛出 `FRAME_INTEGRITY_FAILED` |
| 新版字段（如 `minor = 1` 新增可选字段）发往旧版解码器 | `rmp_serde::to_vec_named` + `#[serde(default)]` 无损忽略未知字段，零解码错误 |
| iOS 后台多标签页并发写入 `pinned_vault` 草稿 | 以 `hostId + taskId` 为主键 + 单调 `updatedAtMs` 最后写入胜出，绝不丢失其他任务草稿 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增 Rust `cc-protocol` 类型（`ts-rs 12.0.1` 全量导出至 `apps/client/src/bridge/generated/`）**：
  完整落地 [docs/roadmap-rs.md](../roadmap-rs.md) §2.1 `v2.0` 定义的 `ClientCommandEnvelope`、`ClientCommand`、`EventEnvelope`、`DomainEvent`（18 类）、`AppError`、`ErrorCode`、`HostCapabilities`、`AssetChunkFrame` 与全部关联 DTO，严格使用 `#[serde(default)]` 保障演进兼容。
- **SQLite 表变更**：不适用（留给 `S-03`）。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `FRAME_INTEGRITY_FAILED` | AEAD 标签校验失败或帧头/重放异常 | `检测到加密数据包校验异常，已丢弃损坏帧` | `[重新建立安全通道]` |
| `PROTOCOL_MAJOR_MISMATCH` | `Host` 与 `Client` 主协议版本不同 | `客户端与宿主机主版本不兼容，请先升级两端` | `[查看升级指引]` |
| `ASSET_TOO_LARGE` | 单张附件超过 `10 MiB` 或单帧超 `4 MiB` | `单个附件超过 10 MiB 体积上限` | `[压缩或更换图片]` |
| `CLIENT_STORAGE_QUOTA_EXCEEDED` | 紧急 LRU 裁剪后浏览器存储仍满 | `设备本地缓存空间不足，请清理旧缓存后重试` | `[清理离线图片缓存]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性测试向量（纯内存、零外网）
- [x] `vec-02-wire-compat`：Native `zstd(3)` 编码 `> 4 KiB` 事件包 → WASM `ruzstd` 解码字节级 100% 一致；新旧版本 `#[serde(default)]` 前向/后向演进全绿；
- [x] `vec-02-aead-tamper-and-seal`：篡改 36B 路由头任一字节、篡改密文任一字节、重放旧 nonce 100% 被拒；离线 Sealed Box 加解密 + 低阶点校验 + `Ed25519` 验签 + 6 位 SAS 确定性校验全绿；
- [x] `vec-02-redactor`：覆盖 10+ 敏感凭据模式（`sk-*`、`sk-ant-*`、`AIza*`、`ghp_*`、`AKIA*`、`Bearer`、`Cookie:`/`Set-Cookie:`、PEM 私钥与含 `@`/无用户名连接串密码）100% 脱敏且 0 误杀普通代码；
- [x] `vec-02-ios-lru-quota`：向 iOS 投影存储灌入 `20,000` 条事件（`> 16 MiB`）与 `40 MiB` Blob，断言 LRU 自动收敛至 `<= 16 MiB / 15,000` 事件、`<= 32 MiB` Blob 与 `<= 48 MiB` 总上限且 `pinned_vault` 草稿、待办审批与密钥 **100% 完好无损**。

### 6.2 自动化验收命令与断言
- [x] `cargo test -p cc-protocol -p cc-crypto -p cc-client-wasm` 100% 通过（`54 + 3 + 3 = 60` 用例 + Vitest `18/18`）
- [x] `cargo build -p cc-client-wasm --target wasm32-unknown-unknown --release` 成功且产物 `gzip -9 = 299,338 B (292.3 KiB) < 400 KiB`
- [x] `cargo test -p cc-protocol export_bindings` 生成 49 份 TS 声明与动态排序 `index.ts` 至 `apps/client/src/bridge/generated/` 零漂移
- [x] `cargo clippy --workspace --all-targets -- -D warnings` 零警告

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`181ef85837cbcc2f9d5382be34cd70e0905a1d76` (`181ef85`)
- **Spec Reviewer（对照本规格卡）**：`PASS (Missing/Stubbed: 0, Scope Creep: 0, Incorrect: 0)`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/functional-details-spec.md`）**：`PASS (Hard Violations: 0, Judgement Calls: 0)`
- **视觉截图抽检结论**：`N/A（Headless-Foundation，将在 S-04 联合呈交）`
