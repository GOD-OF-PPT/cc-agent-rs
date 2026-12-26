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
    derive_sas_6digit, derive_session_key, encode_hex, open_offline_frame, seal_offline_frame,
    sign_mailbox_enqueue, sign_mailbox_revoke, sign_relay_wss_handshake,
};
use cc_protocol::{
    AppError, ClientCommand, ClientCommandEnvelope, ErrorCode, FrameCodec, GeneratedDeviceIdentity,
    HostCapabilities, ProtocolError, PtyControlFrame, RelayPacket, RtcSignalFrame, StreamKind,
    WIRE_PROTOCOL_MAJOR, WireFrame,
};
use serde::ser::{SerializeMap, SerializeSeq};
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

#[inline(never)]
fn redact_app_error(err: &mut AppError, redactor: &SecretRedactor) {
    redact_in_place(&mut err.summary, redactor);
    if let Some(host) = &mut err.host_id {
        redact_in_place(host, redactor);
    }
    if let Some(drift) = &mut err.drift_conflict {
        for f in &mut drift.drifted_files {
            redact_in_place(f, redactor);
        }
    }
    if let Some(files) = &mut err.conflict_files {
        for f in files.iter_mut() {
            redact_in_place(f, redactor);
        }
    }
}

/// Compact wire-faithful MessagePack-to-JSON bridge for inbound AEAD-authenticated `DomainEvent`
/// payloads (`SR-11` `< 400 KiB` gzip budget). Avoids 4x internally-tagged enum monomorphizations
/// while preserving `f32`/`f64`, 16-byte `Uuid`, map key order, and pre-JSON `SecretRedactor` safety.
enum WasmMsgpackValue {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    F32(f32),
    F64(f64),
    Str(String),
    Seq(Vec<Self>),
    Map(Vec<(String, Self)>),
}

impl<'de> serde::Deserialize<'de> for WasmMsgpackValue {
    #[inline(never)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor;
        impl<'de> serde::de::Visitor<'de> for ValueVisitor {
            type Value = WasmMsgpackValue;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any MessagePack value")
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::Null)
            }

            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::Null)
            }

            fn visit_some<D: serde::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                <WasmMsgpackValue as serde::Deserialize>::deserialize(deserializer)
            }

            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::Bool(v))
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::I64(v))
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::U64(v))
            }

            fn visit_f32<E: serde::de::Error>(self, v: f32) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::F32(v))
            }

            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::F64(v))
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::Str(v.to_owned()))
            }

            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(WasmMsgpackValue::Str(v))
            }

            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                if let Ok(u) = uuid::Uuid::from_slice(v) {
                    Ok(WasmMsgpackValue::Str(u.to_string()))
                } else {
                    Ok(WasmMsgpackValue::Str(encode_hex(v)))
                }
            }

            fn visit_byte_buf<E: serde::de::Error>(self, v: Vec<u8>) -> Result<Self::Value, E> {
                self.visit_bytes(&v)
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(64));
                while let Some(elem) = seq.next_element()? {
                    out.push(elem);
                }
                Ok(WasmMsgpackValue::Seq(out))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(map.size_hint().unwrap_or(0).min(32));
                while let Some((k, v)) = map.next_entry::<String, WasmMsgpackValue>()? {
                    out.push((k, v));
                }
                Ok(WasmMsgpackValue::Map(out))
            }
        }
        deserializer.deserialize_any(ValueVisitor)
    }
}

impl serde::Serialize for WasmMsgpackValue {
    #[inline(never)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(b) => serializer.serialize_bool(*b),
            Self::I64(n) => serializer.serialize_i64(*n),
            Self::U64(n) => serializer.serialize_u64(*n),
            Self::F32(f) => serializer.serialize_f32(*f),
            Self::F64(f) => serializer.serialize_f64(*f),
            Self::Str(s) => serializer.serialize_str(s),
            Self::Seq(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Self::Map(entries) => {
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (k, v) in entries {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
    }
}

/// Wire-compatible envelope header for `cc_protocol::EventEnvelope` (`#[serde(rename_all = "camelCase")]`).
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct WasmWireEventEnvelope {
    host_id: String,
    event_seq: u64,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    ts_ms: i64,
    #[serde(default)]
    causality_cmd_id: Option<uuid::Uuid>,
    event: WasmMsgpackValue,
}

/// Recursively redacts ALL string values *before* JSON serialization so JSON delimiters
/// are never corrupted and escaped quotes cannot bypass redaction. Map keys (including
/// externally-tagged enum keys like `"custom"`) are preserved verbatim; structural enum
/// discriminants contain no secret prefixes and therefore survive redaction untouched.
#[inline(never)]
fn redact_wasm_event_value(val: &mut WasmMsgpackValue, redactor: &SecretRedactor) {
    match val {
        WasmMsgpackValue::Str(s) => {
            redact_in_place(s, redactor);
        }
        WasmMsgpackValue::Seq(items) => {
            for item in items {
                redact_wasm_event_value(item, redactor);
            }
        }
        WasmMsgpackValue::Map(entries) => {
            for (_, v) in entries {
                redact_wasm_event_value(v, redactor);
            }
        }
        WasmMsgpackValue::Null
        | WasmMsgpackValue::Bool(_)
        | WasmMsgpackValue::I64(_)
        | WasmMsgpackValue::U64(_)
        | WasmMsgpackValue::F32(_)
        | WasmMsgpackValue::F64(_) => {}
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SubscribeClientAckJson {
    kind: &'static str,
    host_online: bool,
    replayed_frames: u32,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MailboxRevokeAckJson<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    cmd_id: String,
    removed: bool,
    already_consumed: bool,
    remaining_bytes: u64,
    error: &'a Option<AppError>,
}

#[inline(never)]
fn parse_command_envelope_core(raw: &str) -> Result<ClientCommandEnvelope, AppError> {
    serde_json::from_str(raw)
        .map_err(|_| AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None))
}

#[inline(never)]
fn encode_command_envelope_core(env: &ClientCommandEnvelope) -> Result<(Vec<u8>, bool), AppError> {
    FrameCodec::encode_named(env).map_err(|e| e.to_app_error(None))
}

#[inline(never)]
fn decode_relay_packet_core(packet_bytes: &[u8]) -> Result<RelayPacket, AppError> {
    rmp_serde::from_slice(packet_bytes)
        .map_err(|_| AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None))
}

#[inline(never)]
fn encode_relay_packet_core(pkt: &RelayPacket) -> Result<Vec<u8>, AppError> {
    rmp_serde::to_vec_named(pkt)
        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
}

#[inline(never)]
fn parse_and_encode_pty_frame(pty_frame_json: &str) -> Result<(Vec<u8>, bool), AppError> {
    let pty_frame: PtyControlFrame = serde_json::from_str(pty_frame_json)
        .map_err(|_| AppError::from_code(ErrorCode::FrameIntegrityFailed, None, None))?;
    FrameCodec::encode_named(&pty_frame).map_err(|e| e.to_app_error(None))
}

#[inline(never)]
fn open_and_redact_pty_frame_json(
    cipher: &mut SessionCipher,
    frame: &WireFrame,
) -> Result<String, AppError> {
    let plaintext = cipher.open_frame(frame).map_err(|e| e.to_app_error(None))?;
    let mut pty: PtyControlFrame =
        FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
            .map_err(|e| e.to_app_error(None))?;
    if let PtyControlFrame::SpawnFailed { ref mut error, .. } = pty {
        redact_app_error(error, shared_redactor());
    }
    let pty_json = serde_json::to_string(&pty)
        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))?;
    Ok(format!("{{\"kind\":\"pty\",\"pty\":{pty_json}}}"))
}

#[inline(never)]
fn seal_offline_wire_bytes(
    recipient_x: &[u8; 32],
    prefix: [u8; 16],
    kind: StreamKind,
    seq_or_req_id: u64,
    payload: &[u8],
    compressed: bool,
) -> Result<Vec<u8>, AppError> {
    let frame = seal_offline_frame(recipient_x, prefix, kind, seq_or_req_id, payload, compressed)
        .map_err(|e| e.to_app_error(None))?;
    frame.encode_wire().map_err(|e| e.to_app_error(None))
}

