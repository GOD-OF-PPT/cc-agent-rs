//! System 1 Personal Self-Evolution Memory Kernel (`S-38` / `UC-18` / `FD-8`).
//!
//! Responsibilities:
//! - Zero-latency passive episode ingestion with `SecretRedactor` + `neutralize_embedded_slash_commands`
//!   (`/` -> `／` outside URLs & multi-segment paths) and low-signal confirmation noise filtering;
//! - Turn-1 strict `4/5/5` (`14` core slots, `<= 3,200` chars) + `domain_triggered` preamble assembly
//!   with 4-trigger graded proactive boundary hints (`<= 5` lines);
//! - Whitelist-confined `~/.agents/{rules,skills}` sync with strict `[a-z0-9-]` slug & symlink-escape
//!   defense (`ErrorCode::LearningPathOutsideWhitelist`);
//! - Non-destructive managed anchor block sync for `AGENTS.md` / `CLAUDE.md` / `GEMINI.md`
//!   (`<!-- CC-AGENT-MANAGED:START --> ... <!-- CC-AGENT-MANAGED:END -->`), zero untracked `.agents/` scatter.

use cc_crypto::SecretRedactor;
use cc_db::{
    DeleteLearningItemOutcome, HostStore, RollbackLearningRevisionOutcome,
    SyncGlobalMemoryBundleOutcome, UpsertLearningItemOutcome,
};
use cc_protocol::{
    AppError, ErrorCode, EventEnvelope, LEARNING_TURN1_MAX_EXPRESSION_SLOTS,
    LEARNING_TURN1_MAX_GUARDRAIL_SLOTS, LEARNING_TURN1_MAX_PERSONA_SLOTS,
    LEARNING_TURN1_MAX_PREAMBLE_CHARS, LEARNING_TURN1_MAX_TOTAL_SLOTS, LearningCategory,
    LearningEpisodeDto, LearningEpisodeSignal, LearningEpisodeStatus, LearningItemDto,
    LearningItemUpsertInput, LearningMountTier, LearningScope, ProactiveGuardrailTrigger,
    Turn1MemoryBundleDto,
};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const MANAGED_BLOCK_START: &str = "<!-- CC-AGENT-MANAGED:START -->";
pub const MANAGED_BLOCK_END: &str = "<!-- CC-AGENT-MANAGED:END -->";
const MAX_EPISODE_SANITIZED_CHARS: usize = 2048;
const MAX_SLUG_LEN: usize = 64;

/// Replaces standalone embedded slash command tokens (e.g. `/handoff`, `/learn`, `/goal`)
/// with fullwidth `／` so downstream CLIs never misinterpret recalled memory or episode text
/// as an interactive slash command, while preserving URLs (`https://...`) and multi-segment
/// Unix paths (`/Users/dev/project/src/main.rs`, `./scripts/run.sh`) verbatim (`FD-8 §8.1`).
pub fn neutralize_embedded_slash_commands(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;

    while idx < input.len() {
        let ch = input[idx..].chars().next().unwrap_or('\0');
        let ch_len = ch.len_utf8();
        if ch == '/' && is_standalone_slash_command_start(input, idx) {
            let after_slash = idx + 1;
            let mut end = after_slash;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'-')
            {
                end += 1;
            }
            let cmd_len = end - after_slash;
            let next_byte = bytes.get(end).copied();
            // Must start with ASCII letter, have >= 2 chars, and NOT continue into a file path (`/`) or extension (`.`).
            let looks_like_path = matches!(next_byte, Some(b'/' | b'.'));
            if cmd_len >= 2
                && bytes[after_slash].is_ascii_alphabetic()
                && !looks_like_path
            {
                out.push('\u{FF0F}'); // Fullwidth solidus `／`
                idx += 1;
                continue;
            }
        }
        out.push(ch);
        idx += ch_len;
    }

    out
}

fn is_standalone_slash_command_start(input: &str, slash_byte_idx: usize) -> bool {
    if slash_byte_idx == 0 {
        return true;
    }
    let prefix = &input[..slash_byte_idx];
    let Some(prev) = prefix.chars().next_back() else {
        return true;
    };
    if prev.is_whitespace() {
        return true;
    }
    matches!(
        prev,
        '(' | '[' | '{' | '"' | '\'' | '`' | ',' | ';' | '（' | '「' | '【' | '，' | '；' | '：'
    )
}

/// Returns `true` for low-information confirmation utterances or internal scheduler wakeups
/// that must NOT pollute `learning_episodes` (`UC-18` / `FD-8 §8.1`).
pub fn is_low_signal_confirmation_noise(input: &str) -> bool {
    let trimmed = input
        .trim()
        .trim_end_matches(['.', '。', '!', '！', '?', '？', '~', '～'])
        .trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with("[system_wakeup]")
        || trimmed.starts_with("[supervisor_patrol]")
        || trimmed.starts_with("[cron_wakeup]")
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "1" | "2"
            | "3"
            | "y"
            | "yes"
            | "ok"
            | "okay"
            | "k"
            | "go"
            | "lgtm"
            | "continue"
            | "confirm"
            | "approved"
            | "好"
            | "好的"
            | "行"
            | "可以"
            | "继续"
            | "确认"
            | "确定"
            | "签收"
            | "同意"
            | "通过"
            | "收到"
    )
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    s.chars().take(max_chars).collect()
}

