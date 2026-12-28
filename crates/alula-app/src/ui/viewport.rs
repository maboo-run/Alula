//! Constrain a whole trackpad gesture to one axis. All reader geometry is
//! measured from the shaped input, including the current line height.
use super::*;
use alula_platform::i18n::tr;
use gpui_component::input::RopeExt;
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct Gesture {
    touching: bool,
    last: Option<Instant>,
    horizontal: Option<bool>,
}
// Install once per window so crossing panes and nested scroll areas cannot
// start a second axis decision during the same gesture.
pub(super) fn install_scroll_filter(window: &mut Window, cx: &App) {
    // Use the window's event clock so a slow frame in a virtual window
    // cannot turn a momentum event into a second gesture.
    let clock = cx.background_executor().clone();
    let mut gesture = Gesture::default();
    window.set_scroll_wheel_filter(move |event| gesture.filter(event, clock.now()));
}

impl Gesture {
    fn filter(&mut self, event: &mut ScrollWheelEvent, now: Instant) {
        let (x, y) = match event.delta {
            ScrollDelta::Pixels(delta) => (f32::from(delta.x), f32::from(delta.y)),
            ScrollDelta::Lines(delta) => (delta.x, delta.y),
        };
        let (x, y) = if event.modifiers.shift && x == 0. {
            (y, 0.)
        } else {
            (x, y)
        };
        event.delta = match event.delta {
            ScrollDelta::Pixels(_) => {
                let (x, y) = self.constrain(x, y, event.touch_phase, now);
                ScrollDelta::Pixels(point(px(x), px(y)))
            }
            // Discrete wheel notches usually have no start/end phases.
            ScrollDelta::Lines(_) => {
                let (x, y) = Gesture::default().constrain(x, y, TouchPhase::Moved, now);
                ScrollDelta::Lines(point(x, y))
            }
        };
    }

    fn constrain(&mut self, x: f32, y: f32, phase: TouchPhase, now: Instant) -> (f32, f32) {
        if matches!(phase, TouchPhase::Started)
            || !self.touching
                && self.last.is_none_or(|last| {
                    now.saturating_duration_since(last) > Duration::from_millis(165)
                })
        {
            self.horizontal = None;
        }
        // Momentum arrives as Moved after Ended. Keep its axis until idle,
        // but do not unlock a finger that simply pauses on the trackpad.
        match phase {
            TouchPhase::Started => self.touching = true,
            TouchPhase::Ended => self.touching = false,
            TouchPhase::Moved => {}
        }
        self.last = Some(now);
        if x == 0. && y == 0. {
            return (0., 0.);
        }
        let horizontal = *self.horizontal.get_or_insert_with(|| x.abs() > y.abs());
        if horizontal { (x, 0.) } else { (0., y) }
    }
}

pub(super) const READER_INSET: f32 = 8.;
// Includes the transparent padding around gpui-component's vertical thumb.
pub(super) const SCROLLBAR_TRACK: f32 = 16.;

#[derive(Default)]
struct Lines {
    edges: Vec<Pixels>,
    first: usize,
    height: f32,
    inset: f32,
}
impl Lines {
    // The editor exposes its actual pixel offset, including partial rows.
    fn measured(scroll: f32, height: f32) -> Self {
        let first = (scroll / height).floor() as usize;
        Self {
            edges: Vec::new(),
            first,
            height,
            inset: READER_INSET + first as f32 * height - scroll,
        }
    }
    fn code(input: &InputState, height: f32, wrapped: bool) -> Self {
        if (wrapped || !input.code_folds().is_empty())
            && let Some((first, edges)) = input.visible_code_rows()
        {
            Self {
                first,
                height,
                inset: READER_INSET + f32::from(edges[0]),
                edges,
            }
        } else {
            Self::measured(input.scroll_top().into(), height)
        }
    }
    fn y(&self, row: usize) -> f32 {
        if let Some(edge) = row.checked_sub(self.first).and_then(|i| self.edges.get(i)) {
            return READER_INSET + f32::from(*edge);
        }
        if row > self.first
            && let Some(&bottom) = self.edges.last()
        {
            return READER_INSET
                + f32::from(bottom)
                + (row + 1 - self.first - self.edges.len()) as f32 * self.height;
        }
        self.inset + (row as i64 - self.first as i64) as f32 * self.height
    }
    fn first_visible(&self) -> usize {
        let first = self.row_at(READER_INSET);
        first + usize::from(self.height > 0. && self.y(first) < READER_INSET)
    }
    fn row_at(&self, y: f32) -> usize {
        if !self.edges.is_empty() {
            return self.first
                + self
                    .edges
                    .partition_point(|&edge| edge <= px(y - READER_INSET))
                    .saturating_sub(1);
        }
        self.first
            .saturating_add_signed(((y - self.inset) / self.height.max(1.)).floor() as isize)
    }
}

