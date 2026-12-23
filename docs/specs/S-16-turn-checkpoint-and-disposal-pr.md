# 微切片规格卡：`S-16 · Turn 级私有快照单轮回滚与 5 策略交付收尾 / 冲突消解`

- **切片编号**：`S-16`
- **覆盖主流场景（`UC`）**：`UC-08`（AI 改偏一键时光机撤销并恢复原 Prompt，以及任务完结一键建 PR / 合并推送部署 / 遇冲突零死胡同自救，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-02`, `B-05`, `FD-4`, `FD-7` §7.2（严禁在用户工作分支制造临时 commit 或触碰 `git stash`；严禁 `DELETE FROM event_log` 破坏多端单调追平；回滚确认态必须明示 `B-05` 仅还原本地 Worktree 文件、不撤回外部网络/数据库/已推送远端副作用；`create_pr` 不要求额外 GitHub Token，完全复用本机 `git`/`gh` 并在无 `gh` 时确定性降级 Compare PR URL）
- **切片类型（`Q5` 门禁）**：`UI-Visible`（需呈交 Playwright 四象限实机截图与双轴 `/review` 签收单待用户确认）
- **所属里程碑**：`M1`
- **前置依赖切片**：`S-09`, `S-11`, `S-12`, `S-14`
- **状态**：`Signed-Off (Auto /goal)`
- **预计代码增量**：`~850 LoC`（`crates/cc-engine/src/{checkpoint.rs,disposal.rs}`、`apps/client/src/features/disposal/`）
- **涉及包与目录**：`crates/cc-protocol/src/{domain.rs,envelope.rs,error.rs}`、`crates/cc-engine/src/{checkpoint.rs,disposal.rs}`、`apps/client/src/features/stream/`、`apps/client/src/features/disposal/`、`apps/client/e2e/s16-checkpoint-disposal-pr.spec.ts`
- **本切片新增显露的 UI 控件（100% 闭环）**：
  - **单轮检查点回滚入口**（受 `HostCapabilities.supports_turn_rollback` 门控）：
    - 工程流内最近 `10` 轮每个用户锚点行新增 **`回滚至此轮前`** 操作钮；并在 `S-12` `/` 菜单分组 1 正式解锁 **`/undo`** 指令；
    - 回滚确认弹层 / `Arm-to-Confirm` 明示 `B-05` 边界声明；检测到外部手改漂移（`ROLLBACK_EXTERNAL_DRIFT`）时列出受影响文件清单并呈现双选策略按钮 **`[仅回滚其余文件（保留我的手改）]`** 与 **`[强制全量回滚（放弃我的手改）]`**；
    - 已回滚轮次在时间线渲染为淡色折叠条 **`已回滚的尝试（点击展开原记录）`**，同时把该轮原始 `user_prompt` 与图片/`@` 芯片 100% 原样退回 Composer；
  - **任务顶栏 `交付收尾` 按钮与 `<ResponsiveOverlay />`**（5 种 `DisposalPolicy` 全闭环）：
    - 支持选用或沿用继承策略（灰字标明 `继承自项目默认：create_pr`）：`创建 Pull Request (create_pr)`、`合并回基线分支 (merge)`、`合并并推送 (merge_and_push)`、`合并、推送并部署 (merge_push_deploy)`、`仅保留 Worktree (keep_worktree)`；
    - `create_pr` 交付成功呈现 **`[打开 PR 页面]`** 与 **`[复制链接]`**（无 `gh` 或未登录时无缝展示 **`已推送分支 · [一键打开预填 Compare PR 页面]`**）；
    - `merge*` 遇代码冲突或主仓脏改动自动 `git merge --abort` 后，呈现 `DISPOSAL_MERGE_CONFLICT` 双恢复动作 **`[派当前执行器自动解冲突并跑测试]`** 与 **`[在外部 IDE 中打开处理]`**。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：
  - `AGY` 执行器选项（`S-17`）、`Codex`/`Droid` 与热切器（`S-18`–`S-21`）、归档与批量 Worktree 垃圾回收面板（`S-30`）。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **零历史污染的私有 Git Tree 检查点与安全回滚（`FD-4`）**：每轮 Turn 启动前与完结后，宿主机用临时索引文件 `GIT_INDEX_FILE=.git/cc-agent-ckpt-<task_id>.idx` 执行 `git write-tree`，写入私有命名空间 `refs/cc-agent/checkpoints/<task_id>/turn-<seq>-{pre,post}` 并持久化至 `turn_checkpoints`（严格遵循 `.gitignore`，跳过 `> 10 MiB` 未跟踪大文件记入 `oversized_untracked_json`，`< 40 ms` 完成，滑动保留最近 `10` 轮并自动修剪旧引用，绝不触碰用户 `git log` 或 `git stash`）。触发回滚时先执行 **外部手改漂移守卫（External Drift Guard）**——若用户在外部 IDE 改过其中部分文件，阻断盲目覆盖并列出冲突文件让用户选择 `KeepExternalEdits` 或 `ForceOverwriteAll`；回滚后以只追加事件 `DomainEvent::TurnRolledBack` 折叠原轮次并把原 Prompt + 附件芯片 100% 退回 Composer 重写。
2. **5 策略交付收尾零死胡同（`FD-7` §7.2）**：任务编码与 Diff 审阅满意后点击顶栏「交付收尾」：
   - **`create_pr`**：先检 `gh auth status`；通过则 `git push -u origin <branch>` + `gh pr create` 返回 `pr_url`；未装/未登 `gh` 时自动 `git push -u origin <branch>` 并依据 `origin` URL 生成预填 `title`/`body` 的 GitHub/GitLab Compare PR URL `compare_url`，绝不报错卡死；
   - **`merge` / `merge_and_push` / `merge_push_deploy`**：合入 `base_branch`（若配置 `deploy_command` 则在流内实时呈现部署日志）；遇冲突或主目录未提交脏改动立即执行 `git merge --abort` 保持仓库干净，给出冲突文件清单与双一键自救（派执行器自动 rebase 解冲突跑测试，或外跳 IDE）；
   - **`keep_worktree`**：标记任务 `Completed` 并保留独立 Worktree 供继续手工验证。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（尚无检查点）** | 任务刚建立，尚未完成第 1 轮或处于非 Git 环境 | 隐藏单轮回滚钮；交付弹窗标明尚无新提交可合并/提 PR | `当前分支暂无相对基线分支的新变更` | 产生修改后解锁交付操作 |
| **2. `Loading`（检查漂移 / 推送建 PR）** | 点击回滚执行 `BLAKE3` 漂移检查，或执行 `DisposeTask` 推送/合并/部署 | 遵循 `0–150 ms` 静默锁 / `150 ms–5 s` 行内阶段文案（部署命令流式展示日志） | `正在校验工作区文件一致性…` / `正在推送分支并创建 Pull Request…` / `正在合并至 main 并运行部署命令…` | 完结转 `Ready` 结果卡或触发冲突/漂移引导 |
| **3. `Ready`（可回滚 / 交付完成）** | 最近 10 轮均具检查点；或交付完成产生 `pr_url`/`compare_url` | 已回滚轮次显示淡色折叠条 `已回滚的尝试（点击展开原记录）`；交付成功显示结果摘要卡与 `[打开 PR 页面]` `[复制链接]` | `已回滚至第 2 轮前（还原 4 个文件），原指令已退回输入框` / `Pull Request 已创建` / `分支已推送（本机未登录 gh，可一键打开预填 PR 页）` | 改写原指令重跑，或跳转 PR 页面 |
| **4. `Optimistic / Streaming`** | 回滚确认中或 `merge_push_deploy` 运行部署命令 | 确认钮经 `Arm-to-Confirm`（3s 复位）+ `loadingDelayMs={150}`；部署命令输出实时流式渲染 | `再次点击确认回滚（仅还原工作区文件，不撤销外部网络/DB 副作用）` | 收到 `TurnRolledBack` / `TaskDisposed` 收敛 |
| **5. `Offline-Queued`** | 宿主机离线时点击回滚或交付 | **回滚与交付涉及本地 Git 与远端推送，离线态置 `Guarded`（不盲入离线信箱防误覆盖）** | `宿主机离线，为保障仓库安全请等待恢复在线后再执行回滚或交付` | 宿主机上线自动解锁 |
| **6. `Error-Recoverable`** | 触发 `ROLLBACK_EXTERNAL_DRIFT`、`DISPOSAL_MERGE_CONFLICT`、`GIT_AUTH_FAILED` 或 `DISPOSAL_DEPLOY_FAILED` | `<ErrorBanner />`（三要素）+ 冲突/漂移文件 `<MiddleTruncate />` 清单 + 明确双选按钮 | `检测到你在外部编辑器修改了 2 个文件，已暂停自动覆盖` + `[仅回滚其余文件]` `[强制全量回滚]`；`合并至 main 存在冲突，已安全中止合并` + `[派执行器自动解冲突并跑测试]` `[在外部 IDE 中打开处理]` | 选择策略即刻自救，零死胡同 |
| **7. `Guarded / Disabled`** | 任务正在 `Running`、检查点超过 `10` 轮已过期、宿主机 `supports_turn_rollback == false` 或离线 | 按钮 `<Button disabledReason="..." />`（旧宿主机隐藏回滚入口符合 `FD-6` §6.3） | `任务正在执行中，请先中断后再回滚或交付` / `仅保留最近 10 轮文件快照，更早轮次不可回滚` | 中断或等待任务落定后解锁 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

| 控件 / 快捷键 | 所属视图 | 前置校验（`200ms` 行内预检） | 触发的 `ClientBridge` 方法与 `ClientCommand` | 本地乐观态与三段延迟包络（`0-150ms` / `150ms-5s` / `>5s`） | 失败 / 超时回滚与草稿无损恢复 |
|---|---|---|---|---|---|
| `回滚至此轮前` / `/undo` | 工程流用户锚点 / Composer | 任务空闲、宿主机在线且在最近 `10` 轮窗口内 | 打开含 `B-05` 副作用声明的 `Arm-to-Confirm` 确认条 → `sendCommand(hostId, RollbackTurn { task_id, target_turn_seq, strategy: Clean })` | `< 150 ms` 静默锁；`> 150 ms` `正在还原工作区文件…` | 若遇 `ROLLBACK_EXTERNAL_DRIFT` 立即弹出冲突文件清单供二次选 `KeepExternalEdits` 或 `ForceOverwriteAll`；失败零删文件 |
| `仅回滚其余文件` / `强制全量回滚` | 外部漂移确认卡 | 存在漂移冲突清单 | `sendCommand(hostId, RollbackTurn { ..., strategy: KeepExternalEdits \| ForceOverwriteAll })` | 原子检出 `pre_tree_oid`（保留漂移文件或全量覆盖），追加 `TurnRolledBack` 并退回原 Prompt + 附件芯片至 Composer | 失败呈 `<ErrorBanner />` 保持当前磁盘原样 |
| `已回滚的尝试（点击展开原记录）` | 工程流时间线 | 无 | 本地切换展开查看历史原记录（不改写只追加事件流） | `< 16 ms` 展开/折叠 | — |
| `交付收尾` → `确认交付` | 任务顶栏 `<ResponsiveOverlay />` | 任务空闲、宿主机在线；若选 `merge_push_deploy` 需项目已配置 `deploy_command` | `sendCommand(hostId, DisposeTask { task_id, policy })` | `< 150 ms` 静默锁；`> 150 ms` 阶段进度提示；`create_pr` 返回 `pr_url` 或降级 `compare_url` | 冲突自动 `git merge --abort` 并呈 `DISPOSAL_MERGE_CONFLICT` 双动作；鉴权错呈 `GIT_AUTH_FAILED` 跳 `Host Doctor` |
| `派执行器自动解冲突并跑测试` | 合并冲突 `<ErrorBanner />` | 存在 `conflict_files` | 构造带冲突文件与 `base_branch` 的结构化 `SendTurn`（含 `git rebase` 与跑测试指引） | `< 16 ms` 关闭弹层切回工程流进入执行器自动解冲突轮次 | 失败保留当前干净 Worktree |
| `打开 PR 页面` / `复制链接` | 交付结果卡 | `pr_url` 或 `compare_url` 非空 | 桌面调系统默认浏览器打开 / 复制至剪贴板 | `< 16 ms` 打开或提示 `已复制` | 降级复制链接 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 交付收尾为居中 Modal（展示 5 策略说明与继承来源）；冲突自救同时显示 `[派执行器自动解冲突并跑测试]` 与 `[在外部 IDE 中打开处理]` | 交付收尾为 Bottom Sheet（单选卡热区 `>= 48px`）；冲突自救**隐藏 `[在外部 IDE 中打开处理]`**（遵循 `B-01`），凸显 `[派执行器自动解冲突并跑测试]` |
| **键盘 / 焦点 / 软键盘** | `Esc` 退出交付浮层并归还焦点；`:focus-visible` 2px 环 | 禁 `autoFocus`；`Arm-to-Confirm` 回滚按钮全宽 `>= 48px` 防误触 |
| **破坏性确认** | 回滚与 `ForceOverwriteAll` 均须经 `Arm-to-Confirm` 并显式披露 `B-05` 非文件副作用边界 | 同左 |
| **草稿隔离与脏表单保护（`CS-07`）** | 回滚退回原 Prompt 时，若当前 Composer 已有未发新草稿，先弹出内联选择 `[覆盖输入框]` / `[追加到当前草稿后]` 防覆盖心血 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端刚点击「回滚至第 3 轮前」，手机端同一毫秒发起了第 4 轮 `SendTurn` | 宿主机单写 Actor 与 `WorktreeAccessLease` 串行化：若回滚先获写锁，第 4 轮因 `expected_last_turn_seq` 变化自动保护退回草稿；若第 4 轮已开始运行，回滚返回忙碌态提示先中断，绝不损坏 Git 索引 |
| 桌面端完成单轮回滚，离线半天的手机端重连追平 | 因为严禁 `DELETE FROM event_log`，手机端经 `since_seq` 顺序收到 `DomainEvent::TurnRolledBack`，无缝将对应轮次折叠为 `已回滚的尝试（点击展开原记录）`，双端 `(host_id, event_seq)` 100% 一致零脑裂 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出，全量 `#[serde(default)]`）**：
  - 完整复用既有 `ClientCommand::{RollbackTurn, DisposeTask}`、`DomainEvent::{TurnRolledBack, TaskDisposed}`、`RollbackStrategy`、`DisposalPolicy` 与 `HostCapabilities.supports_turn_rollback`；
  - `DomainEvent::TurnRolledBack` 以 `#[serde(default)]` 增量补齐 `restored_prompt: Option<String>` 与 `restored_asset_hashes: Vec<String>`（供前端 100% 还原原 Prompt 与附件芯片）；
  - 新增 `TurnCheckpointSummary { turn_seq: u32, available: bool, oversized_skipped_count: u32, created_at_ms: i64 }` 与 `DriftConflictDetail { target_turn_seq: u32, drifted_files: Vec<String> }`（随 `ROLLBACK_EXTERNAL_DRIFT` 附带冲突文件清单）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**，复用 `0001_host_init.sql` 既有 `turn_checkpoints(task_id, turn_seq, pre_tree_oid, post_tree_oid, post_files_blake3_json, oversized_untracked_json, user_prompt, attachments_json, created_at_ms)`。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `ROLLBACK_EXTERNAL_DRIFT` | （既有码闭环）外部 IDE 修改过受影响文件 | `检测到你在外部编辑器修改了部分文件，已暂停自动覆盖` | `[仅回滚其余文件]` / `[强制全量回滚]` |
