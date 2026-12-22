use aho_corasick::AhoCorasick;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::ChaCha20Poly1305;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use ruzstd::decoding::StreamingDecoder;
use serde::{Deserialize, Serialize};
use std::io::Read;
use wasm_bindgen::prelude::*;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmWireEvent {
    pub host_id: String,
    pub seq: u64,
    pub task_id: String,
    pub kind: String,
    pub payload: String,
    #[serde(default)]
    pub harness: Option<String>,
}

/// Derive a 32-byte symmetric key using X25519 ECDH + BLAKE3 KDF,
/// decrypt a ChaCha20-Poly1305 frame, decompress Zstd via pure-Rust `ruzstd`,
/// decode the named MessagePack `WasmWireEvent`, and redact secrets.
#[wasm_bindgen]
pub fn decrypt_decompress_redact(
    client_x25519_secret: &[u8],
    host_x25519_public: &[u8],
    nonce_bytes: &[u8],
    ciphertext: &[u8],
) -> Result<String, JsValue> {
    let sec_arr: [u8; 32] = client_x25519_secret
        .try_into()
        .map_err(|_| JsValue::from_str("invalid secret length"))?;
    let pub_arr: [u8; 32] = host_x25519_public
        .try_into()
        .map_err(|_| JsValue::from_str("invalid pubkey length"))?;
    let nonce_arr: [u8; 12] = nonce_bytes
        .try_into()
        .map_err(|_| JsValue::from_str("invalid nonce length"))?;

    let secret = StaticSecret::from(sec_arr);
    let peer = X25519PublicKey::from(pub_arr);
    let shared = secret.diffie_hellman(&peer);
    let sym_key = blake3::derive_key("cc-agent-rs/v2/session-aead", shared.as_bytes());

    let cipher = ChaCha20Poly1305::new((&sym_key).into());
    let compressed = cipher
        .decrypt((&nonce_arr).into(), ciphertext)
        .map_err(|_| JsValue::from_str("aead decrypt failed"))?;

    let mut decoder = StreamingDecoder::new(compressed.as_slice())
        .map_err(|e| JsValue::from_str(&format!("ruzstd init failed: {e}")))?;
    let mut raw_msgpack = Vec::new();
    decoder
        .read_to_end(&mut raw_msgpack)
        .map_err(|e| JsValue::from_str(&format!("ruzstd read failed: {e}")))?;

    let mut ev: WasmWireEvent = rmp_serde::from_slice(&raw_msgpack)
        .map_err(|e| JsValue::from_str(&format!("msgpack decode failed: {e}")))?;
    ev.payload = redact_secrets_fast(&ev.payload);

    Ok(format!("{}:{}:{}", ev.host_id, ev.seq, ev.payload))
}

#[wasm_bindgen]
pub fn verify_host_ed25519(
    host_ed25519_public: &[u8],
    message: &[u8],
    signature_bytes: &[u8],
) -> bool {
    let Ok(pub_arr): Result<[u8; 32], _> = host_ed25519_public.try_into() else {
        return false;
    };
    let Ok(sig_arr): Result<[u8; 64], _> = signature_bytes.try_into() else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pub_arr) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(message, &sig).is_ok()
}

pub fn redact_secrets_fast(input: &str) -> String {
    const PATTERNS: &[&str] = &[
        "sk-proj-",
        "sk-ant-",
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "AKIA",
        "AIza",
        "Bearer ",
        "-----BEGIN ",
    ];
    let ac = AhoCorasick::new(PATTERNS).expect("valid patterns");
    if !ac.is_match(input) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    let bytes = input.as_bytes();
    while cursor < bytes.len() {
        if let Some(m) = ac.find(&input[cursor..]) {
            let start = cursor + m.start();
            out.push_str(&input[cursor..start]);
            out.push_str("[REDACTED]");
            let mut end = cursor + m.end();
            while end < bytes.len()
                && !matches!(bytes[end], b' ' | b'\n' | b'\r' | b'\t' | b'"' | b'\'' | b',' | b'}' | b')')
            {
                end += 1;
            }
            cursor = end;
        } else {
            out.push_str(&input[cursor..]);
            break;
        }
    }
    out
}
