//! Visual cell fragments share the original row's UTF-8 offsets. Only parsed
//! breaks participate in edits such as deleting a <br> or copying a cell.
use super::*;
use gpui::{ShapedGlyph, ShapedRun};
use gpui_component::input::{RenderedLines, Rope};
use std::sync::RwLock;
use unicode_segmentation::UnicodeSegmentation;

#[derive(PartialEq)]
struct Measure {
    // Opening a disclosure changes its visible span without editing the line.
    end: usize,
    edges: Vec<Pixels>,
    font: Font,
    size: Pixels,
    mono: SharedString,
    caret: Option<usize>,
    objects: Vec<(Range<usize>, Pixels)>,
}

// Projection visits every logical row before choosing the viewport. Only
// remeasure changed rows. A horizontal pan changes origins, never widths.
#[derive(Default)]
pub(in crate::ui::live_markdown) struct Wrap(RwLock<Option<Box<(Measure, LineProjection)>>>);

impl Wrap {
    pub(super) fn current(&self, source: &LineProjection) -> LineProjection {
        self.0
            .read()
            .unwrap()
            .as_ref()
            .map_or(source, |v| &v.1)
            .clone()
    }

    pub(in crate::ui::live_markdown) fn hit(&self, visual: usize, offset: usize) -> Option<usize> {
        let cached = self.0.read().unwrap();
        let span = cached.as_ref()?.1.0.get(visual)?.first()?;
        Some(offset.clamp(span.start, span.end))
    }

    // Existing inline images must stay atomic when the surrounding prose
    // wraps. Retain source byte indices for caret movement and hit testing.
    pub(in crate::ui::live_markdown) fn arrange_prose(
        &self,
        line: ShapedLine,
        content: Option<usize>,
    ) -> RenderedLines {
        let cached = self.0.read().unwrap();
        let Some(rows) = cached.as_ref().map(|c| &c.1).filter(|p| p.0.len() > 1) else {
            return RenderedLines::from_buf([line]);
        };
        Self::fragments(line, rows, content)
    }

    pub(in crate::ui::live_markdown) fn fragments(
        mut line: ShapedLine,
        rows: &LineProjection,
        content: Option<usize>,
    ) -> RenderedLines {
        let runs = std::mem::take(&mut private_layout(&mut line).runs);
        let glyphs = Glyphs::new(&runs, line.width);
        let indent = content.map_or(px(0.), |i| glyphs.x(i));
        rows.0
            .iter()
            .map(|spans| {
                let part = &spans[0];
                let mut row = line.clone().with_len(line.len());
                let layout = Arc::get_mut(&mut row).unwrap();
                let left = if part.start == 0 {
                    px(0.)
                } else {
                    glyphs.x(part.start) - indent
                };
                glyphs.copy(part, -left, &mut layout.runs);
                layout.width = (glyphs.x(part.end) - left).max(px(0.));
                row
            })
            .collect()
    }
}

impl Document {
    pub(in crate::ui::live_markdown) fn prose_content(&self, start: usize) -> Option<usize> {
        self.blocks.list_item(start).map(|i| i.content).or_else(|| {
            (self.blocks.item_or_quote(start) == Some(false)
                || self.details.summary(start).is_some())
            .then_some(0)
        })
    }

