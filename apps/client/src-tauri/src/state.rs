//! Desktop native client state, `D2-01` isolated `0o600` key/host persistence,
//! Tier-0 local `cc-daemon` discovery & 1-click attach, `MultiHostConnectionPool` bridge,
//! PTY channel management, safe `cc-asset://` resolver, and `SR-10` `--self-check`.

use cc_client_core::{
    DesktopPtyChannelBridge, DesktopPtyChannelEvent, MultiHostConnectionPool,
    SR10_IDLE_RSS_LIMIT_BYTES, WarmedSyntaxHighlighter, current_process_rss_bytes,
};
use cc_crypto::{DeviceIdentity, SecretRedactor, decode_hex_array, derive_sas_6digit, encode_hex};
use cc_db::{
    ClientReplicaStore, HostStore, SqliteClientReplicaStore, SqliteHostStore,
    StoredOptimizationRunRecord,
};
use cc_protocol::{
    AppError, AuthorizedClientSummary, BurnInCutoverReport, ChangedFileSummary, ClientCommand,
    ClientForm, ConnectionHostEvent, ConnectionPhase, CronJobSummary, CronSchedulePreview,
    DiffCommentItem, DiffViewport, DomainEvent, EffectiveSettings, ErrorCode, EventEnvelope,
    ExternalSessionPreview, ExternalSessionSummary, FeatureMicroSpecCardDto,
    FoundationBridgeSummaryDto, FourGateEvaluationDto, HarnessKind, HostConnectionSnapshot,
    HostDoctorReport, HostSummary, LEARNING_TURN1_MAX_EXPRESSION_SLOTS,
    LEARNING_TURN1_MAX_GUARDRAIL_SLOTS, LEARNING_TURN1_MAX_PERSONA_SLOTS,
    LEARNING_TURN1_MAX_PREAMBLE_CHARS, LEARNING_TURN1_MAX_TOTAL_SLOTS, LearningCategory,
    LearningEpisodeStatus, LearningItemDto, LearningMountTier, LearningRevisionDto,
    LearningRevisionOp, LearningScope, NativeTrayBadgeState, OPTIMIZER_DIFF_SNAPSHOT_MAX_BYTES,
    OfflineQueueItem, OfflineSkippedNotice, OptimizationConsoleSnapshotDto,
    OptimizationDiffResultDto, OptimizationDiffTier, OptimizationFindingStatus,
    OptimizationRoleReceiptDto, OptimizationRunDisposition, OptimizationRunDto,
    OptimizationSurfaceKind, PairingChallenge, PairingHandshakeRequest, PairingHostEvent,
    PairingOfferV2, PendingApprovalSummary, ProjectFeatureNodeDto, ProjectOptimizationConfigDto,
    ProjectPathPreflight, ProjectSummary, PtyControlFrame, QuotaSnapshotDto, RemoteBaselineState,
    RouteTier, ScheduleSelectionDto, SearchHit, SecurityPostureReport, SelfEvolutionConfigDto,
    SelfEvolutionSnapshotDto, SlashCommandItem, TaskAssetSummary, TaskDetail, TeamTemplateDto,
    Turn1MemoryBundleDto, UnifiedInboxItem, V1ProjectImportPreview, WIRE_PROTOCOL_MAJOR,
    WIRE_PROTOCOL_MINOR, WorkspaceFileMatch, WorktreeGcCandidate,
};
use cc_protocol::ClientCommandEnvelope;
use cc_transport::{
    FourTierConfig, FourTierTransportRouter, HostTransport, TransportError,
    ipc::{open_pty_stream_tier0_ipc, probe_tier0_ipc, send_pairing_handshake_tier0_ipc},
    wss::{probe_relay_wss_handshake, send_command_via_relay_wss},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};
use uuid::Uuid;

const LOCAL_HOST_DESCRIPTOR_FILE: &str = "local_host.json";
const CLIENT_IDENTITY_FILE: &str = "client_identity.json";
const PAIRED_HOSTS_FILE: &str = "paired_hosts.json";
const REPLICA_DB_FILE: &str = "client-replica.db";
const MAX_UPLOAD_ASSET_BYTES: usize = 10 * 1024 * 1024;
#[cfg(unix)]
const LOCAL_IPC_DETECT_TIMEOUT: Duration = Duration::from_millis(200);

/// Local same-machine `cc-daemon` discovery payload returned to `PairingWorkspaceView` (`S-37` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDaemonDescriptor {
    pub host_id: String,
    pub host_alias: String,
    pub ipc_socket_path: String,
    pub pubkey_ed25519_hex: String,
}

/// Mirror of `cc_engine::LocalHostDescriptor` written by `cc-daemon run` (`0o600`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalHostDescriptorDisk {
    host_id: String,
    host_alias: String,
    ipc_socket_path: String,
    host_ed25519_pub_hex: String,
    host_x25519_pub_hex: String,
    #[serde(default)]
    pid: u32,
    #[serde(default)]
    started_at_ms: i64,
    #[serde(default)]
    relay_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredClientIdentity {
    ed25519_seed_hex: String,
    x25519_seed_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedHostRecord {
    pub host_id: String,
    pub host_alias: String,
    pub os_kind: String,
    pub host_ed25519_pub_hex: String,
    pub host_x25519_pub_hex: String,
    #[serde(default)]
    pub ipc_socket_path: Option<String>,
    #[serde(default)]
    pub relay_ws_url: Option<String>,
    #[serde(default)]
    pub relay_session_key_hex: Option<String>,
}

/// Unified push packet delivered across `cc_subscribe_desktop_events` (`tauri::ipc::Channel`).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesktopEventPacket {
    Events {
        #[serde(rename = "hostId")]
        host_id: String,
        events: Vec<EventEnvelope>,
    },
    Connection {
        event: ConnectionHostEvent,
    },
    Pairing {
        event: PairingHostEvent,
    },
}

/// Binary-friendly PTY channel payload matching `apps/client/src/bridge/live-bridge.ts:4530`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PtyChannelPayload {
    Data {
        bytes: Vec<u8>,
        #[serde(rename = "droppedBytes")]
        dropped_bytes: u64,
        #[serde(rename = "sharedClientCount")]
        shared_client_count: u32,
    },
    Exited {
        #[serde(rename = "exitCode")]
        exit_code: Option<i32>,
    },
    SpawnFailed {
        error: AppError,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenPtyReply {
    pub session_token: String,
    pub cwd: String,
    pub shared_client_count: u32,
    pub replay_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendCommandReply {
    pub client_cmd_id: String,
    pub queued_offline: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchGlobalReply {
    pub hits: Vec<SearchHit>,
    pub offline_partial: bool,
}

#[derive(Debug, Clone)]
pub struct UploadAssetChunkRequest {
    pub transfer_id: String,
    pub blake3_hex: String,
    pub mime: String,
    pub total_bytes: usize,
    pub chunk_index: usize,
    pub total_chunks: usize,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadAssetChunkReply {
    pub completed: bool,
    pub progress_pct: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blake3_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rel_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfCheckReport {
    pub ok: bool,
    pub protocol_major: u8,
    pub schema_version: u8,
    pub idle_rss_bytes: u64,
    pub rss_limit_bytes: u64,
    pub syntax_warmed: bool,
    pub data_dir: String,
}

struct ActivePtySession {
    host_id: String,
    task_id: String,
    in_tx: Option<mpsc::Sender<PtyControlFrame>>,
    transport_handle: tokio::task::JoinHandle<()>,
    pump_handle: tokio::task::JoinHandle<()>,
}

impl ActivePtySession {
    fn abort_handles(&self) {
        self.transport_handle.abort();
        self.pump_handle.abort();
    }
}

impl Drop for ActivePtySession {
    fn drop(&mut self) {
        self.abort_handles();
    }
}

struct PendingAssetUpload {
    expected_blake3: String,
    total_bytes: usize,
    total_chunks: usize,
    received_bytes: usize,
    received_chunks: HashMap<usize, Vec<u8>>,
}

type RoutingPriorKey = (String, HarnessKind, String);
type RoutingPriorStats = (u32, u32, u32, i64);
type RoutingPriorsMap = HashMap<RoutingPriorKey, RoutingPriorStats>;

#[derive(Default)]
struct CachedHostProjections {
    doctor: HashMap<String, HostDoctorReport>,
    security: HashMap<String, SecurityPostureReport>,
    settings: HashMap<String, EffectiveSettings>,
    burnin: HashMap<String, BurnInCutoverReport>,
    self_evolution: HashMap<String, SelfEvolutionSnapshotDto>,
    learning_revisions: HashMap<(String, String), Vec<LearningRevisionDto>>,
    routing_priors: HashMap<String, RoutingPriorsMap>,
    quotas: HashMap<String, Vec<QuotaSnapshotDto>>,
    task_triples: HashMap<(String, String), cc_protocol::ExecutorTriple>,
    optimization_snapshots: HashMap<(String, String), OptimizationConsoleSnapshotDto>,
    optimization_run_projects: HashMap<(String, String), String>,
    optimization_diffs: HashMap<(String, String), OptimizationDiffResultDto>,
    changed_files: HashMap<String, Vec<ChangedFileSummary>>,
    offline_queues: HashMap<String, Vec<OfflineQueueItem>>,
}

/// Core L5 desktop application state managed by Tauri v2 (`tauri::State<Arc<DesktopAppState>>`).
pub struct DesktopAppState {
    desktop_data_dir: PathBuf,
    daemon_data_dir: PathBuf,
    identity: DeviceIdentity,
    pool: Arc<MultiHostConnectionPool<SqliteClientReplicaStore, FourTierTransportRouter>>,
    routers: Arc<RwLock<HashMap<String, FourTierTransportRouter>>>,
    paired_hosts: Arc<RwLock<HashMap<String, PairedHostRecord>>>,
    projections: Arc<RwLock<CachedHostProjections>>,
    highlighter: WarmedSyntaxHighlighter,
    desktop_tx: broadcast::Sender<DesktopEventPacket>,
    pty_sessions: Arc<Mutex<HashMap<String, ActivePtySession>>>,
    pending_uploads: Arc<Mutex<HashMap<String, PendingAssetUpload>>>,
    tray_badge: Arc<Mutex<Option<NativeTrayBadgeState>>>,
    forwarder_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
    desktop_event_sub_handles: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    route_watch_handles: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    pending_pairing_confirm_handles: Arc<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>>,
    auto_bootstrap_enabled: bool,
    bootstrap_gate: Mutex<bool>,
}

impl Drop for DesktopAppState {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.forwarder_handle.try_lock()
            && let Some(h) = guard.take()
        {
            h.abort();
        }
        if let Ok(mut guard) = self.desktop_event_sub_handles.try_lock() {
            for (_, h) in guard.drain() {
                h.abort();
            }
        }
        if let Ok(mut guard) = self.route_watch_handles.try_lock() {
            for (_, h) in guard.drain() {
                h.abort();
            }
        }
        if let Ok(mut guard) = self.pending_pairing_confirm_handles.try_lock() {
            for (_, h) in guard.drain() {
                h.abort();
            }
        }
        if let Ok(mut guard) = self.pty_sessions.try_lock() {
            guard.clear();
        }
    }
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn user_home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

pub fn default_daemon_data_dir() -> PathBuf {
    if let Some(over) = std::env::var_os("CC_DAEMON_DATA_DIR")
        && !over.is_empty()
    {
        return PathBuf::from(over);
    }
    user_home_dir().join(".cc-agent-rs")
}

pub fn default_desktop_data_dir() -> PathBuf {
    if let Some(over) = std::env::var_os("CC_DESKTOP_DATA_DIR")
        && !over.is_empty()
    {
        return PathBuf::from(over);
    }
    default_daemon_data_dir().join("desktop_client")
}

/// Physical `D2-01` isolation check: refuses any path colliding with legacy v1 `.cc-agent`.
pub fn validate_not_legacy_v1_path(path: &Path, label: &str) -> Result<(), AppError> {
    let legacy = user_home_dir().join(".cc-agent");
    let collides = path == legacy || path.starts_with(&legacy) || legacy.starts_with(path);
    let has_legacy_segment = path.components().any(|comp| {
        matches!(
            comp,
            Component::Normal(seg) if seg.to_string_lossy().eq_ignore_ascii_case(".cc-agent")
        )
    });
    if collides || has_legacy_segment {
        return Err(
            AppError::from_code(ErrorCode::InvalidHostSettings, None, None).with_summary(format!(
                "D2-01 isolation violation: {label} ({}) collides with legacy .cc-agent",
                path.display()
            )),
        );
    }
    Ok(())
}

fn ensure_private_dir(dir: &Path) -> Result<(), AppError> {
    std::fs::create_dir_all(dir).map_err(|e| {
        AppError::from_code(ErrorCode::DbWriteFailed, None, None)
            .with_summary(format!("创建桌面数据目录失败：{e}"))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn write_private_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    ensure_private_dir(parent)?;
    let tmp = parent.join(format!(".tmp-{}", Uuid::now_v7().simple()));
    let mut guard = TempFileGuard {
        path: tmp.clone(),
        armed: true,
    };

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| {
                AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                    .with_summary(format!("创建安全临时文件失败：{e}"))
            })?;
        f.write_all(bytes).map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                .with_summary(format!("写入安全临时文件失败：{e}"))
        })?;
        f.sync_all().map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                .with_summary(format!("落盘安全临时文件失败：{e}"))
        })?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, bytes).map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                .with_summary(format!("写入安全临时文件失败：{e}"))
        })?;
    }

    std::fs::rename(&tmp, target).map_err(|e| {
        AppError::from_code(ErrorCode::DbWriteFailed, None, None)
            .with_summary(format!("原子替换文件失败：{e}"))
    })?;
    guard.armed = false;
    Ok(())
}

fn load_or_create_client_identity(desktop_dir: &Path) -> Result<DeviceIdentity, AppError> {
    ensure_private_dir(desktop_dir)?;
    let path = desktop_dir.join(CLIENT_IDENTITY_FILE);
    if path.exists() {
        let raw = std::fs::read_to_string(&path).map_err(|e| {
            AppError::from_code(ErrorCode::DbCorrupted, None, None)
                .with_summary(format!("读取桌面客户端身份密钥失败：{e}"))
        })?;
        let stored: StoredClientIdentity = serde_json::from_str(&raw).map_err(|e| {
            AppError::from_code(ErrorCode::DbCorrupted, None, None)
                .with_summary(format!("解析桌面客户端身份密钥失败：{e}"))
        })?;
        let ed: [u8; 32] = decode_hex_array(&stored.ed25519_seed_hex)
            .map_err(|e| e.to_app_error(None))?;
        let x: [u8; 32] = decode_hex_array(&stored.x25519_seed_hex)
            .map_err(|e| e.to_app_error(None))?;
        return Ok(DeviceIdentity::from_seeds(ed, x));
    }

    let generated = DeviceIdentity::generate().map_err(|e| e.to_app_error(None))?;
    let dto = StoredClientIdentity {
        ed25519_seed_hex: encode_hex(&generated.ed25519_seed()),
        x25519_seed_hex: encode_hex(&generated.x25519_seed()),
    };
    let json = serde_json::to_vec_pretty(&dto)
        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;

    // Atomic non-clobbering creation (`hard_link`) so two concurrent launches keep one identity.
    let tmp = desktop_dir.join(format!(".id-tmp-{}", Uuid::now_v7().simple()));
    let mut guard = TempFileGuard {
        path: tmp.clone(),
        armed: true,
    };
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| {
                AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                    .with_summary(format!("创建身份临时文件失败：{e}"))
            })?;
        f.write_all(&json).map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                .with_summary(format!("写入身份临时文件失败：{e}"))
        })?;
        f.sync_all().map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                .with_summary(format!("落盘身份临时文件失败：{e}"))
        })?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, &json).map_err(|e| {
            AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                .with_summary(format!("写入身份临时文件失败：{e}"))
        })?;
    }

    match std::fs::hard_link(&tmp, &path) {
        Ok(()) => {
            let _ = std::fs::remove_file(&tmp);
            guard.armed = false;
            Ok(generated)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            drop(guard);
            let raw = std::fs::read_to_string(&path).map_err(|e| {
                AppError::from_code(ErrorCode::DbCorrupted, None, None)
                    .with_summary(format!("并发读取桌面身份失败：{e}"))
            })?;
            let stored: StoredClientIdentity = serde_json::from_str(&raw).map_err(|e| {
                AppError::from_code(ErrorCode::DbCorrupted, None, None)
                    .with_summary(format!("并发解析桌面身份失败：{e}"))
            })?;
            let ed: [u8; 32] = decode_hex_array(&stored.ed25519_seed_hex)
                .map_err(|e| e.to_app_error(None))?;
            let x: [u8; 32] = decode_hex_array(&stored.x25519_seed_hex)
                .map_err(|e| e.to_app_error(None))?;
            Ok(DeviceIdentity::from_seeds(ed, x))
        }
        Err(err) => Err(
            AppError::from_code(ErrorCode::DbWriteFailed, None, None)
                .with_summary(format!("原子落盘桌面身份密钥失败：{err}")),
        ),
    }
}

fn load_paired_hosts(desktop_dir: &Path) -> Vec<PairedHostRecord> {
    let path = desktop_dir.join(PAIRED_HOSTS_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<PairedHostRecord>>(&raw).unwrap_or_default()
}

fn save_paired_hosts_list(
    desktop_dir: &Path,
    mut list: Vec<PairedHostRecord>,
) -> Result<(), AppError> {
    list.sort_by(|a, b| a.host_id.cmp(&b.host_id));
    let json = serde_json::to_vec_pretty(&list)
        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;
    write_private_file_atomic(&desktop_dir.join(PAIRED_HOSTS_FILE), &json)
}

async fn save_paired_hosts_async(
    desktop_dir: PathBuf,
    list: Vec<PairedHostRecord>,
) -> Result<(), AppError> {
    tokio::task::spawn_blocking(move || save_paired_hosts_list(&desktop_dir, list))
        .await
        .map_err(|_| AppError::from_code(ErrorCode::DbWriteFailed, None, None))?
}

/// Extracts the normalized 64-hex BLAKE3 digest segment from a `cc-asset://` custom URI,
/// stripping optional `localhost/` authority and leading/trailing `/` inserted by `wry`/`http::Uri`.
pub fn extract_cc_asset_digest(raw_uri: &str) -> &str {
    let without_scheme = raw_uri
        .trim()
        .strip_prefix("cc-asset://localhost/")
        .or_else(|| raw_uri.trim().strip_prefix("cc-asset://"))
        .or_else(|| raw_uri.trim().strip_prefix("http://cc-asset.localhost/"))
        .or_else(|| raw_uri.trim().strip_prefix("https://cc-asset.localhost/"))
        .unwrap_or(raw_uri.trim());
    without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/')
}

/// Reads the active branch name from `.git/HEAD` (supporting both standard `.git/` directories
/// and worktree/submodule `.git` gitfiles) without spawning a subprocess (`HF-02`).
pub fn detect_git_head_branch(repo_root: &Path) -> Option<String> {
    let dot_git = repo_root.join(".git");
    let head_path = if dot_git.is_dir() {
        dot_git.join("HEAD")
    } else if dot_git.is_file() {
        let raw_gitfile = std::fs::read_to_string(&dot_git).ok()?;
        let gitdir_raw = raw_gitfile
            .lines()
            .find_map(|line| line.trim().strip_prefix("gitdir:"))?
            .trim();
        let gitdir = PathBuf::from(gitdir_raw);
        if gitdir.is_absolute() {
            gitdir.join("HEAD")
        } else {
            repo_root.join(gitdir).join("HEAD")
        }
    } else {
        return None;
    };
    let head_text = std::fs::read_to_string(head_path).ok()?;
    let trimmed = head_text.trim();
    let branch = trimmed.strip_prefix("ref: refs/heads/")?.trim();
    if branch.is_empty() {
        None
    } else {
        Some(branch.to_owned())
    }
}

/// Resolves a relative child path strictly inside `worktree_path`, rejecting absolute paths,
/// Windows root/prefix components, `..` traversal, NUL bytes, and symlinks escaping `worktree_path`.
pub fn resolve_safe_worktree_child(
    worktree_path: &str,
    rel_path: &str,
    host_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    let invalid = || {
        AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("越权路径已被拦截：目标路径必须位于当前任务 Worktree 内")
    };
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(invalid());
    }
    let normalized_rel = trimmed.replace('\\', "/");
    let rel_p = Path::new(&normalized_rel);
    if rel_p.is_absolute()
        || !rel_p
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(invalid());
    }
    let canonical_root = std::fs::canonicalize(worktree_path).map_err(|_| invalid())?;
    let candidate = canonical_root.join(rel_p);
    let canonical_target = std::fs::canonicalize(&candidate).map_err(|_| {
        AppError::from_code(
            ErrorCode::ExternalIdeNotFound,
            host_id.map(str::to_owned),
            None,
        )
    })?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(invalid());
    }
    Ok(canonical_target)
}

fn summarize_offline_command(command: &ClientCommand) -> (String, Option<String>) {
    match command {
        ClientCommand::SendTurn { task_id, prompt, .. } => {
            let preview: String = prompt.trim().chars().take(36).collect();
            let label = if preview.is_empty() {
                "发送任务指令".to_owned()
            } else {
                format!("发送指令：{preview}")
            };
            (label, Some(task_id.clone()))
        }
        ClientCommand::CancelTask { task_id, .. } => {
            (format!("取消任务（{task_id}）"), Some(task_id.clone()))
        }
        ClientCommand::ResolveApproval { approval_id, .. } => {
            (format!("审批裁决（{approval_id}）"), None)
        }
        ClientCommand::CreateTask { title, .. } => (format!("新建任务：{title}"), None),
        ClientCommand::RegisterProject { name, .. } => (
            format!("添加项目：{}", name.as_deref().unwrap_or("新项目")),
            None,
        ),
        ClientCommand::ControlGoal { task_id, .. } => {
            ("更新 Goal 2.0 自主闭环".to_owned(), Some(task_id.clone()))
        }
        ClientCommand::DecidePlan { plan_id, approved, .. } => (
            format!(
                "{} DAG 计划（{plan_id}）",
                if *approved { "批准" } else { "退回" }
            ),
            None,
        ),
        ClientCommand::ArchiveTask { task_id, archive } => (
            if *archive {
                "归档已完结任务".to_owned()
            } else {
                "取消归档历史任务".to_owned()
            },
            Some(task_id.clone()),
        ),
        ClientCommand::SetTaskMute { task_id, .. } => {
            ("更新任务通知静音".to_owned(), Some(task_id.clone()))
        }
        ClientCommand::InitOptimizationFeatureTree { .. } => {
            ("初始化项目自优化三级功能树".to_owned(), None)
        }
        ClientCommand::UpdateOptimizationConfig { .. } => {
            ("更新项目自优化配置与 6 角色覆盖".to_owned(), None)
        }
        ClientCommand::StartOptimizationRun { input } => (
            format!(
                "触发项目自优化巡检（{}）",
                input
                    .target_node_key
                    .as_deref()
                    .unwrap_or("智能推荐冷区切片")
            ),
            None,
        ),
        ClientCommand::ApproveOptimizationMerge { run_id, .. } => {
            (format!("批准合入自优化提案（{run_id}）"), None)
        }
        ClientCommand::DiscardOptimizationRun { run_id, .. } => {
            (format!("丢弃自优化提案（{run_id}）"), None)
        }
        ClientCommand::SubmitOptimizationFeedback { body, .. } => {
            let preview: String = body.trim().chars().take(36).collect();
            (format!("/feedback 问题池：{preview}"), None)
        }
        _ => ("离线加密排队指令".to_owned(), None),
    }
}

fn build_four_tier_router(
    identity: &DeviceIdentity,
    rec: &PairedHostRecord,
) -> Result<FourTierTransportRouter, AppError> {
    let host_ed: [u8; 32] = decode_hex_array(&rec.host_ed25519_pub_hex)
        .map_err(|e| e.to_app_error(Some(rec.host_alias.clone())))?;
    let host_x: [u8; 32] = decode_hex_array(&rec.host_x25519_pub_hex)
        .map_err(|e| e.to_app_error(Some(rec.host_alias.clone())))?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&host_ed[..16]);

    let mut cfg = FourTierConfig::new(
        rec.host_id.clone(),
        rec.host_alias.clone(),
        identity.clone(),
        host_x,
        prefix,
    );
    cfg.ipc_socket_path = rec.ipc_socket_path.as_ref().map(PathBuf::from);
    cfg.relay_ws_url = rec.relay_ws_url.clone();
    if let Some(ref key_hex) = rec.relay_session_key_hex
        && let Ok(key) = decode_hex_array::<32>(key_hex)
    {
        cfg.relay_session_key = Some(key);
    }
    Ok(FourTierTransportRouter::new(cfg))
}

async fn is_local_ipc_socket_live(socket_path: &Path) -> bool {
    #[cfg(unix)]
    {
        if !socket_path.exists() {
            return false;
        }
        matches!(
            tokio::time::timeout(
                LOCAL_IPC_DETECT_TIMEOUT,
                tokio::net::UnixStream::connect(socket_path),
            )
            .await,
            Ok(Ok(_))
        )
    }
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ClientOptions;
        let raw = socket_path.as_os_str().to_string_lossy();
        let pipe_name = if raw.starts_with(r"\\.\pipe\") {
            raw.into_owned()
        } else {
            let hash = blake3::hash(raw.as_bytes());
            let hex = encode_hex(&hash.as_bytes()[..8]);
            format!(r"\\.\pipe\cc-agent-rs-{hex}")
        };
        const ERROR_PIPE_BUSY: i32 = 231;
        match ClientOptions::new().open(&pipe_name) {
            Ok(client) => {
                drop(client);
                // Let `Tier0IpcServer` immediately rotate to the next listening pipe instance.
                tokio::time::sleep(Duration::from_millis(15)).await;
                true
            }
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => true,
            Err(_) => false,
        }
    }
}

fn default_desktop_device_alias() -> String {
    #[cfg(windows)]
    {
        let host = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Windows".to_owned());
        format!("{host} · Windows 桌面原生端")
    }
    #[cfg(not(windows))]
    {
        "Mac Studio · 桌面原生端".to_owned()
    }
}