/// Captures a passive learning episode into `Host SSoT` `learning_episodes` after mandatory
/// noise filtering, `SecretRedactor` redaction, and embedded slash neutralization (`FD-8 §8.1`).
#[allow(clippy::too_many_arguments)]
pub async fn ingest_learning_episode<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    host_id: &str,
    project_id: Option<String>,
    task_id: Option<String>,
    signal: LearningEpisodeSignal,
    raw_text: &str,
    ts_ms: i64,
) -> Result<Option<(LearningEpisodeDto, EventEnvelope)>, AppError> {
    if is_low_signal_confirmation_noise(raw_text) {
        return Ok(None);
    }
    let redacted = redactor.redact(raw_text);
    let neutralized = neutralize_embedded_slash_commands(&redacted);
    let cleaned = truncate_chars(neutralized.trim(), MAX_EPISODE_SANITIZED_CHARS);
    if cleaned.is_empty() {
        return Ok(None);
    }
    let ep = LearningEpisodeDto {
        episode_id: format!("ep-{}", Uuid::now_v7()),
        project_id,
        task_id,
        signal,
        weight: signal.weight(),
        sanitized_text: cleaned,
        status: LearningEpisodeStatus::Pending,
        created_at_ms: ts_ms,
    };
    let res = store
        .append_learning_episode(ep)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    Ok(Some(res))
}

/// Evaluates the exact 4 graded triggers (`UC-18`) eligible for `<= 5`-line proactive boundary hints.
/// Routine edits and explicit small instructions always return `None` (zero nagging!).
pub fn detect_proactive_guardrail_trigger(
    user_prompt: &str,
    worktree_dirty: bool,
    is_cold_start_module: bool,
    redactor: &SecretRedactor,
) -> Option<(ProactiveGuardrailTrigger, String)> {
    // 1. Suspected plaintext secret in user prompt
    if redactor.redact(user_prompt) != user_prompt {
        return Some((
            ProactiveGuardrailTrigger::SuspectedPlaintextSecret,
            "边界提示（疑似明文密钥）：输入包含疑似敏感凭据，已自动脱敏；请改用环境变量或宿主机凭据，切勿写入源码或记忆。".to_owned(),
        ));
    }
    let lower = user_prompt.to_ascii_lowercase();
    // 2. Dirty directory deploy / push
    if worktree_dirty
        && (lower.contains("deploy")
            || lower.contains("publish")
            || user_prompt.contains("部署")
            || user_prompt.contains("发版")
            || user_prompt.contains("上线"))
    {
        return Some((
            ProactiveGuardrailTrigger::DirtyDirDeploy,
            "边界提示（脏目录部署）：当前工作区含未提交改动，执行部署或发布前请先确认待提交 Diff 与回滚锚点。".to_owned(),
        ));
    }
    // 3. Broad UI restyle / redesign
    if lower.contains("redesign")
        || lower.contains("restyle")
        || user_prompt.contains("大改版")
        || user_prompt.contains("全站改版")
        || user_prompt.contains("全局换肤")
        || user_prompt.contains("重构 ui")
    {
        return Some((
            ProactiveGuardrailTrigger::BroadUiRestyle,
            "边界提示（大范围 UI 改版）：改动波及多视图时，请先确认受控原语、Design Token 与双端四象限基线边界。".to_owned(),
        ));
    }
    // 4. Cold-start new project or module scaffolding
    if is_cold_start_module
        && (lower.contains("scaffold")
            || lower.contains("init project")
            || lower.contains("new module")
            || user_prompt.contains("新建项目")
            || user_prompt.contains("新建模块")
            || user_prompt.contains("从零搭建"))
    {
        return Some((
            ProactiveGuardrailTrigger::ColdStartNewModule,
            "边界提示（新模块冷启动）：建议先明确目标场景、Non-Goals 边界与最小验证命令再铺开实现。".to_owned(),
        ));
    }
    None
}

/// Simple glob matcher supporting `*` (single segment), `**` (zero or more segments),
/// and `?` (single non-slash char) for `domain_triggered` `trigger_globs` matching.
/// Uses rolling `O(n)` memory with bounded input lengths to avoid oversized allocations.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    const MAX_GLOB_CHARS: usize = 512;
    let p_norm = pattern.trim().replace('\\', "/");
    let s_norm = path.trim().replace('\\', "/");
    if p_norm.is_empty() || s_norm.is_empty() {
        return false;
    }
    let pat: Vec<char> = p_norm.chars().collect();
    let txt: Vec<char> = s_norm.chars().collect();
    let m = pat.len();
    let n = txt.len();
    if m > MAX_GLOB_CHARS || n > MAX_GLOB_CHARS {
        return false;
    }

    let mut row_p1 = vec![false; n + 1];
    let mut row_p2 = vec![false; n + 1];
    let mut row_p3 = vec![false; n + 1];
    row_p1[n] = true; // dp[m][n] = true

    for pi in (0..m).rev() {
        let mut curr = vec![false; n + 1];
        for ti in (0..=n).rev() {
            if pi + 1 < m && pat[pi] == '*' && pat[pi + 1] == '*' {
                // `**/` matches zero path segments (`dp[pi + 3][ti]`) OR consumes one char (`dp[pi][ti + 1]`).
                let skip_empty = if pi + 2 < m && pat[pi + 2] == '/' {
                    row_p3[ti] || row_p2[ti]
                } else {
                    row_p2[ti]
                };
                let consume_one = ti < n && curr[ti + 1];
                curr[ti] = skip_empty || consume_one;
            } else if pat[pi] == '*' {
                let skip = row_p1[ti];
                let consume = ti < n && txt[ti] != '/' && curr[ti + 1];
                curr[ti] = skip || consume;
            } else if pat[pi] == '?' {
                curr[ti] = ti < n && txt[ti] != '/' && row_p1[ti + 1];
            } else {
                curr[ti] = ti < n && pat[pi] == txt[ti] && row_p1[ti + 1];
            }
        }
        row_p3 = row_p2;
        row_p2 = row_p1;
        row_p1 = curr;
    }

    row_p1[0]
}

