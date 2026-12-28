use crate::{ConflictBlock, ConflictChoice, conflicts};
use alula_platform::i18n::tr;
use anyhow::{Result, ensure};
use std::{collections::VecDeque, ops::Range};

/// Conflict decisions are independent of the text displayed before a choice.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct BlockEdit {
    pub text: String,
    pub order: Vec<ConflictChoice>,
    pub manual: bool,
    pub ignored: Option<ConflictChoice>,
    // Exact byte boundary before the second side and its optional separator.
    // The first side may be an edited draft or an index file without a final LF.
    before_append: Option<usize>,
}
impl BlockEdit {
    pub fn can_ignore(&self, side: ConflictChoice) -> bool {
        if side == ConflictChoice::Both || self.ignored.is_some() {
            return false;
        }
        match self.order.as_slice() {
            [] => !self.manual,
            [chosen] => side != *chosen,
            [_, last] => self.before_append.is_some() && (!self.manual || side == *last),
            _ => false,
        }
    }
    pub fn resolved(&self) -> bool {
        self.manual || !self.order.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Revision {
    text: String,
    spans: Vec<Range<usize>>,
    edits: Vec<BlockEdit>,
}

#[derive(Debug, Clone)]
pub struct MergeSession {
    source: String,
    blocks: Vec<ConflictBlock>,
    marker_lines: Vec<(usize, usize)>,
    revision: Revision,
    undo: VecDeque<(usize, Revision)>,
    redo: Vec<(usize, Revision)>,
    current: usize,
    newline: &'static str,
}
impl MergeSession {
    pub fn new(source: String) -> Result<Self> {
        let blocks = conflicts(&source)?;
        ensure!(!blocks.is_empty(), tr("没有可编辑的冲突块"));
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut marker_lines = Vec::with_capacity(blocks.len());
        let (mut offset, mut line) = (0, 1);
        for block in &blocks {
            line += source[offset..block.range.start].lines().count();
            let start = line;
            line += source[block.range.clone()].lines().count();
            marker_lines.push((start, line));
            offset = block.range.end;
        }
        let mut text = String::new();
        let mut spans = Vec::new();
        offset = 0;
        for b in &blocks {
            text.push_str(&source[offset..b.range.start]);
            let start = text.len();
            text.push_str(&source[b.ours.clone()]);
            spans.push(start..text.len());
            offset = b.range.end;
        }
        text.push_str(&source[offset..]);
        Ok(Self {
            marker_lines,
            revision: Revision {
                text,
                spans,
                edits: vec![BlockEdit::default(); blocks.len()],
            },
            source,
            blocks,
            undo: VecDeque::new(),
            redo: vec![],
            current: 0,
            newline,
        })
    }
    pub fn current(&self) -> usize {
        self.current
    }
    pub fn total(&self) -> usize {
        self.blocks.len()
    }
    pub fn remaining(&self) -> usize {
        self.revision.edits.iter().filter(|e| !e.resolved()).count()
    }
    pub fn edit(&self) -> &BlockEdit {
        &self.revision.edits[self.current]
    }
    pub fn select(&mut self, next: bool) {
        self.current = (self.current + if next { 1 } else { self.total() - 1 }) % self.total();
    }
    pub fn side(&self, choice: ConflictChoice) -> &str {
        let b = &self.blocks[self.current];
        let range = match choice {
            ConflictChoice::Ours => b.ours.clone(),
            ConflictChoice::Theirs => b.theirs.clone(),
            ConflictChoice::Both => b.base.clone().unwrap_or(0..0),
        };
        &self.source[range]
    }
    /// Labels are display-only hints from the current marker pair. They do
    /// not select the stage, the repository path or a Git argument.
    pub fn labels(&self) -> (&str, &str) {
        let mut lines = self.source[self.blocks[self.current].range.clone()].lines();
        (
            lines
                .next()
                .unwrap_or_default()
                .trim_start_matches('<')
                .trim(),
            lines
                .next_back()
                .unwrap_or_default()
                .trim_start_matches('>')
                .trim(),
        )
    }
    pub fn line(&self) -> usize {
        self.marker_lines[self.current].0
    }
    pub fn jump(&mut self, index: usize) {
        if index < self.total() {
            self.current = index;
        }
    }
    pub fn resolved(&self, index: usize) -> bool {
        self.revision
            .edits
            .get(index)
            .is_some_and(BlockEdit::resolved)
    }
    /// Original working-file line numbers, clipped at neighbouring conflict
    /// markers even after one of those blocks has already been resolved.
    pub fn context(&self, before: bool, limit: usize) -> Vec<(usize, &str)> {
        let i = self.current;
        let current = &self.blocks[i].range;
        if before {
            let start = i
                .checked_sub(1)
                .map_or(0, |prev| self.blocks[prev].range.end);
            let mut lines = self.source[start..current.start]
                .lines()
                .rev()
                .take(limit)
                .enumerate()
                .map(|(n, line)| (self.line() - n - 1, line))
                .collect::<Vec<_>>();
            lines.reverse();
            lines
        } else {
            let end = self
                .blocks
                .get(i + 1)
                .map_or(self.source.len(), |b| b.range.start);
            self.source[current.end..end]
                .lines()
                .take(limit)
                .enumerate()
                .map(|(n, line)| (self.marker_lines[i].1 + n, line))
                .collect()
        }
    }
    pub fn document(&self) -> &str {
        &self.revision.text
    }
    pub fn spans(&self) -> &[Range<usize>] {
        &self.revision.spans
    }
    pub fn decision(&self, i: usize) -> &BlockEdit {
        &self.revision.edits[i]
    }

    /// Project the working file with one side chosen, then align with the actual
    /// index stage. Non-conflicting changes can make the two differ. Do not
    /// search for a snippet alone: identical lines may occur in many functions.
    pub fn source_lines(&self, side: ConflictChoice, full: &str) -> Vec<Range<usize>> {
        let mut projection = String::new();
        let mut lines = Vec::new();
        let (mut pos, mut row) = (0, 0);
        for b in &self.blocks {
            let context = &self.source[pos..b.range.start];
            projection.push_str(context);
            row += context.lines().count();
            let part = match side {
                ConflictChoice::Ours => b.ours.clone(),
                ConflictChoice::Theirs => b.theirs.clone(),
                ConflictChoice::Both => b.base.clone().unwrap_or(0..0),
            };
            let piece = &self.source[part];
            let start = row;
            row += piece.lines().count();
            lines.push(start..row);
            projection.push_str(piece);
            pos = b.range.end;
        }
        projection.push_str(&self.source[pos..]);
        if projection == full {
            return lines;
        }
        let old: Vec<_> = projection.lines().collect();
        let new: Vec<_> = full.lines().collect();
        let diff = similar::TextDiff::configure()
            .algorithm(similar::Algorithm::Patience)
            .timeout(std::time::Duration::from_millis(100))
            .diff_slices(&old, &new);
        let mut map = vec![0..0; old.len()];
        for op in diff.ops() {
            let dest = op.new_range();
            for (i, j) in op.old_range().enumerate() {
                map[j] = if op.tag() == similar::DiffTag::Equal {
                    (dest.start + i)..(dest.start + i + 1)
                } else {
                    dest.clone()
                };
            }
        }
        lines
            .into_iter()
            .map(|r| {
                let start = map.get(r.start).map_or(new.len(), |m| m.start);
                if r.is_empty() {
                    start..start
                } else {
                    start..map[r.end - 1].end
                }
            })
            .collect()
    }

    fn checkpoint(&mut self) {
        self.undo.push_back((self.current, self.revision.clone()));
        self.redo.clear();
        while self.undo.len() > 1
            && (self.undo.len() > 100
                || self
                    .undo
                    .iter()
                    .map(|(_, r)| r.text.len() + r.spans.len() * std::mem::size_of::<BlockEdit>())
                    .sum::<usize>()
                    > 16 * 1024 * 1024)
        {
            self.undo.pop_front();
        }
    }
    fn replace(&mut self, edit: BlockEdit) {
        if *self.edit() == edit {
            return;
        }
        self.checkpoint();
        let i = self.current;
        let span = self.revision.spans[i].clone();
        let mut value = if edit.resolved() {
            edit.text.clone()
        } else {
            self.side(ConflictChoice::Ours).to_owned()
        };
        if !value.is_empty() && !value.ends_with('\n') && span.end < self.document().len() {
            value.push_str(self.newline);
        }
        self.revision.text.replace_range(span.clone(), &value);
        let delta = value.len() as isize - span.len() as isize;
        self.revision.spans[i].end = span.start + value.len();
        for other in &mut self.revision.spans[i + 1..] {
            other.start = other.start.saturating_add_signed(delta);
            other.end = other.end.saturating_add_signed(delta);
        }
        self.revision.edits[i] = edit;
    }

    /// Map one native editor replacement onto the decision ranges. Editing a
    /// shared line must never resolve the currently selected conflict.
    pub fn edit_document(&mut self, value: &str) {
        let normalized;
        let value = if self.newline == "\r\n" && value != self.document() {
            normalized = value.replace("\r\n", "\n").replace('\n', "\r\n");
            &normalized
        } else {
            value
        };
        let old = self.document();
        if old == value {
            return;
        }
        let mut start = old
            .bytes()
            .zip(value.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(start) {
            start -= 1;
        }
        let mut suffix = old[start..]
            .bytes()
            .rev()
            .zip(value[start..].bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(old.len() - suffix) {
            suffix -= 1;
        }
        let end = old.len() - suffix;
        let new_end = value.len() - suffix;
        let delta = new_end as isize - end as isize;
        self.checkpoint();
        let mut consumed = false;
        for (i, span) in self.revision.spans.iter_mut().enumerate() {
            if span.end <= start && !(span.start == span.end && span.start == start && !consumed) {
                continue;
            }
            let inserted_before =
                start == end && span.start != span.end && value[..new_end].ends_with('\n');
            if span.start >= end
                && !(start == end && span.start == start && !consumed && !inserted_before)
            {
                span.start = span.start.saturating_add_signed(delta);
                span.end = span.end.saturating_add_signed(delta);
                continue;
            }
            span.start = if consumed {
                new_end
            } else {
                span.start.min(start)
            };
            span.end = span.end.saturating_add_signed(delta).max(new_end);
            let edit = &mut self.revision.edits[i];
            edit.manual = true;
            edit.before_append = None;
            edit.text = value[span.clone()].to_owned();
            if !consumed {
                self.current = i;
                if let Some((index, _)) = self.undo.back_mut() {
                    *index = i;
                }
            }
            consumed = true;
        }
        self.revision.text = value.to_owned();
    }
    pub fn manual(&mut self, text: &str) {
        let text = if self.newline == "\r\n" {
            text.replace("\r\n", "\n").replace('\n', self.newline)
        } else {
            text.to_owned()
        };
        if text != self.edit().text {
            self.replace(BlockEdit {
                text,
                manual: true,
                before_append: None,
                ..self.edit().clone()
            })
        }
    }
    pub fn reset(&mut self) {
        self.replace(BlockEdit::default())
    }
    pub fn accept(&mut self, choice: ConflictChoice) {
        let mut edit = self.edit().clone();
        for side in [ConflictChoice::Ours, ConflictChoice::Theirs] {
            if (side == choice || choice == ConflictChoice::Both) && !edit.order.contains(&side) {
                if !edit.order.is_empty() {
                    edit.before_append = Some(edit.text.len());
                }
                let extra = self.side(side);
                if !extra.is_empty() && !edit.text.is_empty() && !edit.text.ends_with('\n') {
                    edit.text.push_str(self.newline)
                }
                edit.text.push_str(extra);
                edit.order.push(side);
                edit.ignored = None;
            }
        }
        self.replace(edit);
    }
    /// Rejecting an unchosen side keeps the draft byte-for-byte. If both
    /// originals were combined, only split them while still unedited.
    pub fn ignore(&mut self, side: ConflictChoice) {
        use ConflictChoice::*;
        if !self.edit().can_ignore(side) {
            return;
        }
        let keep = if side == Ours { Theirs } else { Ours };
        if self.edit().order.as_slice() == [keep] {
            self.checkpoint();
            self.revision.edits[self.current].ignored = Some(side);
            return;
        }
        let mut edit = self.edit().clone();
        if let Some(end) = edit.before_append.take()
            && edit.order.last() == Some(&side)
        {
            edit.text.truncate(end);
        } else {
            edit.text = self.side(keep).to_owned();
        }
        edit.order = vec![keep];
        edit.ignored = Some(side);
        self.replace(edit);
    }

    pub fn restore(&mut self, side: ConflictChoice) {
        if self.edit().ignored == Some(side) {
            self.checkpoint();
            self.revision.edits[self.current].ignored = None;
        }
    }

    /// Adopt an index version verbatim, including lines outside conflicts.
    /// Re-anchor every decision so later manual edits and appends still work.
    pub fn accept_file(&mut self, side: ConflictChoice, full: &str) {
        if side == ConflictChoice::Both {
            return;
        }
        let starts: Vec<_> = std::iter::once(0)
            .chain(full.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let offset = |line: usize| starts.get(line).copied().unwrap_or(full.len());
        let mut end = 0;
        let mut spans = Vec::with_capacity(self.total());
        let mut edits = Vec::with_capacity(self.total());
        for rows in self.source_lines(side, full) {
            // A replacement in the line diff may span multiple conflicts.
            let start = offset(rows.start).max(end);
            end = offset(rows.end).max(start);
            spans.push(start..end);
            edits.push(BlockEdit {
                text: full[start..end].to_owned(),
                manual: false,
                order: vec![side],
                ignored: None,
                before_append: None,
            });
        }
        let revision = Revision {
            text: full.to_owned(),
            spans,
            edits,
        };
        if self.revision != revision {
            self.checkpoint();
            self.revision = revision;
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some((index, old)) = self.undo.pop_back() {
            self.current = index;
            self.redo
                .push((index, std::mem::replace(&mut self.revision, old)));
        }
    }
    pub fn redo(&mut self) {
        if let Some((index, new)) = self.redo.pop() {
            self.current = index;
            self.undo
                .push_back((index, std::mem::replace(&mut self.revision, new)));
        }
    }
    pub fn output(&self) -> String {
        let mut result = String::with_capacity(self.source.len());
        let mut cursor = 0;
        for (i, span) in self.spans().iter().enumerate() {
            if self.resolved(i) {
                continue;
            }
            result.push_str(&self.document()[cursor..span.start]);
            if !result.is_empty() && !result.ends_with('\n') {
                result.push_str(self.newline);
            }
            result.push_str(&self.source[self.blocks[i].range.clone()]);
            cursor = span.end;
        }
        result.push_str(&self.document()[cursor..]);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{ConflictChoice::*, MergeSession};
    #[test]
    fn merge_ignore_is_local_reversible_and_preserves_manual_text() {
        let block = "<<<<<<< left\r\nA\r\n=======\r\nB\r\n>>>>>>> right\r\n";
        let mut m = MergeSession::new(format!("{block}mid\r\n{block}end")).unwrap();
        m.ignore(Theirs);
        assert_eq!(m.edit().ignored, Some(Theirs));
        assert_eq!(m.output(), format!("A\r\nmid\r\n{block}end"));
        m.undo();
        assert_eq!(m.remaining(), 2);
        m.redo();
        m.accept(Theirs);
        assert_eq!(m.edit().ignored, None);
        assert_eq!(m.edit().text, "A\r\nB\r\n");
        m.ignore(Ours);
        assert_eq!(m.edit().text, "B\r\n");
        m.jump(1);
        m.accept(Theirs);
        m.manual("手改\n");
        m.ignore(Ours);
        assert_eq!(m.output(), "B\r\nmid\r\n手改\r\nend");
        m.restore(Ours);
        assert_eq!(m.edit().ignored, None);
        m.accept(Ours);
        m.ignore(Ours);
        assert_eq!(m.output(), "B\r\nmid\r\n手改\r\nend");
        m.undo();
        m.manual("合并后修改");
        m.ignore(Theirs);
        assert_eq!(m.output(), "B\r\nmid\r\n合并后修改\r\nend");
        m.reset();
        assert_eq!(m.remaining(), 1);
        let mut empty = MergeSession::new("<<<<<<< x\n=======\nY\n>>>>>>> z\nend".into()).unwrap();
        empty.ignore(Theirs);
        assert_eq!(empty.output(), "end");
        assert_eq!(empty.remaining(), 0);
        empty.accept_file(Theirs, "Y");
        empty.accept(Ours);
        empty.ignore(Ours);
        assert_eq!(empty.output(), "Y");
    }

    #[test]
    fn order_manual_repeat_and_history_are_local() {
        let block = "<<<<<<< left\nA\n||||||| base\nO\n=======\nB\n>>>>>>> right\n";
        let mut s = MergeSession::new(format!("start\n{block}mid\n{block}end\n")).unwrap();
        s.accept(Theirs);
        s.accept(Ours);
        s.accept(Theirs);
        assert_eq!(s.output(), format!("start\nB\nA\nmid\n{block}end\n"));
        s.undo();
        assert_eq!(s.edit().text, "B\n");
        s.redo();
        s.select(true);
        s.accept(Ours);
        s.manual("custom");
        s.accept(Both);
        assert_eq!(s.output(), "start\nB\nA\nmid\ncustom\nB\nend\n");
        assert_eq!(s.remaining(), 0);
        s.reset();
        assert_eq!(s.remaining(), 1);
        s.select(false);
        s.undo();
        assert_eq!(s.current(), 1);
        assert_eq!(s.edit().text, "custom\nB\n");
    }
    #[test]
    fn empty_side_and_crlf() {
        let mut s =
            MergeSession::new("<<<<<<< x\r\n=======\r\nY\r\n>>>>>>> z\r\nend".into()).unwrap();
        s.accept(Ours);
        assert_eq!(s.output(), "end");
        assert_eq!(s.remaining(), 0);
        s.manual("a\nb");
        s.accept(Theirs);
        assert_eq!(s.output(), "a\r\nb\r\nY\r\nend");
    }
}

#[test]
fn context_uses_original_rows_and_excludes_marker_neighbours() {
    use ConflictChoice::*;
    let mut m=MergeSession::new("intro\r\nfirst\r\n<<<<<<< A\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> B\r\nbetween\r\n<<<<<<< A\r\nx\r\n=======\r\ny\r\n>>>>>>> B\r\nlast".into()).unwrap();
    assert_eq!(m.context(true, 1), [(2, "first")]);
    assert_eq!(m.context(false, 5), [(8, "between")]);
    m.accept(Theirs);
    m.manual("theirs\nextra\n");
    m.accept(Ours);
    m.jump(1);
    assert_eq!(m.line(), 9);
    assert_eq!(m.context(true, 5), [(8, "between")]);
    assert_eq!(m.context(false, 5), [(14, "last")]);
    m.jump(0);
    assert_eq!(m.edit().text, "theirs\r\nextra\r\nours\r\n");
    assert!(m.resolved(0) && !m.resolved(1));
    m.undo();
    assert_eq!(m.edit().text, "theirs\r\nextra\r\n");
}

#[test]
fn full_merge_context_history_and_partial_save() {
    use ConflictChoice::*;
    let block = "<<<<<<< x\n左\n=======\n右\n>>>>>>> y\n";
    let mut m = MergeSession::new(format!("首\n{block}间\n{block}尾\n")).unwrap();
    assert_eq!(m.document(), "首\n左\n间\n左\n尾\n");
    assert_eq!(
        m.source_lines(Ours, "多\n首\n左\n间\n左\n尾\n"),
        vec![2..3, 4..5]
    );
    m.edit_document("首\n插入\n左\n间\n左\n尾\n");
    assert_eq!(m.remaining(), 2);
    m.jump(1);
    m.accept(Theirs);
    assert_eq!(m.output(), format!("首\n插入\n{block}间\n右\n尾\n"));
    m.edit_document("首\n插入\n手改\n间\n右\n尾\n");
    assert_eq!(m.remaining(), 0);
    assert_eq!(m.output(), m.document());
    m.undo();
    assert_eq!(m.remaining(), 1);
    m.redo();
    m.accept(Theirs);
    assert_eq!(m.output(), "首\n插入\n手改\n右\n间\n右\n尾\n");
    m.edit_document("合并整段\n");
    assert_eq!(m.output(), "合并整段\n");
    m.undo();
    assert_eq!(m.document(), "首\n插入\n手改\n右\n间\n右\n尾\n");
}

#[test]
fn merge_many_repeated_blocks_track_both_sources_and_partial_saves() {
    use ConflictChoice::*;
    // Identical edits at different offsets must stay attached to their own
    // section, including after saving a partially resolved document.
    let mut work = String::new();
    let mut left = String::from("local header\n");
    let mut right = String::new();
    let mut expected = String::new();
    let mut ranges = [Vec::new(), Vec::new()];
    let count = 12;
    for i in 0..count {
        let context = format!("section {i}\n{}", "context\n".repeat(30));
        let ours = "local\n";
        let theirs = "incoming\n".repeat(1 + i % 4);
        work.push_str(&format!(
            "{context}<<<<<<< HEAD\n{ours}=======\n{theirs}>>>>>>> topic\n"
        ));
        for (idx, (file, part)) in [(&mut left, ours), (&mut right, theirs.as_str())]
            .into_iter()
            .enumerate()
        {
            file.push_str(&context);
            let start = file.lines().count();
            file.push_str(part);
            ranges[idx].push(start..start + part.lines().count());
        }
        expected.push_str(&context);
        if i % 3 != 0 {
            expected.push_str(ours);
        }
        if i % 3 != 2 {
            expected.push_str(&theirs);
        }
    }
    let mut draft = MergeSession::new(work).unwrap();
    assert_eq!(draft.total(), count);
    assert_eq!(draft.source_lines(Ours, &left), ranges[0]);
    assert_eq!(draft.source_lines(Theirs, &right), ranges[1]);
    for i in 0..count {
        if i == count / 2 {
            draft = MergeSession::new(draft.output()).unwrap();
        }
        draft.jump(i % (count / 2));
        draft.accept([Theirs, Both, Ours][i % 3]);
        assert_eq!(draft.remaining(), count - i - 1);
        assert_eq!(conflicts(&draft.output()).unwrap().len(), draft.remaining());
    }
    assert_eq!(draft.output(), expected);
}

#[test]
fn merge_accept_file_includes_context_and_undo_is_atomic() {
    use crate::{ConflictChoice::*, MergeSession};
    let mut m = MergeSession::new("自动\r\n<<<<<<< HEAD\r\n左\r\n=======\r\n右\r\n>>>>>>> new\r\n间隔\r\n<<<<<<< HEAD\r\n末尾\r\n=======\r\n>>>>>>> new\r\n".into()).unwrap();
    m.manual("手改\n");
    let previous = m.output();
    let left = "开头\r\n左\r\n间隔\r\n末尾";
    let right = "自动\r\n右\r\n间隔\r\n";
    m.accept_file(Ours, left);
    assert_eq!(m.output(), left);
    assert_eq!(m.remaining(), 0);
    assert_eq!(&m.document()[m.spans()[1].clone()], "末尾");
    m.accept_file(Ours, left);
    m.undo();
    assert_eq!(m.output(), previous);
    assert_eq!(m.remaining(), 1);
    m.redo();
    assert_eq!(m.output(), left);
    m.accept_file(Theirs, right);
    assert_eq!(m.output(), right);
    assert!(m.spans()[1].is_empty());
    m.accept(Ours);
    assert_eq!(m.output(), "自动\r\n右\r\n左\r\n间隔\r\n");
    m.undo();
    m.undo();
    assert_eq!(m.output(), left);
}
