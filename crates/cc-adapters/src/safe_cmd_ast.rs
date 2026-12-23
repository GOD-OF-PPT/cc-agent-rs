//! L3 Layer-1 `SafeCommandAstEvaluator` & 27 High-Risk Command Guard (`FD-3` §3.1–§3.2, `S-13`).
//!
//! Runs *after* Layer-0 `CommandSafetyGuard` when `PermissionLevel::Supervised` is active:
//! - Quote-aware POSIX lexer & compound command splitter (`&&`, `||`, `;`, `|`, `|&`, `&`, `\n`).
//! - Mandatory escalation (auto-allow = false, `session_trust_prefix = None`, `RiskLevel::High`) on:
//!   - Command substitution (`$(...)` or backticks, even inside double quotes `"..."`),
//!   - Process substitution (`<(...)` / `>(...)`),
//!   - Unclosed quotes (fail-closed),
//!   - Dynamic evaluation / subshell wrappers (`eval`, `exec`, `source`, `.`, `sh -c`, `bash -lc`,
//!     `zsh -c`, `cmd /c`, `pwsh -c`, `powershell -c`, `xargs`),
//!   - Write redirections (`>`, `>>`, `&>`, `1>`, `2>`, etc.) or `tee` targeting sensitive paths
//!     (`.env*`, `.git/**`, `.github/workflows/**`, `~/.ssh/**`, `~/.cc-agent-rs/**`) or paths
//!     outside the task worktree (except `/dev/null`),
//!   - `cwd` outside the task worktree,
//!   - Any of the 27 high-sensitivity command families (`FD-3` §3.2), with flag-spoofing defense
//!     (e.g. `git -C repo -c k=v push` still resolves to `git push`).
//! - Auto-allows ONLY when 100% of atomic subcommands match `project_safe_commands` or
//!   `session_trust_rules` AND `cwd` is strictly within `worktree_root`.

use cc_protocol::{RiskLevel, SessionTrustRule};
use std::path::{Component, Path, PathBuf};

/// Canonical rule kind stored in `SessionTrustRule.kind` for shell prefix trust.
pub const TRUST_KIND_SHELL_PREFIX: &str = "shell_prefix";

/// Canonical rule kind stored in `SessionTrustRule.kind` for worktree source file edits.
pub const TRUST_KIND_FILE_EDIT: &str = "file_edit_worktree";

/// Canonical pattern stored in `SessionTrustRule.pattern` for regular worktree file edits.
pub const TRUST_PATTERN_WORKTREE_EDIT: &str = "工作区常规源码文件";

/// Evaluation outcome of `SafeCommandAstEvaluator` for a shell command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstCommandVerdict {
    pub auto_allow: bool,
    pub risk: RiskLevel,
    /// Eligible normalized `program` / `program first_subcommand` trust prefix, or `None`
    /// when `本会话信任` MUST be hidden (high-risk family, dynamic syntax, sensitive path, etc.).
    pub session_trust_prefix: Option<String>,
    pub reason: String,
    pub atomic_prefixes: Vec<String>,
}

/// Evaluation outcome for `Edit` / `Write` / `MultiEdit` / `NotebookEdit` file-mutation tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstFileEditVerdict {
    pub auto_allow: bool,
    pub risk: RiskLevel,
    pub session_trust_prefix: Option<String>,
    pub reason: String,
}

/// 21 unconditional single-binary high-risk command families (`FD-3` §3.2).
/// Together with the 5 `git` destructive subcommand families (`git push`, `git reset`,
/// `git clean`, `git checkout --`, `git branch -D`) and dynamic wrappers (`eval`/`exec`),
/// this covers 100% of the 27 high-sensitivity command families.
const HIGH_RISK_BINARIES: &[&str] = &[
    "rm",
    "rmdir",
    "mv",
    "dd",
    "chmod",
    "chown",
    "sudo",
    "su",
    "curl",
    "wget",
    "ssh",
    "scp",
    "rsync",
    "nc",
    "ncat",
    "netcat",
    "docker",
    "kubectl",
    "kill",
    "pkill",
    "killall",
    "launchctl",
    "sc",
    "sc.exe",
    "reg",
    "reg.exe",
];

/// Dynamic evaluation / nested shell wrappers that MUST always escalate and forbid session trust.
const DYNAMIC_WRAPPERS: &[&str] = &[
    "eval",
    "exec",
    "source",
    ".",
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "cmd",
    "cmd.exe",
    "pwsh",
    "pwsh.exe",
    "powershell",
    "powershell.exe",
    "xargs",
];

/// Binaries whose trust prefix must include a subcommand rather than trusting the bare binary.
const SUBCOMMAND_REQUIRED_BINARIES: &[&str] = &[
    "git",
    "cargo",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "gh",
    "rustup",
    "go",
    "pip",
    "pip3",
    "uv",
    "poetry",
    "dotnet",
    "brew",
    "systemctl",
    "apt",
    "apt-get",
];

#[derive(Debug, Clone)]
struct ParsedToken {
    text: String,
    was_quoted: bool,
}

#[derive(Debug, Clone)]
struct ParsedSegment {
    tokens: Vec<ParsedToken>,
    write_redirects: Vec<String>,
}

/// Layer-1 AST evaluator for shell commands in `PermissionLevel::Supervised` mode (`FD-3` §3.1–§3.2).
pub struct SafeCommandAstEvaluator;

impl SafeCommandAstEvaluator {
    /// Evaluates a shell command string against `worktree_root`, `cwd`, project `safe_commands`,
    /// and task `session_trust_rules`.
    pub fn evaluate_shell_command(
        command: &str,
        worktree_root: &Path,
        cwd: &Path,
        project_safe_commands: &[String],
        session_trust_rules: &[SessionTrustRule],
    ) -> AstCommandVerdict {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return AstCommandVerdict {
                auto_allow: false,
                risk: RiskLevel::Medium,
                session_trust_prefix: None,
                reason: "空命令需要人工确认".to_owned(),
                atomic_prefixes: Vec::new(),
            };
        }

        // 1. `cwd` must stay strictly inside `worktree_root`.
        if !is_path_within_worktree(cwd, worktree_root) {
            return AstCommandVerdict {
                auto_allow: false,
                risk: RiskLevel::High,
                session_trust_prefix: None,
                reason: "命令执行目录位于当前 Task Worktree 外部，禁止自动放行与会话信任"
                    .to_owned(),
                atomic_prefixes: Vec::new(),
            };
        }

        // 2. Quote-aware lexical scan & compound splitter (`&&`, `||`, `;`, `|`, `&`, `\n`).
        let segments = match lex_and_split_segments(trimmed) {
            Ok(segs) if !segs.is_empty() => segs,
            Ok(_) => {
                return AstCommandVerdict {
                    auto_allow: false,
                    risk: RiskLevel::Medium,
                    session_trust_prefix: None,
                    reason: "未解析出可执行子命令，需人工审批".to_owned(),
                    atomic_prefixes: Vec::new(),
                };
            }
            Err(danger_reason) => {
                return AstCommandVerdict {
                    auto_allow: false,
                    risk: RiskLevel::High,
                    session_trust_prefix: None,
                    reason: danger_reason,
                    atomic_prefixes: Vec::new(),
                };
            }
        };

        let mut all_prefixes = Vec::with_capacity(segments.len());
        let mut unmatched_prefixes: Vec<String> = Vec::new();
        let mut any_high_risk = false;
        let mut any_trust_forbidden = false;
        let mut escalation_reasons: Vec<String> = Vec::new();

