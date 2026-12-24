# 微切片规格卡：`S-27 · 零 API Key 多模态设计稿闭环（Codex 订阅 generate_image、BLAKE3 内容寻址、右栏「设计稿」Tab 双端审阅采用与 ACP image 直传还原）`

- **切片编号**：`S-27`
- **覆盖主流场景（`UC`）**：`UC-14`（联同 `S-24`–`S-26` **完整闭环黄金场景 `GAS-03`**：5 角色全链路协作 → 编排者/设计者经本地 `rmcp` `generate_image` 复用宿主机已登录 Codex 订阅零 API Key 生成视觉设计稿 → `BLAKE3` 内容寻址落盘 `.agents/task/assets/<hash>.png` → 用户在桌面或 iPhone 右栏「设计稿」Tab 高清对比预览并点击「采用（Adopt）」→ 下游 `agy`/`droid` 实施者经标准 ACP `ContentBlock::Image` 直读原图精准还原代码 → 双端审 Diff 建 PR，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md) 与 [docs/domain-spec.md](../domain-spec.md) §6 & §8）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `FD-1`, `FD-2` §2.3, `domain-spec.md` §6（**严禁引入任何外部 OpenAI Image API Key 输入框或代管/提取底层 OAuth 凭据**——图像生成 100% 复用宿主机已登录 Codex 订阅会话内置 `ImageGenerationThreadItem`；当宿主机未安装/未登录 Codex 或生图配额耗尽时，绝不阻塞下游实施链，必须一键引导上传本地参考设计稿继续「采用 → 下游读图还原」；单张图像硬上限 `10 MiB` 且仅接受 `image/png` / `image/jpeg` / `image/webp`；iOS PWA 严格遵守 `FD-1` `asset_blobs <= 32 MiB` / 总 `48 MiB` LRU 自动淘汰；本切片严禁提前渲染 `S-28` 定时自动化 Cron 面板或 `S-29`–`S-30` 多主机统一收件箱与 7 列看板）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单；**闭环黄金场景 `GAS-03`**）
- **所属里程碑**：`M3`（5/6，闭环 **`GAS-03`**）
- **前置依赖切片**：`S-12`, `S-17`, `S-18`, `S-19`, `S-24`, `S-25`, `S-26`
- **状态**：`Signed-Off`
- **预计代码增量**：`~1,250 LoC`（`crates/cc-engine/src/{design_pipeline.rs,mcp_server.rs}`、`crates/cc-adapters/src/codex.rs`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`apps/client/src/features/design/`、`apps/client/e2e/s27-zero-key-design-pipeline.spec.ts`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs}`、`crates/cc-adapters/src/{codex.rs,agy_acp.rs,droid_acp.rs,mock.rs}`、`crates/cc-db/src/{host_store.rs,replica_store.rs}`、`crates/cc-engine/src/{design_pipeline.rs,asset_store.rs,mcp_server.rs,stream_pump.rs,offline_guard.rs}`、`apps/client/src/bridge/`、`apps/client/src/features/{design,stream,pairing}/`、`apps/client/e2e/s27-zero-key-design-pipeline.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **右栏检查器（及移动端任务详情顶部分段胶囊）正式新增「设计稿」Tab（`DesignGalleryPanel`）**：
    - 顶部主动触发栏：提供 **`[生成设计稿]`**（打开提示词与可选参考图浮层 `<ResponsiveOverlay isDirty />`，复用宿主机 Codex 订阅零 Key 生成）与 **`[上传参考设计稿]`**（复用 `S-12` `256 KiB` 加密分片上传登记为 `design_mockup`，作为无 Codex 时的零死胡同备选）；
    - 设计稿卡片画廊（全部卡片行容器声明 `min-width: 0`，超过 `50` 张设计稿自动切 `<VirtualList />` `docs/ui-design-spec.md` §7.2）：每张图片显式声明 `width` / `height` 与 `aspect-ratio`（防止版面 CLS 跳动），折叠以下启用 `loading="lazy"`，展示来源角色徽标（`Designer` / `Orchestrator` / `本地参考图`）、像素尺寸（`tabular-nums`）、`rel_path`（`<MiddleTruncate />` + `translate="no"`）、`BLAKE3` 短指纹（`translate="no"`）与状态徽标（`待审阅` / `已采用` / `已淘汰`）；
    - **高清对比预览与采用浮层（`<ResponsiveOverlay />`）**：桌面经 `cc-asset://<blake3>` 零拷贝直读渲染，iOS PWA 经加密分片按需解码缓存至 `asset_blobs`；底部操作栏严格遵循 **拒绝居左、放行居右**（`CS-06`），提供 **`[淘汰此稿]`**（左）与 **`[采用此设计稿]`**（右，移动端 `>= 48px` 大热区）；
  - **流内锚定 + 上滚吸顶联动「设计稿产出与采用卡（`DesignAssetStreamCard`）」**：当 `DomainEvent::AssetProduced { state: Pending }` 到达时原位锚定渲染（`Pending` 态 **永不自动折叠 `CS-05`**），展示设计稿缩略图、尺寸与操作栏（**`[高清查看]` 居左、`[采用此设计稿]` 居右**，移动端主钮 `>= 48px`），滚出视口时联动 Composer 顶部 `--z-hud` 吸顶待采用提醒条，双端并发点击采用平滑收敛。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：定时自动化 Cron 面板（`S-28`）、多主机统一待办收件箱（`S-29`）、跨机 7 列全局看板、全局额度大盘与归档 GC（`S-30`）、`⌘K` 全局 FTS5 检索面板（`S-31`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **零 API Key Codex 订阅生图与 `SharedReader` 并发安全（`generate_image` & `GenerateDesignAsset`）**：本地 `rmcp` 正式开放 `generate_image { prompt, reference_blake3? }`（限 `Orchestrator` / `Designer` 角色），客户端亦可经 `ClientCommand::GenerateDesignAsset` 主动发起；宿主机获取 `WorktreeLeaseManager::acquire_shared_reader` 租约（不阻塞源码写入 `FD-5`），复用宿主机已登录 `CodexAdapter` 订阅捕获 `ImageGenerationThreadItem` 原始图像字节，无需任何 OpenAI API Key。
