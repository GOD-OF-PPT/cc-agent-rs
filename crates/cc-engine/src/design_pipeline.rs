//! Zero-API-Key Multimodal Design Pipeline (`S-27` / `GAS-03` / `UC-14` / `B-03`).
//!
//! Architectural & security boundaries:
//! - Image generation 100% reuses the Host's logged-in Codex subscription session (`DesignImageGenerator`);
//!   NEVER introduces OpenAI API Keys or extracts OAuth tokens (`B-03`).
//! - Persists verified PNG/JPEG/WebP bytes (`<= 10 MiB`) via `BLAKE3` content addressing into
//!   `<worktree>/.agents/task/assets/<blake3>.<ext>` with strict `symlink_metadata` escape protection.
//! - Extracts real `(width, height)` for PNG/JPEG/WebP (`probe_image_dimensions`) for zero-CLS framing.
//! - Automatically injects all `state == Adopted` design mockups into downstream `Implementer` turns via
//!   dual-track native ACP `ContentBlock::Image` (`TurnImageAttachment`) + workspace relative paths.

use crate::asset_store::{
    find_disk_asset_by_hash, is_valid_blake3_hex, matches_image_magic, mime_to_ext,
    probe_image_dimensions, resolve_scoped_asset_path_no_symlink, write_scoped_asset_atomically,
};
use cc_adapters::TurnImageAttachment;
use cc_crypto::SecretRedactor;
use cc_db::{
    DesignAssetCommit, DesignAssetCommitOutcome, HostStore, StoredTaskAssetRecord,
};
use cc_protocol::{
    AppError, AssetState, ErrorCode, EventEnvelope, HarnessKind, MAX_ASSET_BYTES, RoleSlot,
    TaskAssetSummary,
};
use std::path::Path;
use uuid::Uuid;

/// Minimum non-whitespace characters required for a design image generation prompt (`S-27` §三).
pub const MIN_DESIGN_PROMPT_CHARS: usize = 4;

/// Maximum adopted design mockups automatically injected per downstream `Implementer` turn.
pub const MAX_ADOPTED_MOCKUPS_PER_TURN: usize = 4;

/// Role tag stored on locally uploaded reference design mockups (`RegisterDesignMockup`).
pub const LOCAL_REFERENCE_ROLE_NAME: &str = "local_reference";

/// Validates raw image bytes (`<= 10 MiB`, allowed MIME, real magic header), computes `BLAKE3`,
/// probes pixel dimensions, writes `.agents/task/assets/<blake3>.<ext>` atomically without symlinks,
/// and commits `task_assets(kind = 'design_mockup', state = 'pending')` + `DomainEvent::AssetProduced`.
#[allow(clippy::too_many_arguments)]
pub async fn validate_and_persist_design_image<S: HostStore>(
    store: &S,
    worktree_root: &Path,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    cmd_id: Option<Uuid>,
    client_pubkey: Option<String>,
    project_id: Option<String>,
    task_id: &str,
    session_id: Option<String>,
    role: RoleSlot,
    mime: &str,
    bytes: &[u8],
    prompt: Option<&str>,
    now_ms: i64,
) -> Result<(DesignAssetCommitOutcome, String), AppError> {
    let norm_mime = mime.trim().to_ascii_lowercase();
    let Some(ext) = mime_to_ext(&norm_mime) else {
        return Err(AppError::from_code(
            ErrorCode::UnsupportedAssetMime,
            host_id.map(str::to_owned),
            Some(HarnessKind::Codex),
        ));
    };
    if bytes.is_empty() || bytes.len() > MAX_ASSET_BYTES {
        return Err(AppError::from_code(
            ErrorCode::AssetTooLarge,
            host_id.map(str::to_owned),
            Some(HarnessKind::Codex),
        ));
    }
    if !matches_image_magic(bytes, &norm_mime) {
        return Err(AppError::from_code(
            ErrorCode::UnsupportedAssetMime,
            host_id.map(str::to_owned),
            Some(HarnessKind::Codex),
        ));
    }

    let blake3_hex = blake3::hash(bytes).to_hex().to_string();
    let (width, height) = probe_image_dimensions(bytes, &norm_mime);
    let rel_path = format!(".agents/task/assets/{blake3_hex}.{ext}");
    write_scoped_asset_atomically(worktree_root, &rel_path, bytes, host_id)?;

    let clean_prompt = prompt
        .map(|p| redactor.redact_cow(p.trim()).into_owned())
        .filter(|p| !p.is_empty());

    let clean_role = match role {
        RoleSlot::Custom(custom) => RoleSlot::Custom(redactor.redact_cow(&custom).into_owned()),
        other => other,
    };

    let outcome = store
        .commit_design_asset_produced(DesignAssetCommit {
            cmd_id,
            client_pubkey,
            project_id,
            session_id,
            asset: StoredTaskAssetRecord {
                task_id: task_id.to_owned(),
                blake3_hex: blake3_hex.clone(),
                kind: "design_mockup".to_owned(),
                mime: norm_mime,
                rel_path: rel_path.clone(),
                byte_len: bytes.len() as u64,
                width,
                height,
                state: AssetState::Pending,
                created_at_ms: now_ms,
            },
            role: clean_role,
            prompt: clean_prompt,
            ts_ms: now_ms,
        })
        .await
        .map_err(|e| e.to_app_error(host_id.map(str::to_owned)))?;

    Ok((outcome, blake3_hex))
}

