//! Pure-Rust RFC 8291 (`aes128gcm`) + RFC 8292 (ES256 VAPID JWT) content-free wakeup builder
//! with authoritative server clock, `15 s` per-task burst coalescing & Host DND schedule (`S-05` §1 / `B-07`).

use crate::mailbox::{RelayClock, default_relay_clock};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use cc_crypto::encode_hex;
use cc_protocol::VAPID_COALESCE_WINDOW_MS;
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Deterministic RFC 8292 P-256 base64url VAPID private scalar strictly for unit-test vectors.
pub const DEV_DEFAULT_VAPID_PRIVATE_KEY_B64: &str = "IQ9Ur0ykXoHS9gzfYX0aBjy9lvdrjx_PFUXmie9YRcY";
/// Default VAPID contact subject.
pub const DEFAULT_VAPID_SUBJECT: &str = "mailto:gordonhu2025@gmail.com";

const RECORD_SIZE: u32 = 4096;
const AES128GCM_HEADER_LEN: usize = 16 + 4 + 1 + 65;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VapidError(pub String);

impl std::fmt::Display for VapidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "VAPID wakeup error: {}", self.0)
    }
}

impl std::error::Error for VapidError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltVapidPush {
    pub endpoint: String,
    pub vapid_auth_header: String,
    pub content_encoding: &'static str,
    pub ciphertext: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VapidWakeOutcome {
    Dispatched(BuiltVapidPush),
    Coalesced {
        coalesced_count: u32,
        window_ends_at_ms: i64,
    },
    SuppressedDnd,
}

#[derive(Debug, Clone, Copy)]
struct CoalesceSlot {
    window_start_ms: i64,
    coalesced_count: u32,
}

type CoalesceKey = ([u8; 16], String);
type CoalesceSlotMap = HashMap<CoalesceKey, CoalesceSlot>;
type HostDndWindowMap = HashMap<[u8; 16], (u16, u16)>;

/// Evaluates whether `server_now_ms` falls inside a Host's UTC Do-Not-Disturb quiet window.
/// Supports both same-day windows (e.g., `09:00..17:00`) and overnight wrap-around (`23:00..07:00`).
pub fn is_in_dnd_window(start_min_utc: u16, end_min_utc: u16, server_now_ms: i64) -> bool {
    if start_min_utc >= 1440 || end_min_utc >= 1440 || start_min_utc == end_min_utc {
        return false;
    }
    let minute_of_day = server_now_ms.div_euclid(60_000).rem_euclid(1440) as u16;
    if start_min_utc < end_min_utc {
        minute_of_day >= start_min_utc && minute_of_day < end_min_utc
    } else {
        minute_of_day >= start_min_utc || minute_of_day < end_min_utc
    }
}

/// Pure-Rust zero-`cmake` / zero-`openssl-sys` VAPID wakeup builder enforcing authoritative server
/// `15 s` burst coalescing per `(host_prefix, task_tag)` and Host Do-Not-Disturb windows (`B-07`).
#[derive(Clone)]
pub struct VapidWakeupCoalescer {
    vapid_private_key_b64: String,
    subject: String,
    window_ms: i64,
    clock: RelayClock,
    slots: Arc<Mutex<CoalesceSlotMap>>,
    dnd_windows: Arc<Mutex<HostDndWindowMap>>,
}

impl VapidWakeupCoalescer {
    pub fn new(vapid_private_key_b64: impl Into<String>, subject: impl Into<String>) -> Self {
        Self::with_clock(vapid_private_key_b64, subject, default_relay_clock())
    }

