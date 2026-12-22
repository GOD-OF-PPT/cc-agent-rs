use crate::CryptoError;
use cc_protocol::{
    AEAD_NONCE_LEN, AEAD_TAG_LEN, FLAG_SEALED_OFFLINE, FLAG_ZSTD_COMPRESSED, ProtocolError,
    RoutingHeader, StreamKind, WireFrame,
};
use chacha20poly1305::ChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

const SESSION_KEY_CONTEXT: &str = "cc-agent-rs/v2/session-aead";
const OFFLINE_SEAL_CONTEXT: &str = "cc-agent-rs/v2/offline-sealed-box";
const EPHEMERAL_PUBKEY_LEN: usize = 32;

/// Session peer role used to partition nonces so both sides never reuse a nonce under the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionRole {
    Host = 1,
    Client = 2,
}

impl SessionRole {
    fn outbound_dir(self) -> u8 {
        self as u8
    }

    fn inbound_dir(self) -> u8 {
        match self {
            Self::Host => Self::Client as u8,
            Self::Client => Self::Host as u8,
        }
    }
}

/// Derives a unique per-session 32-byte symmetric AEAD key binding both the ECDH shared secret
/// and a per-session handshake salt/transcript so reconnections never reuse `(key, nonce)`.
pub fn derive_session_key(
    shared_secret: &[u8; 32],
    session_salt: &[u8; 32],
) -> Result<[u8; 32], CryptoError> {
    if shared_secret.iter().all(|&b| b == 0) {
        return Err(CryptoError::InvalidKey(
            "all-zero shared secret for SessionCipher".into(),
        ));
    }
    if session_salt.iter().all(|&b| b == 0) {
        return Err(CryptoError::InvalidKey(
            "session_salt must be non-zero to prevent reconnect nonce reuse".into(),
        ));
    }
    let mut material = [0u8; 64];
    material[0..32].copy_from_slice(shared_secret);
    material[32..64].copy_from_slice(session_salt);
    Ok(blake3::derive_key(SESSION_KEY_CONTEXT, &material))
}

/// Stateful online AEAD cipher (`ChaCha20-Poly1305`) binding the 36-byte `RoutingHeader` as AAD
/// with monotonic outbound nonces and a 64-slot sliding anti-replay window.
pub struct SessionCipher {
    role: SessionRole,
    key: [u8; 32],
    send_counter: u64,
    recv_highest: u64,
    recv_window: u64,
}

impl SessionCipher {
    /// Derives a session cipher from an ECDH shared secret mixed with a fresh per-session salt.
    pub fn from_session_material(
        shared_secret: &[u8; 32],
        session_salt: &[u8; 32],
        role: SessionRole,
    ) -> Result<Self, CryptoError> {
        let key = derive_session_key(shared_secret, session_salt)?;
        Ok(Self::from_raw_key(key, role))
    }

    /// Constructs a `SessionCipher` directly from a 32-byte derived symmetric key.
    pub fn from_raw_key(key: [u8; 32], role: SessionRole) -> Self {
        Self {
            role,
            key,
            send_counter: 0,
            recv_highest: 0,
            recv_window: 0,
        }
    }

    pub fn raw_key(&self) -> [u8; 32] {
        self.key
    }

    /// Encrypts `plaintext` into a `WireFrame`, binding the 36-byte `RoutingHeader` as AEAD AAD.
    pub fn seal_frame(
        &mut self,
        stream_kind: StreamKind,
        target_key_prefix: [u8; 16],
        seq_or_req_id: u64,
        plaintext: &[u8],
        compressed: bool,
    ) -> Result<WireFrame, CryptoError> {
        self.send_counter = self
            .send_counter
            .checked_add(1)
            .ok_or(CryptoError::NonceExhausted)?;

        let flags = if compressed { FLAG_ZSTD_COMPRESSED } else { 0 };
        let ct_len = u32::try_from(plaintext.len() + AEAD_TAG_LEN).map_err(|_| {
            CryptoError::FrameTooLarge {
                len: plaintext.len() + AEAD_TAG_LEN,
                max: cc_protocol::MAX_FRAME_CIPHERTEXT_LEN as usize,
            }
        })?;
        let header = RoutingHeader::new(flags, stream_kind, target_key_prefix, seq_or_req_id, ct_len)
            .map_err(map_protocol_error)?;
        let aad = header.to_bytes();

        let nonce = build_nonce(self.role.outbound_dir(), self.send_counter);
        let cipher = ChaCha20Poly1305::new((&self.key).into());
        let ciphertext = cipher
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| CryptoError::AuthFailed)?;

