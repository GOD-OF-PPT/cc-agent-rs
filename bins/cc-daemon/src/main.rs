//! Host resident daemon binary (`cc-daemon`) for macOS (`launchd`) and Windows 11 (`CCAgentRsDaemon`).

mod keepawake;
mod service;

use cc_engine::{
    HostDoctorProber, default_daemon_pids_dir, engine_descriptor, generate_cli_pairing_offer,
    parse_role_slot_str, reap_orphan_process_groups, run_mcp_stdio_bridge,
};
use cc_protocol::{HostToolAuthState, HostToolProbeItem, RoleSlot, WIRE_PROTOCOL_MAJOR};
use cc_transport::transport_signature;
use keepawake::KeepAwakeCoordinator;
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
enum DaemonCommand {
    Status,
    Run { pids_dir: Option<PathBuf> },
    Pair(PairCliArgs),
    Doctor { json: bool },
    Service(ServiceAction),
    McpStdio(McpStdioCliArgs),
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
            let mut pids_dir: Option<PathBuf> = None;
            let mut i = 2usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--pids-dir" => {
                        i += 1;
                        let val = require_non_empty_flag("--pids-dir", args.get(i))?;
                        pids_dir = Some(PathBuf::from(val));
                    }
                    "-h" | "--help" => return Ok(DaemonCommand::Help),
                    unknown => {
                        return Err(format!("unknown flag for `cc-daemon run`: {unknown}"));
                    }
                }
                i += 1;
            }
            Ok(DaemonCommand::Run { pids_dir })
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
            "  cc-daemon run [--pids-dir <PATH>]      Run resident Host daemon (reaps orphan PGIDs)\n",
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
            "  --print-offer-json            Print structured PairingOfferV2 JSON\n",
        )
        .to_owned()),
        DaemonCommand::Run { pids_dir } => {
            let resolved_pids = pids_dir.unwrap_or_else(default_daemon_pids_dir);
            let reap_report = reap_orphan_process_groups(&resolved_pids)
                .map_err(|e| format!("startup orphan process-group reap failed: {e}"))?;
            let keepawake = KeepAwakeCoordinator::system_default();

            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("init runtime for cc-daemon run: {e}"))?;

            rt.block_on(async move {
                eprintln!(
                    "cc-daemon running (reaped_orphans={}, stale_cleaned={}, active_tasks={})",
                    reap_report.reaped_pgids.len(),
                    reap_report.stale_cleaned,
                    keepawake.active_task_count(),
                );
                wait_for_shutdown_signal().await;
                drop(keepawake);
            });
            Ok("cc-daemon stopped cleanly\n".to_owned())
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
            let (offer, banner) = generate_cli_pairing_offer(
                args.db_path.as_deref(),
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
        let cmd = parse_args([
            "cc-daemon",
            "pair",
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
        let cmd = parse_args([
            "cc-daemon",
            "pair",
            "--alias",
            "Win11-Workstation",
            "--print-offer-json",
        ])
        .expect("parse json args");

        let json = execute_command(cmd, 1_760_000_000_000).expect("execute json");
        let offer: PairingOfferV2 = serde_json::from_str(&json).expect("valid PairingOfferV2 JSON");
        assert_eq!(offer.version, 2);
        assert_eq!(offer.host_alias, "Win11-Workstation");
        assert_eq!(offer.one_time_token.len(), 8);
        assert_eq!(offer.expires_at_ms, 1_760_000_300_000);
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
            DaemonCommand::Run { pids_dir: None }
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
}
