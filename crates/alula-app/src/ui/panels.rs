use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::menu::ContextMenuExt;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ProjectList {
    Welcome,
    Recent,
    Favorite,
}

impl Workspace {
    pub(super) fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let narrow = window.viewport_size().width < px(1080.);
        let remote = self.current_ssh();
        let sidebar = if self.changelog.active() {
            !self.changelog.sidebar_hidden
        } else {
            remote.map_or_else(|| self.sidebar_visible(), |b| !b.read(cx).sidebar_hidden)
        };
        let controls = div()
            .debug_selector(|| "workspace-toolbar".into())
            .w_full()
            .flex()
            .items_center()
            .gap(px(if narrow { 5. } else { 8. }))
            .pr_4()
            .when(!cfg!(target_os = "macos"), |d| d.pl_4())
            .h(px(if cfg!(target_os = "macos") { 44. } else { 45. }))
            .flex_shrink_0()
            .bg(cx.theme().background)
            .when(!cfg!(target_os = "macos"), |d| {
                d.border_b_1().border_color(cx.theme().border)
            })
            .child(
                Button::new("sidebar-toggle")
                    .debug_selector(|| "sidebar-toggle".into())
                    .icon(IconName::PanelLeft)
                    .ghost()
                    .small()
                    .tooltip(self.shortcut_runtime.hint(
                        "sidebar",
                        if sidebar {
                            tr("收起侧栏")
                        } else {
                            tr("展开侧栏")
                        },
                    ))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.changelog.active() {
                            s.toggle_changelog_sidebar(cx);
                        } else if let Some(b) = s.current_ssh() {
                            b.update(cx, |b, cx| b.toggle_sidebar(cx))
                        } else {
                            s.toggle_sidebar(cx);
                        }
                    })),
            )
            // Keep the project tabs in place while the new root is loading.
            .when(
                !self.changelog.active() && self.page == Page::Code && self.root.is_some(),
                |d| {
                    let ready = remote.is_none() && self.project_ready() && self.content_loaded;
                    d.child(
                        div().flex().flex_shrink_0().children(
                            [
                                (
                                    "navigate-back",
                                    "back",
                                    tr("后退"),
                                    IconName::ArrowLeft,
                                    true,
                                ),
                                (
                                    "navigate-forward",
                                    "forward",
                                    tr("前进"),
                                    IconName::ArrowRight,
                                    false,
                                ),
                            ]
                            .into_iter()
                            .map(|(id, action, title, icon, back)| {
                                Button::new(id)
                                    .debug_selector(move || id.into())
                                    .small()
                                    .ghost()
                                    .icon(icon)
                                    .tooltip(self.shortcut_runtime.hint(action, title))
                                    .disabled(!ready || !self.can_travel(back))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.navigation_command(action, w, cx)
                                    }))
                            }),
                        ),
                    )
                },
            )
            .child(self.project_tabs(cx));
        let controls = controls
            .when(self.active_ssh.is_none() && !self.changelog.active(), |d| {
                self.local_actions(d, narrow, cx)
            })
            .child(
                Button::new("settings")
                    .debug_selector(|| "settings".into())
                    .icon(IconName::Settings)
                    .ghost()
                    .small()
                    .tooltip(self.shortcut_runtime.hint("settings", tr("设置")))
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.changelog.active() {
                            s.settings_from_changelog(w, cx);
                        } else if s.current_ssh().is_some() {
                            s.open_ssh_settings(w, cx);
                        } else if s.page == Page::Settings {
                            s.leave_settings(w, cx);
                        } else {
                            s.nav(Page::Settings, cx);
                        }
                    })),
            );
        if cfg!(target_os = "macos") {
            div()
                .flex_shrink_0()
                .bg(cx.theme().background)
                .border_b_1()
                .border_color(cx.theme().title_bar_border)
                .h(px(45.))
                .pl(if window.is_fullscreen() {
                    px(0.)
                } else {
                    px(88.)
                })
                .child(controls)
                .into_any_element()
        } else {
            controls.into_any_element()
        }
    }

    pub(super) fn terminal_button(&self, visible: bool, open: &str) -> Button {
        Button::new("terminal")
            .debug_selector(|| "terminal".into())
            .icon(IconName::SquareTerminal)
            .ghost()
            .small()
            .tooltip(self.shortcut_runtime.hint(
                "terminal",
                if visible {
                    tr("收起终端，保持任务运行")
                } else {
                    open
                },
            ))
    }

    fn local_actions(&self, controls: Div, narrow: bool, cx: &mut Context<Self>) -> Div {
        controls
            .when(
                matches!(
                    self.page,
                    Page::Code | Page::Changes | Page::History | Page::Stashes
                ) && self.snapshot.is_some(),
                |d| {
                    d.child(
                        Button::new("direct-compare")
                            .debug_selector(|| "direct-compare".into())
                            .small()
                            .ghost()
                            .icon(compare_icon())
                            .when(!narrow, |b| b.label(tr("分支对比")))
                            .disabled(self.editing_conflict)
                            .when(self.overlay == Overlay::None, |b| {
                                b.tooltip(if self.editing_conflict {
                                    tr("请先保存或退出合并编辑").to_owned()
                                } else if self.comparison.base.is_empty() {
                                    tr("选择基准分支，与当前分支对比").to_owned()
                                } else {
                                    let (left, right) = self.comparison.sides(tr("当前分支"));
                                    tf!(
                                        "继续对比 {left} → {right}",
                                        "Resume comparison {left} → {right}"
                                    )
                                })
                            })
                            .on_click(cx.listener(|s, _, w, cx| {
                                if s.has_compare_base(&s.comparison.base) {
                                    s.nav(Page::Compare, cx);
                                } else {
                                    s.show_overlay(Overlay::Compare, w, cx);
                                }
                            })),
                    )
                },
            )
            .when_some(self.snapshot.as_ref(), |d, snap| {
                d.child(self.branch_picker(snap, narrow, cx))
            })
            .when(
                self.busy && self.project_ready() && !self.tools.saving && !self.remote.applying,
                |d| {
                    d.child(
                        text_button("cancel-task")
                            .debug_selector(|| "cancel-task".into())
                            .label(tr("取消任务"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.operation_cancel.cancel();
                                s.file_cancel.cancel();
                                cx.notify()
                            })),
                    )
                },
            )
            .when(self.snapshot.is_some(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "toolbar-separator".into())
                        .flex_shrink_0()
                        .w(px(1.))
                        .h(px(17.))
                        .bg(cx.theme().border),
                )
            })
            .child(
                Button::new("search-project")
                    .debug_selector(|| "search-project".into())
                    .icon(IconName::Search)
                    .tooltip(self.shortcut_runtime.hint("search", tr("全局搜索")))
                    .ghost()
                    .small()
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.show_overlay(Overlay::Search, w, cx);
                    })),
            )
            .child(
                self.terminal_button(self.terminal.visible, tr("在当前项目中打开终端"))
                    .disabled(self.root.is_none())
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_terminal(w, cx))),
            )
            .child(
                Button::new("refresh")
                    .debug_selector(|| "refresh".into())
                    .icon(refresh_icon())
                    .ghost()
                    .small()
                    .tooltip(self.shortcut_runtime.hint("refresh", tr("刷新")))
                    .disabled(self.busy)
                    .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
            )
    }
    pub(super) fn remove_recent_button(
        &self,
        id: (&'static str, usize),
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Button {
        let path = path.to_owned();
        Button::new(id)
            .debug_selector(|| format!("{}-{}", id.0, id.1))
            .icon(
                gpui_component::Icon::new(IconName::Close).text_color(cx.theme().muted_foreground),
            )
            .ghost()
            .small()
            .tooltip(tr("从最近打开中移除（保留项目和本地文件）"))
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                s.settings.recent_projects.retain(|p| p != &path);
                if s.root.as_ref() == Some(&path) {
                    s.record_on_open = false;
                }
                s.save_settings();
                cx.notify();
            }))
    }
    pub(super) fn project_row(
        &self,
        i: usize,
        path: &Path,
        list: ProjectList,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = path.to_owned();
        let active = self.active_ssh.is_none()
            && !self.changelog.active()
            && self.root.as_deref() == Some(path);
        let kind = match list {
            ProjectList::Welcome => "start-recent",
            ProjectList::Recent => "recent",
            ProjectList::Favorite => "favorite",
        };
        let welcome = list == ProjectList::Welcome;
        let detail = if welcome {
            open_paths::compact_path(path.parent().unwrap_or(path), 42)
        } else {
            open_paths::compact_path(path, 34)
        };
        let label = path.display().to_string();
        div()
            .id((kind, i))
            .debug_selector(|| format!("{kind}-{i}"))
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .p_2()
            .when(welcome, |d| d.w_full().gap_3().py(px(6.)))
            .when(active, |d| d.bg(cx.theme().accent))
            .cursor_pointer()
            .hover(|d| d.bg(cx.theme().accent))
            .child(
                gpui_component::Icon::new(if active {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                })
                .text_color(if active || welcome {
                    cx.theme().primary
                } else {
                    cx.theme().muted_foreground
                }),
            )
            .child(
                div()
                    .id(("project-path", i))
                    .flex_1()
                    .min_w_0()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                    })
                    .child(
                        div()
                            .debug_selector(|| format!("{kind}-name-{i}"))
                            .truncate()
                            .text_sm()
                            .when(welcome, |d| d.line_height(px(21.)))
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                path.file_name()
                                    .unwrap_or(path.as_os_str())
                                    .to_string_lossy()
                                    .into_owned(),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| format!("{kind}-path-{i}"))
                            .truncate()
                            .text_xs()
                            .when(welcome, |d| d.line_height(px(17.)))
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    ),
            )
            .when(active, |d| {
                d.child(
                    gpui_component::Icon::new(IconName::Check)
                        .small()
                        .text_color(cx.theme().primary),
                )
            })
            .when(list != ProjectList::Favorite, |d| {
                let id = if welcome {
                    "remove-start-recent"
                } else {
                    "remove-recent"
                };
                d.child(self.remove_recent_button((id, i), path, cx))
            })
            .on_click(cx.listener(move |s, _, w, cx| s.request_open(p.clone(), w, cx)))
    }
    pub(super) fn project_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut seen = BTreeSet::new();
        let recent = self
            .settings
            .recent_projects
            .iter()
            .filter(|p| seen.insert(*p))
            .collect::<Vec<_>>();
        let mut favorites = self
            .settings
            .favorites
            .iter()
            .filter(|p| seen.insert(*p))
            .peekable();
        let muted = cx.theme().muted_foreground;
        let heading =
            |title: &'static str| div().text_xs().px_2().py_1().text_color(muted).child(title);
        div()
            .debug_selector(|| "project-picker".into())
            .w(px(354.))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("project-list")
                    .debug_selector(|| "project-list".into())
                    .max_h(px(316.))
                    .overflow_y_scroll()
                    .child(if recent.is_empty() {
                        heading(tr("暂无最近项目")).debug_selector(|| "empty-recents".into())
                    } else {
                        heading(tr("最近打开"))
                    })
                    .children(
                        recent
                            .into_iter()
                            .enumerate()
                            .map(|(i, path)| self.project_row(i, path, ProjectList::Recent, cx)),
                    )
                    .when(favorites.peek().is_some(), |d| d.child(heading(tr("收藏"))))
                    .children(
                        favorites
                            .enumerate()
                            .map(|(i, path)| self.project_row(i, path, ProjectList::Favorite, cx)),
                    ),
            )
            .child(div().h(px(1.)).mx_2().bg(cx.theme().border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        text_button("add-repository")
                            .debug_selector(|| "add-repository".into())
                            .flex_1()
                            .text_color(cx.theme().primary)
                            .icon(IconName::Plus)
                            .label(tr("打开文件夹或文件…"))
                            .when_some(self.shortcut_runtime.open_path_shortcut(), |b, key| {
                                b.tooltip(tf!(
                                    "也可按 {} 输入路径",
                                    "Or press {} to enter a path",
                                    crate::shortcuts::label(key)
                                ))
                            })
                            .ghost()
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.close_overlay(w, cx);
                                s.choose_repository(w, cx)
                            })),
                    )
                    .child(
                        text_button("open-ssh")
                            .debug_selector(|| "open-ssh".into())
                            .flex_1()
                            .text_color(cx.theme().primary)
                            .icon(ssh_host_icon())
                            .label(tr("打开 SSH 主机…"))
                            .ghost()
                            .on_click(cx.listener(|s, _, w, cx| s.open_ssh(w, cx))),
                    ),
            )
            .into_any_element()
    }
    pub(super) fn sidebar_tab(&self) -> Option<usize> {
        match self.page {
            Page::Code => Some(usize::from(self.reading.bookmarks)),
            Page::Changes | Page::History | Page::Compare | Page::Stashes => Some(2),
            _ => None,
        }
    }

    fn sidebar_tabs(&self, active: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self
            .settings
            .bookmarks
            .iter()
            .filter(|b| Some(&b.root) == self.root.as_ref())
            .count();
        let tabs = [
            ("code", tr("文件").to_owned()),
            (
                "bookmarks",
                if count == 0 {
                    tr("书签").to_owned()
                } else {
                    tf!("书签  {count}", "Bookmarks  {count}")
                },
            ),
            (
                "git",
                format!(
                    "Git  {}",
                    self.snapshot.as_ref().map_or(0, |s| s.changes.len())
                ),
            ),
        ];
        let buttons = tabs
            .into_iter()
            .take(if self.plain_folder { 2 } else { 3 })
            .enumerate()
            .map(|(i, (id, label))| {
                Button::new(id)
                    .debug_selector(move || id.into())
                    .custom(
                        gpui_component::button::ButtonCustomVariant::new(cx)
                            .foreground(if active == i {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().foreground.opacity(0.78)
                            })
                            .hover(cx.theme().foreground.opacity(0.045)),
                    )
                    .rounded(px(12.))
                    .when(active == i, |b| b.font_weight(FontWeight::MEDIUM))
                    .small()
                    .px_0()
                    .min_w_0()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .label(label)
                    .selected(active == i)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if i == 2 {
                            s.open_git_tab(w, cx);
                        } else {
                            s.remember_git_tab();
                            s.reading.bookmarks = i == 1;
                            s.nav(Page::Code, cx);
                            cx.notify();
                        }
                    }))
            })
            .collect::<Vec<_>>();
        let position = self.motion.tab_position;
        // Resolve the rail from the pane's two edges before sizing its children.
        // The empty bookmark list must never supply the intrinsic width of the tabs.
        canvas(
            move |bounds, w, cx| {
                let inset = px(2.);
                let width = (bounds.size.width - inset * 2.).max(px(0.)) / buttons.len() as f32;
                let height = bounds.size.height - inset * 2.;
                let mut track = div()
                    .debug_selector(|| "sidebar-track".into())
                    .flex()
                    .relative()
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .p(inset)
                    .rounded_full()
                    .bg(cx.theme().foreground.opacity(0.10))
                    .child(
                        div()
                            .debug_selector(|| "sidebar-indicator".into())
                            .absolute()
                            .top(inset)
                            .left(inset + position * width)
                            .w(width)
                            .h(height)
                            .rounded_full()
                            .bg(cx.theme().tab_active)
                            .shadow_xs()
                            .border_1()
                            .border_color(cx.theme().border),
                    )
                    .children(buttons.into_iter().map(|b| b.w(width).h(height)))
                    .into_any_element();
                track.prepaint_as_root(bounds.origin, bounds.size.into(), w, cx);
                track
            },
            |_, mut track, w, cx| track.paint(w, cx),
        )
        .absolute()
        .top(px(6.))
        .left(px(10.))
        .right(px(10.))
        .h(px(28.))
    }

    // A history search must never change which checked files will be committed.
    pub(super) fn active_path_filter(&self) -> &Entity<InputState> {
        match self.page {
            Page::Code => &self.filter,
            Page::Changes => &self.changes_filter,
            Page::Stashes => &self.stash_filter,
            _ => &self.review_filter,
        }
    }

    pub(super) fn file_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = if self.page == Page::Code {
            tr("项目文件")
        } else if self.page == Page::Stashes {
            tr("贮藏文件")
        } else {
            tr("变更文件")
        };
        let input = self.active_path_filter();
        let filter = self.path_filter(&input.read(cx).value());
        let entries = if self.page == Page::Code {
            self.tree.clone()
        } else {
            self.comparison.tree.clone()
        };
        let changes = (self.page == Page::Changes).then(|| self.change_rows(&filter));
        let count = changes
            .as_ref()
            .map_or(entries.len(), |list| list.rows.len());
        let view = cx.weak_entity();
        let measured = self.drawers.pane_height;
        let compact = matches!(self.page, Page::Changes | Page::History | Page::Stashes)
            && self.compact_git_layout();
        let pane = div()
            .debug_selector(|| "sidebar-pane".into())
            .relative()
            .child(
                canvas(
                    move |bounds, w, cx| {
                        let height = f32::from(bounds.size.height);
                        if height > 0. && (height - measured).abs() > 0.5 {
                            w.defer(cx, move |_, cx| {
                                let _ = view.update(cx, |s, cx| {
                                    s.drawers.pane_height = height;
                                    cx.notify();
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().sidebar)
            .px_1()
            .when_some(self.sidebar_tab(), |d, active| {
                d.pt(px(40.)).child(self.sidebar_tabs(active, cx))
            });
        if self.page == Page::Code && self.reading.bookmarks {
            return pane.child(self.bookmark_list(cx)).into_any_element();
        }
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when(
                self.page == Page::Stashes && (!compact || self.drawers.pane_height >= 690.),
                |d| d.child(self.stash_card(cx)),
            )
            .when(self.page == Page::History && !compact, |d| {
                d.child(self.commit_card(cx))
            })
            .child(
                div()
                    .px_3()
                    .when(self.page == Page::Changes, |d| d.px_2())
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(self.page != Page::Changes, |d| {
                        d.child(div().flex_1().truncate().child(if self.page == Page::Code {
                            tf!(
                                "{title} · {} 个文件",
                                "{title} · Files: {}",
                                if filter.is_empty() {
                                    self.files.len()
                                } else {
                                    entries.iter().filter(|e| !e.directory).count()
                                }
                            )
                        } else {
                            format!(
                                "{title} · {}",
                                if filter.is_empty() {
                                    self.compared_files.len()
                                } else {
                                    entries.iter().filter(|e| !e.directory).count()
                                }
                            )
                        }))
                    })
                    .when_some(changes.as_ref(), |d, list| {
                        d.child(self.file_actions(list.visible, cx))
                    })
                    .when(self.page == Page::Code, |d| {
                        d.child(
                            Button::new("new-file")
                                .debug_selector(|| "new-file".into())
                                .icon(IconName::Plus)
                                .xsmall()
                                .ghost()
                                .tooltip(tr("新建 Markdown · 按住 Shift 点击可指定文件名"))
                                .disabled(self.root.is_none() || self.busy)
                                .on_click(cx.listener(|s, e: &ClickEvent, w, cx| {
                                    if e.modifiers().shift {
                                        s.begin_create(Dialog::NewFile, Path::new(""), w, cx)
                                    } else {
                                        s.new_file(Path::new(""), w, cx)
                                    }
                                })),
                        )
                        .child(
                            Button::new("new-folder")
                                .debug_selector(|| "new-folder".into())
                                .child(
                                    div()
                                        .relative()
                                        .size(px(15.))
                                        .child(
                                            gpui_component::Icon::new(IconName::Folder)
                                                .size(px(15.)),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .right_0()
                                                .bottom_0()
                                                .size(px(9.))
                                                .bg(cx.theme().sidebar)
                                                .child(
                                                    gpui_component::Icon::new(IconName::Plus)
                                                        .size(px(9.)),
                                                ),
                                        ),
                                )
                                .xsmall()
                                .ghost()
                                .tooltip(tr("在项目根目录新建文件夹"))
                                .disabled(self.root.is_none() || self.busy || self.editing_conflict)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.begin_create(Dialog::NewFolder, Path::new(""), w, cx)
                                })),
                        )
                    })
                    .when(self.page != Page::Changes, |d| {
                        d.child(
                            Button::new("locate-active")
                                .debug_selector(|| "locate-active".into())
                                .child(crosshair(cx.theme().foreground))
                                .xsmall()
                                .ghost()
                                .tooltip(tr("定位当前文件"))
                                .disabled(self.selected.as_ref().is_none_or(|p| p.is_absolute()))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    let field = s.active_path_filter();
                                    field.update(cx, |i, cx| i.set_value("", w, cx));
                                    s.locate_selected(cx);
                                    cx.notify()
                                })),
                        )
                        .children([true, false].map(|expand| {
                            Button::new(if expand { "expand-all" } else { "collapse-all" })
                                .debug_selector(|| {
                                    if expand {
                                        "expand-all".into()
                                    } else {
                                        "collapse-all".into()
                                    }
                                })
                                .icon(if expand {
                                    IconName::ChevronsUpDown
                                } else {
                                    IconName::Minimize
                                })
                                .xsmall()
                                .ghost()
                                .tooltip(if !filter.is_empty() {
                                    tr("清空筛选后可展开或折叠目录")
                                } else if expand {
                                    tr("展开全部目录")
                                } else {
                                    tr("折叠全部目录")
                                })
                                .disabled(!filter.is_empty())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.expand_tree(expand, cx);
                                    cx.notify()
                                }))
                        }))
                    }),
            )
            .when(
                self.page == Page::Changes || !compact || !filter.is_empty(),
                |d| {
                    d.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .px_2()
                            .pb_2()
                            .gap_1()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .debug_selector(|| "change-filter".into())
                                    // Keep clicks on the field padding out of the workspace.
                                    .on_mouse_down(MouseButton::Left, {
                                        let focus = input.read(cx).focus_handle(cx);
                                        move |_, w, _| {
                                            if !w.default_prevented() {
                                                focus.focus(w);
                                                w.prevent_default();
                                            }
                                        }
                                    })
                                    .child(Input::new(input).small().cleanable(true)),
                            )
                            .when(self.page == Page::Changes, |row| {
                                row.child(self.status_filter(cx))
                            }),
                    )
                },
            )
            .when(
                count == 0 && (!filter.is_empty() || self.filtering_status()),
                |d| {
                    d.child(
                        div()
                            .p_3()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.filtering_status() {
                                tr("没有符合筛选条件的变更")
                            } else {
                                tr("没有匹配的路径")
                            }),
                    )
                    .child(
                        text_button("clear-filter")
                            .debug_selector(|| "clear-filter".into())
                            .ghost()
                            .label(tr("清空筛选"))
                            .on_click(cx.listener(|s, _, w, cx| {
                                let field = s.active_path_filter();
                                field.update(cx, |v, cx| v.set_value("", w, cx));
                                if s.page == Page::Changes {
                                    s.clear_status_filter();
                                } else {
                                    s.rebuild_active_tree(cx);
                                }
                                cx.notify();
                            })),
                    )
                },
            )
            .child({
                uniform_list(
                    "files",
                    count,
                    cx.processor(move |s, range: std::ops::Range<usize>, _w, cx| {
                        range
                            .map(|i| {
                                if let Some(list) = &changes {
                                    return match list.rows[i] {
                                        git_sidebar::ChangeRow::Header { staged, count } => {
                                            s.change_header(staged, count, cx)
                                        }
                                        git_sidebar::ChangeRow::File(index) => {
                                            s.change_row(index, list.entries[index], cx)
                                        }
                                    };
                                }
                                let entry = entries[i].clone();
                                let filtering = !filter.is_empty();
                                let project = s.page == Page::Code;
                                let in_filter = project
                                    && filtering
                                    && s.filter.read(cx).focus_handle(cx).is_focused(_w);
                                let selected = if in_filter {
                                    s.filter_cursor == Some(i)
                                } else {
                                    s.selected.as_ref() == Some(&entry.path)
                                };
                                let expanded = filtering
                                    || if s.page == Page::Code {
                                        s.expanded.contains(&entry.path)
                                    } else {
                                        s.comparison.expanded.contains(&entry.path)
                                    };
                                let p = entry.path.clone();
                                let path = p.clone();
                                let can_rename = !entry.directory;
                                let create = (s.page == Page::Code).then(|| {
                                    (
                                        cx.weak_entity(),
                                        if entry.directory {
                                            path.clone()
                                        } else {
                                            path.parent().unwrap_or(Path::new("")).to_owned()
                                        },
                                    )
                                });
                                let indent = if project {
                                    s.settings.tree_indent.clamp(10, 22) as f32
                                } else {
                                    14.
                                };
                                let tooltip =
                                    if project && !entry.directory && s.settings.tree_details {
                                        s.tree_info.tooltip(&path)
                                    } else {
                                        path.display().to_string()
                                    };
                                let path_style = (&s.settings).into();
                                let reveal = cx.weak_entity();
                                let root = s.root.clone().unwrap_or_default();
                                let name = entry
                                    .label
                                    .as_deref()
                                    .map(std::borrow::Cow::Borrowed)
                                    .unwrap_or_else(|| {
                                        path.file_name().unwrap_or_default().to_string_lossy()
                                    });
                                div()
                                    .id(("file-menu", i))
                                    .when(in_filter && selected, |d| {
                                        d.debug_selector(|| format!("tree-picked-{i}"))
                                    })
                                    .w_full()
                                    .child(
                                        div()
                                            .debug_selector(|| format!("file-{i}"))
                                            .id(("file", i))
                                            .when(project && !entry.directory, |d| {
                                                d.on_drag(
                                                    tabs::TreeFile(s.repo_generation, path.clone()),
                                                    |file, _, _, cx| {
                                                        cx.new(|_| tabs::DragLabel(file.1.clone()))
                                                    },
                                                )
                                            })
                                            .w_full()
                                            .h(px(if s.settings.compact_rows { 23. } else { 27. }))
                                            .relative()
                                            .children(file_tree::tint(
                                                &path,
                                                if project { "project" } else { "review" },
                                                i,
                                                cx,
                                            ))
                                            .when(project && s.settings.tree_guides, |d| {
                                                d.children((0..entry.depth).map(|n| {
                                                    div()
                                                        .absolute()
                                                        .left(px(17. + indent * n as f32))
                                                        .top_0()
                                                        .bottom_0()
                                                        .w(px(1.))
                                                        .bg(cx.theme().border)
                                                }))
                                            })
                                            .rounded_md()
                                            .flex()
                                            .items_center()
                                            .pl(px(10. + entry.depth as f32 * indent))
                                            .pr_2()
                                            .text_sm()
                                            .cursor_pointer()
                                            .when(selected, |d| {
                                                d.bg(cx.theme().primary.opacity(0.12))
                                            })
                                            .when(!selected, |d| {
                                                d.hover(|d| d.bg(cx.theme().accent))
                                            })
                                            .child(
                                                div()
                                                    .w(px(16.))
                                                    .flex_shrink_0()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(if entry.directory {
                                                        if expanded { "▾" } else { "▸" }
                                                    } else {
                                                        ""
                                                    }),
                                            )
                                            .child(if !s.settings.file_icons {
                                                div().into_any_element()
                                            } else if entry.directory {
                                                gpui_component::Icon::new(if expanded {
                                                    IconName::FolderOpen
                                                } else {
                                                    IconName::Folder
                                                })
                                                .small()
                                                .text_color(cx.theme().muted_foreground)
                                                .into_any_element()
                                            } else {
                                                tabs::badge(&entry.path, cx)
                                            })
                                            .child(
                                                file_tree::label(name.into_owned())
                                                    .ml_1()
                                                    .flex_1()
                                                    .debug_selector(|| format!("file-name-{i}")),
                                            )
                                            .when(
                                                s.page == Page::Code
                                                    && !entry.directory
                                                    && s.source_dirty(&entry.path),
                                                |d| {
                                                    d.child(tabs::unsaved_dot(cx).debug_selector(
                                                        || format!("dirty-file-dot-{i}"),
                                                    ))
                                                },
                                            )
                                            .when(
                                                project
                                                    && s.settings.git_tree_status
                                                    && entry.directory
                                                    && !expanded
                                                    && s.sidebar_review.folder_changed(&entry.path),
                                                |d| {
                                                    d.child(
                                                        div()
                                                            .debug_selector(|| {
                                                                format!("changed-folder-{i}")
                                                            })
                                                            .size(px(6.))
                                                            .rounded_full()
                                                            .bg(rgb(0xb07d2d)),
                                                    )
                                                },
                                            )
                                            .when(
                                                !entry.directory
                                                    && (s.page == Page::Changes
                                                        || project && s.settings.git_tree_status),
                                                |d| {
                                                    let Some(c) =
                                                        s.snapshot.as_ref().and_then(|snap| {
                                                            snap.changes
                                                                .iter()
                                                                .find(|c| c.path == entry.path)
                                                        })
                                                    else {
                                                        return d;
                                                    };
                                                    let mark = if c.conflicted() {
                                                        '!'
                                                    } else if c.worktree != ' '
                                                        && !(s.page == Page::Changes && s.staged)
                                                    {
                                                        c.worktree
                                                    } else {
                                                        c.index
                                                    };
                                                    d.child(
                                                        div()
                                                            .debug_selector(|| {
                                                                format!("git-file-mark-{i}")
                                                            })
                                                            .ml(px(4.))
                                                            .flex_shrink_0()
                                                            .text_xs()
                                                            .text_color(match mark {
                                                                'D' | '!' => rgb(0xd55450),
                                                                'A' | '?' => rgb(0x209a77),
                                                                _ => rgb(0xb07d2d),
                                                            })
                                                            .child(mark.to_string()),
                                                    )
                                                },
                                            )
                                            .tooltip(move |w, cx| {
                                                gpui_component::tooltip::Tooltip::new(
                                                    tooltip.clone(),
                                                )
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(
                                                move |s, e: &ClickEvent, _, cx| {
                                                    if entry.directory {
                                                        if !filtering {
                                                            let expanded = s.active_dirs();
                                                            if !expanded.remove(&p) {
                                                                expanded.extend(
                                                                    p.ancestors()
                                                                        .take_while(|a| {
                                                                            !a.as_os_str()
                                                                                .is_empty()
                                                                        })
                                                                        .map(Path::to_owned),
                                                                );
                                                            }
                                                            s.rebuild_active_tree(cx);
                                                        }
                                                        cx.notify();
                                                    } else {
                                                        s.open_from_tree(
                                                            p.clone(),
                                                            e.click_count() >= 2,
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ))
                                            .context_menu(move |m, _, _| {
                                                let m = if let Some((view, dir)) = &create {
                                                    let (view, dir) = (view.clone(), dir.clone());
                                                    let (other, base) = (view.clone(), dir.clone());
                                                    let (folder, parent) =
                                                        (view.clone(), dir.clone());
                                                    let rename = view.clone();
                                                    m.item(
                                                        PopupMenuItem::new(tr(
                                                            "新建 Markdown 文件",
                                                        ))
                                                        .on_click(move |_, w, cx| {
                                                            let _ = view.update(cx, |s, cx| {
                                                                s.new_file(&dir, w, cx)
                                                            });
                                                        }),
                                                    )
                                                    .item(
                                                        PopupMenuItem::new(tr("指定名称新建文件…"))
                                                            .on_click(move |_, w, cx| {
                                                                let _ =
                                                                    other.update(cx, |s, cx| {
                                                                        s.begin_create(
                                                                            Dialog::NewFile,
                                                                            &base,
                                                                            w,
                                                                            cx,
                                                                        )
                                                                    });
                                                            }),
                                                    )
                                                    .when(can_rename, |m| {
                                                        let file = path.clone();
                                                        let project = root.clone();
                                                        m.item(
                                                            PopupMenuItem::new(tr("重命名…"))
                                                                .on_click(move |_, w, cx| {
                                                                    let _ = rename.update(
                                                                        cx,
                                                                        |s, cx| {
                                                                            s.begin_rename(
                                                                                &project, &file, w,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                        )
                                                    })
                                                    .item(
                                                        PopupMenuItem::new(tr("新建文件夹…"))
                                                            .on_click(move |_, w, cx| {
                                                                let _ =
                                                                    folder.update(cx, |s, cx| {
                                                                        s.begin_create(
                                                                            Dialog::NewFolder,
                                                                            &parent,
                                                                            w,
                                                                            cx,
                                                                        )
                                                                    });
                                                            }),
                                                    )
                                                    .separator()
                                                } else {
                                                    m
                                                };
                                                source_tools::file_menu(
                                                    m,
                                                    &root,
                                                    &path,
                                                    path_style,
                                                    reveal.clone(),
                                                )
                                            }),
                                    )
                                    .into_any_element()
                            })
                            .collect()
                    }),
                )
                .map(|list| {
                    viewport::scroll_list(
                        "files-scroll",
                        list,
                        if self.page == Page::Code {
                            &self.reading.tree_scroll
                        } else if self.page == Page::Stashes {
                            &self.drawers.stash_files_scroll
                        } else {
                            &self.review_scroll
                        },
                    )
                })
                .flex_1()
                .min_h_0()
            })
            .when(self.page == Page::Changes && !compact, |d| {
                d.child(self.commit_box(cx))
            });
        pane.child(body)
            .when(
                matches!(
                    self.page,
                    Page::Code | Page::Changes | Page::History | Page::Stashes
                ),
                |d| d.child(self.drawer(false, cx)),
            )
            .when(
                matches!(self.page, Page::Changes | Page::History | Page::Stashes),
                |d| d.child(self.drawer(true, cx)),
            )
            .into_any_element()
    }
    pub(super) fn locate_selected(&mut self, cx: &App) {
        let Some(path) = self.selected.clone().filter(|p| !p.is_absolute()) else {
            return;
        };
        self.reveal_tree_path(&path, cx);
    }
    pub(super) fn reveal_tree_path(&mut self, path: &Path, cx: &App) {
        self.active_dirs().extend(parents(path));
        self.rebuild_active_tree(cx);
        let (tree, scroll) = if self.page == Page::Code {
            (&self.tree, &self.reading.tree_scroll)
        } else if self.page == Page::Stashes {
            (&self.comparison.tree, &self.drawers.stash_files_scroll)
        } else {
            (&self.comparison.tree, &self.review_scroll)
        };
        if let Some(i) = tree.iter().position(|e| e.path == path) {
            scroll.scroll_to_item(i, ScrollStrategy::Center);
        }
    }
    fn active_dirs(&mut self) -> &mut BTreeSet<PathBuf> {
        if self.page == Page::Code {
            &mut self.expanded
        } else {
            &mut self.comparison.expanded
        }
    }
    pub(super) fn expand_tree(&mut self, expand: bool, cx: &App) {
        let paths = if self.page == Page::Code {
            self.files.as_slice()
        } else {
            &self.compared_files
        };
        let mut dirs = BTreeSet::new();
        if expand {
            // Siblings share their entire ancestor chain. Do not collect (and
            // sort) an owned copy of every ancestor of every file.
            for path in paths.iter().chain(
                self.tree_info
                    .folders
                    .iter()
                    .filter(|_| self.page == Page::Code),
            ) {
                for parent in path.ancestors().skip(1) {
                    if parent.as_os_str().is_empty() || dirs.contains(parent) {
                        break;
                    }
                    dirs.insert(parent.to_owned());
                }
            }
        }
        *self.active_dirs() = dirs;
        self.release_memory_at = Some(cx.background_executor().now() + Duration::from_secs(5));
        self.rebuild_active_tree(cx);
    }
    fn rebuild_active_tree(&mut self, cx: &App) {
        if self.page == Page::Code {
            self.rebuild_tree(cx)
        } else {
            self.rebuild_review_tree(cx)
        }
    }
    pub(super) fn rebuild_review_tree(&mut self, cx: &App) {
        let query = self.path_filter(&self.active_path_filter().read(cx).value());
        self.comparison.tree =
            tree_entries(&self.compared_files, &self.comparison.expanded, &query);
    }
    pub(super) fn rename_in_tree(
        &mut self,
        old: &Path,
        new: &Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = Arc::make_mut(&mut self.files);
        if let Ok(i) = files.binary_search_by(|p| p.as_path().cmp(old)) {
            files.remove(i);
        }
        if let Err(i) = files.binary_search_by(|p| p.as_path().cmp(new)) {
            files.insert(i, new.to_owned());
        }
        self.refresh_text_index();
        let query = self.path_filter(&self.filter.read(cx).value());
        if !new.to_string_lossy().to_lowercase().contains(&query) {
            self.expanded.extend(parents(new));
            self.filter.update(cx, |r, cx| r.set_value("", w, cx));
        }
        self.rebuild_tree(cx);
        self.refresh_tree_info(cx);
    }
    pub(super) fn path_filter(&self, raw: &str) -> String {
        let raw = raw.trim().trim_matches('"');
        let path = Path::new(raw.strip_prefix("file://").unwrap_or(raw));
        self.root
            .as_ref()
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(path)
            .to_string_lossy()
            .trim_start_matches("./")
            .to_lowercase()
    }
    pub(super) fn rebuild_tree(&mut self, cx: &App) {
        let query = self.path_filter(&self.filter.read(cx).value());
        let rows = self
            .tree_info
            .rows(&self.files, &self.expanded, &query, &self.settings);
        self.filter_cursor = if query.is_empty() {
            None
        } else {
            self.filter_cursor
                .and_then(|i| self.tree.get(i))
                .and_then(|old| rows.iter().position(|r| !r.directory && r.path == old.path))
                .or_else(|| rows.iter().position(|r| !r.directory))
        };
        self.tree = rows;
    }
}
fn parents(path: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    path.ancestors()
        .skip(1)
        .filter(|a| !a.as_os_str().is_empty())
        .map(Path::to_path_buf)
}
fn tree_entries(
    files: &[PathBuf],
    expanded: &BTreeSet<PathBuf>,
    query: &str,
) -> Arc<Vec<TreeEntry>> {
    let mut entries = std::collections::BTreeMap::new();
    for file in files {
        if !query.is_empty() && !file.to_string_lossy().to_lowercase().contains(query) {
            continue;
        }
        // Borrow paths from the inventory and stop at the outermost closed
        // directory. Path::ancestors walks from the leaf to the root.
        let mut visible = file.as_path();
        for p in file
            .ancestors()
            .skip(1)
            .take_while(|p| !p.as_os_str().is_empty())
        {
            if query.is_empty() && !expanded.contains(p) {
                visible = p;
            }
        }
        entries.insert(visible, visible != file);
        for p in visible
            .ancestors()
            .skip(1)
            .take_while(|p| !p.as_os_str().is_empty())
        {
            entries.insert(p, true);
        }
    }
    Arc::new(
        entries
            .into_iter()
            .map(|(path, directory)| TreeEntry {
                label: None,
                depth: path.components().count().saturating_sub(1),
                path: path.to_owned(),
                directory,
            })
            .collect(),
    )
}
fn crosshair(color: Hsla) -> impl IntoElement {
    div()
        .relative()
        .size(px(15.))
        .child(
            div()
                .absolute()
                .inset(px(2.))
                .border_1()
                .border_color(color)
                .rounded_full(),
        )
        .children(
            [
                (7., 0., 1., 5.),
                (7., 10., 1., 5.),
                (0., 7., 5., 1.),
                (10., 7., 5., 1.),
            ]
            .map(|(x, y, w, h)| {
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .bg(color)
            }),
        )
}
impl Workspace {
    pub(super) fn change_counts(&self) -> (usize, usize) {
        let Some(snapshot) = &self.snapshot else {
            return (0, 0);
        };
        let count = |staged| {
            snapshot
                .changes
                .iter()
                .filter(|c| c.in_scope(staged))
                .count()
        };
        (count(false), count(true))
    }
    pub(super) fn commit_ready(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| {
            s.changes.iter().any(|c| c.in_scope(true)) && !s.changes.iter().any(|c| c.conflicted())
        })
    }
    pub(super) fn empty_changes(&self, cx: &mut Context<Self>) -> AnyElement {
        let (work, index) = self.change_counts();
        let other = if self.staged { work } else { index };
        let title = if work + index == 0 {
            tr("工作树干净")
        } else if self.staged {
            tr("暂存区为空")
        } else {
            tr("没有未暂存的改动")
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(gpui_component::Icon::new(IconName::CircleCheck).text_color(cx.theme().primary))
            .child(div().font_weight(FontWeight::MEDIUM).child(title))
            .when(other > 0, |d| {
                d.child(
                    text_button("other-changes")
                        .label(tf!(
                            "查看{}的 {other} 个文件",
                            "View {} ({other})",
                            if self.staged {
                                tr("未暂存")
                            } else {
                                tr("已暂存")
                            }
                        ))
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.staged = !s.staged;
                            s.clear_status_filter();
                            s.changes_filter.update(cx, |i, cx| i.set_value("", w, cx));
                            s.select_change(cx)
                        })),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{BTreeSet, PathBuf, tree_entries};
    #[test]
    fn directory_filter_includes_ancestors_without_expanding_siblings() {
        let files = ["src/a/mod.rs", "src/b/mod.rs", "doc.txt"].map(PathBuf::from);
        let dirs = BTreeSet::from([PathBuf::from("src")]);
        assert_eq!(tree_entries(&files, &dirs, "").len(), 4);
        let rows = tree_entries(&files, &dirs, "a/mod");
        assert_eq!(rows.len(), 3);
        assert!(rows[0].directory && rows[1].directory);
        assert_eq!(rows[2].path, files[0]);
        assert_eq!(rows[2].depth, 2);
    }
}
