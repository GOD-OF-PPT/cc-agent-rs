//! Live Host Daemon Orchestration Runtime Facade (`S-35` / `UC-17` / `B-10`).
//!
//! Unifies `SqliteHostStore`, persistent `DeviceIdentity`, `HostPairingCoordinator`,
//! `HostSettingsController`, `ProjectManager`, `TaskManager`, `MinimalTaskStreamPump`,
//! and `PtySessionManager` behind a single L4 dispatch boundary with zero transport
//! coupling (`docs/roadmap-rs.md` §1.2 acyclic DAG).

use crate::burnin_telemetry::DualTrackIsolationConfig;
use crate::external_takeover::{
    list_external_sessions as engine_list_external_sessions,
    preview_external_session as engine_preview_external_session,
};
use crate::offline_guard::{CausalityVerdict, CausalityWorldSnapshot, evaluate_stale_causality};
use crate::pairing::{HostPairingCoordinator, load_or_create_host_identity};
use crate::project_manager::{ProjectCommandOutcome, ProjectManager, ProjectManagerConfig};
use crate::security_audit::{SecurityPostureAuditor, SystemDataDirPermissionInspector};
use crate::settings_service::{HostSettingsController, SettingsCommandOutcome};
use crate::stream_pump::{MinimalTaskStreamPump, StreamCommandOutcome};
use crate::task_manager::{TaskCommandOutcome, TaskManager, TaskManagerConfig};
use crate::v1_migration::{
    V1MigrationConfig, auto_bootstrap_local_v1_and_cli_data, preview_v1_project_import,
};
use crate::lease::WorktreeLeaseManager;
use cc_adapters::{
    ExternalScannerConfig, ExternalSessionScanner, HarnessAdapter, HostDoctorProber,
    MultiHarnessAdapter, PortablePtySpawner, PtySessionManager, PtySpawner,
};
use cc_crypto::{DeviceIdentity, SecretRedactor};
use cc_db::{CommitOutcome, HostMutation, HostStore, SqliteHostStore};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, DomainEvent, ErrorCode, EventEnvelope,
    ExternalSessionPreview, ExternalSessionSummary, HarnessKind, HostCapabilities,
    PtyControlFrame, V1ProjectImportPreview, WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, broadcast, mpsc};
use uuid::Uuid;

/// Same-UID local desktop auto-discovery descriptor filename (`0o600` on Unix, `S-35` / `S-37`).
pub const LOCAL_HOST_DESCRIPTOR_FILENAME: &str = "local_host.json";

/// Descriptor written by `cc-daemon run` into `<data_dir>/local_host.json` (`0o600`)
/// so a same-machine desktop Tauri client can offer 1-click Tier-0 IPC attachment (`S-37`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalHostDescriptor {
    pub host_id: String,
    pub host_alias: String,
    pub ipc_socket_path: String,
    pub host_ed25519_pub_hex: String,
    pub host_x25519_pub_hex: String,
    pub pid: u32,
    pub started_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
}

/// Configuration for initializing `HostRuntimeDispatch`.
#[derive(Debug, Clone)]
pub struct HostRuntimeConfig {
    pub host_id: String,
    pub host_alias: String,
    pub data_dir: PathBuf,
    pub ipc_socket_path: PathBuf,
    pub allow_local_bare_urls_for_testing: bool,
}

impl HostRuntimeConfig {
    pub fn default_ipc_socket(data_dir: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let _ = data_dir;
            PathBuf::from(r"\\.\pipe\cc-agent-rs")
        }
        #[cfg(not(windows))]
        {
            data_dir.join("daemon.sock")
        }
    }

    /// Validates `D2-01` dual-track isolation before any disk I/O is performed.
    pub fn verify_isolation(&self) -> Result<(), AppError> {
        let iso = DualTrackIsolationConfig {
            data_dir: self.data_dir.clone(),
            ipc_endpoint: self.ipc_socket_path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        if !iso.verify_isolation() {
            return Err(AppError::from_code(
                ErrorCode::InvalidHostSettings,
                Some(self.host_id.clone()),
                None,
            )
            .with_summary(format!(
                "D2-01 isolation violation: data_dir ({}) or ipc_socket ({}) collides with legacy .cc-agent",
                self.data_dir.display(),
                self.ipc_socket_path.display()
            )));
        }
        Ok(())
    }
}

/// Validates that an arbitrary runtime path (`data_dir`, `db_path`, `pids_dir`) does not collide
/// with legacy v1 `~/.cc-agent` (`D2-01` physical isolation).
pub fn validate_path_not_legacy_v1(
    path: &Path,
    label: &str,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    let legacy = DualTrackIsolationConfig::default().legacy_v1_dir;
    let collides_legacy_dir =
        path == legacy || path.starts_with(&legacy) || legacy.starts_with(path);
    let has_legacy_segment = path.components().any(|comp| {
        matches!(
            comp,
            std::path::Component::Normal(s) if s.to_string_lossy().eq_ignore_ascii_case(".cc-agent")
        )
    });
    if collides_legacy_dir || has_legacy_segment {
        return Err(
            AppError::from_code(ErrorCode::InvalidHostSettings, host_id.map(str::to_owned), None)
                .with_summary(format!(
                    "D2-01 isolation violation: {label} ({}) collides with legacy .cc-agent",
                    path.display()
                )),
        );
    }
    Ok(())
}

