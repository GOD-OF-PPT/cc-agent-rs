//! Chunked (`256 KiB` `stream_kind = 4`) image asset ingestion, `BLAKE3` verification,
//! atomic `.agents/task/assets/input-<blake3>.<ext>` persistence, and dual-track turn loading
//! (`S-12` & `FD-2` §2.3).

use cc_adapters::TurnImageAttachment;
use cc_db::{HostStore, StoredTaskAssetRecord};
use cc_protocol::{
    AppError, AssetChunkAssembler, AssetChunkFrame, AssetState, ErrorCode, HarnessKind,
    MAX_ASSET_BYTES, ProtocolError,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MAX_ASSETS_PER_TURN: usize = 4;

/// Progress / completion output from pushing one `256 KiB` `AssetChunkFrame`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetChunkIngestOutcome {
    InProgress {
        transfer_id: String,
        progress_pct: u8,
        received_chunks: usize,
        total_chunks: usize,
    },
    Completed {
        blake3_hex: String,
        rel_path: String,
        mime: String,
        byte_len: u64,
        width: Option<u32>,
        height: Option<u32>,
    },
}

struct InFlightAssetTransfer {
    task_id: String,
    mime: String,
    blake3_hex: String,
    total_chunks: usize,
    received_indices: HashSet<u32>,
    assembler: AssetChunkAssembler,
}

/// Thread-safe manager for resumable `256 KiB` chunked uploads & idempotent `BLAKE3` persistence.
#[derive(Default)]
pub struct TaskAssetStore {
    in_flight: Mutex<HashMap<String, InFlightAssetTransfer>>,
}

