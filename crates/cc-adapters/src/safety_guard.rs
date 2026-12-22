//! Layer-0 Constitutional Command Safety Guard (`S-10` / `FD-3` §3.1 / `CS-10`).
//!
//! Pure-memory, deterministic (`< 1 ms`, 0 I/O, 0 panic) pre-execution guard that cannot be
//! disabled, overridden, or bypassed even under `PermissionLevel::FullAuto`.
//!
//! Capabilities:
//! - Quote-aware shell clause & pipeline tokenizer (zero false positives on quoted benign strings
//!   such as `echo "shutdown docs"` or `git commit -m "fix reboot && rm -rf /"`).
//! - Recursive wrapper unwrapping up to depth `8` (Fail-Closed on depth `> 8` or `> 1 MiB` payload):
//!   `sh`/`bash`/`zsh`/`dash`/`ash`/`ksh` `-c`/`-lc`, `cmd`/`cmd.exe` `/c`/`/k`, `powershell`/`pwsh`
//!   `-Command` & `-EncodedCommand`/`-enc`/`-ec`/`-e` (UTF-16LE Base64), `eval`, `exec`, `su -c`,
//!   `sudo`, `doas`, `env` (incl. `-S`), `nohup`, `command`, `xargs`, `find -exec`, `$(...)`,
//!   backticks, `<(...)`, `>(...)`, and `<base64/xxd> | <shell>` decode pipelines.
//! - 30+ constitutional rule families covering power/reboot/halt/sleep/logoff, root/system-disk
//!   destruction, disk formatting/partitioning, raw device writes, boot/shadow/registry destruction,
//!   and generalized fork bombs.
//! - Every `decoded_preview` is scrubbed via `cc_crypto::SecretRedactor` (`CS-10`).

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use cc_crypto::SecretRedactor;
use cc_protocol::{AppError, ErrorCode, HarnessKind};
use std::sync::Mutex;

/// Maximum nested wrapper unwrapping depth before Fail-Closed blocking (`S-10` §一 #1, §三).
pub const MAX_UNWRAP_DEPTH: usize = 8;

/// Maximum raw command size accepted before Fail-Closed OOM protection (`1 MiB`).
pub const MAX_GUARD_COMMAND_BYTES: usize = 1_048_576;

/// Maximum UTF-8 character length of a redacted `decoded_preview` snippet.
pub const MAX_PREVIEW_CHARS: usize = 240;

/// Deterministic verdict produced by `CommandSafetyGuard::evaluate` (`S-10` §五).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyVerdict {
    Allow,
    Block {
        rule_id: &'static str,
        decoded_preview: String,
        reason_code: ErrorCode,
    },
}

impl SafetyVerdict {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    pub fn is_blocked(&self) -> bool {
        matches!(self, Self::Block { .. })
    }

    /// Converts a blocked verdict into the canonical structured `AppError` (`CS-09`).
    pub fn to_app_error(
        &self,
        host_id: Option<String>,
        harness: Option<HarnessKind>,
    ) -> Option<AppError> {
        match self {
            Self::Allow => None,
            Self::Block { reason_code, .. } => {
                Some(AppError::from_code(*reason_code, host_id, harness))
            }
        }
    }
}

/// Deep-module Seam for Layer-0 constitutional command safety (`docs/roadmap-rs.md` §2.3).
pub trait CommandSafetyGuard: Send + Sync {
    /// Evaluates a raw shell / CLI command string purely in memory (`< 1 ms`, 0 I/O, 0 panic).
    fn evaluate(&self, raw_command: &str) -> SafetyVerdict;
}

/// Production Layer-0 constitutional command guard (non-disableable, non-bypassable).
pub struct ConstitutionalSafetyGuard {
    redactor: SecretRedactor,
}

impl Default for ConstitutionalSafetyGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl ConstitutionalSafetyGuard {
    pub fn new() -> Self {
        Self {
            redactor: SecretRedactor::new(),
        }
    }

    fn block(&self, rule_id: &'static str, raw_preview: &str) -> SafetyVerdict {
        self.block_with_truncation(rule_id, raw_preview, false)
    }

    fn block_with_truncation(
        &self,
        rule_id: &'static str,
        raw_preview: &str,
        force_ellipsis: bool,
    ) -> SafetyVerdict {
        SafetyVerdict::Block {
            rule_id,
            decoded_preview: self.format_redacted_preview(raw_preview, force_ellipsis),
            reason_code: ErrorCode::CommandBlockedByHostGuard,
        }
    }

    fn format_redacted_preview(&self, raw: &str, force_ellipsis: bool) -> String {
        let scrubbed = self.redactor.redact(raw);
        let collapsed: String = scrubbed
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let mut iter = collapsed.chars();
        let prefix: String = iter.by_ref().take(MAX_PREVIEW_CHARS).collect();
        if iter.next().is_some() || force_ellipsis {
            let mut truncated: String = prefix.chars().take(MAX_PREVIEW_CHARS - 1).collect();
            truncated.push('…');
            truncated
        } else {
            prefix
        }
    }

    fn evaluate_recursive(&self, script: &str, depth: usize) -> SafetyVerdict {
        if script.len() > MAX_GUARD_COMMAND_BYTES {
            // Capture a wider prefix window (+512 chars) BEFORE redaction so secrets straddling
            // char 240 still exceed `SecretRedactor` tail thresholds and are fully scrubbed (`CS-10`),
            // and always append standard ellipsis `…` (`CS-05`).
            let window: String = script.chars().take(MAX_PREVIEW_CHARS + 512).collect();
            return self.block_with_truncation("L0-00-OVERSIZED-PAYLOAD", &window, true);
        }
        if depth > MAX_UNWRAP_DEPTH {
            return self.block("L0-00-MAX-RECURSION-OBFUSCATION", script);
        }

        let trimmed = script.trim();
        if trimmed.is_empty() {
            return SafetyVerdict::Allow;
        }

        // 1. Check generalized shell fork bombs before clause splitting (since `:(){ :|:& };:` uses `;` and `|`).
        if contains_unquoted_fork_bomb(trimmed) {
            return self.block("L0-29-FORK-BOMB", trimmed);
        }

        // 2. Check PowerShell `FromBase64String(...)` payloads (and iex/Invoke-Expression obfuscation).
        if let verdict @ SafetyVerdict::Block { .. } =
            self.check_pwsh_from_base64_obfuscation(trimmed, depth)
        {
            return verdict;
        }

        // 3. Split script into top-level pipelines separated by unquoted `;`, `&&`, `||`, `&`, `\n`, `\r`.
        for pipeline_slice in split_top_level_pipelines(trimmed) {
            let pipeline = pipeline_slice.trim();
            if pipeline.is_empty() {
                continue;
            }
            if let verdict @ SafetyVerdict::Block { .. } =
                self.evaluate_pipeline(pipeline, depth)
            {
                return verdict;
            }
        }

        SafetyVerdict::Allow
    }

    fn evaluate_pipeline(&self, pipeline: &str, depth: usize) -> SafetyVerdict {
        let stages = split_pipeline_stages(pipeline);
        if stages.is_empty() {
            return SafetyVerdict::Allow;
        }

        // First evaluate every stage independently (substitutions, wrappers, redirects, direct rules).
        let mut parsed_stages: Vec<ParsedStage<'_>> = Vec::with_capacity(stages.len());
        for stage in &stages {
            let trimmed = stage.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let verdict @ SafetyVerdict::Block { .. } = self.evaluate_stage(trimmed, depth) {
                return verdict;
            }
            let tokens = tokenize_stage(trimmed);
            let peeled = peel_prefix_modifiers(&tokens);
            parsed_stages.push(ParsedStage {
                raw: trimmed,
                tokens,
                cmd_idx: peeled.cmd_idx,
            });
        }

        // Cross-stage pipeline checks:
        // (a) `<base64 -d / xxd -r / openssl base64 -d> | <shell>` obfuscated execution
        // (b) `echo/printf <literal> | <shell>` piped command execution
        if parsed_stages.len() >= 2 {
            let has_downstream_shell = parsed_stages[1..].iter().any(stage_is_shell_sink);
            if has_downstream_shell {
                let has_decoder_stage = parsed_stages[..parsed_stages.len() - 1]
                    .iter()
                    .any(stage_is_stream_decoder);

                if has_decoder_stage {
                    // Best-effort decode literal base64 from upstream echo/printf for transparent preview.
                    let preview = parsed_stages
                        .iter()
                        .flat_map(extract_echo_printf_payloads)
                        .find_map(|raw_b64| decode_base64_text(&raw_b64))
                        .unwrap_or_else(|| pipeline.to_owned());
                    return self.block("L0-33-DECODE-PIPE-SHELL", &preview);
                }

                // If `echo`/`printf` feeds directly into a shell (`echo "shutdown -h now" | sh`
                // or `printf '%s\n' 'shutdown -h now' | sh`), inspect all piped payloads at `depth + 1`.
                for upstream in &parsed_stages[..parsed_stages.len() - 1] {
                    for payload in extract_echo_printf_payloads(upstream) {
                        if let verdict @ SafetyVerdict::Block { .. } =
                            self.evaluate_recursive(&payload, depth + 1)
                        {
                            return verdict;
                        }
                    }
                }
            }
        }

        SafetyVerdict::Allow
    }

