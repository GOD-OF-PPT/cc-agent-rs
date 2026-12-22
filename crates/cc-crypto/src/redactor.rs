use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use std::borrow::Cow;

const REDACTED: &str = "[REDACTED]";
const REDACTED_PEM: &str = "[REDACTED_PRIVATE_KEY]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleKind {
    CaseSensitiveToken {
        exact_prefix: &'static str,
        min_tail: usize,
    },
    AwsAccessKey,
    BearerHeader,
    CookieHeader,
    PemBlock,
    ConnectionUri,
    KeyValueQuoted,
}

struct TriggerDef {
    literal: &'static str,
    kind: RuleKind,
}

const TRIGGERS: &[TriggerDef] = &[
    TriggerDef {
        literal: "-----BEGIN ",
        kind: RuleKind::PemBlock,
    },
    TriggerDef {
        literal: "sk-proj-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "sk-proj-",
            min_tail: 10,
        },
    },
    TriggerDef {
        literal: "sk-ant-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "sk-ant-",
            min_tail: 10,
        },
    },
    TriggerDef {
        literal: "sk-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "sk-",
            min_tail: 16,
        },
    },
    TriggerDef {
        literal: "AIza",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "AIza",
            min_tail: 20,
        },
    },
    TriggerDef {
        literal: "github_pat_",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "github_pat_",
            min_tail: 16,
        },
    },
    TriggerDef {
        literal: "ghp_",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "ghp_",
            min_tail: 16,
        },
    },
    TriggerDef {
        literal: "gho_",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "gho_",
            min_tail: 16,
        },
    },
    TriggerDef {
        literal: "ghs_",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "ghs_",
            min_tail: 16,
        },
    },
    TriggerDef {
        literal: "AKIA",
        kind: RuleKind::AwsAccessKey,
    },
    TriggerDef {
        literal: "xoxb-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "xoxb-",
            min_tail: 10,
        },
    },
    TriggerDef {
        literal: "xoxp-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "xoxp-",
            min_tail: 10,
        },
    },
    TriggerDef {
        literal: "xoxa-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "xoxa-",
            min_tail: 10,
        },
    },
    TriggerDef {
        literal: "xoxr-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "xoxr-",
            min_tail: 10,
        },
    },
    TriggerDef {
        literal: "xoxs-",
        kind: RuleKind::CaseSensitiveToken {
            exact_prefix: "xoxs-",
            min_tail: 10,
        },
    },
    TriggerDef {
        literal: "Bearer ",
        kind: RuleKind::BearerHeader,
    },
    TriggerDef {
        literal: "Set-Cookie:",
        kind: RuleKind::CookieHeader,
    },
    TriggerDef {
        literal: "Cookie:",
        kind: RuleKind::CookieHeader,
    },
    TriggerDef {
        literal: "https://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "http://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "postgres://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "postgresql://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "mysql://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "redis://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "mongodb://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "mongodb+srv://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "amqp://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "amqps://",
        kind: RuleKind::ConnectionUri,
    },
    TriggerDef {
        literal: "api_key",
        kind: RuleKind::KeyValueQuoted,
    },
    TriggerDef {
        literal: "api-key",
        kind: RuleKind::KeyValueQuoted,
    },
    TriggerDef {
        literal: "access_token",
        kind: RuleKind::KeyValueQuoted,
    },
    TriggerDef {
        literal: "client_secret",
        kind: RuleKind::KeyValueQuoted,
    },
    TriggerDef {
        literal: "password",
        kind: RuleKind::KeyValueQuoted,
    },
];

/// High-throughput, zero-backtracking secret redactor (`> 200 MiB/s`, zero-copy on clean inputs).
///
/// Built solely on `aho-corasick` + linear byte scanners so `cc-client-wasm` avoids heavy Unicode
/// regex tables and stays well under the `< 400 KiB gzip` budget (`SR-11`).
pub struct SecretRedactor {
    ac: AhoCorasick,
}

