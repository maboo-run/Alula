use super::*;
use gpui_component::input::LineProjection;
use std::sync::OnceLock;

pub(in crate::ui) use alula_code::{emojis, expand_emojis};

#[cfg(test)]
thread_local! {
    pub(in crate::ui) static DRAWN_INLINE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[derive(Clone)]
enum Content {
    Emoji(&'static str),
    Image([OnceLock<figures::Output>; 2], embeds::Picture, bool),
    Math([OnceLock<figures::Output>; 2], String),
}

// Frame-local sizing is shared by row projection, shaping and paint.
// Neither the parsed document nor the undo buffer changes during a drag.
#[derive(Clone, Copy)]
pub(super) struct InlineLayout {
    pub dark: bool,
    pub preview: Option<(usize, u32)>,
}

impl InlineLayout {
    pub(super) fn dimensions(self, offset: usize, pic: &embeds::Picture) -> embeds::Dimensions {
        match self.preview {
            Some((at, width)) if at == offset => embeds::Dimensions {
                width: Some(width),
                height: None,
            },
            _ => pic.dimensions,
        }
    }
}

pub(super) struct Inline {
    range: Range<usize>,
    content: Content,
}
impl Inline {
    pub(super) fn relocated(
        &self,
        delta: impl FnOnce(&Range<usize>) -> Option<isize>,
    ) -> Option<Self> {
        let shift = delta(&self.range)?;
        Some(Self {
            range: self.range.start.checked_add_signed(shift)?
                ..self.range.end.checked_add_signed(shift)?,
            content: self.content.clone(),
        })
    }

    #[cfg(test)]
    pub(super) fn test_formula(&self) -> Option<&str> {
        match &self.content {
            Content::Math(_, code) => Some(code),
            _ => None,
        }
    }

    pub(super) fn image(range: Range<usize>, pic: embeds::Picture, standalone: bool) -> Self {
        Self {
            range,
            content: Content::Image(Default::default(), pic, standalone),
        }
    }

    pub(super) fn prepare(
        &self,
        base: Option<&embeds::Base>,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        if let Content::Image(slots, pic, _) = &self.content {
            let slot = &slots[cx.theme().is_dark() as usize];
            if slot.get().is_none()
                && let Some(output) = figures::picture(&pic.url, base, w, cx)
            {
                return slot.set(output).is_ok();
            }
        } else if let Content::Math(slots, code) = &self.content {
            let slot = &slots[cx.theme().is_dark() as usize];
            if slot.get().is_none()
                && let Some(result) = figures::inline(code, w, cx)
            {
                return slot.set(result).is_ok();
            }
        }
        false
    }

    fn width(&self, em: Pixels, layout: InlineLayout) -> Option<Pixels> {
        match &self.content {
            Content::Emoji(_) => Some(em * 1.15),
            Content::Image(slots, pic, standalone) => {
                Some(match slots[layout.dark as usize].get() {
                    Some(Ok(image)) => {
                        let dims = layout.dimensions(self.range.start, pic);
                        dims.fit(
                            image,
                            if !standalone && dims == embeds::Dimensions::default() {
                                f32::from(em) * 1.4
                            } else {
                                480.
                            },
                        )
                        .width
                    }
                    _ => px(88.),
                })
            }
            Content::Math(slots, _) => {
                let image = slots[layout.dark as usize].get()?.as_ref().ok()?;
                Some(figures::inline_size(image, em).width)
            }
        }
    }
}
impl Document {
    pub(super) fn collect_inline(&mut self, node: &Node, bytes: &Range<usize>, text: &str) {
        let start = self.prefix + bytes.start;
        match node {
            Node::InlineMath(math) => {
                // The generic soft wrapper sees TeX source bytes. Measure the
                // rendered equation as an indivisible object instead.
                let row = text[..bytes.start]
                    .rfind('\n')
                    .map_or(0, |i| self.prefix + i + 1);
                if self.blocks.projection(row).is_none() {
                    self.prose_lines.entry(row).or_default();
                }
                self.inline.push(Inline {
                    range: start..self.prefix + bytes.end,
                    content: Content::Math(Default::default(), math.value.clone()),
                });
            }
            Node::Text(_) => self
                .inline
                .extend(emojis(&text[bytes.clone()]).map(|(r, emoji)| Inline {
                    range: start + r.start..start + r.end,
                    content: Content::Emoji(emoji),
                })),
            _ => {}
        }
    }
    pub(super) fn inlines(
        &self,
        start: usize,
        end: usize,
        caret: usize,
        layout: InlineLayout,
        em: Pixels,
    ) -> impl Iterator<Item = (&Inline, Range<usize>, Pixels)> {
        let first = self.inline.partition_point(|s| s.range.start < start);
        self.inline[first..]
            .iter()
            .take_while(move |s| s.range.end <= end)
            .filter_map(move |s| {
                if (s.range.start..=s.range.end).contains(&caret)
                    && !matches!(s.content, Content::Image(..))
                {
                    return None;
                }
                Some((
                    s,
                    s.range.start - start..s.range.end - start,
                    s.width(em, layout)?,
                ))
            })
    }

    pub(super) fn default_image_alignment(&self, offset: usize) -> embeds::ImageAlign {
        if self
            .inline
            .binary_search_by_key(&offset, |item| item.range.start)
            .is_ok()
        {
            self.blocks
                .image_column_alignment(offset)
                .unwrap_or(embeds::ImageAlign::Left)
        } else {
            embeds::ImageAlign::Center
        }
    }

    // Reserve the maximum fitted height on each visual row. Images stay
    // visible under the caret. An active formula reverts to editable TeX.
    pub(super) fn image_projection(
        &self,
        range: Range<usize>,
        style: &RenderStyle,
        width: Pixels,
        height: Pixels,
        mut projection: Option<LineProjection>,
    ) -> Option<LineProjection> {
        let layout = style.inline;
        let start = range.start;
        let first = self.inline.partition_point(|s| s.range.start < start);
        let len = range.len();
        for item in self.inline[first..]
            .iter()
            .take_while(|s| s.range.end <= start + len)
        {
            let dims = match &item.content {
                Content::Math(slots, _)
                    if !(item.range.start..=item.range.end).contains(&style.caret) =>
                {
                    let Some(Ok(image)) = slots[layout.dark as usize].get() else {
                        continue;
                    };
                    let scale = self
                        .headings
                        .get(&start)
                        .map_or(1., |(_, depth)| style.heading_scale(*depth));
                    figures::inline_size(image, style.em * scale)
                }
                Content::Image(slots, pic, standalone) => {
                    let dimensions = layout.dimensions(item.range.start, pic);
                    if !standalone && dimensions == embeds::Dimensions::default() {
                        continue;
                    }
                    let Some(Ok(image)) = slots[layout.dark as usize].get() else {
                        continue;
                    };
                    dimensions.fit(image, 480.)
                }
                _ => continue,
            };
            let at = item.range.start - start;
            let limit = self.blocks.image_limit(start, at, width);
            let h = dims.height * (limit / dims.width).min(1.) + px(4.);
            if h > height {
                let rows = projection
                    .get_or_insert_with(|| LineProjection::new(vec![vec![0..len]].into()));
                rows.reserve(rows.row(at), h, height);
                if matches!(item.content, Content::Math(..)) {
                    rows.center_text();
                }
            }
        }
        projection
    }

    // Reserve the exact source offsets with spaces, then shrink the run to
    // the image width. The popup edits the original range.
    pub(super) fn inline_text(
        &self,
        start: usize,
        caret: usize,
        layout: InlineLayout,
        text: SharedString,
    ) -> SharedString {
        let mut result = None;
        for (_, r, _) in self.inlines(start, start + text.len(), caret, layout, px(1.)) {
            result
                .get_or_insert_with(|| text.to_string())
                .replace_range(r.clone(), &" ".repeat(r.len()));
        }
        result.map_or(text, Into::into)
    }
    pub(super) fn inline_delta(
        &self,
        start: usize,
        caret: usize,
        layout: InlineLayout,
        line: &ShapedLine,
    ) -> Pixels {
        self.inlines(start, start + line.len(), caret, layout, line.font_size)
            .fold(px(0.), |dx, (_, r, width)| {
                dx + width - (line.x_for_index(r.end) - line.x_for_index(r.start))
            })
    }

    pub(super) fn arrange_inline(
        &self,
        start: usize,
        caret: usize,
        layout: InlineLayout,
        line: &mut ShapedLine,
        available: Pixels,
    ) -> Vec<(usize, Pixels)> {
        struct Span {
            range: Range<usize>,
            left: Pixels,
            width: Pixels,
            delta: Pixels,
            align: Option<embeds::ImageAlign>,
        }
        let mut spans: Vec<_> = self
            .inlines(start, start + line.len(), caret, layout, line.font_size)
            .map(|(item, range, width)| {
                let (width, align) = match &item.content {
                    Content::Image(_, pic, _) => (
                        width.min(self.blocks.image_limit(start, range.start, available)),
                        pic.alignment,
                    ),
                    Content::Math(..) => (
                        width.min(self.blocks.image_limit(start, range.start, available)),
                        None,
                    ),
                    Content::Emoji(_) => (width, None),
                };
                let left = line.x_for_index(range.start);
                let delta = width - (line.x_for_index(range.end) - left);
                Span {
                    range,
                    left,
                    width,
                    delta,
                    align,
                }
            })
            .collect();
        let mut insets = Vec::new();
        if spans.is_empty() {
            return insets;
        }
        // Give explicitly aligned pictures an equal share of the spare width
        // in their own line or cell. Move the following glyphs with them.
        let mut rest = spans.as_mut_slice();
        while let Some(first) = rest.iter().find(|s| s.align.is_some()) {
            let start_at = first.range.start;
            let part = self
                .blocks
                .image_fragment(start, start_at)
                .unwrap_or(0..line.len());
            let limit = self.blocks.image_limit(start, start_at, available);
            let last = rest.partition_point(|s| s.range.start < part.end);
            let (before, after) = rest.split_at_mut(last);
            rest = after;
            let skip = before.partition_point(|s| s.range.start < part.start);
            let group = &mut before[skip..];
            let used = group.iter().fold(
                line.x_for_index(part.end) - line.x_for_index(part.start),
                |x, s| x + s.delta,
            );
            let share = (limit - used).max(px(0.))
                / group.iter().filter(|s| s.align.is_some()).count() as f32;
            for span in group {
                if let Some(align) = span.align {
                    let padding = align.x(share);
                    if span.range.start == part.start && padding > px(0.) {
                        insets.push((part.start, padding));
                    }
                    span.left += padding;
                    span.delta += share;
                }
            }
        }
        let layout = blocks::private_layout(line);
        let mut dx = px(0.);
        let mut i = 0;
        for glyph in layout.runs.iter_mut().flat_map(|r| &mut r.glyphs) {
            while let Some(span) = spans.get(i)
                && glyph.index >= span.range.end
            {
                dx += span.delta;
                i += 1;
            }
            if let Some(span) = spans.get(i)
                && span.range.contains(&glyph.index)
            {
                glyph.position.x = span.left
                    + span.width
                        * ((glyph.index - span.range.start) as f32 / span.range.len() as f32);
            }
            glyph.position.x += dx;
        }
        for span in &spans[i..] {
            dx += span.delta;
        }
        layout.width += dx;
        insets
    }

    // Input paints glyphs and their decorations, but not TextRun backgrounds.
    // Use the final shaped row so that a cell's padding, alignment and <br>
    // projection are reflected in the highlight, just as they are in hit tests.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_text_backgrounds(
        &self,
        start: usize,
        bounds: Bounds<Pixels>,
        lines: &[ShapedLine],
        projection: Option<&LineProjection>,
        paint: markdown_style::Paint,
        w: &mut Window,
        cx: &mut App,
    ) {
        let end = start + lines[0].len();
        let first = self.spans.partition_point(|s| s.bytes.end <= start);
        for (i, span) in self
            .spans
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, s)| s.bytes.start < end)
        {
            let style = span.style;
            // Draw one keycap for the entire tag pair, even when its label
            // contains emphasis. A revealed tag keeps its source unboxed.
            let mut range = if style.keycap && style.script == 0 {
                let Some(parent) = &span.marker_for else {
                    continue;
                };
                if parent.start != span.bytes.start
                    || parent.end == span.bytes.end
                    || start > parent.start
                    || lines[0].text.as_bytes().get(parent.start - start) != Some(&b' ')
                {
                    continue;
                }
                parent
            } else {
                if span.marker_for.is_some()
                    || style.block_code
                    || !(style.code || style.marked || style.script != 0)
                {
                    continue;
                }
                &span.bytes
            };
            // Only a code background includes the delimiter padding. Raised
            // and lowered glyphs must stop at the boundary of an IME span.
            if style.code
                && !style.keycap
                && style.script == 0
                && i > 0
                && let Some(parent) = &self.spans[i - 1].marker_for
                && parent.start < range.start
                && parent.end > range.end
            {
                range = parent;
            }
            let from = range.start.saturating_sub(start);
            let to = range.end.min(end) - start;
            for (row, part) in visual_spans(from..to, projection) {
                let line = &lines[row];
                let mut b = bounds;
                if let Some(p) = projection {
                    b.origin.y += p.text_top(row, w.line_height());
                }
                let x = line.x_for_index(part.start);
                let width = line.x_for_index(part.end) - x;
                if width <= px(0.) {
                    continue;
                }
                let h = b.size.height.min(w.line_height());
                if style.script != 0 {
                    if let Some(label) = line.text.get(part.clone()) {
                        let mut run = w.text_style().to_run(label.len());
                        run.color = if style.link { paint.link } else { paint.text };
                        if style.bold {
                            run.font.weight = FontWeight::BOLD;
                        }
                        let small = w.text_system().shape_line(
                            label.to_owned().into(),
                            line.font_size * 0.76,
                            &[run],
                            None,
                        );
                        let dy = line.font_size * if style.script > 0 { -0.26 } else { 0.17 };
                        let left = x + (width - small.width).max(px(0.)) * 0.5;
                        let _ = small.paint(b.origin + point(left, dy), h, w, cx);
                        #[cfg(test)]
                        FRAME.with_borrow_mut(|f| f.scripts.push((range.clone(), dy)));
                    }
                    continue;
                }
                let height = (line.font_size * 1.25).min(h);
                let rect =
                    Bounds::new(b.origin + point(x, (h - height) * 0.5), size(width, height));
                let color = if style.code {
                    paint.code
                } else {
                    paint.highlight
                };
                if style.keycap {
                    paint_keycap(rect, paint, w);
                } else {
                    w.paint_quad(fill(rect, color).corner_radii(px(if style.code {
                        4.
                    } else {
                        2.
                    })));
                }
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| f.backgrounds.push((range.clone(), rect, color)));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_inline(
        &self,
        start: usize,
        caret: usize,
        b: Bounds<Pixels>,
        lines: &[ShapedLine],
        projection: Option<&LineProjection>,
        marker: &controls::Marker,
        layout: InlineLayout,
        w: &mut Window,
        cx: &mut App,
    ) {
        let line = &lines[0];
        for (item, r, width) in self.inlines(
            start,
            start + line.text.len(),
            caret,
            layout,
            line.font_size,
        ) {
            let (line, b) = if let Some(p) = projection {
                let row = p.row(r.start);
                (&lines[row], visual_bounds(b, p, row, w.line_height()))
            } else {
                (line, b)
            };
            let origin = b.origin + point(line.x_for_index(r.start), px(0.));
            match &item.content {
                Content::Emoji(value) => {
                    let emoji = w.text_system().shape_line(
                        (*value).into(),
                        line.font_size,
                        &[w.text_style().to_run(value.len())],
                        None,
                    );
                    let _ = emoji.paint(origin, b.size.height, w, cx);
                }
                Content::Math(slots, _) | Content::Image(slots, _, _) => {
                    let limit = self.blocks.image_limit(start, r.start, b.size.width);
                    let target = Bounds::new(origin, size(width.min(limit), b.size.height));
                    let result = slots[layout.dark as usize].get();
                    if let Some(Ok(image)) = result {
                        let bounds = ObjectFit::Contain.get_bounds(target, image.size(0));
                        if let Content::Image(_, pic, _) = &item.content {
                            marker.image(item.range.clone(), pic, bounds, Some(image), limit);
                        }
                        let _painted = w.paint_image(
                            bounds,
                            Default::default(),
                            image.render.clone(),
                            0,
                            false,
                        );
                        #[cfg(test)]
                        if _painted.is_ok() {
                            if matches!(item.content, Content::Math(..)) {
                                FRAME.with_borrow_mut(|f| {
                                    f.formulas.push((item.range.start, bounds, line.font_size))
                                });
                            }
                            DRAWN_INLINE.set(Some(item.range.start));
                        }
                    } else if let Content::Image(_, pic, _) = &item.content {
                        marker.image(item.range.clone(), pic, target, None, limit);
                        figures::paint_status(
                            target,
                            result.and_then(|r| r.as_ref().err()),
                            true,
                            w,
                            cx,
                        );
                    }
                }
            }
        }
    }
}

pub(super) fn paint_keycap(rect: Bounds<Pixels>, paint: markdown_style::Paint, w: &mut Window) {
    w.paint_quad(
        fill(rect, paint.code)
            .corner_radii(px(4.))
            .border_widths(Edges {
                left: px(1.),
                right: px(1.),
                top: px(1.),
                bottom: px(2.),
            })
            .border_color(paint.text.opacity(0.28)),
    );
    #[cfg(test)]
    FRAME.with_borrow_mut(|f| f.keycaps.push(rect));
}

#[cfg(test)]
mod tests {
    use super::Document;

    #[test]
    fn markdown_inline_keycaps_do_not_restyle_literals_or_adjacent_code() {
        let raw = "\u{feff}字 <KBD>指令</KBD>+<kbd>E</kbd> <code>代码</code> `<kbd>X</kbd>`";
        let doc = Document::parse(raw);
        let labels = doc
            .spans
            .iter()
            .filter(|s| s.style.keycap && s.marker_for.is_none())
            .map(|s| &raw[s.bytes.clone()])
            .collect::<Vec<_>>();
        assert_eq!(labels, ["指令", "E"]);
        for tag in ["<KBD>指令</KBD>", "<kbd>E</kbd>"] {
            let at = raw.find(tag).unwrap();
            let range = at..at + tag.len();
            assert_eq!(
                doc.spans
                    .iter()
                    .filter(|s| s.marker_for.as_ref() == Some(&range))
                    .count(),
                2
            );
        }
    }
}
