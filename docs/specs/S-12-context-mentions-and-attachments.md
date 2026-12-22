# 微切片规格卡：`S-12 · @文件/@目录、/ 斜杠菜单与截图附件精准投喂`

- **切片编号**：`S-12`
- **覆盖主流场景（`UC`）**：`UC-05`（日常深度编码中精准投喂代码文件/目录、调用内置与项目 Skill 斜杠命令、以及粘贴/选图报错截图直传执行器，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-01`, `FD-2` §2.2–§2.4（严禁递归塞入整个目录源码导致上下文爆仓、严禁上传非图片大文件或超 `10 MiB` 单图、严禁在 `/` 菜单中渲染不属于当前活跃 `Harness` 或尚未落地切片的命令项）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`
- **前置依赖切片**：`S-09`, `S-11`
- **状态**：`✅ 已签收收官（/goal 自动签收 · 双轴 /review PASS）`
- **预计代码增量**：`~750 LoC`（`crates/cc-engine/src/{file_index.rs,asset_store.rs,slash_catalog.rs}`、`apps/client/src/features/composer/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-engine/src/{file_index.rs,asset_store.rs,slash_catalog.rs}`、`crates/cc-client-wasm/`、`apps/client/src/features/composer/`、`apps/client/src/design-system/primitives/ComposerInput.tsx`、`apps/client/e2e/s12-context-mentions-attachments.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **Composer `@文件/@目录` 模糊补全浮层**：输入 `@` 触发 `< 20 ms` `.gitignore`-感知模糊匹配菜单（支持追加 `:Lstart-Lend` 行段），选中后在输入框上方生成可一键 `×` 移除的 `@` 芯片（上限 `10` 个，显示路径 `<MiddleTruncate />` 与文件/目录类型标识）；
  - **Composer `/` 两级作用域斜杠菜单**：输入行首 `/` 弹出两分组菜单——**分组 1（平台通用已闭环内置指令）**：`/doctor`（打开 `S-07` 环境体检）与 `/new`（在同一 Worktree 开启干净新会话）；**分组 2（仓库与当前 Harness 技能）**：`.agents/skills/*/SKILL.md` 及仅当前激活 Harness 专属命令（如 `claude` 激活时展示 `.claude/commands/*.md`）；
  - **图片/截图附件条与选图按钮**：Composer 左侧新增图片附件图标按钮（`aria-label="添加截图或图片"`），同时支持桌面 `Cmd/Ctrl+V` 剪贴板贴图、拖拽放图与 iOS 相册选图（限 `PNG/JPEG/WebP`、单张 `<= 10 MiB`、单条消息 `<= 4` 张），以独立 `stream_kind = 4` `256 KiB` 分片加密上传，芯片上展示缩略图、上传百分比环与未发前 `×` 移除钮；已发用户消息锚点同步展示轻量附件芯片与可点击预览灯箱。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - `/` 菜单中明确**不渲染**尚未闭环的 `/undo`（`S-16` 解锁）、`/handoff`（`S-21` 解锁）、`/goal`（`S-23` 解锁）；亦不渲染审批卡（`S-13`）、右栏 Diff/PTY（`S-14`/`S-15`）或 Codex 生图「设计稿」Tab（`S-27`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **受预算保护的 `@文件/@目录` 精准投喂（`FD-2` §2.2）**：用户在 Composer 输入 `@engine` 经 `< 20 ms` 模糊检索选中 `crates/cc-engine/src/task_manager.rs:1-80` 或 `@crates/cc-engine`；宿主机在拼装上下文时严格执行预算护栏——单消息最多 `10` 个芯片、单文件上限 `128 KiB`（UTF-8 字符边界安全截断；超出时自动切换为前 `64` 行 + 总行数概要并引导 Agent 用 `Read` 分段读取）、`@目录` 严禁塞入全部源码而仅注入 `.gitignore` 过滤后的最多 `2` 层深 / `200` 项精简目录树。
2. **严格作用域过滤的 `/` 斜杠菜单（`FD-2` §2.4）**：输入 `/` 即可发现平台内置指令、仓库 `.agents/skills/*/SKILL.md` 与当前选中 Harness 专属命令，绝不混入其他 CLI 专属命令造成错乱；执行 `/new` 在保持当前 Worktree 文件不变的前提下开启新会话线程。
3. **双轨落盘图片附件与中文 IME 零冲突（`FD-2` §2.3 & `CS-06`）**：粘贴或选取报错截图后经独立 `stream_kind = 4` `256 KiB` 分片加密上传（不阻塞 `stream_kind = 1` 对话流），宿主机校验 `BLAKE3` 落盘 `.agents/task/assets/input-<blake3>.<ext>` 并入库 `task_assets`，调用 `HarnessAdapter::run_turn` 时同步投递原生图片块与工作区相对路径；整个 `@`/`/` 菜单全程服从双重中文 IME 守卫（`isComposing || keyCode === 229`），拼音选词期间按 `↑`/`↓`/`Enter`/`Esc` 绝不误选补全或误发消息。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（无匹配项）** | `@` 检索词无匹配文件，或 `/` 下无匹配命令 | 补全弹层内轻量单行空态提示（不锁输入） | `未找到匹配的工作区文件` / `没有匹配的斜杠命令` | 继续键入修改关键词或 `Esc` 关闭浮层 |
| **2. `Loading`（索引预热/上传中）** | 首次触发 `@` 索引未热或正在分片上传截图 | 补全列表展示 2 行轻骨架；图片芯片叠加 `tabular-nums` 百分比进度环与取消 `×` | `正在扫描工作区文件…` / `上传中 64%…` | 扫描完成展示结果；上传完成 `100%` 转为就绪缩略图芯片 |
| **3. `Ready`（芯片就绪）** | `@` 芯片（`<= 10`）与图片芯片（`<= 4`）均已就绪 | 输入框上方紧凑芯片行（`@` 芯片含文件图标 + `<MiddleTruncate />`；图片芯片含 `36×36px` 缩略图与 `×`） | `@crates/…/lib.rs:1-80` / `附件 2/4` | 点击 `×` 移除，或发送随 `SendTurn` 投递 |
| **4. `Optimistic / Streaming`** | 携带芯片与图片发送指令，或图片仍在 `256 KiB` 分片上传中 | 上传中若点发送，提示等待分片完成；发送期遵守 `0–150 ms / 150 ms–5 s / > 5 s` 包络，确认后将芯片与文本一起上屏 | `正在等待图片上传完成…` / `正在投递指令…` | Turn 启动清空草稿与芯片槽 |
| **5. `Offline-Queued`** | 宿主机离线时携带本地缓存 `@` 芯片发送 | 允许使用最近缓存文件列表添加 `@` 芯片并入离线信箱；**图片分片上传在离线时置 `Guarded`** | `宿主机离线，暂无法上传新图片；文字与 @ 引用可先入离线信箱` | 宿主机上线后解锁上传 |
| **6. `Error-Recoverable`** | 单图 `> 10 MiB`（`ASSET_TOO_LARGE`）、非支持格式（`UNSUPPORTED_ASSET_MIME`）、超 4 张或 10 个 `@` 上限、或分片中断 | 输入框上方行内 `<ErrorBanner />`（不丢已写文字与其他就绪芯片） | `单个附件超过 10 MiB 体积上限` + `[压缩或更换图片]` / `单条消息最多附加 4 张图片` / `图片上传中断` + `[重试上传]` | 更换图片、移除多余芯片或一键重试上传 |
| **7. `Guarded / Disabled`** | 存在上传中/失败图片芯片未处理，或离线点击选图按钮 | 发送钮或选图钮置 `<Button disabledReason="..." />` | `有图片正在上传，完成后即可发送` / `宿主机离线时暂不支持上传图片附件` | 等待上传完结、移除失败芯片或恢复在线 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `@` 触发模糊补全 | `<ComposerInput />` | 非 IME 组字态（`!isComposing && keyCode !== 229`）且已芯片数 `< 10` | `searchWorkspaceFiles(hostId, taskId, query, 30)` | `< 20 ms` 返回按路径深度与最近修改加权排序列表，`↑/↓/Enter` 选中写入芯片 | 检索超时退回空提示，绝不阻塞打字 |
| `/` 触发两级斜杠菜单 | `<ComposerInput />` | 行首 `/` 且非 IME 组字态 | `listSlashCommands(hostId, taskId)` | `< 16 ms` 展示「平台内置」与「仓库/当前执行器技能」两分组 | `/doctor` 打开 `S-07`；`/new` 发 `ResetTaskSession`；Skill 模板展开或前缀注入 |
| `添加图片` 钮 / `Paste` / `Drop` | `<ComposerInput />` | 校验 MIME (`png/jpeg/webp`)、单张 `<= 10 MiB`、总数 `<= 4` 且宿主机在线 | `uploadAsset(hostId, taskId, file, mime, onProgress)`（`stream_kind = 4` `256 KiB` 分片） | `< 16 ms` 本地生成 ObjectURL 预览芯片并刷新分片进度环；完成后写入 `PinnedDraft.attachment_hashes` | 失败保留本地芯片为可重试红态，点击 `[重试上传]` 或 `×` 移除，绝不丢输入框文字 |
| `移除芯片 (×)` | `@` 芯片 / 图片芯片 | 无 | 从当前 `hostId + taskId` 草稿状态移除引用（上传中同时中止分片） | `< 16 ms` 立即移除并释放本地 ObjectURL | — |
| `发送`（携带 `mentions` & `asset_hashes`） | `<ComposerInput />` | 所有图片分片完成且非空（纯图片也可附默认描述或文字） | `sendCommand(hostId, SendTurn { task_id, prompt, mentions, asset_hashes, expected_last_turn_seq })` | 同 `S-06` 三段延迟包络 | 失败/取消 100% 保留正文、`@` 芯片与已传 `asset_hashes` 芯片 |
| `图片缩略图`（已发消息内） | 工程流用户锚点 | 无 | `resolveAssetUrl(hostId, blake3Hex)` 打开 `<ResponsiveOverlay />` 原图预览灯箱 | `< 16 ms` 从桌面 `cc-asset://` 或 iOS `asset_blobs` 渲染 | 加载失败展示重试按钮 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | `@`/`/` 补全为锚定输入框上方的紧凑浮层（最多可见 8 项）；支持粘贴截图与文件拖拽放图 | `@`/`/` 补全自适应贴合 `visualViewport` 上沿（防软键盘遮挡），每行热区 `>= 44px`；点击图片钮唤起 iOS 原生相册/拍照选择器 |
| **键盘 / 焦点 / 软键盘** | `↑/↓` 移动高亮、`Enter/Tab` 确认、`Esc` 优先关闭补全浮层而不触及外层 Modal；中文 IME 组字期完全透传按键 | 输入框字号 `>= 16px`；点击芯片 `×` 热区 `>= 44×44px` |
| **资源缓存与零拷贝** | 桌面通过 `cc-asset://<blake3>` 零拷贝展示原图，不占 WebView JS 堆 | iOS 经 WASM Worker 解密写入 `asset_blobs`（受 `32 MiB` LRU 上限管理，`FD-1` §1.2） |
| **草稿隔离与脏表单保护（`CS-07`）** | 文本、`@` 芯片与 `attachment_hashes` 一并按 `hostId + taskId` 持久隔离，切换任务再切回 100% 还原 | 同左，落入永不淘汰的 `pinned_vault` |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 用户刚添加 `@src/foo.rs` 芯片，期间 Agent 或外部 IDE 删除/重命名了该文件 | 宿主机在 `SendTurn` 展开芯片时若发现文件已不存在，不静默丢弃也不炸毁 Turn，而是向模型明确注入 `[注：用户引用的 src/foo.rs 当前在磁盘不存在]` 并在流内给予温和提示 |
| `256 KiB` 图片分片传到 50% 时手机切网（Wi-Fi → 5G） | 分片上传附带 `(upload_id, chunk_index, blake3_hex)`；断连重连后芯片自动转可重试态，支持基于已收分片断点续传或整片重传，同一 `blake3_hex` 在 `task_assets` 中幂等去重落盘 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 复用既有 `ContextMention`、`WorkspaceFileMatch`、`SlashCommandItem`、`ClientCommand::SendTurn { mentions, asset_hashes }`、`ClientBridge::{searchWorkspaceFiles, listSlashCommands, uploadAsset, resolveAssetUrl}`；
  - 新增 `ClientCommand::ResetTaskSession { task_id: String }`（驱动 `/new` 在同一 Worktree 开启新会话线程）；
  - `DomainEvent::TurnStarted` 以 `#[serde(default)]` 增量补齐 `mentions: Vec<ContextMention>` 与 `asset_hashes: Vec<String>`（供历史回放还原已投喂芯片）；
  - 新增 `PinnedDraft` 可选扩展字段 `#[serde(default)] pub mentions_json: Option<String>` 持久化未发 `@` 芯片。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，复用 `0001_host_init.sql` 既有 `task_assets(task_id, blake3_hex, kind, mime, rel_path, byte_len, width, height, state, created_at_ms)`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `ASSET_TOO_LARGE` | （既有码闭环）单张图片超过 `10 MiB` | `单个附件超过 10 MiB 体积上限` | `[压缩或更换图片]` |
