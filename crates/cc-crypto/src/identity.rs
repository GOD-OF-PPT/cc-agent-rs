use crate::CryptoError;
use cc_protocol::ClientCommandEnvelope;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

/// Encodes arbitrary bytes as lowercase hexadecimal.
pub fn encode_hex(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

/// Decodes a hexadecimal string into raw bytes.
pub fn decode_hex(hex_str: &str) -> Result<Vec<u8>, CryptoError> {
    let clean = hex_str.trim();
    if !clean.len().is_multiple_of(2) {
        return Err(CryptoError::InvalidKey("odd hex string length".into()));
    }
    let bytes = clean.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

/// Decodes a fixed-size byte array from hexadecimal.
pub fn decode_hex_array<const N: usize>(hex_str: &str) -> Result<[u8; N], CryptoError> {
    let bytes = decode_hex(hex_str)?;
    bytes.try_into().map_err(|v: Vec<u8>| {
        CryptoError::InvalidKey(format!("expected {N} bytes, got {}", v.len()))
    })
}

/// Validates that a 32-byte buffer is a non-zero, on-curve Ed25519 verifying key.
pub fn validate_ed25519_pubkey(bytes: &[u8; 32]) -> Result<(), CryptoError> {
    if bytes.iter().all(|&b| b == 0) {
        return Err(CryptoError::InvalidKey(
            "all-zero Ed25519 public key is invalid".into(),
        ));
    }
    VerifyingKey::from_bytes(bytes)
        .map(|_| ())
        .map_err(|e| CryptoError::InvalidKey(format!("invalid Ed25519 public key: {e}")))
}

fn hex_nibble(ch: u8) -> Result<u8, CryptoError> {
    match ch {
        b'0'..=b'9' => Ok(ch - b'0'),
        b'a'..=b'f' => Ok(ch - b'a' + 10),
        b'A'..=b'F' => Ok(ch - b'A' + 10),
        _ => Err(CryptoError::InvalidKey(format!(
            "invalid hex char: 0x{ch:02x}"
        ))),
    }
}

/// Cryptographic identity held by every Host and Client (`Ed25519` signing + `X25519` ECDH).
#[derive(Clone)]
pub struct DeviceIdentity {
    ed25519_seed: [u8; 32],
    x25519_seed: [u8; 32],
    signing_key: SigningKey,
    x25519_secret: StaticSecret,
}

impl std::fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("ed25519_pub", &self.ed25519_pubkey_hex())
            .field("x25519_pub", &self.x25519_pubkey_hex())
            .finish_non_exhaustive()
    }
}

impl DeviceIdentity {
    /// Generates a fresh cryptographic identity using OS / WebCrypto CSPRNG (`getrandom 0.4`).
    pub fn generate() -> Result<Self, CryptoError> {
        let mut ed_seed = [0u8; 32];
        let mut x_seed = [0u8; 32];
        getrandom::fill(&mut ed_seed)
            .map_err(|e| CryptoError::RngFailed(format!("ed25519 seed rng: {e}")))?;
        getrandom::fill(&mut x_seed)
            .map_err(|e| CryptoError::RngFailed(format!("x25519 seed rng: {e}")))?;
        Ok(Self::from_seeds(ed_seed, x_seed))
    }

    /// Deterministic constructor (`StaticIdentity` test & keystore restore adapter).
    pub fn from_seeds(ed25519_seed: [u8; 32], x25519_seed: [u8; 32]) -> Self {
        let signing_key = SigningKey::from_bytes(&ed25519_seed);
        let x25519_secret = StaticSecret::from(x25519_seed);
        Self {
            ed25519_seed,
            x25519_seed,
            signing_key,
            x25519_secret,
        }
    }

    pub fn ed25519_seed(&self) -> [u8; 32] {
        self.ed25519_seed
    }

    pub fn x25519_seed(&self) -> [u8; 32] {
        self.x25519_seed
    }

    pub fn ed25519_pubkey_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    pub fn ed25519_pubkey_hex(&self) -> String {
        encode_hex(&self.ed25519_pubkey_bytes())
    }

    pub fn x25519_pubkey_bytes(&self) -> [u8; 32] {
        X25519PublicKey::from(&self.x25519_secret).to_bytes()
    }

    pub fn x25519_pubkey_hex(&self) -> String {
        encode_hex(&self.x25519_pubkey_bytes())
    }

    /// First 16 bytes of the Ed25519 public key used in the 36-byte wire routing header.
    pub fn target_key_prefix(&self) -> [u8; 16] {
        let pub_bytes = self.ed25519_pubkey_bytes();
        let mut prefix = [0u8; 16];
        prefix.copy_from_slice(&pub_bytes[..16]);
        prefix
    }

