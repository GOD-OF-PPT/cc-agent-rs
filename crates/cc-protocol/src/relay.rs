use crate::error::AppError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Hard per-host quota for `cc-relay` `redb` Sealed Offline Mailbox (`8 MiB`, `B-07` / `S-05`).
pub const RELAY_MAILBOX_QUOTA_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum lifetime of an unclaimed sealed offline mailbox command (`7 days`, `S-05` §1).
pub const RELAY_MAILBOX_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// VAPID burst coalescing window per `(host_prefix, task_tag)` (`15 seconds`, `B-07` / `S-05`).
pub const VAPID_COALESCE_WINDOW_MS: i64 = 15_000;

/// Opaque sealed wire frame pulled by an authenticated Host from `cc-relay`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayPulledItem {
    pub cmd_id: Uuid,
    pub sender_pubkey_hex: String,
    pub raw_sealed_frame: Vec<u8>,
    pub enqueued_at_ms: i64,
    pub expires_at_ms: i64,
}

/// Binary WebSocket control and blind-relay packet exchanged with `cc-relay` (`/ws/e2ee`).
///
/// Zero-knowledge invariant (`B-04`): `BlindWireFrame` and `MailboxEnqueue` carry exclusively
/// opaque `WireFrame` bytes; `cc-relay` reads only the 36-byte plaintext routing header and
/// never decrypts or inspects inner payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RelayPacket {
    /// Host registers its online blind-forwarding channel using an Ed25519 signature.
    RegisterHost {
        target_key_prefix: [u8; 16],
        host_ed25519_pub_hex: String,
        ts_ms: i64,
        sig_hex: String,
        #[serde(default)]
        authorized_client_pubkeys: Option<Vec<String>>,
        #[serde(default)]
        dnd_window_utc: Option<(u16, u16)>,
    },
    /// Host registration acknowledgement.
    RegisterHostAck {
        ok: bool,
        #[serde(default)]
        error: Option<AppError>,
    },
    /// Client subscribes to opaque blind frames for a Host from `since_seq`.
    SubscribeClient {
        target_key_prefix: [u8; 16],
        since_seq: u64,
    },
    /// Client subscription acknowledgement (reports whether Host is currently online at Relay).
    SubscribeClientAck {
        target_key_prefix: [u8; 16],
        host_online: bool,
        #[serde(default)]
        replayed_frames: u32,
    },
    /// Opaque 36B-header + AEAD wire frame blindly forwarded between Host and Clients.
    BlindWireFrame {
        raw_wire_frame: Vec<u8>,
    },
    /// Client enqueues a Sealed Offline Mailbox frame (`flags.bit1 = 1`) for an offline Host.
    MailboxEnqueue {
        target_key_prefix: [u8; 16],
        cmd_id: Uuid,
        sender_pubkey_hex: String,
        raw_sealed_frame: Vec<u8>,
        now_ms: i64,
        sig_hex: String,
    },
    MailboxEnqueueAck {
        cmd_id: Uuid,
        ok: bool,
        #[serde(default)]
        error: Option<AppError>,
        #[serde(default)]
        queued_count: u32,
        #[serde(default)]
        used_bytes: u64,
    },
    /// Client revokes a queued Sealed Offline Mailbox command before Host pulls & burns it.
    MailboxRevoke {
        target_key_prefix: [u8; 16],
        cmd_id: Uuid,
        sender_pubkey_hex: String,
        now_ms: i64,
        sig_hex: String,
    },
    MailboxRevokeAck {
        cmd_id: Uuid,
        removed: bool,
        already_consumed: bool,
        #[serde(default)]
        remaining_bytes: u64,
        #[serde(default)]
        error: Option<AppError>,
    },
    /// Host authenticates and pulls all non-expired sealed offline frames for its prefix.
    MailboxPull {
        target_key_prefix: [u8; 16],
        host_ed25519_pub_hex: String,
        now_ms: i64,
        sig_hex: String,
    },
    MailboxPullResp {
        #[serde(default)]
        items: Vec<RelayPulledItem>,
        #[serde(default)]
        error: Option<AppError>,
    },
    /// Host submits an Ed25519-signed ACK so `cc-relay` immediately burns pulled records.
    MailboxAckBurn {
        target_key_prefix: [u8; 16],
        host_ed25519_pub_hex: String,
        cmd_ids: Vec<Uuid>,
        sig_hex: String,
    },
    MailboxAckBurnResp {
        burned_count: u32,
        #[serde(default)]
        error: Option<AppError>,
    },
    /// Content-free VAPID wakeup trigger (15s per-task burst coalescing + DND suppression).
    VapidWakeTrigger {
        target_key_prefix: [u8; 16],
        task_tag: String,
        subscription_endpoint: String,
        subscription_p256dh: String,
        subscription_auth: String,
        now_ms: i64,
        #[serde(default)]
        dnd_active: bool,
    },
    VapidWakeResp {
        dispatched: bool,
        coalesced: bool,
        suppressed_dnd: bool,
        #[serde(default)]
        ciphertext_len: u32,
        #[serde(default)]
        http_status: Option<u16>,
    },
}
