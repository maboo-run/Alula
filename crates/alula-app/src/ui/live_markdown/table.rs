//! Rectangles use logical rows. The GFM alignment rule is never a selectable row.
use super::*;
use markdown::mdast::AlignKind;
mod merge;
mod paste;

// Short GFM rows can imply a vast, mostly empty rectangle. Bound the work
// before allocating missing cells or repeating a clipboard value.
const MAX_CELLS: usize = 128 * 1024;
const MAX_BYTES: usize = 8 * 1024 * 1024;
pub(super) const CLIPBOARD_FORMAT: &str = "alula-markdown-cells";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grid {
    pub start: usize,
    pub header_start: usize,
    pub end: usize,
    pub rows: usize,
    pub cols: usize,
}

impl Grid {
    pub fn bounded(self) -> bool {
        self.rows.saturating_mul(self.cols) <= MAX_CELLS
    }

    // A list marker may precede the first cell only. Subsequent table rows
    // follow the rule's container prefix, including all enclosing quotes.
    pub fn continuation(raw: &str) -> Option<&str> {
        let rule = raw.lines().nth(1)?;
        let count = rule
            .bytes()
            .take_while(|c| matches!(c, b' ' | b'\t' | b'>'))
            .count();
        Some(&rule[..count])
    }
}

struct Sheet<'a> {
    header: &'a str,
    continuation: &'a str,
    nl: &'static str,
    rule: Vec<&'a str>,
    rows: Vec<Vec<Cell<'a>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub row: usize,
    pub col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub grid: Grid,
    pub anchor: Slot,
    pub head: Slot,
}

#[derive(Clone, Copy)]
pub(super) enum Edit {
    AddRow(bool),
    AddColumn(bool),
    RemoveRows,
    RemoveColumns,
    Align(&'static str),
    AlignCells(&'static str),
    Clear,
}

const LEFT: &str = "<!--alula:align=left-->";
const CENTER: &str = "<!--alula:align=center-->";
const RIGHT: &str = "<!--alula:align=right-->";

// Only leading app-owned comments are metadata. The first wins so pasted
// duplicate markers cannot override the destination format.
fn cell_alignment(value: &str) -> Option<(AlignKind, usize)> {
    let mut rest = value;
    let mut align = None;
    while rest.starts_with("<!--alula:align=") {
        let Some((prefix, kind)) = [
            (LEFT, AlignKind::Left),
            (CENTER, AlignKind::Center),
            (RIGHT, AlignKind::Right),
        ]
        .into_iter()
        .find(|(prefix, _)| rest.starts_with(prefix)) else {
            break;
        };
        align.get_or_insert(kind);
        rest = &rest[prefix.len()..];
    }
    Some((align?, value.len() - rest.len()))
}

// Check the original node kind so escaped comments and code examples
// remain literal text during export and conversion to a merged table.
pub(in crate::ui) fn aligned_contents(
    mut children: &[Node],
) -> (Option<(AlignKind, usize)>, &[Node]) {
    let mut first = None;
    let mut bytes = 0;
    while let [Node::Html(tag), rest @ ..] = children
        && let Some((align, len)) = cell_alignment(&tag.value)
        && len == tag.value.len()
    {
        first.get_or_insert(align);
        bytes += len;
        children = rest;
    }
    (first.map(|align| (align, bytes)), children)
}

// Keep alignment separate from editable text. Rows can be reshaped and
// replaced without allocating a new String per cell or copying the comment
// onto the clipboard.
#[derive(Clone, Copy, Default)]
struct Cell<'a> {
    text: &'a str,
    align: Option<AlignKind>,
}

impl<'a> From<&'a str> for Cell<'a> {
    fn from(value: &'a str) -> Self {
        match cell_alignment(value) {
            Some((align, n)) => Self {
                text: &value[n..],
                align: Some(align),
            },
            None => Self {
                text: value,
                align: None,
            },
        }
    }
}

