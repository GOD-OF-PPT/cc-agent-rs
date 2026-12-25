//! Zero-knowledge `redb 5.0` Sealed Offline Mailbox (`8 MiB / 7d TTL`, signed revoke & burn).

use cc_crypto::{
    CryptoError, decode_hex_array, encode_hex, validate_ed25519_pubkey, verify_mailbox_ack_burn,
    verify_mailbox_enqueue, verify_mailbox_pull, verify_mailbox_revoke,
};
use cc_protocol::{
    AppError, ErrorCode, RELAY_MAILBOX_QUOTA_BYTES, RELAY_MAILBOX_TTL_MS, RelayPulledItem,
    WireFrame,
};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const MAILBOX_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("sealed_offline_mailbox");

/// Maximum permitted skew (`5 min`) between a client/host signed timestamp and `cc-relay` server time.
pub const MAX_SIGNED_CLOCK_SKEW_MS: i64 = 5 * 60 * 1000;

/// Authoritative server wall-clock provider (`ms` since UNIX epoch) injectable for deterministic tests.
pub type RelayClock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub fn system_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn default_relay_clock() -> RelayClock {
    Arc::new(system_clock_ms)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSealedRecord {
    cmd_id: Uuid,
    target_key_prefix: [u8; 16],
    sender_pubkey_hex: String,
    raw_sealed_frame: Vec<u8>,
    enqueued_at_ms: i64,
    expires_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayMailboxError {
    InvalidSealedFrame(String),
    UnauthorizedSender(String),
    QuotaExceeded {
        used_bytes: u64,
        incoming_bytes: u64,
        quota_bytes: u64,
    },
    SignatureInvalid(String),
    Storage(String),
}

impl std::fmt::Display for RelayMailboxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSealedFrame(msg) => write!(f, "invalid sealed offline frame: {msg}"),
            Self::UnauthorizedSender(pk) => write!(f, "unauthorized mailbox sender: {pk}"),
            Self::QuotaExceeded {
                used_bytes,
                incoming_bytes,
                quota_bytes,
            } => write!(
                f,
                "mailbox quota exceeded: used={used_bytes} + incoming={incoming_bytes} > cap={quota_bytes}"
            ),
            Self::SignatureInvalid(msg) => write!(f, "invalid mailbox signature: {msg}"),
            Self::Storage(msg) => write!(f, "redb mailbox storage error: {msg}"),
        }
    }
}

impl std::error::Error for RelayMailboxError {}

impl From<CryptoError> for RelayMailboxError {
    fn from(value: CryptoError) -> Self {
        Self::SignatureInvalid(value.to_string())
    }
}

