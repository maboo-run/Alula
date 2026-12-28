//! Typing invalidates the ranges, but keeps the document's baseline.
//! Recheck it before applying an undoable edit to the active buffer.
use super::*;
use alula_platform::i18n::tr;
mod marks;
mod preview;
use gpui_component::input::RopeExt;
use preview::Preview;

pub(super) fn marker_color(kind: alula_code::DiffKind) -> Option<Rgba> {
    use alula_code::DiffKind::*;
    match kind {
        Added => Some(rgb(0x35b779)),
        Modified => Some(rgb(0x428ee0)),
        Removed => Some(rgb(0xe25d59)),
        Equal => None,
    }
}

#[derive(Default)]
pub(super) struct Changes {
    original: Option<PathBuf>,
    new_file: bool,
    before: Option<SharedString>,
    current: SharedString,
    pub diff: alula_code::LineChanges,
    projection: std::cell::RefCell<Option<std::rc::Rc<marks::Projection>>>,
    preview: Option<Preview>,
    hover: Option<Preview>,
    // Byte offsets in the old half of the last sampled replacement.
    sampled_rows: Vec<usize>,
    load: Option<Task<()>>,
    compute: Option<Task<()>>,
    check: Option<Task<()>>,
}

impl Changes {
    pub fn selected(&self) -> Option<usize> {
        self.preview.as_ref().map(|p| p.index)
    }
}

