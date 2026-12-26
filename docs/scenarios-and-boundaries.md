# CC-AGENT-RS 主流使用场景全集、场景驱动拆分与功能边界契约（v1.1）

- **文档版本**：v1.1（补充 `M6` 真机打包装配与 `M7` 个人自进化记忆底座 System 1 / 多项目 6 角色自优化 System 2 场景与边界基线）
- **适用范围**：`cc-agent-rs` 全生命周期需求锚点（驱动 [docs/specs/INDEX.md](specs/INDEX.md) 42 张原子垂直微切片 `S-01` ~ `S-42`）
- **关联基线**：[CONTEXT.md](../CONTEXT.md) ｜ [CODING_STANDARDS.md](../CODING_STANDARDS.md)（`CS-01`–`CS-12`）｜ [docs/functional-details-spec.md](functional-details-spec.md)（`FD-1`–`FD-9` 深层细则与 `ErrorCode`）｜ [docs/domain-spec.md](domain-spec.md)（`v2.0` 与 `GAS-01`–`GAS-04`）｜ [docs/ui-design-spec.md](ui-design-spec.md)（`D2-11`）｜ [docs/roadmap-rs.md](roadmap-rs.md)（`v2.0`）

> **设计铁律**：任何功能切片（`S-xx`）必须能追溯到本文件至少一条真实开发者使用场景（`UC-01` ~ `UC-19`），且严禁突破 **产品能力边界与明确不做清单（`B-01` ~ `B-10`）**——绝不把时间浪费在造残缺轮子上，也绝不让高频日常场景掉进技术模块的夹缝里。

---

## 一、 全量主流使用场景目录（`UC-01` ~ `UC-19`）

按真实开发者的日常工作生命周期划分为六大域（`域 A` ~ `域 F`），完整覆盖 **高频日常 1v1 编码、远程冷启动、异常回滚与冲突、多执行器热切、自主长跑协同、移动通勤运维、真机打包交付、个人自进化记忆与多项目 6 角色自优化**：

### 域 A · 接入、宿主机环境体检与项目冷启动（`UC-01` ~ `UC-03`）

| 场景编号与名称 | 高频终端 | 端到端标准主路径（Happy Path） | 高频异常、边界与确定性恢复路径（零死胡同） | 承接切片 |
|---|---|---|---|---|
| **`UC-01` 宿主机配对、SAS 指纹核验与丢失设备秒级吊销** | Desktop Tauri & iOS PWA | 无配对空态引导 → 扫描 `cc-daemon` 一次性二维码或输入短码 → 双端目视核对 6 位 SAS 短指纹确认 → 登记 `AuthorizedClient` 并自动协商四级加密通道；设备遗失时在任意授权端执行 `Arm-to-Confirm` 吊销，宿主机秒级断流并永久拒收该公钥一切在线/离线密文。 | 配对码 5 分钟过期提供一键刷新；SAS 不匹配立即销毁临时 `X25519` 密钥防中间人；断外网同局域网配对 100% 可用；网络断连自动切至 `8 MiB` 离线密文信箱。 | `S-02`, `S-03`, `S-04`, `S-05` |
| **`UC-02` 宿主机环境体检（Host Doctor）、CLI 登录过期恢复与统一设置中心** | Desktop（含本机重登）& iOS（只读体检 + 策略配置） | 配对完成或随时进入「环境体检与设置中心」（全局唯一设置入口）：自动探测宿主机 `claude`、`codex`、`agy`、`droid`、`git`、`gh` 的路径、版本、订阅登录就绪态与守护服务态（`launchd` / `windows-service`）；在同一入口集中配置 `Relay URL`、`Equivalence Group`、`Fallback Chain`、默认权限档位、外跳 IDE（`Zed/Cursor/VS Code`）与通知免打扰。 | 某 CLI 未安装时仅置灰对应 `Harness` 并给出一键复制官方安装命令，绝不阻断其他可用 CLI；任务执行中途捕获 `auth_expired` 时自动挂起、优先推荐同互通组健康执行器接力，或桌面一键唤起内嵌 PTY 执行 `claude login` / `codex login` / `agy acp --login` 完成后原地续跑。 | `S-07`, `S-10`, `S-17`, `S-20` |
| **`UC-03` 本地已有仓库注册与远程 Git URL 冷启动流式 Clone / 空仓 Init** | Desktop（目录选择/URL）& iOS（URL 远程克隆/空仓新建） | ① 本地仓库：经 macOS / Win11 UNC 路径规范化与 `200 ms` `.git` 预检注册为 `Project`（自动读取默认分支与 `github_repo`）；② 远程冷启动：在 iPhone 或桌面粘贴 `https://` / `git@` 仓库 URL，宿主机调用系统 `git clone --progress` 至 `managed_clone_root/<repo>` 实时流式回传克隆进度并注册；③ 空仓新建：在 `managed_clone_root/<name>` 执行 `git init -b main`；配置 `safe_commands` 与 `deploy_command`。 | 目录不存在或无 `.git` 在 `200 ms` 行内预检拦截；克隆中途点击取消自动清理残缺目录；远端鉴权失败返回结构化 `GIT_AUTH_FAILED` 引导检查宿主机 `git`/`gh` 凭据（遵守 `B-02`，绝不弹窗索取私钥密码）；老用户支持只读导入 v1 项目清单。 | `S-08`, `S-34` |

