//! Inline commands share the reader selection in rendered and source mode.
use super::*;
use alula_platform::i18n::tr;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum FormatText {
    Emphasis(&'static str),
    Pair(&'static str, &'static str, &'static str),
    Code,
    Link,
}

pub(super) const COMMANDS: &[(&str, &str, FormatText)] = &[
    ("加粗", "cmd-b", FormatText::Emphasis("**")),
    ("斜体", "cmd-i", FormatText::Emphasis("*")),
    ("删除线", "shift-cmd-x", FormatText::Emphasis("~~")),
    ("选区转行内代码", "cmd-e", FormatText::Code),
    ("链接", "cmd-k", FormatText::Link),
];

impl Workspace {
    fn inline_commands(
        &self,
    ) -> impl Iterator<Item = (&'static str, std::borrow::Cow<'static, str>, FormatText)> + '_ {
        COMMANDS.iter().filter_map(|&(name, key, format)| {
            let key = platform_key(key);
            // Respect unrelated bindings assigned in the shortcut editor.
            if let Some(action) = self.shortcut_runtime.resolve(&key)
                && !matches!(
                    (format, action.id),
                    (FormatText::Emphasis("**"), "declaration")
                        | (FormatText::Code, "toggleEdit")
                        | (FormatText::Link, "commit")
                )
            {
                return None;
            }
            Some((tr(name), key, format))
        })
    }

    pub(in crate::ui) fn markdown_inline_hint(&self) -> String {
        self.inline_commands()
            .map(|(name, key, _)| format!("{name} {}", crate::shortcuts::label(&key)))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub(super) fn inline_shortcut(
        &self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((_, _, format)) = self
            .inline_commands()
            .find(|(_, gesture, _)| gesture == key)
        else {
            return false;
        };
        let range = self.source_selection(w, cx);
        if format == FormatText::Code && range.is_empty() {
            return false; // Preserve the edit lock shortcut without a selection.
        }
        let text = self.reader.read(cx).value();
        let edit = format.edit(&text, range, self.tools.live.as_deref());
        self.apply_inline_edit(edit, w, cx);
        true
    }

    pub(super) fn apply_inline_edit(
        &self,
        (edit, insert, select): InlineEdit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reader.read(cx).text().slice(edit.clone()) == insert.as_str() {
            return;
        }
        self.replace_markdown_text(edit, &insert, w, cx);
        self.reader.update(cx, |r, cx| {
            r.set_cursor_position(reading::cursor(&r.value(), select.start), w, cx);
            if !select.is_empty() {
                r.select_to(select.end, cx);
            }
        });
    }
}

pub(super) type InlineEdit = (Range<usize>, String, Range<usize>);

impl FormatText {
    pub(super) const HIGHLIGHT: Self = Self::Pair("==", "==", "重点");
    pub(super) const SUB: Self = Self::Pair("<sub>", "</sub>", "下标");
    pub(super) const SUP: Self = Self::Pair("<sup>", "</sup>", "上标");
    pub(super) const WIKI: Self = Self::Pair("[[", "]]", "文档名");
    pub(super) fn edit(
        self,
        text: &str,
        range: Range<usize>,
        doc: Option<&Document>,
    ) -> InlineEdit {
        if text[range.clone()].contains(['\r', '\n']) {
            return multiline(text, range, self, doc);
        }
        if range.is_empty() {
            return single(text, range, self);
        }
        // Triple-click and Select All can include a heading, list or quote
        // marker. Never wrap the marker itself in inline delimiters.
        let row = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let line = text[row..].lines().next().unwrap_or("");
        let (prefix, heading) = line_prefix(line);
        let from = range.start.max(row + prefix + heading).min(range.end);
        let body = &text[from..range.end];
        let start = range.end - body.trim_start().len();
        let end = from + body.trim_end().len();
        if start >= end
            || protected(doc, row, line, prefix)
            || doc.is_some_and(|d| d.blocks.projection(row).is_some() && !d.inside_cell(&range))
        {
            return (from..from, String::new(), range);
        }
        single(text, start..end, self)
    }
}

impl Document {
    pub(super) fn inside_cell(&self, range: &Range<usize>) -> bool {
        self.table_at(range.start)
            .and_then(|cell| self.blocks.cell_span(cell))
            .is_some_and(|span| span.start <= range.start && range.end <= span.end)
    }
}

fn line_prefix(line: &str) -> (usize, usize) {
    let body = line.trim_start_matches('\u{feff}');
    let prefix = line.len() - body.len() + lists::PREFIX.find(body).map_or(0, |m| m.end());
    let bare = &line[prefix..];
    let hashes = bare.bytes().take_while(|b| *b == b'#').count();
    let heading = if (1..=6).contains(&hashes) && bare[hashes..].starts_with(' ') {
        hashes + 1
    } else {
        0
    };
    (prefix, heading)
}

fn protected(doc: Option<&Document>, row: usize, line: &str, prefix: usize) -> bool {
    let bare = &line[prefix..];
    let trimmed = line.trim_start_matches('\u{feff}').trim();
    trimmed.eq_ignore_ascii_case("[toc]")
        || (trimmed.starts_with('[') && trimmed.contains("]:"))
        || (trimmed.starts_with('>') && bare.starts_with("[!") && bare.contains(']'))
        || (trimmed.starts_with(['-', '*', '_', '='])
            && trimmed
                .bytes()
                .all(|b| b == trimmed.as_bytes()[0] || b.is_ascii_whitespace()))
        || doc.is_some_and(|d| {
            let i = d.spans.partition_point(|s| s.bytes.end <= row);
            d.spans
                .get(i)
                .is_some_and(|s| s.style.block_code && s.bytes.start < row + line.len())
                || d.merged_at(row).is_some()
        })
}

fn single(text: &str, range: Range<usize>, format: FormatText) -> InlineEdit {
    let body = &text[range.clone()];
    match format {
        FormatText::Link => {
            let label = if body.is_empty() {
                tr("链接文字")
            } else {
                body
            };
            let label = label.replace('[', "\\[").replace(']', "\\]");
            let start = range.start + 1;
            let url = start + label.len() + 2;
            let select = if body.is_empty() {
                start..start + label.len()
            } else {
                url..url + "https://".len()
            };
            (range, format!("[{label}](https://)"), select)
        }
        FormatText::Emphasis(marker) => toggle(text, range, marker, marker),
        FormatText::Pair(left, right, placeholder) => {
            let placeholder = tr(placeholder);
            if body.is_empty() {
                let start = range.start + left.len();
                (
                    range,
                    format!("{left}{placeholder}{right}"),
                    start..start + placeholder.len(),
                )
            } else {
                toggle(text, range, left, right)
            }
        }
        FormatText::Code => {
            let longest = body.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let ticks = "`".repeat(longest + 1);
            let pad = if body.starts_with('`')
                || body.ends_with('`')
                || (body.starts_with(' ') && body.ends_with(' ') && !body.trim().is_empty())
            {
                " "
            } else {
                ""
            };
            toggle(
                text,
                range,
                &format!("{ticks}{pad}"),
                &format!("{pad}{ticks}"),
            )
        }
    }
}

// Never place a delimiter across a Markdown block, list marker or newline.
// Process the selected intersection of each physical line in one undo step.
fn multiline(
    text: &str,
    range: Range<usize>,
    format: FormatText,
    doc: Option<&Document>,
) -> InlineEdit {
    let mut out = String::with_capacity(range.len());
    let mut link = None;
    let mut row = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let mut fence = None;
    let mut front = None;
    // Source mode has no cached mdast. Scan delimiters up to the selection
    // once, without parsing or cloning the full document on the UI thread.
    if doc.is_none() {
        row = 0;
    }
    for line in text[row..range.end].split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let bom = if row == 0 && body.starts_with('\u{feff}') {
            3
        } else {
            0
        };
        let trimmed = body[bom..].trim();
        if row == 0
            && matches!(trimmed, "---" | "+++")
            && text[line.len()..].lines().any(|line| line == trimmed)
        {
            front = Some(trimmed);
        } else if let Some(mark) = front
            && trimmed == mark
        {
            front = None;
            row += line.len();
            if row > range.start {
                out.push_str(&text[range.start.max(row - line.len())..row]);
            }
            continue;
        }
        let (prefix, skip_heading) = line_prefix(body);
        let bare = &body[prefix..];
        let mut skip = front.is_some()
            || doc.is_some_and(|d| {
                d.blocks.code_fence(row).is_some() || d.blocks.projection(row).is_some()
            });
        if doc.is_none() {
            let count = bare
                .bytes()
                .take_while(|b| Some(b) == bare.as_bytes().first())
                .count();
            if count >= 3 && bare.starts_with(['`', '~']) {
                let first = bare.as_bytes()[0];
                match fence {
                    Some((c, n)) if first == c && count >= n && bare[count..].trim().is_empty() => {
                        fence = None
                    }
                    None => fence = Some((first, count)),
                    _ => {}
                }
                skip = true;
            }
            skip |= fence.is_some() || bare.starts_with('|') || body.starts_with("    ");
        }
        if row + line.len() <= range.start {
            row += line.len();
            continue;
        }
        let left = range.start.saturating_sub(row);
        skip |= protected(doc, row, body, prefix);
        let from = left.max(prefix + skip_heading).min(body.len());
        let begin = body.len() - body[from..].trim_start().len();
        let end = body.trim_end().len();
        if !skip && begin < end {
            out.push_str(&line[left..begin]);
            let part = &line[begin..end];
            let ticks = part.bytes().take_while(|&b| b == b'`').count();
            if format == FormatText::Code
                && ticks != 0
                && part.len() >= ticks * 2
                && part.ends_with(&part[..ticks])
            {
                let inner = &part[ticks..part.len() - ticks];
                out.push_str(
                    if inner.starts_with(' ') && inner.ends_with(' ') && !inner.trim().is_empty() {
                        &inner[1..inner.len() - 1]
                    } else {
                        inner
                    },
                );
            } else {
                let (_, insert, focus) = single(part, 0..part.len(), format);
                if link.is_none() && format == FormatText::Link {
                    let base = range.start + out.len();
                    link = Some(base + focus.start..base + focus.end);
                }
                out.push_str(&insert);
            }
            out.push_str(&line[end..]);
        } else {
            out.push_str(&line[left..]);
        }
        row += line.len();
    }
    let selected = link.unwrap_or(range.start..range.start + out.len());
    (range, out, selected)
}

fn toggle(
    text: &str,
    range: Range<usize>,
    left: &str,
    right: &str,
) -> (Range<usize>, String, Range<usize>) {
    let body = &text[range.clone()];
    let n = left.len();
    let total = n + right.len();
    let before = &text[..range.start];
    let after = &text[range.end..];
    let outside = before.ends_with(left)
        && after.starts_with(right)
        && (left != "*" || before.bytes().rev().take_while(|b| *b == b'*').count() % 2 == 1);
    if outside {
        (
            range.start - n..range.end + right.len(),
            body.to_owned(),
            range.start - n..range.end - n,
        )
    } else if body.len() >= total && body.starts_with(left) && body.ends_with(right) {
        (
            range.clone(),
            body[n..body.len() - right.len()].to_owned(),
            range.start..range.end - total,
        )
    } else {
        (
            range.clone(),
            format!("{left}{body}{right}"),
            range.start + n..range.end + n,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, FormatText};

    #[test]
    fn markdown_context_formatting_preserves_containers_and_structural_rows() {
        let format = FormatText::Emphasis("**");
        for (raw, expected) in [
            ("# 标题", "# **标题**"),
            ("> > 引用  ", "> > **引用**  "),
            ("- [ ] 任务", "- [ ] **任务**"),
            ("| 表头 |\n| --- |\n| 内容 |", "| 表头 |\n| --- |\n| 内容 |"),
        ] {
            let (range, replacement, _) =
                format.edit(raw, 0..raw.len(), Some(&Document::parse(raw)));
            let mut got = raw.to_owned();
            got.replace_range(range, &replacement);
            assert_eq!(got, expected);
        }
        let raw = "正文\n\n[TOC]\n\n> [!INFO]\n> 说明\n\n$$\nx^2\n$$\n\n<table>\n<tr><td colspan=2>合并</td></tr>\n</table>";
        let (_, replacement, _) = format.edit(raw, 0..raw.len(), Some(&Document::parse(raw)));
        assert_eq!(
            replacement,
            raw.replace("正文", "**正文**").replace("说明", "**说明**")
        );
    }
}