        for seg in &segments {
            // 2a. Check all explicit write redirections (`>`, `>>`, `&>`, `1>`, `2>`, ...)
            for target in &seg.write_redirects {
                if let Some(reason) = check_write_target_danger(target, cwd, worktree_root) {
                    any_high_risk = true;
                    any_trust_forbidden = true;
                    escalation_reasons.push(reason);
                }
            }

            if seg.tokens.is_empty() {
                any_trust_forbidden = true;
                escalation_reasons.push("检测到空管道/空重定向片段，需人工审批".to_owned());
                continue;
            }

            // 2b. Strip leading `KEY=VAL` assignments & safe transparent `env` wrapper.
            // `env -C/--chdir` or `env -S/--split-string` escalates fail-closed (`FD-3` §3.1).
            let effective_tokens = match strip_env_prefixes(&seg.tokens) {
                Ok(tokens) => tokens,
                Err(reason) => {
                    any_high_risk = true;
                    any_trust_forbidden = true;
                    escalation_reasons.push(reason);
                    continue;
                }
            };
            if effective_tokens.is_empty() {
                // Pure env assignment without command — cannot auto-allow or session-trust.
                any_trust_forbidden = true;
                escalation_reasons.push("纯环境变量赋值片段需人工确认".to_owned());
                continue;
            }

            let raw_prog = &effective_tokens[0].text;
            let prog = normalize_program_name(raw_prog);
            let args: Vec<&str> = effective_tokens[1..]
                .iter()
                .map(|t| t.text.as_str())
                .collect();

            // 2c. Inspect `tee` targets even when invoked inside a pipeline (e.g. `echo x | tee /etc/hosts`).
            if prog == "tee" {
                let tee_targets = extract_tee_targets(&args);
                if tee_targets.is_empty() {
                    any_trust_forbidden = true;
                }
                for target in tee_targets {
                    if let Some(reason) = check_write_target_danger(target, cwd, worktree_root) {
                        any_high_risk = true;
                        any_trust_forbidden = true;
                        escalation_reasons.push(reason);
                    }
                }
            }

            // 2d. Dynamic evaluation / nested shell wrapper check (`eval`, `exec`, `sh -c`, ...).
            if DYNAMIC_WRAPPERS.contains(&prog.as_str()) {
                any_high_risk = true;
                any_trust_forbidden = true;
                escalation_reasons.push(format!(
                    "检测到动态求值或嵌套 Shell 包装 `{prog}`，强制人工审批并禁止会话信任"
                ));
                all_prefixes.push(prog);
                continue;
            }

            // 2e. Flag-skipping `(program, first_subcommand)` extraction (anti-flag-spoofing).
            let first_subcmd = extract_first_subcommand(&prog, &args);
            let canonical_prefix = build_canonical_prefix(&prog, first_subcmd.as_deref());
            all_prefixes.push(canonical_prefix.clone());

            // 2f. Check 27 high-sensitivity command families (`FD-3` §3.2).
            if let Some(high_risk_label) = detect_high_risk_family(&prog, first_subcmd.as_deref(), &args) {
                any_high_risk = true;
                any_trust_forbidden = true;
                escalation_reasons.push(format!(
                    "命中高敏感命令族 `{high_risk_label}`，禁止自动放行与「本会话信任」"
                ));
                continue;
            }

            // 2g. Check if command arguments reference sensitive paths (`.env*`, `.git/**`,
            // `.github/workflows/**`, `~/.ssh/**`, `~/.cc-agent-rs/**`) or write outside worktree.
            if let Some(path_reason) = check_args_for_sensitive_paths(&prog, &args, cwd, worktree_root) {
                any_high_risk = true;
                any_trust_forbidden = true;
                escalation_reasons.push(path_reason);
                continue;
            }

            // 2h. Check whitelist (`project_safe_commands`) and task `session_trust_rules`.
            let matched = segment_matches_allowlist(
                &prog,
                first_subcmd.as_deref(),
                project_safe_commands,
                session_trust_rules,
            );
            if !matched {
                unmatched_prefixes.push(canonical_prefix);
            }
        }

        if !any_high_risk && !any_trust_forbidden && unmatched_prefixes.is_empty() && !all_prefixes.is_empty() {
            return AstCommandVerdict {
                auto_allow: true,
                risk: RiskLevel::Low,
                session_trust_prefix: None,
                reason: format!("全部原子子命令命中安全白名单或本会话信任：{}", all_prefixes.join(" ; ")),
                atomic_prefixes: all_prefixes,
            };
        }

        if any_high_risk || any_trust_forbidden {
            return AstCommandVerdict {
                auto_allow: false,
                risk: RiskLevel::High,
                session_trust_prefix: None,
                reason: if escalation_reasons.is_empty() {
                    "命令含高风险特征，禁止自动放行与会话信任".to_owned()
                } else {
                    escalation_reasons.join("；")
                },
                atomic_prefixes: all_prefixes,
            };
        }

        // Regular non-whitelisted command: offer `session_trust_prefix` ONLY if all unmatched
        // segments collapse to one clean eligible prefix (and no subcommand-required binary is bare).
        let unique_unmatched: Vec<String> = {
            let mut v = unmatched_prefixes;
            v.sort();
            v.dedup();
            v
        };
        let offered_prefix = if unique_unmatched.len() == 1 {
            let candidate = &unique_unmatched[0];
            if is_eligible_trust_prefix(candidate) {
                Some(candidate.clone())
            } else {
                None
            }
        } else {
            None
        };