| `ROLLBACK_CHECKPOINT_EXPIRED` | 目标轮次超出最近 `10` 轮窗口或引用已清理 | `仅保留最近 10 轮文件快照，该轮检查点已过期` | `[查看可用检查点]` |
| `DISPOSAL_MERGE_CONFLICT` | （既有码闭环）本地合入目标分支发生代码冲突 | `合并至目标分支存在冲突，已安全中止合并保持工作区干净` | `[派执行器自动解冲突并跑测试]` / `[外跳 IDE]` |
| `DISPOSAL_DEPLOY_FAILED` | `merge_push_deploy` 合并推送成功但部署命令返回非零 | `代码已合并并推送，但部署命令执行失败，请查看输出日志` | `[重试部署命令]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本（注册于 `ScriptedMockHarness` / `PlaywrightFixtureBridge`）
- [x] `scenario-16-rollback-clean-and-external-drift`：演示无外部手改时 `Arm-to-Confirm`（含 `B-05` 声明）一键回滚 → 折叠条 + 原 Prompt 恢复；再演示有外部手改触发 `ROLLBACK_EXTERNAL_DRIFT` 选择 `[仅回滚其余文件]` 成功保留手改；
- [x] `scenario-16-create-pr-and-compare-fallback`：演示有 `gh` 时直接返回 `pr_url`；模拟无 `gh` 时确定性降级返回预填 `compare_url` 供一键打开创建 PR；
- [x] `scenario-16-merge-conflict-auto-resolve`：演示 `merge` 遇冲突自动 `git merge --abort` 并渲染 `DISPOSAL_MERGE_CONFLICT`，点击 `[派执行器自动解冲突并跑测试]` 无缝发起解冲突新轮次。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` + `s16_checkpoint_and_disposal` 5/5 100% 通过（真实临时 Git 仓验证：`GIT_INDEX_FILE` 私有 `refs/cc-agent/checkpoints/` 建树、`git log` & `git stash list` 零污染、超过 `10` 轮自动修剪、`12 MiB` 未跟踪文件安全跳过不入树、`KeepExternalEdits` 精确保留外部手改文件、`ForceOverwriteAll` 全量覆盖、`event_log` 零 `DELETE`、无 `gh` 正确拼接 GitHub/GitLab Compare URL、冲突后 `git status --porcelain` 干净）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` + `scripts/check-ui-standards.mjs` + `ts-rs` 零漂移 + `cc-client-wasm` `397,391 B` (`< 400 KiB` gzip)
- [x] Playwright 四象限（`Desktop 1440×900 Dark/Light` + `iOS 390×844 Dark/Light`）：
  - [x] 零横向溢出、零 `console.error`、移动端冲突卡片隐藏外跳 IDE 钮且全宽按钮 `>= 44×48px`
  - [x] 验证 `supports_turn_rollback == false` 时回滚入口自动隐藏（`FD-6` §6.3）

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`7fe72b8`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS (Round 4 · 0 defects)`
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS (Round 4 · 0 violations)`
- **视觉截图抽检结论（4 象限）**：`PASS (8 张 @2x 实机截图覆盖 Desktop/iOS × Dark/Light，零截断/零溢出/触控热区 >= 48px)`