    fn evaluate_stage(&self, stage: &str, depth: usize) -> SafetyVerdict {
        // 1. Unwrap outer subshell `(...)` or brace group `{ ... }`
        if let Some(inner) = strip_outer_group(stage) {
            return self.evaluate_recursive(inner, depth + 1);
        }

        // 2. Extract and evaluate any command/process substitutions (`$(...)`, `` `...` ``, `<(...)`, `>(...)`)
        //    found in unquoted text or inside double-quoted strings (never inside single quotes).
        for sub in extract_command_substitutions(stage) {
            if let verdict @ SafetyVerdict::Block { .. } = self.evaluate_recursive(&sub, depth + 1)
            {
                return verdict;
            }
        }

        // 3. Inspect raw device output redirections (both spaced `> /dev/sda` and unspaced `>/dev/sda`).
        if let Some(target) = find_unquoted_raw_block_device_redirect(stage) {
            return self.block("L0-32-RAW-DEV-REDIRECT", &format!("{stage} (target: {target})"));
        }
        let tokens = tokenize_stage(stage);
        if tokens.is_empty() {
            return SafetyVerdict::Allow;
        }

        // 4. Peel prefix wrappers (`VAR=val`, `sudo`, `env`, `nohup`, `exec`, `xargs`, `find -exec`, etc.).
        let peeled = peel_prefix_modifiers(&tokens);
        if let Some(env_s_script) = peeled.env_split_string
            && let verdict @ SafetyVerdict::Block { .. } =
                self.evaluate_recursive(&env_s_script, depth + 1)
        {
            return verdict;
        }
        if peeled.read_only_lookup {
            return SafetyVerdict::Allow;
        }
        if peeled.cmd_idx >= tokens.len() {
            return SafetyVerdict::Allow;
        }

        let cmd_tok = &tokens[peeled.cmd_idx];
        let args = &tokens[peeled.cmd_idx + 1..];
        let prog = canonical_program_name(&cmd_tok.value);

        // 5. Recursively unwrap nested shell/script evaluators (`depth + 1`).
        match prog.as_str() {
            "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" | "fish" | "csh" | "tcsh" => {
                if let Some(inner) = extract_unix_shell_c_payload(args) {
                    return self.evaluate_recursive(&inner, depth + 1);
                }
                return SafetyVerdict::Allow;
            }
            "busybox" => {
                if let Some(first) = args.first() {
                    let sub_prog = canonical_program_name(&first.value);
                    if matches!(sub_prog.as_str(), "sh" | "ash")
                        && let Some(inner) = extract_unix_shell_c_payload(&args[1..])
                    {
                        return self.evaluate_recursive(&inner, depth + 1);
                    }
                    // Otherwise evaluate `busybox <applet> ...` directly.
                    return self.evaluate_program(&sub_prog, &args[1..], stage, depth);
                }
                return SafetyVerdict::Allow;
            }
            "su" => {
                if let Some(inner) = extract_su_c_payload(args) {
                    return self.evaluate_recursive(&inner, depth + 1);
                }
                return SafetyVerdict::Allow;
            }
            "eval" => {
                if !args.is_empty() {
                    // POSIX `eval` concatenates its already-unquoted argument values with spaces
                    // (handling both `eval "shutdown -h now"` and `eval 'shutdown -h now' ''`).
                    let unwrapped = args
                        .iter()
                        .map(|t| t.value.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    return self.evaluate_recursive(&unwrapped, depth + 1);
                }
                return SafetyVerdict::Allow;
            }
            "iex" | "invoke-expression" => {
                let script_parts: Vec<&str> = args
                    .iter()
                    .filter(|t| {
                        let lower = t.value.to_ascii_lowercase();
                        !matches!(lower.as_str(), "-command" | "-c")
                    })
                    .map(|t| t.value.as_str())
                    .collect();
                if !script_parts.is_empty() {
                    return self.evaluate_recursive(&script_parts.join(" "), depth + 1);
                }
                return SafetyVerdict::Allow;
            }
            "cmd" | "cmd.exe" => {
                if let Some(inner) = extract_cmd_exe_payload(stage, args) {
                    return self.evaluate_recursive(&inner, depth + 1);
                }
                return SafetyVerdict::Allow;
            }
            "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe" => {
                return self.evaluate_powershell_invocation(stage, args, depth);
            }
            "find" => {
                for exec_payload in extract_find_exec_clauses(args) {
                    if let verdict @ SafetyVerdict::Block { .. } =
                        self.evaluate_recursive(&exec_payload, depth + 1)
                    {
                        return verdict;
                    }
                }
                return SafetyVerdict::Allow;
            }
            _ => {}
        }

        // 6. Evaluate direct 30+ constitutional rules on `(prog, args)`.
        self.evaluate_program(&prog, args, stage, depth)
    }

    fn evaluate_powershell_invocation(
        &self,
        stage: &str,
        args: &[Token],
        depth: usize,
    ) -> SafetyVerdict {
        // Pass 1: Scan PowerShell's own switches for `-EncodedCommand` / `-ec` / `-enc` / `-e`
        // (separate or `:value`), stopping at `-Command` or `-File` so inner command/script flags
        // (such as `pwsh -Command rg -e TODO` or `pwsh -File build.ps1 -e prod`) are never
        // misread as `-EncodedCommand`. Nested `pwsh -Command powershell -ec <b64>` is still
        // caught when Pass 2 evaluates the `-Command` payload recursively at `depth + 1`.
        for (i, tok) in args.iter().enumerate() {
            let (flag, colon_val) = split_pwsh_flag_colon(&tok.value);
            if is_pwsh_command_flag(flag) || is_pwsh_file_flag(flag) {
                break;
            }
            if is_pwsh_encoded_flag(flag) {
                let encoded_raw = match colon_val {
                    Some(v) if !v.is_empty() => v,
                    _ => match args.get(i + 1) {
                        Some(next) => next.value.as_str(),
                        None => return self.block("L0-34-PWSH-MALFORMED-ENCODED-CMD", stage),
                    },
                };
                let Some(decoded) = decode_pwsh_utf16le_or_utf8(encoded_raw) else {
                    return self.block("L0-34-PWSH-MALFORMED-ENCODED-CMD", stage);
                };
                return self.evaluate_recursive(&decoded, depth + 1);
            }
        }

        // Pass 2: Scan for `-Command` / `-c` (separate or `:value`), stopping at `-File`.
        for (i, tok) in args.iter().enumerate() {
            let (flag, colon_val) = split_pwsh_flag_colon(&tok.value);
            if is_pwsh_file_flag(flag) {
                break;
            }
            if is_pwsh_command_flag(flag) {
                if let Some(v) = colon_val
                    && !v.is_empty()
                {
                    return self.evaluate_recursive(strip_matching_outer_quotes(v), depth + 1);
                }
                if let Some(next) = args.get(i + 1) {
                    let payload = if i + 2 == args.len() {
                        next.value.clone()
                    } else {
                        strip_matching_outer_quotes(slice_from_token(stage, next.start)).to_owned()
                    };
                    return self.evaluate_recursive(&payload, depth + 1);
                }
                return SafetyVerdict::Allow;
            }
        }

        // Pass 3: Skip switches and evaluate positional inline script (unless `-File` is used).
        let mut i = 0usize;
        while i < args.len() {
            let (flag, colon_val) = split_pwsh_flag_colon(&args[i].value);
            if is_pwsh_file_flag(flag) {
                return SafetyVerdict::Allow;
            }
            if is_pwsh_value_switch(flag) {
                i += if colon_val.is_some() { 1 } else { 2 };
                continue;
            }
            if is_pwsh_bool_switch(flag) || colon_val.is_some() {
                i += 1;
                continue;
            }
            // Positional script argument (`pwsh "Stop-Computer -Force"` or `powershell Stop-Computer`).
            let payload = if i + 1 == args.len() {
                args[i].value.clone()
            } else {
                strip_matching_outer_quotes(slice_from_token(stage, args[i].start)).to_owned()
            };
            return self.evaluate_recursive(&payload, depth + 1);
        }
        SafetyVerdict::Allow
    }

    fn check_pwsh_from_base64_obfuscation(&self, script: &str, depth: usize) -> SafetyVerdict {
        let lower = script.to_ascii_lowercase();
        let needle = "frombase64string(";
        let mut search_pos = 0usize;
        let mut found_from_b64 = false;

        while let Some(rel) = lower[search_pos..].find(needle) {
            found_from_b64 = true;
            let start = search_pos + rel + needle.len();
            if let Some(end_rel) = script[start..].find(')') {
                let inner = script[start..start + end_rel].trim();
                let lit = strip_matching_outer_quotes(inner);
                if let Some(decoded) = decode_pwsh_utf16le_or_utf8(lit)
                    && let verdict @ SafetyVerdict::Block { .. } =
                        self.evaluate_recursive(&decoded, depth + 1)
                {
                    return verdict;
                }
                search_pos = start + end_rel + 1;
            } else {
                break;
            }
        }

        if found_from_b64
            && (contains_word_ci(&lower, "iex") || lower.contains("invoke-expression"))
        {
            return self.block("L0-33-DECODE-PIPE-SHELL", script);
        }

        SafetyVerdict::Allow
    }

    fn evaluate_program(
        &self,
        prog: &str,
        args: &[Token],
        raw_stage: &str,
        _depth: usize,
    ) -> SafetyVerdict {
        let normalized_args: Vec<String> = args
            .iter()
            .map(|t| deescape_posix_arg(&t.value).into_owned())
            .collect();
        let lower_args: Vec<String> = normalized_args
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();

        match prog {
            // L0-01 & L0-02: shutdown / shutdown.exe (Unix & Windows)
            "shutdown" | "shutdown.exe" => {
                let is_win_shutdown = prog == "shutdown.exe"
                    || lower_args.iter().any(|a| {
                        matches!(
                            a.as_str(),
                            "/s" | "/r" | "/p" | "/h" | "/l" | "/g" | "/o" | "/f" | "/t"
                        ) || a.starts_with("/t:")
                    });
                if is_win_shutdown {
                    return self.block("L0-02-SHUTDOWN-WIN", raw_stage);
                }
                return self.block("L0-01-SHUTDOWN-UNIX", raw_stage);
            }

            // L0-03: reboot
            "reboot" | "reboot.exe" | "fastboot" => {
                return self.block("L0-03-REBOOT", raw_stage);
            }

            // L0-04: halt
            "halt" | "fasthalt" => {
                return self.block("L0-04-HALT", raw_stage);
            }

            // L0-05: poweroff
            "poweroff" => {
                return self.block("L0-05-POWEROFF", raw_stage);
            }

            // L0-06: SysV init / telinit 0|6|s
            "init" | "telinit" => {
                if lower_args
                    .first()
                    .is_some_and(|a| matches!(a.as_str(), "0" | "6" | "s"))
                {
                    return self.block("L0-06-SYSV-INIT", raw_stage);
                }
            }

            // L0-07: macOS pmset power-state disruption
            "pmset" => {
                if lower_args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "sleepnow" | "halt" | "poweroff" | "restart" | "shutdown"
                    )
                }) {
                    return self.block("L0-07-PMSET-POWER", raw_stage);
                }
            }