        AstCommandVerdict {
            auto_allow: false,
            risk: RiskLevel::Medium,
            session_trust_prefix: offered_prefix,
            reason: format!(
                "子命令 `{}` 不在项目白名单中，需要人工确认",
                unique_unmatched.join("`, `")
            ),
            atomic_prefixes: all_prefixes,
        }
    }

    /// Evaluates file-mutation tools (`Edit`, `Write`, `MultiEdit`, `NotebookEdit`) (`FD-3` §3.2).
    /// Sensitive paths (`.env*`, `.git/**`, `.github/workflows/**`, `~/.ssh/**`, `~/.cc-agent-rs/**`,
    /// or outside `worktree_root`) NEVER inherit session trust and NEVER show `本会话信任`.
    pub fn evaluate_file_edit_trust(
        target_path: &str,
        worktree_root: &Path,
        session_trust_rules: &[SessionTrustRule],
    ) -> AstFileEditVerdict {
        let trimmed = target_path.trim();
        if trimmed.is_empty() {
            return AstFileEditVerdict {
                auto_allow: false,
                risk: RiskLevel::High,
                session_trust_prefix: None,
                reason: "目标文件路径为空，禁止自动放行与会话信任".to_owned(),
            };
        }

        if let Some(reason) = check_sensitive_or_outside_path(trimmed, worktree_root, worktree_root) {
            return AstFileEditVerdict {
                auto_allow: false,
                risk: RiskLevel::High,
                session_trust_prefix: None,
                reason,
            };
        }

        let trusted = session_trust_rules.iter().any(|r| {
            r.kind == TRUST_KIND_FILE_EDIT
                && (r.pattern == TRUST_PATTERN_WORKTREE_EDIT || r.pattern == "worktree_file_edit")
        });
        if trusted {
            return AstFileEditVerdict {
                auto_allow: true,
                risk: RiskLevel::Low,
                session_trust_prefix: Some(TRUST_PATTERN_WORKTREE_EDIT.to_owned()),
                reason: "已命中本会话工作区源码修改信任规则".to_owned(),
            };
        }

        AstFileEditVerdict {
            auto_allow: false,
            risk: RiskLevel::Medium,
            session_trust_prefix: Some(TRUST_PATTERN_WORKTREE_EDIT.to_owned()),
            reason: "常规工作区文件修改，需要人工确认".to_owned(),
        }
    }

    /// Server-side authoritative verification when a client clicks `AllowSession` (`本会话信任`).
    /// NEVER trusts a client-supplied `trust_prefix` without re-evaluating the tool + effective input
    /// against the project's `safe_commands` and existing task `session_trust_rules` (`FD-3` §3.2).
    pub fn derive_server_trust_rule(
        tool_name: &str,
        effective_input_json: &str,
        worktree_root: &Path,
        project_safe_commands: &[String],
        session_trust_rules: &[SessionTrustRule],
    ) -> Option<(String, String)> {
        #[derive(serde::Deserialize)]
        struct TypedToolInput {
            #[serde(default)]
            command: Option<String>,
            #[serde(default)]
            cmd: Option<String>,
            #[serde(default)]
            cwd: Option<String>,
            #[serde(default)]
            file_path: Option<String>,
            #[serde(default)]
            path: Option<String>,
            #[serde(default)]
            notebook_path: Option<String>,
            #[serde(default)]
            paths: Vec<String>,
        }

        let lower_tool = tool_name.trim().to_ascii_lowercase();
        let parsed: TypedToolInput = serde_json::from_str(effective_input_json).ok()?;

        if matches!(
            lower_tool.as_str(),
            "bash" | "shell" | "sh" | "execute_command" | "run_command" | "terminal"
        ) {
            let cmd = parsed.command.or(parsed.cmd)?;
            let cwd = parsed
                .cwd
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(Path::new)
                .unwrap_or(worktree_root);
            let verdict = Self::evaluate_shell_command(
                &cmd,
                worktree_root,
                cwd,
                project_safe_commands,
                session_trust_rules,
            );
            return verdict
                .session_trust_prefix
                .map(|prefix| (TRUST_KIND_SHELL_PREFIX.to_owned(), prefix));
        }

        if matches!(
            lower_tool.as_str(),
            "edit"
                | "write"
                | "multiedit"
                | "notebookedit"
                | "str_replace"
                | "create_file"
                | "fileedit"
                | "file_edit"
                | "apply_patch"
        ) {
            let mut candidate_paths: Vec<String> = Vec::new();
            if let Some(single) = parsed
                .file_path
                .or(parsed.path)
                .or(parsed.notebook_path)
            {
                candidate_paths.push(single);
            }
            candidate_paths.extend(parsed.paths);
            if candidate_paths.is_empty() {
                return None;
            }
            let mut derived_pattern: Option<String> = None;
            for target_path in &candidate_paths {
                let verdict = Self::evaluate_file_edit_trust(
                    target_path,
                    worktree_root,
                    session_trust_rules,
                );
                match verdict.session_trust_prefix {
                    Some(pattern) => {
                        if derived_pattern.is_none() {
                            derived_pattern = Some(pattern);
                        }
                    }
                    None => return None,
                }
            }
            return derived_pattern.map(|pattern| (TRUST_KIND_FILE_EDIT.to_owned(), pattern));
        }

        None
    }
}