    pub fn with_clock(
        vapid_private_key_b64: impl Into<String>,
        subject: impl Into<String>,
        clock: RelayClock,
    ) -> Self {
        Self {
            vapid_private_key_b64: vapid_private_key_b64.into(),
            subject: subject.into(),
            window_ms: VAPID_COALESCE_WINDOW_MS,
            clock,
            slots: Arc::new(Mutex::new(HashMap::new())),
            dnd_windows: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Generates a fresh CSPRNG P-256 VAPID keypair when `--vapid-key` is omitted on server boot.
    pub fn generate_ephemeral(
        subject: impl Into<String>,
        clock: RelayClock,
    ) -> Result<Self, VapidError> {
        let sk = generate_ephemeral_p256()?;
        let priv_b64 = URL_SAFE_NO_PAD.encode(sk.to_bytes());
        Ok(Self::with_clock(priv_b64, subject, clock))
    }

    /// Deterministic vector key for offline unit tests.
    pub fn dev_default_with_clock(clock: RelayClock) -> Self {
        Self::with_clock(DEV_DEFAULT_VAPID_PRIVATE_KEY_B64, DEFAULT_VAPID_SUBJECT, clock)
    }

    pub fn set_host_dnd_window(
        &self,
        target_key_prefix: [u8; 16],
        window_utc: Option<(u16, u16)>,
    ) -> Result<(), VapidError> {
        let mut guard = self
            .dnd_windows
            .lock()
            .map_err(|_| VapidError("dnd window lock poisoned".into()))?;
        match window_utc {
            Some((start, end)) => {
                if start >= 1440 || end >= 1440 {
                    return Err(VapidError(format!(
                        "invalid DND UTC minutes ({start}, {end}); expected 0..1440"
                    )));
                }
                guard.insert(target_key_prefix, (start, end));
            }
            None => {
                guard.remove(&target_key_prefix);
            }
        }
        Ok(())
    }

    /// Evaluates Host DND schedule + `dnd_active` and authoritative server `15 s` per-`(host_prefix, task_tag)`
    /// burst window, then builds an opaque `~200 B` RFC 8291 `aes128gcm` wakeup packet with zero plaintext.
    pub fn trigger_wakeup(
        &self,
        target_key_prefix: [u8; 16],
        task_tag: &str,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        dnd_active: bool,
    ) -> Result<VapidWakeOutcome, VapidError> {
        let server_now_ms = (self.clock)();
        if dnd_active {
            return Ok(VapidWakeOutcome::SuppressedDnd);
        }

        {
            let dnd_guard = self
                .dnd_windows
                .lock()
                .map_err(|_| VapidError("dnd window lock poisoned".into()))?;
            if let Some(&(start, end)) = dnd_guard.get(&target_key_prefix)
                && is_in_dnd_window(start, end, server_now_ms)
            {
                return Ok(VapidWakeOutcome::SuppressedDnd);
            }
        }

        // Hash task_tag into an opaque 8-byte hex identifier so zero task titles/IDs leak.
        let task_hash = blake3::hash(task_tag.as_bytes());
        let opaque_task_key = encode_hex(&task_hash.as_bytes()[..8]);
        let slot_key = (target_key_prefix, opaque_task_key.clone());

        {
            let mut guard = self
                .slots
                .lock()
                .map_err(|_| VapidError("coalescer lock poisoned".into()))?;
            if let Some(slot) = guard.get_mut(&slot_key)
                && server_now_ms.saturating_sub(slot.window_start_ms) < self.window_ms
            {
                slot.coalesced_count = slot.coalesced_count.saturating_add(1);
                return Ok(VapidWakeOutcome::Coalesced {
                    coalesced_count: slot.coalesced_count,
                    window_ends_at_ms: slot.window_start_ms.saturating_add(self.window_ms),
                });
            }
            guard.insert(
                slot_key,
                CoalesceSlot {
                    window_start_ms: server_now_ms,
                    coalesced_count: 1,
                },
            );
        }

        let vapid_auth_header = build_vapid_auth_header(
            &self.vapid_private_key_b64,
            &self.subject,
            endpoint,
            server_now_ms,
        )?;
        let host_prefix_hex = encode_hex(&target_key_prefix);
        let wakeup_json =
            format!("{{\"v\":2,\"t\":\"wake\",\"h\":\"{host_prefix_hex}\",\"k\":\"{opaque_task_key}\"}}");
        let ciphertext = encrypt_rfc8291_aes128gcm(p256dh, auth, wakeup_json.as_bytes())?;
        if ciphertext.len() > 4096 {
            return Err(VapidError(format!(
                "encrypted wakeup exceeds 4096 bytes: {}",
                ciphertext.len()
            )));
        }

        Ok(VapidWakeOutcome::Dispatched(BuiltVapidPush {
            endpoint: endpoint.to_owned(),
            vapid_auth_header,
            content_encoding: "aes128gcm",
            ciphertext,
        }))
    }
}

fn decode_b64url(input: &str) -> Result<Vec<u8>, VapidError> {
    let trimmed = input.trim();
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .map_err(|e| VapidError(format!("invalid base64url: {e}")))
}

fn extract_origin(endpoint: &str) -> Result<String, VapidError> {
    let trimmed = endpoint.trim();
    let (scheme, rest) = trimmed
        .split_once("://")
        .ok_or_else(|| VapidError("endpoint missing URL scheme".into()))?;
    let host_port = rest.split('/').next().unwrap_or("");
    if host_port.is_empty() {
        return Err(VapidError("endpoint missing host".into()));
    }
    Ok(format!("{scheme}://{host_port}"))
}

fn build_vapid_auth_header(
    vapid_private_key_b64: &str,
    subject: &str,
    endpoint: &str,
    now_ms: i64,
) -> Result<String, VapidError> {
    let priv_bytes = decode_b64url(vapid_private_key_b64)?;
    let signing_key = SigningKey::from_slice(&priv_bytes)
        .map_err(|e| VapidError(format!("invalid P-256 VAPID private key: {e}")))?;
    let verifying_key = signing_key.verifying_key();
    let pub_point = verifying_key.to_encoded_point(false);
    let auth_k = URL_SAFE_NO_PAD.encode(pub_point.as_bytes());

    let aud = extract_origin(endpoint)?;
    let exp = (now_ms / 1000).max(0).saturating_add(12 * 3600);
    let header_json = r#"{"typ":"JWT","alg":"ES256"}"#;
    let claims_json = serde_json::json!({
        "aud": aud,
        "exp": exp,
        "sub": subject,
    })
    .to_string();

    let hdr_b64 = URL_SAFE_NO_PAD.encode(header_json.as_bytes());
    let claims_b64 = URL_SAFE_NO_PAD.encode(claims_json.as_bytes());
    let signing_input = format!("{hdr_b64}.{claims_b64}");
    let sig: Signature = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    Ok(format!("vapid t={signing_input}.{sig_b64}, k={auth_k}"))
}

/// Verifies an RFC 8292 `Authorization: vapid t=<jwt>, k=<pub>` header cryptographically.
pub fn verify_vapid_auth_header(header: &str) -> Result<serde_json::Value, VapidError> {
    let rest = header
        .strip_prefix("vapid ")
        .ok_or_else(|| VapidError("missing 'vapid ' prefix".into()))?;
    let (t_part, k_part) = rest
        .split_once(", ")
        .ok_or_else(|| VapidError("malformed vapid header".into()))?;
    let jwt = t_part
        .strip_prefix("t=")
        .ok_or_else(|| VapidError("missing t= token".into()))?;
    let pub_b64 = k_part
        .strip_prefix("k=")
        .ok_or_else(|| VapidError("missing k= pubkey".into()))?;

    let pub_bytes = decode_b64url(pub_b64)?;
    let vk = VerifyingKey::from_sec1_bytes(&pub_bytes)
        .map_err(|e| VapidError(format!("invalid VAPID pubkey: {e}")))?;

    let mut segs = jwt.split('.');
    let hdr_b64 = segs.next().ok_or_else(|| VapidError("missing jwt header".into()))?;
    let claims_b64 = segs.next().ok_or_else(|| VapidError("missing jwt claims".into()))?;
    let sig_b64 = segs.next().ok_or_else(|| VapidError("missing jwt sig".into()))?;
    if segs.next().is_some() {
        return Err(VapidError("extra jwt segments".into()));
    }

    let sig_bytes = decode_b64url(sig_b64)?;
    let sig = Signature::from_slice(&sig_bytes)
        .map_err(|e| VapidError(format!("invalid ES256 sig bytes: {e}")))?;
    let signing_input = format!("{hdr_b64}.{claims_b64}");
    vk.verify(signing_input.as_bytes(), &sig)
        .map_err(|e| VapidError(format!("ES256 verification failed: {e}")))?;

    let claims_bytes = decode_b64url(claims_b64)?;
    serde_json::from_slice(&claims_bytes)
        .map_err(|e| VapidError(format!("invalid jwt claims JSON: {e}")))
}

fn generate_ephemeral_p256() -> Result<SecretKey, VapidError> {
    for _ in 0..8 {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|e| VapidError(format!("csprng failed: {e}")))?;
        if let Ok(sk) = SecretKey::from_slice(&raw) {
            return Ok(sk);
        }
    }
    Err(VapidError("failed to sample ephemeral P-256 scalar".into()))
}

fn derive_rfc8291_cek_and_nonce(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_pub_65: &[u8],
    as_pub_65: &[u8],
    salt: &[u8; 16],
) -> Result<([u8; 16], [u8; 12]), VapidError> {
    let mut key_info = Vec::with_capacity(14 + 65 + 65);
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(ua_pub_65);
    key_info.extend_from_slice(as_pub_65);

    let hk_auth = Hkdf::<Sha256>::new(Some(auth_secret), ecdh_secret);
    let mut ikm = [0u8; 32];
    hk_auth
        .expand(&key_info, &mut ikm)
        .map_err(|e| VapidError(format!("hkdf ikm expand: {e}")))?;

    let hk_record = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    let mut nonce = [0u8; 12];
    hk_record
        .expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|e| VapidError(format!("hkdf cek expand: {e}")))?;
    hk_record
        .expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|e| VapidError(format!("hkdf nonce expand: {e}")))?;
    Ok((cek, nonce))
}

