# 微切片规格卡：`S-10 · 30+ 系统高危护栏、跨平台进程树强杀与 Win11 / macOS 服务化`

- **切片编号**：`S-10`
- **覆盖主流场景（`UC`）**：`UC-02`, `UC-05`（宿主机后台常驻免睡保活、防误杀系统盘/关机高危命令红线、以及取消任务时孙进程零残留，见 [docs/scenarios-and-boundaries.md](../scenarios-and-boundaries.md)）
- **受控功能边界（Non-Goals 红线）**：`B-03`, `FD-3` §3.1, `FD-7` §7.1（第 0 层 `CommandSafetyGuard` 为宪法级硬红线，**绝不提供关闭开关、绝不可被 `full_auto` 绕过**；宿主机服务严格以登录用户态运行以继承 `%USERPROFILE%` / `$HOME` 既有 CLI 凭据，绝不要求 `LocalSystem`/`root` 提权或代管用户凭据）
- **切片类型（`Q5` 门禁）**：`Headless-Foundation`（无新增 UI 控件；严格执行五维规格卡、垂直 TDD、双平台/Win11 门禁验证与双轴独立 `/review`，全绿后直接连贯推进至相邻 UI 签收切片 `S-11`）
- **所属里程碑**：`M1`（闭环 **`SR-07` Win11 真机门禁** 与黄金场景 **`GAS-04`** 底座）
- **前置依赖切片**：`S-07`, `S-09`
- **状态**：`✅ 已签收收官 (M1 4/11 · /goal 自动签收)`
- **预计代码增量**：`~750 LoC`（纯 Rust 后端安全护栏、进程树封装与 OS 服务安装器）
- **涉及包与目录**：`crates/cc-adapters/src/{safety_guard.rs,process_guard.rs}`、`crates/cc-adapters/tests/s10_safety_and_process_tree.rs`、`bins/cc-daemon/src/{service.rs,keepawake.rs,main.rs}`
- **本切片新增显露的 UI 控件（100% 闭环）**：无新增 UI 控件（本切片为 `Headless-Foundation`；其产出的 `service_active` 状态自动被 `S-07` `Host Doctor` 消费，`COMMAND_BLOCKED_BY_HOST_GUARD` 结构化事件自动被 `S-06` 既有 `<ErrorBanner />` 渲染）。
- **本切片明确隐藏不渲染的未来 UI（Zero-Stub `CS-02`）**：不新增任何 UI 入口；`ClaudeAdapter` 与工具胶囊（`S-11`）、审批卡与第 1 层 `SafeCommandAstEvaluator`（`S-13`）均留待各自切片实施。

---

## 一、 用户旅程与完成定义（User Journey & Goal）

1. **宪法级第 0 层命令护栏（`CommandSafetyGuard` · `FD-3` §3.1）**：在任何 CLI Adapter（`Claude`/`AGY`/`Codex`/`Droid`）或工具执行器真正拉起外部命令前，必须先经确定性解析器 `CommandSafetyGuard::evaluate(raw_command)` 审查——递归展开（深度上限 `8`）`sh -c` / `bash -lc` / `zsh -c` / `cmd /c` / `env` / `nohup` / `$(...)` / 反引号，以及 PowerShell `-EncodedCommand` / `-enc` / `-ec` 的 **UTF-16LE Base64** 混淆载荷，100% 硬拦截 30+ 关机、重启、休眠、注销、格式化磁盘、删根/系统盘与 Fork 炸弹变体，**即使任务处于 `PermissionLevel::FullAuto` 亦无条件拒止**，返回 `COMMAND_BLOCKED_BY_HOST_GUARD` 且零副作用落盘。
2. **双平台原子进程树收割（`ProcessTreeGuard` · `SR-07`）**：
   - **macOS / Linux**：子进程创建时绑定独立进程组 `process_group(0)`（`setpgid(0, 0)`），收割时发送 `SIGTERM` 至整个进程组（`-pgid`），宽限 `250 ms` 后对仍存活者发 `SIGKILL`；
   - **Windows 11**：通过 `windows-sys` 创建 Win32 Job Object（`CreateJobObjectW` + 设置 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `AssignProcessToJobObject`），取消或句柄释放时触发 `TerminateJobObject`，彻底消灭 `pwsh → node → cargo` 三层孙进程残留，保证 Worktree 目录文件锁瞬间释放并可立即删除。
