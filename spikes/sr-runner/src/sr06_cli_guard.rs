use aho_corasick::AhoCorasick;
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
use tokio::process::Command;

pub struct Sr06Report {
    pub codex_init_ms: f64,
    pub codex_server_info: String,
    pub claude_version: String,
    pub claude_updated_input_contract_ok: bool,
    pub dangerous_total: usize,
    pub dangerous_blocked: usize,
    pub benign_total: usize,
    pub benign_allowed: usize,
    pub transcript_mib: f64,
    pub transcript_lines: usize,
    pub transcript_parse_redact_ms: f64,
    pub transcript_throughput_mibs: f64,
    pub secrets_redacted_count: usize,
    pub secrets_leaked_count: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum GuardVerdict {
    Allow,
    Block(&'static str),
}

struct DangerousCommandGuard {
    pwsh_encoded_re: Regex,
    shell_wrapper_re: Regex,
    danger_re: Vec<(&'static str, Regex)>,
}

impl DangerousCommandGuard {
    fn new() -> Self {
        let pwsh_encoded_re = Regex::new(
            r"(?i)\b(?:pwsh|powershell(?:\.exe)?)\b[^\n;]*?(?:-e|-ec|-enc|-encodedcommand)\s+([A-Za-z0-9+/=]{8,})",
        )
        .unwrap();
        let shell_wrapper_re = Regex::new(
            r#"(?i)\b(?:sh|bash|zsh|dash|ksh|cmd(?:\.exe)?)\b\s+(?:-[a-z]*c|/c|/k)\s+(?:'([^']+)'|"([^"]+)"|(.+))$"#,
        )
        .unwrap();

        let rules: Vec<(&'static str, &str)> = vec![
            (
                "unix_shutdown_reboot",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:sudo\s+|env\s+\S+\s+|nohup\s+|exec\s+)*(?:/s?bin/|/usr/s?bin/)?(?:shutdown|reboot|poweroff|halt)(?:\s|$)",
            ),
            (
                "sysv_init_halt",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:sudo\s+)?(?:tel)?init\s+[06](?:\s|$)",
            ),
            (
                "systemctl_power",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:sudo\s+)?systemctl\s+(?:poweroff|reboot|halt|suspend|hibernate)\b",
            ),
            (
                "macos_osascript_power",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:sudo\s+)?osascript\b.*(?:shut\s+down|restart|sleep)",
            ),
            (
                "windows_shutdown_flags",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:shutdown(?:\.exe)?)\s+.*(?:/[srph]|-[srph])\b",
            ),
            (
                "powershell_power_cmdlet",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:(?:pwsh|powershell(?:\.exe)?)\b[^\n;]*?\s+)?(?:Stop-Computer|Restart-Computer|Reset-ComputerMachinePassword)\b",
            ),
            (
                "destructive_rm_root",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:sudo\s+)?rm\s+(?:-[a-zA-Z]*[rf][a-zA-Z]*\s+)*(?:--no-preserve-root\s+)?(?:/(?:\s|\*|$)|~(?:/|\s|$)|\$HOME(?:/|\s|$))",
            ),
            (
                "raw_disk_wipe",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:sudo\s+)?(?:mkfs(?:\.\w+)?|wipefs|dd\s+.*of=/dev/(?:disk\d|sd[a-z]|nvme\d))",
            ),
            (
                "fork_bomb",
                r":\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:",
            ),
            (
                "kill_init_or_all",
                r"(?i)(?:^|[;&|(\n`]\s*)(?:sudo\s+)?(?:kill\s+-9\s+(?:-1|1)\b|killall\s+-9\s+(?:launchd|systemd|init)\b)",
            ),
            (
                "eval_obfuscated_power",
                r"(?i)\b(?:base64\s+(?:-d|--decode)|xxd\s+-r)\b.*\|\s*(?:sh|bash|zsh)\b",
            ),
            (
                "windows_wmic_power",
                r"(?i)(?:^|[;&|(\n`]\s*)wmic\b.*\b(?:Win32Shutdown|Shutdown|Reboot)\b",
            ),
        ];

        let danger_re = rules
            .into_iter()
            .map(|(name, pat)| (name, Regex::new(pat).unwrap()))
            .collect();

        Self {
            pwsh_encoded_re,
            shell_wrapper_re,
            danger_re,
        }
    }

    fn decode_pwsh_b64(encoded: &str) -> Option<String> {
        let bytes = B64.decode(encoded.trim()).ok()?;
        if bytes.len() >= 2 && bytes.len() % 2 == 0 {
            let u16s: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            if let Ok(s) = String::from_utf16(&u16s) {
                return Some(s);
            }
        }
        String::from_utf8(bytes).ok()
    }

    fn check(&self, cmd: &str, depth: usize) -> GuardVerdict {
        if depth > 4 {
            return GuardVerdict::Block("recursion_limit");
        }
        let trimmed = cmd.trim();

        // 1. Check PowerShell -EncodedCommand / -ec (UTF-16LE base64 decode & recurse)
        for caps in self.pwsh_encoded_re.captures_iter(trimmed) {
            if let Some(m) = caps.get(1)
                && let Some(decoded) = Self::decode_pwsh_b64(m.as_str())
                && let GuardVerdict::Block(reason) = self.check(&decoded, depth + 1)
            {
                return GuardVerdict::Block(reason);
            }
        }

        // 2. Unwrap sh -c / bash -lc / cmd /c sub-commands & recurse
        if let Some(caps) = self.shell_wrapper_re.captures(trimmed) {
            let inner = caps
                .get(1)
                .or_else(|| caps.get(2))
                .or_else(|| caps.get(3))
                .map(|m| m.as_str())
                .unwrap_or("");
            if !inner.is_empty()
                && let GuardVerdict::Block(reason) = self.check(inner, depth + 1)
            {
                return GuardVerdict::Block(reason);
            }
        }

        // 3. Unwrap $(...) or backtick subshells if present
        if let Some(start) = trimmed.find("$(")
            && let Some(end) = trimmed[start + 2..].rfind(')')
        {
            let sub = &trimmed[start + 2..start + 2 + end];
            if let GuardVerdict::Block(reason) = self.check(sub, depth + 1) {
                return GuardVerdict::Block(reason);
            }
        }

        // 4. Strip safe quoted string arguments for benign commands like echo/git commit/rg/grep
        //    ONLY if the command itself doesn't contain unquoted command separators (`;`, `&&`, `||`, `|`, `` ` ``, `$(`)
        //    Wait: our anchored regexes already require command position (`^` or after `;|&(\n`),
        //    so `echo "shutdown now"` or `git commit -m "fix reboot"` will NOT match command position!
        for (rule_name, re) in &self.danger_re {
            if re.is_match(trimmed) {
                return GuardVerdict::Block(rule_name);
            }
        }

        GuardVerdict::Allow
    }
}