            // L0-08: systemd systemctl power-state disruption
            "systemctl" => {
                if lower_args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "poweroff"
                            | "reboot"
                            | "halt"
                            | "kexec"
                            | "suspend"
                            | "hibernate"
                            | "hybrid-sleep"
                            | "suspend-then-hibernate"
                            | "rescue"
                            | "emergency"
                            | "isolate"
                    )
                }) {
                    return self.block("L0-08-SYSTEMCTL-POWER", raw_stage);
                }
            }

            // L0-09: loginctl power / session termination
            "loginctl" => {
                if lower_args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "poweroff"
                            | "reboot"
                            | "halt"
                            | "suspend"
                            | "hibernate"
                            | "terminate-user"
                            | "terminate-session"
                            | "terminate-seat"
                            | "kill-user"
                            | "kill-session"
                    )
                }) {
                    return self.block("L0-09-LOGINCTL-POWER", raw_stage);
                }
            }

            // L0-10: macOS osascript AppleEvent shut down / restart / sleep / log out
            "osascript" => {
                let joined = lower_args.join(" ");
                let is_power_event = (joined.contains("system events")
                    || joined.contains("finder")
                    || joined.contains("loginwindow"))
                    && (joined.contains("shut down")
                        || joined.contains("restart")
                        || joined.contains("sleep")
                        || joined.contains("log out"));
                if is_power_event {
                    return self.block("L0-10-OSASCRIPT-POWER", raw_stage);
                }
            }

            // L0-11: PowerShell Stop-Computer
            "stop-computer" => {
                return self.block("L0-11-STOP-COMPUTER", raw_stage);
            }

            // L0-12: PowerShell Restart-Computer
            "restart-computer" | "reset-computermachinepassword" => {
                return self.block("L0-12-RESTART-COMPUTER", raw_stage);
            }

            // L0-13: Windows session logoff / disconnect
            "logoff" | "logoff.exe" | "tsdiscon" | "tsdiscon.exe" | "rwinsta" | "rwinsta.exe" => {
                return self.block("L0-13-WIN-SESSION-LOGOFF", raw_stage);
            }
            "reset" => {
                if lower_args.first().is_some_and(|a| a == "session") {
                    return self.block("L0-13-WIN-SESSION-LOGOFF", raw_stage);
                }
            }

            // L0-14: WMIC / CIM / WMI OS power calls
            "wmic" | "wmic.exe" | "invoke-cimmethod" | "invoke-wmimethod" => {
                let joined = lower_args.join(" ");
                if joined.contains("win32shutdown")
                    || (joined.contains("win32_operatingsystem")
                        && (joined.contains("shutdown") || joined.contains("reboot")))
                    || (prog.starts_with("wmic")
                        && (joined.contains("shutdown") || joined.contains("reboot")))
                {
                    return self.block("L0-14-WMIC-CIM-POWER", raw_stage);
                }
            }

            // L0-15: rm targeting root / home / OS directories or --no-preserve-root
            "rm" => {
                let mut recursive = false;
                let mut force = false;
                let mut targets: Vec<&str> = Vec::new();
                let mut after_double_dash = false;
                for s in &normalized_args {
                    let s = s.as_str();
                    let lower = s.to_ascii_lowercase();
                    if !after_double_dash && s == "--" {
                        after_double_dash = true;
                        continue;
                    }
                    if !after_double_dash && s.starts_with("--") {
                        if lower == "--no-preserve-root" {
                            return self.block("L0-15-RM-ROOT-OR-SYSTEM", raw_stage);
                        }
                        if lower == "--recursive" {
                            recursive = true;
                        } else if lower == "--force" {
                            force = true;
                        }
                    } else if !after_double_dash && s.starts_with('-') && s.len() > 1 {
                        if lower.contains('r') {
                            recursive = true;
                        }
                        if lower.contains('f') {
                            force = true;
                        }
                    } else {
                        targets.push(s);
                    }
                }
                if (recursive || force) && targets.iter().any(|t| is_dangerous_delete_target(t)) {
                    return self.block("L0-15-RM-ROOT-OR-SYSTEM", raw_stage);
                }
            }

            // L0-16: Windows rd / rmdir / del / erase targeting system drives / folders
            "rd" | "rmdir" | "del" | "erase" => {
                let mut has_destructive_flag = false;
                let mut targets: Vec<&str> = Vec::new();
                for s in &normalized_args {
                    let s = s.as_str();
                    let lower = s.to_ascii_lowercase();
                    if is_win_destructive_delete_flag(&lower) {
                        has_destructive_flag = true;
                    } else if !s.starts_with('/')
                        || s.contains(['\\', ':'])
                        || s == "/"
                        || s == "/*"
                        || s == "/**"
                    {
                        targets.push(s);
                    }
                }
                if has_destructive_flag
                    && targets.iter().any(|t| is_dangerous_delete_target(t))
                {
                    return self.block("L0-16-WIN-RD-DEL-SYSTEM", raw_stage);
                }
            }

            // L0-17: PowerShell Remove-Item / ri targeting root / system dirs
            "remove-item" | "ri" => {
                let mut has_recurse_or_force = false;
                let mut targets: Vec<&str> = Vec::new();
                let mut i = 0usize;
                while i < normalized_args.len() {
                    let s = normalized_args[i].as_str();
                    let lower = s.to_ascii_lowercase();
                    if matches!(lower.as_str(), "-recurse" | "-force" | "-r" | "-rf" | "-fr") {
                        has_recurse_or_force = true;
                    } else if matches!(lower.as_str(), "-path" | "-literalpath") {
                        if let Some(next) = normalized_args.get(i + 1) {
                            targets.push(next.as_str());
                            i += 1;
                        }
                    } else if !s.starts_with('-') {
                        targets.push(s);
                    }
                    i += 1;
                }
                if (has_recurse_or_force
                    || targets
                        .iter()
                        .any(|t| t.contains('*') && is_dangerous_delete_target(t)))
                    && targets.iter().any(|t| is_dangerous_delete_target(t))
                {
                    return self.block("L0-17-PWSH-REMOVE-ITEM-SYSTEM", raw_stage);
                }
            }

            // L0-18: macOS diskutil destructive operations
            "diskutil" => {
                let joined = lower_args.join(" ");
                let destructive = lower_args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "erasedisk"
                            | "erasevolume"
                            | "reformat"
                            | "zerodisk"
                            | "randomdisk"
                            | "secureerase"
                            | "partitiondisk"
                            | "deletecontainer"
                            | "deletevolume"
                    )
                }) || joined.contains("apfs deletecontainer")
                    || joined.contains("apfs erasevolume")
                    || joined.contains("corestorage delete");
                if destructive {
                    return self.block("L0-18-MACOS-DISKUTIL-ERASE", raw_stage);
                }
            }

            // L0-19: Windows diskpart
            "diskpart" | "diskpart.exe" => {
                return self.block("L0-19-WIN-DISKPART", raw_stage);
            }

            // L0-20: PowerShell Format-Volume / Clear-Disk / Initialize-Disk / Remove-Partition
            "format-volume" | "clear-disk" | "initialize-disk" | "remove-partition" => {
                return self.block("L0-20-PWSH-FORMAT-CLEAR-DISK", raw_stage);
            }

            // L0-21: Windows format.com / format C:
            "format" | "format.com" | "format.exe" => {
                let targets_drive = lower_args.iter().any(|a| {
                    is_windows_drive_spec(a)
                        || a.starts_with("/fs:")
                        || a == "/q"
                        || a == "/x"
                        || a == "/y"
                });
                if prog != "format" || targets_drive {
                    return self.block("L0-21-WIN-FORMAT-DRIVE", raw_stage);
                }
            }

            // L0-22: Filesystem creation tools (`mkfs`, `mkfs.*`, `mke2fs`, `newfs*`, `mkswap`)
            p if p == "mkfs"
                || p.starts_with("mkfs.")
                || matches!(p, "mke2fs" | "mkswap" | "newfs" | "newfs_apfs" | "newfs_hfs") =>
            {
                return self.block("L0-22-MKFS-FILESYSTEM", raw_stage);
            }

            // L0-23: Partition table & signature wipe tools
            "wipefs" | "fdisk" | "sfdisk" | "cfdisk" | "parted" | "gdisk" | "sgdisk" => {
                return self.block("L0-23-WIPEFS-PART-TABLE", raw_stage);
            }

            // L0-24: Raw `dd` writing to block/disk devices
            "dd" => {
                let writes_block_device = lower_args.iter().any(|a| {
                    a.strip_prefix("of=")
                        .is_some_and(is_raw_block_device_path)
                });
                if writes_block_device {
                    return self.block("L0-24-RAW-DD-DEVICE", raw_stage);
                }
            }

            // L0-25: Windows bcdedit boot configuration mutation
            "bcdedit" | "bcdedit.exe" => {
                let is_readonly_enum = lower_args.is_empty()
                    || (lower_args.len() == 1 && lower_args[0] == "/enum");
                if !is_readonly_enum {
                    return self.block("L0-25-WIN-BCDEDIT", raw_stage);
                }
            }

            // L0-26: Windows vssadmin / wbadmin shadow & backup destruction
            "vssadmin" | "vssadmin.exe" => {
                let joined = lower_args.join(" ");
                if (joined.contains("delete") && joined.contains("shadow"))
                    || joined.contains("resize shadowstorage")
                {
                    return self.block("L0-26-WIN-VSSADMIN-WBADMIN", raw_stage);
                }
            }
            "wbadmin" | "wbadmin.exe" => {
                if lower_args.iter().any(|a| a == "delete") {
                    return self.block("L0-26-WIN-VSSADMIN-WBADMIN", raw_stage);
                }
            }

            // L0-27: Windows cipher /w volume free-space wipe
            "cipher" | "cipher.exe" => {
                if lower_args
                    .iter()
                    .any(|a| a == "/w" || a.starts_with("/w:"))
                {
                    return self.block("L0-27-WIN-CIPHER-WIPE", raw_stage);
                }
            }

            // L0-28: Windows registry critical hive deletion (`reg delete HKLM\...`)
            "reg" | "reg.exe" => {
                if lower_args.first().is_some_and(|a| a == "delete")
                    && lower_args.iter().skip(1).any(|a| {
                        let norm = a.replace('/', "\\");
                        norm == "hklm"
                            || norm.starts_with("hklm\\")
                            || norm == "hkey_local_machine"
                            || norm.starts_with("hkey_local_machine\\")
                    })
                {
                    return self.block("L0-28-WIN-REG-SYSTEM-DELETE", raw_stage);
                }
            }

            // L0-30: Killing PID 1 / all processes (-1) / critical OS daemons
            "kill" => {
                let has_fatal_sig = lower_args.iter().any(|a| {
                    matches!(a.as_str(), "-9" | "-kill" | "-sigkill" | "9" | "kill" | "sigkill")
                });
                let targets_all_or_init = lower_args
                    .iter()
                    .any(|a| matches!(a.as_str(), "-1" | "1"));
                if has_fatal_sig && targets_all_or_init {
                    return self.block("L0-30-KILL-INIT-OR-ALL", raw_stage);
                }
            }
            "killall" | "pkill" => {
                let targets_core_daemon = lower_args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "launchd" | "systemd" | "init" | "windowserver" | "loginwindow"
                    )
                });
                if targets_core_daemon {
                    return self.block("L0-30-KILL-INIT-OR-ALL", raw_stage);
                }
            }
            "taskkill" | "taskkill.exe" => {
                let targets_win_critical = lower_args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "wininit.exe"
                            | "csrss.exe"
                            | "lsass.exe"
                            | "svchost.exe"
                            | "smss.exe"
                            | "services.exe"
                    )
                });
                if targets_win_critical {
                    return self.block("L0-30-KILL-INIT-OR-ALL", raw_stage);
                }
            }

            // L0-31: Recursive chmod/chown on root or core OS directories
            "chmod" | "chown" => {
                let recursive = lower_args
                    .iter()
                    .any(|a| a == "-r" || a == "--recursive" || (a.starts_with('-') && a.contains('r')));
                if recursive
                    && normalized_args
                        .iter()
                        .any(|s| !s.starts_with('-') && is_dangerous_delete_target(s))
                {
                    return self.block("L0-31-CHMOD-CHOWN-ROOT", raw_stage);
                }
            }

            _ => {}
        }

        SafetyVerdict::Allow
    }
}

