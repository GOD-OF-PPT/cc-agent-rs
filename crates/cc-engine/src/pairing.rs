//! Host-side device pairing state machine, 6-digit SAS verification, 3-strike lockout,
//! single-consumption atomic lock, and instant revocation (`S-04` / `UC-01` / `FD-6`).

use crate::qr::render_terminal_qr;
use cc_crypto::{
    CryptoError, DeviceIdentity, SessionCipher, decode_hex_array, derive_sas_6digit, encode_hex,
    format_sas_grouped, open_offline_frame, validate_ed25519_pubkey, verify_command_envelope,
};
use cc_db::{DbError, HostMutation, HostStore, SqliteHostStore};
use cc_protocol::{
    AppError, AuthorizedClientSummary, ClientCommandEnvelope, ClientForm, ErrorCode, FrameCodec,
    PairingChallenge, PairingHandshakeRequest, PairingOfferV2, WIRE_PROTOCOL_MAJOR, WireFrame,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

/// Pairing offer & SAS validity window: strictly 5 minutes (`S-04` §1 & §2).
pub const PAIRING_TTL_MS: i64 = 5 * 60 * 1000;
/// Maximum consecutive wrong short-code guesses before slot auto-burns (`S-04` §4.2).
pub const MAX_WRONG_CODE_ATTEMPTS: u8 = 3;
/// Crockford Base32 alphabet excluding ambiguous characters (`I`, `L`, `O`, `U`).
pub const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingError {
    TokenExpired(String),
    SasMismatch,
    DeviceRevoked(String),
    SelfRevokeForbidden,
    ProtocolMajorMismatch { expected: u8, got: u8 },
    InvalidInput(String),
    Crypto(CryptoError),
    Db(DbError),
}

impl std::fmt::Display for PairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TokenExpired(msg) => write!(f, "pairing token expired or invalidated: {msg}"),
            Self::SasMismatch => write!(f, "6-digit SAS fingerprint mismatch"),
            Self::DeviceRevoked(pk) => write!(f, "authorized client revoked: {pk}"),
            Self::SelfRevokeForbidden => {
                write!(f, "current device cannot revoke itself")
            }
            Self::ProtocolMajorMismatch { expected, got } => {
                write!(f, "protocol major mismatch: expected v{expected}, got v{got}")
            }
            Self::InvalidInput(msg) => write!(f, "invalid pairing input: {msg}"),
            Self::Crypto(e) => write!(f, "crypto error: {e}"),
            Self::Db(e) => write!(f, "db error: {e}"),
        }
    }
}

impl std::error::Error for PairingError {}

impl From<CryptoError> for PairingError {
    fn from(value: CryptoError) -> Self {
        Self::Crypto(value)
    }
}

impl From<DbError> for PairingError {
    fn from(value: DbError) -> Self {
        Self::Db(value)
    }
}

