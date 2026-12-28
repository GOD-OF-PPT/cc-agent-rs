//! Tauri v2 `#[tauri::command]` IPC & `tauri::ipc::Channel` bridge matching 1:1 with
//! `apps/client/src/bridge/live-bridge.ts` (`S-37`).

use crate::state::{
    DesktopAppState, DesktopEventPacket, LocalDaemonDescriptor, OpenPtyReply, PtyChannelPayload,
    SearchGlobalReply, SendCommandReply, UploadAssetChunkReply, UploadAssetChunkRequest,
};
use cc_protocol::{
    AppError, AuthorizedClientSummary, BurnInCutoverReport, ChangedFileSummary, ClientCommand,
    ClientForm, CronJobSummary, CronSchedulePreview, DiffCommentItem, DiffViewport,
    EffectiveSettings, EventEnvelope, ExternalSessionPreview, ExternalSessionSummary, HarnessKind,
    HostConnectionSnapshot, HostDoctorReport, HostSummary, LearningRevisionDto,
    NativeTrayBadgeState, OfflineQueueItem, OptimizationConsoleSnapshotDto,
    OptimizationDiffResultDto, PairingChallenge, PendingApprovalSummary, ProjectPathPreflight,
    ProjectSummary, QuotaSnapshotDto, SecurityPostureReport, SelfEvolutionSnapshotDto,
    SlashCommandItem, TaskAssetSummary, TaskDetail, TeamTemplateDto, UnifiedInboxItem,
    V1ProjectImportPreview, WorkspaceFileMatch, WorktreeGcCandidate,
};
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, State, WebviewWindow};

pub type DesktopState<'a> = State<'a, Arc<DesktopAppState>>;

