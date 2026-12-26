//! Background-warmed `syntect 5.3.0` semantic syntax tokenizer for two-stage `< 20 ms` Diff rendering
//! (`SR-08` / `D2-08` / `S-14`).
//!
//! Architecture invariants:
//! - Spawns a single process-wide background thread at Desktop startup to load
//!   `SyntaxSet::load_defaults_newlines()` and pre-compile `OnceCell` lazy regex grammars for core
//!   non-fenced-embedding engineering languages (`rs`, `js`, `json`, `css`), while `md`, `sh`, `py`
//!   compile lazily on first diff open (`< 5 ms`) to keep idle RSS strictly under `80 MiB` (`SR-10`).
//! - Classifies TextMate scopes directly into semantic `SyntaxTokenKind` (`Plain`, `Keyword`,
//!   `Function`, `Type`, `String`, `Comment`, `Number`), emitting zero hardcoded `#RRGGBB` colors so
//!   Dark & Light themes switch instantaneously via Design System `--syn-*` CSS variables (`CS-04`).
//! - Never included in `cc-client-wasm` so iOS PWA WASM stays strictly under `400 KiB` gzip.

use cc_protocol::{DiffSyntaxSpan, DiffViewport, SyntaxTokenKind};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use syntect::parsing::{ParseState, Scope, ScopeStack, ScopeStackOp, SyntaxReference, SyntaxSet};

/// Common engineering file extensions warmed once on a background thread at client startup (`D2-08`).
/// Markdown / shell / Python grammars compile lazily on first diff open (`< 5 ms`) so idle RSS
/// stays well under `SR-10` (`80 MiB`) without pre-compiling every embedded fenced-code grammar.
const WARMUP_EXTENSIONS: &[(&str, &str)] = &[
    ("rs", "pub fn warm(x: u64) -> Result<String, ()> { let s = \"ok\"; /* c */ Ok(s.into()) }\n"),
    ("js", "export async function warm(x) { const n = 42; return `ok ${x}`; // note\n}\n"),
    ("json", "{\"relPath\": \"src/lib.rs\", \"additions\": 128, \"ok\": true}\n"),
    ("css", ".cc-diff-row { color: var(--fg-primary); /* comment */ padding: 4px; }\n"),
];

static GLOBAL_SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static GLOBAL_WARMUP_SPAWNED: AtomicBool = AtomicBool::new(false);

/// Thread-safe, background-warmed `syntect` tokenizer shared process-wide across all Diff inspector panels.
#[derive(Clone, Copy)]
pub struct WarmedSyntaxHighlighter;

impl Default for WarmedSyntaxHighlighter {
    fn default() -> Self {
        Self::spawn_background_warmup()
    }
}

impl std::fmt::Debug for WarmedSyntaxHighlighter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WarmedSyntaxHighlighter")
            .field("warmed", &self.is_warmed())
            .finish()
    }
}

impl WarmedSyntaxHighlighter {
    /// Creates a highlighter handle and launches a single process-wide background warmup thread
    /// to load `SyntaxSet::load_defaults_newlines()` and pre-compile core grammars (`D2-08`).
    pub fn spawn_background_warmup() -> Self {
        if GLOBAL_SYNTAX_SET.get().is_none()
            && !GLOBAL_WARMUP_SPAWNED.swap(true, Ordering::AcqRel)
            && std::thread::Builder::new()
                .name("cc-syntect-warmup".to_owned())
                .spawn(|| {
                    let _ = GLOBAL_SYNTAX_SET.get_or_init(build_and_warm_syntax_set);
                })
                .is_err()
        {
            GLOBAL_WARMUP_SPAWNED.store(false, Ordering::Release);
        }
        Self
    }

    /// Blocks until the background `SyntaxSet` warmup finishes (useful in tests & benchmarks).
    pub fn wait_until_warm(&self) {
        let _ = self.syntax_set();
    }

    /// Returns whether the background `SyntaxSet` initialization has already completed.
    pub fn is_warmed(&self) -> bool {
        GLOBAL_SYNTAX_SET.get().is_some()
    }

