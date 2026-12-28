//! Conservative block-style YAML whitespace edits. Never rewrite scalar contents.
use gpui_component::input::{Rope, RopeExt};
use std::ops::Range;

fn key(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && (s
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
            || (s.len() >= 2
                && (s.starts_with('"') && s.ends_with('"')
                    || s.starts_with('\'') && s.ends_with('\''))))
}

fn pair(s: &str) -> Option<(&str, &str)> {
    let (name, value) = s.split_once(':')?;
    if !key(name)
        || value.starts_with('/')
        || value.starts_with(':')
        || name.chars().all(|c| c.is_ascii_digit()) && !value.starts_with(' ')
    {
        return None;
    }
    Some((name.trim_end(), value.trim_start()))
}
fn item(s: &str) -> (&str, bool) {
    if let Some(rest) = s.strip_prefix("- ") {
        (rest.trim_start(), true)
    } else {
        (s, false)
    }
}

// Bound look-behind on the input thread. Ambiguous deep continuations stay verbatim.
pub(super) fn in_scalar(text: &Rope, row: usize, before: &str) -> bool {
    let indent = before.len() - before.trim_start().len();
    if indent == 0 {
        return false;
    }
    let mut limit = 4096;
    for i in (0..row).rev().take(64) {
        let line = text.slice_line(i);
        if line.len() > limit {
            return true;
        }
        limit -= line.len();
        let line = line.to_string();
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || line.len() - trimmed.len() >= indent {
            continue;
        }
        let (value, _) = item(trimmed);
        let value = pair(value).map_or(value, |(_, v)| v);
        return value.starts_with(['|', '>']) || unclosed(value);
    }
    row >= 64
}

fn unclosed(value: &str) -> bool {
    let Some(quote @ ('"' | '\'')) = value.chars().next() else {
        return false;
    };
    let mut chars = value[1..].chars().peekable();
    while let Some(ch) = chars.next() {
        if quote == '"' && ch == '\\' {
            chars.next();
        } else if ch == quote && (quote == '"' || chars.next_if_eq(&quote).is_none()) {
            return false;
        }
    }
    true
}

pub(super) fn filter(text: &Rope, range: Range<usize>, input: &str) -> Option<String> {
    if !matches!(input, ":" | " ") && !input.contains('\n') && !input.contains(':') {
        return None;
    }
    if !text.valid_bytes(&range) {
        return None;
    }
    let row = text.offset_to_point(range.start).row;
    let start = text.line_start_offset(row);
    if range.start.checked_sub(start)? > 4096 {
        return None;
    }
    let before = text.try_slice(start..range.start).ok()?.to_string();
    if input == " " && !before.ends_with(": ") {
        return None;
    }
    if in_scalar(text, row, &before) {
        return None;
    }
    if input == " " {
        let (body, _) = item(before.trim_start());
        return (range.is_empty()
            && body.ends_with(": ")
            && pair(body).is_some_and(|(_, value)| value.is_empty()))
        .then(String::new);
    }
    if input == ":" {
        let (name, _) = item(before.trim_start());
        let end = text.line_end_offset(row);
        if !key(name)
            || !range.is_empty()
            || name.chars().all(|c| c.is_ascii_digit())
            || matches!(name, "https" | "http" | "ftp" | "file" | "ssh" | "mailto")
            || range.end < end
                && text
                    .slice(range.end..end)
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_whitespace() || c == '/')
        {
            return None;
        }
        return Some(": ".into());
    }
    if input.trim().is_empty() || !before.trim().is_empty() {
        return None;
    }
    Some(format_block(input))
}

pub(super) fn newline(before: &str) -> (usize, String) {
    let indent = before.len() - before.trim_start_matches([' ', '\t']).len();
    let line = before.trim_end();
    let content = line.trim_start();
    let (body, seq) = item(content);
    let deeper =
        content == "-" || pair(body).is_some_and(|(_, v)| v.is_empty() || v.starts_with('#'));
    let spaces = indent + if deeper { if seq { 4 } else { 2 } } else { 0 };
    (line.len(), format!("\n{}", " ".repeat(spaces)))
}

pub(super) fn format_block(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut levels = vec![0];
    let mut scalar = None;
    for raw in input.split_inclusive('\n') {
        let line = raw.trim_end_matches([' ', '\t', '\r', '\n']);
        let body = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - body.len();
        let ending = &raw[raw.trim_end_matches(['\r', '\n']).len()..];
        if let Some((parent, new_parent)) = scalar {
            if body.is_empty() {
                result.push_str(raw);
                continue;
            }
            if indent > parent {
                result.extend(std::iter::repeat_n(' ', new_parent));
                result.push_str(&raw[parent..]);
                continue;
            }
            scalar = None;
        }
        if body.is_empty() {
            result.push_str(ending);
            continue;
        }
        while levels.last().is_some_and(|&i| i > indent) {
            levels.pop();
        }
        if levels.last() != Some(&indent) {
            levels.push(indent)
        }
        let spaces = 2 * (levels.len() - 1);
        if spaces > 256 {
            return input.into();
        }
        result.extend(std::iter::repeat_n(' ', spaces));
        let (body, seq) = item(body);
        if seq {
            result.push_str("- ")
        }
        let value = if let Some((name, value)) = pair(body) {
            // "- key:" introduces both a sequence and a mapping level.
            if seq && (value.is_empty() || value.starts_with('#')) {
                levels.push(indent + 2)
            }
            result.push_str(name);
            result.push(':');
            if !value.is_empty() {
                result.push(' ')
            }
            value
        } else {
            body
        };
        // An unfinished quoted value may continue on subsequent lines.
        // Keep the whole input intact rather than interpreting its contents as keys.
        if unclosed(value) {
            return input.into();
        }
        if value.starts_with(['|', '>']) {
            scalar = Some((indent, spaces));
        }
        result.push_str(value);
        result.push_str(ending);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn yaml_assistance_nested_keys_and_multiline_strings() {
        assert_eq!(
            format_block("- config:\n      nested:   x\n  name: y\n"),
            "- config:\n    nested: x\n  name: y\n"
        );
        let quoted = "key: \"hello\n    x:    y  \"\n";
        assert_eq!(format_block(quoted), quoted);
        let literal = "message: |\n  text";
        assert_eq!(
            filter(&Rope::from(literal), literal.len()..literal.len(), ":"),
            None
        );
    }
    #[test]
    fn yaml_assistance_preserves_scalars_and_comments() {
        let raw = "top:  \r\n    -   key:   https://x:y  # :  \r\n      msg:   \"a:    b\"\n      script: |\n        key:    literal  \n# end\nbroken: [";
        let formatted = "top:\r\n  - key: https://x:y  # :\r\n    msg: \"a:    b\"\n    script: |\n      key:    literal  \n# end\nbroken: [";
        assert_eq!(format_block(raw), formatted);
        assert_eq!(format_block(formatted), formatted);
        for s in ["url: https", "# abc", "title: \"x", "http"] {
            assert_eq!(filter(&Rope::from(s), s.len()..s.len(), ":"), None)
        }
        assert_eq!(newline("  k: ").1, "\n    ");
        assert_eq!(newline("  - ").1, "\n    ");
        assert_eq!(newline("  string: 'x:'").1, "\n  ");
    }

    #[test]
    fn yaml_rejects_non_boundary_input() {
        let text = Rope::from("键🙂:");
        for i in [1, 2, 4, 5, 6, 100, usize::MAX] {
            assert_eq!(filter(&text, i..i, ":"), None);
        }
        assert_eq!(newline("  名称: 🦀").0, "  名称: 🦀".len());
    }
}
