use similar::{Algorithm, TextDiff};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffKind {
    Equal,
    Added,
    Removed,
    Modified,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffLine {
    pub number: usize,
    pub text: String,
    /// Byte ranges in text, excluding the line terminator.
    pub changed: Vec<Range<usize>>,
    /// Disjoint byte ranges on this side of the diff, independent of theme.
    pub highlights: Vec<crate::Highlight>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffRow {
    pub old: Option<DiffLine>,
    pub new: Option<DiffLine>,
    pub kind: DiffKind,
}

/// Byte ranges include the original line terminators. A deletion has an
/// empty insertion range in the editor, but still has a visible gutter row.
#[derive(Debug, PartialEq, Eq)]
pub struct LineChange {
    pub old: Range<usize>,
    pub new: Range<usize>,
    pub removed: usize,
    pub added: usize,
    pub rows: Range<usize>,
}

#[derive(Default, Debug)]
pub struct LineChanges {
    pub markers: Vec<DiffKind>,
    pub blocks: Vec<LineChange>,
}

impl LineChanges {
    pub fn block_at(&self, row: usize) -> Option<usize> {
        let index = self.blocks.partition_point(|b| b.rows.end <= row);
        self.blocks.get(index)?.rows.contains(&row).then_some(index)
    }
}

pub fn line_markers(old: &str, new: &str) -> Vec<DiffKind> {
    line_changes(old, new).markers
}

/// Build both the gutter and its reversible edits from the same alignment.
/// Anchor removed lines to the following line, or the last visible row at EOF.
pub fn line_changes(old: &str, new: &str) -> LineChanges {
    let mut marks = vec![DiffKind::Equal; new.lines().count()];
    let mut blocks = Vec::new();
    let last_row = marks
        .len()
        .saturating_sub(usize::from(!new.ends_with('\n')));
    if old.is_empty() {
        marks.fill(DiffKind::Added);
        if !new.is_empty() {
            blocks.push(LineChange {
                old: 0..0,
                new: 0..new.len(),
                removed: 0,
                added: marks.len(),
                rows: 0..marks.len(),
            });
        }
        return LineChanges {
            markers: marks,
            blocks,
        };
    }
    let before: Vec<_> = old.split_inclusive('\n').collect();
    let after: Vec<_> = new.split_inclusive('\n').collect();
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .timeout(std::time::Duration::from_millis(250))
        .diff_slices(&before, &after);
    let (mut old_byte, mut new_byte) = (0, 0);
    for op in diff.ops() {
        let current = op.new_range();
        let start = (old_byte, new_byte);
        old_byte += before[op.old_range()]
            .iter()
            .map(|s| s.len())
            .sum::<usize>();
        new_byte += after[current.clone()]
            .iter()
            .map(|s| s.len())
            .sum::<usize>();
        if op.tag() == similar::DiffTag::Equal {
            continue;
        }
        let mut rows = current.clone();
        let replaced = op.old_range().len().min(current.len());
        marks[current.clone()].fill(DiffKind::Added);
        marks[current.start..current.start + replaced].fill(DiffKind::Modified);
        if op.old_range().len() > replaced {
            let anchor = current.end.min(last_row);
            rows.start = rows.start.min(anchor);
            rows.end = rows.end.max(anchor + 1);
            if anchor == marks.len() {
                marks.push(DiffKind::Removed);
            } else if marks[anchor] == DiffKind::Equal {
                marks[anchor] = DiffKind::Removed;
            }
        }
        blocks.push(LineChange {
            old: start.0..old_byte,
            new: start.1..new_byte,
            removed: op.old_range().len(),
            added: current.len(),
            rows,
        });
    }
    LineChanges {
        markers: marks,
        blocks,
    }
}

pub fn diff(old: &str, new: &str) -> Vec<DiffRow> {
    let old_lines: Vec<_> = old.split_inclusive('\n').collect();
    let new_lines: Vec<_> = new.split_inclusive('\n').collect();
    let changes = TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .timeout(std::time::Duration::from_millis(250))
        .diff_slices(&old_lines, &new_lines);
    let mut rows = Vec::new();
    for op in changes.ops() {
        let old_range = op.old_range();
        let new_range = op.new_range();
        for i in 0..old_range.len().max(new_range.len()) {
            let old_index = old_range.clone().nth(i);
            let new_index = new_range.clone().nth(i);
            let mut old = old_index.map(|index| make_line(index, old_lines[index]));
            let mut new = new_index.map(|index| make_line(index, new_lines[index]));
            let kind = match (old.as_mut(), new.as_mut()) {
                (Some(_), Some(_)) if op.tag() == similar::DiffTag::Equal => DiffKind::Equal,
                (Some(old), Some(new)) => {
                    let (before, after) = diff_word_spans(&old.text, &new.text);
                    old.changed = before;
                    new.changed = after;
                    DiffKind::Modified
                }
                (Some(old), None) => {
                    old.changed
                        .extend(std::iter::once(0..old.text.len()).filter(|r| !r.is_empty()));
                    DiffKind::Removed
                }
                (None, Some(new)) => {
                    new.changed
                        .extend(std::iter::once(0..new.text.len()).filter(|r| !r.is_empty()));
                    DiffKind::Added
                }
                (None, None) => unreachable!(),
            };
            rows.push(DiffRow { old, new, kind });
        }
    }
    rows.shrink_to_fit();
    rows
}

fn make_line(index: usize, line: &str) -> DiffLine {
    let text = line
        .strip_suffix('\n')
        .map(|text| text.strip_suffix('\r').unwrap_or(text))
        .unwrap_or(line);
    DiffLine {
        number: index + 1,
        text: text.into(),
        changed: Vec::new(),
        highlights: Vec::new(),
    }
}

/// Changed UTF-8 byte ranges in two aligned line bodies, without their terminators.
/// Gutter previews already have the line alignment and can request only visible pairs.
pub fn diff_word_spans(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if old.len().max(new.len()) > 16 * 1024 {
        let changed = |len| {
            std::iter::once(0..len)
                .filter(|r: &Range<usize>| !r.is_empty())
                .collect()
        };
        return if old == new {
            (Vec::new(), Vec::new())
        } else {
            (changed(old.len()), changed(new.len()))
        };
    }
    let words = TextDiff::configure()
        .timeout(std::time::Duration::from_millis(5))
        .diff_words(old, new);
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut old_offset = 0;
    let mut new_offset = 0;
    for change in words.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            similar::ChangeTag::Delete => {
                push_span(&mut before, old_offset..old_offset + len);
                old_offset += len;
            }
            similar::ChangeTag::Insert => {
                push_span(&mut after, new_offset..new_offset + len);
                new_offset += len;
            }
            similar::ChangeTag::Equal => {
                old_offset += len;
                new_offset += len;
            }
        }
    }
    (before, after)
}

