//! Vertical geometry stays in the input's scroll model. Each visual row paints
//! its own part of a block, including when the first row is off screen.
use super::columns::{Column, Columns};
use super::table::{Grid, Selection, Slot};
use super::*;
use alula_platform::i18n::tr;
use gpui_component::input::LineProjection;
use markdown::mdast::{AlignKind, Table};
use std::collections::BTreeMap;
mod alert;
use alert::Alert;
pub(in crate::ui) use alert::export_callout_title;
mod wrap;
pub(super) use wrap::Wrap;

const CELL_PAD: f32 = 10.;

#[derive(Default)]
pub(super) struct Blocks(BTreeMap<usize, Row>, Vec<Arc<Columns>>);

struct Row {
    end: usize,
    kind: Kind,
}

enum Kind {
    Table {
        grid: Grid,
        index: usize,
        header: bool,
        stripe: bool,
        columns: Arc<Columns>,
        cells: Vec<Range<usize>>,
        projection: LineProjection,
        wrap: wrap::Wrap,
    },
    Separator,
    Code {
        body: Option<SharedString>,
        fence: usize,
        first: bool,
        last: bool,
        empty: bool,
    },
    Quote {
        depth: usize,
        marker: usize,
        alert: Option<Alert>,
        title: bool,
    },
    Item(list_layout::Item),
    Rule,
}

pub(super) fn quote_inset(depth: usize) -> Pixels {
    depth * px(14.)
}

// A lazy continuation may omit some or all of the parent quote markers.
// An explicit shallower prefix returns to that column. With no markers at
// all, inherit the paragraph's parsed depth. Never eat an escaped '>'.
fn quote_prefix(line: &str, depth: usize) -> (usize, usize) {
    let mut rest = line;
    let mut count = 0;
    for _ in 0..depth {
        let Some(after) = rest.trim_start_matches([' ', '\t']).strip_prefix('>') else {
            break;
        };
        rest = after.strip_prefix([' ', '\t']).unwrap_or(after);
        count += 1;
    }
    (
        if count == 0 { depth } else { count },
        line.len() - rest.len(),
    )
}

// Only HTML break nodes split cells. Backticks, escaped tags and raw
// examples in code blocks stay literal.
fn breaks(node: &Node, out: &mut Vec<Range<usize>>) {
    if let Node::Html(h) = node
        && super::is_break(&h.value)
        && let Some(p) = node.position()
    {
        out.push(p.start.offset..p.end.offset);
    }
    if let Some(children) = node.children() {
        for child in children {
            breaks(child, out);
        }
    }
}

impl Blocks {
    pub(super) fn bind_tables(&self, s: &Workspace) {
        if self.1.is_empty() {
            return;
        }
        let Some(path) = &s.selected else { return };
        let path = s
            .root
            .as_ref()
            .map_or_else(|| path.clone(), |root| root.join(path));
        for (i, columns) in self.1.iter().enumerate() {
            columns.bind(format!("{}#{i}", path.display()), s);
        }
    }
    pub(super) fn collect(
        &mut self,
        node: &Node,
        text: &str,
        prefix: usize,
        level: list_layout::Level,
        details: &mut details::Details,
    ) {
        if !matches!(
            node,
            Node::Table(_)
                | Node::Code(_)
                | Node::Blockquote(_)
                | Node::ListItem(_)
                | Node::ThematicBreak(_)
        ) {
            return;
        }
        let Some(p) = node.position() else { return };
        let start = p.start.offset;
        let end = p.end.offset;
        let raw = &text[start..end];
        let first = start - text[..start].rsplit('\n').next().unwrap_or_default().len();
        let mut offset = first + prefix;
        let mut add = |line: &str, kind| {
            // A UTF-8 BOM belongs to the input's first row but not the AST.
            let origin = if offset == prefix { 0 } else { offset };
            self.0.insert(
                origin,
                Row {
                    end: offset + line.trim_end_matches(['\r', '\n']).len(),
                    kind,
                },
            );
            offset += line.len();
        };
        match node {
            Node::Table(table) => self.table(table, &text[first..end], offset, prefix),
            Node::Code(code) => {
                let marker = raw
                    .trim_start()
                    .chars()
                    .next()
                    .filter(|c| matches!(c, '`' | '~'));
                let ticks = raw
                    .trim_start()
                    .chars()
                    .take_while(|c| Some(*c) == marker)
                    .count();
                let mut lines = text[first..end]
                    .split_inclusive('\n')
                    .enumerate()
                    .peekable();
                while let Some((i, line)) = lines.next() {
                    let trim = line.trim();
                    let closing = lines.peek().is_none()
                        && trim.len() >= ticks
                        && trim.chars().all(|c| Some(c) == marker);
                    let fence = if ticks >= 3 && (i == 0 || closing) {
                        line.len() - line.trim_start().len()
                            + if i == 0 { ticks } else { trim.len() }
                    } else {
                        0
                    };
                    add(
                        line,
                        Kind::Code {
                            body: (i == 0).then(|| SharedString::from(code.value.clone())),
                            fence: if first == 0 && i == 0 && fence > 0 {
                                fence + prefix
                            } else {
                                fence
                            },
                            first: i == 0,
                            last: lines.peek().is_none(),
                            empty: code.value.is_empty() && i == 1 && fence == 0,
                        },
                    );
                }
            }
            Node::Blockquote(_) => {
                let alert = Alert::parse(raw);
                let depth = level.quotes + 1;
                if let Some(open) = alert.and_then(|a| a.open) {
                    details.block(
                        text,
                        prefix,
                        first..end,
                        details::Block::Callout(depth),
                        open,
                    );
                }
                for (i, line) in text[first..end].split_inclusive('\n').enumerate() {
                    let (depth, marker) = quote_prefix(line, depth);
                    let bom = if first == 0 && i == 0 { prefix } else { 0 };
                    add(
                        line,
                        Kind::Quote {
                            depth,
                            marker: marker + bom,
                            alert,
                            title: i == 0,
                        },
                    );
                }
            }
            Node::ListItem(item) => {
                let line = text[first..end].lines().next().unwrap_or_default();
                let bom = if first == 0 { prefix } else { 0 };
                let item = list_layout::Item::new(
                    line,
                    start - first,
                    bom,
                    end + prefix,
                    item.checked,
                    level,
                );
                add(line, Kind::Item(item));
            }
            Node::ThematicBreak(_) => add(&text[first..end], Kind::Rule),
            _ => {}
        }
    }

