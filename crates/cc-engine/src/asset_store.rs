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
        let abs_path = worktree_root.join(&rel_path);
        write_asset_atomically(&abs_path, &raw_bytes, host_id)?;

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
                let p = worktree_root.join(&rec.rel_path);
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

fn matches_image_magic(bytes: &[u8], mime: &str) -> bool {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        "image/jpeg" => bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF,
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => false,
    }
}

fn probe_image_dimensions(bytes: &[u8], mime: &str) -> (Option<u32>, Option<u32>) {
    if mime.eq_ignore_ascii_case("image/png") && bytes.len() >= 24 && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (Some(w), Some(h));
    }
    (None, None)
}

fn find_disk_asset_by_hash(worktree_root: &Path, hash: &str) -> Option<(String, String, PathBuf)> {
    for (ext, mime) in [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("webp", "image/webp"),
    ] {
        let rel = format!(".agents/task/assets/input-{hash}.{ext}");
        let abs = worktree_root.join(&rel);
        if abs.is_file() {
            return Some((mime.to_owned(), rel, abs));
        }
    }
    None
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