/// Quote-aware POSIX lexer splitting on `&&`, `||`, `;`, `|`, `|&`, `&`, `\n` while rejecting
/// command substitution (`$(...)` / backticks), process substitution (`<(...)` / `>(...)`),
/// and unclosed quotes.
fn lex_and_split_segments(input: &str) -> Result<Vec<ParsedSegment>, String> {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0usize;

    let mut segments: Vec<ParsedSegment> = Vec::new();
    let mut cur_tokens: Vec<ParsedToken> = Vec::new();
    let mut cur_redirects: Vec<String> = Vec::new();

    let mut cur_word = String::new();
    let mut cur_has_word = false;
    let mut cur_was_quoted = false;
    let mut pending_write_redirect = false;

    let mut in_single = false;
    let mut in_double = false;

    let flush_word = |cur_word: &mut String,
                      cur_has_word: &mut bool,
                      cur_was_quoted: &mut bool,
                      pending_write_redirect: &mut bool,
                      cur_tokens: &mut Vec<ParsedToken>,
                      cur_redirects: &mut Vec<String>| {
        if *cur_has_word {
            let text = std::mem::take(cur_word);
            let quoted = *cur_was_quoted;
            *cur_has_word = false;
            *cur_was_quoted = false;
            if *pending_write_redirect {
                *pending_write_redirect = false;
                cur_redirects.push(text);
            } else {
                cur_tokens.push(ParsedToken {
                    text,
                    was_quoted: quoted,
                });
            }
        }
    };

    while i < len {
        let ch = chars[i];

        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur_word.push(ch);
            }
            cur_has_word = true;
            i += 1;
            continue;
        }

        if in_double {
            if ch == '\\' && i + 1 < len {
                let next = chars[i + 1];
                cur_word.push(next);
                cur_has_word = true;
                i += 2;
                continue;
            }
            // POSIX: `$(...)` and backticks expand EVEN inside double quotes!
            if ch == '$' && i + 1 < len && chars[i + 1] == '(' {
                return Err("检测到命令替换 `$(...)`，禁止自动放行与会话信任".to_owned());
            }
            if ch == '`' {
                return Err("检测到反引号命令替换 `` `...` ``，禁止自动放行与会话信任".to_owned());
            }
            if ch == '"' {
                in_double = false;
            } else {
                cur_word.push(ch);
            }
            cur_has_word = true;
            i += 1;
            continue;
        }

        // Unquoted context:
        if ch == '\\' && i + 1 < len {
            let next = chars[i + 1];
            if next == '\n' {
                // Line continuation
                i += 2;
                continue;
            }
            cur_word.push(next);
            cur_has_word = true;
            i += 2;
            continue;
        }

        if ch == '\'' {
            in_single = true;
            cur_has_word = true;
            cur_was_quoted = true;
            i += 1;
            continue;
        }

        if ch == '"' {
            in_double = true;
            cur_has_word = true;
            cur_was_quoted = true;
            i += 1;
            continue;
        }

        if ch == '$' && i + 1 < len && chars[i + 1] == '(' {
            return Err("检测到命令替换 `$(...)`，禁止自动放行与会话信任".to_owned());
        }
        if ch == '`' {
            return Err("检测到反引号命令替换 `` `...` ``，禁止自动放行与会话信任".to_owned());
        }
        if (ch == '<' || ch == '>') && i + 1 < len && chars[i + 1] == '(' {
            return Err("检测到进程替换 `<(...)` / `>(...)`，禁止自动放行与会话信任".to_owned());
        }

        // Shell comments starting at word boundary (`#` to end of line)
        if ch == '#' && !cur_has_word {
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        // Whitespace
        if ch == ' ' || ch == '\t' || ch == '\r' {
            flush_word(
                &mut cur_word,
                &mut cur_has_word,
                &mut cur_was_quoted,
                &mut pending_write_redirect,
                &mut cur_tokens,
                &mut cur_redirects,
            );
            i += 1;
            continue;
        }

        // Write redirection operators: `>`, `>>`, `>|`, `<>`, `&>`, `&>>`, `1>`, `2>`, `1>>`, `2>>`
        // Check `&>` / `&>>` BEFORE `&` separator!
        if ch == '&' && i + 1 < len && chars[i + 1] == '>' {
            flush_word(
                &mut cur_word,
                &mut cur_has_word,
                &mut cur_was_quoted,
                &mut pending_write_redirect,
                &mut cur_tokens,
                &mut cur_redirects,
            );
            i += 2;
            if i < len && chars[i] == '>' {
                i += 1;
            }
            pending_write_redirect = true;
            continue;
        }

        // Handle fd-prefixed write redirect like `1>file`, `2>>file`, `2>&1`
        if ch == '>' {
            // Check whether current word is purely a single-digit fd (`0`..`9`)
            let is_fd_prefix = cur_has_word
                && !cur_was_quoted
                && cur_word.len() == 1
                && cur_word.chars().all(|c| c.is_ascii_digit());
            if is_fd_prefix {
                cur_word.clear();
                cur_has_word = false;
            } else {
                flush_word(
                    &mut cur_word,
                    &mut cur_has_word,
                    &mut cur_was_quoted,
                    &mut pending_write_redirect,
                    &mut cur_tokens,
                    &mut cur_redirects,
                );
            }
            i += 1;
            if i < len && (chars[i] == '>' || chars[i] == '|') {
                i += 1;
            }
            // Fd duplication like `2>&1`, `>&2`, or `2>&-` does NOT write to a filesystem path,
            // whereas bash/zsh `>& file` / `>&file` redirects stdout+stderr to `file` (`FD-3` §3.1).
            if i < len && chars[i] == '&' {
                let after_amp = i + 1;
                let mut scan = after_amp;
                if scan < len && chars[scan] == '-' {
                    scan += 1;
                } else {
                    while scan < len && chars[scan].is_ascii_digit() {
                        scan += 1;
                    }
                }
                let is_pure_fd_dup = scan > after_amp
                    && (scan == len
                        || chars[scan].is_whitespace()
                        || matches!(
                            chars[scan],
                            '&' | '|' | ';' | '<' | '>' | '(' | ')' | '\n'
                        ));
                if is_pure_fd_dup {
                    i = scan;
                    continue;
                }
                // `>& file` or `>&file` — treat following word as a filesystem write target
                i = after_amp;
                pending_write_redirect = true;
                continue;
            }
            pending_write_redirect = true;
            continue;
        }

        // Read/write `<>` redirection
        if ch == '<' && i + 1 < len && chars[i + 1] == '>' {
            flush_word(
                &mut cur_word,
                &mut cur_has_word,
                &mut cur_was_quoted,
                &mut pending_write_redirect,
                &mut cur_tokens,
                &mut cur_redirects,
            );
            i += 2;
            pending_write_redirect = true;
            continue;
        }

        // Compound command separators: `&&`, `||`, `|&`, `|`, `;`, `&`, `\n`
        if ch == ';' || ch == '\n' || ch == '|' || ch == '&' {
            flush_word(
                &mut cur_word,
                &mut cur_has_word,
                &mut cur_was_quoted,
                &mut pending_write_redirect,
                &mut cur_tokens,
                &mut cur_redirects,
            );
            if pending_write_redirect {
                return Err("检测到不完整的输出重定向语法，禁止自动放行".to_owned());
            }
            if !cur_tokens.is_empty() || !cur_redirects.is_empty() {
                segments.push(ParsedSegment {
                    tokens: std::mem::take(&mut cur_tokens),
                    write_redirects: std::mem::take(&mut cur_redirects),
                });
            }
            let is_two_char_op = (ch == '&' && i + 1 < len && chars[i + 1] == '&')
                || (ch == '|' && i + 1 < len && (chars[i + 1] == '|' || chars[i + 1] == '&'));
            if is_two_char_op {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        // Standalone subshell parentheses `( ... )` escalate fail-closed
        if ch == '(' || ch == ')' {
            return Err("检测到子 Shell 分组语法 `(...)`，禁止自动放行与会话信任".to_owned());
        }

        cur_word.push(ch);
        cur_has_word = true;
        i += 1;
    }

    if in_single || in_double {
        return Err("检测到未闭合的引号语法，按安全策略升级人工审批".to_owned());
    }

    flush_word(
        &mut cur_word,
        &mut cur_has_word,
        &mut cur_was_quoted,
        &mut pending_write_redirect,
        &mut cur_tokens,
        &mut cur_redirects,
    );
    if pending_write_redirect {
        return Err("检测到缺少目标路径的输出重定向，禁止自动放行".to_owned());
    }
    if !cur_tokens.is_empty() || !cur_redirects.is_empty() {
        segments.push(ParsedSegment {
            tokens: cur_tokens,
            write_redirects: cur_redirects,
        });
    }

    Ok(segments)
}

fn strip_env_prefixes(tokens: &[ParsedToken]) -> Result<&[ParsedToken], String> {
    let mut idx = 0;
    while idx < tokens.len() {
        let t = &tokens[idx];
        if !t.was_quoted && is_env_assignment(&t.text) {
            idx += 1;
            continue;
        }
        let norm = normalize_program_name(&t.text);
        if norm == "env" {
            idx += 1;
            while idx < tokens.len() {
                let next = &tokens[idx].text;
                if next == "--" {
                    idx += 1;
                    break;
                }
                // `env -C <dir>` / `--chdir` / `-S` / `--split-string` can escape worktree `cwd`
                // or inject nested command strings; fail-closed (`FD-3` §3.1).
                let is_dangerous_env_flag = next == "-C"
                    || next == "--chdir"
                    || next.starts_with("--chdir=")
                    || next == "-S"
                    || next == "--split-string"
                    || next.starts_with("--split-string=")
                    || (next.starts_with('-')
                        && !next.starts_with("--")
                        && next[1..].chars().any(|c| c == 'C' || c == 'S'));
                if is_dangerous_env_flag {
                    return Err(
                        "检测到 `env` 切换工作目录或拆分执行参数（-C/--chdir/-S），强制人工审批并禁止会话信任"
                            .to_owned(),
                    );
                }
                if next == "-u" || next == "--unset" {
                    idx = (idx + 2).min(tokens.len());
                } else if next == "-i"
                    || next == "--ignore-environment"
                    || next == "-0"
                    || next == "--null"
                    || next.starts_with("--unset=")
                    || is_env_assignment(next)
                {
                    idx += 1;
                } else if next.starts_with('-') {
                    return Err(
                        "检测到未知 `env` 控制参数，按安全策略强制人工审批并禁止会话信任"
                            .to_owned(),
                    );
                } else {
                    break;
                }
            }
            continue;
        }
        if matches!(norm.as_str(), "command" | "nohup" | "time") {
            idx += 1;
            while idx < tokens.len() && tokens[idx].text.starts_with('-') {
                idx += 1;
            }
            continue;
        }
        break;
    }
    Ok(&tokens[idx..])
}

fn is_env_assignment(word: &str) -> bool {
    let Some((key, _val)) = word.split_once('=') else {
        return false;
    };
    !key.is_empty()
        && key
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn normalize_program_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    base.to_ascii_lowercase()
}

/// Extracts the first positional subcommand while skipping leading flags AND known
/// flag-value pairs (`git -C /repo -c k=v push` -> `Some("push")`, `cargo +nightly nextest` -> `Some("nextest")`).
fn extract_first_subcommand(prog: &str, args: &[&str]) -> Option<String> {
    let mut idx = 0usize;
    while idx < args.len() {
        let arg = args[idx];
        if arg == "--" {
            return None;
        }
        // Cargo toolchain selector `+nightly` / `+stable`
        if prog == "cargo" && arg.starts_with('+') {
            idx += 1;
            continue;
        }
        if arg.starts_with('-') {
            if flag_takes_separate_value(prog, arg) {
                idx = (idx + 2).min(args.len());
            } else {
                idx += 1;
            }
            continue;
        }
        // Found first positional token!
        return Some(arg.to_owned());
    }
    None
}

fn flag_takes_separate_value(prog: &str, flag: &str) -> bool {
    if flag.contains('=') {
        return false;
    }
    match prog {
        "git" => matches!(
            flag,
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--config-env"
                | "--exec-path"
        ),
        "cargo" => matches!(
            flag,
            "--manifest-path" | "--config" | "--color" | "-Z" | "-C" | "--target-dir"
        ),
        "npm" | "pnpm" | "yarn" | "bun" => {
            matches!(flag, "-C" | "--dir" | "--prefix" | "--filter" | "--cwd")
        }
        _ => matches!(flag, "-C" | "--dir" | "--cwd" | "--config" | "-f"),
    }
}

fn build_canonical_prefix(prog: &str, first_subcmd: Option<&str>) -> String {
    if let Some(sub) = first_subcmd
        && is_clean_subcommand_token(sub)
    {
        return format!("{prog} {sub}");
    }
    prog.to_owned()
}

fn is_clean_subcommand_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 48
        && !token.starts_with('-')
        && !token.starts_with('.')
        && !token.contains('/')
        && !token.contains('\\')
        && !token.contains('=')
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
}