### 域 B · 日常 1v1 深度编码、精准投喂、审阅与回滚收尾（`UC-04` ~ `UC-08`）

| 场景编号与名称 | 高频终端 | 端到端标准主路径（Happy Path） | 高频异常、边界与确定性恢复路径（零死胡同） | 承接切片 |
|---|---|---|---|---|
| **`UC-04` 创建隔离 Worktree / 受保护主目录任务与并发写互斥** | Desktop & iOS PWA | 在 `Project` 下新建 `Task`，默认基于 `base_branch` 自动创建隔离 Git Worktree 并初始化 `.agents/task/` 资产目录，或显式选择 `main_dir` 主目录模式；左栏 `240px` 项目/任务树实时反馈状态。 | 同一 `Project` 已有活跃 `main_dir` 写任务时，尝试启动第二个 `main_dir` 任务被互斥守卫硬阻断并一键引导切换为隔离 `worktree`；超出项目 `max_concurrent` 自动入 `Queued` 排队，前序任务完结自动拉起。 | `S-09` |
| **`UC-05` 日常上下文精准投喂（`@文件/@目录`、`/` 技能指令、粘贴报错截图）与流式纠偏（Steer / Interrupt）** | Desktop & iOS PWA | 在 IME 双守卫 Composer 输入 `@` `< 20 ms` 模糊检索当前 Worktree 文件/目录插入引用芯片，输入 `/` 唤起当前 Harness 支持的本地 Skill / 快捷命令，或直接 `Cmd+V` 粘贴/手机相册选取报错截图与日志转为附件芯片；发送后经无气泡时间线查看 5 行渐隐 `Thinking` 与 `已探索 N 处代码` 只读工具归并微胶囊；运行中可点「插入引导（Steer）」纠偏，或点红色「中断（Interrupt）」经 `ProcessTreeGuard` 原子强杀整棵孙进程树。 | 上滚 `>= 32 px` 立即解除追底并浮现 `[↓ 回到最新输出 · 新增 N 条动作]`；手动展开的胶囊永久免疫自动折叠（`userToggled = true`）；超大单文件 `@` 引用按预算截断并提示行范围；`> 5 s` 无响应自动浮出 `[转入离线密文信箱排队]` / `[取消并恢复草稿]`；30+ 关机/毁盘/PowerShell Base64 混淆命令 100% 硬拦截。 | `S-06`, `S-10`, `S-11`, `S-12` |
| **`UC-06` “3 秒决策”权限审批、参数原地改写（`updatedInput`）与双端抢批/离线排队消解** | Desktop（`⌘↵`/`⌥↵`/`Esc`）& iOS（`>= 48px` 拒左放右） | 白名单外命令或写操作触发 `ApprovalRequested` → 流内锚定卡片 + 上滚吸顶提醒横幅 + 托盘/收件箱角标三处联动；支持原地编辑待执行命令/JSON（`200 ms` 语法预检通过后将 `updatedInput` 原样回传生效），或选择「本会话信任安全前缀」。 | 桌面与 iPhone 同时打开同一审批卡时，任一端裁决后另一端 `< 100 ms` 平滑转为只读 `已由 iPhone 批准并执行`（正编辑的草稿保留 5 秒可复制摘要，零红框报错）；宿主机离线时审批决策可加密入离线信箱排队并随时撤回。 | `S-05`, `S-13` |
| **`UC-07` 视口级万行 Diff 审阅、行内评论攒批返工、外跳本地 IDE 与 60fps 应急 PTY 终端** | Desktop 右栏 & iOS 顶部分段 | 点击流内文件修改行直达「Diff 审阅」（启动预热 `SyntaxSet` + 两阶段万行 Diff 首屏 `< 20 ms`）；在变更行点击 `+` 写行内审查意见（按 `hostId + taskId` 持久隔离），攒批一键「汇总 N 条评论发回修复」；需重度手改代码一键 `Open in Zed / Cursor / VS Code / Finder / Explorer`；切「终端 PTY」Tab 直连该 Worktree `60fps` `portable-pty` 跑应急命令。 | 二进制文件与超大生成锁文件（`Cargo.lock`/`package-lock.json`）默认折叠按需展开防卡顿；PTY 输出中的 `http://localhost:PORT` 识别为可点击链接唤起系统浏览器（遵守 `B-06`）；任务关闭或强中断时 PTY 孙进程树同步回收 0 残留。 | `S-14`, `S-15` |
| **`UC-08` 单轮改坏快速撤回（Turn-Level Git Checkpoint / Undo）与代码交付收尾（建 PR / 合并 / 冲突自动消解）** | Desktop & iOS PWA | ① **单轮回滚**：每轮 Turn 启动前宿主机记录轻量 Git 树快照锚点，Agent 改坏后点击「回滚本轮文件改动并重写指令」（`Arm-to-Confirm` 明示 `B-05` 仅回滚文件、不回滚外部副作用），秒级复原工作区并将该轮原始 Prompt 无损退回 Composer；② **任务收尾（`DisposalPolicy`）**：`UnderReview` 一键执行 `create_pr`（调用 `gh pr create` 自动拼装摘要与验证证据）、本地 `merge` / `merge_and_push` / `merge_push_deploy` 或 `keep_worktree`。 | 未装或未登录 `gh` 时确定性降级执行 `git push -u origin <branch>` 并生成带预填标题/正文的 GitHub/GitLab Compare PR URL 一键打开或复制；本地 `merge` 命中冲突或主分支脏状态时自动中止脏合并并弹出 `<ErrorBanner />`，提供 **`[一键派当前执行器自动解冲突并跑测试]`** 与 **`[在外部 IDE 中打开处理]`** 双动作（遵守 `B-02`）。 | `S-16` |