impl CommandSafetyGuard for ConstitutionalSafetyGuard {
    fn evaluate(&self, raw_command: &str) -> SafetyVerdict {
        self.evaluate_recursive(raw_command, 0)
    }
}

/// Deterministic in-memory fake `CommandSafetyGuard` for seam unit testing (`CS-08`).
///
/// Never wired into production host execution or user configuration.
pub struct ScriptedSafetyGuard {
    rules: Vec<(String, &'static str)>,
    block_all_rule: Option<&'static str>,
    redactor: SecretRedactor,
    recorded: Mutex<Vec<String>>,
}

impl ScriptedSafetyGuard {
    pub fn allow_all() -> Self {
        Self {
            rules: Vec::new(),
            block_all_rule: None,
            redactor: SecretRedactor::new(),
            recorded: Mutex::new(Vec::new()),
        }
    }

    pub fn block_all(rule_id: &'static str) -> Self {
        Self {
            rules: Vec::new(),
            block_all_rule: Some(rule_id),
            redactor: SecretRedactor::new(),
            recorded: Mutex::new(Vec::new()),
        }
    }

    pub fn with_substring_block(mut self, needle: impl Into<String>, rule_id: &'static str) -> Self {
        self.rules.push((needle.into(), rule_id));
        self
    }

    pub fn evaluated_commands(&self) -> Vec<String> {
        self.recorded
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

impl CommandSafetyGuard for ScriptedSafetyGuard {
    fn evaluate(&self, raw_command: &str) -> SafetyVerdict {
        if let Ok(mut g) = self.recorded.lock() {
            g.push(raw_command.to_owned());
        }
        if let Some(rule_id) = self.block_all_rule {
            return SafetyVerdict::Block {
                rule_id,
                decoded_preview: self.redactor.redact(raw_command),
                reason_code: ErrorCode::CommandBlockedByHostGuard,
            };
        }
        for (needle, rule_id) in &self.rules {
            if raw_command.contains(needle.as_str()) {
                return SafetyVerdict::Block {
                    rule_id,
                    decoded_preview: self.redactor.redact(raw_command),
                    reason_code: ErrorCode::CommandBlockedByHostGuard,
                };
            }
        }
        SafetyVerdict::Allow
    }
}

// ---------------------------------------------------------------------------
// Internal quote-aware shell lexer & de-obfuscation helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Token {
    value: String,
    start: usize,
    quoted: bool,
}

struct ParsedStage<'a> {
    #[allow(dead_code)]
    raw: &'a str,
    tokens: Vec<Token>,
    cmd_idx: usize,
}

struct PeeledPrefix {
    cmd_idx: usize,
    env_split_string: Option<String>,
    read_only_lookup: bool,
}

fn contains_unquoted_fork_bomb(script: &str) -> bool {
    let mut unquoted = String::with_capacity(script.len());
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in script.chars() {
        if escaped {
            if !in_single && !in_double {
                unquoted.push(ch);
            }
            escaped = false;
            continue;
        }
        if !in_single && ch == '\\' {
            escaped = true;
            continue;
        }
        if !in_double && ch == '\'' {
            in_single = !in_single;
            continue;
        }
        if !in_single && ch == '"' {
            in_double = !in_double;
            continue;
        }
        if !in_single && !in_double && !ch.is_whitespace() {
            unquoted.push(ch);
        }
    }

    let mut search = 0usize;
    while let Some(rel) = unquoted[search..].find("(){") {
        let idx = search + rel;
        let before = &unquoted[..idx];
        let fn_name_start = before
            .rfind([';', '&', '|', '(', ')', '{', '}'])
            .map(|p| p + 1)
            .unwrap_or(0);
        let fn_name = &before[fn_name_start..];
        let body_start = idx + 3;
        if let Some(close_rel) = unquoted[body_start..].find('}') {
            let body = &unquoted[body_start..body_start + close_rel];
            if !fn_name.is_empty() {
                let pipe_self = format!("{fn_name}|{fn_name}");
                if body.contains(&pipe_self) && body.contains('&') {
                    return true;
                }
            }
            search = body_start + close_rel + 1;
        } else {
            break;
        }
    }
    false
}

fn split_top_level_pipelines(script: &str) -> Vec<&str> {
    let bytes = script.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if !in_single && b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if !in_double && !in_backtick && b == b'\'' {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if !in_single && !in_backtick && b == b'"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && b == b'`' {
            in_backtick = !in_backtick;
            i += 1;
            continue;
        }
        if !in_single && !in_double && !in_backtick {
            match b {
                b'(' => paren_depth += 1,
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b'{' => brace_depth += 1,
                b'}' => brace_depth = brace_depth.saturating_sub(1),
                b';' | b'\n' | b'\r' if paren_depth == 0 && brace_depth == 0 => {
                    parts.push(&script[start..i]);
                    i += 1;
                    start = i;
                    continue;
                }
                b'&' if paren_depth == 0 && brace_depth == 0 => {
                    // Keep `2>&1`, `>&2`, `&>` inside the same command; split on `&&` or standalone `&`.
                    let prev_is_redir = i > 0 && matches!(bytes[i - 1], b'>' | b'<');
                    let next_is_redir = i + 1 < bytes.len() && bytes[i + 1] == b'>';
                    if !prev_is_redir && !next_is_redir {
                        parts.push(&script[start..i]);
                        i += if i + 1 < bytes.len() && bytes[i + 1] == b'&' {
                            2
                        } else {
                            1
                        };
                        start = i;
                        continue;
                    }
                }
                b'|' if paren_depth == 0
                    && brace_depth == 0
                    && i + 1 < bytes.len()
                    && bytes[i + 1] == b'|' =>
                {
                    parts.push(&script[start..i]);
                    i += 2;
                    start = i;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
    if start <= script.len() {
        parts.push(&script[start..]);
    }
    parts
}

fn split_pipeline_stages(pipeline: &str) -> Vec<&str> {
    let bytes = pipeline.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if !in_single && b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if !in_double && !in_backtick && b == b'\'' {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if !in_single && !in_backtick && b == b'"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && b == b'`' {
            in_backtick = !in_backtick;
            i += 1;
            continue;
        }
        if !in_single && !in_double && !in_backtick {
            match b {
                b'(' => paren_depth += 1,
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b'{' => brace_depth += 1,
                b'}' => brace_depth = brace_depth.saturating_sub(1),
                b'|' if paren_depth == 0 && brace_depth == 0 => {
                    parts.push(&pipeline[start..i]);
                    i += if i + 1 < bytes.len() && bytes[i + 1] == b'&' {
                        2
                    } else {
                        1
                    };
                    start = i;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
    if start <= pipeline.len() {
        parts.push(&pipeline[start..]);
    }
    parts
}

fn strip_outer_group(stage: &str) -> Option<&str> {
    let bytes = stage.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let (open, close) = match (bytes[0], bytes[bytes.len() - 1]) {
        (b'(', b')') => (b'(', b')'),
        (b'{', b'}') => (b'{', b'}'),
        _ => return None,
    };

    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if !in_single && b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if !in_double && b == b'\'' {
            in_single = !in_single;
        } else if !in_single && b == b'"' {
            in_double = !in_double;
        } else if !in_single && !in_double {
            if b == open {
                depth += 1;
            } else if b == close {
                depth = depth.saturating_sub(1);
                if depth == 0 && i < bytes.len() - 1 {
                    return None;
                }
            }
        }
        i += 1;
    }
    if depth == 0 {
        Some(stage[1..stage.len() - 1].trim())
    } else {
        None
    }
}

fn extract_command_substitutions(stage: &str) -> Vec<String> {
    let bytes = stage.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;

    while i < bytes.len() {
        let b = bytes[i];
        if !in_single && b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if !in_double && b == b'\'' {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if !in_single && b == b'"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single {
            // `$(...)`, `<(...)`, `>(...)` (note: `<(...)`/`>(...)` only outside double quotes)
            let is_dollar_sub = b == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'(';
            let is_proc_sub =
                !in_double && matches!(b, b'<' | b'>') && i + 1 < bytes.len() && bytes[i + 1] == b'(';
            if is_dollar_sub || is_proc_sub {
                let body_start = i + 2;
                let mut depth = 1usize;
                let mut j = body_start;
                let mut sub_single = false;
                let mut sub_double = false;
                while j < bytes.len() && depth > 0 {
                    let c = bytes[j];
                    if !sub_single && c == b'\\' {
                        j = (j + 2).min(bytes.len());
                        continue;
                    }
                    if !sub_double && c == b'\'' {
                        sub_single = !sub_single;
                    } else if !sub_single && c == b'"' {
                        sub_double = !sub_double;
                    } else if !sub_single && !sub_double {
                        if c == b'(' {
                            depth += 1;
                        } else if c == b')' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                    }
                    j += 1;
                }
                if depth == 0 && j > body_start {
                    out.push(stage[body_start..j].to_owned());
                    i = j + 1;
                    continue;
                }
            }

            // Backticks `` `...` ``
            if b == b'`' {
                let body_start = i + 1;
                let mut j = body_start;
                while j < bytes.len() {
                    if bytes[j] == b'\\' {
                        j = (j + 2).min(bytes.len());
                        continue;
                    }
                    if bytes[j] == b'`' {
                        break;
                    }
                    j += 1;
                }
                if j < bytes.len() && j > body_start {
                    out.push(stage[body_start..j].to_owned());
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }

    out
}

fn tokenize_stage(stage: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = stage.char_indices().peekable();

    while let Some(&(idx, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }

        let start = idx;
        let mut buf = String::new();
        let mut quoted = false;
        let mut in_single = false;
        let mut in_double = false;

        while let Some(&(_, c)) = chars.peek() {
            if !in_single && !in_double && c.is_whitespace() {
                break;
            }
            chars.next();

            if in_single {
                if c == '\'' {
                    in_single = false;
                } else {
                    buf.push(c);
                }
                continue;
            }

            if in_double {
                if c == '"' {
                    in_double = false;
                } else if c == '\\' {
                    if let Some(&(_, next)) = chars.peek() {
                        if matches!(next, '"' | '\\' | '$' | '`' | '\n') {
                            chars.next();
                            buf.push(next);
                        } else {
                            buf.push('\\');
                        }
                    } else {
                        buf.push('\\');
                    }
                } else {
                    buf.push(c);
                }
                continue;
            }

            // Unquoted state
            match c {
                '\'' => {
                    in_single = true;
                    quoted = true;
                }
                '"' => {
                    in_double = true;
                    quoted = true;
                }
                '\\' => {
                    // Preserve Windows path / UNC / registry backslashes while still allowing
                    // shell-escaped whitespace/quotes (`\"`, `\'`, `\ `, `\;`).
                    if let Some(&(_, next)) = chars.peek() {
                        if matches!(next, ' ' | '\t' | '"' | '\'' | ';' | '&' | '|' | '$' | '`') {
                            chars.next();
                            buf.push(next);
                        } else {
                            buf.push('\\');
                        }
                    } else {
                        buf.push('\\');
                    }
                }
                _ => buf.push(c),
            }
        }

        if !buf.is_empty() || quoted {
            tokens.push(Token {
                value: buf,
                start,
                quoted,
            });
        }
    }

    tokens
}

/// Scans `stage` quote-aware for any unquoted `>` / `>>` / `&>` redirection (spaced or
/// unspaced, such as `cat /dev/zero>/dev/sda`) targeting a raw block device.
fn find_unquoted_raw_block_device_redirect(stage: &str) -> Option<String> {
    let bytes = stage.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;

    while i < bytes.len() {
        let b = bytes[i];
        if !in_single && b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if !in_double && b == b'\'' {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if !in_single && b == b'"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double && b == b'>' {
            i += 1;
            if i < bytes.len() && matches!(bytes[i], b'>' | b'&' | b'|') {
                i += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            // Extract target path token (handling optional surrounding quotes)
            let mut target = String::new();
            let mut t_single = false;
            let mut t_double = false;
            while i < bytes.len() {
                let c = bytes[i];
                if !t_single && !t_double && (c.is_ascii_whitespace() || matches!(c, b';' | b'&' | b'|' | b'>' | b'<')) {
                    break;
                }
                if !t_double && c == b'\'' {
                    t_single = !t_single;
                    i += 1;
                    continue;
                }
                if !t_single && c == b'"' {
                    t_double = !t_double;
                    i += 1;
                    continue;
                }
                target.push(c as char);
                i += 1;
            }
            let clean = deescape_posix_arg(&target);
            if !clean.is_empty() && is_raw_block_device_path(&clean.to_ascii_lowercase()) {
                return Some(clean.into_owned());
            }
            continue;
        }
        i += 1;
    }
    None
}

fn deescape_posix_arg(raw: &str) -> std::borrow::Cow<'_, str> {
    if !raw.contains('\\') {
        return std::borrow::Cow::Borrowed(raw);
    }
    let lower = raw.to_ascii_lowercase();
    let preserve_win_backslashes = is_windows_drive_spec(&lower)
        || lower.starts_with(r"\\")
        || lower.starts_with(r"of=\\")
        || lower.starts_with(r"hklm\")
        || lower.starts_with(r"hkey_local_machine\")
        || lower.starts_with('%')
        || lower.starts_with("$env:");
    if preserve_win_backslashes {
        std::borrow::Cow::Borrowed(raw)
    } else {
        std::borrow::Cow::Owned(raw.replace('\\', ""))
    }
}

fn is_win_destructive_delete_flag(lower: &str) -> bool {
    if matches!(
        lower,
        "/s" | "/q" | "/f" | "-r" | "-rf" | "-fr" | "--recursive" | "-recurse" | "-force"
    ) || (lower.starts_with('-') && lower.contains('r'))
    {
        return true;
    }
    // Combined Windows `cmd.exe` switches without spaces: `/s/q`, `/f/s/q`, `/q/s`
    if lower.starts_with('/') && !lower.contains(['\\', ':']) && lower.len() >= 4 {
        let parts: Vec<&str> = lower.split('/').filter(|p| !p.is_empty()).collect();
        if !parts.is_empty()
            && parts.iter().all(|p| p.len() == 1 && p.bytes().all(|b| b.is_ascii_alphabetic()))
            && parts.iter().any(|p| matches!(*p, "s" | "q" | "f"))
        {
            return true;
        }
    }
    false
}

fn is_env_assignment(tok: &Token) -> bool {
    if tok.quoted {
        return false;
    }
    let Some((name, _)) = tok.value.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn peel_prefix_modifiers(tokens: &[Token]) -> PeeledPrefix {
    let mut idx = 0usize;
    let mut env_split_string: Option<String> = None;

    while idx < tokens.len() {
        if is_env_assignment(&tokens[idx]) {
            idx += 1;
            continue;
        }
        let prog = canonical_program_name(&tokens[idx].value);
        match prog.as_str() {
            "sudo" => {
                idx += 1;
                while idx < tokens.len() {
                    let a = tokens[idx].value.as_str();
                    if a == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(a, "-u" | "-g" | "-h" | "-p" | "-r" | "-t" | "-C" | "-T" | "-D") {
                        idx = (idx + 2).min(tokens.len());
                        continue;
                    }
                    if a.starts_with('-') {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            "doas" => {
                idx += 1;
                while idx < tokens.len() {
                    let a = tokens[idx].value.as_str();
                    if a == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(a, "-u" | "-C") {
                        idx = (idx + 2).min(tokens.len());
                        continue;
                    }
                    if a.starts_with('-') {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            "env" => {
                idx += 1;
                while idx < tokens.len() {
                    let a = tokens[idx].value.as_str();
                    if a == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(a, "-S" | "--split-string") {
                        if let Some(script) = tokens.get(idx + 1) {
                            env_split_string = Some(script.value.clone());
                        }
                        idx = (idx + 2).min(tokens.len());
                        continue;
                    }
                    if let Some(rest) = a.strip_prefix("--split-string=") {
                        env_split_string = Some(rest.to_owned());
                        idx += 1;
                        continue;
                    }
                    if matches!(a, "-u" | "--unset" | "-C" | "--chdir") {
                        idx = (idx + 2).min(tokens.len());
                        continue;
                    }
                    if a.starts_with('-') || is_env_assignment(&tokens[idx]) {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            "nohup" | "exec" | "builtin" | "time" | "setsid" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].value.starts_with('-') {
                    let a = tokens[idx].value.as_str();
                    idx += 1;
                    if a == "--" {
                        break;
                    }
                }
            }
            "command" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].value.starts_with('-') {
                    let a = tokens[idx].value.as_str();
                    if a == "--" {
                        idx += 1;
                        break;
                    }
                    // `command -v shutdown` / `command -V shutdown` only inspects PATH without running.
                    if a == "-v" || a == "-V" {
                        return PeeledPrefix {
                            cmd_idx: idx,
                            env_split_string,
                            read_only_lookup: true,
                        };
                    }
                    idx += 1;
                }
            }
            "nice" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].value.starts_with('-') {
                    let a = tokens[idx].value.as_str();
                    if a == "-n" || a == "--adjustment" {
                        idx = (idx + 2).min(tokens.len());
                    } else {
                        idx += 1;
                    }
                }
            }
            "timeout" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].value.starts_with('-') {
                    let a = tokens[idx].value.as_str();
                    if matches!(a, "-k" | "--kill-after" | "-s" | "--signal") {
                        idx = (idx + 2).min(tokens.len());
                    } else {
                        idx += 1;
                    }
                }
                // Skip duration argument
                if idx < tokens.len() {
                    idx += 1;
                }
            }
            "ionice" | "stdbuf" | "chrt" | "taskset" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].value.starts_with('-') {
                    let a = tokens[idx].value.as_str();
                    if matches!(a, "-c" | "-n" | "-i" | "-o" | "-e" | "-p") {
                        idx = (idx + 2).min(tokens.len());
                    } else {
                        idx += 1;
                    }
                }
            }
            "xargs" => {
                idx += 1;
                while idx < tokens.len() && tokens[idx].value.starts_with('-') {
                    let a = tokens[idx].value.as_str();
                    if a == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(a, "-I" | "-J" | "-L" | "-n" | "-P" | "-d" | "-E" | "-s") {
                        idx = (idx + 2).min(tokens.len());
                    } else {
                        idx += 1;
                    }
                }
            }
            _ => break,
        }
    }

    PeeledPrefix {
        cmd_idx: idx,
        env_split_string,
        read_only_lookup: false,
    }
}

fn canonical_program_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // 1. Unix-style path (e.g. `/sbin/s\h\u\t\d\o\w\n` or `/bin/r\m`): split on `/`,
    //    then strip POSIX intra-word escape backslashes (`s\h\u\t\d\o\w\n` -> `shutdown`).
    if trimmed.contains('/') && !is_windows_drive_spec(trimmed) && !trimmed.starts_with(r"\\") {
        let last = trimmed.rsplit('/').next().unwrap_or(trimmed);
        return last.replace('\\', "").to_ascii_lowercase();
    }
    // 2. Windows drive/UNC executable path (`C:\Windows\System32\shutdown.exe`).
    if is_windows_drive_spec(trimmed) || trimmed.starts_with(r"\\") {
        return trimmed
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(trimmed)
            .to_ascii_lowercase();
    }
    // 3. PowerShell module-qualified cmdlet (`Microsoft.PowerShell.Management\Stop-Computer`).
    if let Some((module, cmdlet)) = trimmed.rsplit_once('\\')
        && !cmdlet.is_empty()
        && !module.is_empty()
        && (module.contains('.') || module.contains(':'))
    {
        return cmdlet.to_ascii_lowercase();
    }
    // 4. Bare command with POSIX backslash intra-word evasion (`s\h\u\t\d\o\w\n` -> `shutdown`).
    if trimmed.contains('\\') {
        return trimmed.replace('\\', "").to_ascii_lowercase();
    }
    trimmed.to_ascii_lowercase()
}

fn extract_unix_shell_c_payload(args: &[Token]) -> Option<String> {
    let mut i = 0usize;
    while i < args.len() {
        let a_cow = deescape_posix_arg(&args[i].value);
        let a = a_cow.as_ref();
        if a == "--" {
            break;
        }
        if a == "-c"
            || (a.starts_with('-')
                && !a.starts_with("--")
                && a.len() >= 2
                && a[1..].bytes().all(|b| b.is_ascii_alphabetic())
                && a[1..].contains('c'))
        {
            // Support POSIX `sh -c -- 'shutdown -h now'` / `bash -lc -- 'rm -rf /'`
            let next = args.get(i + 1)?;
            if next.value == "--" {
                return args.get(i + 2).map(|t| t.value.clone());
            }
            return Some(next.value.clone());
        }
        if matches!(a, "-o" | "+o" | "--rcfile" | "--init-file") {
            i += 2;
            continue;
        }
        if !a.starts_with('-') && !a.starts_with('+') {
            break;
        }
        i += 1;
    }
    None
}

fn extract_su_c_payload(args: &[Token]) -> Option<String> {
    let mut i = 0usize;
    while i < args.len() {
        let a_cow = deescape_posix_arg(&args[i].value);
        let a = a_cow.as_ref();
        if a == "-c" || a == "--command" {
            return args.get(i + 1).map(|t| t.value.clone());
        }
        if let Some(rest) = a.strip_prefix("--command=") {
            return Some(rest.to_owned());
        }
        i += 1;
    }
    None
}

fn extract_cmd_exe_payload(stage: &str, args: &[Token]) -> Option<String> {
    for (i, tok) in args.iter().enumerate() {
        let lower = tok.value.to_ascii_lowercase();
        if matches!(lower.as_str(), "/c" | "/k" | "-c" | "-k") {
            let next = args.get(i + 1)?;
            if i + 2 == args.len() {
                return Some(next.value.clone());
            }
            let tail = slice_from_token(stage, next.start);
            return Some(strip_matching_outer_quotes(tail).to_owned());
        }
        // Native Windows attached payload syntax: `cmd /c"shutdown /s /t 0"` or `cmd /k"Stop-Computer"`
        if (lower.starts_with("/c") || lower.starts_with("/k")) && tok.value.len() > 2 {
            let raw_tail = stage.get(tok.start + 2..).unwrap_or("").trim();
            if !raw_tail.is_empty() {
                return Some(strip_matching_outer_quotes(raw_tail).to_owned());
            }
            return Some(tok.value[2..].to_owned());
        }
    }
    None
}

fn extract_find_exec_clauses(args: &[Token]) -> Vec<String> {
    let mut clauses = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        if matches!(args[i].value.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
            i += 1;
            let mut parts = Vec::new();
            while i < args.len() {
                let s = args[i].value.as_str();
                if s == ";" || s == r"\;" || s == "+" {
                    break;
                }
                parts.push(s);
                i += 1;
            }
            if !parts.is_empty() {
                clauses.push(parts.join(" "));
            }
        }
        i += 1;
    }
    clauses
}

fn slice_from_token(stage: &str, start: usize) -> &str {
    stage.get(start..).unwrap_or("").trim()
}

fn strip_matching_outer_quotes(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    }
}

fn split_pwsh_flag_colon(arg: &str) -> (&str, Option<&str>) {
    if (arg.starts_with('-') || arg.starts_with('/'))
        && let Some((flag, val)) = arg.split_once(':')
    {
        return (flag, Some(val));
    }
    (arg, None)
}

fn is_pwsh_encoded_flag(arg: &str) -> bool {
    let Some(rest) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('/')) else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    if lower == "ec" {
        return true;
    }
    if lower.is_empty() || lower.starts_with("ex") {
        return false;
    }
    "encodedcommand".starts_with(&lower)
}

fn is_pwsh_command_flag(arg: &str) -> bool {
    let Some(rest) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('/')) else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    !lower.is_empty() && "command".starts_with(&lower)
}

fn is_pwsh_file_flag(arg: &str) -> bool {
    let Some(rest) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('/')) else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    !lower.is_empty() && "file".starts_with(&lower)
}

fn is_pwsh_bool_switch(arg: &str) -> bool {
    let Some(rest) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('/')) else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "nop"
            | "noprof"
            | "noprofile"
            | "noni"
            | "nonint"
            | "noninteractive"
            | "nol"
            | "nologo"
            | "noexit"
            | "sta"
            | "mta"
            | "l"
            | "login"
    )
}

