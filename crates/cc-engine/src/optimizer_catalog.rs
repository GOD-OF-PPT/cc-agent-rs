//! System 2 Hard-Capped 3-Level Feature Tree Catalog & Third-Party Synthesizer (`S-40` / `FD-9 §9.1`).
//!
//! Hard invariants enforced here:
//! - Strictly 3 levels (`L1 功能域 -> L2 垂直模块 -> L3 原子全栈切片`); 4+ levels are forbidden;
//! - Every `L2` module anchors a batch of `2–4` 7-state `Zero-Stub` `FeatureMicroSpecCardDto`s
//!   mapped 1:1 onto its `L3` children with explicit `surface_kind` (`UiUx | BackendState | HostRuntime`);
//! - All `fast_verify_commands` are strictly `< 10 s` Tier-1 targeted checks with zero slow Playwright E2E commands.

use cc_db::validate_feature_tree_nodes;
use cc_protocol::{
    FeatureMicroSpecCardDto, OptimizationSurfaceKind, ProjectFeatureNodeDto,
};
use std::collections::HashSet;
use std::path::Path;

const IGNORED_TOP_DIRS: &[&str] = &[
    ".git",
    ".github",
    ".vscode",
    ".idea",
    ".agents",
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    "coverage",
    "tmp",
];

/// Returns `true` when `repo_path` points at the `cc-agent-rs` multi-crate workspace.
pub fn is_cc_agent_rs_repo(repo_path: &Path) -> bool {
    repo_path.join("crates/cc-protocol/Cargo.toml").is_file()
        && repo_path.join("crates/cc-engine/Cargo.toml").is_file()
}

/// Builds either the built-in `cc-agent-rs` full-stack 3-level Feature Tree or an auto-synthesized
/// 3-level Feature Tree for any third-party Git repository (`S-40 §一` / `FD-9 §9.1`).
pub fn build_feature_tree_for_project(
    project_id: &str,
    repo_path: &Path,
    now_ms: i64,
) -> Vec<ProjectFeatureNodeDto> {
    let nodes = if is_cc_agent_rs_repo(repo_path) {
        build_cc_agent_rs_feature_tree(project_id, now_ms)
    } else {
        synthesize_third_party_feature_tree(project_id, repo_path, now_ms)
    };
    debug_assert!(validate_feature_tree_nodes(project_id, &nodes).is_ok());
    nodes
}

#[allow(clippy::too_many_arguments)]
fn make_node(
    project_id: &str,
    node_key: &str,
    parent_key: Option<&str>,
    level: u8,
    title: &str,
    summary: &str,
    surface_kind: OptimizationSurfaceKind,
    allowed_paths: Vec<String>,
    micro_specs: Vec<FeatureMicroSpecCardDto>,
    now_ms: i64,
) -> ProjectFeatureNodeDto {
    ProjectFeatureNodeDto {
        project_id: project_id.to_owned(),
        node_key: node_key.to_owned(),
        parent_key: parent_key.map(str::to_owned),
        level,
        title: title.to_owned(),
        summary: summary.to_owned(),
        surface_kind,
        allowed_paths,
        micro_specs,
        coverage_runs: 0,
        consecutive_local_patches: 0,
        consecutive_gate_failures: 0,
        failure_blacklist: Vec::new(),
        healthy_cooldown_until_ms: None,
        failure_cooldown_until_ms: None,
        last_run_at_ms: None,
        updated_at_ms: now_ms,
    }
}

