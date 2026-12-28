//! The document owns the undo history and HTML. Only the active cell needs
//! an input. Its plain text (including IME preedit) never exposes markup.
use super::*;
use crate::ui::live_markdown::{
    figures::html_table::Layout,
    table::{Grid, Slot},
};
use alula_platform::i18n::tr;
use gpui_component::RopeExt;

impl Controls {
    pub(in crate::ui::live_markdown) fn cell_layout(&self) -> Option<&Arc<Layout>> {
        self.merged.as_ref().map(|editor| &editor.layout)
    }

    pub(in crate::ui) fn cell_input(&self) -> Option<&Entity<InputState>> {
        self.merged.as_ref().map(|editor| &editor.input)
    }
}

pub(super) struct Hit {
    start: usize,
    layout: Arc<Layout>,
    pub(super) bounds: Bounds<Pixels>,
}

impl Hit {
    fn cell(&self, p: Point<Pixels>) -> Option<usize> {
        if !self.bounds.contains(&p) {
            return None;
        }
        (0..self.layout.cells.len()).find(|&i| self.layout.bounds(i, self.bounds).contains(&p))
    }
}

pub(in crate::ui::live_markdown) struct Editor {
    start: usize,
    layout: Arc<Layout>,
    anchor: usize,
    head: usize,
    pub(super) input: Entity<InputState>,
    _watch: Subscription,
    pub(super) dragging: bool,
    pub(super) writing: bool,
    first_edit: bool,
    reveal: bool,
    // Keep the hit surface in window coordinates and the overlay relative
    // to the viewport. Both come from the same frame as the painted grid.
    placement: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
}

impl Editor {
    pub(super) fn selection(&self) -> Option<Selection> {
        let (rows, cols) = self.layout.selected(self.anchor, self.head)?;
        Some(Selection {
            grid: Grid {
                start: self.start,
                header_start: self.start,
                end: self.start + self.layout.raw().len(),
                rows: self.layout.y.len() - 1,
                cols: self.layout.x.len() - 1,
            },
            anchor: Slot {
                row: rows.start,
                col: cols.start,
            },
            head: Slot {
                row: rows.end - 1,
                col: cols.end - 1,
            },
        })
    }

    pub(super) fn overlay(&self) -> Option<(usize, usize)> {
        self.placement
            .filter(|_| self.single())
            .map(|_| (self.start, self.anchor))
    }

    pub(super) fn single(&self) -> bool {
        self.anchor == self.head
    }

    pub(super) fn can_split(&self) -> bool {
        self.single() && self.layout.cells[self.anchor].merged()
    }

    fn neighbor(&self, key: &str) -> Option<usize> {
        let cell = &self.layout.cells[self.head];
        let (r, c) = (cell.rows.start, cell.cols.start);
        let (r, c) = match key {
            "down" => (cell.rows.end, c),
            "up" => (r.checked_sub(1)?, c),
            "right" => (r, cell.cols.end),
            "left" => (r, c.checked_sub(1)?),
            _ => return None,
        };
        self.layout.at(r, c)
    }

    pub(super) fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Workspace>) {
        if self.dragging
            && let Some((bounds, _)) = self.placement
        {
            let hit = Hit {
                start: self.start,
                layout: self.layout.clone(),
                bounds,
            };
            if let Some(index) = hit.cell(event.position)
                && index != self.head
            {
                self.head = index;
                cx.notify();
            }
            if !self.single() {
                cx.stop_propagation();
            }
        }
    }

    // For long documents keep the freshly validated table visible while
    // the background Markdown parser updates the surrounding document.
    pub(in crate::ui::live_markdown) fn pending(&self, doc: &mut Document, text: &str) {
        let range = self.start..self.start + self.layout.raw().len();
        if text.get(range) == Some(self.layout.raw()) && doc.merged_at(self.start).is_none() {
            let at = doc.figures.partition_point(|f| f.origin < self.start);
            doc.figures.insert(
                at,
                figures::Figure::merged(self.start, self.layout.clone(), text),
            );
        }
    }
}

