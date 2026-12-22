//! L5 iOS E2EE PWA Web Worker WASM module (`wasm32-unknown-unknown`, zero C dependencies).
//!
//! Exposes cryptographic identity, X25519 ECDH key agreement, 6-digit SAS derivation, stateful
//! `WasmSessionCipher` (preserving monotonic nonces + 64-slot anti-replay window across calls),
//! pure-Rust `ruzstd` decompression + named MessagePack decoding, Sealed Offline Mailbox packing,
//! cached high-speed secret redaction, and the 3-table `48 MiB` iOS quota store. All error paths
//! serialize canonical `cc_protocol::AppError` JSON (`CODING_STANDARDS.md#CS-09`).

pub mod quota;

use cc_crypto::{
    CryptoError, DeviceIdentity, SecretRedactor, SessionCipher, SessionRole, decode_hex_array,
    derive_sas_6digit, derive_session_key, encode_hex, seal_offline_frame,
};
use cc_protocol::{
    AppError, ClientCommandEnvelope, DomainEvent, ErrorCode, EventEnvelope, FrameCodec,
    GeneratedDeviceIdentity, ProtocolError, StreamKind, WIRE_PROTOCOL_MAJOR, WireFrame,
};
use std::sync::OnceLock;
use wasm_bindgen::prelude::*;

static REDACTOR: OnceLock<SecretRedactor> = OnceLock::new();

fn shared_redactor() -> &'static SecretRedactor {
    REDACTOR.get_or_init(SecretRedactor::new)
}

fn app_error_js(err: AppError) -> JsValue {
    let json = serde_json::to_string(&err).unwrap_or_else(|_| {
        "{\"code\":\"INTERNAL_ERROR\",\"hostId\":null,\"harness\":null,\"summary\":\"内部序列化异常\",\"recovery\":{\"kind\":\"retry_operation\",\"label\":\"重试操作\"}}".to_owned()
    });
    JsValue::from_str(&json)
}

fn protocol_err_js(err: ProtocolError) -> JsValue {
    app_error_js(err.to_app_error(None))
}

fn crypto_err_js(err: CryptoError) -> JsValue {
    app_error_js(err.to_app_error(None))
}

fn internal_err_js() -> JsValue {
    app_error_js(AppError::from_code(ErrorCode::InternalError, None, None))
}

/// Returns the active wire protocol major version compiled into the WASM worker.
#[wasm_bindgen]
pub fn protocol_major() -> u8 {
    WIRE_PROTOCOL_MAJOR
}

/// Returns the SAS cryptographic domain separation tag for the PWA worker.
#[wasm_bindgen]
pub fn sas_tag() -> String {
    cc_crypto::sas_domain_tag().to_owned()
}

/// Generates a new Ed25519 + X25519 `GeneratedDeviceIdentity` JSON via WebCrypto CSPRNG.
#[wasm_bindgen]
pub fn generate_device_identity_json() -> Result<String, JsValue> {
    let identity = DeviceIdentity::generate().map_err(crypto_err_js)?;
    let dto = GeneratedDeviceIdentity {
        ed25519_seed_hex: encode_hex(&identity.ed25519_seed()),
        x25519_seed_hex: encode_hex(&identity.x25519_seed()),
        ed25519_pubkey_hex: identity.ed25519_pubkey_hex(),
        x25519_pubkey_hex: identity.x25519_pubkey_hex(),
    };
    serde_json::to_string(&dto).map_err(|_| internal_err_js())
}

/// Performs X25519 ECDH between the client's 32B secret seed and the peer's 32B public key.
#[wasm_bindgen]
pub fn x25519_ecdh_shared_secret(
    client_x25519_seed_hex: &str,
    peer_x25519_pubkey_hex: &str,
) -> Result<String, JsValue> {
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;
    let peer_pub: [u8; 32] = decode_hex_array(peer_x25519_pubkey_hex).map_err(crypto_err_js)?;
    let identity = DeviceIdentity::from_seeds([0u8; 32], x_seed);
    let shared = identity.diffie_hellman(&peer_pub).map_err(crypto_err_js)?;
    Ok(encode_hex(&shared))
}