/// Promotes an already uploaded (`S-12` `uploadAsset`) image blob into a canonical
/// `design_mockup` at `.agents/task/assets/<blake3>.<ext>` (`state = Pending`) so users without
/// Codex can seamlessly continue the `Adopt -> AGY/Droid ACP image restore` workflow (`S-27` §一 #2).
#[allow(clippy::too_many_arguments)]
pub async fn promote_uploaded_design_mockup<S: HostStore>(
    store: &S,
    worktree_root: &Path,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
    cmd_id: Uuid,
    client_pubkey: String,
    project_id: Option<String>,
    task_id: &str,
    blake3_hex: &str,
    title: Option<&str>,
    now_ms: i64,
) -> Result<(TaskAssetSummary, Option<EventEnvelope>, bool), AppError> {
    let hash = blake3_hex.trim().to_ascii_lowercase();
    if !is_valid_blake3_hex(&hash) {
        return Err(AppError::from_code(
            ErrorCode::FrameIntegrityFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("参考设计稿 BLAKE3 指纹格式无效"));
    }

    let db_rec = store
        .get_task_asset(task_id, &hash)
        .await
        .map_err(|e| e.to_app_error(host_id.map(str::to_owned)))?;

    let (mime, src_abs) = if let Some(rec) = db_rec {
        let abs = resolve_scoped_asset_path_no_symlink(worktree_root, &rec.rel_path, host_id)?;
        (rec.mime, abs)
    } else if let Some((mime, _rel, abs)) = find_disk_asset_by_hash(worktree_root, &hash) {
        (mime, abs)
    } else {
        return Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("未找到已上传的参考设计稿分片，请重新上传 PNG/JPEG/WebP 图像"));
    };

    let bytes = std::fs::read(&src_abs).map_err(|_| {
        AppError::from_code(ErrorCode::DbWriteFailed, host_id.map(str::to_owned), None)
            .with_summary("读取已上传参考设计稿失败，请重试")
    })?;
    if bytes.len() > MAX_ASSET_BYTES {
        return Err(AppError::from_code(
            ErrorCode::AssetTooLarge,
            host_id.map(str::to_owned),
            None,
        ));
    }
    let actual_hash = blake3::hash(&bytes).to_hex().to_string();
    if actual_hash != hash {
        return Err(AppError::from_code(
            ErrorCode::FrameIntegrityFailed,
            host_id.map(str::to_owned),
            None,
        ));
    }

    let (outcome, _) = validate_and_persist_design_image(
        store,
        worktree_root,
        redactor,
        host_id,
        Some(cmd_id),
        Some(client_pubkey),
        project_id,
        task_id,
        None,
        RoleSlot::Custom(LOCAL_REFERENCE_ROLE_NAME.to_owned()),
        &mime,
        &bytes,
        title.or(Some("本地上传参考设计稿")),
        now_ms,
    )
    .await?;

    match outcome {
        DesignAssetCommitOutcome::Produced { asset, envelope } => {
            Ok((*asset, Some(*envelope), false))
        }
        DesignAssetCommitOutcome::Duplicate { .. } => {
            let existing = store
                .list_task_assets(task_id)
                .await
                .map_err(|e| e.to_app_error(host_id.map(str::to_owned)))?
                .into_iter()
                .find(|a| a.blake3_hex == hash)
                .ok_or_else(|| {
                    AppError::from_code(
                        ErrorCode::InternalError,
                        host_id.map(str::to_owned),
                        None,
                    )
                })?;
            Ok((existing, None, true))
        }
        DesignAssetCommitOutcome::TaskNotFound => Err(AppError::from_code(
            ErrorCode::InvalidProjectConfig,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary("目标任务不存在，无法登记参考设计稿")),
    }
}

/// Collects all `kind == "design_mockup" && state == AssetState::Adopted` assets for `task_id`
/// and resolves them into dual-track `(TurnImageAttachment, hashes, <adopted_design_mockups>)`
/// so downstream `Implementer` (`AgyAcpAdapter` / `DroidAcpAdapter` / `ClaudeAdapter` / `CodexAdapter`)
/// receives both native multimodal image blocks and `.agents/task/assets/<blake3>.<ext>` paths (`GAS-03`).
pub async fn load_adopted_design_attachments<S: HostStore>(
    store: &S,
    task_id: &str,
    worktree_root: &Path,
    host_id: Option<&str>,
) -> (Vec<TurnImageAttachment>, Vec<String>, String) {
    let Ok(assets) = store.list_task_assets(task_id).await else {
        return (Vec::new(), Vec::new(), String::new());
    };
    let adopted: Vec<TaskAssetSummary> = assets
        .into_iter()
        .filter(|a| a.kind == "design_mockup" && a.state == AssetState::Adopted)
        .take(MAX_ADOPTED_MOCKUPS_PER_TURN)
        .collect();
    if adopted.is_empty() {
        return (Vec::new(), Vec::new(), String::new());
    }

    let mut attachments = Vec::with_capacity(adopted.len());
    let mut hashes = Vec::with_capacity(adopted.len());
    let mut notes = Vec::with_capacity(adopted.len());

    for (idx, asset) in adopted.iter().enumerate() {
        if !is_valid_blake3_hex(&asset.blake3_hex) {
            continue;
        }
        let Ok(abs) =
            resolve_scoped_asset_path_no_symlink(worktree_root, &asset.rel_path, host_id)
        else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&abs) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > MAX_ASSET_BYTES {
            continue;
        }
        let actual = blake3::hash(&bytes).to_hex().to_string();
        if actual != asset.blake3_hex {
            continue;
        }
        let dim_str = if asset.width > 0 && asset.height > 0 {
            format!("{}×{}", asset.width, asset.height)
        } else {
            "尺寸待探测".to_owned()
        };
        let prompt_note = asset
            .prompt
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(|p| format!(" — {p}"))
            .unwrap_or_default();
        notes.push(format!(
            "- 已采用视觉设计稿 #{}: `{}` ({}, {}, {} B){}",
            idx + 1,
            asset.rel_path,
            asset.mime,
            dim_str,
            bytes.len(),
            prompt_note
        ));
        hashes.push(asset.blake3_hex.clone());
        attachments.push(TurnImageAttachment {
            blake3_hex: asset.blake3_hex.clone(),
            mime: asset.mime.clone(),
            rel_path: asset.rel_path.clone(),
            bytes,
        });
    }

    let context_block = if notes.is_empty() {
        String::new()
    } else {
        format!(
            "<adopted_design_mockups>\n以下设计稿已由用户正式「采用」，请严格对照随附原图与路径进行高保真视觉与交互还原：\n{}\n</adopted_design_mockups>",
            notes.join("\n")
        )
    };
    (attachments, hashes, context_block)
}