impl Marker {
    pub(in crate::ui::live_markdown) fn merged_table(
        &self,
        range: Range<usize>,
        layout: Arc<Layout>,
        bounds: Bounds<Pixels>,
    ) {
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| {
            f.merged_cells
                .extend((0..layout.cells.len()).map(|i| layout.bounds(i, bounds)));
        });
        self.merged.borrow_mut().push(Hit {
            start: range.start,
            layout,
            bounds,
        });
    }

    pub(super) fn place_merged(
        &self,
        view: &WeakEntity<Workspace>,
        area: Bounds<Pixels>,
        hitbox: &Hitbox,
        w: &mut Window,
        cx: &mut App,
    ) {
        let Some(entity) = view.upgrade() else { return };
        let s = entity.read(cx);
        if !s.tools.editing {
            return;
        }
        let hits = self.merged.borrow();
        if hits.iter().any(|h| h.bounds.contains(&w.mouse_position())) {
            w.set_cursor_style(CursorStyle::IBeam, hitbox);
        }
        let Some(editor) = s.tools.controls.merged.as_ref() else {
            return;
        };
        let hit = hits
            .iter()
            .find(|h| h.start == editor.start && h.layout.raw() == editor.layout.raw());
        let placement = hit.map(|h| (h.bounds, area));
        self.caret.set(None);
        let mut shift = px(0.);
        if let Some((table, viewport)) = placement {
            let layout = &editor.layout;
            let cell = layout.bounds(editor.anchor, table);
            if editor.reveal && cell.size.height < viewport.size.height {
                shift = (cell.bottom() - viewport.bottom()).max(px(0.))
                    + (cell.top() - viewport.top()).min(px(0.));
            }
            if cell.intersects(&viewport) {
                let y = cell
                    .center()
                    .y
                    .max(viewport.top() + px(10.))
                    .min(viewport.bottom() - px(10.));
                self.caret.set(Some((y, s.reader.read(cx).cursor())));
            }
            if !editor.single()
                && let Some(sel) = editor.selection()
            {
                let from = layout.bounds(
                    layout
                        .at(sel.anchor.row, sel.anchor.col)
                        .unwrap_or(editor.anchor),
                    table,
                );
                let to = layout.bounds(
                    layout.at(sel.head.row, sel.head.col).unwrap_or(editor.head),
                    table,
                );
                let rect = Bounds::from_corners(from.origin, to.bottom_right());
                let color = cx.theme().primary;
                w.paint_quad(quad(
                    rect,
                    px(0.),
                    color.opacity(0.15),
                    px(1.),
                    color,
                    Default::default(),
                ));
            }
        }
        if placement != editor.placement || editor.reveal && placement.is_some() {
            let input = editor.input.entity_id();
            let view = view.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |s, cx| {
                    if let Some(editor) = &mut s.tools.controls.merged
                        && editor.input.entity_id() == input
                        && (editor.placement != placement || editor.reveal)
                    {
                        if editor.reveal && shift != px(0.) {
                            s.reader.update(cx, |reader, cx| {
                                let mut scroll = reader.code_scroll();
                                scroll.y += shift;
                                reader.sync_code_scroll(scroll, cx);
                            });
                        }
                        editor.reveal = false;
                        editor.placement = placement;
                        cx.notify();
                    }
                });
            });
        }
    }
}

impl Workspace {
    pub(in crate::ui::live_markdown) fn merged_input(
        &self,
        marker: Marker,
        cx: &App,
    ) -> Option<AnyElement> {
        let editor = self.tools.controls.merged.as_ref()?;
        let (table, viewport) = editor.placement?;
        let b = editor.layout.bounds(editor.anchor, table);
        // Keep the focus target mounted while selecting a rectangle. The
        // document input must never receive keystrokes inside hidden tags.
        let origin = b.origin - viewport.origin;
        let color = cx.theme().primary;
        let paper = markdown_style::Paint::new(&self.settings, cx).paper;
        let font = px(self.settings.markdown_size.clamp(12, 24) as f32);
        let rich = editor.layout.cells[editor.anchor].needs_styled_input();
        let input = Input::new(&editor.input)
            .appearance(false)
            .disabled(self.busy || self.tools.saving)
            .px(px(5.))
            .py(px(2.))
            .size_full()
            .text_size(font)
            .line_height(font * 1.25);
        let input = if rich && editor.single() && marker.grid.is_some() {
            editor
                .layout
                .rich_input(editor.anchor, table, marker, input, editor.input.read(cx))
        } else {
            input
        };
        Some(
            div()
                .absolute()
                .top(origin.y)
                .left(origin.x)
                .w(b.size.width)
                .h(b.size.height)
                .overflow_hidden()
                .when(!editor.single(), |d| d.opacity(0.))
                .debug_selector(|| "merged-cell-editor".into())
                .bg(paper)
                .border_1()
                .border_color(color)
                .child(input)
                .into_any_element(),
        )
    }

