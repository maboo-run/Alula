use super::*;
use alula_platform::i18n::tr;

#[derive(Debug)]
pub struct Completion {
    pub label: String,
    pub detail: String,
    pub kind: u64,
    pub range: Range<usize>,
    pub insert: String,
    pub caret: usize,
}
#[derive(Debug)]
pub struct Signature {
    pub label: String,
    pub active: Option<Range<usize>>,
    pub index: usize,
    pub count: usize,
}

pub(super) fn signature(result: &Value) -> Option<Signature> {
    let list = result["signatures"].as_array()?;
    let index = result["activeSignature"].as_u64().unwrap_or(0) as usize;
    let index = if index < list.len() { index } else { 0 };
    let item = list.get(index)?;
    let label = item["label"].as_str()?;
    if label.len() > 4096 {
        return None;
    }
    let param = item["activeParameter"]
        .as_u64()
        .or_else(|| result["activeParameter"].as_u64())
        .unwrap_or(0) as usize;
    let active = (|| {
        let params = item["parameters"].as_array()?;
        let value = &params.get(param)?["label"];
        let range = if let Some(name) = value.as_str() {
            let mut start = label.find('(').map_or(0, |i| i + 1);
            for p in &params[..param] {
                if let Some(prev) = p["label"].as_str()
                    && let Some(i) = label[start..].find(prev)
                {
                    start += i + prev.len();
                }
            }
            let start = start + label[start..].find(name)?;
            start..start + name.len()
        } else {
            byte_column(label, value[0].as_u64()? as usize)?
                ..byte_column(label, value[1].as_u64()? as usize)?
        };
        (!range.is_empty()).then_some(range)
    })();
    Some(Signature {
        label: label.into(),
        active,
        index,
        count: list.len(),
    })
}

pub(super) fn identifier(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

pub(super) fn snippet(raw: &str) -> (String, usize) {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut best = None;
    let mut defaults = 0usize;
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(|c| matches!(c, '$' | '}' | '\\')) {
            out.push(chars.next().unwrap());
            continue;
        }
        if c == '}' && defaults > 0 {
            defaults -= 1;
            continue;
        }
        if c != '$'
            || !chars
                .peek()
                .is_some_and(|c| *c == '{' || c.is_ascii_digit())
        {
            out.push(c);
            continue;
        }
        let bracket = chars.next_if_eq(&'{').is_some();
        let mut tab = 0u32;
        while let Some(n) = chars.next_if(char::is_ascii_digit) {
            tab = tab.saturating_mul(10).saturating_add(n as u32 - '0' as u32);
        }
        let rank = if tab == 0 { u32::MAX } else { tab };
        if best.is_none_or(|(r, _)| rank < r) {
            best = Some((rank, out.len()))
        }
        if bracket {
            if chars.next_if_eq(&':').is_some() {
                defaults += 1;
                continue;
            }
            let mut first = chars.next_if_eq(&'|').is_some();
            for c in chars.by_ref() {
                match c {
                    '}' => break,
                    ',' | '|' => first = false,
                    _ if first => out.push(c),
                    _ => {}
                }
            }
        }
    }
    let caret = best.map_or(out.len(), |(_, at)| at);
    (out, caret)
}

// LSP columns are UTF-16. InputState and the Vue projection use byte offsets.
fn position(p: &Value) -> Option<(usize, usize)> {
    Some((
        p["line"].as_u64()? as usize,
        p["character"].as_u64()? as usize,
    ))
}
fn inside(range: &Range<usize>, spans: Option<&[Range<usize>]>) -> bool {
    spans.is_none_or(|spans| {
        spans
            .iter()
            .any(|r| r.start <= range.start && range.end <= r.end)
    })
}

pub(super) fn completions(
    body: &str,
    at: usize,
    reply: &Value,
    spans: Option<&[Range<usize>]>,
) -> Vec<Completion> {
    let Some(before) = body.get(..at) else {
        return Vec::new();
    };
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let row = before.bytes().filter(|&b| b == b'\n').count();
    let line = body[line_start..]
        .split('\n')
        .next()
        .unwrap()
        .trim_end_matches('\r');
    let offset = |p: &Value| {
        let (r, c) = position(p)?;
        if r != row {
            return None;
        }
        Some(line_start + byte_column(line, c)?)
    };
    let prefix = before.trim_end_matches(identifier).len();
    let Some(items) = reply.as_array().or_else(|| reply["items"].as_array()) else {
        return vec![];
    };
    let mut results = Vec::new();
    for item in items {
        if results.len() >= 40 {
            break;
        }
        let Some(label) = item["label"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 512)
        else {
            continue;
        };
        let edit = &item["textEdit"];
        let range = if edit.is_object() {
            let r = edit.get("range").unwrap_or(&edit["replace"]);
            let (Some(a), Some(b)) = (offset(&r["start"]), offset(&r["end"])) else {
                continue;
            };
            if a > at || b < at {
                continue;
            }
            a..b
        } else {
            prefix..at
        };
        if !inside(&range, spans) {
            continue;
        }
        let raw = edit["newText"]
            .as_str()
            .or_else(|| item["insertText"].as_str())
            .unwrap_or(label);
        if raw.len() > 8192 {
            continue;
        }
        let (mut insert, mut caret) =
            if item["insertTextFormat"] == 2 || raw.contains("${1:") || raw.contains("$0") {
                snippet(raw)
            } else {
                (raw.into(), raw.len())
            };
        let kind = item["kind"].as_u64().unwrap_or(1);
        let detail = item["detail"].as_str().unwrap_or_default();
        if matches!(kind, 2..=4) {
            // Reuse the call at the replacement boundary, preserving its arguments.
            // Otherwise leave server snippets (including their cursor stops) intact.
            let right = &body[range.end..];
            let empty = detail.split_once('(').is_some_and(|(_, args)| {
                let args = args.trim_start();
                args.starts_with(')') || args.starts_with("void)")
            });
            if right.starts_with('(') {
                if let Some(open) = insert.find('(') {
                    insert.truncate(open);
                }
                caret = insert.len() + 1 + usize::from(empty && right.starts_with("()"));
            } else if !insert.contains('(') && caret == insert.len() {
                insert.push_str("()");
                caret += if empty { 2 } else { 1 };
            }
        }
        results.push(Completion {
            label: label.into(),
            detail: detail
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect(),
            kind,
            range,
            insert,
            caret,
        });
    }
    results
}