/// Derives a per-session 32B symmetric AEAD key binding both ECDH shared secret and handshake salt.
#[wasm_bindgen]
pub fn derive_session_key_hex(
    shared_secret_hex: &str,
    session_salt_hex: &str,
) -> Result<String, JsValue> {
    let shared: [u8; 32] = decode_hex_array(shared_secret_hex).map_err(crypto_err_js)?;
    let salt: [u8; 32] = decode_hex_array(session_salt_hex).map_err(crypto_err_js)?;
    let key = derive_session_key(&shared, &salt).map_err(crypto_err_js)?;
    Ok(encode_hex(&key))
}

/// Derives the 6-digit decimal SAS code (`"482917"`) for mutual verification during pairing.
#[wasm_bindgen]
pub fn derive_sas_code(
    host_ed25519_hex: &str,
    client_ed25519_hex: &str,
    shared_secret_hex: &str,
) -> Result<String, JsValue> {
    let host_pub: [u8; 32] = decode_hex_array(host_ed25519_hex).map_err(crypto_err_js)?;
    let client_pub: [u8; 32] = decode_hex_array(client_ed25519_hex).map_err(crypto_err_js)?;
    let shared: [u8; 32] = decode_hex_array(shared_secret_hex).map_err(crypto_err_js)?;
    derive_sas_6digit(&host_pub, &client_pub, &shared).map_err(crypto_err_js)
}

/// Stateful per-connection AEAD session handle retaining monotonic outbound nonces and the
/// 64-slot inbound anti-replay window across calls inside the PWA Web Worker.
#[wasm_bindgen]
pub struct WasmSessionCipher {
    inner: SessionCipher,
}

fn redact_in_place(s: &mut String, redactor: &SecretRedactor) {
    if let std::borrow::Cow::Owned(cleaned) = redactor.redact_cow(s) {
        *s = cleaned;
    }
}

/// Exhaustively redacts all free-form string payloads inside a `DomainEvent` *before* JSON
/// serialization so JSON delimiters are never corrupted and escaped quotes cannot bypass redaction.
fn redact_domain_event(event: &mut DomainEvent, redactor: &SecretRedactor) {
    match event {
        DomainEvent::AuthorizedClientUpdated { device_alias, .. } => {
            redact_in_place(device_alias, redactor);
        }
        DomainEvent::TurnStarted { .. }
        | DomainEvent::TurnCompleted { .. }
        | DomainEvent::TurnRolledBack { .. }
        | DomainEvent::ThinkingCompleted { .. }
        | DomainEvent::ToolCallCompleted { .. }
        | DomainEvent::FileEdited { .. }
        | DomainEvent::ApprovalResolved { .. }
        | DomainEvent::QuotaUpdated { .. }
        | DomainEvent::ExecutorSwitched { .. }
        | DomainEvent::GoalIterated { .. }
        | DomainEvent::AssetProduced { .. }
        | DomainEvent::ExternalSessionSynced { .. } => {}
        DomainEvent::TurnFailed { error, .. } => {
            redact_in_place(&mut error.summary, redactor);
        }
        DomainEvent::TurnSteered { text, .. }
        | DomainEvent::ThinkingDelta { text }
        | DomainEvent::MessageDelta { text } => {
            redact_in_place(text, redactor);
        }
        DomainEvent::MessageCompleted { full_text, .. } => {
            redact_in_place(full_text, redactor);
        }
        DomainEvent::ToolCallStarted { title, summary, .. } => {
            redact_in_place(title, redactor);
            redact_in_place(summary, redactor);
        }
        DomainEvent::ToolCallOutputDelta { chunk, .. } => {
            redact_in_place(chunk, redactor);
        }
        DomainEvent::ApprovalRequested {
            tool_name,
            input_json,
            session_trust_prefix,
            ..
        } => {
            redact_in_place(tool_name, redactor);
            redact_in_place(input_json, redactor);
            if let Some(prefix) = session_trust_prefix {
                redact_in_place(prefix, redactor);
            }
        }
        DomainEvent::PlanSubmitted { steps_json, .. } => {
            redact_in_place(steps_json, redactor);
        }
        DomainEvent::PlanDecided { feedback, .. } => {
            if let Some(fb) = feedback {
                redact_in_place(fb, redactor);
            }
        }
        DomainEvent::HandoffPrepared { artifact_path, .. } => {
            redact_in_place(artifact_path, redactor);
        }
        DomainEvent::SupervisorNoted { note, .. } => {
            redact_in_place(note, redactor);
        }
        DomainEvent::OfflineCommandSkipped { restored_draft, .. } => {
            if let Some(draft) = restored_draft {
                redact_in_place(draft, redactor);
            }
        }
        DomainEvent::ProjectCloneProgress {
            repo_url,
            phase,
            error,
            ..
        } => {
            redact_in_place(repo_url, redactor);
            redact_in_place(phase, redactor);
            if let Some(err) = error {
                redact_in_place(&mut err.summary, redactor);
            }
        }
        DomainEvent::HostDoctorUpdated { tools_json, .. } => {
            redact_in_place(tools_json, redactor);
        }
        DomainEvent::TaskDisposed {
            pr_url,
            compare_url,
            ..
        } => {
            if let Some(u) = pr_url {
                redact_in_place(u, redactor);
            }
            if let Some(u) = compare_url {
                redact_in_place(u, redactor);
            }
        }
    }
}