impl<'a> Cell<'a> {
    fn paste(&mut self, value: &'a str) {
        let incoming = Self::from(value);
        self.text = incoming.text;
        self.align = self.align.or(incoming.align);
    }
}

fn prefix(align: Option<AlignKind>) -> &'static str {
    match align {
        Some(AlignKind::Left) => LEFT,
        Some(AlignKind::Center) => CENTER,
        Some(AlignKind::Right) => RIGHT,
        _ => "",
    }
}

fn column_alignment(rule: &str) -> AlignKind {
    match (rule.starts_with(':'), rule.ends_with(':')) {
        (true, true) => AlignKind::Center,
        (false, true) => AlignKind::Right,
        _ => AlignKind::Left,
    }
}

impl Selection {
    pub fn rows(self) -> Range<usize> {
        self.anchor.row.min(self.head.row)..self.anchor.row.max(self.head.row) + 1
    }

    pub fn cols(self) -> Range<usize> {
        self.anchor.col.min(self.head.col)..self.anchor.col.max(self.head.col) + 1
    }

    pub fn extend(&mut self, key: &str) {
        let head = &mut self.head;
        match key {
            "up" => head.row = head.row.saturating_sub(1),
            "down" => head.row = (head.row + 1).min(self.grid.rows - 1),
            "left" => head.col = head.col.saturating_sub(1),
            "right" => head.col = (head.col + 1).min(self.grid.cols - 1),
            _ => {}
        }
    }

    pub fn copied(self, blocks: &blocks::Blocks, text: &str) -> Option<String> {
        // A small selection in a large grid only needs metadata decoded
        // for the cells actually copied.
        let rows = blocks.values::<&str>(self.grid, text)?;
        let mut result = String::new();
        for (i, row) in rows[self.rows()].iter().enumerate() {
            if i != 0 {
                result.push('\n');
            }
            for (j, &source) in row[self.cols()].iter().enumerate() {
                if j != 0 {
                    result.push('\t');
                }
                result.push_str(Cell::from(source).text);
            }
        }
        Some(result)
    }