### 域 C · 四大执行器调度、无损热切换与外部会话接管（`UC-09` ~ `UC-11`）

| 场景编号与名称 | 高频终端 | 端到端标准主路径（Happy Path） | 高频异常、边界与确定性恢复路径（零死胡同） | 承接切片 |
|---|---|---|---|---|
| **`UC-09` 四大 Harness 自由选用、Droid `>= 15s` 冷启动透明反馈与多订阅 `Channel` 池内直切** | Desktop & iOS PWA | 在同一事件、审批与 Diff 体验下自由切换 `Claude Code`、`Antigravity (ACP)`、`Codex (app-server)` 与 `Factory Droid (ACP)`；Droid 冷启动（实测 `5.7–8.3 s`）严格配备 `>= 15 s` 预算与行内阶段进度文案（`正在启动 Droid ACP…`）；支持同 Harness 多订阅 `Channel` 独立额度监控与池内零交接直切。 | 不合法 `effort` 档位按模型能力边界自动钳制并友好提示；冷启动超时不假死，提供一键重试或切换同等价组健康 `Harness`。 | `S-11`, `S-17`, `S-18`, `S-19` |
| **`UC-10` 等价模型互通组（`opus-5.5`）防假限流、权威 `/handoff` 热切与 `Safe Point` 自动切回（`GAS-02`）** | Desktop Popover & iOS Bottom Sheet | 实时区分真实 `rate_limit_exhausted` 与瞬时网络/代理/5xx 故障（假限流仅退避重试，0 误切）；`>= 80%` 预警自动触发 `Shared Quota Guard` 对监督者降频；`100%` 耗尽或手动热切时：安全暂停 → `BLAKE3` 脏快照 → Verbatim 权威 `/handoff`（不可用时本地合成）→ 继承跨跳 `Lineage Bridge` → 同 Worktree 拉起干净新会话并插入交接分界线；原首选恢复后在无在途写操作的 `Safe Point` 自动切回。 | 切换前如实披露“不迁移源 CLI 私有内部缓存，工作区代码与交接包 100% 保留”；若等价组与备选链均耗尽，任务安全转 `PausedStandby` 并展示最早额度重置倒计时。 | `S-20`, `S-21` |
| **`UC-11` 外部终端/IDE 原生 CLI 会话增量发现、活跃写锁保护与双向无损接管/释放追平** | Desktop & iOS PWA | 宿主机零拷贝（`Cow<str>` `> 300 MiB/s` + 敏感凭据自动脱敏）增量扫描四大 CLI 原生日志目录；侧栏「外部会话」区点击预览；当原终端已退出无活跃写锁时一键「接管为受控任务」在手机或桌面续写；回到电脑可随时「释放回原终端」，再次接管按游标差量追平零消息断层。 | 检测到原终端或 IDE 仍持有活跃进程/文件写锁时**硬性阻断并发写入**，仅开放只读跟随并提示“请先退出原终端进程后再接管”。 | `S-22` |

### 域 D · 自主长跑循环、五角色团队、零 Key 设计与本地定时自动化（`UC-12` ~ `UC-15`）

