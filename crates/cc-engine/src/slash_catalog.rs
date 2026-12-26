//! Two-level strictly scoped `/` slash command catalog (`S-12` / `S-16` / `S-21` / `S-23` / `S-42` & `FD-2` §2.4 / `CS-02`).
//!
//! - **Group 1 (`scope = "builtin"`)**: ONLY platform built-ins that are 100% closed-loop:
//!   `/doctor` (Host Doctor & Settings), `/new` (reset session thread in same Worktree),
//!   `/undo` (rollback last turn checkpoint & restore prompt, unlocked in `S-16`),
//!   `/handoff` (lossless cross-harness handoff & Safe-Point Switchback, unlocked in `S-21`),
//!   `/goal` (Goal Mode 2.0 ratchet contract & independent Verify Gate, unlocked in `S-23`), and
//!   `/feedback` (capture workflow feedback directly into System 2 `Findings Backlog`, unlocked in `S-42`).
//! - **Group 2 (`scope = "skill"` & `scope = "harness"`)**:
//!   - Workspace universal skills from `.agents/skills/*/SKILL.md` (`scope = "skill"`)
//!   - Active-Harness-ONLY commands (`scope = "harness"`):
//!     - `Claude` -> `.claude/commands/*.md`
//!     - `Codex` -> `.codex/commands/*.md`
//!     - `Agy` -> `.gemini/commands/*.md` & `.agy/commands/*.md`
//!     - `Droid` -> `.factory/commands/*.md` & `.droid/commands/*.md`
//!
//! Commands belonging to inactive harnesses are strictly excluded (`CS-02`).

use cc_crypto::SecretRedactor;
use cc_protocol::{HarnessKind, SlashCommandItem};
use std::collections::HashSet;
use std::path::Path;

/// Returns strictly scoped `/` slash commands for `worktree_root` and `active_harness`.
pub fn list_scoped_slash_commands(
    worktree_root: &Path,
    active_harness: HarnessKind,
    redactor: &SecretRedactor,
) -> Vec<SlashCommandItem> {
    let mut items = vec![
        SlashCommandItem {
            name: "/doctor".to_owned(),
            description: "打开宿主机环境体检与统一设置中心".to_owned(),
            scope: "builtin".to_owned(),
            template: None,
        },
        SlashCommandItem {
            name: "/new".to_owned(),
            description: "在当前隔离 Worktree 开启干净新会话（保留全部代码改动）".to_owned(),
            scope: "builtin".to_owned(),
            template: None,
        },
        SlashCommandItem {
            name: "/undo".to_owned(),
            description: "回滚最近一轮文件改动并原样退回指令草稿".to_owned(),
            scope: "builtin".to_owned(),
            template: None,
        },
        SlashCommandItem {
            name: "/handoff".to_owned(),
            description: "提取权威交接包并无损热切至其他执行器（保留全部代码与技能血统）"
                .to_owned(),
            scope: "builtin".to_owned(),
            template: None,
        },
        SlashCommandItem {
            name: "/goal".to_owned(),
            description: "挂载或管理 Goal 2.0 自主闭环棘轮契约（锁定 AC + 独立 Verify Gate）"
                .to_owned(),
            scope: "builtin".to_owned(),
            template: None,
        },
        SlashCommandItem {
            name: "/feedback".to_owned(),
            description: "将当前工作流缺陷或改进建议沉淀至项目自优化问题池（Findings Backlog）"
                .to_owned(),
            scope: "builtin".to_owned(),
            template: Some("/feedback ".to_owned()),
        },
    ];

    let mut seen_names: HashSet<String> = items.iter().map(|i| i.name.clone()).collect();

    // Group 2a: Universal repository skills in `.agents/skills/*/SKILL.md`
    let skills_root = worktree_root.join(".agents").join("skills");
    if skills_root.is_dir() {
        let mut skill_items = scan_skill_directory(&skills_root, "skill", redactor);
        skill_items.sort_by(|a, b| a.name.cmp(&b.name));
        for item in skill_items {
            if seen_names.insert(item.name.clone()) {
                items.push(item);
            }
        }
    }

    // Group 2b: Active-Harness-ONLY custom commands (`FD-2` §2.4 & `CS-02`)
    let harness_dirs: &[&[&str]] = match active_harness {
        HarnessKind::Claude => &[&[".claude", "commands"]],
        HarnessKind::Codex => &[&[".codex", "commands"]],
        HarnessKind::Agy => &[&[".gemini", "commands"], &[".agy", "commands"]],
        HarnessKind::Droid => &[&[".factory", "commands"], &[".droid", "commands"]],
    };

    let mut harness_items = Vec::new();
    for segments in harness_dirs {
        let mut dir = worktree_root.to_path_buf();
        for seg in *segments {
            dir.push(seg);
        }
        if dir.is_dir() {
            harness_items.extend(scan_markdown_commands(&dir, redactor));
        }
    }
    harness_items.sort_by(|a, b| a.name.cmp(&b.name));
    for item in harness_items {
        if seen_names.insert(item.name.clone()) {
            items.push(item);
        }
    }

    items
}

