use super::*;
use alula_platform::i18n::tr;
use gpui_component::menu::ContextMenuExt;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Overlay {
    None,
    QuickOpen,
    Search,
    Branches,
    Compare,
    Projects,
    Worktrees,
    SourceReview,
    Containing,
    Transfer,
}

#[derive(Default)]
pub(super) struct Project {
    snapshot: Option<Snapshot>,
    review_repo: Option<Repository>,
    sidebar: git_sidebar::Review,
    files: Arc<Vec<PathBuf>>,
    folders: Arc<BTreeSet<PathBuf>>,
    tree: Arc<Vec<TreeEntry>>,
    tree_settings: (bool, bool, bool),
    filter_cursor: Option<usize>,
    tabs_scroll: ScrollHandle,
    drawers: drawers::Drawers,
    source: Option<Box<project_source::SourceView>>,
    review: Option<Box<project_review::GitView>>,
    session: Session,
    reading: reading::Reading,
    expanded: BTreeSet<PathBuf>,
    drafts: HashMap<PathBuf, merge::MergeDraft>,
    pub terminal: motion::Terminals,
    query: String,
    search_scope: String,
    search_regex: bool,
    recent_search: Option<search::RecentSearch>,
    message: String,
}
impl Project {
    pub(super) fn expire_search(&mut self, now: Instant, lifetime: Duration, clear_query: bool) {
        if let Some(closed) = self.reading.search_closed_at
            && now.saturating_duration_since(closed) >= lifetime
        {
            self.recent_search = None;
            if clear_query {
                self.reading.search_closed_at = None;
                self.query = String::new();
            }
        }
    }
}

pub(super) fn compact(name: &str) -> String {
    if name.chars().count() <= 30 {
        return name.into();
    }
    let tail = name.chars().rev().take(13).collect::<String>();
    format!(
        "{}…{}",
        name.chars().take(15).collect::<String>(),
        tail.chars().rev().collect::<String>()
    )
}
impl Workspace {
    fn tree_settings(&self) -> (bool, bool, bool) {
        let p = &self.settings;
        (p.compact_folders, p.compact_deep_folders, p.tree_modified)
    }

    pub(super) fn clear_navigation_caches(&mut self) {
        self.reading.jumps.clear();
        for project in self.parked.values_mut() {
            project.reading.jumps.clear();
        }
    }

    pub(super) fn park_project(&mut self, cx: &App) {
        self.reading.jumps.stop_refresh();
        self.reading.route = None;
        self.checkpoint(cx);
        self.dismiss_search(cx);
        // The next file find rebuilds offsets against the new document.
        self.matches = Default::default();
        self.reading.invalidate();
        if let Some(root) = self.root.clone()
            && self.project_ready()
        {
            self.session.invalidate();
            let source = self.park_source_view();
            let review = self.snapshot.is_some().then(|| self.park_git_view(cx));
            self.parked.insert(
                root,
                Project {
                    snapshot: self.snapshot.take(),
                    review_repo: self.review_repo.take(),
                    sidebar: self.sidebar_review.park(),
                    files: std::mem::take(&mut self.files),
                    folders: std::mem::take(&mut self.tree_info.folders),
                    tree: std::mem::take(&mut self.tree),
                    tree_settings: self.tree_settings(),
                    filter_cursor: self.filter_cursor.take(),
                    tabs_scroll: std::mem::take(&mut self.file_tabs_scroll),
                    drawers: self.drawers.park(source.is_some()),
                    source,
                    review,
                    session: std::mem::take(&mut self.session),
                    reading: std::mem::take(&mut self.reading),
                    expanded: std::mem::take(&mut self.expanded),
                    drafts: std::mem::take(&mut self.saved_merges),
                    terminal: std::mem::take(&mut self.terminal),
                    query: self.query.read(cx).value().to_string(),
                    search_scope: self.search_scope.read(cx).value().to_string(),
                    search_regex: self.search_regex,
                    recent_search: self.recent_search.take(),
                    message: self.composer.read(cx).value().to_string(),
                },
            );
        }
    }
    // A live tab already owns a coherent file list and Git snapshot. Present
    // them together before waiting for a fresh status or index scan.
    pub(super) fn reactivate_project(
        &mut self,
        root: &Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(project) = self.parked.get_mut(root) else {
            // Search can be opened before the new project's inventory arrives.
            search::replace_input(&self.query, "", w, cx);
            search::replace_input(&self.search_scope, "", w, cx);
            self.search_regex = false;
            return false;
        };
        // Plain folders also have a complete inventory and a live reader.
        self.ref_menus = Default::default();
        self.snapshot = project.snapshot.take();
        self.review_repo = project.review_repo.take();
        self.plain_folder = self.snapshot.is_none();
        self.tree = std::mem::take(&mut project.tree);
        let tree_settings = project.tree_settings;
        self.sidebar_review = std::mem::take(&mut project.sidebar);
        self.files = std::mem::take(&mut project.files);
        self.tree_info.folders = std::mem::take(&mut project.folders);
        self.status.clear();
        if self.record_on_open {
            self.settings.record_project(root.to_owned());
            self.save_settings();
        }
        self.restore_project(root.to_owned(), w, cx);
        let now = cx.background_executor().now();
        self.motion.tab_frame(self.sidebar_tab(), true, now, w);
        self.motion
            .frame(self.sidebar_visible(), self.reading_expanded, true, now, w);
        self.motion.terminal_frame(
            self.terminal.visible && self.terminal.is_some() && !self.reading_expanded,
            true,
            now,
            w,
        );
        if tree_settings != self.tree_settings() {
            self.rebuild_tree(cx);
        }
        self.refresh_tree_info(cx);
        self.read_snapshot(true, cx);
        self.start_text_index();
        self.remote_check_pending = self.settings.periodic_fetch_minutes > 0;
        self.start_index();
        cx.notify();
        true
    }

