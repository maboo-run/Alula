//! The gutter is a sibling of the input. Opening a menu never changes the
//! document's height or the mouse-to-source mapping.
use super::table::{Edit, Selection};
use super::transform::Format;
use alula_platform::i18n::tr;
mod formatting;
mod image_panel;
mod image_toolbar;
mod image_viewer;
mod insert;
mod insert_image;
pub(in crate::ui) use image_panel::ImagePrompt;
use image_panel::{ImageHit, Resize};
mod menu;
mod merged;
mod slash;
use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn platform_key(key: &'static str) -> std::borrow::Cow<'static, str> {
    if cfg!(target_os = "macos") {
        key.into()
    } else {
        crate::shortcuts::normalize(&key.replace("cmd-", "ctrl-"))
            .expect("valid block shortcut")
            .into()
    }
}

fn changed_ranges(old: &str, new: &str) -> (Range<usize>, Range<usize>) {
    // Only store changed bytes in document history. Unicode characters
    // can share leading and trailing bytes, so trim on boundaries.
    let prefix = old.floor_char_boundary(
        old.bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count(),
    );
    let end = old.ceil_char_boundary(
        old.len()
            - old[prefix..]
                .bytes()
                .rev()
                .zip(new[prefix..].bytes().rev())
                .take_while(|(a, b)| a == b)
                .count(),
    );
    let insert = prefix..new.len() - (old.len() - end);
    (prefix..end, insert)
}

#[derive(Default)]
pub(in crate::ui) struct Controls {
    pub(super) merged: Option<Box<merged::Editor>>,
    marker: Option<(Pixels, usize)>,
    slash: Option<slash::Slash>,
    pub(super) menu_viewport: Rc<Cell<Bounds<Pixels>>>,
    pub(super) copies: Vec<(usize, Pixels)>,
    pub(super) selection: Option<Selection>,
    drag: Option<Selection>,
    resize: Option<Resize>,
    active_image: Option<ImageHit>,
    pub(super) viewer: Option<image_viewer::Viewer>,
    retain_image: bool,
    pub(super) image_hover: Option<usize>,
    confirming_delete: bool,
}

impl Controls {
    pub(in crate::ui) fn on_input(&mut self) {
        if let Some(editor) = &mut self.merged
            && std::mem::take(&mut editor.writing)
        {
            return;
        }
        let active_image = if self.retain_image {
            self.active_image.take()
        } else {
            None
        };
        *self = Self {
            active_image,
            ..Default::default()
        };
    }

    fn cancel_table_action(&mut self) {
        // Deletion temporarily selects the entire pipe table. An existing
        // HTML cell editor must keep its focus when the user cancels.
        if self.merged.is_some() {
            self.confirming_delete = false;
        } else {
            *self = Self::default();
        }
    }
}

#[derive(Clone, Copy)]
enum Command {
    Insert(insert::Insert),
    Image,
    Duplicate,
    Paragraph,
    Convert(Format),
    Delete,
    SelectRow,
    SelectColumn,
    Split,
    Edit(Edit),
    Merge,
    RequestDeleteTable,
    DeleteTable,
}

impl Document {
    fn click_selection(&self, text: &str, at: usize, whole: bool) -> Option<Range<usize>> {
        use unicode_segmentation::UnicodeSegmentation;
        let start = text.get(..at)?.rfind('\n').map_or(0, |i| i + 1);
        let end = text[at..].find(['\r', '\n']).map_or(text.len(), |n| at + n);
        // A table line ends at a cell boundary or explicit break, never at
        // the next pipe. In particular, an empty cell has only a caret.
        let fragment = self
            .blocks
            .projection(start)
            .or_else(|| self.breaks.projection(start, usize::MAX))
            .and_then(|p| {
                p.0.iter()
                    .flatten()
                    .find(|r| r.start <= at - start && at - start <= r.end)
                    .map(|r| start + r.start..start + r.end)
            })
            .unwrap_or(start..end);
        let raw = text.get(fragment.clone())?;
        if whole || raw.is_empty() {
            return Some(fragment);
        }
        let local = at - fragment.start;
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let mut ranges = raw.grapheme_indices(true).peekable();
        while let Some((i, g)) = ranges.next() {
            let mut j = i + g.len();
            if g.starts_with(word) {
                while let Some((next, h)) = ranges.next_if(|(_, s)| s.starts_with(word)) {
                    j = next + h.len();
                }
            }
            if i <= local
                && (local < j || (local == j && g.starts_with(word) && !raw[j..].starts_with(word)))
            {
                return Some(fragment.start + i..fragment.start + j);
            }
        }
        Some(at..at)
    }

    fn table_at(&self, caret: usize) -> Option<Selection> {
        self.blocks.cell(caret)
    }
}

impl Workspace {
    pub(super) fn editable_block(&self, cx: &App) -> Option<&Arc<Document>> {
        if self.busy
            || self.tools.saving
            || self.page != Page::Code
            || !self.tools.editing
            || self.rendered.is_none()
            || self.reader.read(cx).has_marked_text()
            || self.tools.live_task.is_some()
        {
            return None;
        }
        self.tools.live.as_ref()
    }

    fn preview_tasks_enabled(&self) -> bool {
        !self.busy
            && !self.tools.saving
            && !self.tools.save_prompt
            && !self.tools.modified
            && !self.tools.editing
            && !self.tools.disk.has_notice()
            && self.rendered.is_some()
            && self.tools.live_task.is_none()
            && self.can_edit_source()
    }

    pub(super) fn toggle_task(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let preview = !self.tools.editing;
        let input = self.reader.read(cx);
        let value = input.value();
        if preview {
            if !self.preview_tasks_enabled() || value.as_str() != self.content {
                return;
            }
        } else if self.editable_block(cx).is_none() {
            return;
        }
        let at = input.cursor_position();
        let new = match value.get(index.saturating_sub(1)..index + 2) {
            Some("[ ]") => "x",
            Some("[x]" | "[X]") => " ",
            _ => return,
        };
        self.hold_live_row(cx);
        self.reader.update(cx, |r, cx| {
            let offset = r.text().byte_to_utf16_idx(index);
            r.apply_document_edit(offset..offset + 1, new, w, cx);
            r.set_cursor_position(at, w, cx);
        });
        if preview {
            self.save_preview_change(cx);
        }
    }

    pub(super) fn select_markdown_text(
        &mut self,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if e.button != MouseButton::Left
            || e.click_count < 2
            || e.modifiers != Modifiers::default()
            || self.busy
        {
            return false;
        }
        let Some(doc) = self.tools.live.as_ref() else {
            return false;
        };
        let input = self.reader.read(cx);
        if input.has_marked_text() {
            return false;
        }
        let value = input.value();
        let at = input.index_for_mouse_position(e.position);
        let Some(range) = doc.click_selection(&value, at, e.click_count >= 3) else {
            return false;
        };
        self.tools.controls.selection = None;
        self.tools.controls.drag = None;
        self.tools.controls.confirming_delete = false;
        self.reader.update(cx, |r, cx| {
            r.set_cursor_position(reading::cursor(&value, range.start), w, cx);
            if !range.is_empty() {
                r.select_to(range.end, cx);
            }
        });
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn table_press(
        &mut self,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.reader.read(cx);
        let cell = self
            .editable_block(cx)
            .and_then(|doc| doc.table_at(input.index_for_mouse_position(e.position)));
        let controls = &mut self.tools.controls;
        controls.confirming_delete = false;
        if e.button == MouseButton::Left
            && e.modifiers.shift
            && let Some(cell) = cell
            && let Some(mut selected) = controls
                .selection
                .or_else(|| self.tools.live.as_ref()?.table_at(input.cursor()))
            && selected.grid == cell.grid
        {
            selected.head = cell.head;
            controls.selection = Some(selected);
            controls.drag = Some(selected);
            self.reader.update(cx, |r, cx| r.focus(w, cx));
            cx.stop_propagation();
        } else {
            controls.drag = cell.filter(|_| e.button == MouseButton::Left && e.click_count == 1);
            controls.selection = None;
        }
        cx.notify();
    }

    fn drag_cells(&mut self, event: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.tools.controls.merged.as_mut() {
            editor.drag(event, cx);
            return;
        }
        let Some(mut anchor) = self.tools.controls.drag else {
            return;
        };
        let input = self.reader.read(cx);
        let next = self
            .editable_block(cx)
            .and_then(|doc| doc.table_at(input.index_for_mouse_position(event.position)));
        if let Some(next) = next.filter(|s| s.grid == anchor.grid) {
            if next.head == anchor.anchor && self.tools.controls.selection.is_none() {
                return; // retain native character selection within one cell
            }
            anchor.head = next.head;
            if self.tools.controls.selection != Some(anchor) {
                if self.tools.controls.selection.is_none() {
                    self.reader.update(cx, |r, cx| r.unselect(w, cx));
                }
                self.tools.controls.selection = Some(anchor);
                cx.notify();
            }
        }
        if self.tools.controls.selection.is_some() {
            cx.stop_propagation();
        }
    }

    // Run before the input's global text-drag listener, including mouse-up
    // outside the editor. A rectangle must never become a linear text edit.
    pub(super) fn drag_layer(
        &self,
        targets: columns::Targets,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                let scroll = view.clone();
                w.on_mouse_event(move |e: &ScrollWheelEvent, phase, _, cx| {
                    if phase.capture() {
                        let _ = scroll.update(cx, |s, cx| s.column_scroll(&targets, e, cx));
                    }
                });
                let end = view.clone();
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase.capture() && e.button == MouseButton::Left {
                        let _ = end.update(cx, |s, cx| {
                            s.tools.controls.drag = None;
                            if let Some(editor) = &mut s.tools.controls.merged {
                                editor.dragging = false;
                            }
                            if !s.column_move(e.position.x, true, cx) {
                                s.resize_end(e.position, w, cx);
                            }
                        });
                    }
                });
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase.capture() && e.pressed_button == Some(MouseButton::Left) {
                        let _ = view.update(cx, |s, cx| {
                            if !s.column_move(e.position.x, false, cx)
                                && !s.resize_move(e.position, cx)
                            {
                                s.drag_cells(e, w, cx)
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn can_edit_markdown_text(&self, cx: &App) -> bool {
        self.page == Page::Code
            && self.content_loaded
            && self.tools.editing
            && !self.tools.saving
            && !self.editing_conflict
            && !self.busy
            && !self.tools.save_prompt
            && self.tools.controls.selection.is_none()
            && !self.tools.controls.confirming_delete
            && !self.reader.read(cx).has_marked_text()
            && self.selected.as_deref().is_some_and(media::markdown)
    }

    pub(in crate::ui) fn markdown_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tools.controls.merged.is_some() {
            return self.merged_key(k, w, cx);
        }
        if self.slash_key(k, w, cx) {
            return true;
        }
        let m = k.modifiers;
        if (m.platform || m.control)
            && self.reader.read(cx).focus_handle(cx).is_focused(w)
            && let Some(key) = crate::shortcuts::capture(k)
        {
            if self.can_edit_markdown_text(cx) && self.inline_shortcut(&key, w, cx) {
                return true;
            }
            let unbound = self.shortcut_runtime.resolve(&key).is_none();
            if unbound
                && key == platform_key(transform::IMAGE_KEY)
                && self.can_edit_markdown_text(cx)
            {
                self.choose_image(w, cx);
                return true;
            }
            if unbound
                && m.alt
                && let Some(&(_, _, kind)) = transform::FORMATS
                    .iter()
                    .find(|(_, binding, _)| platform_key(binding) == key)
                && self.tools.controls.selection.is_none()
                && !self.tools.controls.confirming_delete
                && let Some(doc) = self.editable_block(cx)
                && doc.blocks.cell(self.reader.read(cx).cursor()).is_none()
            {
                self.run_block(Command::Convert(kind), w, cx);
                return true;
            }
        }
        let Some(doc) = self.editable_block(cx) else {
            return false;
        };
        let input = self.reader.read(cx);
        if !input.focus_handle(cx).is_focused(w) {
            return false;
        }
        let key = k.key.as_str();
        let controls = &self.tools.controls;
        if key == "escape" && (controls.confirming_delete || controls.selection.is_some()) {
            self.tools.controls.cancel_table_action();
            cx.notify();
            return true;
        }
        if controls.confirming_delete {
            if key == "enter" {
                self.run_block(Command::DeleteTable, w, cx);
                return true;
            }
            self.tools.controls = Default::default();
            cx.notify();
            return matches!(key, "delete" | "backspace");
        }
        if m.shift
            && !m.platform
            && !m.alt
            && !m.control
            && matches!(key, "up" | "down" | "left" | "right")
            && let Some(mut selection) = controls.selection.or_else(|| doc.table_at(input.cursor()))
        {
            // A text selection owns Shift+Arrow until collapsed. Starting
            // a grid selection here would leave both highlights visible.
            if controls.selection.is_none() && !self.source_selection(w, cx).is_empty() {
                return false;
            }
            selection.extend(key);
            self.tools.controls.selection = Some(selection);
            cx.notify();
            return true;
        }
        if let Some(selection) = controls.selection {
            // The Paste action needs the rectangle, including reverse drags.
            if (m.platform || m.control) && key == "v" {
                return false;
            }
            if (m.platform || m.control) && matches!(key, "c" | "x") {
                let Some(tsv) = selection.copied(&doc.blocks, &input.value()) else {
                    self.status = tr("表格过大或列数不一致，请在源码中检查").into();
                    cx.notify();
                    return true;
                };
                cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
                    tsv,
                    table::CLIPBOARD_FORMAT.into(),
                ));
                if key == "c" {
                    return true;
                }
            }
            if matches!(key, "backspace" | "delete") || ((m.platform || m.control) && key == "x") {
                self.run_block(Command::Edit(Edit::Clear), w, cx);
                return true;
            }
            if matches!(key, "shift" | "alt" | "control" | "cmd") {
                return false;
            }
            self.tools.controls.selection = None;
            cx.notify();
        }
        let Some(doc) = self.editable_block(cx) else {
            return false;
        };
        let input = self.reader.read(cx);
        let selected = input.code_selection();
        let cut = key == "x" && (m.platform || m.control) && !m.alt && !m.shift;
        let plain = !m.alt && !m.control && !m.platform;
        if plain
            && m.shift
            && matches!(key, "down" | "up")
            && let Some(target) = doc.list_margin(&input.value(), input.cursor(), key == "down")
        {
            self.reader.update(cx, |r, cx| r.select_to(target, cx));
            return true;
        }
        if plain
            && key == "tab"
            && doc.blocks.cell(selected.start).is_none()
            && doc.blocks.code_fence(selected.start).is_none()
            && (doc.blocks.list_item(selected.start).is_some() || !selected.is_empty())
            && let Some(change) = doc.batch_list(&input.value(), selected.clone(), None, m.shift)
        {
            self.apply_list_change(change, w, cx);
            return true;
        }
        let edit = if !doc.ordered_lists.is_empty()
            && (cut || matches!(key, "delete" | "backspace"))
            && (!selected.is_empty() || (m.platform && !cut))
        {
            let raw = input.value();
            let range = if !selected.is_empty() {
                selected.clone()
            } else if key == "backspace" {
                raw[..input.cursor()]
                    .rfind('\n')
                    .map_or(doc.prefix, |i| i + 1)..input.cursor()
            } else {
                let at = input.cursor();
                at..raw[at..].find(['\n', '\r']).map_or(raw.len(), |i| at + i)
            };
            doc.ordered_delete(&raw, range)
        } else if plain && selected.is_empty() && matches!(key, "enter" | "tab" | "backspace") {
            doc.list_edit(&input.value(), input.cursor(), key, m.shift)
        } else {
            None
        };
        if let Some(edit) = edit {
            if cut {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    input.value()[selected].to_owned(),
                ));
            }
            self.replace_markdown_text(edit.range, &edit.insert, w, cx);
            self.reader.update(cx, |r, cx| {
                if r.cursor() != edit.cursor {
                    r.set_cursor_position(reading::cursor(&r.value(), edit.cursor), w, cx);
                }
            });
            return true;
        }
        if m.alt
            || m.control
            || m.platform
            || (m.shift && !matches!(key, "enter" | "tab"))
            || !matches!(
                key,
                "left" | "right" | "delete" | "backspace" | "enter" | "tab"
            )
        {
            return false;
        }
        let Some(doc) = self.editable_block(cx) else {
            return false;
        };
        let caret = self.reader.read(cx).cursor();
        let Some(mut cell) = doc.table_at(caret) else {
            return false;
        };
        let Some(span) = doc.blocks.cell_span(cell) else {
            return key == "enter";
        };
        let selected = self.source_selection(w, cx);
        if !selected.is_empty() && (selected.start < span.start || selected.end > span.end) {
            return false;
        }
        let move_to = |target: usize, cx: &mut Context<Self>, w: &mut Window| {
            self.reader.update(cx, |r, cx| {
                r.set_cursor_position(reading::cursor(&r.value(), target), w, cx)
            });
            true
        };
        if key == "tab" {
            // A user typing the closing pipe is outside the final cell.
            // Keep plain source entry there, just like Enter below.
            if !(span.start..=span.end).contains(&caret) {
                return false;
            }
            if let Some(target) = doc.blocks.tab_target(caret, m.shift) {
                return move_to(target, cx, w);
            }
            if m.shift || cell.head.row + 1 != cell.grid.rows {
                return true;
            }
            // Append only the new row so a Tab never reformats existing
            // cells or their delimiter. One undo restores the original.
            let end = cell.grid.end;
            let text = self.reader.read(cx).value();
            let table = &text[cell.grid.start..end];
            let Some(indent) = table::Grid::continuation(table) else {
                return true;
            };
            let nl = if table.contains("\r\n") { "\r\n" } else { "\n" };
            let row = format!("{nl}{indent}|{}", "  |".repeat(cell.grid.cols));
            self.replace_markdown_text(end..end, &row, w, cx);
            return move_to(end + nl.len() + indent.len() + 2, cx, w);
        }
        let (range, insert) = if key == "enter" {
            if !m.shift {
                // Outside the final pipe, preserve raw GFM entry. One newline
                // continues the table, two start a paragraph beneath it.
                if caret == cell.grid.end && caret > span.end && selected.is_empty() {
                    return false;
                }
                if cell.head.row + 1 == cell.grid.rows {
                    self.run_block(Command::Edit(Edit::AddRow(true)), w, cx);
                    return true;
                }
                cell.head.row += 1;
                if let Some(next) = doc.blocks.cell_span(cell) {
                    return move_to(next.start, cx, w);
                }
                return true;
            }
            let at = caret.clamp(span.start, span.end);
            (
                if selected.is_empty() {
                    at..at
                } else {
                    selected
                },
                "<br>",
            )
        } else {
            if !selected.is_empty() {
                return false;
            }
            let left = matches!(key, "backspace" | "left");
            if matches!(key, "left" | "right")
                && let Some(at) = doc.blocks.alignment_step(caret, left)
            {
                return move_to(at, cx, w);
            }
            let Some(tag) = doc.blocks.adjacent_break(caret, left) else {
                return (key == "backspace" && caret == span.start)
                    || (key == "delete" && caret == span.end);
            };
            if matches!(key, "left" | "right") {
                return move_to(if left { tag.start } else { tag.end }, cx, w);
            }
            (tag, "")
        };
        self.replace_markdown_text(range, insert, w, cx);
        true
    }

    pub(super) fn paste_in_cell(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.editable_block(cx) else {
            return;
        };
        let selected = self.tools.controls.selection;
        let input = self.reader.read(cx);
        let Some(cell) = selected.or_else(|| doc.table_at(input.cursor())) else {
            return;
        };
        let range = self.source_selection(w, cx);
        if selected.is_none()
            && !doc
                .blocks
                .cell_span(cell)
                .is_some_and(|span| range.start >= span.start && range.end <= span.end)
        {
            return;
        }
        let Some(clip) = cx.read_from_clipboard() else {
            return;
        };
        let Some(value) = clip.text() else { return };
        let internal = clip
            .metadata()
            .is_some_and(|m| m == table::CLIPBOARD_FORMAT);
        if selected.is_some() || internal || value.contains('\t') {
            cx.stop_propagation();
            let text = self.reader.read(cx).value();
            let result = cell.paste(&value, internal, &doc.blocks, &text);
            match result {
                Ok((replacement, caret)) => {
                    self.tools.controls = Default::default();
                    let table = cell.grid.start..cell.grid.end;
                    if text[table.clone()] != replacement {
                        self.replace_markdown_text(table, &replacement, w, cx);
                    }
                    self.reader.update(cx, |r, cx| {
                        r.set_cursor_position(
                            reading::cursor(&r.value(), cell.grid.start + caret),
                            w,
                            cx,
                        );
                    });
                }
                Err(message) => self.status = message.into(),
            }
            cx.notify();
            return;
        }
        if value.contains(['\n', '\r', '|']) {
            self.replace_markdown_text(range, &table::cell_text(&value), w, cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn replace_markdown_text(
        &self,
        range: Range<usize>,
        insert: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reader.update(cx, |r, cx| {
            let src = r.text();
            let span = src.byte_to_utf16_idx(range.start)..src.byte_to_utf16_idx(range.end);
            r.start_undo_step();
            r.replace_text_in_range(Some(span), insert, w, cx);
            r.start_undo_step();
        });
    }

    fn apply_list_change(&mut self, change: lists::Change, w: &mut Window, cx: &mut Context<Self>) {
        self.tools.controls = Default::default();
        let lists::Change {
            range,
            insert,
            selection,
        } = change;
        if self.reader.read(cx).value()[range.clone()] != insert {
            self.replace_markdown_text(range, &insert, w, cx);
        }
        self.reader.update(cx, |r, cx| {
            r.set_cursor_position(reading::cursor(&r.value(), selection.start), w, cx);
            if !selection.is_empty() {
                r.select_to(selection.end, cx);
            }
        });
        cx.notify();
    }

    fn run_block(&mut self, command: Command, w: &mut Window, cx: &mut Context<Self>) {
        // Never use the temporary whole-table selection for a merge.
        if self.tools.controls.confirming_delete != matches!(command, Command::DeleteTable) {
            return;
        }
        if self.tools.controls.merged.is_some() {
            self.merged_command(command, w, cx);
            return;
        }
        let Some(doc) = self.editable_block(cx) else {
            return;
        };
        let input = self.reader.read(cx);
        let caret = input.cursor();
        let raw = input.value();
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        if let Command::Convert(kind @ (Format::Tasks | Format::Ordered | Format::Bullets)) =
            command
        {
            let selected = input.code_selection();
            if let Some(change) = doc.batch_list(&raw, selected.clone(), Some(kind), false) {
                if change.range.is_empty() && !selected.is_empty() {
                    self.status = tr("请在同一层列表内选择要转换的项目").into();
                    cx.notify();
                } else {
                    self.apply_list_change(change, w, cx);
                }
                return;
            }
            // Never fall through to physical-line conversion on malformed,
            // mixed or overflowing list markers.
            let block = doc.block_range(&raw, caret);
            if doc
                .blocks
                .items(block.start.saturating_sub(doc.prefix)..block.end)
                .next()
                .is_some()
            {
                self.status = tr("请在同一层列表内选择有效编号的项目").into();
                cx.notify();
                return;
            }
        }
        let selection = self
            .tools
            .controls
            .selection
            .or_else(|| doc.table_at(caret));
        let range = selection.map_or_else(
            || doc.block_range(&raw, caret),
            |s| s.grid.start..s.grid.end,
        );
        let Some(block) = raw.get(range.clone()) else {
            return;
        };
        let (replacement, relative) = match command {
            Command::Split => return,
            Command::Insert(kind) => {
                let edit = kind.edit(&raw, input.code_selection(), doc, nl);
                self.apply_inline_edit(edit, w, cx);
                return;
            }
            Command::Image => {
                self.choose_image(w, cx);
                return;
            }
            Command::SelectRow | Command::SelectColumn | Command::RequestDeleteTable => {
                let Some(mut sel) = selection else { return };
                let all = matches!(command, Command::RequestDeleteTable);
                if all || matches!(command, Command::SelectRow) {
                    sel.anchor.col = 0;
                    sel.head.col = sel.grid.cols - 1;
                }
                if all || matches!(command, Command::SelectColumn) {
                    sel.anchor.row = 0;
                    sel.head.row = sel.grid.rows - 1;
                }
                self.tools.controls.selection = Some(sel);
                self.tools.controls.confirming_delete = all;
                self.reader.update(cx, |r, cx| r.focus(w, cx));
                cx.notify();
                return;
            }
            Command::Edit(op) => {
                let Some(sel) = selection else { return };
                let Some(result) = sel.edit(op, &doc.blocks, &raw) else {
                    self.status = tr("表格过大或列数不一致，请在源码中检查").into();
                    cx.notify();
                    return;
                };
                result
            }
            Command::Duplicate | Command::Paragraph => {
                let next = if matches!(command, Command::Duplicate) {
                    block
                } else {
                    ""
                };
                let indent = selection
                    .and_then(|_| table::Grid::continuation(block))
                    .unwrap_or_default();
                let paragraph = if next.is_empty() { indent } else { "" };
                let out = format!("{block}{nl}{}{nl}{paragraph}{next}", indent.trim_end());
                let offset = out.len();
                (out, offset)
            }
            Command::Merge => {
                let Some(sel) = self.tools.controls.selection.filter(|s| s.anchor != s.head) else {
                    return;
                };
                match sel.merge(doc, &raw) {
                    Ok(result) => result,
                    Err(message) => {
                        self.warn_toast(message, cx);
                        return;
                    }
                }
            }
            Command::DeleteTable if self.tools.controls.selection.is_none() => return,
            Command::DeleteTable | Command::Delete => (String::new(), 0),
            Command::Convert(kind) => {
                let (mut out, mut relative) = kind.apply(block, nl);
                if matches!(kind, Format::Table) {
                    if out == block {
                        self.status = tr("表格过大或格式不完整，已保留原文").into();
                        cx.notify();
                        return;
                    }
                    // Keep neighboring prose out of the GFM header and body.
                    if raw[..range.start]
                        .lines()
                        .next_back()
                        .is_some_and(|s| !s.trim().is_empty())
                    {
                        out.insert_str(0, nl);
                        relative += nl.len();
                    }
                    if raw[range.end..]
                        .lines()
                        .nth(1)
                        .is_some_and(|s| !s.trim().is_empty())
                    {
                        out.push_str(nl);
                    }
                }
                (out, relative)
            }
        };
        self.tools.controls = Default::default();
        self.reader.update(cx, |r, cx| {
            if replacement != block {
                let (removed, insert) = if matches!(command, Command::Edit(Edit::AlignCells(_))) {
                    changed_ranges(block, &replacement)
                } else {
                    (0..block.len(), 0..replacement.len())
                };
                let span = r.text().byte_to_utf16_idx(range.start + removed.start)
                    ..r.text().byte_to_utf16_idx(range.start + removed.end);
                r.start_undo_step();
                r.replace_text_in_range(Some(span), &replacement[insert], w, cx);
                r.start_undo_step();
            }
            r.set_cursor_position(reading::cursor(&r.value(), range.start + relative), w, cx);
        });
        cx.notify();
    }
}

type TaskHit = (Bounds<Pixels>, usize);
type LinkHit = (Bounds<Pixels>, links::Destination);

// Measure the painted row, including wrapping and scroll offset, rather than
// estimating the position from the number of source newlines.
#[derive(Clone, Default)]
pub(super) struct Marker {
    merged: Rc<RefCell<Vec<merged::Hit>>>,
    pub(super) grid: Option<Rc<figures::grid::Ink>>,
    pub(super) columns: columns::Targets,
    caret: Rc<Cell<Option<(Pixels, usize)>>>,
    copies: Rc<RefCell<Vec<(usize, Pixels)>>>,
    tasks: Rc<RefCell<Vec<TaskHit>>>,
    links: Rc<RefCell<Vec<LinkHit>>>,
    images: Rc<RefCell<Vec<ImageHit>>>,
}

impl Marker {
    pub(super) fn for_document(s: &Workspace, doc: &Document, colors: &RenderStyle) -> Self {
        let grid = doc
            .figures
            .iter()
            .any(|f| f.merged_layout.is_some())
            .then(|| {
                Rc::new(figures::grid::Ink {
                    pictures: Default::default(),
                    paint: colors.paint,
                    mono: colors.mono.clone(),
                    base: s.markdown_base(),
                    defs: doc.grid_definitions.clone(),
                    editor: s.tools.controls.merged.as_ref().and_then(|ed| ed.overlay()),
                })
            });
        Self {
            grid,
            ..Self::default()
        }
    }

    pub(super) fn over_grid(&self, p: Point<Pixels>) -> bool {
        self.merged
            .borrow()
            .iter()
            .any(|hit| hit.bounds.contains(&p))
    }

    pub fn web_link(
        &self,
        mut area: Bounds<Pixels>,
        line: &ShapedLine,
        range: Range<usize>,
        url: &links::Destination,
    ) {
        let x = line.x_for_index(range.start);
        area.origin.x += x;
        area.size.width = line.x_for_index(range.end) - x;
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| f.web_link = Some(area));
        self.insert_link(area, url.clone());
    }
    pub(super) fn insert_link(&self, area: Bounds<Pixels>, target: links::Destination) {
        self.links.borrow_mut().push((area, target));
    }
    pub(super) fn disclosure_at(&self, position: Point<Pixels>) -> Option<links::Destination> {
        self.links.borrow().iter().find_map(|(b, target)| {
            (matches!(target, links::Destination::Disclosure(_)) && b.contains(&position))
                .then(|| target.clone())
        })
    }
    pub fn preview_click(
        &self,
        s: &mut Workspace,
        e: &ClickEvent,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let ClickEvent::Mouse(e) = e else { return };
        if e.down.button != MouseButton::Left
            || (e.up.position.x - e.down.position.x).abs() > px(3.)
            || (e.up.position.y - e.down.position.y).abs() > px(3.)
        {
            return;
        }
        if s.tools.split.is_none()
            && e.down.modifiers == Modifiers::default()
            && let Some(index) = self.task_at(e.down.position)
            && self.task_at(e.up.position) == Some(index)
        {
            s.toggle_task(index, w, cx);
        } else if let Some((_, url)) = self
            .links
            .borrow()
            .iter()
            .find(|(b, _)| b.contains(&e.up.position) && b.contains(&e.down.position))
        {
            s.follow_markdown(url, w, cx);
        } else if let Some(split) = &s.tools.split
            && split.pending.is_none()
            && !s.reader.read(cx).has_marked_text()
        {
            let offset = split
                .reader
                .read(cx)
                .index_for_mouse_position(e.up.position);
            s.split_position(offset, w, cx);
        }
    }
    pub fn observe(&self, start: usize, caret: usize, b: Bounds<Pixels>, line: &ShapedLine) {
        if (start..=start + line.len()).contains(&caret) {
            let y = b.center().y;
            self.caret.set(Some((y, caret)));
        }
    }
    pub fn task(&self, hit: TaskHit) {
        self.tasks.borrow_mut().push(hit);
    }
    pub fn task_at(&self, pos: Point<Pixels>) -> Option<usize> {
        self.tasks
            .borrow()
            .iter()
            .find(|(b, _)| b.contains(&pos))
            .map(|(_, i)| *i)
    }
    pub fn code(&self, start: usize, b: Bounds<Pixels>) {
        self.copies.borrow_mut().push((start, b.center().y));
    }

    pub fn finish(
        self,
        column: Option<usize>,
        cx: &Context<Workspace>,
    ) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        canvas(
            |area, w, _| w.insert_hitbox(area, HitboxBehavior::Normal),
            move |area, hitbox, w, cx| {
                Workspace::sync_preview_outline(&view, area, cx);
                self.place_merged(&view, area, &hitbox, w, cx);
                if let Some(drag) = view
                    .upgrade()
                    .as_ref()
                    .and_then(|v| v.read(cx).tools.controls.resize.clone())
                {
                    w.set_cursor_style(drag.cursor(), &hitbox);
                    drag.paint(&self, w, cx);
                } else if view.upgrade().is_some_and(|v| v.read(cx).tools.editing) {
                    self.draw_grip(&hitbox, w, cx);
                    self.sync_image(&view, area, w, cx);
                } else {
                    if self.hover(w.mouse_position()).is_some() {
                        w.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                    }
                    self.sync_image(&view, area, w, cx);
                }
                if self.disclosure_at(w.mouse_position()).is_some()
                    || self.task_at(w.mouse_position()).is_some()
                        && view
                            .upgrade()
                            .is_some_and(|v| v.read(cx).preview_tasks_enabled())
                    || (!view.upgrade().is_some_and(|v| v.read(cx).tools.editing)
                        || (w.modifiers().platform || w.modifiers().control)
                            && self.over_grid(w.mouse_position()))
                        && self
                            .links
                            .borrow()
                            .iter()
                            .any(|(b, _)| b.contains(&w.mouse_position()))
                {
                    w.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                }
                let reveal = column.and_then(|col| {
                    let workspace = view.upgrade()?;
                    self.columns
                        .focus_cell(col, workspace.read(cx).reader.read(cx), w, cx)
                });
                self.columns.feedback(&hitbox, w, cx);
                let mut copies = self.copies.take();
                copies.retain_mut(|(_, y)| {
                    if *y < area.top() || *y >= area.bottom() {
                        return false;
                    }
                    *y = (*y - area.top() - px(10.)).max(px(0.));
                    true
                });
                let marker = self
                    .caret
                    .take()
                    .filter(|(y, _)| *y >= area.top() && *y < area.bottom())
                    .map(|(y, caret)| ((y - area.top() - px(11.)).max(px(0.)), caret));
                if view.upgrade().is_some_and(|v| {
                    let controls = &v.read(cx).tools.controls;
                    controls.marker != marker || controls.copies != copies
                }) {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |s, cx| {
                            if s.tools.controls.marker != marker
                                || s.tools.controls.copies != copies
                            {
                                // Only follow a moved caret. A horizontal wheel
                                // gesture must be free to pan away from it.
                                if let Some((key, shift)) = reveal
                                    && marker.map(|m| m.1) != s.tools.controls.marker.map(|m| m.1)
                                {
                                    s.reveal_column(key, shift, cx);
                                }
                                // Enter must not delete a table after its card scrolled away.
                                if marker.is_none() && s.tools.controls.confirming_delete {
                                    s.tools.controls.cancel_table_action();
                                }
                                s.tools.controls.marker = marker;
                                s.tools.controls.copies = copies;
                                cx.notify();
                            }
                        });
                    });
                }
            },
        )
        .absolute()
        .inset_0()
    }
}