    fn syntax_set(&self) -> &'static SyntaxSet {
        GLOBAL_SYNTAX_SET.get_or_init(build_and_warm_syntax_set)
    }

    /// Tokenizes a slice of unified diff lines into coalesced semantic `DiffSyntaxSpan` lists.
    ///
    /// Preserves the leading unified-diff prefix (`+`, `-`, ` `) as plain content (rendering code
    /// tokens on `&line[1..]`) and marks `@@ ... @@` hunk headers as `SyntaxTokenKind::Comment`.
    pub fn highlight_diff_lines(&self, rel_path: &str, lines: &[String]) -> Vec<Vec<DiffSyntaxSpan>> {
        let ps = self.syntax_set();
        let syntax = resolve_syntax_for_path(ps, rel_path);
        let mut parse_state = ParseState::new(syntax);
        let mut scope_stack = ScopeStack::new();
        let mut out = Vec::with_capacity(lines.len());

        for raw_line in lines {
            if raw_line.starts_with("@@") {
                out.push(vec![DiffSyntaxSpan {
                    text: raw_line.clone(),
                    token: SyntaxTokenKind::Comment,
                }]);
                continue;
            }
            let code_slice = strip_diff_marker(raw_line);
            let spans = highlight_code_line(code_slice, ps, &mut parse_state, &mut scope_stack);
            out.push(spans);
        }

        out
    }

    /// Populates `viewport.highlighted_tokens_json` for Stage-1 or Stage-2 viewport slices.
    pub fn enrich_viewport(&self, viewport: &mut DiffViewport) {
        if viewport.is_binary || viewport.lines.is_empty() {
            viewport.highlighted_tokens_json = None;
            return;
        }
        let spans = self.highlight_diff_lines(&viewport.rel_path, &viewport.lines);
        if let Ok(encoded) = serde_json::to_string(&spans) {
            viewport.highlighted_tokens_json = Some(encoded);
        }
    }
}

fn build_and_warm_syntax_set() -> SyntaxSet {
    let ps = SyntaxSet::load_defaults_newlines();
    for (ext, sample) in WARMUP_EXTENSIONS {
        if let Some(syntax) = ps.find_syntax_by_extension(ext) {
            let mut state = ParseState::new(syntax);
            let mut stack = ScopeStack::new();
            for line in sample.split_inclusive('\n') {
                if let Ok(ops) = state.parse_line(line, &ps) {
                    for (_pos, op) in ops {
                        let _ = stack.apply(&op);
                    }
                }
            }
        }
    }
    ps
}

fn resolve_syntax_for_path<'a>(ps: &'a SyntaxSet, rel_path: &str) -> &'a SyntaxReference {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());

    // syntect defaults map `.ts`/`.tsx`/`.mts`/`.cts` cleanly onto JS grammar when TypeScript
    // isn't bundled in `load_defaults_newlines()`, and `.toml` onto `ini`/`yaml` fallback.
    let mapped_ext = match ext.as_deref() {
        Some("ts" | "tsx" | "mts" | "cts" | "jsx" | "mjs" | "cjs") => Some("js"),
        Some("toml") => Some("yaml"),
        other => other,
    };

    if let Some(e) = mapped_ext
        && let Some(found) = ps.find_syntax_by_extension(e)
    {
        return found;
    }

    if let Some(raw_ext) = ext.as_deref()
        && let Some(found) = ps.find_syntax_by_extension(raw_ext)
    {
        return found;
    }

    ps.find_syntax_plain_text()
}

fn strip_diff_marker(line: &str) -> &str {
    if let Some(first) = line.as_bytes().first().copied()
        && matches!(first, b'+' | b'-' | b' ')
    {
        return &line[1..];
    }
    line
}