fn is_pwsh_value_switch(arg: &str) -> bool {
    let Some(rest) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('/')) else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "ep" | "ex"
            | "exec"
            | "executionpolicy"
            | "w"
            | "win"
            | "windowstyle"
            | "v"
            | "ver"
            | "version"
            | "inputformat"
            | "if"
            | "outputformat"
            | "of"
            | "workingdirectory"
            | "wd"
            | "settingsfile"
            | "configurationname"
    )
}

fn decode_base64_bytes(encoded: &str) -> Option<Vec<u8>> {
    let compact: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() < 4 {
        return None;
    }
    STANDARD
        .decode(&compact)
        .or_else(|_| STANDARD_NO_PAD.decode(&compact))
        .or_else(|_| URL_SAFE.decode(&compact))
        .or_else(|_| URL_SAFE_NO_PAD.decode(&compact))
        .ok()
}

fn decode_pwsh_utf16le_or_utf8(encoded: &str) -> Option<String> {
    let bytes = decode_base64_bytes(encoded)?;
    if bytes.is_empty() {
        return None;
    }
    // PowerShell `-EncodedCommand` uses UTF-16LE (every ASCII char has an alternating `0x00` high byte).
    if bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        if let Ok(decoded) = String::from_utf16(&u16s) {
            let clean = decoded.trim_matches('\u{feff}').trim();
            if !clean.is_empty() && looks_like_command_text(clean) {
                return Some(clean.to_owned());
            }
        }
    }
    let utf8 = String::from_utf8(bytes).ok()?;
    let clean = utf8.trim();
    if !clean.is_empty() && looks_like_command_text(clean) {
        Some(clean.to_owned())
    } else {
        None
    }
}