#[inline(never)]
fn parse_command_envelope_json(raw: &str) -> Result<ClientCommandEnvelope, JsValue> {
    parse_command_envelope_core(raw).map_err(app_error_js)
}

#[inline(never)]
fn encode_command_envelope_payload(
    env: &ClientCommandEnvelope,
) -> Result<(Vec<u8>, bool), JsValue> {
    encode_command_envelope_core(env).map_err(app_error_js)
}

impl WasmSessionCipher {
    /// Pure-Rust core for `open_event_frame` (testable on native targets without JsValue).
    #[inline(never)]
    pub fn open_event_frame_json(&mut self, wire_bytes: &[u8]) -> Result<String, AppError> {
        let frame = WireFrame::decode_wire(wire_bytes).map_err(|e| e.to_app_error(None))?;
        let plaintext = self
            .inner
            .open_frame(&frame)
            .map_err(|e| e.to_app_error(None))?;
        let mut env: WasmWireEventEnvelope =
            FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                .map_err(|e| e.to_app_error(None))?;
        redact_wasm_event_value(&mut env.event, shared_redactor());
        serde_json::to_string(&env)
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
    }
    /// Decodes an incoming binary `cc-relay` `RelayPacket` (`SubscribeClientAck`, `BlindWireFrame`,
    /// or `MailboxRevokeAck`), decrypting & redacting `EventEnvelope` frames via `WasmSessionCipher`.
    pub fn decode_relay_packet_and_open_event_json(
        &mut self,
        packet_bytes: &[u8],
    ) -> Result<String, AppError> {
        let pkt = decode_relay_packet_core(packet_bytes)?;
        match pkt {
            RelayPacket::SubscribeClientAck {
                host_online,
                replayed_frames,
                ..
            } => serde_json::to_string(&SubscribeClientAckJson {
                kind: "subscribe_client_ack",
                host_online,
                replayed_frames,
            })
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None)),
            RelayPacket::BlindWireFrame { raw_wire_frame } => {
                let frame =
                    WireFrame::decode_wire(&raw_wire_frame).map_err(|e| e.to_app_error(None))?;
                if frame.header.is_sealed_offline() {
                    Ok("{\"kind\":\"ignored\"}".to_owned())
                } else if frame.header.stream_kind == StreamKind::Event {
                    let ev_json = self.open_event_frame_json(&raw_wire_frame)?;
                    Ok(format!("{{\"kind\":\"event\",\"event\":{ev_json}}}"))
                } else if frame.header.stream_kind == StreamKind::Pty {
                    open_and_redact_pty_frame_json(&mut self.inner, &frame)
                } else {
                    Ok("{\"kind\":\"ignored\"}".to_owned())
                }
            }
            RelayPacket::MailboxRevokeAck {
                cmd_id,
                removed,
                already_consumed,
                remaining_bytes,
                error,
            } => serde_json::to_string(&MailboxRevokeAckJson {
                kind: Some("mailbox_revoke_ack"),
                cmd_id: cmd_id.to_string(),
                removed,
                already_consumed,
                remaining_bytes,
                error: &error,
            })
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None)),
            _ => Ok("{\"kind\":\"ignored\"}".to_owned()),
        }
    }

    /// Pure-Rust core sealing a `PtyControlFrame` onto `StreamKind::Pty = 3` wrapped in
    /// `RelayPacket::BlindWireFrame` for mobile E2EE binary WSS delivery (`S-15`).
    pub fn seal_pty_relay_packet_bytes(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, AppError> {
        let target_ed: [u8; 32] =
            decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
        let (payload, compressed) = parse_and_encode_pty_frame(pty_frame_json)?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let wf = self
            .inner
            .seal_frame(StreamKind::Pty, prefix, seq_or_req_id, &payload, compressed)
            .map_err(|e| e.to_app_error(None))?;
        let raw_wire_frame = wf.encode_wire().map_err(|e| e.to_app_error(None))?;
        encode_relay_packet_core(&RelayPacket::BlindWireFrame { raw_wire_frame })
    }

    /// Pure-Rust core sealing a raw L0 `WireFrame` (`StreamKind::Rtc = 5`, `RtcSignalFrame::LanPing`)
    /// for double-layer AEAD verification & keepalive over browser `RTCDataChannel` (`S-32`).
    pub fn seal_rtc_lan_ping_frame_bytes(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        sent_at_us: u64,
    ) -> Result<Vec<u8>, AppError> {
        let target_ed: [u8; 32] =
            decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
        let ping = RtcSignalFrame::LanPing { sent_at_us };
        let (payload, compressed) =
            FrameCodec::encode_named(&ping).map_err(|e| e.to_app_error(None))?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let wf = self
            .inner
            .seal_frame(StreamKind::Rtc, prefix, seq_or_req_id, &payload, compressed)
            .map_err(|e| e.to_app_error(None))?;
        wf.encode_wire().map_err(|e| e.to_app_error(None))
    }

    /// Pure-Rust core sealing a raw L0 `WireFrame` (`StreamKind::Pty = 3`) for direct LAN DataChannel.
    pub fn seal_pty_lan_wire_frame_bytes(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: u64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, AppError> {
        let target_ed: [u8; 32] =
            decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
        let (payload, compressed) = parse_and_encode_pty_frame(pty_frame_json)?;
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&target_ed[..16]);
        let wf = self
            .inner
            .seal_frame(StreamKind::Pty, prefix, seq_or_req_id, &payload, compressed)
            .map_err(|e| e.to_app_error(None))?;
        wf.encode_wire().map_err(|e| e.to_app_error(None))
    }

    /// Pure-Rust core decrypting an incoming raw L0 `WireFrame` directly from `RTCDataChannel`
    /// (`cc-e2ee-v2`), authenticating 36B AAD + ChaCha20-Poly1305 & redacting events/PTY (`S-32`).
    pub fn open_lan_wire_frame_json(&mut self, wire_bytes: &[u8]) -> Result<String, AppError> {
        let frame = WireFrame::decode_wire(wire_bytes).map_err(|e| e.to_app_error(None))?;
        if frame.header.is_sealed_offline() {
            return Ok("{\"kind\":\"ignored\"}".to_owned());
        }
        match frame.header.stream_kind {
            StreamKind::Event => {
                let ev_json = self.open_event_frame_json(wire_bytes)?;
                Ok(format!("{{\"kind\":\"event\",\"event\":{ev_json}}}"))
            }
            StreamKind::Pty => open_and_redact_pty_frame_json(&mut self.inner, &frame),
            StreamKind::Rtc => {
                let plaintext = self
                    .inner
                    .open_frame(&frame)
                    .map_err(|e| e.to_app_error(None))?;
                let rtc_frame: RtcSignalFrame =
                    FrameCodec::decode_named(&plaintext, frame.header.is_compressed())
                        .map_err(|e| e.to_app_error(None))?;
                match rtc_frame {
                    RtcSignalFrame::LanPong { sent_at_us } => {
                        Ok(format!("{{\"kind\":\"lan_pong\",\"sentAtUs\":{sent_at_us}}}"))
                    }
                    _ => Ok("{\"kind\":\"ignored\"}".to_owned()),
                }
            }
            _ => Ok("{\"kind\":\"ignored\"}".to_owned()),
        }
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
        let env = parse_command_envelope_json(command_envelope_json)?;
        let (payload, compressed) = encode_command_envelope_payload(&env)?;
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

    /// Decodes a binary `RelayPacket` from `cc-relay` `/ws/e2ee` and decrypts event / PTY frames in one step.
    pub fn decode_relay_packet_and_open_event(
        &mut self,
        packet_bytes: &[u8],
    ) -> Result<String, JsValue> {
        self.decode_relay_packet_and_open_event_json(packet_bytes)
            .map_err(app_error_js)
    }

    /// Seals an outbound `PtyControlFrame` (`StreamKind::Pty = 3`) inside a binary `RelayPacket::BlindWireFrame`.
    pub fn seal_pty_relay_packet(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: f64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let seq = if seq_or_req_id.is_finite() && seq_or_req_id >= 0.0 {
            seq_or_req_id as u64
        } else {
            1
        };
        self.seal_pty_relay_packet_bytes(target_ed25519_hex, seq, pty_frame_json)
            .map_err(app_error_js)
    }

    /// Seals an outbound `RtcSignalFrame::LanPing` (`StreamKind::Rtc = 5`) as a raw L0 AEAD `WireFrame`
    /// for browser `RTCDataChannel` verification & keepalive (`S-32`).
    pub fn seal_rtc_lan_ping_frame(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: f64,
        sent_at_us: f64,
    ) -> Result<Vec<u8>, JsValue> {
        let seq = if seq_or_req_id.is_finite() && seq_or_req_id >= 0.0 {
            seq_or_req_id as u64
        } else {
            1
        };
        let ts = if sent_at_us.is_finite() && sent_at_us >= 0.0 {
            sent_at_us as u64
        } else {
            0
        };
        self.seal_rtc_lan_ping_frame_bytes(target_ed25519_hex, seq, ts)
            .map_err(app_error_js)
    }

    /// Seals an outbound `PtyControlFrame` (`StreamKind::Pty = 3`) as a raw L0 AEAD `WireFrame`
    /// for zero-VPS direct `RTCDataChannel` delivery (`S-32`).
    pub fn seal_pty_lan_wire_frame(
        &mut self,
        target_ed25519_hex: &str,
        seq_or_req_id: f64,
        pty_frame_json: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let seq = if seq_or_req_id.is_finite() && seq_or_req_id >= 0.0 {
            seq_or_req_id as u64
        } else {
            1
        };
        self.seal_pty_lan_wire_frame_bytes(target_ed25519_hex, seq, pty_frame_json)
            .map_err(app_error_js)
    }

    /// Decrypts & authenticates a raw L0 `WireFrame` arriving directly over `RTCDataChannel` (`S-32`).
    pub fn open_lan_wire_frame(&mut self, wire_bytes: &[u8]) -> Result<String, JsValue> {
        self.open_lan_wire_frame_json(wire_bytes)
            .map_err(app_error_js)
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

    let mut env = parse_command_envelope_json(envelope_json)?;
    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    identity.sign_command_envelope(&mut env).map_err(crypto_err_js)?;

    let (payload, compressed) = encode_command_envelope_payload(&env)?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);

    seal_offline_wire_bytes(
        &recipient_x,
        prefix,
        StreamKind::Rpc,
        seq_or_req_id,
        &payload,
        compressed,
    )
    .map_err(app_error_js)
}

/// Signs a Sealed Offline Mailbox revocation digest inside the PWA Web Worker (`S-05` §3).
#[wasm_bindgen]
pub fn sign_mailbox_revoke_hex(
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    cmd_id_str: &str,
    now_ms: f64,
) -> Result<String, JsValue> {
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let ed_seed: [u8; 32] = decode_hex_array(client_ed25519_seed_hex).map_err(crypto_err_js)?;
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;
    let cmd_id = uuid::Uuid::parse_str(cmd_id_str).map_err(|_| internal_err_js())?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);
    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    Ok(sign_mailbox_revoke(&identity, &prefix, cmd_id, now_ms as i64))
}