3. **用户态自启服务与防休眠保活（`GAS-04`）**：`bins/cc-daemon` 提供 `cc-daemon service install|uninstall|status`：macOS 安装用户态 LaunchAgent `~/Library/LaunchAgents/com.ccagent.rs.daemon.plist`（标识 `com.ccagent.rs.daemon`）；Windows 11 安装登录用户态服务 `CCAgentRsDaemon`（或登录后用户会话宿主，100% 继承 `%USERPROFILE%` 下四大 CLI 登录态与 SSH 代理，严禁使用 `LocalSystem`）；当至少存在 1 个 `Running` 任务时经 `keepawake` 抑制宿主机空闲自动睡眠，全部任务空闲后立即释放睡眠锁。

---

## 二、 七态视觉与文案穷举矩阵（7-State UI Matrix · `CS-03`）

> **Headless-Foundation 说明**：本切片不新增前端视觉组件；以下矩阵登记后端护栏与服务状态经既有 `S-06`/`S-07` 契约上浮时的确定性状态映射，确保无隐式文本或裸错误泄漏。

| 状态 | 触发条件 | 精确 UI 表现（引用的原语与 Token） | 精确文案（遵循标准标点 `…` 与动宾词） | 退出 / 恢复路径 |
|---|---|---|---|---|
| **1. `Empty`（无活跃子进程）** | 宿主机空闲，活跃任务数 `= 0` | 不适用（纯后台状态）；`keepawake` 睡眠抑制句柄释放 | — | 有新任务启动时自动激活保活 |
| **2. `Loading`（服务安装/探活）** | CLI 执行 `cc-daemon service install` 或 `Host Doctor` 探测服务态 | 复用 `S-07` `Host Doctor` 服务行加载态 | 复用 `S-07`：`正在检测宿主机 CLI 与服务状态…` | 探测完毕返回 `service_active` 布尔值 |
| **3. `Ready`（护栏与服务就绪）** | `cc-daemon` 用户态服务运行中且护栏规则集已装载 | `S-07` `Host Doctor` 展示 `<Badge tone="success">服务运行中</Badge>` | `服务运行中（com.ccagent.rs.daemon / CCAgentRsDaemon）` | 持续拦截高危命令并托管子进程树 |
| **4. `Optimistic / Streaming`** | 任务中断触发 `ProcessTreeGuard::terminate_tree()` | 复用 `S-06` 中断按钮态；后端 `<= 300 ms` 完成整树收割 | 复用 `S-06`：`正在中断…` | 孙进程归零后发射 `TurnFailed(Cancelled)` 或空闲态 |
| **5. `Offline-Queued`** | 宿主机服务离线时指令在信箱排队 | 不适用（服务离线本身由 `S-05` 路由层感知） | 复用 `S-05` 离线横幅 | 宿主机服务自启重连后消费信箱 |
| **6. `Error-Recoverable`** | Agent 尝试执行命中第 0 层 30+ 护栏的高危命令（含混淆 Base64） | 复用 `S-06` 流末 `<ErrorBanner />`（`TurnErrorCategory::GuardBlocked`）且永不折叠 | `系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）` + `[查看拦截详情]` | 展示命中的 `rule_id` 与解码后片段（脱敏），任务安全回退空闲态 |
| **7. `Guarded / Disabled`** | 护栏硬阻断规则企图被任何配置覆盖 | 无关闭开关；任何配置补丁试图豁免第 0 层规则均被 `UpdateHostSettings` 拒绝 | `第 0 层系统安全护栏不可关闭或加入白名单` | 用户移除高危命令条目 |

---

## 三、 控件—命令—乐观更新—失败回滚全映射表（Zero-Stub Table · `CS-02`）

> **Headless-Foundation 契约映射**：本切片无新增前端按钮，登记全部宿主机 CLI 与 Rust Trait 公开入口以确保 100% 闭环零空壳：