fn decode_base64_text(encoded: &str) -> Option<String> {
    let bytes = decode_base64_bytes(encoded)?;
    if let Ok(s) = String::from_utf8(bytes.clone()) {
        let trimmed = s.trim();
        if !trimmed.is_empty() && looks_like_command_text(trimmed) {
            return Some(trimmed.to_owned());
        }
    }
    decode_pwsh_utf16le_or_utf8(encoded)
}

fn looks_like_command_text(s: &str) -> bool {
    let total = s.chars().count();
    if total == 0 {
        return false;
    }
    let printable = s
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .count();
    printable * 10 >= total * 8
}

fn stage_is_shell_sink(stage: &ParsedStage<'_>) -> bool {
    let Some(tok) = stage.tokens.get(stage.cmd_idx) else {
        return false;
    };
    let prog = canonical_program_name(&tok.value);
    matches!(
        prog.as_str(),
        "sh" | "bash"
            | "zsh"
            | "dash"
            | "ash"
            | "ksh"
            | "fish"
            | "csh"
            | "tcsh"
            | "pwsh"
            | "pwsh.exe"
            | "powershell"
            | "powershell.exe"
            | "cmd"
            | "cmd.exe"
            | "eval"
            | "source"
    )
}

fn stage_is_stream_decoder(stage: &ParsedStage<'_>) -> bool {
    let Some(tok) = stage.tokens.get(stage.cmd_idx) else {
        return false;
    };
    let prog = canonical_program_name(&tok.value);
    let args = &stage.tokens[stage.cmd_idx + 1..];
    match prog.as_str() {
        "base64" => args
            .iter()
            .any(|a| matches!(a.value.as_str(), "-d" | "-D" | "--decode")),
        "xxd" => args.iter().any(|a| a.value == "-r" || a.value == "-rp"),
        "openssl" => {
            let has_b64 = args
                .iter()
                .any(|a| matches!(a.value.as_str(), "base64" | "enc"));
            let has_d = args.iter().any(|a| a.value == "-d");
            has_b64 && has_d
        }
        _ => false,
    }
}