fn highlight_code_line(
    code_slice: &str,
    ps: &SyntaxSet,
    parse_state: &mut ParseState,
    scope_stack: &mut ScopeStack,
) -> Vec<DiffSyntaxSpan> {
    if code_slice.is_empty() {
        return Vec::new();
    }

    // `SyntaxSet::load_defaults_newlines()` expects trailing `\n` for line-anchored rules.
    let mut owned_buf;
    let parse_input = if code_slice.ends_with('\n') {
        code_slice
    } else {
        owned_buf = String::with_capacity(code_slice.len() + 1);
        owned_buf.push_str(code_slice);
        owned_buf.push('\n');
        owned_buf.as_str()
    };

    let Ok(ops) = parse_state.parse_line(parse_input, ps) else {
        return vec![DiffSyntaxSpan {
            text: code_slice.to_owned(),
            token: SyntaxTokenKind::Plain,
        }];
    };

    let mut spans: Vec<DiffSyntaxSpan> = Vec::with_capacity(8);
    let mut cursor = 0usize;
    let visible_len = code_slice.len();

    for (byte_offset, op) in ops {
        let clamped = byte_offset.min(visible_len);
        if clamped > cursor && code_slice.is_char_boundary(cursor) && code_slice.is_char_boundary(clamped)
        {
            let slice = &code_slice[cursor..clamped];
            let token = classify_scope_stack(scope_stack);
            push_coalesced_span(&mut spans, slice, token);
            cursor = clamped;
        }
        apply_scope_op(scope_stack, &op);
    }

    if cursor < visible_len && code_slice.is_char_boundary(cursor) {
        let slice = &code_slice[cursor..visible_len];
        let token = classify_scope_stack(scope_stack);
        push_coalesced_span(&mut spans, slice, token);
    }

    spans
}

fn apply_scope_op(stack: &mut ScopeStack, op: &ScopeStackOp) {
    let _ = stack.apply(op);
}

fn push_coalesced_span(spans: &mut Vec<DiffSyntaxSpan>, text: &str, token: SyntaxTokenKind) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.token == token
    {
        last.text.push_str(text);
        return;
    }
    spans.push(DiffSyntaxSpan {
        text: text.to_owned(),
        token,
    });
}

/// Zero-allocation precomputed TextMate scope prefixes (`Scope::is_prefix_of` is O(1) integer match).
struct ScopeMatchers {
    comment: Scope,
    string: Scope,
    numeric: Scope,
    const_lang: Scope,
    keyword: Scope,
    storage_mod: Scope,
    storage_fn: Scope,
    entity_fn: Scope,
    support_fn: Scope,
    var_fn: Scope,
    entity_type: Scope,
    entity_struct: Scope,
    entity_enum: Scope,
    entity_trait: Scope,
    entity_class: Scope,
    support_type: Scope,
    storage_type: Scope,
}

impl ScopeMatchers {
    fn global() -> &'static Self {
        static MATCHERS: OnceLock<ScopeMatchers> = OnceLock::new();
        MATCHERS.get_or_init(|| Self {
            comment: Scope::new("comment").unwrap_or_default(),
            string: Scope::new("string").unwrap_or_default(),
            numeric: Scope::new("constant.numeric").unwrap_or_default(),
            const_lang: Scope::new("constant.language").unwrap_or_default(),
            keyword: Scope::new("keyword").unwrap_or_default(),
            storage_mod: Scope::new("storage.modifier").unwrap_or_default(),
            storage_fn: Scope::new("storage.type.function").unwrap_or_default(),
            entity_fn: Scope::new("entity.name.function").unwrap_or_default(),
            support_fn: Scope::new("support.function").unwrap_or_default(),
            var_fn: Scope::new("variable.function").unwrap_or_default(),
            entity_type: Scope::new("entity.name.type").unwrap_or_default(),
            entity_struct: Scope::new("entity.name.struct").unwrap_or_default(),
            entity_enum: Scope::new("entity.name.enum").unwrap_or_default(),
            entity_trait: Scope::new("entity.name.trait").unwrap_or_default(),
            entity_class: Scope::new("entity.name.class").unwrap_or_default(),
            support_type: Scope::new("support.type").unwrap_or_default(),
            storage_type: Scope::new("storage.type").unwrap_or_default(),
        })
    }

    fn classify(&self, scope: Scope) -> Option<SyntaxTokenKind> {
        if self.comment.is_prefix_of(scope) {
            return Some(SyntaxTokenKind::Comment);
        }
        if self.string.is_prefix_of(scope) {
            return Some(SyntaxTokenKind::String);
        }
        if self.numeric.is_prefix_of(scope) || self.const_lang.is_prefix_of(scope) {
            return Some(SyntaxTokenKind::Number);
        }
        if self.keyword.is_prefix_of(scope)
            || self.storage_mod.is_prefix_of(scope)
            || self.storage_fn.is_prefix_of(scope)
        {
            return Some(SyntaxTokenKind::Keyword);
        }
        if self.entity_fn.is_prefix_of(scope)
            || self.support_fn.is_prefix_of(scope)
            || self.var_fn.is_prefix_of(scope)
        {
            return Some(SyntaxTokenKind::Function);
        }
        if self.entity_type.is_prefix_of(scope)
            || self.entity_struct.is_prefix_of(scope)
            || self.entity_enum.is_prefix_of(scope)
            || self.entity_trait.is_prefix_of(scope)
            || self.entity_class.is_prefix_of(scope)
            || self.support_type.is_prefix_of(scope)
            || self.storage_type.is_prefix_of(scope)
        {
            return Some(SyntaxTokenKind::Type);
        }
        None
    }
}