fn item_matches_domain(
    item: &LearningItemDto,
    active_rel_paths: &[String],
    user_prompt: &str,
) -> bool {
    if item.trigger_globs.is_empty() {
        return false;
    }
    let prompt_lower = user_prompt.to_ascii_lowercase();
    for glob in &item.trigger_globs {
        let g = glob.trim();
        if g.is_empty() {
            continue;
        }
        if active_rel_paths.iter().any(|p| glob_matches(g, p)) {
            return true;
        }
        if !g.contains('*') && !g.contains('/') && prompt_lower.contains(&g.to_ascii_lowercase()) {
            return true;
        }
    }
    false
}

/// Assembles the Turn-1 `[PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]` preamble enforcing:
/// - Hard `4 / 5 / 5` core slots (`LEARNING_TURN1_MAX_TOTAL_SLOTS = 14`);
/// - Dynamic `domain_triggered` matching by `trigger_globs`;
/// - Hard `<= 3,200` UTF-8 character budget (`LEARNING_TURN1_MAX_PREAMBLE_CHARS`);
/// - Mandatory `SecretRedactor` + embedded slash neutralization on every mounted line;
/// - Graded 4-trigger proactive boundary hint (`<= 5` lines, `None` for normal edits).
pub fn assemble_turn1_memory_preamble(
    items: &[LearningItemDto],
    project_id: Option<&str>,
    active_rel_paths: &[String],
    user_prompt: &str,
    worktree_dirty: bool,
    is_cold_start_module: bool,
    redactor: &SecretRedactor,
) -> Turn1MemoryBundleDto {
    let mut eligible: Vec<&LearningItemDto> = items
        .iter()
        .filter(|it| {
            it.mount_tier != LearningMountTier::Archived
                && (it.scope == LearningScope::Global
                    || (it.scope == LearningScope::Project && it.project_id.as_deref() == project_id))
        })
        .collect();
    eligible.sort_by(|a, b| {
        b.bayesian_utility
            .total_cmp(&a.bayesian_utility)
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.slug.cmp(&b.slug))
    });

    let mut mounted: Vec<LearningItemDto> = Vec::new();
    let mut persona_used = 0usize;
    let mut expr_used = 0usize;
    let mut guardrail_used = 0usize;
    let mut domain_used = 0usize;

    let header = "[PERSONAL ASSISTANT PROFILE & PROACTIVE GUARDRAILS]";
    let proactive = detect_proactive_guardrail_trigger(
        user_prompt,
        worktree_dirty,
        is_cold_start_module,
        redactor,
    );
    let (proactive_trigger, proactive_hint) = match proactive {
        Some((t, h)) => {
            let safe_h = neutralize_embedded_slash_commands(&redactor.redact(&h));
            (Some(t), Some(safe_h))
        }
        None => (None, None),
    };

    let mut lines: Vec<String> = Vec::new();
    let mut current_chars = header.chars().count();
    let hint_line = proactive_hint.as_ref().map(|h| format!("- {h}"));
    let hint_reserved = hint_line
        .as_ref()
        .map(|l| l.chars().count() + 1)
        .unwrap_or(0);

    let try_push_item = |it: &LearningItemDto,
                         lines: &mut Vec<String>,
                         mounted: &mut Vec<LearningItemDto>,
                         current_chars: &mut usize|
     -> bool {
        let safe_title = neutralize_embedded_slash_commands(&redactor.redact(&it.title));
        let safe_body = neutralize_embedded_slash_commands(&redactor.redact(&it.content));
        let tag = match it.category {
            LearningCategory::PersonaStyle => "style",
            LearningCategory::ExpressionDefect => "intent",
            LearningCategory::DefectGuardrail => "guardrail",
            LearningCategory::PortableSkill => "skill",
            LearningCategory::ProjectRule => "project_rule",
            LearningCategory::ProjectSkill => "project_skill",
        };
        let line = format!("- [{tag}] {}: {}", safe_title.trim(), safe_body.trim());
        let add_chars = line.chars().count() + 1;
        if *current_chars + add_chars + hint_reserved > LEARNING_TURN1_MAX_PREAMBLE_CHARS {
            return false;
        }
        *current_chars += add_chars;
        lines.push(line);
        mounted.push(it.clone());
        true
    };

    // Pass 1: CoreTurn1 slots strictly enforcing 4 / 5 / 5 (total <= 14).
    for it in &eligible {
        if it.mount_tier != LearningMountTier::CoreTurn1 {
            continue;
        }
        if persona_used + expr_used + guardrail_used >= LEARNING_TURN1_MAX_TOTAL_SLOTS {
            break;
        }
        match it.category {
            LearningCategory::PersonaStyle if persona_used < LEARNING_TURN1_MAX_PERSONA_SLOTS => {
                if try_push_item(it, &mut lines, &mut mounted, &mut current_chars) {
                    persona_used += 1;
                }
            }
            LearningCategory::ExpressionDefect
                if expr_used < LEARNING_TURN1_MAX_EXPRESSION_SLOTS =>
            {
                if try_push_item(it, &mut lines, &mut mounted, &mut current_chars) {
                    expr_used += 1;
                }
            }
            LearningCategory::DefectGuardrail
                if guardrail_used < LEARNING_TURN1_MAX_GUARDRAIL_SLOTS =>
            {
                if try_push_item(it, &mut lines, &mut mounted, &mut current_chars) {
                    guardrail_used += 1;
                }
            }
            _ => {}
        }
    }

    // Pass 2: Domain-triggered & overflow items matching active task paths/domain within remaining char budget.
    for it in &eligible {
        if mounted.iter().any(|m| m.item_id == it.item_id) {
            continue;
        }
        if !matches!(
            it.mount_tier,
            LearningMountTier::DomainTriggered | LearningMountTier::CoreTurn1
        ) {
            continue;
        }
        if !item_matches_domain(it, active_rel_paths, user_prompt) {
            continue;
        }
        if try_push_item(it, &mut lines, &mut mounted, &mut current_chars) {
            domain_used += 1;
        }
    }

    if let Some(hl) = hint_line
        && current_chars + hl.chars().count() < LEARNING_TURN1_MAX_PREAMBLE_CHARS
    {
        lines.push(hl);
    }

    let preamble_text = if lines.is_empty() {
        String::new()
    } else {
        let mut assembled = String::with_capacity(current_chars + 16);
        assembled.push_str(header);
        for line in &lines {
            assembled.push('\n');
            assembled.push_str(line);
        }
        // Final defensive cap guarantee.
        truncate_chars(&assembled, LEARNING_TURN1_MAX_PREAMBLE_CHARS)
    };
    let total_chars = u32::try_from(preamble_text.chars().count()).unwrap_or(u32::MAX);

    Turn1MemoryBundleDto {
        mounted_items: mounted,
        persona_slots_used: u8::try_from(persona_used).unwrap_or(u8::MAX),
        expression_slots_used: u8::try_from(expr_used).unwrap_or(u8::MAX),
        guardrail_slots_used: u8::try_from(guardrail_used).unwrap_or(u8::MAX),
        domain_triggered_count: u8::try_from(domain_used).unwrap_or(u8::MAX),
        total_chars,
        proactive_trigger,
        proactive_hint,
        preamble_text,
    }
}

