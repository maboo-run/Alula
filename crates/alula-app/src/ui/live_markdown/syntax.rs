//! Both the editable buffer and the read-only text view use the same token
//! ranges. Keep the workspace palette when falling back to Sublime syntaxes.
use super::*;
use alula_code::Highlight;
use std::sync::LazyLock;
use two_face::re_exports::syntect::parsing::{ParseState, ScopeStack, SyntaxSet};

pub(super) fn tokens(language: &str, code: &str) -> Vec<Highlight> {
    let name = language.trim().to_ascii_lowercase();
    let ext = match name.as_str() {
        "" | "text" | "plain" | "plaintext" | "txt" | "mermaid" => return vec![],
        "rust" => "rs",
        "javascript" | "node" | "nodejs" => "js",
        "typescript" => "ts",
        "python" | "python3" | "py3" => "py",
        "golang" => "go",
        "c++" => "cpp",
        "c#" | "csharp" => "cs",
        "shell" | "shellscript" | "bash" | "zsh" => "sh",
        "yml" => "yaml",
        "docker" => "dockerfile",
        "kotlin" => "kt",
        "ruby" => "rb",
        "objective-c" => "m",
        "powershell" => "ps1",
        "vega-lite" | "vega" => "json",
        other => other,
    };
    if code.len() > 512 * 1024 || code.lines().any(|line| line.len() > 16384) {
        return vec![];
    }
    let path = format!("source.{ext}");
    let mut end = 0;
    let mut captures = alula_code::highlight(Path::new(&path), code).unwrap_or_default();
    // Overlapping captures are common with method calls and interpolations.
    captures.retain(|t| {
        if t.range.start < end || t.range.is_empty() {
            return false;
        }
        end = t.range.end;
        true
    });
    if !captures.is_empty() {
        return captures;
    }
    static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
    let Some(syntax) = SYNTAXES.find_syntax_by_token(ext) else {
        return vec![];
    };
    let mut parser = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut base = 0;
    for line in code.split_inclusive('\n') {
        let Ok(ops) = parser.parse_line(line, &SYNTAXES) else {
            break;
        };
        let mut start = 0;
        let mut push = |from: usize, to: usize, stack: &ScopeStack| {
            if from < to
                && let Some(kind) = scope_kind(stack)
            {
                captures.push(Highlight {
                    range: base + from..base + to,
                    kind,
                });
            }
        };
        for (at, op) in ops {
            push(start, at, &stack);
            if stack.apply(&op).is_err() {
                return captures;
            }
            start = at;
        }
        push(start, line.len(), &stack);
        base += line.len();
    }
    captures
}

fn scope_kind(stack: &ScopeStack) -> Option<&'static str> {
    for scope in stack.as_slice().iter().rev() {
        let scope = scope.build_string();
        let mut parts = scope.split('.');
        let label = match (parts.next()?, parts.next().unwrap_or_default()) {
            ("keyword", "operator") => "operator",
            ("keyword" | "storage", "type") => "type",
            ("keyword" | "storage", _) => "keyword",
            ("constant", "numeric") => "number",
            ("constant", "character") => "string.escape",
            ("constant", _) => "constant",
            ("entity", "name") if scope.contains("function") => "function",
            ("entity", "name") if scope.contains("tag") => "tag",
            ("support", "function") => "function",
            ("support" | "entity", "type" | "name" | "class") => "type",
            ("entity" | "support", _) => "property",
            ("comment", _) => "comment",
            ("string", _) => "string",
            ("variable", _) => "variable",
            ("markup", "inserted") => "string",
            ("markup", "deleted") => "keyword",
            ("punctuation", "definition") => continue,
            ("punctuation", _) => "punctuation",
            _ => continue,
        };
        return Some(label);
    }
    None
}

pub(in crate::ui) fn styles(
    lang: &str,
    code: &str,
    theme: &gpui_component::highlighter::HighlightTheme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    tokens(lang, code)
        .into_iter()
        .filter_map(|t| Some((t.range, theme.style.syntax.style(t.kind)?)))
        .collect()
}
