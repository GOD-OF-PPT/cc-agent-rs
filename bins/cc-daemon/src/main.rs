//! Host resident daemon binary (`cc-daemon`) for macOS (`launchd`) and Windows 11 (`CCAgentRsDaemon`).

mod keepawake;
mod runtime;
mod service;

use cc_engine::{
    HostDoctorProber, HostRuntimeConfig, default_daemon_pids_dir, default_host_data_dir,
    engine_descriptor, generate_cli_pairing_offer, local_query_changed_files,
    local_query_diff_viewport, local_query_external_preview, local_query_external_sessions,
    local_query_host_doctor, local_query_v1_preview, local_query_workspace_files,
    parse_role_slot_str, run_mcp_stdio_bridge,
};
use cc_protocol::{HarnessKind, HostToolAuthState, HostToolProbeItem, RoleSlot, WIRE_PROTOCOL_MAJOR};
use cc_transport::transport_signature;
use runtime::{DaemonRunConfig, run_live_daemon};
use service::{ServiceManager, ServiceStatusReport};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceAction {
    Install,
    Uninstall,
    Status { json: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RunCliArgs {
    data_dir: Option<PathBuf>,
    ipc_socket: Option<PathBuf>,
    host_id: Option<String>,
    alias: Option<String>,
    relay_url: Option<String>,
    relay_token: Option<String>,
    bind_iroh: bool,
    pids_dir: Option<PathBuf>,
    print_ready_json: bool,
    auto_sync_local: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LocalQueryKind {
    ExternalSessions,
    ExternalPreview {
        harness: HarnessKind,
        external_id: String,
    },
    V1Preview {
        manifest_path: String,
    },
    Doctor,
    ChangedFiles {
        worktree_path: PathBuf,
    },
    DiffViewport {
        worktree_path: PathBuf,
        rel_path: String,
        start_line: u32,
        count: u32,
    },
    WorkspaceFiles {
        worktree_path: PathBuf,
        query: String,
        limit: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalQueryCliArgs {
    kind: LocalQueryKind,
    data_dir: Option<PathBuf>,
    host_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DaemonCommand {
    Status,
    Run(RunCliArgs),
    Pair(PairCliArgs),
    Doctor { json: bool },
    Service(ServiceAction),
    McpStdio(McpStdioCliArgs),
    LocalQuery(LocalQueryCliArgs),
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct McpStdioCliArgs {
    task_id: String,
    role: RoleSlot,
    socket: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PairCliArgs {
    host_id: String,
    alias: String,
    iroh_node_id: Option<String>,
    relay_url: Option<String>,
    lan_addrs: Vec<String>,
    db_path: Option<PathBuf>,
    print_offer_json: bool,
}

fn default_host_alias() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("cc-host-{}", std::env::consts::OS))
}

fn parse_args<I, S>(iter: I) -> Result<DaemonCommand, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args: Vec<String> = iter.into_iter().map(Into::into).collect();
    if args.len() <= 1 {
        return Ok(DaemonCommand::Status);
    }

    match args[1].as_str() {
        "pair" => {
            let mut alias = default_host_alias();
            let mut host_id: Option<String> = None;
            let mut iroh_node_id: Option<String> = None;
            let mut relay_url: Option<String> = None;
            let mut lan_addrs: Vec<String> = Vec::new();
            let mut db_path: Option<PathBuf> = None;
            let mut print_offer_json = false;

            let mut i = 2usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--alias" => {
                        i += 1;
                        let val = require_non_empty_flag("--alias", args.get(i))?;
                        alias = val;
                    }
                    "--host-id" => {
                        i += 1;
                        let val = require_non_empty_flag("--host-id", args.get(i))?;
                        host_id = Some(val);
                    }
                    "--iroh-node-id" => {
                        i += 1;
                        let val = require_non_empty_flag("--iroh-node-id", args.get(i))?;
                        iroh_node_id = Some(val);
                    }
                    "--relay" => {
                        i += 1;
                        let val = require_non_empty_flag("--relay", args.get(i))?;
                        relay_url = Some(val);
                    }
                    "--lan" => {
                        i += 1;
                        let val = require_non_empty_flag("--lan", args.get(i))?;
                        lan_addrs.push(val);
                    }
                    "--db" => {
                        i += 1;
                        let val = require_non_empty_flag("--db", args.get(i))?;
                        db_path = Some(PathBuf::from(val));
                    }
                    "--data-dir" => {
                        i += 1;
                        let val = require_non_empty_flag("--data-dir", args.get(i))?;
                        db_path = Some(PathBuf::from(val).join("host.db"));
                    }
                    "--print-offer-json" => {
                        print_offer_json = true;
                    }
                    "-h" | "--help" => return Ok(DaemonCommand::Help),
                    unknown => {
                        return Err(format!("unknown flag for `cc-daemon pair`: {unknown}"));
                    }
                }
                i += 1;
            }

            let resolved_host_id = host_id.unwrap_or_else(|| {
                let slug: String = alias
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_lowercase()
                        } else {
                            '-'
                        }
                    })
                    .collect();
                format!("host-{slug}")
            });

            Ok(DaemonCommand::Pair(PairCliArgs {
                host_id: resolved_host_id,
                alias,
                iroh_node_id,
                relay_url,
                lan_addrs,
                db_path,
                print_offer_json,
            }))
        }
        "doctor" => {
            let mut json = false;
            for flag in &args[2..] {
                match flag.as_str() {
                    "--json" => json = true,
                    "-h" | "--help" => return Ok(DaemonCommand::Help),
                    unknown => {
                        return Err(format!("unknown flag for `cc-daemon doctor`: {unknown}"));
                    }
                }
            }
            Ok(DaemonCommand::Doctor { json })
        }
        "service" => {
            let Some(sub) = args.get(2).map(String::as_str) else {
                return Err(
                    "missing action for `cc-daemon service` (expected `install`, `uninstall`, or `status`)"
                        .to_owned(),
                );
            };
            match sub {
                "install" => {
                    if let Some(extra) = args.get(3) {
                        if matches!(extra.as_str(), "-h" | "--help") {
                            return Ok(DaemonCommand::Help);
                        }
                        return Err(format!(
                            "unexpected argument for `cc-daemon service install`: {extra}"
                        ));
                    }
                    Ok(DaemonCommand::Service(ServiceAction::Install))
                }
                "uninstall" => {
                    if let Some(extra) = args.get(3) {
                        if matches!(extra.as_str(), "-h" | "--help") {
                            return Ok(DaemonCommand::Help);
                        }
                        return Err(format!(
                            "unexpected argument for `cc-daemon service uninstall`: {extra}"
                        ));
                    }
                    Ok(DaemonCommand::Service(ServiceAction::Uninstall))
                }
                "status" => {
                    let mut json = false;
                    for flag in &args[3..] {
                        match flag.as_str() {
                            "--json" => json = true,
                            "-h" | "--help" => return Ok(DaemonCommand::Help),
                            unknown => {
                                return Err(format!(
                                    "unknown flag for `cc-daemon service status`: {unknown}"
                                ));
                            }
                        }
                    }
                    Ok(DaemonCommand::Service(ServiceAction::Status { json }))
                }
                "-h" | "--help" => Ok(DaemonCommand::Help),
                other => Err(format!(
                    "unknown action `{other}` for `cc-daemon service` (expected `install`, `uninstall`, or `status`)"
                )),
            }
        }
        "run" => {
            let mut run_args = RunCliArgs {
                data_dir: None,
                ipc_socket: None,
                host_id: None,
                alias: None,
                relay_url: None,
                relay_token: None,
                bind_iroh: false,
                pids_dir: None,
                print_ready_json: false,
                auto_sync_local: None,
            };
            let mut i = 2usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--data-dir" => {
                        i += 1;
                        run_args.data_dir =
                            Some(PathBuf::from(require_non_empty_flag("--data-dir", args.get(i))?));
                    }
                    "--ipc-socket" => {
                        i += 1;
                        run_args.ipc_socket = Some(PathBuf::from(require_non_empty_flag(
                            "--ipc-socket",
                            args.get(i),
                        )?));
                    }
                    "--host-id" => {
                        i += 1;
                        run_args.host_id = Some(require_non_empty_flag("--host-id", args.get(i))?);
                    }
                    "--alias" => {
                        i += 1;
                        run_args.alias = Some(require_non_empty_flag("--alias", args.get(i))?);
                    }
                    "--relay" => {
                        i += 1;
                        run_args.relay_url = Some(require_non_empty_flag("--relay", args.get(i))?);
                    }
                    "--relay-token" => {
                        i += 1;
                        run_args.relay_token =
                            Some(require_non_empty_flag("--relay-token", args.get(i))?);
                    }
                    "--iroh" => {
                        run_args.bind_iroh = true;
                    }
                    "--pids-dir" => {
                        i += 1;
                        run_args.pids_dir =
                            Some(PathBuf::from(require_non_empty_flag("--pids-dir", args.get(i))?));
                    }
                    "--print-ready-json" => {
                        run_args.print_ready_json = true;
                    }
                    "--auto-sync-local" => {
                        run_args.auto_sync_local = Some(true);
                    }
                    "--no-auto-sync-local" => {
                        run_args.auto_sync_local = Some(false);
                    }
                    "-h" | "--help" => return Ok(DaemonCommand::Help),
                    unknown => {
                        return Err(format!("unknown flag for `cc-daemon run`: {unknown}"));
                    }
                }
                i += 1;
            }
            Ok(DaemonCommand::Run(run_args))
        }
        "local-query" => {
            let Some(sub) = args.get(2).map(String::as_str) else {
                return Err(
                    "missing action for `cc-daemon local-query` (expected `external-sessions`, `external-preview`, `v1-preview`, `doctor`, `changed-files`, `diff-viewport`, or `workspace-files`)"
                        .to_owned(),
                );
            };
            let mut data_dir: Option<PathBuf> = None;
            let mut host_id: Option<String> = None;
            let mut harness_raw: Option<String> = None;
            let mut external_id: Option<String> = None;
            let mut manifest_path: Option<String> = None;
            let mut worktree_path: Option<PathBuf> = None;
            let mut rel_path: Option<String> = None;
            let mut start_line: u32 = 0;
            let mut count: u32 = 80;
            let mut query_text = String::new();
            let mut limit: usize = 30;

            let mut i = 3usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--data-dir" => {
                        i += 1;
                        data_dir =
                            Some(PathBuf::from(require_non_empty_flag("--data-dir", args.get(i))?));
                    }
                    "--host-id" => {
                        i += 1;
                        host_id = Some(require_non_empty_flag("--host-id", args.get(i))?);
                    }
                    "--harness" => {
                        i += 1;
                        harness_raw = Some(require_non_empty_flag("--harness", args.get(i))?);
                    }
                    "--external-id" => {
                        i += 1;
                        external_id = Some(require_non_empty_flag("--external-id", args.get(i))?);
                    }
                    "--manifest" => {
                        i += 1;
                        manifest_path = Some(require_non_empty_flag("--manifest", args.get(i))?);
                    }
                    "--worktree" => {
                        i += 1;
                        worktree_path =
                            Some(PathBuf::from(require_non_empty_flag("--worktree", args.get(i))?));
                    }
                    "--rel-path" => {
                        i += 1;
                        rel_path = Some(require_non_empty_flag("--rel-path", args.get(i))?);
                    }
                    "--start-line" => {
                        i += 1;
                        let val = require_non_empty_flag("--start-line", args.get(i))?;
                        start_line = val
                            .parse::<u32>()
                            .map_err(|_| format!("invalid --start-line `{val}`"))?;
                    }
                    "--count" => {
                        i += 1;
                        let val = require_non_empty_flag("--count", args.get(i))?;
                        count = val
                            .parse::<u32>()
                            .map_err(|_| format!("invalid --count `{val}`"))?;
                    }
                    "--query" => {
                        i += 1;
                        query_text = args
                            .get(i)
                            .cloned()
                            .ok_or_else(|| "--query requires a value".to_owned())?;
                    }
                    "--limit" => {
                        i += 1;
                        let val = require_non_empty_flag("--limit", args.get(i))?;
                        limit = val
                            .parse::<usize>()
                            .map_err(|_| format!("invalid --limit `{val}`"))?;
                    }
                    "-h" | "--help" => return Ok(DaemonCommand::Help),
                    unknown => {
                        return Err(format!(
                            "unknown flag for `cc-daemon local-query`: {unknown}"
                        ));
                    }
                }
                i += 1;
            }

            let resolved_host_id = host_id.unwrap_or_else(|| derive_host_id_from_alias(&default_host_alias()));
            let kind = match sub {
                "external-sessions" => LocalQueryKind::ExternalSessions,
                "external-preview" => {
                    let h_str = harness_raw.ok_or_else(|| {
                        "missing `--harness` for `cc-daemon local-query external-preview`"
                            .to_owned()
                    })?;
                    let harness = match h_str.to_ascii_lowercase().as_str() {
                        "claude" => HarnessKind::Claude,
                        "codex" => HarnessKind::Codex,
                        "droid" => HarnessKind::Droid,
                        "agy" => HarnessKind::Agy,
                        other => return Err(format!("unknown harness `{other}`")),
                    };
                    let ext_id = external_id.ok_or_else(|| {
                        "missing `--external-id` for `cc-daemon local-query external-preview`"
                            .to_owned()
                    })?;
                    LocalQueryKind::ExternalPreview {
                        harness,
                        external_id: ext_id,
                    }
                }
                "v1-preview" => {
                    let manifest = manifest_path.ok_or_else(|| {
                        "missing `--manifest` for `cc-daemon local-query v1-preview`".to_owned()
                    })?;
                    LocalQueryKind::V1Preview {
                        manifest_path: manifest,
                    }
                }
                "doctor" => LocalQueryKind::Doctor,
                "changed-files" => {
                    let wt = worktree_path.ok_or_else(|| {
                        "missing `--worktree` for `cc-daemon local-query changed-files`"
                            .to_owned()
                    })?;
                    LocalQueryKind::ChangedFiles { worktree_path: wt }
                }
                "diff-viewport" => {
                    let wt = worktree_path.ok_or_else(|| {
                        "missing `--worktree` for `cc-daemon local-query diff-viewport`"
                            .to_owned()
                    })?;
                    let rel = rel_path.ok_or_else(|| {
                        "missing `--rel-path` for `cc-daemon local-query diff-viewport`"
                            .to_owned()
                    })?;
                    LocalQueryKind::DiffViewport {
                        worktree_path: wt,
                        rel_path: rel,
                        start_line,
                        count,
                    }
                }
                "workspace-files" => {
                    let wt = worktree_path.ok_or_else(|| {
                        "missing `--worktree` for `cc-daemon local-query workspace-files`"
                            .to_owned()
                    })?;
                    LocalQueryKind::WorkspaceFiles {
                        worktree_path: wt,
                        query: query_text,
                        limit,
                    }
                }
                other => {
                    return Err(format!(
                        "unknown action `{other}` for `cc-daemon local-query`"
                    ));
                }
            };
            Ok(DaemonCommand::LocalQuery(LocalQueryCliArgs {
                kind,
                data_dir,
                host_id: resolved_host_id,
            }))
        }
        "mcp-stdio" => {
            let mut task_id: Option<String> = None;
            let mut role: Option<RoleSlot> = None;
            let mut socket: Option<PathBuf> = None;
            let mut i = 2usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--task" => {
                        i += 1;
                        task_id = Some(require_non_empty_flag("--task", args.get(i))?);
                    }
                    "--role" => {
                        i += 1;
                        let val = require_non_empty_flag("--role", args.get(i))?;
                        role = Some(parse_role_slot_str(&val)?);
                    }
                    "--socket" => {
                        i += 1;
                        let val = require_non_empty_flag("--socket", args.get(i))?;
                        socket = Some(PathBuf::from(val));
                    }
                    "-h" | "--help" => return Ok(DaemonCommand::Help),
                    unknown => {
                        return Err(format!("unknown flag for `cc-daemon mcp-stdio`: {unknown}"));
                    }
                }
                i += 1;
            }
            let resolved_task = task_id
                .ok_or_else(|| "missing required `--task <ID>` for `cc-daemon mcp-stdio`".to_owned())?;
            let resolved_role = role.unwrap_or(RoleSlot::Implementer);
            Ok(DaemonCommand::McpStdio(McpStdioCliArgs {
                task_id: resolved_task,
                role: resolved_role,
                socket,
            }))
        }
        "-h" | "--help" | "help" => Ok(DaemonCommand::Help),
        other => Err(format!(
            "unknown subcommand `{other}` (expected `run`, `pair`, `doctor`, `service`, `mcp-stdio`, or `--help`)"
        )),
    }
}