    pub(in crate::ui::live_markdown) fn wrapped_projection(
        &self,
        range: Range<usize>,
        source: &Rope,
        width: Pixels,
        w: &Window,
        colors: &RenderStyle,
    ) -> Option<LineProjection> {
        let start = range.start;
        let (original, wrap, edges, cells, end) = if let Some(wrap) = self.prose_lines.get(&start) {
            let original = self
                .breaks
                .projection_until(start, colors.caret, range.len())
                .unwrap_or_else(|| LineProjection::new(vec![vec![0..range.len()]].into()));
            (original, wrap, vec![width], &[][..], range.end)
        } else {
            let original = self.blocks.projection(start)?;
            let row = self.blocks.0.get(&start)?;
            let Kind::Table {
                columns,
                cells,
                wrap,
                ..
            } = &row.kind
            else {
                return Some(original);
            };
            (
                original,
                wrap,
                columns.layout(width).edges,
                cells.as_slice(),
                row.end,
            )
        };
        let style = w.text_style();
        let size = style.font_size.to_pixels(w.rem_size());
        let caret = (start..=end)
            .contains(&colors.caret)
            .then_some(colors.caret);
        let key = Measure {
            end,
            edges,
            font: style.font(),
            size,
            mono: colors.mono.clone(),
            caret,
            objects: self
                .inlines(start, end, colors.caret, colors.inline, size)
                .map(|(_, r, width)| (r, width))
                .collect(),
        };
        if let Some(cached) = wrap.0.read().unwrap().as_ref()
            && cached.0 == key
        {
            return Some(cached.1.clone());
        }
        let (line, _) = self.shape(
            start,
            source.slice(range).to_string().into(),
            width,
            None,
            w,
            colors,
        );
        let content = self.prose_content(start);
        let projected = key.wrap(&line, cells, original, content);
        *wrap.0.write().unwrap() = Some(Box::new((key, projected.clone())));
        Some(projected)
    }
}

// Avoid scanning the full line for each grapheme or copying every glyph for
// each continuation. Hidden markup has no glyphs and therefore zero advance.
struct Glyphs<'a> {
    runs: Vec<&'a ShapedRun>,
    width: Pixels,
}

impl<'a> Glyphs<'a> {
    fn new(runs: &'a [ShapedRun], width: Pixels) -> Self {
        Self {
            runs: runs.iter().filter(|r| !r.glyphs.is_empty()).collect(),
            width,
        }
    }
    fn from(&self, at: usize) -> &[&'a ShapedRun] {
        let i = self
            .runs
            .partition_point(|r| r.glyphs.last().unwrap().index < at);
        &self.runs[i..]
    }
    fn x(&self, at: usize) -> Pixels {
        let Some(run) = self.from(at).first() else {
            return self.width;
        };
        run.glyphs[run.glyphs.partition_point(|g| g.index < at)]
            .position
            .x
    }
    fn copy(&self, part: &Range<usize>, dx: Pixels, output: &mut Vec<ShapedRun>) {
        for run in self.from(part.start) {
            if run.glyphs[0].index >= part.end {
                break;
            }
            let start = run.glyphs.partition_point(|g| g.index < part.start);
            let end = run.glyphs.partition_point(|g| g.index < part.end);
            if start >= end {
                continue;
            }
            let mut glyphs = run.glyphs[start..end].to_vec();
            for g in &mut glyphs {
                g.position.x += dx;
            }
            output.push(ShapedRun {
                font_id: run.font_id,
                glyphs,
            });
        }
    }
}

impl Measure {
    fn wrap(
        &self,
        line: &ShapedLine,
        cells: &[Range<usize>],
        original: LineProjection,
        content: Option<usize>,
    ) -> LineProjection {
        let glyphs = Glyphs::new(&line.runs, line.width);
        let mut rows = Vec::new();
        let mut next = vec![0; cells.len().max(1)];
        for part in original.0.iter().flatten() {
            let col = cells.partition_point(|c| c.end < part.start);
            let available = if cells.is_empty() {
                self.edges[0] - content.map_or(px(0.), |i| glyphs.x(i))
            } else {
                self.edges[col + 1] - self.edges[col] - px(2. * CELL_PAD)
            };
            let mut push = |span| {
                let i = next[col];
                if i == rows.len() {
                    rows.push(Vec::new());
                }
                rows[i].push(span);
                next[col] += 1;
            };
            // The list prefix stays with the first grapheme. Continuations
            // have the same available width and start under the body.
            let body = part.start.max(content.unwrap_or_default());
            let Some(text) = line.text.get(body..part.end) else {
                return original;
            };
            let mut left = glyphs.x(body);
            if glyphs.x(part.end) - left <= available {
                push(part.clone());
                continue;
            }
            let mut start = part.start;
            let mut candidate = None;
            let mut previous = None;
            let mut prev = ' ';
            let mut has_text = false;
            for (i, cluster) in text.grapheme_indices(true) {
                let at = body + i;
                let object = self.objects.partition_point(|(r, _)| r.end <= at);
                let end = match self.objects.get(object) {
                    Some((r, _)) if r.start < at => continue,
                    Some((r, _)) if r.start == at => r.end,
                    _ => at + cluster.len(),
                };
                let x = glyphs.x(at);
                let right = glyphs.x(end);
                if right <= x {
                    continue;
                }
                let ch = cluster.chars().next().unwrap();
                // Prefer spaces and CJK boundaries. Break an oversized word
                // only when it cannot fit on its own line.
                if has_text
                    && !ch.is_whitespace()
                    && (prev.is_whitespace()
                        || !prev.is_ascii()
                        || !ch.is_ascii()
                        || "/-".contains(prev))
                    && !"。，、；：？！）》】」』,.!?;:".contains(ch)
                    && !"（《【「『(".contains(prev)
                {
                    candidate = Some((at, x));
                }
                if x > left && right - left > available {
                    // Keep a trailing space (including the code inset) with
                    // the preceding grapheme, even in a long identifier.
                    let (cut, origin) = candidate
                        .take()
                        .or_else(|| previous.filter(|(_, x)| ch.is_whitespace() && *x > left))
                        .filter(|(_, x)| right - *x <= available)
                        .unwrap_or((at, x));
                    push(start..cut);
                    start = cut;
                    left = origin;
                    has_text = x > origin;
                }
                has_text |= !ch.is_whitespace();
                prev = ch;
                previous = Some((at, x));
            }
            push(start..part.end);
        }
        if rows.is_empty() || rows.as_slice() == original.0.as_ref() {
            return original;
        }
        for row in &mut rows {
            row.sort_unstable_by_key(|part| part.start);
        }
        LineProjection::new(rows.into())
    }
}