    fn table(&mut self, table: &Table, raw: &str, mut offset: usize, prefix: usize) {
        // Long prose wraps. Limit its influence on neighboring labels to
        // roughly one line of body text, regardless of the paragraph length.
        use unicode_width::UnicodeWidthStr;
        let mut weights = vec![8usize; table.align.len()];
        let mut overrides = BTreeMap::new();
        for (r, row) in table.children.iter().enumerate() {
            if let Some(cells) = row.children() {
                for (c, (cell, weight)) in cells.iter().zip(&mut weights).enumerate() {
                    // A break starts a new visual fragment. A URL or HTML
                    // attribute never contributes to the column's text width.
                    let mut widest = 0;
                    let mut current = 0;
                    let Some(nodes) = cell.children() else {
                        continue;
                    };
                    let (alignment, parts) = aligned_contents(nodes);
                    if let Some(info) = alignment {
                        overrides.insert((r, c), info);
                    }
                    for part in parts {
                        match part {
                            Node::Html(h) if super::is_break(&h.value) => {
                                current = 0;
                            }
                            Node::Image(_) | Node::ImageReference(_) => current += 5,
                            Node::Html(h) if h.value.to_ascii_lowercase().starts_with("<img ") => {
                                current += 5
                            }
                            _ => current += part.to_string().width(),
                        }
                        widest = widest.max(current);
                    }
                    *weight = (*weight).max((widest + 3).min(96));
                }
            }
        }
        let total = weights.iter().sum::<usize>() as f32;
        let auto = table
            .align
            .iter()
            .zip(weights)
            .map(|(&align, n)| Column {
                align,
                share: n as f32 / total,
            })
            .collect();
        let columns = Arc::new(Columns::new(auto, overrides));
        self.1.push(columns.clone());
        let grid = Grid {
            start: offset,
            header_start: table
                .position
                .as_ref()
                .map_or(offset, |p| p.start.offset + prefix),
            end: offset + raw.len(),
            rows: table.children.len(),
            cols: columns.auto.len(),
        };
        let mut rows = table.children.iter();
        for (i, line) in raw.split_inclusive('\n').enumerate() {
            let end = offset + line.trim_end_matches(['\r', '\n']).len();
            // The first input row includes the BOM, which mdast skips.
            let origin = if offset == prefix { 0 } else { offset };
            let kind = if i == 1 {
                Kind::Separator
            } else {
                let Some(Node::TableRow(row)) = rows.next() else {
                    break;
                };
                let cells: Vec<_> = row
                    .children
                    .iter()
                    .enumerate()
                    .filter_map(|(col, cell)| {
                        let children = cell.children()?;
                        let Some(first) = children.first() else {
                            let mut pos = prefix + cell.position()?.end.offset;
                            // The final empty cell can include the closing pipe.
                            if pos == end && line.trim_end().ends_with('|') {
                                pos = offset + line.trim_end().len() - 1;
                            }
                            if pos >= offset + 2
                                && &line.as_bytes()[pos - offset - 2..pos - offset] == b"  "
                            {
                                pos -= 1;
                            }
                            let at = pos - origin;
                            return Some(at..at);
                        };
                        let mut at = prefix + first.position()?.start.offset;
                        // mdast starts a leading escaped Text at the escaped
                        // character. Keep its backslash when rewriting a row.
                        if matches!(first, Node::Text(_))
                            && at > prefix + cell.position()?.start.offset
                            && at > offset
                            && line.as_bytes()[at - offset - 1] == b'\\'
                        {
                            at -= 1;
                        }
                        let hidden = columns.prefix_len(i.saturating_sub(1), col);
                        Some(
                            at - origin + hidden
                                ..prefix + children.last()?.position()?.end.offset - origin,
                        )
                    })
                    .collect();
                let mut rows = vec![Vec::with_capacity(cells.len())];
                let mut tags = Vec::new();
                for (cell, node) in cells.iter().zip(&row.children) {
                    tags.clear();
                    breaks(node, &mut tags);
                    rows.resize_with(rows.len().max(tags.len() + 1), Vec::new);
                    let mut at = cell.start;
                    for (n, tag) in tags.iter().enumerate() {
                        rows[n].push(at..prefix + tag.start - origin);
                        at = prefix + tag.end - origin;
                    }
                    rows[tags.len()].push(at..cell.end);
                }
                Kind::Table {
                    projection: LineProjection::new(rows.into()),
                    wrap: Default::default(),
                    grid,
                    index: i.saturating_sub(1),
                    header: i == 0,
                    stripe: i >= 3 && i % 2 == 1,
                    columns: columns.clone(),
                    cells,
                }
            };
            self.0.insert(origin, Row { end, kind });
            offset += line.len();
        }
    }