impl TaskAssetStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns chunk indices already received for `transfer_id` so disconnected uploads can resume.
    pub fn received_chunks(&self, transfer_id: &str) -> Vec<u32> {
        let guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<u32> = guard
            .get(transfer_id)
            .map(|t| t.received_indices.iter().copied().collect())
            .unwrap_or_default();
        out.sort_unstable();
        out
    }

    /// Cancels an in-flight chunked transfer and frees buffered chunks immediately.
    pub fn abort_transfer(&self, transfer_id: &str) -> bool {
        let mut guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(transfer_id).is_some()
    }

    /// Ingests one `256 KiB` `AssetChunkFrame`, verifying MIME, `<= 10 MiB` cap, magic bytes, and `BLAKE3`.
    /// On final chunk, writes atomically to `<worktree>/.agents/task/assets/input-<blake3>.<ext>`
    /// and upserts the idempotent `task_assets` row in `HostStore`.
    pub async fn ingest_chunk<S: HostStore>(
        &self,
        store: &S,
        worktree_root: &Path,
        chunk: AssetChunkFrame,
        host_id: Option<&str>,
        now_ms: i64,
    ) -> Result<AssetChunkIngestOutcome, AppError> {
        let ext = mime_to_ext(&chunk.mime).ok_or_else(|| {
            AppError::from_code(
                ErrorCode::UnsupportedAssetMime,
                host_id.map(str::to_owned),
                None,
            )
        })?;
        if chunk.total_bytes as usize > MAX_ASSET_BYTES {
            return Err(AppError::from_code(
                ErrorCode::AssetTooLarge,
                host_id.map(str::to_owned),
                None,
            ));
        }
        if !is_valid_blake3_hex(&chunk.blake3_hex) {
            return Err(AppError::from_code(
                ErrorCode::FrameIntegrityFailed,
                host_id.map(str::to_owned),
                None,
            ));
        }

        let completed_transfer = {
            let mut guard = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            let transfer_id = chunk.transfer_id.clone();

            if !guard.contains_key(&transfer_id) {
                let assembler = AssetChunkAssembler::from_first_chunk(&chunk)
                    .map_err(|e| map_protocol_err(e, host_id))?;
                guard.insert(
                    transfer_id.clone(),
                    InFlightAssetTransfer {
                        task_id: chunk.task_id.clone(),
                        mime: chunk.mime.clone(),
                        blake3_hex: chunk.blake3_hex.clone(),
                        total_chunks: chunk.total_chunks as usize,
                        received_indices: HashSet::new(),
                        assembler,
                    },
                );
            }

            let entry = guard
                .get_mut(&transfer_id)
                .ok_or_else(|| AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None))?;

            if entry.task_id != chunk.task_id
                || entry.mime != chunk.mime
                || entry.blake3_hex != chunk.blake3_hex
            {
                return Err(AppError::from_code(
                    ErrorCode::FrameIntegrityFailed,
                    host_id.map(str::to_owned),
                    None,
                ));
            }

            let chunk_idx = chunk.chunk_index;
            let pct = entry
                .assembler
                .push_chunk(chunk)
                .map_err(|e| map_protocol_err(e, host_id))?;
            entry.received_indices.insert(chunk_idx);

            if entry.assembler.is_complete() {
                guard.remove(&transfer_id)
            } else {
                return Ok(AssetChunkIngestOutcome::InProgress {
                    transfer_id,
                    progress_pct: pct,
                    received_chunks: entry.received_indices.len(),
                    total_chunks: entry.total_chunks,
                });
            }
        };

        let transfer = completed_transfer.ok_or_else(|| {
            AppError::from_code(ErrorCode::InternalError, host_id.map(str::to_owned), None)
        })?;

        let raw_bytes = transfer
            .assembler
            .finish()
            .map_err(|e| map_protocol_err(e, host_id))?;

        // Verify actual image magic header bytes so non-image payloads cannot spoof MIME (`CS-10`)
        if !matches_image_magic(&raw_bytes, &transfer.mime) {
            return Err(AppError::from_code(
                ErrorCode::UnsupportedAssetMime,
                host_id.map(str::to_owned),
                None,
            ));
        }

        let (width, height) = probe_image_dimensions(&raw_bytes, &transfer.mime);
        let rel_path = format!(".agents/task/assets/input-{}.{ext}", transfer.blake3_hex);
        let _ = write_scoped_asset_atomically(worktree_root, &rel_path, &raw_bytes, host_id)?;

        let byte_len = raw_bytes.len() as u64;
        store
            .upsert_task_asset(StoredTaskAssetRecord {
                task_id: transfer.task_id,
                blake3_hex: transfer.blake3_hex.clone(),
                kind: "user_input_image".to_owned(),
                mime: transfer.mime.clone(),
                rel_path: rel_path.clone(),
                byte_len,
                width,
                height,
                state: AssetState::Ready,
                created_at_ms: now_ms,
            })
            .await
            .map_err(|e| e.to_app_error(host_id.map(str::to_owned)))?;

        Ok(AssetChunkIngestOutcome::Completed {
            blake3_hex: transfer.blake3_hex,
            rel_path,
            mime: transfer.mime,
            byte_len,
            width,
            height,
        })
    }

    /// Resolves up to `4` attached `asset_hashes` into dual-track `(bytes + .agents/task/assets/... rel_path)`
    /// ready for `HarnessAdapter::run_turn` (`FD-2` §2.3).
    pub async fn resolve_turn_attachments<S: HostStore>(
        store: &S,
        task_id: &str,
        worktree_root: &Path,
        asset_hashes: &[String],
        host_id: Option<&str>,
        harness: Option<HarnessKind>,
    ) -> Result<(Vec<TurnImageAttachment>, String), AppError> {
        if asset_hashes.len() > MAX_ASSETS_PER_TURN {
            return Err(AppError::from_code(
                ErrorCode::MentionLimitExceeded,
                host_id.map(str::to_owned),
                harness,
            ));
        }
        if asset_hashes.is_empty() {
            return Ok((Vec::new(), String::new()));
        }

        let mut attachments = Vec::with_capacity(asset_hashes.len());
        let mut path_notes = Vec::with_capacity(asset_hashes.len());

        for (idx, hash) in asset_hashes.iter().enumerate() {
            if !is_valid_blake3_hex(hash) {
                return Err(AppError::from_code(
                    ErrorCode::FrameIntegrityFailed,
                    host_id.map(str::to_owned),
                    harness,
                ));
            }

            let db_record = store
                .get_task_asset(task_id, hash)
                .await
                .ok()
                .flatten();

            let (mime, rel_path, abs_path) = if let Some(rec) = db_record {
                let p = resolve_scoped_asset_path_no_symlink(worktree_root, &rec.rel_path, host_id)?;
                (rec.mime, rec.rel_path, p)
            } else if let Some((mime, rel, abs)) = find_disk_asset_by_hash(worktree_root, hash) {
                (mime, rel, abs)
            } else {
                path_notes.push(format!(
                    "[注：附件图片 #{} ({}) 当前未在工作区落盘]",
                    idx + 1,
                    &hash[..12]
                ));
                continue;
            };

            if let Ok(bytes) = std::fs::read(&abs_path)
                && bytes.len() <= MAX_ASSET_BYTES
            {
                let actual = blake3::hash(&bytes).to_hex().to_string();
                if actual == *hash {
                    path_notes.push(format!(
                        "- 附件图片 #{}: `{rel_path}` ({mime}, {} B)",
                        idx + 1,
                        bytes.len()
                    ));
                    attachments.push(TurnImageAttachment {
                        blake3_hex: hash.clone(),
                        mime,
                        rel_path,
                        bytes,
                    });
                }
            }
        }

        let notes_block = if path_notes.is_empty() {
            String::new()
        } else {
            format!(
                "<attached_images>\n{}\n</attached_images>",
                path_notes.join("\n")
            )
        };
        Ok((attachments, notes_block))
    }
}

