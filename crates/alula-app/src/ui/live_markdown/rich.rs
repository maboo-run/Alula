//! Extensions on literal text runs only. Never reinterpret a code example,
//! rewrite the document or change the byte indices of neighboring glyphs.
use super::*;

impl Document {
    // Only the temporary IME snapshot is modified. Both measurement and painting
    // see the same baseline text between the original rich fragments.
    pub(super) fn mark_preedit(&mut self, bytes: Range<usize>) {
        if bytes.is_empty() {
            return;
        }
        let first = self.spans.partition_point(|s| s.bytes.end <= bytes.start);
        let end = self.spans.partition_point(|s| s.bytes.start < bytes.end);
        let affected = &self.spans[first..end];
        let before = affected
            .first()
            .filter(|s| s.bytes.start < bytes.start)
            .map(|s| Span {
                bytes: s.bytes.start..bytes.start,
                ..s.clone()
            });
        let after = affected
            .last()
            .filter(|s| s.bytes.end > bytes.end)
            .map(|s| Span {
                bytes: bytes.end..s.bytes.end,
                ..s.clone()
            });
        let marked = Span {
            bytes,
            style: Style {
                preedit: true,
                ..Style::default()
            },
            marker_for: None,
        };
        self.spans
            .splice(first..end, before.into_iter().chain([marked]).chain(after));
    }

    pub(super) fn text_runs(&mut self, text: &str, bytes: Range<usize>, style: Style) {
        if bytes.is_empty() {
            return;
        }
        let raw = &text[bytes.clone()];
        if let Some((term, definitions)) = raw.split_once('\n')
            && definitions.starts_with(": ")
            && !term.trim().is_empty()
            && !term.starts_with(": ")
        {
            let end = bytes.start + term.trim_end_matches('\r').len();
            self.literal(
                text,
                bytes.start..end,
                Style {
                    bold: true,
                    ..style
                },
            );
            let mut offset = end;
            for line in text[end..bytes.end].split_inclusive('\n') {
                if line.starts_with(": ") {
                    // A source-indexed inset keeps the definition clickable.
                    self.entities.definition(self.prefix + offset);
                }
                self.literal(text, offset..offset + line.len(), style);
                offset += line.len();
            }
            return;
        }
        self.literal(text, bytes, style);
    }

    fn literal(&mut self, text: &str, bytes: Range<usize>, style: Style) {
        let mut at = bytes.start;
        let source = &text[bytes.clone()];
        if !style.code && source.contains("==") {
            let mut open = None;
            for (i, _) in source.match_indices("==") {
                let i = i + bytes.start;
                if text[..i].bytes().rev().take_while(|&c| c == b'\\').count() % 2 == 1
                    || text[..i].ends_with('=')
                    || text[i + 2..].starts_with('=')
                {
                    continue;
                }
                if let Some(start) = open.take() {
                    let inner = &text[start + 2..i];
                    if !inner.is_empty()
                        && !inner.ends_with(char::is_whitespace)
                        && !inner.contains(['\n', '\r'])
                    {
                        let whole = start..i + 2;
                        self.escaped(text, at..start, style);
                        self.spans.push(Span {
                            bytes: start..start + 2,
                            marker_for: Some(whole.clone()),
                            style,
                        });
                        self.escaped(
                            text,
                            start + 2..i,
                            Style {
                                marked: true,
                                ..style
                            },
                        );
                        self.spans.push(Span {
                            bytes: i..i + 2,
                            marker_for: Some(whole),
                            style,
                        });
                        at = i + 2;
                        continue;
                    }
                }
                if !text[i + 2..].starts_with(char::is_whitespace) {
                    open = Some(i)
                }
            }
        }
        self.escaped(text, at..bytes.end, style);
    }

    fn escaped(&mut self, text: &str, range: Range<usize>, style: Style) {
        self.entities
            .collect(self.prefix + range.start, &text[range.clone()]);
        let mut offset = range.start;
        let raw = &text[range.clone()];
        if !style.code && raw.contains('\\') {
            let mut chars = raw.bytes().enumerate().peekable();
            while let Some((i, ch)) = chars.next() {
                if ch == b'\\' && chars.next_if(|(_, b)| b.is_ascii_punctuation()).is_some() {
                    let at = range.start + i;
                    if offset < at {
                        self.spans.push(Span {
                            bytes: offset..at,
                            style,
                            marker_for: None,
                        });
                    }
                    self.spans.push(Span {
                        bytes: at..at + 1,
                        style,
                        marker_for: Some(at..at + 2),
                    });
                    offset = at + 1;
                }
            }
        }
        if offset < range.end {
            self.spans.push(Span {
                bytes: offset..range.end,
                style,
                marker_for: None,
            });
        }
    }
}