/// Atomically writes `<data_dir>/local_host.json` with `0o600` permissions on Unix (`S-35`).
pub fn write_local_host_descriptor(
    data_dir: &Path,
    descriptor: &LocalHostDescriptor,
) -> Result<PathBuf, AppError> {
    validate_path_not_legacy_v1(data_dir, "data_dir", Some(&descriptor.host_id))?;
    std::fs::create_dir_all(data_dir).map_err(|e| {
        AppError::from_code(ErrorCode::DbWriteFailed, Some(descriptor.host_id.clone()), None)
            .with_summary(format!("create data_dir failed: {e}"))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700));
    }

    struct TempCleanupGuard {
        path: PathBuf,
        armed: bool,
    }
    impl Drop for TempCleanupGuard {
        fn drop(&mut self) {
            if self.armed {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }

    let final_path = data_dir.join(LOCAL_HOST_DESCRIPTOR_FILENAME);
    let tmp_path = data_dir.join(format!(
        ".{LOCAL_HOST_DESCRIPTOR_FILENAME}.tmp-{}",
        Uuid::now_v7().simple()
    ));
    let mut cleanup = TempCleanupGuard {
        path: tmp_path.clone(),
        armed: true,
    };
    let json = serde_json::to_string_pretty(descriptor).map_err(|e| {
        AppError::from_code(ErrorCode::InternalError, Some(descriptor.host_id.clone()), None)
            .with_summary(format!("serialize local_host.json failed: {e}"))
    })?;

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|e| {
                AppError::from_code(
                    ErrorCode::DbWriteFailed,
                    Some(descriptor.host_id.clone()),
                    None,
                )
                .with_summary(format!("create temp local_host.json failed: {e}"))
            })?;
        f.write_all(json.as_bytes()).map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, Some(descriptor.host_id.clone()), None)
                .with_summary(format!("write temp local_host.json failed: {e}"))
        })?;
        f.sync_all().map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, Some(descriptor.host_id.clone()), None)
                .with_summary(format!("sync temp local_host.json failed: {e}"))
        })?;
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)
            .map_err(|e| {
                AppError::from_code(
                    ErrorCode::DbWriteFailed,
                    Some(descriptor.host_id.clone()),
                    None,
                )
                .with_summary(format!("create temp local_host.json failed: {e}"))
            })?;
        f.write_all(json.as_bytes()).map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, Some(descriptor.host_id.clone()), None)
                .with_summary(format!("write temp local_host.json failed: {e}"))
        })?;
        f.sync_all().map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, Some(descriptor.host_id.clone()), None)
                .with_summary(format!("sync temp local_host.json failed: {e}"))
        })?;
    }

    std::fs::rename(&tmp_path, &final_path).map_err(|e| {
        AppError::from_code(ErrorCode::DbWriteFailed, Some(descriptor.host_id.clone()), None)
            .with_summary(format!("rename local_host.json failed: {e}"))
    })?;
    cleanup.armed = false;
    Ok(final_path)
}