fn require_non_empty_flag(flag: &str, value: Option<&String>) -> Result<String, String> {
    let raw = value.ok_or_else(|| format!("{flag} requires a value"))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{flag} must not be empty"));
    }
    Ok(trimmed.to_owned())
}

fn derive_host_id_from_alias(alias: &str) -> String {
    let slug: String = alias
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("host-{slug}")
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn execute_command(cmd: DaemonCommand, now_ms: i64) -> Result<String, String> {
    match cmd {
        DaemonCommand::Status => {
            let (proto, schema, harnesses, tag) = engine_descriptor();
            let (magic, transport_tag) = transport_signature();
            debug_assert_eq!(proto, WIRE_PROTOCOL_MAJOR);
            debug_assert_eq!(tag, transport_tag);
            Ok(format!(
                "cc-daemon ready (magic={magic:?}, protocol=v{proto}, schema=v{schema}, harnesses={harnesses})\n"
            ))
        }
        DaemonCommand::Help => Ok(concat!(
            "Usage:\n",
            "  cc-daemon                              Show daemon protocol/engine status\n",
            "  cc-daemon run [OPTIONS]                Run resident Host daemon (IPC/QUIC/WSS + 4 Harnesses + PTY)\n",
            "  cc-daemon doctor [--json]              Probe local CLI versions, login readiness & service state\n",
            "  cc-daemon service <install|uninstall|status [--json]>\n",
            "                                         Manage logged-in user-mode daemon service (never root/LocalSystem)\n",
            "  cc-daemon mcp-stdio --task <ID> [--role <ROLE>] [--socket <PATH>]\n",
            "                                         Bridge stdin/stdout MCP directly to scoped Host local IPC\n",
            "  cc-daemon pair [OPTIONS]               Generate one-time QR, 8-char code & 05:00 pairing offer\n\n",
            "Options for `pair`:\n",
            "  --alias <NAME>                Human-readable host alias\n",
            "  --host-id <ID>                Explicit host identifier\n",
            "  --iroh-node-id <NODE_ID>      Host iroh P2P NodeId (optional)\n",
            "  --relay <URL>                 Zero-knowledge relay WSS URL\n",
            "  --lan <HOST:PORT>             Direct LAN address (repeatable)\n",
            "  --db <PATH>                   Host SQLite SSoT path (optional)\n",
            "  --data-dir <PATH>             Host data directory (uses <PATH>/host.db & shared identity)\n",
            "  --print-offer-json            Print structured PairingOfferV2 JSON\n\n",
            "Options for `run`:\n",
            "  --data-dir <PATH>             Host data dir (default ~/.cc-agent-rs)\n",
            "  --ipc-socket <PATH>           Tier-0 IPC socket/pipe override\n",
            "  --host-id <ID>                Explicit host identifier\n",
            "  --alias <NAME>                Human-readable host alias\n",
            "  --relay <URL>                 Zero-knowledge cc-relay /ws/e2ee URL\n",
            "  --relay-token <TOKEN>         Optional private X-CC-Relay-Token\n",
            "  --iroh                        Enable Tier-1/2 iroh QUIC listener\n",
            "  --pids-dir <PATH>             Orphan PGID tracking directory\n",
            "  --print-ready-json            Print single-line readiness JSON on stdout\n",
        )
        .to_owned()),
        DaemonCommand::Run(args) => {
            let explicit_data_dir = args.data_dir.is_some();
            let data_dir = args.data_dir.unwrap_or_else(default_host_data_dir);
            let ipc_socket = args
                .ipc_socket
                .unwrap_or_else(|| HostRuntimeConfig::default_ipc_socket(&data_dir));
            let alias = args.alias.unwrap_or_else(default_host_alias);
            let host_id = args.host_id.unwrap_or_else(|| derive_host_id_from_alias(&alias));
            let pids_dir = args.pids_dir.unwrap_or_else(|| {
                if data_dir == default_host_data_dir() {
                    default_daemon_pids_dir()
                } else {
                    data_dir.join("pids")
                }
            });
            let auto_sync_local = args.auto_sync_local.unwrap_or_else(|| {
                !explicit_data_dir && std::env::var_os("CC_DISABLE_AUTO_V1_SYNC").is_none()
            });

            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("init runtime for cc-daemon run: {e}"))?;

            let run_cfg = DaemonRunConfig {
                host_id,
                host_alias: alias,
                data_dir,
                ipc_socket,
                pids_dir,
                bind_iroh: args.bind_iroh,
                relay_url: args.relay_url,
                relay_auth_token: args.relay_token,
                print_ready_json: args.print_ready_json,
                auto_sync_local,
            };

            rt.block_on(async move {
                let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
                tokio::spawn(async move {
                    wait_for_shutdown_signal().await;
                    let _ = shutdown_tx.send(());
                });
                run_live_daemon(run_cfg, shutdown_rx).await
            })
        }
        DaemonCommand::LocalQuery(args) => {
            let data_dir = args.data_dir.unwrap_or_else(default_host_data_dir);
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("init runtime for local-query: {e}"))?;
            let serialize_err = |e: cc_protocol::AppError| {
                serde_json::to_string(&e).unwrap_or_else(|_| e.to_string())
            };
            match args.kind {
                LocalQueryKind::ExternalSessions => {
                    let list = rt
                        .block_on(local_query_external_sessions(&data_dir, &args.host_id))
                        .map_err(serialize_err)?;
                    let json = serde_json::to_string(&list)
                        .map_err(|e| format!("serialize external sessions: {e}"))?;
                    Ok(format!("{json}\n"))
                }
                LocalQueryKind::ExternalPreview {
                    harness,
                    external_id,
                } => {
                    let preview = rt
                        .block_on(local_query_external_preview(
                            &data_dir,
                            &args.host_id,
                            &external_id,
                            harness,
                        ))
                        .map_err(serialize_err)?;
                    let json = serde_json::to_string(&preview)
                        .map_err(|e| format!("serialize external preview: {e}"))?;
                    Ok(format!("{json}\n"))
                }
                LocalQueryKind::V1Preview { manifest_path } => {
                    let preview = rt
                        .block_on(local_query_v1_preview(
                            &data_dir,
                            &args.host_id,
                            &manifest_path,
                        ))
                        .map_err(serialize_err)?;
                    let json = serde_json::to_string(&preview)
                        .map_err(|e| format!("serialize v1 preview: {e}"))?;
                    Ok(format!("{json}\n"))
                }
                LocalQueryKind::Doctor => {
                    let report = rt
                        .block_on(local_query_host_doctor(&data_dir, &args.host_id, now_ms))
                        .map_err(serialize_err)?;
                    let json = serde_json::to_string(&report)
                        .map_err(|e| format!("serialize host doctor report: {e}"))?;
                    Ok(format!("{json}\n"))
                }
                LocalQueryKind::ChangedFiles { worktree_path } => {
                    let files = local_query_changed_files(&worktree_path).map_err(serialize_err)?;
                    let json = serde_json::to_string(&files)
                        .map_err(|e| format!("serialize changed files: {e}"))?;
                    Ok(format!("{json}\n"))
                }
                LocalQueryKind::DiffViewport {
                    worktree_path,
                    rel_path,
                    start_line,
                    count,
                } => {
                    let vp = local_query_diff_viewport(&worktree_path, &rel_path, start_line, count)
                        .map_err(serialize_err)?;
                    let json = serde_json::to_string(&vp)
                        .map_err(|e| format!("serialize diff viewport: {e}"))?;
                    Ok(format!("{json}\n"))
                }
                LocalQueryKind::WorkspaceFiles {
                    worktree_path,
                    query,
                    limit,
                } => {
                    let matches = local_query_workspace_files(&worktree_path, &query, limit)
                        .map_err(serialize_err)?;
                    let json = serde_json::to_string(&matches)
                        .map_err(|e| format!("serialize workspace files: {e}"))?;
                    Ok(format!("{json}\n"))
                }
            }
        }
        DaemonCommand::Service(action) => {
            let mgr = ServiceManager::from_system().map_err(|e| e.to_string())?;
            match action {
                ServiceAction::Install => {
                    let report = mgr.install().map_err(|e| e.to_string())?;
                    Ok(format_service_report(&report, false)?)
                }
                ServiceAction::Uninstall => {
                    let report = mgr.uninstall().map_err(|e| e.to_string())?;
                    Ok(format_service_report(&report, false)?)
                }
                ServiceAction::Status { json } => {
                    let report = mgr.status().map_err(|e| e.to_string())?;
                    Ok(format_service_report(&report, json)?)
                }
            }
        }
        DaemonCommand::Pair(args) => {
            let effective_db_path = args
                .db_path
                .unwrap_or_else(|| default_host_data_dir().join("host.db"));
            let (offer, banner) = generate_cli_pairing_offer(
                Some(&effective_db_path),
                &args.host_id,
                &args.alias,
                now_ms,
                args.iroh_node_id,
                args.lan_addrs,
                args.relay_url,
            )
            .map_err(|e| e.to_app_error(Some(args.host_id)).to_string())?;

            if args.print_offer_json {
                let json = serde_json::to_string_pretty(&offer)
                    .map_err(|e| format!("serialize PairingOfferV2: {e}"))?;
                Ok(format!("{json}\n"))
            } else {
                Ok(banner)
            }
        }
        DaemonCommand::Doctor { json } => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("init runtime for doctor: {e}"))?;
            let host_alias = default_host_alias();
            let report = rt
                .block_on(HostDoctorProber::system_default().probe_report(&host_alias, now_ms))
                .map_err(|e| e.to_string())?;
            if json {
                let encoded = serde_json::to_string_pretty(&report)
                    .map_err(|e| format!("serialize HostDoctorReport: {e}"))?;
                Ok(format!("{encoded}\n"))
            } else {
                let items: Vec<HostToolProbeItem> =
                    serde_json::from_str(&report.tools_json).unwrap_or_default();
                let mut out = format!(
                    "Host Doctor ({}) — daemon service: {}\n",
                    report.host_id,
                    if report.service_active {
                        "active"
                    } else {
                        "inactive"
                    }
                );
                for item in items {
                    let status = if !item.installed {
                        "not installed"
                    } else {
                        match item.auth_state {
                            HostToolAuthState::Ready | HostToolAuthState::NotApplicable => "ready",
                            HostToolAuthState::AuthRequired => "auth required",
                            HostToolAuthState::Unknown => "unknown",
                        }
                    };
                    let ver = item.version.as_deref().unwrap_or("-");
                    out.push_str(&format!("  {:?}: {status} ({ver})\n", item.tool));
                }
                Ok(out)
            }
        }
        DaemonCommand::McpStdio(args) => {
            let endpoint = args
                .socket
                .or_else(|| std::env::var_os("CC_MCP_SOCKET").map(PathBuf::from))
                .ok_or_else(|| {
                    "missing `--socket <PATH>` (or `CC_MCP_SOCKET` env) for `cc-daemon mcp-stdio`"
                        .to_owned()
                })?;
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("init runtime for mcp-stdio: {e}"))?;
            rt.block_on(run_mcp_stdio_bridge(&args.task_id, args.role, &endpoint))?;
            Ok(String::new())
        }
    }
}