| 场景编号与名称 | 高频终端 | 端到端标准主路径（Happy Path） | 高频异常、边界与确定性恢复路径（零死胡同） | 承接切片 |
|---|---|---|---|---|
| **`UC-12` Goal Mode 2.0 夜间自主棘轮闭环、独立 `Verify Gate` 与断外网全本地自治（`GAS-01`）** | Desktop & iOS PWA | 为任务挂载 `GoalContract`（目标、锁定 AC 列表、宿主机独立 `verify_command`、最大轮次、`75%` 自动轮转阈值），会话顶栏常驻 `32px` 棘轮 HUD；每轮结算强制由宿主机独立跑 `Verify Gate`，通过的 AC 经 `Acceptance Ratchet` 锁定禁删改；上下文达 `75%` 在安全点自动 `/handoff` 开启新窗口续跑；断外网/停 VPS 全本地 100% 闭环。 | 仅凭 Agent 自报完成绝不放行；连续空转或达到 `max_iterations` 自动熔断暂停并推送结构化失败摘要；随时支持 `pause` / `update` / `verify_now` / `stop`。 | `S-23` |
| **`UC-13` 五角色团队解耦编排、本地 `rmcp` DAG 计划确认与无状态只读监督巡检（`GAS-03` 编排篇）** | Desktop & iOS PWA | 套用 5 角色 `Team Template`（角色槽与 Harness 100% 解耦）；编排者经本地 UDS/NamedPipe `rmcp`（`< 1 ms`，跨任务 100% 隔离）调 `submit_plan` 推送 4 步 DAG 计划卡 → 用户在手机/桌面批准或附修改意见后 `dispatch` 异步派发；`Orchestrator` 与 `Supervisor` 空闲期 **0 驻留进程**，按事件 / 15m 增量 / 20m 卡死三触发器 + Single-Flight 并发合并锁无状态 `resume`；提议改仓库根 `AGENTS.md` 必出 Diff 确认卡。 | 监督者发现偏航或失败调 `request_changes` 自动打回返工，超阈值调 `escalate_to_user` 在收件箱置顶告警；`Reviewer` 与 `Supervisor` 强制 `read_only` 不可写源码。 | `S-24`, `S-25`, `S-26` |
| **`UC-14` 零 API Key 多模态设计稿生成、双端采用与跨工具 ACP `image` 读图还原（`GAS-03` 设计篇）** | Desktop `cc-asset://` & iOS E2EE PWA | 编排者/设计者调本地 MCP `generate_image`（或用户在右栏「设计稿」Tab 主动触发）复用宿主机 Codex 订阅生图 → `BLAKE3` 落盘 `.agents/task/assets/<hash>.png` → 用户在手机或桌面高清审阅对比并点击「采用（Adopt）」→ 下游 `agy`/`droid` 实施者经标准 ACP `image` 内容块直读原图精准还原代码。 | 宿主机未登录 Codex 或生图配额耗尽时，清晰提示改为直接上传本地参考图继续下游实施，绝不阻塞整条协作链。 | `S-27` |
| **`UC-15` 宿主机本地 Cron 定时自动化管理（独立面板）与关机错过窗口补偿** | Desktop & iOS PWA | 在独立「定时自动化（Cron）」抽屉/面板中按 `Project` 创建、编辑、启停、立即试跑或删除本地 `CronJob`（标准 5 段 Cron、一次性 `run_at`、`max_runs` 及执行历史一键跳转对应 `Task`），100% 运行在宿主机本地 `croner`，零云端定时依赖。 | 宿主机关机或休眠错过窗口恢复开机后，按预设策略确定性补偿：默认 `queue` 合并补跑 `1` 次（绝不雪崩连发 10 次）、`skip` 跳过过期窗口、`run_once` 有效期内补执行一次即归档。 | `S-28` |

### 域 E · 多宿主机全局掌控、移动通勤防打扰与生命周期空间治理（`UC-16`）

| 场景编号与名称 | 高频终端 | 端到端标准主路径（Happy Path） | 高频异常、边界与确定性恢复路径（零死胡同） | 承接切片 |
|---|---|---|---|---|
| **`UC-16` 跨 Win11 + Mac 多机统一收件箱/7 列看板、`⌘K` FTS5 毫秒检索、家庭 Wi-Fi `str0m` 直连与历史归档/Worktree 空间回收** | Desktop（托盘 + 全局悬浮窗 + `⌘K`）& iOS PWA（`str0m` 局域网 + Face ID） | ① 同时连接 `Win11-Workstation` 与 `MacBook-Pro`，在「统一待办收件箱」集中清零跨机审批/计划/设计稿采用/监督告警（叠加 `15 s` 推送合并防刷屏与单任务静音/免打扰），在「7 列看板」与全局额度大盘（已缓存 `< 2 ms` 秒切）俯瞰全局；② `⌘/Ctrl+K` 经异步 FTS5 `trigram` `< 10 ms` 检索 10 万条历史与快捷动作；③ 回家同 Wi-Fi 下 iPhone 自动升级 `str0m` 局域网直连（零 VPS 流量）并启用 Face ID 门禁；④ 在归档与空间治理面板一键归档历史任务并安全回收已合并过期 Worktree 与大附件。 | 某宿主机离线不影响其他在线主机及本地只读检索；`str0m` 局域网升级失败无感维持 WSS 零断流；Worktree 垃圾回收对含未合并/未推送改动的脏目录强制默认排除，强删必走 `Arm-to-Confirm`（遵守 `B-07`）。 | `S-02`, `S-03`, `S-05`, `S-29`, `S-30`, `S-31`, `S-32`, `S-33`, `S-34` |

### 域 F · 真机产品打包交付、个人自进化记忆底座与多项目 6 角色自优化（`UC-17` ~ `UC-19`）