/// Validates a memory slug against strict `[a-z0-9-]` whitelist (`FD-8 §8.3` / `B-08`).
pub fn validate_learning_slug(slug: &str, host_id: Option<&str>) -> Result<(), AppError> {
    if slug.is_empty()
        || slug.len() > MAX_SLUG_LEN
        || slug.starts_with('-')
        || slug.ends_with('-')
        || !slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        ));
    }
    Ok(())
}

fn create_dir_0700(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

fn create_dir_all_0700(dir: &Path) -> std::io::Result<()> {
    let mut missing = Vec::new();
    let mut cur = dir;
    loop {
        match fs::symlink_metadata(cur) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                missing.push(cur.to_path_buf());
                match cur.parent() {
                    Some(p) if !p.as_os_str().is_empty() => cur = p,
                    _ => break,
                }
            }
            Err(e) => return Err(e),
        }
    }
    for segment in missing.into_iter().rev() {
        match create_dir_0700(&segment) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn inspect_or_create_non_symlink_dir(
    dir: &Path,
    canonical_root: &Path,
    create_dirs: bool,
    host_id: Option<&str>,
) -> Result<Option<PathBuf>, AppError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if !create_dirs {
                return Ok(None);
            }
            create_dir_0700(dir).map_err(|_| {
                AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                )
            })?;
        }
        Err(_) => {
            return Err(AppError::from_code(
                ErrorCode::LearningPathOutsideWhitelist,
                host_id.map(str::to_owned),
                None,
            ));
        }
    }
    let canon = fs::canonicalize(dir).map_err(|_| {
        AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        )
    })?;
    if !canon.starts_with(canonical_root) {
        return Err(AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        ));
    }
    Ok(Some(canon))
}

fn reject_if_symlink_or_non_file(path: &Path, host_id: Option<&str>) -> Result<(), AppError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        )),
    }
}