impl WasmSessionCipher {
    /// Pure-Rust core for `open_event_frame` (testable on native targets without JsValue).
    pub fn open_event_frame_json(&mut self, wire_bytes: &[u8]) -> Result<String, AppError> {
        let frame = WireFrame::decode_wire(wire_bytes).map_err(|e| e.to_app_error(None))?;
        let plaintext = self
            .inner
            .open_frame(&frame)
            .map_err(|e| e.to_app_error(None))?;
        let mut env: EventEnvelope =
            FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                .map_err(|e| e.to_app_error(None))?;
        redact_domain_event(&mut env.event, shared_redactor());
        serde_json::to_string(&env)
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
    }
}

#[wasm_bindgen]
impl WasmSessionCipher {
    /// Initializes a stateful Client-role session cipher from a 32-byte derived session key.
    #[wasm_bindgen(constructor)]
    pub fn new(session_key_hex: &str) -> Result<WasmSessionCipher, JsValue> {
        let key: [u8; 32] = decode_hex_array(session_key_hex).map_err(crypto_err_js)?;
        Ok(Self {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        })
    }

    /// Seals an online `ClientCommandEnvelope` (`flags.bit1 = 0`) with 36B AAD and monotonic nonce.
    pub fn seal_command_frame(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        command_envelope_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
        let env: ClientCommandEnvelope = serde_json::from_str(command_envelope_json)
            .map_err(|_| app_error_js(AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None)))?;
        let (payload, compressed) = FrameCodec::encode_named(&env).map_err(protocol_err_js)?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let frame = self
            .inner
            .seal_frame(StreamKind::Rpc, prefix, seq_or_req_id, &payload, compressed)
            .map_err(crypto_err_js)?;
        frame.encode_wire().map_err(protocol_err_js)
    }

    /// Verifies anti-replay window & 36B AAD, decrypts, decompresses via pure-Rust `ruzstd`,
    /// decodes named MessagePack `EventEnvelope`, redacts typed event fields, and returns valid JSON.
    pub fn open_event_frame(&mut self, wire_bytes: &[u8]) -> Result<String, JsValue> {
        self.open_event_frame_json(wire_bytes).map_err(app_error_js)
    }
}

/// Signs a `ClientCommandEnvelope` with Ed25519 and wraps it in a `flags.bit1 = 1` Sealed Box frame.
#[wasm_bindgen]
pub fn seal_offline_command_frame(
    recipient_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    seq_or_req_id: u64,
    envelope_json: &str,
) -> Result<Vec<u8>, JsValue> {
    let recipient_x: [u8; 32] = decode_hex_array(recipient_x25519_hex).map_err(crypto_err_js)?;
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let ed_seed: [u8; 32] = decode_hex_array(client_ed25519_seed_hex).map_err(crypto_err_js)?;
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;

    let mut env: ClientCommandEnvelope = serde_json::from_str(envelope_json)
        .map_err(|_| app_error_js(AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None)))?;
    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    identity.sign_command_envelope(&mut env).map_err(crypto_err_js)?;

    let (payload, compressed) = FrameCodec::encode_named(&env).map_err(protocol_err_js)?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);

    let frame = seal_offline_frame(
        &recipient_x,
        prefix,
        StreamKind::Rpc,
        seq_or_req_id,
        &payload,
        compressed,
    )
    .map_err(crypto_err_js)?;
    frame.encode_wire().map_err(protocol_err_js)
}

