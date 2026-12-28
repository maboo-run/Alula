//! Only rows identified as items or quotes by mdast participate. Inspect
//! the original prefix to preserve delimiter, whitespace and line endings.
use super::*;
mod batch;
pub(super) use batch::Change;
use std::sync::LazyLock;

pub(super) static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"^(?<quotes>(?:[ \t]*>[ \t]?)*)(?<indent>[ \t]*)",
        r"(?:(?<marker>[-+*]|[0-9]{1,9}[.)])(?<gap>[ \t]+|$)",
        r"(?<task>\[[ xX]\](?:[ \t]+|$))?)?"
    ))
    .unwrap()
});

pub(super) struct Edit {
    pub range: Range<usize>,
    pub insert: String,
    pub cursor: usize,
}

fn next_marker(raw: &str) -> Option<String> {
    if raw.len() == 1 {
        return Some(raw.to_owned());
    }
    let (digits, delimiter) = raw.split_at(raw.len() - 1);
    let number = digits.parse::<u32>().ok()?.checked_add(1)?;
    if number > 999_999_999 {
        return None;
    }
    let width = if digits.starts_with('0') {
        digits.len()
    } else {
        0
    };
    Some(format!("{number:0width$}{delimiter}"))
}

impl Document {
    // GPUI's default Shift+Down selects through the first character on
    // the next line. Keep a selection begun at a list margin on the margin.
    pub(super) fn list_margin(&self, text: &str, at: usize, down: bool) -> Option<usize> {
        if at != self.prefix && !text[..at].ends_with('\n') {
            return None;
        }
        let target = if down {
            at + text[at..].find('\n')? + 1
        } else {
            text[..at]
                .strip_suffix('\n')?
                .rfind('\n')
                .map_or(self.prefix, |i| i + 1)
        };
        (self.blocks.item_or_quote(at.min(target)) == Some(true)).then_some(target)
    }

    pub(super) fn ordered_delete(&self, text: &str, range: Range<usize>) -> Option<Edit> {
        let mut edit = Edit {
            cursor: range.start,
            range,
            insert: String::new(),
        };
        self.renumber(text, &mut edit, None).then_some(edit)
    }

    // Keep one replacement and one undo step. Only rewrite following sibling
    // markers in the original AST, preserving continuations and nested lists.
    fn renumber(&self, text: &str, edit: &mut Edit, added_after: Option<usize>) -> bool {
        let marker = |at: usize| {
            let rest = &text[at..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0 && matches!(rest.as_bytes().get(digits), Some(b'.' | b')')))
                .then(|| &rest[..=digits])
        };
        for items in &self.ordered_lists {
            let (after, mut next) = if let Some(at) = added_after {
                let Ok(i) = items.binary_search(&at) else {
                    continue;
                };
                let Some(next) = marker(at)
                    .and_then(next_marker)
                    .and_then(|n| next_marker(&n))
                else {
                    continue;
                };
                (i + 1, next)
            } else {
                let first = items.partition_point(|&pos| pos < edit.range.start);
                let after = items.partition_point(|&pos| pos < edit.range.end);
                if after == first || after == items.len() {
                    continue;
                }
                let Some(raw) = marker(items[first]) else {
                    continue;
                };
                // Typing a different number by hand is not removing an item.
                if edit.range.end < items[first] + raw.len() {
                    continue;
                }
                let next = if first == 0 {
                    raw.to_owned()
                } else {
                    let Some(next) = marker(items[first - 1]).and_then(next_marker) else {
                        continue;
                    };
                    next
                };
                (after, next)
            };
            let start = edit.range.end;
            for &offset in &items[after..] {
                let Some(old) = marker(offset) else { break };
                if old != next {
                    edit.insert.push_str(&text[edit.range.end..offset]);
                    edit.insert.push_str(&next);
                    edit.range.end = offset + old.len();
                }
                let Some(number) = next_marker(&next) else {
                    break;
                };
                next = number;
            }
            return edit.range.end != start;
        }
        false
    }