        Ok(WireFrame {
            header,
            nonce,
            ciphertext,
        })
    }

    /// Validates replay window, verifies 36-byte `RoutingHeader` AAD + Poly1305 tag, and decrypts.
    pub fn open_frame(&mut self, frame: &WireFrame) -> Result<Vec<u8>, CryptoError> {
        if frame.header.is_sealed_offline() {
            return Err(CryptoError::AuthFailed);
        }
        let (dir, counter) = parse_nonce(&frame.nonce);
        if dir != self.role.inbound_dir() || counter == 0 {
            return Err(CryptoError::ReplayDetected);
        }
        if !self.check_replay_window(counter) {
            return Err(CryptoError::ReplayDetected);
        }

        let aad = frame.header.to_bytes();
        let cipher = ChaCha20Poly1305::new((&self.key).into());
        let plaintext = cipher
            .decrypt(
                (&frame.nonce).into(),
                Payload {
                    msg: frame.ciphertext.as_slice(),
                    aad: &aad,
                },
            )
            .map_err(|_| CryptoError::AuthFailed)?;

        // Advance replay window ONLY after cryptographic authentication succeeds.
        self.record_replay_window(counter);
        Ok(plaintext)
    }

    fn check_replay_window(&self, counter: u64) -> bool {
        if counter > self.recv_highest {
            return true;
        }
        let diff = self.recv_highest - counter;
        if diff >= 64 {
            return false;
        }
        (self.recv_window & (1u64 << diff)) == 0
    }

    fn record_replay_window(&mut self, counter: u64) {
        if counter > self.recv_highest {
            let shift = counter - self.recv_highest;
            if shift >= 64 {
                self.recv_window = 1;
            } else {
                self.recv_window = (self.recv_window << shift) | 1;
            }
            self.recv_highest = counter;
        } else {
            let diff = self.recv_highest - counter;
            if diff < 64 {
                self.recv_window |= 1u64 << diff;
            }
        }
    }
}

/// Seals an offline mailbox payload (`flags.bit1 = 1`) using a fresh ephemeral `X25519` keypair.
/// The first 32 bytes of `WireFrame.ciphertext` store the ephemeral `X25519` public key.
pub fn seal_offline_frame(
    recipient_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    stream_kind: StreamKind,
    seq_or_req_id: u64,
    plaintext: &[u8],
    compressed: bool,
) -> Result<WireFrame, CryptoError> {
    if recipient_x25519_pub.iter().all(|&b| b == 0) {
        return Err(CryptoError::InvalidKey(
            "all-zero recipient x25519 public key".into(),
        ));
    }

    let mut eph_seed = [0u8; 32];
    let mut nonce = [0u8; AEAD_NONCE_LEN];
    getrandom::fill(&mut eph_seed)
        .map_err(|e| CryptoError::RngFailed(format!("ephemeral key rng: {e}")))?;
    getrandom::fill(&mut nonce)
        .map_err(|e| CryptoError::RngFailed(format!("offline nonce rng: {e}")))?;

    let eph_secret = StaticSecret::from(eph_seed);
    let eph_pub = X25519PublicKey::from(&eph_secret).to_bytes();
    let recipient = X25519PublicKey::from(*recipient_x25519_pub);
    let shared = eph_secret.diffie_hellman(&recipient).to_bytes();
    // RFC 7748 low-order point check: reject all-zero ECDH output
    if shared.iter().all(|&b| b == 0) {
        return Err(CryptoError::InvalidKey(
            "low-order recipient x25519 public key".into(),
        ));
    }

    let key = derive_offline_key(&shared, &eph_pub, recipient_x25519_pub);
    let flags = FLAG_SEALED_OFFLINE | if compressed { FLAG_ZSTD_COMPRESSED } else { 0 };
    let total_ct_len =
        u32::try_from(EPHEMERAL_PUBKEY_LEN + plaintext.len() + AEAD_TAG_LEN).map_err(|_| {
            CryptoError::FrameTooLarge {
                len: EPHEMERAL_PUBKEY_LEN + plaintext.len() + AEAD_TAG_LEN,
                max: cc_protocol::MAX_FRAME_CIPHERTEXT_LEN as usize,
            }
        })?;
    let header = RoutingHeader::new(
        flags,
        stream_kind,
        target_key_prefix,
        seq_or_req_id,
        total_ct_len,
    )
    .map_err(map_protocol_error)?;
    let aad = header.to_bytes();

    let cipher = ChaCha20Poly1305::new((&key).into());
    let encrypted = cipher
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| CryptoError::AuthFailed)?;

    let mut ciphertext = Vec::with_capacity(EPHEMERAL_PUBKEY_LEN + encrypted.len());
    ciphertext.extend_from_slice(&eph_pub);
    ciphertext.extend_from_slice(&encrypted);

    Ok(WireFrame {
        header,
        nonce,
        ciphertext,
    })
}