    pub(in crate::ui::live_markdown) fn sync_merged(
        &mut self,
        doc: &Document,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tools.editing || self.tools.split.is_some() {
            self.tools.controls.merged = None;
            return;
        }
        let reader = self.reader.read(cx);
        let at = reader.cursor();
        let Some((range, layout)) = doc
            .merged_at(at)
            .filter(|_| reader.code_selection().is_empty() && !reader.has_marked_text())
        else {
            self.tools.controls.merged = None;
            return;
        };
        if let Some(editor) = &mut self.tools.controls.merged
            && editor.start == range.start
            && (Arc::ptr_eq(&editor.layout, &layout) || editor.layout.raw() == layout.raw())
        {
            editor.layout = layout;
            if reader.focus_handle(cx).is_focused(w) {
                editor.input.read(cx).focus_handle(cx).focus(w);
            }
            return;
        }
        if reader.focus_handle(cx).is_focused(w) {
            // A structural undo ends at the last changed byte, often a
            // different row. Keep the active grid coordinate if it survives.
            let index = self
                .tools
                .controls
                .merged
                .as_ref()
                .filter(|editor| editor.start == range.start)
                .and_then(|editor| {
                    let cell = &editor.layout.cells[editor.anchor];
                    layout.at(cell.rows.start, cell.cols.start)
                })
                .unwrap_or_else(|| {
                    layout
                        .cells
                        .partition_point(|c| range.start + c.offset() <= at)
                        .saturating_sub(1)
                });
            self.open_merged(range.start, layout, index, w, cx);
        }
    }

    fn open_merged(
        &mut self,
        start: usize,
        layout: Arc<Layout>,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = &layout.cells[index].text;
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .multi_line(true)
                .default_value(text.clone())
        });
        let watch = cx.subscribe_in(&input, w, |s, input, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Change)
                && s.tools
                    .controls
                    .merged
                    .as_ref()
                    .is_some_and(|e| e.input == *input)
            {
                if input.read(cx).has_marked_text() {
                    cx.notify();
                } else {
                    s.edit_merged(w, cx);
                }
            }
        });
        let controls = &mut self.tools.controls;
        let placement = controls
            .merged
            .as_ref()
            .filter(|e| e.start == start)
            .and_then(|e| e.placement);
        controls.selection = None;
        controls.confirming_delete = false;
        controls.drag = None;
        controls.merged = Some(Box::new(Editor {
            start,
            layout: layout.clone(),
            anchor: index,
            head: index,
            input: input.clone(),
            _watch: watch,
            placement,
            dragging: false,
            writing: false,
            first_edit: true,
            reveal: true,
        }));
        // In the document all projected rows share one box. Following the
        // hidden HTML caret would jump to its bottom even on a mouse click.
        self.hold_live_row(cx);
        self.reader.update(cx, |r, cx| {
            let pos = r
                .text()
                .offset_to_position(start + layout.cells[index].offset());
            if r.cursor_position() != pos || !r.code_selection().is_empty() {
                r.set_cursor_position(pos, w, cx);
            }
        });
        input.update(cx, |i, cx| {
            i.set_cursor_position(reading::cursor(text, text.len()), w, cx)
        });
        cx.notify();
    }

    pub(in crate::ui::live_markdown) fn merged_press(
        &mut self,
        marker: &Marker,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let hits = marker.merged.borrow();
        let Some((hit, index)) = hits
            .iter()
            .find_map(|hit| Some((hit, hit.cell(e.position)?)))
        else {
            if self.tools.controls.merged.take().is_some() {
                self.tools.controls.confirming_delete = false;
                cx.notify();
            }
            return false;
        };
        let right = e.button == MouseButton::Right;
        if !(e.button == MouseButton::Left || right) || self.busy || self.tools.saving {
            return true;
        }
        if !right
            && (e.modifiers.platform || e.modifiers.control)
            && !self
                .tools
                .controls
                .cell_input()
                .is_some_and(|i| i.read(cx).has_marked_text())
            && let Some((_, url)) = marker
                .links
                .borrow()
                .iter()
                .find(|(b, _)| b.contains(&e.position))
        {
            self.follow_markdown(url, w, cx);
            w.prevent_default();
            cx.stop_propagation();
            return true;
        }
        let controls = &mut self.tools.controls;
        controls.confirming_delete = false;
        if let Some(editor) = controls.merged.as_mut().filter(|ed| ed.start == hit.start) {
            if editor.input.read(cx).has_marked_text() {
                return true;
            }
            editor.dragging = !right;
            if right {
                if editor.single() && editor.anchor == index {
                    let at = editor.input.read(cx).index_for_mouse_position(e.position);
                    menu::context_position(&editor.input, at, w, cx);
                    return true;
                }
                let cell = &hit.layout.cells[index];
                if editor.selection().is_some_and(|s| {
                    s.rows().contains(&cell.rows.start) && s.cols().contains(&cell.cols.start)
                }) {
                    return true;
                }
            } else if e.modifiers.shift {
                editor.head = index;
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
                return true;
            }
            if editor.anchor == index && editor.single() {
                return true;
            }
        }
        self.open_merged(hit.start, hit.layout.clone(), index, w, cx);
        let editor = self.tools.controls.merged.as_mut().unwrap();
        editor.dragging = !right;
        let font = px(self.settings.markdown_size.clamp(12, 24) as f32);
        let offset = hit
            .layout
            .text_hit(index, hit.bounds, e.position, font, marker, w);
        editor.input.update(cx, |i, cx| {
            let pos = i.text().offset_to_position(offset);
            i.set_cursor_position(pos, w, cx);
        });
        w.prevent_default();
        cx.stop_propagation();
        true
    }
}