impl PairingError {
    /// Maps every pairing failure into the canonical structured `AppError` (`CS-09` & `S-04` §5).
    pub fn to_app_error(&self, host_id: Option<String>) -> AppError {
        match self {
            Self::TokenExpired(_) => AppError::from_code(ErrorCode::PairingTokenExpired, host_id, None),
            Self::SasMismatch => AppError::from_code(ErrorCode::PairingSasMismatch, host_id, None),
            Self::DeviceRevoked(_) => AppError::from_code(ErrorCode::DeviceRevoked, host_id, None),
            Self::ProtocolMajorMismatch { .. } => {
                AppError::from_code(ErrorCode::ProtocolMajorMismatch, host_id, None)
            }
            Self::Crypto(e) => e.to_app_error(host_id),
            Self::Db(e) => e.to_app_error(host_id),
            Self::SelfRevokeForbidden => {
                AppError::from_code(ErrorCode::InternalError, host_id, None)
            }
            Self::InvalidInput(msg) => {
                let code = if msg.contains("D2-01 isolation violation") {
                    ErrorCode::InvalidHostSettings
                } else {
                    ErrorCode::InternalError
                };
                AppError::from_code(code, host_id, None).with_summary(msg.clone())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingAuditEvent {
    OfferCreated { slot_id: String, expires_at_ms: i64 },
    WrongCodeAttempt { slot_id: String, attempt: u8, burned: bool },
    SasChallengeIssued { session_id: String, client_pubkey_hex: String },
    SasMismatchAborted { session_id: String, client_pubkey_hex: String },
    ClientPaired { client_pubkey_hex: String, device_alias: String },
    ClientRevoked { client_pubkey_hex: String, severed_sessions: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingAuditEntry {
    pub ts_ms: i64,
    pub event: PairingAuditEvent,
}

struct PairingSlot {
    one_time_token: String,
    expires_at_ms: i64,
    failed_attempts: u8,
    consumed: bool,
    burned: bool,
}

struct PendingSasSession {
    #[allow(dead_code)]
    slot_id: String,
    client_ed25519_pub_hex: String,
    client_x25519_pub_hex: String,
    device_alias: String,
    client_form: ClientForm,
    sas_code: String,
    expires_at_ms: i64,
}

#[derive(Default)]
struct CoordinatorState {
    slots: HashMap<String, PairingSlot>,
    pending_sas: HashMap<String, PendingSasSession>,
    active_sessions: HashMap<String, Vec<String>>,
    audit_log: Vec<PairingAuditEntry>,
}

/// Generates a CSPRNG 8-character Crockford Base32 one-time pairing short code (`40` bits entropy).
pub fn generate_short_code() -> Result<String, PairingError> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random)
        .map_err(|e| PairingError::Crypto(CryptoError::RngFailed(e.to_string())))?;
    let mut out = String::with_capacity(8);
    for b in random {
        out.push(CROCKFORD_ALPHABET[(b & 0x1F) as usize] as char);
    }
    Ok(out)
}

/// Normalizes and validates an 8-character Crockford Base32 pairing code (stripping spaces/hyphens).
pub fn normalize_short_code(raw: &str) -> Result<String, PairingError> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.len() != 8 || !cleaned.bytes().all(|b| CROCKFORD_ALPHABET.contains(&b)) {
        return Err(PairingError::InvalidInput(
            "short code must be 8 Crockford Base32 characters".into(),
        ));
    }
    Ok(cleaned)
}

/// Formats an 8-char ASCII code as `XXXX-XXXX` for human-readable terminal display.
pub fn format_short_code_grouped(code: &str) -> String {
    if code.len() == 8 && code.is_ascii() {
        format!("{}-{}", &code[..4], &code[4..])
    } else {
        code.to_owned()
    }
}

/// Encodes a `PairingOfferV2` into the canonical full-network `cc-agent://pair?v=2&...` URI (`FD-6`).
pub fn encode_pairing_uri(offer: &PairingOfferV2) -> String {
    let mut pairs: Vec<(&str, String)> = vec![
        ("v", offer.version.to_string()),
        ("host_id", offer.host_id.clone()),
        ("alias", offer.host_alias.clone()),
        ("ek", offer.host_ed25519_pub_hex.clone()),
        ("xk", offer.host_x25519_pub_hex.clone()),
        ("slot", offer.pairing_slot_id.clone()),
        ("token", offer.one_time_token.clone()),
        ("exp", offer.expires_at_ms.to_string()),
    ];
    if let Some(ref iroh) = offer.iroh_node_id {
        pairs.push(("iroh", iroh.clone()));
    }
    if let Some(ref relay) = offer.relay_url {
        pairs.push(("relay", relay.clone()));
    }
    if !offer.lan_addrs.is_empty() {
        pairs.push(("lan", offer.lan_addrs.join(",")));
    }

    let query: Vec<String> = pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={}", percent_encode(&v)))
        .collect();
    format!("cc-agent://pair?{}", query.join("&"))
}

/// Decodes and validates a `cc-agent://pair?v=2&...` URI into `PairingOfferV2`.
pub fn decode_pairing_uri(uri: &str) -> Result<PairingOfferV2, PairingError> {
    let trimmed = uri.trim();
    if trimmed.contains('#') {
        return Err(PairingError::InvalidInput(
            "pairing URI must not contain a fragment".into(),
        ));
    }
    let rest = trimmed
        .strip_prefix("cc-agent://pair?")
        .ok_or_else(|| PairingError::InvalidInput("URI must start with cc-agent://pair?".into()))?;

    let mut params: HashMap<String, String> = HashMap::new();
    for pair in rest.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair
            .split_once('=')
            .ok_or_else(|| PairingError::InvalidInput("malformed query parameter".into()))?;
        if params.insert(k.to_owned(), percent_decode(v)?).is_some() {
            return Err(PairingError::InvalidInput(format!(
                "duplicate query parameter '{k}'"
            )));
        }
    }

    let version: u8 = params
        .get("v")
        .ok_or_else(|| PairingError::InvalidInput("missing protocol version v".into()))?
        .parse()
        .map_err(|_| PairingError::InvalidInput("invalid protocol version v".into()))?;
    if version != WIRE_PROTOCOL_MAJOR {
        return Err(PairingError::ProtocolMajorMismatch {
            expected: WIRE_PROTOCOL_MAJOR,
            got: version,
        });
    }

    let host_id = required_param(&params, "host_id")?;
    let host_alias = required_param(&params, "alias")?;
    let (ed_bytes, host_ed25519_pub_hex) = canonical_ed25519_key(&required_param(&params, "ek")?)?;
    let _ = ed_bytes;
    let (_, host_x25519_pub_hex) = canonical_x25519_key(&required_param(&params, "xk")?)?;
    let pairing_slot_id = required_param(&params, "slot")?;
    let raw_token = required_param(&params, "token")?;
    let one_time_token = normalize_short_code(&raw_token)?;
    let expires_at_ms: i64 = required_param(&params, "exp")?
        .parse()
        .map_err(|_| PairingError::InvalidInput("invalid exp timestamp".into()))?;

    let mut lan_addrs = Vec::new();
    if let Some(raw_lan) = params.get("lan")
        && !raw_lan.is_empty()
    {
        for entry in raw_lan.split(',') {
            let clean = entry.trim();
            if clean.is_empty() {
                return Err(PairingError::InvalidInput(
                    "lan parameter contains empty address entry".into(),
                ));
            }
            lan_addrs.push(clean.to_owned());
        }
    }

    Ok(PairingOfferV2 {
        version,
        host_id,
        host_alias,
        host_ed25519_pub_hex,
        host_x25519_pub_hex,
        iroh_node_id: params.get("iroh").filter(|s| !s.is_empty()).cloned(),
        lan_addrs,
        relay_url: params.get("relay").filter(|s| !s.is_empty()).cloned(),
        pairing_slot_id,
        one_time_token,
        expires_at_ms,
    })
}

/// Formats the complete terminal pairing banner printed by `cc-daemon pair` (`S-04` §1).
pub fn format_cli_pair_banner(offer: &PairingOfferV2) -> String {
    let uri = encode_pairing_uri(offer);
    let grouped_code = format_short_code_grouped(&offer.one_time_token);
    let qr_block =
        render_terminal_qr(&uri).unwrap_or_else(|| "[QR payload exceeded v20 capacity]\n".into());

    format!(
        "=== CC-AGENT-RS 宿主机配对向导 (v{version}) ===\n\
         宿主机: {alias} ({host_id})\n\
         一次性短码: {grouped_code}   (有效倒计时: 05:00 · 单次消费即焚 · 连续输错 3 次作废)\n\n\
         {qr_block}\n\
         配对链接:\n\
         {uri}\n\n\
         请在客户端扫码或输入短码，核对 6 位 SAS 安全指纹一致后在本机确认授权。\n",
        version = offer.version,
        alias = offer.host_alias,
        host_id = offer.host_id,
    )
}

/// Persistent `host_settings` key storing cross-process active pairing slots (`S-35`).
pub const ACTIVE_PAIRING_SLOTS_SETTING_KEY: &str = "active_pairing_slots_json";
/// Persistent Host identity filename under `<data_dir>` (`0o600` on Unix, `S-35`).
pub const HOST_IDENTITY_FILENAME: &str = "host_identity.json";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct PersistedDeviceIdentityFile {
    ed25519_seed_hex: String,
    x25519_seed_hex: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct PersistedPairingSlotRecord {
    slot_id: String,
    one_time_token: String,
    expires_at_ms: i64,
    #[serde(default)]
    failed_attempts: u8,
    #[serde(default)]
    consumed: bool,
    #[serde(default)]
    burned: bool,
}

/// Loads or atomically creates the persistent Host `DeviceIdentity` at `<data_dir>/host_identity.json`
/// (`0o700` dir / `0o600` file on Unix) so `cc-daemon pair` and `cc-daemon run` share one identity (`S-35`).
/// Enforces `D2-01` isolation against legacy v1 `.cc-agent` paths and never overwrites an existing file.
pub fn load_or_create_host_identity(data_dir: &Path) -> Result<DeviceIdentity, PairingError> {
    crate::daemon_runtime::validate_path_not_legacy_v1(data_dir, "data_dir", None)
        .map_err(|e| PairingError::InvalidInput(e.summary))?;

    std::fs::create_dir_all(data_dir)
        .map_err(|e| PairingError::InvalidInput(format!("create host data dir: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700));
    }

    let id_path = data_dir.join(HOST_IDENTITY_FILENAME);
    if id_path.exists() {
        return read_host_identity_file(&id_path);
    }

    struct TempCleanupGuard {
        path: std::path::PathBuf,
        armed: bool,
    }
    impl Drop for TempCleanupGuard {
        fn drop(&mut self) {
            if self.armed {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }

    let identity = DeviceIdentity::generate()?;
    let payload = PersistedDeviceIdentityFile {
        ed25519_seed_hex: encode_hex(&identity.ed25519_seed()),
        x25519_seed_hex: encode_hex(&identity.x25519_seed()),
    };
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| PairingError::InvalidInput(format!("encode host_identity.json: {e}")))?;
    let tmp_path = data_dir.join(format!(
        ".{HOST_IDENTITY_FILENAME}.tmp-{}",
        Uuid::now_v7().simple()
    ));
    let mut cleanup = TempCleanupGuard {
        path: tmp_path.clone(),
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
            .open(&tmp_path)
            .map_err(|e| PairingError::InvalidInput(format!("create temp host_identity: {e}")))?;
        f.write_all(json.as_bytes())
            .map_err(|e| PairingError::InvalidInput(format!("write temp host_identity: {e}")))?;
        f.sync_all()
            .map_err(|e| PairingError::InvalidInput(format!("sync temp host_identity: {e}")))?;
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)
            .map_err(|e| PairingError::InvalidInput(format!("create temp host_identity: {e}")))?;
        f.write_all(json.as_bytes())
            .map_err(|e| PairingError::InvalidInput(format!("write temp host_identity: {e}")))?;
        f.sync_all()
            .map_err(|e| PairingError::InvalidInput(format!("sync temp host_identity: {e}")))?;
    }

    // Publish without clobbering a concurrent creator (`S-35` §三 "不覆盖已有身份文件"):
    // `hard_link` fails atomically with `AlreadyExists` if another process won the race.
    match std::fs::hard_link(&tmp_path, &id_path) {
        Ok(()) => {
            // Drop guard removes `tmp_path` while leaving `id_path` intact.
            Ok(identity)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            drop(cleanup);
            read_host_identity_file(&id_path)
        }
        Err(err) if err.kind() == std::io::ErrorKind::Unsupported => {
            if id_path.exists() {
                drop(cleanup);
                return read_host_identity_file(&id_path);
            }
            std::fs::rename(&tmp_path, &id_path)
                .map_err(|e| PairingError::InvalidInput(format!("rename host_identity.json: {e}")))?;
            cleanup.armed = false;
            Ok(identity)
        }
        Err(err) => Err(PairingError::InvalidInput(format!(
            "link host_identity.json: {err}"
        ))),
    }
}

fn read_host_identity_file(id_path: &Path) -> Result<DeviceIdentity, PairingError> {
    let raw = std::fs::read_to_string(id_path)
        .map_err(|e| PairingError::InvalidInput(format!("read host_identity.json: {e}")))?;
    let parsed: PersistedDeviceIdentityFile = serde_json::from_str(&raw)
        .map_err(|e| PairingError::InvalidInput(format!("parse host_identity.json: {e}")))?;
    let ed_seed = decode_hex_array::<32>(&parsed.ed25519_seed_hex)?;
    let x_seed = decode_hex_array::<32>(&parsed.x25519_seed_hex)?;
    Ok(DeviceIdentity::from_seeds(ed_seed, x_seed))
}

async fn persist_pairing_slot_to_store<S: HostStore>(
    store: &S,
    offer: &PairingOfferV2,
    now_ms: i64,
) -> Result<(), PairingError> {
    let mut records: Vec<PersistedPairingSlotRecord> = store
        .get_raw_host_setting(ACTIVE_PAIRING_SLOTS_SETTING_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    records.retain(|r| !r.burned && !r.consumed && r.expires_at_ms >= now_ms);
    records.push(PersistedPairingSlotRecord {
        slot_id: offer.pairing_slot_id.clone(),
        one_time_token: offer.one_time_token.clone(),
        expires_at_ms: offer.expires_at_ms,
        failed_attempts: 0,
        consumed: false,
        burned: false,
    });
    if records.len() > 16 {
        let drain_count = records.len() - 16;
        records.drain(0..drain_count);
    }
    let encoded = serde_json::to_string(&records)
        .map_err(|e| PairingError::InvalidInput(format!("encode pairing slots: {e}")))?;
    store
        .put_raw_host_setting(ACTIVE_PAIRING_SLOTS_SETTING_KEY, &encoded, now_ms)
        .await?;
    Ok(())
}

/// Async version of `generate_cli_pairing_offer` for in-process async callers and tests (`S-35`).
#[allow(clippy::too_many_arguments)]
pub async fn generate_cli_pairing_offer_async(
    db_path: Option<&Path>,
    host_id: &str,
    host_alias: &str,
    now_ms: i64,
    iroh_node_id: Option<String>,
    lan_addrs: Vec<String>,
    relay_url: Option<String>,
) -> Result<(PairingOfferV2, String), PairingError> {
    let (store, identity) = match db_path {
        Some(path) => {
            crate::daemon_runtime::validate_path_not_legacy_v1(path, "db_path", Some(host_id))
                .map_err(|e| PairingError::InvalidInput(e.summary))?;
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let id = load_or_create_host_identity(parent)?;
            let st = SqliteHostStore::open_file(path, host_id)?;
            (st, id)
        }
        None => (
            SqliteHostStore::open_in_memory(host_id)?,
            DeviceIdentity::generate()?,
        ),
    };
    let coordinator = HostPairingCoordinator::new(host_id, host_alias, identity, store);
    let offer = coordinator.create_pairing_offer(now_ms, iroh_node_id, lan_addrs, relay_url)?;
    if db_path.is_some() {
        persist_pairing_slot_to_store(coordinator.store(), &offer, now_ms).await?;
    }
    let banner = format_cli_pair_banner(&offer);
    Ok((offer, banner))
}

/// High-level CLI entrypoint helper used by `bins/cc-daemon` (`cc-daemon pair`) so `cc-daemon`
/// preserves the strict §1.2 DAG (`cc-daemon -> cc-engine + cc-transport + cc-protocol`).
pub fn generate_cli_pairing_offer(
    db_path: Option<&Path>,
    host_id: &str,
    host_alias: &str,
    now_ms: i64,
    iroh_node_id: Option<String>,
    lan_addrs: Vec<String>,
    relay_url: Option<String>,
) -> Result<(PairingOfferV2, String), PairingError> {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
            return tokio::task::block_in_place(|| {
                handle.block_on(generate_cli_pairing_offer_async(
                    db_path,
                    host_id,
                    host_alias,
                    now_ms,
                    iroh_node_id,
                    lan_addrs,
                    relay_url,
                ))
            });
        }
        // Safe on `current_thread` Tokio runtimes: run isolated current_thread runtime on a scoped OS thread.
        return std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| {
                            PairingError::InvalidInput(format!("init pairing runtime: {e}"))
                        })?;
                    rt.block_on(generate_cli_pairing_offer_async(
                        db_path,
                        host_id,
                        host_alias,
                        now_ms,
                        iroh_node_id,
                        lan_addrs,
                        relay_url,
                    ))
                })
                .join()
                .map_err(|_| PairingError::InvalidInput("pairing worker thread panicked".into()))?
        });
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| PairingError::InvalidInput(format!("init pairing runtime: {e}")))?;
    rt.block_on(generate_cli_pairing_offer_async(
        db_path,
        host_id,
        host_alias,
        now_ms,
        iroh_node_id,
        lan_addrs,
        relay_url,
    ))
}