/// Cached, high-speed secret redaction exposed to the PWA Worker (`OnceLock` zero-rebuild).
#[wasm_bindgen]
pub fn redact_text(input: &str) -> String {
    shared_redactor().redact(input)
}

#[cfg(test)]
mod tests {
    use super::quota::{
        ASSET_BLOBS_MAX_BYTES, CachedEventRecord, HOT_PROJECTION_MAX_BYTES,
        HOT_PROJECTION_MAX_EVENTS, IosProjectionQuotaStore, TOTAL_CACHE_MAX_BYTES,
    };
    use super::*;
    use cc_protocol::{ClientCommand, DomainEvent, OfflineMailboxEntry, PinnedDraft};
    use uuid::Uuid;

    #[test]
    fn wasm_exports_match_l0_constants() {
        assert_eq!(protocol_major(), 2);
        assert_eq!(sas_tag(), "cc-sas-v2");
    }

    #[test]
    fn stateful_wasm_session_enforces_replay_guard_and_roundtrips_online_command() {
        let host = DeviceIdentity::from_seeds([0x10; 32], [0x20; 32]);
        let client = DeviceIdentity::from_seeds([0x30; 32], [0x40; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let salt = [0x77; 32];
        let key = derive_session_key(&shared, &salt).expect("session key");

        let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_client = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };

        // 1. Online command Client -> Host
        let cmd_env = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: host.ed25519_pubkey_hex(),
            client_pubkey_hex: client.ed25519_pubkey_hex(),
            issued_at_ms: 1_760_000_000_000,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        };
        let cmd_json = serde_json::to_string(&cmd_env).expect("cmd json");
        let (payload, compressed) = FrameCodec::encode_named(&cmd_env).expect("encode");
        let frame = wasm_client
            .inner
            .seal_frame(
                StreamKind::Rpc,
                host.target_key_prefix(),
                1,
                &payload,
                compressed,
            )
            .expect("seal cmd");
        let opened = host_cipher.open_frame(&frame).expect("host open");
        let decoded_cmd: ClientCommandEnvelope =
            FrameCodec::decode_named(&opened, frame.header.is_compressed()).expect("decode cmd");
        assert_eq!(decoded_cmd, cmd_env);
        assert!(cmd_json.contains("run_host_doctor"));

        // 2. Host -> Client Event with stateful anti-replay + pre-serialization redaction
        // Includes Cookie header at byte 0, embedded JSON api_key, and truncated streaming PEM
        let tricky_cases = [
            "Set-Cookie: sid=cookie_secret_999; HttpOnly",
            "got Cookie: session=secret_cookie_888",
            "{\"api_key\": \"live_secret_token_987654321\"}",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAstreamingchunk",
        ];
        for (idx, text) in tricky_cases.iter().enumerate() {
            let seq = (idx + 1) as u64;
            let ev = EventEnvelope {
                host_id: host.ed25519_pubkey_hex(),
                event_seq: seq,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_000_000_000 + seq as i64,
                causality_cmd_id: None,
                event: DomainEvent::MessageDelta {
                    text: (*text).to_owned(),
                },
            };
            let (ev_payload, ev_comp) = FrameCodec::encode_named(&ev).expect("encode ev");
            let ev_frame = host_cipher
                .seal_frame(
                    StreamKind::Event,
                    client.target_key_prefix(),
                    seq,
                    &ev_payload,
                    ev_comp,
                )
                .expect("seal ev");
            let wire = ev_frame.encode_wire().expect("wire");

            let out_json = wasm_client
                .open_event_frame_json(&wire)
                .expect("open_event_frame_json succeeds");
            // Returned JSON MUST parse cleanly back into EventEnvelope without corruption!
            let parsed: EventEnvelope =
                serde_json::from_str(&out_json).expect("valid JSON after redaction");
            assert_eq!(parsed.event_seq, seq);
            for leaked in [
                "cookie_secret_999",
                "secret_cookie_888",
                "live_secret_token_987654321",
                "MIIEpAIBAAKCAQEAstreamingchunk",
            ] {
                assert!(!out_json.contains(leaked), "leaked {leaked} in {out_json}");
            }

            // Replay of the exact same wire frame MUST fail with structured FRAME_INTEGRITY_FAILED
            let replay_err = wasm_client.open_event_frame_json(&wire).unwrap_err();
            assert_eq!(replay_err.code, ErrorCode::FrameIntegrityFailed);
        }
    }