impl Workspace {
    fn edit_merged(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.tools.controls.merged else {
            return;
        };
        let value = editor.input.read(cx).value();
        let (layout, index) = (editor.layout.clone(), editor.anchor);
        if value.as_str() == layout.cells[index].text {
            return;
        }
        let change = if self.busy || self.tools.saving || !self.tools.editing || !editor.single() {
            Err(tr("当前无法输入，请先选择一个单元格"))
        } else {
            layout.edit_at(index, &value, editor.input.read(cx).cursor())
        };
        match change {
            Ok((next, current)) => self.update_merged(next, current, false, w, cx),
            Err(message) => {
                editor.input.update(cx, |input, cx| {
                    input.set_value(layout.cells[index].text.clone(), w, cx)
                });
                self.warn_toast(message, cx);
            }
        }
    }

    fn update_merged(
        &mut self,
        next: Layout,
        index: usize,
        structural: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.tools.controls.merged else {
            return;
        };
        let start = editor.start;
        let before = editor.layout.clone();
        let old = before.raw();
        let new = next.raw();
        let src = self.reader.read(cx).text();
        if src.len() < start + old.len() || src.slice(start..start + old.len()) != old {
            self.tools.controls = Default::default();
            self.warn_toast(tr("表格已变化，请重新选择单元格"), cx);
            return;
        }
        let (removed, insert) = changed_ranges(old, new);
        let next = Arc::new(next);
        let changed = old != next.raw();
        editor.writing = changed;
        editor.layout = next.clone();
        if changed {
            let new_step = structural || std::mem::take(&mut editor.first_edit);
            self.hold_live_row(cx);
            self.reader.update(cx, |r, cx| {
                let span = r.text().byte_to_utf16_idx(start + removed.start)
                    ..r.text().byte_to_utf16_idx(start + removed.end);
                if new_step {
                    r.start_undo_step();
                }
                r.replace_text_in_range(Some(span), &next.raw()[insert], w, cx);
                if structural {
                    r.start_undo_step();
                }
            });
        }
        if structural {
            self.open_merged(start, next, index, w, cx);
            self.tools.controls.merged.as_mut().unwrap().writing = changed;
        }
        cx.notify();
    }