fn write_file_atomic_secure(path: &Path, content: &str, host_id: Option<&str>) -> Result<(), AppError> {
    reject_if_symlink_or_non_file(path, host_id)?;
    let parent = path.parent().ok_or_else(|| {
        AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        )
    })?;
    let tmp_name = format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("mem"),
        Uuid::now_v7()
    );
    let tmp_path = parent.join(tmp_name);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp_path).map_err(|e| {
        AppError::from_code(
            ErrorCode::DbWriteFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!("写入学习文件失败：{e}"))
    })?;
    if let Err(e) = f.write_all(content.as_bytes()).and_then(|_| f.sync_all()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::from_code(
            ErrorCode::DbWriteFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!("刷盘学习文件失败：{e}")));
    }
    drop(f);
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::from_code(
            ErrorCode::DbWriteFailed,
            host_id.map(str::to_owned),
            None,
        )
        .with_summary(format!("替换学习文件失败：{e}")));
    }
    Ok(())
}

/// Resolves and verifies the whitelisted destination path under `<home_dir>/.agents/{rules,skills}`
/// for a Global memory item (`FD-8 §8.3` / `B-08`). Rejects invalid slugs and symlink escapes
/// (including dangling symlinks) with `ErrorCode::LearningPathOutsideWhitelist`.
/// When `create_dirs` is `false`, performs strictly read-only inspection without creating any directory.
pub fn resolve_global_whitelist_target(
    home_dir: &Path,
    category: LearningCategory,
    slug: &str,
    create_dirs: bool,
    host_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    validate_learning_slug(slug, host_id)?;
    let fallback_rel = |base: &Path| match category {
        LearningCategory::PortableSkill => base.join(".agents").join("skills").join(slug).join("SKILL.md"),
        _ => base.join(".agents").join("rules").join(format!("{slug}.md")),
    };

    match fs::symlink_metadata(home_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !create_dirs {
                return Ok(fallback_rel(home_dir));
            }
            create_dir_all_0700(home_dir).map_err(|_| {
                AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                )
            })?;
        }
        Err(_) => {
            return Err(AppError::from_code(
                ErrorCode::LearningPathOutsideWhitelist,
                host_id.map(str::to_owned),
                None,
            ));
        }
    }

    let canon_home = fs::canonicalize(home_dir).map_err(|_| {
        AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        )
    })?;
    let agents_dir = canon_home.join(".agents");
    let Some(canon_agents) =
        inspect_or_create_non_symlink_dir(&agents_dir, &canon_home, create_dirs, host_id)?
    else {
        return Ok(fallback_rel(&canon_home));
    };

    match category {
        LearningCategory::PortableSkill => {
            let skills_dir = canon_agents.join("skills");
            let Some(canon_skills) =
                inspect_or_create_non_symlink_dir(&skills_dir, &canon_agents, create_dirs, host_id)?
            else {
                return Ok(skills_dir.join(slug).join("SKILL.md"));
            };
            let slug_dir = canon_skills.join(slug);
            let Some(canon_slug) =
                inspect_or_create_non_symlink_dir(&slug_dir, &canon_skills, create_dirs, host_id)?
            else {
                return Ok(slug_dir.join("SKILL.md"));
            };
            let target = canon_slug.join("SKILL.md");
            reject_if_symlink_or_non_file(&target, host_id)?;
            Ok(target)
        }
        _ => {
            let rules_dir = canon_agents.join("rules");
            let Some(canon_rules) =
                inspect_or_create_non_symlink_dir(&rules_dir, &canon_agents, create_dirs, host_id)?
            else {
                return Ok(rules_dir.join(format!("{slug}.md")));
            };
            let target = canon_rules.join(format!("{slug}.md"));
            reject_if_symlink_or_non_file(&target, host_id)?;
            Ok(target)
        }
    }
}

/// Syncs Global System 1 memory items into strictly whitelisted `<home_dir>/.agents/{rules,skills}` files (`FD-8 §8.3`).
pub fn sync_global_whitelist_files(
    home_dir: &Path,
    items: &[LearningItemDto],
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<Vec<PathBuf>, AppError> {
    let mut written = Vec::new();
    for item in items {
        if item.scope != LearningScope::Global || item.mount_tier == LearningMountTier::Archived {
            continue;
        }
        let target =
            resolve_global_whitelist_target(home_dir, item.category, &item.slug, true, host_id)?;
        let safe_title = neutralize_embedded_slash_commands(&redactor.redact(&item.title));
        let safe_content = neutralize_embedded_slash_commands(&redactor.redact(&item.content));
        let body = format!(
            "---\nname: {}\nrevision: {}\n---\n\n# {}\n\n{}\n",
            item.slug, item.current_revision, safe_title, safe_content
        );
        write_file_atomic_secure(&target, &body, host_id)?;
        written.push(target);
    }
    Ok(written)
}

/// Removes a whitelisted Global memory file safely (ignoring NotFound, rejecting symlink escapes).
pub fn remove_global_whitelist_file(
    home_dir: &Path,
    category: LearningCategory,
    slug: &str,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    let target = resolve_global_whitelist_target(home_dir, category, slug, false, host_id)?;
    match fs::symlink_metadata(&target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                ));
            }
            fs::remove_file(&target).map_err(|e| {
                AppError::from_code(ErrorCode::DbWriteFailed, host_id.map(str::to_owned), None)
                    .with_summary(format!("删除白名单学习文件失败：{e}"))
            })?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        )),
    }
}