| 场景编号与名称 | 高频终端 | 端到端标准主路径（Happy Path） | 高频异常、边界与确定性恢复路径（零死胡同） | 承接切片 |
|---|---|---|---|---|
| **`UC-17` 真机常驻守护装配、桌面 Tauri v2 安装包（`.app`/`.dmg`/`.msi`）与 Web/iOS PWA 一键构建试用闭环** | Desktop Tauri 原生包 & iOS/Web PWA + Host `cc-daemon run` | ① 宿主机运行 `cc-daemon run`（或经 `cc-daemon service install` 自启），常驻挂载 `HostStore` + 四级传输（`Tier0 UDS/NamedPipe` / `LAN` / `iroh` / `cc-relay WSS`）收发泵并绑定四大真 CLI 适配器与 `portable-pty`；② `apps/client/src-tauri` 桥接 `cc-client-core` 全量 IPC 命令/Channel、系统托盘实时角标与全局快捷审批悬浮窗，产出本机开箱可试用的 macOS `.app`/`.dmg` 与 Win11 `.exe`/`.msi`；③ Web/iOS PWA 构建自动串联 `cc-client-wasm` `wasm-bindgen` 启动引导、`manifest.webmanifest` 与 `sw.js`，经 `cc-relay --pwa-dir` 托管后即可真机扫码 SAS 配对试用。 | 无商业代码签名证书环境默认支持本机 Ad-hoc 签名打包试用并提供首次打开指引（遵守 `B-10`）；WASM 加载异常或本机 `cc-daemon run` 未启动时由 `<ErrorBanner />` 精确区分并给出一键复制启动命令/立即重连；守护重启自动收割遗留孙进程组。 | `S-35`, `S-36`, `S-37` |
| **`UC-18` 个人自进化记忆底座（System 1：全项目无感物料采集、人类表达缺陷转译、三层模型轮转洗炼、RSI 版本树与首轮 14 槽动态挂载）** | Desktop & iOS PWA（「自进化记忆」独立控制台 + 全项目底层无感生效） | ① **零延迟无感采集**：在任意项目日常纠偏对话、`Steer` 插队（权重 `4`）、`Turn` 回滚/`Interrupt`（权重 `5`）、计划/审批附注驳回与 Diff 攒批返工（权重 `4`）、手动跨执行器救场切换（权重 `2`）及外部历史会话扫描时，宿主机经 `SecretRedactor` 脱敏 + 孤立斜杠全角中和（`/handoff` → `／handoff`，防 CLI 技能劫持）异步落库 `learning_episodes`（跳过“确认/继续”低信息短句与系统唤醒词）；② **非打扰批量洗炼**：仅在任务归档结项、单任务 `pending` 物料累积权重 `>= 5` 且空闲满 `90 s`、本地 `croner` 定时（默认 `30 * * * *`）或手动点「立即洗炼」时，由宿主机隐形内部载体任务（不污染侧栏与看板、零依赖特定业务仓）经独立三层模型轮转链（主模型 → 最多 `5` 个备选槽 → 同机富余订阅池自动兜底，不覆写主绑定）洗炼为双层五类记忆（`Global`：`persona_style` 个人风格、`expression_defect` 人类表达缺陷与隐含意图转译、`defect_guardrail` 分级工程盲区护栏、`portable_skill` 跨项目技能；`Project`：`project_rule` / `project_skill`）；③ **RSI 防劣化与零选择自动生效**：每次 `CREATE/REVISE/MERGE/PROMOTE`（同域相似度 `>= 0.52` 自动语义合并防碎片）写入 `learning_revisions` 支持一键回滚；新建会话首轮严格按 `4/5/5`（硬上限 `14` 槽、`<= 3,200` 字符）注入个人助手 Preamble（用户可见消息流保持纯净），超额转为 `domain_triggered` 按路径/任务域动态挂载并按贝叶斯效用分更新；`>= 2` 个独立项目验证有效的同构规则自动剥离路径晋升至 `Global`；全局规则/技能自动写宿主机 `~/.agents/{rules,skills}/` 白名单，项目注册/接管/首开会话无损更新 `AGENTS.md` / `CLAUDE.md` / `GEMINI.md` 受控区块；同时聚合 *MGM* 跨引擎胜率在 Composer 提供轻量推荐胶囊。 | 主动纠偏严格**分级触发**（小修/明确指令零打扰直行；仅在新项目/新模块冷启动、大范围 UI 改版、脏目录部署、疑似明文密钥 4 类场景输出 `<= 5` 行边界提示）；单轮 AI 洗炼 `0` 次有效工具写回且未显式分拣时**严禁将 `pending` 物料标为 `skipped`**，自动轮转下一备选模型重试，全链耗尽原样保留 `pending` 并记录失败原因；同一洗炼线程 `>= 8` 轮自动便携交接换新会话；多宿主机间经客户端 E2EE 通道同步 `Global` 记忆包，`cc-relay` 保持 0 明文（遵守 `B-04`、`B-08`）。 | `S-38`, `S-39` |
| **`UC-19` 通用项目与 `cc-agent-rs` 自优化系统（System 2：三级功能树 + L2 整批七态微规格卡、扫修分离问题池、单隔离 Worktree 6 角色流水线、防死锁四重门禁与双轨合入/三级 Diff 回看）** | Desktop & iOS PWA（「项目自优化」独立控制台 + 统一待办收件箱） | ① **底座桥接与三级功能树**：显式构建于 System 1 之上（通过 `FoundationBridge` 读取个人风格、表达缺陷转译与报错/纠偏摩擦信号），为 `cc-agent-rs` 内置全栈三级功能树（硬封顶 `L1 功能域 × L2 垂直模块 × L3 原子切片`）与 L2 整批七态 `Zero-Stub` 微规格卡（含 `surface_kind: UiUx \| BackendState \| HostRuntime`、路径白名单、同批邻卡不变量与 `< 10 s` Tier-1 定向快测命令），并为任意第三方仓库支持自动 3 级功能树合成与 `/feedback` 常驻反馈修复 + 本地 `croner` 定时巡检；② **扫修分离与冷区调度**：隔离临时 Worktree 只读广度扫描一次产出多条带源码实证的 `Findings Backlog`（指纹 + 同文件 Jaccard `>= 0.62` 去重，扫完即焚 0 残留），调度器按「未覆盖冷区优先 → 摩擦信号与待修问题加权 → 节点健康度」选点，`HEALTHY_NOOP` 写入 `24h` 冷静期，同节点连续局部修补 `>= 3` 次自动升级为 `arch_consolidation`；③ **单隔离 Worktree 6 角色关注点分离流水线**：开跑前无损 `git fetch` 基线对齐（`synced / fast_forwarded / branched_from_origin / local_ahead / diverged` 五态），共享 1 个隔离 Worktree 按 `① Scanner → ② Architect (<= 4 生产文件白名单) → ③ Implementer ⇄ ④ Reviewer (独立静态盲审) ⇄ ⑤ Tester (定向补测实跑) → ⑥ Evolver (知识蒸馏反哺)` 启动独立新鲜上下文会话，支持 6 角色独立绑定 `ExecutorTriple` 与三层额度轮转；④ **四重门禁、双轨合入与三级 Diff 回看**：通过白名单/敏感文件（Gate 1）、声明式不变量/零密钥/`surface_kind` UI 守卫（Gate 2）、生产净增预算（Gate 3）、宿主机定向编译单测（Gate 4）后，后端/宿主机低风险全绿且未分叉可按 `auto_merge_low_risk` 自动合入，显性 `ui_ux` / `arch_consolidation` / `diverged` 必入 `review_ready` 提案卡（联动统一收件箱，附 6 角色回执与三级离线可查 Unified Diff，一键批准合入并自动结项问题池）。 | ① **防 Catch-22 死锁**：`BackendState` / `HostRuntime` 切片在 Gate 2 强制豁免前端生产文件要求；② **防死循环退避**：单节点首次 `gate_failed` 允许带 `failure_blacklist` 重试 `1` 次，连续 `2` 次失败或门禁配置冲突自动写入 `12h–24h` 退避冷却（问题池 `attempt_count >= 3` 自动跳过无人值守轮询）；③ **防移动球门与防分支碰撞**：返工上限 `2` 轮，当 `④ Reviewer` 已 `PASS` 仅因 `⑤ Tester`/Gate 4 返工时复审严格限定本轮增量 Diff Hunks，同父模块存在 `review_ready` 待合入分支时自动轮换其他功能域防合并冲突；④ **防误杀与防越权**：只读角色（`①/②/④`）强制前后 `BLAKE3` 工作树零修改校验与非空输出校验，阶段超时按活跃心跳动态宽限（`8m` 静默 → `35m` 软超时 / 持续活跃 `60m` 硬上限），Gate 4 优先提取 `FAIL / error[E...]` 根因行，活跃沙箱工具权限阻塞直透控制台内联审批，门禁失败自动丢弃回收沙箱 0 残留（遵守 `B-09`）。 | `S-40`, `S-41`, `S-42` |