    fn sheet<'a>(self, blocks: &blocks::Blocks, text: &'a str) -> Option<Sheet<'a>> {
        let g = self.grid;
        let raw = text.get(g.start..g.end)?;
        let leading = raw.len() - raw.trim_start_matches([' ', '\t']).len();
        let header = text.get(g.start..g.header_start.max(g.start + leading))?;
        let continuation = Grid::continuation(raw)?;
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let rule: Vec<_> = raw
            .lines()
            .nth(1)?
            .strip_prefix(continuation)?
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if rule.len() != g.cols
            || rule
                .iter()
                .any(|s| !s.chars().all(|c| matches!(c, ':' | '-')))
        {
            return None;
        }
        Some(Sheet {
            header,
            continuation,
            nl,
            rule,
            rows: blocks.values(g, text)?,
        })
    }

    // Change only the leading comments. This preserves hand-formatted
    // separators, spaces, and optional outer pipes without building a Sheet.
    fn align_existing(
        self,
        align: AlignKind,
        blocks: &blocks::Blocks,
        text: &str,
    ) -> Option<(String, usize)> {
        let grid = self.grid;
        let len = grid.end.checked_sub(grid.start)?;
        if len > MAX_BYTES || !grid.bounded() {
            return None;
        }
        let extra = self.rows().len() * self.cols().len() * prefix(Some(align)).len();
        let mut out = String::with_capacity((len + extra).min(MAX_BYTES));
        let mut copied = grid.start;
        let mut caret = None;
        blocks.visit_rows(grid, |row, start, cells, columns| {
            if !self.rows().contains(&row) {
                return Some(());
            }
            for col in self.cols() {
                let cell = cells.get(col)?;
                let at = start + cell.start;
                let old = columns.prefix_len(row, col);
                let default = match columns.auto[col].align {
                    AlignKind::None => AlignKind::Left,
                    other => other,
                };
                let new = prefix((align != default).then_some(align));
                let before = text.get(copied..at - old)?;
                if out.len() + before.len() + new.len() > MAX_BYTES {
                    return None;
                }
                out.push_str(before);
                out.push_str(new);
                copied = at;
                if self.anchor == (Slot { row, col }) {
                    caret = Some(out.len() + cell.len());
                }
            }
            Some(())
        })?;
        let tail = text.get(copied..grid.end)?;
        if out.len() + tail.len() > MAX_BYTES {
            return None;
        }
        out.push_str(tail);
        Some((out, caret?))
    }

    // Serialize one replacement so history cannot expose half a table.
    // For a new first row, the former header becomes the first body row.
    pub fn edit(self, edit: Edit, blocks: &blocks::Blocks, text: &str) -> Option<(String, usize)> {
        if let Edit::AlignCells(marker) = edit
            && let Some(change) = self.align_existing(column_alignment(marker), blocks, text)
        {
            return Some(change);
        }
        // A selection can include implicit cells at the end of a short row.
        // Materialize those with the same bounded serializer as insert/paste.
        let g = self.grid;
        let mut sheet = self.sheet(blocks, text)?;
        let rows = &mut sheet.rows;
        let rule = &mut sheet.rule;
        let mut target = self.anchor;
        match edit {
            Edit::AddRow(after) => {
                target.row = if after {
                    self.rows().end
                } else {
                    self.rows().start
                };
                rows.insert(target.row, vec![Cell::default(); g.cols]);
            }
            Edit::AddColumn(after) => {
                target.col = if after {
                    self.cols().end
                } else {
                    self.cols().start
                };
                rule.insert(target.col, "---");
                for row in rows {
                    row.insert(target.col, Cell::default());
                }
            }
            Edit::RemoveRows => {
                if self.rows().len() == g.rows {
                    return None;
                }
                rows.drain(self.rows());
                target.row = self.rows().start.min(rows.len() - 1);
            }
            Edit::RemoveColumns => {
                if self.cols().len() == g.cols {
                    return None;
                }
                rule.drain(self.cols());
                for row in rows {
                    row.drain(self.cols());
                }
                target.col = self.cols().start.min(rule.len() - 1);
            }
            Edit::Align(marker) => {
                rule[self.cols()].fill(marker);
                for row in rows {
                    for cell in &mut row[self.cols()] {
                        cell.align = None;
                    }
                }
            }
            Edit::AlignCells(marker) => {
                let align = column_alignment(marker);
                for row in &mut rows[self.rows()] {
                    for col in self.cols() {
                        row[col].align = (column_alignment(rule[col]) != align).then_some(align);
                    }
                }
            }
            Edit::Clear => {
                for row in &mut rows[self.rows()] {
                    for cell in &mut row[self.cols()] {
                        cell.text = "";
                    }
                }
            }
        }
        sheet.serialize(target)
    }
}

// Plain text uses the first column. Tab-separated clipboard text already
// carries column boundaries. Keep literal pipes inside their source cell.
fn escape_pipes(body: &str) -> String {
    let mut escaped = String::with_capacity(body.len());
    let mut slash = false;
    for ch in body.chars() {
        if ch == '|' && !slash {
            escaped.push('\\');
        }
        escaped.push(ch);
        slash = ch == '\\' && !slash;
    }
    escaped
}

pub(super) fn cell_text(body: &str) -> String {
    escape_pipes(body)
        .replace("\r\n", "\n")
        .replace(['\r', '\n'], "<br>")
}