    fn row(&self, start: usize) -> Option<(usize, &Row)> {
        let (&from, row) = self.0.range(..=start).next_back()?;
        (start <= row.end).then_some((from, row))
    }

    pub(super) fn in_block(&self, caret: usize) -> bool {
        self.row(caret).is_some()
    }

    pub(super) fn alert_title(&self, start: usize, caret: usize, dark: bool) -> Option<Hsla> {
        let row = self.0.get(&start)?;
        let Kind::Quote {
            alert: Some(alert),
            title: true,
            ..
        } = row.kind
        else {
            return None;
        };
        (!(start..=row.end).contains(&caret)).then(|| alert.color(dark))
    }

    pub(super) fn item_or_quote(&self, start: usize) -> Option<bool> {
        // List editing starts after a possible BOM, painting starts at byte 0.
        match self.row(start)?.1.kind {
            Kind::Item(_) => Some(true),
            Kind::Quote { .. } => Some(false),
            _ => None,
        }
    }

    pub(super) fn items(
        &self,
        range: Range<usize>,
    ) -> impl DoubleEndedIterator<Item = (usize, &list_layout::Item)> {
        self.0
            .range(range)
            .filter_map(|(&start, row)| match &row.kind {
                Kind::Item(item) => Some((start, item)),
                _ => None,
            })
    }

    pub(super) fn prose_starts(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().filter_map(|(&start, row)| {
            matches!(row.kind, Kind::Item(_) | Kind::Quote { .. }).then_some(start)
        })
    }

    pub(super) fn list_item(&self, start: usize) -> Option<&list_layout::Item> {
        match &self.row(start)?.1.kind {
            Kind::Item(item) => Some(item),
            _ => None,
        }
    }

    pub(super) fn opener_at(&self, caret: usize) -> bool {
        matches!(self.row(caret),Some((_,Row{kind:Kind::Code{first:true, fence:3,..},end})) if *end==caret)
    }

    pub(super) fn language_label(&self, start: usize, caret: usize) -> bool {
        let Some(Row {
            end,
            kind: Kind::Code {
                first: true, fence, ..
            },
        }) = self.0.get(&start)
        else {
            return false;
        };
        *fence > 0 && start + fence < *end && !(start..=*end).contains(&caret)
    }

    pub(super) fn code_body(&self, start: usize) -> Option<&SharedString> {
        match &self.0.get(&start)?.kind {
            Kind::Code { body, .. } => body.as_ref(),
            _ => None,
        }
    }

    pub(super) fn code_fence(&self, start: usize) -> Option<bool> {
        match &self.row(start)?.1.kind {
            Kind::Code { fence, .. } => Some(*fence > 0),
            _ => None,
        }
    }