    /// Computes an X25519 ECDH shared secret with a peer's 32-byte X25519 public key.
    pub fn diffie_hellman(&self, peer_x25519_pub: &[u8; 32]) -> Result<[u8; 32], CryptoError> {
        if peer_x25519_pub.iter().all(|&b| b == 0) {
            return Err(CryptoError::InvalidKey(
                "all-zero peer x25519 public key".into(),
            ));
        }
        let peer = X25519PublicKey::from(*peer_x25519_pub);
        let shared = self.x25519_secret.diffie_hellman(&peer).to_bytes();
        if shared.iter().all(|&b| b == 0) {
            return Err(CryptoError::InvalidKey(
                "low-order x25519 shared secret".into(),
            ));
        }
        Ok(shared)
    }

    /// Signs an arbitrary byte message with this device's Ed25519 private key.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    /// Signs a `ClientCommandEnvelope` in place for Sealed Offline Mailbox / audited commands.
    pub fn sign_command_envelope(
        &self,
        envelope: &mut ClientCommandEnvelope,
    ) -> Result<String, CryptoError> {
        let digest = canonical_command_signing_bytes(envelope)?;
        let sig_hex = encode_hex(&self.sign(&digest));
        envelope.ed25519_sig_hex = Some(sig_hex.clone());
        Ok(sig_hex)
    }
}

/// Verifies an Ed25519 signature over `message`.
pub fn verify_ed25519(
    pubkey: &[u8; 32],
    message: &[u8],
    signature: &[u8; 64],
) -> Result<(), CryptoError> {
    let vk = VerifyingKey::from_bytes(pubkey)
        .map_err(|e| CryptoError::InvalidKey(format!("invalid ed25519 pubkey: {e}")))?;
    let sig = Signature::from_bytes(signature);
    vk.verify(message, &sig)
        .map_err(|_| CryptoError::SignatureInvalid)
}

/// Verifies the mandatory `ed25519_sig_hex` attached to a `ClientCommandEnvelope`.
pub fn verify_command_envelope(envelope: &ClientCommandEnvelope) -> Result<(), CryptoError> {
    let sig_hex = envelope
        .ed25519_sig_hex
        .as_deref()
        .ok_or(CryptoError::SignatureInvalid)?;
    let pubkey: [u8; 32] = decode_hex_array(&envelope.client_pubkey_hex)?;
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_command_signing_bytes(envelope)?;
    verify_ed25519(&pubkey, &digest, &sig)
}

/// Computes canonical domain-separated signing input:
/// `BLAKE3("cc-cmd-sig-v2" || client_cmd_id || host_id || issued_at_ms || blake3(named_rmp(command)))`.
pub fn canonical_command_signing_bytes(
    envelope: &ClientCommandEnvelope,
) -> Result<[u8; 32], CryptoError> {
    let cmd_bytes = rmp_serde::to_vec_named(&envelope.command)
        .map_err(|e| CryptoError::Protocol(format!("serialize command for signing: {e}")))?;
    let cmd_hash = blake3::hash(&cmd_bytes);
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-cmd-sig-v2");
    hasher.update(envelope.client_cmd_id.as_bytes());
    hasher.update(&(envelope.host_id.len() as u32).to_le_bytes());
    hasher.update(envelope.host_id.as_bytes());
    hasher.update(&envelope.issued_at_ms.to_le_bytes());
    hasher.update(cmd_hash.as_bytes());
    Ok(*hasher.finalize().as_bytes())
}

/// Canonical digest signed by a Client when enqueuing a Sealed Offline Mailbox frame at `cc-relay`.
pub fn canonical_mailbox_enqueue_digest(
    target_key_prefix: &[u8; 16],
    cmd_id: uuid::Uuid,
    raw_sealed_frame: &[u8],
    now_ms: i64,
) -> [u8; 32] {
    let frame_hash = blake3::hash(raw_sealed_frame);
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-mailbox-enqueue-v2");
    hasher.update(target_key_prefix);
    hasher.update(cmd_id.as_bytes());
    hasher.update(&now_ms.to_le_bytes());
    hasher.update(frame_hash.as_bytes());
    *hasher.finalize().as_bytes()
}

pub fn sign_mailbox_enqueue(
    identity: &DeviceIdentity,
    target_key_prefix: &[u8; 16],
    cmd_id: uuid::Uuid,
    raw_sealed_frame: &[u8],
    now_ms: i64,
) -> String {
    let digest = canonical_mailbox_enqueue_digest(target_key_prefix, cmd_id, raw_sealed_frame, now_ms);
    encode_hex(&identity.sign(&digest))
}