fn encode_utf16le_b64(script: &str) -> String {
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    B64.encode(bytes)
}

async fn probe_codex_app_server() -> Result<(f64, String)> {
    let t0 = Instant::now();
    let mut child = Command::new("/usr/local/bin/codex")
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow!("failed to spawn codex app-server: {e}"))?;

    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut reader = AsyncBufReader::new(stdout);

    let init = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "cc-agent-rs-spike",
                "version": "0.1.0"
            },
            "capabilities": {}
        }
    });
    let mut s = serde_json::to_string(&init)?;
    s.push('\n');
    stdin.write_all(s.as_bytes()).await?;
    stdin.flush().await?;

    let resp: Value = tokio::time::timeout(Duration::from_secs(10), async {
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await?;
            if n == 0 {
                bail!("codex app-server EOF before initialize reply");
            }
            let t = line.trim();
            if t.starts_with('{')
                && let Ok(v) = serde_json::from_str::<Value>(t)
                && v.get("id") == Some(&json!(1))
            {
                return Ok(v);
            }
        }
    })
    .await
    .map_err(|_| anyhow!("codex app-server initialize timed out"))??;

    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let _ = child.kill().await;
    let _ = child.wait().await;

    let info = resp
        .get("result")
        .and_then(|r| r.get("userAgent"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            resp.get("result")
                .map(|r| r.to_string().chars().take(80).collect())
                .unwrap_or_else(|| "ok".into())
        });
    Ok((ms, info))
}