    pub(super) fn image_column_alignment(&self, offset: usize) -> Option<embeds::ImageAlign> {
        let (_, row) = self.table_row(offset)?;
        let Kind::Table { columns, index, .. } = &row.kind else {
            return None;
        };
        let col = self.cell(offset)?.head.col;
        columns.auto.get(col)?;
        Some(match columns.alignment(*index, col) {
            AlignKind::Right => embeds::ImageAlign::Right,
            AlignKind::Center => embeds::ImageAlign::Center,
            _ => embeds::ImageAlign::Left,
        })
    }

    pub(super) fn image_fragment(&self, start: usize, offset: usize) -> Option<Range<usize>> {
        let Kind::Table { projection, .. } = &self.0.get(&start)?.kind else {
            return None;
        };
        projection
            .0
            .iter()
            .flatten()
            .find(|r| r.contains(&offset))
            .cloned()
    }

    pub(super) fn image_limit(&self, start: usize, offset: usize, width: Pixels) -> Pixels {
        if let Some(Row {
            kind: Kind::Table { cells, columns, .. },
            ..
        }) = self.0.get(&start)
            && let Some(i) = cells.iter().position(|r| r.contains(&offset))
            && i < columns.auto.len()
        {
            return (columns.layout(width).width(i) - px(2. * CELL_PAD)).max(px(1.));
        }
        width
    }

    // Leave room below the last cell for the scrollbar. The projected
    // row centers its contents, so reserve the same padding on both sides.
    pub(super) fn reserve_scrollbar(
        &self,
        start: usize,
        width: Pixels,
        height: Pixels,
        rows: &mut LineProjection,
    ) {
        if let Some(Row {
            kind:
                Kind::Table {
                    columns,
                    grid,
                    index,
                    ..
                },
            ..
        }) = self.0.get(&start)
            && *index + 1 == grid.rows
            && columns.layout(width).total > width + px(0.5)
            && let Some(last) = rows.0.len().checked_sub(1)
        {
            rows.reserve(last, rows.row_height(last, height) + px(16.), height);
        }
    }

    pub(super) fn projection(&self, start: usize) -> Option<LineProjection> {
        match &self.0.get(&start)?.kind {
            Kind::Separator => Some(LineProjection::default()),
            Kind::Table {
                projection,
                cells,
                columns,
                ..
            } if cells.len() <= columns.auto.len() => Some(projection.clone()),
            _ => None,
        }
    }

    pub(super) fn hit(
        &self,
        start: usize,
        offset: usize,
        visual: usize,
        x: Pixels,
        width: Pixels,
    ) -> usize {
        let fallback = start + offset;
        let Some(row) = self.0.get(&start) else {
            return fallback;
        };
        let (origin, row) = match &row.kind {
            Kind::Separator => {
                let Some((&origin, header)) = self.0.range(..start).next_back() else {
                    return fallback;
                };
                (origin, header)
            }
            _ => (start, row),
        };
        let Kind::Table {
            columns,
            cells,
            projection,
            wrap,
            ..
        } = &row.kind
        else {
            return fallback;
        };
        let layout = columns.layout(width);
        let i = layout.edges[1..]
            .partition_point(|edge| x + layout.shift >= *edge)
            .min(columns.auto.len().saturating_sub(1));
        let Some(cell) = cells.get(i) else {
            return fallback;
        };
        let projection = wrap.current(projection);
        let part = projection.0.get(visual).and_then(|v| {
            v.iter()
                .find(|s| s.start >= cell.start && s.end <= cell.end)
        });
        origin
            + match part {
                Some(r) if start == origin => offset.clamp(r.start, r.end),
                _ => cell.end,
            }
    }

    fn table_row(&self, caret: usize) -> Option<(usize, &Row)> {
        let (start, row) = self.row(caret)?;
        if matches!(row.kind, Kind::Separator) {
            self.0.range(..start).next_back().map(|(&at, r)| (at, r))
        } else {
            Some((start, row))
        }
    }

    pub(super) fn cell(&self, caret: usize) -> Option<Selection> {
        let (from, row) = self.table_row(caret)?;
        let Kind::Table {
            grid, index, cells, ..
        } = &row.kind
        else {
            return None;
        };
        let col = cells
            .iter()
            .position(|cell| cell.end >= caret - from)
            .unwrap_or(cells.len().saturating_sub(1));
        let slot = Slot {
            row: *index,
            col: col.min(grid.cols.checked_sub(1)?),
        };
        Some(Selection {
            grid: *grid,
            anchor: slot,
            head: slot,
        })
    }

