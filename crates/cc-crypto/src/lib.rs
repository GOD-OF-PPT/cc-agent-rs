//! L0 zero-knowledge cryptography, SAS pairing derivation, and high-speed secret redaction.
//!
//! Compiles identically on native targets and `wasm32-unknown-unknown` with zero `cmake`.

pub mod cipher;
pub mod identity;
pub mod redactor;
pub mod sas;

pub use cipher::{
    SessionCipher, SessionRole, derive_session_key, open_offline_frame, seal_offline_frame,
};
pub use identity::{
    DeviceIdentity, canonical_command_signing_bytes, canonical_mailbox_ack_digest,
    canonical_mailbox_enqueue_digest, canonical_mailbox_pull_digest,
    canonical_mailbox_revoke_digest, canonical_relay_host_register_digest,
    canonical_relay_wss_handshake_digest, canonical_transport_stream_handshake_digest, decode_hex,
    decode_hex_array, encode_hex, sign_mailbox_ack_burn, sign_mailbox_enqueue, sign_mailbox_pull,
    sign_mailbox_revoke, sign_relay_host_register, sign_relay_wss_handshake,
    sign_transport_stream_handshake, validate_ed25519_pubkey, verify_command_envelope,
    verify_ed25519, verify_mailbox_ack_burn, verify_mailbox_enqueue, verify_mailbox_pull,
    verify_mailbox_revoke, verify_relay_host_register, verify_relay_wss_handshake,
    verify_transport_stream_handshake,
};
pub use redactor::SecretRedactor;
pub use sas::{derive_sas_6digit, format_sas_grouped, sas_domain_tag};

use cc_protocol::{AppError, ErrorCode};

/// Structured L0 cryptographic failure categories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    AuthFailed,
    ReplayDetected,
    SignatureInvalid,
    InvalidKey(String),
    FrameTooLarge { len: usize, max: usize },
    NonceExhausted,
    RngFailed(String),
    Protocol(String),
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthFailed => write!(f, "AEAD authentication failed"),
            Self::ReplayDetected => write!(f, "replayed or out-of-window nonce detected"),
            Self::SignatureInvalid => write!(f, "Ed25519 signature verification failed"),
            Self::InvalidKey(msg) => write!(f, "invalid cryptographic key: {msg}"),
            Self::FrameTooLarge { len, max } => {
                write!(f, "frame length {len} exceeds max {max} bytes")
            }
            Self::NonceExhausted => write!(f, "session nonce counter exhausted"),
            Self::RngFailed(msg) => write!(f, "CSPRNG failure: {msg}"),
            Self::Protocol(msg) => write!(f, "protocol framing error: {msg}"),
        }
    }
}

impl std::error::Error for CryptoError {}