impl RelayMailboxError {
    pub fn to_app_error(&self, host_id: Option<String>) -> AppError {
        match self {
            Self::QuotaExceeded { .. } => {
                AppError::from_code(ErrorCode::MailboxQuotaExceeded, host_id, None)
            }
            Self::UnauthorizedSender(_) => {
                AppError::from_code(ErrorCode::DeviceRevoked, host_id, None)
            }
            Self::InvalidSealedFrame(_) | Self::SignatureInvalid(_) => {
                AppError::from_code(ErrorCode::FrameIntegrityFailed, host_id, None)
            }
            Self::Storage(_) => AppError::from_code(ErrorCode::InternalError, host_id, None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailboxEnqueueOutcome {
    pub queued_count: u32,
    pub used_bytes: u64,
    pub duplicate: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailboxRevokeOutcome {
    Removed {
        freed_bytes: u64,
        remaining_bytes: u64,
    },
    AlreadyConsumed {
        remaining_bytes: u64,
    },
}

/// Embedded `redb 5.0` zero-knowledge Sealed Offline Mailbox store (`S-05` §1 & §5).
#[derive(Clone)]
pub struct RedbSealedMailbox {
    db: Arc<Database>,
    quota_bytes: u64,
    ttl_ms: i64,
    clock: RelayClock,
    allowlists: Arc<Mutex<HashMap<[u8; 16], HashSet<String>>>>,
}

impl RedbSealedMailbox {
    /// Opens or creates a `redb` database file with canonical `8 MiB` quota, `7d` TTL, and system clock.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, RelayMailboxError> {
        Self::open_with_limits_and_clock(
            path,
            RELAY_MAILBOX_QUOTA_BYTES,
            RELAY_MAILBOX_TTL_MS,
            default_relay_clock(),
        )
    }

    pub fn open_with_clock(
        path: impl AsRef<Path>,
        clock: RelayClock,
    ) -> Result<Self, RelayMailboxError> {
        Self::open_with_limits_and_clock(path, RELAY_MAILBOX_QUOTA_BYTES, RELAY_MAILBOX_TTL_MS, clock)
    }

    pub fn open_with_limits(
        path: impl AsRef<Path>,
        quota_bytes: u64,
        ttl_ms: i64,
    ) -> Result<Self, RelayMailboxError> {
        Self::open_with_limits_and_clock(path, quota_bytes, ttl_ms, default_relay_clock())
    }

    pub fn open_with_limits_and_clock(
        path: impl AsRef<Path>,
        quota_bytes: u64,
        ttl_ms: i64,
        clock: RelayClock,
    ) -> Result<Self, RelayMailboxError> {
        if let Some(parent) = path.as_ref().parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| RelayMailboxError::Storage(format!("create parent dir: {e}")))?;
        }
        let db = Database::create(path.as_ref())
            .map_err(|e| RelayMailboxError::Storage(format!("redb create/open: {e}")))?;
        let w = db
            .begin_write()
            .map_err(|e| RelayMailboxError::Storage(format!("init write tx: {e}")))?;
        {
            let _ = w
                .open_table(MAILBOX_TABLE)
                .map_err(|e| RelayMailboxError::Storage(format!("init table: {e}")))?;
        }
        w.commit()
            .map_err(|e| RelayMailboxError::Storage(format!("init commit: {e}")))?;

        Ok(Self {
            db: Arc::new(db),
            quota_bytes,
            ttl_ms,
            clock,
            allowlists: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn server_now_ms(&self) -> i64 {
        (self.clock)()
    }

    fn verify_clock_skew(&self, signed_at_ms: i64) -> Result<i64, RelayMailboxError> {
        let server_now_ms = self.server_now_ms();
        let diff = signed_at_ms.saturating_sub(server_now_ms).abs();
        if diff > MAX_SIGNED_CLOCK_SKEW_MS {
            return Err(RelayMailboxError::SignatureInvalid(format!(
                "signed timestamp {signed_at_ms} exceeds allowed clock skew against server {server_now_ms}"
            )));
        }
        Ok(server_now_ms)
    }

    /// Configures an authorized-client Ed25519 pubkey allowlist for a Host prefix.
    pub fn set_authorized_clients(
        &self,
        target_key_prefix: [u8; 16],
        pubkeys: impl IntoIterator<Item = String>,
    ) -> Result<(), RelayMailboxError> {
        let mut canonical = HashSet::new();
        for pk in pubkeys {
            canonical.insert(canonical_ed25519_hex(&pk)?);
        }
        let mut guard = self
            .allowlists
            .lock()
            .map_err(|_| RelayMailboxError::Storage("allowlist lock poisoned".into()))?;
        guard.insert(target_key_prefix, canonical);
        Ok(())
    }

    fn check_sender_allowed(
        &self,
        target_key_prefix: &[u8; 16],
        canonical_sender: &str,
    ) -> Result<(), RelayMailboxError> {
        let guard = self
            .allowlists
            .lock()
            .map_err(|_| RelayMailboxError::Storage("allowlist lock poisoned".into()))?;
        if let Some(allowed) = guard.get(target_key_prefix)
            && !allowed.contains(canonical_sender)
        {
            return Err(RelayMailboxError::UnauthorizedSender(
                canonical_sender.to_owned(),
            ));
        }
        Ok(())
    }

    /// Enqueues an opaque `flags.bit1 = 1` sealed frame after verifying routing header, Ed25519
    /// signature, clock-skew guard, allowlist, authoritative server `7d` expiry pruning, and `8 MiB` cap.
    pub fn enqueue(
        &self,
        target_key_prefix: [u8; 16],
        cmd_id: Uuid,
        sender_pubkey_hex: &str,
        raw_sealed_frame: Vec<u8>,
        signed_at_ms: i64,
        sig_hex: &str,
    ) -> Result<MailboxEnqueueOutcome, RelayMailboxError> {
        let frame = WireFrame::decode_wire(&raw_sealed_frame)
            .map_err(|e| RelayMailboxError::InvalidSealedFrame(e.to_string()))?;
        if !frame.header.is_sealed_offline() {
            return Err(RelayMailboxError::InvalidSealedFrame(
                "missing FLAG_SEALED_OFFLINE routing flag".into(),
            ));
        }
        if frame.header.target_key_prefix != target_key_prefix {
            return Err(RelayMailboxError::InvalidSealedFrame(
                "routing header target_key_prefix mismatch".into(),
            ));
        }

        let canonical_sender = canonical_ed25519_hex(sender_pubkey_hex)?;
        self.check_sender_allowed(&target_key_prefix, &canonical_sender)?;
        let server_now_ms = self.verify_clock_skew(signed_at_ms)?;
        verify_mailbox_enqueue(
            &canonical_sender,
            &target_key_prefix,
            cmd_id,
            &raw_sealed_frame,
            signed_at_ms,
            sig_hex,
        )?;

        let prefix_str = prefix_key_start(&target_key_prefix);
        let record_key = make_record_key(&target_key_prefix, cmd_id);
        let incoming_bytes = raw_sealed_frame.len() as u64;

        let w = self
            .db
            .begin_write()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        let outcome = {
            let mut tbl = w
                .open_table(MAILBOX_TABLE)
                .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;

            let mut expired_keys = Vec::new();
            let mut used_bytes: u64 = 0;
            let mut queued_count: u32 = 0;
            let mut duplicate = false;

            {
                let iter = tbl
                    .iter()
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                for entry in iter {
                    let (k, v) = entry.map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                    let key_str = k.value();
                    if !key_str.starts_with(&prefix_str) {
                        continue;
                    }
                    let rec: StoredSealedRecord = rmp_serde::from_slice(v.value())
                        .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                    if rec.expires_at_ms <= server_now_ms {
                        expired_keys.push(key_str.to_owned());
                    } else {
                        used_bytes = used_bytes.saturating_add(rec.raw_sealed_frame.len() as u64);
                        queued_count = queued_count.saturating_add(1);
                        if key_str == record_key {
                            duplicate = true;
                        }
                    }
                }
            }

            for exp in expired_keys {
                let _ = tbl
                    .remove(exp.as_str())
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
            }

            if duplicate {
                MailboxEnqueueOutcome {
                    queued_count,
                    used_bytes,
                    duplicate: true,
                }
            } else {
                if used_bytes.saturating_add(incoming_bytes) > self.quota_bytes {
                    return Err(RelayMailboxError::QuotaExceeded {
                        used_bytes,
                        incoming_bytes,
                        quota_bytes: self.quota_bytes,
                    });
                }
                let rec = StoredSealedRecord {
                    cmd_id,
                    target_key_prefix,
                    sender_pubkey_hex: canonical_sender,
                    raw_sealed_frame,
                    enqueued_at_ms: server_now_ms,
                    expires_at_ms: server_now_ms.saturating_add(self.ttl_ms),
                };
                let encoded = rmp_serde::to_vec_named(&rec)
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                tbl.insert(record_key.as_str(), encoded.as_slice())
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                MailboxEnqueueOutcome {
                    queued_count: queued_count.saturating_add(1),
                    used_bytes: used_bytes.saturating_add(incoming_bytes),
                    duplicate: false,
                }
            }
        };
        w.commit()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        Ok(outcome)
    }

    /// Revokes a queued Sealed Offline Mailbox command (`S-05` §3 & §4.2 race handling).
    pub fn revoke(
        &self,
        target_key_prefix: [u8; 16],
        cmd_id: Uuid,
        sender_pubkey_hex: &str,
        signed_at_ms: i64,
        sig_hex: &str,
    ) -> Result<MailboxRevokeOutcome, RelayMailboxError> {
        let canonical_sender = canonical_ed25519_hex(sender_pubkey_hex)?;
        self.check_sender_allowed(&target_key_prefix, &canonical_sender)?;
        let server_now_ms = self.verify_clock_skew(signed_at_ms)?;
        verify_mailbox_revoke(
            &canonical_sender,
            &target_key_prefix,
            cmd_id,
            signed_at_ms,
            sig_hex,
        )?;

        let prefix_str = prefix_key_start(&target_key_prefix);
        let record_key = make_record_key(&target_key_prefix, cmd_id);

        let w = self
            .db
            .begin_write()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        let outcome = {
            let mut tbl = w
                .open_table(MAILBOX_TABLE)
                .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;

            let existing_rec: Option<StoredSealedRecord> = match tbl
                .get(record_key.as_str())
                .map_err(|e| RelayMailboxError::Storage(e.to_string()))?
            {
                Some(guard) => Some(
                    rmp_serde::from_slice(guard.value())
                        .map_err(|e| RelayMailboxError::Storage(e.to_string()))?,
                ),
                None => None,
            };

            let mut freed_bytes: Option<u64> = None;
            if let Some(rec) = existing_rec {
                if rec.sender_pubkey_hex != canonical_sender {
                    return Err(RelayMailboxError::UnauthorizedSender(canonical_sender));
                }
                freed_bytes = Some(rec.raw_sealed_frame.len() as u64);
                let _ = tbl
                    .remove(record_key.as_str())
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
            }

            let mut remaining_bytes: u64 = 0;
            {
                let iter = tbl
                    .iter()
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                for entry in iter {
                    let (k, v) = entry.map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                    if !k.value().starts_with(&prefix_str) {
                        continue;
                    }
                    let rec: StoredSealedRecord = rmp_serde::from_slice(v.value())
                        .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                    if rec.expires_at_ms > server_now_ms {
                        remaining_bytes =
                            remaining_bytes.saturating_add(rec.raw_sealed_frame.len() as u64);
                    }
                }
            }

            match freed_bytes {
                Some(freed) => MailboxRevokeOutcome::Removed {
                    freed_bytes: freed,
                    remaining_bytes,
                },
                None => MailboxRevokeOutcome::AlreadyConsumed { remaining_bytes },
            }
        };
        w.commit()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        Ok(outcome)
    }

    /// Authenticates Host pull request, prunes expired entries via server clock, and returns pending sealed items.
    pub fn pull_pending(
        &self,
        target_key_prefix: [u8; 16],
        host_ed25519_pub_hex: &str,
        signed_at_ms: i64,
        sig_hex: &str,
    ) -> Result<Vec<RelayPulledItem>, RelayMailboxError> {
        let canonical_host = canonical_ed25519_hex(host_ed25519_pub_hex)?;
        let server_now_ms = self.verify_clock_skew(signed_at_ms)?;
        verify_mailbox_pull(&canonical_host, &target_key_prefix, signed_at_ms, sig_hex)?;

        let prefix_str = prefix_key_start(&target_key_prefix);
        let w = self
            .db
            .begin_write()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        let mut items = Vec::new();
        {
            let mut tbl = w
                .open_table(MAILBOX_TABLE)
                .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
            let mut expired_keys = Vec::new();
            {
                let iter = tbl
                    .iter()
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                for entry in iter {
                    let (k, v) = entry.map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                    let key_str = k.value();
                    if !key_str.starts_with(&prefix_str) {
                        continue;
                    }
                    let rec: StoredSealedRecord = rmp_serde::from_slice(v.value())
                        .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
                    if rec.expires_at_ms <= server_now_ms {
                        expired_keys.push(key_str.to_owned());
                    } else {
                        items.push(RelayPulledItem {
                            cmd_id: rec.cmd_id,
                            sender_pubkey_hex: rec.sender_pubkey_hex,
                            raw_sealed_frame: rec.raw_sealed_frame,
                            enqueued_at_ms: rec.enqueued_at_ms,
                            expires_at_ms: rec.expires_at_ms,
                        });
                    }
                }
            }
            for exp in expired_keys {
                let _ = tbl
                    .remove(exp.as_str())
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
            }
        }
        w.commit()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;

        items.sort_by(|a, b| {
            a.enqueued_at_ms
                .cmp(&b.enqueued_at_ms)
                .then_with(|| a.cmd_id.cmp(&b.cmd_id))
        });
        Ok(items)
    }

    /// Verifies Host's Ed25519-signed ACK and physically destroys ACKed records immediately.
    pub fn ack_and_burn(
        &self,
        target_key_prefix: [u8; 16],
        host_ed25519_pub_hex: &str,
        cmd_ids: &[Uuid],
        sig_hex: &str,
    ) -> Result<u32, RelayMailboxError> {
        let canonical_host = canonical_ed25519_hex(host_ed25519_pub_hex)?;
        verify_mailbox_ack_burn(&canonical_host, &target_key_prefix, cmd_ids, sig_hex)?;

        let w = self
            .db
            .begin_write()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        let mut burned: u32 = 0;
        {
            let mut tbl = w
                .open_table(MAILBOX_TABLE)
                .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
            for cmd_id in cmd_ids {
                let key = make_record_key(&target_key_prefix, *cmd_id);
                if tbl
                    .remove(key.as_str())
                    .map_err(|e| RelayMailboxError::Storage(e.to_string()))?
                    .is_some()
                {
                    burned = burned.saturating_add(1);
                }
            }
        }
        w.commit()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        Ok(burned)
    }

    /// Returns `(count, used_bytes)` currently held for `target_key_prefix`.
    pub fn stats_for_host(&self, target_key_prefix: [u8; 16]) -> Result<(u32, u64), RelayMailboxError> {
        let prefix_str = prefix_key_start(&target_key_prefix);
        let r = self
            .db
            .begin_read()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        let tbl = r
            .open_table(MAILBOX_TABLE)
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
        let mut count = 0u32;
        let mut bytes = 0u64;
        for entry in tbl
            .iter()
            .map_err(|e| RelayMailboxError::Storage(e.to_string()))?
        {
            let (k, v) = entry.map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
            if !k.value().starts_with(&prefix_str) {
                continue;
            }
            let rec: StoredSealedRecord = rmp_serde::from_slice(v.value())
                .map_err(|e| RelayMailboxError::Storage(e.to_string()))?;
            count = count.saturating_add(1);
            bytes = bytes.saturating_add(rec.raw_sealed_frame.len() as u64);
        }
        Ok((count, bytes))
    }
}

fn prefix_key_start(prefix: &[u8; 16]) -> String {
    format!("{}:", encode_hex(prefix))
}

fn make_record_key(prefix: &[u8; 16], cmd_id: Uuid) -> String {
    format!("{}:{}", encode_hex(prefix), cmd_id)
}

fn canonical_ed25519_hex(raw: &str) -> Result<String, RelayMailboxError> {
    let bytes = decode_hex_array::<32>(raw)?;
    validate_ed25519_pubkey(&bytes)?;
    Ok(encode_hex(&bytes))
}
