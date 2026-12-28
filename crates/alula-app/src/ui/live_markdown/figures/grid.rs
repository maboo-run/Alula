//! A merged table is one projected block. The editor, hit tests and text
//! placement all use the same bounded layout, without rendering an SVG.
use super::*;
use html_table::{Cell, Layout, Rich};
mod content;
use controls::Marker;
use markdown::mdast::AlignKind;

impl Figure {
    // Only standalone HTML blocks take this path. A fenced example with
    // the same language name must stay an ordinary source-editable fence.
    pub(super) fn parsed_grid(
        raw: &str,
        range: Range<usize>,
        text: &str,
        prefix: usize,
        cached: Option<&Arc<Layout>>,
    ) -> Option<Self> {
        let mut figure = Self::new("alula-html-table", raw, range.clone(), text, prefix)?;
        // Use the original bytes, including indentation and CRLF, for all
        // edits. The Markdown parser may have normalized both in 'raw'.
        let html = &text[range];
        // Editing already validated and laid out these bytes. Share that
        // result with the new snapshot, including asynchronous reparses.
        if let Some(layout) = cached
            .filter(|g| g.raw() == html)
            .cloned()
            .or_else(|| html_table::layout(html).ok().map(Arc::new))
        {
            figure.edit = figure.range.start + layout.cells[0].offset();
            figure.merged_layout = Some(layout);
        }
        Some(figure)
    }

    pub(in crate::ui::live_markdown) fn merged(
        start: usize,
        layout: Arc<Layout>,
        text: &str,
    ) -> Self {
        let range = start..start + layout.raw().len();
        debug_assert_eq!(&text[range.clone()], layout.raw());
        let mut figure = Self::new("alula-html-table", layout.raw(), range, text, 0)
            .expect("registered HTML table kind");
        figure.edit = start + layout.cells[0].offset();
        figure.merged_layout = Some(layout);
        figure
    }
}

impl Document {
    pub(in crate::ui::live_markdown) fn merged_at(
        &self,
        at: usize,
    ) -> Option<(Range<usize>, Arc<Layout>)> {
        let f = self.figure_before(at).filter(|f| at <= f.range.end)?;
        Some((f.range.clone(), f.merged_layout.clone()?))
    }
}

impl Layout {
    pub(super) fn height(&self, line_height: Pixels) -> Pixels {
        px((self.y.last().unwrap() - self.y[0]) as f32) * (line_height / px(24.)).max(1.)
    }

    pub(in crate::ui::live_markdown) fn bounds(
        &self,
        index: usize,
        table: Bounds<Pixels>,
    ) -> Bounds<Pixels> {
        let cell = &self.cells[index];
        let axis = |edges: &[usize], i: usize| {
            (edges[i] - edges[0]) as f32 / (edges.last().unwrap() - edges[0]) as f32
        };
        let corner = |row, col| {
            table.origin
                + point(
                    table.size.width * axis(&self.x, col),
                    table.size.height * axis(&self.y, row),
                )
        };
        Bounds::from_corners(
            corner(cell.rows.start, cell.cols.start),
            corner(cell.rows.end, cell.cols.end),
        )
    }

    pub(in crate::ui::live_markdown) fn text_hit(
        &self,
        index: usize,
        table: Bounds<Pixels>,
        p: Point<Pixels>,
        font: Pixels,
        marker: &Marker,
        w: &Window,
    ) -> usize {
        let cell = &self.cells[index];
        let b = self.bounds(index, table);
        let leading = self.leading(table);
        let (row, area) = cell
            .areas(b, leading)
            .find(|(row, area)| p.y < area.bottom() || *row + 1 == cell.lines.len())
            .expect("at least one line");
        let offset = cell.line_start(row);
        let label = &cell.lines[row];
        if label.is_empty() {
            return offset;
        }
        let ink = marker.grid.as_ref().unwrap();
        if let Some(hit) = cell.image_hit(offset, p.x, image_area(area), ink) {
            return hit;
        }
        let (line, x) = cell.line(row, b, font.min(leading * 0.85), ink, w);
        offset + line.closest_index_for_x(p.x - x)
    }

    fn leading(&self, table: Bounds<Pixels>) -> Pixels {
        table.size.height * (20. / (self.y.last().unwrap() - self.y[0]) as f32)
    }

