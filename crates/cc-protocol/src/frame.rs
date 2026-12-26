use crate::error::{AppError, ErrorCode};
use ruzstd::decoding::StreamingDecoder;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::Read;
use ts_rs::TS;

/// Two-byte ASCII frame magic prefix (`"CC"`).
pub const WIRE_MAGIC: [u8; 2] = *b"CC";
/// Current wire protocol major version (routing header byte 2).
pub const WIRE_PROTOCOL_MAJOR: u8 = 2;
/// Current wire protocol minor version (routing header byte 3).
pub const WIRE_PROTOCOL_MINOR: u8 = 0;

/// Fixed plaintext routing header size in bytes (also bound as AEAD AAD).
pub const ROUTING_HEADER_LEN: usize = 36;
/// ChaCha20-Poly1305 96-bit nonce length.
pub const AEAD_NONCE_LEN: usize = 12;
/// Poly1305 authentication tag length.
pub const AEAD_TAG_LEN: usize = 16;

/// Hard upper bound for a single wire frame ciphertext payload (`4 MiB`).
pub const MAX_FRAME_CIPHERTEXT_LEN: u32 = 4 * 1024 * 1024;
/// Hard upper bound for decompressed payload to block zip bombs (`16 MiB`).
pub const MAX_DECOMPRESSED_PAYLOAD_LEN: usize = 16 * 1024 * 1024;
/// Hard upper bound for a single uploaded image/asset (`10 MiB`, `FD-2` §2.3).
pub const MAX_ASSET_BYTES: usize = 10 * 1024 * 1024;
/// Asset transfer chunk size (`256 KiB`, `stream_kind = 4`).
pub const ASSET_CHUNK_BYTES: usize = 256 * 1024;
/// Automatic zstd(3) compression threshold on Native targets (`4 KiB`).
pub const COMPRESS_THRESHOLD_BYTES: usize = 4 * 1024;

/// Routing header `flags` bit 0: inner plaintext is compressed with Zstd (`zstd(3)` / `ruzstd`).
pub const FLAG_ZSTD_COMPRESSED: u8 = 0b0000_0001;
/// Routing header `flags` bit 1: offline Sealed Box (first 32B of ciphertext = ephemeral X25519 pubkey).
pub const FLAG_SEALED_OFFLINE: u8 = 0b0000_0010;

/// Logical multiplexed stream kind (routing header byte 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum StreamKind {
    Rpc = 1,
    Event = 2,
    Pty = 3,
    Asset = 4,
    Rtc = 5,
}

impl TryFrom<u8> for StreamKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Rpc),
            2 => Ok(Self::Event),
            3 => Ok(Self::Pty),
            4 => Ok(Self::Asset),
            5 => Ok(Self::Rtc),
            other => Err(ProtocolError::InvalidFrame(format!(
                "unknown stream_kind: {other}"
            ))),
        }
    }
}

/// Errors produced by L0 frame encoding, decoding, compression, or asset chunking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    InvalidFrame(String),
    MajorMismatch { expected: u8, actual: u8 },
    FrameTooLarge { len: usize, max: usize },
    AssetTooLarge { len: usize, max: usize },
    Codec(String),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidFrame(msg) => write!(f, "invalid frame: {msg}"),
            Self::MajorMismatch { expected, actual } => {
                write!(
                    f,
                    "protocol major mismatch: expected v{expected}, got v{actual}"
                )
            }
            Self::FrameTooLarge { len, max } => {
                write!(f, "frame length {len} exceeds max {max} bytes")
            }
            Self::AssetTooLarge { len, max } => {
                write!(f, "asset length {len} exceeds max {max} bytes")
            }
            Self::Codec(msg) => write!(f, "codec error: {msg}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl ProtocolError {
    /// Converts a low-level protocol error into the canonical `AppError` envelope (`CS-09`).
    pub fn to_app_error(&self, host_id: Option<String>) -> AppError {
        let code = match self {
            Self::MajorMismatch { .. } => ErrorCode::ProtocolMajorMismatch,
            Self::AssetTooLarge { .. } | Self::FrameTooLarge { .. } => ErrorCode::AssetTooLarge,
            Self::InvalidFrame(_) | Self::Codec(_) => ErrorCode::FrameIntegrityFailed,
        };
        AppError::from_code(code, host_id, None)
    }
}