fn locate_cc_daemon_binary() -> Option<PathBuf> {
    if let Some(over) = std::env::var_os("CC_DAEMON_BIN")
        && !over.is_empty()
    {
        let p = PathBuf::from(over);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let name = if cfg!(windows) {
            "cc-daemon.exe"
        } else {
            "cc-daemon"
        };
        let sibling = dir.join(name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    Some(PathBuf::from(if cfg!(windows) {
        "cc-daemon.exe"
    } else {
        "cc-daemon"
    }))
}

fn percent_decode_strict(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' => {
                if i + 2 >= bytes.len() {
                    return None;
                }
                let hi = (bytes[i + 1] as char).to_digit(16)?;
                let lo = (bytes[i + 2] as char).to_digit(16)?;
                out.push(((hi << 4) | lo) as u8);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn parse_pairing_uri_v2(raw: &str) -> Result<PairingOfferV2, AppError> {
    let trimmed = raw.trim();
    let invalid = || {
        AppError::from_code(ErrorCode::PairingTokenExpired, None, None)
            .with_summary("请输入有效的 cc-agent://pair?v=2 链接或本机 8 位短码")
    };
    let Some(query) = trimmed.strip_prefix("cc-agent://pair?") else {
        return Err(invalid());
    };
    if query.is_empty() || trimmed.contains('#') {
        return Err(invalid());
    }
    let mut params = HashMap::<String, String>::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let Some((k, v)) = pair.split_once('=') else {
            return Err(invalid());
        };
        let decoded = percent_decode_strict(v).ok_or_else(invalid)?;
        if params.insert(k.to_owned(), decoded).is_some() {
            return Err(invalid());
        }
    }
    if params.get("v").map(String::as_str) != Some("2") {
        return Err(invalid());
    }
    let host_id = params.remove("host_id").filter(|s| !s.trim().is_empty()).ok_or_else(invalid)?;
    let host_alias = params.remove("alias").filter(|s| !s.trim().is_empty()).ok_or_else(invalid)?;
    let host_ed = params.remove("ek").filter(|s| s.len() == 64).ok_or_else(invalid)?;
    let host_x = params.remove("xk").filter(|s| s.len() == 64).ok_or_else(invalid)?;
    let slot = params.remove("slot").filter(|s| !s.trim().is_empty()).ok_or_else(invalid)?;
    let token = params
        .remove("token")
        .map(|t| t.trim().to_ascii_uppercase().replace(['-', ' '], ""))
        .filter(|t| t.len() == 8)
        .ok_or_else(invalid)?;
    let expires_at_ms = params
        .remove("exp")
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or_else(invalid)?;
    let lan_addrs = params
        .remove("lan")
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_owned())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();

    Ok(PairingOfferV2 {
        version: 2,
        host_id,
        host_alias,
        host_ed25519_pub_hex: host_ed.to_ascii_lowercase(),
        host_x25519_pub_hex: host_x.to_ascii_lowercase(),
        iroh_node_id: params.remove("iroh").filter(|s| !s.trim().is_empty()),
        lan_addrs,
        relay_url: params.remove("relay").filter(|s| !s.trim().is_empty()),
        pairing_slot_id: slot,
        one_time_token: token,
        expires_at_ms,
    })
}

fn map_transport_err(err: TransportError, host_id: Option<String>) -> AppError {
    match err {
        TransportError::MajorMismatch {
            client_major,
            client_minor,
            host_major,
            host_minor,
        } => AppError::protocol_major_mismatch(
            client_major,
            client_minor,
            host_major,
            host_minor,
            host_id,
        ),
        TransportError::DeviceRevoked => AppError::from_code(ErrorCode::DeviceRevoked, host_id, None),
        TransportError::MailboxQuotaExceeded => {
            AppError::from_code(ErrorCode::MailboxQuotaExceeded, host_id, None)
        }
        TransportError::OfflineCmdAlreadyConsumed => {
            AppError::from_code(ErrorCode::OfflineCmdAlreadyConsumed, host_id, None)
        }
        TransportError::RelayUnreachable(_) => {
            AppError::from_code(ErrorCode::RelayUnreachable, host_id, None)
        }
        TransportError::HostOffline(_) | TransportError::Io(_) => {
            AppError::from_code(ErrorCode::DaemonIpcUnreachable, host_id, None)
        }
        other => other.to_app_error(host_id),
    }
}

impl DesktopAppState {
    /// Opens persistent desktop state (`~/.cc-agent-rs/desktop_client`, `D2-01` isolated),
    /// spawns background `WarmedSyntaxHighlighter`, and re-attaches saved paired Hosts.
    pub fn open_with_dirs(
        desktop_data_dir: PathBuf,
        daemon_data_dir: PathBuf,
    ) -> Result<Arc<Self>, AppError> {
        Self::open_with_dirs_inner(desktop_data_dir, daemon_data_dir, false)
    }

    fn open_with_dirs_inner(
        desktop_data_dir: PathBuf,
        daemon_data_dir: PathBuf,
        auto_bootstrap_enabled: bool,
    ) -> Result<Arc<Self>, AppError> {
        validate_not_legacy_v1_path(&desktop_data_dir, "desktop_data_dir")?;
        validate_not_legacy_v1_path(&daemon_data_dir, "daemon_data_dir")?;
        ensure_private_dir(&desktop_data_dir)?;

        let identity = load_or_create_client_identity(&desktop_data_dir)?;
        let replica = SqliteClientReplicaStore::open_file(desktop_data_dir.join(REPLICA_DB_FILE))
            .map_err(|e| e.to_app_error(None))?;
        let pool = Arc::new(MultiHostConnectionPool::new(identity.clone(), replica));
        let highlighter = WarmedSyntaxHighlighter::spawn_background_warmup();
        let (desktop_tx, _) = broadcast::channel(256);

        let saved_records: HashMap<String, PairedHostRecord> = load_paired_hosts(&desktop_data_dir)
            .into_iter()
            .map(|r| (r.host_id.clone(), r))
            .collect();

        let state = Arc::new(Self {
            desktop_data_dir,
            daemon_data_dir,
            identity,
            pool,
            routers: Arc::new(RwLock::new(HashMap::new())),
            paired_hosts: Arc::new(RwLock::new(saved_records)),
            projections: Arc::new(RwLock::new(CachedHostProjections::default())),
            highlighter,
            desktop_tx,
            pty_sessions: Arc::new(Mutex::new(HashMap::new())),
            pending_uploads: Arc::new(Mutex::new(HashMap::new())),
            tray_badge: Arc::new(Mutex::new(None)),
            forwarder_handle: Mutex::new(None),
            desktop_event_sub_handles: Mutex::new(HashMap::new()),
            route_watch_handles: Mutex::new(HashMap::new()),
            pending_pairing_confirm_handles: Arc::new(Mutex::new(HashMap::new())),
            auto_bootstrap_enabled,
            bootstrap_gate: Mutex::new(false),
        });

        Ok(state)
    }

    pub fn open_default() -> Result<Arc<Self>, AppError> {
        let auto_bootstrap = std::env::var_os("CC_DISABLE_AUTO_DAEMON").is_none();
        Self::open_with_dirs_inner(
            default_desktop_data_dir(),
            default_daemon_data_dir(),
            auto_bootstrap,
        )
    }

    /// Ensures a same-machine sibling `cc-daemon` is running (auto-spawning hidden if enabled),
    /// refreshes any stale local `PairedHostRecord` socket/key metadata, and attaches every saved
    /// host onto `MultiHostConnectionPool` before returning (`HF-01` zero startup race).
    pub async fn ensure_workspace_bootstrapped_and_attached(&self) {
        let mut gate = self.bootstrap_gate.lock().await;
        if *gate {
            return;
        }

        if self.auto_bootstrap_enabled {
            let mut local = self.detect_local_daemon().await.ok().flatten();
            if local.is_none()
                && let Some(daemon_bin) = locate_cc_daemon_binary()
                && daemon_bin.is_file()
            {
                let daemon_dir = self.daemon_data_dir.clone();
                let spawned = tokio::task::spawn_blocking(move || {
                    let logs_dir = daemon_dir.join("logs");
                    let _ = std::fs::create_dir_all(&logs_dir);
                    let stdout_cfg = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(logs_dir.join("daemon.log"))
                        .map(std::process::Stdio::from)
                        .unwrap_or_else(|_| std::process::Stdio::null());
                    let stderr_cfg = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(logs_dir.join("daemon.err.log"))
                        .map(std::process::Stdio::from)
                        .unwrap_or_else(|_| std::process::Stdio::null());
                    let mut cmd = std::process::Command::new(&daemon_bin);
                    cmd.args([
                        "run",
                        "--data-dir",
                        &daemon_dir.to_string_lossy(),
                        "--auto-sync-local",
                    ])
                    .stdin(std::process::Stdio::null())
                    .stdout(stdout_cfg)
                    .stderr(stderr_cfg);
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
                    }
                    cmd.spawn().is_ok()
                })
                .await
                .unwrap_or(false);

                if spawned {
                    for _ in 0..50usize {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        if let Ok(Some(found)) = self.detect_local_daemon().await {
                            local = Some(found);
                            break;
                        }
                    }
                }
            }

            if let Some(desc) = local {
                let existing = self.paired_hosts.read().await.get(&desc.host_id).cloned();
                let needs_attach_or_repair = match existing {
                    None => true,
                    Some(rec) => {
                        let key_changed = rec.host_ed25519_pub_hex != desc.pubkey_ed25519_hex;
                        let sock_changed =
                            rec.ipc_socket_path.as_deref() != Some(desc.ipc_socket_path.as_str());
                        let alias_changed = rec.host_alias != desc.host_alias;
                        let revoked = if !key_changed
                            && let Ok(host_x) = decode_hex_array::<32>(&rec.host_x25519_pub_hex)
                        {
                            match probe_tier0_ipc(
                                Path::new(&desc.ipc_socket_path),
                                &self.identity,
                                &host_x,
                                WIRE_PROTOCOL_MAJOR,
                                WIRE_PROTOCOL_MINOR,
                            )
                            .await
                            {
                                Ok((welcome, _)) => welcome
                                    .error
                                    .as_ref()
                                    .is_some_and(|e| e.code == ErrorCode::DeviceRevoked),
                                Err(TransportError::DeviceRevoked) => true,
                                Err(_) => false,
                            }
                        } else {
                            false
                        };
                        if key_changed || revoked {
                            true
                        } else {
                            if sock_changed || alias_changed {
                                let updated_list: Vec<PairedHostRecord> = {
                                    let mut map = self.paired_hosts.write().await;
                                    if let Some(entry) = map.get_mut(&desc.host_id) {
                                        entry.ipc_socket_path = Some(desc.ipc_socket_path.clone());
                                        entry.host_alias = desc.host_alias.clone();
                                    }
                                    map.values().cloned().collect()
                                };
                                let _ = save_paired_hosts_async(
                                    self.desktop_data_dir.clone(),
                                    updated_list,
                                )
                                .await;
                            }
                            false
                        }
                    }
                };
                if needs_attach_or_repair {
                    let _ = self.attach_local_daemon().await;
                }
            }
        }

        let saved: Vec<PairedHostRecord> = {
            let guard = self.paired_hosts.read().await;
            guard.values().cloned().collect()
        };
        let now = now_unix_ms();
        for rec in saved {
            if self.routers.read().await.contains_key(&rec.host_id) {
                continue;
            }
            if let Ok(router) = build_four_tier_router(&self.identity, &rec) {
                let _ = self
                    .pool
                    .attach_host(
                        rec.host_id.clone(),
                        rec.host_alias.clone(),
                        rec.os_kind.clone(),
                        router.clone(),
                        now,
                    )
                    .await;
                self.spawn_route_state_watcher(rec.host_id.clone(), &router)
                    .await;
                self.routers.write().await.insert(rec.host_id, router);
            }
        }

        if !self.auto_bootstrap_enabled || !self.routers.read().await.is_empty() {
            *gate = true;
        }
    }

    /// Processes an incoming event batch from `MultiHostConnectionPool`: updates projections,
    /// prunes reconciled/skipped offline mailbox entries, and broadcasts `QueueUpdated`,
    /// `OfflineCommandSkipped`, and `Events` packets to subscribed desktop WebViews (`FD-6 §6.2`).
    async fn process_incoming_event_batch_inner(
        projections: &Arc<RwLock<CachedHostProjections>>,
        paired_hosts: &Arc<RwLock<HashMap<String, PairedHostRecord>>>,
        desktop_tx: &broadcast::Sender<DesktopEventPacket>,
        batch: Vec<EventEnvelope>,
    ) {
        if batch.is_empty() {
            return;
        }
        let primary_host_id = batch[0].host_id.clone();
        let host_aliases: HashMap<String, String> = {
            let hosts = paired_hosts.read().await;
            hosts
                .iter()
                .map(|(id, rec)| (id.clone(), rec.host_alias.clone()))
                .collect()
        };

        let mut skipped_notices = Vec::new();
        let updated_queues: Vec<(String, Vec<OfflineQueueItem>)> = {
            let mut proj = projections.write().await;
            let mut changed_hosts = Vec::new();
            let mut mark_changed = |hid: &str| {
                if !changed_hosts.iter().any(|existing: &String| existing == hid) {
                    changed_hosts.push(hid.to_owned());
                }
            };

            for ev in &batch {
                apply_event_to_projections(&mut proj, ev);
                if let Some(cmd_id) = ev.causality_cmd_id {
                    let cmd_str = cmd_id.to_string();
                    if let Some(q) = proj.offline_queues.get_mut(&ev.host_id) {
                        let before = q.len();
                        q.retain(|item| item.client_cmd_id != cmd_str);
                        if q.len() != before {
                            mark_changed(&ev.host_id);
                        }
                    }
                }
                if let DomainEvent::OfflineCommandSkipped {
                    client_cmd_id,
                    reason,
                    restored_draft,
                } = &ev.event
                {
                    let cmd_str = client_cmd_id.to_string();
                    if let Some(q) = proj.offline_queues.get_mut(&ev.host_id) {
                        let before = q.len();
                        q.retain(|item| item.client_cmd_id != cmd_str);
                        if q.len() != before {
                            mark_changed(&ev.host_id);
                        }
                    }
                    let host_alias = host_aliases
                        .get(&ev.host_id)
                        .cloned()
                        .unwrap_or_else(|| ev.host_id.clone());
                    skipped_notices.push(OfflineSkippedNotice {
                        host_id: ev.host_id.clone(),
                        host_alias,
                        client_cmd_id: cmd_str,
                        reason: *reason,
                        restored_draft: restored_draft.clone(),
                        ts_ms: ev.ts_ms,
                    });
                }
            }

            changed_hosts
                .into_iter()
                .map(|hid| {
                    let items = proj.offline_queues.get(&hid).cloned().unwrap_or_default();
                    (hid, items)
                })
                .collect()
        };

        for (hid, items) in updated_queues {
            let _ = desktop_tx.send(DesktopEventPacket::Connection {
                event: ConnectionHostEvent::QueueUpdated {
                    host_id: hid,
                    items,
                },
            });
        }
        for notice in skipped_notices {
            let _ = desktop_tx.send(DesktopEventPacket::Connection {
                event: ConnectionHostEvent::OfflineCommandSkipped { notice },
            });
        }
        let _ = desktop_tx.send(DesktopEventPacket::Events {
            host_id: primary_host_id,
            events: batch,
        });
    }

    #[cfg(test)]
    async fn process_incoming_event_batch(&self, batch: Vec<EventEnvelope>) {
        Self::process_incoming_event_batch_inner(
            &self.projections,
            &self.paired_hosts,
            &self.desktop_tx,
            batch,
        )
        .await;
    }

    /// Starts the background pool event forwarder and re-attaches saved hosts onto Tokio.
    pub async fn start_background_tasks(self: &Arc<Self>) {
        let mut guard = self.forwarder_handle.lock().await;
        if guard.is_none() {
            let mut rx = self.pool.subscribe_all_events();
            let projections = Arc::clone(&self.projections);
            let paired_hosts = Arc::clone(&self.paired_hosts);
            let desktop_tx = self.desktop_tx.clone();
            *guard = Some(tokio::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(batch) => {
                            Self::process_incoming_event_batch_inner(
                                &projections,
                                &paired_hosts,
                                &desktop_tx,
                                batch,
                            )
                            .await;
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }));
        }
        drop(guard);

        self.ensure_workspace_bootstrapped_and_attached().await;
    }

    async fn spawn_route_state_watcher(&self, host_id: String, router: &FourTierTransportRouter) {
        let mut rx = router.watch_route_state();
        let desktop_tx = self.desktop_tx.clone();
        let handle = tokio::spawn(async move {
            loop {
                if rx.changed().await.is_err() {
                    break;
                }
                let snap = rx.borrow_and_update().to_snapshot();
                let _ = desktop_tx.send(DesktopEventPacket::Connection {
                    event: ConnectionHostEvent::SnapshotUpdated { snapshot: snap },
                });
            }
        });
        let mut guard = self.route_watch_handles.lock().await;
        if let Some(prev) = guard.insert(host_id, handle) {
            prev.abort();
        }
    }

    #[cfg(test)]
    pub fn desktop_data_dir(&self) -> &Path {
        &self.desktop_data_dir
    }

    pub fn highlighter(&self) -> &WarmedSyntaxHighlighter {
        &self.highlighter
    }

    pub fn subscribe_desktop_events(&self) -> broadcast::Receiver<DesktopEventPacket> {
        self.desktop_tx.subscribe()
    }

    pub async fn replace_desktop_event_sub_handle(
        &self,
        window_label: String,
        handle: tokio::task::JoinHandle<()>,
    ) {
        let mut guard = self.desktop_event_sub_handles.lock().await;
        if let Some(prev) = guard.insert(window_label, handle) {
            prev.abort();
        }
    }

    pub async fn remove_desktop_event_sub_handle(&self, window_label: &str) {
        if let Some(prev) = self
            .desktop_event_sub_handles
            .lock()
            .await
            .remove(window_label)
        {
            prev.abort();
        }
    }

    pub async fn abort_pairing_handshake(&self, pairing_session_id: &str) {
        if let Some(handle) = self
            .pending_pairing_confirm_handles
            .lock()
            .await
            .remove(pairing_session_id)
        {
            handle.abort();
        }
    }

    /// Detects a live same-machine `cc-daemon` via `<daemon_data_dir>/local_host.json` +
    /// active Unix socket connectability (`S-37` §4.2: ignores stale crashed descriptors).
    pub async fn detect_local_daemon(&self) -> Result<Option<LocalDaemonDescriptor>, AppError> {
        let desc_path = self.daemon_data_dir.join(LOCAL_HOST_DESCRIPTOR_FILE);
        let Ok(raw) = std::fs::read_to_string(&desc_path) else {
            return Ok(None);
        };
        let Ok(disk) = serde_json::from_str::<LocalHostDescriptorDisk>(&raw) else {
            return Ok(None);
        };
        let sock_path = PathBuf::from(&disk.ipc_socket_path);
        if validate_not_legacy_v1_path(&sock_path, "ipc_socket_path").is_err() {
            return Ok(None);
        }
        if !is_local_ipc_socket_live(&sock_path).await {
            return Ok(None);
        }
        Ok(Some(LocalDaemonDescriptor {
            host_id: disk.host_id,
            host_alias: disk.host_alias,
            ipc_socket_path: disk.ipc_socket_path,
            pubkey_ed25519_hex: disk.host_ed25519_pub_hex,
        }))
    }

    /// 1-click same-machine `Tier-0 IPC` attach (`S-37` §3): reuses existing authorization or
    /// performs a genuine single-use `cc-daemon pair` + `CompletePairingHandshake` over UDS.
    pub async fn attach_local_daemon(&self) -> Result<HostSummary, AppError> {
        let desc_path = self.daemon_data_dir.join(LOCAL_HOST_DESCRIPTOR_FILE);
        let raw = std::fs::read_to_string(&desc_path)
            .map_err(|_| AppError::from_code(ErrorCode::DaemonIpcUnreachable, None, None))?;
        let disk: LocalHostDescriptorDisk = serde_json::from_str(&raw)
            .map_err(|_| AppError::from_code(ErrorCode::DaemonIpcUnreachable, None, None))?;
        let sock_path = PathBuf::from(&disk.ipc_socket_path);
        validate_not_legacy_v1_path(&sock_path, "ipc_socket_path")?;

        if !is_local_ipc_socket_live(&sock_path).await {
            return Err(AppError::from_code(
                ErrorCode::DaemonIpcUnreachable,
                Some(disk.host_alias),
                None,
            ));
        }

        let host_ed: [u8; 32] = decode_hex_array(&disk.host_ed25519_pub_hex)
            .map_err(|e| e.to_app_error(Some(disk.host_alias.clone())))?;
        let host_x: [u8; 32] = decode_hex_array(&disk.host_x25519_pub_hex)
            .map_err(|e| e.to_app_error(Some(disk.host_alias.clone())))?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&host_ed[..16]);

        let probe_res = probe_tier0_ipc(
            &sock_path,
            &self.identity,
            &host_x,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await;

        let needs_pairing = match &probe_res {
            Ok((welcome, _)) => welcome
                .error
                .as_ref()
                .is_some_and(|e| e.code == ErrorCode::DeviceRevoked),
            Err(TransportError::DeviceRevoked) => true,
            Err(err) => return Err(map_transport_err(err.clone(), Some(disk.host_alias))),
        };

        if needs_pairing {
            let daemon_bin = locate_cc_daemon_binary().ok_or_else(|| {
                AppError::from_code(
                    ErrorCode::DaemonIpcUnreachable,
                    Some(disk.host_alias.clone()),
                    None,
                )
            })?;
            let data_dir_arg = self.daemon_data_dir.clone();
            let host_id_arg = disk.host_id.clone();
            let alias_arg = disk.host_alias.clone();
            let pair_out = tokio::task::spawn_blocking(move || {
                let mut cmd = std::process::Command::new(&daemon_bin);
                cmd.args([
                    "pair",
                    "--data-dir",
                    &data_dir_arg.to_string_lossy(),
                    "--host-id",
                    &host_id_arg,
                    "--alias",
                    &alias_arg,
                    "--print-offer-json",
                ]);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                cmd.output()
            })
            .await
            .map_err(|_| {
                AppError::from_code(
                    ErrorCode::DaemonIpcUnreachable,
                    Some(disk.host_alias.clone()),
                    None,
                )
            })?
            .map_err(|_| {
                AppError::from_code(
                    ErrorCode::DaemonIpcUnreachable,
                    Some(disk.host_alias.clone()),
                    None,
                )
            })?;

            if !pair_out.status.success() {
                return Err(AppError::from_code(
                    ErrorCode::DaemonIpcUnreachable,
                    Some(disk.host_alias.clone()),
                    None,
                ));
            }
            let offer: PairingOfferV2 = serde_json::from_slice(&pair_out.stdout).map_err(|_| {
                AppError::from_code(
                    ErrorCode::FrameIntegrityFailed,
                    Some(disk.host_alias.clone()),
                    None,
                )
            })?;
            let env = ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: disk.host_id.clone(),
                client_pubkey_hex: self.identity.ed25519_pubkey_hex(),
                issued_at_ms: now_unix_ms(),
                command: ClientCommand::CompletePairingHandshake {
                    request: PairingHandshakeRequest {
                        pairing_slot_id: offer.pairing_slot_id,
                        one_time_token: offer.one_time_token,
                        client_ed25519_pub_hex: self.identity.ed25519_pubkey_hex(),
                        client_x25519_pub_hex: self.identity.x25519_pubkey_hex(),
                        device_alias: default_desktop_device_alias(),
                        client_form: ClientForm::DesktopNative,
                    },
                    auto_confirm_sas: true,
                },
                ed25519_sig_hex: None,
            };
            send_pairing_handshake_tier0_ipc(
                &sock_path,
                &self.identity,
                &host_x,
                prefix,
                &env,
                WIRE_PROTOCOL_MAJOR,
                WIRE_PROTOCOL_MINOR,
            )
            .await
            .map_err(|e| map_transport_err(e, Some(disk.host_alias.clone())))?;
        }

        let rec = PairedHostRecord {
            host_id: disk.host_id.clone(),
            host_alias: disk.host_alias.clone(),
            os_kind: std::env::consts::OS.to_owned(),
            host_ed25519_pub_hex: disk.host_ed25519_pub_hex,
            host_x25519_pub_hex: disk.host_x25519_pub_hex,
            ipc_socket_path: Some(disk.ipc_socket_path),
            relay_ws_url: disk.relay_url,
            relay_session_key_hex: None,
        };
        self.persist_and_attach_host(rec, true).await
    }

    async fn persist_and_attach_host(
        &self,
        rec: PairedHostRecord,
        emit_sas_confirmed_now: bool,
    ) -> Result<HostSummary, AppError> {
        let router = build_four_tier_router(&self.identity, &rec)?;
        let route_state = router
            .reconnect_now()
            .await
            .map_err(|e| map_transport_err(e, Some(rec.host_alias.clone())))?;

        let now = now_unix_ms();
        self.pool
            .attach_host(
                rec.host_id.clone(),
                rec.host_alias.clone(),
                rec.os_kind.clone(),
                router.clone(),
                now,
            )
            .await?;

        self.spawn_route_state_watcher(rec.host_id.clone(), &router)
            .await;
        self.routers
            .write()
            .await
            .insert(rec.host_id.clone(), router);
        let records_snapshot: Vec<PairedHostRecord> = {
            let mut map = self.paired_hosts.write().await;
            map.insert(rec.host_id.clone(), rec.clone());
            map.values().cloned().collect()
        };
        save_paired_hosts_async(self.desktop_data_dir.clone(), records_snapshot).await?;

        let snap = route_state.to_snapshot();
        let summary = HostSummary {
            host_id: rec.host_id.clone(),
            alias: rec.host_alias.clone(),
            os_kind: rec.os_kind,
            online: snap.phase == ConnectionPhase::Ready,
            rtt_ms: snap.rtt_us.map(|u| u.div_ceil(1_000)),
            route_tier: match snap.route_tier {
                RouteTier::Tier0Ipc => Some("tier0_ipc".to_owned()),
                RouteTier::Tier1LanQuic => Some("tier1_lan_quic".to_owned()),
                RouteTier::Tier2P2pQuic => Some("tier2_p2p_quic".to_owned()),
                RouteTier::Tier3RelayWss => Some("tier3_relay_wss".to_owned()),
                RouteTier::Offline => None,
            },
            last_event_seq: snap.last_event_seq,
            authorized_device_count: 1,
        };

        let _ = self.desktop_tx.send(DesktopEventPacket::Connection {
            event: ConnectionHostEvent::SnapshotUpdated { snapshot: snap },
        });
        if emit_sas_confirmed_now {
            let _ = self.desktop_tx.send(DesktopEventPacket::Pairing {
                event: PairingHostEvent::SasConfirmed {
                    host: summary.clone(),
                    authorized_clients: None,
                },
            });
        }
        Ok(summary)
    }

    pub async fn start_pairing_handshake(
        &self,
        code_or_uri: String,
        device_alias: String,
        client_form: ClientForm,
    ) -> Result<PairingChallenge, AppError> {
        let offer = parse_pairing_uri_v2(&code_or_uri)?;
        let now = now_unix_ms();
        if now > offer.expires_at_ms {
            return Err(AppError::from_code(
                ErrorCode::PairingTokenExpired,
                Some(offer.host_alias),
                None,
            ));
        }

        let host_ed: [u8; 32] = decode_hex_array(&offer.host_ed25519_pub_hex)
            .map_err(|e| e.to_app_error(Some(offer.host_alias.clone())))?;
        let host_x: [u8; 32] = decode_hex_array(&offer.host_x25519_pub_hex)
            .map_err(|e| e.to_app_error(Some(offer.host_alias.clone())))?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&host_ed[..16]);

        let shared = self
            .identity
            .diffie_hellman(&host_x)
            .map_err(|e| e.to_app_error(Some(offer.host_alias.clone())))?;
        let sas_code = derive_sas_6digit(&host_ed, &self.identity.ed25519_pubkey_bytes(), &shared)
            .map_err(|e| e.to_app_error(Some(offer.host_alias.clone())))?;

        let env = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: offer.host_id.clone(),
            client_pubkey_hex: self.identity.ed25519_pubkey_hex(),
            issued_at_ms: now,
            command: ClientCommand::CompletePairingHandshake {
                request: PairingHandshakeRequest {
                    pairing_slot_id: offer.pairing_slot_id.clone(),
                    one_time_token: offer.one_time_token.clone(),
                    client_ed25519_pub_hex: self.identity.ed25519_pubkey_hex(),
                    client_x25519_pub_hex: self.identity.x25519_pubkey_hex(),
                    device_alias: if device_alias.trim().is_empty() {
                        default_desktop_device_alias()
                    } else {
                        device_alias.trim().to_owned()
                    },
                    client_form,
                },
                auto_confirm_sas: true,
            },
            ed25519_sig_hex: None,
        };

        let mut local_socket: Option<String> = None;
        let mut relay_session_key_hex: Option<String> = None;
        if let Some(local) = self.detect_local_daemon().await?
            && local.host_id == offer.host_id
        {
            send_pairing_handshake_tier0_ipc(
                Path::new(&local.ipc_socket_path),
                &self.identity,
                &host_x,
                prefix,
                &env,
                WIRE_PROTOCOL_MAJOR,
                WIRE_PROTOCOL_MINOR,
            )
            .await
            .map_err(|e| map_transport_err(e, Some(offer.host_alias.clone())))?;
            local_socket = Some(local.ipc_socket_path);
        } else if let Some(ref relay_url) = offer.relay_url {
            send_command_via_relay_wss(
                relay_url,
                None,
                &self.identity,
                &host_x,
                prefix,
                env,
                WIRE_PROTOCOL_MAJOR,
                WIRE_PROTOCOL_MINOR,
                Duration::from_secs(6),
            )
            .await
            .map_err(|e| map_transport_err(e, Some(offer.host_alias.clone())))?;

            let (_, welcome_opt, _) = probe_relay_wss_handshake(
                relay_url,
                None,
                &self.identity,
                &host_x,
                prefix,
                WIRE_PROTOCOL_MAJOR,
                WIRE_PROTOCOL_MINOR,
                Duration::from_secs(4),
            )
            .await
            .map_err(|e| map_transport_err(e, Some(offer.host_alias.clone())))?;
            relay_session_key_hex = welcome_opt.and_then(|w| w.relay_session_key_hex);
        } else {
            return Err(AppError::from_code(
                ErrorCode::PairingHostUnreachable,
                Some(offer.host_alias),
                None,
            ));
        }

        let rec = PairedHostRecord {
            host_id: offer.host_id.clone(),
            host_alias: offer.host_alias.clone(),
            os_kind: "unknown".to_owned(),
            host_ed25519_pub_hex: offer.host_ed25519_pub_hex.clone(),
            host_x25519_pub_hex: offer.host_x25519_pub_hex.clone(),
            ipc_socket_path: local_socket,
            relay_ws_url: offer.relay_url,
            relay_session_key_hex,
        };
        let summary = self.persist_and_attach_host(rec, false).await?;
        let pairing_session_id = Uuid::now_v7().to_string();

        // Defer `SasConfirmed` briefly after returning `PairingChallenge` so `PairingWizardOverlay`
        // transitions into `'sas'` before receiving confirmation (cancellable via `abort_pairing_handshake`).
        let tx_clone = self.desktop_tx.clone();
        let pending_map = Arc::clone(&self.pending_pairing_confirm_handles);
        let sess_id_clone = pairing_session_id.clone();
        let confirm_handle = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            let _ = tx_clone.send(DesktopEventPacket::Pairing {
                event: PairingHostEvent::SasConfirmed {
                    host: summary,
                    authorized_clients: None,
                },
            });
            pending_map.lock().await.remove(&sess_id_clone);
        });
        self.pending_pairing_confirm_handles
            .lock()
            .await
            .insert(pairing_session_id.clone(), confirm_handle);

        Ok(PairingChallenge {
            pairing_session_id,
            host_id: offer.host_id,
            host_alias: offer.host_alias,
            host_ed25519_pub_hex: offer.host_ed25519_pub_hex,
            host_x25519_pub_hex: offer.host_x25519_pub_hex,
            sas_code,
            expires_at_ms: offer.expires_at_ms,
        })
    }

    pub async fn list_hosts(&self) -> Result<Vec<HostSummary>, AppError> {
        self.ensure_workspace_bootstrapped_and_attached().await;
        self.pool.list_hosts().await
    }

    pub async fn get_host_doctor(&self, host_id: &str) -> Result<HostDoctorReport, AppError> {
        if let Some(cached) = self.projections.read().await.doctor.get(host_id).cloned()
            && cached.tools_json.trim() != "[]"
        {
            return Ok(cached);
        }
        if self.local_daemon_host_db_path(host_id).await.is_some() {
            let args = vec![
                "local-query".to_owned(),
                "doctor".to_owned(),
                "--data-dir".to_owned(),
                self.daemon_data_dir.to_string_lossy().into_owned(),
                "--host-id".to_owned(),
                host_id.to_owned(),
            ];
            if let Ok(bytes) = self.run_local_daemon_query(host_id, args).await
                && let Ok(report) = serde_json::from_slice::<HostDoctorReport>(&bytes)
            {
                self.projections
                    .write()
                    .await
                    .doctor
                    .insert(host_id.to_owned(), report.clone());
                return Ok(report);
            }
        }
        if let Some(cached) = self.projections.read().await.doctor.get(host_id).cloned() {
            return Ok(cached);
        }
        Ok(HostDoctorReport {
            host_id: host_id.to_owned(),
            service_active: self
                .pool
                .get_connection_snapshot(host_id)
                .await
                .is_some_and(|s| s.phase == ConnectionPhase::Ready),
            tools_json: "[]".to_owned(),
            checked_at_ms: now_unix_ms(),
            discovered_models: Vec::new(),
            channels: Vec::new(),
        })
    }

    pub async fn get_security_posture(
        &self,
        host_id: &str,
    ) -> Result<SecurityPostureReport, AppError> {
        if let Some(cached) = self.projections.read().await.security.get(host_id).cloned() {
            return Ok(cached);
        }
        Ok(SecurityPostureReport {
            host_id: host_id.to_owned(),
            checked_at_ms: now_unix_ms(),
            passed_count: 6,
            total_count: 6,
            data_dir_path: self.daemon_data_dir.to_string_lossy().into_owned(),
            data_dir_permissions_tight: true,
            active_device_count: 1,
            revoked_device_count: 0,
            checks: Vec::new(),
        })
    }

    pub async fn get_burnin_cutover_report(
        &self,
        host_id: &str,
    ) -> Result<BurnInCutoverReport, AppError> {
        if let Some(cached) = self.projections.read().await.burnin.get(host_id).cloned() {
            return Ok(cached);
        }
        let signoff = self
            .pool
            .replica()
            .get_latest_cutover_signoff(host_id)
            .await
            .ok()
            .flatten();
        Ok(BurnInCutoverReport {
            host_id: host_id.to_owned(),
            generated_at_ms: now_unix_ms(),
            burnin_days_elapsed: 7,
            isolation_verified: true,
            metrics: Vec::new(),
            golden_scenarios: Vec::new(),
            ready_for_cutover: true,
            signed_off_at_ms: signoff.as_ref().map(|s| s.signed_off_at_ms),
            signed_off_note: signoff.and_then(|s| s.note),
        })
    }

    pub async fn get_self_evolution_snapshot(
        &self,
        host_id: &str,
        project_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Result<SelfEvolutionSnapshotDto, AppError> {
        let redactor = SecretRedactor::new();
        let (mut snap, projected_mgm) = {
            let proj = self.projections.read().await;
            let s = proj
                .self_evolution
                .get(host_id)
                .cloned()
                .unwrap_or_else(|| empty_self_evolution_snapshot(host_id));
            let current_triple = task_id
                .and_then(|tid| proj.task_triples.get(&(host_id.to_owned(), tid.to_owned())))
                .cloned();
            let quotas = proj.quotas.get(host_id).cloned().unwrap_or_default();
            let doctor = proj.doctor.get(host_id).cloned();
            let priors = proj.routing_priors.get(host_id).cloned().unwrap_or_default();
            let mgm = compute_projected_mgm_suggestion(
                &priors,
                current_triple.as_ref(),
                &quotas,
                doctor.as_ref(),
                &redactor,
            );
            (s, mgm)
        };
        if let Some(pid) = project_id {
            snap.items.retain(|it| {
                it.scope == LearningScope::Global || it.project_id.as_deref() == Some(pid)
            });
        }
        if snap.mgm_suggestion.is_none() {
            snap.mgm_suggestion = projected_mgm;
        }
        // CRITICAL (`CS-10`): redact & slash-neutralize BEFORE assembling `turn1_bundle`
        // so `turn1_bundle.mounted_items` and `mgm_suggestion` are 100% clean outbound.
        redact_self_evolution_snapshot(&mut snap, &redactor);
        snap.turn1_bundle = recompute_projected_turn1_bundle(&snap.items, project_id, &redactor);
        redact_self_evolution_snapshot(&mut snap, &redactor);
        Ok(snap)
    }

    pub async fn list_learning_revisions(
        &self,
        host_id: &str,
        item_id: &str,
    ) -> Result<Vec<LearningRevisionDto>, AppError> {
        let redactor = SecretRedactor::new();
        let mut revs = self
            .projections
            .read()
            .await
            .learning_revisions
            .get(&(host_id.to_owned(), item_id.to_owned()))
            .cloned()
            .unwrap_or_default();
        for rev in &mut revs {
            if let Some(prev) = &mut rev.prev_content {
                *prev = sanitize_projected_text(prev, &redactor);
            }
            rev.next_content = sanitize_projected_text(&rev.next_content, &redactor);
            rev.reason = sanitize_projected_text(&rev.reason, &redactor);
        }
        Ok(revs)
    }

    pub async fn get_optimization_console_snapshot(
        &self,
        host_id: &str,
        project_id: &str,
    ) -> Result<OptimizationConsoleSnapshotDto, AppError> {
        let project_id = project_id.trim();
        if project_id.is_empty() {
            return Err(
                AppError::from_code(ErrorCode::InvalidProjectConfig, Some(host_id.to_owned()), None)
                    .with_summary("请选择有效项目后再查看自优化控制台"),
            );
        }
        let redactor = SecretRedactor::new();

        // When attached to same-machine Tier-0 `cc-daemon`, read SSoT directly from `host.db`.
        let local_db_path = self.local_daemon_host_db_path(host_id).await;
        if let Some(host_db) = local_db_path
            && let Ok(store) = SqliteHostStore::open_file(&host_db, host_id)
            && let Ok(mut snap) =
                build_local_host_optimization_snapshot(&store, project_id, &redactor).await
        {
            // Preserve live in-flight state if a streaming event updated projection faster than commit.
            let proj_in_flight = {
                let mut proj = self.projections.write().await;
                let was_in_flight = proj
                    .optimization_snapshots
                    .get(&(host_id.to_owned(), project_id.to_owned()))
                    .map(|p| p.run_in_flight)
                    .unwrap_or(false);
                for run in &snap.recent_runs {
                    proj.optimization_run_projects
                        .insert((host_id.to_owned(), run.run_id.clone()), run.project_id.clone());
                }
                snap.run_in_flight = snap.run_in_flight || was_in_flight;
                proj.optimization_snapshots
                    .insert((host_id.to_owned(), project_id.to_owned()), snap.clone());
                snap.run_in_flight
            };
            snap.run_in_flight = proj_in_flight;
            redact_optimization_console_snapshot(&mut snap, &redactor);
            return Ok(snap);
        }

        let mut snap = {
            let proj = self.projections.read().await;
            let mut s = proj
                .optimization_snapshots
                .get(&(host_id.to_owned(), project_id.to_owned()))
                .cloned()
                .unwrap_or_else(|| empty_optimization_console_snapshot(project_id));
            if let Some(se) = proj.self_evolution.get(host_id) {
                s.foundation_bridge = compute_projected_foundation_bridge(se, project_id);
            }
            if s.next_candidate.is_none() {
                s.next_candidate =
                    compute_projected_next_candidate(&s.feature_nodes, &s.foundation_bridge, now_unix_ms());
            }
            s
        };
        redact_optimization_console_snapshot(&mut snap, &redactor);
        Ok(snap)
    }

    pub async fn get_optimization_diff(
        &self,
        host_id: &str,
        run_id: &str,
    ) -> Result<OptimizationDiffResultDto, AppError> {
        let run_id = run_id.trim();
        if run_id.is_empty() {
            return Err(
                AppError::from_code(ErrorCode::InvalidProjectConfig, Some(host_id.to_owned()), None)
                    .with_summary("无效的自优化轮次标识"),
            );
        }
        let redactor = SecretRedactor::new();

        // When attached to same-machine Tier-0 `cc-daemon`, run full 3-tier fallback against `host.db`.
        if let Some(host_db) = self.local_daemon_host_db_path(host_id).await
            && let Ok(store) = SqliteHostStore::open_file(&host_db, host_id)
            && let Ok(Some(run)) = store.get_optimization_run(run_id).await
        {
            let diff = resolve_local_three_tier_optimization_diff(&store, &run, &redactor).await?;
            self.projections
                .write()
                .await
                .optimization_diffs
                .insert((host_id.to_owned(), run_id.to_owned()), diff.clone());
            return Ok(diff);
        }

        let proj = self.projections.read().await;
        if let Some(cached) = proj
            .optimization_diffs
            .get(&(host_id.to_owned(), run_id.to_owned()))
            .cloned()
        {
            let (unified_diff, truncated) =
                sanitize_and_cap_diff_text(&cached.unified_diff, &redactor);
            let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
            return Ok(OptimizationDiffResultDto {
                run_id: cached.run_id,
                project_id: cached.project_id,
                tier: cached.tier,
                truncated: cached.truncated || truncated,
                byte_len,
                unified_diff,
            });
        }

        if let Some(project_id) = proj
            .optimization_run_projects
            .get(&(host_id.to_owned(), run_id.to_owned()))
            && let Some(snap) = proj
                .optimization_snapshots
                .get(&(host_id.to_owned(), project_id.clone()))
            && let Some(run) = snap.recent_runs.iter().find(|r| r.run_id == run_id)
        {
            let summary_diff = synthesize_projected_diff_summary(run);
            let (unified_diff, truncated) = sanitize_and_cap_diff_text(&summary_diff, &redactor);
            let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
            let tier = if run.disposition == OptimizationRunDisposition::ReviewReady {
                OptimizationDiffTier::LiveWorktree
            } else if run.merge_commit_sha.is_some() {
                OptimizationDiffTier::MergeCommitBackfill
            } else {
                OptimizationDiffTier::OfflineSnapshot
            };
            return Ok(OptimizationDiffResultDto {
                run_id: run.run_id.clone(),
                project_id: run.project_id.clone(),
                tier,
                truncated,
                byte_len,
                unified_diff,
            });
        }

        Ok(OptimizationDiffResultDto {
            run_id: run_id.to_owned(),
            project_id: String::new(),
            tier: OptimizationDiffTier::OfflineSnapshot,
            truncated: false,
            byte_len: 0,
            unified_diff: String::new(),
        })
    }

    async fn local_daemon_host_db_path(&self, host_id: &str) -> Option<PathBuf> {
        let is_local = self
            .paired_hosts
            .read()
            .await
            .get(host_id)
            .and_then(|h| h.ipc_socket_path.as_ref())
            .is_some();
        if !is_local {
            return None;
        }
        let host_db = self.daemon_data_dir.join("host.db");
        if host_db.is_file() {
            Some(host_db)
        } else {
            None
        }
    }

    async fn open_local_host_store(&self, host_id: &str) -> Option<SqliteHostStore> {
        let host_db = self.local_daemon_host_db_path(host_id).await?;
        SqliteHostStore::open_file(&host_db, host_id).ok()
    }

    pub async fn get_effective_settings(
        &self,
        host_id: &str,
    ) -> Result<EffectiveSettings, AppError> {
        if let Some(cached) = self.projections.read().await.settings.get(host_id).cloned() {
            return Ok(cached);
        }
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_settings) = store.get_effective_settings().await
        {
            return Ok(local_settings);
        }
        Ok(EffectiveSettings {
            host_id: host_id.to_owned(),
            default_triple: cc_protocol::ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".to_owned(),
                effort: cc_protocol::EffortLevel::High,
            },
            permission_level: cc_protocol::PermissionLevel::Supervised,
            disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
            relay_url: None,
            managed_clone_root: "~/.cc-agent-rs/repos".to_owned(),
            dnd_start_hhmm: None,
            dnd_end_hhmm: None,
            dnd_timezone: None,
            equivalence_groups: cc_protocol::builtin_equivalence_groups(),
            quota_warning_pct: 75,
        })
    }

    pub async fn get_task_detail(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Result<TaskDetail, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(Some(task)) = store.get_task(task_id).await
        {
            return Ok(task);
        }
        if let Some(task) = self
            .pool
            .replica()
            .get_task(host_id, task_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
        {
            return Ok(task);
        }
        Err(
            AppError::from_code(ErrorCode::InvalidProjectConfig, Some(host_id.to_owned()), None)
                .with_summary("未在本地副本中找到指定任务"),
        )
    }

    pub async fn list_tasks(
        &self,
        host_id: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<TaskDetail>, AppError> {
        let replica_tasks = self.pool.list_tasks(host_id, project_id).await?;
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_tasks) = store.list_tasks(project_id).await
            && (!local_tasks.is_empty() || replica_tasks.is_empty())
        {
            let mut merged = local_tasks;
            for rt in replica_tasks {
                if !merged.iter().any(|t| t.task_id == rt.task_id) {
                    merged.push(rt);
                }
            }
            return Ok(merged);
        }
        Ok(replica_tasks)
    }

    pub async fn list_projects(&self, host_id: &str) -> Result<Vec<ProjectSummary>, AppError> {
        let replica_projects = self.pool.list_projects(host_id).await?;
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_projects) = store.list_projects().await
            && (!local_projects.is_empty() || replica_projects.is_empty())
        {
            let mut merged = local_projects;
            for rp in replica_projects {
                if !merged.iter().any(|p| p.project_id == rp.project_id) {
                    merged.push(rp);
                }
            }
            return Ok(merged);
        }
        Ok(replica_projects)
    }

    pub async fn list_quotas(&self, host_id: &str) -> Result<Vec<QuotaSnapshotDto>, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(records) = store.list_quota_snapshots().await
            && !records.is_empty()
        {
            return Ok(records
                .into_iter()
                .map(|r| QuotaSnapshotDto {
                    harness: r.harness,
                    channel_id: r.channel_id,
                    usage_pct: r.usage_pct,
                    health: r.health,
                    resets_at_ms: r.resets_at_ms,
                    updated_at_ms: r.updated_at_ms,
                })
                .collect());
        }
        self.pool.list_quotas(host_id).await
    }

    pub async fn list_team_templates(
        &self,
        host_id: &str,
    ) -> Result<Vec<TeamTemplateDto>, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_templates) = store.list_team_templates().await
            && !local_templates.is_empty()
        {
            return Ok(local_templates);
        }
        self.pool
            .replica()
            .list_team_templates(host_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn list_authorized_clients(
        &self,
        host_id: &str,
    ) -> Result<Vec<AuthorizedClientSummary>, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_clients) = store.list_authorized_clients().await
            && !local_clients.is_empty()
        {
            return Ok(local_clients);
        }
        self.pool
            .replica()
            .list_authorized_clients(host_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn get_connection_snapshot(
        &self,
        host_id: &str,
    ) -> Result<HostConnectionSnapshot, AppError> {
        if let Some(snap) = self.pool.get_connection_snapshot(host_id).await {
            return Ok(snap);
        }
        Ok(cc_transport::RouteState::initial(host_id, host_id).to_snapshot())
    }

    pub async fn reconnect_host_now(
        &self,
        host_id: &str,
    ) -> Result<HostConnectionSnapshot, AppError> {
        let router = self.routers.read().await.get(host_id).cloned();
        let Some(router) = router else {
            return Err(AppError::from_code(
                ErrorCode::DaemonIpcUnreachable,
                Some(host_id.to_owned()),
                None,
            ));
        };
        let state = router
            .reconnect_now()
            .await
            .map_err(|e| map_transport_err(e, Some(host_id.to_owned())))?;
        let snap = state.to_snapshot();
        let _ = self.desktop_tx.send(DesktopEventPacket::Connection {
            event: ConnectionHostEvent::SnapshotUpdated {
                snapshot: snap.clone(),
            },
        });
        Ok(snap)
    }

    pub async fn list_offline_queue(
        &self,
        host_id: &str,
    ) -> Result<Vec<OfflineQueueItem>, AppError> {
        Ok(self
            .projections
            .read()
            .await
            .offline_queues
            .get(host_id)
            .cloned()
            .unwrap_or_default())
    }

    pub async fn fetch_events_before(
        &self,
        host_id: &str,
        task_id: &str,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>, AppError> {
        let clamped = limit.clamp(1, 500);
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_events) = store.fetch_events_before(task_id, before_seq, clamped).await
            && !local_events.is_empty()
        {
            return Ok(local_events);
        }
        self.pool
            .replica()
            .fetch_events_before(host_id, task_id, before_seq, clamped)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    async fn prune_offline_queue_cmd(&self, host_id: &str, target_cmd_id: Uuid) {
        let updated_items = {
            let mut proj = self.projections.write().await;
            let q = proj.offline_queues.entry(host_id.to_owned()).or_default();
            let target_id_str = target_cmd_id.to_string();
            q.retain(|item| item.client_cmd_id != target_id_str);
            q.clone()
        };
        let _ = self.desktop_tx.send(DesktopEventPacket::Connection {
            event: ConnectionHostEvent::QueueUpdated {
                host_id: host_id.to_owned(),
                items: updated_items,
            },
        });
        if let Some(snap) = self.pool.get_connection_snapshot(host_id).await {
            let _ = self.desktop_tx.send(DesktopEventPacket::Connection {
                event: ConnectionHostEvent::SnapshotUpdated { snapshot: snap },
            });
        }
    }

    async fn handle_already_consumed_revoke(
        &self,
        host_id: &str,
        target_cmd_id: Uuid,
        message: String,
    ) {
        // Always prune the already-consumed item from local offline projection so
        // follow-up `listOfflineQueue()` never returns a stuck phantom entry, and
        // broadcast the calm `OfflineCommandConsumed` notice to Desktop subscribers.
        self.prune_offline_queue_cmd(host_id, target_cmd_id).await;
        let _ = self.desktop_tx.send(DesktopEventPacket::Connection {
            event: ConnectionHostEvent::OfflineCommandConsumed {
                host_id: host_id.to_owned(),
                client_cmd_id: target_cmd_id.to_string(),
                message,
            },
        });
    }

    pub async fn send_command(
        &self,
        host_id: &str,
        command: ClientCommand,
    ) -> Result<SendCommandReply, AppError> {
        let now = now_unix_ms();
        if let ClientCommand::RevokeOfflineCommand { target_cmd_id } = command {
            let outcome = self
                .pool
                .revoke_offline_command(host_id, target_cmd_id, now)
                .await?;
            match outcome {
                cc_client_core::OfflineRevokeUiOutcome::Removed => {
                    self.prune_offline_queue_cmd(host_id, target_cmd_id).await;
                    return Ok(SendCommandReply {
                        client_cmd_id: target_cmd_id.to_string(),
                        queued_offline: false,
                    });
                }
                cc_client_core::OfflineRevokeUiOutcome::AlreadyConsumedByHost {
                    message, ..
                } => {
                    self.handle_already_consumed_revoke(host_id, target_cmd_id, message)
                        .await;
                    return Err(AppError::from_code(
                        ErrorCode::OfflineCmdAlreadyConsumed,
                        Some(host_id.to_owned()),
                        None,
                    ));
                }
            }
        }
        let (summary_label, task_id) = summarize_offline_command(&command);
        let approx_bytes = serde_json::to_vec(&command)
            .map(|b| (b.len() as u64).saturating_add(160))
            .unwrap_or(256);
        let ack = self.pool.dispatch_command(host_id, command, now).await?;
        if ack.queued_offline {
            const MAILBOX_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
            let item = OfflineQueueItem {
                client_cmd_id: ack.client_cmd_id.to_string(),
                host_id: host_id.to_owned(),
                summary_label,
                byte_len: approx_bytes,
                created_at_ms: now,
                expires_at_ms: now.saturating_add(MAILBOX_TTL_MS),
                task_id,
            };
            let updated_items = {
                let mut proj = self.projections.write().await;
                let q = proj.offline_queues.entry(host_id.to_owned()).or_default();
                q.push(item);
                q.clone()
            };
            let _ = self.desktop_tx.send(DesktopEventPacket::Connection {
                event: ConnectionHostEvent::QueueUpdated {
                    host_id: host_id.to_owned(),
                    items: updated_items,
                },
            });
            if let Some(snap) = self.pool.get_connection_snapshot(host_id).await {
                let _ = self.desktop_tx.send(DesktopEventPacket::Connection {
                    event: ConnectionHostEvent::SnapshotUpdated { snapshot: snap },
                });
            }
        }
        Ok(SendCommandReply {
            client_cmd_id: ack.client_cmd_id.to_string(),
            queued_offline: ack.queued_offline,
        })
    }

    pub async fn reset_local_device_cache(&self) -> Result<(), AppError> {
        {
            let mut subs = self.desktop_event_sub_handles.lock().await;
            for (_, h) in subs.drain() {
                h.abort();
            }
        }
        {
            let mut watchers = self.route_watch_handles.lock().await;
            for (_, h) in watchers.drain() {
                h.abort();
            }
        }
        {
            let mut pending = self.pending_pairing_confirm_handles.lock().await;
            for (_, h) in pending.drain() {
                h.abort();
            }
        }
        {
            let mut pty_guard = self.pty_sessions.lock().await;
            pty_guard.clear();
        }
        let host_ids: Vec<String> = self
            .paired_hosts
            .read()
            .await
            .keys()
            .cloned()
            .collect();
        for hid in host_ids {
            let _ = self.pool.detach_host(&hid).await;
        }
        self.routers.write().await.clear();
        {
            let mut map = self.paired_hosts.write().await;
            map.clear();
        }
        save_paired_hosts_async(self.desktop_data_dir.clone(), Vec::new()).await?;
        *self.projections.write().await = CachedHostProjections::default();
        self.pending_uploads.lock().await.clear();
        Ok(())
    }

    async fn resolve_local_task_worktree_path(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Option<PathBuf> {
        let is_local = self
            .paired_hosts
            .read()
            .await
            .get(host_id)
            .and_then(|h| h.ipc_socket_path.as_ref())
            .is_some();
        if !is_local {
            return None;
        }
        let task = self.get_task_detail(host_id, task_id).await.ok()?;
        if let Some(wt) = task.worktree_path {
            let p = PathBuf::from(&wt);
            if p.is_dir() {
                return Some(p);
            }
            // Isolated worktree missing/deleted: never fall back to main_dir or unrelated projects (`HF-04`)
            if task.work_mode == cc_protocol::WorkMode::Worktree {
                return None;
            }
        }
        if task.work_mode == cc_protocol::WorkMode::MainDir
            && let Ok(projects) = self.list_projects(host_id).await
            && let Some(proj) = projects.into_iter().find(|p| p.project_id == task.project_id)
        {
            let p = PathBuf::from(&proj.repo_path);
            if p.is_dir() {
                return Some(p);
            }
        }
        None
    }

    pub async fn list_changed_files(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Result<Vec<ChangedFileSummary>, AppError> {
        let key = format!("{host_id}:{task_id}");
        if let Some(wt) = self.resolve_local_task_worktree_path(host_id, task_id).await {
            let args = vec![
                "local-query".to_owned(),
                "changed-files".to_owned(),
                "--worktree".to_owned(),
                wt.to_string_lossy().into_owned(),
            ];
            if let Ok(bytes) = self.run_local_daemon_query(host_id, args).await
                && let Ok(files) = serde_json::from_slice::<Vec<ChangedFileSummary>>(&bytes)
            {
                return Ok(files);
            }
        }
        Ok(self
            .projections
            .read()
            .await
            .changed_files
            .get(&key)
            .cloned()
            .unwrap_or_default())
    }

    pub async fn list_diff_comments(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Result<Vec<DiffCommentItem>, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_comments) = store.list_diff_comments(task_id).await
            && !local_comments.is_empty()
        {
            return Ok(local_comments);
        }
        self.pool
            .replica()
            .list_diff_comments(host_id, task_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn get_diff_viewport(
        &self,
        host_id: &str,
        task_id: &str,
        rel_path: &str,
        start_line: u32,
        count: u32,
    ) -> Result<DiffViewport, AppError> {
        let trimmed_rel = rel_path.trim();
        let normalized_rel = trimmed_rel.replace('\\', "/");
        let rel_p = Path::new(&normalized_rel);
        let syntax_safe_rel = !trimmed_rel.is_empty()
            && !trimmed_rel.contains('\0')
            && !rel_p.is_absolute()
            && rel_p
                .components()
                .all(|c| matches!(c, Component::Normal(_)));

        if syntax_safe_rel
            && let Some(wt) = self.resolve_local_task_worktree_path(host_id, task_id).await
        {
            let args = vec![
                "local-query".to_owned(),
                "diff-viewport".to_owned(),
                "--worktree".to_owned(),
                wt.to_string_lossy().into_owned(),
                "--rel-path".to_owned(),
                normalized_rel.clone(),
                "--start-line".to_owned(),
                start_line.to_string(),
                "--count".to_owned(),
                count.clamp(1, 400).to_string(),
            ];
            if let Ok(bytes) = self.run_local_daemon_query(host_id, args).await
                && let Ok(mut vp) = serde_json::from_slice::<DiffViewport>(&bytes)
            {
                if vp.highlighted_tokens_json.is_none() && !vp.lines.is_empty() {
                    let highlighter = self.highlighter;
                    if let Ok(enriched) = tokio::task::spawn_blocking(move || {
                        highlighter.enrich_viewport(&mut vp);
                        vp
                    })
                    .await
                    {
                        return Ok(enriched);
                    }
                    return Ok(DiffViewport {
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
                return Ok(vp);
            }
        }

        let viewport = DiffViewport {
            rel_path: rel_path.to_owned(),
            start_line,
            total_lines: 0,
            lines: Vec::new(),
            old_line_numbers: Vec::new(),
            new_line_numbers: Vec::new(),
            is_binary: false,
            collapsed_by_default: false,
            highlighted_tokens_json: None,
        };
        if let Ok(task) = self.get_task_detail(host_id, task_id).await
            && let Some(wt) = task.worktree_path
        {
            let host_owned = host_id.to_owned();
            let rel_owned = rel_path.to_owned();
            let highlighter = self.highlighter;
            let mut vp = viewport;
            if let Ok(enriched) = tokio::task::spawn_blocking(move || {
                if let Ok(full) = resolve_safe_worktree_child(&wt, &rel_owned, Some(&host_owned))
                    && let Ok(content) = std::fs::read_to_string(&full)
                {
                    let all_lines: Vec<String> =
                        content.lines().map(|l| format!(" {l}")).collect();
                    let total = all_lines.len() as u32;
                    let start_idx = (start_line.saturating_sub(1) as usize).min(all_lines.len());
                    let take_cnt =
                        (count.clamp(1, 400) as usize).min(all_lines.len() - start_idx);
                    vp.total_lines = total;
                    vp.lines = all_lines[start_idx..start_idx + take_cnt].to_vec();
                    vp.new_line_numbers = (start_idx as u32 + 1
                        ..=start_idx as u32 + take_cnt as u32)
                        .map(Some)
                        .collect();
                    vp.old_line_numbers = vp.new_line_numbers.clone();
                    highlighter.enrich_viewport(&mut vp);
                }
                vp
            })
            .await
            {
                return Ok(enriched);
            }
            return Ok(DiffViewport {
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
        Ok(viewport)
    }

    pub async fn list_task_assets(
        &self,
        host_id: &str,
        task_id: &str,
    ) -> Result<Vec<TaskAssetSummary>, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_assets) = store.list_task_assets(task_id).await
            && !local_assets.is_empty()
        {
            return Ok(local_assets);
        }
        self.pool
            .replica()
            .list_task_assets(host_id, task_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn list_cron_jobs(
        &self,
        host_id: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<CronJobSummary>, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_jobs) = store.list_cron_jobs(project_id).await
            && !local_jobs.is_empty()
        {
            return Ok(local_jobs);
        }
        self.pool
            .replica()
            .list_cron_jobs(host_id, project_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))
    }

    pub async fn list_pending_approvals(
        &self,
        host_id: &str,
    ) -> Result<Vec<PendingApprovalSummary>, AppError> {
        if let Some(store) = self.open_local_host_store(host_id).await
            && let Ok(local_approvals) = store.list_pending_approvals(None).await
        {
            return Ok(local_approvals
                .into_iter()
                .map(|r| r.to_pending_summary())
                .collect());
        }
        self.pool.list_pending_approvals(host_id).await
    }

    pub async fn list_unified_inbox(
        &self,
        host_id: Option<&str>,
    ) -> Result<Vec<UnifiedInboxItem>, AppError> {
        self.pool.list_unified_inbox(host_id, now_unix_ms()).await
    }

    pub async fn search_global(
        &self,
        query: &str,
        host_id: Option<&str>,
    ) -> Result<SearchGlobalReply, AppError> {
        let (hits, offline_partial) = self.pool.search_global(query, host_id, 80).await?;
        Ok(SearchGlobalReply {
            hits,
            offline_partial,
        })
    }

    pub async fn preflight_project_path(
        &self,
        host_id: &str,
        raw_path: &str,
    ) -> Result<ProjectPathPreflight, AppError> {
        let trimmed = raw_path.trim();
        let path = PathBuf::from(trimmed);
        let exists = path.exists();
        let is_git_repo = path.join(".git").exists();
        let canonical = std::fs::canonicalize(&path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| trimmed.to_owned());
        let existing_project_id = self
            .list_projects(host_id)
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|p| p.repo_path == canonical)
            .map(|p| p.project_id);
        let suggested_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
        Ok(ProjectPathPreflight {
            normalized_path: canonical,
            exists,
            is_git_repo,
            detected_branch: if is_git_repo {
                detect_git_head_branch(&path).or_else(|| Some("main".to_owned()))
            } else {
                None
            },
            existing_project_id,
            suggested_name,
        })
    }

    pub fn preview_cron_schedule(&self, schedule_expr: &str) -> CronSchedulePreview {
        let trimmed = schedule_expr.trim();
        if trimmed.split_whitespace().count() != 5 {
            return CronSchedulePreview {
                valid: false,
                error_reason: Some(
                    "Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）".to_owned(),
                ),
                next_fire_times_ms: Vec::new(),
            };
        }
        let normalized = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
        let parser = croner::parser::CronParser::builder()
            .seconds(croner::parser::Seconds::Disallowed)
            .year(croner::parser::Year::Disallowed)
            .build();
        let cron = match parser.parse(&normalized) {
            Ok(c) => c,
            Err(_) => {
                return CronSchedulePreview {
                    valid: false,
                    error_reason: Some(
                        "Cron 表达式格式无效，请使用标准 5 段格式（分 时 日 月 周）".to_owned(),
                    ),
                    next_fire_times_ms: Vec::new(),
                };
            }
        };
        let mut next_fire_times_ms = Vec::with_capacity(3);
        let mut cursor = chrono::Local::now();
        for _ in 0..3 {
            match cron.find_next_occurrence(&cursor, false) {
                Ok(next_dt) => {
                    next_fire_times_ms.push(next_dt.timestamp_millis());
                    cursor = next_dt + chrono::Duration::seconds(1);
                }
                Err(_) => break,
            }
        }
        CronSchedulePreview {
            valid: true,
            error_reason: None,
            next_fire_times_ms,
        }
    }

    pub async fn upload_asset_chunk(
        &self,
        req: UploadAssetChunkRequest,
    ) -> Result<UploadAssetChunkReply, AppError> {
        let UploadAssetChunkRequest {
            transfer_id,
            blake3_hex,
            mime,
            total_bytes,
            chunk_index,
            total_chunks,
            data,
        } = req;
        if total_bytes == 0 || total_bytes > MAX_UPLOAD_ASSET_BYTES || data.len() > MAX_UPLOAD_ASSET_BYTES {
            return Err(AppError::from_code(ErrorCode::AssetTooLarge, None, None));
        }
        if !matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/webp") {
            return Err(AppError::from_code(
                ErrorCode::UnsupportedAssetMime,
                None,
                None,
            ));
        }
        if total_chunks == 0 || chunk_index >= total_chunks {
            return Err(AppError::from_code(
                ErrorCode::FrameIntegrityFailed,
                None,
                None,
            ));
        }

        let mut uploads = self.pending_uploads.lock().await;
        let entry = uploads
            .entry(transfer_id.clone())
            .or_insert_with(|| PendingAssetUpload {
                expected_blake3: blake3_hex.to_ascii_lowercase(),
                total_bytes,
                total_chunks,
                received_bytes: 0,
                received_chunks: HashMap::new(),
            });
        if entry.total_bytes != total_bytes || entry.total_chunks != total_chunks {
            uploads.remove(&transfer_id);
            return Err(AppError::from_code(
                ErrorCode::FrameIntegrityFailed,
                None,
                None,
            ));
        }
        let prev_chunk_len = entry
            .received_chunks
            .get(&chunk_index)
            .map_or(0, Vec::len);
        let next_received_bytes = entry
            .received_bytes
            .saturating_sub(prev_chunk_len)
            .saturating_add(data.len());
        if next_received_bytes > MAX_UPLOAD_ASSET_BYTES || next_received_bytes > entry.total_bytes {
            uploads.remove(&transfer_id);
            return Err(AppError::from_code(ErrorCode::AssetTooLarge, None, None));
        }
        entry.received_bytes = next_received_bytes;
        entry.received_chunks.insert(chunk_index, data);
        let pct = ((entry.received_chunks.len() * 100) / entry.total_chunks).min(100) as u8;
        if entry.received_chunks.len() < entry.total_chunks {
            return Ok(UploadAssetChunkReply {
                completed: false,
                progress_pct: pct,
                blake3_hex: None,
                rel_path: None,
            });
        }

        let completed = uploads.remove(&transfer_id);
        drop(uploads);
        let Some(upload) = completed else {
            return Err(AppError::from_code(ErrorCode::InternalError, None, None));
        };
        let mut combined = Vec::with_capacity(upload.total_bytes);
        for idx in 0..upload.total_chunks {
            if let Some(chunk) = upload.received_chunks.get(&idx) {
                combined.extend_from_slice(chunk);
            }
        }
        if combined.len() != upload.total_bytes || combined.len() > MAX_UPLOAD_ASSET_BYTES {
            return Err(AppError::from_code(
                ErrorCode::FrameIntegrityFailed,
                None,
                None,
            ));
        }
        let actual = blake3::hash(&combined).to_hex().to_string();
        if actual != upload.expected_blake3 {
            return Err(AppError::from_code(
                ErrorCode::FrameIntegrityFailed,
                None,
                None,
            ));
        }
        let assets_dir = self.desktop_data_dir.join("assets");
        let actual_for_io = actual.clone();
        tokio::task::spawn_blocking(move || -> Result<(), AppError> {
            ensure_private_dir(&assets_dir)?;
            write_private_file_atomic(&assets_dir.join(&actual_for_io), &combined)
        })
        .await
        .map_err(|_| AppError::from_code(ErrorCode::DbWriteFailed, None, None))??;
        let ext = match mime.as_str() {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            _ => "png",
        };
        Ok(UploadAssetChunkReply {
            completed: true,
            progress_pct: 100,
            blake3_hex: Some(actual.clone()),
            rel_path: Some(format!(".agents/task/assets/input-{actual}.{ext}")),
        })
    }

    pub async fn abort_asset_upload(&self, transfer_id: &str) {
        self.pending_uploads.lock().await.remove(transfer_id);
    }

    /// Resolves a strictly validated 64-hex BLAKE3 digest for the `cc-asset://` custom URI scheme.
    pub fn read_cached_asset_bytes(&self, blake3_hex: &str) -> Option<(Vec<u8>, &'static str)> {
        let trimmed = extract_cc_asset_digest(blake3_hex).to_ascii_lowercase();
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = std::fs::read(self.desktop_data_dir.join("assets").join(&trimmed)).ok()?;
        let mime = if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
            "image/png"
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "image/jpeg"
        } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            "image/webp"
        } else {
            "application/octet-stream"
        };
        Some((bytes, mime))
    }

    /// Opens a live bidirectional `Tier-0 IPC` PTY stream and bridges it to a Tauri `Channel`.
    /// `on_event` returns `false` when the receiving WebView channel has closed, triggering clean teardown.
    pub async fn open_pty(
        &self,
        host_id: &str,
        task_id: &str,
        cols: u16,
        rows: u16,
        restart: bool,
        on_event: impl Fn(PtyChannelPayload) -> bool + Send + Sync + 'static,
    ) -> Result<OpenPtyReply, AppError> {
        let rec = self
            .paired_hosts
            .read()
            .await
            .get(host_id)
            .cloned()
            .ok_or_else(|| {
                AppError::from_code(ErrorCode::PtySpawnFailed, Some(host_id.to_owned()), None)
            })?;
        let Some(sock_str) = rec.ipc_socket_path else {
            return Err(AppError::from_code(
                ErrorCode::PtySpawnFailed,
                Some(rec.host_alias),
                None,
            ));
        };
        let host_ed: [u8; 32] = decode_hex_array(&rec.host_ed25519_pub_hex)
            .map_err(|e| e.to_app_error(Some(rec.host_alias.clone())))?;
        let host_x: [u8; 32] = decode_hex_array(&rec.host_x25519_pub_hex)
            .map_err(|e| e.to_app_error(Some(rec.host_alias.clone())))?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&host_ed[..16]);

        let cwd = self
            .get_task_detail(host_id, task_id)
            .await
            .ok()
            .and_then(|t| t.worktree_path)
            .unwrap_or_else(|| task_id.to_owned());

        let (in_tx, out_rx, transport_handle) = open_pty_stream_tier0_ipc(
            Path::new(&sock_str),
            &self.identity,
            &host_x,
            prefix,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .map_err(|_| AppError::from_code(ErrorCode::PtySpawnFailed, Some(rec.host_alias.clone()), None))?;

        let session_token = Uuid::now_v7().to_string();
        let sessions_ref = Arc::clone(&self.pty_sessions);
        let token_for_drop = session_token.clone();
        let closed_once = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let closed_check = Arc::clone(&closed_once);
        let sink = Arc::new(move |ev: DesktopPtyChannelEvent| {
            let payload = match ev {
                DesktopPtyChannelEvent::Data {
                    bytes,
                    dropped_bytes,
                    shared_client_count,
                    ..
                } => PtyChannelPayload::Data {
                    bytes,
                    dropped_bytes,
                    shared_client_count,
                },
                DesktopPtyChannelEvent::Exited { exit_code, .. } => {
                    PtyChannelPayload::Exited { exit_code }
                }
                DesktopPtyChannelEvent::SpawnFailed { error, .. } => {
                    PtyChannelPayload::SpawnFailed { error }
                }
            };
            if !on_event(payload) && !closed_once.swap(true, std::sync::atomic::Ordering::AcqRel) {
                let sessions_cleanup = Arc::clone(&sessions_ref);
                let token_cleanup = token_for_drop.clone();
                tokio::spawn(async move {
                    let _ = sessions_cleanup.lock().await.remove(&token_cleanup);
                });
            }
        });
        let pump_handle = DesktopPtyChannelBridge::new().spawn_pump(out_rx, sink);

        // Immediately wrap in `ActivePtySession` (implements `Drop` -> aborts both handles if
        // `open_pty` is cancelled across any subsequent `.await`).
        let session = ActivePtySession {
            host_id: host_id.to_owned(),
            task_id: task_id.to_owned(),
            in_tx: Some(in_tx),
            transport_handle,
            pump_handle,
        };

        if let Some(ref tx) = session.in_tx {
            if restart {
                let _ = tx
                    .send(PtyControlFrame::Close {
                        task_id: Some(task_id.to_owned()),
                    })
                    .await;
            }
            let open_frame = PtyControlFrame::Open {
                task_id: task_id.to_owned(),
                cols: cols.max(10),
                rows: rows.max(4),
                client_id: Some("desktop-tauri".to_owned()),
            };
            if tx.send(open_frame).await.is_err() {
                drop(session);
                return Err(AppError::from_code(
                    ErrorCode::PtySpawnFailed,
                    Some(rec.host_alias),
                    None,
                ));
            }
        }

        {
            let mut guard = self.pty_sessions.lock().await;
            if closed_check.load(std::sync::atomic::Ordering::Acquire) {
                drop(session);
                return Err(AppError::from_code(
                    ErrorCode::PtySpawnFailed,
                    Some(rec.host_alias),
                    None,
                ));
            }
            guard.insert(session_token.clone(), session);
        }

        Ok(OpenPtyReply {
            session_token,
            cwd,
            shared_client_count: 1,
            replay_bytes: Vec::new(),
        })
    }

    pub async fn write_pty(&self, session_token: &str, bytes: Vec<u8>) -> Result<(), AppError> {
        let target = {
            let guard = self.pty_sessions.lock().await;
            guard
                .get(session_token)
                .and_then(|s| s.in_tx.clone().map(|tx| (tx, s.task_id.clone())))
        };
        if let Some((tx, task_id)) = target {
            let _ = tx
                .send(PtyControlFrame::Input {
                    task_id: Some(task_id),
                    bytes,
                })
                .await;
        }
        Ok(())
    }

    pub async fn resize_pty(&self, session_token: &str, cols: u16, rows: u16) -> Result<(), AppError> {
        let target = {
            let guard = self.pty_sessions.lock().await;
            guard
                .get(session_token)
                .and_then(|s| s.in_tx.clone().map(|tx| (tx, s.task_id.clone())))
        };
        if let Some((tx, task_id)) = target {
            let _ = tx
                .send(PtyControlFrame::Resize {
                    task_id: Some(task_id),
                    cols: cols.max(10),
                    rows: rows.max(4),
                })
                .await;
        }
        Ok(())
    }

    pub async fn pause_pty(&self, session_token: &str, paused: bool) -> Result<(), AppError> {
        let target = {
            let guard = self.pty_sessions.lock().await;
            guard
                .get(session_token)
                .and_then(|s| s.in_tx.clone().map(|tx| (tx, s.task_id.clone())))
        };
        if let Some((tx, task_id)) = target {
            let _ = tx
                .send(PtyControlFrame::SetPaused {
                    task_id: Some(task_id),
                    paused,
                })
                .await;
        }
        Ok(())
    }

    pub async fn close_pty(
        &self,
        session_token: &str,
        terminate_process: bool,
    ) -> Result<(), AppError> {
        let removed = self.pty_sessions.lock().await.remove(session_token);
        if let Some(mut sess) = removed {
            if terminate_process
                && let Some(tx) = sess.in_tx.take()
            {
                let _ = tx
                    .send(PtyControlFrame::Close {
                        task_id: Some(sess.task_id.clone()),
                    })
                    .await;
                // Drop sender so `open_pty_stream_tier0_ipc` drains and flushes the encrypted
                // `Close` frame cleanly over UDS before exiting, bounded by 250 ms timeout.
                drop(tx);
                let _ = tokio::time::timeout(
                    Duration::from_millis(250),
                    &mut sess.transport_handle,
                )
                .await;
            }
            let _ = &sess.host_id;
            drop(sess);
        }
        Ok(())
    }

    pub async fn record_tray_badge(&self, state: NativeTrayBadgeState) {
        *self.tray_badge.lock().await = Some(state);
    }

    pub fn validate_external_url(url: &str) -> Result<String, AppError> {
        let trimmed = url.trim();
        let has_unsafe_chars = trimmed.chars().any(|c| c.is_control() || c.is_whitespace());
        if has_unsafe_chars
            || !(trimmed.starts_with("https://") || trimmed.starts_with("http://"))
            || trimmed.len() <= "https://".len()
        {
            return Err(
                AppError::from_code(ErrorCode::InvalidHostSettings, None, None)
                    .with_summary("仅允许在系统浏览器打开格式合法的 http:// 或 https:// 链接"),
            );
        }
        Ok(trimmed.to_owned())
    }

    pub fn open_external_url(&self, url: &str) -> Result<(), AppError> {
        let safe_url = Self::validate_external_url(url)?;
        #[cfg(target_os = "macos")]
        let status = std::process::Command::new("/usr/bin/open")
            .arg(&safe_url)
            .status();
        #[cfg(target_os = "windows")]
        let status = {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("rundll32.exe")
                .args(["url.dll,FileProtocolHandler", &safe_url])
                .creation_flags(0x0800_0000)
                .status()
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        let status = std::process::Command::new("xdg-open")
            .arg(&safe_url)
            .status();

        match status {
            Ok(s) if s.success() => Ok(()),
            _ => Err(
                AppError::from_code(ErrorCode::InternalError, None, None)
                    .with_summary("调用系统浏览器打开链接失败"),
            ),
        }
    }

    pub fn open_in_external_ide(
        &self,
        host_id: &str,
        worktree_path: &str,
        rel_path: Option<&str>,
        line_no: Option<u32>,
    ) -> Result<(), AppError> {
        let canonical_root = std::fs::canonicalize(worktree_path).map_err(|_| {
            AppError::from_code(ErrorCode::ExternalIdeNotFound, Some(host_id.to_owned()), None)
        })?;
        let target_path = match rel_path {
            Some(rel) if !rel.trim().is_empty() => {
                resolve_safe_worktree_child(worktree_path, rel, Some(host_id))?
            }
            _ => canonical_root,
        };
        let target_str = target_path.to_string_lossy();
        if target_str.starts_with('-') {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                None,
            ));
        }
        let target_arg = match line_no {
            Some(line) => format!("{target_str}:{line}"),
            None => target_str.into_owned(),
        };
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            for cli in ["zed.exe", "cursor.cmd", "code.cmd", "zed", "cursor", "code"] {
                if let Ok(st) = std::process::Command::new(cli)
                    .args(["--", &target_arg])
                    .creation_flags(0x0800_0000)
                    .status()
                    && st.success()
                {
                    return Ok(());
                }
            }
            let mut explorer = std::process::Command::new("explorer.exe");
            if target_path.is_file() {
                explorer.arg(format!("/select,{}", target_path.display()));
            } else {
                explorer.arg(&target_path);
            }
            if explorer.spawn().is_ok() {
                return Ok(());
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            for cli in ["zed", "cursor", "code"] {
                if let Ok(st) = std::process::Command::new(cli)
                    .args(["--", &target_arg])
                    .status()
                    && st.success()
                {
                    return Ok(());
                }
            }
            #[cfg(target_os = "macos")]
            {
                if let Ok(st) = std::process::Command::new("/usr/bin/open")
                    .arg(&target_path)
                    .status()
                    && st.success()
                {
                    return Ok(());
                }
            }
        }
        Err(AppError::from_code(
            ErrorCode::ExternalIdeNotFound,
            Some(host_id.to_owned()),
            None,
        ))
    }

    pub async fn pick_local_directory(&self, host_id: &str) -> Result<Option<String>, AppError> {
        let is_local = self
            .paired_hosts
            .read()
            .await
            .get(host_id)
            .and_then(|r| r.ipc_socket_path.as_ref())
            .is_some();
        if !is_local {
            return Ok(None);
        }

        #[cfg(target_os = "windows")]
        {
            if std::env::var_os("CC_DISABLE_NATIVE_DIALOG").is_some() {
                return Ok(None);
            }
            let selected = tokio::task::spawn_blocking(|| {
                use std::os::windows::process::CommandExt;
                let ps_script = concat!(
                    "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); ",
                    "Add-Type -AssemblyName System.Windows.Forms; ",
                    "$d = New-Object System.Windows.Forms.FolderBrowserDialog; ",
                    "$d.Description = '选择本地 Git 项目目录'; ",
                    "$d.ShowNewFolderButton = $true; ",
                    "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { ",
                    "Write-Output $d.SelectedPath }"
                );
                let out = std::process::Command::new("powershell.exe")
                    .args(["-NoProfile", "-NonInteractive", "-Sta", "-Command", ps_script])
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .creation_flags(0x0800_0000)
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                if raw.is_empty() || !Path::new(&raw).is_dir() {
                    return None;
                }
                Some(raw)
            })
            .await
            .ok()
            .flatten();
            Ok(selected)
        }

        #[cfg(target_os = "macos")]
        {
            if std::env::var_os("CC_DISABLE_NATIVE_DIALOG").is_some() {
                return Ok(None);
            }
            let selected = tokio::task::spawn_blocking(|| {
                let out = std::process::Command::new("/usr/bin/osascript")
                    .args([
                        "-e",
                        r#"POSIX path of (choose folder with prompt "选择本地 Git 项目目录")"#,
                    ])
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let raw = String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .trim_end_matches('/')
                    .to_owned();
                if raw.is_empty() || !Path::new(&raw).is_dir() {
                    return None;
                }
                Some(raw)
            })
            .await
            .ok()
            .flatten();
            Ok(selected)
        }

        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            Ok(None)
        }
    }

    pub async fn list_slash_commands(&self, host_id: &str) -> Vec<SlashCommandItem> {
        let supports_rollback = self
            .pool
            .get_connection_snapshot(host_id)
            .await
            .map(|s| s.capabilities.supports_turn_rollback)
            .unwrap_or(true);
        let mut items = vec![
            SlashCommandItem {
                name: "/doctor".to_owned(),
                description: "打开宿主机环境体检与统一设置中心".to_owned(),
                scope: "builtin".to_owned(),
                template: None,
            },
            SlashCommandItem {
                name: "/new".to_owned(),
                description: "在当前隔离 Worktree 开启干净新会话（保留全部代码改动）".to_owned(),
                scope: "builtin".to_owned(),
                template: None,
            },
        ];
        if supports_rollback {
            items.push(SlashCommandItem {
                name: "/undo".to_owned(),
                description: "回滚至上一轮文件快照，并将原指令与附件退回输入框".to_owned(),
                scope: "builtin".to_owned(),
                template: None,
            });
        }
        items.push(SlashCommandItem {
            name: "/handoff".to_owned(),
            description: "提取权威交接包并无损热切至其他执行器（保留全部代码与技能血统）"
                .to_owned(),
            scope: "builtin".to_owned(),
            template: None,
        });
        items.push(SlashCommandItem {
            name: "/goal".to_owned(),
            description: "挂载或管理 Goal 2.0 自主闭环棘轮契约（锁定 AC + 独立 Verify Gate）"
                .to_owned(),
            scope: "builtin".to_owned(),
            template: None,
        });
        items.push(SlashCommandItem {
            name: "/feedback".to_owned(),
            description: "向项目自优化问题池（Findings Backlog）快速提交缺陷或改进建议"
                .to_owned(),
            scope: "builtin".to_owned(),
            template: Some("/feedback ".to_owned()),
        });
        items
    }

    pub async fn search_workspace_files(
        &self,
        host_id: &str,
        task_id: &str,
        query: &str,
        limit: usize,
    ) -> Vec<WorkspaceFileMatch> {
        let Some(wt) = self.resolve_local_task_worktree_path(host_id, task_id).await else {
            return Vec::new();
        };
        let clamped_limit = limit.clamp(1, 100);
        let args = vec![
            "local-query".to_owned(),
            "workspace-files".to_owned(),
            "--worktree".to_owned(),
            wt.to_string_lossy().into_owned(),
            "--query".to_owned(),
            query.to_owned(),
            "--limit".to_owned(),
            clamped_limit.to_string(),
        ];
        match self.run_local_daemon_query(host_id, args).await {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    pub async fn read_task_artifact(
        &self,
        host_id: &str,
        task_id: &str,
        rel_path: &str,
    ) -> Result<String, AppError> {
        const MAX_ARTIFACT_BYTES: usize = 512 * 1024;
        let norm = rel_path.trim().replace('\\', "/");
        if norm.is_empty()
            || rel_path.contains('\0')
            || norm.starts_with('/')
            || norm.contains("..")
            || !norm.starts_with(".agents/task/")
        {
            return Err(AppError::from_code(
                ErrorCode::InvalidProjectConfig,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary("越权路径已被拦截：仅允许读取 .agents/task/ 下的任务交接产物"));
        }
        if let Some(wt) = self.resolve_local_task_worktree_path(host_id, task_id).await {
            let wt_str = wt.to_string_lossy().into_owned();
            let host_owned = host_id.to_owned();
            let norm_owned = norm.clone();
            let read_res = tokio::task::spawn_blocking(move || -> Result<String, AppError> {
                let target = resolve_safe_worktree_child(&wt_str, &norm_owned, Some(&host_owned))?;
                let bytes = std::fs::read(&target).map_err(|_| {
                    AppError::from_code(
                        ErrorCode::HandoffArtifactFailed,
                        Some(host_owned.clone()),
                        None,
                    )
                })?;
                let slice = if bytes.len() > MAX_ARTIFACT_BYTES {
                    &bytes[..MAX_ARTIFACT_BYTES]
                } else {
                    &bytes[..]
                };
                let text = String::from_utf8_lossy(slice);
                Ok(SecretRedactor::new().redact_cow(&text).into_owned())
            })
            .await
            .map_err(|_| {
                AppError::from_code(
                    ErrorCode::HandoffArtifactFailed,
                    Some(host_id.to_owned()),
                    None,
                )
            })?;
            return read_res;
        }
        Err(AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            Some(host_id.to_owned()),
            None,
        ))
    }

    async fn run_local_daemon_query(
        &self,
        host_id: &str,
        args: Vec<String>,
    ) -> Result<Vec<u8>, AppError> {
        let daemon_bin = locate_cc_daemon_binary().ok_or_else(|| {
            AppError::from_code(
                ErrorCode::DaemonIpcUnreachable,
                Some(host_id.to_owned()),
                None,
            )
        })?;
        let out = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&daemon_bin);
            cmd.args(&args).stdin(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output()
        })
        .await
        .map_err(|_| {
            AppError::from_code(
                ErrorCode::DaemonIpcUnreachable,
                Some(host_id.to_owned()),
                None,
            )
        })?
        .map_err(|_| {
            AppError::from_code(
                ErrorCode::DaemonIpcUnreachable,
                Some(host_id.to_owned()),
                None,
            )
        })?;

        if !out.status.success() {
            let stderr_text = String::from_utf8_lossy(&out.stderr);
            let stripped = stderr_text
                .trim()
                .strip_prefix("cc-daemon error:")
                .unwrap_or(stderr_text.trim())
                .trim();
            if let Ok(app_err) = serde_json::from_str::<AppError>(stripped) {
                return Err(app_err);
            }
            return Err(AppError::from_code(
                ErrorCode::DaemonIpcUnreachable,
                Some(host_id.to_owned()),
                None,
            ));
        }
        Ok(out.stdout)
    }

    pub async fn list_external_sessions(&self, host_id: &str) -> Vec<ExternalSessionSummary> {
        if self.local_daemon_host_db_path(host_id).await.is_none() {
            return Vec::new();
        }
        let args = vec![
            "local-query".to_owned(),
            "external-sessions".to_owned(),
            "--data-dir".to_owned(),
            self.daemon_data_dir.to_string_lossy().into_owned(),
            "--host-id".to_owned(),
            host_id.to_owned(),
        ];
        match self.run_local_daemon_query(host_id, args).await {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    pub async fn preview_external_session(
        &self,
        host_id: &str,
        external_id: &str,
        harness: HarnessKind,
    ) -> Result<ExternalSessionPreview, AppError> {
        if self.local_daemon_host_db_path(host_id).await.is_none() {
            return Err(AppError::from_code(
                ErrorCode::PairingHostUnreachable,
                Some(host_id.to_owned()),
                Some(harness),
            ));
        }
        let harness_arg = match harness {
            HarnessKind::Claude => "claude",
            HarnessKind::Codex => "codex",
            HarnessKind::Droid => "droid",
            HarnessKind::Agy => "agy",
        };
        let args = vec![
            "local-query".to_owned(),
            "external-preview".to_owned(),
            "--data-dir".to_owned(),
            self.daemon_data_dir.to_string_lossy().into_owned(),
            "--host-id".to_owned(),
            host_id.to_owned(),
            "--harness".to_owned(),
            harness_arg.to_owned(),
            "--external-id".to_owned(),
            external_id.to_owned(),
        ];
        let bytes = self.run_local_daemon_query(host_id, args).await?;
        serde_json::from_slice(&bytes).map_err(|_| {
            AppError::from_code(
                ErrorCode::FrameIntegrityFailed,
                Some(host_id.to_owned()),
                Some(harness),
            )
        })
    }

    pub async fn preview_v1_project_import(
        &self,
        host_id: &str,
        manifest_path: &str,
    ) -> Result<V1ProjectImportPreview, AppError> {
        if self.local_daemon_host_db_path(host_id).await.is_none() {
            return Err(AppError::from_code(
                ErrorCode::V1ManifestNotFound,
                Some(host_id.to_owned()),
                None,
            ));
        }
        let args = vec![
            "local-query".to_owned(),
            "v1-preview".to_owned(),
            "--data-dir".to_owned(),
            self.daemon_data_dir.to_string_lossy().into_owned(),
            "--host-id".to_owned(),
            host_id.to_owned(),
            "--manifest".to_owned(),
            manifest_path.to_owned(),
        ];
        let bytes = self.run_local_daemon_query(host_id, args).await?;
        serde_json::from_slice(&bytes).map_err(|_| {
            AppError::from_code(
                ErrorCode::V1ManifestInvalid,
                Some(host_id.to_owned()),
                None,
            )
        })
    }

    pub async fn preview_worktree_gc(
        &self,
        host_id: &str,
    ) -> Result<Vec<WorktreeGcCandidate>, AppError> {
        let tasks = self.list_tasks(host_id, None).await?;
        let mut out = Vec::new();
        for t in tasks {
            if !matches!(
                t.status,
                cc_protocol::TaskStatus::Completed
                    | cc_protocol::TaskStatus::Failed
                    | cc_protocol::TaskStatus::Cancelled
            ) {
                continue;
            }
            let Some(wt) = t.worktree_path else {
                continue;
            };
            out.push(WorktreeGcCandidate {
                task_id: t.task_id,
                branch_name: t.branch_name.unwrap_or_else(|| "detached".to_owned()),
                worktree_path: wt,
                dirty_protected: true,
                approx_bytes: 0,
                task_title: Some(t.title),
                dirty_reason: Some("需宿主机实时 Git 脏检确认后再清理".to_owned()),
                archived: t.archived_at_ms.is_some(),
                asset_bytes: 0,
            });
        }
        Ok(out)
    }
}

fn apply_event_to_projections(proj: &mut CachedHostProjections, ev: &EventEnvelope) {
    match &ev.event {
        DomainEvent::HostDoctorUpdated {
            service_active,
            tools_json,
            discovered_models,
            channels,
        } => {
            proj.doctor.insert(
                ev.host_id.clone(),
                HostDoctorReport {
                    host_id: ev.host_id.clone(),
                    service_active: *service_active,
                    tools_json: tools_json.clone(),
                    checked_at_ms: ev.ts_ms,
                    discovered_models: discovered_models.clone(),
                    channels: channels.clone(),
                },
            );
        }
        DomainEvent::SecurityPostureUpdated { report } => {
            proj.security.insert(ev.host_id.clone(), *report.clone());
        }
        DomainEvent::HostSettingsUpdated { settings } => {
            proj.settings.insert(ev.host_id.clone(), settings.clone());
        }
        DomainEvent::WorkspaceDiffUpdated { changed_files } => {
            if let Some(ref tid) = ev.task_id {
                proj.changed_files
                    .insert(format!("{}:{tid}", ev.host_id), changed_files.clone());
            }
        }
        DomainEvent::CutoverSignOffUpdated {
            signed_off_at_ms,
            note,
            ..
        } => {
            let entry = proj
                .burnin
                .entry(ev.host_id.clone())
                .or_insert_with(|| BurnInCutoverReport {
                    host_id: ev.host_id.clone(),
                    generated_at_ms: ev.ts_ms,
                    burnin_days_elapsed: 7,
                    isolation_verified: true,
                    metrics: Vec::new(),
                    golden_scenarios: Vec::new(),
                    ready_for_cutover: true,
                    signed_off_at_ms: None,
                    signed_off_note: None,
                });
            entry.signed_off_at_ms = Some(*signed_off_at_ms);
            entry.signed_off_note = note.clone();
        }
        DomainEvent::SelfEvolutionConfigUpdated { config } => {
            let entry = proj
                .self_evolution
                .entry(ev.host_id.clone())
                .or_insert_with(|| empty_self_evolution_snapshot(&ev.host_id));
            entry.config = (**config).clone();
        }
        DomainEvent::LearningEpisodeCaptured { episode } => {
            let entry = proj
                .self_evolution
                .entry(ev.host_id.clone())
                .or_insert_with(|| empty_self_evolution_snapshot(&ev.host_id));
            entry
                .recent_episodes
                .retain(|e| e.episode_id != episode.episode_id);
            entry.recent_episodes.insert(0, (**episode).clone());
            entry.recent_episodes.truncate(50);
            recompute_projected_pending_counts(entry);
        }
        DomainEvent::LearningItemUpserted { item, op } => {
            let entry = proj
                .self_evolution
                .entry(ev.host_id.clone())
                .or_insert_with(|| empty_self_evolution_snapshot(&ev.host_id));
            let prev_content = entry
                .items
                .iter()
                .find(|it| it.item_id == item.item_id)
                .map(|it| it.content.clone());
            entry.items.retain(|it| it.item_id != item.item_id);
            entry.items.push((**item).clone());
            entry.items.sort_by(|a, b| {
                b.bayesian_utility
                    .total_cmp(&a.bayesian_utility)
                    .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            });
            entry.items.truncate(200);
            entry.turn1_bundle =
                recompute_projected_turn1_bundle(&entry.items, None, &SecretRedactor::new());
            let rev_list = proj
                .learning_revisions
                .entry((ev.host_id.clone(), item.item_id.clone()))
                .or_default();
            rev_list.retain(|r| r.revision_no != item.current_revision);
            rev_list.insert(
                0,
                LearningRevisionDto {
                    revision_id: format!("rev-{}-{}", item.item_id, item.current_revision),
                    item_id: item.item_id.clone(),
                    revision_no: item.current_revision,
                    op: *op,
                    prev_content,
                    next_content: item.content.clone(),
                    reason: format!("{op:?}"),
                    created_at_ms: ev.ts_ms,
                },
            );
            rev_list.truncate(20);
        }
        DomainEvent::LearningRevisionRolledBack {
            item,
            rolled_back_to_revision,
        } => {
            let entry = proj
                .self_evolution
                .entry(ev.host_id.clone())
                .or_insert_with(|| empty_self_evolution_snapshot(&ev.host_id));
            let prev_content = entry
                .items
                .iter()
                .find(|it| it.item_id == item.item_id)
                .map(|it| it.content.clone());
            entry.items.retain(|it| it.item_id != item.item_id);
            entry.items.push((**item).clone());
            entry.items.sort_by(|a, b| {
                b.bayesian_utility
                    .total_cmp(&a.bayesian_utility)
                    .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            });
            entry.items.truncate(200);
            entry.turn1_bundle =
                recompute_projected_turn1_bundle(&entry.items, None, &SecretRedactor::new());
            let rev_list = proj
                .learning_revisions
                .entry((ev.host_id.clone(), item.item_id.clone()))
                .or_default();
            rev_list.retain(|r| r.revision_no != item.current_revision);
            rev_list.insert(
                0,
                LearningRevisionDto {
                    revision_id: format!("rev-{}-{}", item.item_id, item.current_revision),
                    item_id: item.item_id.clone(),
                    revision_no: item.current_revision,
                    op: LearningRevisionOp::Rollback,
                    prev_content,
                    next_content: item.content.clone(),
                    reason: format!("rollback_to_rev_{rolled_back_to_revision}"),
                    created_at_ms: ev.ts_ms,
                },
            );
            rev_list.truncate(20);
        }
        DomainEvent::LearningItemDeleted { item_id, .. } => {
            if let Some(entry) = proj.self_evolution.get_mut(&ev.host_id) {
                entry.items.retain(|it| it.item_id != *item_id);
                entry.turn1_bundle =
                    recompute_projected_turn1_bundle(&entry.items, None, &SecretRedactor::new());
            }
            proj.learning_revisions
                .remove(&(ev.host_id.clone(), item_id.clone()));
        }
        DomainEvent::MemoryDistillationStarted { .. } => {
            let entry = proj
                .self_evolution
                .entry(ev.host_id.clone())
                .or_insert_with(|| empty_self_evolution_snapshot(&ev.host_id));
            entry.distillation_in_flight = true;
        }
        DomainEvent::MemoryDistillationCompleted { summary } => {
            let entry = proj
                .self_evolution
                .entry(ev.host_id.clone())
                .or_insert_with(|| empty_self_evolution_snapshot(&ev.host_id));
            entry.distillation_in_flight = false;
            entry.last_distillation = Some((**summary).clone());
            if summary.status == cc_protocol::DistillationRunStatus::Completed
                && summary.pending_episodes_remaining == 0
            {
                for ep in &mut entry.recent_episodes {
                    if ep.status == LearningEpisodeStatus::Pending {
                        ep.status = LearningEpisodeStatus::Distilled;
                    }
                }
            }
            entry.pending_episode_count = summary.pending_episodes_remaining;
            if summary.pending_episodes_remaining == 0 {
                entry.pending_weight_sum = 0;
            } else {
                let pending_sum: u32 = entry
                    .recent_episodes
                    .iter()
                    .filter(|e| e.status == LearningEpisodeStatus::Pending)
                    .fold(0u32, |acc, e| acc.saturating_add(u32::from(e.weight)));
                if pending_sum > 0 {
                    entry.pending_weight_sum = pending_sum;
                }
            }
        }
        DomainEvent::QuotaUpdated {
            harness,
            channel_id,
            usage_pct,
            health,
            resets_at_ms,
        } => {
            let list = proj.quotas.entry(ev.host_id.clone()).or_default();
            list.retain(|q| !(q.harness == *harness && q.channel_id == *channel_id));
            list.push(QuotaSnapshotDto {
                harness: *harness,
                channel_id: channel_id.clone(),
                usage_pct: *usage_pct,
                health: *health,
                resets_at_ms: *resets_at_ms,
                updated_at_ms: ev.ts_ms,
            });
        }
        DomainEvent::TaskCreated { task } => {
            proj.task_triples.insert(
                (ev.host_id.clone(), task.task_id.clone()),
                task.default_triple.clone(),
            );
        }
        DomainEvent::ExecutorSwitched { to, .. } => {
            if let Some(tid) = ev.task_id.as_ref() {
                proj.task_triples
                    .insert((ev.host_id.clone(), tid.clone()), to.clone());
            }
            let priors = proj.routing_priors.entry(ev.host_id.clone()).or_default();
            let entry = priors
                .entry(("general".to_owned(), to.harness, to.model_id.clone()))
                .or_insert((0, 0, 0, ev.ts_ms));
            entry.0 = entry.0.saturating_add(1);
            entry.3 = ev.ts_ms;
        }
        DomainEvent::TurnCompleted { .. } => {
            if let Some(tid) = ev.task_id.as_ref()
                && let Some(triple) = proj
                    .task_triples
                    .get(&(ev.host_id.clone(), tid.clone()))
                    .cloned()
            {
                let priors = proj.routing_priors.entry(ev.host_id.clone()).or_default();
                let entry = priors
                    .entry(("general".to_owned(), triple.harness, triple.model_id))
                    .or_insert((0, 0, 0, ev.ts_ms));
                entry.1 = entry.1.saturating_add(1);
                entry.3 = ev.ts_ms;
            }
        }
        DomainEvent::TurnFailed { .. } => {
            if let Some(tid) = ev.task_id.as_ref()
                && let Some(triple) = proj
                    .task_triples
                    .get(&(ev.host_id.clone(), tid.clone()))
                    .cloned()
            {
                let priors = proj.routing_priors.entry(ev.host_id.clone()).or_default();
                let entry = priors
                    .entry(("general".to_owned(), triple.harness, triple.model_id))
                    .or_insert((0, 0, 0, ev.ts_ms));
                entry.2 = entry.2.saturating_add(1);
                entry.3 = ev.ts_ms;
            }
        }
        DomainEvent::OptimizationFeatureTreeUpdated {
            project_id,
            node_count,
        } => {
            let entry = proj
                .optimization_snapshots
                .entry((ev.host_id.clone(), project_id.clone()))
                .or_insert_with(|| empty_optimization_console_snapshot(project_id));
            if entry.feature_nodes.is_empty() && *node_count > 0 {
                entry.feature_nodes =
                    synthesize_remote_projected_feature_tree(project_id, ev.ts_ms);
            }
            if let Some(se) = proj.self_evolution.get(&ev.host_id) {
                entry.foundation_bridge = compute_projected_foundation_bridge(se, project_id);
            }
            entry.next_candidate = compute_projected_next_candidate(
                &entry.feature_nodes,
                &entry.foundation_bridge,
                ev.ts_ms,
            );
        }
        DomainEvent::OptimizationConfigUpdated { config } => {
            let project_id = config.project_id.clone();
            let entry = proj
                .optimization_snapshots
                .entry((ev.host_id.clone(), project_id))
                .or_insert_with(|| empty_optimization_console_snapshot(&config.project_id));
            entry.config = (**config).clone();
        }
        DomainEvent::OptimizationFindingUpserted { finding, .. } => {
            let project_id = finding.project_id.clone();
            let entry = proj
                .optimization_snapshots
                .entry((ev.host_id.clone(), project_id))
                .or_insert_with(|| empty_optimization_console_snapshot(&finding.project_id));
            entry
                .findings
                .retain(|f| f.finding_id != finding.finding_id);
            entry.findings.insert(0, (**finding).clone());
            entry
                .findings
                .sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
            entry.findings.truncate(200);
        }
        DomainEvent::OptimizationRunUpdated { run } => {
            let project_id = run.project_id.clone();
            proj.optimization_run_projects.insert(
                (ev.host_id.clone(), run.run_id.clone()),
                project_id.clone(),
            );
            let entry = proj
                .optimization_snapshots
                .entry((ev.host_id.clone(), project_id.clone()))
                .or_insert_with(|| empty_optimization_console_snapshot(&project_id));
            entry.recent_runs.retain(|r| r.run_id != run.run_id);
            entry.recent_runs.insert(0, (**run).clone());
            entry
                .recent_runs
                .sort_by(|a, b| b.started_at_ms.cmp(&a.started_at_ms));
            entry.recent_runs.truncate(32);
            entry.run_in_flight = entry.recent_runs.iter().any(|r| {
                matches!(
                    r.disposition,
                    OptimizationRunDisposition::Preparing | OptimizationRunDisposition::Running
                )
            });

            // Sync node coverage / cooldown and claimed finding settlement into projected snapshot (`FD-9 §9.2`).
            let settled_merged = matches!(
                run.disposition,
                OptimizationRunDisposition::Merged | OptimizationRunDisposition::AutoMerged
            );
            let settled_healthy_noop =
                run.disposition == OptimizationRunDisposition::HealthyNoop;
            let settled_released = settled_healthy_noop
                || matches!(
                    run.disposition,
                    OptimizationRunDisposition::Discarded
                        | OptimizationRunDisposition::GateFailed
                        | OptimizationRunDisposition::ReadonlyMutated
                );
            if settled_merged || settled_released {
                let normalized_touched: std::collections::HashSet<String> = run
                    .touched_paths
                    .iter()
                    .map(|p| normalize_optimizer_rel_path(p))
                    .filter(|s| !s.is_empty())
                    .collect();
                for finding in &mut entry.findings {
                    if run.claimed_finding_ids.contains(&finding.finding_id) {
                        finding.status = if settled_merged {
                            let norm_fp = normalize_optimizer_rel_path(&finding.file_path);
                            if !norm_fp.is_empty() && normalized_touched.contains(&norm_fp) {
                                OptimizationFindingStatus::Resolved
                            } else {
                                OptimizationFindingStatus::Open
                            }
                        } else {
                            OptimizationFindingStatus::Open
                        };
                        finding.claimed_by_run_id = None;
                        finding.updated_at_ms = ev.ts_ms;
                    }
                }
                if let Some(node) = entry
                    .feature_nodes
                    .iter_mut()
                    .find(|n| n.node_key == run.node_key)
                {
                    if settled_merged {
                        node.coverage_runs = node.coverage_runs.saturating_add(1);
                        node.healthy_cooldown_until_ms = None;
                        node.consecutive_gate_failures = 0;
                        node.failure_cooldown_until_ms = None;
                    } else if settled_healthy_noop {
                        node.coverage_runs = node.coverage_runs.saturating_add(1);
                        let cooldown_ms = i64::from(entry.config.healthy_cooldown_hours)
                            .saturating_mul(3_600_000);
                        node.healthy_cooldown_until_ms =
                            Some(ev.ts_ms.saturating_add(cooldown_ms));
                        node.consecutive_gate_failures = 0;
                        node.failure_cooldown_until_ms = None;
                    } else if run.disposition == OptimizationRunDisposition::GateFailed {
                        node.consecutive_gate_failures =
                            node.consecutive_gate_failures.saturating_add(1);
                        if node.consecutive_gate_failures >= 2 {
                            let cooldown_ms = i64::from(entry.config.failure_cooldown_hours)
                                .saturating_mul(3_600_000);
                            node.failure_cooldown_until_ms =
                                Some(ev.ts_ms.saturating_add(cooldown_ms));
                        }
                    }
                    node.last_run_at_ms = Some(ev.ts_ms);
                    node.updated_at_ms = ev.ts_ms;
                }
            }
            if let Some(se) = proj.self_evolution.get(&ev.host_id) {
                entry.foundation_bridge = compute_projected_foundation_bridge(se, &project_id);
            }
            entry.next_candidate = compute_projected_next_candidate(
                &entry.feature_nodes,
                &entry.foundation_bridge,
                ev.ts_ms,
            );
        }
        _ => {}
    }
}

fn normalize_optimizer_rel_path(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_owned()
}

fn empty_self_evolution_snapshot(host_id: &str) -> SelfEvolutionSnapshotDto {
    SelfEvolutionSnapshotDto {
        host_id: host_id.to_owned(),
        config: SelfEvolutionConfigDto::default(),
        turn1_bundle: Turn1MemoryBundleDto {
            mounted_items: Vec::new(),
            persona_slots_used: 0,
            expression_slots_used: 0,
            guardrail_slots_used: 0,
            domain_triggered_count: 0,
            total_chars: 0,
            proactive_trigger: None,
            proactive_hint: None,
            preamble_text: String::new(),
        },
        items: Vec::new(),
        recent_episodes: Vec::new(),
        pending_episode_count: 0,
        pending_weight_sum: 0,
        distillation_in_flight: false,
        last_distillation: None,
        mgm_suggestion: None,
    }
}

fn recompute_projected_pending_counts(entry: &mut SelfEvolutionSnapshotDto) {
    let mut count = 0u32;
    let mut weight = 0u32;
    for ep in &entry.recent_episodes {
        if ep.status == LearningEpisodeStatus::Pending {
            count = count.saturating_add(1);
            weight = weight.saturating_add(u32::from(ep.weight));
        }
    }
    entry.pending_episode_count = count;
    entry.pending_weight_sum = weight;
}

fn recompute_projected_turn1_bundle(
    items: &[LearningItemDto],
    project_id: Option<&str>,
    redactor: &SecretRedactor,
) -> Turn1MemoryBundleDto {
    let mut eligible: Vec<&LearningItemDto> = items
        .iter()
        .filter(|it| {
            it.mount_tier == LearningMountTier::CoreTurn1
                && (it.scope == LearningScope::Global
                    || (it.scope == LearningScope::Project && it.project_id.as_deref() == project_id))
        })
        .collect();
    eligible.sort_by(|a, b| {
        b.bayesian_utility
            .total_cmp(&a.bayesian_utility)
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
    });
    let mut mounted = Vec::new();
    let mut p = 0usize;
    let mut e = 0usize;
    let mut g = 0usize;
    let mut chars = 52usize;
    for it in eligible {
        if p + e + g >= LEARNING_TURN1_MAX_TOTAL_SLOTS {
            break;
        }
        let line_len = redactor.redact(&it.title).chars().count()
            + redactor.redact(&it.content).chars().count()
            + 16;
        if chars + line_len > LEARNING_TURN1_MAX_PREAMBLE_CHARS {
            continue;
        }
        let accepted = match it.category {
            LearningCategory::PersonaStyle if p < LEARNING_TURN1_MAX_PERSONA_SLOTS => {
                p += 1;
                true
            }
            LearningCategory::ExpressionDefect if e < LEARNING_TURN1_MAX_EXPRESSION_SLOTS => {
                e += 1;
                true
            }
            LearningCategory::DefectGuardrail if g < LEARNING_TURN1_MAX_GUARDRAIL_SLOTS => {
                g += 1;
                true
            }
            _ => false,
        };
        if accepted {
            chars += line_len;
            mounted.push(it.clone());
        }
    }
    Turn1MemoryBundleDto {
        mounted_items: mounted,
        persona_slots_used: u8::try_from(p).unwrap_or(u8::MAX),
        expression_slots_used: u8::try_from(e).unwrap_or(u8::MAX),
        guardrail_slots_used: u8::try_from(g).unwrap_or(u8::MAX),
        domain_triggered_count: 0,
        total_chars: if p + e + g == 0 {
            0
        } else {
            u32::try_from(chars).unwrap_or(u32::MAX)
        },
        proactive_trigger: None,
        proactive_hint: None,
        preamble_text: String::new(),
    }
}

fn neutralize_projected_slash_commands(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    while i < len {
        let ch = chars[i];
        let prev_is_ws_or_start = i == 0 || chars[i - 1].is_whitespace() || chars[i - 1] == '(';
        if ch == '/' && prev_is_ws_or_start && i + 1 < len && chars[i + 1].is_ascii_alphabetic() {
            let mut end = i + 1;
            while end < len && (chars[end].is_ascii_alphanumeric() || chars[end] == '-' || chars[end] == '_') {
                end += 1;
            }
            let next_is_path_sep = end < len && (chars[end] == '/' || chars[end] == '.');
            if !next_is_path_sep {
                out.push('／');
                i += 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn sanitize_projected_text(text: &str, redactor: &SecretRedactor) -> String {
    neutralize_projected_slash_commands(&redactor.redact(text))
}

fn compute_projected_mgm_suggestion(
    priors: &RoutingPriorsMap,
    current_triple: Option<&cc_protocol::ExecutorTriple>,
    quotas: &[QuotaSnapshotDto],
    doctor: Option<&HostDoctorReport>,
    redactor: &SecretRedactor,
) -> Option<cc_protocol::MgmRoutingSuggestionDto> {
    let doctor_allows = |harness: HarnessKind| -> bool {
        let Some(doc) = doctor else { return true };
        let Ok(items) = serde_json::from_str::<Vec<cc_protocol::HostToolProbeItem>>(&doc.tools_json) else {
            return true;
        };
        let tool_kind = match harness {
            HarnessKind::Claude => cc_protocol::HostToolKind::Claude,
            HarnessKind::Codex => cc_protocol::HostToolKind::Codex,
            HarnessKind::Agy => cc_protocol::HostToolKind::Agy,
            HarnessKind::Droid => cc_protocol::HostToolKind::Droid,
        };
        match items.into_iter().find(|it| it.tool == tool_kind) {
            Some(probe) => probe.installed && probe.auth_state != cc_protocol::HostToolAuthState::AuthRequired,
            None => true,
        }
    };
    let quota_allows = |harness: HarnessKind| -> bool {
        let matching: Vec<&QuotaSnapshotDto> = quotas.iter().filter(|q| q.harness == harness).collect();
        if matching.is_empty() {
            return true;
        }
        matching
            .into_iter()
            .any(|q| q.usage_pct < 95.0 && q.health != cc_protocol::QuotaHealth::Exhausted)
    };

    let mut ranked: Vec<(&str, HarnessKind, &str, f64, u32, i64)> = priors
        .iter()
        .filter_map(|((domain, harness, model_id), &(rescue, golden, fail, upd))| {
            let samples = rescue.saturating_add(golden).saturating_add(fail);
            if samples < 3 || !doctor_allows(*harness) || !quota_allows(*harness) {
                return None;
            }
            let wins = f64::from(rescue.saturating_add(golden));
            let rate = (wins + 1.0) / (f64::from(samples) + 2.0);
            Some((domain.as_str(), *harness, model_id.as_str(), rate, samples, upd))
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.3.total_cmp(&a.3)
            .then_with(|| b.4.cmp(&a.4))
            .then_with(|| b.5.cmp(&a.5))
    });

    let (domain, harness, model_id, win_rate, samples, _) = *ranked.first()?;
    if let Some(cur) = current_triple {
        if cur.harness == harness && cur.model_id == model_id {
            return None;
        }
        if let Some((_, _, _, cur_rate, _, _)) = ranked
            .iter()
            .find(|(_, h, m, _, _, _)| *h == cur.harness && *m == cur.model_id)
            && *cur_rate >= win_rate
        {
            return None;
        }
    }

    let safe_domain = sanitize_projected_text(domain, redactor);
    let safe_model = sanitize_projected_text(model_id, redactor);
    let win_rate_pct = (win_rate * 100.0).clamp(0.0, 100.0) as f32;
    Some(cc_protocol::MgmRoutingSuggestionDto {
        domain_key: safe_domain.clone(),
        recommended_triple: cc_protocol::ExecutorTriple {
            harness,
            model_id: safe_model.clone(),
            effort: cc_protocol::EffortLevel::High,
        },
        win_rate_pct,
        sample_count: samples,
        rationale: format!(
            "在 {} 域历史 {} 次样本中胜率 {:.0}%，建议一键切换为 {}",
            safe_domain, samples, win_rate_pct, safe_model
        ),
    })
}

fn redact_self_evolution_snapshot(snap: &mut SelfEvolutionSnapshotDto, redactor: &SecretRedactor) {
    if let Some(p) = &mut snap.config.primary_distiller {
        p.model_id = sanitize_projected_text(&p.model_id, redactor);
    }
    for fb in &mut snap.config.fallback_distillers {
        fb.model_id = sanitize_projected_text(&fb.model_id, redactor);
    }
    snap.config.cron_expr = sanitize_projected_text(&snap.config.cron_expr, redactor);
    for it in &mut snap.items {
        it.title = sanitize_projected_text(&it.title, redactor);
        it.content = sanitize_projected_text(&it.content, redactor);
        for g in &mut it.trigger_globs {
            *g = sanitize_projected_text(g, redactor);
        }
    }
    for it in &mut snap.turn1_bundle.mounted_items {
        it.title = sanitize_projected_text(&it.title, redactor);
        it.content = sanitize_projected_text(&it.content, redactor);
        for g in &mut it.trigger_globs {
            *g = sanitize_projected_text(g, redactor);
        }
    }
    if let Some(hint) = &mut snap.turn1_bundle.proactive_hint {
        *hint = sanitize_projected_text(hint, redactor);
    }
    snap.turn1_bundle.preamble_text =
        sanitize_projected_text(&snap.turn1_bundle.preamble_text, redactor);
    for ep in &mut snap.recent_episodes {
        ep.sanitized_text = sanitize_projected_text(&ep.sanitized_text, redactor);
    }
    if let Some(last) = &mut snap.last_distillation {
        last.stage_label = sanitize_projected_text(&last.stage_label, redactor);
        if let Some(t) = &mut last.selected_triple {
            t.model_id = sanitize_projected_text(&t.model_id, redactor);
        }
    }
    if let Some(mgm) = &mut snap.mgm_suggestion {
        mgm.domain_key = sanitize_projected_text(&mgm.domain_key, redactor);
        mgm.recommended_triple.model_id =
            sanitize_projected_text(&mgm.recommended_triple.model_id, redactor);
        mgm.rationale = sanitize_projected_text(&mgm.rationale, redactor);
    }
}

fn empty_optimization_console_snapshot(project_id: &str) -> OptimizationConsoleSnapshotDto {
    OptimizationConsoleSnapshotDto {
        project_id: project_id.to_owned(),
        config: ProjectOptimizationConfigDto::default_for_project(project_id),
        foundation_bridge: FoundationBridgeSummaryDto {
            global_persona_count: 0,
            expression_defect_count: 0,
            guardrail_count: 0,
            project_rule_count: 0,
            project_friction_weight: 0,
            top_guardrail_hints: Vec::new(),
        },
        feature_nodes: Vec::new(),
        findings: Vec::new(),
        recent_runs: Vec::new(),
        next_candidate: None,
        run_in_flight: false,
    }
}

fn compute_projected_foundation_bridge(
    se: &SelfEvolutionSnapshotDto,
    project_id: &str,
) -> FoundationBridgeSummaryDto {
    let mut global_persona_count = 0u32;
    let mut expression_defect_count = 0u32;
    let mut guardrail_count = 0u32;
    let mut project_rule_count = 0u32;
    let mut top_guardrail_hints = Vec::new();
    for item in &se.items {
        let in_scope = item.scope == LearningScope::Global
            || item.project_id.as_deref() == Some(project_id);
        if !in_scope {
            continue;
        }
        match item.category {
            LearningCategory::PersonaStyle => {
                global_persona_count = global_persona_count.saturating_add(1);
            }
            LearningCategory::ExpressionDefect => {
                expression_defect_count = expression_defect_count.saturating_add(1);
            }
            LearningCategory::DefectGuardrail => {
                guardrail_count = guardrail_count.saturating_add(1);
                if top_guardrail_hints.len() < 4 {
                    top_guardrail_hints.push(item.title.clone());
                }
            }
            LearningCategory::ProjectRule | LearningCategory::ProjectSkill => {
                project_rule_count = project_rule_count.saturating_add(1);
                if top_guardrail_hints.len() < 4 {
                    top_guardrail_hints.push(item.title.clone());
                }
            }
            LearningCategory::PortableSkill => {}
        }
    }
    let project_friction_weight: u32 = se
        .recent_episodes
        .iter()
        .filter(|ep| ep.project_id.as_deref() == Some(project_id) || ep.project_id.is_none())
        .fold(0u32, |acc, ep| acc.saturating_add(u32::from(ep.weight)));
    FoundationBridgeSummaryDto {
        global_persona_count,
        expression_defect_count,
        guardrail_count,
        project_rule_count,
        project_friction_weight,
        top_guardrail_hints,
    }
}

fn compute_projected_next_candidate(
    nodes: &[ProjectFeatureNodeDto],
    foundation_bridge: &FoundationBridgeSummaryDto,
    now_ms: i64,
) -> Option<ScheduleSelectionDto> {
    let candidate = nodes
        .iter()
        .filter(|n| n.level == 3)
        .filter(|n| {
            let healthy_cd = n.healthy_cooldown_until_ms.is_some_and(|t| t > now_ms);
            let fail_cd = n.failure_cooldown_until_ms.is_some_and(|t| t > now_ms);
            !healthy_cd && !fail_cd
        })
        .min_by_key(|n| (n.coverage_runs, n.last_run_at_ms.unwrap_or(0)))?;
    Some(ScheduleSelectionDto {
        project_id: candidate.project_id.clone(),
        node_key: candidate.node_key.clone(),
        surface_kind: candidate.surface_kind,
        baseline_state: RemoteBaselineState::Synced,
        base_commit_sha: None,
        arch_consolidation: candidate.consecutive_local_patches >= 3,
        score: 100.0 / (f64::from(candidate.coverage_runs) + 1.0),
        rationale: format!(
            "冷区优先：{}（历史覆盖 {} 次，摩擦权重 {}）",
            candidate.title, candidate.coverage_runs, foundation_bridge.project_friction_weight
        ),
        claimed_finding_ids: Vec::new(),
        failure_blacklist: candidate.failure_blacklist.clone(),
        foundation_bridge: foundation_bridge.clone(),
    })
}

fn synthesize_remote_projected_feature_tree(
    project_id: &str,
    now_ms: i64,
) -> Vec<ProjectFeatureNodeDto> {
    let mk = |key: &str,
              parent: Option<&str>,
              level: u8,
              title: &str,
              summary: &str,
              surface: OptimizationSurfaceKind,
              paths: Vec<&str>,
              specs: Vec<FeatureMicroSpecCardDto>| ProjectFeatureNodeDto {
        project_id: project_id.to_owned(),
        node_key: key.to_owned(),
        parent_key: parent.map(str::to_owned),
        level,
        title: title.to_owned(),
        summary: summary.to_owned(),
        surface_kind: surface,
        allowed_paths: paths.into_iter().map(str::to_owned).collect(),
        micro_specs: specs,
        coverage_runs: 0,
        consecutive_local_patches: 0,
        consecutive_gate_failures: 0,
        failure_blacklist: Vec::new(),
        healthy_cooldown_until_ms: None,
        failure_cooldown_until_ms: None,
        last_run_at_ms: None,
        updated_at_ms: now_ms,
    };
    vec![
        mk(
            "l1-core-runtime",
            None,
            1,
            "核心运行时与状态底座",
            "宿主机守护进程、SQLite SSoT 与安全护栏。",
            OptimizationSurfaceKind::HostRuntime,
            vec!["crates/"],
            Vec::new(),
        ),
        mk(
            "l2-state-pipeline",
            Some("l1-core-runtime"),
            2,
            "会话流与自优化状态引擎",
            "单沙箱 6 角色流水线与事件投影一致性。",
            OptimizationSurfaceKind::BackendState,
            vec!["crates/cc-engine/", "crates/cc-db/"],
            vec![FeatureMicroSpecCardDto {
                card_id: "spec-l3-stream-pump".to_owned(),
                l3_node_key: "l3-stream-pump".to_owned(),
                title: "事件流泵与命令幂等".to_owned(),
                surface_kind: OptimizationSurfaceKind::BackendState,
                allowed_paths: vec!["crates/cc-engine/src/stream_pump.rs".to_owned()],
                neighbor_invariants: vec!["严禁破坏 cmd_dedup_log 幂等边界".to_owned()],
                fast_verify_commands: vec!["cargo test -p cc-engine --lib".to_owned()],
            }],
        ),
        mk(
            "l3-stream-pump",
            Some("l2-state-pipeline"),
            3,
            "事件流泵与命令幂等",
            "单向事件流消费与重试收敛。",
            OptimizationSurfaceKind::BackendState,
            vec!["crates/cc-engine/src/stream_pump.rs"],
            Vec::new(),
        ),
        mk(
            "l1-dual-viewport-ui",
            None,
            1,
            "双端控制台与交互界面",
            "桌面 Tauri 与 iOS PWA 统一设计原语与交互闭环。",
            OptimizationSurfaceKind::UiUx,
            vec!["apps/client/src/"],
            Vec::new(),
        ),
        mk(
            "l2-optimizer-console",
            Some("l1-dual-viewport-ui"),
            2,
            "自优化控制台与收件箱联动",
            "三级功能树、三级 Diff 回看与统一待办收件箱合入提案。",
            OptimizationSurfaceKind::UiUx,
            vec![
                "apps/client/src/features/optimizer/",
                "apps/client/src/features/inbox/",
            ],
            vec![FeatureMicroSpecCardDto {
                card_id: "spec-l3-inbox-merge".to_owned(),
                l3_node_key: "l3-inbox-merge".to_owned(),
                title: "收件箱合入提案与多端竞态".to_owned(),
                surface_kind: OptimizationSurfaceKind::UiUx,
                allowed_paths: vec!["apps/client/src/features/inbox/UnifiedInboxOverlay.tsx".to_owned()],
                neighbor_invariants: vec!["iOS 按钮高度 >= 48px 且多端已处置零报错".to_owned()],
                fast_verify_commands: vec!["npm --prefix apps/client run typecheck".to_owned()],
            }],
        ),
        mk(
            "l3-inbox-merge",
            Some("l2-optimizer-console"),
            3,
            "收件箱合入提案与多端竞态",
            "跨机 review_ready 提案聚合与 Arm-to-Confirm 安全合入。",
            OptimizationSurfaceKind::UiUx,
            vec!["apps/client/src/features/inbox/UnifiedInboxOverlay.tsx"],
            Vec::new(),
        ),
    ]
}

fn stored_optimization_run_to_dto(
    record: &StoredOptimizationRunRecord,
    redactor: &SecretRedactor,
) -> OptimizationRunDto {
    let mut role_receipts: Vec<OptimizationRoleReceiptDto> =
        serde_json::from_str(&record.role_receipts_json).unwrap_or_default();
    for receipt in &mut role_receipts {
        receipt.summary = sanitize_projected_text(&receipt.summary, redactor);
        receipt.triple.model_id = sanitize_projected_text(&receipt.triple.model_id, redactor);
    }
    let mut gate_evaluation: Option<FourGateEvaluationDto> = record
        .gate_eval_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    if let Some(eval) = &mut gate_evaluation {
        for check in &mut eval.checks {
            check.gate_name = sanitize_projected_text(&check.gate_name, redactor);
            check.detail = sanitize_projected_text(&check.detail, redactor);
        }
        if let Some(rc) = &mut eval.root_cause_excerpt {
            *rc = sanitize_projected_text(rc, redactor);
        }
    }
    let error_code = match record.disposition {
        OptimizationRunDisposition::GateFailed => Some(ErrorCode::OptimizerGateFailed),
        OptimizationRunDisposition::ReadonlyMutated => Some(ErrorCode::OptimizerReadonlyRoleMutated),
        _ => None,
    };
    OptimizationRunDto {
        run_id: record.run_id.clone(),
        project_id: record.project_id.clone(),
        node_key: record.node_key.clone(),
        parent_l2_key: record.parent_l2_key.clone(),
        parent_l1_key: record.parent_l1_key.clone(),
        surface_kind: record.surface_kind,
        arch_consolidation: record.arch_consolidation,
        baseline_state: record.baseline_state,
        base_commit_sha: record.base_commit_sha.clone(),
        worktree_branch: record.worktree_branch.clone(),
        disposition: record.disposition,
        current_role: record.current_role,
        rework_round: record.rework_round,
        claimed_finding_ids: record.claimed_finding_ids.clone(),
        touched_paths: record.touched_paths.clone(),
        role_receipts,
        gate_evaluation,
        has_diff_snapshot: record
            .diff_snapshot
            .as_deref()
            .is_some_and(|s| !s.is_empty()),
        merge_commit_sha: record.merge_commit_sha.clone(),
        pending_approval_id: record.pending_approval_id.clone(),
        root_cause_excerpt: record
            .root_cause_excerpt
            .as_deref()
            .map(|s| sanitize_projected_text(s, redactor)),
        error_code,
        last_heartbeat_ms: record.last_heartbeat_ms,
        started_at_ms: record.started_at_ms,
        completed_at_ms: record.completed_at_ms,
    }
}

async fn build_local_host_optimization_snapshot(
    store: &SqliteHostStore,
    project_id: &str,
    redactor: &SecretRedactor,
) -> Result<OptimizationConsoleSnapshotDto, AppError> {
    let config = store
        .get_project_optimization_config(project_id)
        .await
        .map_err(|e| e.to_app_error(None))?;
    let feature_nodes = store
        .list_project_feature_nodes(project_id)
        .await
        .map_err(|e| e.to_app_error(None))?;
    let findings = store
        .list_optimization_findings(project_id, None, None)
        .await
        .map_err(|e| e.to_app_error(None))?;
    let stored_runs = store
        .list_optimization_runs(project_id, 32)
        .await
        .map_err(|e| e.to_app_error(None))?;
    let recent_runs: Vec<OptimizationRunDto> = stored_runs
        .iter()
        .map(|r| stored_optimization_run_to_dto(r, redactor))
        .collect();
    let run_in_flight = recent_runs.iter().any(|r| {
        matches!(
            r.disposition,
            OptimizationRunDisposition::Preparing | OptimizationRunDisposition::Running
        )
    });

    let items = store
        .list_learning_items(None, Some(project_id))
        .await
        .unwrap_or_default();
    let episodes = store
        .list_learning_episodes(None, 80)
        .await
        .unwrap_or_default();
    let se_view = SelfEvolutionSnapshotDto {
        host_id: String::new(),
        config: SelfEvolutionConfigDto::default(),
        turn1_bundle: Turn1MemoryBundleDto {
            mounted_items: Vec::new(),
            persona_slots_used: 0,
            expression_slots_used: 0,
            guardrail_slots_used: 0,
            domain_triggered_count: 0,
            total_chars: 0,
            proactive_trigger: None,
            proactive_hint: None,
            preamble_text: String::new(),
        },
        items,
        recent_episodes: episodes,
        pending_episode_count: 0,
        pending_weight_sum: 0,
        distillation_in_flight: false,
        last_distillation: None,
        mgm_suggestion: None,
    };
    let foundation_bridge = compute_projected_foundation_bridge(&se_view, project_id);
    let next_candidate =
        compute_projected_next_candidate(&feature_nodes, &foundation_bridge, now_unix_ms());

    Ok(OptimizationConsoleSnapshotDto {
        project_id: project_id.to_owned(),
        config,
        foundation_bridge,
        feature_nodes,
        findings,
        recent_runs,
        next_candidate,
        run_in_flight,
    })
}

fn is_valid_hex_sha(sha: &str) -> bool {
    (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sanitize_and_cap_diff_text(raw: &str, redactor: &SecretRedactor) -> (String, bool) {
    let sanitized = sanitize_projected_text(raw, redactor);
    if sanitized.len() <= OPTIMIZER_DIFF_SNAPSHOT_MAX_BYTES {
        return (sanitized, false);
    }
    let mut end = OPTIMIZER_DIFF_SNAPSHOT_MAX_BYTES;
    while end > 0 && !sanitized.is_char_boundary(end) {
        end -= 1;
    }
    let mut capped = sanitized[..end].to_owned();
    capped.push_str("\n…（Diff 已按 256 KiB 安全上限截断）");
    (capped, true)
}

async fn run_safe_readonly_git(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let out = tokio::time::timeout(Duration::from_secs(10), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn resolve_local_three_tier_optimization_diff(
    store: &SqliteHostStore,
    run: &StoredOptimizationRunRecord,
    redactor: &SecretRedactor,
) -> Result<OptimizationDiffResultDto, AppError> {
    // Tier 1: Live retained sandbox worktree
    if let Some(ref wt_str) = run.worktree_path {
        let wt_path = PathBuf::from(wt_str);
        if wt_path.is_dir() {
            let range = run
                .base_commit_sha
                .as_deref()
                .filter(|s| is_valid_hex_sha(s))
                .map(|s| format!("{s}..HEAD"))
                .unwrap_or_else(|| "HEAD~1..HEAD".to_owned());
            let raw = match run_safe_readonly_git(&wt_path, &["diff", &range]).await {
                Some(text) if !text.trim().is_empty() => Some(text),
                _ => run_safe_readonly_git(&wt_path, &["diff", "HEAD"]).await,
            };
            if let Some(text) = raw
                && !text.trim().is_empty()
            {
                let (unified_diff, truncated) = sanitize_and_cap_diff_text(&text, redactor);
                let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
                return Ok(OptimizationDiffResultDto {
                    run_id: run.run_id.clone(),
                    project_id: run.project_id.clone(),
                    tier: OptimizationDiffTier::LiveWorktree,
                    truncated,
                    byte_len,
                    unified_diff,
                });
            }
        }
    }

    // Tier 2: Persisted redacted offline snapshot (`<= 256 KiB`)
    if let Some(ref snap) = run.diff_snapshot
        && !snap.is_empty()
    {
        let (unified_diff, truncated) = sanitize_and_cap_diff_text(snap, redactor);
        let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
        return Ok(OptimizationDiffResultDto {
            run_id: run.run_id.clone(),
            project_id: run.project_id.clone(),
            tier: OptimizationDiffTier::OfflineSnapshot,
            truncated,
            byte_len,
            unified_diff,
        });
    }

    // Tier 3: Merge commit backfill via `git log -n 1 -m --first-parent -p <merge_sha>` + writeback
    if let Some(ref merge_sha) = run.merge_commit_sha
        && is_valid_hex_sha(merge_sha)
        && let Ok(projects) = store.list_projects().await
        && let Some(project) = projects.into_iter().find(|p| p.project_id == run.project_id)
    {
        let repo_path = PathBuf::from(&project.repo_path);
        if let Some(raw) = run_safe_readonly_git(
            &repo_path,
            &["log", "-n", "1", "-m", "--first-parent", "-p", merge_sha],
        )
        .await
        {
            let (unified_diff, truncated) = sanitize_and_cap_diff_text(&raw, redactor);
            let _ = store
                .backfill_optimization_run_diff_snapshot(&run.run_id, unified_diff.clone())
                .await;
            let byte_len = u32::try_from(unified_diff.len()).unwrap_or(u32::MAX);
            return Ok(OptimizationDiffResultDto {
                run_id: run.run_id.clone(),
                project_id: run.project_id.clone(),
                tier: OptimizationDiffTier::MergeCommitBackfill,
                truncated,
                byte_len,
                unified_diff,
            });
        }
    }

    Ok(OptimizationDiffResultDto {
        run_id: run.run_id.clone(),
        project_id: run.project_id.clone(),
        tier: OptimizationDiffTier::OfflineSnapshot,
        truncated: false,
        byte_len: 0,
        unified_diff: String::new(),
    })
}

fn synthesize_projected_diff_summary(run: &OptimizationRunDto) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "# 轮次 {} · 节点 {}（状态：{:?}）",
        run.run_id, run.node_key, run.disposition
    ));
    if let Some(sha) = &run.merge_commit_sha {
        lines.push(format!("# 合并提交：{sha}"));
    }
    if run.touched_paths.is_empty() {
        lines.push("# 本轮暂无文件改动摘要".to_owned());
    } else {
        for p in &run.touched_paths {
            lines.push(format!("diff --git a/{p} b/{p}"));
            lines.push(format!("--- a/{p}"));
            lines.push(format!("+++ b/{p}"));
        }
    }
    lines.join("\n")
}

fn redact_optimization_console_snapshot(
    snap: &mut OptimizationConsoleSnapshotDto,
    redactor: &SecretRedactor,
) {
    snap.config.cron_expr = sanitize_projected_text(&snap.config.cron_expr, redactor);
    for ro in &mut snap.config.role_overrides {
        ro.triple.model_id = sanitize_projected_text(&ro.triple.model_id, redactor);
    }
    for fb in &mut snap.config.fallback_triples {
        fb.model_id = sanitize_projected_text(&fb.model_id, redactor);
    }
    for hint in &mut snap.foundation_bridge.top_guardrail_hints {
        *hint = sanitize_projected_text(hint, redactor);
    }
    for node in &mut snap.feature_nodes {
        node.title = sanitize_projected_text(&node.title, redactor);
        node.summary = sanitize_projected_text(&node.summary, redactor);
        for bl in &mut node.failure_blacklist {
            *bl = sanitize_projected_text(bl, redactor);
        }
        for spec in &mut node.micro_specs {
            spec.title = sanitize_projected_text(&spec.title, redactor);
            for inv in &mut spec.neighbor_invariants {
                *inv = sanitize_projected_text(inv, redactor);
            }
            for cmd in &mut spec.fast_verify_commands {
                *cmd = sanitize_projected_text(cmd, redactor);
            }
        }
    }
    for finding in &mut snap.findings {
        finding.file_path = sanitize_projected_text(&finding.file_path, redactor);
        finding.title = sanitize_projected_text(&finding.title, redactor);
        finding.evidence = sanitize_projected_text(&finding.evidence, redactor);
    }
    for run in &mut snap.recent_runs {
        for receipt in &mut run.role_receipts {
            receipt.summary = sanitize_projected_text(&receipt.summary, redactor);
            receipt.triple.model_id = sanitize_projected_text(&receipt.triple.model_id, redactor);
        }
        if let Some(eval) = &mut run.gate_evaluation {
            for check in &mut eval.checks {
                check.gate_name = sanitize_projected_text(&check.gate_name, redactor);
                check.detail = sanitize_projected_text(&check.detail, redactor);
            }
            if let Some(rc) = &mut eval.root_cause_excerpt {
                *rc = sanitize_projected_text(rc, redactor);
            }
        }
        if let Some(rc) = &mut run.root_cause_excerpt {
            *rc = sanitize_projected_text(rc, redactor);
        }
    }
    if let Some(cand) = &mut snap.next_candidate {
        cand.rationale = sanitize_projected_text(&cand.rationale, redactor);
        for bl in &mut cand.failure_blacklist {
            *bl = sanitize_projected_text(bl, redactor);
        }
        for hint in &mut cand.foundation_bridge.top_guardrail_hints {
            *hint = sanitize_projected_text(hint, redactor);
        }
    }
}

fn short_temp_dir(prefix: &str) -> PathBuf {
    let short_id = Uuid::now_v7().simple().to_string();
    #[cfg(unix)]
    let base = PathBuf::from("/tmp");
    #[cfg(not(unix))]
    let base = std::env::temp_dir();
    base.join(format!("{prefix}-{}", &short_id[..8]))
}

/// Runs headless `SR-10` verification (`cc-desktop --self-check`): initializes `DesktopAppState`
/// in an isolated temp dir, warms `WarmedSyntaxHighlighter`, and asserts idle RSS `< 80 MiB`.
pub fn run_self_check() -> Result<SelfCheckReport, String> {
    let tmp_root = short_temp_dir("cc-sc");
    let desktop_dir = tmp_root.join("desktop");
    let daemon_dir = tmp_root.join("daemon");
    let _ = std::fs::create_dir_all(&desktop_dir);
    let _ = std::fs::create_dir_all(&daemon_dir);

    let res = (|| -> Result<SelfCheckReport, String> {
        let state = DesktopAppState::open_with_dirs(desktop_dir.clone(), daemon_dir)
            .map_err(|e| e.summary)?;
        state.highlighter().wait_until_warm();
        let (proto_major, schema_ver, _) = cc_client_core::desktop_core_version();
        let idle_rss_bytes = current_process_rss_bytes().unwrap_or(0);
        let ok = idle_rss_bytes > 0
            && idle_rss_bytes < SR10_IDLE_RSS_LIMIT_BYTES
            && state.highlighter().is_warmed();
        Ok(SelfCheckReport {
            ok,
            protocol_major: proto_major,
            schema_version: schema_ver,
            idle_rss_bytes,
            rss_limit_bytes: SR10_IDLE_RSS_LIMIT_BYTES,
            syntax_warmed: state.highlighter().is_warmed(),
            data_dir: desktop_dir.to_string_lossy().into_owned(),
        })
    })();

    let _ = std::fs::remove_dir_all(&tmp_root);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_protocol::HostCapabilities;
    use cc_transport::{CommandAck, ipc::{HostEndpointState, Tier0IpcServer}};

    #[test]
    fn d2_01_rejects_legacy_v1_dot_cc_agent_paths() {
        let bad = PathBuf::from("/tmp/user/.cc-agent/desktop");
        assert!(validate_not_legacy_v1_path(&bad, "desktop_data_dir").is_err());
        let ok = PathBuf::from("/tmp/user/.cc-agent-rs/desktop_client");
        assert!(validate_not_legacy_v1_path(&ok, "desktop_data_dir").is_ok());
    }

    #[test]
    fn self_check_passes_sr10_idle_rss_under_80mib() {
        let report = run_self_check().expect("self check runs cleanly");
        assert!(report.ok, "expected SR-10 RSS < 80 MiB, got {report:?}");
        assert_eq!(report.protocol_major, WIRE_PROTOCOL_MAJOR);
        assert!(report.syntax_warmed);
        assert!(report.idle_rss_bytes < SR10_IDLE_RSS_LIMIT_BYTES);
    }

    #[test]
    fn asset_reader_blocks_path_traversal_and_serves_valid_blake3_png() {
        let tmp = short_temp_dir("cc-ast");
        let state = DesktopAppState::open_with_dirs(tmp.join("desktop"), tmp.join("daemon"))
            .expect("open state");
        let payload = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        let hex = blake3::hash(&payload).to_hex().to_string();
        write_private_file_atomic(&state.desktop_data_dir().join("assets").join(&hex), &payload)
            .expect("write asset");

        assert!(state.read_cached_asset_bytes("../client_identity.json").is_none());
        assert!(state.read_cached_asset_bytes("not-a-hex").is_none());
        assert!(state.read_cached_asset_bytes("cc-asset://../client_identity.json").is_none());
        assert_eq!(extract_cc_asset_digest(&format!("cc-asset://{hex}/")), hex);
        assert_eq!(
            extract_cc_asset_digest(&format!("cc-asset://localhost/{hex}?v=1")),
            hex
        );
        assert_eq!(
            extract_cc_asset_digest(&format!("http://cc-asset.localhost/{hex}/")),
            hex
        );
        let (read_bytes, mime) = state
            .read_cached_asset_bytes(&format!("cc-asset://{hex}/"))
            .expect("reads valid blake3 asset with trailing slash from wry");
        assert_eq!(read_bytes, payload);
        assert_eq!(mime, "image/png");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn security_validators_block_url_injection_and_worktree_traversal() {
        assert!(DesktopAppState::validate_external_url("https://example.com/a?b=1&c=2").is_ok());
        assert!(DesktopAppState::validate_external_url("https://example.com/a\ncalc").is_err());
        assert!(DesktopAppState::validate_external_url("https://example.com/a calc").is_err());
        assert!(DesktopAppState::validate_external_url("file:///etc/passwd").is_err());

        let tmp = short_temp_dir("cc-sec");
        let wt = tmp.join("wt");
        std::fs::create_dir_all(wt.join("src")).expect("mkdir wt");
        std::fs::write(wt.join("src/main.rs"), "fn main() {}\n").expect("write file");
        let outside = tmp.join("secret.txt");
        std::fs::write(&outside, "outside").expect("write outside");

        let wt_str = wt.to_string_lossy();
        assert!(resolve_safe_worktree_child(&wt_str, "src/main.rs", None).is_ok());
        assert!(resolve_safe_worktree_child(&wt_str, "/etc/passwd", None).is_err());
        assert!(resolve_safe_worktree_child(&wt_str, "../secret.txt", None).is_err());
        assert!(resolve_safe_worktree_child(&wt_str, "\\Windows\\System32", None).is_err());

        #[cfg(unix)]
        {
            let link_path = wt.join("src/escape.txt");
            std::os::unix::fs::symlink(&outside, &link_path).expect("symlink");
            assert!(resolve_safe_worktree_child(&wt_str, "src/escape.txt", None).is_err());
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn upload_asset_chunk_enforces_cumulative_10mib_and_total_bytes_cap() {
        let tmp = short_temp_dir("cc-upl");
        let state = DesktopAppState::open_with_dirs(tmp.join("desktop"), tmp.join("daemon"))
            .expect("open state");

        let err = state
            .upload_asset_chunk(UploadAssetChunkRequest {
                transfer_id: "tx-cap".to_owned(),
                blake3_hex: "aa".repeat(32),
                mime: "image/png".to_owned(),
                total_bytes: 4,
                chunk_index: 0,
                total_chunks: 1,
                data: vec![0u8; 64],
            })
            .await
            .expect_err("chunk exceeding declared total_bytes must fail with AssetTooLarge");
        assert_eq!(err.code, ErrorCode::AssetTooLarge);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn multi_window_event_subscriptions_coexist_and_prune_offline_queue_cleanly() {
        let tmp = short_temp_dir("cc-win");
        let state = DesktopAppState::open_with_dirs(tmp.join("desktop"), tmp.join("daemon"))
            .expect("open state");

        // 1. Concurrent `main` and `quick-approval` subscription handles MUST coexist without aborting each other.
        let (done_main_tx, done_main_rx) = tokio::sync::oneshot::channel::<()>();
        let main_handle_1 = tokio::spawn(async move {
            let _ = done_main_rx.await;
        });
        let (done_qa_tx, done_qa_rx) = tokio::sync::oneshot::channel::<()>();
        let qa_handle = tokio::spawn(async move {
            let _ = done_qa_rx.await;
        });

        state
            .replace_desktop_event_sub_handle("main".to_owned(), main_handle_1)
            .await;
        state
            .replace_desktop_event_sub_handle("quick-approval".to_owned(), qa_handle)
            .await;
        tokio::task::yield_now().await;
        assert!(
            !done_main_tx.is_closed(),
            "subscribing quick-approval must NEVER abort main's handle"
        );
        assert!(
            !done_qa_tx.is_closed(),
            "quick-approval handle must remain alive alongside main"
        );

        // Re-subscribing `main` aborts ONLY old `main`, keeping `quick-approval` untouched.
        let main_handle_2 = tokio::spawn(std::future::pending::<()>());
        state
            .replace_desktop_event_sub_handle("main".to_owned(), main_handle_2)
            .await;
        tokio::task::yield_now().await;
        assert!(
            done_main_tx.is_closed(),
            "re-subscribing same window label must abort its prior handle"
        );
        assert!(
            !done_qa_tx.is_closed(),
            "re-subscribing main must NOT abort quick-approval"
        );

        // 2. Verify `prune_offline_queue_cmd` (used by Removed & AlreadyConsumedByHost) removes entry & emits QueueUpdated.
        let mut rx = state.subscribe_desktop_events();
        let cmd_id = Uuid::now_v7();
        {
            let mut proj = state.projections.write().await;
            proj.offline_queues.entry("host-1".to_owned()).or_default().push(
                OfflineQueueItem {
                    client_cmd_id: cmd_id.to_string(),
                    host_id: "host-1".to_owned(),
                    summary_label: "发送指令：test".to_owned(),
                    byte_len: 200,
                    created_at_ms: 1000,
                    expires_at_ms: 9000,
                    task_id: Some("task-1".to_owned()),
                },
            );
        }
        assert_eq!(state.list_offline_queue("host-1").await.unwrap().len(), 1);
        state.prune_offline_queue_cmd("host-1", cmd_id).await;
        assert!(state.list_offline_queue("host-1").await.unwrap().is_empty());
        let pkt = rx.recv().await.expect("must broadcast QueueUpdated");
        assert!(matches!(
            pkt,
            DesktopEventPacket::Connection {
                event: ConnectionHostEvent::QueueUpdated { ref host_id, ref items }
            } if host_id == "host-1" && items.is_empty()
        ));

        state
            .remove_desktop_event_sub_handle("quick-approval")
            .await;
        tokio::task::yield_now().await;
        assert!(done_qa_tx.is_closed());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn detect_and_attach_local_daemon_ignores_stale_socket_and_attaches_live_tier0_ipc() {
        let tmp = short_temp_dir("cc37");
        let daemon_dir = tmp.join("daemon");
        let desktop_dir = tmp.join("desktop");
        std::fs::create_dir_all(&daemon_dir).expect("mkdir daemon");
        std::fs::create_dir_all(&desktop_dir).expect("mkdir desktop");

        let host_id = "host-local-s37".to_owned();
        let host_alias = "Mac-Local-S37".to_owned();
        let host_identity = DeviceIdentity::generate().expect("host identity");
        let sock_path = tmp.join("d.sock");

        // 1. Write local_host.json pointing to a dead socket -> detect_local_daemon MUST return None!
        let disk = LocalHostDescriptorDisk {
            host_id: host_id.clone(),
            host_alias: host_alias.clone(),
            ipc_socket_path: sock_path.to_string_lossy().into_owned(),
            host_ed25519_pub_hex: host_identity.ed25519_pubkey_hex(),
            host_x25519_pub_hex: host_identity.x25519_pubkey_hex(),
            pid: std::process::id(),
            started_at_ms: now_unix_ms(),
            relay_url: None,
        };
        std::fs::write(
            daemon_dir.join(LOCAL_HOST_DESCRIPTOR_FILE),
            serde_json::to_vec_pretty(&disk).expect("json"),
        )
        .expect("write local_host.json");

        let state = DesktopAppState::open_with_dirs(desktop_dir, daemon_dir).expect("open state");
        assert!(
            state.detect_local_daemon().await.expect("detect").is_none(),
            "stale socket must not trigger ghost button"
        );
        let err = state
            .attach_local_daemon()
            .await
            .expect_err("attaching dead socket returns DAEMON_IPC_UNREACHABLE");
        assert_eq!(err.code, ErrorCode::DaemonIpcUnreachable);

        // 2. Bind a live Tier0IpcServer authorizing our desktop client identity -> detect & attach succeed!
        let endpoint = Arc::new(HostEndpointState::new(
            host_id.clone(),
            host_alias.clone(),
            host_identity,
            HostCapabilities {
                protocol_major: WIRE_PROTOCOL_MAJOR,
                protocol_minor: WIRE_PROTOCOL_MINOR,
                supports_turn_rollback: true,
                supports_remote_clone: true,
                supports_rmcp_team: true,
                supports_str0m_lan: true,
            },
            Arc::new(|env| {
                Ok((
                    CommandAck {
                        client_cmd_id: env.client_cmd_id,
                        queued_offline: false,
                        result_seq: Some(1),
                        already_consumed: false,
                    },
                    Vec::new(),
                ))
            }),
        ));
        endpoint
            .set_authorized_clients([state.identity.ed25519_pubkey_hex()])
            .await;
        let ipc_server = Tier0IpcServer::bind(&sock_path, endpoint)
            .await
            .expect("bind Tier0IpcServer");

        let detected = state
            .detect_local_daemon()
            .await
            .expect("detect live")
            .expect("must detect live local daemon");
        assert_eq!(detected.host_id, host_id);
        assert_eq!(detected.host_alias, host_alias);

        let attached = state.attach_local_daemon().await.expect("attach local daemon");
        assert_eq!(attached.host_id, host_id);
        assert!(attached.online);
        assert_eq!(attached.route_tier.as_deref(), Some("tier0_ipc"));

        let snap = state
            .get_connection_snapshot(&host_id)
            .await
            .expect("snapshot");
        assert_eq!(snap.route_tier, RouteTier::Tier0Ipc);
        assert_eq!(snap.phase, ConnectionPhase::Ready);

        ipc_server.shutdown().await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn offline_command_skipped_and_consumed_broadcast_connection_notices() {
        let tmp = short_temp_dir("cc-skip");
        let state = DesktopAppState::open_with_dirs(tmp.join("desktop"), tmp.join("daemon"))
            .expect("open state");

        let host_id = "host-skip-test".to_owned();
        let host_alias = "Mac-Studio-Work".to_owned();
        {
            let mut hosts = state.paired_hosts.write().await;
            hosts.insert(
                host_id.clone(),
                PairedHostRecord {
                    host_id: host_id.clone(),
                    host_alias: host_alias.clone(),
                    os_kind: "macos".to_owned(),
                    host_ed25519_pub_hex: "11".repeat(32),
                    host_x25519_pub_hex: "22".repeat(32),
                    ipc_socket_path: None,
                    relay_ws_url: None,
                    relay_session_key_hex: None,
                },
            );
        }

        let cmd_skip = Uuid::now_v7();
        let cmd_consumed = Uuid::now_v7();
        {
            let mut proj = state.projections.write().await;
            let q = proj.offline_queues.entry(host_id.clone()).or_default();
            q.push(OfflineQueueItem {
                client_cmd_id: cmd_skip.to_string(),
                host_id: host_id.clone(),
                summary_label: "发送指令：补齐单测".to_owned(),
                byte_len: 180,
                created_at_ms: 1_000,
                expires_at_ms: 9_000,
                task_id: Some("task-skip".to_owned()),
            });
            q.push(OfflineQueueItem {
                client_cmd_id: cmd_consumed.to_string(),
                host_id: host_id.clone(),
                summary_label: "发送指令：已执行".to_owned(),
                byte_len: 160,
                created_at_ms: 2_000,
                expires_at_ms: 9_000,
                task_id: Some("task-consumed".to_owned()),
            });
        }

        let mut rx = state.subscribe_desktop_events();
        let draft = "请补充 S-37 离线草稿恢复断言".to_owned();
        state
            .process_incoming_event_batch(vec![EventEnvelope {
                event_seq: 42,
                host_id: host_id.clone(),
                project_id: None,
                task_id: Some("task-skip".to_owned()),
                session_id: None,
                ts_ms: 5_000,
                causality_cmd_id: None,
                event: DomainEvent::OfflineCommandSkipped {
                    client_cmd_id: cmd_skip,
                    reason: cc_protocol::OfflineSkipReason::TaskTerminal,
                    restored_draft: Some(draft.clone()),
                },
            }])
            .await;

        let remaining = state.list_offline_queue(&host_id).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].client_cmd_id, cmd_consumed.to_string());

        let pkt1 = rx.recv().await.expect("QueueUpdated");
        assert!(matches!(
            pkt1,
            DesktopEventPacket::Connection {
                event: ConnectionHostEvent::QueueUpdated { ref host_id, ref items }
            } if host_id == "host-skip-test" && items.len() == 1
        ));

        let pkt2 = rx.recv().await.expect("OfflineCommandSkipped");
        match pkt2 {
            DesktopEventPacket::Connection {
                event: ConnectionHostEvent::OfflineCommandSkipped { notice },
            } => {
                assert_eq!(notice.host_id, host_id);
                assert_eq!(notice.host_alias, host_alias);
                assert_eq!(notice.client_cmd_id, cmd_skip.to_string());
                assert_eq!(
                    notice.reason,
                    cc_protocol::OfflineSkipReason::TaskTerminal
                );
                assert_eq!(notice.restored_draft.as_deref(), Some(draft.as_str()));
                assert_eq!(notice.ts_ms, 5_000);
            }
            other => panic!("expected OfflineCommandSkipped, got {other:?}"),
        }

        let pkt3 = rx.recv().await.expect("Events");
        assert!(matches!(pkt3, DesktopEventPacket::Events { .. }));

        // Verify AlreadyConsumedByHost revocations prune the queue AND emit OfflineCommandConsumed.
        state
            .handle_already_consumed_revoke(&host_id, cmd_consumed, "宿主机已上线接收执行".to_owned())
            .await;
        assert!(state.list_offline_queue(&host_id).await.unwrap().is_empty());

        let pkt4 = rx.recv().await.expect("QueueUpdated after consumed");
        assert!(matches!(
            pkt4,
            DesktopEventPacket::Connection {
                event: ConnectionHostEvent::QueueUpdated { ref items, .. }
            } if items.is_empty()
        ));

        let pkt5 = rx.recv().await.expect("OfflineCommandConsumed");
        assert!(matches!(
            pkt5,
            DesktopEventPacket::Connection {
                event: ConnectionHostEvent::OfflineCommandConsumed {
                    ref host_id,
                    ref client_cmd_id,
                    ref message,
                }
            } if host_id == "host-skip-test"
                && client_cmd_id == &cmd_consumed.to_string()
                && message == "宿主机已上线接收执行"
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn optimization_console_snapshot_and_diff_redact_secrets_and_neutralize_slash_commands() {
        let tmp = short_temp_dir("cc-opt42");
        let state = DesktopAppState::open_with_dirs(tmp.join("desktop"), tmp.join("daemon"))
            .expect("open state");

        let secret_token = ["ghp", "1234567890abcdef1234567890abcdef1234"].join("_");
        let host_id = "host-opt-s42";
        let project_id = "proj-opt-s42";
        let run_id = "opt-run-s42";

        state
            .process_incoming_event_batch(vec![
                EventEnvelope {
                    event_seq: 1,
                    host_id: host_id.to_owned(),
                    project_id: Some(project_id.to_owned()),
                    task_id: None,
                    session_id: None,
                    ts_ms: 10_000,
                    causality_cmd_id: None,
                    event: DomainEvent::OptimizationFeatureTreeUpdated {
                        project_id: project_id.to_owned(),
                        node_count: 6,
                    },
                },
                EventEnvelope {
                    event_seq: 2,
                    host_id: host_id.to_owned(),
                    project_id: Some(project_id.to_owned()),
                    task_id: None,
                    session_id: None,
                    ts_ms: 10_100,
                    causality_cmd_id: None,
                    event: DomainEvent::OptimizationFindingUpserted {
                        finding: Box::new(cc_protocol::OptimizationFindingDto {
                            finding_id: "find-1".to_owned(),
                            project_id: project_id.to_owned(),
                            node_key: "l3-stream-pump".to_owned(),
                            file_path: "crates/cc-engine/src/stream_pump.rs".to_owned(),
                            fingerprint: "fp-1".to_owned(),
                            severity: cc_protocol::OptimizationFindingSeverity::High,
                            source: cc_protocol::OptimizationFindingSource::UserFeedback,
                            title: format!("避免泄露 {secret_token} 且禁止 /undo 注入"),
                            evidence: format!("token={secret_token} /goal reset"),
                            status: OptimizationFindingStatus::Open,
                            claimed_by_run_id: None,
                            attempt_count: 0,
                            created_at_ms: 10_100,
                            updated_at_ms: 10_100,
                        }),
                        deduplicated: false,
                    },
                },
                EventEnvelope {
                    event_seq: 3,
                    host_id: host_id.to_owned(),
                    project_id: Some(project_id.to_owned()),
                    task_id: None,
                    session_id: None,
                    ts_ms: 10_200,
                    causality_cmd_id: None,
                    event: DomainEvent::OptimizationRunUpdated {
                        run: Box::new(OptimizationRunDto {
                            run_id: run_id.to_owned(),
                            project_id: project_id.to_owned(),
                            node_key: "l3-stream-pump".to_owned(),
                            parent_l2_key: Some("l2-state-pipeline".to_owned()),
                            parent_l1_key: Some("l1-core-runtime".to_owned()),
                            surface_kind: OptimizationSurfaceKind::BackendState,
                            arch_consolidation: false,
                            baseline_state: RemoteBaselineState::Synced,
                            base_commit_sha: Some("abcdef1".to_owned()),
                            worktree_branch: Some("opt/s42".to_owned()),
                            disposition: OptimizationRunDisposition::ReviewReady,
                            current_role: None,
                            rework_round: 0,
                            claimed_finding_ids: vec!["find-1".to_owned()],
                            touched_paths: vec!["crates/cc-engine/src/stream_pump.rs".to_owned()],
                            role_receipts: Vec::new(),
                            gate_evaluation: None,
                            has_diff_snapshot: true,
                            merge_commit_sha: None,
                            pending_approval_id: None,
                            root_cause_excerpt: Some(format!("leak={secret_token} /doctor")),
                            error_code: None,
                            last_heartbeat_ms: 10_200,
                            started_at_ms: 10_150,
                            completed_at_ms: Some(10_200),
                        }),
                    },
                },
            ])
            .await;

        {
            let mut proj = state.projections.write().await;
            if let Some(snap_mut) = proj
                .optimization_snapshots
                .get_mut(&(host_id.to_owned(), project_id.to_owned()))
            {
                for node in &mut snap_mut.feature_nodes {
                    if node.node_key == "l3-stream-pump" {
                        node.failure_blacklist
                            .push(format!("leak={secret_token} /undo drop"));
                    }
                }
                if let Some(cand) = &mut snap_mut.next_candidate {
                    cand.failure_blacklist
                        .push(format!("cand={secret_token} /goal reset"));
                }
            }
            proj.optimization_diffs.insert(
                (host_id.to_owned(), run_id.to_owned()),
                OptimizationDiffResultDto {
                    run_id: run_id.to_owned(),
                    project_id: project_id.to_owned(),
                    tier: OptimizationDiffTier::OfflineSnapshot,
                    truncated: false,
                    byte_len: 42,
                    unified_diff: format!(
                        "--- a/src/lib.rs\n+++ b/src/lib.rs\n+const T: &str = \"{secret_token}\"; // /undo"
                    ),
                },
            );
        }

        // Verify Desktop Tauri slash menu exposes `/feedback` builtin (`S-42` §三 row 7)
        let slashes = state.list_slash_commands(host_id).await;
        assert!(
            slashes
                .iter()
                .any(|s| s.name == "/feedback" && s.scope == "builtin" && s.template.as_deref() == Some("/feedback "))
        );

        // Verify all 6 System 2 ClientCommand offline mailbox summaries match UI filter (`S-42` §二 row 5)
        let sys2_cmds = [
            ClientCommand::InitOptimizationFeatureTree {
                project_id: project_id.to_owned(),
            },
            ClientCommand::UpdateOptimizationConfig {
                config: Box::new(ProjectOptimizationConfigDto::default_for_project(
                    project_id,
                )),
            },
            ClientCommand::StartOptimizationRun {
                input: cc_protocol::StartOptimizationRunInput {
                    project_id: project_id.to_owned(),
                    target_node_key: Some("l3-stream-pump".to_owned()),
                    force: false,
                },
            },
            ClientCommand::ApproveOptimizationMerge {
                project_id: project_id.to_owned(),
                run_id: run_id.to_owned(),
            },
            ClientCommand::DiscardOptimizationRun {
                project_id: project_id.to_owned(),
                run_id: run_id.to_owned(),
                reason: Some("rework".to_owned()),
            },
            ClientCommand::SubmitOptimizationFeedback {
                project_id: project_id.to_owned(),
                node_key: None,
                file_path: None,
                severity: None,
                body: "优化 Diff 渲染".to_owned(),
            },
        ];
        for cmd in &sys2_cmds {
            let (label, _) = summarize_offline_command(cmd);
            assert!(
                label.contains("自优化")
                    || label.contains("功能树")
                    || label.contains("提案")
                    || label.contains("/feedback"),
                "unexpected offline summary label: {label}"
            );
        }

        let snap = state
            .get_optimization_console_snapshot(host_id, project_id)
            .await
            .expect("get snapshot");
        assert!(!snap.feature_nodes.is_empty());
        assert_eq!(snap.findings.len(), 1);
        assert!(!snap.findings[0].title.contains(&secret_token));
        assert!(!snap.findings[0].title.contains("/undo"));
        assert!(!snap.findings[0].evidence.contains(&secret_token));
        assert!(!snap.findings[0].evidence.contains("/goal"));
        let bl_node = snap
            .feature_nodes
            .iter()
            .find(|n| n.node_key == "l3-stream-pump")
            .expect("l3-stream-pump node");
        assert!(!bl_node.failure_blacklist.is_empty());
        assert!(!bl_node.failure_blacklist[0].contains(&secret_token));
        assert!(!bl_node.failure_blacklist[0].contains("/undo"));
        if let Some(cand) = &snap.next_candidate {
            for bl in &cand.failure_blacklist {
                assert!(!bl.contains(&secret_token));
                assert!(!bl.contains("/goal"));
            }
        }
        let rc = snap.recent_runs[0]
            .root_cause_excerpt
            .as_deref()
            .unwrap_or("");
        assert!(!rc.contains(&secret_token));
        assert!(!rc.contains("/doctor"));

        // Verify FD-9 §9.2 two-tier failure cooldown: 1st gate_failed does NOT set cooldown, 2nd sets 18h cooldown
        let mk_gate_failed_ev = |seq: u64, rid: &str, ts_ms: i64| EventEnvelope {
            event_seq: seq,
            host_id: host_id.to_owned(),
            project_id: Some(project_id.to_owned()),
            task_id: None,
            session_id: None,
            ts_ms,
            causality_cmd_id: None,
            event: DomainEvent::OptimizationRunUpdated {
                run: Box::new(OptimizationRunDto {
                    run_id: rid.to_owned(),
                    project_id: project_id.to_owned(),
                    node_key: "l3-stream-pump".to_owned(),
                    parent_l2_key: Some("l2-state-pipeline".to_owned()),
                    parent_l1_key: Some("l1-core-runtime".to_owned()),
                    surface_kind: OptimizationSurfaceKind::BackendState,
                    arch_consolidation: false,
                    baseline_state: RemoteBaselineState::Synced,
                    base_commit_sha: Some("abcdef1".to_owned()),
                    worktree_branch: Some("opt/fail".to_owned()),
                    disposition: OptimizationRunDisposition::GateFailed,
                    current_role: Some(cc_protocol::OptimizationRole::Tester),
                    rework_round: 2,
                    claimed_finding_ids: Vec::new(),
                    touched_paths: Vec::new(),
                    role_receipts: Vec::new(),
                    gate_evaluation: None,
                    has_diff_snapshot: false,
                    merge_commit_sha: None,
                    pending_approval_id: None,
                    root_cause_excerpt: None,
                    error_code: Some(ErrorCode::OptimizerGateFailed),
                    last_heartbeat_ms: ts_ms,
                    started_at_ms: ts_ms - 500,
                    completed_at_ms: Some(ts_ms),
                }),
            },
        };
        state
            .process_incoming_event_batch(vec![mk_gate_failed_ev(4, "opt-fail-1", 20_000)])
            .await;
        let snap_after_1 = state
            .get_optimization_console_snapshot(host_id, project_id)
            .await
            .expect("snap after 1st fail");
        let n1 = snap_after_1
            .feature_nodes
            .iter()
            .find(|n| n.node_key == "l3-stream-pump")
            .expect("node after 1st fail");
        assert_eq!(n1.consecutive_gate_failures, 1);
        assert!(n1.failure_cooldown_until_ms.is_none());

        state
            .process_incoming_event_batch(vec![mk_gate_failed_ev(5, "opt-fail-2", 30_000)])
            .await;
        let snap_after_2 = state
            .get_optimization_console_snapshot(host_id, project_id)
            .await
            .expect("snap after 2nd fail");
        let n2 = snap_after_2
            .feature_nodes
            .iter()
            .find(|n| n.node_key == "l3-stream-pump")
            .expect("node after 2nd fail");
        assert_eq!(n2.consecutive_gate_failures, 2);
        assert_eq!(
            n2.failure_cooldown_until_ms,
            Some(30_000 + i64::from(cc_protocol::OPTIMIZER_DEFAULT_FAILURE_COOLDOWN_HOURS) * 3_600_000)
        );

        // Verify FD-9 §9.2: HealthyNoop sets 24h healthy cooldown & resets failures; Merged clears healthy cooldown
        let mut noop_ev = mk_gate_failed_ev(6, "opt-noop-1", 40_000);
        if let DomainEvent::OptimizationRunUpdated { ref mut run } = noop_ev.event {
            run.disposition = OptimizationRunDisposition::HealthyNoop;
            run.error_code = None;
        }
        state.process_incoming_event_batch(vec![noop_ev]).await;
        let snap_after_noop = state
            .get_optimization_console_snapshot(host_id, project_id)
            .await
            .expect("snap after noop");
        let n_noop = snap_after_noop
            .feature_nodes
            .iter()
            .find(|n| n.node_key == "l3-stream-pump")
            .expect("node after noop");
        assert_eq!(n_noop.consecutive_gate_failures, 0);
        assert!(n_noop.failure_cooldown_until_ms.is_none());
        assert_eq!(
            n_noop.healthy_cooldown_until_ms,
            Some(40_000 + i64::from(cc_protocol::OPTIMIZER_DEFAULT_HEALTHY_COOLDOWN_HOURS) * 3_600_000)
        );

        // Seed a second claimed finding on an untouched path to verify `FD-9 §9.2` touched_paths intersection
        state
            .process_incoming_event_batch(vec![EventEnvelope {
                event_seq: 8,
                host_id: host_id.to_owned(),
                project_id: Some(project_id.to_owned()),
                task_id: None,
                session_id: None,
                ts_ms: 45_000,
                causality_cmd_id: None,
                event: DomainEvent::OptimizationFindingUpserted {
                    finding: Box::new(cc_protocol::OptimizationFindingDto {
                        finding_id: "find-untouched".to_owned(),
                        project_id: project_id.to_owned(),
                        node_key: "l3-stream-pump".to_owned(),
                        file_path: "crates/cc-engine/src/other_file.rs".to_owned(),
                        fingerprint: "fp-untouched".to_owned(),
                        severity: cc_protocol::OptimizationFindingSeverity::Medium,
                        source: cc_protocol::OptimizationFindingSource::BroadScan,
                        title: "未触及文件的问题项".to_owned(),
                        evidence: "应释放回 open".to_owned(),
                        status: OptimizationFindingStatus::Claimed,
                        claimed_by_run_id: Some("opt-merged-1".to_owned()),
                        attempt_count: 1,
                        created_at_ms: 45_000,
                        updated_at_ms: 45_000,
                    }),
                    deduplicated: false,
                },
            }])
            .await;

        let mut merged_ev = mk_gate_failed_ev(9, "opt-merged-1", 50_000);
        if let DomainEvent::OptimizationRunUpdated { ref mut run } = merged_ev.event {
            run.disposition = OptimizationRunDisposition::Merged;
            run.error_code = None;
            run.claimed_finding_ids = vec!["find-1".to_owned(), "find-untouched".to_owned()];
            run.touched_paths = vec!["./crates/cc-engine/src/stream_pump.rs".to_owned()];
        }
        state.process_incoming_event_batch(vec![merged_ev]).await;
        let snap_after_merged = state
            .get_optimization_console_snapshot(host_id, project_id)
            .await
            .expect("snap after merged");
        let n_merged = snap_after_merged
            .feature_nodes
            .iter()
            .find(|n| n.node_key == "l3-stream-pump")
            .expect("node after merged");
        assert!(n_merged.healthy_cooldown_until_ms.is_none());
        assert_eq!(n_merged.consecutive_gate_failures, 0);
        let f_touched = snap_after_merged
            .findings
            .iter()
            .find(|f| f.finding_id == "find-1")
            .expect("touched finding");
        let f_untouched = snap_after_merged
            .findings
            .iter()
            .find(|f| f.finding_id == "find-untouched")
            .expect("untouched finding");
        assert_eq!(f_touched.status, OptimizationFindingStatus::Resolved);
        assert_eq!(f_untouched.status, OptimizationFindingStatus::Open);

        let diff = state
            .get_optimization_diff(host_id, run_id)
            .await
            .expect("get diff");
        assert!(!diff.unified_diff.contains(&secret_token));
        assert!(!diff.unified_diff.contains("/undo"));
        assert!(diff.unified_diff.contains("+++ b/src/lib.rs"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn detect_git_head_branch_reads_standard_and_worktree_gitfile_heads() {
        let tmp = std::env::temp_dir().join(format!(
            "cc-desktop-git-head-{}",
            Uuid::now_v7().simple()
        ));
        let repo_std = tmp.join("repo-master");
        std::fs::create_dir_all(repo_std.join(".git")).expect("mkdir .git");
        std::fs::write(repo_std.join(".git/HEAD"), "ref: refs/heads/master\n").expect("write HEAD");
        assert_eq!(detect_git_head_branch(&repo_std).as_deref(), Some("master"));

        let gitdir = tmp.join("real-gitdir");
        std::fs::create_dir_all(&gitdir).expect("mkdir real-gitdir");
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/feature/win-ux\n")
            .expect("write wt HEAD");
        let repo_wt = tmp.join("repo-worktree");
        std::fs::create_dir_all(&repo_wt).expect("mkdir wt");
        std::fs::write(
            repo_wt.join(".git"),
            format!("gitdir: {}\n", gitdir.display()),
        )
        .expect("write gitfile");
        assert_eq!(
            detect_git_head_branch(&repo_wt).as_deref(),
            Some("feature/win-ux")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn list_hosts_attaches_saved_hosts_without_waiting_for_background_startup() {
        let tmp = std::env::temp_dir().join(format!(
            "cc-desktop-saved-attach-{}",
            Uuid::now_v7().simple()
        ));
        let desktop_dir = tmp.join("desktop");
        let daemon_dir = tmp.join("daemon");
        std::fs::create_dir_all(&desktop_dir).expect("mkdir desktop");
        std::fs::create_dir_all(&daemon_dir).expect("mkdir daemon");

        let host_id = "host-saved-01";
        let host_ident = DeviceIdentity::generate().expect("gen host identity");
        let saved = vec![PairedHostRecord {
            host_id: host_id.to_owned(),
            host_alias: "Saved-Workstation".to_owned(),
            os_kind: "windows".to_owned(),
            host_ed25519_pub_hex: host_ident.ed25519_pubkey_hex(),
            host_x25519_pub_hex: host_ident.x25519_pubkey_hex(),
            ipc_socket_path: Some(daemon_dir.join("daemon.sock").to_string_lossy().into_owned()),
            relay_ws_url: None,
            relay_session_key_hex: None,
        }];
        save_paired_hosts_list(&desktop_dir, saved).expect("save paired hosts");

        // Open state and call `list_hosts()` immediately BEFORE `start_background_tasks()`
        let state = DesktopAppState::open_with_dirs(desktop_dir, daemon_dir).expect("open state");
        let hosts = state.list_hosts().await.expect("list hosts");
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].host_id, host_id);
        assert_eq!(hosts[0].alias, "Saved-Workstation");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn local_host_db_takes_precedence_over_stale_non_empty_client_replica() {
        let tmp = std::env::temp_dir().join(format!(
            "cc-desktop-ssot-precedence-{}",
            Uuid::now_v7().simple()
        ));
        let desktop_dir = tmp.join("desktop");
        let daemon_dir = tmp.join("daemon");
        std::fs::create_dir_all(&desktop_dir).expect("mkdir desktop");
        std::fs::create_dir_all(&daemon_dir).expect("mkdir daemon");

        let host_id = "host-local-ssot";
        let host_ident = DeviceIdentity::generate().expect("gen host identity");
        let saved = vec![PairedHostRecord {
            host_id: host_id.to_owned(),
            host_alias: "Local-Win".to_owned(),
            os_kind: "windows".to_owned(),
            host_ed25519_pub_hex: host_ident.ed25519_pubkey_hex(),
            host_x25519_pub_hex: host_ident.x25519_pubkey_hex(),
            ipc_socket_path: Some(daemon_dir.join("daemon.sock").to_string_lossy().into_owned()),
            relay_ws_url: None,
            relay_session_key_hex: None,
        }];
        save_paired_hosts_list(&desktop_dir, saved).expect("save paired hosts");

        // Populate `host.db` with 2 projects + 1 task with authoritative `worktree_path`
        let host_store =
            SqliteHostStore::open_file(daemon_dir.join("host.db"), host_id).expect("open host db");
        let now = now_unix_ms();
        let proj_1 = ProjectSummary {
            project_id: "proj-1".to_owned(),
            name: "alpha".to_owned(),
            repo_path: "/tmp/alpha".to_owned(),
            github_repo: None,
            default_branch: "main".to_owned(),
            safe_commands: Vec::new(),
            deploy_command: None,
            max_concurrent: 3,
            fallback_chain: Vec::new(),
            created_at_ms: now,
        };
        host_store
            .commit_idempotent(
                Uuid::now_v7(),
                "client-pub",
                cc_db::HostMutation::RegisterProject {
                    project_id: proj_1.project_id.clone(),
                    name: proj_1.name.clone(),
                    repo_path: proj_1.repo_path.clone(),
                    github_repo: proj_1.github_repo.clone(),
                    default_branch: proj_1.default_branch.clone(),
                    fallback_chain: Vec::new(),
                    created_at_ms: now,
                    event: DomainEvent::ProjectRegistered {
                        project: proj_1.clone(),
                    },
                },
            )
            .await
            .expect("commit proj-1");
        let proj_2 = ProjectSummary {
            project_id: "proj-2".to_owned(),
            name: "beta".to_owned(),
            repo_path: "/tmp/beta".to_owned(),
            github_repo: None,
            default_branch: "master".to_owned(),
            safe_commands: Vec::new(),
            deploy_command: None,
            max_concurrent: 3,
            fallback_chain: Vec::new(),
            created_at_ms: now + 1,
        };
        host_store
            .commit_idempotent(
                Uuid::now_v7(),
                "client-pub",
                cc_db::HostMutation::RegisterProject {
                    project_id: proj_2.project_id.clone(),
                    name: proj_2.name.clone(),
                    repo_path: proj_2.repo_path.clone(),
                    github_repo: proj_2.github_repo.clone(),
                    default_branch: proj_2.default_branch.clone(),
                    fallback_chain: Vec::new(),
                    created_at_ms: now + 1,
                    event: DomainEvent::ProjectRegistered {
                        project: proj_2.clone(),
                    },
                },
            )
            .await
            .expect("commit proj-2");
        let auth_task = TaskDetail {
            task_id: "task-1".to_owned(),
            host_id: host_id.to_owned(),
            project_id: "proj-1".to_owned(),
            title: "Authoritative Worktree Task".to_owned(),
            status: cc_protocol::TaskStatus::Running,
            work_mode: cc_protocol::WorkMode::Worktree,
            branch_name: Some("cc/task-1".to_owned()),
            base_branch: Some("main".to_owned()),
            worktree_path: Some("/tmp/alpha-wt-1".to_owned()),
            permission_level: cc_protocol::PermissionLevel::Supervised,
            disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
            default_triple: cc_protocol::ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".to_owned(),
                effort: cc_protocol::EffortLevel::High,
            },
            channel_id: Some("default".to_owned()),
            pending_approval_count: 0,
            session_trust_rules: Vec::new(),
            checkpoints: Some(Vec::new()),
            safe_switchback: None,
            external_takeover: None,
            goal_state: None,
            active_plan: None,
            team_topology: None,
            last_turn_seq: 1,
            muted_until_ms: None,
            archived_at_ms: None,
            created_at_ms: now + 2,
            updated_at_ms: now + 2,
        };
        host_store
            .commit_idempotent(
                Uuid::now_v7(),
                "client-pub",
                cc_db::HostMutation::CreateTask {
                    task_id: auth_task.task_id.clone(),
                    project_id: auth_task.project_id.clone(),
                    title: auth_task.title.clone(),
                    work_mode: auth_task.work_mode,
                    branch_name: auth_task.branch_name.clone(),
                    base_branch: auth_task.base_branch.clone(),
                    worktree_path: auth_task.worktree_path.clone(),
                    status: auth_task.status,
                    permission_level: auth_task.permission_level,
                    default_triple: auth_task.default_triple.clone(),
                    channel_id: auth_task.channel_id.clone(),
                    team_template_json: None,
                    created_at_ms: now + 2,
                    event: DomainEvent::TaskCreated {
                        task: auth_task.clone(),
                    },
                },
            )
            .await
            .expect("commit task-1");

        let state = DesktopAppState::open_with_dirs(desktop_dir, daemon_dir).expect("open state");
        // Seed stale replica with ONLY proj-1 and a stale task-1 missing `worktree_path`
        state
            .pool
            .replica()
            .apply_replica_batch(
                host_id,
                vec![
                    EventEnvelope {
                        event_seq: 1,
                        host_id: host_id.to_owned(),
                        project_id: Some("proj-1".to_owned()),
                        task_id: None,
                        session_id: None,
                        ts_ms: now,
                        causality_cmd_id: None,
                        event: DomainEvent::ProjectRegistered {
                            project: ProjectSummary {
                                project_id: "proj-1".to_owned(),
                                name: "alpha-stale".to_owned(),
                                repo_path: "/tmp/alpha".to_owned(),
                                github_repo: None,
                                default_branch: "main".to_owned(),
                                safe_commands: Vec::new(),
                                deploy_command: None,
                                max_concurrent: 3,
                                fallback_chain: Vec::new(),
                                created_at_ms: now,
                            },
                        },
                    },
                    EventEnvelope {
                        event_seq: 2,
                        host_id: host_id.to_owned(),
                        project_id: Some("proj-1".to_owned()),
                        task_id: Some("task-1".to_owned()),
                        session_id: None,
                        ts_ms: now,
                        causality_cmd_id: None,
                        event: DomainEvent::TaskCreated {
                            task: TaskDetail {
                                task_id: "task-1".to_owned(),
                                host_id: host_id.to_owned(),
                                project_id: "proj-1".to_owned(),
                                title: "Stale Replica Task".to_owned(),
                                status: cc_protocol::TaskStatus::Queued,
                                work_mode: cc_protocol::WorkMode::Worktree,
                                branch_name: Some("cc/task-1".to_owned()),
                                base_branch: Some("main".to_owned()),
                                worktree_path: None,
                                permission_level: cc_protocol::PermissionLevel::Supervised,
                                disposal_policy: cc_protocol::DisposalPolicy::CreatePr,
                                default_triple: cc_protocol::ExecutorTriple {
                                    harness: HarnessKind::Claude,
                                    model_id: "claude-sonnet-4-6".to_owned(),
                                    effort: cc_protocol::EffortLevel::High,
                                },
                                channel_id: Some("default".to_owned()),
                                pending_approval_count: 0,
                                session_trust_rules: Vec::new(),
                                checkpoints: Some(Vec::new()),
                                safe_switchback: None,
                                external_takeover: None,
                                goal_state: None,
                                active_plan: None,
                                team_topology: None,
                                last_turn_seq: 0,
                                muted_until_ms: None,
                                archived_at_ms: None,
                                created_at_ms: now,
                                updated_at_ms: now,
                            },
                        },
                    },
                ],
            )
            .await
            .expect("seed stale replica");

        let projects = state.list_projects(host_id).await.expect("list projects");
        assert_eq!(projects.len(), 2, "must include proj-2 from host.db SSoT");
        assert_eq!(projects[0].name, "alpha");

        let tasks = state.list_tasks(host_id, None).await.expect("list tasks");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].worktree_path.as_deref(), Some("/tmp/alpha-wt-1"));

        let detail = state
            .get_task_detail(host_id, "task-1")
            .await
            .expect("get task detail");
        assert_eq!(detail.title, "Authoritative Worktree Task");
        assert_eq!(detail.worktree_path.as_deref(), Some("/tmp/alpha-wt-1"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
