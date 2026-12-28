//! Keep source ranges for the current bounded table. Every structural command
//! validates one replacement, preserving untouched tags, attributes and values.
use super::*;
use crate::ui::live_markdown::table::Edit;
use alula_platform::i18n::tr;

type Change = Result<(Layout, usize), &'static str>;
type Patch = (Range<usize>, String);
const LIMIT: &str = "修改后表格超出显示范围，已保留原文";
const HOLE: &str = "表格缺少单元格，无法调整结构";

fn encoded(value: &str) -> String {
    // Fresh direct edits are literal. Distinguish them from links stored as
    // Markdown text by the old GFM merge converter.
    let text = escape(value).replace('\n', "<br>");
    if text.contains(']') {
        text.replace("](", "&#93;(").replace("][", "&#93;[")
    } else {
        text
    }
}

impl Cell {
    fn resized(&self, raw: &str, rows: usize, cols: usize, content: &str) -> String {
        let mut out = String::new();
        let mut start = self.element.start;
        for attr in &self.spans {
            out.push_str(raw[start..attr.start].trim_end());
            start = attr.end;
        }
        let open = raw[start..self.content.start]
            .trim_end_matches('>')
            .trim_end();
        out.push_str(open);
        if rows > 1 {
            write!(out, " rowspan=\"{rows}\"").unwrap();
        }
        if cols > 1 {
            write!(out, " colspan=\"{cols}\"").unwrap();
        }
        out.push('>');
        out.push_str(content);
        if &raw[self.content.end..self.element.end] == "/>" {
            let tag = &raw[self.element.start + 1..self.element.start + 3];
            write!(out, "</{tag}>").unwrap();
        } else {
            out.push_str(&raw[self.content.end..self.element.end]);
        }
        out
    }