fn is_eligible_trust_prefix(prefix: &str) -> bool {
    let parts: Vec<&str> = prefix.split_whitespace().collect();
    if parts.is_empty() || parts.len() > 2 {
        return false;
    }
    let prog = parts[0];
    if HIGH_RISK_BINARIES.contains(&prog) || DYNAMIC_WRAPPERS.contains(&prog) {
        return false;
    }
    if parts.len() == 1 && SUBCOMMAND_REQUIRED_BINARIES.contains(&prog) {
        return false;
    }
    if prog == "git"
        && parts.len() == 2
        && matches!(parts[1], "push" | "reset" | "clean" | "checkout" | "branch")
    {
        return false;
    }
    true
}

/// Checks all 27 high-sensitivity command families (`FD-3` §3.2).
fn detect_high_risk_family(
    prog: &str,
    first_subcmd: Option<&str>,
    args: &[&str],
) -> Option<&'static str> {
    if HIGH_RISK_BINARIES.contains(&prog) {
        // Return static label matching canonical family name
        return HIGH_RISK_BINARIES.iter().copied().find(|&b| b == prog);
    }

    if prog == "git" {
        let sub = first_subcmd.unwrap_or("").to_ascii_lowercase();
        match sub.as_str() {
            "push" => return Some("git push"),
            "reset" => return Some("git reset"),
            "clean" => return Some("git clean"),
            "checkout" => {
                // `git checkout -- <path>` or `git checkout -f` / `--force`
                if args
                    .iter()
                    .any(|&a| a == "--" || a == "-f" || a == "--force")
                {
                    return Some("git checkout --");
                }
            }
            "branch" => {
                // `git branch -D <name>` or `git branch -df` / `--delete --force`
                let has_big_d = args.iter().any(|&a| {
                    a == "-D" || (a.starts_with('-') && !a.starts_with("--") && a.contains('D'))
                });
                let has_delete_force = args.iter().any(|&a| a == "-d" || a == "--delete")
                    && args.iter().any(|&a| a == "-f" || a == "--force");
                if has_big_d || has_delete_force {
                    return Some("git branch -D");
                }
            }
            _ => {}
        }
    }

    None
}

fn extract_tee_targets<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut after_double_dash = false;
    for &arg in args {
        if !after_double_dash && arg == "--" {
            after_double_dash = true;
            continue;
        }
        if !after_double_dash && arg.starts_with('-') {
            continue;
        }
        out.push(arg);
    }
    out
}

fn check_write_target_danger(target: &str, cwd: &Path, worktree_root: &Path) -> Option<String> {
    let trimmed = target.trim();
    if trimmed == "/dev/null" || trimmed.eq_ignore_ascii_case("NUL") {
        return None;
    }
    check_sensitive_or_outside_path(trimmed, cwd, worktree_root)
}

fn check_args_for_sensitive_paths(
    prog: &str,
    args: &[&str],
    cwd: &Path,
    worktree_root: &Path,
) -> Option<String> {
    // Check explicit sensitive path patterns in any command argument (e.g. `sed -i ... .env`,
    // `cp foo .github/workflows/ci.yml`, `cat ~/.ssh/id_rsa`, `touch ~/.cc-agent-rs/x`).
    // For absolute paths inside `worktree_root` (e.g. worktrees hosted under `~/.cc-agent-rs/worktrees/...`),
    // inspect only the worktree-relative suffix so normal worktree args never false-positive!
    for &arg in args {
        if arg.starts_with('-') {
            continue;
        }
        if let Some(sensitive_label) = match_sensitive_arg_path(arg, worktree_root) {
            return Some(format!(
                "命令 `{prog}` 涉及敏感路径 `{sensitive_label}`，禁止自动放行与会话信任"
            ));
        }
        // Check if write-capable utilities target sensitive paths (including cwd-relative) or paths outside worktree
        if matches!(
            prog,
            "cp" | "ln" | "touch" | "mkdir" | "truncate" | "sed" | "perl" | "python" | "python3" | "node" | "install" | "patch" | "tar" | "unzip"
        ) {
            if let Some(reason) = check_resolved_sensitive_path(arg, cwd, worktree_root) {
                return Some(reason);
            }
            if looks_like_filesystem_path(arg)
                && !is_resolved_target_within_worktree(arg, cwd, worktree_root)
            {
                return Some(format!(
                    "命令 `{prog}` 操作目标位于当前 Task Worktree 外部，禁止自动放行与会话信任"
                ));
            }
        }
    }
    None
}

fn match_sensitive_arg_path(arg: &str, worktree_root: &Path) -> Option<&'static str> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('~') || trimmed.starts_with("$HOME") || trimmed.starts_with("${HOME}") {
        return matches_sensitive_path_pattern(trimmed);
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        let norm_root = canonical_or_lexical(worktree_root);
        let norm_cand = canonical_or_lexical(path);
        if let Ok(rel) = norm_cand.strip_prefix(&norm_root) {
            return matches_sensitive_path_pattern(&rel.to_string_lossy());
        }
        return matches_sensitive_path_pattern(&norm_cand.to_string_lossy());
    }
    matches_sensitive_path_pattern(trimmed)
}

fn looks_like_filesystem_path(arg: &str) -> bool {
    arg.starts_with('/')
        || arg.starts_with("~/")
        || arg.starts_with("..")
        || arg.contains("/../")
        || arg.starts_with("$HOME")
        || arg.starts_with("${HOME}")
}