pub fn verify_mailbox_enqueue(
    sender_pubkey_hex: &str,
    target_key_prefix: &[u8; 16],
    cmd_id: uuid::Uuid,
    raw_sealed_frame: &[u8],
    now_ms: i64,
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pubkey: [u8; 32] = decode_hex_array(sender_pubkey_hex)?;
    validate_ed25519_pubkey(&pubkey)?;
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_mailbox_enqueue_digest(target_key_prefix, cmd_id, raw_sealed_frame, now_ms);
    verify_ed25519(&pubkey, &digest, &sig)
}

/// Canonical digest signed by a Client when revoking a queued Sealed Offline Mailbox command.
pub fn canonical_mailbox_revoke_digest(
    target_key_prefix: &[u8; 16],
    cmd_id: uuid::Uuid,
    now_ms: i64,
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-mailbox-revoke-v2");
    hasher.update(target_key_prefix);
    hasher.update(cmd_id.as_bytes());
    hasher.update(&now_ms.to_le_bytes());
    *hasher.finalize().as_bytes()
}

pub fn sign_mailbox_revoke(
    identity: &DeviceIdentity,
    target_key_prefix: &[u8; 16],
    cmd_id: uuid::Uuid,
    now_ms: i64,
) -> String {
    let digest = canonical_mailbox_revoke_digest(target_key_prefix, cmd_id, now_ms);
    encode_hex(&identity.sign(&digest))
}

pub fn verify_mailbox_revoke(
    sender_pubkey_hex: &str,
    target_key_prefix: &[u8; 16],
    cmd_id: uuid::Uuid,
    now_ms: i64,
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pubkey: [u8; 32] = decode_hex_array(sender_pubkey_hex)?;
    validate_ed25519_pubkey(&pubkey)?;
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_mailbox_revoke_digest(target_key_prefix, cmd_id, now_ms);
    verify_ed25519(&pubkey, &digest, &sig)
}

/// Canonical digest signed by a Host when pulling queued Sealed Offline Mailbox frames.
pub fn canonical_mailbox_pull_digest(target_key_prefix: &[u8; 16], now_ms: i64) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-mailbox-pull-v2");
    hasher.update(target_key_prefix);
    hasher.update(&now_ms.to_le_bytes());
    *hasher.finalize().as_bytes()
}

pub fn sign_mailbox_pull(
    host_identity: &DeviceIdentity,
    target_key_prefix: &[u8; 16],
    now_ms: i64,
) -> String {
    let digest = canonical_mailbox_pull_digest(target_key_prefix, now_ms);
    encode_hex(&host_identity.sign(&digest))
}

pub fn verify_mailbox_pull(
    host_pubkey_hex: &str,
    target_key_prefix: &[u8; 16],
    now_ms: i64,
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pubkey: [u8; 32] = decode_hex_array(host_pubkey_hex)?;
    validate_ed25519_pubkey(&pubkey)?;
    if pubkey[..16] != *target_key_prefix {
        return Err(CryptoError::SignatureInvalid);
    }
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_mailbox_pull_digest(target_key_prefix, now_ms);
    verify_ed25519(&pubkey, &digest, &sig)
}

/// Canonical digest signed by a Host to authorize immediate physical burn of ACKed mailbox entries.
pub fn canonical_mailbox_ack_digest(
    target_key_prefix: &[u8; 16],
    cmd_ids: &[uuid::Uuid],
) -> [u8; 32] {
    let mut sorted: Vec<[u8; 16]> = cmd_ids.iter().map(|id| *id.as_bytes()).collect();
    sorted.sort_unstable();
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-mailbox-ack-v2");
    hasher.update(target_key_prefix);
    hasher.update(&(sorted.len() as u32).to_le_bytes());
    for id in sorted {
        hasher.update(&id);
    }
    *hasher.finalize().as_bytes()
}

pub fn sign_mailbox_ack_burn(
    host_identity: &DeviceIdentity,
    target_key_prefix: &[u8; 16],
    cmd_ids: &[uuid::Uuid],
) -> String {
    let digest = canonical_mailbox_ack_digest(target_key_prefix, cmd_ids);
    encode_hex(&host_identity.sign(&digest))
}

pub fn verify_mailbox_ack_burn(
    host_pubkey_hex: &str,
    target_key_prefix: &[u8; 16],
    cmd_ids: &[uuid::Uuid],
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pubkey: [u8; 32] = decode_hex_array(host_pubkey_hex)?;
    validate_ed25519_pubkey(&pubkey)?;
    if pubkey[..16] != *target_key_prefix {
        return Err(CryptoError::SignatureInvalid);
    }
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_mailbox_ack_digest(target_key_prefix, cmd_ids);
    verify_ed25519(&pubkey, &digest, &sig)
}

