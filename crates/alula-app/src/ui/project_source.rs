//! Retain just the visible text document of each open project. Keeping the
//! input also keeps its shaped lines, folds, selection and fractional scroll.
use super::*;
use alula_platform::i18n::tr;

pub(super) struct SourceView {
    reader: Entity<InputState>,
    text: String,
    rendered: Option<media::Rendered>,
    format: media::Format,
    viewport: viewport::Viewport,
    expanded: bool,
    wrapped: bool,
    blocks: std::collections::BTreeMap<usize, usize>,
}

impl Workspace {
    pub(super) fn new_reader(window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("rust")
                .line_number(false)
                .soft_wrap(false)
        })
    }

    pub(super) fn watch_reader(
        reader: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        [
            cx.subscribe_in(reader, window, |s, r, e: &InputEvent, w, cx| {
                if matches!(e, InputEvent::Change) {
                    s.words = Default::default();
                }
                if matches!(e, InputEvent::Change) && s.file_find_visible {
                    s.matches.invalidate();
                    cx.notify();
                }
                if s.tools.editing && matches!(e, InputEvent::Change) {
                    s.assistance_changed(cx);
                    s.tools.controls.on_input();
                    let text = r.read(cx).value();
                    s.invalidate_live(&text, cx);
                    let was_modified = s.tools.modified;
                    s.tools.modified = text.as_ref() != s.content;
                    s.update_gutter_changes(text, !s.tools.restoring_draft, cx);
                    if s.tools.blame_enabled && was_modified != s.tools.modified {
                        if s.tools.modified {
                            s.tools.blame_seq += 1;
                            s.hide_annotations(w, cx);
                        } else {
                            s.refresh_blame(cx);
                        }
                    }
                    // Restoring a parked draft also emits Change. Only typing arms a new write.
                    let restored = std::mem::take(&mut s.tools.restoring_draft);
                    if !restored {
                        s.refresh_code_tokens(true, cx);
                    }
                    s.tools.last_edit = (!restored
                        && s.tools.modified
                        && !s.tools.disk.has_notice()
                        && s.settings.auto_save_seconds > 0)
                        .then(Instant::now);
                    s.reading.invalidate();
                    s.status.clear();
                    s.refresh_outline();
                    cx.notify();
                }
            }),
            cx.observe(reader, |s, r, cx| {
                let caret = r.read(cx).cursor();
                if caret != s.caret
                    || s.words
                        .selection
                        .as_ref()
                        .is_some_and(|range| *range != r.read(cx).code_selection())
                {
                    s.caret = caret;
                    if s.page == Page::Code && s.settings.outline_open {
                        s.drawers
                            .cursor_moved(r.read(cx).cursor_position().line as usize);
                    }
                    cx.notify();
                }
            }),
        ]
    }

    pub(super) fn has_source_view(&self) -> bool {
        self.page == Page::Code
            || (self.page == Page::Settings && self.settings_return_page == Page::Code)
    }

    pub(super) fn park_source_view(&mut self) -> Option<Box<SourceView>> {
        if !self.has_source_view()
            || !self.content_loaded
            || self.tools.modified
            || self.tools.saving
            || self.editing_conflict
            || self.picture.is_some()
            || self.session.current() != self.selected
        {
            return None;
        }
        let source = self.reading.sources.get(self.selected.as_ref()?)?;
        if Some(source.project_root()) != self.root.as_deref() {
            return None;
        }
        self.reader_events = None;
        Some(Box::new(SourceView {
            reader: self.reader.clone(),
            text: std::mem::take(&mut self.content),
            rendered: self
                .rendered
                .take()
                .or_else(|| self.tools.split.take()?.previous),
            format: media::Format::from(&self.settings),
            viewport: std::mem::take(&mut self.viewport),
            expanded: self.reading_expanded,
            wrapped: self.soft_wrap,
            blocks: std::mem::take(&mut self.folding.blocks),
        }))
    }

    pub(super) fn restore_source_view(
        &mut self,
        source_view: Option<Box<SourceView>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = source_view else {
            if self.reader_events.is_none() {
                self.reader = Self::new_reader(w, cx);
                self.reader_events = Some(Self::watch_reader(&self.reader, w, cx));
            }
            return false;
        };
        self.reader = view.reader;
        self.reader_events = Some(Self::watch_reader(&self.reader, w, cx));
        let Some(path) = self.session.current() else {
            return false;
        };
        let Some(source) = self.reading.sources.get(&path).cloned() else {
            return false;
        };
        if Some(source.project_root()) != self.root.as_deref()
            || view.text.len() > self.reader_file_limit()
        {
            return false;
        }
        self.file_cancel = CancellationToken::default();
        self.session.request(path.clone());
        self.selected = Some(path);
        self.reading.tab_mode = TabOpen::Restore;
        self.content = view.text;
        self.content_loaded = true;
        self.rendered = view.rendered;
        if self.rendered.is_some() && view.format != media::Format::from(&self.settings) {
            self.reformat_markdown(cx);
        }
        self.viewport = view.viewport;
        self.reading_expanded = view.expanded;
        self.soft_wrap = view.wrapped;
        self.status = if source.git_path().is_some() {
            String::new()
        } else {
            tr("只读依赖").into()
        };
        self.caret = self.reader.read(cx).cursor();
        self.folding.blocks = view.blocks;
        if self.folding.blocks.is_empty() {
            self.refresh_folds(cx);
        }
        self.drawers
            .frame(false, self.settings.outline_open, true, w);
        self.schedule_preload(cx);
        if self.drawers.outline.is_empty() {
            self.refresh_outline();
        } else {
            self.refresh_go_markers();
        }
        self.refresh_gutter_changes(cx);
        self.refresh_code_tokens(false, cx);
        self.restore_source_blame(cx);
        self.check_restored_source(source, w, cx);
        true
    }
}
