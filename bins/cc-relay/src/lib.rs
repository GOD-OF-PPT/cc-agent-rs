//! Zero-knowledge ultra-thin relay library (`cc-relay`, `S-05` / `D2-02` / `B-04` / `B-07`).

pub mod mailbox;
pub mod server;
pub mod vapid;

pub use mailbox::{
    MAX_SIGNED_CLOCK_SKEW_MS, MailboxEnqueueOutcome, MailboxRevokeOutcome, RedbSealedMailbox,
    RelayClock, RelayMailboxError, default_relay_clock, system_clock_ms,
};
pub use server::{RelayConfig, RelaySharedState, RunningRelayServer, start_relay_server};
pub use vapid::{
    BuiltVapidPush, DEFAULT_VAPID_SUBJECT, DEV_DEFAULT_VAPID_PRIVATE_KEY_B64, VapidError,
    VapidWakeOutcome, VapidWakeupCoalescer, decrypt_rfc8291_aes128gcm, encrypt_rfc8291_aes128gcm,
    is_in_dnd_window, verify_vapid_auth_header,
};