/// Encodes a binary MessagePack `RelayPacket::SubscribeClient` for `cc-relay` `/ws/e2ee` (`S-05` §4.1).
#[wasm_bindgen]
pub fn encode_relay_subscribe_client(
    target_ed25519_hex: &str,
    since_seq: f64,
) -> Result<Vec<u8>, JsValue> {
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);
    let pkt = RelayPacket::SubscribeClient {
        target_key_prefix: prefix,
        since_seq: if since_seq.is_finite() && since_seq >= 0.0 {
            since_seq as u64
        } else {
            0
        },
    };
    encode_relay_packet_core(&pkt).map_err(app_error_js)
}

/// Signs and encodes a binary MessagePack `RelayPacket::MailboxRevoke` for `cc-relay` `/ws/e2ee` (`S-05` §3).
#[wasm_bindgen]
pub fn encode_relay_mailbox_revoke(
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    cmd_id_str: &str,
    now_ms: f64,
) -> Result<Vec<u8>, JsValue> {
    let target_ed: [u8; 32] = decode_hex_array(target_ed25519_hex).map_err(crypto_err_js)?;
    let ed_seed: [u8; 32] = decode_hex_array(client_ed25519_seed_hex).map_err(crypto_err_js)?;
    let x_seed: [u8; 32] = decode_hex_array(client_x25519_seed_hex).map_err(crypto_err_js)?;
    let cmd_id = uuid::Uuid::parse_str(cmd_id_str).map_err(|_| internal_err_js())?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);
    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    let ts_ms = now_ms as i64;
    let sig_hex = sign_mailbox_revoke(&identity, &prefix, cmd_id, ts_ms);
    let pkt = RelayPacket::MailboxRevoke {
        target_key_prefix: prefix,
        cmd_id,
        sender_pubkey_hex: identity.ed25519_pubkey_hex(),
        now_ms: ts_ms,
        sig_hex,
    };
    encode_relay_packet_core(&pkt).map_err(app_error_js)
}

/// Decodes a binary `RelayPacket::MailboxRevokeAck` returned by `cc-relay` `/ws/e2ee` into JSON.
#[wasm_bindgen]
pub fn decode_relay_revoke_ack_json(packet_bytes: &[u8]) -> Result<String, JsValue> {
    let pkt = decode_relay_packet_core(packet_bytes).map_err(app_error_js)?;
    match pkt {
        RelayPacket::MailboxRevokeAck {
            cmd_id,
            removed,
            already_consumed,
            remaining_bytes,
            error,
        } => serde_json::to_string(&MailboxRevokeAckJson {
            kind: None,
            cmd_id: cmd_id.to_string(),
            removed,
            already_consumed,
            remaining_bytes,
            error: &error,
        })
        .map_err(|_| internal_err_js()),
        _ => Err(app_error_js(AppError::from_code(
            ErrorCode::FrameIntegrityFailed,
            None,
            None,
        ))),
    }
}

/// Wire-compatible mirror of `cc_transport::TransportHandshakeHello` (`S-36`).
#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(test, derive(serde::Deserialize))]
struct WasmTransportHandshakeHello {
    client_major: u8,
    client_minor: u8,
    client_ed25519_pub_hex: String,
    client_x25519_pub_hex: String,
    since_seq: u64,
    #[serde(default)]
    pairing_handshake_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handshake_sig_hex: Option<String>,
}

/// Wire-compatible mirror of `cc_transport::CommandAck` (`S-36`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WasmCommandAck {
    client_cmd_id: uuid::Uuid,
    queued_offline: bool,
    #[serde(default)]
    result_seq: Option<u64>,
    #[serde(default)]
    already_consumed: bool,
}

/// Wire-compatible mirror of `cc_transport::TransportHandshakeWelcome` (`S-36`).
#[derive(Debug, Clone, serde::Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct WasmTransportHandshakeWelcome {
    host_id: String,
    host_alias: String,
    capabilities: HostCapabilities,
    #[allow(dead_code)]
    session_salt: [u8; 32],
    #[serde(default)]
    error: Option<AppError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relay_session_key_hex: Option<String>,
}

/// Wire-compatible mirror of `cc_transport::TransportRpcReply` (`S-36`).
#[derive(Debug, Clone, serde::Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(tag = "status", rename_all = "snake_case")]
enum WasmTransportRpcReply {
    Ack(WasmCommandAck),
    Err(AppError),
}