/// Encrypts a Web Push payload according to RFC 8291 + RFC 8188 (`Content-Encoding: aes128gcm`).
pub fn encrypt_rfc8291_aes128gcm(
    ua_p256dh_b64: &str,
    auth_b64: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, VapidError> {
    let ua_pub_bytes = decode_b64url(ua_p256dh_b64)?;
    let ua_public = PublicKey::from_sec1_bytes(&ua_pub_bytes)
        .map_err(|e| VapidError(format!("invalid subscriber p256dh key: {e}")))?;
    let ua_pub_point = ua_public.to_encoded_point(false);
    let ua_pub_65 = ua_pub_point.as_bytes();
    if ua_pub_65.len() != 65 {
        return Err(VapidError(
            "subscriber p256dh key must be 65 bytes uncompressed".into(),
        ));
    }

    let auth_secret = decode_b64url(auth_b64)?;
    if auth_secret.len() != 16 {
        return Err(VapidError(format!(
            "subscriber auth secret must be 16 bytes, got {}",
            auth_secret.len()
        )));
    }

    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| VapidError(format!("salt rng failed: {e}")))?;

    let as_secret = generate_ephemeral_p256()?;
    let as_pub_point = as_secret.public_key().to_encoded_point(false);
    let as_pub_65 = as_pub_point.as_bytes();

    let shared = diffie_hellman(as_secret.to_nonzero_scalar(), ua_public.as_affine());
    let (cek, nonce_bytes) = derive_rfc8291_cek_and_nonce(
        shared.raw_secret_bytes().as_slice(),
        &auth_secret,
        ua_pub_65,
        as_pub_65,
        &salt,
    )?;

    // RFC 8188 final record delimiter `0x02`
    let mut padded = Vec::with_capacity(plaintext.len() + 1);
    padded.extend_from_slice(plaintext);
    padded.push(0x02);

    let cipher = Aes128Gcm::new_from_slice(&cek)
        .map_err(|e| VapidError(format!("aes128gcm key init: {e}")))?;
    let nonce = Nonce::from(nonce_bytes);
    let encrypted = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: padded.as_slice(),
                aad: b"",
            },
        )
        .map_err(|_| VapidError("aes128gcm encryption failed".into()))?;

    let mut out = Vec::with_capacity(AES128GCM_HEADER_LEN + encrypted.len());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(65u8);
    out.extend_from_slice(as_pub_65);
    out.extend_from_slice(&encrypted);
    Ok(out)
}