#[tauri::command]
pub async fn cc_subscribe_desktop_events(
    window: WebviewWindow,
    state: DesktopState<'_>,
    on_event: Channel<DesktopEventPacket>,
) -> Result<(), AppError> {
    let mut rx = state.subscribe_desktop_events();
    let handle = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(pkt) => {
                    if on_event.send(pkt).is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    state
        .replace_desktop_event_sub_handle(window.label().to_owned(), handle)
        .await;
    Ok(())
}

#[tauri::command]
pub async fn cc_detect_local_daemon(
    state: DesktopState<'_>,
) -> Result<Option<LocalDaemonDescriptor>, AppError> {
    state.detect_local_daemon().await
}

#[tauri::command]
pub async fn cc_attach_local_daemon(state: DesktopState<'_>) -> Result<HostSummary, AppError> {
    state.attach_local_daemon().await
}

#[tauri::command]
pub async fn cc_list_hosts(state: DesktopState<'_>) -> Result<Vec<HostSummary>, AppError> {
    state.list_hosts().await
}

#[tauri::command]
pub async fn cc_get_host_doctor(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<HostDoctorReport, AppError> {
    state.get_host_doctor(&host_id).await
}

#[tauri::command]
pub async fn cc_get_security_posture(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<SecurityPostureReport, AppError> {
    state.get_security_posture(&host_id).await
}

#[tauri::command]
pub async fn cc_preview_v1_project_import(
    state: DesktopState<'_>,
    host_id: String,
    manifest_path: String,
) -> Result<V1ProjectImportPreview, AppError> {
    state.preview_v1_project_import(&host_id, &manifest_path).await
}

#[tauri::command]
pub async fn cc_get_burnin_cutover_report(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<BurnInCutoverReport, AppError> {
    state.get_burnin_cutover_report(&host_id).await
}

#[tauri::command]
pub async fn cc_get_self_evolution_snapshot(
    state: DesktopState<'_>,
    host_id: String,
    project_id: Option<String>,
    task_id: Option<String>,
) -> Result<SelfEvolutionSnapshotDto, AppError> {
    state
        .get_self_evolution_snapshot(&host_id, project_id.as_deref(), task_id.as_deref())
        .await
}

#[tauri::command]
pub async fn cc_list_learning_revisions(
    state: DesktopState<'_>,
    host_id: String,
    item_id: String,
) -> Result<Vec<LearningRevisionDto>, AppError> {
    state.list_learning_revisions(&host_id, &item_id).await
}

#[tauri::command]
pub async fn cc_get_optimization_console_snapshot(
    state: DesktopState<'_>,
    host_id: String,
    project_id: String,
) -> Result<OptimizationConsoleSnapshotDto, AppError> {
    state
        .get_optimization_console_snapshot(&host_id, &project_id)
        .await
}

#[tauri::command]
pub async fn cc_get_optimization_diff(
    state: DesktopState<'_>,
    host_id: String,
    run_id: String,
) -> Result<OptimizationDiffResultDto, AppError> {
    state.get_optimization_diff(&host_id, &run_id).await
}

#[tauri::command]
pub async fn cc_get_effective_settings(
    state: DesktopState<'_>,
    host_id: String,
    project_id: Option<String>,
    task_id: Option<String>,
) -> Result<EffectiveSettings, AppError> {
    let _ = (project_id, task_id);
    state.get_effective_settings(&host_id).await
}

#[tauri::command]
pub async fn cc_get_task_detail(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
) -> Result<TaskDetail, AppError> {
    state.get_task_detail(&host_id, &task_id).await
}

#[tauri::command]
pub async fn cc_list_tasks(
    state: DesktopState<'_>,
    host_id: String,
    project_id: Option<String>,
) -> Result<Vec<TaskDetail>, AppError> {
    state.list_tasks(&host_id, project_id.as_deref()).await
}

#[tauri::command]
pub async fn cc_list_projects(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<ProjectSummary>, AppError> {
    state.list_projects(&host_id).await
}

#[tauri::command]
pub async fn cc_list_quotas(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<QuotaSnapshotDto>, AppError> {
    state.list_quotas(&host_id).await
}

#[tauri::command]
pub async fn cc_list_team_templates(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<TeamTemplateDto>, AppError> {
    state.list_team_templates(&host_id).await
}

#[tauri::command]
pub async fn cc_preflight_project_path(
    state: DesktopState<'_>,
    host_id: String,
    raw_path: String,
) -> Result<ProjectPathPreflight, AppError> {
    state.preflight_project_path(&host_id, &raw_path).await
}

#[tauri::command]
pub async fn cc_pick_local_directory(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Option<String>, AppError> {
    state.pick_local_directory(&host_id).await
}

#[tauri::command]
pub async fn cc_start_pairing_handshake(
    state: DesktopState<'_>,
    code_or_uri: String,
    device_alias: String,
    client_form: ClientForm,
) -> Result<PairingChallenge, AppError> {
    state
        .start_pairing_handshake(code_or_uri, device_alias, client_form)
        .await
}

#[tauri::command]
pub async fn cc_abort_pairing_handshake(
    state: DesktopState<'_>,
    pairing_session_id: String,
) -> Result<(), AppError> {
    state.abort_pairing_handshake(&pairing_session_id).await;
    Ok(())
}

#[tauri::command]
pub async fn cc_list_authorized_clients(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<AuthorizedClientSummary>, AppError> {
    state.list_authorized_clients(&host_id).await
}

#[tauri::command]
pub async fn cc_get_connection_snapshot(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<HostConnectionSnapshot, AppError> {
    state.get_connection_snapshot(&host_id).await
}

#[tauri::command]
pub async fn cc_reconnect_host_now(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<HostConnectionSnapshot, AppError> {
    state.reconnect_host_now(&host_id).await
}

#[tauri::command]
pub async fn cc_probe_lan_direct(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<HostConnectionSnapshot, AppError> {
    state.get_connection_snapshot(&host_id).await
}

#[tauri::command]
pub async fn cc_reset_local_device_cache(state: DesktopState<'_>) -> Result<(), AppError> {
    state.reset_local_device_cache().await
}

#[tauri::command]
pub async fn cc_list_offline_queue(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<OfflineQueueItem>, AppError> {
    state.list_offline_queue(&host_id).await
}

#[tauri::command]
pub async fn cc_fetch_events_before(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    before_seq: u64,
    limit: u32,
) -> Result<Vec<EventEnvelope>, AppError> {
    state
        .fetch_events_before(&host_id, &task_id, before_seq, limit)
        .await
}

#[tauri::command]
pub async fn cc_send_command(
    state: DesktopState<'_>,
    host_id: String,
    command: ClientCommand,
    prefer_offline_mailbox: Option<bool>,
) -> Result<SendCommandReply, AppError> {
    let _ = prefer_offline_mailbox;
    state.send_command(&host_id, command).await
}

#[tauri::command]
pub async fn cc_search_workspace_files(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<WorkspaceFileMatch>, AppError> {
    Ok(state
        .search_workspace_files(&host_id, &task_id, &query, limit.unwrap_or(30))
        .await)
}

#[tauri::command]
pub async fn cc_list_slash_commands(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
) -> Result<Vec<SlashCommandItem>, AppError> {
    let _ = task_id;
    Ok(state.list_slash_commands(&host_id).await)
}

#[tauri::command]
pub async fn cc_compute_blake3_hex(data: Vec<u8>) -> Result<String, AppError> {
    Ok(blake3::hash(&data).to_hex().to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn cc_upload_asset_chunk(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    transfer_id: String,
    blake3_hex: String,
    mime: String,
    total_bytes: usize,
    chunk_index: usize,
    total_chunks: usize,
    data: Vec<u8>,
) -> Result<UploadAssetChunkReply, AppError> {
    let _ = (host_id, task_id);
    state
        .upload_asset_chunk(UploadAssetChunkRequest {
            transfer_id,
            blake3_hex,
            mime,
            total_bytes,
            chunk_index,
            total_chunks,
            data,
        })
        .await
}

#[tauri::command]
pub async fn cc_abort_asset_upload(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    transfer_id: String,
) -> Result<(), AppError> {
    let _ = (host_id, task_id);
    state.abort_asset_upload(&transfer_id).await;
    Ok(())
}

#[tauri::command]
pub async fn cc_list_changed_files(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
) -> Result<Vec<ChangedFileSummary>, AppError> {
    state.list_changed_files(&host_id, &task_id).await
}

#[tauri::command]
pub async fn cc_list_diff_comments(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
) -> Result<Vec<DiffCommentItem>, AppError> {
    state.list_diff_comments(&host_id, &task_id).await
}

#[tauri::command]
pub async fn cc_get_diff_viewport(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    rel_path: String,
    start_line: u32,
    count: u32,
) -> Result<DiffViewport, AppError> {
    state
        .get_diff_viewport(&host_id, &task_id, &rel_path, start_line, count)
        .await
}

#[tauri::command]
pub async fn cc_resolve_asset_url(
    _state: DesktopState<'_>,
    host_id: String,
    blake3_hex: String,
) -> Result<String, AppError> {
    let _ = host_id;
    let hex = blake3_hex.trim().to_ascii_lowercase();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::from_code(
            cc_protocol::ErrorCode::FrameIntegrityFailed,
            None,
            None,
        ));
    }
    #[cfg(windows)]
    {
        Ok(format!("http://cc-asset.localhost/{hex}"))
    }
    #[cfg(not(windows))]
    {
        Ok(format!("cc-asset://{hex}"))
    }
}

#[tauri::command]
pub async fn cc_list_task_assets(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
) -> Result<Vec<TaskAssetSummary>, AppError> {
    state.list_task_assets(&host_id, &task_id).await
}

#[tauri::command]
pub async fn cc_list_cron_jobs(
    state: DesktopState<'_>,
    host_id: String,
    project_id: Option<String>,
) -> Result<Vec<CronJobSummary>, AppError> {
    state.list_cron_jobs(&host_id, project_id.as_deref()).await
}

#[tauri::command]
pub async fn cc_list_pending_approvals(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<PendingApprovalSummary>, AppError> {
    state.list_pending_approvals(&host_id).await
}

#[tauri::command]
pub async fn cc_list_unified_inbox(
    state: DesktopState<'_>,
    host_id: Option<String>,
) -> Result<Vec<UnifiedInboxItem>, AppError> {
    state.list_unified_inbox(host_id.as_deref()).await
}

#[tauri::command]
pub async fn cc_preview_cron_schedule(
    state: DesktopState<'_>,
    host_id: String,
    schedule_expr: String,
) -> Result<CronSchedulePreview, AppError> {
    let _ = host_id;
    Ok(state.preview_cron_schedule(&schedule_expr))
}

#[tauri::command]
pub async fn cc_read_task_artifact(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    rel_path: String,
) -> Result<String, AppError> {
    state.read_task_artifact(&host_id, &task_id, &rel_path).await
}

#[tauri::command]
pub async fn cc_list_external_sessions(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<ExternalSessionSummary>, AppError> {
    Ok(state.list_external_sessions(&host_id).await)
}

#[tauri::command]
pub async fn cc_preview_external_session(
    state: DesktopState<'_>,
    host_id: String,
    external_id: String,
    harness: HarnessKind,
) -> Result<ExternalSessionPreview, AppError> {
    state
        .preview_external_session(&host_id, &external_id, harness)
        .await
}

#[tauri::command]
pub async fn cc_search_global(
    state: DesktopState<'_>,
    query: String,
    host_id: Option<String>,
) -> Result<SearchGlobalReply, AppError> {
    state.search_global(&query, host_id.as_deref()).await
}

#[tauri::command]
pub async fn cc_sync_native_tray_badge(
    app: AppHandle,
    desktop_state: DesktopState<'_>,
    state: NativeTrayBadgeState,
) -> Result<(), AppError> {
    let pending = state.pending_count;
    let tooltip = if state.tooltip.trim().is_empty() {
        if pending > 0 {
            format!("CC-AGENT-RS · {pending} 项待审批")
        } else {
            "CC-AGENT-RS · 就绪".to_owned()
        }
    } else {
        state.tooltip.clone()
    };
    desktop_state.record_tray_badge(state).await;
    if let Some(tray) = app.tray_by_id("cc-main-tray") {
        let _ = tray.set_tooltip(Some(&tooltip));
        #[cfg(target_os = "macos")]
        {
            let title = if pending > 0 {
                Some(format!("{pending}"))
            } else {
                Some(String::new())
            };
            let _ = tray.set_title(title);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn cc_open_in_external_ide(
    state: DesktopState<'_>,
    host_id: String,
    worktree_path: String,
    rel_path: Option<String>,
    line_no: Option<u32>,
) -> Result<(), AppError> {
    let state_arc = Arc::clone(&state);
    tokio::task::spawn_blocking(move || {
        state_arc.open_in_external_ide(&host_id, &worktree_path, rel_path.as_deref(), line_no)
    })
    .await
    .map_err(|_| AppError::from_code(cc_protocol::ErrorCode::ExternalIdeNotFound, None, None))?
}

#[tauri::command]
pub async fn cc_open_external_url(
    state: DesktopState<'_>,
    url: String,
) -> Result<(), AppError> {
    let state_arc = Arc::clone(&state);
    tokio::task::spawn_blocking(move || state_arc.open_external_url(&url))
        .await
        .map_err(|_| AppError::from_code(cc_protocol::ErrorCode::InternalError, None, None))?
}

#[tauri::command]
pub async fn cc_preview_worktree_gc(
    state: DesktopState<'_>,
    host_id: String,
) -> Result<Vec<WorktreeGcCandidate>, AppError> {
    state.preview_worktree_gc(&host_id).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn cc_open_pty(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    cols: u16,
    rows: u16,
    restart: Option<bool>,
    on_event: Channel<PtyChannelPayload>,
) -> Result<OpenPtyReply, AppError> {
    state
        .open_pty(
            &host_id,
            &task_id,
            cols,
            rows,
            restart.unwrap_or(false),
            move |payload| on_event.send(payload).is_ok(),
        )
        .await
}

#[tauri::command]
pub async fn cc_write_pty(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    session_token: String,
    bytes: Vec<u8>,
) -> Result<(), AppError> {
    let _ = (host_id, task_id);
    state.write_pty(&session_token, bytes).await
}

#[tauri::command]
pub async fn cc_resize_pty(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    session_token: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    let _ = (host_id, task_id);
    state.resize_pty(&session_token, cols, rows).await
}

#[tauri::command]
pub async fn cc_pause_pty(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    session_token: String,
    paused: bool,
) -> Result<(), AppError> {
    let _ = (host_id, task_id);
    state.pause_pty(&session_token, paused).await
}

#[tauri::command]
pub async fn cc_close_pty(
    state: DesktopState<'_>,
    host_id: String,
    task_id: String,
    session_token: String,
    terminate_process: Option<bool>,
) -> Result<(), AppError> {
    let _ = (host_id, task_id);
    state
        .close_pty(&session_token, terminate_process.unwrap_or(false))
        .await
}