impl Blocks {
    pub(in crate::ui::live_markdown) fn arrange_cells(
        &self,
        start: usize,
        width: Pixels,
        mut line: ShapedLine,
        insets: &[(usize, Pixels)],
        w: &Window,
    ) -> RenderedLines {
        let Some(Row {
            kind:
                Kind::Table {
                    columns,
                    index,
                    cells,
                    wrap,
                    projection,
                    ..
                },
            end,
        }) = self.0.get(&start)
        else {
            return RenderedLines::from_buf([line]);
        };
        if start + line.len() < *end || cells.len() > columns.auto.len() {
            return RenderedLines::from_buf([line]);
        }
        let geometry = columns.layout(width);
        let rows = wrap.current(projection);
        let runs = std::mem::take(&mut private_layout(&mut line).runs);
        let glyphs = Glyphs::new(&runs, line.width);
        let blank = w.text_system().shape_line(
            " ".into(),
            line.font_size,
            &[w.text_style().to_run(1)],
            None,
        );
        let mut rendered = RenderedLines::new();
        for parts in rows.0.iter() {
            let mut row = line.clone().with_len(line.len());
            let layout = Arc::get_mut(&mut row).unwrap();
            layout.width = px(0.);
            for part in parts {
                let i = cells.partition_point(|c| c.end < part.start);
                let inset = insets
                    .binary_search_by_key(&part.start, |&(at, _)| at)
                    .map_or(px(0.), |i| insets[i].1);
                let left = glyphs.x(part.start) - inset;
                let span = glyphs.x(part.end) - left;
                let space = (geometry.width(i) - px(2. * CELL_PAD) - span).max(px(0.));
                let extra = match columns.alignment(*index, i) {
                    AlignKind::Right => space,
                    AlignKind::Center => space * 0.5,
                    _ => px(0.),
                };
                let x = geometry.x(i) + px(CELL_PAD) + extra;
                glyphs.copy(part, x - left, &mut layout.runs);
                // x_for_index uses the first glyph at or beyond the requested
                // byte. Anchor at the cell delimiter so a continuing link's
                // underline also stops here. Hit tests clamp to this fragment.
                if let Some(run) = blank.runs.first()
                    && let Some(g) = run.glyphs.first()
                {
                    layout.runs.push(ShapedRun {
                        font_id: run.font_id,
                        glyphs: vec![ShapedGlyph {
                            index: cells[i].end,
                            position: point(x + span, px(0.)),
                            ..g.clone()
                        }],
                    });
                }
                layout.width = layout.width.max(x + span).min(width);
            }
            rendered.push(row);
        }
        rendered
    }
}