    pub(super) fn cell_span(&self, selection: Selection) -> Option<Range<usize>> {
        let first = self.row(selection.grid.start)?.0;
        let (start, row) = self
            .0
            .range(first..selection.grid.end)
            .nth(selection.head.row + usize::from(selection.head.row > 0))?;
        let Kind::Table { cells, grid, .. } = &row.kind else {
            return None;
        };
        if *grid != selection.grid {
            return None;
        }
        let c = cells.get(selection.head.col)?;
        Some(start + c.start..start + c.end)
    }

    // Only an insertion point in actual content (including an empty cell)
    // should focus a column. Prefixes and outer pipes are plain source entry.
    pub(super) fn active_column(&self, caret: usize) -> Option<usize> {
        let (start, row) = self.row(caret)?;
        let Kind::Table { cells, .. } = &row.kind else {
            return None;
        };
        cells
            .iter()
            .position(|cell| (cell.start..=cell.end).contains(&(caret - start)))
    }

    fn adjacent_row(&self, start: usize, down: bool) -> Option<(usize, &Row)> {
        let (&at, row) = if down {
            self.0
                .range(start + 1..)
                .find(|(_, row)| !matches!(row.kind, Kind::Separator))?
        } else {
            self.0
                .range(..start)
                .rev()
                .find(|(_, row)| !matches!(row.kind, Kind::Separator))?
        };
        Some((at, row))
    }

    // Step through source cells only. A short row can omit trailing cells,
    // and the GFM delimiter and visual <br> lines never receive focus.
    pub(super) fn tab_target(&self, caret: usize, back: bool) -> Option<usize> {
        let (from, row) = self.row(caret)?;
        let Kind::Table { cells, grid, .. } = &row.kind else {
            return None;
        };
        if back {
            if let Some(cell) = cells.iter().rfind(|c| from + c.end < caret) {
                return Some(from + cell.start);
            }
        } else if let Some(cell) = cells.iter().find(|c| from + c.start > caret) {
            return Some(from + cell.start);
        }
        let (start, row) = self.adjacent_row(from, !back)?;
        let Kind::Table {
            cells, grid: other, ..
        } = &row.kind
        else {
            return None;
        };
        let cell = if back { cells.last()? } else { cells.first()? };
        (grid == other).then_some(start + cell.start)
    }

    // Arrow keys cross hidden cell metadata in one step. Preserve the
    // original cursor behavior for unannotated pipe tables.
    pub(super) fn alignment_step(&self, caret: usize, left: bool) -> Option<usize> {
        let (start, row) = self.row(caret)?;
        let Kind::Table {
            cells,
            columns,
            index,
            ..
        } = &row.kind
        else {
            return None;
        };
        let at = caret - start;
        let col = cells.partition_point(|c| if left { c.end < at } else { c.end <= at });
        let cell = cells.get(col)?;
        if at > cell.start || columns.prefix_len(*index, col) == 0 {
            return None;
        }
        if left {
            let previous = col.checked_sub(1).map_or(0, |i| cells[i].end);
            (previous < at).then_some(start + previous)
        } else {
            (at < cell.start).then_some(start + cell.start)
        }
    }

    // A break is a single editing unit, including when several are adjacent.
    pub(super) fn adjacent_break(&self, caret: usize, left: bool) -> Option<Range<usize>> {
        let (start, row) = self.row(caret)?;
        let Kind::Table {
            projection, cells, ..
        } = &row.kind
        else {
            return None;
        };
        let local = caret - start;
        let cell = cells.iter().find(|c| c.start <= local && local <= c.end)?;
        let mut lines = projection
            .0
            .iter()
            .flatten()
            .filter(|r| r.start >= cell.start && r.end <= cell.end);
        let mut previous = lines.next()?;
        for next in lines {
            if (left && next.start == local) || (!left && previous.end == local) {
                return Some(start + previous.end..start + next.start);
            }
            previous = next;
        }
        None
    }

    // Visit real GFM cells in source order. Short rows omit trailing cells.
    pub(super) fn visit_rows(
        &self,
        grid: Grid,
        mut visit: impl FnMut(usize, usize, &[Range<usize>], &Columns) -> Option<()>,
    ) -> Option<()> {
        if !grid.bounded() {
            return None;
        }
        let first = self.row(grid.start)?.0;
        let mut count = 0;
        for (&start, row) in self.0.range(first..grid.end) {
            let Kind::Table {
                grid: other,
                cells,
                index,
                columns,
                ..
            } = &row.kind
            else {
                continue;
            };
            if grid != *other || cells.len() > grid.cols || *index != count {
                return None;
            }
            visit(*index, start, cells, columns)?;
            count += 1;
        }
        (count == grid.rows).then_some(())
    }