pub(super) fn from_text(body: &str, nl: &str) -> Option<(String, usize)> {
    if body.len() > MAX_BYTES {
        return None;
    }
    let escaped = paste::decode(body, !body.contains('\t')).ok()?;
    let count = escaped.split('\n').count().max(3);
    let width = escaped
        .split('\n')
        .map(|line| line.split('\t').count())
        .max()
        .unwrap_or(1);
    let columns = if width == 1 { 3 } else { width };
    if count.saturating_mul(columns) > MAX_CELLS {
        return None;
    }
    let mut rows: Vec<Vec<_>> = escaped
        .split('\n')
        .map(|line| line.split('\t').map(Cell::from).collect())
        .collect();
    rows.resize_with(rows.len().max(3), Vec::new);
    for row in &mut rows {
        row.resize(columns, Cell::default());
    }
    Sheet {
        rows,
        rule: vec!["---"; columns],
        header: "",
        continuation: "",
        nl: if nl == "\r\n" { "\r\n" } else { "\n" },
    }
    .serialize(Slot { row: 0, col: 0 })
}

impl Sheet<'_> {
    fn serialize(&self, target: Slot) -> Option<(String, usize)> {
        let Self {
            rows,
            rule,
            header,
            continuation,
            nl,
        } = self;
        if rows.len().saturating_mul(rule.len()) > MAX_CELLS {
            return None;
        }
        let rule_size = rule.iter().map(|s| s.len() + 3).sum::<usize>() + 1;
        let size = rows
            .iter()
            .try_fold(rule_size + header.len(), |total, row| {
                let bytes = total
                    + nl.len()
                    + continuation.len()
                    + 1
                    + row
                        .iter()
                        .map(|v| prefix(v.align).len() + v.text.len() + 3)
                        .sum::<usize>();
                (bytes <= MAX_BYTES).then_some(bytes)
            })?;
        let mut out = String::with_capacity(size);
        let mut caret = 0;
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                out.push_str(nl);
            }
            out.push_str(if i == 0 { header } else { continuation });
            out.push('|');
            for (j, cell) in row.iter().enumerate() {
                out.push(' ');
                out.push_str(prefix(cell.align));
                out.push_str(cell.text);
                if i == target.row && j == target.col {
                    caret = out.len();
                }
                out.push_str(" |");
            }
            if i == 0 {
                out.push_str(nl);
                out.push_str(continuation);
                out.push('|');
                for marker in rule {
                    out.push(' ');
                    out.push_str(marker);
                    out.push_str(" |");
                }
            }
        }
        Some((out, caret))
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, Edit};

    #[test]
    fn markdown_grid_cell_alignment_node_prefix_matches_source() {
        use super::{Node, aligned_contents, cell_alignment};

        let value =
            "<!--alula:align=center--><!--alula:align=left--><!--保留-->甲<!--alula:align=right-->";
        let raw = format!("| 一 |\n| --- |\n| {value} |");
        let root = markdown::to_mdast(&raw, &super::options()).unwrap();
        let table = &root.children().unwrap()[0];
        let row = &table.children().unwrap()[1];
        let cell = &row.children().unwrap()[0];
        let (prefix, rest) = aligned_contents(cell.children().unwrap());
        assert_eq!(prefix, cell_alignment(value));
        assert!(
            matches!(rest, [Node::Html(h), Node::Text(_), Node::Html(_)] if h.value == "<!--保留-->")
        );
    }

    #[test]
    fn markdown_grid_cell_alignment_survives_text_and_structure() {
        let raw = "| 名 | 数 |\n| --- | ---: |\n| 甲 | A\\|B<br>**乙** |\n| 丙 | 丁 |";
        let doc = Document::parse(raw);
        let s = doc.blocks.cell(raw.find("乙").unwrap()).unwrap();
        let (out, caret) = s.edit(Edit::AlignCells(":---:"), &doc.blocks, raw).unwrap();
        let expected = raw.replace("A\\|B", "<!--alula:align=center-->A\\|B");
        assert_eq!(out, expected);
        assert_eq!(&out[caret..caret + 2], " |");
        let doc = Document::parse(&out);
        let s = doc.blocks.cell(out.find("乙").unwrap()).unwrap();
        assert_eq!(s.copied(&doc.blocks, &out).unwrap(), "A\\|B<br>**乙**");
        let change = |op| s.edit(op, &doc.blocks, &out).unwrap().0;
        assert_eq!(change(Edit::AlignCells(":---:")), expected);
        assert_eq!(change(Edit::AlignCells("---:")), raw);
        assert_eq!(
            change(Edit::AlignCells(":---")),
            expected.replace("=center", "=left")
        );
        assert_eq!(change(Edit::Align("---:")), raw);
        assert_eq!(change(Edit::Clear), expected.replace("A\\|B<br>**乙**", ""));
        assert!(change(Edit::AddColumn(false)).contains("甲 |  | <!--alula:align=center-->A"));
        let (pasted, _) = s.paste("新值", false, &doc.blocks, &out).unwrap();
        assert_eq!(pasted, expected.replace("A\\|B<br>**乙**", "新值"));
        assert_eq!(
            s.paste("<!--alula:align=right-->新值", false, &doc.blocks, &out)
                .unwrap()
                .0,
            pasted
        );
        let other = doc.blocks.cell(out.find('丙').unwrap()).unwrap();
        assert_eq!(
            other.edit(Edit::RemoveRows, &doc.blocks, &out).unwrap().0,
            expected.strip_suffix("\n| 丙 | 丁 |").unwrap()
        );
    }

    #[test]
    fn markdown_grid_cell_alignment_only_touches_selected_source() {
        let raw = "\u{feff}名称|  金额  \r\n:-----|------:\r\n 水费| **12** \r\n 电费 |  34\r\n燃气 |  56";
        let doc = Document::parse(raw);
        let mut range = doc.blocks.cell(raw.find("34").unwrap()).unwrap();
        range.extend("up");
        let (out, caret) = range
            .edit(Edit::AlignCells(":---:"), &doc.blocks, raw)
            .unwrap();
        let table = raw.trim_start_matches('\u{feff}');
        assert_eq!(
            out,
            table
                .replace("**12**", "<!--alula:align=center-->**12**")
                .replace("34", "<!--alula:align=center-->34")
        );
        assert!(out[..caret].ends_with("34"));
        let doc = Document::parse(&out);
        let mut range = doc.blocks.cell(out.find("12").unwrap()).unwrap();
        range.extend("down");
        assert_eq!(
            range
                .edit(Edit::AlignCells("---:"), &doc.blocks, &out)
                .unwrap()
                .0,
            table
        );
    }

    #[test]
    fn markdown_grid_cell_alignment_rectangle_and_column() {
        let raw = "| 一 | 二 |\r\n| :--- | :---: |\r\n|  | **乙** |\r\n| 丙 | 丁 |";
        let doc = Document::parse(raw);
        let mut s = doc.blocks.cell(raw.find("乙").unwrap()).unwrap();
        s.extend("up");
        s.extend("left");
        let (out, _) = s.edit(Edit::AlignCells("---:"), &doc.blocks, raw).unwrap();
        assert_eq!(out.matches("<!--alula:align=right-->").count(), 4);
        assert!(out.contains("| <!--alula:align=right--> | <!--alula:align=right-->**乙** |"));
        assert!(out.ends_with("\r\n| 丙 | 丁 |"));
        let doc = Document::parse(&out);
        let s = doc.blocks.cell(out.find("乙").unwrap()).unwrap();
        let (changed, _) = s.edit(Edit::Align(":---"), &doc.blocks, &out).unwrap();
        assert!(changed.contains("| <!--alula:align=right-->一 | 二 |"));
        assert!(changed.contains("| <!--alula:align=right--> | **乙** |"));
        assert!(changed.contains("| :--- | :--- |"));
    }

    #[test]
    fn markdown_grid_cell_alignment_deduplicates_only_leading_metadata() {
        let raw = "| 一 | 二 |\n| --- | --- |\n| <!--alula:align=center--><!--alula:align=right-->甲 | &#60;!--alula:align=left--&#62; |\n| `<!--alula:align=center-->` | \\<!--alula:align=left--> |";
        let doc = Document::parse(raw);
        let mut selection = doc.blocks.cell(raw.find('甲').unwrap()).unwrap();
        let (out, _) = selection
            .edit(Edit::AlignCells(":---:"), &doc.blocks, raw)
            .unwrap();
        assert_eq!(out, raw.replace("<!--alula:align=right-->", ""));
        selection.extend("right");
        selection.extend("down");
        assert_eq!(
            selection.copied(&doc.blocks, raw).unwrap(),
            "甲\t&#60;!--alula:align=left--&#62;\n`<!--alula:align=center-->`\t\\<!--alula:align=left-->"
        );
    }

    #[test]
    fn alula_table_edit_preserves_gfm_and_endings() {
        let text = "\u{feff}甲 | 乙\r\n:--- | ---:\r\nA\\|B | **文**\r\n\r\n后文";
        let doc = Document::parse(text);
        let s = doc.blocks.cell(text.find('乙').unwrap()).unwrap();
        let (out, caret) = s.edit(Edit::AddColumn(true), &doc.blocks, text).unwrap();
        assert_eq!(
            out,
            "| 甲 | 乙 |  |\r\n| :--- | ---: | --- |\r\n| A\\|B | **文** |  |"
        );
        assert_eq!(&out[caret..caret + 2], " |");
        assert_eq!(&text[..s.grid.start], "\u{feff}");
        assert_eq!(&text[s.grid.end..], "\r\n\r\n后文");
        let (out, _) = s.edit(Edit::RemoveRows, &doc.blocks, text).unwrap();
        assert_eq!(out, "| A\\|B | **文** |\r\n| :--- | ---: |");
    }

    #[test]
    fn alula_table_showcase_selects_the_second_table() {
        let text = crate::ui::live_markdown::SHOWCASE;
        let doc = Document::parse(text);
        let mut selected = doc.blocks.cell(text.find("分工").unwrap()).unwrap();
        for _ in 0..5 {
            selected.extend("down");
        }
        assert_eq!(
            selected.copied(&doc.blocks, text).unwrap(),
            "分工\n\n\n校对"
        );
        let (out, caret) = selected
            .edit(Edit::AddColumn(true), &doc.blocks, text)
            .unwrap();
        assert!(out.contains("| 负责人 | 分工 |  | 备注 |"));
        assert!(out.contains("| 小林 | 校对 |  | A\\|B |"));
        assert_eq!(&out[caret..caret + 2], " |");
        let mut changed = text.to_owned();
        changed.replace_range(selected.grid.start..selected.grid.end, &out);
        assert!(changed.contains("| 阶段 | 状态 | 耗时 |"));
        assert!(changed.contains("> 草稿保留 Markdown 原文"));
    }

    #[test]
    fn alula_table_last_axis_and_short_rows() {
        let text = "| 一 |\n| --- |";
        let doc = Document::parse(text);
        let s = doc.blocks.cell(2).unwrap();
        for op in [Edit::RemoveRows, Edit::RemoveColumns] {
            assert!(s.edit(op, &doc.blocks, text).is_none());
        }
        let text = "| 一 | 二 |\n| --- | --- |\n| A |";
        let doc = Document::parse(text);
        let s = doc.blocks.cell(2).unwrap();
        let (out, _) = s.edit(Edit::AddRow(false), &doc.blocks, text).unwrap();
        assert_eq!(out, "|  |  |\n| --- | --- |\n| 一 | 二 |\n| A |  |");
        let mut missing = doc.blocks.cell(text.find('A').unwrap()).unwrap();
        missing.extend("right");
        let (aligned, _) = missing
            .edit(Edit::AlignCells("---:"), &doc.blocks, text)
            .unwrap();
        assert!(aligned.ends_with("| <!--alula:align=right-->A | <!--alula:align=right--> |"));
    }
}