/// Incrementally updates ONLY the `<!-- CC-AGENT-MANAGED:START --> ... <!-- CC-AGENT-MANAGED:END -->`
/// delimited block in existing project instruction files (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`),
/// preserving 100% of user-authored text and never scattering untracked `.agents/` files (`B-08` / `FD-8 §8.3`).
pub fn sync_managed_project_instructions(
    repo_root: &Path,
    project_id: &str,
    items: &[LearningItemDto],
    create_agents_md_if_missing: bool,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<Vec<PathBuf>, AppError> {
    let relevant: Vec<&LearningItemDto> = items
        .iter()
        .filter(|it| {
            it.mount_tier != LearningMountTier::Archived
                && it.scope == LearningScope::Project
                && it.project_id.as_deref() == Some(project_id)
        })
        .collect();

    let mut block = String::from(MANAGED_BLOCK_START);
    block.push_str("\n## CC-AGENT-RS Managed Self-Evolution Rules\n");
    if relevant.is_empty() {
        block.push_str("_No project-specific self-evolution rules active._\n");
    } else {
        for it in &relevant {
            let safe_title = neutralize_embedded_slash_commands(&redactor.redact(&it.title));
            let safe_content = neutralize_embedded_slash_commands(&redactor.redact(&it.content));
            block.push_str(&format!("- **{}**: {}\n", safe_title.trim(), safe_content.trim()));
        }
    }
    block.push_str(MANAGED_BLOCK_END);

    let canon_root = fs::canonicalize(repo_root).map_err(|_| {
        AppError::from_code(
            ErrorCode::LearningPathOutsideWhitelist,
            host_id.map(str::to_owned),
            None,
        )
    })?;

    let mut updated_paths = Vec::new();
    for filename in ["AGENTS.md", "CLAUDE.md", "GEMINI.md"] {
        let path = repo_root.join(filename);
        let exists = match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(AppError::from_code(
                        ErrorCode::LearningPathOutsideWhitelist,
                        host_id.map(str::to_owned),
                        None,
                    ));
                }
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => {
                return Err(AppError::from_code(
                    ErrorCode::DbWriteFailed,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary(format!("检查项目规则文件失败（已保护原始内容）：{e}")));
            }
        };
        if !(exists || (filename == "AGENTS.md" && create_agents_md_if_missing)) {
            continue;
        }
        let next_content = if exists {
            let canon_file = fs::canonicalize(&path).map_err(|_| {
                AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                )
            })?;
            if !canon_file.starts_with(&canon_root) {
                return Err(AppError::from_code(
                    ErrorCode::LearningPathOutsideWhitelist,
                    host_id.map(str::to_owned),
                    None,
                ));
            }
            let existing = fs::read_to_string(&path).map_err(|e| {
                AppError::from_code(
                    ErrorCode::DbWriteFailed,
                    host_id.map(str::to_owned),
                    None,
                )
                .with_summary(format!("读取项目规则文件失败（已保护原始内容）：{e}"))
            })?;
            splice_managed_block(&existing, &block)
        } else {
            format!("{block}\n")
        };
        write_file_atomic_secure(&path, &next_content, host_id)?;
        updated_paths.push(path);
    }

    Ok(updated_paths)
}

fn splice_managed_block(existing: &str, managed_block: &str) -> String {
    if let Some(start_idx) = existing.find(MANAGED_BLOCK_START)
        && let Some(rel_end) = existing[start_idx..].find(MANAGED_BLOCK_END)
    {
        let end_idx = start_idx + rel_end + MANAGED_BLOCK_END.len();
        let mut out = String::with_capacity(existing.len() + managed_block.len());
        out.push_str(&existing[..start_idx]);
        out.push_str(managed_block);
        out.push_str(&existing[end_idx..]);
        return out;
    }
    let mut out = existing.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(managed_block);
    out.push('\n');
    out
}

async fn prevalidate_global_whitelist_targets(
    home_dir: PathBuf,
    targets: Vec<(LearningCategory, String)>,
    host_id: String,
) -> Result<(), AppError> {
    if targets.is_empty() {
        return Ok(());
    }
    let err_host = host_id.clone();
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        for (cat, slug) in targets {
            let _ = resolve_global_whitelist_target(
                &home_dir,
                cat,
                &slug,
                false,
                Some(&host_id),
            )?;
        }
        Ok(())
    })
    .await
    .map_err(|e| {
        AppError::from_code(ErrorCode::InternalError, Some(err_host), None)
            .with_summary(format!("白名单路径校验任务中断：{e}"))
    })?
}

async fn sync_global_whitelist_files_async(
    home_dir: PathBuf,
    items: Vec<LearningItemDto>,
    host_id: String,
) -> Result<Vec<PathBuf>, AppError> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let err_host = host_id.clone();
    tokio::task::spawn_blocking(move || {
        let redactor = SecretRedactor::new();
        sync_global_whitelist_files(&home_dir, &items, &redactor, Some(&host_id))
    })
    .await
    .map_err(|e| {
        AppError::from_code(ErrorCode::InternalError, Some(err_host), None)
            .with_summary(format!("白名单学习文件同步任务中断：{e}"))
    })?
}

