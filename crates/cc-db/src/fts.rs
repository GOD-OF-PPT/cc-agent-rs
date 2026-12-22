//! FTS5 `trigram` literal-escaping & bounded `< 3` character `LIKE` fallback helpers (`SR-04`).

/// Wraps a user query as a literal FTS5 phrase so arbitrary punctuation (`"foo:bar*"`, `OR`, `-`)
/// never causes an FTS5 syntax error.
pub fn escape_fts5_phrase(trimmed: &str) -> String {
    let mut out = String::with_capacity(trimmed.len() + 2);
    out.push('"');
    for ch in trimmed.chars() {
        if ch == '"' {
            out.push('"');
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    out.push('"');
    out
}

/// Escapes `%`, `_`, and `\` for `LIKE ? ESCAPE '\'` short-query fallback (`< 3` chars).
pub fn escape_like_contains(trimmed: &str) -> String {
    let mut out = String::with_capacity(trimmed.len() + 4);
    out.push('%');
    for ch in trimmed.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out.push('%');
    out
}

/// Formats a compact snippet around the matched text without splitting UTF-8 code points.
pub fn build_snippet(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let snippet: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{snippet}…")
    } else {
        snippet
    }
}
