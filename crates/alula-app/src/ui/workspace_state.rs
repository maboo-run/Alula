use super::*;
use alula_platform::i18n::tr;
use alula_platform::{SavedProject, SavedView};
use std::collections::HashSet;

impl Workspace {
    // Save on project switches and orderly exits. A parked project's
    // checkpoint is immutable until it becomes active again.
    pub(super) fn checkpoint(&mut self, cx: &App) {
        self.remember_position(cx);
        if !self.settings.restore_reading {
            return;
        }
        let Some(root) = self
            .root
            .as_ref()
            .filter(|p| self.project_ready() && p.to_str().is_some())
        else {
            return;
        };
        let selected = self.session.current();
        let tabs = self.reading.tabs.saved(selected.as_deref());
        let active = selected.filter(|p| tabs.iter().any(|t| &t.path == p));
        let page = if self.page == Page::Settings {
            self.settings_return_page
        } else {
            self.page
        };
        self.settings.active_project = Some(root.clone());
        let project = SavedProject {
            pinned: self.pinned_projects.contains(root),
            view: match page {
                Page::Changes | Page::Stashes => SavedView::Changes,
                Page::History => SavedView::History,
                Page::Compare => SavedView::Compare,
                _ => SavedView::Files,
            },
            bookmarks: self.reading.bookmarks,
            expanded_reader: self.reading_expanded,
            change: self.selected.clone().filter(|p| {
                page == Page::Changes && crate::tabs::local_path(p) && p.to_str().is_some()
            }),
            staged: self.staged,
            history_commit: self
                .selected_commit
                .clone()
                .filter(|_| page == Page::History),
            compare_base: self.comparison.base.clone(),
            compare_reversed: self.comparison.reversed,
            root: root.clone(),
            active,
            tabs,
            expanded: self
                .expanded
                .iter()
                .filter(|p| p.to_str().is_some())
                .take(1024)
                .cloned()
                .collect(),
            filter: self.filter.read(cx).value().to_string(),
        };
        self.settings
            .workspace
            .retain(|p| &p.root != root && self.projects.contains(&p.root));
        self.settings.workspace.push(project);
        self.settings
            .workspace
            .sort_by_key(|p| self.projects.iter().position(|r| r == &p.root));
        if self.settings.workspace.len() > 30 {
            self.settings
                .workspace
                .retain(|p| &p.root == root || self.settings.recent_projects.contains(&p.root));
        }
        self.save_settings();
    }

    pub(super) fn resume_reading(
        &mut self,
        root: &Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PathBuf> {
        if !self.settings.restore_reading {
            return None;
        }
        let saved = self
            .settings
            .workspace
            .iter()
            .find(|saved| saved.root == root)?;
        let files: HashSet<&Path> = self.files.iter().map(PathBuf::as_path).collect();
        let tabs = crate::tabs::Tabs::restore(saved.tabs.clone(), &files);
        self.expanded.extend(
            saved
                .expanded
                .iter()
                .filter(|p| crate::tabs::local_path(p))
                .take(1024)
                .cloned(),
        );
        let active = saved
            .active
            .clone()
            .filter(|path| tabs.paths().contains(path))
            .or_else(|| tabs.paths().first().cloned());
        self.reading.tabs = tabs;
        self.reading.bookmarks = saved.bookmarks;
        self.reading_expanded =
            saved.expanded_reader && active.is_some() && saved.view == SavedView::Files;
        self.page = match saved.view {
            _ if self.plain_folder => Page::Code,
            SavedView::Files => Page::Code,
            SavedView::Changes => Page::Changes,
            SavedView::History => Page::History,
            SavedView::Compare => Page::Compare,
        };
        self.primary_page = self.page;
        let filter = saved.filter.clone();
        self.filter
            .update(cx, |input, cx| input.set_value(filter, w, cx));
        if self.has_compare_base(&saved.compare_base) {
            self.comparison.base = saved.compare_base.clone();
            self.comparison.reversed = saved.compare_reversed;
        }
        if self.page == Page::Code {
            return active;
        }
        if let Some(path) = active {
            self.session.jump(path, None);
        }
        match self.page {
            Page::Changes => {
                self.staged = saved.staged;
                self.selected = saved.change.clone().filter(|p| crate::tabs::local_path(p));
                if self.settings.history_open {
                    self.open_drawer(false, true, cx);
                }
                self.select_change(cx);
            }
            Page::History => {
                let commit = saved.history_commit.clone();
                self.load_history(false, cx);
                self.drawers.saved_commit = commit;
            }
            Page::Compare => {
                self.load_changed_files(cx);
            }
            _ => {}
        }
        None
    }

    pub(super) fn close_project(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.root.as_deref() == Some(path);
        if active && (self.busy || self.has_any_edits(cx)) {
            self.warn_switch(tr("关闭项目"), cx);
            return;
        }
        self.projects.retain(|p| p != path);
        self.pinned_projects.remove(path);
        self.settings.workspace.retain(|p| p.root != path);
        if self.settings.active_project.as_deref() == Some(path) {
            self.settings.active_project = None;
        }
        self.parked.remove(path);
        self.release_memory_at = Some(cx.background_executor().now() + Duration::from_secs(5));
        if active {
            self.hide_changelog(true, window, cx);
            // Closing the underlying project replaces its page and settings return target.
            if self.ssh_settings.is_some() {
                self.leave_settings(window, cx);
            }
            // Do not park a project that was explicitly closed.
            self.snapshot = None;
            self.review_repo = None;
            self.plain_folder = false;
            self.root = None;
            self.reading.invalidate();
            self.reading = Default::default();
            self.expanded.clear();
            self.terminal = Default::default();
            if let Some(next) = self.projects.last().cloned() {
                self.load_project(next, false, Some(window), cx);
            } else {
                #[cfg(target_os = "macos")]
                window.set_window_title("Alula");
                self.stop_automatic_refresh();
                self.server = None;
                self.recent_search = None;
                search::replace_input(&self.query, "", window, cx);
                search::replace_input(&self.search_scope, "", window, cx);
                self.search_regex = false;
                self.file_cancel.cancel();
                self.clear_index();
                self.repo_generation += 1;
                self.session.switch_repository();
                self.comparison = Default::default();
                self.selected = None;
                self.unload_document();
                self.files = Arc::default();
                self.tree_info = Default::default();
                self.tree = Arc::default();
                self.clear_search();

                self.page = Page::Code;
                self.primary_page = Page::Code;
                self.reading_expanded = false;
                self.file_find_visible = false;
                self.editing_conflict = false;
                self.merge = None;
                self.saved_merges.clear();
                self.filter.update(cx, |i, cx| i.set_value("", window, cx));
                self.status = tr("打开项目，继续阅读").into();
            }
        }
        self.save_settings();
        cx.notify();
    }
}