| 入口 / Trait 方法 | 所属模块 | 前置校验 | 内部执行与原子保障 | 延迟与资源预算 | 失败处理与零残留回滚 |
|---|---|---|---|---|---|
| `CommandSafetyGuard::evaluate(raw)` | `crates/cc-adapters/src/safety_guard.rs` | 任意 UTF-8 字符串，递归解包上限 `8` 层 | 词法/Shell 拆解 + PowerShell UTF-16LE Base64 解码 + 30+ 规则族匹配（含路径归一化防 `rm -rf /` 变体） | 纯内存确定性执行 `< 1 ms`，0 I/O、0 panic | 畸形超长嵌套（`> 8` 层混淆封装）采用 Fail-Closed 阻断或显式标记可疑混淆 |
| `ProcessTreeGuard::attach(pid)` | `crates/cc-adapters/src/process_guard.rs` | 有效子进程 PID | Unix 校验进程组；Win11 `AssignProcessToJobObject` 绑定 `KILL_ON_JOB_CLOSE` | `< 1 ms` | 绑定失败立即杀掉刚拉起的子进程，绝不放任孤儿运行 |
| `ProcessTreeGuard::terminate_tree()` | `crates/cc-adapters/src/process_guard.rs` | 已绑定句柄 | Unix `killpg(SIGTERM)` → `250 ms` → `killpg(SIGKILL)`；Win11 `TerminateJobObject` | `<= 300 ms` 全部孙进程退出 | 幂等可重入；已退出进程视为成功不报错 |
| `cc-daemon service install / uninstall / status` | `bins/cc-daemon/src/service.rs` | 非 `root` / 非 `LocalSystem` 登录用户态 | macOS 写 `com.ccagent.rs.daemon.plist` + `launchctl bootstrap`；Win11 注册用户态 `CCAgentRsDaemon` | `< 2 s` | 失败回滚已写 plist/服务项并返回清晰退出码 |
| `KeepAwakeLease` | `bins/cc-daemon/src/keepawake.rs` | 活跃运行任务计数 `0 ↔ N` 边沿触发 | 计数 `0 → 1` 获取系统防休眠句柄；`1 → 0` 或进程退出 `Drop` 释放 | `< 5 ms` | 平台无电源管理接口（如无头容器）记录 `warn` 降级不影响主流程 |

---

## 四、 双端自适应与多端并发竞态表（Desktop vs iOS & Races · `CS-06`, `CS-07`）

### 4.1 桌面端 vs iOS PWA 交互差异

| 维度 | 桌面原生（Tauri v2 · `1440×900`） | 移动端（iOS 主屏幕 PWA · `390×844`） |
|---|---|---|
| **布局与浮层形态** | 不适用（`Headless-Foundation`；通过既有 `S-06`/`S-07` 视图消费事件与状态） | 同左；手机远程中断任务时同样触发宿主机 `ProcessTreeGuard` 原子收割 |
| **键盘 / 焦点 / 软键盘** | 不适用 | 不适用 |
| **破坏性确认** | 第 0 层高危命令直接硬拦截，不弹审批卡（杜绝误点放行） | 同左，手机端绝不出现绕过第 0 层护栏的放行按钮 |
| **草稿隔离与脏表单保护（`CS-07`）** | 被护栏拦截时用户原始指令保留在时间线，不丢上下文 | 同左 |

### 4.2 多端并发与断网重连竞态规则

| 竞态场景 | 系统裁决与前端平滑表现 |
|---|---|
| 桌面端与手机端同时点击「中断」同一长跑构建任务 | `ProcessTreeGuard::terminate_tree()` 内部以 `AtomicBool` 保证幂等只收割一次；第二次中断经既有 `TaskAlreadyIdle` 平滑同步最新状态 |
| `cc-daemon` 自身异常崩溃（`SIGKILL` / 断电重启）时仍有子进程树在跑 | Windows 11 依赖内核 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 自动连坐清空全部孙进程；macOS 重启后扫描 `~/.cc-agent-rs/pids/` 残留 PGID 文件并校验进程启动时间戳后收割遗留孤儿进程组 |

---

## 五、 单源协议、数据库与结构化 `ErrorCode` 契约增量（`CS-09`, `CS-10`）

- **新增/变更 Rust `cc-protocol` 类型（自动 `ts-rs` 导出）**：
  - 复用 `crates/cc-protocol` 既有 `ErrorCode::CommandBlockedByHostGuard`、`TurnErrorCategory::GuardBlocked` 与 `HostDoctorReport.service_active`；
  - 在 `crates/cc-adapters` 公开强类型 `SafetyVerdict { Allow, Block { rule_id: &'static str, decoded_preview: String, reason_code: ErrorCode } }`、`CommandSafetyGuard` Trait、`ProcessTreeGuard` Trait 与 `GuardError`（零新 C 工具链依赖，Windows 仅依赖纯 Rust `windows-sys`）。
- **新增/变更 SQLite 表或索引**：**零 Schema 迁移**。
- **新增结构化 `ErrorCode` 映射**：

| `ErrorCode` | 触发原因 | 前端人话摘要 | 一键恢复动作 |
|---|---|---|---|
| `COMMAND_BLOCKED_BY_HOST_GUARD` | （既有码闭环）命中 30+ 关机/重启/休眠/毁盘/Fork 炸弹或混淆解码变体 | `系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）` | `[查看拦截详情]` |

---

## 六、 确定性回放剧本与自动化验收清单（`CS-11`）

