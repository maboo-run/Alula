//! One debounced job per visible source. Dropping the job interrupts git blame.
use super::*;
use alula_core::BlameLine;

pub(super) struct Attribution {
    key: RequestKey,
    row: usize,
    start: Option<Instant>,
    cancel: CancellationToken,
    record: Option<BlameLine>,
}

impl Drop for Attribution {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Workspace {
    fn current_line(&self, cx: &App) -> Option<usize> {
        if self.plain_folder
            || self.rendered.is_some()
            || self.picture.is_some()
            || self.settings.hide_line_author
            || self.tools.modified
            || self.page != Page::Code
            || !self.content_loaded
            || self.editing_conflict
            || self.content.is_empty()
            || self.content.len() > 2 * 1024 * 1024
            || self.selected.as_ref()?.is_absolute()
        {
            return None;
        }
        Some(self.reader.read(cx).cursor_position().line as usize + 1)
    }

    pub(super) fn poll_attribution(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self
            .current_line(cx)
            .filter(|_| !self.tools.blame_enabled && self.annotations.is_none())
        else {
            self.attribution = None;
            return;
        };
        if self
            .attribution
            .as_ref()
            .is_none_or(|a| a.row != row || !self.session.accepts(&a.key))
        {
            let key = self.session.key();
            let tracked = !self.snapshot.as_ref().is_some_and(|snap| {
                snap.changes.iter().any(|c| {
                    Some(&c.path) == key.path.as_ref() && (c.untracked() || c.conflicted())
                })
            });
            self.attribution = Some(Attribution {
                key,
                row,
                start: tracked.then(Instant::now),
                cancel: CancellationToken::default(),
                record: None,
            });
            cx.notify();
            return;
        }
        let Some(job) = &mut self.attribution else {
            return;
        };
        if !job
            .start
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(260))
        {
            return;
        }
        job.start = None;
        let (Some(root), Some(path)) = (self.root.clone(), job.key.path.clone()) else {
            return;
        };
        let key = job.key.clone();
        let token = job.cancel.clone();
        let reader = self.review_reader(&root);
        let wake = self.diff_ready.clone();
        let tx = self.sender.clone();
        let displayed = self.content.clone();
        std::thread::spawn(move || {
            if let Ok(line) =
                reader(token).and_then(|repo| repo.blame_line(&path, displayed.as_bytes(), row))
            {
                let _ = tx.send(Response::Attribution(key, line));
                let _ = wake.try_send(());
            }
        });
    }

    pub(super) fn accept_attribution(&mut self, key: RequestKey, record: BlameLine, cx: &App) {
        if self.session.accepts(&key)
            && self.current_line(cx) == Some(record.line)
            && let Some(job) = &mut self.attribution
            && job.key == key
            && job.row == record.line
        {
            job.record = Some(record);
        }
    }

    pub(super) fn shown_attribution(&self, cx: &App) -> Option<BlameLine> {
        let row = self.current_line(cx)?;
        if let Some(records) = &self.annotations {
            return records.rows.line(row - 1);
        }
        let job = self.attribution.as_ref()?;
        if row != job.row || !self.session.accepts(&job.key) {
            return None;
        }
        job.record.clone()
    }

    pub(super) fn jump_to_commit(
        &mut self,
        mut record: BlameLine,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if record.uncommitted || self.unsaved_edits(cx) {
            return;
        }
        if record.original_path.is_none() {
            record.original_path = self.selected.clone();
        }
        self.timeline.query.clear();
        self.log_query.update(cx, |i, cx| i.set_value("", w, cx));
        self.history_anchor = Some(record);
        self.review_filter
            .update(cx, |i, cx| i.set_value("", w, cx));
        if self.page == Page::History {
            self.load_history(false, cx);
        } else {
            self.nav(Page::History, cx)
        }
    }

    pub(super) fn history_path(&self) -> Option<PathBuf> {
        if self.page == Page::History && self.history_anchor.is_none() {
            let (path, _) = self.timeline.source_filter()?;
            return self
                .compared_files
                .iter()
                .find(|p| p.as_path() == Path::new(path))
                .cloned();
        }
        let anchor = self.history_anchor.as_ref()?;
        if self.page != Page::History || self.selected_commit.as_ref() != Some(&anchor.id) {
            return None;
        }
        anchor
            .original_path
            .clone()
            .or_else(|| self.session.current())
            .filter(|p| self.compared_files.contains(p))
    }

    pub(super) fn focus_history_line(&mut self) {
        if let Some(anchor) = &self.history_anchor
            && let Some(path) = self.history_path()
            && self.selected.as_ref() == Some(&path)
            && let Some(row) = self.rows.iter().position(|r| {
                r.new
                    .as_ref()
                    .is_some_and(|l| l.number == anchor.original_line)
            })
        {
            self.change_index = self
                .review
                .starts
                .partition_point(|&i| i <= row)
                .saturating_sub(1);
            self.diff_scroll.scroll_to_item_strict(
                self.display.visual(row).saturating_sub(3),
                ScrollStrategy::Top,
            );
            self.motion.locate(Some(row));
        }
    }
}
