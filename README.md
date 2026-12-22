# CC-AGENT-RS

本地优先（Local-First）、多宿主机协同的 Rust 自主 AI 编程编排环境——将状态与编排大脑彻底下沉至开发者宿主机，实现 **「宿主机重核（`cc-daemon`）+ 双态智能客户端（桌面 Tauri v2 / iOS 主屏幕 E2EE PWA）+ 零知识超薄中继（`cc-relay` 静态 musl `< 30 MB`，零数据库）」**。

---

## 核心架构亮点

- **状态 100% 下沉宿主机（Host SSoT）**：SQLite WAL 单写 Actor + 异步 FTS5 `trigram` 检索 + `rmcp` 本地零绕路 MCP 编排服务器 + Goal Mode 2.0 + 跨 Harness 等价模型组热切换 + 5 角色无状态唤醒 + 本地 Cron，断 VPS / 断外网同机与局域网 `100%` 完整可用。
- **VPS 零数据库、零明文超薄中继**：单静态 `musl` 二进制承载私有鉴权 `iroh-relay`、静态 PWA 托管、E2EE Binary WSS 盲转发、`redb` 配额受限（`8 MiB`）密文离线信箱（签名 ACK 即焚）与无明文 VAPID `web-push`。
- **双态统一前端与零 `cmake` 构建栈**：同一套 React 19 + TypeScript 视图层经统一 `ClientBridge` 同时输出桌面 Tauri v2 原生应用与 iOS 主屏幕 E2EE Web PWA（`cc-client-wasm` Web Worker `gzip -9` 仅 `167.85 KiB`）；全栈依赖锁定零 `cmake` 纯 Rust/CC 特性矩阵。
- **双平台一等公民**：macOS（`launchd` + `killpg`）与 Windows 11（用户态 `windows-service` 凭据继承 + ConPTY + Win32 Job Object 孙进程原子收割 + 30+ 含 PowerShell UTF-16LE Base64 混淆关机命令硬拦截）对等支持。

---

## 文档与规范导航（Phase 1–3 已全量定稿）

| 资产 | 路径 | 定位与内容 |
|---|---|---|
| **统一领域术语表** | [CONTEXT.md](CONTEXT.md) | 22 项领域通用语言定义（`Host`、`Relay`、`Client`、`Harness`、`Executor Triple`、`Goal Contract` 等） |
| **核心领域行为契约（v2.0）** | [docs/domain-spec.md](docs/domain-spec.md) | 五大护城河行为不变量、18 类归一化事件、单 Worktree 写租约、30+ 危险命令护栏与 4 条黄金场景（`GAS-01`–`GAS-04`） |
| **架构决策基线（v2.1）** | [docs/adr-v2.md](docs/adr-v2.md) | `DG-1`–`DG-4` 拍板结论、`D2-01`–`D2-11` 架构决策及 Phase 2 实测回写定稿 |
| **交互与视觉设计系统** | [docs/ui-design-spec.md](docs/ui-design-spec.md) | `D2-11` 三层设计 Token、中英代码混排排版、无气泡工程流与桌面/iOS 交互规范（含 [design/](design/index.html) 6 张 `@2x` 高保真画板） |
| **Phase 2 技术预研报告** | [docs/spike-report-rs.md](docs/spike-report-rs.md) | `SR-01`–`SR-11` 本机 `--release` 真实压测数据、6 大关键工程发现与冻结的 2026 `[workspace.dependencies]` 基线 |
| **Workspace 蓝图与契约（v2.0）** | [docs/roadmap-rs.md](docs/roadmap-rs.md) | 11 包 DAG、深模块接缝矩阵、36B 线缆帧、全量 `v2.0` SQLite DDL、五大 Rust Trait、全量 `ClientBridge` 及 `M0`–`M5` 路线图 |
| **防缝合工程规范红线** | [CODING_STANDARDS.md](CODING_STANDARDS.md) | `CS-01`–`CS-12` 硬性红线（Zero-Stub 零假控件、Primitives-Only、七态完备、三段反馈包络、结构化错误码与 `/review` 双轴门禁） |
| **主流场景与功能边界契约** | [docs/scenarios-and-boundaries.md](docs/scenarios-and-boundaries.md) | 16 类全生命周期主流场景（`UC-01`–`UC-16`）、7 条明确不做边界（`B-01`–`B-07`）及 `UC ↔ S` 100% 双向追溯矩阵 |
| **深层功能细则与边界判据** | [docs/functional-details-spec.md](docs/functional-details-spec.md) | `FD-1`–`FD-7` 精确阈值与状态机（iOS 48MiB LRU、`Steer`/`@`/`/`、AST 白名单、Turn 回滚漂移保护、1 写 N 读、离线跳过与配置继承） |
| **34 切片微规格总索引** | [docs/specs/INDEX.md](docs/specs/INDEX.md) | 基于主流场景拆解的 34 张原子垂直微切片（`S-01`–`S-34`）、渐进 UI 显露表、[_TEMPLATE.md](docs/specs/_TEMPLATE.md) 与 **`M0` 全套 6 张微规格卡（`S-01`–`S-06` 齐备）** |
| **总调研方案（v1.5）** | [docs/research-plan.md](docs/research-plan.md) | 7 层（`L0`–`L6`）分层调研总览与三阶段收官验收清单 |
| **可复现预研沙盒** | [spikes/Cargo.toml](spikes/Cargo.toml) | 独立 Workspace（`sr-wasm` + `sr-runner`），一键复现 `SR-01`–`SR-11` 全套实测 |

---

## 快速校验

```bash
# 检查当前根包
cargo check

# 复现 Phase 2 技术预研基准（需 rustup 工具链及 wasm32-unknown-unknown 目标）
cargo build --manifest-path spikes/Cargo.toml -p sr-wasm --target wasm32-unknown-unknown --release
cargo run --manifest-path spikes/Cargo.toml -p sr-runner --release
```

---

## 联系与反馈（Contact）

欢迎就架构设计、问题反馈与开源协作直接联系项目维护者：

- **Email**：[gordonhu2025@gmail.com](mailto:gordonhu2025@gmail.com)
- **Repository**：https://github.com/GOD-OF-PPT/cc-agent-rs