async fn remove_global_whitelist_file_async(
    home_dir: PathBuf,
    category: LearningCategory,
    slug: String,
    host_id: String,
) -> Result<(), AppError> {
    let err_host = host_id.clone();
    tokio::task::spawn_blocking(move || {
        remove_global_whitelist_file(&home_dir, category, &slug, Some(&host_id))
    })
    .await
    .map_err(|e| {
        AppError::from_code(ErrorCode::InternalError, Some(err_host), None)
            .with_summary(format!("白名单学习文件删除任务中断：{e}"))
    })?
}

/// Validates, sanitizes, pre-validates whitelist paths, persists an idempotent `UpsertLearningItem`
/// command, and syncs `~/.agents/{rules,skills}` for any Global or newly promoted Global item (`S-38`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_upsert_learning_item<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    learning_home_dir: &Path,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut input: LearningItemUpsertInput,
    ts_ms: i64,
) -> Result<UpsertLearningItemOutcome, AppError> {
    validate_learning_slug(&input.slug, Some(host_id))?;
    input.title = neutralize_embedded_slash_commands(&redactor.redact(input.title.trim()));
    input.content = neutralize_embedded_slash_commands(&redactor.redact(input.content.trim()));
    input.trigger_globs = input
        .trigger_globs
        .into_iter()
        .map(|g| neutralize_embedded_slash_commands(&redactor.redact(g.trim())))
        .filter(|g| !g.is_empty())
        .collect();
    if let Some(ref mut r) = input.reason {
        *r = neutralize_embedded_slash_commands(&redactor.redact(r.trim()));
    }
    if input.title.is_empty() || input.content.is_empty() {
        return Err(AppError::from_code(
            ErrorCode::InvalidHostSettings,
            Some(host_id.to_owned()),
            None,
        )
        .with_summary("记忆条目标题与内容不可为空"));
    }

    let cfg = store
        .get_self_evolution_config()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    // Pre-validate whitelist paths BEFORE committing SQLite writes so symlink escapes never
    // pollute `host.db` or consume `cmd_dedup_log` (`S-38 §三`).
    if cfg.auto_sync_global_whitelist {
        let all_items = store
            .list_learning_items(None, None)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        let norm_proj = match input.scope {
            LearningScope::Global => "",
            LearningScope::Project => input.project_id.as_deref().unwrap_or(""),
        };
        let mut candidate_items: Vec<(LearningScope, LearningCategory, String)> =
            vec![(input.scope, input.category, input.slug.clone())];
        for ex in &all_items {
            let by_id = input.item_id.as_deref() == Some(ex.item_id.as_str());
            let same_scope_proj = ex.scope == input.scope
                && ex.project_id.as_deref().unwrap_or("") == norm_proj;
            let by_slug = same_scope_proj && ex.slug == input.slug;
            let by_neighbor_cat = same_scope_proj && ex.category == input.category;
            if by_id || by_slug || by_neighbor_cat {
                candidate_items.push((ex.scope, ex.category, ex.slug.clone()));
            }
        }
        let mut targets: Vec<(LearningCategory, String)> = Vec::new();
        let mut push_target = |cat: LearningCategory, slug: String| {
            if !targets.iter().any(|(c, s)| *c == cat && *s == slug) {
                targets.push((cat, slug));
            }
        };
        for (cand_scope, cand_cat, cand_slug) in candidate_items {
            match cand_scope {
                LearningScope::Global => push_target(cand_cat, cand_slug),
                LearningScope::Project => {
                    let promo_cat = match cand_cat {
                        LearningCategory::ProjectSkill => LearningCategory::PortableSkill,
                        _ => LearningCategory::DefectGuardrail,
                    };
                    push_target(promo_cat, cand_slug.clone());
                    for g in &all_items {
                        if g.scope == LearningScope::Global && g.slug == cand_slug {
                            push_target(g.category, g.slug.clone());
                        }
                    }
                }
            }
        }
        prevalidate_global_whitelist_targets(
            learning_home_dir.to_path_buf(),
            targets,
            host_id.to_owned(),
        )
        .await?;
    }

    let outcome = store
        .upsert_learning_item_idempotent(cmd_id, client_pubkey, input, ts_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    if let UpsertLearningItemOutcome::Applied {
        ref item,
        ref promoted_global_item,
        ..
    } = outcome
        && cfg.auto_sync_global_whitelist
    {
        let mut to_sync = Vec::new();
        if item.scope == LearningScope::Global {
            to_sync.push((**item).clone());
        }
        if let Some(promo) = promoted_global_item {
            to_sync.push((**promo).clone());
        }
        if !to_sync.is_empty() {
            sync_global_whitelist_files_async(
                learning_home_dir.to_path_buf(),
                to_sync,
                host_id.to_owned(),
            )
            .await?;
        }
    }

    Ok(outcome)
}

/// Rolls back a System 1 memory item to a prior revision and refreshes Global whitelist files (`S-38`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_rollback_learning_revision<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    learning_home_dir: &Path,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    item_id: &str,
    target_revision_no: u32,
    reason: Option<String>,
    ts_ms: i64,
) -> Result<RollbackLearningRevisionOutcome, AppError> {
    let cfg = store
        .get_self_evolution_config()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    if cfg.auto_sync_global_whitelist {
        let existing_global = store
            .list_learning_items(Some(LearningScope::Global), None)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        if let Some(target_item) = existing_global.into_iter().find(|it| it.item_id == item_id) {
            prevalidate_global_whitelist_targets(
                learning_home_dir.to_path_buf(),
                vec![(target_item.category, target_item.slug)],
                host_id.to_owned(),
            )
            .await?;
        }
    }

    let clean_reason = reason.map(|r| neutralize_embedded_slash_commands(&redactor.redact(&r)));
    let outcome = store
        .rollback_learning_revision_idempotent(
            cmd_id,
            client_pubkey,
            item_id,
            target_revision_no,
            clean_reason,
            ts_ms,
        )
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    if let RollbackLearningRevisionOutcome::Applied { ref item, .. } = outcome
        && item.scope == LearningScope::Global
        && cfg.auto_sync_global_whitelist
    {
        sync_global_whitelist_files_async(
            learning_home_dir.to_path_buf(),
            vec![item.clone()],
            host_id.to_owned(),
        )
        .await?;
    }
    Ok(outcome)
}