    pub(super) fn restore_project(
        &mut self,
        root: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.projects.contains(&root) {
            self.projects.push(root.clone())
        }
        #[cfg(target_os = "macos")]
        if let Some(name) = root.file_name() {
            w.set_window_title(&format!("{} — Alula", name.to_string_lossy()));
        } else {
            w.set_window_title("Alula");
        }
        let parked = self.parked.remove(&root);
        let restore = parked.is_none();
        let project = parked.unwrap_or_default();
        self.session = project.session;
        self.session.invalidate();
        self.reading = project.reading;
        self.file_tabs_scroll = project.tabs_scroll;
        self.drawers = project.drawers;
        self.outline_query.update(cx, |s, cx| {
            s.set_value(self.drawers.outline_filter.clone(), w, cx)
        });
        self.filter_cursor = project.filter_cursor;
        self.expanded = project.expanded;
        self.saved_merges = project.drafts;
        self.terminal = project.terminal;
        self.terminal.maximized = false;
        if self.overlay != Overlay::Search {
            search::replace_input(&self.query, project.query, w, cx);
            self.recent_search = project.recent_search;
            self.expire_search_query(cx.background_executor().now(), w, cx);
            self.search_regex = project.search_regex;
            search::replace_input(&self.search_scope, project.search_scope, w, cx);
        }
        self.filter.update(cx, |s, cx| {
            s.set_value(self.reading.tree_filter.clone(), w, cx)
        });
        self.composer
            .update(cx, |s, cx| s.set_value(project.message, w, cx));
        let review = project.review.filter(|_| !self.plain_folder);
        let filter = review
            .as_ref()
            .map(|g| g.comparison.filter.clone())
            .unwrap_or_default();
        let log = review.as_ref().map_or("", |g| g.log.as_str());
        self.changes_filter.update(cx, |s, cx| {
            s.set_value(self.sidebar_review.query.clone(), w, cx)
        });
        search::replace_input(&self.stash_filter, "", w, cx);
        self.review_filter
            .update(cx, |s, cx| s.set_value(filter, w, cx));
        self.branch_query.update(cx, |s, cx| s.set_value("", w, cx));
        self.log_query.update(cx, |i, cx| {
            i.set_placeholder(tr("作者、内容或提交号"), w, cx);
            i.set_value(log.to_owned(), w, cx)
        });
        self.branch_groups = [true; 3];
        let source_ready = self.restore_source_view(project.source, w, cx);
        if let Some(review) = review
            && self.restore_git_view(*review, w, cx)
        {
            return;
        }
        if source_ready {
            return;
        }
        let path = if restore {
            self.resume_reading(&root, w, cx)
        } else {
            self.session.current()
        };
        if let Some(p) = path {
            self.load_source(p, cx)
        }
    }
    fn pin_project(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.projects.iter().any(|p| p == path) {
            return;
        }
        if !self.pinned_projects.remove(path) {
            self.pinned_projects.insert(path.to_owned());
        }
        self.projects
            .sort_by_key(|p| !self.pinned_projects.contains(p));
        if let Some(saved) = self.settings.workspace.iter_mut().find(|p| p.root == path) {
            saved.pinned = self.pinned_projects.contains(path);
        }
        self.checkpoint(cx);
        cx.notify();
    }