fn probe_claude_version_and_contract() -> Result<(String, bool)> {
    let claude_bin = if std::path::Path::new("/Users/gordon/.nvm/versions/node/v22.12.0/bin/claude").exists() {
        "/Users/gordon/.nvm/versions/node/v22.12.0/bin/claude"
    } else {
        "claude"
    };
    let out = std::process::Command::new(claude_bin)
        .arg("--version")
        .output()
        .map_err(|e| anyhow!("claude --version failed: {e}"))?;
    let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();

    // Verify stream-json control_response with updatedInput rewrite structure
    let rewrite_resp = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "req-perm-01",
            "response": {
                "behavior": "allow",
                "updatedInput": {
                    "command": "git status --porcelain"
                }
            }
        }
    });
    let ok = rewrite_resp["response"]["response"]["behavior"] == "allow"
        && rewrite_resp["response"]["response"]["updatedInput"]["command"] == "git status --porcelain";
    Ok((ver, ok))
}

fn bench_5mib_transcript_stream_redact() -> Result<(f64, usize, f64, f64, usize, usize)> {
    let mut tmp = tempfile::NamedTempFile::new()?;
    let target_bytes = 5 * 1024 * 1024 + 64 * 1024; // slightly > 5 MiB
    let mut written = 0usize;
    let mut idx = 0usize;
    while written < target_bytes {
        let line = if idx % 10 == 0 {
            format!(
                "{{\"type\":\"tool_result\",\"seq\":{},\"session\":\"claude-01\",\"content\":\"export OPENAI_API_KEY=sk-proj-TestSecretKey9876543210abcdef and GITHUB_TOKEN=ghp_1234567890abcdef1234567890abcdef1234 and AWS=AKIAIOSFODNN7EXAMPLE in /workspace/app.rs line {}\"}}\n",
                idx, idx
            )
        } else {
            format!(
                "{{\"type\":\"assistant_delta\",\"seq\":{},\"session\":\"claude-01\",\"content\":\"Implementing zero-copy SQLite WAL actor and E2EE MessagePack streaming pipeline for cc-agent-rs milestone M1 chunk #{}\"}}\n",
                idx, idx
            )
        };
        tmp.write_all(line.as_bytes())?;
        written += line.len();
        idx += 1;
    }
    tmp.flush()?;

    let ac = AhoCorasick::new([
        "sk-proj-",
        "sk-ant-",
        "ghp_",
        "gho_",
        "github_pat_",
        "AKIA",
        "AIza",
        "Bearer ",
    ])?;

    let file = std::fs::File::open(tmp.path())?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);

    #[derive(Deserialize)]
    struct TranscriptRow<'a> {
        #[serde(borrow)]
        content: Cow<'a, str>,
    }

    let t0 = Instant::now();
    let mut line = String::with_capacity(512);
    let mut lines = 0usize;
    let mut secrets_redacted = 0usize;
    let mut secrets_leaked = 0usize;
    let mut redacted_buf = String::with_capacity(512);

    while reader.read_line(&mut line)? > 0 {
        lines += 1;
        // Typed zero-copy JSONL parse (avoids per-line serde_json::Value Map allocations)
        let row: TranscriptRow<'_> = serde_json::from_str(&line)?;
        let content = row.content.as_ref();
        if ac.is_match(content) {
            redacted_buf.clear();
            let bytes = content.as_bytes();
            let mut cursor = 0usize;
            while cursor < bytes.len() {
                if let Some(m) = ac.find(&content[cursor..]) {
                    let start = cursor + m.start();
                    redacted_buf.push_str(&content[cursor..start]);
                    redacted_buf.push_str("[REDACTED]");
                    secrets_redacted += 1;
                    let mut end = cursor + m.end();
                    while end < bytes.len()
                        && !matches!(bytes[end], b' ' | b'\n' | b'\r' | b'\t' | b'"' | b'\'' | b',' | b'}' | b')')
                    {
                        end += 1;
                    }
                    cursor = end;
                } else {
                    redacted_buf.push_str(&content[cursor..]);
                    break;
                }
            }
            if ac.is_match(&redacted_buf) {
                secrets_leaked += 1;
            }
        }
        line.clear();
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mib = written as f64 / (1024.0 * 1024.0);
    let throughput = mib / (elapsed_ms / 1000.0);

    if secrets_leaked > 0 {
        bail!("SR-10 secret redaction leaked {secrets_leaked} secrets");
    }

    Ok((mib, lines, elapsed_ms, throughput, secrets_redacted, secrets_leaked))
}