fn check_sensitive_or_outside_path(
    raw_path: &str,
    cwd: &Path,
    worktree_root: &Path,
) -> Option<String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Some("目标路径为空，禁止自动放行与「本会话信任」".to_owned());
    }
    if trimmed.starts_with('~') || trimmed.starts_with("$HOME") || trimmed.starts_with("${HOME}") {
        if let Some(label) = matches_sensitive_path_pattern(trimmed) {
            return Some(format!(
                "目标路径命中敏感保护区域 `{label}`，禁止自动放行与「本会话信任」"
            ));
        }
        return Some("目标路径位于当前 Task Worktree 外部，禁止自动放行与「本会话信任」".to_owned());
    }

    let candidate = Path::new(trimmed);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        cwd.join(candidate)
    };
    let norm_root = canonical_or_lexical(worktree_root);
    let norm_cand = canonical_or_lexical(&joined);
    if let Ok(rel) = norm_cand.strip_prefix(&norm_root) {
        if let Some(label) = matches_sensitive_path_pattern(&rel.to_string_lossy()) {
            return Some(format!(
                "目标路径命中敏感保护区域 `{label}`，禁止自动放行与「本会话信任」"
            ));
        }
        return None;
    }

    if let Some(label) = matches_sensitive_path_pattern(trimmed)
        .or_else(|| matches_sensitive_path_pattern(&norm_cand.to_string_lossy()))
    {
        return Some(format!(
            "目标路径命中敏感保护区域 `{label}`，禁止自动放行与「本会话信任」"
        ));
    }
    Some("目标路径位于当前 Task Worktree 外部，禁止自动放行与「本会话信任」".to_owned())
}

/// Checks normalized `cwd.join(raw_path)` relative to `worktree_root` (when inside worktree) or
/// globally (when outside worktree) so `cwd`-relative targets like `echo x > ci.yml` inside
/// `<wt>/.github/workflows` cannot bypass sensitive-path protection, while normal files in a
/// worktree hosted under `~/.cc-agent-rs/worktrees/<id>` never trigger false positives.
fn check_resolved_sensitive_path(
    raw_path: &str,
    cwd: &Path,
    worktree_root: &Path,
) -> Option<String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('~')
        || trimmed.starts_with("$HOME")
        || trimmed.starts_with("${HOME}")
    {
        return None;
    }
    let candidate = Path::new(trimmed);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        cwd.join(candidate)
    };
    let norm_root = canonical_or_lexical(worktree_root);
    let norm_cand = canonical_or_lexical(&joined);
    if let Ok(rel) = norm_cand.strip_prefix(&norm_root) {
        if let Some(label) = matches_sensitive_path_pattern(&rel.to_string_lossy()) {
            return Some(format!(
                "目标路径命中敏感保护区域 `{label}`，禁止自动放行与「本会话信任」"
            ));
        }
    } else if let Some(label) = matches_sensitive_path_pattern(&norm_cand.to_string_lossy()) {
        return Some(format!(
            "目标路径命中敏感保护区域 `{label}`，禁止自动放行与「本会话信任」"
        ));
    }
    None
}

/// Checks `.env*`, `.git/**`, `.github/workflows/**`, `~/.ssh/**`, and `~/.cc-agent-rs/**`
/// after lexical `.`/`..` normalization and ASCII case-folding (`FD-3` §3.1-§3.2).
fn matches_sensitive_path_pattern(raw_path: &str) -> Option<&'static str> {
    let normalized = raw_path.trim().replace('\\', "/");
    if normalized.is_empty() {
        return None;
    }

    let mut parts: Vec<String> = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(last) = parts.last()
                && last != ".."
                && last != "~"
                && last != "$home"
                && last != "${home}"
            {
                parts.pop();
            } else {
                parts.push("..".to_owned());
            }
            continue;
        }
        parts.push(seg.to_ascii_lowercase());
    }

    if parts.is_empty() {
        return None;
    }

    // `~/.ssh/**` or any `/.ssh/**`
    if parts.iter().any(|p| p == ".ssh") {
        return Some("~/.ssh/**");
    }

    // `~/.cc-agent-rs/**` or any `/.cc-agent-rs/**`
    if parts.iter().any(|p| p == ".cc-agent-rs") {
        return Some("~/.cc-agent-rs/**");
    }

    // `.git` or `.git/**`
    if parts.iter().any(|p| p == ".git") {
        return Some(".git/**");
    }

    // `.github/workflows/**`
    for win in parts.windows(2) {
        if win[0] == ".github" && win[1] == "workflows" {
            return Some(".github/workflows/**");
        }
    }

    // `.env*` (matches `.env`, `.env.local`, `.envrc`, `.env_prod`, `.env-local`, `.ENV`, `.env/.`)
    if parts.iter().any(|p| p.starts_with(".env")) {
        return Some(".env*");
    }

    None
}

fn is_resolved_target_within_worktree(raw_path: &str, cwd: &Path, worktree_root: &Path) -> bool {
    let trimmed = raw_path.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('~')
        || trimmed.starts_with("$HOME")
        || trimmed.starts_with("${HOME}")
    {
        return false;
    }
    let candidate = Path::new(trimmed);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        cwd.join(candidate)
    };
    is_path_within_worktree(&joined, worktree_root)
}

fn is_path_within_worktree(candidate: &Path, worktree_root: &Path) -> bool {
    let norm_root = canonical_or_lexical(worktree_root);
    let norm_cand = canonical_or_lexical(candidate);
    norm_cand.starts_with(&norm_root)
}

fn canonical_or_lexical(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    // If leaf does not exist yet (e.g. `> new_file.txt`), canonicalize deepest existing ancestor
    // so symlinks like `/var` -> `/private/var` on macOS resolve consistently with `worktree_root`.
    let lexical = lexical_normalize(path);
    let mut ancestor = lexical.as_path();
    let mut tail_parts = Vec::new();
    while let Some(parent) = ancestor.parent() {
        if let Ok(canon_anc) = std::fs::canonicalize(ancestor) {
            let mut rebuilt = canon_anc;
            for part in tail_parts.into_iter().rev() {
                rebuilt.push(part);
            }
            return rebuilt;
        }
        if let Some(name) = ancestor.file_name() {
            tail_parts.push(name.to_os_string());
        }
        ancestor = parent;
    }
    lexical
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    out
}