    pub(super) fn paint(
        &self,
        start: usize,
        table: Bounds<Pixels>,
        marker: &Marker,
        w: &mut Window,
        cx: &mut App,
    ) {
        let ink = marker.grid.as_ref().unwrap();
        let colors = ink.paint;
        let clip = w.content_mask().bounds;
        let leading = self.leading(table);
        let em = w
            .text_style()
            .font_size
            .to_pixels(w.rem_size())
            .min(leading * 0.85);
        for (i, cell) in self.cells.iter().enumerate() {
            let b = self.bounds(i, table);
            if !b.intersects(&clip) {
                continue;
            }
            let background = if cell.header {
                colors.header
            } else if cell.rows.start.is_multiple_of(2) {
                colors.stripe
            } else {
                transparent_black()
            };
            w.paint_quad(
                fill(b, background)
                    .border_widths(Edges {
                        top: if cell.rows.start == 0 { px(1.) } else { px(0.) },
                        left: if cell.cols.start == 0 { px(1.) } else { px(0.) },
                        right: px(1.),
                        bottom: px(1.),
                    })
                    .border_color(colors.border),
            );
            if ink.editor == Some((start, i)) {
                continue;
            }
            w.with_content_mask(Some(ContentMask { bounds: b }), |w| {
                for (row, mut area) in cell.areas(b, leading) {
                    let label = &cell.lines[row];
                    if label.is_empty() || !area.intersects(&clip) {
                        continue;
                    }
                    let from = cell.line_start(row);
                    if let Some(image) = cell.image_at(from) {
                        ink.image(image, image_area(area), cell.alignment(), marker, w, cx);
                        continue;
                    }
                    let (line, x) = cell.line(row, b, em, ink, w);
                    area.origin.x = x;
                    cell.decorate(from, 0..label.len(), &line, area, marker, w, cx);
                    let _ = line.paint(area.origin, leading, w, cx);
                }
            });
        }
    }
}

fn image_area(mut area: Bounds<Pixels>) -> Bounds<Pixels> {
    let pad = px(5.).min(area.size.width * 0.1);
    area.origin.x += pad;
    area.size.width -= pad * 2.;
    area
}

pub(in crate::ui::live_markdown) struct PictureHit {
    bitmap: Option<Bitmap>,
    areas: Vec<Bounds<Pixels>>,
}

pub(in crate::ui::live_markdown) struct Ink {
    pub pictures: std::cell::RefCell<std::collections::HashMap<Arc<str>, PictureHit>>,
    pub paint: markdown_style::Paint,
    pub mono: SharedString,
    pub base: Option<embeds::Base>,
    pub defs: Option<Arc<embeds::Definitions>>,
    pub editor: Option<(usize, usize)>,
}

impl Cell {
    pub(in crate::ui::live_markdown) fn needs_styled_input(&self) -> bool {
        self.header || !self.rich.is_empty() || !matches!(self.align, AlignKind::None)
    }

    fn alignment(&self) -> Option<embeds::ImageAlign> {
        use embeds::ImageAlign;
        match self.align {
            AlignKind::Right => Some(ImageAlign::Right),
            AlignKind::Center => Some(ImageAlign::Center),
            AlignKind::Left => Some(ImageAlign::Left),
            AlignKind::None if self.header => Some(ImageAlign::Center),
            AlignKind::None => None,
        }
    }

    fn line_offset(&self, space: Pixels) -> Pixels {
        self.alignment()
            .unwrap_or(embeds::ImageAlign::Left)
            .x(space.max(px(0.)))
    }