pub fn mime_to_ext(mime: &str) -> Option<&'static str> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

pub fn is_valid_blake3_hex(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn matches_image_magic(bytes: &[u8], mime: &str) -> bool {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        "image/jpeg" => bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF,
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => false,
    }
}

/// Bounds-safe pixel dimension prober supporting PNG (`IHDR`), JPEG (`SOF0`–`SOF15`),
/// and WebP (`VP8 `, `VP8L`, `VP8X`) for zero-CLS UI framing (`S-27` §一 #2 & §五).
pub fn probe_image_dimensions(bytes: &[u8], mime: &str) -> (Option<u32>, Option<u32>) {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => probe_png_dimensions(bytes),
        "image/jpeg" => probe_jpeg_dimensions(bytes),
        "image/webp" => probe_webp_dimensions(bytes),
        _ => (None, None),
    }
}

fn probe_png_dimensions(bytes: &[u8]) -> (Option<u32>, Option<u32>) {
    if bytes.len() >= 24
        && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        && &bytes[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if w > 0 && h > 0 {
            return (Some(w), Some(h));
        }
    }
    (None, None)
}

fn probe_jpeg_dimensions(bytes: &[u8]) -> (Option<u32>, Option<u32>) {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return (None, None);
    }
    let mut pos = 2usize;
    while pos + 1 < bytes.len() {
        // Advance to next 0xFF marker prefix
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        // Standalone markers without payload length (`SOI`, `EOI`, `TEM`, `RST0..RST7`)
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            if marker == 0xD9 {
                break;
            }
            continue;
        }
        if pos + 2 > bytes.len() {
            break;
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[pos], bytes[pos + 1]]));
        if seg_len < 2 || pos + seg_len > bytes.len() {
            break;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker)
            && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof && seg_len >= 7 {
            let h = u32::from(u16::from_be_bytes([bytes[pos + 3], bytes[pos + 4]]));
            let w = u32::from(u16::from_be_bytes([bytes[pos + 5], bytes[pos + 6]]));
            if w > 0 && h > 0 {
                return (Some(w), Some(h));
            }
            return (None, None);
        }
        pos += seg_len;
    }
    (None, None)
}

fn probe_webp_dimensions(bytes: &[u8]) -> (Option<u32>, Option<u32>) {
    if bytes.len() < 16 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return (None, None);
    }
    match &bytes[12..16] {
        b"VP8X" => {
            if bytes.len() >= 30 {
                let w = 1 + (u32::from(bytes[24])
                    | (u32::from(bytes[25]) << 8)
                    | (u32::from(bytes[26]) << 16));
                let h = 1 + (u32::from(bytes[27])
                    | (u32::from(bytes[28]) << 8)
                    | (u32::from(bytes[29]) << 16));
                return (Some(w), Some(h));
            }
            (None, None)
        }
        b"VP8 " => {
            // Standard VP8 lossy keyframe header: 3-byte start code 0x9D 0x01 0x2A at offset 23..26
            if bytes.len() >= 30 && bytes[23] == 0x9D && bytes[24] == 0x01 && bytes[25] == 0x2A {
                let raw_w = u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF;
                let raw_h = u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF;
                if raw_w > 0 && raw_h > 0 {
                    return (Some(u32::from(raw_w)), Some(u32::from(raw_h)));
                }
            }
            (None, None)
        }
        b"VP8L" => {
            // Lossless WebP: 0x2F signature at offset 20, packed 14-bit (w-1, h-1) in 4 bytes at 21..25
            if bytes.len() >= 25 && bytes[20] == 0x2F {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                let w = (bits & 0x3FFF) + 1;
                let h = ((bits >> 14) & 0x3FFF) + 1;
                return (Some(w), Some(h));
            }
            (None, None)
        }
        _ => (None, None),
    }
}