---

## 二、 产品功能边界、明确不做清单与外部工具交界（`B-01` ~ `B-10`）

以下十条边界红线具有与 `CODING_STANDARDS.md` 同等的审查执法效力（`/review` **Spec Reviewer** 凡发现越界实现以下 `Non-Goals`，一律判定为 `Scope Creep` 打回）：

| 边界编号 | 边界主题 | 系统职责内（In-Scope） | 明确不做（Non-Goals · 严禁造残缺轮子） | 与外部工具的确定性交界（Handoff Contract） |
|---|---|---|---|---|
| **`B-01`** | **编排审阅工作台 vs 通用代码编辑器（IDE）** | 四处受控结构化写输入：① Composer（`@`/`/`/图片附件）；② 审批卡 `updatedInput` 原地改写；③ Diff 行内审查评论发回 Agent 修复；④ 应急 PTY 终端。 | **不做**通用多文件自由源码编辑器、内置 LSP 补全、语法树重构或图形断点调试器。 | 在任务顶栏与 Diff 文件头提供一键 **`Open in Zed / Cursor / VS Code / Finder / Explorer`**（于 `S-07` 统一设置偏好），重度手写代码 1 秒无缝切至本地专业 IDE。 |
| **`B-02`** | **Git / 代码托管鉴权与合并冲突处理** | Worktree 建删、增量脏扫描、两阶段 Diff、`gh pr create` 建 PR、本地 `merge` / `push` 与合并冲突状态检测。 | **不做**自研 Git SSH 私钥密码输入框、内置 GitHub/GitLab OAuth 后台、以及半吊子图形化三路合并冲突编辑器。 | 100% 复用宿主机用户态已配置的 `git` 与 `gh` 凭据；缺失/未登录 `gh` 时自动降级为 `git push -u` + 生成预填标题/摘要的 Compare PR URL；合并遇冲突立即中止脏状态并提供 **`[一键派当前执行器自动解冲突并跑测试]`** 或 **`[外跳本地 IDE]`**。 |
| **`B-03`** | **四大 CLI 订阅认证与安装生命周期** | `Host Doctor` 本地只读探测安装路径、版本与登录态；运行中精准识别 `auth_expired` 并联动降级或恢复。 | **不代存、不破解、不逆向提取、不跨网中转** Claude / ChatGPT / Google / Factory 底层 OAuth 或 Cookie 凭据，不做移动端代理第三方网页登录。 | 未安装给出官方安装命令一键复制；`auth_expired` 优先切同 `Equivalence Group` 健康执行器，或在本机桌面一键拉起内嵌 PTY 执行原生登录命令（如 `claude login` / `codex login` / `agy acp --login`）完成后原地续跑。 |
| **`B-04`** | **单所有者多自有设备 vs 多人团队 SaaS** | 单开发者（Single-Owner）跨多台自有宿主机（Mac / Win11 / Linux）与多台自有终端（桌面 / iPhone）的零知识端到端编排。 | `v2.0` **不做**中心化用户注册登录、多租户组织管理、RBAC 细粒度团队权限、多人实时协作评论与云端计费。 | 设备信任完全基于点对点 `Ed25519` 公钥 SAS 配对与随时吊销；`Relay` 保持严格零数据库、零账号目录。 |
| **`B-05`** | **Turn 文件快照回滚 vs 外部不可逆副作用** | 每轮 Turn 启动前记录 Worktree 轻量 Git 树快照；支持一键回滚该轮工作区受控文件变更并逐字还原用户输入 Prompt。 | **不承诺**时间旅行级虚拟机快照回滚，不回滚宿主机外部副作用。 | 回滚前的 `Arm-to-Confirm` 提示明确披露：“仅还原当前 Worktree 文件，无法撤销已发出的外部网络请求、外部数据库写入、系统全局安装包或已 `git push` 的远端提交”。 |
| **`B-06`** | **本地开发服务运行与浏览器预览** | 在 `portable-pty` 应急终端或工具执行输出中运行开发服务器并高亮识别本地/局域网访问 URL。 | **不内嵌**应用内 Chromium 浏览器预览窗，**不经** `cc-relay` 公网中继反向代理高带宽本地开发服务端口。 | 终端或日志中的 `http://localhost:PORT` / 局域网地址点击后直接唤起当前设备原生系统浏览器打开。 |
| **`B-07`** | **磁盘空间治理、离线配额与推送防轰炸** | 历史任务归档、已合并过期 Worktree 与大附件安全清理面板；`8 MiB` 密文信箱配额管理；VAPID 突发推送合并与免打扰。 | **不静默自动删除**含未提交/未合并代码的 Worktree，**不突破** `Relay` 零知识配额向云端无限堆积历史日志，**不向手机无节制连发**每一条审批推送。 | 脏 Worktree 默认排除在批量回收之外（强删必经二次 `Arm-to-Confirm`）；离线信箱硬上限 `8 MiB / 7d TTL`；VAPID 同任务 `15 s` 突发合并去重，支持单任务静音与全局免打扰时段。 |
| **`B-08`** | **非参数式 Meta-Harness 自进化记忆 vs 模型微调/云端明文库/仓库脏污染** | 运行于 `Host SSoT`（`host.db`）的本地双层五类记忆、`learning_episodes` 无感脱敏与斜杠中和采集、独立三层模型轮转异步洗炼、`learning_revisions` 版本树一键回滚、Turn-1 `14` 槽（`<= 3,200` 字）+ `domain_triggered` 动态挂载、*MGM* 跨引擎路由先验及配对宿主机间 E2EE 全局记忆同步。 | **不做** LLM 权重微调（LoRA/RLHF）或外置向量数据库进程；**严禁**在 `cc-relay` 存储或解密任何记忆明文（严守 `B-04`）；**严禁**每条对话消息同步阻塞跑洗炼；**严禁**向第三方新项目静默散落未跟踪 `.agents/` 碎片污染 `git status`；`0` 次有效写回时**严禁**把 `pending` 物料标为 `skipped`。 | `Global` 规则与技能仅写入宿主机用户主目录白名单 `~/.agents/rules/<slug>.md` 与 `~/.agents/skills/<slug>/(SKILL\|REFERENCE).md`（严格校验 `..` 与父目录软链防逃逸）；项目级 `AGENTS.md` / `CLAUDE.md` / `GEMINI.md` 仅更新带起止注释锚点的受控区块，100% 保留用户手写内容。 |
| **`B-09`** | **隔离沙箱 6 角色自优化流水线 vs 主工作区盲改、深层碎切片与死循环空转** | 构建于 System 1 之上的三级功能树（硬封顶 3 级）+ L2 整批七态微规格卡、扫修分离 `Findings Backlog`、单隔离 Worktree 6 角色流水线、按角色 `ExecutorTriple` 覆盖、`BLAKE3` 只读角色零修改守卫、`surface_kind` 感知四重门禁、双轨合入（`auto_merge_low_risk` vs `review_ready`）与三级离线可查 Diff 快照。 | **严禁**在用户 `main_dir` 直接跑自优化写任务；**严禁**把功能树拆到 4–5 级单文件/单按钮刷微补丁；**严禁** `② Architect` 单轮放开 `> 4` 个生产文件白名单；**严禁**对 `BackendState` / `HostRuntime` 切片强索前端 UI 文件造成死锁；**严禁**在连续失败节点上无冷却无限重抽；**严禁**在单切片内跑慢速全量 Playwright 浏览器 E2E。 | 主目录脏时基于远端/基准提交派生隔离 Worktree（绝不 `git reset --hard`）；首次 `gate_failed` 允许带 `failure_blacklist` 重试 1 次，连续 2 次失败进入 `12h–24h` 冷却；显性 `ui_ux` / `arch_consolidation` / `diverged` 统一汇入待办收件箱经人工预览 Diff 一键合入。 |
| **`B-10`** | **本地开箱客户端打包与常驻守护 vs 托管商业证书与静默后台热更** | `cc-daemon run` 真机常驻引擎泵、Web/iOS PWA `cc-client-wasm` 自动引导与 `manifest.webmanifest`/`sw.js`、Tauri v2 `src-tauri` 桌面原生壳与本机 `.app`/`.dmg`/`.msi` 构建链路。 | **不在**源码仓内置私有商业签名证书密钥，**不做**绕过系统包管理器的后台静默二进制强更。 | 开箱支持无商业证书本机 Ad-hoc 签名打包试用，可选通过环境变量注入正式公证/EV 签名凭据。 |