impl Workspace {
    pub(super) fn refresh_gutter_changes(&mut self, cx: &mut Context<Self>) {
        self.source_changes = Changes::default();
        if !self.can_edit_source() {
            return;
        }
        let (Some(path), Some(root)) = (self.selected.as_ref(), self.root.clone()) else {
            return;
        };
        let Some((snapshot, change)) = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .changes
                .iter()
                .find(|c| c.path == *path)
                .map(|c| (snapshot, c))
        }) else {
            if self.tools.modified {
                self.update_gutter_changes(self.reader.read(cx).value(), false, cx);
            }
            return;
        };
        if change.untracked() || change.index == 'A' {
            self.source_changes.new_file = true;
            self.update_gutter_changes(self.reader.read(cx).value(), false, cx);
            return;
        }
        let base = responses::head(snapshot).unwrap_or("HEAD").to_owned();
        let original = change.original_path.as_ref().unwrap_or(path).clone();
        let key = self.session.key();
        let git = self.git_path();
        let cancel = self.file_cancel.clone();
        self.source_changes.load = Some(cx.spawn(async move |weak, cx| {
            let before = cx
                .background_executor()
                .spawn(async move {
                    let repo = Repository::open_with_options(root, Some(git), cancel).ok()?;
                    let bytes = repo.read_revision(&base, &original).ok()?;
                    let text = String::from_utf8(bytes).ok()?;
                    (!text.contains('\0')).then_some((original, text))
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if !s.session.accepts(&key) {
                    return;
                }
                s.source_changes.load = None;
                if let Some((original, text)) = before {
                    s.source_changes.original = Some(original);
                    s.source_changes.before = Some(text.into());
                }
                // Edits made while the blob was loading belong to this comparison.
                s.update_gutter_changes(s.reader.read(cx).value(), false, cx);
                cx.notify();
            });
        }));
    }

    pub(super) fn update_gutter_changes(
        &mut self,
        text: SharedString,
        typing: bool,
        cx: &mut Context<Self>,
    ) {
        self.close_source_change(cx);
        let state = &mut self.source_changes;
        state.compute = None;
        state.sampled_rows = Vec::new();
        state.diff = Default::default();
        state.projection.get_mut().take();
        state.current = SharedString::default();
        if state.load.is_some() || self.editing_conflict || self.picture.is_some() {
            return;
        }
        // New files are all green on disk. Once edited, show reversible
        // differences from that disk copy. Never offer to erase a new file.
        if state.new_file && !self.tools.modified {
            state.diff = alula_code::line_changes("", &text);
            state.current = text;
            return;
        }
        if state.original.is_none() && !self.tools.modified {
            return;
        }
        let old = state
            .before
            .get_or_insert_with(|| self.content.clone().into())
            .clone();
        if old == text {
            return;
        }
        let key = self.session.key();
        state.compute = Some(cx.spawn(async move |weak, cx| {
            // Small edits can refresh immediately. Coalesce rapid input in
            // larger files before sending the comparison to a worker.
            if typing && old.len().max(text.len()) > 64 * 1024 {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
            let (diff, text) = cx
                .background_executor()
                .spawn(async move { (alula_code::line_changes(&old, &text), text) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if s.session.accepts(&key) {
                    s.source_changes.diff = diff;
                    s.source_changes.current = text;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn close_source_change(&mut self, cx: &mut Context<Self>) {
        self.source_changes.check = None;
        self.clear_mark_hover(cx);
        if self.source_changes.preview.take().is_some() {
            cx.notify();
        }
    }

    fn marks_active(&self) -> bool {
        self.page == Page::Code
            && self.content_loaded
            && self.picture.is_none()
            && !self.editing_conflict
            && self.dialog == Dialog::None
            && self.overlay == Overlay::None
            && self.tools.menu.is_none()
            && !self.reading.picker_open()
            && self.lookup.review.is_none()
            && !self.terminal_maximized
    }

    fn changes_visible(&self) -> bool {
        self.marks_active() && self.rendered.is_none()
    }

    pub(super) fn show_source_change(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.changes_visible()
            && let Some(i) = self.source_changes.diff.block_at(row)
        {
            self.clear_mark_hover(cx);
            self.clear_symbol_hover(cx);
            self.source_changes.check = None;
            self.source_changes.preview = Some(Preview::new(&self.source_changes, i, row));
            cx.notify();
        }
    }

    pub(super) fn move_source_change(
        &mut self,
        next: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = &self.source_changes.diff.blocks;
        let count = blocks.len();
        if count == 0 || !self.changes_visible() {
            return;
        }
        let index = if let Some(i) = self.source_changes.selected() {
            if next {
                (i + 1) % count
            } else {
                (i + count - 1) % count
            }
        } else {
            let row = self.reader.read(cx).cursor_position().line as usize;
            if next {
                blocks.partition_point(|b| b.rows.start <= row) % count
            } else {
                (blocks.partition_point(|b| b.rows.end <= row) + count - 1) % count
            }
        };
        let row = blocks[index].rows.start;
        self.jump_to_change(row, w, cx);
        self.show_source_change(row, cx);
    }

    fn jump_to_change(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        let from = self.reader.read(cx).cursor();
        self.reveal_reader_position(Position::new(row as u32, 0), w, cx);
        self.record_reader_move(false, from, cx);
    }

    fn can_restore_change(&self) -> bool {
        self.changes_visible()
            && self.can_edit_source()
            && !self.busy
            && !self.tools.saving
            && !self.tools.save_prompt
            && !self.tools.disk.has_notice()
            && (!self.source_changes.new_file || self.tools.modified)
    }

    fn restore_source_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_restore_change() || self.source_changes.check.is_some() {
            return;
        }
        let (Some(root), Some(path), Some(index)) = (
            self.root.clone(),
            self.selected.clone(),
            self.source_changes.selected(),
        ) else {
            return;
        };
        let key = self.session.key();
        let limit = self.reader_file_limit();
        let original = self.source_changes.original.clone();
        let before = self.source_changes.before.clone();
        let git = self.git_path();
        let cancel = self.file_cancel.clone();
        // A change made by another tool can precede the regular filesystem
        // poll. Validate the preview before turning it into a local undo step.
        self.source_changes.check = Some(cx.spawn_in(w, async move |weak, cx| {
            let (disk, matches_head) = cx
                .background_executor()
                .spawn(async move {
                    let disk = disk::read(&root, &path, limit);
                    let matches = original.is_none_or(|original| {
                        Repository::open_with_options(root, Some(git), cancel)
                            .and_then(|repo| repo.read_revision("HEAD", &original))
                            .is_ok_and(|bytes| before.is_some_and(|old| bytes == old.as_bytes()))
                    });
                    (disk, matches)
                })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                if !s.session.accepts(&key) || s.source_changes.selected() != Some(index) {
                    return;
                }
                s.close_source_change(cx);
                if !s.can_restore_change() || s.reader.read(cx).value() != s.source_changes.current
                {
                    return;
                }
                if disk.as_deref().ok() != Some(s.content.as_str()) {
                    if s.tools.editing {
                        s.show_disk_notice(disk, cx);
                    } else if let Some(path) = s.selected.clone() {
                        s.select_file(path, cx);
                    }
                    s.status = tr("磁盘文件已变化，请重新查看改动").into();
                    return;
                }
                if !matches_head {
                    s.status = tr("HEAD 已变化或无法读取，请刷新后再回滚").into();
                    s.read_snapshot(true, cx);
                    return;
                }
                if !s.tools.editing {
                    s.toggle_lock(w, cx);
                }
                let block = &s.source_changes.diff.blocks[index];
                let Some(before) = &s.source_changes.before else {
                    return;
                };
                let replacement = &before[block.old.clone()];
                s.reader.update(cx, |r, cx| {
                    let text = r.text();
                    let range = text.byte_to_utf16_idx(block.new.start)
                        ..text.byte_to_utf16_idx(block.new.end);
                    r.apply_document_edit(range, replacement, w, cx);
                    r.set_cursor_position(Position::new(block.rows.start as u32, 0), w, cx);
                });
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static MARK_WORK: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
    pub(super) static PAINTED_CHANGE_MARKS: std::cell::RefCell<Vec<(alula_code::DiffKind, Bounds<Pixels>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
