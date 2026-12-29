//! Git reading state is owned by the same canonical project as its source tabs.
//! Never retain jobs or write requests across project changes.
use super::*;

pub(super) struct GitView {
    page: Page,
    origin: Page,
    expanded: bool,
    staged: bool,
    unified: bool,
    wrap: bool,
    timeline: timeline::Timeline,
    history: Vec<Commit>,
    more: bool,
    commit: Option<String>,
    stash: Option<String>,
    pub comparison: comparison::State,
    changes: Option<(PathBuf, FileContent, [String; 2])>,
    scroll: UniformListScrollHandle,
    pub log: String,
}

impl Workspace {
    pub(super) fn park_git_view(&mut self, cx: &App) -> Box<GitView> {
        let page = if self.page == Page::Settings {
            self.settings_return_page
        } else {
            self.page
        };
        self.timeline.containing = None;
        self.timeline.picker = None;
        let mut changes = None;
        match page {
            Page::History => self.remember_history(),
            Page::Compare => self.remember_comparison(),
            Page::Changes if !self.editing_conflict => {
                self.drawers.changes_path = self.selected.clone();
                if self.content_loaded
                    && self.small_review()
                    && let Some(path) = self.selected.clone()
                    && matches!(
                        self.display.target,
                        Some(DiffTarget::Staged | DiffTarget::Working)
                    )
                {
                    self.remember_working_diff();
                    changes = Some((
                        path,
                        self.take_diff_file(),
                        std::mem::take(&mut self.comparison.authors),
                    ));
                }
            }
            _ => {}
        }
        let mut comparison = std::mem::take(&mut self.comparison);
        comparison.loading = false;
        comparison.tree = Arc::default();
        Box::new(GitView {
            page,
            origin: self.return_page,
            expanded: self.reading_expanded,
            staged: self.staged,
            unified: self.unified,
            wrap: self.soft_wrap,
            timeline: std::mem::take(&mut self.timeline),
            history: std::mem::take(&mut self.history),
            more: self.history_more,
            commit: self.selected_commit.take(),
            stash: self.selected_stash.take(),
            comparison,
            changes,
            scroll: std::mem::take(&mut self.review_scroll),
            log: self.log_query.read(cx).value().to_string(),
        })
    }

    pub(super) fn restore_git_view(
        &mut self,
        view: GitView,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.return_page = view.origin;
        self.staged = view.staged;
        self.unified = view.unified;
        self.soft_wrap = view.wrap;
        self.timeline = view.timeline;
        self.history = view.history;
        self.history_more = view.more;
        self.selected_commit = view.commit;
        self.selected_stash = view.stash;
        self.comparison = view.comparison;
        self.review_scroll = view.scroll;
        if !matches!(
            view.page,
            Page::Changes | Page::History | Page::Compare | Page::Stashes
        ) {
            return false;
        }
        // A different project may have closed the shared stash drawer.
        self.page = match view.page {
            Page::Stashes if !self.settings.stash_open => Page::Changes,
            page => page,
        };
        self.primary_page = self.page;
        self.reading_expanded = view.expanded;
        match self.page {
            Page::Stashes => {
                self.resume_stash(cx);
                if self.drawers.browsing && self.timeline.scope.is_none() {
                    self.load_history(false, cx);
                }
            }
            Page::History => {
                if self.drawers.resume.is_none()
                    && self.timeline.scope.is_some()
                    && self.selected_commit.is_some()
                {
                    // The file listing may still have been in flight.
                    self.load_changed_files(cx);
                } else {
                    self.enter_history(Some(w), cx);
                }
            }
            Page::Compare => {
                if !self.has_compare_base(&self.comparison.base) || !self.resume_ready_review(w, cx)
                {
                    self.load_changed_files(cx);
                }
            }
            Page::Changes => {
                self.selected = self.drawers.changes_path.take();
                if self.sidebar_review.verifying
                    && let Some((path, file, authors)) = view.changes
                {
                    self.show_cached_diff(path, file, authors, w, cx);
                } else {
                    self.select_change(cx);
                }
                if self.drawers.browsing && self.timeline.scope.is_none() {
                    self.load_history(false, cx);
                }
            }
            _ => unreachable!(),
        }
        true
    }
}