2. **`BLAKE3` 内容寻址落盘、双端安全预览与无 Codex 备选路径**：宿主机校验 MIME（`png`/`jpeg`/`webp`）与体积（`<= 10 MiB`）、扩展 `crates/cc-engine/src/asset_store.rs::probe_image_dimensions` 支持 PNG + JPEG + WebP 真实像素宽高解析（对历史库中 `NULL` 宽高行安全回落 `0`）防止 CLS 跳动，按 `BLAKE3` 原子落盘至 `.agents/task/assets/<blake3>.<ext>`（严格 `symlink_metadata` 路径防逃逸），写入 `task_assets(kind = 'design_mockup', state = 'pending')` 并发射 `DomainEvent::AssetProduced`；若宿主机未装/未登录 Codex 或生图额度耗尽，返回 `HARNESS_NOT_INSTALLED` / `HARNESS_AUTH_EXPIRED` / `RATE_LIMIT_EXHAUSTED` 并引导用户一键通过 `[上传参考设计稿]`（`uploadAsset` + `RegisterDesignMockup`）无缝续跑下游实施。
3. **「采用（Adopt）」裁决与跨工具 ACP `image` 原图直传还原（闭环 `GAS-03`）**：用户在桌面或 iPhone 点击 **`[采用此设计稿]`**（`ClientCommand::AdoptAsset { task_id, blake3_hex, adopt: true }`），宿主机原子更新 `task_assets.state = 'adopted'` 并广播 `AssetProduced { state: Adopted }`（同步镜像至桌面 `replica_assets`）；下游 `Implementer` 启动执行时，引擎自动收集当前任务全部 `state == Adopted` 的设计稿并**双轨注入 `TurnSpec`**：对 `AgyAcpAdapter` / `DroidAcpAdapter` 直接以标准 ACP `ContentBlock::Image` 喂入高保真原图，同时附带工作区相对路径 `.agents/task/assets/<blake3>.<ext>`，完整跑通「5 角色 DAG → Codex 零 Key 生图 → 双端采用 → AGY/Droid 读图还原 → 审 Diff 建 PR」的 `GAS-03` 黄金场景。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（暂无设计稿）** | 当前任务尚未生成或上传任何 `design_mockup` | 右栏「设计稿」Tab 呈现 `<EmptyState />` + 双引导动作 `[生成设计稿]` 与 `[上传参考设计稿]` | `当前任务暂无视觉设计稿，可通过宿主机 Codex 订阅零 Key 生成或直接上传参考图` | 点击 `[生成设计稿]` 或 `[上传参考设计稿]` |
| **2. `Loading`（Codex 订阅生图 / 加密分片拉取中）** | 触发 `GenerateDesignAsset`、上传参考图或 iOS 解密拉取大图 | `0–150 ms` 静默锁；`150 ms–5 s` 行内阶段进度条与骨架占比占位框（防 CLS）；`> 5 s` 浮现 `[取消并恢复草稿]`（生图与分片上传不盲入离线信箱） | `正在通过宿主机 Codex 订阅零 Key 生成设计稿…` / `正在解密加载高清设计稿（64%）…` | 渲染高清图像卡片，或取消无损保留提示词草稿 |
| **3. `Ready`（待审阅 / 已采用 / 已淘汰画廊）** | 任务包含 `>= 1` 张 `design_mockup` | 卡片网格（`min-width: 0` + 显式 `aspect-ratio` 零跳动，`> 50` 张切 `<VirtualList />`）展示状态 `<Badge>`（`待审阅` 琥珀 / `已采用` 翡翠 / `已淘汰` 灰阶）、像素尺寸 `tabular-nums`、`rel_path`（`<MiddleTruncate />` + `translate="no"`）与 `BLAKE3` 短码 `translate="no"`；待决 `DesignAssetStreamCard` **永不自动折叠（`CS-05`）** 且滚出视口联动 `--z-hud` 吸顶待采用提醒条 | `待审阅 · 1440 × 900 · Codex 订阅生成` / `已采用 · 将自动以 ACP 原图块注入下游实施者` | 点击进入高清对比预览并切换采用/淘汰态 |
| **4. `Optimistic / Streaming`（采用裁决提交 / 流式到达与下游还原中）** | 点击 `[采用此设计稿]` 或 `[淘汰此稿]` 提交中，或用户上滚时新 `AssetProduced` 到达 | 三段延迟包络保护采用/淘汰按钮；用户上滚 `>= 32 px` 收到新 `AssetProduced` **绝不强拽视口**，仅联动 `--z-hud` 吸顶待采用提醒条；一旦采用成功，流内卡片与右栏画廊 `< 100 ms` 同步切换为 `已采用` 徽标 | `正在标记设计稿为已采用并同步至下游实施上下文…` | 下游 `agy`/`droid` 自动携带 ACP `image` 原图启动还原 |
| **5. `Offline-Queued`** | 宿主机离线时点击 `[采用此设计稿]` / `[淘汰此稿]` | `AdoptAsset` 裁决经 `S-05` 加密入 `Sealed Offline Mailbox` 排队并可 `[撤回]`；`[生成设计稿]` 与 `[上传参考设计稿]` 需在线，离线时置 `Guarded` | `宿主机离线，设计稿采用裁决已加密暂存至离线信箱` + `[撤回]` | 宿主机上线执行或点击 `[撤回]` |
| **6. `Error-Recoverable`** | 宿主机未安装/未登录 Codex、Codex 生图额度耗尽、或上传图片超 `10 MiB`/格式不符 | 画廊顶部呈 `<ErrorBanner stacked />`（三要素）+ 双恢复入口 `[上传参考设计稿]` / `[打开环境体检]`，绝不阻塞下游实施 | `宿主机 Codex 订阅未登录或生图配额已耗尽，可直接上传本地参考设计稿继续下游实施` + `[上传参考设计稿]` | 上传本地 PNG/JPEG/WebP 参考图或完成 Codex 登录重试 |
| **7. `Guarded / Disabled`** | 提示词为空（`200 ms` 预检）、宿主机离线点击生图/上传、或任务处于终态（`Completed`/`Cancelled`） | 按钮置 `<Button disabledReason="..." />` | `请描述需要生成的界面布局与交互要素` / `宿主机离线，恢复在线后可生成或上传设计稿` | 补全提示词或宿主机上线后解锁 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `设计稿` 右栏 Tab / 移动分段 | 右栏检查器 / 移动任务顶部分段 | 当前选中任务 | `ClientBridge::listTaskAssets(hostId, taskId)` + `resolveAssetUrl(hostId, blake3Hex)` | `< 2 ms` 缓存直出，显式 `aspect-ratio` 零 CLS 跳动（`> 50` 张切 `<VirtualList />`） | 加载失败呈 `<ErrorBanner />` 与重试 |
| `打开生成设计稿浮层` (`[生成设计稿]` 入口钮) | `DesignGalleryPanel` 顶栏 / `<EmptyState />` | 宿主机在线且任务非终态 | 打开 `<ResponsiveOverlay isDirty />` 生图提示词与参考图选择浮层 | `< 16 ms` 弹出，桌面捕获焦点、关闭归还触发钮 | 脏表单关闭触发内联 `[继续编辑]` / `[放弃修改]` |
| `参考图选择器 (reference_blake3)` | 生图浮层（`<ResponsiveOverlay isDirty />`） | 任务存在已有图片资产 | 纯本地选择或清除参考设计稿并标记 `isDirty = true`（随 `GenerateDesignAsset` 提交） | `< 16 ms` 切换参考缩略预览 | 脏表单关闭保留已选参考图草稿 |
| `确认生成设计稿` | 生图浮层（`<ResponsiveOverlay isDirty />`） | 宿主机在线、任务非终态、`200 ms` 预检提示词 `>= 4` 字符 | `sendCommand(hostId, GenerateDesignAsset { task_id, prompt, reference_blake3 })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在通过宿主机 Codex 订阅零 Key 生成设计稿…`；`> 5 s` 显露 `[取消并恢复草稿]`（需在线生图，不盲入离线信箱） | 失败或取消逐字还原提示词草稿，命中 Codex 不可用直接引导 `[上传参考设计稿]` |
| `上传参考设计稿` | `DesignGalleryPanel` 顶栏 / 错误横幅恢复动作 | 宿主机在线、MIME ∈ `{png, jpeg, webp}` 且 `<= 10 MiB` | `uploadAsset(hostId, taskId, blob, mime, onProgress)` → `sendCommand(hostId, RegisterDesignMockup { task_id, blake3_hex, title })` | 分片上传百分比实时反馈（`tabular-nums`）；随后 `RegisterDesignMockup` 走 `< 150 ms` 静默锁 / `150 ms–5 s` `正在登记本地参考设计稿…` / `> 5 s` `[取消并恢复]`（需在线登记，不盲入离线信箱） | 超限/格式错误 `200 ms` 内直接拦截提示，取消或失败不产生残留脏记录 |
| `跳转至待采用设计稿` | 吸顶待采用提醒横幅（`--z-hud`） | `Pending` `DesignAssetStreamCard` 已滚出可视视口 | 平滑滚动定位至流内 `DesignAssetStreamCard` 或原地打开高清预览 | `< 16 ms` 跳转 | 无副作用 |
| `采用此设计稿` (`Adopt`) | 高清预览浮层 / 流内 `DesignAssetStreamCard` | 任务非终态且 `state != Adopted` | `sendCommand(hostId, AdoptAsset { task_id, blake3_hex, adopt: true })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在标记设计稿为已采用…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]` | 失败还原原状态并呈 `<ErrorBanner />` |
| `淘汰此稿` (`Reject`) | 高清预览浮层 | 任务非终态且 `state != Rejected` | `sendCommand(hostId, AdoptAsset { task_id, blake3_hex, adopt: false })` | `< 150 ms` 静默锁；`150 ms–5 s` `正在标记设计稿为已淘汰…`；`> 5 s` 双逃生舱 `[转入离线密文信箱排队]` / `[取消并恢复]` | 失败还原原状态并呈 `<ErrorBanner />` |
| `打开高清预览` | 画廊卡片 / 流内 `DesignAssetStreamCard` | 存在 `blake3_hex` | 打开 `<ResponsiveOverlay />` 高清对比浮层，解析 `resolveAssetUrl(hostId, blake3Hex)` | `< 16 ms` 弹出，桌面焦点锁定、`Esc` 关闭归还焦点 | 图像加载失败呈可重试占位提示 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 右栏「设计稿」Tab 双列/单列自适应画廊（容器 `min-width: 0`、`> 50` 张切 `<VirtualList />`、`.agents/task/assets/<blake3>.<ext>` 经 `<MiddleTruncate />` + `translate="no"` 展示），经 `cc-asset://<blake3>` 零拷贝直出；高清预览以桌面 Modal 呈现，支持并排查看原图与元数据 | 移动任务顶部分段胶囊新增「设计稿」分段（`min-width: 0` + `<VirtualList />`）；高清预览以 Bottom Sheet（`overscroll-behavior: contain`）呈现；底部操作栏与流内卡片强制 **`[淘汰此稿]`/`[高清查看]` 居左、`[采用此设计稿]` 居右，主按钮高度 `>= 48px`** |
| **键盘 / 焦点 / 软键盘** | 所有交互控件具备 `:focus-visible` `2px` `--ring-focus`；`Esc` 栈顶关闭预览浮层归还焦点至对应卡片，绝不中断后台运行中 Turn；生图提示词与可选标题输入启用中文 IME 双守卫（`isComposingRef.current \|\| e.nativeEvent.isComposing \|\| e.keyCode === 229`）与脏表单保护 | 禁用 `autoFocus`；提示词与标题输入框字号 `>= 16px`、贴合 `visualViewport` 并启用中文 IME 双守卫（`isComposingRef.current \|\| e.nativeEvent.isComposing \|\| e.keyCode === 229`）；全热区 `>= 44×44px` |
| **破坏性确认** | `[淘汰此稿]` 仅改变状态标记（不物理删除 `.agents/task/assets/<blake3>.png`），随时可重新点击 `[采用此设计稿]` 恢复，零不可逆误删 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 生图提示词草稿按 `hostId + taskId` 持久隔离；`isDirty` 浮层按 `Esc`/点遮罩触发 `[继续编辑]` / `[放弃修改]` | 同左，且 iOS `asset_blobs` 严格遵循 `<= 32 MiB` / 总 `48 MiB` LRU 自动淘汰冷图（绝不裁剪当前打开任务的采用图） |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与 iPhone 同时审阅同一张 `Pending` 设计稿，iPhone 先点击 `[采用此设计稿]` | 宿主机原子更新 `task_assets.state = 'adopted'` 并发射 `AssetProduced { state: Adopted }`；桌面端 `< 100 ms` 实时同步更新为 `已采用` 徽标与只读提示，零重复冲突与零红框报错 |
| `Designer` 正在通过 Codex 生图时，`Implementer` 正在 Worktree 修改 Rust 源码 | 生图仅申请 `SharedReader` 租约且仅写入 `.agents/task/assets/<blake3>.png`，与 `Implementer` 源码写入真并行互不阻塞（`FD-5`） |
| 采用设计稿后发生跨 Harness `/handoff`（例如 `AGY → Droid` 或 `Claude`） | 下游实施者始终同时接收原生多模态块（ACP `ContentBlock::Image`）与工作区相对路径 `.agents/task/assets/<blake3>.png`，跨工具接力后仍 100% 可读图还原 |
| 宿主机离线期间入队的 `AdoptAsset` 在重连时目标任务已处于终态（`Completed`/`Cancelled`）或资产已被他端改判 | `crates/cc-engine/src/offline_guard.rs` 对终态任务命中 `OfflineSkipReason::TaskTerminal` 正常 ACK 销毁密文并广播 `OfflineCommandSkipped`；非终态则幂等落定并同步最新 `AssetProduced` 状态，零红框报错 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 与 `ClientBridge` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 新增 `TaskAssetSummary { task_id: String, blake3_hex: String, kind: String, mime: String, rel_path: String, byte_len: u64, width: u32, height: u32, role: RoleSlot, state: AssetState, #[serde(default)] prompt: Option<String>, created_at_ms: i64 }`；
  - `ClientCommand` 新增 `GenerateDesignAsset { task_id: String, prompt: String, #[serde(default)] reference_blake3: Option<String> }` 与 `RegisterDesignMockup { task_id: String, blake3_hex: String, #[serde(default)] title: Option<String> }`，并完整闭环既有 `ClientCommand::AdoptAsset { task_id, blake3_hex, adopt }`；`crates/cc-engine/src/offline_guard.rs` 注册 `AdoptAsset` 终态前置校验（`OfflineSkipReason::TaskTerminal`）；
  - `DomainEvent::AssetProduced` 以 `#[serde(default)]` 增量补齐 `rel_path: Option<String>`、`byte_len: u64`、`prompt: Option<String>`（`prompt` 与 `RegisterDesignMockup.title` 均强制经 `SecretRedactor` 脱敏，`CS-10`）；
  - `ClientBridge` 新增只读查询 `listTaskAssets(hostId: string, taskId: string): Promise<TaskAssetSummary[]>`（与既有 `resolveAssetUrl`、`uploadAsset` 组合闭环）；
  - 复用既有冻结契约：`AssetState`（`Ready` / `Pending` / `Adopted` / `Rejected`）、`DomainEvent::AssetProduced`。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，直接复用 `0001_host_init.sql` 第 130–142 行已冻结的 `task_assets` 表（`(task_id, blake3_hex, kind, mime, rel_path, byte_len, width, height, state, created_at_ms)`）与 `0001_client_replica_init.sql` 第 81–91 行已冻结的 `replica_assets` 表（`(host_id, task_id, blake3_hex, mime, width, height, state, created_at_ms)`）；表中未单列存储的扩展展示字段（宿主机侧 `role`/`prompt`，以及桌面副本侧 `kind`/`rel_path`/`byte_len`/`role`/`prompt`）统一从单调 `event_log` / `replica_events` 中的 `DomainEvent::AssetProduced` 投影补全（与 `replica_store.rs` 补全 `replica_tasks` 策略一致），并扩展 `asset_store.rs::probe_image_dimensions` 支持 PNG + JPEG + WebP 宽高解析（历史 `NULL` 维度安全兜底为 `0`）。
