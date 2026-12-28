//! Fold only the saved, read-only source. The input owns the visual row
//! mapping, so bookmarks, Git markers and navigation all keep source offsets.
use super::*;
use gpui_component::RopeExt;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Folding {
    pub blocks: BTreeMap<usize, usize>,
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
}

impl Drop for Folding {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Workspace {
    pub(super) fn refresh_folds(&mut self, cx: &mut Context<Self>) {
        self.folding = Folding::default();
        let Some(path) = self.selected.clone() else {
            return;
        };
        let input = self.reader.read(cx);
        // Bound extra syntax work and zero-height layout rows on large files.
        if self.page != Page::Code
            || self.rendered.is_some()
            || self.content.len() > 2 * 1024 * 1024
            || input.text().lines_len() > 20_000
            || !alula_code::supports_folding(&path)
        {
            return;
        }
        let text = self.content.clone();
        let key = self.session.key();
        let cancel = self.folding.cancel.clone();
        self.folding.task = Some(cx.spawn(async move |weak, cx| {
            let blocks = cx
                .background_executor()
                .spawn(async move {
                    alula_code::foldable_blocks(&path, &text, &cancel).unwrap_or_default()
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if s.session.accepts(&key) {
                    s.folding.blocks = blocks;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn toggle_fold(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(&end) = self.folding.blocks.get(&row) else {
            return;
        };
        let range = row + 1..end;
        self.reader.update(cx, |r, cx| {
            let mut folds = r.code_folds().to_vec();
            if let Some(i) = folds.iter().position(|f| *f == range) {
                folds.remove(i);
            } else {
                if range.contains(&(r.cursor_position().line as usize))
                    || !r.code_selection().is_empty()
                {
                    r.set_cursor_position(Position::new(row as u32, 0), w, cx);
                }
                folds.push(range);
            }
            r.set_code_folds(folds, cx);
        });
        cx.notify();
    }
}