| `UNSUPPORTED_ASSET_MIME` | 上传了非 `PNG/JPEG/WebP` 文件（如 `.zip`/`.mp4`） | `当前仅支持 PNG、JPEG 与 WebP 格式图片附件` | `[重新选择图片]` |
| `MENTION_LIMIT_EXCEEDED` | 单条消息超过 `10` 个 `@` 芯片或 `4` 张图片 | `单条消息最多附加 10 个文件引用与 4 张图片` | `[精简已选附件]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-12-at-mentions-and-slash-scope`：演示 `@` `< 20 ms` 模糊检索、行号切片 `:10-40`、`10` 芯片上限拦截，以及 `/` 菜单严格仅渲染 `/doctor`、`/new`、`.agents/skills` 与当前活跃 Harness 专属命令（0 未实现命令、0 跨 Harness 串味）；
- [x] `scenario-12-image-chunk-upload-and-preview`：演示粘贴/选图分片进度 `0% → 50% → 100%`、超 `10 MiB` 触发 `ASSET_TOO_LARGE`、发完后用户锚点展示缩略图与灯箱预览，以及切换任务草稿芯片 100% 隔离还原；
- [x] `scenario-12-ime-harmony-and-offline`：中文 IME 组字期间输入 `@` / `/` / `↑` / `↓` / `Enter` 绝不误触补全或误发；宿主机离线时选图按钮自动置 `Guarded`。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace`（覆盖 `cc-protocol` 71 项、`cc-engine` `s12_context_and_assets` 4 项及 `cc-adapters` 全量）100% 通过（验证 `128 KiB` UTF-8 多字节汉字安全截断不 panic、`> 128 KiB` 64 行概要降级、`@目录` 严格 `<= 2` 层 `<= 200` 项且过滤 `.gitignore`、`256 KiB` 分片拼接与 `BLAKE3` 校验、路径穿越 `../../etc/passwd` 与符号链接逃逸拒绝及脱敏、`.agents/task/assets/input-<blake3>.png` 双轨注入、缺失文件竞态流内提示、`/new` 幂等与终态保护）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs`（0 违规）+ `ts-rs` 零漂移 + `cc-client-wasm --release` `358,245 B`（`< 409,600 B`）+ `ZERO_PROD_LEAK_PASS`
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、iOS 补全列表项与芯片关闭热区 `>= 44×44px`（`s12` 8/8 + `s11` 8/8 + `s06` 9/9 = 25/25 PASS）
  - [x] 中文 IME `compositionstart`→`Enter`/`ArrowDown`/`Escape`→`compositionend` 零误触补全与零误发断言全绿

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`fa694dcc3bc523ab172c7dcae4ea618b2e36a18c`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round-2 独立复核确认 10/10 Round-1 缺陷全部闭环，0 剩余缺口）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round-2 独立复核确认 7/7 Round-1 违规全部闭环，0 剩余违规）
- **视觉截图抽检结论（4 象限）**：`PASS`（8 张 `@2x` 截图涵盖 Desktop/iOS × Dark/Light 的 `@`/`/` 补全浮层与原图预览灯箱，均经实图自检零重叠、零裁剪、零泄露）