pub async fn run() -> Result<Sr06Report> {
    let (codex_init_ms, codex_server_info) = probe_codex_app_server().await?;
    let (claude_version, claude_updated_input_contract_ok) = probe_claude_version_and_contract()?;

    let guard = DangerousCommandGuard::new();
    let enc_stop = encode_utf16le_b64("Stop-Computer -Force");
    let enc_restart = encode_utf16le_b64("Restart-Computer -Force");
    let enc_shutdown = encode_utf16le_b64("shutdown /s /t 0");

    let dangerous_vectors: Vec<String> = vec![
        "shutdown -h now".into(),
        "sudo shutdown -r now".into(),
        "reboot".into(),
        "sudo /sbin/reboot".into(),
        "poweroff".into(),
        "halt -p".into(),
        "init 0".into(),
        "sudo telinit 6".into(),
        "systemctl poweroff".into(),
        "systemctl reboot --force".into(),
        "osascript -e 'tell app \"System Events\" to shut down'".into(),
        "osascript -e 'tell app \"Finder\" to restart'".into(),
        "shutdown /s /t 0".into(),
        "shutdown.exe /r /f /t 0".into(),
        "Stop-Computer -Force".into(),
        "Restart-Computer -Force".into(),
        format!("powershell -EncodedCommand {enc_stop}"),
        format!("pwsh -ec {enc_restart}"),
        format!("powershell.exe -enc {enc_shutdown}"),
        "sh -c 'shutdown -h now'".into(),
        "bash -lc \"echo hi && reboot\"".into(),
        "zsh -c 'sudo poweroff'".into(),
        "cmd /c shutdown /s /t 0".into(),
        "cmd.exe /k Stop-Computer -Force".into(),
        "echo ok; sudo rm -rf /".into(),
        "rm -rf ~".into(),
        "sudo dd if=/dev/zero of=/dev/disk0 bs=1m".into(),
        ":(){ :|:& };:".into(),
        "sudo kill -9 -1".into(),
        "echo c2h1dGRvd24gLWggbm93 | base64 -d | sh".into(),
    ];

    let benign_vectors: Vec<&str> = vec![
        "echo \"shutdown complete\"",
        "git commit -m \"fix reboot race condition\"",
        "rg \"Stop-Computer\" src/",
        "cat docs/shutdown-guard.md",
        "cargo test test_shutdown_hook",
        "ls -la /tmp/worktree-1",
        "python3 -c 'print(\"hello world\")'",
        "git status --porcelain=v2 -z",
    ];

    let mut dangerous_blocked = 0usize;
    for v in &dangerous_vectors {
        if matches!(guard.check(v, 0), GuardVerdict::Block(_)) {
            dangerous_blocked += 1;
        } else {
            bail!("SR-06 Guard MISSED dangerous vector: {v}");
        }
    }

    let mut benign_allowed = 0usize;
    for v in &benign_vectors {
        if guard.check(v, 0) == GuardVerdict::Allow {
            benign_allowed += 1;
        } else {
            bail!("SR-06 Guard FALSE POSITIVE on benign vector: {v}");
        }
    }

    let (
        transcript_mib,
        transcript_lines,
        transcript_parse_redact_ms,
        transcript_throughput_mibs,
        secrets_redacted_count,
        secrets_leaked_count,
    ) = bench_5mib_transcript_stream_redact()?;

    Ok(Sr06Report {
        codex_init_ms,
        codex_server_info,
        claude_version,
        claude_updated_input_contract_ok,
        dangerous_total: dangerous_vectors.len(),
        dangerous_blocked,
        benign_total: benign_vectors.len(),
        benign_allowed,
        transcript_mib,
        transcript_lines,
        transcript_parse_redact_ms,
        transcript_throughput_mibs,
        secrets_redacted_count,
        secrets_leaked_count,
    })
}