fn push_span(spans: &mut Vec<Range<usize>>, range: Range<usize>) {
    if let Some(last) = spans.last_mut().filter(|last| last.end == range.start) {
        last.end = range.end;
    } else {
        spans.push(range);
    }
}

/// Zero-based row offsets for the first changed row in each hunk.
pub fn change_rows(rows: &[DiffRow]) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter_map(|(i, row)| {
            (row.kind != DiffKind::Equal && (i == 0 || rows[i - 1].kind == DiffKind::Equal))
                .then_some(i)
        })
        .collect()
}

/// Corresponding rows for unchanged text only. Replacements must never
/// inherit an author's name merely because they occupy the same line.
pub fn matching_rows(before: &str, after: &str) -> Vec<Option<usize>> {
    let a: Vec<_> = before.lines().collect();
    let b: Vec<_> = after.lines().collect();
    let mut rows = vec![None; b.len()];
    for op in TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .timeout(std::time::Duration::from_millis(150))
        .diff_slices(&a, &b)
        .ops()
    {
        if op.tag() == similar::DiffTag::Equal {
            for (from, to) in op.old_range().zip(op.new_range()) {
                rows[to] = Some(from);
            }
        }
    }
    rows
}

#[test]
fn line_markers_preserve_current_file_coordinates() {
    use DiffKind::*;
    assert_eq!(
        line_markers("aa\nbb\nc\nd\ne\n", "aa\nBB\nc\ne\nnew\n"),
        [Equal, Modified, Equal, Removed, Added]
    );
    assert_eq!(line_markers("a\nb\n", "a\n"), [Equal, Removed]);
    assert_eq!(line_markers("a", ""), [Removed]);
    assert_eq!(line_markers("", "one\ntwo"), [Added, Added]);
    assert!(line_markers("", "").is_empty());
}

#[test]
fn line_changes_restore_exact_bytes_in_reverse_order() {
    for (old, new, count) in [
        ("标题🦀\r\n旧\r\n留\r\n尾\r\n", "标题🦀\r\n新\r\n留\r\n", 2),
        ("a\nb\nc\nd\n", "x\nc\nd\ny", 2),
        ("a\rb\n", "a\rc\n", 1),
        ("", "中文\n\n", 1),
        ("one\ntwo", "", 1),
        ("one", "one\n", 1),
        ("", "", 0),
    ] {
        let changes = line_changes(old, new);
        assert_eq!(changes.blocks.len(), count);
        for (row, marker) in changes.markers.iter().enumerate() {
            assert_eq!(changes.block_at(row).is_some(), *marker != DiffKind::Equal);
        }
        let mut restored = new.to_owned();
        for block in changes.blocks.iter().rev() {
            assert!(!block.rows.is_empty());
            restored.replace_range(block.new.clone(), &old[block.old.clone()]);
        }
        assert_eq!(restored, old);
    }
}