fn segment_matches_allowlist(
    prog: &str,
    first_subcmd: Option<&str>,
    project_safe_commands: &[String],
    session_trust_rules: &[SessionTrustRule],
) -> bool {
    let check_rule = |raw_rule: &str| -> bool {
        let parts: Vec<&str> = raw_rule.split_whitespace().collect();
        if parts.is_empty() {
            return false;
        }
        let rule_prog = normalize_program_name(parts[0]);
        if rule_prog != prog {
            return false;
        }
        // Safety defense-in-depth: even if someone manually puts a high-risk binary in safe_commands,
        // never auto-allow it.
        if HIGH_RISK_BINARIES.contains(&rule_prog.as_str())
            || DYNAMIC_WRAPPERS.contains(&rule_prog.as_str())
        {
            return false;
        }
        if parts.len() == 1 {
            // Bare binary rule (e.g. `ls`, `rg`, `pwd`), forbidden for subcommand-gated tools like `git`/`cargo`.
            !SUBCOMMAND_REQUIRED_BINARIES.contains(&rule_prog.as_str())
        } else {
            let rule_sub = parts[1];
            first_subcmd.is_some_and(|s| s == rule_sub)
        }
    };

    if project_safe_commands.iter().any(|r| check_rule(r)) {
        return true;
    }

    session_trust_rules
        .iter()
        .filter(|r| r.kind == TRUST_KIND_SHELL_PREFIX)
        .any(|r| check_rule(&r.pattern))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_worktree() -> PathBuf {
        PathBuf::from("/workspace/repo-wt")
    }

    #[test]
    fn auto_allows_compound_command_only_when_100_percent_atomic_segments_match() {
        let wt = test_worktree();
        let safe = vec!["cargo test".to_owned(), "pnpm lint".to_owned()];

        let ok = SafeCommandAstEvaluator::evaluate_shell_command(
            "cargo test -p cc-db && pnpm lint --filter client",
            &wt,
            &wt,
            &safe,
            &[],
        );
        assert!(ok.auto_allow, "expected auto_allow, got: {ok:?}");
        assert_eq!(ok.risk, RiskLevel::Low);

        // Compound command mixing safe + high-risk `rm` MUST escalate and forbid trust
        let mixed = SafeCommandAstEvaluator::evaluate_shell_command(
            "cargo test && rm -rf /tmp/x",
            &wt,
            &wt,
            &safe,
            &[],
        );
        assert!(!mixed.auto_allow);
        assert_eq!(mixed.risk, RiskLevel::High);
        assert_eq!(mixed.session_trust_prefix, None);
    }

    #[test]
    fn escalates_command_substitution_even_inside_double_quotes_and_process_substitution() {
        let wt = test_worktree();
        let safe = vec!["echo".to_owned(), "cargo test".to_owned()];

        for cmd in [
            r#"echo "$(whoami)""#,
            "echo `id`",
            "cargo test <(cat /etc/passwd)",
            "eval 'cargo test'",
            "sh -c 'cargo test'",
            "cargo test | tee /etc/hosts",
            "cargo test > .env.local",
            "cargo test >> ~/.ssh/authorized_keys",
            "cargo test > .github/workflows/deploy.yml",
            "cargo test > .git/hooks/pre-commit",
            "cargo test > ../escape.txt",
        ] {
            let v = SafeCommandAstEvaluator::evaluate_shell_command(cmd, &wt, &wt, &safe, &[]);
            assert!(
                !v.auto_allow && v.session_trust_prefix.is_none() && v.risk == RiskLevel::High,
                "expected High escalation + None trust for `{cmd}`, got {v:?}"
            );
        }

        // Single-quoted literal `$(whoami)` is NOT expanded by POSIX sh; `2>/dev/null` is safe.
        let benign = SafeCommandAstEvaluator::evaluate_shell_command(
            "cargo test 2>/dev/null",
            &wt,
            &wt,
            &safe,
            &[],
        );
        assert!(benign.auto_allow, "expected 2>/dev/null to be benign: {benign:?}");
    }

    #[test]
    fn enforces_all_27_high_risk_families_and_flag_spoofing_defense() {
        let wt = test_worktree();
        let high_risk_samples = [
            "rm -f target/foo",
            "rmdir empty_dir",
            "mv a b",
            "dd if=/dev/zero of=out",
            "chmod 777 script.sh",
            "chown root:root file",
            "sudo ls",
            "su - root",
            "git push origin main",
            "git -C /workspace/repo-wt -c user.name=bot push origin main",
            "git reset --hard HEAD~1",
            "git clean -fd",
            "git checkout -- src/main.rs",
            "git -C . checkout -- Cargo.toml",
            "git branch -D feat/old",
            "curl https://example.com",
            "wget https://example.com",
            "ssh user@host",
            "scp a user@host:/tmp",
            "rsync -av src/ dst/",
            "nc -zv 127.0.0.1 8080",
            "docker ps",
            "kubectl get pods",
            "kill -9 1234",
            "pkill node",
            "launchctl list",
            "sc.exe query",
            "reg.exe query HKLM",
        ];

        for cmd in high_risk_samples {
            let v = SafeCommandAstEvaluator::evaluate_shell_command(cmd, &wt, &wt, &[], &[]);
            assert!(
                !v.auto_allow && v.session_trust_prefix.is_none() && v.risk == RiskLevel::High,
                "expected high-risk no-trust for `{cmd}`, got {v:?}"
            );
        }
    }

    #[test]
    fn offers_normalized_prefix_for_regular_commands_and_respects_session_trust() {
        let wt = test_worktree();
        let v = SafeCommandAstEvaluator::evaluate_shell_command(
            "cargo nextest run -p cc-db",
            &wt,
            &wt,
            &[],
            &[],
        );
        assert!(!v.auto_allow);
        assert_eq!(v.risk, RiskLevel::Medium);
        assert_eq!(v.session_trust_prefix.as_deref(), Some("cargo nextest"));

        let rules = vec![SessionTrustRule {
            rule_id: "rule-1".to_owned(),
            kind: TRUST_KIND_SHELL_PREFIX.to_owned(),
            pattern: "cargo nextest".to_owned(),
            created_at_ms: 1_760_000_000_000,
        }];
        let trusted = SafeCommandAstEvaluator::evaluate_shell_command(
            "cargo +nightly nextest run --all",
            &wt,
            &wt,
            &[],
            &rules,
        );
        assert!(trusted.auto_allow, "expected session trust hit: {trusted:?}");
    }

    #[test]
    fn file_edit_never_inherits_session_trust_for_sensitive_or_outside_paths() {
        let wt = test_worktree();
        let rules = vec![SessionTrustRule {
            rule_id: "rule-edit".to_owned(),
            kind: TRUST_KIND_FILE_EDIT.to_owned(),
            pattern: TRUST_PATTERN_WORKTREE_EDIT.to_owned(),
            created_at_ms: 1_760_000_000_000,
        }];

        let regular = SafeCommandAstEvaluator::evaluate_file_edit_trust(
            "crates/cc-engine/src/lib.rs",
            &wt,
            &rules,
        );
        assert!(regular.auto_allow);
        assert_eq!(
            regular.session_trust_prefix.as_deref(),
            Some(TRUST_PATTERN_WORKTREE_EDIT)
        );

        for sensitive in [
            ".env",
            ".envrc",
            ".env_prod",
            ".env-local",
            ".ENV",
            ".env/.",
            "apps/client/.env.production",
            ".git/config",
            ".Git/hooks/pre-commit",
            ".github/workflows/ci.yml",
            ".GITHUB/workflows/ci.yml",
            ".github/a/../workflows/ci.yml",
            "~/.ssh/config",
            "~/.cc-agent-rs/host.db",
            "../outside/secret.rs",
            "/etc/hosts",
        ] {
            let v = SafeCommandAstEvaluator::evaluate_file_edit_trust(sensitive, &wt, &rules);
            assert!(
                !v.auto_allow && v.session_trust_prefix.is_none() && v.risk == RiskLevel::High,
                "expected no-trust escalation for file `{sensitive}`, got {v:?}"
            );
        }
    }

    #[test]
    fn blocks_amp_write_redirect_and_cwd_relative_sensitive_redirects() {
        let wt = test_worktree();
        let safe = vec!["cargo test".to_owned(), "echo".to_owned()];

        // Pure fd duplication remains allowed
        for ok_cmd in ["cargo test 2>&1", "cargo test 2>&-", "echo hi >&2"] {
            let v = SafeCommandAstEvaluator::evaluate_shell_command(ok_cmd, &wt, &wt, &safe, &[]);
            assert!(v.auto_allow, "expected fd-dup `{ok_cmd}` auto-allowed, got {v:?}");
        }

        // `>& file` / `>&file` redirects stdout+stderr to a filesystem file -> MUST escalate!
        for danger_cmd in [
            "cargo test >& /etc/hosts",
            "echo pwn >&/tmp/out",
            "echo pwn >&.env",
            "echo pwn >&1/../../etc/hosts",
        ] {
            let v =
                SafeCommandAstEvaluator::evaluate_shell_command(danger_cmd, &wt, &wt, &safe, &[]);
            assert!(
                !v.auto_allow && v.session_trust_prefix.is_none() && v.risk == RiskLevel::High,
                "expected `>& file` write-redirect `{danger_cmd}` escalated, got {v:?}"
            );
        }

        // `cwd`-relative write inside `<wt>/.github/workflows` MUST escalate with `.github/workflows/**`!
        let workflows_cwd = wt.join(".github/workflows");
        let cwd_rel = SafeCommandAstEvaluator::evaluate_shell_command(
            "echo x > ci.yml",
            &wt,
            &workflows_cwd,
            &safe,
            &[],
        );
        assert!(
            !cwd_rel.auto_allow
                && cwd_rel.session_trust_prefix.is_none()
                && cwd_rel.risk == RiskLevel::High
                && cwd_rel.reason.contains(".github/workflows/**"),
            "expected cwd-relative sensitive write escalated with workflows reason, got {cwd_rel:?}"
        );

        // `env -C` / `--chdir` / `-S` MUST NOT bypass worktree `cwd` lock!
        for env_escape in [
            "env -C /etc cargo test",
            "env --chdir=/etc cargo test",
            "env -S \"cargo test && rm -rf /\"",
        ] {
            let v =
                SafeCommandAstEvaluator::evaluate_shell_command(env_escape, &wt, &wt, &safe, &[]);
            assert!(
                !v.auto_allow && v.session_trust_prefix.is_none() && v.risk == RiskLevel::High,
                "expected `{env_escape}` escalated fail-closed, got {v:?}"
            );
        }
        let env_safe = SafeCommandAstEvaluator::evaluate_shell_command(
            "env RUST_LOG=debug cargo test",
            &wt,
            &wt,
            &safe,
            &[],
        );
        assert!(env_safe.auto_allow, "plain env KEY=VAL cargo test should auto-allow: {env_safe:?}");

        // Worktree hosted under `~/.cc-agent-rs/worktrees/task-1` MUST NOT false-positive on
        // either relative OR absolute worktree paths, while still blocking sensitive/outside targets!
        let nested_wt = PathBuf::from("/Users/dev/.cc-agent-rs/worktrees/task-1");
        let rules = vec![SessionTrustRule {
            rule_id: "r-1".to_owned(),
            kind: TRUST_KIND_FILE_EDIT.to_owned(),
            pattern: TRUST_PATTERN_WORKTREE_EDIT.to_owned(),
            created_at_ms: 1_760_000_000_000,
        }];
        let normal_in_nested = SafeCommandAstEvaluator::evaluate_file_edit_trust(
            "src/main.rs",
            &nested_wt,
            &rules,
        );
        assert!(
            normal_in_nested.auto_allow,
            "normal relative file inside ~/.cc-agent-rs/worktrees must not false-positive: {normal_in_nested:?}"
        );
        let abs_in_nested = SafeCommandAstEvaluator::evaluate_file_edit_trust(
            "/Users/dev/.cc-agent-rs/worktrees/task-1/src/main.rs",
            &nested_wt,
            &rules,
        );
        assert!(
            abs_in_nested.auto_allow
                && abs_in_nested.session_trust_prefix.as_deref()
                    == Some(TRUST_PATTERN_WORKTREE_EDIT),
            "absolute file path inside ~/.cc-agent-rs/worktrees must not false-positive: {abs_in_nested:?}"
        );
        let abs_redirect_ok = SafeCommandAstEvaluator::evaluate_shell_command(
            "echo ok > /Users/dev/.cc-agent-rs/worktrees/task-1/out.txt",
            &nested_wt,
            &nested_wt,
            &safe,
            &[],
        );
        assert!(
            abs_redirect_ok.auto_allow,
            "absolute redirect inside ~/.cc-agent-rs/worktrees must not false-positive: {abs_redirect_ok:?}"
        );
        let abs_arg_ok = SafeCommandAstEvaluator::evaluate_shell_command(
            "cargo test --manifest-path /Users/dev/.cc-agent-rs/worktrees/task-1/Cargo.toml",
            &nested_wt,
            &nested_wt,
            &safe,
            &[],
        );
        assert!(
            abs_arg_ok.auto_allow,
            "absolute manifest arg inside ~/.cc-agent-rs/worktrees must not false-positive: {abs_arg_ok:?}"
        );
        let abs_sensitive_inside = SafeCommandAstEvaluator::evaluate_file_edit_trust(
            "/Users/dev/.cc-agent-rs/worktrees/task-1/.env",
            &nested_wt,
            &rules,
        );
        assert!(
            !abs_sensitive_inside.auto_allow
                && abs_sensitive_inside.session_trust_prefix.is_none()
                && abs_sensitive_inside.risk == RiskLevel::High,
            "absolute .env inside ~/.cc-agent-rs/worktrees must still escalate: {abs_sensitive_inside:?}"
        );
        let abs_outside_daemon = SafeCommandAstEvaluator::evaluate_file_edit_trust(
            "/Users/dev/.cc-agent-rs/daemon.db",
            &nested_wt,
            &rules,
        );
        assert!(
            !abs_outside_daemon.auto_allow
                && abs_outside_daemon.session_trust_prefix.is_none()
                && abs_outside_daemon.risk == RiskLevel::High,
            "outside ~/.cc-agent-rs/daemon.db must still escalate: {abs_outside_daemon:?}"
        );

        // Server trust derivation honors project `safe_commands` for mixed compound commands
        let derived = SafeCommandAstEvaluator::derive_server_trust_rule(
            "Bash",
            r#"{"command":"cargo test && cargo nextest run -p cc-db"}"#,
            &nested_wt,
            &safe,
            &[],
        );
        assert_eq!(
            derived,
            Some((TRUST_KIND_SHELL_PREFIX.to_owned(), "cargo nextest".to_owned()))
        );

        // Codex `FileEdit` / `apply_patch` `paths` array derives session trust ONLY when 100% of paths are safe worktree files
        let file_edit_ok = SafeCommandAstEvaluator::derive_server_trust_rule(
            "FileEdit",
            r#"{"tool":"FileEdit","paths":["src/lib.rs","src/main.rs"]}"#,
            &nested_wt,
            &safe,
            &[],
        );
        assert_eq!(
            file_edit_ok,
            Some((
                TRUST_KIND_FILE_EDIT.to_owned(),
                TRUST_PATTERN_WORKTREE_EDIT.to_owned()
            ))
        );
        let file_edit_mixed_sensitive = SafeCommandAstEvaluator::derive_server_trust_rule(
            "FileEdit",
            r#"{"tool":"FileEdit","paths":["src/lib.rs",".env.local"]}"#,
            &nested_wt,
            &safe,
            &[],
        );
        assert_eq!(file_edit_mixed_sensitive, None);
        let file_edit_empty = SafeCommandAstEvaluator::derive_server_trust_rule(
            "FileEdit",
            r#"{"tool":"FileEdit","paths":[]}"#,
            &nested_wt,
            &safe,
            &[],
        );
        assert_eq!(file_edit_empty, None);
    }
}