---

## 三、 `UC-01..UC-19` ↔ `S-01..S-42` 双向追溯覆盖矩阵

> 公共底座说明：**`S-01`（11 包 Workspace 与 10 大受控原语实验室）** 为全部 `UC-01` ~ `UC-19` 提供统一 UI 原语与构建合规基线；**`S-33`（全栈对抗安全与四象限无障碍总检）** 为 `M0`–`M5` 执行终验收安全与无障碍压测；**`S-37` / `S-42`** 分别承担 `M6` / `M7` 里程碑批处理 Tier-3 回归总检。

| 主流场景 | 承接原子微切片（`docs/specs/INDEX.md` v5.0） | 关联边界红线 | 关联黄金场景 / 补测 |
|---|---|---|---|
| **`UC-01` 配对、SAS 核验与秒级吊销** | `S-01`, `S-02`, `S-03`, `S-04`, `S-05` | `B-04`, `B-07` | `SR-01`, `SR-02`, `SR-03`, `SR-11` |
| **`UC-02` Host Doctor、登录恢复与统一设置** | `S-07`, `S-10`, `S-17`, `S-20` | `B-01`, `B-03`, `B-07` | `SR-07` |
| **`UC-03` 本地仓库注册与远程 URL Clone/Init** | `S-08`, `S-34` | `B-02` | `D2-08` |
| **`UC-04` 隔离 Worktree 与并发写互斥** | `S-09` | `B-05` | 同目录互斥硬守卫 |
| **`UC-05` `@`/`/`/截图投喂与流式 Steer/Interrupt** | `S-06`, `S-10`, `S-11`, `S-12` | `B-01`, `B-03` | `GAS-04`, `CS-05` |
| **`UC-06` 3 秒审批、`updatedInput` 与双端抢批** | `S-05`, `S-13` | `B-01`, `B-07` | `CS-07` |
| **`UC-07` 万行 Diff、行内评论、外跳 IDE 与 PTY** | `S-14`, `S-15` | `B-01`, `B-06` | `SR-08`, `SR-10` |
| **`UC-08` Turn 单轮回滚与 PR/合并冲突消解** | `S-16` | `B-02`, `B-05` | 交付闭环零死胡同 |
| **`UC-09` 四大 Harness 与 Droid 慢启动/双池** | `S-11`, `S-17`, `S-18`, `S-19` | `B-03` | `SR-05`, `SR-06` |
| **`UC-10` `opus-5.5` 无损 `/handoff` 热切与切回** | `S-20`, `S-21` | `B-03` | **`GAS-02`** |
| **`UC-11` 外部会话增量发现、写锁保护与接管** | `S-22` | `B-03` | `SR-10-CPU` |
| **`UC-12` Goal Mode 2.0 棘轮与断外网自治** | `S-23` | `B-05` | **`GAS-01`** |
| **`UC-13` 五角色团队、`rmcp` DAG 与无状态监督** | `S-24`, `S-25`, `S-26` | `B-04` | `SR-09`, **`GAS-03`** |
| **`UC-14` 零 Key 生图采用与 ACP 读图还原** | `S-27` | `B-03` | **`GAS-03`** |
| **`UC-15` 宿主机本地 Cron 定时自动化与补偿** | `S-28` | `B-07` | 离线补偿零雪崩 |
| **`UC-16` 多机收件箱/看板、`⌘K`、局域网与归档 GC** | `S-02`, `S-03`, `S-05`, `S-29`, `S-30`, `S-31`, `S-32`, `S-33`, `S-34` | `B-04`, `B-06`, `B-07` | `DG-3`, `SR-04`, `SR-03` |
| **`UC-17` 真机守护装配、Tauri 桌面安装包与 PWA 引导** | `S-35`, `S-36`, `S-37` | `B-10` | `SR-10`, `SR-11`, `M6` Tier-3 |
| **`UC-18` 个人自进化记忆底座（System 1）** | `S-38`, `S-39` | `B-04`, `B-08` | `FD-8` 零泄漏 / 零误删 |
| **`UC-19` 通用项目与 `cc-agent-rs` 6 角色自优化（System 2）** | `S-40`, `S-41`, `S-42` | `B-08`, `B-09` | `FD-9` 零死锁 / `M7` Tier-3 |