/// Wire-compatible mirror of `cc_transport::wss::RelayWssRpcEnvelope` (`S-36`).
#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(test, derive(serde::Deserialize))]
#[serde(tag = "op", rename_all = "snake_case")]
enum WasmRelayWssRpcEnvelope {
    Handshake {
        hello: WasmTransportHandshakeHello,
        reply_x25519_pub: [u8; 32],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sig_hex: Option<String>,
    },
    Command {
        hello: WasmTransportHandshakeHello,
        command: Box<ClientCommandEnvelope>,
        reply_x25519_pub: [u8; 32],
    },
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MailboxEnqueueAckJson<'a> {
    kind: &'static str,
    cmd_id: String,
    accepted: bool,
    queued_count: u32,
    used_bytes: u64,
    quota_bytes: u64,
    error: &'a Option<AppError>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct HandshakeWelcomeJson<'a> {
    kind: &'static str,
    req_id: u64,
    host_id: &'a str,
    host_alias: &'a str,
    capabilities: &'a HostCapabilities,
    relay_session_key_hex: &'a Option<String>,
    error: &'a Option<AppError>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RpcAckReplyJson<'a> {
    kind: &'static str,
    req_id: u64,
    ack: &'a WasmCommandAck,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RpcErrReplyJson<'a> {
    kind: &'static str,
    req_id: u64,
    error: &'a AppError,
}

fn f64_to_u64_positive(v: f64, default_val: u64) -> u64 {
    if v.is_finite() && v >= 0.0 {
        v as u64
    } else {
        default_val
    }
}

/// Pure-Rust core for `encode_relay_wss_handshake_packet` (`S-36` / `S-35` R2 Ed25519 PoP).
#[inline(never)]
pub fn encode_relay_wss_handshake_packet_bytes(
    host_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    req_id: u64,
    client_minor: u8,
) -> Result<Vec<u8>, AppError> {
    let host_x: [u8; 32] = decode_hex_array(host_x25519_hex).map_err(|e| e.to_app_error(None))?;
    let target_ed: [u8; 32] =
        decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
    let ed_seed: [u8; 32] =
        decode_hex_array(client_ed25519_seed_hex).map_err(|e| e.to_app_error(None))?;
    let x_seed: [u8; 32] =
        decode_hex_array(client_x25519_seed_hex).map_err(|e| e.to_app_error(None))?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);

    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    let reply_x25519_pub = identity.x25519_pubkey_bytes();
    let sig_hex = sign_relay_wss_handshake(
        &identity,
        &prefix,
        WIRE_PROTOCOL_MAJOR,
        client_minor,
        &reply_x25519_pub,
    );
    let envelope = WasmRelayWssRpcEnvelope::Handshake {
        hello: WasmTransportHandshakeHello {
            client_major: WIRE_PROTOCOL_MAJOR,
            client_minor,
            client_ed25519_pub_hex: identity.ed25519_pubkey_hex(),
            client_x25519_pub_hex: identity.x25519_pubkey_hex(),
            since_seq: u64::MAX,
            pairing_handshake_only: false,
            handshake_sig_hex: None,
        },
        reply_x25519_pub,
        sig_hex: Some(sig_hex),
    };
    let (payload, compressed) =
        FrameCodec::encode_named(&envelope).map_err(|e| e.to_app_error(None))?;
    let raw_wire_frame =
        seal_offline_wire_bytes(&host_x, prefix, StreamKind::Rpc, req_id, &payload, compressed)?;
    encode_relay_packet_core(&RelayPacket::BlindWireFrame { raw_wire_frame })
}

/// Seals a signed Tier-3 Relay WSS `Handshake` RPC packet (`RelayPacket::BlindWireFrame`) (`S-36`).
#[wasm_bindgen]
pub fn encode_relay_wss_handshake_packet(
    host_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    req_id: f64,
    client_minor: u8,
) -> Result<Vec<u8>, JsValue> {
    encode_relay_wss_handshake_packet_bytes(
        host_x25519_hex,
        target_ed25519_hex,
        client_ed25519_seed_hex,
        client_x25519_seed_hex,
        f64_to_u64_positive(req_id, 1),
        client_minor,
    )
    .map_err(app_error_js)
}

/// Pure-Rust core for `encode_relay_wss_command_packet` (`S-36`).
#[inline(never)]
pub fn encode_relay_wss_command_packet_bytes(
    host_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    req_id: u64,
    client_minor: u8,
    envelope_json: &str,
) -> Result<Vec<u8>, AppError> {
    let host_x: [u8; 32] = decode_hex_array(host_x25519_hex).map_err(|e| e.to_app_error(None))?;
    let target_ed: [u8; 32] =
        decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
    let ed_seed: [u8; 32] =
        decode_hex_array(client_ed25519_seed_hex).map_err(|e| e.to_app_error(None))?;
    let x_seed: [u8; 32] =
        decode_hex_array(client_x25519_seed_hex).map_err(|e| e.to_app_error(None))?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);

    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    let mut env = parse_command_envelope_core(envelope_json)?;
    env.client_pubkey_hex = identity.ed25519_pubkey_hex();
    identity
        .sign_command_envelope(&mut env)
        .map_err(|e| e.to_app_error(None))?;

    let pairing_handshake_only = matches!(
        env.command,
        ClientCommand::CompletePairingHandshake { .. }
    );
    let rpc = WasmRelayWssRpcEnvelope::Command {
        hello: WasmTransportHandshakeHello {
            client_major: WIRE_PROTOCOL_MAJOR,
            client_minor,
            client_ed25519_pub_hex: identity.ed25519_pubkey_hex(),
            client_x25519_pub_hex: identity.x25519_pubkey_hex(),
            since_seq: u64::MAX,
            pairing_handshake_only,
            handshake_sig_hex: None,
        },
        command: Box::new(env),
        reply_x25519_pub: identity.x25519_pubkey_bytes(),
    };
    let (payload, compressed) =
        FrameCodec::encode_named(&rpc).map_err(|e| e.to_app_error(None))?;
    let raw_wire_frame =
        seal_offline_wire_bytes(&host_x, prefix, StreamKind::Rpc, req_id, &payload, compressed)?;
    encode_relay_packet_core(&RelayPacket::BlindWireFrame { raw_wire_frame })
}

/// Signs and seals an online `ClientCommandEnvelope` for Tier-3 Relay WSS RPC (`S-36`).
#[wasm_bindgen]
pub fn encode_relay_wss_command_packet(
    host_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    req_id: f64,
    client_minor: u8,
    envelope_json: &str,
) -> Result<Vec<u8>, JsValue> {
    encode_relay_wss_command_packet_bytes(
        host_x25519_hex,
        target_ed25519_hex,
        client_ed25519_seed_hex,
        client_x25519_seed_hex,
        f64_to_u64_positive(req_id, 1),
        client_minor,
        envelope_json,
    )
    .map_err(app_error_js)
}

/// Pure-Rust core for `decode_relay_wss_rpc_reply_json` (`S-36`).
#[inline(never)]
pub fn decode_relay_wss_rpc_reply_string(
    client_x25519_seed_hex: &str,
    packet_bytes: &[u8],
) -> Result<String, AppError> {
    let x_seed: [u8; 32] =
        decode_hex_array(client_x25519_seed_hex).map_err(|e| e.to_app_error(None))?;
    let pkt = decode_relay_packet_core(packet_bytes)?;
    match pkt {
        RelayPacket::SubscribeClientAck {
            host_online,
            replayed_frames,
            ..
        } => serde_json::to_string(&SubscribeClientAckJson {
            kind: "subscribe_client_ack",
            host_online,
            replayed_frames,
        })
        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None)),
        RelayPacket::MailboxEnqueueAck {
            cmd_id,
            ok,
            queued_count,
            used_bytes,
            mut error,
        } => {
            if let Some(ref mut err) = error {
                redact_app_error(err, shared_redactor());
            }
            serde_json::to_string(&MailboxEnqueueAckJson {
                kind: "mailbox_enqueue_ack",
                cmd_id: cmd_id.to_string(),
                accepted: ok,
                queued_count,
                used_bytes,
                quota_bytes: cc_protocol::RELAY_MAILBOX_QUOTA_BYTES,
                error: &error,
            })
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
        }
        RelayPacket::BlindWireFrame { raw_wire_frame } => {
            let wf = WireFrame::decode_wire(&raw_wire_frame).map_err(|e| e.to_app_error(None))?;
            if !wf.header.is_sealed_offline() || wf.header.stream_kind != StreamKind::Rpc {
                return Ok("{\"kind\":\"ignored\"}".to_owned());
            }
            let plaintext = match open_offline_frame(&x_seed, &wf) {
                Ok(pt) => pt,
                // Another client's RPC reply broadcast on the shared host topic: ignore cleanly.
                Err(_) => return Ok("{\"kind\":\"ignored\"}".to_owned()),
            };
            let req_id = wf.header.seq_or_req_id;
            if let Ok(reply) =
                FrameCodec::decode_named::<WasmTransportRpcReply>(&plaintext, wf.header.is_compressed())
            {
                return match reply {
                    WasmTransportRpcReply::Ack(ack) => serde_json::to_string(&RpcAckReplyJson {
                        kind: "rpc_ack",
                        req_id,
                        ack: &ack,
                    })
                    .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None)),
                    WasmTransportRpcReply::Err(mut err) => {
                        redact_app_error(&mut err, shared_redactor());
                        serde_json::to_string(&RpcErrReplyJson {
                            kind: "rpc_err",
                            req_id,
                            error: &err,
                        })
                        .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
                    }
                };
            }
            let mut welcome: WasmTransportHandshakeWelcome =
                FrameCodec::decode_named(&plaintext, wf.header.is_compressed())
                    .map_err(|e| e.to_app_error(None))?;
            if let Some(ref mut err) = welcome.error {
                redact_app_error(err, shared_redactor());
            }
            serde_json::to_string(&HandshakeWelcomeJson {
                kind: "handshake_welcome",
                req_id,
                host_id: &welcome.host_id,
                host_alias: &welcome.host_alias,
                capabilities: &welcome.capabilities,
                relay_session_key_hex: &welcome.relay_session_key_hex,
                error: &welcome.error,
            })
            .map_err(|_| AppError::from_code(ErrorCode::InternalError, None, None))
        }
        _ => Ok("{\"kind\":\"ignored\"}".to_owned()),
    }
}