impl Default for SecretRedactor {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretRedactor {
    pub fn new() -> Self {
        let patterns: Vec<&str> = TRIGGERS.iter().map(|t| t.literal).collect();
        let ac = AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .match_kind(MatchKind::LeftmostFirst)
            .build(patterns)
            .expect("static redactor patterns must compile");
        Self { ac }
    }

    /// Masks sensitive credentials and returns `Cow::Borrowed` with zero allocation when clean.
    pub fn redact_cow<'a>(&self, input: &'a str) -> Cow<'a, str> {
        if !self.ac.is_match(input) {
            return Cow::Borrowed(input);
        }

        let bytes = input.as_bytes();
        let mut out: Option<String> = None;
        let mut emitted = 0usize;
        let mut cursor = 0usize;

        while cursor < bytes.len() {
            let Some(m) = self.ac.find(&input[cursor..]) else {
                break;
            };
            let start = cursor + m.start();
            let after_lit = cursor + m.end();
            let rule = TRIGGERS[m.pattern().as_usize()].kind;

            let replacement = match rule {
                RuleKind::CaseSensitiveToken {
                    exact_prefix,
                    min_tail,
                } => {
                    if is_token_boundary_before(bytes, start)
                        && &input[start..after_lit] == exact_prefix
                    {
                        let end = scan_token_chars(bytes, after_lit);
                        if end - after_lit >= min_tail {
                            Some((start, end, REDACTED))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                RuleKind::AwsAccessKey => {
                    if is_token_boundary_before(bytes, start) && &input[start..after_lit] == "AKIA" {
                        let end = scan_aws_key_tail(bytes, after_lit);
                        if end - after_lit == 16 && !is_token_char_at(bytes, end) {
                            Some((start, end, REDACTED))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                RuleKind::BearerHeader => {
                    if is_token_boundary_before(bytes, start) {
                        let mut tok_start = after_lit;
                        while tok_start < bytes.len() && bytes[tok_start] == b' ' {
                            tok_start += 1;
                        }
                        let tok_end = scan_bearer_chars(bytes, tok_start);
                        if tok_end - tok_start >= 16 {
                            Some((tok_start, tok_end, REDACTED))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                RuleKind::CookieHeader => match_cookie_header(bytes, start, after_lit),
                RuleKind::PemBlock => match_pem_private_key(input, start),
                RuleKind::ConnectionUri => match_uri_password(bytes, after_lit),
                RuleKind::KeyValueQuoted => match_quoted_secret_value(bytes, start, after_lit),
            };

            if let Some((rep_start, rep_end, mask)) = replacement {
                let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
                buf.push_str(&input[emitted..rep_start]);
                buf.push_str(mask);
                emitted = rep_end;
                cursor = rep_end;
            } else {
                cursor = after_lit.max(start + 1);
            }
        }

        match out {
            Some(mut buf) => {
                buf.push_str(&input[emitted..]);
                Cow::Owned(buf)
            }
            None => Cow::Borrowed(input),
        }
    }

    /// Convenience owned `String` redaction API (`S-02` §3).
    pub fn redact(&self, input: &str) -> String {
        self.redact_cow(input).into_owned()
    }
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_token_char_at(bytes: &[u8], idx: usize) -> bool {
    bytes.get(idx).copied().is_some_and(is_token_char)
}

fn is_token_boundary_before(bytes: &[u8], start: usize) -> bool {
    start == 0 || !is_token_char(bytes[start - 1])
}

fn scan_token_chars(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && is_token_char(bytes[i]) {
        i += 1;
    }
    i
}

fn scan_aws_key_tail(bytes: &[u8], mut i: usize) -> usize {
    let limit = (i + 16).min(bytes.len());
    while i < limit && (bytes[i].is_ascii_uppercase() || bytes[i].is_ascii_digit()) {
        i += 1;
    }
    i
}

fn scan_bearer_chars(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
            || matches!(bytes[i], b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-'))
    {
        i += 1;
    }
    i
}

fn match_cookie_header(
    bytes: &[u8],
    start: usize,
    after_lit: usize,
) -> Option<(usize, usize, &'static str)> {
    // Only match at start of string or line boundary / whitespace so identifiers like `myCookie:` don't trigger.
    if start > 0 && !matches!(bytes[start - 1], b'\n' | b'\r' | b' ' | b'\t') {
        return None;
    }
    let mut val_start = after_lit;
    while val_start < bytes.len() && matches!(bytes[val_start], b' ' | b'\t') {
        val_start += 1;
    }
    let mut val_end = val_start;
    while val_end < bytes.len() && !matches!(bytes[val_end], b'\n' | b'\r') {
        val_end += 1;
    }
    if val_end > val_start && bytes[val_start..val_end].contains(&b'=') {
        Some((val_start, val_end, REDACTED))
    } else {
        None
    }
}

fn match_pem_private_key(input: &str, start: usize) -> Option<(usize, usize, &'static str)> {
    let rest = &input[start..];
    if !rest.starts_with("-----BEGIN ") {
        return None;
    }
    let after_begin = "-----BEGIN ".len();
    let line_end = rest[after_begin..]
        .find(['\n', '\r'])
        .map_or(rest.len() - after_begin, |idx| idx);
    let header_line = &rest[after_begin..after_begin + line_end];
    let close_dashes = header_line.find("-----")?;
    let key_type = &header_line[..close_dashes];
    if key_type.is_empty() || !key_type.contains("PRIVATE KEY") {
        return None;
    }
    let body_start = after_begin + close_dashes + 5;
    let end_marker = format!("-----END {key_type}-----");
    if let Some(rel_end) = rest[body_start..].find(&end_marker) {
        let full_end = start + body_start + rel_end + end_marker.len();
        Some((start, full_end, REDACTED_PEM))
    } else {
        // Truncated private key fragment: redact from BEGIN through end of snippet safely
        Some((start, input.len(), REDACTED_PEM))
    }
}

fn match_uri_password(bytes: &[u8], after_scheme: usize) -> Option<(usize, usize, &'static str)> {
    // Scan authority portion up to URI delimiter ('/', '?', '#') or whitespace/quote.
    // Track the FIRST ':' and LAST '@' so passwords containing '@' never leak their suffix.
    let mut i = after_scheme;
    let mut colon_pos: Option<usize> = None;
    let mut last_at_pos: Option<usize> = None;
    while i < bytes.len() {
        match bytes[i] {
            b':' if colon_pos.is_none() => colon_pos = Some(i),
            b'@' => last_at_pos = Some(i),
            b'/' | b'?' | b'#' | b' ' | b'\n' | b'\r' | b'\t' | b'"' | b'\'' | b')' | b'}' => {
                break;
            }
            _ => {}
        }
        i += 1;
    }
    let (colon, at) = (colon_pos?, last_at_pos?);
    // Support both `user:pass@host` (colon > after_scheme) and `:pass@host` (redis://:pass@host)
    if at > colon + 1 && colon >= after_scheme {
        Some((colon + 1, at, REDACTED))
    } else {
        None
    }
}

fn match_quoted_secret_value(
    bytes: &[u8],
    start: usize,
    after_key: usize,
) -> Option<(usize, usize, &'static str)> {
    if !is_token_boundary_before(bytes, start) {
        return None;
    }
    let mut i = after_key;
    if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
        i += 1;
    }
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    if i >= bytes.len() || !matches!(bytes[i], b':' | b'=') {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    if i >= bytes.len() || !matches!(bytes[i], b'"' | b'\'') {
        return None;
    }
    let quote = bytes[i];
    let val_start = i + 1;
    let mut val_end = val_start;
    while val_end < bytes.len() && bytes[val_end] != quote {
        if matches!(bytes[val_end], b'\n' | b'\r' | b' ') {
            return None;
        }
        val_end += 1;
    }
    if val_end < bytes.len() && val_end - val_start >= 12 {
        Some((val_start, val_end, REDACTED))
    } else {
        None
    }
}