    pub(super) fn merged_command(
        &mut self,
        command: Command,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.tools.controls.merged else {
            return;
        };
        if editor.input.read(cx).has_marked_text()
            || self.busy
            || self.tools.saving
            || !self.tools.editing
        {
            return;
        }
        let (layout, a, b) = (editor.layout.clone(), editor.anchor, editor.head);
        let Some(sel) = editor.selection() else {
            return;
        };
        let change = match command {
            Command::Split if editor.can_split() => layout.split(a),
            Command::Edit(op) => layout.change(a, b, op),
            Command::Merge if a != b => layout.merge(a, b),
            Command::DeleteTable if self.tools.controls.confirming_delete => {
                self.tools.controls = Default::default();
                self.replace_markdown_text(sel.grid.start..sel.grid.end, "", w, cx);
                self.reader.update(cx, |r, cx| r.focus(w, cx));
                return;
            }
            Command::RequestDeleteTable => {
                self.tools.controls.confirming_delete = true;
                editor.input.update(cx, |i, cx| i.focus(w, cx));
                cx.notify();
                return;
            }
            Command::SelectRow | Command::SelectColumn => {
                let (mut rows, mut cols) = (sel.rows(), sel.cols());
                if matches!(command, Command::SelectRow) {
                    cols = 0..sel.grid.cols;
                } else {
                    rows = 0..sel.grid.rows;
                }
                if let Some(first) = layout.at(rows.start, cols.start)
                    && let Some(last) = layout.at(rows.end - 1, cols.end - 1)
                {
                    if editor.anchor != first {
                        self.open_merged(sel.grid.start, layout, first, w, cx);
                    }
                    self.tools.controls.merged.as_mut().unwrap().head = last;
                }
                cx.notify();
                return;
            }
            Command::Paragraph | Command::Duplicate => {
                let nl = if self.reader.read(cx).value().contains("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                };
                let content = if matches!(command, Command::Duplicate) {
                    layout.raw()
                } else {
                    ""
                };
                let insert = format!("{nl}{nl}{content}");
                self.tools.controls = Default::default();
                self.replace_markdown_text(sel.grid.end..sel.grid.end, &insert, w, cx);
                self.reader.update(cx, |r, cx| r.focus(w, cx));
                return;
            }
            _ => return,
        };
        match change {
            Ok((next, focus)) => self.update_merged(next, focus, true, w, cx),
            Err(message) => self.warn_toast(message, cx),
        }
    }

    pub(super) fn merged_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = &mut self.tools.controls.merged else {
            return false;
        };
        let input = editor.input.read(cx);
        if !input.focus_handle(cx).is_focused(w) || input.has_marked_text() {
            return false;
        }
        let key = k.key.as_str();
        let m = k.modifiers;
        if self.tools.controls.confirming_delete {
            if key == "enter" {
                self.run_block(Command::DeleteTable, w, cx);
            } else {
                self.tools.controls.confirming_delete = false;
                cx.notify();
            }
            return true;
        }
        if m.platform || m.control || m.alt {
            return false;
        }
        if m.shift && matches!(key, "left" | "right" | "up" | "down") {
            if let Some(next) = editor.neighbor(key) {
                editor.head = next;
                cx.notify();
            }
            return true;
        }
        let (layout, start, index) = (editor.layout.clone(), editor.start, editor.anchor);
        if !editor.single() {
            if matches!(key, "delete" | "backspace") {
                self.merged_command(Command::Edit(Edit::Clear), w, cx);
                return true;
            }
            self.open_merged(start, layout, index, w, cx);
            return true;
        }
        if key == "tab" {
            let n = layout.cells.len();
            let next = if m.shift {
                (index + n - 1) % n
            } else {
                (index + 1) % n
            };
            self.open_merged(start, layout, next, w, cx);
            return true;
        }
        if key == "escape"
            || ((key == "up" || key == "down")
                && (if key == "up" {
                    input.cursor_position().line == 0
                } else {
                    !input.value()[input.cursor()..].contains('\n')
                }))
        {
            if key != "escape"
                && let Some(next) = editor.neighbor(key)
            {
                self.open_merged(start, layout, next, w, cx);
            } else {
                let raw = self.reader.read(cx).value();
                let end = start + layout.raw().len();
                let below = raw[end..].find('\n').map(|i| end + i + 1);
                let above = raw[..start]
                    .rfind('\n')
                    .map(|i| raw[..i].trim_end_matches('\r').len());
                let target = if key == "up" {
                    above
                } else if key == "escape" {
                    below.or(above)
                } else {
                    below
                };
                if let Some(target) = target {
                    self.tools.controls = Default::default();
                    self.reader.update(cx, |r, cx| {
                        r.set_cursor_position(reading::cursor(&raw, target), w, cx)
                    });
                    cx.notify();
                }
            }
            return true;
        }
        false
    }

    pub(in crate::ui) fn merged_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.tools.controls.merged
            && editor.input.read(cx).focus_handle(cx).is_focused(w)
        {
            editor.writing = true;
            self.tools.controls.confirming_delete = false;
            self.reader.update(cx, |r, cx| r.focus(w, cx));
            cx.notify();
        }
    }
}