/// Decodes a `RelayPacket` reply (`SubscribeClientAck`, `MailboxEnqueueAck`, or sealed `StreamKind::Rpc`
/// `TransportRpcReply` / `TransportHandshakeWelcome`) into structured JSON (`S-36`).
#[wasm_bindgen]
pub fn decode_relay_wss_rpc_reply_json(
    client_x25519_seed_hex: &str,
    packet_bytes: &[u8],
) -> Result<String, JsValue> {
    decode_relay_wss_rpc_reply_string(client_x25519_seed_hex, packet_bytes).map_err(app_error_js)
}

/// Pure-Rust core for `encode_relay_mailbox_enqueue_packet` (`S-36`).
#[inline(never)]
pub fn encode_relay_mailbox_enqueue_packet_bytes(
    host_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    envelope_json: &str,
    now_ms: i64,
) -> Result<Vec<u8>, AppError> {
    let host_x: [u8; 32] = decode_hex_array(host_x25519_hex).map_err(|e| e.to_app_error(None))?;
    let target_ed: [u8; 32] =
        decode_hex_array(target_ed25519_hex).map_err(|e| e.to_app_error(None))?;
    let ed_seed: [u8; 32] =
        decode_hex_array(client_ed25519_seed_hex).map_err(|e| e.to_app_error(None))?;
    let x_seed: [u8; 32] =
        decode_hex_array(client_x25519_seed_hex).map_err(|e| e.to_app_error(None))?;
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&target_ed[..16]);

    let identity = DeviceIdentity::from_seeds(ed_seed, x_seed);
    let mut env = parse_command_envelope_core(envelope_json)?;
    env.client_pubkey_hex = identity.ed25519_pubkey_hex();
    identity
        .sign_command_envelope(&mut env)
        .map_err(|e| e.to_app_error(None))?;
    let cmd_id = env.client_cmd_id;

    let (payload, compressed) = encode_command_envelope_core(&env)?;
    let raw_sealed_frame =
        seal_offline_wire_bytes(&host_x, prefix, StreamKind::Rpc, 1, &payload, compressed)?;
    let sig_hex = sign_mailbox_enqueue(&identity, &prefix, cmd_id, &raw_sealed_frame, now_ms);

    let pkt = RelayPacket::MailboxEnqueue {
        target_key_prefix: prefix,
        cmd_id,
        sender_pubkey_hex: identity.ed25519_pubkey_hex(),
        raw_sealed_frame,
        now_ms,
        sig_hex,
    };
    encode_relay_packet_core(&pkt)
}