#[derive(Default)]
pub(super) struct Viewport {
    pub note: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub x: [Rc<Cell<f32>>; 2],
    pub columns: [usize; 2],
    reveal: [Rc<Cell<bool>>; 2],
    lines: [Rc<std::cell::RefCell<Lines>>; 2],
}
impl Viewport {
    pub fn reveal(&self, preview: bool, input: &mut InputState, previous: Option<Pixels>) {
        self.reveal[usize::from(preview)].set(true);
        input.reveal_code_cursor(previous);
    }
    pub fn clear(&mut self, preview: bool) {
        let i = usize::from(preview);
        self.x[i].set(0.);
        self.reveal[i].set(false);
    }
    pub fn rows(&self, preview: bool, pane: f32) -> std::ops::Range<usize> {
        let l = self.lines[usize::from(preview)].borrow();
        if !l.edges.is_empty() {
            return l.first..l.first + l.edges.len() - 1;
        }
        l.first.saturating_sub(1)..l.first + (pane / l.height.max(1.)).ceil() as usize + 1
    }
    pub fn first_visible(&self) -> usize {
        self.lines[0].borrow().first_visible()
    }
    pub fn row_height(&self) -> f32 {
        self.lines[0].borrow().height
    }
    pub fn row_y(&self, preview: bool, row: usize) -> f32 {
        self.lines[usize::from(preview)].borrow().y(row)
    }
    pub fn measure(&mut self, preview: bool, text: &str) {
        let i = usize::from(preview);
        self.x[i].set(0.);
        self.columns[i] = text
            .lines()
            .map(|line| {
                line.chars()
                    .map(|c| match c {
                        '\t' => 4,
                        c if (c as u32) >= 0x2e80 => 2,
                        _ => 1usize,
                    })
                    .sum::<usize>()
            })
            .max()
            .unwrap_or_default()
    }
    pub fn width(&self, i: usize, font: f32) -> f32 {
        108. + self.columns[i].min(131072) as f32 * font * 0.64
    }
}
// Use byte offsets for matching and the input's UTF-16 shaping API for painting.
// Scan only rows inside the viewport. Do not alter the selection or syntax runs.
fn paint_matches(
    input: &Entity<InputState>,
    search: Option<&(find::Pattern, Option<usize>)>,
    caret: bool,
    layout: &Lines,
    rect: Bounds<Pixels>,
    w: &mut Window,
    cx: &mut App,
) {
    #[cfg(test)]
    {
        PAINT_RECT.set(None);
        PAINTED_MATCHES.set((0, 0));
    }
    let r = input.read(cx);
    let (needle, selected, current) = if let Some((q, current)) = search {
        if q.text.is_empty() {
            return;
        }
        (q.clone(), None, *current)
    } else {
        let Some(word) = words::identifier(r, caret && r.focus_handle(cx).is_focused(w)) else {
            return;
        };
        (
            find::Pattern::new(word, true),
            Some(r.code_selection()),
            None,
        )
    };
    let last = layout
        .row_at(rect.size.height.into())
        .saturating_add(1)
        .min(r.text().lines_len());
    for row in layout.first..last {
        let y = layout.y(row);
        if layout.y(row + 1) <= y {
            continue;
        }
        let start = r.text().line_start_offset(row);
        let (base, slice) = if selected.is_some() && r.text().line_len(row) > 10_000 {
            let mask = w.content_mask().bounds;
            let x = mask.left() - rect.left()..mask.right() - rect.left();
            let Some(span) = r.visible_code_bytes(row, x, needle.text.len() + 4) else {
                continue;
            };
            (span.start - start, r.text().slice(span))
        } else {
            (0, r.text().slice_line(row))
        };
        // Most visible lines fit in one rope leaf. Only copy when a match
        // may cross a leaf boundary.
        let line: std::borrow::Cow<'_, str> = slice.into();
        for (i, hit) in needle.hits(line.trim_end_matches('\r')) {
            let from = start + base + i;
            if selected.as_ref().is_some_and(|s| {
                (!s.is_empty() && s.start == from) || !words::whole(&line, i, hit.len())
            }) {
                continue;
            }
            let active = current == Some(from);
            #[cfg(test)]
            let mut painted = false;
            for mut b in r.code_match_bounds(row, base + i..base + i + hit.len()) {
                b.origin += rect.origin + point(px(0.), px(y));
                if b.size.width <= px(0.) {
                    continue;
                }
                let color = if selected.is_some() {
                    cx.theme().primary.opacity(0.15)
                } else {
                    find::tint(active)
                };
                #[cfg(test)]
                if row == layout.first + 10 {
                    PAINT_RECT.set(Some((row, b)));
                }
                w.paint_quad(fill(b, color));
                #[cfg(test)]
                {
                    painted = true;
                }
            }
            #[cfg(test)]
            if painted {
                PAINTED_MATCHES.set((
                    PAINTED_MATCHES.get().0 + 1,
                    PAINTED_MATCHES.get().1 + usize::from(active),
                ));
            }
        }
    }
}