fn classify_scope_stack(stack: &ScopeStack) -> SyntaxTokenKind {
    let matchers = ScopeMatchers::global();
    // Walk innermost scope first so comments/strings override enclosing block scopes.
    for scope in stack.scopes.iter().rev() {
        if let Some(kind) = matchers.classify(*scope) {
            return kind;
        }
    }
    SyntaxTokenKind::Plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn warmed_syntect_highlights_stage1_80_lines_under_20ms_with_semantic_tokens() {
        let highlighter = WarmedSyntaxHighlighter::spawn_background_warmup();
        highlighter.wait_until_warm();
        assert!(highlighter.is_warmed());

        let mut lines = Vec::with_capacity(80);
        lines.push("@@ -1,40 +1,80 @@ pub fn inspect()".to_owned());
        for i in 0..79 {
            lines.push(format!(
                "+pub fn process_diff_line_{i:03}(count: usize) -> String {{ let msg = \"ok\"; // item {i}\n"
            ));
        }

        let mut vp = DiffViewport {
            rel_path: "crates/cc-engine/src/workspace_inspector.rs".to_owned(),
            start_line: 0,
            total_lines: 10_000,
            lines,
            old_line_numbers: vec![None; 80],
            new_line_numbers: (0..80).map(|i| if i == 0 { None } else { Some(i as u32) }).collect(),
            is_binary: false,
            collapsed_by_default: false,
            highlighted_tokens_json: None,
        };

        let t0 = Instant::now();
        highlighter.enrich_viewport(&mut vp);
        let elapsed = t0.elapsed();

        let encoded = vp
            .highlighted_tokens_json
            .as_deref()
            .expect("highlighted tokens must be populated");
        let parsed: Vec<Vec<DiffSyntaxSpan>> =
            serde_json::from_str(encoded).expect("valid typed DiffSyntaxSpan matrix");
        assert_eq!(parsed.len(), 80);
        assert_eq!(parsed[0][0].token, SyntaxTokenKind::Comment);

        let line1 = &parsed[1];
        assert!(line1.iter().any(|s| s.token == SyntaxTokenKind::Keyword));
        assert!(line1.iter().any(|s| s.token == SyntaxTokenKind::String));
        assert!(line1.iter().any(|s| s.token == SyntaxTokenKind::Comment));

        // Strict SR-08 `< 20 ms` gate in release builds; generous ceiling in unoptimized debug tests.
        let budget_ms = if cfg!(debug_assertions) { 1000 } else { 20 };
        assert!(
            elapsed.as_millis() < budget_ms,
            "warmed 80-line Stage-1 highlight exceeded {budget_ms} ms budget: {elapsed:?}"
        );
    }
}