/// Deletes a System 1 memory item after pre-validating its whitelisted path if Global (`S-38`).
pub async fn execute_delete_learning_item<S: HostStore>(
    store: &S,
    learning_home_dir: &Path,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    item_id: &str,
    ts_ms: i64,
) -> Result<DeleteLearningItemOutcome, AppError> {
    // Pre-validate whitelist path BEFORE mutating SQLite so symlink escapes abort cleanly with
    // zero DB pollution (`S-38 §三`).
    let existing_global = store
        .list_learning_items(Some(LearningScope::Global), None)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    if let Some(target_item) = existing_global.into_iter().find(|it| it.item_id == item_id) {
        prevalidate_global_whitelist_targets(
            learning_home_dir.to_path_buf(),
            vec![(target_item.category, target_item.slug)],
            host_id.to_owned(),
        )
        .await?;
    }

    let outcome = store
        .delete_learning_item_idempotent(cmd_id, client_pubkey, item_id, ts_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    if let DeleteLearningItemOutcome::Applied {
        scope: LearningScope::Global,
        category,
        ref slug,
        ..
    } = outcome
    {
        remove_global_whitelist_file_async(
            learning_home_dir.to_path_buf(),
            category,
            slug.clone(),
            host_id.to_owned(),
        )
        .await?;
    }
    Ok(outcome)
}

/// Validates, re-redacts, pre-validates whitelist paths, and merges an E2EE multi-host Global memory bundle (`S-38` / `FD-8 §8.1`).
#[allow(clippy::too_many_arguments)]
pub async fn execute_sync_global_memory_bundle<S: HostStore>(
    store: &S,
    redactor: &SecretRedactor,
    learning_home_dir: &Path,
    host_id: &str,
    cmd_id: Uuid,
    client_pubkey: &str,
    mut items: Vec<LearningItemDto>,
    ts_ms: i64,
) -> Result<SyncGlobalMemoryBundleOutcome, AppError> {
    for item in &mut items {
        if item.scope != LearningScope::Global {
            return Err(AppError::from_code(
                ErrorCode::LearningPathOutsideWhitelist,
                Some(host_id.to_owned()),
                None,
            )
            .with_summary("多宿主机同步包仅允许包含 Global 作用域记忆条目"));
        }
        validate_learning_slug(&item.slug, Some(host_id))?;
        item.title = neutralize_embedded_slash_commands(&redactor.redact(item.title.trim()));
        item.content = neutralize_embedded_slash_commands(&redactor.redact(item.content.trim()));
        item.trigger_globs = item
            .trigger_globs
            .iter()
            .map(|g| neutralize_embedded_slash_commands(&redactor.redact(g.trim())))
            .filter(|g| !g.is_empty())
            .collect();
    }

    let cfg = store
        .get_self_evolution_config()
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
    if cfg.auto_sync_global_whitelist && !items.is_empty() {
        let mut targets: Vec<(LearningCategory, String)> = Vec::new();
        let mut push_target = |cat: LearningCategory, slug: String| {
            if !targets.iter().any(|(c, s)| *c == cat && *s == slug) {
                targets.push((cat, slug));
            }
        };
        for it in &items {
            push_target(it.category, it.slug.clone());
        }
        let existing_global = store
            .list_learning_items(Some(LearningScope::Global), None)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        for ex in existing_global {
            if items.iter().any(|it| it.slug == ex.slug) {
                push_target(ex.category, ex.slug);
            }
        }
        prevalidate_global_whitelist_targets(
            learning_home_dir.to_path_buf(),
            targets,
            host_id.to_owned(),
        )
        .await?;
    }

    let outcome = store
        .sync_global_memory_bundle_idempotent(cmd_id, client_pubkey, items, ts_ms)
        .await
        .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

    if let SyncGlobalMemoryBundleOutcome::Applied {
        ref merged_items, ..
    } = outcome
        && cfg.auto_sync_global_whitelist
        && !merged_items.is_empty()
    {
        sync_global_whitelist_files_async(
            learning_home_dir.to_path_buf(),
            merged_items.clone(),
            host_id.to_owned(),
        )
        .await?;
    }
    Ok(outcome)
}