struct InlineNote {
    bounds: Bounds<Pixels>,
    text: ShapedLine,
    record: alula_core::BlameLine,
}
impl InlineNote {
    fn measure(
        record: alula_core::BlameLine,
        input: &Entity<InputState>,
        layout: &Lines,
        rect: Bounds<Pixels>,
        font_size: f32,
        w: &mut Window,
        cx: &mut App,
    ) -> Option<Self> {
        let row = record.line.checked_sub(1)?;
        let y = layout.y(row + 1) - layout.height;
        if y < 0. || y + layout.height > f32::from(rect.size.height) + 0.5 {
            return None;
        }
        let end = input.update(cx, |r, cx| {
            let text = r.text();
            let offset = text.byte_to_utf16_idx(text.line_end_offset(row));
            r.bounds_for_range(offset..offset, rect, w, cx)
        })?;
        let label: SharedString = if record.uncommitted {
            tr("尚未提交").into()
        } else {
            format!(
                "{:.32}  ·  {:.8}  ·  {:.96}",
                record.author, record.id, record.summary
            )
            .into()
        };
        let run = TextRun {
            len: label.len(),
            font: font(cx.theme().mono_font_family.clone()),
            color: cx.theme().muted_foreground,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = w
            .text_system()
            .shape_line(label, px(font_size), &[run], None);
        let bounds = Bounds::new(
            point(end.left() + px(22.), rect.top() + px(y)),
            size(text.width, px(layout.height)),
        );
        Some(Self {
            bounds,
            text,
            record,
        })
    }
}

impl Workspace {
    pub(super) fn merge_match_layer(&self, _cx: &App) -> AnyElement {
        let input = self.editor.clone();
        let wrapped = self.soft_wrap;
        let query = self
            .file_find_visible
            .then(|| (self.matches.query.clone(), self.matches.current_offset()));
        canvas(
            |_, _, _| (),
            move |rect, _, w, cx| {
                let Some(top) = input.update(cx, |r, cx| r.bounds_for_range(0..0, rect, w, cx))
                else {
                    return;
                };
                let h = f32::from(top.size.height).max(1.);
                let layout = Lines::code(input.read(cx), h, wrapped);
                let mut rect = rect;
                rect.origin.x -= input.read(cx).code_scroll().x;
                paint_matches(&input, query.as_ref(), false, &layout, rect, w, cx);
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
    pub(super) fn reader_layer(&self, preview: bool, cx: &mut Context<Self>) -> AnyElement {
        let i = usize::from(preview);
        let input = if preview {
            self.preview.clone()
        } else {
            self.reader.clone()
        };
        let lines = self.viewport.lines[i].clone();
        let reveal = self.viewport.reveal[i].clone();
        let query = if preview {
            self.lookup.highlight.clone()
        } else {
            self.file_find_visible
                .then(|| (self.matches.query.clone(), self.matches.current_offset()))
        };
        let note_bounds = self.viewport.note.clone();
        let x = self.viewport.x[i].clone();
        let wrapped = self.reader_wrapped(preview);
        let width = self.viewport.width(i, self.settings.font_size);
        let show = self.tools.menu.is_none()
            && !self.reading.picker_open()
            && (self.overlay == Overlay::None || preview)
            && self.dialog == Dialog::None;
        let view = cx.weak_entity();
        let on_scroll = (self.reading.notice.is_some()
            || self.source_changes.selected().is_some()
            || (!preview
                && self.settings.lsp_preload
                && self.reading.server_phase == Some(navigation::lsp::Phase::Idle)))
        .then(|| view.clone());
        let font_size = self.settings.font_size;
        let layer = canvas(
            |rect, w, _| w.insert_hitbox(rect, HitboxBehavior::Normal),
            move |rect, hit, w, cx| {
                let previous_note = if preview { None } else { note_bounds.take() };
                let Some(top) = input.update(cx, |r, cx| r.bounds_for_range(0..0, rect, w, cx))
                else {
                    return;
                };
                let h = f32::from(top.size.height).max(1.);
                let pane = f32::from(rect.size.height);
                let mut source_rect = rect;
                source_rect.origin.x -= px(x.get());
                let layout = Lines::code(input.read(cx), h, wrapped);
                *lines.borrow_mut() = layout;
                let layout = lines.borrow();
                // Measure in paint after the reader has shaped this frame's visible lines.
                let note = if preview {
                    None
                } else {
                    view.read_with(cx, |s, cx| s.shown_attribution(cx))
                        .ok()
                        .flatten()
                        .and_then(|line| {
                            InlineNote::measure(line, &input, &layout, rect, font_size, w, cx)
                        })
                };
                let pan = x.get();

                paint_matches(
                    &input,
                    query.as_ref(),
                    !preview,
                    &layout,
                    source_rect,
                    w,
                    cx,
                );
                let width = note.as_ref().map_or(width, |n| {
                    width.max(f32::from(n.bounds.right() - rect.left()) + SCROLLBAR_TRACK)
                });
                if show {
                    symbol_hover::install(view.clone(), hit.clone(), w);
                    // Give the unwrapped input enough width for its longest
                    // row. Only this outer viewport can pan horizontally.
                    let x = x.clone();
                    let visible = f32::from(rect.size.width);
                    let old = x.get();
                    // Scrolling the note out of view must not also move the
                    // source sideways. Allow returning from the extra width.
                    let limit = if wrapped {
                        0.
                    } else {
                        (width - visible).max(if !preview && note.is_none() { old } else { 0. })
                    };
                    pan_hint(rect, old, limit, w, cx);
                    let mut pan = old.min(limit);
                    if limit > 0. && reveal.get() {
                        // Use shaped glyph positions so a jump to a distant column
                        // is visible even after a previous sideways gesture.
                        let caret = input.update(cx, |r, cx| {
                            let offset = r.text().byte_to_utf16_idx(r.cursor());
                            r.bounds_for_range(offset..offset, rect, w, cx)
                        });
                        if let Some(caret) = caret {
                            let col = f32::from(caret.origin.x - rect.origin.x);
                            if col < pan || col > pan + visible - 32. {
                                pan = (col - visible * 0.35).clamp(0., limit)
                            }
                        }
                    }
                    if old != pan {
                        x.set(pan);
                        w.request_animation_frame();
                    }
                    let inner = (pane - 2. * READER_INSET).max(0.);
                    let reader = input.read(cx);
                    let count = reader
                        .code_row_starts()
                        .last()
                        .copied()
                        .unwrap_or_else(|| reader.text().lines_len());
                    let bottom = (count as f32 * h - inner).max(0.);
                    let offset = f32::from(reader.scroll_top());
                    let hit = hit.clone();
                    w.on_mouse_event(move |e: &ScrollWheelEvent, phase, w, cx| {
                        if !phase.capture() || !hit.should_handle_scroll(w) {
                            return;
                        }
                        if let Some(view) = &on_scroll {
                            let _ = view.update(cx, |s, cx| {
                                s.resume_reader_preload(cx);
                                s.reading.notice = None;
                                s.close_source_change(cx);
                                cx.notify()
                            });
                        }
                        let delta = e.delta.pixel_delta(px(h));
                        let dx = f32::from(delta.x);
                        let dy = f32::from(delta.y);
                        if dx != 0. {
                            x.set((x.get() - dx).clamp(0., limit));
                            cx.stop_propagation();
                            w.refresh()
                        } else if !wrapped && dy < 0. && offset >= bottom - 0.1 {
                            cx.stop_propagation();
                        }
                    });
                }
                reveal.set(false);
                if let Some(note) = note {
                    let mut area = note.bounds;
                    area.origin.x -= px(pan);
                    // Measure the whole note for panning, but keep its paint, tooltip
                    // and click target out of the scrollbar's drag area.
                    area.size.width = (rect.right() - px(SCROLLBAR_TRACK) - area.left())
                        .clamp(px(0.), area.size.width);
                    note_bounds.set(Some(area));
                    let hover = hit.is_hovered(w) && area.contains(&w.mouse_position());
                    if hover && !note.record.uncommitted && show {
                        w.set_cursor_style(CursorStyle::PointingHand, &hit);
                    }
                    w.with_content_mask(Some(ContentMask { bounds: area }), |w| {
                        let _ = note.text.paint(area.origin, area.size.height, w, cx);
                    });
                    if show && !note.record.uncommitted {
                        let view = view.clone();
                        let hit = hit.clone();
                        w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                            if phase.capture()
                                && e.button == MouseButton::Left
                                && hit.is_hovered(w)
                                && area.contains(&e.position)
                            {
                                cx.stop_propagation();
                                let _ = view.update(cx, |s, cx| {
                                    if let Some(record) = s.shown_attribution(cx)
                                        && record.line == note.record.line
                                        && record.id == note.record.id
                                    {
                                        s.review_attribution(record, w, cx);
                                    }
                                });
                            }
                        });
                    }
                }
                // The passive tooltip follows the newly measured rectangle.
                if !preview && previous_note != note_bounds.get() {
                    let owner = w.current_view();
                    w.defer(cx, move |_, cx| cx.notify(owner));
                }
                if show
                    && let Some(g) = reading::mouse_gesture(w.modifiers())
                    && view
                        .read_with(cx, |s, _| s.shortcut_runtime.resolve(&g).is_some())
                        .unwrap_or(false)
                {
                    w.set_cursor_style(CursorStyle::PointingHand, &hit);
                }
            },
        )
        .absolute()
        .inset_0();
        layer.into_any_element()
    }

    pub(super) fn pointer_line(&self, w: &Window, cx: &App) -> navigation::Position {
        let bounds = self.reading.bounds[0].get();
        let lines = self.viewport.lines[0].borrow();
        let y = f32::from(w.mouse_position().y - bounds.origin.y).max(0.);
        let line = lines.row_at(y);
        let row = line.min(self.reader.read(cx).text().lines_len().saturating_sub(1));
        navigation::Position { row, byte: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Gesture, Instant, TouchPhase};
    #[test]
    fn cursor_reveal_accounts_for_partial_rows_and_input_padding() {
        use super::Lines;
        let lines = Lines::measured(2945., 20.);
        assert_eq!(lines.y(151), 83.);
        assert_eq!(lines.row_at(82.9), 150);
        assert_eq!(lines.row_at(83.), 151);
        let lines = Lines::measured(3020., 20.);
        assert_eq!(lines.y(151), 8.);
        assert_eq!(lines.row_at(10.), 151);
        let lines = Lines::measured(0., 20.);
        assert_eq!(lines.row_at(26.), 0);
        assert_eq!(lines.row_at(28.), 1);
    }

    #[test]
    fn scroll_axis_handles_pauses_and_discrete_wheels() {
        use gpui::{ScrollDelta, ScrollWheelEvent, point, px};
        let mut g = Gesture::default();
        let now = Instant::now();
        assert_eq!(g.constrain(0., 0., TouchPhase::Started, now), (0., 0.));
        assert_eq!(g.constrain(-3., 3., TouchPhase::Moved, now), (0., 3.));
        let later = now + Duration::from_secs(1);
        assert_eq!(g.constrain(8., -1., TouchPhase::Moved, later), (0., -1.));
        assert_eq!(g.constrain(9., 0., TouchPhase::Ended, later), (0., 0.));

        let mut wheel = ScrollWheelEvent {
            delta: ScrollDelta::Lines(point(0., -2.)),
            ..Default::default()
        };
        wheel.modifiers.shift = true;
        g.filter(&mut wheel, later);
        assert_eq!(wheel.delta.pixel_delta(px(16.)), point(px(-32.), px(0.)));
        wheel.delta = ScrollDelta::Lines(point(-1., 3.));
        wheel.modifiers.shift = false;
        g.filter(&mut wheel, later);
        assert_eq!(wheel.delta.pixel_delta(px(16.)), point(px(0.), px(48.)));
    }

    #[test]
    fn gesture_survives_momentum_and_resets_after_idle_or_new_touch() {
        let mut g = Gesture::default();
        let now = Instant::now();
        assert_eq!(g.constrain(-1., 4., TouchPhase::Started, now), (0., 4.));
        assert_eq!(g.constrain(18., 1., TouchPhase::Moved, now), (0., 1.));
        assert_eq!(g.constrain(5., 1., TouchPhase::Started, now), (5., 0.));
        assert_eq!(g.constrain(3., 7., TouchPhase::Ended, now), (3., 0.));
        assert_eq!(
            g.constrain(2., 5., TouchPhase::Moved, now + Duration::from_millis(200)),
            (0., 5.)
        );
    }
}
#[cfg(test)]
thread_local! {
pub(super) static PAINT_RECT: Cell<Option<(usize, Bounds<Pixels>)>>=const{Cell::new(None)};
pub(super) static PAINTED_MATCHES:Cell<(usize,usize)>=const{Cell::new((0,0))};}

/// Keep the track inside the virtual list, clear of headers and toolbars.
pub(super) fn scroll_list(
    id: &'static str,
    list: UniformList,
    handle: &UniformListScrollHandle,
) -> Div {
    use gpui_component::scroll::{Scrollbar, ScrollbarShow};
    div()
        .relative()
        .overflow_hidden()
        .child(list.track_scroll(handle.clone()).size_full())
        .child(
            Scrollbar::vertical(handle)
                .id(id)
                .scrollbar_show(ScrollbarShow::Hover),
        )
}

/// Keep the overflow hint inside the pane without intercepting code clicks.
pub(super) fn pan_hint(rect: Bounds<Pixels>, offset: f32, limit: f32, w: &mut Window, cx: &App) {
    let visible = f32::from(rect.size.width);
    if limit <= 0. || visible < 30. {
        return;
    }
    let track = visible - 8.;
    let thumb = (track * visible / (visible + limit)).max(20.);
    let start = (track - thumb) * (offset / limit).clamp(0., 1.);
    let origin = point(rect.left() + px(4.), rect.bottom() - px(4.));
    let tint = cx.theme().muted_foreground;
    w.paint_quad(fill(
        Bounds::new(origin, size(px(track), px(3.))),
        tint.opacity(0.12),
    ));
    w.paint_quad(fill(
        Bounds::new(origin + point(px(start), px(0.)), size(px(thumb), px(3.))),
        tint.opacity(0.65),
    ));
}

impl Workspace {
    fn markdown_reader(&self, preview: bool) -> bool {
        if preview {
            self.reading
                .preview
                .as_ref()
                .is_some_and(|t| media::markdown(t.source.path()))
        } else {
            !self.editing_conflict
                && (self.page == Page::Code || self.preview_left.is_some())
                && self.selected.as_deref().is_some_and(media::markdown)
        }
    }

    // Prose defaults to wrapping. Keep its override separate from source
    // code, side-by-side diffs and the merge editor.
    pub(super) fn reader_wrapped(&self, preview: bool) -> bool {
        if self.markdown_reader(preview) {
            !self.reading.markdown_unwrapped
        } else {
            self.soft_wrap
        }
    }

    pub(super) fn wrap_button(&self, cx: &mut Context<Self>) -> Button {
        let wrapped = self.reader_wrapped(false);
        content::state_button("wrap-code", wrapped, cx)
            .xsmall()
            .px_2()
            .label("换行")
            .tooltip(self.shortcut_runtime.hint(
                "softWrap",
                if wrapped {
                    "关闭软换行"
                } else {
                    "开启软换行"
                },
            ))
            .on_click(cx.listener(|s, _, w, cx| s.toggle_wrap(w, cx)))
    }

    pub(super) fn toggle_wrap(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        if !self.content_loaded
            || (!self.editing_conflict && (self.rendered.is_some() || self.picture.is_some()))
        {
            return;
        }
        if self.markdown_reader(false) {
            self.reading.markdown_unwrapped = !self.reading.markdown_unwrapped;
        } else {
            self.soft_wrap = !self.soft_wrap;
        }
        for x in &self.viewport.x {
            x.set(0.);
        }
        self.display.offset.set(0.);
        if !self.editing_conflict && (!self.is_diff_view() || self.preview_left.is_some()) {
            self.reader.update(cx, |reader, _| {
                let row = reader.cursor_position().line as usize;
                let y = self.viewport.row_y(false, row);
                let height = f32::from(self.reading.bounds[0].get().size.height);
                if y < READER_INSET || y >= height - READER_INSET {
                    reader.restore_viewport_row(self.viewport.first_visible(), px(0.));
                } else {
                    self.viewport
                        .reveal(false, reader, Some(reader.scroll_top()));
                }
            });
        }
        cx.notify();
    }
}