/// Canonical digest signed by a Host when registering its online blind-forwarding channel at `cc-relay`.
pub fn canonical_relay_host_register_digest(target_key_prefix: &[u8; 16], ts_ms: i64) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-relay-host-reg-v2");
    hasher.update(target_key_prefix);
    hasher.update(&ts_ms.to_le_bytes());
    *hasher.finalize().as_bytes()
}

pub fn sign_relay_host_register(
    host_identity: &DeviceIdentity,
    target_key_prefix: &[u8; 16],
    ts_ms: i64,
) -> String {
    let digest = canonical_relay_host_register_digest(target_key_prefix, ts_ms);
    encode_hex(&host_identity.sign(&digest))
}

pub fn verify_relay_host_register(
    host_pubkey_hex: &str,
    target_key_prefix: &[u8; 16],
    ts_ms: i64,
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pubkey: [u8; 32] = decode_hex_array(host_pubkey_hex)?;
    validate_ed25519_pubkey(&pubkey)?;
    if pubkey[..16] != *target_key_prefix {
        return Err(CryptoError::SignatureInvalid);
    }
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_relay_host_register_digest(target_key_prefix, ts_ms);
    verify_ed25519(&pubkey, &digest, &sig)
}

/// Canonical digest signed by a Client proving Ed25519 possession during Tier-3 Relay WSS
/// handshake before the Host discloses the active `relay_session_key_hex` (`S-35` / `S-36`).
pub fn canonical_relay_wss_handshake_digest(
    target_key_prefix: &[u8; 16],
    client_major: u8,
    client_minor: u8,
    reply_x25519_pub: &[u8; 32],
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-relay-wss-handshake-v2");
    hasher.update(target_key_prefix);
    hasher.update(&[client_major, client_minor]);
    hasher.update(reply_x25519_pub);
    *hasher.finalize().as_bytes()
}

pub fn sign_relay_wss_handshake(
    client_identity: &DeviceIdentity,
    target_key_prefix: &[u8; 16],
    client_major: u8,
    client_minor: u8,
    reply_x25519_pub: &[u8; 32],
) -> String {
    let digest = canonical_relay_wss_handshake_digest(
        target_key_prefix,
        client_major,
        client_minor,
        reply_x25519_pub,
    );
    encode_hex(&client_identity.sign(&digest))
}

pub fn verify_relay_wss_handshake(
    client_pubkey_hex: &str,
    target_key_prefix: &[u8; 16],
    client_major: u8,
    client_minor: u8,
    reply_x25519_pub: &[u8; 32],
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pubkey: [u8; 32] = decode_hex_array(client_pubkey_hex)?;
    validate_ed25519_pubkey(&pubkey)?;
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_relay_wss_handshake_digest(
        target_key_prefix,
        client_major,
        client_minor,
        reply_x25519_pub,
    );
    verify_ed25519(&pubkey, &digest, &sig)
}

/// Canonical digest signed by a Client proving Ed25519 possession during direct stream
/// (`Tier-0 IPC` / `Tier-1 LAN` / `Tier-2 iroh QUIC`) handshakes (`S-35` R2).
pub fn canonical_transport_stream_handshake_digest(
    host_x25519_pub: &[u8; 32],
    client_major: u8,
    client_minor: u8,
    pairing_handshake_only: bool,
    client_x25519_pub: &[u8; 32],
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"cc-transport-stream-handshake-v2");
    hasher.update(host_x25519_pub);
    hasher.update(&[client_major, client_minor, u8::from(pairing_handshake_only)]);
    hasher.update(client_x25519_pub);
    *hasher.finalize().as_bytes()
}

pub fn sign_transport_stream_handshake(
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    client_major: u8,
    client_minor: u8,
    pairing_handshake_only: bool,
    client_x25519_pub: &[u8; 32],
) -> String {
    let digest = canonical_transport_stream_handshake_digest(
        host_x25519_pub,
        client_major,
        client_minor,
        pairing_handshake_only,
        client_x25519_pub,
    );
    encode_hex(&client_identity.sign(&digest))
}

#[allow(clippy::too_many_arguments)]
pub fn verify_transport_stream_handshake(
    client_pubkey_hex: &str,
    host_x25519_pub: &[u8; 32],
    client_major: u8,
    client_minor: u8,
    pairing_handshake_only: bool,
    client_x25519_pub: &[u8; 32],
    sig_hex: &str,
) -> Result<(), CryptoError> {
    let pubkey: [u8; 32] = decode_hex_array(client_pubkey_hex)?;
    validate_ed25519_pubkey(&pubkey)?;
    let sig: [u8; 64] = decode_hex_array(sig_hex)?;
    let digest = canonical_transport_stream_handshake_digest(
        host_x25519_pub,
        client_major,
        client_minor,
        pairing_handshake_only,
        client_x25519_pub,
    );
    verify_ed25519(&pubkey, &digest, &sig)
}
