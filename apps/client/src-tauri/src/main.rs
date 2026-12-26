#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! CC-AGENT-RS Tauri v2 Desktop Native Entrypoint (`cc-desktop`, `S-37` / `SR-10`).

mod commands;
mod state;

use state::{DesktopAppState, extract_cc_asset_digest, run_self_check};
use std::process::ExitCode;
use std::sync::Arc;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{Manager, WindowEvent};

fn show_and_focus_window(app: &tauri::AppHandle, label: &str) {
    if let Some(win) = app.get_webview_window(label) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn toggle_quick_approval_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("quick-approval") {
        let visible = win.is_visible().unwrap_or(false);
        if visible {
            let _ = win.hide();
        } else {
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-check") {
        return match run_self_check() {
            Ok(report) => {
                match serde_json::to_string(&report) {
                    Ok(json) => println!("{json}"),
                    Err(err) => {
                        eprintln!("cc-desktop --self-check serialize error: {err}");
                        return ExitCode::FAILURE;
                    }
                }
                if report.ok {
                    ExitCode::SUCCESS
                } else {
                    eprintln!(
                        "cc-desktop --self-check failed SR-10 RSS budget: {} B >= {} B",
                        report.idle_rss_bytes, report.rss_limit_bytes
                    );
                    ExitCode::FAILURE
                }
            }
            Err(err) => {
                eprintln!("cc-desktop --self-check error: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("cc-desktop {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let desktop_state = match DesktopAppState::open_default() {
        Ok(st) => st,
        Err(err) => {
            eprintln!("cc-desktop startup failed: {}", err.summary);
            return ExitCode::FAILURE;
        }
    };
    let asset_state = Arc::clone(&desktop_state);

    let builder = tauri::Builder::default()
        .manage(Arc::clone(&desktop_state))
        .register_uri_scheme_protocol("cc-asset", move |_ctx, request| {
            let raw_uri = request.uri().to_string();
            let digest = extract_cc_asset_digest(&raw_uri);
            match asset_state.read_cached_asset_bytes(digest) {
                Some((bytes, mime)) => tauri::http::Response::builder()
                    .status(200)
                    .header("Content-Type", mime)
                    .header("Cache-Control", "public, max-age=31536000, immutable")
                    .body(bytes)
                    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new())),
                None => tauri::http::Response::builder()
                    .status(404)
                    .header("Content-Type", "text/plain; charset=utf-8")
                    .body(b"Asset not found".to_vec())
                    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new())),
            }
        })
        .setup(move |app| {
            let state_bg = Arc::clone(&desktop_state);
            tauri::async_runtime::spawn(async move {
                state_bg.start_background_tasks().await;
            });

            let open_main = MenuItemBuilder::with_id("open-main", "打开主工作台").build(app)?;
            let quick_approval =
                MenuItemBuilder::with_id("quick-approval", "快捷审批悬浮窗").build(app)?;
            let quit_item = MenuItemBuilder::with_id("quit-app", "退出 CC-AGENT-RS").build(app)?;
            let tray_menu = MenuBuilder::new(app)
                .items(&[&open_main, &quick_approval, &quit_item])
                .build()?;

            let mut tray_builder = TrayIconBuilder::with_id("cc-main-tray")
                .tooltip("CC-AGENT-RS · 就绪")
                .menu(&tray_menu)
                .on_menu_event(|app_handle, event| match event.id().as_ref() {
                    "open-main" => show_and_focus_window(app_handle, "main"),
                    "quick-approval" => toggle_quick_approval_window(app_handle),
                    "quit-app" => app_handle.exit(0),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _ = tray_builder.build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == "quick-approval" => {
                api.prevent_close();
                let _ = window.hide();
            }
            WindowEvent::Destroyed => {
                let label = window.label().to_owned();
                let state = Arc::clone(&*window.state::<Arc<DesktopAppState>>());
                tauri::async_runtime::spawn(async move {
                    state.remove_desktop_event_sub_handle(&label).await;
                });
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::cc_subscribe_desktop_events,
            commands::cc_detect_local_daemon,
            commands::cc_attach_local_daemon,
            commands::cc_list_hosts,
            commands::cc_get_host_doctor,
            commands::cc_get_security_posture,
            commands::cc_preview_v1_project_import,
            commands::cc_get_burnin_cutover_report,
            commands::cc_get_self_evolution_snapshot,
            commands::cc_list_learning_revisions,
            commands::cc_get_optimization_console_snapshot,
            commands::cc_get_optimization_diff,
            commands::cc_get_effective_settings,
            commands::cc_get_task_detail,
            commands::cc_list_tasks,
            commands::cc_list_projects,
            commands::cc_list_quotas,
            commands::cc_list_team_templates,
            commands::cc_preflight_project_path,
            commands::cc_pick_local_directory,
            commands::cc_start_pairing_handshake,
            commands::cc_abort_pairing_handshake,
            commands::cc_list_authorized_clients,
            commands::cc_get_connection_snapshot,
            commands::cc_reconnect_host_now,
            commands::cc_probe_lan_direct,
            commands::cc_reset_local_device_cache,
            commands::cc_list_offline_queue,
            commands::cc_fetch_events_before,
            commands::cc_send_command,
            commands::cc_search_workspace_files,
            commands::cc_list_slash_commands,
            commands::cc_compute_blake3_hex,
            commands::cc_upload_asset_chunk,
            commands::cc_abort_asset_upload,
            commands::cc_list_changed_files,
            commands::cc_list_diff_comments,
            commands::cc_get_diff_viewport,
            commands::cc_resolve_asset_url,
            commands::cc_list_task_assets,
            commands::cc_list_cron_jobs,
            commands::cc_list_pending_approvals,
            commands::cc_list_unified_inbox,
            commands::cc_preview_cron_schedule,
            commands::cc_read_task_artifact,
            commands::cc_list_external_sessions,
            commands::cc_preview_external_session,
            commands::cc_search_global,
            commands::cc_sync_native_tray_badge,
            commands::cc_open_in_external_ide,
            commands::cc_open_external_url,
            commands::cc_preview_worktree_gc,
            commands::cc_open_pty,
            commands::cc_write_pty,
            commands::cc_resize_pty,
            commands::cc_pause_pty,
            commands::cc_close_pty,
        ]);

    match builder.run(tauri::generate_context!()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("cc-desktop runtime error: {err}");
            ExitCode::FAILURE
        }
    }
}
