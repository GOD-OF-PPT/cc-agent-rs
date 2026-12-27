//! Live Host resident daemon server (`S-35` / `UC-17`): mounts `HostRuntimeDispatch`
//! onto `Tier0IpcServer`, optional `IrohQuicServer`, optional `RelayWssHostServer`
//! (with bounded backoff reconnect + Sealed Offline Mailbox drain), and periodic local `croner` / supervisor ticks.

use crate::keepawake::KeepAwakeCoordinator;
use cc_engine::{
    HostRuntimeConfig, HostRuntimeDispatch, LocalHostDescriptor, ProductionHostRuntimeDispatch,
    daemon_now_ms, default_live_host_capabilities, generate_ephemeral_relay_stream_key,
    reap_orphan_process_groups, remove_local_host_descriptor, validate_path_not_legacy_v1,
    write_local_host_descriptor,
};
use cc_protocol::{ClientCommandEnvelope, WireFrame};
use cc_transport::{
    CommandAck, HostCommandHandler, HostEndpointState, IrohQuicServer, PtyFrameHandler,
    RelayWssHostServer, Tier0IpcServer, host_ack_burn_mailbox_via_relay,
    host_pull_offline_mailbox_via_relay,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{oneshot, watch};

const RELAY_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const SCHEDULER_TICK_INTERVAL: Duration = Duration::from_secs(15);
const RELAY_HEALTH_POLL_INTERVAL: Duration = Duration::from_secs(2);
const RELAY_BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const RELAY_BACKOFF_MAX: Duration = Duration::from_secs(30);
const STARTUP_BACKLOG_LIMIT: usize = 5_000;

#[derive(Debug, Clone)]
pub struct DaemonRunConfig {
    pub host_id: String,
    pub host_alias: String,
    pub data_dir: PathBuf,
    pub ipc_socket: PathBuf,
    pub pids_dir: PathBuf,
    pub bind_iroh: bool,
    pub relay_url: Option<String>,
    pub relay_auth_token: Option<String>,
    pub print_ready_json: bool,
    pub auto_sync_local: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonReadyReport {
    pub host_id: String,
    pub alias: String,
    pub data_dir: String,
    pub ipc_socket: String,
    pub pubkey_ed25519: String,
    pub pubkey_x25519: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iroh_node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    pub reaped_orphans: usize,
    pub stale_cleaned: usize,
}

pub async fn run_live_daemon(
    cfg: DaemonRunConfig,
    shutdown_rx: oneshot::Receiver<()>,
) -> Result<String, String> {
    let runtime_cfg = HostRuntimeConfig {
        host_id: cfg.host_id.clone(),
        host_alias: cfg.host_alias.clone(),
        data_dir: cfg.data_dir.clone(),
        ipc_socket_path: cfg.ipc_socket.clone(),
        allow_local_bare_urls_for_testing: false,
    };
    runtime_cfg
        .verify_isolation()
        .map_err(|e| e.to_string())?;
    validate_path_not_legacy_v1(&cfg.pids_dir, "pids_dir", Some(&cfg.host_id))
        .map_err(|e| e.to_string())?;

    let reap_report = reap_orphan_process_groups(&cfg.pids_dir)
        .map_err(|e| format!("startup orphan process-group reap failed: {e}"))?;
    let keepawake = KeepAwakeCoordinator::system_default();

    let dispatch = Arc::new(
        HostRuntimeDispatch::open_production(&runtime_cfg).map_err(|e| e.to_string())?,
    );

    if cfg.auto_sync_local {
        #[cfg(windows)]
        let env_home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        #[cfg(not(windows))]
        let env_home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        if let Some(home_dir) = env_home.map(PathBuf::from) {
            match dispatch
                .auto_bootstrap_local_data(&home_dir, daemon_now_ms())
                .await
            {
                Ok((proj_count, sess_count)) if proj_count > 0 || sess_count > 0 => {
                    eprintln!(
                        "[cc-daemon] auto-synced {proj_count} local/v1 project(s) and {sess_count} external CLI session(s)"
                    );
                }
                Ok(_) => {}
                Err(err) => {
                    eprintln!("[cc-daemon] WARN: startup auto-sync skipped: {}", err.summary);
                }
            }
        }
    }

    let on_command: HostCommandHandler = {
        let d = Arc::clone(&dispatch);
        Arc::new(move |env: ClientCommandEnvelope| {
            let cmd_id = env.client_cmd_id;
            let now_ms = daemon_now_ms();
            let (result_seq, emitted) = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(d.dispatch_command(env, now_ms))
            })?;
            Ok((
                CommandAck {
                    client_cmd_id: cmd_id,
                    queued_offline: false,
                    result_seq,
                    already_consumed: false,
                },
                emitted,
            ))
        })
    };

    let on_pty: PtyFrameHandler = {
        let d = Arc::clone(&dispatch);
        Arc::new(move |frame, out_tx| {
            d.enqueue_pty_frame(frame, out_tx);
        })
    };

    let endpoint_state = Arc::new(
        HostEndpointState::new(
            dispatch.host_id(),
            dispatch.host_alias(),
            dispatch.identity().clone(),
            default_live_host_capabilities(),
            on_command,
        )
        .with_pty_handler(on_pty),
    );

    // 1. Hydrate paginated historical events WITHOUT mutating authorization state (`S-35`).
    let backlog = match dispatch.initial_event_backlog(STARTUP_BACKLOG_LIMIT).await {
        Ok(events) => events,
        Err(err) => {
            dispatch.shutdown().await;
            return Err(format!("startup event backlog hydration failed: {err}"));
        }
    };
    endpoint_state.hydrate_historical_events(backlog).await;

    // 2. Apply authoritative active AND explicitly revoked client sets from `HostStore`.
    let (authorized, revoked) = match (
        dispatch.authorized_client_pubkeys().await,
        dispatch.revoked_client_pubkeys().await,
    ) {
        (Ok(a), Ok(r)) => (a, r),
        (Err(e), _) | (_, Err(e)) => {
            dispatch.shutdown().await;
            return Err(e.to_string());
        }
    };
    endpoint_state.set_authorized_clients(authorized).await;
    endpoint_state.set_revoked_clients(revoked).await;

    // 3. Forward live streaming turn/cron/settings events from HostRuntimeDispatch -> HostEndpointState.
    let initial_high_water = endpoint_state
        .events_since(0)
        .await
        .last()
        .map(|e| e.event_seq)
        .unwrap_or(0);
    let (stop_bg_tx, mut stop_bg_rx) = watch::channel(false);
    let event_pump_handle = {
        let mut rx = dispatch.subscribe_all_events();
        let d_lag = Arc::clone(&dispatch);
        let st = Arc::clone(&endpoint_state);
        let mut stop = stop_bg_rx.clone();
        tokio::spawn(async move {
            let mut last_seq = initial_high_water;
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    res = rx.recv() => {
                        match res {
                            Ok(ev) => {
                                last_seq = last_seq.max(ev.event_seq);
                                st.push_event(ev).await;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                                eprintln!(
                                    "[cc-daemon] WARN: live event pump lagged by {skipped} events; catching up from seq {last_seq}"
                                );
                                loop {
                                    match d_lag.replay_events_since(last_seq, 2_000).await {
                                        Ok(missed) => {
                                            let count = missed.len();
                                            let prev_seq = last_seq;
                                            for ev in missed {
                                                last_seq = last_seq.max(ev.event_seq);
                                                st.push_event(ev).await;
                                            }
                                            if count < 2_000 || last_seq == prev_seq {
                                                break;
                                            }
                                        }
                                        Err(err) => {
                                            eprintln!("[cc-daemon] WARN: lag catchup replay failed: {err}");
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        })
    };

    let ipc_server = match Tier0IpcServer::bind(&cfg.ipc_socket, Arc::clone(&endpoint_state)).await {
        Ok(srv) => srv,
        Err(e) => {
            let _ = stop_bg_tx.send(true);
            event_pump_handle.abort();
            let _ = event_pump_handle.await;
            dispatch.shutdown().await;
            return Err(format!("bind tier-0 IPC {}: {e}", cfg.ipc_socket.display()));
        }
    };

    let iroh_server = if cfg.bind_iroh {
        match IrohQuicServer::bind(Arc::clone(&endpoint_state)).await {
            Ok(srv) => Some(srv),
            Err(e) => {
                let _ = stop_bg_tx.send(true);
                event_pump_handle.abort();
                let _ = event_pump_handle.await;
                ipc_server.shutdown().await;
                dispatch.shutdown().await;
                return Err(format!("bind iroh QUIC server: {e}"));
            }
        }
    } else {
        None
    };

    // 4. Initial Relay WSS attach (if configured) + bounded backoff reconnect supervisor (`S-35`).
    let mut initial_relay_server: Option<RelayWssHostServer> = None;
    if let Some(ref ws_url) = cfg.relay_url {
        match try_connect_relay_and_drain(
            ws_url,
            cfg.relay_auth_token.as_deref(),
            &dispatch,
            &endpoint_state,
        )
        .await
        {
            Ok(srv) => {
                initial_relay_server = Some(srv);
            }
            Err(err) => {
                eprintln!(
                    "[cc-daemon] WARN: initial relay WSS connect failed ({err}); continuing with Tier-0 IPC and background backoff reconnect"
                );
            }
        }
    }

    let descriptor = LocalHostDescriptor {
        host_id: dispatch.host_id().to_owned(),
        host_alias: dispatch.host_alias().to_owned(),
        ipc_socket_path: cfg.ipc_socket.to_string_lossy().into_owned(),
        host_ed25519_pub_hex: dispatch.identity().ed25519_pubkey_hex(),
        host_x25519_pub_hex: dispatch.identity().x25519_pubkey_hex(),
        pid: std::process::id(),
        started_at_ms: daemon_now_ms(),
        relay_url: cfg.relay_url.clone(),
    };
    if let Err(err) = write_local_host_descriptor(&cfg.data_dir, &descriptor) {
        let _ = stop_bg_tx.send(true);
        event_pump_handle.abort();
        let _ = event_pump_handle.await;
        if let Some(srv) = initial_relay_server {
            srv.shutdown().await;
        }
        if let Some(srv) = iroh_server {
            srv.shutdown().await;
        }
        ipc_server.shutdown().await;
        dispatch.shutdown().await;
        return Err(err.to_string());
    }

    let relay_supervisor_handle = cfg.relay_url.clone().map(|ws_url| {
        let auth_tok = cfg.relay_auth_token.clone();
        let d = Arc::clone(&dispatch);
        let st = Arc::clone(&endpoint_state);
        let mut stop = stop_bg_rx.clone();
        tokio::spawn(async move {
            let mut active = initial_relay_server;
            let mut backoff = RELAY_BACKOFF_INITIAL;
            loop {
                if let Some(ref srv) = active {
                    if !srv.is_finished() {
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = tokio::time::sleep(RELAY_HEALTH_POLL_INTERVAL) => continue,
                        }
                    } else {
                        if let Some(dead) = active.take() {
                            dead.shutdown().await;
                        }
                        eprintln!(
                            "[cc-daemon] WARN: relay WSS stream dropped; scheduling backoff reconnect"
                        );
                    }
                }

                tokio::select! {
                    _ = stop.changed() => break,
                    _ = tokio::time::sleep(backoff) => {}
                }

                let connect_res = tokio::select! {
                    _ = stop.changed() => break,
                    res = try_connect_relay_and_drain(&ws_url, auth_tok.as_deref(), &d, &st) => res,
                };
                match connect_res {
                    Ok(srv) => {
                        active = Some(srv);
                        backoff = RELAY_BACKOFF_INITIAL;
                    }
                    Err(err) => {
                        eprintln!(
                            "[cc-daemon] WARN: relay WSS reconnect failed ({err}); retrying in {}s",
                            backoff.as_secs()
                        );
                        backoff = (backoff * 2).min(RELAY_BACKOFF_MAX);
                    }
                }
            }
            if let Some(srv) = active {
                srv.shutdown().await;
            }
        })
    });

    let ready_report = DaemonReadyReport {
        host_id: descriptor.host_id.clone(),
        alias: descriptor.host_alias.clone(),
        data_dir: cfg.data_dir.to_string_lossy().into_owned(),
        ipc_socket: descriptor.ipc_socket_path.clone(),
        pubkey_ed25519: descriptor.host_ed25519_pub_hex.clone(),
        pubkey_x25519: descriptor.host_x25519_pub_hex.clone(),
        iroh_node_id: iroh_server.as_ref().map(|s| s.endpoint_addr().id.to_string()),
        relay_url: cfg.relay_url.clone(),
        reaped_orphans: reap_report.reaped_pgids.len(),
        stale_cleaned: reap_report.stale_cleaned,
    };

    if cfg.print_ready_json {
        if let Ok(line) = serde_json::to_string(&ready_report) {
            println!("{line}");
        }
    } else {
        eprintln!(
            "cc-daemon running (host_id={}, ipc={}, reaped_orphans={}, stale_cleaned={}, active_tasks={})",
            ready_report.host_id,
            ready_report.ipc_socket,
            ready_report.reaped_orphans,
            ready_report.stale_cleaned,
            keepawake.active_task_count(),
        );
    }

    // 5. Background 15s tick for local `croner`, stateless supervisor watchdogs, idle PTY reap & mailbox pull.
    let scheduler_handle = {
        let d = Arc::clone(&dispatch);
        let st = Arc::clone(&endpoint_state);
        let relay_url_opt = cfg.relay_url.clone();
        let relay_tok_opt = cfg.relay_auth_token.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(SCHEDULER_TICK_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let _ = interval.tick().await;
            loop {
                tokio::select! {
                    _ = stop_bg_rx.changed() => break,
                    _ = interval.tick() => {
                        d.tick_background_schedulers(daemon_now_ms()).await;
                        if let Some(ref ws_url) = relay_url_opt {
                            drain_relay_mailbox_once(ws_url, relay_tok_opt.as_deref(), &d, &st).await;
                        }
                    }
                }
            }
        })
    };

    let _ = shutdown_rx.await;

    let _ = stop_bg_tx.send(true);
    event_pump_handle.abort();
    scheduler_handle.abort();
    let _ = event_pump_handle.await;
    let _ = scheduler_handle.await;
    if let Some(h) = relay_supervisor_handle {
        let _ = h.await;
    }
    if let Some(srv) = iroh_server {
        srv.shutdown().await;
    }
    ipc_server.shutdown().await;
    dispatch.shutdown().await;
    remove_local_host_descriptor(&cfg.data_dir);
    drop(keepawake);

    Ok("cc-daemon stopped cleanly\n".to_owned())
}

async fn try_connect_relay_and_drain(
    ws_url: &str,
    auth_token: Option<&str>,
    dispatch: &Arc<ProductionHostRuntimeDispatch>,
    endpoint_state: &Arc<HostEndpointState>,
) -> Result<RelayWssHostServer, String> {
    let now_ms = daemon_now_ms();
    let stream_key = generate_ephemeral_relay_stream_key().map_err(|e| e.to_string())?;
    let srv = RelayWssHostServer::start(
        ws_url,
        auth_token,
        Arc::clone(endpoint_state),
        stream_key,
        now_ms,
        RELAY_CONNECT_TIMEOUT,
    )
    .await
    .map_err(|e| e.to_string())?;
    drain_relay_mailbox_once(ws_url, auth_token, dispatch, endpoint_state).await;
    Ok(srv)
}

async fn drain_relay_mailbox_once(
    ws_url: &str,
    auth_token: Option<&str>,
    dispatch: &Arc<ProductionHostRuntimeDispatch>,
    endpoint_state: &Arc<HostEndpointState>,
) {
    let now_ms = daemon_now_ms();
    let pulled = match host_pull_offline_mailbox_via_relay(
        ws_url,
        auth_token,
        dispatch.identity(),
        now_ms,
        RELAY_CONNECT_TIMEOUT,
    )
    .await
    {
        Ok(items) => items,
        Err(err) => {
            eprintln!("[cc-daemon] WARN: offline mailbox pull failed: {err}");
            return;
        }
    };
    if pulled.is_empty() {
        return;
    }

    let mut ack_burn_ids = Vec::new();
    let mut authorized_items = Vec::new();
    for item in pulled {
        match WireFrame::decode_wire(&item.raw_sealed_frame) {
            Ok(frame) => match dispatch.pairing().authorize_offline_command_frame(&frame).await {
                Ok(cmd) => authorized_items.push((item.cmd_id, cmd)),
                Err(cc_engine::PairingError::Db(err)) => {
                    // Transient SQLite reader error: preserve frame on Relay for next drain tick (`S-35` R2).
                    eprintln!(
                        "[cc-daemon] WARN: transient DB error authorizing offline frame {}; deferring: {err}",
                        item.cmd_id
                    );
                }
                Err(_) => {
                    // Permanent unauthorized/revoked/tampered frame: burn by outer `item.cmd_id`
                    // so it cannot poison the Host's 8 MiB quota or wedge valid siblings (`FD-6`).
                    ack_burn_ids.push(item.cmd_id);
                }
            },
            Err(_) => {
                ack_burn_ids.push(item.cmd_id);
            }
        }
    }

    if !authorized_items.is_empty() {
        match dispatch
            .drain_offline_mailbox_envelopes(authorized_items, daemon_now_ms())
            .await
        {
            Ok((drained_burn_ids, emitted)) => {
                for ev in emitted {
                    endpoint_state.push_event(ev).await;
                }
                ack_burn_ids.extend(drained_burn_ids);
            }
            Err(err) => {
                eprintln!("[cc-daemon] WARN: offline mailbox drain failed: {err}");
            }
        }
    }

    if !ack_burn_ids.is_empty()
        && let Err(err) = host_ack_burn_mailbox_via_relay(
            ws_url,
            auth_token,
            dispatch.identity(),
            &ack_burn_ids,
            RELAY_CONNECT_TIMEOUT,
        )
        .await
    {
        eprintln!("[cc-daemon] WARN: offline mailbox ACK-burn failed: {err}");
    }
}