- **新增结构化 `ErrorCode` 映射**：无新增错误码（完整复用既有 `HARNESS_NOT_INSTALLED`、`HARNESS_AUTH_EXPIRED`、`RATE_LIMIT_EXHAUSTED`、`ASSET_TOO_LARGE`、`UNSUPPORTED_ASSET_MIME`、`CLIENT_STORAGE_QUOTA_EXCEEDED`）。

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-27-gas03-five-role-codex-image-adopt-agy-pr`（**闭环黄金场景 `GAS-03`**）：选择默认 5 角色团队创建任务 → 编排者提交 4 步 DAG → 用户批准计划 → 编排者/设计者调用本地 MCP `generate_image` 经 Codex 订阅零 Key 产出设计稿并落盘 `BLAKE3` → 用户在桌面/iOS 预览点击 `[采用此设计稿]` → 下游 `AGY` 实施者经标准 ACP `ContentBlock::Image` 直读原图还原代码 → `Supervisor` 巡检与 `Reviewer (Droid)` 只读审查产出 `review.md` → 审阅 Diff 并一键 `create_pr`；
- [x] `scenario-27-codex-unavailable-fallback-local-mockup`：模拟宿主机未登录 Codex 或生图配额耗尽，验证 `<ErrorBanner />` 零 Key 清晰引导一键 `[上传参考设计稿]` 登记为 `design_mockup` → 点击 `[采用此设计稿]` 后下游 `AGY`/`Droid` 同样收到 ACP `ContentBlock::Image` 完成还原；
- [x] `scenario-27-dual-device-adopt-race`：验证桌面与 iPhone 同时审阅同一张 `Pending` 设计稿时的抢先采用平滑收敛、离线信箱采用排队/撤回、以及 iOS `asset_blobs <= 32 MiB` LRU 淘汰不裁剪当前任务采用图。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（含 `GAS-03` 五角色全链路 + `CodexAdapter` `ImageGenerationThreadItem` 捕获 + `BLAKE3` 真实宽高解析 + `AgyAcpAdapter`/`DroidAcpAdapter` ACP `ContentBlock::Image` 双轨注入 + 无 Codex 备选参考图注册与路径防逃逸测试）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm` `gzip -9 < 409,600 B`（实测 `374,093 B`）+ `ZERO_BANNED_CRATES_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error` / `pageerror`、`ZERO_PROD_LEAK_PASS`、iOS 全可点热区 `>= 44×44px`、提示词输入字号 `>= 16px`、iOS 采用/淘汰主钮 `>= 48px`（淘汰居左、采用居右）、图像显式 `width`/`height` 零 CLS 跳动
  - [x] 验证零 OpenAI API Key 输入框、右栏「设计稿」Tab 与流内设计稿采用卡全闭环，且 0% `S-28` Cron / `M4` 未来 UI 渲染（严守 `CS-02`）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`6f88a88`
- **Spec Reviewer（对照本规格卡）**：`PASS`（R5 独立审查 `9addcffd-afef-4003-88ba-e1e495b87f52`，0 缺陷，完整闭环 `GAS-03`）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`PASS`（R5 独立审查 `b08c09a9-fa91-4ca1-8fcc-a4be923449a8`，0 违规）
- **视觉截图抽检结论（4 象限）**：`PASS`（12 张 `@2x` 高分辨率实机截图 `s27-design-gallery-*` / `s27-design-preview-adopt-*` / `s27-design-stream-card-*` 全量抽检通过，无裁剪/重叠/横向溢出/CLS 跳动，自动签收生效）
