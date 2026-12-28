//! Templates in the paragraph menu share the inline commands' UTF-8 edits.
use super::formatting::{FormatText, InlineEdit};
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

#[derive(Clone, Copy)]
pub(super) enum Insert {
    Inline(FormatText),
    Block(Format),
    Callout(&'static str),
    Math,
    Divider,
    Details,
    Contents,
    Definition,
    Footnote,
    Reference,
    Break,
}

impl Insert {
    pub(super) fn edit(
        self,
        text: &str,
        mut range: Range<usize>,
        doc: &Document,
        nl: &str,
    ) -> InlineEdit {
        range.start = range.start.max(doc.prefix);
        range.end = range.end.max(range.start);
        let body = &text[range.clone()];
        let selected = |placeholder| if body.is_empty() { placeholder } else { body };
        let (prefix, focus, suffix) = match self {
            Self::Inline(format) => {
                return format.edit(text, range, Some(doc));
            }
            Self::Block(kind) => {
                let (mut prefix, caret) = kind.apply("", nl);
                let suffix = prefix.split_off(caret);
                (prefix, "", suffix)
            }
            Self::Callout(tag) => (format!("> [!{tag}]{nl}> "), "", String::new()),
            Self::Math => (format!("$${nl}"), "", format!("{nl}$$")),
            Self::Divider => ("***".into(), "", String::new()),
            Self::Break => {
                let end = range.end + 1 + nl.len();
                return (range.end..range.end, format!("\\{nl}"), end..end);
            }
            Self::Footnote | Self::Reference => {
                // Put the definition after this block, so one undo restores
                // both ends without copying the remainder of a long file.
                let note = matches!(self, Self::Footnote);
                let prefix = if note { "[^" } else { "[ref" };
                let number = text
                    .split(prefix)
                    .skip(1)
                    .filter_map(|part| part.split_once(']')?.0.parse::<u32>().ok())
                    .max()
                    .unwrap_or(0) as u64
                    + 1;
                let id = format!("{prefix}{number}]");
                let end = doc.block_range(text, range.end).end.max(range.end);
                let tail = &text[range.end..end];
                let (from, label, target) = if note {
                    (range.end, String::new(), tr("脚注内容"))
                } else {
                    (
                        range.start,
                        format!("[{}]", selected(tr("链接文字"))),
                        "https://",
                    )
                };
                let value = format!("{label}{id}{tail}{nl}{nl}{id}: {target}");
                let caret = from + value.len();
                return (from..end, value, caret - target.len()..caret);
            }
            Self::Details => (
                format!("<details>{nl}<summary>"),
                tr("标题"),
                format!(
                    "</summary>{nl}{nl}{}{nl}{nl}</details>",
                    selected(tr("正文"))
                ),
            ),
            Self::Definition if body.is_empty() => (
                String::new(),
                tr("术语"),
                tf!("{nl}: 释义", "{nl}: Definition"),
            ),
            Self::Definition => (format!("{body}{nl}: "), tr("释义"), String::new()),
            Self::Contents => {
                range.start = range.end;
                ("[TOC]".into(), "", String::new())
            }
        };
        // Block syntax needs a blank line on either side. Count existing
        // separators, preserving the document's newline convention and BOM.
        let before = &text[doc.prefix..range.start];
        let after = &text[range.end..];
        let gap = format!("{nl}{nl}");
        let left = if before.is_empty() || before.ends_with(&gap) {
            ""
        } else if before.ends_with(nl) {
            nl
        } else {
            &gap
        };
        let right = if after.is_empty() || after.starts_with(&gap) {
            ""
        } else if after.starts_with(nl) {
            nl
        } else {
            &gap
        };
        let start = range.start + left.len() + prefix.len();
        (
            range,
            format!("{left}{prefix}{focus}{suffix}{right}"),
            start..start + focus.len(),
        )
    }
}