/// 36-byte fixed plaintext routing header (`roadmap-rs.md` §2.1).
///
/// The exact 36-byte serialization is passed as AEAD Associated Data (AAD) so any 1-bit tamper
/// in routing metadata causes Poly1305 authentication to fail immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutingHeader {
    pub major: u8,
    pub minor: u8,
    pub flags: u8,
    pub stream_kind: StreamKind,
    pub target_key_prefix: [u8; 16],
    pub seq_or_req_id: u64,
    pub ciphertext_len: u32,
    pub reserved: [u8; 2],
}

impl RoutingHeader {
    /// Creates a v2.0 routing header with zeroed reserved bytes.
    pub fn new(
        flags: u8,
        stream_kind: StreamKind,
        target_key_prefix: [u8; 16],
        seq_or_req_id: u64,
        ciphertext_len: u32,
    ) -> Result<Self, ProtocolError> {
        if ciphertext_len > MAX_FRAME_CIPHERTEXT_LEN {
            return Err(ProtocolError::FrameTooLarge {
                len: ciphertext_len as usize,
                max: MAX_FRAME_CIPHERTEXT_LEN as usize,
            });
        }
        Ok(Self {
            major: WIRE_PROTOCOL_MAJOR,
            minor: WIRE_PROTOCOL_MINOR,
            flags,
            stream_kind,
            target_key_prefix,
            seq_or_req_id,
            ciphertext_len,
            reserved: [0, 0],
        })
    }

    pub fn is_compressed(&self) -> bool {
        (self.flags & FLAG_ZSTD_COMPRESSED) != 0
    }

    pub fn is_sealed_offline(&self) -> bool {
        (self.flags & FLAG_SEALED_OFFLINE) != 0
    }

    /// Serializes into the exact 36-byte little-endian wire layout.
    pub fn to_bytes(&self) -> [u8; ROUTING_HEADER_LEN] {
        let mut out = [0u8; ROUTING_HEADER_LEN];
        out[0..2].copy_from_slice(&WIRE_MAGIC);
        out[2] = self.major;
        out[3] = self.minor;
        out[4] = self.flags;
        out[5] = self.stream_kind as u8;
        out[6..22].copy_from_slice(&self.target_key_prefix);
        out[22..30].copy_from_slice(&self.seq_or_req_id.to_le_bytes());
        out[30..34].copy_from_slice(&self.ciphertext_len.to_le_bytes());
        out[34..36].copy_from_slice(&self.reserved);
        out
    }

    /// Parses and validates the 36-byte plaintext routing header without allocating.
    pub fn from_bytes(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() < ROUTING_HEADER_LEN {
            return Err(ProtocolError::InvalidFrame(format!(
                "routing header truncated: {} < {ROUTING_HEADER_LEN}",
                buf.len()
            )));
        }
        if buf[0..2] != WIRE_MAGIC {
            return Err(ProtocolError::InvalidFrame("invalid frame magic".into()));
        }
        let major = buf[2];
        if major != WIRE_PROTOCOL_MAJOR {
            return Err(ProtocolError::MajorMismatch {
                expected: WIRE_PROTOCOL_MAJOR,
                actual: major,
            });
        }
        let minor = buf[3];
        let flags = buf[4];
        let stream_kind = StreamKind::try_from(buf[5])?;
        let mut target_key_prefix = [0u8; 16];
        target_key_prefix.copy_from_slice(&buf[6..22]);
        let seq_or_req_id = u64::from_le_bytes(
            buf[22..30]
                .try_into()
                .map_err(|_| ProtocolError::InvalidFrame("bad seq bytes".into()))?,
        );
        let ciphertext_len = u32::from_le_bytes(
            buf[30..34]
                .try_into()
                .map_err(|_| ProtocolError::InvalidFrame("bad ciphertext_len bytes".into()))?,
        );
        if ciphertext_len > MAX_FRAME_CIPHERTEXT_LEN {
            return Err(ProtocolError::FrameTooLarge {
                len: ciphertext_len as usize,
                max: MAX_FRAME_CIPHERTEXT_LEN as usize,
            });
        }
        let reserved = [buf[34], buf[35]];
        Ok(Self {
            major,
            minor,
            flags,
            stream_kind,
            target_key_prefix,
            seq_or_req_id,
            ciphertext_len,
            reserved,
        })
    }
}