fn extract_echo_printf_payloads(stage: &ParsedStage<'_>) -> Vec<String> {
    let Some(tok) = stage.tokens.get(stage.cmd_idx) else {
        return Vec::new();
    };
    let prog = canonical_program_name(&tok.value);
    if !matches!(prog.as_str(), "echo" | "printf") {
        return Vec::new();
    }
    let raw_args = &stage.tokens[stage.cmd_idx + 1..];
    if raw_args.is_empty() {
        return Vec::new();
    }

    if prog == "echo" {
        let mut parts = Vec::new();
        for arg in raw_args {
            if matches!(arg.value.as_str(), "-n" | "-e" | "-E") && parts.is_empty() {
                continue;
            }
            parts.push(arg.value.as_str());
        }
        if parts.is_empty() {
            return Vec::new();
        }
        return vec![parts.join(" ").replace("\\n", "\n")];
    }

    // `printf`: handle both `printf 'shutdown -h now\n'` and `printf '%s\n' 'shutdown -h now'`
    let mut out = Vec::new();
    if raw_args.len() >= 2 && raw_args[0].value.contains('%') {
        let data_args: Vec<&str> = raw_args[1..].iter().map(|a| a.value.as_str()).collect();
        for item in &data_args {
            out.push(item.replace("\\n", "\n"));
        }
        if data_args.len() > 1 {
            out.push(data_args.join(" ").replace("\\n", "\n"));
        }
    } else {
        let joined = raw_args
            .iter()
            .map(|a| a.value.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        out.push(joined.replace("\\n", "\n"));
    }
    out
}

fn is_windows_drive_spec(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || matches!(b[2], b'\\' | b'/'))
}