/// Host-side E2EE pairing & instant revocation coordinator backed by `HostStore` (`S-04`).
pub struct HostPairingCoordinator<S: HostStore> {
    host_id: String,
    host_alias: String,
    identity: DeviceIdentity,
    store: S,
    state: Mutex<CoordinatorState>,
    /// Serializes authorization check + revocation commit to prevent cross-revocation TOCTOU races.
    revoke_gate: tokio::sync::Mutex<()>,
}

impl<S: HostStore> HostPairingCoordinator<S> {
    pub fn new(
        host_id: impl Into<String>,
        host_alias: impl Into<String>,
        identity: DeviceIdentity,
        store: S,
    ) -> Self {
        Self {
            host_id: host_id.into(),
            host_alias: host_alias.into(),
            identity,
            store,
            state: Mutex::new(CoordinatorState::default()),
            revoke_gate: tokio::sync::Mutex::new(()),
        }
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// Syncs any active pairing slots created by out-of-process `cc-daemon pair` invocations
    /// from `host_settings["active_pairing_slots_json"]` into memory (`S-35`).
    pub async fn reload_persisted_pairing_slots(&self, now_ms: i64) -> Result<(), PairingError> {
        let Some(raw) = self
            .store
            .get_raw_host_setting(ACTIVE_PAIRING_SLOTS_SETTING_KEY)
            .await?
        else {
            return Ok(());
        };
        let records: Vec<PersistedPairingSlotRecord> =
            serde_json::from_str(&raw).unwrap_or_default();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
        for rec in records {
            if rec.burned || rec.consumed || now_ms > rec.expires_at_ms {
                continue;
            }
            guard.slots.entry(rec.slot_id).or_insert(PairingSlot {
                one_time_token: rec.one_time_token,
                expires_at_ms: rec.expires_at_ms,
                failed_attempts: rec.failed_attempts,
                consumed: rec.consumed,
                burned: rec.burned,
            });
        }
        Ok(())
    }

    /// Persists updated pairing slot states back to `host_settings`, merging concurrently added
    /// out-of-process `cc-daemon pair` slots so sibling slots are never wiped (`S-35`).
    pub async fn save_persisted_pairing_slots(&self, now_ms: i64) -> Result<(), PairingError> {
        let existing_on_disk: Vec<PersistedPairingSlotRecord> = self
            .store
            .get_raw_host_setting(ACTIVE_PAIRING_SLOTS_SETTING_KEY)
            .await?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        let merged: Vec<PersistedPairingSlotRecord> = {
            let guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            let mut by_id: HashMap<String, PersistedPairingSlotRecord> = HashMap::new();
            for rec in existing_on_disk {
                if !rec.burned
                    && !rec.consumed
                    && rec.expires_at_ms >= now_ms
                    && !guard.slots.contains_key(&rec.slot_id)
                {
                    by_id.insert(rec.slot_id.clone(), rec);
                }
            }
            for (slot_id, s) in &guard.slots {
                if !s.burned && !s.consumed && s.expires_at_ms >= now_ms {
                    by_id.insert(
                        slot_id.clone(),
                        PersistedPairingSlotRecord {
                            slot_id: slot_id.clone(),
                            one_time_token: s.one_time_token.clone(),
                            expires_at_ms: s.expires_at_ms,
                            failed_attempts: s.failed_attempts,
                            consumed: s.consumed,
                            burned: s.burned,
                        },
                    );
                }
            }
            by_id.into_values().collect()
        };
        let encoded = serde_json::to_string(&merged)
            .map_err(|e| PairingError::InvalidInput(format!("encode pairing slots: {e}")))?;
        self.store
            .put_raw_host_setting(ACTIVE_PAIRING_SLOTS_SETTING_KEY, &encoded, now_ms)
            .await?;
        Ok(())
    }

    /// End-to-end live daemon pairing command handler (`S-35`): reloads persisted `cc-daemon pair`
    /// slots, rejects explicitly revoked clients, validates TTL/token/3-strike lockout, durably
    /// persists updated slot state before authorizing, and commits `AuthorizedClient`.
    pub async fn handle_complete_pairing_handshake(
        &self,
        cmd_id: Uuid,
        req: PairingHandshakeRequest,
        auto_confirm_sas: bool,
        now_ms: i64,
    ) -> Result<(PairingChallenge, Option<(AuthorizedClientSummary, u64)>), PairingError> {
        if !auto_confirm_sas {
            return Err(PairingError::InvalidInput(
                "interactive SAS confirmation over RPC is not supported yet; pass autoConfirmSas=true"
                    .into(),
            ));
        }

        let _gate = self.revoke_gate.lock().await;

        // Never allow an explicitly revoked Ed25519 client identity to resurrect itself via re-pairing.
        let req_pub_norm = req.client_ed25519_pub_hex.trim().to_ascii_lowercase();
        let existing_clients = self.store.list_authorized_clients().await?;
        if existing_clients.iter().any(|c| {
            c.revoked_at_ms.is_some() && c.client_pubkey_hex.eq_ignore_ascii_case(&req_pub_norm)
        }) {
            return Err(PairingError::DeviceRevoked(req_pub_norm));
        }

        self.reload_persisted_pairing_slots(now_ms).await?;
        let challenge_res = self.begin_handshake(req, now_ms);
        let save_res = self.save_persisted_pairing_slots(now_ms).await;
        let challenge = match challenge_res {
            Ok(ch) => {
                // Fail closed: never authorize if consuming the single-use slot failed to persist!
                save_res?;
                ch
            }
            Err(err) => {
                // Best-effort persist of failed_attempts/3-strike burn, then return original pairing error.
                if let Err(save_err) = save_res {
                    eprintln!("[cc-engine] WARN: persist pairing slot strike count failed: {save_err}");
                }
                return Err(err);
            }
        };

        let session = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            guard
                .pending_sas
                .remove(&challenge.pairing_session_id)
                .ok_or_else(|| PairingError::TokenExpired("pairing session not found".into()))?
        };
        if now_ms > session.expires_at_ms {
            return Err(PairingError::TokenExpired(
                "SAS confirmation window expired".into(),
            ));
        }
        let outcome = self
            .store
            .commit_idempotent(
                cmd_id,
                &session.client_ed25519_pub_hex,
                HostMutation::PairAuthorizedClient {
                    client_pubkey_hex: session.client_ed25519_pub_hex.clone(),
                    x25519_pubkey_hex: session.client_x25519_pub_hex.clone(),
                    device_alias: session.device_alias.clone(),
                    client_form: session.client_form,
                    paired_at_ms: now_ms,
                    vapid_sub_json: None,
                },
            )
            .await?;
        let event_seq = match outcome {
            cc_db::CommitOutcome::Applied { envelope } => envelope.event_seq,
            cc_db::CommitOutcome::Duplicate { result_seq } => result_seq,
        };
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            guard.audit_log.push(PairingAuditEntry {
                ts_ms: now_ms,
                event: PairingAuditEvent::ClientPaired {
                    client_pubkey_hex: session.client_ed25519_pub_hex.clone(),
                    device_alias: session.device_alias.clone(),
                },
            });
        }
        Ok((
            challenge,
            Some((
                AuthorizedClientSummary {
                    client_pubkey_hex: session.client_ed25519_pub_hex,
                    x25519_pubkey_hex: session.client_x25519_pub_hex,
                    device_alias: session.device_alias,
                    client_form: session.client_form,
                    paired_at_ms: now_ms,
                    revoked_at_ms: None,
                    is_current_device: false,
                },
                event_seq,
            )),
        ))
    }

    /// Generates a new 5-minute single-use `PairingOfferV2` slot.
    pub fn create_pairing_offer(
        &self,
        now_ms: i64,
        iroh_node_id: Option<String>,
        lan_addrs: Vec<String>,
        relay_url: Option<String>,
    ) -> Result<PairingOfferV2, PairingError> {
        let slot_id = Uuid::now_v7().to_string();
        let token = generate_short_code()?;
        let expires_at_ms = now_ms.saturating_add(PAIRING_TTL_MS);

        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            guard.slots.insert(
                slot_id.clone(),
                PairingSlot {
                    one_time_token: token.clone(),
                    expires_at_ms,
                    failed_attempts: 0,
                    consumed: false,
                    burned: false,
                },
            );
            guard.audit_log.push(PairingAuditEntry {
                ts_ms: now_ms,
                event: PairingAuditEvent::OfferCreated {
                    slot_id: slot_id.clone(),
                    expires_at_ms,
                },
            });
        }

        Ok(PairingOfferV2 {
            version: WIRE_PROTOCOL_MAJOR,
            host_id: self.host_id.clone(),
            host_alias: self.host_alias.clone(),
            host_ed25519_pub_hex: self.identity.ed25519_pubkey_hex(),
            host_x25519_pub_hex: self.identity.x25519_pubkey_hex(),
            iroh_node_id,
            lan_addrs,
            relay_url,
            pairing_slot_id: slot_id,
            one_time_token: token,
            expires_at_ms,
        })
    }

    /// Handles a client's pairing handshake atomically:
    /// - Enforces 5-minute TTL
    /// - Enforces 3-strike brute-force lockout (`PAIRING_TOKEN_EXPIRED`)
    /// - Enforces single-consumption atomic lock (`PAIRING_TOKEN_EXPIRED` for second racer)
    /// - Performs X25519 ECDH and derives deterministic 6-digit SAS (`derive_sas_6digit`)
    pub fn begin_handshake(
        &self,
        req: PairingHandshakeRequest,
        now_ms: i64,
    ) -> Result<PairingChallenge, PairingError> {
        if req.device_alias.trim().is_empty() {
            return Err(PairingError::InvalidInput("device_alias must not be empty".into()));
        }

        let (client_ed25519, client_ed_hex) = canonical_ed25519_key(&req.client_ed25519_pub_hex)?;
        let (client_x25519, client_x_hex) = canonical_x25519_key(&req.client_x25519_pub_hex)?;
        let submitted_token = normalize_short_code(&req.one_time_token)
            .unwrap_or_else(|_| req.one_time_token.trim().to_ascii_uppercase());

        let mut guard = self
            .state
            .lock()
            .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;

        let (slot_expires_at, matched, strike_count, burned_now) = {
            let slot = guard
                .slots
                .get_mut(&req.pairing_slot_id)
                .ok_or_else(|| PairingError::TokenExpired("unknown pairing slot".into()))?;

            if slot.burned || slot.consumed || now_ms > slot.expires_at_ms {
                slot.burned = true;
                return Err(PairingError::TokenExpired(
                    "slot expired, burned, or already consumed".into(),
                ));
            }

            if constant_time_eq(slot.one_time_token.as_bytes(), submitted_token.as_bytes()) {
                // Atomically consume slot so concurrent second device immediately gets TokenExpired
                slot.consumed = true;
                (slot.expires_at_ms, true, slot.failed_attempts, false)
            } else {
                slot.failed_attempts = slot.failed_attempts.saturating_add(1);
                let burned = slot.failed_attempts >= MAX_WRONG_CODE_ATTEMPTS;
                if burned {
                    slot.burned = true;
                }
                (slot.expires_at_ms, false, slot.failed_attempts, burned)
            }
        };

        if !matched {
            guard.audit_log.push(PairingAuditEntry {
                ts_ms: now_ms,
                event: PairingAuditEvent::WrongCodeAttempt {
                    slot_id: req.pairing_slot_id,
                    attempt: strike_count,
                    burned: burned_now,
                },
            });
            return Err(PairingError::TokenExpired(if burned_now {
                "pairing slot invalidated after 3 wrong attempts".into()
            } else {
                format!("wrong pairing code attempt {strike_count}/{MAX_WRONG_CODE_ATTEMPTS}")
            }));
        }

        let shared = self.identity.diffie_hellman(&client_x25519)?;
        let sas_code = derive_sas_6digit(
            &self.identity.ed25519_pubkey_bytes(),
            &client_ed25519,
            &shared,
        )?;
        let session_id = Uuid::now_v7().to_string();

        guard.pending_sas.insert(
            session_id.clone(),
            PendingSasSession {
                slot_id: req.pairing_slot_id,
                client_ed25519_pub_hex: client_ed_hex.clone(),
                client_x25519_pub_hex: client_x_hex,
                device_alias: req.device_alias.trim().to_owned(),
                client_form: req.client_form,
                sas_code: sas_code.clone(),
                expires_at_ms: slot_expires_at,
            },
        );
        guard.audit_log.push(PairingAuditEntry {
            ts_ms: now_ms,
            event: PairingAuditEvent::SasChallengeIssued {
                session_id: session_id.clone(),
                client_pubkey_hex: client_ed_hex,
            },
        });

        Ok(PairingChallenge {
            pairing_session_id: session_id,
            host_id: self.host_id.clone(),
            host_alias: self.host_alias.clone(),
            host_ed25519_pub_hex: self.identity.ed25519_pubkey_hex(),
            host_x25519_pub_hex: self.identity.x25519_pubkey_hex(),
            sas_code,
            expires_at_ms: slot_expires_at,
        })
    }

    /// Host human confirms the 6-digit SAS matches -> atomically writes `authorized_clients` + event_log.
    pub async fn confirm_host_sas(
        &self,
        pairing_session_id: &str,
        expected_sas_code: &str,
        now_ms: i64,
    ) -> Result<AuthorizedClientSummary, PairingError> {
        let session = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            guard
                .pending_sas
                .remove(pairing_session_id)
                .ok_or_else(|| PairingError::TokenExpired("pairing session not found".into()))?
        };

        if now_ms > session.expires_at_ms {
            return Err(PairingError::TokenExpired("SAS confirmation window expired".into()));
        }
        let normalized_expected: String = expected_sas_code
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        if !constant_time_eq(session.sas_code.as_bytes(), normalized_expected.as_bytes()) {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            guard.audit_log.push(PairingAuditEntry {
                ts_ms: now_ms,
                event: PairingAuditEvent::SasMismatchAborted {
                    session_id: pairing_session_id.to_owned(),
                    client_pubkey_hex: session.client_ed25519_pub_hex,
                },
            });
            return Err(PairingError::SasMismatch);
        }

        let cmd_id = Uuid::now_v7();
        self.store
            .commit_idempotent(
                cmd_id,
                &session.client_ed25519_pub_hex,
                HostMutation::PairAuthorizedClient {
                    client_pubkey_hex: session.client_ed25519_pub_hex.clone(),
                    x25519_pubkey_hex: session.client_x25519_pub_hex.clone(),
                    device_alias: session.device_alias.clone(),
                    client_form: session.client_form,
                    paired_at_ms: now_ms,
                    vapid_sub_json: None,
                },
            )
            .await?;

        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            guard.audit_log.push(PairingAuditEntry {
                ts_ms: now_ms,
                event: PairingAuditEvent::ClientPaired {
                    client_pubkey_hex: session.client_ed25519_pub_hex.clone(),
                    device_alias: session.device_alias.clone(),
                },
            });
        }

        Ok(AuthorizedClientSummary {
            client_pubkey_hex: session.client_ed25519_pub_hex,
            x25519_pubkey_hex: session.client_x25519_pub_hex,
            device_alias: session.device_alias,
            client_form: session.client_form,
            paired_at_ms: now_ms,
            revoked_at_ms: None,
            is_current_device: false,
        })
    }

    /// Rejects / aborts a pending SAS challenge, destroys ephemeral state, and records audit log.
    pub fn reject_sas_mismatch(
        &self,
        pairing_session_id: &str,
        now_ms: i64,
    ) -> Result<(), PairingError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
        if let Some(session) = guard.pending_sas.remove(pairing_session_id) {
            guard.audit_log.push(PairingAuditEntry {
                ts_ms: now_ms,
                event: PairingAuditEvent::SasMismatchAborted {
                    session_id: pairing_session_id.to_owned(),
                    client_pubkey_hex: session.client_ed25519_pub_hex,
                },
            });
        }
        Err(PairingError::SasMismatch)
    }

    /// Tracks an active live session handle so instant revocation can sever it immediately.
    pub fn register_active_session(
        &self,
        client_pubkey_hex: &str,
        session_id: impl Into<String>,
    ) -> Result<(), PairingError> {
        let (_, canonical) = canonical_ed25519_key(client_pubkey_hex)?;
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
        guard
            .active_sessions
            .entry(canonical)
            .or_default()
            .push(session_id.into());
        Ok(())
    }

    /// Returns active tracked session count for a client (0 after instant revocation).
    pub fn active_session_count(&self, client_pubkey_hex: &str) -> usize {
        let key = canonical_ed25519_key(client_pubkey_hex)
            .map(|(_, c)| c)
            .unwrap_or_else(|_| client_pubkey_hex.trim().to_ascii_lowercase());
        self.state
            .lock()
            .ok()
            .and_then(|g| g.active_sessions.get(&key).map(Vec::len))
            .unwrap_or(0)
    }

    /// Instant device revocation (`S-04` §1 & §4.2):
    /// - Normalizes actor & target pubkeys to canonical lowercase hex before guard & storage lookup
    /// - Blocks self-revocation when invoked by a remote client (`actor == target`)
    /// - Serializes authorization check + persistence to prevent concurrent cross-revocation races
    /// - Immediately severs all tracked live sessions for `target`
    pub async fn revoke_authorized_client(
        &self,
        cmd_id: Uuid,
        actor_pubkey_hex: &str,
        target_pubkey_hex: &str,
        now_ms: i64,
    ) -> Result<usize, PairingError> {
        let (_, canonical_actor) = canonical_ed25519_key(actor_pubkey_hex)?;
        let (_, canonical_target) = canonical_ed25519_key(target_pubkey_hex)?;
        if canonical_actor == canonical_target {
            return Err(PairingError::SelfRevokeForbidden);
        }

        let _revoke_lock = self.revoke_gate.lock().await;
        if !self.store.is_client_authorized(&canonical_actor).await? {
            return Err(PairingError::DeviceRevoked(canonical_actor));
        }

        self.store
            .commit_idempotent(
                cmd_id,
                &canonical_actor,
                HostMutation::RevokeAuthorizedClient {
                    client_pubkey_hex: canonical_target.clone(),
                    revoked_at_ms: now_ms,
                },
            )
            .await?;

        let severed = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| PairingError::InvalidInput("pairing state poisoned".into()))?;
            let count = guard
                .active_sessions
                .remove(&canonical_target)
                .map_or(0, |sessions| sessions.len());
            guard.audit_log.push(PairingAuditEntry {
                ts_ms: now_ms,
                event: PairingAuditEvent::ClientRevoked {
                    client_pubkey_hex: canonical_target,
                    severed_sessions: count,
                },
            });
            count
        };

        Ok(severed)
    }

    /// Enforces revocation gate BEFORE decrypting an online session frame (`S-04` §6.2).
    pub async fn authorize_online_frame(
        &self,
        client_pubkey_hex: &str,
        cipher: &mut SessionCipher,
        frame: &WireFrame,
    ) -> Result<Vec<u8>, PairingError> {
        let (_, canonical) = canonical_ed25519_key(client_pubkey_hex)?;
        if !self.store.is_client_authorized(&canonical).await? {
            return Err(PairingError::DeviceRevoked(canonical));
        }
        Ok(cipher.open_frame(frame)?)
    }

    /// Enforces target Host binding, Sealed Box decryption, Ed25519 signature verification,
    /// and revocation gate for Sealed Offline Mailbox frames (`S-04` §6.2).
    pub async fn authorize_offline_command_frame(
        &self,
        frame: &WireFrame,
    ) -> Result<ClientCommandEnvelope, PairingError> {
        if frame.header.target_key_prefix != self.identity.target_key_prefix() {
            return Err(PairingError::Crypto(CryptoError::AuthFailed));
        }
        let plaintext = open_offline_frame(&self.identity.x25519_seed(), frame)?;
        let cmd: ClientCommandEnvelope =
            FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                .map_err(|e| PairingError::Crypto(CryptoError::Protocol(e.to_string())))?;
        if cmd.host_id != self.host_id {
            return Err(PairingError::Crypto(CryptoError::AuthFailed));
        }
        verify_command_envelope(&cmd)?;
        let (_, canonical_client) = canonical_ed25519_key(&cmd.client_pubkey_hex)?;
        if !self.store.is_client_authorized(&canonical_client).await? {
            return Err(PairingError::DeviceRevoked(canonical_client));
        }
        Ok(cmd)
    }

    /// Returns a snapshot of the in-memory security audit log for inspection & testing.
    pub fn audit_log(&self) -> Vec<PairingAuditEntry> {
        self.state
            .lock()
            .map(|g| g.audit_log.clone())
            .unwrap_or_default()
    }

    /// Helper formatting a grouped SAS code (`482 917`).
    pub fn format_sas(sas_6digit: &str) -> String {
        format_sas_grouped(sas_6digit)
    }
}