    fn areas(
        &self,
        b: Bounds<Pixels>,
        leading: Pixels,
    ) -> impl Iterator<Item = (usize, Bounds<Pixels>)> + '_ {
        let units = (0..self.lines.len())
            .map(|r| self.line_units(r))
            .sum::<usize>();
        let scale = leading / 20.;
        let mut y = b.center().y - scale * (units as f32 * 0.5);
        (0..self.lines.len()).map(move |r| {
            let height = scale * self.line_units(r) as f32;
            let area = Bounds::new(point(b.left(), y), size(b.size.width, height));
            y += height;
            (r, area)
        })
    }

    fn line(
        &self,
        row: usize,
        b: Bounds<Pixels>,
        em: Pixels,
        ink: &Ink,
        w: &Window,
    ) -> (ShapedLine, Pixels) {
        let pad = px(9.).min(b.size.width * 0.1);
        let width = b.size.width - pad * 2.;
        let label = &self.lines[row];
        let runs = self.runs(self.line_start(row), label.len(), ink, w);
        let shape = |size| {
            w.text_system()
                .shape_line(label.to_owned().into(), size, &runs, None)
        };
        let mut line = shape(em);
        if line.width > width {
            line = shape((em * (width / line.width)).max(px(9.)));
        }
        let x = b.left() + pad + self.line_offset(width - line.width);
        (line, x)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Document, Figure, inline};
    use gpui::{Bounds, point, px, size};
    use std::sync::Arc;

    #[test]
    fn merged_grid_projects_while_editing_without_raster() {
        let raw = "\u{feff}  <table>\r\n  <tr><th colspan=\"2\">费用</th></tr>\r\n  <tr><td>甲</td><td>乙</td></tr>\r\n  </table>\r\n\r\n尾段";
        let doc = Document::parse(raw);
        let table = &doc.figures[0];
        let inside = raw.find("乙").unwrap();
        let next = raw.find("尾段").unwrap();
        assert!(doc.hidden(0, inside, false), "caret must not expose markup");
        assert!(doc.hidden(0, usize::MAX, true));
        assert!(!doc.hidden(next, inside, true));
        let project = |start| {
            doc.figure_projection(
                start,
                inside,
                inline::InlineLayout {
                    dark: false,
                    preview: None,
                },
                px(340.),
                px(22.),
            )
            .unwrap()
        };
        assert!(project(0).row_height(0, px(22.)) >= px(68.));
        assert!(project(raw.find('\n').unwrap() + 1).0.is_empty());
        assert!(table.rendered.iter().all(|r| r.get().is_none()));
        let (range, layout) = doc.merged_at(inside).unwrap();
        assert_eq!(layout.raw(), &raw[range.clone()]);
        assert!(layout.raw().contains("\r\n  <tr>"));
        assert_eq!(range.start + layout.cells[2].offset(), inside);
        assert!(doc.merged_at(next).is_none());
        let pending = Figure::merged(range.start, layout.clone(), raw);
        assert_eq!(pending.range, table.range);
        assert_eq!(pending.origin, table.origin);
        assert!(Arc::ptr_eq(
            &layout,
            pending.merged_layout.as_ref().unwrap()
        ));
    }

    #[test]
    fn merged_grid_boundaries_follow_scroll_width_and_both_spans() {
        let raw = "<table><tr><th rowspan=2>分类</th><th colspan=2>费用</th></tr><tr><td>甲<br>乙</td><td>丙</td></tr></table>";
        let doc = Document::parse(raw);
        let (_, grid) = doc.merged_at(0).unwrap();
        for (width, y) in [(175., -12.), (700., 50.)] {
            let table = Bounds::new(point(px(36.), px(y)), size(px(width), grid.height(px(24.))));
            let [left, header, a, b] = [0, 1, 2, 3].map(|i| grid.bounds(i, table));
            assert_eq!(left.left(), table.left());
            assert_eq!(left.bottom(), table.bottom());
            assert_eq!(left.right(), header.left());
            assert_eq!(header.right(), table.right());
            assert_eq!(header.bottom(), a.top());
            assert_eq!(a.right(), b.left());
            assert_eq!(a.bottom(), left.bottom());
            assert_eq!(b.bottom_right(), table.bottom_right());
        }
    }

    #[test]
    fn merged_grid_snapshot_reuses_only_matching_source() {
        let raw = "<table><tr><td colspan=\"2\">原文</td></tr></table>";
        let doc = Document::parse(raw);
        let (_, grid) = doc.merged_at(0).unwrap();
        let same = Document::snapshot(raw.into(), Some(&grid));
        assert!(Arc::ptr_eq(&grid, &same.merged_at(0).unwrap().1));
        let changed = Document::snapshot(raw.replace("原文", "新值").into(), Some(&grid));
        assert_eq!(changed.merged_at(0).unwrap().1.cells[0].text, "新值");
    }

    #[test]
    fn merged_grid_excludes_literals_and_malformed_tables() {
        for text in [
            "```alula-html-table\n<table><tr><td colspan=2>示例</td></tr></table>\n```",
            "<table><tr><td rowspan=999>示例</td></tr></table>",
        ] {
            let doc = Document::parse(text);
            let inside = text.find("示例").unwrap();
            assert!(doc.merged_at(inside).is_none());
            assert!(!doc.hidden(0, inside, false));
        }
    }
}
