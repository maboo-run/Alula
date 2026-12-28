//! Structural typing in source editors. Offsets are bytes until the edit boundary.
use super::yaml;
use gpui_component::input::{FilteredInput, InputState, Rope, RopeExt};
use std::ops::Range;

fn pair(open: char) -> Option<(&'static str, char)> {
    match open {
        '(' => Some(("()", ')')),
        '[' => Some(("[]", ']')),
        '{' => Some(("{}", '}')),
        _ => None,
    }
}

// Tree-sitter covers multiline literals. Incomplete lines and the end of a
// comment may not have a node containing the insertion point yet.
fn in_literal(line: &str, lang: &str) -> bool {
    let hash = matches!(lang, "python" | "yaml" | "toml" | "bash" | "php");
    let mut quote = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
        } else if c == '#' && hash {
            return true;
        } else if c == '/' && (!hash || lang == "php") {
            if chars.next_if_eq(&'/').is_some() {
                return true;
            }
            if chars.next_if_eq(&'*').is_some() {
                loop {
                    match chars.next() {
                        None => return true,
                        Some('*') if chars.next_if_eq(&'/').is_some() => break,
                        _ => {}
                    }
                }
            }
        } else if matches!(c, '"' | '\'' | '`') {
            quote = Some(c);
        }
    }
    quote.is_some()
}

fn code_before(r: &InputState, at: usize) -> Option<String> {
    let text = r.text();
    let row = text.offset_to_point(at).row;
    let start = text.line_start_offset(row);
    if at.checked_sub(start)? > 4096 || r.inside_literal(at) {
        return None;
    }
    let line = text.try_slice(start..at).ok()?.to_string();
    if in_literal(&line, r.code_language())
        || (r.code_language() == "yaml" && yaml::in_scalar(text, row, &line))
    {
        return None;
    }
    Some(line)
}

pub(super) fn filter(r: &InputState, range: Range<usize>, input: &str) -> Option<FilteredInput> {
    if !range.is_empty()
        || !matches!(input, "(" | ")" | "[" | "]" | "{" | "}")
        || !r.text().valid_bytes(&range)
    {
        return None;
    }
    let c = input.chars().next()?;
    let action = if let Some((both, _)) = pair(c) {
        if r.text()
            .char_at(range.end)
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        {
            return None;
        }
        FilteredInput::Pair(both)
    } else if matches!(c, ')' | ']' | '}') && r.text().char_at(range.end) == Some(c) {
        FilteredInput::SkipCloser
    } else {
        return None;
    };
    code_before(r, range.start)?;
    Some(action)
}

pub(super) fn yaml_filter(
    r: &InputState,
    range: Range<usize>,
    input: &str,
) -> Option<FilteredInput> {
    filter(r, range.clone(), input)
        .or_else(|| yaml::filter(r.text(), range, input).map(FilteredInput::Replace))
}

fn newline(
    text: &Rope,
    at: usize,
    line: &str,
    lang: &str,
    open: char,
    close: char,
) -> (String, usize) {
    let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
    let unit = match lang {
        "yaml" => "  ",
        "go" => "\t",
        _ if indent.contains('\t') => "\t",
        "python" | "java" | "rust" | "c" | "php" => "    ",
        _ => "  ",
    };
    let eol = if text.chars().take(4096).find(|c| matches!(c, '\n' | '\r')) == Some('\r') {
        "\r\n"
    } else {
        "\n"
    };
    let mut insert = format!("{eol}{indent}{unit}");
    let cursor = at + insert.len();
    let adjacent = text.char_at(at) == Some(close);
    if !adjacent {
        // Limit work on the UI thread. When uncertain leave the suffix intact.
        let mut depth = 0;
        for (i, c) in text.slice(at..).chars().enumerate() {
            if i == 8192 || c == close && depth == 0 {
                return (insert, cursor);
            }
            if c == open {
                depth += 1;
            }
            if c == close {
                depth -= 1;
            }
        }
    }
    insert.push_str(eol);
    insert.push_str(indent);
    if !adjacent {
        insert.push(close);
    }
    (insert, cursor)
}

pub(super) fn edit(r: &InputState, key: &str) -> Option<(Range<usize>, String, usize)> {
    if r.edit_filter.is_none() || !r.code_selection().is_empty() {
        return None;
    }
    let text = r.text();
    let at = r.cursor();
    let open = text.char_before(at)?;
    let (_, close) = pair(open)?;
    let line = code_before(r, at)?;
    let (range, insert, cursor) = if key == "backspace" {
        if text.char_at(at) != Some(close) {
            return None;
        }
        let start = at.checked_sub(open.len_utf8())?;
        (
            start..at.checked_add(close.len_utf8())?,
            String::new(),
            start,
        )
    } else {
        let (insert, cursor) = newline(text, at, &line, r.code_language(), open, close);
        (at..at, insert, cursor)
    };
    Some((range, insert, cursor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bracket_lines_preserve_indent_and_existing_closers() {
        for (suffix, insert) in [
            ("", "\r\n    \r\n  ]"),
            ("]", "\r\n    \r\n  "),
            ("[1]\r\n  ]", "\r\n    "),
        ] {
            let prefix = "root:\r\n  key: [";
            let text = Rope::from(format!("{prefix}{suffix}").as_str());
            let at = prefix.len();
            assert_eq!(
                newline(&text, at, "  key: [", "yaml", '[', ']'),
                (insert.into(), at + 6)
            );
        }
    }

    #[test]
    fn bracket_context_handles_escaped_quotes_and_comments() {
        assert!(in_literal(r#"println("a\"b"#, "go"));
        assert!(!in_literal(r#"println("//") /* ok */ "#, "go"));
        assert!(in_literal("v = 1 # comment", "python"));
        assert!(in_literal("x := `raw", "go"));
    }

    #[test]
    fn unicode_previous_character_rejects_invalid_offsets() {
        let text = Rope::from("a中🚀(");
        for (offset, value) in [
            (0, None),
            (1, Some('a')),
            (2, None),
            (4, Some('中')),
            (7, None),
            (8, Some('🚀')),
            (9, Some('(')),
            (usize::MAX, None),
        ] {
            assert_eq!(text.char_before(offset), value);
        }
    }
}