fn canonical_ed25519_key(raw: &str) -> Result<([u8; 32], String), PairingError> {
    let bytes = decode_hex_array::<32>(raw)?;
    validate_ed25519_pubkey(&bytes)?;
    Ok((bytes, encode_hex(&bytes)))
}

fn canonical_x25519_key(raw: &str) -> Result<([u8; 32], String), PairingError> {
    let bytes = decode_hex_array::<32>(raw)?;
    if bytes.iter().all(|&b| b == 0) {
        return Err(PairingError::Crypto(CryptoError::InvalidKey(
            "all-zero X25519 public key is invalid".into(),
        )));
    }
    Ok((bytes, encode_hex(&bytes)))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn required_param(map: &HashMap<String, String>, key: &str) -> Result<String, PairingError> {
    map.get(key)
        .filter(|v| !v.is_empty())
        .cloned()
        .ok_or_else(|| PairingError::InvalidInput(format!("missing required parameter '{key}'")))
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_nibble(byte >> 4));
            out.push(hex_nibble(byte & 0x0F));
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<String, PairingError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(PairingError::InvalidInput("truncated percent escape".into()));
            }
            let hi = from_hex(bytes[i + 1])?;
            let lo = from_hex(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| PairingError::InvalidInput("invalid UTF-8 in URI".into()))
}

fn hex_nibble(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + (n - 10)) as char,
        _ => '0',
    }
}

fn from_hex(b: u8) -> Result<u8, PairingError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(PairingError::InvalidInput("invalid hex escape".into())),
    }
}