/// Complete binary wire frame (`36B header + 12B nonce + ciphertext`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireFrame {
    pub header: RoutingHeader,
    pub nonce: [u8; AEAD_NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

impl WireFrame {
    /// Serializes the full wire frame (`48 + ciphertext_len` bytes).
    pub fn encode_wire(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.ciphertext.len() > MAX_FRAME_CIPHERTEXT_LEN as usize {
            return Err(ProtocolError::FrameTooLarge {
                len: self.ciphertext.len(),
                max: MAX_FRAME_CIPHERTEXT_LEN as usize,
            });
        }
        if self.header.ciphertext_len as usize != self.ciphertext.len() {
            return Err(ProtocolError::InvalidFrame(format!(
                "header ciphertext_len {} does not match actual {}",
                self.header.ciphertext_len,
                self.ciphertext.len()
            )));
        }
        let mut out = Vec::with_capacity(ROUTING_HEADER_LEN + AEAD_NONCE_LEN + self.ciphertext.len());
        out.extend_from_slice(&self.header.to_bytes());
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.ciphertext);
        Ok(out)
    }

    /// Parses and bounds-checks a raw binary wire frame.
    pub fn decode_wire(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() < ROUTING_HEADER_LEN + AEAD_NONCE_LEN {
            return Err(ProtocolError::InvalidFrame(format!(
                "wire frame shorter than 48B envelope: {}",
                bytes.len()
            )));
        }
        let header = RoutingHeader::from_bytes(&bytes[..ROUTING_HEADER_LEN])?;
        let expected_len = ROUTING_HEADER_LEN + AEAD_NONCE_LEN + header.ciphertext_len as usize;
        if bytes.len() != expected_len {
            return Err(ProtocolError::InvalidFrame(format!(
                "wire frame byte length mismatch: expected {expected_len}, got {}",
                bytes.len()
            )));
        }
        let mut nonce = [0u8; AEAD_NONCE_LEN];
        nonce.copy_from_slice(&bytes[ROUTING_HEADER_LEN..ROUTING_HEADER_LEN + AEAD_NONCE_LEN]);
        let ciphertext = bytes[ROUTING_HEADER_LEN + AEAD_NONCE_LEN..].to_vec();
        Ok(Self {
            header,
            nonce,
            ciphertext,
        })
    }
}

/// Named MessagePack + conditional Zstd(3)/pure-Rust `ruzstd` payload codec (`SR-01`).
pub struct FrameCodec;

impl FrameCodec {
    /// Serializes `value` using named MessagePack fields (`to_vec_named`) for forward/backward
    /// schema evolution, compressing payloads `> 4 KiB` with `zstd(3)` on Native targets.
    ///
    /// Returns `(encoded_bytes, is_zstd_compressed)`.
    pub fn encode_named<T: Serialize>(value: &T) -> Result<(Vec<u8>, bool), ProtocolError> {
        let raw = rmp_serde::to_vec_named(value)
            .map_err(|err| ProtocolError::Codec(format!("msgpack encode failed: {err}")))?;
        Self::maybe_compress_payload(raw)
    }

    /// Compresses a raw byte buffer with `zstd(3)` on Native targets if `len > 4 KiB`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn maybe_compress_payload(raw: Vec<u8>) -> Result<(Vec<u8>, bool), ProtocolError> {
        if raw.len() > COMPRESS_THRESHOLD_BYTES {
            let compressed = zstd::bulk::compress(&raw, 3)
                .map_err(|err| ProtocolError::Codec(format!("zstd compress failed: {err}")))?;
            if compressed.len() < raw.len() {
                return Ok((compressed, true));
            }
        }
        Ok((raw, false))
    }

    /// On `wasm32`, outbound uploads remain uncompressed to keep WASM zero-C and `< 400 KiB` gzipped.
    #[cfg(target_arch = "wasm32")]
    pub fn maybe_compress_payload(raw: Vec<u8>) -> Result<(Vec<u8>, bool), ProtocolError> {
        Ok((raw, false))
    }

    /// Decompresses (if `compressed == true`, via pure-Rust `ruzstd`) and decodes named MessagePack.
    pub fn decode_named<T: DeserializeOwned>(
        bytes: &[u8],
        compressed: bool,
    ) -> Result<T, ProtocolError> {
        let decompressed;
        let slice = if compressed {
            decompressed = Self::decompress_ruzstd(bytes)?;
            decompressed.as_slice()
        } else {
            bytes
        };
        rmp_serde::from_slice(slice)
            .map_err(|err| ProtocolError::Codec(format!("msgpack decode failed: {err}")))
    }

    /// Pure-Rust Zstd decompression (`ruzstd 0.9.1`) shared across Native & WASM with zip-bomb cap.
    #[inline(never)]
    pub fn decompress_ruzstd(compressed: &[u8]) -> Result<Vec<u8>, ProtocolError> {
        let decoder = StreamingDecoder::new(compressed)
            .map_err(|err| ProtocolError::Codec(format!("ruzstd init failed: {err}")))?;
        let mut bounded = decoder.take((MAX_DECOMPRESSED_PAYLOAD_LEN + 1) as u64);
        let mut out = Vec::new();
        bounded
            .read_to_end(&mut out)
            .map_err(|err| ProtocolError::Codec(format!("ruzstd read failed: {err}")))?;
        if out.len() > MAX_DECOMPRESSED_PAYLOAD_LEN {
            return Err(ProtocolError::FrameTooLarge {
                len: out.len(),
                max: MAX_DECOMPRESSED_PAYLOAD_LEN,
            });
        }
        Ok(out)
    }
}