impl CryptoError {
    /// Converts any cryptographic error into a structured `AppError` (`CS-09`).
    pub fn to_app_error(&self, host_id: Option<String>) -> AppError {
        let code = match self {
            Self::FrameTooLarge { .. } => ErrorCode::AssetTooLarge,
            _ => ErrorCode::FrameIntegrityFailed,
        };
        AppError::from_code(code, host_id, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_protocol::{ClientCommand, ClientCommandEnvelope, FrameCodec, StreamKind};
    use uuid::Uuid;

    #[test]
    fn domain_tag_matches_fd6_spec() {
        assert_eq!(sas_domain_tag(), "cc-sas-v2");
    }

    #[test]
    fn vec_02_aead_tamper_replay_sealed_box_and_sas() {
        let host = DeviceIdentity::from_seeds([0x11; 32], [0x22; 32]);
        let client = DeviceIdentity::from_seeds([0x33; 32], [0x44; 32]);

        let shared_host = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("host ecdh");
        let shared_client = client
            .diffie_hellman(&host.x25519_pubkey_bytes())
            .expect("client ecdh");
        assert_eq!(shared_host, shared_client);

        // 1. Deterministic 6-digit SAS derivation matches identically on both sides
        let sas_host = derive_sas_6digit(
            &host.ed25519_pubkey_bytes(),
            &client.ed25519_pubkey_bytes(),
            &shared_host,
        )
        .expect("sas host");
        let sas_client = derive_sas_6digit(
            &host.ed25519_pubkey_bytes(),
            &client.ed25519_pubkey_bytes(),
            &shared_client,
        )
        .expect("sas client");
        assert_eq!(sas_host, sas_client);
        assert_eq!(sas_host.len(), 6);
        assert_eq!(format_sas_grouped(&sas_host).len(), 7);
        assert!(
            derive_sas_6digit(&[0u8; 32], &client.ed25519_pubkey_bytes(), &shared_host).is_err()
        );

        // 2. Per-session salt produces distinct AEAD keys across reconnects
        let salt_a = [0xAA; 32];
        let salt_b = [0xBB; 32];
        let key_a = derive_session_key(&shared_host, &salt_a).expect("key a");
        let key_b = derive_session_key(&shared_host, &salt_b).expect("key b");
        assert_ne!(key_a, key_b);
        assert!(derive_session_key(&shared_host, &[0u8; 32]).is_err());

        // 3. Online AEAD seal/open with 36B AAD tamper detection & replay rejection
        let mut client_cipher =
            SessionCipher::from_session_material(&shared_client, &salt_a, SessionRole::Client)
                .unwrap();
        let mut host_cipher =
            SessionCipher::from_session_material(&shared_host, &salt_a, SessionRole::Host).unwrap();

        let frame = client_cipher
            .seal_frame(
                StreamKind::Rpc,
                host.target_key_prefix(),
                1001,
                b"hello encrypted host",
                false,
            )
            .expect("seal");

        // Tamper 1 bit in the 36B routing header -> MUST fail AEAD
        let mut bad_header_frame = frame.clone();
        bad_header_frame.header.seq_or_req_id ^= 1;
        assert_eq!(
            host_cipher.open_frame(&bad_header_frame),
            Err(CryptoError::AuthFailed)
        );

        // Tamper 1 bit in ciphertext -> MUST fail AEAD
        let mut bad_ct_frame = frame.clone();
        bad_ct_frame.ciphertext[0] ^= 0x01;
        assert_eq!(
            host_cipher.open_frame(&bad_ct_frame),
            Err(CryptoError::AuthFailed)
        );

        // Legitimate frame succeeds
        let opened = host_cipher.open_frame(&frame).expect("open valid frame");
        assert_eq!(opened, b"hello encrypted host");

        // Replaying the exact same frame MUST be rejected
        assert_eq!(
            host_cipher.open_frame(&frame),
            Err(CryptoError::ReplayDetected)
        );

        // 4. Offline Sealed Box (flags.bit1 = 1) + low-order point rejection + Ed25519 signature
        let mut low_order_point = [0u8; 32];
        low_order_point[0] = 1; // Curve25519 u = 1 low-order point
        assert!(matches!(
            seal_offline_frame(
                &low_order_point,
                host.target_key_prefix(),
                StreamKind::Rpc,
                1,
                b"secret",
                false,
            ),
            Err(CryptoError::InvalidKey(_))
        ));

        let mut cmd_env = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: host.ed25519_pubkey_hex(),
            client_pubkey_hex: client.ed25519_pubkey_hex(),
            issued_at_ms: 1_760_000_123_456,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        };
        client
            .sign_command_envelope(&mut cmd_env)
            .expect("sign command");
        verify_command_envelope(&cmd_env).expect("verify command signature");

        let (payload, compressed) = FrameCodec::encode_named(&cmd_env).expect("encode cmd");
        let sealed = seal_offline_frame(
            &host.x25519_pubkey_bytes(),
            host.target_key_prefix(),
            StreamKind::Rpc,
            7,
            &payload,
            compressed,
        )
        .expect("seal offline");
        assert!(sealed.header.is_sealed_offline());

        // Injecting a low-order ephemeral pubkey into an offline frame MUST fail
        let mut low_order_frame = sealed.clone();
        low_order_frame.ciphertext[..32].copy_from_slice(&low_order_point);
        assert_eq!(
            open_offline_frame(&host.x25519_seed(), &low_order_frame),
            Err(CryptoError::AuthFailed)
        );

        let mut tampered_offline = sealed.clone();
        tampered_offline.header.target_key_prefix[0] ^= 0x80;
        assert_eq!(
            open_offline_frame(&host.x25519_seed(), &tampered_offline),
            Err(CryptoError::AuthFailed)
        );

        let opened_offline =
            open_offline_frame(&host.x25519_seed(), &sealed).expect("open offline");
        let decoded_cmd: ClientCommandEnvelope =
            FrameCodec::decode_named(&opened_offline, sealed.header.is_compressed())
                .expect("decode offline cmd");
        verify_command_envelope(&decoded_cmd).expect("verify decoded offline cmd");
        assert_eq!(decoded_cmd, cmd_env);
    }

    #[test]
    fn relay_and_mailbox_ed25519_signatures_enforce_prefix_and_payload_binding() {
        let host = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
        let client = DeviceIdentity::from_seeds([0x61; 32], [0x62; 32]);
        let prefix = host.target_key_prefix();
        let cmd_id = Uuid::now_v7();
        let now_ms = 1_760_000_555_000;
        let frame = b"CC\x02\x00\x02\x01opaque-ciphertext";

        let enq_sig = sign_mailbox_enqueue(&client, &prefix, cmd_id, frame, now_ms);
        verify_mailbox_enqueue(
            &client.ed25519_pubkey_hex(),
            &prefix,
            cmd_id,
            frame,
            now_ms,
            &enq_sig,
        )
        .expect("enqueue sig valid");
        assert!(
            verify_mailbox_enqueue(
                &client.ed25519_pubkey_hex(),
                &prefix,
                cmd_id,
                b"tampered",
                now_ms,
                &enq_sig,
            )
            .is_err()
        );

        let rev_sig = sign_mailbox_revoke(&client, &prefix, cmd_id, now_ms);
        verify_mailbox_revoke(&client.ed25519_pubkey_hex(), &prefix, cmd_id, now_ms, &rev_sig)
            .expect("revoke sig valid");

        let pull_sig = sign_mailbox_pull(&host, &prefix, now_ms);
        verify_mailbox_pull(&host.ed25519_pubkey_hex(), &prefix, now_ms, &pull_sig)
            .expect("pull sig valid");
        assert!(
            verify_mailbox_pull(&client.ed25519_pubkey_hex(), &prefix, now_ms, &pull_sig).is_err()
        );

        let ack_sig = sign_mailbox_ack_burn(&host, &prefix, &[cmd_id]);
        verify_mailbox_ack_burn(&host.ed25519_pubkey_hex(), &prefix, &[cmd_id], &ack_sig)
            .expect("ack sig valid");

        let reg_sig = sign_relay_host_register(&host, &prefix, now_ms);
        verify_relay_host_register(&host.ed25519_pubkey_hex(), &prefix, now_ms, &reg_sig)
            .expect("register sig valid");
    }

    #[test]
    fn vec_02_redactor_masks_all_secret_classes_with_zero_false_positives() {
        let redactor = SecretRedactor::new();

        let dirty = concat!(
            "openai=sk-proj-AbCdEfGhIjKlMnOpQr123456\n",
            "legacy=sk-1234567890abcdefGHIJKL\n",
            "anthropic=sk-ant-api03-ZxCvBnMlKjHgFdSa98765\n",
            "google=AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGewQe\n",
            "gh=ghp_1234567890abcdefghijklmnopqrstuvwxyz\n",
            "gh_pat=github_pat_11AAABBBCCC_0123456789abcdef\n",
            "aws=AKIAIOSFODNN7EXAMPLE\n",
            "slack=xoxb-1234567890-abcdef123456\n",
            "Authorization: bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig\n",
            "Cookie: session=super_secret_cookie_999; theme=dark\n",
            "Set-Cookie: sid=another_secret_cookie_777; HttpOnly\n",
            "db=POSTGRESQL://admin:Sup3rS3cretP@ss@db.internal:5432/prod\n",
            "cache=redis://:redis_pass_999@cache.local:6379/0\n",
            "proxy=https://botuser:proxy_secret_888@proxy.internal:8443/api\n",
            "json={\"API_KEY\": \"live_secret_token_987654321\"}\n",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAtestkeymaterial\n-----END RSA PRIVATE KEY-----\n",
            "TRAILING_SAFE_LINE_MUST_SURVIVE=true\n"
        );

        let cleaned = redactor.redact(dirty);
        for leaked in [
            "AbCdEfGhIjKlMnOpQr",
            "1234567890abcdefGHIJKL",
            "ZxCvBnMlKjHgFdSa98765",
            "AIzaSyDaGmWKa4JsXZ",
            "ghp_1234567890",
            "github_pat_11AAABBBCCC",
            "AKIAIOSFODNN7EXAMPLE",
            "xoxb-1234567890",
            "eyJhbGciOiJIUzI1NiIs",
            "super_secret_cookie_999",
            "another_secret_cookie_777",
            "Sup3rS3cret",
            "@ss@",
            "P@ss",
            "redis_pass_999",
            "proxy_secret_888",
            "live_secret_token_987654321",
            "MIIEpAIBAAKCAQEAtestkeymaterial",
        ] {
            assert!(
                !cleaned.contains(leaked),
                "secret fragment leaked in redacted output: {leaked}\n{cleaned}"
            );
        }
        assert!(cleaned.contains("POSTGRESQL://admin:[REDACTED]@db.internal:5432/prod"));
        assert!(cleaned.contains("redis://:[REDACTED]@cache.local:6379/0"));
        assert!(cleaned.contains("https://botuser:[REDACTED]@proxy.internal:8443/api"));
        assert!(cleaned.contains("Authorization: bearer [REDACTED]"));
        assert!(cleaned.contains("Cookie: [REDACTED]"));
        assert!(cleaned.contains("Set-Cookie: [REDACTED]"));
        assert!(cleaned.contains("[REDACTED_PRIVATE_KEY]"));
        assert!(
            cleaned.contains("TRAILING_SAFE_LINE_MUST_SURVIVE=true"),
            "text after PEM block must be preserved:\n{cleaned}"
        );

        // Zero false positives & zero allocations on clean normal engineering text
        let clean_code = "fn process_task(token_count: usize, url: &str) { let repo = \"https://github.com/GOD-OF-PPT/cc-agent-rs\"; }";
        let cow = redactor.redact_cow(clean_code);
        assert!(matches!(cow, std::borrow::Cow::Borrowed(_)));
        assert_eq!(cow.as_ref(), clean_code);
    }
}