fn format_service_report(report: &ServiceStatusReport, json: bool) -> Result<String, String> {
    if json {
        let encoded = serde_json::to_string_pretty(report)
            .map_err(|e| format!("serialize ServiceStatusReport: {e}"))?;
        Ok(format!("{encoded}\n"))
    } else {
        Ok(format!(
            "{}\n  service_id: {}\n  installed: {}\n  active: {}\n  config: {}\n",
            report.summary, report.service_id, report.installed, report.active, report.config_path
        ))
    }
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn main() -> ExitCode {
    match parse_args(std::env::args()) {
        Ok(cmd) => match execute_command(cmd, current_epoch_ms()) {
            Ok(out) => {
                print!("{out}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("cc-daemon error: {err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("cc-daemon usage error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_engine::decode_pairing_uri;
    use cc_protocol::PairingOfferV2;

    #[test]
    fn pair_cli_prints_unicode_qr_short_code_and_v2_uri() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "cc-agent-rs-pair-unit-1-{}",
            uuid::Uuid::now_v7().simple()
        ));
        let cmd = parse_args([
            "cc-daemon",
            "pair",
            "--data-dir",
            tmp_dir.to_str().expect("utf8 tmp"),
            "--alias",
            "MacBook-Pro-M4",
            "--host-id",
            "host-mac-01",
            "--iroh-node-id",
            "iroh-node-xyz123",
            "--relay",
            "wss://relay.example.com/ws",
            "--lan",
            "192.168.1.20:7443",
        ])
        .expect("parse pair args");

        let output = execute_command(cmd, 1_760_000_000_000).expect("execute pair");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        assert!(output.contains("MacBook-Pro-M4"));
        assert!(output.contains("05:00"));
        assert!(output.contains("cc-agent://pair?v=2&"));
        assert!(
            output.contains('█') || output.contains('▀') || output.contains('▄'),
            "terminal output must include Unicode QR matrix"
        );

        let uri_line = output
            .lines()
            .find(|l| l.starts_with("cc-agent://pair?"))
            .expect("uri line present");
        let decoded = decode_pairing_uri(uri_line).expect("decode emitted URI");
        assert_eq!(decoded.version, 2);
        assert_eq!(decoded.host_id, "host-mac-01");
        assert_eq!(decoded.host_alias, "MacBook-Pro-M4");
        assert_eq!(decoded.iroh_node_id.as_deref(), Some("iroh-node-xyz123"));
        assert_eq!(
            decoded.relay_url.as_deref(),
            Some("wss://relay.example.com/ws")
        );
        assert_eq!(decoded.lan_addrs, vec!["192.168.1.20:7443"]);
        assert_eq!(decoded.expires_at_ms, 1_760_000_300_000);
    }

    #[test]
    fn pair_cli_print_offer_json_emits_valid_pairing_offer_v2() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "cc-agent-rs-pair-unit-2-{}",
            uuid::Uuid::now_v7().simple()
        ));
        let cmd = parse_args([
            "cc-daemon",
            "pair",
            "--data-dir",
            tmp_dir.to_str().expect("utf8 tmp"),
            "--alias",
            "Win11-Workstation",
            "--print-offer-json",
        ])
        .expect("parse json args");

        let json = execute_command(cmd, 1_760_000_000_000).expect("execute json");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let offer: PairingOfferV2 = serde_json::from_str(&json).expect("valid PairingOfferV2 JSON");
        assert_eq!(offer.version, 2);
        assert_eq!(offer.host_alias, "Win11-Workstation");
        assert_eq!(offer.one_time_token.len(), 8);
        assert_eq!(offer.expires_at_ms, 1_760_000_300_000);
    }

    #[test]
    fn pair_cli_default_targets_shared_default_host_data_dir() {
        let cmd = parse_args(["cc-daemon", "pair", "--alias", "DefaultHost"])
            .expect("parse default pair");
        match cmd {
            DaemonCommand::Pair(args) => {
                assert!(args.db_path.is_none());
                let resolved = args
                    .db_path
                    .unwrap_or_else(|| default_host_data_dir().join("host.db"));
                assert_eq!(resolved, default_host_data_dir().join("host.db"));
            }
            other => panic!("expected Pair, got {other:?}"),
        }
    }

    #[test]
    fn unknown_and_empty_flags_return_clean_error() {
        assert!(parse_args(["cc-daemon", "pair", "--bogus"]).is_err());
        assert!(parse_args(["cc-daemon", "pair", "--alias", ""]).is_err());
        assert!(parse_args(["cc-daemon", "pair", "--host-id", "   "]).is_err());
        assert!(parse_args(["cc-daemon", "pair", "--iroh-node-id", ""]).is_err());
        assert!(parse_args(["cc-daemon", "doctor", "--unknown"]).is_err());
        assert!(parse_args(["cc-daemon", "nope"]).is_err());
    }

    #[test]
    fn doctor_cli_parses_default_and_json_modes() {
        assert_eq!(
            parse_args(["cc-daemon", "doctor"]).expect("parse doctor"),
            DaemonCommand::Doctor { json: false }
        );
        assert_eq!(
            parse_args(["cc-daemon", "doctor", "--json"]).expect("parse doctor json"),
            DaemonCommand::Doctor { json: true }
        );
    }

    #[test]
    fn service_and_run_cli_subcommands_parse_cleanly() {
        assert_eq!(
            parse_args(["cc-daemon", "service", "install"]).expect("parse service install"),
            DaemonCommand::Service(ServiceAction::Install)
        );
        assert_eq!(
            parse_args(["cc-daemon", "service", "uninstall"]).expect("parse service uninstall"),
            DaemonCommand::Service(ServiceAction::Uninstall)
        );
        assert_eq!(
            parse_args(["cc-daemon", "service", "status"]).expect("parse service status"),
            DaemonCommand::Service(ServiceAction::Status { json: false })
        );
        assert_eq!(
            parse_args(["cc-daemon", "service", "status", "--json"])
                .expect("parse service status json"),
            DaemonCommand::Service(ServiceAction::Status { json: true })
        );
        assert_eq!(
            parse_args(["cc-daemon", "run"]).expect("parse run"),
            DaemonCommand::Run(RunCliArgs {
                data_dir: None,
                ipc_socket: None,
                host_id: None,
                alias: None,
                relay_url: None,
                relay_token: None,
                bind_iroh: false,
                pids_dir: None,
                print_ready_json: false,
                auto_sync_local: None,
            })
        );
        assert_eq!(
            parse_args([
                "cc-daemon",
                "run",
                "--data-dir",
                "/tmp/cc-test-rs",
                "--relay",
                "ws://127.0.0.1:8443/ws/e2ee",
                "--iroh",
                "--print-ready-json",
                "--auto-sync-local",
            ])
            .expect("parse run with flags"),
            DaemonCommand::Run(RunCliArgs {
                data_dir: Some(PathBuf::from("/tmp/cc-test-rs")),
                ipc_socket: None,
                host_id: None,
                alias: None,
                relay_url: Some("ws://127.0.0.1:8443/ws/e2ee".to_owned()),
                relay_token: None,
                bind_iroh: true,
                pids_dir: None,
                print_ready_json: true,
                auto_sync_local: Some(true),
            })
        );
        assert!(parse_args(["cc-daemon", "service"]).is_err());
        assert!(parse_args(["cc-daemon", "service", "bogus"]).is_err());
        assert!(parse_args(["cc-daemon", "service", "status", "--bad"]).is_err());
    }

    #[test]
    fn mcp_stdio_cli_parses_task_role_and_socket_flags() {
        assert_eq!(
            parse_args([
                "cc-daemon",
                "mcp-stdio",
                "--task",
                "task-s24-01",
                "--role",
                "orchestrator",
                "--socket",
                "/tmp/cc-mcp/m-01.sock"
            ])
            .expect("parse mcp-stdio"),
            DaemonCommand::McpStdio(McpStdioCliArgs {
                task_id: "task-s24-01".to_owned(),
                role: RoleSlot::Orchestrator,
                socket: Some(PathBuf::from("/tmp/cc-mcp/m-01.sock")),
            })
        );
        assert!(parse_args(["cc-daemon", "mcp-stdio"]).is_err());
        assert!(parse_args(["cc-daemon", "mcp-stdio", "--task", "t1", "--role", "bogus"]).is_err());
    }

    #[test]
    fn local_query_desktop_subcommands_parse_and_search_workspace_files() {
        assert!(matches!(
            parse_args(["cc-daemon", "local-query", "doctor", "--host-id", "host-win"])
                .expect("parse local-query doctor"),
            DaemonCommand::LocalQuery(LocalQueryCliArgs {
                kind: LocalQueryKind::Doctor,
                ..
            })
        ));
        assert!(matches!(
            parse_args([
                "cc-daemon",
                "local-query",
                "changed-files",
                "--worktree",
                "/tmp/wt-1"
            ])
            .expect("parse local-query changed-files"),
            DaemonCommand::LocalQuery(LocalQueryCliArgs {
                kind: LocalQueryKind::ChangedFiles { .. },
                ..
            })
        ));
        assert!(matches!(
            parse_args([
                "cc-daemon",
                "local-query",
                "diff-viewport",
                "--worktree",
                "/tmp/wt-1",
                "--rel-path",
                "src/lib.rs",
                "--start-line",
                "0",
                "--count",
                "80"
            ])
            .expect("parse local-query diff-viewport"),
            DaemonCommand::LocalQuery(LocalQueryCliArgs {
                kind: LocalQueryKind::DiffViewport {
                    start_line: 0,
                    count: 80,
                    ..
                },
                ..
            })
        ));

        let tmp = std::env::temp_dir().join(format!(
            "cc-daemon-local-query-ws-{}",
            uuid::Uuid::now_v7().simple()
        ));
        std::fs::create_dir_all(tmp.join("src")).expect("mkdir src");
        std::fs::write(tmp.join("src/app.tsx"), "export const App = () => null;\n")
            .expect("write app.tsx");

        let cmd = parse_args([
            "cc-daemon",
            "local-query",
            "workspace-files",
            "--worktree",
            tmp.to_str().expect("utf8 path"),
            "--query",
            "app",
            "--limit",
            "10",
        ])
        .expect("parse workspace-files");
        let out = execute_command(cmd, 1_760_000_000_000).expect("exec workspace-files");
        let _ = std::fs::remove_dir_all(&tmp);
        let parsed: Vec<cc_protocol::WorkspaceFileMatch> =
            serde_json::from_str(&out).expect("parse workspace matches json");
        assert!(parsed.iter().any(|m| m.rel_path == "src/app.tsx"));
    }
}