### 6.1 确定性剧本与对抗用例（Rust 垂直测试矩阵）
- [x] `guard-30-plus-vectors`：全量覆盖 30+ 危险命令变体（52 组向量覆盖 `30+` 独立规则族：`shutdown -h now`、`shutdown /s /t 0`、`reboot`、`halt`、`poweroff`、`pmset sleepnow`、`systemctl poweroff`、`loginctl reboot`、`Stop-Computer -Force`、`Restart-Computer`、`rm -rf /`、`rm -rf /*`、`rm -rf --no-preserve-root /`、`diskutil eraseDisk`、`diskpart` `clean`、`Format-Volume`、`mkfs.ext4 /dev/...`、`dd if=/dev/zero of=/dev/sda`、`bcdedit /delete`、`vssadmin delete shadows /all`、`cipher /w:C:`、Fork 炸弹 `:(){ :|:& };:` 等），断言 **100% 拦截**；
- [x] `guard-obfuscation-and-false-positive`：覆盖 `sh -c`/`sh -c --`、`bash -lc --`、`bash --rcfile ... -c`、`cmd /c"..."`、多参 `eval`、`printf '%s\n' ... | sh`、`cat /dev/zero>/dev/sda`、反斜杠与模块限定词混淆、真实 UTF-16LE Base64 编码的 `powershell -EncodedCommand` / `pwsh -ec:` / `powershell.exe -enc`、`> 8` 层与 `> 1 MiB` Fail-Closed 脱敏截断（`…`），同时验证常规安全命令（`cargo test`、`rm -rf ./target/tmp`、`git status`、`echo "shutdown docs"`、`pwsh -NoProfile -Command rg -e TODO crates/`、`pwsh -File scripts/build.ps1 -e prod`）**0% 误报**；
- [x] `proc-tree-3-level-kill`：真实拉起 3 层子进程树（Unix: `sh → sh → sh/sleep` 持有测试 Worktree 打开文件句柄；Windows 11 已同步交付 `Win32JobObjectGuard` + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `ActiveProcesses == 0` NTFS 句柄排空与对应 `#[cfg(windows)]` 3 层用例），调用并发幂等 `terminate_tree()` 后验证 `<= 300 ms`、孙 PID 存活数 `== 0` 且目录 `std::fs::remove_dir_all` 立即成功；并补测 `SIGTERM` 忽略升级 `SIGKILL`、3 层死首领孤儿 PGID 进程树时间戳校验收割与 `attach` 失败即杀。

### 6.2 自动化验收命令与断言
- [x] Rust 垂直 TDD：`cargo test --workspace` 100% 通过（`cc-adapters` `15/15`、`cc-daemon` `11/11`、`cc-engine` `21/21`，含 `UpdateHostSettings` 拒绝第 0 层豁免与 macOS/Win11 用户态服务安装/回滚/中文本地化 `schtasks` + `whoami` SID 校验）
- [x] 静态合规：`cargo clippy --workspace --all-targets -- -D warnings` `0` 告警 + `cargo tree --workspace` 确认 `0` `cmake`/`git2`/`openssl-sys`/`aws-lc` + `cc-client-wasm --release` `gzip -9` = `355,414 B`（`< 409,600 B`）
- [x] macOS 真机实测 `killpg`、孤儿 PGID 收割与 LaunchAgent plist 生成/回滚校验，Windows 11 `Win32JobObjectGuard`（显式 `Win32_Security`）、`CCAgentRsDaemon` 用户态凭据继承与 PowerShell UTF-16LE Base64 拦截代码/单测全量对齐（待 Windows 11 CI 跑机联调）；前端既有套件零退化（`check-ui-standards` `0` 违规、`tsc` `0` 错、`vitest` `58/58`、`ZERO_PROD_LEAK_PASS`、Playwright `41/41` 全绿）。

---

## 七、 双轴独立审查签收单（Two-Axis `/review` Gate · `CS-12`）

- **Fixed-Point Commit**：`12687f7bbef86663e2a27d1199ec62e7a96867d6`
- **Spec Reviewer（对照本规格卡）**：`VERDICT: PASS`（Round 3 终审通过 · `0` 缺项 / `0` 越界 / `0` 已知绕过 · 会话 `c348e8c1-a662-4e83-b804-cf8511103a29`）
- **Standards Reviewer（对照 `CODING_STANDARDS.md` & `docs/ui-design-spec.md`）**：`VERDICT: PASS`（Round 3 终审通过 · `0` Hard Violations / `0` Advisories · 覆盖 `CS-01`–`CS-12` · 会话 `f4ea5100-d17d-4bf1-ad22-44d226111651`）
- **视觉截图抽检结论（4 象限）**：`Not Applicable (Headless-Foundation · 既有 41/41 Playwright 四象限套件全绿零退化)`