fn scan_skill_directory(
    dir: &Path,
    scope: &str,
    redactor: &SecretRedactor,
) -> Vec<SlashCommandItem> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let fallback_name = entry.file_name().to_string_lossy().trim().to_owned();
        if fallback_name.is_empty() {
            continue;
        }
        let content = std::fs::read_to_string(&skill_md).unwrap_or_default();
        let (parsed_name, parsed_desc) = parse_markdown_frontmatter(&content);
        let raw_name = parsed_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(fallback_name);
        let clean_slug = sanitize_command_slug(&raw_name);
        if clean_slug.is_empty() {
            continue;
        }
        let safe_slug = redactor.redact_cow(&clean_slug).into_owned();
        let desc = parsed_desc
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| format!("执行仓库技能 {safe_slug}"));
        let safe_desc = redactor.redact_cow(desc.trim()).into_owned();
        out.push(SlashCommandItem {
            name: format!("/{safe_slug}"),
            description: safe_desc,
            scope: scope.to_owned(),
            template: Some(format!("/{safe_slug} ")),
        });
    }
    out
}

fn scan_markdown_commands(dir: &Path, redactor: &SecretRedactor) -> Vec<SlashCommandItem> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_md = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        if !is_md {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let clean_slug = sanitize_command_slug(stem);
        if clean_slug.is_empty() {
            continue;
        }
        let safe_slug = redactor.redact_cow(&clean_slug).into_owned();
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        let (_fm_name, fm_desc) = parse_markdown_frontmatter(&content);
        let desc = fm_desc
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| format!("当前执行器专属命令 /{safe_slug}"));
        let safe_desc = redactor.redact_cow(desc.trim()).into_owned();
        out.push(SlashCommandItem {
            name: format!("/{safe_slug}"),
            description: safe_desc,
            scope: "harness".to_owned(),
            template: Some(format!("/{safe_slug} ")),
        });
    }
    out
}

fn sanitize_command_slug(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('/')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
        .collect()
}

fn parse_markdown_frontmatter(content: &str) -> (Option<String>, Option<String>) {
    let mut name: Option<String> = None;
    let mut description: Option<String> = None;

    let mut lines = content.lines();
    let has_frontmatter = match lines.next() {
        Some(first) if first.trim() == "---" => {
            for line in lines.by_ref() {
                let trimmed = line.trim();
                if trimmed == "---" {
                    break;
                }
                if let Some(rest) = trimmed.strip_prefix("name:") {
                    let val = rest.trim().trim_matches(['"', '\'']).to_owned();
                    if !val.is_empty() {
                        name = Some(val);
                    }
                } else if let Some(rest) = trimmed.strip_prefix("description:") {
                    let val = rest.trim().trim_matches(['"', '\'']).to_owned();
                    if !val.is_empty() {
                        description = Some(val);
                    }
                }
            }
            true
        }
        _ => false,
    };

    if description.is_none() {
        let body_iter: Box<dyn Iterator<Item = &str>> = if has_frontmatter {
            Box::new(lines)
        } else {
            Box::new(content.lines())
        };
        for line in body_iter {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed == "---" || trimmed.starts_with('#') {
                continue;
            }
            description = Some(trimmed.chars().take(120).collect());
            break;
        }
    }

    (name, description)
}