pub(super) fn apply_edits(
    text: &str,
    body: &str,
    at: usize,
    edits: &Value,
    spans: Option<&[Range<usize>]>,
) -> Result<(String, usize)> {
    let invalid = tr("无效的格式化结果");
    ensure!(
        text.is_char_boundary(at) && body.is_char_boundary(at),
        invalid
    );
    let mut changes = Vec::new();
    for e in edits.as_array().context(invalid)? {
        let r = &e["range"];
        changes.push((
            position(&r["start"]).context(invalid)?,
            position(&r["end"]).context(invalid)?,
            e["newText"].as_str().context(invalid)?,
        ));
    }
    changes.sort_by_key(|e| (e.0, e.1));
    // Walk the original text once, validating every endpoint before changing anything.
    let mut row = 0;
    let mut col = 0;
    let mut byte = 0;
    let mut boundary = |(r, c): (usize, usize)| -> Result<usize> {
        ensure!(r >= row, invalid);
        while row < r {
            if let Some(i) = body[byte..].find('\n') {
                byte += i + 1
            } else {
                ensure!(r == row + 1 && c == 0, invalid);
                byte = body.len()
            }
            row += 1;
            col = 0;
        }
        ensure!(c >= col, invalid);
        let line = body[byte..]
            .split('\n')
            .next()
            .unwrap()
            .trim_end_matches('\r');
        byte += byte_column(line, c - col).context(invalid)?;
        col = c;
        Ok(byte)
    };
    let mut ranges = Vec::with_capacity(changes.len());
    for (start, end, value) in changes {
        let range = boundary(start)?..boundary(end)?;
        ensure!(
            inside(&range, spans)
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end),
            invalid
        );
        ranges.push((range, value));
    }
    // Assemble backwards so thousands of disjoint changes never repeatedly
    // shift the document tail. Every range refers to the original revision.
    let mut chunks = Vec::with_capacity(2 * ranges.len() + 1);
    let mut right = text.len();
    let mut caret = at;
    for (range, value) in ranges.into_iter().rev() {
        if caret >= range.end {
            caret = caret - range.len() + value.len()
        } else if caret > range.start {
            caret = range.start + value.floor_char_boundary((caret - range.start).min(value.len()))
        }
        chunks.push(text.get(range.end..right).context(invalid)?);
        chunks.push(value);
        right = range.start;
    }
    chunks.push(text.get(..right).context(invalid)?);
    chunks.reverse();
    Ok((chunks.concat(), caret))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callable_edits_follow_snippets_and_existing_parentheses() {
        let item = |text: &str, kind: u64, insert: &str, detail: &str| {
            let response =
                json!([{"kind":kind,"label":"Print","insertText":insert,"detail":detail}]);
            let c = completions(text, 2, &response, None).pop().unwrap();
            (c.insert, c.caret)
        };
        for kind in 2..=4 {
            assert_eq!(
                item("Pr", kind, "Print", "func(a ...any)"),
                ("Print()".into(), 6)
            );
            assert_eq!(
                item("Pr()", kind, "Print", "func(a ...any)"),
                ("Print".into(), 6)
            );
            assert_eq!(item("Pr(1)", kind, "Print()", ""), ("Print".into(), 6));
        }
        assert_eq!(
            item("Pr", 3, "Print", "func() error"),
            ("Print()".into(), 7)
        );
        assert_eq!(
            item("Pr", 3, "Print(${1:arg})$0", ""),
            ("Print(arg)".into(), 6)
        );
        assert_eq!(item("Pr", 6, "Print", ""), ("Print".into(), 5));
    }

    #[test]
    fn reject_invalid_utf8_and_surrogate_offsets() {
        let text = "中🦀x";
        let suggestions = json!([{"label":"中文🙂"}]);
        for at in [1, 2, 4, 5, 6, 100, usize::MAX] {
            assert!(completions(text, at, &suggestions, None).is_empty());
            assert!(apply_edits(text, text, at, &json!([]), None).is_err());
        }
        let invalid = json!({"line":0,"character":2});
        let edit = json!({"range":{"start":invalid,"end":{"line":0,"character":3}},"newText":"a"});
        assert!(completions(text, 7, &json!([{"label":"x","textEdit":edit}]), None).is_empty());
        assert!(apply_edits(text, text, 7, &json!([edit]), None).is_err());
        assert!(
            signature(&json!({"signatures":[{"label":text,"parameters":[{"label":[2,3]}]}]}))
                .unwrap()
                .active
                .is_none()
        );
    }
}