/// Opens a `flags.bit1 = 1` Sealed Offline Mailbox frame using the recipient's `X25519` secret seed.
pub fn open_offline_frame(
    recipient_x25519_seed: &[u8; 32],
    frame: &WireFrame,
) -> Result<Vec<u8>, CryptoError> {
    if !frame.header.is_sealed_offline()
        || frame.ciphertext.len() < EPHEMERAL_PUBKEY_LEN + AEAD_TAG_LEN
    {
        return Err(CryptoError::AuthFailed);
    }

    let mut eph_pub = [0u8; EPHEMERAL_PUBKEY_LEN];
    eph_pub.copy_from_slice(&frame.ciphertext[..EPHEMERAL_PUBKEY_LEN]);
    if eph_pub.iter().all(|&b| b == 0) {
        return Err(CryptoError::AuthFailed);
    }

    let secret = StaticSecret::from(*recipient_x25519_seed);
    let recipient_pub = X25519PublicKey::from(&secret).to_bytes();
    let shared = secret
        .diffie_hellman(&X25519PublicKey::from(eph_pub))
        .to_bytes();
    // RFC 7748 low-order point check: reject all-zero ECDH output
    if shared.iter().all(|&b| b == 0) {
        return Err(CryptoError::AuthFailed);
    }

    let key = derive_offline_key(&shared, &eph_pub, &recipient_pub);
    let aad = frame.header.to_bytes();

    let cipher = ChaCha20Poly1305::new((&key).into());
    cipher
        .decrypt(
            (&frame.nonce).into(),
            Payload {
                msg: &frame.ciphertext[EPHEMERAL_PUBKEY_LEN..],
                aad: &aad,
            },
        )
        .map_err(|_| CryptoError::AuthFailed)
}

fn map_protocol_error(err: ProtocolError) -> CryptoError {
    match err {
        ProtocolError::FrameTooLarge { len, max } | ProtocolError::AssetTooLarge { len, max } => {
            CryptoError::FrameTooLarge { len, max }
        }
        other => CryptoError::Protocol(other.to_string()),
    }
}

fn derive_offline_key(
    shared: &[u8; 32],
    eph_pub: &[u8; 32],
    recipient_pub: &[u8; 32],
) -> [u8; 32] {
    let mut material = [0u8; 96];
    material[0..32].copy_from_slice(shared);
    material[32..64].copy_from_slice(eph_pub);
    material[64..96].copy_from_slice(recipient_pub);
    blake3::derive_key(OFFLINE_SEAL_CONTEXT, &material)
}

fn build_nonce(dir: u8, counter: u64) -> [u8; AEAD_NONCE_LEN] {
    let mut nonce = [0u8; AEAD_NONCE_LEN];
    nonce[0] = dir;
    nonce[4..12].copy_from_slice(&counter.to_le_bytes());
    nonce
}

fn parse_nonce(nonce: &[u8; AEAD_NONCE_LEN]) -> (u8, u64) {
    let dir = nonce[0];
    let mut ctr = [0u8; 8];
    ctr.copy_from_slice(&nonce[4..12]);
    (dir, u64::from_le_bytes(ctr))
}