/// Reads `<data_dir>/local_host.json` if present and well-formed.
pub fn read_local_host_descriptor(data_dir: &Path) -> Option<LocalHostDescriptor> {
    let raw = std::fs::read_to_string(data_dir.join(LOCAL_HOST_DESCRIPTOR_FILENAME)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Removes `<data_dir>/local_host.json` during graceful shutdown.
pub fn remove_local_host_descriptor(data_dir: &Path) {
    let _ = std::fs::remove_file(data_dir.join(LOCAL_HOST_DESCRIPTOR_FILENAME));
}

/// Derives a deterministic 32-byte key helper for deterministic tests; live `cc-daemon run`
/// uses `generate_ephemeral_relay_stream_key` so keys rotate across boots & client revocations (`S-35`).
pub fn derive_relay_stream_session_key(identity: &DeviceIdentity) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-relay-stream-v2:");
    hasher.update(&identity.x25519_seed());
    hasher.update(&identity.ed25519_pubkey_bytes());
    *hasher.finalize().as_bytes()
}

/// Generates a fresh CSPRNG 32-byte Relay WSS broadcast stream key per connection epoch (`S-35`).
pub fn generate_ephemeral_relay_stream_key() -> Result<[u8; 32], AppError> {
    DeviceIdentity::generate()
        .map(|id| id.x25519_seed())
        .map_err(|e| e.to_app_error(None))
}

/// Canonical v2 Host capability flags advertised by `cc-daemon run`.
pub fn default_live_host_capabilities() -> HostCapabilities {
    HostCapabilities {
        protocol_major: WIRE_PROTOCOL_MAJOR,
        protocol_minor: WIRE_PROTOCOL_MINOR,
        supports_turn_rollback: true,
        supports_remote_clone: true,
        supports_rmcp_team: true,
        supports_str0m_lan: true,
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn outcome_result_seq(outcome: &StreamCommandOutcome) -> Option<u64> {
    match outcome {
        StreamCommandOutcome::TurnStarted { event_seq, .. }
        | StreamCommandOutcome::SkippedStale { event_seq, .. }
        | StreamCommandOutcome::SessionReset { event_seq, .. }
        | StreamCommandOutcome::ApprovalResolved { event_seq, .. }
        | StreamCommandOutcome::SessionTrustRevoked { event_seq }
        | StreamCommandOutcome::DiffCommentUpdated { event_seq, .. }
        | StreamCommandOutcome::DiffCommentsBatchSubmitted { event_seq, .. }
        | StreamCommandOutcome::TurnRolledBack { event_seq, .. }
        | StreamCommandOutcome::TaskDisposed { event_seq, .. }
        | StreamCommandOutcome::ExecutorSwitched { event_seq, .. }
        | StreamCommandOutcome::SafeSwitchbackCancelled { event_seq, .. }
        | StreamCommandOutcome::ExternalSessionTakenOver { event_seq, .. }
        | StreamCommandOutcome::ExternalSessionReleased { event_seq, .. }
        | StreamCommandOutcome::ExternalSessionDeltaSynced { event_seq, .. }
        | StreamCommandOutcome::GoalControlled { event_seq, .. }
        | StreamCommandOutcome::PlanDecided { event_seq, .. }
        | StreamCommandOutcome::TeamTemplateUpserted { event_seq, .. }
        | StreamCommandOutcome::TeamTemplateDeleted { event_seq, .. }
        | StreamCommandOutcome::AgentsMdSyncDecided { event_seq, .. }
        | StreamCommandOutcome::SupervisorTriggered { event_seq, .. }
        | StreamCommandOutcome::SupervisorEscalationResolved { event_seq, .. }
        | StreamCommandOutcome::DesignAssetProduced { event_seq, .. }
        | StreamCommandOutcome::DesignAssetDecided { event_seq, .. }
        | StreamCommandOutcome::CronJobUpserted { event_seq, .. }
        | StreamCommandOutcome::CronJobEnabledChanged { event_seq, .. }
        | StreamCommandOutcome::CronJobDeleted { event_seq, .. }
        | StreamCommandOutcome::CronJobTriggered { event_seq, .. }
        | StreamCommandOutcome::TaskMuteUpdated { event_seq, .. }
        | StreamCommandOutcome::TaskArchived { event_seq, .. }
        | StreamCommandOutcome::WorktreeGcExecuted { event_seq, .. }
        | StreamCommandOutcome::SecurityPostureUpdated { event_seq, .. }
        | StreamCommandOutcome::V1ProjectsImported { event_seq, .. }
        | StreamCommandOutcome::CutoverSignOffUpdated { event_seq, .. }
        | StreamCommandOutcome::LearningMutated { event_seq }
        | StreamCommandOutcome::SelfEvolutionConfigUpdated { event_seq }
        | StreamCommandOutcome::OptimizationMutated { event_seq } => Some(*event_seq),
        StreamCommandOutcome::MemoryDistillationFinished { event_seq, .. } => *event_seq,
        StreamCommandOutcome::DuplicateIgnored { result_seq } => Some(*result_seq),
        StreamCommandOutcome::Steered { .. } | StreamCommandOutcome::Interrupted { .. } => None,
    }
}

type PtyPumpKey = (String, String);
type PtyPumpEntry = (u64, tokio::task::JoinHandle<()>);
type PtyPumpMap = Arc<Mutex<HashMap<PtyPumpKey, PtyPumpEntry>>>;
type PtyInboundItem = (PtyControlFrame, mpsc::Sender<PtyControlFrame>);

static NEXT_PTY_PUMP_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Unified L4 live Host command/event/PTY/scheduler runtime facade (`S-35`).
pub struct HostRuntimeDispatch<S: HostStore + Clone, A: HarnessAdapter + 'static> {
    host_id: String,
    host_alias: String,
    data_dir: PathBuf,
    identity: DeviceIdentity,
    store: Arc<S>,
    pairing: Arc<HostPairingCoordinator<S>>,
    settings: Arc<HostSettingsController<S>>,
    projects: Arc<ProjectManager<S>>,
    tasks: Arc<TaskManager<S>>,
    pump: Arc<MinimalTaskStreamPump<S, A>>,
    pty: Arc<PtySessionManager>,
    pty_pumps: PtyPumpMap,
    pty_in_tx: mpsc::UnboundedSender<PtyInboundItem>,
    merged_tx: broadcast::Sender<EventEnvelope>,
    forwarder_handles: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

/// Concrete production daemon runtime dispatch backed by SQLite WAL and the 4-Harness router (`S-35`).
pub type ProductionHostRuntimeDispatch = HostRuntimeDispatch<SqliteHostStore, MultiHarnessAdapter>;

impl HostRuntimeDispatch<SqliteHostStore, MultiHarnessAdapter> {
    /// Opens `<data_dir>/host.db`, loads or creates `0o600` `host_identity.json`, enforces
    /// `D2-01` isolation, and wires the production 4-Harness `MultiHarnessAdapter::system_default()`.
    pub fn open_production(cfg: &HostRuntimeConfig) -> Result<Self, AppError> {
        cfg.verify_isolation()?;
        let identity = load_or_create_host_identity(&cfg.data_dir)
            .map_err(|e| e.to_app_error(Some(cfg.host_id.clone())))?;
        let db_path = cfg.data_dir.join("host.db");
        let store = SqliteHostStore::open_file(&db_path, &cfg.host_id)
            .map_err(|e| e.to_app_error(Some(cfg.host_id.clone())))?;
        let adapter = Arc::new(MultiHarnessAdapter::system_default());
        Ok(Self::new_with_components(
            cfg,
            identity,
            store,
            adapter,
            Arc::new(PortablePtySpawner::new()),
        ))
    }
}

impl<S: HostStore + Clone, A: HarnessAdapter + 'static> HostRuntimeDispatch<S, A> {
    /// Constructs a `HostRuntimeDispatch` over injectable `HostStore`, `HarnessAdapter`, and `PtySpawner`
    /// for both production and deterministic vertical TDD integration tests (`CS-08`).
    pub fn new_with_components(
        cfg: &HostRuntimeConfig,
        identity: DeviceIdentity,
        store: S,
        adapter: Arc<A>,
        pty_spawner: Arc<dyn PtySpawner>,
    ) -> Self {
        let store_arc = Arc::new(store.clone());
        let leases = Arc::new(WorktreeLeaseManager::new());

        let pairing = Arc::new(HostPairingCoordinator::new(
            cfg.host_id.clone(),
            cfg.host_alias.clone(),
            identity.clone(),
            store,
        ));

        let auditor = SecurityPostureAuditor::new(
            cfg.data_dir.clone(),
            Arc::new(SystemDataDirPermissionInspector::new()),
            Arc::new(SecretRedactor::new()),
        );
        let settings = Arc::new(
            HostSettingsController::new(
                cfg.host_id.clone(),
                Arc::clone(&store_arc),
                HostDoctorProber::system_default(),
            )
            .with_security_auditor(auditor.clone()),
        );

        let project_cfg = ProjectManagerConfig {
            allow_local_bare_urls_for_testing: cfg.allow_local_bare_urls_for_testing,
            ..Default::default()
        };
        let projects = Arc::new(ProjectManager::new(
            cfg.host_id.clone(),
            Arc::clone(&store_arc),
            project_cfg,
        ));

        let pty = Arc::new(PtySessionManager::new(cfg.host_id.clone(), pty_spawner));

        let task_cfg = TaskManagerConfig {
            managed_worktree_root: cfg.data_dir.join("worktrees"),
            ..Default::default()
        };
        let pty_for_cancel = Arc::clone(&pty);
        let tasks = Arc::new(
            TaskManager::new(
                cfg.host_id.clone(),
                Arc::clone(&store_arc),
                Arc::clone(&leases),
                task_cfg,
            )
            .with_task_cleanup_hook(Arc::new(move |task_id| {
                let _ = pty_for_cancel.close_session(task_id);
            })),
        );

        let learning_home_dir = if cfg.data_dir == crate::security_audit::default_host_data_dir() {
            #[cfg(windows)]
            let env_home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
            #[cfg(not(windows))]
            let env_home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
            env_home
                .map(PathBuf::from)
                .unwrap_or_else(|| cfg.data_dir.join("agent_home"))
        } else {
            cfg.data_dir.join("agent_home")
        };

        let pump = Arc::new(
            MinimalTaskStreamPump::new(cfg.host_id.clone(), Arc::clone(&store_arc), adapter)
                .with_leases(leases)
                .with_task_manager(Arc::clone(&tasks))
                .with_security_auditor(auditor)
                .with_learning_home_dir(learning_home_dir)
                .with_doctor_prober(Arc::new(HostDoctorProber::system_default())),
        );
        let (merged_tx, _) = broadcast::channel(1024);

        let pty_pumps: PtyPumpMap = Arc::new(Mutex::new(HashMap::new()));
        let (pty_in_tx, mut pty_in_rx) = mpsc::unbounded_channel::<PtyInboundItem>();

        let mut forwarders = Vec::new();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let pty_store = Arc::clone(&store_arc);
            let pty_data_dir = cfg.data_dir.clone();
            let pty_mgr = Arc::clone(&pty);
            let pty_pumps_ref = Arc::clone(&pty_pumps);
            forwarders.push(handle.spawn(async move {
                while let Some((frame, out_tx)) = pty_in_rx.recv().await {
                    dispatch_pty_frame_ordered(
                        pty_store.as_ref(),
                        &pty_data_dir,
                        &pty_mgr,
                        &pty_pumps_ref,
                        frame,
                        out_tx,
                    )
                    .await;
                }
            }));

            forwarders.push(spawn_controller_event_forwarder(
                &handle,
                settings.subscribe(),
                Arc::clone(&store_arc),
                merged_tx.clone(),
                "settings",
            ));
            forwarders.push(spawn_controller_event_forwarder(
                &handle,
                projects.subscribe(),
                Arc::clone(&store_arc),
                merged_tx.clone(),
                "projects",
            ));
            forwarders.push(spawn_controller_event_forwarder(
                &handle,
                tasks.subscribe(),
                Arc::clone(&store_arc),
                merged_tx.clone(),
                "tasks",
            ));
            forwarders.push(spawn_controller_event_forwarder(
                &handle,
                pump.subscribe(),
                Arc::clone(&store_arc),
                merged_tx.clone(),
                "pump",
            ));
        }

        Self {
            host_id: cfg.host_id.clone(),
            host_alias: cfg.host_alias.clone(),
            data_dir: cfg.data_dir.clone(),
            identity,
            store: store_arc,
            pairing,
            settings,
            projects,
            tasks,
            pump,
            pty,
            pty_pumps,
            pty_in_tx,
            merged_tx,
            forwarder_handles: Mutex::new(forwarders),
        }
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn host_alias(&self) -> &str {
        &self.host_alias
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    /// Runs strictly read-only startup auto-bootstrap of legacy v1 `.cc-agent` projects/configs
    /// and local CLI session workspaces/conversations into `host.db`.
    pub async fn auto_bootstrap_local_data(
        &self,
        home_dir: &Path,
        now_ms: i64,
    ) -> Result<(u32, u32), AppError> {
        let scanner = ExternalSessionScanner::new(ExternalScannerConfig::from_home_dir(home_dir));
        auto_bootstrap_local_v1_and_cli_data(
            &self.host_id,
            self.store.as_ref(),
            &scanner,
            home_dir,
            now_ms,
        )
        .await
    }

    pub fn store(&self) -> &Arc<S> {
        &self.store
    }

    pub fn pairing(&self) -> &Arc<HostPairingCoordinator<S>> {
        &self.pairing
    }

    pub fn settings(&self) -> &Arc<HostSettingsController<S>> {
        &self.settings
    }

    pub fn projects(&self) -> &Arc<ProjectManager<S>> {
        &self.projects
    }

    pub fn tasks(&self) -> &Arc<TaskManager<S>> {
        &self.tasks
    }

    pub fn pump(&self) -> &Arc<MinimalTaskStreamPump<S, A>> {
        &self.pump
    }

    pub fn pty(&self) -> &Arc<PtySessionManager> {
        &self.pty
    }

    pub async fn get_self_evolution_snapshot(
        &self,
        project_id: Option<&str>,
        active_task_id: Option<&str>,
    ) -> Result<cc_protocol::SelfEvolutionSnapshotDto, AppError> {
        self.pump
            .get_self_evolution_snapshot(project_id, active_task_id)
            .await
    }

    pub async fn list_learning_revisions(
        &self,
        item_id: &str,
    ) -> Result<Vec<cc_protocol::LearningRevisionDto>, AppError> {
        self.pump.list_learning_revisions(item_id).await
    }

    pub fn subscribe_all_events(&self) -> broadcast::Receiver<EventEnvelope> {
        self.merged_tx.subscribe()
    }

    pub fn derive_relay_stream_key(&self) -> [u8; 32] {
        derive_relay_stream_session_key(&self.identity)
    }

    /// Loads currently authorized (non-revoked) Ed25519 client public keys from `HostStore`.
    pub async fn authorized_client_pubkeys(&self) -> Result<Vec<String>, AppError> {
        let rows = self
            .store
            .list_authorized_clients()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        Ok(rows
            .into_iter()
            .filter(|c| c.revoked_at_ms.is_none())
            .map(|c| c.client_pubkey_hex)
            .collect())
    }

    /// Loads explicitly revoked Ed25519 client public keys from `HostStore` so restart preserves
    /// `is_client_explicitly_revoked` enforcement (`S-35`).
    pub async fn revoked_client_pubkeys(&self) -> Result<Vec<String>, AppError> {
        let rows = self
            .store
            .list_authorized_clients()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        Ok(rows
            .into_iter()
            .filter(|c| c.revoked_at_ms.is_some())
            .map(|c| c.client_pubkey_hex)
            .collect())
    }

    /// Loads the newest tail of monotonic `EventEnvelope`s from `HostStore` in paginated chunks
    /// `<= MAX_REPLAY_LIMIT` for transport hydration (`S-35` R2).
    pub async fn initial_event_backlog(
        &self,
        max_events: usize,
    ) -> Result<Vec<EventEnvelope>, AppError> {
        if max_events == 0 {
            return Ok(Vec::new());
        }
        let latest = self
            .store
            .latest_event_seq()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        let mut cursor = latest.saturating_sub(max_events as u64);
        let mut collected = Vec::new();
        while collected.len() < max_events {
            let remaining = max_events - collected.len();
            let page_limit = u32::try_from(remaining)
                .unwrap_or(u32::MAX)
                .min(cc_db::MAX_REPLAY_LIMIT);
            if page_limit == 0 {
                break;
            }
            let page = self
                .store
                .replay_since(cursor, page_limit)
                .await
                .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
            let count = page.len();
            if let Some(last) = page.last() {
                cursor = last.event_seq;
            }
            collected.extend(page);
            if count < page_limit as usize {
                break;
            }
        }
        Ok(collected)
    }

    /// Replays events strictly after `since_seq` (clamped to `MAX_REPLAY_LIMIT`) for broadcast lag recovery (`S-35` R2).
    pub async fn replay_events_since(
        &self,
        since_seq: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>, AppError> {
        let clamped = limit.clamp(1, cc_db::MAX_REPLAY_LIMIT);
        self.store
            .replay_since(since_seq, clamped)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))
    }

    /// Dispatches any `ClientCommandEnvelope` to its authoritative L4 engine controller and returns
    /// `(result_seq, newly_persisted_events)` for immediate transport acknowledgment & broadcast.
    pub async fn dispatch_command(
        &self,
        env: ClientCommandEnvelope,
        now_ms: i64,
    ) -> Result<(Option<u64>, Vec<EventEnvelope>), AppError> {
        let cmd_id = env.client_cmd_id;
        let before_seq = self
            .store
            .latest_event_seq()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;

        let result_seq = match &env.command {
            ClientCommand::CompletePairingHandshake {
                request,
                auto_confirm_sas,
            } => {
                if !request
                    .client_ed25519_pub_hex
                    .trim()
                    .eq_ignore_ascii_case(env.client_pubkey_hex.trim())
                {
                    return Err(AppError::from_code(
                        ErrorCode::DeviceRevoked,
                        Some(self.host_id.clone()),
                        None,
                    )
                    .with_summary("pairing request client Ed25519 pubkey does not match sender"));
                }
                let (_challenge, paired_opt) = self
                    .pairing
                    .handle_complete_pairing_handshake(
                        env.client_cmd_id,
                        request.clone(),
                        *auto_confirm_sas,
                        now_ms,
                    )
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
                paired_opt.map(|(_, seq)| seq)
            }
            ClientCommand::RevokeAuthorizedClient { client_pubkey_hex } => {
                let _severed = self
                    .pairing
                    .revoke_authorized_client(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        client_pubkey_hex,
                        now_ms,
                    )
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
                self.store
                    .find_dedup_seq(env.client_cmd_id)
                    .await
                    .ok()
                    .flatten()
            }
            ClientCommand::RevokeOfflineCommand { .. } => None,
            ClientCommand::RunHostDoctor
            | ClientCommand::UpdateHostSettings { .. }
            | ClientCommand::TightenDataDirPermissions
            | ClientCommand::ImportV1Projects { .. }
            | ClientCommand::RecordCutoverSignOff { .. } => {
                let out = self.settings.handle_command(env, now_ms).await?;
                match out {
                    SettingsCommandOutcome::DoctorUpdated { event_seq, .. }
                    | SettingsCommandOutcome::SettingsUpdated { event_seq, .. }
                    | SettingsCommandOutcome::SecurityPostureUpdated { event_seq, .. }
                    | SettingsCommandOutcome::V1ProjectsImported { event_seq, .. }
                    | SettingsCommandOutcome::CutoverSignOffUpdated { event_seq, .. } => {
                        Some(event_seq)
                    }
                    SettingsCommandOutcome::DuplicateIgnored { result_seq } => Some(result_seq),
                }
            }
            ClientCommand::RegisterProject { .. }
            | ClientCommand::CloneProject { .. }
            | ClientCommand::CancelCloneProject { .. }
            | ClientCommand::UpdateProjectSettings { .. } => {
                let out = self.projects.handle_command(env, now_ms).await?;
                match out {
                    ProjectCommandOutcome::ProjectRegistered { event_seq, .. }
                    | ProjectCommandOutcome::ProjectUpdated { event_seq, .. }
                    | ProjectCommandOutcome::CloneStarted { event_seq, .. } => Some(event_seq),
                    ProjectCommandOutcome::DuplicateIgnored { result_seq } => Some(result_seq),
                    ProjectCommandOutcome::CloneCancelled { .. } => None,
                }
            }
            ClientCommand::CreateTask { .. } | ClientCommand::CancelTask { .. } => {
                let out = self.tasks.handle_command(env, now_ms).await?;
                match out {
                    TaskCommandOutcome::TaskCreated { event_seq, .. }
                    | TaskCommandOutcome::TaskCancelled { event_seq, .. } => Some(event_seq),
                    TaskCommandOutcome::DuplicateIgnored { result_seq } => Some(result_seq),
                }
            }
            _ => {
                let out = self.pump.handle_command(env, now_ms).await?;
                outcome_result_seq(&out)
            }
        };

        let emitted: Vec<EventEnvelope> = self
            .store
            .replay_since(before_seq, 512)
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
            .into_iter()
            .filter(|e| {
                e.causality_cmd_id == Some(cmd_id)
                    || (result_seq.is_some() && Some(e.event_seq) == result_seq)
            })
            .collect();
        for ev in &emitted {
            let _ = self.merged_tx.send(ev.clone());
        }
        Ok((result_seq, emitted))
    }

    /// Enqueues a bidirectional `StreamKind::Pty` frame onto the FIFO ordered PTY worker so
    /// back-to-back `Open` -> `Input` frames never race across concurrent transport deliveries (`S-35`).
    pub fn enqueue_pty_frame(
        &self,
        frame: PtyControlFrame,
        out_tx: mpsc::Sender<PtyControlFrame>,
    ) {
        let _ = self.pty_in_tx.send((frame, out_tx));
    }

    /// Handles bidirectional `StreamKind::Pty` frames directly (sequentially) by resolving the
    /// task's Worktree/Project path and bridging `PtySessionManager` output chunks onto `out_tx`.
    pub async fn handle_pty_frame(
        &self,
        frame: PtyControlFrame,
        out_tx: mpsc::Sender<PtyControlFrame>,
    ) {
        dispatch_pty_frame_ordered(
            self.store.as_ref(),
            &self.data_dir,
            &self.pty,
            &self.pty_pumps,
            frame,
            out_tx,
        )
        .await;
    }

    /// Builds a live `CausalityWorldSnapshot` from `HostStore` for offline mailbox recovery (`FD-6`).
    pub async fn build_causality_world(&self) -> Result<CausalityWorldSnapshot, AppError> {
        CausalityWorldSnapshot::from_host_store(self.store.as_ref())
            .await
            .map_err(|e| {
                AppError::from_code(ErrorCode::InternalError, Some(self.host_id.clone()), None)
                    .with_summary(format!("hydrate causality snapshot failed: {e}"))
            })
    }

    /// Evaluates pulled Sealed Offline Mailbox `(relay_cmd_id, envelope)` pairs via Stale Causality
    /// Guard (`FD-6` §6.2), refreshing `CausalityWorldSnapshot` before each command, redacting
    /// `restored_draft` through `SecretRedactor`, and preserving `relay_cmd_id` burn lists on partial errors.
    pub async fn drain_offline_mailbox_envelopes(
        &self,
        items: Vec<(Uuid, ClientCommandEnvelope)>,
        now_ms: i64,
    ) -> Result<(Vec<Uuid>, Vec<EventEnvelope>), AppError> {
        let redactor = SecretRedactor::new();
        let mut ack_burn_cmd_ids = Vec::with_capacity(items.len());
        let mut all_emitted = Vec::new();

        for (relay_cmd_id, env) in items {
            if relay_cmd_id != env.client_cmd_id {
                // Spoofed/mismatched outer Relay mailbox cmd_id vs inner signed envelope: burn outer slot safely.
                ack_burn_cmd_ids.push(relay_cmd_id);
                continue;
            }
            let world = match self.build_causality_world().await {
                Ok(w) => w,
                Err(err) => {
                    eprintln!("[cc-engine] WARN: offline drain causality snapshot failed: {err}");
                    break;
                }
            };
            let cmd_id = env.client_cmd_id;
            match evaluate_stale_causality(&env.command, &world) {
                CausalityVerdict::Stale {
                    reason,
                    restored_draft,
                    task_id,
                } => {
                    let redacted_draft = restored_draft.map(|d| redactor.redact(&d));
                    let commit = match self
                        .store
                        .commit_idempotent(
                            cmd_id,
                            &env.client_pubkey_hex,
                            HostMutation::AppendEvent {
                                project_id: None,
                                task_id,
                                session_id: None,
                                ts_ms: now_ms,
                                event: DomainEvent::OfflineCommandSkipped {
                                    client_cmd_id: cmd_id,
                                    reason,
                                    restored_draft: redacted_draft,
                                },
                            },
                        )
                        .await
                    {
                        Ok(c) => c,
                        Err(err) => {
                            eprintln!(
                                "[cc-engine] WARN: persist OfflineCommandSkipped failed ({cmd_id}): {err}"
                            );
                            break;
                        }
                    };
                    if let CommitOutcome::Applied { envelope } = commit {
                        let ev = *envelope;
                        let _ = self.merged_tx.send(ev.clone());
                        all_emitted.push(ev);
                    }
                    ack_burn_cmd_ids.push(relay_cmd_id);
                }
                CausalityVerdict::Fresh => match self.dispatch_command(env, now_ms).await {
                    Ok((_, emitted)) => {
                        all_emitted.extend(emitted);
                        ack_burn_cmd_ids.push(relay_cmd_id);
                    }
                    Err(err)
                        if matches!(
                            err.code,
                            ErrorCode::DbWriteFailed
                                | ErrorCode::TurnSendTimeout
                                | ErrorCode::HarnessBootTimeout
                                | ErrorCode::TurnExecutionFailed
                                | ErrorCode::DaemonIpcUnreachable
                        ) =>
                    {
                        // Transient execution or DB failure: preserve in Relay mailbox for retry.
                        eprintln!(
                            "[cc-engine] WARN: deferring offline command {relay_cmd_id} due to transient error: {err}"
                        );
                    }
                    Err(_) => {
                        // Permanent domain validation/auth error: burn by outer `relay_cmd_id` so it cannot wedge the 8 MiB quota.
                        ack_burn_cmd_ids.push(relay_cmd_id);
                    }
                },
            }
        }

        Ok((ack_burn_cmd_ids, all_emitted))
    }

    /// Periodic background tick executed by `cc-daemon run` (`15 s` interval): advances due local
    /// `croner` schedules, ticks stateless supervisor watchdogs, and reaps idle detached PTYs.
    pub async fn tick_background_schedulers(&self, now_ms: i64) {
        if let Err(err) = self.pump.tick_cron_scheduler(now_ms).await {
            eprintln!("[cc-engine] WARN: cron scheduler tick failed: {err}");
        }
        if let Err(err) = self.pump.tick_supervisor_schedulers().await {
            eprintln!("[cc-engine] WARN: supervisor scheduler tick failed: {err}");
        }
        if let Err(err) = self.pump.tick_memory_distillation_schedulers(now_ms).await {
            eprintln!("[cc-engine] WARN: memory distillation scheduler tick failed: {err}");
        }
        let _ = self.pty.reap_expired_idle_sessions_at(Instant::now());
    }

    /// Aborts & awaits background forwarder tasks and closes all active PTY process trees cleanly.
    pub async fn shutdown(&self) {
        self.pty.close_all();
        let forwarders: Vec<_> = {
            let mut guard = self.forwarder_handles.lock().await;
            guard.drain(..).collect()
        };
        for h in forwarders {
            h.abort();
            let _ = h.await;
        }
        let pumps: Vec<_> = {
            let mut guard = self.pty_pumps.lock().await;
            guard.drain().map(|(_, (_, h))| h).collect()
        };
        for h in pumps {
            h.abort();
            let _ = h.await;
        }
    }
}

async fn resolve_pty_cwd_for_store<S: HostStore>(
    store: &S,
    data_dir: &Path,
    task_id: &str,
) -> PathBuf {
    if let Ok(Some(task)) = store.get_task(task_id).await {
        if let Some(wt) = task.worktree_path {
            let p = PathBuf::from(wt);
            if p.is_dir() {
                return p;
            }
        }
        if let Ok(Some(proj)) = store.get_project(&task.project_id).await {
            let p = PathBuf::from(proj.repo_path);
            if p.is_dir() {
                return p;
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| data_dir.to_path_buf())
}

async fn dispatch_pty_frame_ordered<S: HostStore>(
    store: &S,
    data_dir: &Path,
    pty: &Arc<PtySessionManager>,
    pty_pumps: &PtyPumpMap,
    frame: PtyControlFrame,
    out_tx: mpsc::Sender<PtyControlFrame>,
) {
    match frame {
        PtyControlFrame::Open {
            task_id,
            cols,
            rows,
            client_id,
        } => {
            let cid = client_id.unwrap_or_else(|| "default".to_owned());
            let key = (task_id.clone(), cid.clone());
            // Abort & await any previous forwarder for `(task_id, cid)` BEFORE attaching so
            // an exiting older forwarder can never detach the newly attached subscriber (`S-35` R2).
            let prev_handle = {
                let mut pumps = pty_pumps.lock().await;
                pumps.remove(&key).map(|(_, h)| h)
            };
            if let Some(prev) = prev_handle {
                prev.abort();
                let _ = prev.await;
            }
            let cwd = resolve_pty_cwd_for_store(store, data_dir, &task_id).await;
            match pty.attach_or_open(&task_id, &cwd, &cid, cols, rows) {
                Ok(mut attached) => {
                    if !attached.initial_replay.is_empty() {
                        let _ = out_tx.try_send(PtyControlFrame::Output {
                            task_id: task_id.clone(),
                            bytes: attached.initial_replay.clone(),
                            dropped_bytes: 0,
                            shared_client_count: attached.shared_client_count,
                            is_replay: true,
                        });
                    }
                    let my_gen = NEXT_PTY_PUMP_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let pty_ref = Arc::clone(pty);
                    let pumps_ref = Arc::clone(pty_pumps);
                    let tid_detach = task_id.clone();
                    let cid_detach = cid.clone();
                    let forward_handle = tokio::spawn(async move {
                        loop {
                            tokio::select! {
                                biased;
                                _ = out_tx.closed() => break,
                                maybe_ev = attached.rx.recv() => {
                                    let Some(ev) = maybe_ev else { break };
                                    if out_tx.send(ev).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = pty_ref.detach_client(&tid_detach, &cid_detach);
                        let mut pumps = pumps_ref.lock().await;
                        if let Some((stored_gen, _)) = pumps.get(&(tid_detach.clone(), cid_detach.clone()))
                            && *stored_gen == my_gen
                        {
                            pumps.remove(&(tid_detach, cid_detach));
                        }
                    });
                    let mut pumps = pty_pumps.lock().await;
                    pumps.insert(key, (my_gen, forward_handle));
                }
                Err(error) => {
                    let _ = out_tx.try_send(PtyControlFrame::SpawnFailed { task_id, error });
                }
            }
        }
        PtyControlFrame::Input { task_id, bytes } => {
            if let Some(tid) = task_id {
                let _ = pty.write_input(&tid, &bytes);
            }
        }
        PtyControlFrame::Resize {
            task_id,
            cols,
            rows,
        } => {
            if let Some(tid) = task_id {
                pty.resize(&tid, cols, rows);
            }
        }
        PtyControlFrame::SetPaused { task_id, paused } => {
            if let Some(tid) = task_id {
                let client_ids: Vec<String> = {
                    let pumps = pty_pumps.lock().await;
                    pumps
                        .keys()
                        .filter(|(t, _)| t == &tid)
                        .map(|(_, cid)| cid.clone())
                        .collect()
                };
                if client_ids.is_empty() {
                    let _ = pty.set_client_paused(&tid, "default", paused);
                } else {
                    for cid in client_ids {
                        let _ = pty.set_client_paused(&tid, &cid, paused);
                    }
                }
            }
        }
        PtyControlFrame::Close { task_id } => {
            if let Some(tid) = task_id {
                let _ = pty.close_session(&tid);
                let mut pumps = pty_pumps.lock().await;
                let keys: Vec<(String, String)> = pumps
                    .keys()
                    .filter(|(t, _)| t == &tid)
                    .cloned()
                    .collect();
                for k in keys {
                    if let Some((_, h)) = pumps.remove(&k) {
                        h.abort();
                    }
                }
            }
        }
        PtyControlFrame::Output { .. }
        | PtyControlFrame::Exited { .. }
        | PtyControlFrame::SpawnFailed { .. } => {}
    }
}

fn spawn_controller_event_forwarder<S: HostStore + 'static>(
    handle: &tokio::runtime::Handle,
    mut rx: broadcast::Receiver<EventEnvelope>,
    store: Arc<S>,
    merged_tx: broadcast::Sender<EventEnvelope>,
    label: &'static str,
) -> tokio::task::JoinHandle<()> {
    handle.spawn(async move {
        let mut last_seq = store.latest_event_seq().await.unwrap_or(0);
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    last_seq = last_seq.max(ev.event_seq);
                    let _ = merged_tx.send(ev);
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    eprintln!(
                        "[cc-engine] WARN: {label} event forwarder lagged by {skipped} events; catching up from seq {last_seq}"
                    );
                    loop {
                        match store.replay_since(last_seq, cc_db::MAX_REPLAY_LIMIT).await {
                            Ok(page) => {
                                let count = page.len();
                                let prev_seq = last_seq;
                                for ev in page {
                                    last_seq = last_seq.max(ev.event_seq);
                                    let _ = merged_tx.send(ev);
                                }
                                if count < cc_db::MAX_REPLAY_LIMIT as usize || last_seq == prev_seq {
                                    break;
                                }
                            }
                            Err(err) => {
                                eprintln!(
                                    "[cc-engine] WARN: {label} forwarder lag replay failed: {err}"
                                );
                                break;
                            }
                        }
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

/// Returns current wall-clock milliseconds since UNIX epoch.
pub fn daemon_now_ms() -> i64 {
    now_epoch_ms()
}

/// Read-only local desktop query: scans external CLI sessions against `<data_dir>/host.db`.
pub async fn local_query_external_sessions(
    data_dir: &Path,
    host_id: &str,
) -> Result<Vec<ExternalSessionSummary>, AppError> {
    validate_path_not_legacy_v1(data_dir, "data_dir", Some(host_id))?;
    let db_path = data_dir.join("host.db");
    let store = SqliteHostStore::open_file(&db_path, host_id)
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let scanner = ExternalSessionScanner::system_default();
    engine_list_external_sessions(&store, &scanner).await
}

/// Read-only local desktop query: builds a redacted preview of one external CLI session.
pub async fn local_query_external_preview(
    data_dir: &Path,
    host_id: &str,
    external_id: &str,
    harness: HarnessKind,
) -> Result<ExternalSessionPreview, AppError> {
    validate_path_not_legacy_v1(data_dir, "data_dir", Some(host_id))?;
    let db_path = data_dir.join("host.db");
    let store = SqliteHostStore::open_file(&db_path, host_id)
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let scanner = ExternalSessionScanner::system_default();
    engine_preview_external_session(host_id, &store, &scanner, external_id, harness).await
}

/// Read-only local desktop query: previews a legacy v1 project manifest or `.cc-agent` directory.
pub async fn local_query_v1_preview(
    data_dir: &Path,
    host_id: &str,
    manifest_path: &str,
) -> Result<V1ProjectImportPreview, AppError> {
    validate_path_not_legacy_v1(data_dir, "data_dir", Some(host_id))?;
    let db_path = data_dir.join("host.db");
    let store = SqliteHostStore::open_file(&db_path, host_id)
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    let cfg = V1MigrationConfig::default();
    preview_v1_project_import(host_id, &store, &cfg, manifest_path).await
}

/// Read-only local desktop query: probes local CLI tools, login readiness, discovered models & channels (`HF-06`).
pub async fn local_query_host_doctor(
    data_dir: &Path,
    host_id: &str,
    now_ms: i64,
) -> Result<cc_protocol::HostDoctorReport, AppError> {
    validate_path_not_legacy_v1(data_dir, "data_dir", Some(host_id))?;
    let mut report = HostDoctorProber::system_default()
        .probe_report(host_id, now_ms)
        .await
        .map_err(|e| {
            AppError::from_code(ErrorCode::HostDoctorTimeout, Some(host_id.to_owned()), None)
                .with_summary(e.to_string())
        })?;
    if !report.service_active && read_local_host_descriptor(data_dir).is_some() {
        report.service_active = true;
    }
    Ok(report)
}

/// Read-only local desktop query: inspects real Git working-tree changed files in `worktree_root` (`HF-06`).
pub fn local_query_changed_files(
    worktree_root: &Path,
) -> Result<Vec<cc_protocol::ChangedFileSummary>, AppError> {
    if !worktree_root.is_dir() {
        return Ok(Vec::new());
    }
    crate::workspace_inspector::WorkspaceInspector::new().list_changed_files(worktree_root)
}

/// Read-only local desktop query: computes unified Histogram Git diff & warmed syntax spans (`HF-06`).
pub fn local_query_diff_viewport(
    worktree_root: &Path,
    rel_path: &str,
    start_line: u32,
    count: u32,
) -> Result<cc_protocol::DiffViewport, AppError> {
    if !worktree_root.is_dir() {
        return Ok(cc_protocol::DiffViewport {
            rel_path: rel_path.to_owned(),
            start_line,
            total_lines: 0,
            lines: Vec::new(),
            old_line_numbers: Vec::new(),
            new_line_numbers: Vec::new(),
            is_binary: false,
            collapsed_by_default: false,
            highlighted_tokens_json: None,
        });
    }
    crate::workspace_inspector::WorkspaceInspector::new()
        .get_diff_viewport(worktree_root, rel_path, start_line, count)
}

/// Read-only local desktop query: `.gitignore`-aware fuzzy `@file`/`@dir` search (`HF-04`).
pub fn local_query_workspace_files(
    worktree_root: &Path,
    query: &str,
    limit: usize,
) -> Result<Vec<cc_protocol::WorkspaceFileMatch>, AppError> {
    if !worktree_root.is_dir() {
        return Ok(Vec::new());
    }
    Ok(crate::file_index::WorkspaceFileIndex::new().search(worktree_root, query, limit))
}