/// Chunked binary asset frame transmitted on `StreamKind::Asset` (`256 KiB` chunks, `<= 10 MiB` total).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct AssetChunkFrame {
    pub transfer_id: String,
    pub task_id: String,
    pub blake3_hex: String,
    pub mime: String,
    pub total_bytes: u32,
    pub chunk_index: u32,
    pub total_chunks: u32,
    pub data: Vec<u8>,
}

/// Splits an asset payload (`<= 10 MiB`) into `256 KiB` `AssetChunkFrame` slices.
pub fn chunk_asset_bytes(
    transfer_id: impl Into<String>,
    task_id: impl Into<String>,
    mime: impl Into<String>,
    bytes: &[u8],
) -> Result<Vec<AssetChunkFrame>, ProtocolError> {
    if bytes.len() > MAX_ASSET_BYTES {
        return Err(ProtocolError::AssetTooLarge {
            len: bytes.len(),
            max: MAX_ASSET_BYTES,
        });
    }
    let transfer_id = transfer_id.into();
    let task_id = task_id.into();
    let mime = mime.into();
    let blake3_hex = blake3::hash(bytes).to_hex().to_string();
    let total_bytes = bytes.len() as u32;

    if bytes.is_empty() {
        return Ok(vec![AssetChunkFrame {
            transfer_id,
            task_id,
            blake3_hex,
            mime,
            total_bytes: 0,
            chunk_index: 0,
            total_chunks: 1,
            data: Vec::new(),
        }]);
    }

    let chunks: Vec<&[u8]> = bytes.chunks(ASSET_CHUNK_BYTES).collect();
    let total_chunks = chunks.len() as u32;
    Ok(chunks
        .into_iter()
        .enumerate()
        .map(|(idx, slice)| AssetChunkFrame {
            transfer_id: transfer_id.clone(),
            task_id: task_id.clone(),
            blake3_hex: blake3_hex.clone(),
            mime: mime.clone(),
            total_bytes,
            chunk_index: idx as u32,
            total_chunks,
            data: slice.to_vec(),
        })
        .collect())
}

/// Reassembles incoming `AssetChunkFrame` packets and validates final `BLAKE3` integrity.
#[derive(Debug, Clone)]
pub struct AssetChunkAssembler {
    transfer_id: String,
    expected_blake3: String,
    total_bytes: usize,
    total_chunks: usize,
    slots: Vec<Option<Vec<u8>>>,
    received_chunks: usize,
}

impl AssetChunkAssembler {
    pub fn from_first_chunk(chunk: &AssetChunkFrame) -> Result<Self, ProtocolError> {
        let total_bytes = chunk.total_bytes as usize;
        if total_bytes > MAX_ASSET_BYTES {
            return Err(ProtocolError::AssetTooLarge {
                len: total_bytes,
                max: MAX_ASSET_BYTES,
            });
        }
        if chunk.total_chunks == 0 {
            return Err(ProtocolError::InvalidFrame(
                "asset total_chunks cannot be 0".into(),
            ));
        }
        let max_chunks = MAX_ASSET_BYTES.div_ceil(ASSET_CHUNK_BYTES);
        if chunk.total_chunks as usize > max_chunks {
            return Err(ProtocolError::InvalidFrame(
                "asset total_chunks exceeds limit".into(),
            ));
        }
        Ok(Self {
            transfer_id: chunk.transfer_id.clone(),
            expected_blake3: chunk.blake3_hex.clone(),
            total_bytes,
            total_chunks: chunk.total_chunks as usize,
            slots: vec![None; chunk.total_chunks as usize],
            received_chunks: 0,
        })
    }