    // Replace only changed text runs. Formatting tags between them survive;
    // source entities and <br> outside the edit remain byte-for-byte intact.
    fn rewrite(&self, raw: &str, value: &str, caret: usize) -> Vec<Patch> {
        let old = &self.text;
        if old == value {
            return Vec::new();
        }
        if self.runs.is_empty() {
            let text = encoded(value);
            if &raw[self.content.end..self.element.end] == "/>" {
                let name = &raw[self.element.start + 1..self.element.start + 3];
                return vec![(
                    self.content.end..self.element.end,
                    format!(">{text}</{name}>"),
                )];
            }
            if old.is_empty() {
                // After deleting the last character, reuse the innermost
                // empty inline style on the next input event.
                let at = raw[self.content.clone()]
                    .find("</")
                    .map_or(self.content.end, |i| self.content.start + i);
                return vec![(at..at, text)];
            }
            return vec![(self.content.clone(), text)];
        }
        let prefix = old
            .chars()
            .zip(value.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        // Two adjacent pictures have the same text marker. Reserve the
        // untouched suffix after the caret before choosing which one changed.
        let prefix = match value.get(caret..) {
            Some(tail) if old.ends_with(tail) => prefix.min(caret).min(old.len() - tail.len()),
            _ => prefix,
        };
        let suffix = old[prefix..]
            .chars()
            .rev()
            .zip(value[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        let end = old.len() - suffix;
        let mut insert = &value[prefix..value.len() - suffix];
        let mut start = self.runs.partition_point(|r| r.text.end <= prefix);
        if start > 0
            && (start == self.runs.len()
                || (prefix == end && &old[self.runs[start].text.clone()] == "\n"))
        {
            start -= 1;
        }
        // Pictures occupy a single object-replacement character in the
        // editor. Typing next to one must not serialize that placeholder
        // over the original <img> or legacy Markdown image.
        if prefix == end {
            let run = &self.runs[start];
            if matches!(&old[run.text.clone()], "\u{fffc}" | "\n") {
                let at = if prefix == 0 {
                    self.content.start
                } else if prefix == old.len() {
                    self.content.end
                } else if prefix == run.text.start {
                    run.source.start
                } else {
                    run.source.end
                };
                return vec![(at..at, encoded(insert))];
            }
        }
        let mut patches = Vec::new();
        let mut removed = 0;
        for run in &self.runs[start..] {
            let r = run.text.clone();
            if r.start < removed {
                continue;
            }
            if let Some(link) = &run.legacy_link
                && prefix <= r.start
                && link.end <= end
                && insert.is_empty()
            {
                patches.push((link.source.clone(), String::new()));
                removed = link.end;
                if removed == end {
                    break;
                }
                continue;
            }
            let left = &old[r.start..prefix.max(r.start)];
            let right = &old[end.min(r.end)..r.end];
            patches.push((
                run.source.clone(),
                encoded(&format!("{left}{insert}{right}")),
            ));
            insert = "";
            if r.end >= end {
                break;
            }
        }
        patches
    }
}

impl Layout {
    pub fn raw(&self) -> &str {
        &self.raw
    }
    pub fn at(&self, row: usize, col: usize) -> Option<usize> {
        self.cells
            .iter()
            .position(|c| c.rows.contains(&row) && c.cols.contains(&col))
    }
    pub fn selected(&self, a: usize, b: usize) -> Option<(Range<usize>, Range<usize>)> {
        if a == b {
            let cell = self.cells.get(a)?;
            return Some((cell.rows.clone(), cell.cols.clone()));
        }
        let (a, b) = (self.cells.get(a)?, self.cells.get(b)?);
        let mut rows = a.rows.start.min(b.rows.start)..a.rows.end.max(b.rows.end);
        let mut cols = a.cols.start.min(b.cols.start)..a.cols.end.max(b.cols.end);
        loop {
            let before = (rows.len(), cols.len());
            for c in &self.cells {
                if c.rows.start < rows.end
                    && c.rows.end > rows.start
                    && c.cols.start < cols.end
                    && c.cols.end > cols.start
                {
                    rows = rows.start.min(c.rows.start)..rows.end.max(c.rows.end);
                    cols = cols.start.min(c.cols.start)..cols.end.max(c.cols.end);
                }
            }
            if before == (rows.len(), cols.len()) {
                return Some((rows, cols));
            }
        }
    }
    fn apply(&self, mut patches: Vec<Patch>, row: usize, col: usize) -> Change {
        patches.sort_by_key(|(r, _)| (r.start, r.end));
        let mut out = String::with_capacity(self.raw.len());
        let mut pos = 0;
        for (range, replacement) in patches {
            out.push_str(self.raw.get(pos..range.start).ok_or(tr(INVALID))?);
            out.push_str(&replacement);
            pos = range.end;
            if out.len() > MAX_BYTES {
                return Err(tr(LIMIT));
            }
        }
        out.push_str(&self.raw[pos..]);
        if out.trim().lines().any(|line| line.trim().is_empty()) {
            return Err(tr(INVALID));
        }
        let mut next = layout(&out).map_err(|_| tr(LIMIT))?;
        // Plain HTML tables use a different renderer. A neutral span keeps
        // this table interactive after the last merged cell is split/removed.
        if next.cells.iter().all(|c| c.spans.is_empty()) {
            out.insert_str(next.cells[0].element.start + 3, " colspan=\"1\"");
            next = layout(&out).map_err(|_| tr(LIMIT))?;
        }
        let index = next.at(row, col).ok_or(tr(HOLE))?;
        Ok((next, index))
    }

    #[cfg(test)]
    pub fn edit(&self, index: usize, value: &str) -> Change {
        self.edit_at(index, value, value.len())
    }

    pub fn edit_at(&self, index: usize, value: &str, caret: usize) -> Change {
        let cell = self.cells.get(index).ok_or(tr(INVALID))?;
        if value.len() > MAX_BYTES {
            return Err(tr(LIMIT));
        }
        let value = value.replace("\r\n", "\n").replace('\r', "\n");
        let (next, i) = self.apply(
            cell.rewrite(&self.raw, &value, caret),
            cell.rows.start,
            cell.cols.start,
        )?;
        if next.cells[i].text != value {
            return Err(tr(INVALID));
        }
        Ok((next, i))
    }

    fn row(&self, row: usize) -> &[Cell] {
        let start = self.cells.partition_point(|c| c.rows.start < row);
        let end = self.cells.partition_point(|c| c.rows.start <= row);
        &self.cells[start..end]
    }

    fn insert_cells(&self, r: usize, col: usize, value: String) -> Result<Patch, &'static str> {
        if let Some(c) = self.row(r).iter().find(|c| c.cols.start >= col) {
            return Ok((c.element.start..c.element.start, value));
        }
        let row = &self.rows[r];
        let html = &self.raw[row.clone()];
        if html.ends_with("/>") {
            let name = html.get(1..3).ok_or(tr(INVALID))?;
            return Ok((row.end - 2..row.end, format!(">{value}</{name}>")));
        }
        let end = row.start + html.rfind("</").ok_or(tr(INVALID))?;
        Ok((end..end, value))
    }

    fn alignments(&self) -> [&'static str; MAX_COLS] {
        let mut attrs = [""; MAX_COLS];
        // Single-column cells carry the original column alignment when
        // available. Fall back to the span when it covers the whole column.
        for c in self.cells.iter().rev() {
            let attr = match c.align {
                AlignKind::Left => " align=\"left\"",
                AlignKind::Right => " align=\"right\"",
                AlignKind::Center => " align=\"center\"",
                AlignKind::None => "",
            };
            for slot in &mut attrs[c.cols.clone()] {
                if c.cols.len() == 1 || slot.is_empty() {
                    *slot = attr;
                }
            }
        }
        attrs
    }

    pub fn split(&self, index: usize) -> Change {
        let cell = self.cells.get(index).ok_or(tr(INVALID))?;
        if !cell.merged() {
            return Err(tr("请选择要拆分的合并单元格"));
        }
        let first = cell.resized(&self.raw, 1, 1, &self.raw[cell.content.clone()]);
        let mut patches = vec![(cell.element.clone(), first)];
        let attrs = self.alignments();
        for r in cell.rows.clone() {
            let header = if r == cell.rows.start {
                cell.header
            } else {
                self.row(r).first().is_some_and(|c| c.header)
            };
            let mut extra = String::new();
            for col in cell.cols.clone() {
                if (r, col) != (cell.rows.start, cell.cols.start) {
                    extra.push_str(&empty_cell(header, attrs[col]));
                }
            }
            if !extra.is_empty() {
                patches.push(self.insert_cells(r, cell.cols.end, extra)?);
            }
        }
        self.apply(patches, cell.rows.start, cell.cols.start)
    }

    pub fn merge(&self, a: usize, b: usize) -> Change {
        let (rows, cols) = self.selected(a, b).ok_or(tr(INVALID))?;
        if a == b {
            return Err(tr("请选择至少两个单元格"));
        }
        let first = self.at(rows.start, cols.start).ok_or(tr(HOLE))?;
        let mut patches = Vec::new();
        let mut content = String::new();
        let mut area = 0;
        for (i, cell) in self.cells.iter().enumerate() {
            if rows.contains(&cell.rows.start) && cols.contains(&cell.cols.start) {
                area += cell.rows.len() * cell.cols.len();
                if !cell.text.is_empty() {
                    if !content.is_empty() {
                        content.push_str("<br>");
                    }
                    content.push_str(&self.raw[cell.content.clone()]);
                }
                if i != first {
                    patches.push((self.remove_element(cell.element.clone()), String::new()));
                }
            }
        }
        if area != rows.len() * cols.len() {
            return Err(tr(HOLE));
        }
        let cell = &self.cells[first];
        patches.push((
            cell.element.clone(),
            cell.resized(&self.raw, rows.len(), cols.len(), &content),
        ));
        self.apply(patches, rows.start, cols.start)
    }
    fn resize(&self, cell: &Cell, h: usize, w: usize) -> String {
        cell.resized(&self.raw, h, w, &self.raw[cell.content.clone()])
    }

    // Include a tag's own indentation and newline during removal. Leaving
    // an empty line inside a table would terminate the Markdown HTML block.
    fn prefix(&self, start: usize) -> Range<usize> {
        let before = &self.raw[..start];
        if let Some(nl) = before.rfind('\n')
            && before[nl + 1..].trim().is_empty()
        {
            (nl - usize::from(before[..nl].ends_with('\r')))..start
        } else {
            start..start
        }
    }

    fn remove_element(&self, element: Range<usize>) -> Range<usize> {
        self.prefix(element.start).start..element.end
    }

    fn add_row(&self, rows: Range<usize>, col: usize, after: bool) -> Change {
        let mut patches = Vec::new();
        let mut occupied = [false; MAX_COLS];
        let at = if after { rows.end } else { rows.start };
        for c in &self.cells {
            if c.rows.start < at && at < c.rows.end {
                occupied[c.cols.clone()].fill(true);
                patches.push((
                    c.element.clone(),
                    self.resize(c, c.rows.len() + 1, c.cols.len()),
                ));
            }
        }
        let r = at - usize::from(after);
        let pos = if after {
            self.rows[r].end
        } else {
            self.rows[r].start
        };
        let prefix = &self.raw[self.prefix(self.rows[r].start)];
        let mut row = String::from("<tr>");
        let header = !after && self.row(r).first().is_some_and(|c| c.header);
        let attrs = self.alignments();
        for (i, &taken) in occupied[..self.x.len() - 1].iter().enumerate() {
            if !taken {
                row.push_str(&empty_cell(header, attrs[i]));
            }
        }
        row.push_str("</tr>");
        if after {
            row.insert_str(0, prefix);
        } else {
            row.push_str(prefix);
        }
        patches.push((pos..pos, row));
        self.apply(patches, at, col)
    }

    fn delete_rows(&self, rows: Range<usize>, col: usize) -> Change {
        if rows.len() == self.rows.len() {
            return Err(tr("请至少保留一行"));
        }
        let mut patches = Vec::new();
        for r in rows.clone() {
            patches.push((self.remove_element(self.rows[r].clone()), String::new()));
        }
        // A vertical span whose first row is removed survives at its first
        // remaining row. Insert all such cells in column order, including
        // when the destination used to be an empty, fully covered <tr/>.
        let mut moved = Vec::new();
        for c in &self.cells {
            let removed = overlap(&c.rows, &rows);
            if removed == 0 || removed == c.rows.len() {
                continue;
            }
            let new = self.resize(c, c.rows.len() - removed, c.cols.len());
            if c.rows.start < rows.start {
                patches.push((c.element.clone(), new));
            } else {
                moved.push((c.cols.start, new));
            }
        }
        moved.sort_by_key(|(col, _)| *col);
        if !moved.is_empty() {
            let dest = self.row(rows.end);
            let next = |col| dest.partition_point(|c| c.cols.start < col);
            for group in moved.chunk_by(|a, b| next(a.0) == next(b.0)) {
                let cells = group.iter().map(|(_, s)| s.as_str()).collect();
                patches.push(self.insert_cells(rows.end, group[0].0, cells)?);
            }
        }
        self.apply(
            patches,
            rows.start.min(self.rows.len() - rows.len() - 1),
            col,
        )
    }

    fn add_column(&self, cols: Range<usize>, row: usize, after: bool) -> Change {
        let at = if after { cols.end } else { cols.start };
        let mut patches = Vec::new();
        let mut occupied = [false; MAX_ROWS];
        for c in &self.cells {
            if c.cols.start < at && at < c.cols.end {
                occupied[c.rows.clone()].fill(true);
                patches.push((
                    c.element.clone(),
                    self.resize(c, c.rows.len(), c.cols.len() + 1),
                ));
            }
        }
        for (r, &taken) in occupied[..self.rows.len()].iter().enumerate() {
            if !taken {
                let header = self.row(r).first().is_some_and(|c| c.header);
                patches.push(self.insert_cells(r, at, empty_cell(header, ""))?);
            }
        }
        self.apply(patches, row, at)
    }

    pub fn change(&self, a: usize, b: usize, op: Edit) -> Change {
        let (rows, cols) = self.selected(a, b).ok_or(tr(INVALID))?;
        let width = self.x.len() - 1;
        if !matches!(op, Edit::Align(_) | Edit::AlignCells(_) | Edit::Clear)
            && self
                .cells
                .iter()
                .map(|c| c.rows.len() * c.cols.len())
                .sum::<usize>()
                != width * self.rows.len()
        {
            return Err(tr(HOLE));
        }
        let mut patches = Vec::new();
        let mut col = cols.start;
        match op {
            Edit::AddRow(after) => return self.add_row(rows, col, after),
            Edit::AddColumn(after) => return self.add_column(cols, rows.start, after),
            Edit::RemoveRows => return self.delete_rows(rows, col),
            Edit::RemoveColumns => {
                if cols.len() == width {
                    return Err(tr("请至少保留一列"));
                }
                for c in &self.cells {
                    let n = overlap(&c.cols, &cols);
                    if n > 0 {
                        if n == c.cols.len() {
                            patches.push((self.remove_element(c.element.clone()), String::new()));
                        } else {
                            patches.push((
                                c.element.clone(),
                                self.resize(c, c.rows.len(), c.cols.len() - n),
                            ));
                        }
                    }
                }
                col = col.min(width - cols.len() - 1);
            }
            Edit::Align(marker) | Edit::AlignCells(marker) => {
                let align = match marker {
                    ":---" => "left",
                    ":---:" => "center",
                    "---:" => "right",
                    _ => return Err(tr(INVALID)),
                };
                let whole_column = matches!(op, Edit::Align(_));
                for c in &self.cells {
                    if overlap(&c.cols, &cols) > 0 && (whole_column || rows.contains(&c.rows.start))
                    {
                        if let Some(attr) = &c.alignment {
                            patches.push((attr.clone(), format!("align=\"{align}\"")));
                        } else {
                            let at = c.content.start
                                - usize::from(self.raw[..c.content.start].ends_with('>'));
                            patches.push((at..at, format!(" align=\"{align}\"")));
                        }
                    }
                }
            }
            Edit::Clear => {
                for c in &self.cells {
                    if rows.contains(&c.rows.start) && cols.contains(&c.cols.start) {
                        patches.push((c.content.clone(), String::new()));
                    }
                }
            }
        }
        self.apply(patches, rows.start, col)
    }
}

fn overlap(left: &Range<usize>, right: &Range<usize>) -> usize {
    left.end
        .min(right.end)
        .saturating_sub(left.start.max(right.start))
}

fn empty_cell(header: bool, attr: &str) -> String {
    let tag = if header { "th" } else { "td" };
    format!("<{tag}{attr}></{tag}>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_grid_html_split_keeps_explicit_alignment() {
        let raw =
            "<table><tr><td colspan=2 ALIGN=RIGHT title='示例 colspan=3'>内容</td></tr></table>";
        let (grid, _) = layout(raw).unwrap().split(0).unwrap();
        assert!(
            grid.cells
                .iter()
                .all(|c| matches!(c.align, AlignKind::Right))
        );
        assert!(grid.raw().contains("title='示例 colspan=3'"));
        let (grid, _) = grid.change(0, 1, Edit::Align(":---:")).unwrap();
        assert!(
            grid.cells
                .iter()
                .all(|c| matches!(c.align, AlignKind::Center))
        );
    }

    #[test]
    fn markdown_grid_html_last_cell_and_empty_styles() {
        let raw = "<table><tr><th colspan=2>标题</th></tr><tr><td><strong>红</strong></td><td/></tr></table>";
        let grid = layout(raw).unwrap();
        let (grid, i) = grid.edit(2, "尾").unwrap();
        assert_eq!(grid.raw(), raw.replace("<td/>", "<td>尾</td>"));
        let (grid, i) = grid.edit(i, "尾&文").unwrap();
        let (grid, i) = grid.edit(i, "").unwrap();
        let (grid, i) = grid.edit(i, "\n\n再写👨‍👧&<>").unwrap();
        assert_eq!(grid.cells[i].text, "\n\n再写👨‍👧&<>");
        assert!(
            grid.raw()
                .ends_with("<td><br><br>再写👨‍👧&amp;&lt;&gt;</td></tr></table>")
        );
        let (grid, _) = grid.edit(1, "").unwrap();
        let (grid, _) = grid.edit(1, "色").unwrap();
        assert!(grid.raw().contains("<strong>色</strong>"));
    }

    #[test]
    fn markdown_grid_html_indented_tags_and_breaks() {
        let raw = "<table>\r\n  <tr>\r\n    <th colspan='2'>标题&#13;<br>换行</th>\r\n  </tr>\r\n  <tr>\r\n    <td>甲</td>\r\n    <td>乙</td>\r\n  </tr>\r\n</table>";
        let grid = layout(raw).unwrap();
        let (merged, _) = grid.merge(1, 2).unwrap();
        assert!(
            merged.raw().lines().all(|s| !s.trim().is_empty()),
            "{}",
            merged.raw()
        );
        let (short, _) = grid.change(2, 2, Edit::RemoveColumns).unwrap();
        assert!(
            short.raw().lines().all(|s| !s.trim().is_empty()),
            "{}",
            short.raw()
        );
        assert!(
            grid.cells[0]
                .lines
                .iter()
                .all(|s| !s.contains(['\r', '\n']))
        );
    }

    #[test]
    fn markdown_grid_html_align_cells() {
        let raw = r#"<table><tr><th colspan=2>表头</th></tr><tr><td ALIGN=left rowspan=2 title='跨行'><b>甲</b></td><td>乙</td></tr><tr><td/></tr></table>"#;
        let grid = layout(raw).unwrap();
        let (right, i) = grid.change(1, 1, Edit::AlignCells("---:")).unwrap();
        assert_eq!(i, 1);
        assert_eq!(right.raw(), raw.replace("ALIGN=left", "align=\"right\""));
        let (center, i) = right.change(3, 2, Edit::AlignCells(":---:")).unwrap();
        assert_eq!(i, 2);
        assert_eq!(
            center.raw(),
            right
                .raw()
                .replace("<td>", "<td align=\"center\">")
                .replace("<td/>", "<td align=\"center\"/>")
        );
        let (edited, _) = center.edit(3, "填").unwrap();
        assert!(edited.raw().contains("<td align=\"center\">填</td>"));
        let (column, _) = edited.change(2, 2, Edit::Align(":---")).unwrap();
        assert!(column.cells[0].merged());
        assert!(matches!(column.cells[0].align, AlignKind::Left));
        assert!(matches!(column.cells[1].align, AlignKind::Right));
        assert!(matches!(column.cells[2].align, AlignKind::Left));
        assert!(matches!(column.cells[3].align, AlignKind::Left));
    }

    #[test]
    fn markdown_grid_html_change_alignment_and_clear() {
        let raw = "<table><tr><th align='left' colspan=2>题</th></tr><tr><td align=\"left\">一</td><td>二</td></tr></table>";
        let (grid, i) = layout(raw)
            .unwrap()
            .change(1, 1, Edit::Align("---:"))
            .unwrap();
        assert_eq!(i, 1);
        assert!(matches!(grid.cells[0].align, AlignKind::Right));
        assert!(matches!(grid.cells[1].align, AlignKind::Right));
        assert!(matches!(grid.cells[2].align, AlignKind::None));
        let (grid, _) = grid.change(0, 0, Edit::Clear).unwrap();
        assert!(grid.cells[0].text.is_empty() && grid.cells[0].merged());
        assert_eq!(grid.cells[2].text, "二");
        assert!(grid.change(0, 1, Edit::RemoveRows).is_err());
        assert!(grid.change(0, 0, Edit::RemoveColumns).is_err());
    }

    #[test]
    fn markdown_grid_html_insert_and_delete_across_spans() {
        let raw = "<table>\r\n  <tr><th colspan=2>题</th></tr>\r\n  <tr><td rowspan=2>左</td><td>右上</td></tr>\r\n  <tr><td>右下</td></tr>\r\n  </table>";
        let (grid, i) = layout(raw)
            .unwrap()
            .change(2, 2, Edit::AddRow(true))
            .unwrap();
        assert_eq!(grid.at(2, 1), Some(i));
        assert_eq!(grid.cells[1].rows, 1..4);
        assert!(grid.raw().contains("\r\n  <tr><td></td></tr>"));
        let (grid, i) = grid.change(i, i, Edit::AddColumn(false)).unwrap();
        assert_eq!(grid.at(2, 1), Some(i));
        assert_eq!(grid.cells[0].cols, 0..3);
        let j = grid.at(1, 2).unwrap();
        let (grid, _) = grid.change(j, j, Edit::RemoveRows).unwrap();
        assert_eq!(grid.cells[1].rows, 1..3);
        assert_eq!(grid.cells[1].text, "左");
        assert!(!grid.raw().contains("右上"));
        let k = grid.at(2, 0).unwrap();
        let (grid, _) = grid.change(k, k, Edit::RemoveColumns).unwrap();
        assert_eq!(grid.cells[0].cols, 0..2);
        assert_eq!(grid.cells[0].text, "题");
        assert!(!grid.raw().contains("左"));
        assert_eq!(grid.cells[grid.at(2, 1).unwrap()].text, "右下");
        let (grid, _) = grid.change(0, 0, Edit::RemoveRows).unwrap();
        assert!(SPAN.is_match(grid.raw()));
        assert!(!grid.raw().contains("题"));
        assert!(!grid.raw().replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn markdown_grid_html_edit_roundtrip() {
        let raw = "  <table>\r\n  <tr><th colspan=2>说明<br>加 &amp; 减</th></tr>\r\n  <tr><td title='a>b'><strong>一</strong></td><td>二&nbsp;三</td></tr>\r\n  </table>";
        let grid = layout(raw).unwrap();
        assert_eq!(grid.raw(), raw);
        assert_eq!(grid.cells[0].text, "说明\n加 & 减");
        assert_eq!(grid.cells[1].offset(), raw.find("<strong>").unwrap());
        assert_eq!(grid.at(0, 1), Some(0));
        assert_eq!(grid.at(1, 1), Some(2));
        assert_eq!(grid.at(2, 0), None);
        assert_eq!(grid.edit(0, &grid.cells[0].text).unwrap().0.raw(), raw);
        let (edited, i) = grid.edit(1, "<i>一&二\r\n三</i>").unwrap();
        assert_eq!(i, 1);
        assert_eq!(
            edited.raw(),
            raw.replace("一", "&lt;i&gt;一&amp;二<br>三&lt;/i&gt;")
        );
        let grid = edited;
        assert_eq!(grid.cells[i].text, "<i>一&二\n三</i>");
        let (edited, _) = grid.edit(0, "说明\n中文 & 减").unwrap();
        assert!(
            edited
                .raw()
                .contains("<th colspan=2>说明<br>中文 &amp; 减</th>")
        );
        assert_eq!(edited.cells[0].text, "说明\n中文 & 减");
    }

    #[test]
    fn markdown_grid_html_split_inside_spans_and_merge_again() {
        let raw = "<table>\n<tr><th>前</th><th>甲</th><th align=\"right\">乙</th><th>后</th></tr>\n<tr><td rowspan='2'>左</td><td align='center' rowspan=\"2\" colspan=\"2\"><b>中</b><br>间</td><td>右上</td></tr>\n<tr><td>右下</td></tr>\n</table>";
        let grid = layout(raw).unwrap();
        let start = grid.at(2, 2).unwrap();
        assert_eq!(grid.selected(start, start), Some((1..3, 1..3)));
        let (split, i) = grid.split(start).unwrap();
        assert_eq!(start, i);
        assert!(split.raw().contains("<td rowspan='2'>左</td>"));
        assert!(
            split
                .raw()
                .contains("<td align='center'><b>中</b><br>间</td>")
        );
        assert!(
            split
                .raw()
                .contains("<td align=\"right\"></td><td>右下</td>")
        );
        let grid = split;
        assert_eq!(grid.cells[i].text, "中\n间");
        assert_eq!(grid.cells[grid.at(2, 2).unwrap()].text, "");
        let (edited, j) = grid.edit(grid.at(2, 2).unwrap(), "新值").unwrap();
        let (merged, k) = edited.merge(j, i).unwrap();
        assert_eq!(k, i);
        assert!(merged.raw().contains("<b>中</b><br>间<br>新值"));

        assert_eq!(merged.cells[k].text, "中\n间\n新值");
        assert_eq!(merged.at(2, 2), Some(k));
        assert_eq!(merged.cells[merged.at(2, 3).unwrap()].text, "右下");
    }

    #[test]
    fn markdown_grid_html_split_whole_table() {
        let raw = "<table><tr><th rowspan=3 colspan=2>甲<br>乙</th></tr><tr></tr><tr/></table>";
        let (split, i) = layout(raw).unwrap().split(0).unwrap();
        assert_eq!(i, 0);
        assert!(SPAN.is_match(split.raw()));
        let grid = split;
        assert_eq!(grid.cells.len(), 6);
        assert!(grid.cells[..2].iter().all(|c| c.header));
        assert!(grid.cells[2..].iter().all(|c| !c.header));
        assert!(grid.cells.iter().all(|c| !c.merged()));
        assert_eq!(grid.cells[0].text, "甲\n乙");
        assert!(grid.cells[1..].iter().all(|c| c.text.is_empty()));
        assert!(grid.split(0).is_err());
        let (merged, _) = grid.merge(5, 0).unwrap();
        assert!(
            merged
                .raw()
                .contains("<th rowspan=\"3\" colspan=\"2\">甲<br>乙</th>")
        );
    }

    #[test]
    fn markdown_grid_html_expand_selection_and_bound_edits() {
        let raw = "<table><tr><td>1</td><td rowspan=2>2</td><td>3</td></tr><tr><td>4</td><td rowspan=2>5</td></tr><tr><td colspan=2>6</td></tr></table>";
        let grid = layout(raw).unwrap();
        assert_eq!(grid.selected(2, 0), Some((0..3, 0..3)));
        let (all, i) = grid.merge(0, 2).unwrap();
        assert_eq!(all.cells[i].text, "1\n2\n3\n4\n5\n6");
        assert!(grid.edit(1, &"大".repeat(MAX_BYTES)).is_err());
        assert!(grid.edit(0, &"行\n".repeat(300)).is_err());
        assert!(grid.edit(usize::MAX, "无效").is_err());
        assert!(grid.split(1000).is_err());
        assert!(grid.merge(0, 0).is_err());
        assert!(grid.merge(0, 123).is_err());
        let holes = "<table><tr><td colspan=2>1</td></tr><tr><td>2</td></tr></table>";
        assert!(layout(holes).unwrap().merge(0, 1).is_err());
    }
}