pub(crate) fn find_disk_asset_by_hash(worktree_root: &Path, hash: &str) -> Option<(String, String, PathBuf)> {
    for (ext, mime) in [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("webp", "image/webp"),
    ] {
        for rel in [
            format!(".agents/task/assets/{hash}.{ext}"),
            format!(".agents/task/assets/input-{hash}.{ext}"),
        ] {
            if let Ok(abs) = resolve_scoped_asset_path_no_symlink(worktree_root, &rel, None)
                && abs.is_file()
            {
                return Some((mime.to_owned(), rel, abs));
            }
        }
    }
    None
}

/// Validates that `rel_path` stays strictly inside `<worktree_root>/.agents/task/assets/`
/// with zero `..` traversal and zero symlinks at any existing ancestor or target component (`CS-10`).
pub(crate) fn resolve_scoped_asset_path_no_symlink(
    worktree_root: &Path,
    rel_path: &str,
    host_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    let norm = rel_path.trim().replace('\\', "/");
    if !norm.starts_with(".agents/task/assets/")
        || norm.contains('\0')
        || norm.contains("..")
        || norm.ends_with('/')
    {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("越权资产路径已被拦截：仅允许写入 .agents/task/assets/ 目录"));
    }
    let rel = Path::new(&norm);
    let mut cur = worktree_root.to_path_buf();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(seg) => {
                cur.push(seg);
                if let Ok(meta) = std::fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    return Err(AppError::from_code(
                        ErrorCode::InvalidProjectConfig,
                        host_id.map(str::to_owned),
                        None,
                    )
                    .with_summary("检测到符号链接逃逸，已拒绝读写 .agents/task/assets/ 资产"));
                }
            }
            _ => {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("越权资产路径已被拦截"));
            }
        }
    }
    Ok(cur)
}

/// Atomically persists an asset strictly inside `<worktree_root>/.agents/task/assets/`
/// after verifying every ancestor directory and target path via `symlink_metadata` (`S-27` §一 #2).
pub(crate) fn write_scoped_asset_atomically(
    worktree_root: &Path,
    rel_path: &str,
    bytes: &[u8],
    host_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    let target_path = resolve_scoped_asset_path_no_symlink(worktree_root, rel_path, host_id)?;
    let mut dir = worktree_root.to_path_buf();
    for seg in [".agents", "task", "assets"] {
        dir.push(seg);
        if let Ok(meta) = std::fs::symlink_metadata(&dir) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AppError::from_code(
                    ErrorCode::InvalidProjectConfig,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary("检测到 .agents/task/assets/ 符号链接或非法节点，已拦截写入"));
            }
        } else {
            std::fs::create_dir(&dir).map_err(|_| {
                AppError::from_code(ErrorCode::DbWriteFailed, host_id.map(str::to_owned), None)
            })?;
        }
    }
    write_asset_atomically(&target_path, bytes, host_id)?;
    Ok(target_path)
}

fn write_asset_atomically(
    target_path: &Path,
    bytes: &[u8],
    host_id: Option<&str>,
) -> Result<(), AppError> {
    if let Some(parent) = target_path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| {
            AppError::from_code(ErrorCode::DbWriteFailed, host_id.map(str::to_owned), None)
        })?;
    }
    // Idempotent shortcut if identical file already exists on disk
    if target_path.is_file()
        && let Ok(existing) = std::fs::read(target_path)
        && existing.len() == bytes.len()
        && blake3::hash(&existing) == blake3::hash(bytes)
    {
        return Ok(());
    }
    let tmp_name = format!(
        ".tmp-{}-{}",
        std::process::id(),
        uuid::Uuid::now_v7()
    );
    let tmp_path = target_path.with_file_name(tmp_name);
    std::fs::write(&tmp_path, bytes).map_err(|_| {
        let _ = std::fs::remove_file(&tmp_path);
        AppError::from_code(ErrorCode::DbWriteFailed, host_id.map(str::to_owned), None)
    })?;
    std::fs::rename(&tmp_path, target_path).map_err(|_| {
        let _ = std::fs::remove_file(&tmp_path);
        AppError::from_code(ErrorCode::DbWriteFailed, host_id.map(str::to_owned), None)
    })
}