    #[test]
    fn vec_02_ios_lru_quota_enforces_event_and_byte_caps_and_preserves_pinned_vault() {
        let mut store = IosProjectionQuotaStore::new();
        store.set_active_task(Some("host-mac"), Some("task-active"));
        store.put_pinned_kv("device_ed25519_seed", "01020304");
        store.put_pinned_draft(PinnedDraft {
            scope_key: "host-mac:task-active".into(),
            text: "重要未发送草稿，严禁淘汰".into(),
            attachment_hashes: vec!["b3hash-1".into()],
            inline_comments_json: Some("[{\"line\":12}]".into()),
            scroll_offset_px: 420,
            updated_at_ms: 1000,
        });
        store.enqueue_offline_command(OfflineMailboxEntry {
            client_cmd_id: "01950000-0000-7000-8000-000000000001".into(),
            host_id: "host-mac".into(),
            sealed_frame_base64: "Q0MCAA==".into(),
            created_at_ms: 1001,
        });
        store.put_pending_decision("host-mac:apr-1", "{\"status\":\"pending\"}");

        // 1. Cross-host isolation: same task_id on host-win11 must NOT collide with host-mac active task
        store.insert_hot_event(
            CachedEventRecord {
                host_id: "host-win11".into(),
                task_id: "task-active".into(),
                event_seq: 1,
                byte_len: 512,
                payload_json: "{\"seq\":1}".into(),
            },
            1,
        );

        // 2. Push 20,000 events + duplicate event_seq check + >16 MiB byte pressure
        for i in 1..=20_000u64 {
            let task_id = if i <= 200 {
                "task-active".to_owned()
            } else {
                format!("task-{:02}", (i % 19) + 1)
            };
            store.insert_hot_event(
                CachedEventRecord {
                    host_id: "host-mac".into(),
                    task_id,
                    event_seq: i,
                    byte_len: 2048,
                    payload_json: format!("{{\"seq\":{i}}}"),
                },
                i as i64,
            );
        }
        // Duplicate insert must not double-count
        let count_before_dup = store.task_event_count("host-mac", "task-active");
        store.insert_hot_event(
            CachedEventRecord {
                host_id: "host-mac".into(),
                task_id: "task-active".into(),
                event_seq: 1,
                byte_len: 2048,
                payload_json: "{\"seq\":1}".into(),
            },
            25_000,
        );
        assert_eq!(store.task_event_count("host-mac", "task-active"), count_before_dup);

        // 3. Push 40 MiB of asset blobs (40 x 1 MiB)
        for b in 0..40u32 {
            store.insert_asset_blob(
                format!("blob-{b:02}"),
                vec![b as u8; 1024 * 1024],
                100_000 + b as i64,
            );
        }

        let usage = store.usage();
        assert!(usage.hot_events as usize <= HOT_PROJECTION_MAX_EVENTS);
        assert!(usage.hot_bytes as usize <= HOT_PROJECTION_MAX_BYTES);
        assert!(usage.blob_bytes as usize <= ASSET_BLOBS_MAX_BYTES);
        assert!(usage.total_cache_bytes as usize <= TOTAL_CACHE_MAX_BYTES);

        // Active task on host-mac, pending approvals, and pinned_vault MUST remain 100% intact!
        assert!(store.has_task_events("host-mac", "task-active"));
        assert!(!store.has_task_events("host-win11", "task-active"));
        assert_eq!(store.pending_decision_count(), 1);
        assert_eq!(store.get_pinned_kv("device_ed25519_seed"), Some("01020304"));
        assert_eq!(store.list_offline_commands().len(), 1);
        assert_eq!(
            store
                .get_pinned_draft("host-mac:task-active")
                .map(|d| d.text.as_str()),
            Some("重要未发送草稿，严禁淘汰")
        );
    }
}