    // Read the original GFM spans, never split cell text on escaped pipes.
    pub(super) fn values<'a, T: From<&'a str> + Clone>(
        &self,
        grid: Grid,
        text: &'a str,
    ) -> Option<Vec<Vec<T>>> {
        let mut rows = Vec::new();
        self.visit_rows(grid, |index, start, cells, columns| {
            let mut values = Vec::with_capacity(grid.cols);
            for (col, c) in cells.iter().enumerate() {
                let prefix = columns.prefix_len(index, col);
                values.push(text.get(start + c.start - prefix..start + c.end)?.into());
            }
            values.resize(grid.cols, "".into());
            rows.push(values);
            Some(())
        })?;
        Some(rows)
    }

    pub(super) fn highlight(
        &self,
        selection: Selection,
        start: usize,
        b: Bounds<Pixels>,
        w: &mut Window,
        cx: &App,
    ) {
        let Some((_, row)) = self.table_row(start) else {
            return;
        };
        let Kind::Table {
            grid,
            index,
            columns,
            ..
        } = &row.kind
        else {
            return;
        };
        if *grid != selection.grid || !selection.rows().contains(index) {
            return;
        }
        let cols = selection.cols();
        let layout = columns.layout(b.size.width);
        let left = b.left() + layout.x(cols.start);
        let right = b.left() + layout.x(cols.end);
        let accent = cx.theme().primary;
        let rect = Bounds::new(point(left, b.top()), size(right - left, b.size.height));
        w.paint_quad(fill(rect, accent.opacity(0.16)));
        for x in [left, right - px(1.)] {
            w.paint_quad(fill(
                Bounds::new(point(x, b.top()), size(px(1.), b.size.height)),
                accent,
            ));
        }
        let rows = selection.rows();
        if *index == rows.start && (self.header(start) || *index > 0) {
            w.paint_quad(fill(
                Bounds::new(rect.origin, size(right - left, px(1.))),
                accent,
            ));
        }
        if *index + 1 == rows.end {
            w.paint_quad(fill(
                Bounds::new(point(left, b.bottom() - px(1.)), size(right - left, px(1.))),
                accent,
            ));
        }
        #[cfg(test)]
        BLOCKS.with_borrow_mut(|seen| seen.selected_cells += cols.len());
    }

    pub(super) fn move_cell(
        &self,
        reader: &Entity<InputState>,
        down: bool,
        w: &mut Window,
        cx: &mut App,
    ) {
        let input = reader.read(cx);
        let caret = input.cursor();
        if self.active_column(caret).is_none() {
            return;
        }
        let preferred = input.caret_bounds().map(|b| {
            let h = input.code_viewport().1;
            input.index_for_mouse_position(b.center() + point(px(0.), if down { h } else { -h }))
        });
        let Some(target) = self.vertical_cell(caret, down, preferred) else {
            return;
        };
        reader.update(cx, |r, cx| {
            if pair::plain_caret(r, w, cx) {
                r.set_cursor_position(reading::cursor(&r.value(), target), w, cx);
                cx.stop_propagation();
            }
        });
    }

    // Keep vertical movement in the same column across the invisible
    // delimiter. Use the source ranges from GFM, including empty cells.
    pub(super) fn vertical_cell(
        &self,
        caret: usize,
        down: bool,
        preferred: Option<usize>,
    ) -> Option<usize> {
        let (start, row) = self.row(caret)?;
        let Kind::Table {
            columns,
            cells,
            projection,
            wrap,
            ..
        } = &row.kind
        else {
            return None;
        };
        let column = self.active_column(caret)?;
        let local = caret - start;
        let cell = &cells[column];
        let projection = wrap.current(projection);
        let mut parts = projection
            .0
            .iter()
            .flatten()
            .filter(|r| r.start >= cell.start && r.end <= cell.end);
        // The byte shared by soft-wrapped neighbors is the next row's start.
        let current = parts
            .clone()
            .rfind(|r| r.start <= local && local <= r.end)?;
        let next = if down {
            parts.find(|r| r.start > current.start)
        } else {
            parts.rfind(|r| r.start < current.start)
        };
        let endpoint = |rows: &LineProjection, part: &Range<usize>| {
            if local == current.start || rows.row(part.end) != rows.row(part.start) {
                part.start
            } else {
                part.end
            }
        };
        if let Some(part) = next {
            if (part.start == current.end || part.end == current.start)
                && let Some(at) = preferred.and_then(|pos| pos.checked_sub(start))
                && part.contains(&at)
            {
                return Some(start + at);
            }
            return Some(start + endpoint(&projection, part));
        }
        let (target, row) = self.adjacent_row(start, down)?;
        let Kind::Table {
            columns: other,
            projection: other_lines,
            wrap: other_wrap,
            cells: dest,
            ..
        } = &row.kind
        else {
            return None;
        };
        if !Arc::ptr_eq(columns, other) {
            return None;
        }
        let dest = dest.get(column)?;
        let other_lines = other_wrap.current(other_lines);
        let mut lines = other_lines
            .0
            .iter()
            .flatten()
            .filter(|r| r.start >= dest.start && r.end <= dest.end);
        let part = if down {
            lines.next()?
        } else {
            lines.next_back()?
        };
        Some(target + endpoint(&other_lines, part))
    }