    pub(super) fn project_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .h_full()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_1()
            .when(
                self.projects.is_empty() && (!self.ssh.is_empty() || self.changelog.is_open()),
                |d| {
                    d.child(
                        tabs::strip_tab(
                            ("local-workspace", 0),
                            self.active_ssh.is_none() && !self.changelog.active(),
                            cx,
                        )
                        .debug_selector(|| "ssh-local".into())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .px_2()
                        .child(tr("本地工作区"))
                        .tooltip({
                            let label = if self.ssh.is_empty() {
                                tr("返回工作台")
                            } else {
                                tr("返回本地，保留远程会话和草稿")
                            };
                            move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx)
                        })
                        .on_click(cx.listener(|s, _, w, cx| s.show_local_project(w, cx))),
                    )
                },
            )
            .child(
                div()
                    .id("project-tabs")
                    .overflow_x_scroll()
                    .track_scroll(&self.project_tabs_scroll)
                    .flex()
                    .gap_1()
                    .min_w_0()
                    .when(!self.ssh.is_empty() && !self.projects.is_empty(), |d| {
                        d.min_w(px(100.))
                    })
                    .children(self.projects.iter().enumerate().map(|(i, path)| {
                        let active = self.active_ssh.is_none()
                            && !self.changelog.active()
                            && self.root.as_ref() == Some(path);
                        let tab = tabs::strip_tab(("project", i), active, cx);
                        let p = path.clone();
                        let name = path.file_name().unwrap_or_default();
                        let label = if self
                            .projects
                            .iter()
                            .filter(|x| x.file_name() == Some(name))
                            .count()
                            > 1
                        {
                            path.parent()
                                .and_then(Path::file_name)
                                .map(|n| Path::new(n).join(name))
                                .unwrap_or_else(|| path.clone())
                        } else {
                            PathBuf::from(name)
                        };
                        let closing = p.clone();
                        let path_label = path.display().to_string();
                        let pinned = self.pinned_projects.contains(path);
                        let pin = path.clone();
                        let view = cx.weak_entity();
                        tab.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .when(pinned, |d| {
                                d.child(
                                    gpui_component::Icon::new(IconName::Star)
                                        .xsmall()
                                        .text_color(cx.theme().primary),
                                )
                            })
                            .child(
                                div()
                                    .debug_selector(|| format!("project-label-{i}"))
                                    .px_2()
                                    .child(compact(&label.to_string_lossy())),
                            )
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(path_label.clone())
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                // GPUI also emits a click after movement inside the same tab.
                                if let ClickEvent::Mouse(e) = e
                                    && (e.up.position - e.down.position).magnitude() > 3.
                                {
                                    return;
                                }
                                s.request_project(p.clone(), false, w, cx)
                            }))
                            .child(
                                Button::new(("close-project", i))
                                    .debug_selector(|| format!("close-project-{i}"))
                                    .icon(IconName::Close)
                                    .ghost()
                                    .xsmall()
                                    .tooltip(tr("关闭项目"))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        cx.stop_propagation();
                                        s.close_project(&closing, w, cx)
                                    })),
                            )
                            .context_menu(move |menu, _, _| {
                                let view = view.clone();
                                let pin = pin.clone();
                                menu.item(
                                    PopupMenuItem::new(if pinned {
                                        tr("取消置顶项目")
                                    } else {
                                        tr("置顶项目")
                                    })
                                    .on_click(
                                        move |_, _, cx| {
                                            let _ = view.update(cx, |s, cx| {
                                                s.pin_project(&pin, cx);
                                            });
                                        },
                                    ),
                                )
                            })
                            .into_any_element()
                    })),
            )
            // Keep the shared add button outside both scrolling strips.
            .when(!self.ssh.is_empty(), |d| d.child(self.ssh_project_tabs(cx)))
            .when(self.changelog.is_open(), |d| {
                d.child(self.changelog_tab(cx))
            })
            .child(
                gpui_component::popover::Popover::new("recent-projects")
                    .trigger(
                        Button::new("add-project")
                            .debug_selector(|| "add-project".into())
                            // The popover takes focus before on_open_change fires.
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|s, _, w, cx| {
                                    if s.overlay == Overlay::None
                                        && let Some(b) = s.current_ssh()
                                    {
                                        b.update(cx, |b, cx| b.remember_focus(w, cx));
                                    }
                                }),
                            )
                            .small()
                            .ghost()
                            .icon(IconName::Plus)
                            .tooltip(tr("打开项目、文件或 SSH 主机")),
                    )
                    .open(self.overlay == Overlay::Projects)
                    .on_open_change(cx.listener(|s, open: &bool, w, cx| {
                        if *open {
                            s.show_overlay(Overlay::Projects, w, cx)
                        } else if s.overlay == Overlay::Projects {
                            s.close_overlay(w, cx)
                        }
                    }))
                    .content({
                        let view = cx.entity();
                        move |_, _, cx| view.update(cx, |s, cx| s.project_picker(cx))
                    }),
            )
            .child(
                div()
                    .id("window-drag-space")
                    .debug_selector(|| "window-drag-space".into())
                    .flex_1()
                    .min_w(px(16.))
                    .h_full()
                    .when(cfg!(target_os = "macos"), |d| {
                        d.on_mouse_down(MouseButton::Left, |e, w, cx| {
                            cx.stop_propagation();
                            if e.click_count == 2 {
                                w.titlebar_double_click();
                            } else if e.click_count == 1 && !w.is_fullscreen() {
                                tabs::drag::move_window(w);
                            }
                        })
                    }),
            )
            .into_any_element()
    }
    fn ssh_project_tabs(&self, cx: &Context<Self>) -> impl IntoElement {
        let labels: Vec<_> = self.ssh.iter().map(|b| b.read(cx).tab_label()).collect();
        let mut ordinals = HashMap::new();
        div()
            .id("ssh-project-tabs")
            .overflow_x_scroll()
            .track_scroll(&self.ssh_tabs_scroll)
            .flex()
            .gap_1()
            .min_w(px(if self.ssh.len() > 1 { 204. } else { 90. }))
            .children(self.ssh.iter().enumerate().map(|(i, browser)| {
                let active = self.active_ssh == Some(i) && !self.changelog.active();
                let id = browser.entity_id();
                let key = id.as_u64() as usize;
                let label = &labels[i];
                let number = ordinals.entry(label).or_insert(0usize);
                *number += 1;
                let suffix = (*number > 1).then(|| format!(" ({number})"));
                let login = !active && browser.read(cx).waiting_for_login();
                let mut tip = format!("{}{}", label, suffix.as_deref().unwrap_or_default());
                if login {
                    tip.push_str(" · ");
                    tip.push_str(tr("SSH 身份验证"));
                }
                tabs::strip_tab(("ssh-project", key), active, cx)
                    .debug_selector(|| format!("ssh-project-tab-{i}"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .child(
                                ssh_host_icon()
                                    .small()
                                    .when(login, |d| d.text_color(cx.theme().warning)),
                            )
                            .child(
                                div()
                                    .when(active, |d| {
                                        d.debug_selector(|| format!("ssh-active-label-{i}"))
                                    })
                                    .max_w(px(116.))
                                    .truncate()
                                    .child(label.clone()),
                            )
                            .children(suffix),
                    )
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.select_ssh(id, w, cx)))
                    .child(
                        Button::new(("close-ssh-project", key))
                            .debug_selector(|| format!("close-ssh-project-{i}"))
                            .icon(IconName::Close)
                            .ghost()
                            .xsmall()
                            .tooltip(tr("关闭 SSH 标签"))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.close_ssh_project(id, w, cx)
                            })),
                    )
            }))
    }

    pub(super) fn show_overlay(
        &mut self,
        overlay: Overlay,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if overlay == Overlay::Projects && (self.active_ssh.is_some() || self.changelog.active()) {
            if !self.ssh_modal_active(cx) {
                self.overlay = Overlay::Projects;
                self.focus.focus(w);
                cx.notify();
            }
            return;
        }
        // Opening the picker does not change the local project. SSH leaves
        // it in place; request_project guards actual local project switches.
        if self.dialog != Dialog::None
            || (!matches!(overlay, Overlay::QuickOpen | Overlay::Projects)
                && self.unsaved_edits(cx)
                && (!matches!(overlay, Overlay::Search | Overlay::Compare)
                    || self.editing_conflict))
        {
            self.status = tr("请先保存或取消当前编辑").into();
            cx.notify();
            return;
        }
        if self.page == Page::Settings && overlay != Overlay::Projects {
            self.nav(self.settings_return_page, cx)
        }
        if overlay == Overlay::Search {
            self.expire_search_query(cx.background_executor().now(), w, cx);
            self.reading.search_closed_at = None;
        } else {
            self.dismiss_search(cx);
        }
        if self.lookup.review.is_some() {
            self.clear_search();
        }
        self.reading.invalidate();
        if !overlay.is_git() && overlay != Overlay::Projects {
            self.motion.present();
        }
        self.branch_request += 1;
        w.dismiss_tooltips();
        self.overlay = overlay;
        match overlay {
            Overlay::QuickOpen => self.start_quick_open(w, cx),
            Overlay::Search => {
                self.query.update(cx, |s, cx| s.focus(w, cx));
                self.search(cx)
            }
            Overlay::Compare => {
                self.branch_index = 0;
                self.branch_query.update(cx, |s, cx| {
                    s.set_value("", w, cx);
                    s.focus(w, cx)
                });
            }
            Overlay::Branches => {
                self.reset_worktrees();
                self.branch_query.update(cx, |s, cx| s.focus(w, cx))
            }
            Overlay::Worktrees => {
                self.tree_form = None;
                self.tree_error = None;
                self.focus.focus(w);
                self.reload_worktrees();
            }
            _ => self.focus.focus(w),
        }
        cx.notify()
    }
    pub(super) fn reset_worktrees(&mut self) {
        self.tree_form = None;
        self.tree_error = None;
        self.worktrees.clear();
        self.tree_refs.clear();
    }

    // Only Back and Escape follow the navigation stack. The backdrop and
    // close buttons dismiss the entire menu, including pending list results.
    pub(super) fn dismiss_branch_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.branch_request += 1;
        self.reset_worktrees();
        self.overlay = Overlay::None;
        w.dismiss_tooltips();
        self.focus.focus(w);
        cx.notify();
    }

    pub(super) fn close_overlay(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == Overlay::Projects {
            if let Some(browser) = self.current_ssh() {
                browser.update(cx, |b, cx| b.focus_current(w, cx));
            } else if !self.changelog.active() && self.page == Page::Code && self.tools.editing {
                // activate_ssh takes this focus handle to restore on return.
                self.reader.read(cx).focus_handle(cx).focus(w);
            } else {
                self.focus.focus(w);
            }
            self.overlay = Overlay::None;
            cx.notify();
            return;
        }
        if self.cancel_navigation(cx) {
            return;
        }
        if self.overlay == Overlay::QuickOpen {
            self.overlay = Overlay::None;
            self.quick.dismiss(w);
        } else if self.overlay == Overlay::Containing {
            self.timeline.containing = None;
            self.overlay = Overlay::None;
            self.history_focus.focus(w);
        } else if self.overlay == Overlay::SourceReview {
            self.tools.review = None;
            self.overlay = Overlay::None;
            self.reader.update(cx, |r, cx| r.focus(w, cx));
        } else if self.overlay == Overlay::Transfer {
            if self.remote.applying {
                return;
            }
            self.remote.cancel();
            self.overlay = Overlay::None;
            self.focus.focus(w);
        } else if self.reading.candidates.is_some() {
            self.leave_candidate_filter(w, cx);
            self.reading.invalidate()
        } else if self.overlay == Overlay::Branches {
            self.dismiss_branch_menu(w, cx);
            return;
        } else if self.overlay == Overlay::Worktrees && self.tree_form.is_some() {
            self.back_tree(w, cx);
        } else if self.overlay == Overlay::Worktrees {
            self.show_overlay(Overlay::Branches, w, cx)
        } else {
            self.dismiss_search(cx);
            if self.lookup.review.is_some() {
                self.clear_search();
            }
            self.overlay = Overlay::None;
            self.focus.focus(w);
        }
        cx.notify();
    }
    pub(super) fn sheet(&self, card: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let branch = matches!(self.overlay, Overlay::Branches | Overlay::Worktrees);
        div()
            .absolute()
            .inset_0()
            .flex()
            .occlude()
            .when(!self.overlay.is_git(), |d| d.opacity(self.motion.opacity))
            .bg(hsla(0., 0., 0., if branch { 0.10 } else { 0.32 }))
            .when(branch, |d| {
                d.items_start().justify_end().pt(px(46.)).pr(px(92.))
            })
            .when(!branch, |d| d.items_center().justify_center())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    if branch {
                        s.dismiss_branch_menu(w, cx)
                    } else {
                        s.close_overlay(w, cx)
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .when(
                        matches!(self.overlay, Overlay::Search | Overlay::SourceReview),
                        |d| d.size_full().items_center().justify_center(),
                    )
                    .child(
                        div()
                            .flex()
                            .when(
                                matches!(self.overlay, Overlay::Search | Overlay::SourceReview),
                                |d| d.w(relative(0.86)).h(relative(0.78)),
                            )
                            .when(self.overlay == Overlay::SourceReview, |d| d.max_h(px(520.)))
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(card),
                    ),
            )
            .into_any_element()
    }
    pub(super) fn overlay_key(
        &mut self,
        event: &KeystrokeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if self.overlay == Overlay::Transfer {
            return self.transfer_key(event, w, cx);
        }
        if self.recording_action.is_some() {
            return false;
        }
        if self.dialog != Dialog::None {
            if self.dialog.is_commit() && self.busy {
                return matches!(key, "escape" | "enter");
            }
            if key == "enter"
                && self
                    .form
                    .update(cx, |r, cx| r.marked_text_range(w, cx).is_none())
                && (self.dialog.single_line() || event.keystroke.modifiers.secondary())
            {
                self.submit_dialog(w, cx);
                return true;
            }
            if key == "escape" {
                self.close_dialog(w, cx);
                if self.overlay == Overlay::Branches {
                    self.branch_query.update(cx, |s, cx| s.focus(w, cx))
                }
                return true;
            }
            return false;
        }
        if self.overlay == Overlay::QuickOpen {
            return self.quick_open_key(event, w, cx);
        }
        if self.overlay == Overlay::None
            && self.page == Page::Code
            && !self.reading.bookmarks
            && self.sidebar_visible()
            && self.tree_filter_key(event, w, cx)
        {
            return true;
        }
        if self.reading.loading_candidates()
            && matches!(
                key,
                "up" | "down" | "pageup" | "pagedown" | "home" | "end" | "enter"
            )
        {
            return true;
        }
        if self.reading.candidates.is_some() {
            let filtering = self.candidate_query.read(cx).focus_handle(cx).is_focused(w);
            if filtering
                && (!matches!(
                    key,
                    "up" | "down" | "pageup" | "pagedown" | "enter" | "escape"
                ) || self
                    .candidate_query
                    .update(cx, |r, cx| r.marked_text_range(w, cx).is_some()))
            {
                return false;
            }
            let last = self.reading.candidate_rows.len().saturating_sub(1);
            let current = self.reading.picked;
            let picked = match key {
                "home" => 0,
                "end" => last,
                "pageup" => current.saturating_sub(7),
                "pagedown" => (current + 7).min(last),
                "up" => current.saturating_sub(1),
                "down" => (current + 1).min(last),
                "enter" => {
                    self.activate_candidate(current, w, cx);
                    return true;
                }
                "escape" => {
                    self.close_overlay(w, cx);
                    return true;
                }
                _ => {
                    self.close_overlay(w, cx);
                    return false;
                }
            };
            self.reading.picked = picked;
            self.reading
                .target_scroll
                .scroll_to_item(picked, ScrollStrategy::Center);
            return true;
        }
        if self.overlay == Overlay::None
            && self.page == Page::Code
            && self.settings.outline_open
            && !self.reading.bookmarks
            && self.sidebar_visible()
            && self.outline_key(key, w, cx)
        {
            return true;
        }
        if self.lookup.review.is_some() && key == "escape" {
            self.close_overlay(w, cx);
            return true;
        }
        if self.overlay != Overlay::None {
            if key == "escape" {
                self.close_overlay(w, cx);
                return true;
            }
            if self.overlay == Overlay::Worktrees && self.tree_form.is_some() {
                return self.tree_key(event, w, cx);
            }
            if self.overlay == Overlay::Containing {
                return self.containing_key(key, w, cx);
            }
            if self.overlay == Overlay::SourceReview {
                if key == "enter" {
                    return self.open_line_commit(None, w, cx);
                }
                return self.tools.review.as_mut().is_some_and(|r| r.key(key));
            }
            if !matches!(key, "up" | "down" | "enter") {
                return false;
            }
            let shift = |i: usize, n: usize| {
                if key == "up" {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(n.saturating_sub(1))
                }
            };
            if self.overlay == Overlay::Search {
                if key == "enter" {
                    self.confirm_preview(cx)
                } else {
                    self.pick_result(shift(self.reading.hit, self.search_hits.len()), cx)
                }
                return true;
            }
            if self.overlay == Overlay::Compare {
                let refs = self.compare_refs(cx);
                if key == "enter" {
                    if let Some(r) = refs.get(self.branch_index) {
                        self.compare_ref(r.name.clone(), w, cx)
                    }
                } else {
                    self.branch_index = shift(self.branch_index, refs.len());
                    self.branch_scroll
                        .scroll_to_item(self.branch_index, ScrollStrategy::Center)
                }
                return true;
            }
            if self.overlay == Overlay::Branches {
                let rows = self.branch_rows(cx);
                let refs = &rows.entries;
                if key == "enter" {
                    if let Some(Some(r)) = refs
                        .iter()
                        .filter(|row| row.is_some())
                        .nth(self.branch_index)
                    {
                        if event.keystroke.modifiers.alt {
                            self.ref_history(r.name.clone(), w, cx)
                        } else {
                            self.choose_branch(r.name.clone(), w, cx)
                        }
                    }
                } else {
                    let indexes = refs
                        .iter()
                        .enumerate()
                        .filter_map(|(i, r)| r.as_ref().map(|_| i))
                        .collect::<Vec<_>>();
                    self.branch_index = shift(self.branch_index, indexes.len());
                    if let Some(i) = indexes.get(self.branch_index) {
                        self.branch_scroll
                            .scroll_to_item(*i, ScrollStrategy::Center)
                    }
                }
                return true;
            }
        } else if key == "escape" && self.file_find_visible && self.page != Page::Settings {
            self.close_find(w, cx);
            return true;
        } else if key == "escape"
            && self.is_diff_view()
            && self.preview_left.is_none()
            && self.focus.is_focused(w)
            && self.display.cancel_selection()
        {
            cx.notify();
            return true;
        } else if key == "escape" && self.page == Page::Changes && self.drawers.browsing {
            self.open_drawer(false, false, cx);
            cx.notify();
            return true;
        } else if self.history_visible()
            && self.preview_left.is_none()
            && self.history_focus.is_focused(w)
            && event.keystroke.modifiers == Modifiers::default()
            && self.move_history(key, cx)
        {
            return true;
        } else if key == "escape" && self.preview_left.is_some() && self.is_diff_view() {
            self.preview_diff(None, w, cx);
            return true;
        } else if key == "escape"
            && matches!(self.page, Page::History | Page::Compare | Page::Stashes)
        {
            self.nav(self.return_page, cx);
            return true;
        }
        false
    }
}