/// Subscriber-side RFC 8291 `aes128gcm` decryption helper used to verify end-to-end compliance.
pub fn decrypt_rfc8291_aes128gcm(
    ua_private_key_b64: &str,
    auth_b64: &str,
    body: &[u8],
) -> Result<Vec<u8>, VapidError> {
    if body.len() <= AES128GCM_HEADER_LEN + 16 {
        return Err(VapidError("aes128gcm payload truncated".into()));
    }
    let ua_priv_bytes = decode_b64url(ua_private_key_b64)?;
    let ua_secret = SecretKey::from_slice(&ua_priv_bytes)
        .map_err(|e| VapidError(format!("invalid ua secret key: {e}")))?;
    let ua_pub_point = ua_secret.public_key().to_encoded_point(false);
    let ua_pub_65 = ua_pub_point.as_bytes();
    let auth_secret = decode_b64url(auth_b64)?;

    let mut salt = [0u8; 16];
    salt.copy_from_slice(&body[0..16]);
    let idlen = body[20] as usize;
    if idlen != 65 {
        return Err(VapidError(format!("unexpected keyid len {idlen}")));
    }
    let as_pub_65 = &body[21..86];
    let as_public = PublicKey::from_sec1_bytes(as_pub_65)
        .map_err(|e| VapidError(format!("invalid ephemeral as_pub: {e}")))?;

    let shared = diffie_hellman(ua_secret.to_nonzero_scalar(), as_public.as_affine());
    let (cek, nonce_bytes) = derive_rfc8291_cek_and_nonce(
        shared.raw_secret_bytes().as_slice(),
        &auth_secret,
        ua_pub_65,
        as_pub_65,
        &salt,
    )?;

    let cipher = Aes128Gcm::new_from_slice(&cek)
        .map_err(|e| VapidError(format!("aes128gcm key init: {e}")))?;
    let nonce = Nonce::from(nonce_bytes);
    let mut padded = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &body[86..],
                aad: b"",
            },
        )
        .map_err(|_| VapidError("aes128gcm decryption failed".into()))?;
    while padded.last() == Some(&0) {
        padded.pop();
    }
    if padded.pop() != Some(0x02) {
        return Err(VapidError(
            "missing RFC 8188 final record delimiter 0x02".into(),
        ));
    }
    Ok(padded)
}