/// Built-in `cc-agent-rs` full-stack 3-level Feature Tree (`L1 -> L2 -> L3`) with L2 batched
/// 7-state Zero-Stub micro-spec cards covering `HostRuntime`, `BackendState`, and `UiUx` (`FD-9 §9.1`).
pub fn build_cc_agent_rs_feature_tree(project_id: &str, now_ms: i64) -> Vec<ProjectFeatureNodeDto> {
    let mut nodes = Vec::new();

    // =========================================================================
    // L1 #1: Transport, Crypto & Blind Relay (`HostRuntime`)
    // =========================================================================
    nodes.push(make_node(
        project_id,
        "l1-transport-crypto",
        None,
        1,
        "通信协议、零知识加密与盲中继",
        "L0 协议单源、ChaCha20-Poly1305 E2EE、四级传输路由与 <30MB 静态盲中继。",
        OptimizationSurfaceKind::HostRuntime,
        vec![
            "crates/cc-protocol/".into(),
            "crates/cc-crypto/".into(),
            "crates/cc-transport/".into(),
            "bins/cc-relay/".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    let l2_wire_specs = vec![
        FeatureMicroSpecCardDto {
            card_id: "ms-protocol-codec".into(),
            l3_node_key: "l3-protocol-codec".into(),
            title: "L0 协议单源编码、压缩互通与 ts-rs 零漂移".into(),
            surface_kind: OptimizationSurfaceKind::BackendState,
            allowed_paths: vec![
                "crates/cc-protocol/src/".into(),
                "crates/cc-crypto/src/".into(),
            ],
            neighbor_invariants: vec![
                "保持 cc-client-wasm gzip < 409,600 B (SR-11)".into(),
                "所有新 DomainEvent 必须在三大原生脱敏器与 s33 覆盖".into(),
            ],
            fast_verify_commands: vec![
                "cargo test -p cc-protocol --lib".into(),
                "cargo test -p cc-crypto --lib".into(),
            ],
        },
        FeatureMicroSpecCardDto {
            card_id: "ms-relay-mailbox".into(),
            l3_node_key: "l3-relay-mailbox".into(),
            title: "四级路由、盲中继离线密文信箱与 ACK 即焚".into(),
            surface_kind: OptimizationSurfaceKind::HostRuntime,
            allowed_paths: vec![
                "crates/cc-transport/src/".into(),
                "bins/cc-relay/src/".into(),
            ],
            neighbor_invariants: vec![
                "cc-relay 零明文密钥、严格 8 MiB 离线信箱上限与 < 30 MB RSS (SR-02)".into(),
                "吊销设备密钥即刻拒收并焚毁预入队离线帧".into(),
            ],
            fast_verify_commands: vec![
                "cargo test -p cc-transport --lib".into(),
                "cargo test -p cc-relay --bins".into(),
            ],
        },
    ];
    nodes.push(make_node(
        project_id,
        "l2-wire-e2ee",
        Some("l1-transport-crypto"),
        2,
        "线缆编码、E2EE 传输与盲中继信箱",
        "维护 36B 明文路由头、AEAD 密文、四级降级与离线信箱。",
        OptimizationSurfaceKind::HostRuntime,
        vec![
            "crates/cc-protocol/src/".into(),
            "crates/cc-crypto/src/".into(),
            "crates/cc-transport/src/".into(),
            "bins/cc-relay/src/".into(),
        ],
        l2_wire_specs,
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-protocol-codec",
        Some("l2-wire-e2ee"),
        3,
        "协议编解码与 SecretRedactor 单源契约",
        "验证命名 MessagePack、zstd/ruzstd 互通、ErrorCode 契约与密钥脱敏。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-protocol/src/".into(),
            "crates/cc-crypto/src/".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-relay-mailbox",
        Some("l2-wire-e2ee"),
        3,
        "四级路由与盲中继离线信箱",
        "验证 Tier0/1/2/3 切换、离线信箱配额、撤回签名与 VAPID 合并。",
        OptimizationSurfaceKind::HostRuntime,
        vec![
            "crates/cc-transport/src/".into(),
            "bins/cc-relay/src/".into(),
        ],
        Vec::new(),
        now_ms,
    ));

    // =========================================================================
    // L1 #2: Host Engine, SQLite SSoT & Harnesses (`BackendState`)
    // =========================================================================
    nodes.push(make_node(
        project_id,
        "l1-engine-harnesses",
        None,
        1,
        "宿主机编排引擎、SQLite SSoT 与四大执行器",
        "单写线程 SQLite WAL Actor、StreamPump 状态机、安全护栏与四大 CLI 适配器。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-db/".into(),
            "crates/cc-engine/".into(),
            "crates/cc-adapters/".into(),
            "bins/cc-daemon/".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    let l2_engine_specs = vec![
        FeatureMicroSpecCardDto {
            card_id: "ms-db-actor".into(),
            l3_node_key: "l3-db-actor".into(),
            title: "SQLite 单写 Actor、UUIDv7 幂等与异步 FTS5".into(),
            surface_kind: OptimizationSurfaceKind::BackendState,
            allowed_paths: vec!["crates/cc-db/src/".into()],
            neighbor_invariants: vec![
                "严禁对 event_log 添加同步 AFTER INSERT FTS5 触发器 (CS-10)".into(),
                "保持 SQLITE_BUSY == 0 与旧版 v2.0 host.db 无损增量升级".into(),
            ],
            fast_verify_commands: vec!["cargo test -p cc-db --lib".into()],
        },
        FeatureMicroSpecCardDto {
            card_id: "ms-stream-pump".into(),
            l3_node_key: "l3-stream-pump".into(),
            title: "StreamPump 命令流、工作区互斥与守护进程调度".into(),
            surface_kind: OptimizationSurfaceKind::HostRuntime,
            allowed_paths: vec![
                "crates/cc-engine/src/stream_pump.rs".into(),
                "crates/cc-engine/src/daemon_runtime.rs".into(),
                "bins/cc-daemon/src/".into(),
            ],
            neighbor_invariants: vec![
                "main_dir 同仓并发写强互斥，隔离 Worktree 零污染主目录".into(),
                "30+ 高危系统命令硬护栏凌驾 full_auto 不可关闭".into(),
            ],
            fast_verify_commands: vec![
                "cargo test -p cc-engine --lib".into(),
                "cargo test -p cc-engine --test s33_adversarial_security_audit".into(),
            ],
        },
        FeatureMicroSpecCardDto {
            card_id: "ms-harness-adapters".into(),
            l3_node_key: "l3-harness-adapters".into(),
            title: "四大执行器适配、额度治理与无损 /handoff 热切".into(),
            surface_kind: OptimizationSurfaceKind::BackendState,
            allowed_paths: vec![
                "crates/cc-adapters/src/".into(),
                "crates/cc-engine/src/handoff_engine.rs".into(),
            ],
            neighbor_invariants: vec![
                "所有适配器输出事件必经 SecretRedactor 脱敏".into(),
                "Droid 冷启动超时 >= 15s 且假限流零误切".into(),
            ],
            fast_verify_commands: vec!["cargo test -p cc-adapters --lib".into()],
        },
    ];
    nodes.push(make_node(
        project_id,
        "l2-stream-and-adapters",
        Some("l1-engine-harnesses"),
        2,
        "单写存储、事件流泵与多执行器适配器",
        "保障 Host SSoT 事务原子性、命令幂等与四大执行器协议健壮性。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-db/src/".into(),
            "crates/cc-engine/src/".into(),
            "crates/cc-adapters/src/".into(),
            "bins/cc-daemon/src/".into(),
        ],
        l2_engine_specs,
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-db-actor",
        Some("l2-stream-and-adapters"),
        3,
        "SQLite 单写 Actor 与无损 Schema 升级",
        "维护 savepoint 原子写批、幂等去重与异步 FTS5 索引器。",
        OptimizationSurfaceKind::BackendState,
        vec!["crates/cc-db/src/".into()],
        Vec::new(),
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-stream-pump",
        Some("l2-stream-and-adapters"),
        3,
        "宿主机流泵、安全护栏与常驻守护主循环",
        "维护命令分派、进程树收割与后台定时/监督轮询。",
        OptimizationSurfaceKind::HostRuntime,
        vec![
            "crates/cc-engine/src/stream_pump.rs".into(),
            "crates/cc-engine/src/daemon_runtime.rs".into(),
            "bins/cc-daemon/src/".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-harness-adapters",
        Some("l2-stream-and-adapters"),
        3,
        "四大 CLI 执行器适配与无损交接",
        "维护 Claude / AGY / Codex / Droid 双向协议与脱敏边界。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-adapters/src/".into(),
            "crates/cc-engine/src/handoff_engine.rs".into(),
        ],
        Vec::new(),
        now_ms,
    ));

    // =========================================================================
    // L1 #3: System 1 Self-Evolution Memory & System 2 Optimizer (`BackendState`)
    // =========================================================================
    nodes.push(make_node(
        project_id,
        "l1-memory-optimizer",
        None,
        1,
        "个人自进化记忆（System 1）与项目自优化引擎（System 2）",
        "无感采集、RSI 版本树、三层洗炼轮转、三级功能树、扫修问题池与冷区退避调度。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-db/src/memory_store.rs".into(),
            "crates/cc-db/src/optimizer_store.rs".into(),
            "crates/cc-engine/src/memory_kernel.rs".into(),
            "crates/cc-engine/src/memory_distiller.rs".into(),
            "crates/cc-engine/src/optimizer_catalog.rs".into(),
            "crates/cc-engine/src/optimizer_scheduler.rs".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    let l2_evolution_specs = vec![
        FeatureMicroSpecCardDto {
            card_id: "ms-memory-kernel".into(),
            l3_node_key: "l3-memory-kernel".into(),
            title: "System 1 无感采集、14 槽预算与白名单同步".into(),
            surface_kind: OptimizationSurfaceKind::BackendState,
            allowed_paths: vec![
                "crates/cc-db/src/memory_store.rs".into(),
                "crates/cc-engine/src/memory_kernel.rs".into(),
            ],
            neighbor_invariants: vec![
                "斜杠全角中和绝不破坏 URL 与 Unix 路径".into(),
                "~/.agents/{rules,skills} 越界写入返回 LEARNING_PATH_OUTSIDE_WHITELIST".into(),
            ],
            fast_verify_commands: vec![
                "cargo test -p cc-engine --test s38_self_evolution_memory_kernel".into(),
            ],
        },
        FeatureMicroSpecCardDto {
            card_id: "ms-memory-distiller".into(),
            l3_node_key: "l3-memory-distiller".into(),
            title: "System 1 三层额度轮转、零丢弃守卫与单飞锁".into(),
            surface_kind: OptimizationSurfaceKind::BackendState,
            allowed_paths: vec!["crates/cc-engine/src/memory_distiller.rs".into()],
            neighbor_invariants: vec![
                "0 写回且未显式分拣严禁标 skipped；临时兜底不改写主绑定".into(),
                "Single-Flight RAII Drop 守卫取消无死锁".into(),
            ],
            fast_verify_commands: vec![
                "cargo test -p cc-engine --test s39_memory_distillation_rotation".into(),
            ],
        },
        FeatureMicroSpecCardDto {
            card_id: "ms-optimizer-scheduler".into(),
            l3_node_key: "l3-optimizer-scheduler".into(),
            title: "System 2 三级功能树、扫修分离问题池与冷区退避调度".into(),
            surface_kind: OptimizationSurfaceKind::BackendState,
            allowed_paths: vec![
                "crates/cc-db/src/optimizer_store.rs".into(),
                "crates/cc-engine/src/optimizer_catalog.rs".into(),
                "crates/cc-engine/src/optimizer_scheduler.rs".into(),
            ],
            neighbor_invariants: vec![
                "功能树硬封顶 3 级；远端基线五态对齐绝不执行 git reset --hard".into(),
                "广度扫描临时 Worktree 扫完必 discard 0 残留；两级退避零空转".into(),
            ],
            fast_verify_commands: vec![
                "cargo test -p cc-engine --test s40_feature_tree_and_scheduler".into(),
            ],
        },
    ];
    nodes.push(make_node(
        project_id,
        "l2-self-evolution-core",
        Some("l1-memory-optimizer"),
        2,
        "双系统记忆沉淀与多项目调度内核",
        "闭环个人长期记忆、三层轮转洗炼与 System 2 冷区防碰撞调度。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-db/src/memory_store.rs".into(),
            "crates/cc-db/src/optimizer_store.rs".into(),
            "crates/cc-engine/src/memory_kernel.rs".into(),
            "crates/cc-engine/src/memory_distiller.rs".into(),
            "crates/cc-engine/src/optimizer_catalog.rs".into(),
            "crates/cc-engine/src/optimizer_scheduler.rs".into(),
        ],
        l2_evolution_specs,
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-memory-kernel",
        Some("l2-self-evolution-core"),
        3,
        "System 1 记忆内核与安全白名单同步",
        "管理 14 槽 / 3,200 字首轮预算、贝叶斯效用与受控 AGENTS.md 注入。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-db/src/memory_store.rs".into(),
            "crates/cc-engine/src/memory_kernel.rs".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-memory-distiller",
        Some("l2-self-evolution-core"),
        3,
        "System 1 隐形载体洗炼与三层轮转引擎",
        "管理三层轮转链、零产出零丢弃与 *MGM* 路由先验推荐。",
        OptimizationSurfaceKind::BackendState,
        vec!["crates/cc-engine/src/memory_distiller.rs".into()],
        Vec::new(),
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-optimizer-scheduler",
        Some("l2-self-evolution-core"),
        3,
        "System 2 三级功能树、问题池与冷区调度器",
        "管理 FoundationBridge、广度扫描去重、五态基线与两级失败退避。",
        OptimizationSurfaceKind::BackendState,
        vec![
            "crates/cc-db/src/optimizer_store.rs".into(),
            "crates/cc-engine/src/optimizer_catalog.rs".into(),
            "crates/cc-engine/src/optimizer_scheduler.rs".into(),
        ],
        Vec::new(),
        now_ms,
    ));

    // =========================================================================
    // L1 #4: Dual-Viewport Desktop & iOS PWA UI (`UiUx`)
    // =========================================================================
    nodes.push(make_node(
        project_id,
        "l1-dual-viewport-ui",
        None,
        1,
        "桌面 Tauri v2 与 iOS PWA 双端工程界面",
        "10 大受控原语、无气泡工程流、双端自进化记忆控制台与原生壳 IPC。",
        OptimizationSurfaceKind::UiUx,
        vec![
            "apps/client/src/".into(),
            "apps/client/src-tauri/src/".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    let l2_ui_specs = vec![
        FeatureMicroSpecCardDto {
            card_id: "ms-engineering-stream-ui".into(),
            l3_node_key: "l3-engineering-stream-ui".into(),
            title: "无气泡工程流、IME 双守卫与三段异步反馈包络".into(),
            surface_kind: OptimizationSurfaceKind::UiUx,
            allowed_paths: vec![
                "apps/client/src/design-system/".into(),
                "apps/client/src/features/stream/".into(),
                "apps/client/src/features/pairing/PairingWorkspaceView.tsx".into(),
            ],
            neighbor_invariants: vec![
                "node apps/client/scripts/check-ui-standards.mjs 必须保持 0 违规".into(),
                "仅允许合成器属性 transform/opacity/color 动画并支持 prefers-reduced-motion".into(),
            ],
            fast_verify_commands: vec![
                "node apps/client/scripts/check-ui-standards.mjs".into(),
                "npm --prefix apps/client run typecheck".into(),
            ],
        },
        FeatureMicroSpecCardDto {
            card_id: "ms-memory-console-ui".into(),
            l3_node_key: "l3-memory-console-ui".into(),
            title: "自进化记忆双端控制台与 Composer MGM 路由胶囊".into(),
            surface_kind: OptimizationSurfaceKind::UiUx,
            allowed_paths: vec![
                "apps/client/src/features/memory/".into(),
                "apps/client/src/bridge/".into(),
            ],
            neighbor_invariants: vec![
                "iOS 触控热区 >= 44x44px、输入框 >= 16px、PWA 投影严格 < 256 KiB".into(),
                "失败/取消保存必须保留用户输入与 isDirty 防误关守卫".into(),
            ],
            fast_verify_commands: vec![
                "node apps/client/scripts/check-ui-standards.mjs".into(),
                "npm --prefix apps/client run typecheck".into(),
            ],
        },
        FeatureMicroSpecCardDto {
            card_id: "ms-tauri-desktop-shell".into(),
            l3_node_key: "l3-tauri-desktop-shell".into(),
            title: "Tauri v2 桌面原生 IPC、投影脱敏与低内存壳".into(),
            surface_kind: OptimizationSurfaceKind::HostRuntime,
            allowed_paths: vec![
                "apps/client/src-tauri/src/".into(),
                "crates/cc-client-core/src/".into(),
            ],
            neighbor_invariants: vec![
                "cc-desktop --self-check 常驻 RSS < 80 MiB (SR-10)".into(),
                "所有出站投影文本必经 SecretRedactor 与斜杠中和".into(),
            ],
            fast_verify_commands: vec![
                "cargo test -p cc-client-core --lib".into(),
                "cargo test -p cc-desktop --bins".into(),
            ],
        },
    ];
    nodes.push(make_node(
        project_id,
        "l2-desktop-pwa-views",
        Some("l1-dual-viewport-ui"),
        2,
        "双端核心视图、前端桥接与 Tauri 原生壳",
        "统一保障桌面端 1440×900 与 iOS 390×844 的受控原语与低延迟体验。",
        OptimizationSurfaceKind::UiUx,
        vec![
            "apps/client/src/".into(),
            "apps/client/src-tauri/src/".into(),
            "crates/cc-client-core/src/".into(),
        ],
        l2_ui_specs,
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-engineering-stream-ui",
        Some("l2-desktop-pwa-views"),
        3,
        "无气泡工程流与受控原语体系",
        "维护设计系统原语、工作台主视图与 Composer 交互安全。",
        OptimizationSurfaceKind::UiUx,
        vec![
            "apps/client/src/design-system/".into(),
            "apps/client/src/features/stream/".into(),
            "apps/client/src/features/pairing/PairingWorkspaceView.tsx".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-memory-console-ui",
        Some("l2-desktop-pwa-views"),
        3,
        "自进化记忆双端控制台与前端桥接",
        "维护五类记忆视图、版本树回滚、*MGM* 胶囊与离线信箱队列。",
        OptimizationSurfaceKind::UiUx,
        vec![
            "apps/client/src/features/memory/".into(),
            "apps/client/src/bridge/".into(),
        ],
        Vec::new(),
        now_ms,
    ));
    nodes.push(make_node(
        project_id,
        "l3-tauri-desktop-shell",
        Some("l2-desktop-pwa-views"),
        3,
        "Tauri v2 桌面原生 IPC 与低内存壳",
        "维护原生托盘、本地守护直连、PTY 通道与只读脱敏投影。",
        OptimizationSurfaceKind::HostRuntime,
        vec![
            "apps/client/src-tauri/src/".into(),
            "crates/cc-client-core/src/".into(),
        ],
        Vec::new(),
        now_ms,
    ));

    nodes
}

fn infer_surface_kind_for_dir(dir_name: &str) -> OptimizationSurfaceKind {
    let lower = dir_name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "web" | "ui" | "frontend" | "client" | "apps" | "components" | "pages" | "views"
    ) {
        OptimizationSurfaceKind::UiUx
    } else if matches!(
        lower.as_str(),
        "cmd" | "bin" | "bins" | "cli" | "daemon" | "runtime" | "infra" | "scripts" | "deploy"
    ) {
        OptimizationSurfaceKind::HostRuntime
    } else {
        OptimizationSurfaceKind::BackendState
    }
}

fn detect_fast_verify_commands(repo_path: &Path, surface: OptimizationSurfaceKind) -> Vec<String> {
    let mut cmds = Vec::new();
    if repo_path.join("Cargo.toml").is_file() {
        cmds.push("cargo test --lib".to_owned());
    }
    if repo_path.join("package.json").is_file() {
        if let Ok(raw) = std::fs::read_to_string(repo_path.join("package.json"))
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(scripts) = val.get("scripts").and_then(|v| v.as_object())
        {
            for key in ["typecheck", "lint", "test:unit", "test"] {
                if let Some(script_body) = scripts.get(key).and_then(|v| v.as_str()) {
                    let lower = script_body.to_ascii_lowercase();
                    if !lower.contains("playwright") && !lower.contains("e2e") {
                        cmds.push(format!("npm run {key}"));
                    }
                }
            }
        } else if surface == OptimizationSurfaceKind::UiUx {
            cmds.push("npm run typecheck".to_owned());
        }
    }
    if repo_path.join("go.mod").is_file() {
        cmds.push("go test ./...".to_owned());
    }
    if repo_path.join("pyproject.toml").is_file() || repo_path.join("pytest.ini").is_file() {
        cmds.push("pytest -q".to_owned());
    }
    if cmds.is_empty() {
        cmds.push("git status --short".to_owned());
    }
    cmds.truncate(3);
    cmds
}

fn sanitize_key_segment(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch == ' ') && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        "module".to_owned()
    } else {
        trimmed
    }
}

/// Automatically synthesizes a strictly 3-level Feature Tree (`L1 -> L2 -> L3`) for any third-party
/// Git repository by inspecting top-level directories and build manifests read-only (`S-40` / `FD-9 §9.1`).
/// Guaranteed zero Playwright/E2E slow commands and `2–4` batched micro-specs per `L2`.
pub fn synthesize_third_party_feature_tree(
    project_id: &str,
    repo_path: &Path,
    now_ms: i64,
) -> Vec<ProjectFeatureNodeDto> {
    let mut top_dirs: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(repo_path) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if !ft.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || IGNORED_TOP_DIRS.contains(&name.as_str()) {
                continue;
            }
            top_dirs.push(name);
        }
    }
    top_dirs.sort();
    top_dirs.truncate(6);

    if top_dirs.is_empty() {
        top_dirs.push("src".to_owned());
    }

    let mut nodes = Vec::new();
    let mut used_segments: HashSet<String> = HashSet::new();
    for dir in &top_dirs {
        let base_seg = sanitize_key_segment(dir);
        let seg = if used_segments.insert(base_seg.clone()) {
            base_seg
        } else {
            let mut idx = 2u32;
            loop {
                let candidate = format!("{base_seg}-{idx}");
                if used_segments.insert(candidate.clone()) {
                    break candidate;
                }
                idx = idx.saturating_add(1);
            }
        };
        let surface = infer_surface_kind_for_dir(dir);
        let fast_cmds = detect_fast_verify_commands(repo_path, surface);
        let l1_key = format!("l1-{seg}");
        let l2_key = format!("l2-{seg}-core");
        let l3_impl_key = format!("l3-{seg}-logic");
        let l3_boundary_key = format!("l3-{seg}-boundaries");
        let dir_prefix = format!("{dir}/");

        let micro_specs = vec![
            FeatureMicroSpecCardDto {
                card_id: format!("ms-{seg}-logic"),
                l3_node_key: l3_impl_key.clone(),
                title: format!("{dir} 核心逻辑与不变量加固"),
                surface_kind: surface,
                allowed_paths: vec![dir_prefix.clone()],
                neighbor_invariants: vec![
                    format!("保持 {dir}/ 公共接口向后兼容"),
                    "单轮生产文件修改 <= 4 个，零明文密钥泄漏".into(),
                ],
                fast_verify_commands: fast_cmds.clone(),
            },
            FeatureMicroSpecCardDto {
                card_id: format!("ms-{seg}-boundaries"),
                l3_node_key: l3_boundary_key.clone(),
                title: format!("{dir} 边界容错、错误恢复与单测补强"),
                surface_kind: surface,
                allowed_paths: vec![dir_prefix.clone()],
                neighbor_invariants: vec![
                    format!("不破坏 {l3_impl_key} 核心契约"),
                    "严禁在快测门禁中夹带慢速浏览器 E2E".into(),
                ],
                fast_verify_commands: fast_cmds,
            },
        ];

        nodes.push(make_node(
            project_id,
            &l1_key,
            None,
            1,
            &format!("功能域：{dir}"),
            &format!("第三方仓库顶层模块 `{dir}/` 的自动推导功能域。"),
            surface,
            vec![dir_prefix.clone()],
            Vec::new(),
            now_ms,
        ));
        nodes.push(make_node(
            project_id,
            &l2_key,
            Some(&l1_key),
            2,
            &format!("垂直模块：{dir}"),
            &format!("锚定 `{dir}/` 的整批七态微规格卡与 Tier-1 快测约束。"),
            surface,
            vec![dir_prefix.clone()],
            micro_specs,
            now_ms,
        ));
        nodes.push(make_node(
            project_id,
            &l3_impl_key,
            Some(&l2_key),
            3,
            &format!("{dir} 核心实现切片"),
            &format!("聚焦 `{dir}/` 主流程正确性、状态一致性与性能热点。"),
            surface,
            vec![dir_prefix.clone()],
            Vec::new(),
            now_ms,
        ));
        nodes.push(make_node(
            project_id,
            &l3_boundary_key,
            Some(&l2_key),
            3,
            &format!("{dir} 边界容错与回归测试切片"),
            &format!("聚焦 `{dir}/` 边界输入、错误处理与快速单元测试覆写。"),
            surface,
            vec![dir_prefix],
            Vec::new(),
            now_ms,
        ));
    }

    nodes
}

/// Maps a repo-relative `file_path` to the best-matching `L3` `node_key` in `nodes` (`S-40`).
pub fn match_file_to_l3_node(
    nodes: &[ProjectFeatureNodeDto],
    rel_path: &str,
) -> Option<String> {
    let norm = rel_path
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_owned();
    let l3_nodes: Vec<&ProjectFeatureNodeDto> = nodes.iter().filter(|n| n.level == 3).collect();
    if l3_nodes.is_empty() {
        return None;
    }

    let mut best: Option<(usize, &str)> = None;
    for node in &l3_nodes {
        for pat in &node.allowed_paths {
            let pat_replaced = pat.trim().replace('\\', "/");
            let norm_pat = pat_replaced
                .trim_start_matches("./")
                .trim_start_matches('/');
            if norm_pat.is_empty() {
                continue;
            }
            if norm == norm_pat || norm.starts_with(norm_pat) {
                let score = norm_pat.len();
                if best.is_none_or(|(prev, _)| score > prev) {
                    best = Some((score, node.node_key.as_str()));
                }
            }
        }
    }
    best.map(|(_, k)| k.to_owned())
        .or_else(|| l3_nodes.first().map(|n| n.node_key.clone()))
}
