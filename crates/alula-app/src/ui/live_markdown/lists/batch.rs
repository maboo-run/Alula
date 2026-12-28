//! List operations replace one contiguous range, including descendants but
//! never treating their physical lines as additional siblings.
use super::super::{list_layout::Item, transform::Format};
use super::*;

pub(in crate::ui::live_markdown) struct Change {
    pub range: Range<usize>,
    pub insert: String,
    pub selection: Range<usize>,
}

struct Row<'a> {
    start: usize,
    item: &'a Item,
    text: &'a str,
}
impl<'a> Row<'a> {
    fn prefix(&self) -> Option<regex::Captures<'a>> {
        let caps = PREFIX.captures(self.text.lines().next()?)?;
        caps.name("marker")?;
        Some(caps)
    }

    // Adjust the indent of continuation lines (including code and sublists)
    // by the change in the parent's content column, after quote markers.
    fn write(&self, out: &mut String, prefix: &str, old: usize, quotes: &str) {
        out.push_str(prefix);
        let delta = prefix.len() as isize - old as isize;
        let mut lines = self.text[old..].split_inclusive('\n');
        out.push_str(lines.next().unwrap_or_default());
        for line in lines {
            if delta != 0
                && let Some(body) = line.strip_prefix(quotes)
                && !body.trim().is_empty()
            {
                out.push_str(quotes);
                if delta > 0 {
                    out.extend(std::iter::repeat_n(' ', delta as usize));
                    out.push_str(body);
                } else {
                    let n = body
                        .bytes()
                        .take((-delta) as usize)
                        .take_while(|&b| b == b' ')
                        .count();
                    out.push_str(&body[n..]);
                }
            } else {
                out.push_str(line);
            }
        }
    }
}

impl Document {
    pub(in crate::ui::live_markdown) fn batch_list(
        &self,
        text: &str,
        sel: Range<usize>,
        kind: Option<Format>,
        shift: bool,
    ) -> Option<Change> {
        let block = self.block_range(text, sel.start.max(self.prefix));
        let from = if block.start == self.prefix {
            0
        } else {
            block.start
        };
        let (_, anchor) = self
            .blocks
            .items(from..sel.start + 1)
            .rev()
            .find(|(_, i)| i.end >= sel.start)?;
        // Single-line caret moves already have a fast path.
        if kind.is_none() && sel.is_empty() && !text[sel.start..anchor.end].contains('\n') {
            return None;
        }
        let peers = |first| {
            self.blocks
                .items(from..block.end)
                .filter(move |(_, i)| i.level.first == first)
                .map(|(origin, item)| {
                    let start = origin.max(self.prefix);
                    Row {
                        start,
                        item,
                        text: &text[start..item.end],
                    }
                })
        };
        let rows: Vec<_> = peers(anchor.level.first).collect();
        let (first, end) = if sel.is_empty() && kind.is_some() {
            (0, rows.len())
        } else {
            (
                rows.partition_point(|r| r.item.end < sel.start),
                rows.partition_point(|r| r.start < sel.end.max(sel.start + 1)),
            )
        };
        if !sel.is_empty()
            && let Some(row) = rows.last()
            && sel.end > row.item.end
            && !text[row.item.end..sel.end].trim().is_empty()
        {
            return Some(Change {
                range: sel.start..sel.start,
                insert: String::new(),
                selection: sel,
            });
        }
        let chosen = rows.get(first..end)?;
        let head = chosen.first()?;
        let start = head.start;
        let mut last = start;
        let mut out = String::new();
        let mut marker = String::new();
        let mut indent = None;
        let mut tail = None;
        if kind.is_none() {
            let original = head.prefix()?;
            let at = start + original.get(0)?.end();
            // Reuse the single-item command to find the column and next
            // marker at the destination, including an existing sublist.
            let Some(edit) = self.prefix_edit(text, at, "tab", shift, false) else {
                return Some(Change {
                    range: start..start,
                    insert: String::new(),
                    selection: sel,
                });
            };
            let mut replaced = text[start..at].to_owned();
            replaced.replace_range(
                edit.range.start - start..edit.range.end - start,
                &edit.insert,
            );
            let target = PREFIX.captures(&replaced)?;
            indent = Some(target["indent"].to_owned());
            marker = target.name("marker")?.as_str().to_owned();
            if !shift
                && head.item.ordered()
                && let Some(next) = rows.get(end)
            {
                tail = Some((next.start, original["marker"].to_owned()));
            } else if shift
                && let Some(p) = anchor.level.parent
                && let Some(parent) = self.blocks.list_item(p)
                && parent.ordered()
                && head.item.ordered()
                && let Some(next) = peers(parent.level.first).find(|r| r.start > p)
            {
                let mut n = marker.clone();
                for _ in chosen {
                    n = next_marker(&n)?;
                }
                tail = Some((next.start, n));
            }
        } else if kind == Some(Format::Ordered) {
            marker = if head.item.ordered() {
                head.prefix()?["marker"].to_owned()
            } else {
                "1.".into()
            };
        }
        let mut caret = start;
        for (index, row) in chosen.iter().enumerate() {
            out.push_str(&text[last..row.start]);
            let caps = row.prefix()?;
            let quotes = &caps["quotes"];
            let gap = &caps["gap"];
            let old = caps.name("gap")?.end();
            let mut prefix = format!("{quotes}{}", indent.as_deref().unwrap_or(&caps["indent"]));
            match kind {
                Some(Format::Tasks | Format::Bullets) => prefix.push('-'),
                _ if marker.is_empty() => prefix.push_str(&caps["marker"]),
                _ => prefix.push_str(&marker),
            }
            prefix.push_str(if gap.is_empty() { " " } else { gap });
            let at = out.len() + prefix.len();
            row.write(&mut out, &prefix, old, quotes);
            if matches!(kind, Some(Format::Tasks)) && row.item.task.is_none() {
                out.insert_str(at, "[ ] ");
            }
            if sel.is_empty() && row.start <= sel.start && sel.start <= row.item.end {
                let rest = &text[sel.start..row.item.end];
                if rest.contains('\n') {
                    let count = text[row.start..sel.start]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count();
                    let line = out[at..]
                        .split_inclusive('\n')
                        .take(count + 1)
                        .map(str::len)
                        .sum::<usize>();
                    let suffix = rest.find('\n').unwrap() + 1;
                    caret = start + at + line.saturating_sub(suffix);
                } else {
                    caret = start + out.len().saturating_sub(rest.len()).max(at);
                }
            }
            if !marker.is_empty() && index + 1 < chosen.len() {
                marker = next_marker(&marker)?;
            }
            last = row.item.end;
        }
        let selection = if sel.is_empty() {
            caret..caret
        } else {
            start..start + out.len()
        };
        if let Some((at, mut number)) = tail {
            let family = self.blocks.list_item(at)?.level.first;
            let mut following = peers(family).filter(|r| r.start >= at).peekable();
            while let Some(row) = following.next() {
                let caps = row.prefix()?;
                out.push_str(&text[last..row.start]);
                let m = caps.name("marker")?;
                let prefix = format!("{}{}", &row.text[..m.start()], number);
                row.write(&mut out, &prefix, m.end(), &caps["quotes"]);
                last = row.item.end;
                if following.peek().is_some() {
                    number = next_marker(&number)?;
                }
            }
        }
        Some(Change {
            range: start..last,
            insert: out,
            selection,
        })
    }
}
