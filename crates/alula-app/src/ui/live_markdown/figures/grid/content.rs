//! Shared paint and hit testing for projected cells and the active input.
//! Assets belong to the document's existing bounded loader, never its undo history.
use super::*;
use alula_platform::i18n::tr;
use gpui_component::input::RenderedLines;

fn image_bounds(
    area: Bounds<Pixels>,
    pic: &embeds::Picture,
    bitmap: &Bitmap,
    align: embeds::ImageAlign,
) -> Bounds<Pixels> {
    let mut dims = pic.dimensions.fit(bitmap, f32::from(area.size.height));
    if dims.width > area.size.width {
        dims.height *= area.size.width / dims.width;
        dims.width = area.size.width;
    }
    align.place(area, dims)
}

impl Ink {
    pub(in crate::ui::live_markdown) fn preview_at(&self, p: Point<Pixels>) -> Option<Bitmap> {
        self.pictures
            .borrow()
            .values()
            .find(|pic| pic.areas.iter().any(|b| b.contains(&p)))?
            .bitmap
            .clone()
    }

    fn reference(&self, r: &Rich) -> Option<&Arc<str>> {
        self.defs.as_ref()?.get(r.reference.as_deref()?)
    }

    fn image_url<'a>(&'a self, rich: &'a Rich) -> Option<&'a Arc<str>> {
        let pic = rich.image.as_ref()?;
        if pic.url.is_empty() {
            self.reference(rich)
                .filter(|url| html_table::safe_url(url, true))
        } else {
            Some(&pic.url)
        }
    }

    fn link(&self, rich: &Rich, b: Bounds<Pixels>, marker: &Marker, w: &Window) {
        let Some(url) = rich.link.as_ref().or_else(|| {
            self.reference(rich)
                .filter(|u| rich.style.link && html_table::safe_url(u, false))
        }) else {
            return;
        };
        let clip = w.content_mask().bounds;
        if !b.intersects(&clip) {
            return;
        }
        let hit = b.intersect(&clip);
        marker.insert_link(hit, links::Destination::Address(url.clone()));
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| f.grid_links.push((url.to_string(), hit)));
    }

    pub(super) fn image(
        &self,
        rich: &Rich,
        area: Bounds<Pixels>,
        cell_alignment: Option<embeds::ImageAlign>,
        marker: &Marker,
        w: &mut Window,
        cx: &mut App,
    ) {
        let pic = rich.image.as_ref().unwrap();
        if area.size.width <= px(0.) || !area.intersects(&w.content_mask().bounds) {
            return;
        }
        let align = pic.alignment.or(cell_alignment).unwrap_or_default();
        let mut pictures = self.pictures.borrow_mut();
        if let Some(url) = self.image_url(rich)
            && let hit = pictures.entry(url.clone()).or_insert_with(|| {
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| f.grid_loads.push(url.to_string()));
                PictureHit {
                    bitmap: picture(url, self.base.as_ref(), w, cx).and_then(Result::ok),
                    areas: Vec::new(),
                }
            })
            && let Some(image) = &hit.bitmap
        {
            let b = image_bounds(area, pic, image, align);
            if w.paint_image(b, Default::default(), image.render.clone(), 0, false)
                .is_ok()
            {
                if rich.style.link {
                    self.link(rich, b, marker, w);
                } else {
                    hit.areas.push(b.intersect(&w.content_mask().bounds));
                }
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| f.grid_images.push(b));
                return;
            }
        }
        let alt = if pic.alt.is_empty() {
            tr("图片")
        } else {
            pic.alt.as_str()
        };
        let mut run = w.text_style().to_run(alt.len());
        run.color = if rich.link.is_some() {
            self.paint.link
        } else {
            self.paint.quote
        };
        let line = w
            .text_system()
            .shape_line(alt.to_owned().into(), px(13.), &[run], None);
        let b = align.place(area, size(line.width.min(area.size.width), px(18.)));
        self.link(rich, b, marker, w);
        let _ = line.paint(b.origin, b.size.height, w, cx);
    }
}

impl Cell {
    fn spans(&self, range: Range<usize>) -> impl Iterator<Item = &Rich> {
        self.rich[self.rich.partition_point(|r| r.text.end <= range.start)..]
            .iter()
            .take_while(move |r| r.text.start < range.end)
    }

    pub(super) fn image_at(&self, byte: usize) -> Option<&Rich> {
        self.spans(byte..byte + 1).find(|r| r.image.is_some())
    }