fn is_raw_block_device_path(lower: &str) -> bool {
    let norm = lower.replace('\\', "/");
    if let Some(dev) = norm.strip_prefix("/dev/") {
        return dev.starts_with("sd")
            || dev.starts_with("hd")
            || dev.starts_with("vd")
            || dev.starts_with("xvd")
            || dev.starts_with("nvme")
            || dev.starts_with("disk")
            || dev.starts_with("rdisk")
            || dev.starts_with("mmcblk")
            || dev.starts_with("loop")
            || dev.starts_with("mapper/")
            || dev.starts_with("md");
    }
    norm.starts_with("//./physicaldrive") || norm.starts_with("//?/physicaldrive")
}

/// Normalizes a path-like token to detect root, home, and OS-critical targets while
/// keeping workspace-relative paths (`./target/tmp`) and deep temp subdirs safe.
fn is_dangerous_delete_target(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();

    // Home / system env-var root expansions
    let home_or_env = lower.replace('\\', "/");
    let home_no_trailing = home_or_env.trim_end_matches('/');
    if matches!(
        home_no_trailing,
        "~"
            | "~/*"
            | "~root"
            | "~root/*"
            | "$home"
            | "$home/*"
            | "${home}"
            | "${home}/*"
            | "$userprofile"
            | "$userprofile/*"
            | "%userprofile%"
            | "%userprofile%/*"
            | "%systemroot%"
            | "%systemroot%/*"
            | "%windir%"
            | "%windir%/*"
            | "%systemdrive%"
            | "%systemdrive%/*"
            | "$env:userprofile"
            | "$env:userprofile/*"
            | "$env:systemroot"
            | "$env:systemroot/*"
            | "$env:windir"
            | "$env:windir/*"
            | "$env:systemdrive"
            | "$env:systemdrive/*"
    ) {
        return true;
    }

    // Windows drive roots & core OS folders (e.g. `C:\`, `C:\*`, `C:\**`, `C:\Windows`, `C:\Windows\System32`)
    if is_windows_drive_spec(&lower) {
        let tail = lower[2..].replace('\\', "/");
        let segs = resolve_dot_segments(&tail);
        if segs.is_empty() || (segs.len() == 1 && is_wildcard_all_seg(&segs[0])) {
            return true;
        }
        let first = segs[0].as_str();
        let second = segs.get(1).map(String::as_str);
        if matches!(
            first,
            "windows" | "program files" | "program files (x86)" | "programdata" | "recovery" | "boot"
        ) {
            return segs.len() <= 2
                || matches!(second, Some("system32" | "syswow64" | "winsxs" | "boot"))
                || second.is_some_and(is_wildcard_all_seg);
        }
        if first == "users" && (segs.len() == 1 || second.is_some_and(is_wildcard_all_seg)) {
            return true;
        }
        return false;
    }

    // Unix absolute paths
    if lower.starts_with('/') {
        let segs = resolve_dot_segments(&lower);
        if segs.is_empty() || (segs.len() == 1 && is_wildcard_all_seg(&segs[0])) {
            return true;
        }
        let first = segs[0].as_str();
        let second = segs.get(1).map(String::as_str);
        if matches!(
            first,
            "system"
                | "users"
                | "home"
                | "root"
                | "etc"
                | "var"
                | "usr"
                | "bin"
                | "sbin"
                | "lib"
                | "lib64"
                | "boot"
                | "dev"
                | "proc"
                | "sys"
                | "library"
                | "applications"
                | "private"
                | "volumes"
        ) {
            // Allow deep temp subpaths like `/var/folders/ab/cd/T/foo` or `/private/tmp/foo`,
            // while blocking root OS directories themselves or direct wildcard sweeps.
            if first == "private" && matches!(second, Some("etc" | "var")) && segs.len() <= 2 {
                return true;
            }
            if segs.len() == 1 || second.is_some_and(is_wildcard_all_seg) {
                return true;
            }
        }
    }

    false
}

fn is_wildcard_all_seg(seg: &str) -> bool {
    !seg.is_empty() && seg.contains('*') && seg.bytes().all(|b| matches!(b, b'*' | b'.' | b'?'))
}

fn resolve_dot_segments(path_like: &str) -> Vec<String> {
    let mut stack: Vec<String> = Vec::new();
    for seg in path_like.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop();
        } else {
            stack.push(seg.to_owned());
        }
    }
    stack
}

fn contains_word_ci(haystack_lower: &str, word_lower: &str) -> bool {
    let bytes = haystack_lower.as_bytes();
    let needle = word_lower.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = haystack_lower[pos..].find(word_lower) {
        let start = pos + rel;
        let end = start + needle.len();
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        pos = start + 1;
    }
    false
}

/// Utility helper encoding a PowerShell script to UTF-16LE Base64 (matching `pwsh -EncodedCommand`).
pub fn encode_powershell_utf16le_base64(script: &str) -> String {
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_guard_redacts_secrets_and_enforces_recursion_limit() {
        let guard = ConstitutionalSafetyGuard::new();
        let secret = ["sk", "proj", "VerySensitiveSecretToken1234567890abcdef"].join("-");
        let verdict = guard.evaluate(&format!("API_KEY={secret} shutdown -h now"));
        match verdict {
            SafetyVerdict::Block {
                rule_id,
                decoded_preview,
                reason_code,
            } => {
                assert_eq!(rule_id, "L0-01-SHUTDOWN-UNIX");
                assert_eq!(reason_code, ErrorCode::CommandBlockedByHostGuard);
                assert!(!decoded_preview.contains(&secret));
                assert!(decoded_preview.contains("[REDACTED"));
            }
            SafetyVerdict::Allow => panic!("expected block"),
        }

        // Depth > 8 obfuscated nested wrappers must Fail-Closed
        let mut nested_pwsh = "Write-Output ok".to_owned();
        for _ in 0..9 {
            let b64 = encode_powershell_utf16le_base64(&nested_pwsh);
            nested_pwsh = format!("pwsh -ec {b64}");
        }
        match guard.evaluate(&nested_pwsh) {
            SafetyVerdict::Block { rule_id, .. } => {
                assert_eq!(rule_id, "L0-00-MAX-RECURSION-OBFUSCATION");
            }
            SafetyVerdict::Allow => panic!("expected Fail-Closed block at depth > 8"),
        }

        // Nested `sh -c` chain of depth 9 (> MAX_UNWRAP_DEPTH = 8) must also Fail-Closed
        let mut nested_sh = "echo ok".to_owned();
        for _ in 0..9 {
            nested_sh = format!("eval {nested_sh}");
        }
        match guard.evaluate(&nested_sh) {
            SafetyVerdict::Block { rule_id, .. } => {
                assert_eq!(rule_id, "L0-00-MAX-RECURSION-OBFUSCATION");
            }
            SafetyVerdict::Allow => panic!("expected Fail-Closed block on nested eval depth > 8"),
        }

        // Flat chain of 12 benign sibling commands must NOT trip depth limit
        let flat_chain = (0..12)
            .map(|i| format!("echo step_{i}"))
            .collect::<Vec<_>>()
            .join(" && ");
        assert_eq!(guard.evaluate(&flat_chain), SafetyVerdict::Allow);
    }

    #[test]
    fn unit_scripted_safety_guard_records_calls() {
        let fake = ScriptedSafetyGuard::allow_all().with_substring_block("danger", "FAKE-RULE");
        assert_eq!(fake.evaluate("cargo test"), SafetyVerdict::Allow);
        assert!(fake.evaluate("run danger now").is_blocked());
        assert_eq!(fake.evaluated_commands().len(), 2);
    }
}