    pub(super) fn header(&self, start: usize) -> bool {
        matches!(
            self.row(start),
            Some((
                _,
                Row {
                    kind: Kind::Table { header: true, .. },
                    ..
                }
            ))
        )
    }

    pub(super) fn arrange(
        &self,
        start: usize,
        colors: &RenderStyle,
        line: &mut ShapedLine,
        w: &Window,
    ) {
        let caret = colors.caret;
        let Some((from, row)) = self.row(start) else {
            return;
        };
        let whole = start == from && start + line.len() >= row.end;
        let active = (from..=row.end).contains(&caret);
        let inset = match &row.kind {
            Kind::Code { fence, .. } => (
                if !active && start == from { *fence } else { 0 },
                px(panel::INSET
                    + if self.language_label(start, caret) {
                        32.
                    } else {
                        0.
                    }),
            ),
            Kind::Quote {
                depth,
                marker,
                alert,
                title,
            } => {
                let left = quote_inset(*depth);
                if !active
                    && whole
                    && *title
                    && let Some(alert) = alert
                {
                    alert.arrange(line, left);
                    return;
                }
                let skip = if !active && start == from { *marker } else { 0 };
                (skip, left)
            }
            Kind::Item(item) if start == from => {
                item.arrange(line, start, colors, w);
                return;
            }
            Kind::Separator => (line.len(), px(0.)),
            Kind::Rule if !active => (line.len(), px(0.)),
            _ => return,
        };
        let (skip, padding) = inset;
        let dx = padding - line.x_for_index(skip);
        let layout = private_layout(line);
        for run in &mut layout.runs {
            run.glyphs.retain_mut(|glyph| {
                glyph.position.x += dx;
                glyph.index >= skip
            });
        }
        layout.width += dx;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &self,
        start: usize,
        caret: usize,
        b: Bounds<Pixels>,
        leading: Pixels,
        line: &ShapedLine,
        marker: &controls::Marker,
        colors: markdown_style::Paint,
        w: &mut Window,
        cx: &mut App,
    ) {
        let Some((from, row)) = self.row(start) else {
            return;
        };
        let active = (from..=row.end).contains(&caret);
        let theme = cx.theme();
        let border = colors.border;
        let heading = colors.header;
        let accent = colors.accent;
        let h = b.size.height;
        let width = b.size.width;
        let rect = |x: Pixels, y: Pixels, width: Pixels, height: Pixels| {
            Bounds::new(b.origin + point(x, y), size(width, height))
        };
        let vertical = |x| rect(x, px(0.), px(1.), h);
        let horizontal = |y| rect(px(0.), y, width, px(1.));
        match &row.kind {
            Kind::Table {
                columns,
                header,
                stripe,
                grid,
                index,
                ..
            } => {
                let layout = columns.layout(width);
                let mut b = b;
                b.size.width = width.min(layout.total);
                let horizontal =
                    |y| Bounds::new(b.origin + point(px(0.), y), size(b.size.width, px(1.)));
                if *header {
                    w.paint_quad(fill(b, heading));
                    w.paint_quad(fill(horizontal(px(0.)), border));
                    #[cfg(test)]
                    if line.ascent <= h && line.runs.iter().any(|r| !r.glyphs.is_empty()) {
                        BLOCKS.with_borrow_mut(|seen| seen.centered_header = true);
                    }
                } else if *stripe {
                    w.paint_quad(fill(b, colors.stripe));
                }
                w.paint_quad(fill(horizontal(h - px(1.)), border));
                if start == from && start + line.len() >= row.end && !columns.auto.is_empty() {
                    for i in 0..=columns.auto.len() {
                        let x = layout.x(i);
                        if x >= px(0.) && x <= width + px(0.1) {
                            w.paint_quad(fill(vertical(x.min(width - px(1.))), border));
                        }
                    }
                    marker
                        .columns
                        .record(columns, b, &layout, *index + 1 == grid.rows, w, accent);
                    #[cfg(test)]
                    if !header
                        && columns.auto.len() == 2
                        && line
                            .runs
                            .iter()
                            .flat_map(|r| &r.glyphs)
                            .any(|g| g.position.x > width * 0.75)
                    {
                        BLOCKS.with_borrow_mut(|seen| seen.aligned_cell = true);
                    }
                }
            }
            Kind::Rule if !active => {
                w.paint_quad(fill(horizontal(h * 0.5), border));
                #[cfg(test)]
                BLOCKS.with_borrow_mut(|seen| seen.rule = true);
            }
            Kind::Code {
                fence,
                first,
                last,
                empty,
                ..
            } => {
                let surface = panel::Panel::editor(theme.is_dark(), colors.code_block);
                let bottom = *last && start + line.len() >= row.end;
                let row = surface.row(
                    b,
                    *first && start == from,
                    bottom,
                    bottom && !*first && *fence > 0 && !active,
                );
                #[cfg(test)]
                CODE_PANEL.with(|panels| panels.borrow_mut().push(row.clone()));
                w.paint_quad(row);
                let icon = self.language_label(start, caret);
                if icon || *empty {
                    let text = if icon { "</>" } else { tr("输入代码…") };
                    let mut run = w.text_style().to_run(text.len());
                    run.color = if icon {
                        surface.label.opacity(0.82)
                    } else {
                        surface.label.opacity(0.62)
                    };
                    run.font.family = theme.mono_font_family.clone();
                    let mark = w.text_system().shape_line(
                        text.into(),
                        if icon { px(12.) } else { px(13.) },
                        &[run],
                        None,
                    );
                    let _ = mark.paint(b.origin + point(px(panel::INSET), px(0.)), h, w, cx);
                }
                #[cfg(test)]
                if *fence > 0
                    && !active
                    && line
                        .runs
                        .iter()
                        .flat_map(|r| &r.glyphs)
                        .all(|g| g.index >= *fence)
                {
                    BLOCKS.with_borrow_mut(|seen| seen.code = true);
                }
            }
            Kind::Quote {
                depth,
                alert,
                title,
                ..
            } => {
                let accent = alert.map_or(accent, |a| a.color(theme.is_dark()));
                let background = if alert.is_some() {
                    accent.opacity(0.065)
                } else {
                    colors.quote_bg.unwrap_or(accent.opacity(0.045))
                };
                w.paint_quad(fill(b, background));
                #[cfg(test)]
                if *title && alert.is_some() {
                    let label = line
                        .runs
                        .iter()
                        .flat_map(|r| &r.glyphs)
                        .filter_map(|g| line.text.get(g.index..)?.chars().next())
                        .collect();
                    FRAME.with_borrow_mut(|f| f.alerts.push((label, accent)));
                }
                for i in 0..*depth {
                    w.paint_quad(fill(rect(quote_inset(i), px(0.), px(3.), h), accent));
                }
                if *title
                    && !active
                    && let Some(alert) = alert
                {
                    alert.paint(b, *depth, line, accent, w, cx);
                }
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| f.quote_depths.push(*depth));
                #[cfg(test)]
                BLOCKS.with_borrow_mut(|seen| seen.quote = true);
            }
            Kind::Item(item) if start == from && item.content <= line.len() => {
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| {
                    if item.ordered() {
                        f.ordered.push(line.text.to_string());
                    }
                    f.list_rows.push((
                        from,
                        b,
                        b.left() + line.x_for_index(item.marker),
                        b.left() + line.x_for_index(item.content),
                    ));
                });
                let Some(index) = item.symbol(start, caret) else {
                    return;
                };
                let task = &item.task;
                let label = match task {
                    Some((_, true)) => "☑",
                    Some((_, false)) => "☐",
                    None => "•",
                };
                let mut run = w.text_style().to_run(label.len());
                run.color = accent;
                let symbol = w
                    .text_system()
                    .shape_line(label.into(), line.font_size, &[run], None);
                let x = line.x_for_index(index);
                // A projected task can contain multiple visual lines. Its
                // checkbox and hit target both belong to the first line.
                let origin = b.origin + point(x, leading);
                let height = h.min(w.line_height());
                let _ = symbol.paint(origin, height, w, cx);
                if let Some((index, _)) = task {
                    let hit = Bounds::new(origin, size(px(20.), height));
                    marker.task((hit, start + index));
                    #[cfg(test)]
                    FRAME.with_borrow_mut(|f| f.tasks.push(hit));
                }
                #[cfg(test)]
                BLOCKS.with_borrow_mut(|seen| seen.bullet = true);
            }
            _ => {}
        }
    }
}

pub(super) fn private_layout(line: &mut ShapedLine) -> &mut gpui::LineLayout {
    let len = line.len();
    *line = std::mem::take(line).with_len(len);
    Arc::get_mut(line).expect("private layout")
}