/// Signs and seals a `ClientCommandEnvelope` into a binary `RelayPacket::MailboxEnqueue` (`S-36`).
#[wasm_bindgen]
pub fn encode_relay_mailbox_enqueue_packet(
    host_x25519_hex: &str,
    target_ed25519_hex: &str,
    client_ed25519_seed_hex: &str,
    client_x25519_seed_hex: &str,
    envelope_json: &str,
    now_ms: f64,
) -> Result<Vec<u8>, JsValue> {
    encode_relay_mailbox_enqueue_packet_bytes(
        host_x25519_hex,
        target_ed25519_hex,
        client_ed25519_seed_hex,
        client_x25519_seed_hex,
        envelope_json,
        now_ms as i64,
    )
    .map_err(app_error_js)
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
    use cc_protocol::{
        ClientCommand, DomainEvent, EventEnvelope, OfflineMailboxEntry, PinnedDraft,
    };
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
            mentions_json: Some("[{\"relPath\":\"src/lib.rs\",\"isDir\":false}]".into()),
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

    #[test]
    fn wasm_worker_20_cycle_catchup_and_mailbox_revoke_signature_stay_under_300ms() {
        let host = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
        let client = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let key = derive_session_key(&shared, &[0x88; 32]).expect("key");
        let prefix = host.target_key_prefix();

        let cmd_id = Uuid::now_v7();
        let sig = sign_mailbox_revoke(&client, &prefix, cmd_id, 1_760_000_000_000);
        cc_crypto::verify_mailbox_revoke(
            &client.ed25519_pubkey_hex(),
            &prefix,
            cmd_id,
            1_760_000_000_000,
            &sig,
        )
        .expect("revoke sig valid");

        assert_eq!(sig.len(), 128);

        // Verify RelayPacket::SubscribeClient + BlindWireFrame round-trip through WasmSessionCipher
        let sub_pkt = RelayPacket::SubscribeClient {
            target_key_prefix: prefix,
            since_seq: 12,
        };
        let sub_bytes = rmp_serde::to_vec_named(&sub_pkt).expect("encode sub");
        let decoded_sub: RelayPacket = rmp_serde::from_slice(&sub_bytes).expect("decode sub");
        assert_eq!(decoded_sub, sub_pkt);

        let mut host_c = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_c = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };
        let sample_ev = EventEnvelope {
            host_id: "host-mac-01".into(),
            event_seq: 13,
            project_id: None,
            task_id: Some("task-1".into()),
            session_id: None,
            ts_ms: 1_760_000_000_013,
            causality_cmd_id: None,
            event: DomainEvent::MessageDelta {
                text: "relay blind frame".into(),
            },
        };
        let (ep, ec) = FrameCodec::encode_named(&sample_ev).expect("encode ev");
        let ewf = host_c
            .seal_frame(StreamKind::Event, prefix, 13, &ep, ec)
            .expect("seal ev");
        let relay_bytes = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
            raw_wire_frame: ewf.encode_wire().expect("wire"),
        })
        .expect("encode blind");
        let opened_relay = wasm_c
            .decode_relay_packet_and_open_event_json(&relay_bytes)
            .expect("decode relay blind frame");
        let parsed_relay: serde_json::Value =
            serde_json::from_str(&opened_relay).expect("relay json");
        assert_eq!(parsed_relay["kind"], "event");
        assert_eq!(parsed_relay["event"]["eventSeq"], 13);

        // 20 consecutive reconnect catch-up cycles decoding 200 events via pure-Rust ruzstd + AEAD + redactor
        for cycle in 0..20u64 {
            let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
            let mut wasm_client = WasmSessionCipher {
                inner: SessionCipher::from_raw_key(key, SessionRole::Client),
            };
            let mut frames = Vec::with_capacity(200);
            for seq in 1..=200u64 {
                let ev = EventEnvelope {
                    host_id: "host-mac-01".into(),
                    event_seq: cycle * 200 + seq,
                    project_id: Some("proj-1".into()),
                    task_id: Some("task-1".into()),
                    session_id: Some("sess-1".into()),
                    ts_ms: 1_760_000_000_000 + seq as i64,
                    causality_cmd_id: None,
                    event: DomainEvent::MessageDelta {
                        text: format!(
                            "cycle={cycle} seq={seq} key={}",
                            concat!("sk-", "proj-fakeSecretToken12345678")
                        ),
                    },
                };
                let (payload, compressed) = FrameCodec::encode_named(&ev).expect("encode");
                let wf = host_cipher
                    .seal_frame(StreamKind::Event, prefix, ev.event_seq, &payload, compressed)
                    .expect("seal");
                frames.push(wf.encode_wire().expect("wire"));
            }

            let t0 = std::time::Instant::now();
            for wire in &frames {
                let json = wasm_client.open_event_frame_json(wire).expect("open");
                assert!(!json.contains("fakeSecretToken12345678"));
            }
            assert!(
                t0.elapsed() < std::time::Duration::from_millis(300),
                "cycle {cycle} WASM catchup took {:?} >= 300ms",
                t0.elapsed()
            );
        }
    }

    #[test]
    fn wasm_session_cipher_roundtrips_e2ee_stream_kind_pty_relay_packets() {
        let host = DeviceIdentity::from_seeds([0x61; 32], [0x62; 32]);
        let client = DeviceIdentity::from_seeds([0x71; 32], [0x72; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let key = derive_session_key(&shared, &[0x99; 32]).expect("key");
        let prefix = host.target_key_prefix();

        let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_client = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };

        // Client seals outbound PtyControlFrame::Input into binary RelayPacket::BlindWireFrame
        let input_frame = PtyControlFrame::Input {
            task_id: Some("task-s15-mobile".into()),
            bytes: b"pnpm dev\n".to_vec(),
        };
        let input_json = serde_json::to_string(&input_frame).expect("json");
        let relay_pkt_bytes = wasm_client
            .seal_pty_relay_packet_bytes(&host.ed25519_pubkey_hex(), 1, &input_json)
            .expect("seal pty relay packet");

        let RelayPacket::BlindWireFrame { raw_wire_frame } =
            rmp_serde::from_slice(&relay_pkt_bytes).expect("decode relay pkt")
        else {
            panic!("expected BlindWireFrame");
        };
        let wf = WireFrame::decode_wire(&raw_wire_frame).expect("decode wire");
        assert_eq!(wf.header.stream_kind, StreamKind::Pty);
        let pt = host_cipher.open_frame(&wf).expect("host open pty");
        let decoded_in: PtyControlFrame =
            FrameCodec::decode_named(&pt, wf.header.is_compressed()).expect("decode input");
        assert_eq!(decoded_in, input_frame);

        // Host replies with StreamKind::Pty Output + a subsequent StreamKind::Event (anti-replay stays intact)
        let out_frame = PtyControlFrame::Output {
            task_id: "task-s15-mobile".into(),
            bytes: b"Local: http://localhost:5173/\r\n".to_vec(),
            dropped_bytes: 0,
            shared_client_count: 2,
            is_replay: false,
        };
        let (op, oc) = FrameCodec::encode_named(&out_frame).expect("encode out");
        let owf = host_cipher
            .seal_frame(StreamKind::Pty, prefix, 1, &op, oc)
            .expect("seal out");
        let out_pkt_bytes = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
            raw_wire_frame: owf.encode_wire().expect("wire"),
        })
        .expect("encode out pkt");
        let opened_pty_json = wasm_client
            .decode_relay_packet_and_open_event_json(&out_pkt_bytes)
            .expect("wasm open pty");
        let parsed_pty: serde_json::Value =
            serde_json::from_str(&opened_pty_json).expect("parse pty json");
        assert_eq!(parsed_pty["kind"], "pty");
        assert_eq!(parsed_pty["pty"]["kind"], "output");
        assert_eq!(parsed_pty["pty"]["shared_client_count"], 2);
    }

    #[test]
    fn wasm_session_cipher_roundtrips_direct_lan_rtc_ping_pong_and_rejects_tamper() {
        let host = DeviceIdentity::from_seeds([0x41; 32], [0x42; 32]);
        let client = DeviceIdentity::from_seeds([0x51; 32], [0x52; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let key = derive_session_key(&shared, &[0x33; 32]).expect("key");
        let prefix = host.target_key_prefix();

        let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_client = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };

        let ping_wire = wasm_client
            .seal_rtc_lan_ping_frame_bytes(&host.ed25519_pubkey_hex(), 7, 1_760_000_001)
            .expect("seal lan ping");
        let wf = WireFrame::decode_wire(&ping_wire).expect("decode ping wire");
        assert_eq!(wf.header.stream_kind, StreamKind::Rtc);
        let pt = host_cipher.open_frame(&wf).expect("host open ping");
        let ping_frame: RtcSignalFrame =
            FrameCodec::decode_named(&pt, wf.header.is_compressed()).expect("decode ping");
        assert_eq!(
            ping_frame,
            RtcSignalFrame::LanPing {
                sent_at_us: 1_760_000_001
            }
        );

        // Host replies with AEAD LanPong over DataChannel
        let pong = RtcSignalFrame::LanPong {
            sent_at_us: 1_760_000_001,
        };
        let (pp, pc) = FrameCodec::encode_named(&pong).expect("encode pong");
        let pwf = host_cipher
            .seal_frame(StreamKind::Rtc, prefix, 7, &pp, pc)
            .expect("seal pong");
        let mut pong_wire = pwf.encode_wire().expect("encode pong wire");

        // 1-bit tamper MUST fail AEAD open
        let last = pong_wire.len() - 1;
        pong_wire[last] ^= 0x01;
        assert!(wasm_client.open_lan_wire_frame_json(&pong_wire).is_err());
        pong_wire[last] ^= 0x01;

        let opened = wasm_client
            .open_lan_wire_frame_json(&pong_wire)
            .expect("open valid pong");
        let parsed: serde_json::Value = serde_json::from_str(&opened).expect("json");
        assert_eq!(parsed["kind"], "lan_pong");
        assert_eq!(parsed["sentAtUs"], 1_760_000_001);
    }

    #[test]
    fn s36_relay_wss_handshake_command_reply_and_mailbox_enqueue_roundtrip() {
        let host = DeviceIdentity::from_seeds([0x81; 32], [0x82; 32]);
        let client = DeviceIdentity::from_seeds([0x91; 32], [0x92; 32]);
        let host_x_hex = host.x25519_pubkey_hex();
        let host_ed_hex = host.ed25519_pubkey_hex();
        let client_ed_seed = encode_hex(&client.ed25519_seed());
        let client_x_seed = encode_hex(&client.x25519_seed());
        let prefix = host.target_key_prefix();

        // 1. Handshake packet seals signed Ed25519 PoP verifiable by `cc_crypto::verify_relay_wss_handshake`.
        let hs_pkt_bytes = encode_relay_wss_handshake_packet_bytes(
            &host_x_hex,
            &host_ed_hex,
            &client_ed_seed,
            &client_x_seed,
            42,
            0,
        )
        .expect("encode handshake");
        let RelayPacket::BlindWireFrame { raw_wire_frame } =
            rmp_serde::from_slice(&hs_pkt_bytes).expect("decode relay pkt")
        else {
            panic!("expected BlindWireFrame");
        };
        let wf = WireFrame::decode_wire(&raw_wire_frame).expect("decode wire");
        assert!(wf.header.is_sealed_offline());
        assert_eq!(wf.header.stream_kind, StreamKind::Rpc);
        assert_eq!(wf.header.seq_or_req_id, 42);
        let pt = open_offline_frame(&host.x25519_seed(), &wf).expect("host open hs");
        let decoded_hs: WasmRelayWssRpcEnvelope =
            FrameCodec::decode_named(&pt, wf.header.is_compressed()).expect("decode hs");
        match decoded_hs {
            WasmRelayWssRpcEnvelope::Handshake {
                hello,
                reply_x25519_pub,
                sig_hex,
            } => {
                assert_eq!(hello.client_major, WIRE_PROTOCOL_MAJOR);
                assert_eq!(reply_x25519_pub, client.x25519_pubkey_bytes());
                cc_crypto::verify_relay_wss_handshake(
                    &hello.client_ed25519_pub_hex,
                    &prefix,
                    hello.client_major,
                    hello.client_minor,
                    &reply_x25519_pub,
                    sig_hex.as_deref().expect("sig present"),
                )
                .expect("handshake PoP verifies");
            }
            _ => panic!("expected Handshake variant"),
        }

        // 2. Command packet signs `ClientCommandEnvelope` and passes `verify_command_envelope`.
        let cmd_id = Uuid::now_v7();
        let cmd_env = ClientCommandEnvelope {
            client_cmd_id: cmd_id,
            host_id: "host-s36".into(),
            client_pubkey_hex: String::new(),
            issued_at_ms: 1_760_000_000_000,
            command: ClientCommand::RunHostDoctor,
            ed25519_sig_hex: None,
        };
        let cmd_json = serde_json::to_string(&cmd_env).expect("cmd json");
        let cmd_pkt_bytes = encode_relay_wss_command_packet_bytes(
            &host_x_hex,
            &host_ed_hex,
            &client_ed_seed,
            &client_x_seed,
            43,
            0,
            &cmd_json,
        )
        .expect("encode command");
        let RelayPacket::BlindWireFrame { raw_wire_frame } =
            rmp_serde::from_slice(&cmd_pkt_bytes).expect("decode cmd pkt")
        else {
            panic!("expected BlindWireFrame");
        };
        let cwf = WireFrame::decode_wire(&raw_wire_frame).expect("decode cmd wire");
        let cpt = open_offline_frame(&host.x25519_seed(), &cwf).expect("host open cmd");
        let decoded_cmd: WasmRelayWssRpcEnvelope =
            FrameCodec::decode_named(&cpt, cwf.header.is_compressed()).expect("decode cmd");
        match decoded_cmd {
            WasmRelayWssRpcEnvelope::Command { command, .. } => {
                cc_crypto::verify_command_envelope(&command).expect("command sig verifies");
                assert_eq!(command.client_cmd_id, cmd_id);
            }
            _ => panic!("expected Command variant"),
        }

        // 3. `decode_relay_wss_rpc_reply_string` decodes Welcome, Ack, Err (redacted), and MailboxEnqueueAck.
        let welcome = WasmTransportHandshakeWelcome {
            host_id: "host-s36".into(),
            host_alias: "Mac-S36".into(),
            capabilities: HostCapabilities {
                protocol_major: WIRE_PROTOCOL_MAJOR,
                protocol_minor: 0,
                supports_turn_rollback: true,
                supports_remote_clone: true,
                supports_rmcp_team: true,
                supports_str0m_lan: true,
            },
            session_salt: [0u8; 32],
            error: None,
            relay_session_key_hex: Some("aa".repeat(32)),
        };
        let (wp, wc) = FrameCodec::encode_named(&welcome).expect("encode welcome");
        let wwf = seal_offline_frame(&client.x25519_pubkey_bytes(), prefix, StreamKind::Rpc, 42, &wp, wc)
            .expect("seal welcome");
        let w_pkt = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
            raw_wire_frame: wwf.encode_wire().expect("wire"),
        })
        .expect("pkt");
        let w_json: serde_json::Value = serde_json::from_str(
            &decode_relay_wss_rpc_reply_string(&client_x_seed, &w_pkt).expect("decode welcome"),
        )
        .expect("json");
        assert_eq!(w_json["kind"], "handshake_welcome");
        assert_eq!(w_json["reqId"], 42);
        assert_eq!(w_json["relaySessionKeyHex"], "aa".repeat(32));

        let ack_reply = WasmTransportRpcReply::Ack(WasmCommandAck {
            client_cmd_id: cmd_id,
            queued_offline: false,
            result_seq: Some(9),
            already_consumed: false,
        });
        let (ap, ac) = FrameCodec::encode_named(&ack_reply).expect("encode ack");
        let awf = seal_offline_frame(&client.x25519_pubkey_bytes(), prefix, StreamKind::Rpc, 43, &ap, ac)
            .expect("seal ack");
        let a_pkt = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
            raw_wire_frame: awf.encode_wire().expect("wire"),
        })
        .expect("pkt");
        let a_json: serde_json::Value = serde_json::from_str(
            &decode_relay_wss_rpc_reply_string(&client_x_seed, &a_pkt).expect("decode ack"),
        )
        .expect("json");
        assert_eq!(a_json["kind"], "rpc_ack");
        assert_eq!(a_json["reqId"], 43);
        assert_eq!(a_json["ack"]["resultSeq"], 9);

        let synthetic_secret = ["sk", "-live", "SecretToken9999999999999"].concat();
        let err_reply = WasmTransportRpcReply::Err(
            AppError::from_code(ErrorCode::TurnExecutionFailed, Some("host-s36".into()), None)
                .with_summary(format!("leaked token={synthetic_secret}")),
        );
        let (ep, ec) = FrameCodec::encode_named(&err_reply).expect("encode err");
        let ewf = seal_offline_frame(
            &client.x25519_pubkey_bytes(),
            prefix,
            StreamKind::Rpc,
            44,
            &ep,
            ec,
        )
        .expect("seal err");
        let e_pkt = rmp_serde::to_vec_named(&RelayPacket::BlindWireFrame {
            raw_wire_frame: ewf.encode_wire().expect("wire"),
        })
        .expect("pkt");
        let e_json: serde_json::Value = serde_json::from_str(
            &decode_relay_wss_rpc_reply_string(&client_x_seed, &e_pkt).expect("decode err"),
        )
        .expect("json");
        assert_eq!(e_json["kind"], "rpc_err");
        assert_eq!(e_json["reqId"], 44);
        let err_summary = e_json["error"]["summary"].as_str().expect("summary str");
        assert!(
            !err_summary.contains(&synthetic_secret),
            "decoded RPC error MUST redact secrets"
        );
        assert!(err_summary.contains("[REDACTED"));

        // 4. `encode_relay_mailbox_enqueue_packet_bytes` produces verifiable `RelayPacket::MailboxEnqueue`.
        let enq_pkt_bytes = encode_relay_mailbox_enqueue_packet_bytes(
            &host_x_hex,
            &host_ed_hex,
            &client_ed_seed,
            &client_x_seed,
            &cmd_json,
            1_760_000_000_500,
        )
        .expect("encode enqueue");
        let RelayPacket::MailboxEnqueue {
            target_key_prefix,
            cmd_id: enq_id,
            sender_pubkey_hex,
            raw_sealed_frame,
            now_ms,
            sig_hex,
        } = rmp_serde::from_slice(&enq_pkt_bytes).expect("decode enqueue pkt")
        else {
            panic!("expected MailboxEnqueue");
        };
        assert_eq!(target_key_prefix, prefix);
        assert_eq!(enq_id, cmd_id);
        cc_crypto::verify_mailbox_enqueue(
            &sender_pubkey_hex,
            &target_key_prefix,
            enq_id,
            &raw_sealed_frame,
            now_ms,
            &sig_hex,
        )
        .expect("mailbox enqueue signature verifies");

        let enq_ack_pkt = rmp_serde::to_vec_named(&RelayPacket::MailboxEnqueueAck {
            cmd_id,
            ok: true,
            error: None,
            queued_count: 1,
            used_bytes: 1024,
        })
        .expect("encode enqueue ack");
        let enq_ack_json: serde_json::Value = serde_json::from_str(
            &decode_relay_wss_rpc_reply_string(&client_x_seed, &enq_ack_pkt)
                .expect("decode enqueue ack"),
        )
        .expect("json");
        assert_eq!(enq_ack_json["kind"], "mailbox_enqueue_ack");
        assert_eq!(enq_ack_json["accepted"], true);
        assert_eq!(enq_ack_json["usedBytes"], 1024);
        assert_eq!(
            enq_ack_json["quotaBytes"],
            cc_protocol::RELAY_MAILBOX_QUOTA_BYTES
        );
    }

    #[test]
    fn s38_wasm_wire_event_envelope_roundtrips_uuid_f32_custom_role_and_redacts_cleanly() {
        let host = DeviceIdentity::from_seeds([0xA1; 32], [0xA2; 32]);
        let client = DeviceIdentity::from_seeds([0xB1; 32], [0xB2; 32]);
        let shared = host
            .diffie_hellman(&client.x25519_pubkey_bytes())
            .expect("ecdh");
        let key = derive_session_key(&shared, &[0x55; 32]).expect("key");
        let mut host_cipher = SessionCipher::from_raw_key(key, SessionRole::Host);
        let mut wasm_client = WasmSessionCipher {
            inner: SessionCipher::from_raw_key(key, SessionRole::Client),
        };

        let synthetic_secret = ["s", "k-", "projWasmEventSecret987654321"].concat();
        let skipped_cmd_id = Uuid::now_v7();
        let causality_id = Uuid::now_v7();

        let cases = vec![
            EventEnvelope {
                host_id: "host-s38".into(),
                event_seq: 1,
                project_id: Some("proj-1".into()),
                task_id: Some("task-1".into()),
                session_id: Some("sess-1".into()),
                ts_ms: 1_760_700_000_001,
                causality_cmd_id: Some(causality_id),
                event: DomainEvent::OfflineCommandSkipped {
                    client_cmd_id: skipped_cmd_id,
                    reason: cc_protocol::OfflineSkipReason::TaskTerminal,
                    restored_draft: Some(format!("draft with token {synthetic_secret}")),
                },
            },
            EventEnvelope {
                host_id: "host-s38".into(),
                event_seq: 2,
                project_id: Some("proj-1".into()),
                task_id: Some("task-1".into()),
                session_id: Some("sess-1".into()),
                ts_ms: 1_760_700_000_002,
                causality_cmd_id: None,
                event: DomainEvent::MessageCompleted {
                    full_text: "done cleanly".into(),
                    tps: 68.5_f32,
                },
            },
            EventEnvelope {
                host_id: "host-s38".into(),
                event_seq: 3,
                project_id: Some("proj-1".into()),
                task_id: Some("task-1".into()),
                session_id: Some("sess-1".into()),
                ts_ms: 1_760_700_000_003,
                causality_cmd_id: None,
                event: DomainEvent::TurnStarted {
                    turn_seq: 1,
                    role: cc_protocol::RoleSlot::Custom(format!("role {synthetic_secret}")),
                    triple: cc_protocol::ExecutorTriple {
                        harness: cc_protocol::HarnessKind::Claude,
                        model_id: "claude-sonnet-4-6".into(),
                        effort: cc_protocol::EffortLevel::High,
                    },
                    prompt: "inspect src/lib.rs".into(),
                    mentions: vec![],
                    asset_hashes: vec![],
                    missing_mentions: vec![],
                },
            },
            EventEnvelope {
                host_id: "host-s38".into(),
                event_seq: 4,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_700_000_004,
                causality_cmd_id: None,
                event: DomainEvent::TurnFailed {
                    turn_seq: 2,
                    category: cc_protocol::TurnErrorCategory::TransientNetwork,
                    error: AppError::from_code(
                        ErrorCode::LearningPathOutsideWhitelist,
                        Some("host-s38".into()),
                        None,
                    )
                    .with_summary(format!("blocked {synthetic_secret}")),
                    retryable: true,
                },
            },
            EventEnvelope {
                host_id: "host-s38".into(),
                event_seq: 5,
                project_id: None,
                task_id: None,
                session_id: None,
                ts_ms: 1_760_700_000_005,
                causality_cmd_id: None,
                event: DomainEvent::LearningItemUpserted {
                    item: Box::new(cc_protocol::LearningItemDto {
                        item_id: "mem-1".into(),
                        scope: cc_protocol::LearningScope::Global,
                        project_id: None,
                        category: cc_protocol::LearningCategory::PersonaStyle,
                        slug: "concise-zh".into(),
                        title: "简洁中文回复".into(),
                        content: format!("不要输出密钥 {synthetic_secret}"),
                        trigger_globs: vec![],
                        mount_tier: cc_protocol::LearningMountTier::CoreTurn1,
                        positive_count: 2,
                        negative_count: 0,
                        bayesian_utility: 0.7142857,
                        current_revision: 1,
                        source_project_ids: vec!["proj-1".into()],
                        updated_at_ms: 1_760_700_000_005,
                    }),
                    op: cc_protocol::LearningRevisionOp::Create,
                },
            },
            EventEnvelope {
                host_id: "host-s38".into(),
                event_seq: 6,
                project_id: Some("proj-1".into()),
                task_id: Some("task-1".into()),
                session_id: None,
                ts_ms: 1_760_700_000_006,
                causality_cmd_id: None,
                event: DomainEvent::TaskStatusChanged {
                    status: cc_protocol::TaskStatus::Failed,
                    reason: Some(format!("aborted due to {synthetic_secret}")),
                },
            },
        ];

        for env in cases {
            let (payload, compressed) = FrameCodec::encode_named(&env).expect("encode env");
            let wf = host_cipher
                .seal_frame(
                    StreamKind::Event,
                    client.target_key_prefix(),
                    env.event_seq,
                    &payload,
                    compressed,
                )
                .expect("seal");
            let wire = wf.encode_wire().expect("wire");
            let out_json = wasm_client
                .open_event_frame_json(&wire)
                .expect("open_event_frame_json");
            assert!(
                !out_json.contains(&synthetic_secret),
                "secret leaked in {out_json}"
            );
            let parsed: EventEnvelope =
                serde_json::from_str(&out_json).expect("must deserialize back to EventEnvelope");
            assert_eq!(parsed.event_seq, env.event_seq);
            assert_eq!(parsed.causality_cmd_id, env.causality_cmd_id);
            match (&env.event, &parsed.event) {
                (
                    DomainEvent::OfflineCommandSkipped { client_cmd_id, .. },
                    DomainEvent::OfflineCommandSkipped {
                        client_cmd_id: got_id,
                        reason,
                        restored_draft,
                    },
                ) => {
                    assert_eq!(got_id, client_cmd_id);
                    assert_eq!(*reason, cc_protocol::OfflineSkipReason::TaskTerminal);
                    assert!(restored_draft.as_deref().unwrap().contains("[REDACTED"));
                }
                (
                    DomainEvent::MessageCompleted { tps, .. },
                    DomainEvent::MessageCompleted { tps: got_tps, .. },
                ) => {
                    assert_eq!(*got_tps, *tps);
                }
                (
                    DomainEvent::TurnStarted { .. },
                    DomainEvent::TurnStarted {
                        role: cc_protocol::RoleSlot::Custom(r),
                        ..
                    },
                ) => {
                    assert!(r.contains("[REDACTED"));
                }
                (
                    DomainEvent::TurnFailed { .. },
                    DomainEvent::TurnFailed { error, .. },
                ) => {
                    assert_eq!(error.code, ErrorCode::LearningPathOutsideWhitelist);
                    assert!(error.summary.contains("[REDACTED"));
                }
                (
                    DomainEvent::LearningItemUpserted { .. },
                    DomainEvent::LearningItemUpserted { item, op },
                ) => {
                    assert_eq!(*op, cc_protocol::LearningRevisionOp::Create);
                    assert!(item.content.contains("[REDACTED"));
                }
                (
                    DomainEvent::TaskStatusChanged { .. },
                    DomainEvent::TaskStatusChanged { status, reason },
                ) => {
                    assert_eq!(*status, cc_protocol::TaskStatus::Failed);
                    assert!(reason.as_deref().unwrap().contains("[REDACTED"));
                }
                other => panic!("unexpected mismatch: {other:?}"),
            }
        }
    }
}