    /// Pushes one chunk and returns progress percentage (`0..=100`).
    pub fn push_chunk(&mut self, chunk: AssetChunkFrame) -> Result<u8, ProtocolError> {
        if chunk.transfer_id != self.transfer_id {
            return Err(ProtocolError::InvalidFrame(
                "mismatched asset transfer_id".into(),
            ));
        }
        if chunk.data.len() > ASSET_CHUNK_BYTES {
            return Err(ProtocolError::FrameTooLarge {
                len: chunk.data.len(),
                max: ASSET_CHUNK_BYTES,
            });
        }
        let idx = chunk.chunk_index as usize;
        if idx >= self.total_chunks {
            return Err(ProtocolError::InvalidFrame(
                "asset chunk_index out of bounds".into(),
            ));
        }
        if self.slots[idx].is_none() {
            self.received_chunks += 1;
        }
        self.slots[idx] = Some(chunk.data);
        let pct = ((self.received_chunks * 100) / self.total_chunks).min(100) as u8;
        Ok(pct)
    }

    pub fn is_complete(&self) -> bool {
        self.received_chunks == self.total_chunks
    }

    /// Consumes the assembler once complete, concatenates chunks, and verifies `BLAKE3`.
    pub fn finish(self) -> Result<Vec<u8>, ProtocolError> {
        if !self.is_complete() {
            return Err(ProtocolError::InvalidFrame(
                "asset transfer incomplete".into(),
            ));
        }
        let mut out = Vec::with_capacity(self.total_bytes);
        for slot in self.slots {
            let bytes = slot
                .ok_or_else(|| ProtocolError::InvalidFrame("missing asset chunk slot".into()))?;
            out.extend_from_slice(&bytes);
        }
        if out.len() != self.total_bytes {
            return Err(ProtocolError::InvalidFrame(format!(
                "asset byte length mismatch: expected {}, got {}",
                self.total_bytes,
                out.len()
            )));
        }
        let actual_hex = blake3::hash(&out).to_hex().to_string();
        if actual_hex != self.expected_blake3 {
            return Err(ProtocolError::InvalidFrame(
                "asset BLAKE3 digest mismatch".into(),
            ));
        }
        Ok(out)
    }
}

mod msgpack_bytes {
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if serializer.is_human_readable() {
            use serde::Serialize;
            bytes.serialize(serializer)
        } else {
            serializer.serialize_bytes(bytes)
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BytesOrSeqVisitor;

        impl<'de> de::Visitor<'de> for BytesOrSeqVisitor {
            type Value = Vec<u8>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a byte buffer or sequence of u8")
            }

            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                Ok(v.to_vec())
            }

            fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> Result<Self::Value, E> {
                Ok(v)
            }

            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(b) = seq.next_element::<u8>()? {
                    out.push(b);
                }
                Ok(out)
            }
        }

        deserializer.deserialize_any(BytesOrSeqVisitor)
    }
}

/// Interactive emergency PTY control and coalesced data frame transmitted exclusively over
/// `StreamKind::Pty` (`stream_kind = 3`, zero SQLite `event_log` persistence, `S-15` §五).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PtyControlFrame {
    Open {
        task_id: String,
        cols: u16,
        rows: u16,
        #[serde(default)]
        client_id: Option<String>,
    },
    Input {
        #[serde(default)]
        task_id: Option<String>,
        #[serde(with = "msgpack_bytes")]
        #[ts(as = "Vec<u8>")]
        bytes: Vec<u8>,
    },
    Resize {
        #[serde(default)]
        task_id: Option<String>,
        cols: u16,
        rows: u16,
    },
    SetPaused {
        #[serde(default)]
        task_id: Option<String>,
        paused: bool,
    },
    Close {
        #[serde(default)]
        task_id: Option<String>,
    },
    Output {
        task_id: String,
        #[serde(with = "msgpack_bytes")]
        #[ts(as = "Vec<u8>")]
        bytes: Vec<u8>,
        #[serde(default)]
        dropped_bytes: u64,
        #[serde(default)]
        shared_client_count: u32,
        #[serde(default)]
        is_replay: bool,
    },
    Exited {
        task_id: String,
        #[serde(default)]
        exit_code: Option<i32>,
    },
    SpawnFailed {
        task_id: String,
        error: AppError,
    },
}

/// Authenticated WebRTC LAN direct signaling & keepalive frame bound exclusively to
/// `StreamKind::Rtc` (`stream_kind = 5`, `S-32` §五).
///
/// SDP Offers/Answers are exchanged strictly inside an already-authenticated E2EE channel
/// to prevent unauthorized LAN scanning; `LanPing`/`LanPong` verify first-frame AEAD liveness
/// over the opened `str0m` `RTCDataChannel` before Make-Before-Break promotion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RtcSignalFrame {
    WebRtcLanOffer {
        sdp: String,
        nonce_hex: String,
    },
    WebRtcLanAnswer {
        sdp: String,
        accepted: bool,
    },
    LanPing {
        sent_at_us: u64,
    },
    LanPong {
        sent_at_us: u64,
    },
}