fn map_protocol_err(err: ProtocolError, host_id: Option<&str>) -> AppError {
    err.to_app_error(host_id.map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_image_dimensions_parses_png_jpeg_and_all_webp_variants_safely() {
        // 1. PNG IHDR (1440 x 900)
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1440u32.to_be_bytes());
        png.extend_from_slice(&900u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0]);
        assert_eq!(probe_image_dimensions(&png, "image/png"), (Some(1440), Some(900)));

        // 2. JPEG with APP0 JFIF segment before SOF0 (1280 x 720)
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x06, b'J', b'F', b'I', b'F'];
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
        jpeg.extend_from_slice(&720u16.to_be_bytes());
        jpeg.extend_from_slice(&1280u16.to_be_bytes());
        jpeg.extend_from_slice(&[0x01, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
        assert_eq!(probe_image_dimensions(&jpeg, "image/jpeg"), (Some(1280), Some(720)));

        // 3. WebP VP8X (1024 x 768)
        let mut webp_x = Vec::new();
        webp_x.extend_from_slice(b"RIFF");
        webp_x.extend_from_slice(&22u32.to_le_bytes());
        webp_x.extend_from_slice(b"WEBP");
        webp_x.extend_from_slice(b"VP8X");
        webp_x.extend_from_slice(&10u32.to_le_bytes());
        webp_x.extend_from_slice(&[0u8; 4]);
        let w_m1: u32 = 1024 - 1;
        let h_m1: u32 = 768 - 1;
        webp_x.extend_from_slice(&[w_m1 as u8, (w_m1 >> 8) as u8, (w_m1 >> 16) as u8]);
        webp_x.extend_from_slice(&[h_m1 as u8, (h_m1 >> 8) as u8, (h_m1 >> 16) as u8]);
        assert_eq!(probe_image_dimensions(&webp_x, "image/webp"), (Some(1024), Some(768)));

        // 4. WebP VP8 lossy (800 x 600)
        let mut webp_lossy = Vec::new();
        webp_lossy.extend_from_slice(b"RIFF");
        webp_lossy.extend_from_slice(&22u32.to_le_bytes());
        webp_lossy.extend_from_slice(b"WEBP");
        webp_lossy.extend_from_slice(b"VP8 ");
        webp_lossy.extend_from_slice(&10u32.to_le_bytes());
        webp_lossy.extend_from_slice(&[0x10, 0x00, 0x00, 0x9D, 0x01, 0x2A]);
        webp_lossy.extend_from_slice(&800u16.to_le_bytes());
        webp_lossy.extend_from_slice(&600u16.to_le_bytes());
        assert_eq!(probe_image_dimensions(&webp_lossy, "image/webp"), (Some(800), Some(600)));

        // 5. WebP VP8L lossless (390 x 844)
        let mut webp_l = Vec::new();
        webp_l.extend_from_slice(b"RIFF");
        webp_l.extend_from_slice(&17u32.to_le_bytes());
        webp_l.extend_from_slice(b"WEBP");
        webp_l.extend_from_slice(b"VP8L");
        webp_l.extend_from_slice(&5u32.to_le_bytes());
        webp_l.push(0x2F);
        let packed: u32 = (390 - 1) | ((844 - 1) << 14);
        webp_l.extend_from_slice(&packed.to_le_bytes());
        assert_eq!(probe_image_dimensions(&webp_l, "image/webp"), (Some(390), Some(844)));

        // 6. Truncated/malformed headers return (None, None) without panicking
        assert_eq!(probe_image_dimensions(&[0xFF, 0xD8, 0xFF], "image/jpeg"), (None, None));
        assert_eq!(probe_image_dimensions(b"RIFF1234WEBP", "image/webp"), (None, None));
    }

    #[cfg(unix)]
    #[test]
    fn scoped_asset_write_blocks_symlink_escape() {
        let base = std::env::temp_dir().join(format!(
            "cc_s27_symlink_asset_{}_{}",
            std::process::id(),
            uuid::Uuid::now_v7().simple()
        ));
        let wt = base.join("wt");
        let outside = base.join("outside");
        std::fs::create_dir_all(wt.join(".agents/task")).expect("mkdir");
        std::fs::create_dir_all(&outside).expect("mkdir outside");
        std::os::unix::fs::symlink(&outside, wt.join(".agents/task/assets")).expect("symlink");

        let err = write_scoped_asset_atomically(
            &wt,
            &format!(".agents/task/assets/{}.png", "a".repeat(64)),
            b"png",
            Some("host-1"),
        )
        .expect_err("symlink directory must be rejected");
        assert_eq!(err.code, ErrorCode::InvalidProjectConfig);
        let _ = std::fs::remove_dir_all(&base);
    }
}