    pub(super) fn list_edit(&self, text: &str, at: usize, key: &str, shift: bool) -> Option<Edit> {
        self.prefix_edit(text, at, key, shift, true)
    }

    fn prefix_edit(
        &self,
        text: &str,
        at: usize,
        key: &str,
        shift: bool,
        renumber: bool,
    ) -> Option<Edit> {
        let start = text.get(..at)?.rfind('\n').map_or(self.prefix, |i| i + 1);
        let item = self.blocks.item_or_quote(start);
        let line = text[start..].split(['\r', '\n']).next()?;
        let caps = PREFIX.captures(line)?;
        let quotes = &caps["quotes"];
        let indent = &caps["indent"];
        let prefix = caps.get(0)?.as_str();
        let marker = caps.name("marker");
        // Empty sublists cannot interrupt a paragraph until their first
        // character is typed. Only infer one directly below a parsed item.
        let item = item.or_else(|| {
            if prefix.len() != line.len()
                || indent.is_empty()
                || marker.is_none()
                || self.blocks.in_block(start)
            {
                return None;
            }
            let prev = text[..start].strip_suffix('\n')?;
            let prev_start = prev.rfind('\n').map_or(self.prefix, |i| i + 1);
            self.blocks.item_or_quote(prev_start).filter(|item| *item)
        })?;
        if item != marker.is_some() || (!item && quotes.is_empty()) || at < start + prefix.len() {
            return None;
        }
        let gap = |s: &str| {
            if s.is_empty() {
                " ".to_string()
            } else {
                s.to_string()
            }
        };
        let empty = line[prefix.len()..].trim().is_empty();
        let replace = |range: Range<usize>, insert: String| {
            let cursor = at + insert.len() - range.len();
            Some(Edit {
                range,
                insert,
                cursor,
            })
        };
        let indent_at = start + quotes.len();
        let level = self.blocks.list_item(start).map(|i| i.level);
        let prefix_at = |offset| {
            let from = text[..offset].rfind('\n').map_or(self.prefix, |i| i + 1);
            let caps = PREFIX.captures(text[from..].split(['\r', '\n']).next()?)?;
            (&caps["quotes"] == quotes && from + caps.name("marker")?.start() == offset)
                .then_some(caps)
        };
        let previous = || {
            let prev = text[..start].strip_suffix('\n')?;
            let from = prev.rfind('\n').map_or(0, |i| i + 1);
            Some(from + self.blocks.list_item(from)?.marker)
        };
        let sibling_prefix = |at, current: &regex::Captures<'_>| {
            let first = prefix_at(self.blocks.list_item(at)?.level.first)?;
            // Never copy so much optional space that a sibling would
            // become a child of the preceding item.
            let body = current.name("marker")?.end() + current["gap"].len().max(1);
            (first.name("marker")?.start() < body).then_some(first)
        };
        let outdent = || {
            // An empty nested marker may not be parsed yet. Only in that
            // case is the immediately preceding item the inferred parent.
            let parent = level.map_or_else(previous, |l| l.parent);
            let end = indent_at + indent.len();
            let Some(offset) = parent else {
                return replace(indent_at..end, String::new());
            };
            let parent = prefix_at(offset)?;
            let child = marker?.as_str();
            let first = sibling_prefix(offset, &parent);
            let mut insert = first.as_ref().unwrap_or(&parent)["indent"].to_owned();
            if child.len() > 1 && parent["marker"].len() > 1 {
                insert.push_str(&next_marker(&parent["marker"])?);
                let mut edit = replace(indent_at..end + child.len(), insert)?;
                if renumber {
                    self.renumber(text, &mut edit, Some(offset));
                }
                return Some(edit);
            }
            replace(indent_at..end, insert)
        };
        if key == "tab" {
            let child = marker?.as_str();
            if shift {
                return if indent.is_empty() { None } else { outdent() };
            }
            // A previous sibling may already have children. Walk up from
            // its last descendant so one Tab always moves just one level.
            let mut prev = previous()?;
            let mut last_child = None;
            if let Some(level) = level {
                while let Some(parent) = self.blocks.list_item(prev)?.level.parent
                    && level.parent != Some(parent)
                    && parent < prev
                {
                    last_child = Some(prev);
                    prev = parent;
                }
            }
            let existing = last_child.and_then(prefix_at);
            let mut nested = if let Some(last) = &existing {
                last["indent"].to_owned()
            } else {
                let parent = prefix_at(prev)?;
                let width = parent.name("marker")?.len() + parent["gap"].len().max(1);
                format!("{}{}", &parent["indent"], " ".repeat(width))
            };
            let at = indent_at + indent.len();
            if child.len() > 1 {
                // Only a new ordered sublist must start at one.
                let delimiter = &child[child.len() - 1..];
                if let Some(last) = existing.filter(|c| c["marker"].ends_with(delimiter)) {
                    nested.push_str(&next_marker(&last["marker"])?);
                } else {
                    nested.push('1');
                    nested.push_str(delimiter);
                }
                let mut edit = replace(indent_at..at + child.len(), nested)?;
                if renumber {
                    self.renumber(text, &mut edit, None);
                }
                return Some(edit);
            }
            return replace(indent_at..at, nested);
        }
        if key == "backspace" && (shift || at != start + prefix.len()) {
            return None;
        }
        if key == "backspace" || (empty && !shift) {
            if item && !indent.is_empty() && level.is_none_or(|l| l.parent.is_some()) {
                return outdent();
            }
            let keep = if item {
                quotes.len()
            } else {
                quotes.rfind('>')?
            };
            let mut edit = replace(start + keep..at, String::new())?;
            if marker.is_some_and(|m| m.len() > 1) {
                self.renumber(text, &mut edit, None);
            }
            return Some(edit);
        }
        let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
        // New siblings use the first item's spacing. A continuation
        // belongs to the current item and needs its exact source indent.
        let first = if shift {
            None
        } else {
            sibling_prefix(start, &caps)
        };
        let model = first.as_ref().unwrap_or(&caps);
        let mut next = format!("{nl}{quotes}{}", &model["indent"]);
        if let Some(marker) = marker {
            let raw = marker.as_str();
            let space = gap(&model["gap"]);
            if shift {
                next.push_str(&" ".repeat(raw.len() + space.len()));
            } else {
                next.push_str(&next_marker(raw)?);
                next.push_str(&space);
                if let Some(task) = caps.name("task") {
                    next.push_str("[ ]");
                    next.push_str(&gap(&task.as_str()[3..]));
                }
            }
        }
        let mut edit = replace(at..at, next)?;
        if !shift && let Some(marker) = marker.filter(|m| m.len() > 1) {
            self.renumber(text, &mut edit, Some(start + marker.start()));
        }
        Some(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::Document;
    #[test]
    fn ordered_list_indentation_keeps_marker_offsets_and_siblings() {
        let text = "\u{feff} 1. 甲\r\n    - 子项\r\n  2.  乙\r\n   3. 丙";
        let doc = Document::parse(text);
        assert_eq!(
            doc.ordered_lists,
            vec![["1.", "2.", "3."].map(|s| text.find(s).unwrap()).to_vec()]
        );
        let at = text.find("乙").unwrap() + "乙".len();
        let edit = doc.list_edit(text, at, "enter", false).unwrap();
        let mut result = text.to_owned();
        result.replace_range(edit.range, &edit.insert);
        assert_eq!(
            result,
            "\u{feff} 1. 甲\r\n    - 子项\r\n  2.  乙\r\n 3. \r\n   4. 丙"
        );
    }

    #[test]
    fn ordered_list_optional_space_is_not_a_parent() {
        for (source, key, shift, expected) in [
            ("1. 甲\n 5. 乙\n6. 丙", "tab", true, "1. 甲\n5. 乙\n6. 丙"),
            (
                "1. 甲\n 2. 乙\n3. 丙",
                "tab",
                false,
                "1. 甲\n   1. 乙\n2. 丙",
            ),
            (
                "1. 甲\n    1. 乙\n2. 丙",
                "tab",
                true,
                "1. 甲\n2. 乙\n3. 丙",
            ),
            (
                "> 1. 甲\n>   2. 乙",
                "enter",
                false,
                "> 1. 甲\n>   2. 乙\n> 3. ",
            ),
            ("   1. 甲\n2. 乙", "enter", false, "   1. 甲\n2. 乙\n3. "),
            (
                "- 甲\n  - 子\n   - 乙",
                "enter",
                false,
                "- 甲\n  - 子\n   - 乙\n  - ",
            ),
        ] {
            let at = source.find('乙').unwrap() + '乙'.len_utf8();
            let edit = Document::parse(source)
                .list_edit(source, at, key, shift)
                .unwrap();
            let mut result = source.to_owned();
            result.replace_range(edit.range, &edit.insert);
            assert_eq!(result, expected);
        }
    }

    #[test]
    fn alula_smart_prefixes() {
        for (s, suffix) in [
            ("\u{feff}+ 中文", "\n+ "),
            ("1. a\r\n2. b", "\r\n3. "),
            ("> > * [x] 好", "\n> > * [ ] "),
            ("009) b", "\n010) "),
            ("> quote", "\n> "),
            ("- a\n  + b", "\n  + "),
        ] {
            let edit = Document::parse(s)
                .list_edit(s, s.len(), "enter", false)
                .unwrap();
            assert_eq!(edit.insert, suffix);
            assert_eq!(edit.cursor, s.len() + suffix.len());
        }
        for s in [
            "---",
            "* * *",
            "    - code",
            "~~~\n- a",
            "---\n- yaml\n---",
            "$$\n- math\n$$",
            "99.9 kg",
            "abc - a",
        ] {
            let at = s
                .find("- ")
                .map_or(s.len(), |i| s[i..].find('\n').map_or(s.len(), |n| i + n));
            assert!(
                Document::parse(s)
                    .list_edit(s, at, "enter", false)
                    .is_none(),
                "{s}"
            );
        }
    }

    #[test]
    fn ordered_list_preserves_syntax_and_other_groups() {
        for (source, removed, expected) in [
            (
                "\u{feff}009) 壹\r\n010) 贰\r\n011) 叁",
                "010) 贰\r\n",
                "\u{feff}009) 壹\r\n010) 叁",
            ),
            (
                "> 8. a\n> 9. b\n> 10. c\n\n1) x\n9) y",
                "> 9. b\n",
                "> 8. a\n> 9. c\n\n1) x\n9) y",
            ),
            ("4. a\n5. b\n6. c\n7. d", "4. a\n5. b\n", "4. c\n5. d"),
            (
                "1. a\n2. b\n   1. x\n   2. y\n3. c",
                "2. b\n   1. x\n   2. y\n",
                "1. a\n2. c",
            ),
            ("1. a\n2. b\n3. c", "\n2. b", "1. a\n2. c"),
        ] {
            let at = source.find(removed).unwrap();
            let edit = Document::parse(source)
                .ordered_delete(source, at..at + removed.len())
                .unwrap();
            let mut result = source.to_string();
            result.replace_range(edit.range, &edit.insert);
            assert_eq!(result, expected);
            assert_eq!(edit.cursor, at);
        }
        for source in [
            "```md\n1. a\n2. b\n3. c\n```",
            "    1. a\n    2. b\n    3. c",
        ] {
            let at = source.find("2. b").unwrap();
            assert!(
                Document::parse(source)
                    .ordered_delete(source, at..at + 5)
                    .is_none()
            );
        }
    }
}
