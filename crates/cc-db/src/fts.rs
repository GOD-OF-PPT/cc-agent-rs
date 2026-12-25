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

/// Centers a compact excerpt of up to `max_chars` Unicode scalar values around the first
/// match of `query` inside `text` (ASCII case-insensitive + exact Unicode match), falling
/// back to [`build_snippet`] when `query` is blank or absent (`S-31` §一 #1).
pub fn build_matched_snippet(text: &str, query: &str, max_chars: usize) -> String {
    let trimmed_query = query.trim();
    if trimmed_query.is_empty() || max_chars == 0 {
        return build_snippet(text, max_chars);
    }
    let text_chars: Vec<char> = text.chars().collect();
    if text_chars.len() <= max_chars {
        return text.to_owned();
    }
    let query_chars: Vec<char> = trimmed_query.chars().collect();
    if query_chars.is_empty() || query_chars.len() > text_chars.len() {
        return build_snippet(text, max_chars);
    }

    let match_pos = text_chars.windows(query_chars.len()).position(|window| {
        window
            .iter()
            .zip(query_chars.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    });

    let Some(pos) = match_pos else {
        return build_snippet(text, max_chars);
    };

    let half_context = max_chars.saturating_sub(query_chars.len()) / 2;
    let initial_start = pos.saturating_sub(half_context);
    let end = initial_start.saturating_add(max_chars).min(text_chars.len());
    let start = end.saturating_sub(max_chars);

    let slice = text_chars.get(start..end).unwrap_or(&[]);
    let mut out = String::with_capacity(max_chars + 6);
    if start > 0 {
        out.push('…');
    }
    for ch in slice {
        out.push(*ch);
    }
    if end < text_chars.len() {
        out.push('…');
    }
    out
}