    // The object replacement character is much narrower than the image.
    // Use the painted bounds to choose the preceding or following caret.
    pub(super) fn image_hit(
        &self,
        byte: usize,
        x: Pixels,
        area: Bounds<Pixels>,
        ink: &Ink,
    ) -> Option<usize> {
        let rich = self.image_at(byte)?;
        let pic = rich.image.as_ref()?;
        let align = pic.alignment.or(self.alignment()).unwrap_or_default();
        let pictures = ink.pictures.borrow();
        let middle = ink
            .image_url(rich)
            .and_then(|url| pictures.get(url)?.bitmap.as_ref())
            .map_or(area.center().x, |bitmap| {
                image_bounds(area, pic, bitmap, align).center().x
            });
        Some(if x < middle {
            rich.text.start
        } else {
            rich.text.end
        })
    }

    pub(super) fn runs(
        &self,
        start: usize,
        len: usize,
        ink: &Ink,
        w: &Window,
    ) -> Vec<gpui::TextRun> {
        let mut base = w.text_style().to_run(len);
        base.color = ink.paint.text;
        if self.header {
            base.font.weight = FontWeight::BOLD;
        }
        let end = start + len;
        let mut runs = Vec::new();
        let mut pos = start;
        for rich in self.spans(start..end) {
            let from = rich.text.start.max(start);
            if pos < from {
                runs.push(gpui::TextRun {
                    len: from - pos,
                    ..base.clone()
                });
            }
            pos = rich.text.end.min(end);
            let style = rich.style;
            let mut run = gpui::TextRun {
                len: pos - from,
                ..base.clone()
            };
            if style.bold {
                run.font.weight = FontWeight::BOLD;
            }
            if style.italic {
                run.font.style = FontStyle::Italic;
            }
            if style.marked {
                run.color = ink.paint.mark_text.unwrap_or(run.color);
            }
            if style.code {
                run.font.family = ink.mono.clone();
                run.color = ink.paint.code_text.unwrap_or(run.color);
            }
            if style.link {
                run.color = ink.paint.link;
            }
            if style.link || style.underline || style.preedit {
                run.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                });
            }
            if style.strike {
                run.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(run.color),
                });
            }
            if style.script != 0 || rich.image.is_some() {
                run.color = transparent_black();
                run.underline = None;
                run.strikethrough = None;
            }
            runs.push(run);
        }
        if pos < end || runs.is_empty() {
            base.len = end - pos;
            runs.push(base);
        }
        runs
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn decorate(
        &self,
        start: usize,
        part: Range<usize>,
        line: &ShapedLine,
        area: Bounds<Pixels>,
        marker: &Marker,
        w: &mut Window,
        cx: &mut App,
    ) {
        let ink = marker.grid.as_ref().unwrap();
        let end = start + part.end;
        for r in self.spans(start + part.start..end) {
            if r.image.is_some() {
                ink.image(r, area, self.alignment(), marker, w, cx);
                continue;
            }
            let from = r.text.start.max(start + part.start);
            let to = r.text.end.min(end);
            let x = line.x_for_index(from - start);
            let width = line.x_for_index(to - start) - x;
            let b = Bounds::new(
                area.origin + point(x, px(0.)),
                size(width, area.size.height),
            );
            ink.link(r, b, marker, w);
            let s = r.style;
            if s.keycap {
                let height = (line.font_size * 1.25).min(b.size.height);
                let rect = Bounds::new(
                    b.origin + point(-px(2.), (b.size.height - height) * 0.5),
                    size(width + px(4.), height),
                );
                inline::paint_keycap(rect, ink.paint, w);
            } else if s.marked || s.code {
                let bg = if s.marked {
                    ink.paint.highlight
                } else {
                    ink.paint.code
                };
                w.paint_quad(fill(b, bg).corner_radii(px(2.)));
            }
            if s.script != 0 {
                let mut run = w.text_style().to_run(to - from);
                run.color = if s.link {
                    ink.paint.link
                } else {
                    ink.paint.text
                };
                if s.bold {
                    run.font.weight = FontWeight::BOLD;
                }
                let small = w.text_system().shape_line(
                    self.text[from..to].to_owned().into(),
                    line.font_size * 0.76,
                    &[run],
                    None,
                );
                let dy = line.font_size * if s.script > 0 { -0.26 } else { 0.17 };
                let _ = small.paint(
                    b.origin + point((width - small.width) * 0.5, dy),
                    area.size.height,
                    w,
                    cx,
                );
            }
            #[cfg(test)]
            if s.bold {
                FRAME.with_borrow_mut(|f| f.grid_bold.push(self.text[from..to].into()));
            }
        }
    }

    fn first_line(&self, byte: usize) -> usize {
        let mut lo = 0;
        let mut hi = self.lines.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.line_start(mid) < byte {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    // Reuse the model's grapheme-safe wraps. A picture occupies a single
    // object in the editable text and a full visual row in the projection.
    fn projection(&self, range: Range<usize>, leading: Pixels) -> Option<LineProjection> {
        let lo = self.first_line(range.start);
        let rows: Vec<_> = (lo..self.lines.len())
            .take_while(|&r| self.line_start(r) <= range.end)
            .map(|r| {
                let start = self.line_start(r) - range.start;
                std::iter::once(start..start + self.lines[r].len()).collect()
            })
            .collect();
        if rows.is_empty() {
            return None;
        }
        let mut p = LineProjection::new(rows.into());
        for row in 0..p.0.len() {
            p.reserve(
                row,
                leading * (self.line_units(row + lo) as f32 / 20.),
                leading,
            );
        }
        Some(p)
    }
}

struct Active {
    layout: Arc<Layout>,
    index: usize,
    preedit: Option<Cell>,
}

impl Active {
    fn cell(&self) -> &Cell {
        self.preedit
            .as_ref()
            .unwrap_or(&self.layout.cells[self.index])
    }
}

impl Layout {
    pub(in crate::ui::live_markdown) fn rich_input(
        self: &Arc<Self>,
        index: usize,
        table: Bounds<Pixels>,
        marker: Marker,
        input: Input,
        state: &InputState,
    ) -> Input {
        let leading = self.leading(table).round();
        let preedit = if let Some(mark) = state.marked_text_bytes() {
            let Some(cell) = self.cells[index].composing(&state.value(), mark) else {
                return input;
            };
            Some(cell)
        } else {
            None
        };
        let layout = std::rc::Rc::new(Active {
            layout: self.clone(),
            index,
            preedit,
        });
        let draw = layout.clone();
        let measure = layout.clone();
        let hit = layout.clone();
        let ink = marker.grid.clone().unwrap();
        let pictures = ink.clone();
        // The input reserves a 10 px trailing caret margin. Empty inputs
        // bypass the line renderer for placeholder layout, so align their
        // caret with padding inside the editor's 1 px border instead.
        let pad = px(10.);
        let mut left = pad;
        if layout.cell().text.is_empty() {
            let inner = self.bounds(index, table).size.width - px(2.) - pad * 2.;
            left += layout.cell().line_offset(inner);
        }
        input
            .pl(left)
            .pr(px(0.))
            .line_height(leading)
            .project_line(move |range, source, _, _, _| {
                let cell = measure.cell();
                // An input event may land between two frames. Never project
                // an old range over different UTF-8 text.
                if source.slice(range.clone()) != cell.text.get(range.clone())? {
                    return None;
                }
                cell.projection(range, leading)
            })
            .line_hit_test(move |start, at, visual, x, width| {
                // Leading whitespace on a centered/right-aligned continuation
                // belongs to this visual row, not byte zero of the paragraph.
                let cell = hit.cell();
                let row = cell.first_line(start) + visual;
                let Some(label) = cell.lines.get(row) else {
                    return start + at;
                };
                let from = cell.line_start(row);
                let height = leading * (cell.line_units(row) as f32 / 20.);
                let area = Bounds::new(Point::default(), size(width, height));
                cell.image_hit(from, x, area, &pictures)
                    .unwrap_or_else(|| (start + at).clamp(from, from + label.len()))
            })
            .line_renderer(move |start, _, text, width, marked, w| {
                let cell = layout.cell();
                let em = w
                    .text_style()
                    .font_size
                    .to_pixels(w.rem_size())
                    .min(leading * 0.85);
                let bytes = start..start + text.len();
                if cell.text.get(bytes.clone()) != Some(text.as_ref()) {
                    let plain = [w.text_style().to_run(text.len())];
                    return RenderedLines::from_buf([w.text_system().shape_line(
                        text,
                        em,
                        marked.unwrap_or(&plain),
                        None,
                    )]);
                }
                let runs = cell.runs(start, text.len(), &ink, w);
                let line = w.text_system().shape_line(text, em, &runs, None);
                let mut lines =
                    if let Some(p) = cell.projection(bytes, leading).filter(|p| p.0.len() > 1) {
                        blocks::Wrap::fragments(line, &p, None)
                    } else {
                        RenderedLines::from_buf([line])
                    };
                // Move the glyphs and the end-of-line caret together. Paint,
                // hit tests, selections and IME then share the same positions.
                for line in &mut lines {
                    let dx = cell.line_offset(width - line.width);
                    if dx > px(0.) {
                        let row = match Arc::get_mut(line) {
                            Some(row) => row,
                            None => blocks::private_layout(line),
                        };
                        for glyph in row.runs.iter_mut().flat_map(|run| &mut run.glyphs) {
                            glyph.position.x += dx;
                        }
                        row.width += dx;
                    }
                }
                lines
            })
            .line_background(move |start, _, b, lines, p, w, cx| {
                let Some(p) = p else { return };
                for (row, line) in lines.iter().enumerate() {
                    let area = visual_bounds(b, p, row, leading);
                    let part = p.0[row][0].clone();
                    if !part.is_empty() && area.intersects(&w.content_mask().bounds) {
                        draw.cell()
                            .decorate(start, part, line, area, &marker, w, cx);
                    }
                }
            })
    }
}
