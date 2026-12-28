//! A merge owns its own three inputs and undo history, independent of the
//! normal source tab for the same path. Never rebuild them on tab switches.
use super::*;
use alula_platform::tf;

pub(in crate::ui) struct Parked {
    pub(in crate::ui) path: PathBuf,
    draft: MergeDraft,
    page: Page,
    staged: bool,
    find: bool,
    content: String,
    original: String,
    offsets: [Point<Pixels>; 3],
}

impl Workspace {
    // Called only after the source load succeeded and its request is current.
    pub(in crate::ui) fn park_merge(&mut self, cx: &App) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        let Some(mut draft) = self.merge.take() else {
            return false;
        };
        draft.authors.request = None;
        draft.scroll.set(None);
        let offsets =
            [&self.source_left, &self.editor, &self.source_right].map(|i| i.read(cx).code_scroll());
        self.parked_merge = Some(Parked {
            path,
            draft,
            offsets,
            page: self.page,
            staged: self.staged,
            find: std::mem::take(&mut self.file_find_visible),
            content: std::mem::take(&mut self.content),
            original: std::mem::take(&mut self.original),
        });
        self.editing_conflict = false;
        true
    }

    pub(in crate::ui) fn resume_merge(&mut self, cx: &mut Context<Self>) {
        if self.parked_merge.is_none() || self.busy || !self.park_source(cx) {
            return;
        }
        self.remember_position(cx);
        let tab = self.parked_merge.take().unwrap();
        self.file_cancel.cancel();
        self.file_cancel = CancellationToken::default();
        self.reading.invalidate();
        self.session.request(tab.path.clone());
        self.prepare_document();
        self.page = tab.page;
        self.primary_page = tab.page;
        self.selected = Some(tab.path);
        self.staged = tab.staged;
        self.file_find_visible = tab.find;
        self.content = tab.content;
        self.original = tab.original;
        self.content_loaded = true;
        self.editing_conflict = true;
        self.merge = Some(tab.draft);
        self.status = tf!("{} 行", "Lines: {}", self.content.lines().count());
        for (input, offset) in [&self.source_left, &self.editor, &self.source_right]
            .into_iter()
            .zip(tab.offsets)
        {
            input.update(cx, |state, cx| state.sync_code_scroll(offset, cx));
        }
        self.poll_merge_authors();
        cx.notify();
    }
}
