use super::*;
use gpui_component::{Icon, menu::ContextMenuExt};

fn tool(id: &'static str, icon: impl Into<Icon>, title: impl Into<SharedString>) -> Button {
    Button::new(id)
        .debug_selector(move || id.into())
        .ghost()
        .small()
        .icon(icon)
        .tooltip(title)
}

// This is the address in the user's config, not a DNS lookup or a guess
// based on the remote home directory. OpenSSH may apply additional rules.
fn host_endpoint(host: &Host) -> String {
    let mut name = host.hostname.replace("%h", &host.alias);
    if name.is_empty() || name.contains(['%', '$']) || name.chars().any(char::is_control) {
        name.clone_from(&host.alias);
    }
    if name.parse::<std::net::Ipv6Addr>().is_ok() {
        name = format!("[{name}]");
    }
    if !host.user.is_empty() && !host.user.chars().any(char::is_control) {
        name = format!("{}@{name}", host.user);
    }
    if let Ok(port) = host.port.parse::<u16>() {
        name.push_str(&format!(":{port}"));
    }
    name
}

impl BrowserState {
    pub(super) fn endpoint(&self) -> Option<String> {
        self.hosts
            .iter()
            .find(|h| h.alias == self.alias)
            .map(host_endpoint)
    }
}

impl tree::Row {
    pub(super) fn tooltip(&self, details: bool) -> String {
        if !details {
            return self.path.clone();
        }
        let modified = self
            .modified
            .and_then(|t| chrono::DateTime::from_timestamp(t.into(), 0))
            .map(Into::into);
        file_tree::file_tooltip(self.path.clone(), self.size, modified)
    }
}

fn strip(cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .h(px(43.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(cx.theme().border)
}

impl Browser {
    fn connection_status(&self, cx: &App) -> Div {
        let (color, label) = if self.online() {
            (cx.theme().success, tr("已连接"))
        } else if self.busy.is_some() {
            (cx.theme().warning, tr("连接中"))
        } else {
            (cx.theme().muted_foreground, tr("已断开"))
        };
        div()
            .debug_selector(|| "ssh-connection-status".into())
            .flex()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .child(div().size(px(7.)).rounded_full().bg(color))
            .child(label)
    }

    fn connection_controls(&self, cx: &Context<Self>) -> Div {
        let online = self.online();
        let locked = self.busy.is_some();
        let (icon, title) = if online {
            (
                Icon::default().path("icons/alula-disconnect.svg"),
                tr("断开连接"),
            )
        } else if locked {
            (Icon::new(IconName::Close), tr("取消连接"))
        } else {
            (Icon::new(IconName::ArrowLeft), tr("主机列表"))
        };
        div()
            .debug_selector(|| "ssh-toolbar".into())
            .flex()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .when(online, |d| {
                let owner = self.owner.upgrade().expect("SSH tab owner");
                d.child(
                    owner
                        .read(cx)
                        .terminal_button(self.terminal.visible, tr("在当前 SSH 主机打开终端"))
                        .disabled(!self.can_open_terminal())
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(ToggleTerminal), cx)),
                )
                .child(
                    tool(
                        "ssh-upload",
                        Icon::default().path("icons/alula-upload.svg"),
                        format!(
                            "{} · {}",
                            tr("上传文件"),
                            tr("上传到当前目录，不覆盖同名文件")
                        ),
                    )
                    .disabled(locked)
                    .on_click(cx.listener(|s, _, w, cx| s.begin_upload(None, w, cx))),
                )
            })
            .when(!online && !locked, |d| {
                d.child(
                    tool("ssh-reconnect", refresh_icon(), tr("重新连接")).on_click(
                        cx.listener(|s, _, w, cx| s.connect(s.state.alias.clone(), w, cx)),
                    ),
                )
            })
            .child(
                tool("ssh-end", icon, title).on_click(cx.listener(|s, _, w, cx| {
                    if s.has_active_work(cx) || s.online() && s.busy.is_some() {
                        s.confirm(Confirm::Leave, w, cx)
                    } else {
                        s.leave(w, cx)
                    }
                })),
            )
    }

    fn host_row(&self, index: usize, active: bool, cx: &Context<Self>) -> AnyElement {
        let h = &self.state.hosts[index];
        let alias = h.alias.clone();
        let info = host_endpoint(h);
        let tip = format!("{alias} · {info}");
        div()
            .id(("ssh-host", index))
            .debug_selector(|| format!("ssh-host-{index}"))
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .h(px(55.))
            .px_2()
            .cursor_pointer()
            .rounded_md()
            .when(active, |d| d.bg(cx.theme().primary.opacity(0.12)))
            .when(!active, |d| d.hover(|d| d.bg(cx.theme().accent)))
            .child(
                crate::ui::ssh_host_icon()
                    .small()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                div()
                    .when(active, |d| {
                        d.debug_selector(|| format!("ssh-host-picked-{index}"))
                    })
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(alias.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(info),
                    ),
            )
            .child(
                Icon::new(IconName::ChevronRight)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            )
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| s.connect(alias.clone(), w, cx)))
            .into_any_element()
    }

    fn entry_row(&self, line: usize, index: usize, active: bool, cx: &Context<Self>) -> AnyElement {
        let s = &self.state;
        let entry = &s.entries[index];
        let path = entry.path.clone();
        let folder = s.folder(entry);
        let project = self.owner.upgrade().expect("SSH tab owner");
        let settings = &project.read(cx).settings;
        let indent = settings.tree_indent.clamp(10, 22) as f32;
        let depth = entry.depth.min((145. / indent) as usize);
        let label = basename(&path).to_owned();
        let file = Path::new(&entry.path);
        let dirty = self
            .documents
            .iter()
            .any(|doc| doc.path == path && doc.dirty);
        let tip = entry.tooltip(!folder && settings.tree_details);
        let row = div()
            .id(("ssh-open", index))
            .debug_selector(|| format!("ssh-open-{line}"))
            .h(px(if settings.compact_rows { 23. } else { 27. }))
            .w_full()
            .relative()
            .children(file_tree::tint(file, "ssh", line, cx))
            .when(settings.tree_guides, |d| {
                d.children((0..depth).map(|n| {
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
            .pl(px(10. + depth as f32 * indent))
            .pr_2()
            .text_sm()
            .cursor_pointer()
            .when(active, |d| d.bg(cx.theme().primary.opacity(0.12)))
            .when(!active, |d| d.hover(|d| d.bg(cx.theme().accent)))
            .when(self.can_upload(), |d| {
                let dir = if folder {
                    entry.path.clone()
                } else {
                    parent(&entry.path).to_owned()
                };
                d.drag_over::<ExternalPaths>(|d, _, _, cx| {
                    d.bg(cx.theme().primary.opacity(0.12))
                        .border_1()
                        .border_color(cx.theme().primary)
                })
                .on_drop(cx.listener(move |s, paths: &ExternalPaths, w, cx| {
                    s.drop_upload(paths, Some(dir.clone()), w, cx)
                }))
            })
            .child(
                div()
                    .w(px(16.))
                    .flex_shrink_0()
                    .text_color(cx.theme().muted_foreground)
                    .child(if entry.expanded {
                        "▾"
                    } else if folder {
                        "▸"
                    } else {
                        ""
                    }),
            )
            .when(settings.file_icons, |d| {
                d.child(if entry.kind == Kind::Link {
                    Icon::new(IconName::ExternalLink)
                        .small()
                        .text_color(cx.theme().muted_foreground)
                        .into_any_element()
                } else if folder {
                    Icon::new(if entry.expanded {
                        IconName::FolderOpen
                    } else {
                        IconName::Folder
                    })
                    .small()
                    .text_color(cx.theme().muted_foreground)
                    .into_any_element()
                } else {
                    tabs::badge(file, cx)
                })
            })
            .child(
                file_tree::label(label)
                    .ml_1()
                    .flex_1()
                    .debug_selector(|| format!("ssh-file-name-{line}")),
            )
            .when(dirty, |d| d.child(tabs::unsaved_dot(cx)))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| s.select_entry(index, w, cx)));

        enum Action {
            Download,
            Copy,
            Rename,
            Delete,
        }
        let owner = cx.weak_entity();
        let command = move |id, title, hint, action| {
            let owner = owner.clone();
            let path = path.clone();
            source_tools::command(id, title, hint).on_click(move |_, w, cx| {
                let _ = owner.update(cx, |s, cx| {
                    if s.busy.is_some() || s.modal.is_some() {
                        return;
                    }
                    let Some(index) = s.state.entries.iter().position(|e| e.path == path) else {
                        return;
                    };
                    match action {
                        Action::Download => s.download(path.clone(), None, cx),
                        Action::Copy => {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()))
                        }
                        Action::Rename => s.manage(index, false, w, cx),
                        Action::Delete => s.manage(index, true, w, cx),
                    }
                });
            })
        };
        // ContextMenu uses a fixed ID. Scope it per row as in the local file tree
        // so visible siblings never paint the same popup on top of each other.
        div()
            .id(("ssh-row", index))
            .when(active, |d| {
                d.debug_selector(|| format!("ssh-picked-{line}"))
            })
            .w_full()
            .child(row.context_menu(move |menu, _, _| {
                menu.when(!folder, |m| {
                    m.item(command(
                        "ssh-menu-download",
                        tr("下载…"),
                        "",
                        Action::Download,
                    ))
                })
                .item(command(
                    "ssh-menu-copy",
                    tr("复制路径"),
                    tr("绝对路径"),
                    Action::Copy,
                ))
                .separator()
                .item(command(
                    "ssh-menu-rename",
                    tr("重命名…"),
                    "",
                    Action::Rename,
                ))
                .item(command("ssh-menu-delete", tr("删除…"), "", Action::Delete))
            }))
            .into_any_element()
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let owner = self.owner.upgrade().expect("SSH tab owner");
        let shortcuts = &owner.read(cx).shortcut_runtime;
        let state = &self.state;
        let choose = state.alias.is_empty();
        let disabled = self.busy.is_some() || !choose && !self.online();
        let count = state.visible.len();
        let list = uniform_list(
            "ssh-list",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, w, cx| {
                let cursor = s
                    .state
                    .filter_cursor
                    .filter(|_| s.filter.read(cx).focus_handle(cx).is_focused(w));
                range
                    .filter_map(|i| {
                        let index = *s.state.visible.get(i)?;
                        Some(if s.state.alias.is_empty() {
                            s.host_row(index, cursor == Some(i), cx)
                        } else {
                            let active = match cursor {
                                Some(line) => line == i,
                                None => {
                                    s.state.selected.as_ref() == Some(&s.state.entries[index].path)
                                }
                            };
                            s.entry_row(i, index, active, cx)
                        })
                    })
                    .collect::<Vec<_>>()
            }),
        );
        div()
            .debug_selector(|| "ssh-sidebar".into())
            .flex()
            .flex_col()
            .size_full()
            .child(
                strip(cx)
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(if choose {
                                tr("SSH 主机")
                            } else {
                                tr("远程文件")
                            }),
                    )
                    .when(choose, |d| {
                        d.child(
                            tool("ssh-new-host", IconName::Plus, tr("添加 SSH 主机"))
                                .disabled(disabled)
                                .on_click(cx.listener(|s, _, w, cx| s.add_host(w, cx))),
                        )
                    })
                    .when(!choose, |d| {
                        d.child(
                            tool("ssh-new-file", IconName::File, tr("新建文件"))
                                .disabled(disabled)
                                .on_click(
                                    cx.listener(|s, _, w, cx| {
                                        s.begin_name(NameAction::File, w, cx)
                                    }),
                                ),
                        )
                        .child(
                            tool("ssh-new-folder", IconName::Folder, tr("新建文件夹"))
                                .disabled(disabled)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.begin_name(NameAction::Directory, w, cx)
                                })),
                        )
                        .child(
                            tool(
                                "ssh-hidden",
                                if state.show_hidden {
                                    IconName::Eye
                                } else {
                                    IconName::EyeOff
                                },
                                tr("显示隐藏文件"),
                            )
                            .selected(state.show_hidden)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.state.show_hidden = !s.state.show_hidden;
                                s.rebuild_tree(cx);
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        tool(
                            "ssh-refresh",
                            refresh_icon(),
                            shortcuts.hint("refresh", tr("刷新")),
                        )
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
                    ),
            )
            .when(!choose, |d| {
                d.child(
                    div()
                        .flex()
                        .w_full()
                        .flex_shrink_0()
                        .gap_1()
                        .px_2()
                        .pt_2()
                        .items_center()
                        .child(
                            tool("ssh-up", IconName::ArrowUp, tr("上级目录"))
                                .disabled(disabled || state.dir == "/")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.list(parent(&s.state.dir).into(), cx)
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .debug_selector(|| "ssh-path".into())
                                .child(
                                    Input::new(&self.location)
                                        .small()
                                        .flex_1()
                                        .min_w_0()
                                        .disabled(disabled),
                                ),
                        )
                        .child(
                            tool("ssh-go", IconName::ArrowRight, tr("前往目录"))
                                .disabled(disabled)
                                .on_click(cx.listener(|s, _, _, cx| s.go(cx))),
                        )
                        .child(
                            text_button("ssh-home")
                                .debug_selector(|| "ssh-home".into())
                                .ghost()
                                .label("~")
                                .tooltip(tr("主目录"))
                                .disabled(disabled)
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.list(s.state.home.clone(), cx)),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .w_full()
                    .flex_shrink_0()
                    .p_2()
                    .debug_selector(|| "ssh-filter".into())
                    .child(
                        Input::new(&self.filter)
                            .small()
                            .flex_1()
                            .min_w_0()
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true),
                    ),
            )
            .child(div().flex_1().min_h_0().px_1().when_else(
                count == 0,
                |d| {
                    d.child(
                        div()
                            .p_3()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.busy.is_some() {
                                ""
                            } else if !choose && !self.online() {
                                tr("已断开")
                            } else if !self.filter.read(cx).value().is_empty() {
                                tr("没有匹配结果")
                            } else if choose {
                                tr("暂无 SSH 主机")
                            } else {
                                tr("此目录为空")
                            }),
                    )
                },
                |d| d.child(viewport::scroll_list("ssh-scroll", list, &state.scroll).size_full()),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px_3()
                    .text_xs()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(if choose {
                        format!("~/.ssh/config  ·  {count}")
                    } else {
                        tf!("{count} 项", "{count} items")
                    }),
            )
    }

    fn empty_editor(&self, cx: &Context<Self>) -> Div {
        let hosts = self.state.alias.is_empty();
        let (title, detail) = if hosts {
            (tr("SSH 远程文件"), tr("从左侧选择主机，或添加新连接"))
        } else if self.online() {
            (
                tr("选择远程文件"),
                tr("打开文件以查看或编辑，也可拖入本地文件上传到当前目录"),
            )
        } else if self.busy.is_some() {
            (tr("正在连接主机…"), tr("等待 SSH 完成身份验证。"))
        } else {
            (tr("连接已断开"), tr("可重新连接，或返回主机列表。"))
        };
        div()
            .flex_1()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(rems(28.))
                    .px_3()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .gap_3()
                    .child(
                        (if hosts {
                            crate::ui::ssh_host_icon()
                        } else {
                            Icon::new(IconName::FolderOpen)
                        })
                        .large()
                        .text_color(cx.theme().primary),
                    )
                    .child(
                        prompt::heading()
                            .debug_selector(|| "ssh-empty-title".into())
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                div()
                                    .debug_selector(|| "ssh-empty-detail".into())
                                    .text_sm()
                                    .child(detail),
                            )
                            .when(hosts, |d| {
                                d.child(
                                    div()
                                        .debug_selector(|| "ssh-empty-source".into())
                                        .text_xs()
                                        .child(tr("主机列表来自本机 ~/.ssh/config")),
                                )
                            }),
                    )
                    .when(hosts, |d| {
                        d.child(
                            action_button("ssh-add")
                                .debug_selector(|| "ssh-add".into())
                                .primary()
                                .icon(IconName::Plus)
                                .label(tr("添加 SSH 主机"))
                                .disabled(self.busy.is_some())
                                .on_click(cx.listener(|s, _, w, cx| s.add_host(w, cx))),
                        )
                    }),
            )
    }

    fn editor(&self, cx: &Context<Self>) -> Div {
        let Some(doc) = self.documents.get(self.active) else {
            return self.empty_editor(cx);
        };
        let owner = self.owner.upgrade().expect("SSH tab owner");
        let project = owner.read(cx);
        let full = project.settings.full_tab_names;
        let mut titles = self.tab_titles.borrow_mut();
        let titles = titles.for_paths(self.documents.iter().map(|d| Path::new(&d.path)));
        let active = self.active;
        let scroll = self.file_tabs_scroll.clone();
        let layout = move |scroll: &ScrollHandle| {
            let tab = scroll.bounds_for_item(active)?;
            let strip = scroll.bounds();
            Some((tab.left() - strip.left(), tab.size.width, strip.size.width))
        };
        let previous = layout(&scroll);
        let tabs = div()
            .on_children_prepainted(move |_, w, cx| {
                // A wider title or narrower sidebar split can clip the close
                // button. Unchanged geometry preserves manual scrolling.
                let Some((x, width, available)) = layout(&scroll) else {
                    return;
                };
                let left = x + scroll.offset().x;
                if previous != Some((x, width, available))
                    && (left < px(0.) || left + width > available)
                {
                    scroll.scroll_to_item(active);
                    let view = w.current_view();
                    cx.defer(move |cx| cx.notify(view));
                }
            })
            .id("ssh-tabs")
            .flex()
            .overflow_x_scroll()
            .track_scroll(&self.file_tabs_scroll)
            .min_w_0()
            .flex_1()
            .h_full()
            .items_center()
            .children(self.documents.iter().enumerate().map(|(i, d)| {
                let active = i == self.active;
                let path = d.path.clone();
                let title = tabs::display_title(&titles[i], full);
                tabs::strip_tab(("ssh-document", i), active, cx)
                    .max_w_full()
                    .min_w_0()
                    .gap_1()
                    .pl_2()
                    .when(d.dirty, |tab| tab.child(tabs::unsaved_dot(cx)))
                    .child(
                        div()
                            .id(("ssh-tab-name", i))
                            .debug_selector(|| format!("ssh-tab-{i}"))
                            .h_full()
                            .flex()
                            .items_center()
                            .min_w_0()
                            .cursor_pointer()
                            .when(project.settings.file_icons, |name| {
                                name.gap_1().child(tabs::badge(Path::new(&d.path), cx))
                            })
                            .child(
                                div()
                                    .debug_selector(|| format!("ssh-tab-title-{i}-{title}"))
                                    .min_w_0()
                                    .when(!full, |name| name.max_w(px(390.)))
                                    .truncate()
                                    .child(title),
                            )
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, w, cx| s.activate(i, w, cx))),
                    )
                    .child(
                        Button::new(("ssh-tab-close", i))
                            .debug_selector(|| format!("ssh-close-{i}"))
                            .ghost()
                            .xsmall()
                            .flex_shrink_0()
                            .icon(IconName::Close)
                            .disabled(self.busy.is_some())
                            .tooltip(if active {
                                project.shortcut_runtime.hint("closeFile", tr("关闭"))
                            } else {
                                tr("关闭").to_owned()
                            })
                            .on_click(cx.listener(move |s, _, w, cx| s.close_tab(i, w, cx))),
                    )
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .child(strip(cx).pl_0().child(tabs))
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .px_3()
                    .h(px(31.))
                    .child(div().flex_1().truncate().child(doc.path.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_1()
                    .debug_selector(|| "ssh-editor".into())
                    .child(
                        Input::new(&doc.editor)
                            .h_full()
                            .appearance(false)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(self.font_size))
                            .disabled(doc.readonly || !doc.editing),
                    ),
            )
    }

    fn file_controls(&self, doc: &Document, cx: &Context<Self>) -> Div {
        let locked = self.busy.is_some() || !self.online();
        let owner = self.owner.upgrade().expect("SSH tab owner");
        let project = owner.read(cx);
        let lock_tip = if doc.readonly {
            tr("符号链接 · 只读").to_owned()
        } else {
            project.shortcut_runtime.hint(
                "toggleEdit",
                if doc.editing {
                    tr("可编辑 · 锁定为只读")
                } else {
                    tr("只读 · 解锁当前文件")
                },
            )
        };
        let hint = if doc.readonly {
            tr("符号链接 · 只读")
        } else if !doc.editing {
            tr("只读")
        } else if doc.dirty {
            tr("未保存")
        } else {
            tr("可编辑")
        };
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap_1()
            .child(hint)
            .child("UTF-8")
            .child(
                source_tools::editor_lock_button("ssh-toggle-edit", doc.editing, lock_tip, cx)
                    .disabled(doc.readonly || self.busy.is_some())
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_edit(w, cx))),
            )
            .child(
                tool("ssh-reload", IconName::Undo2, tr("从远程重新加载"))
                    .disabled(locked)
                    .on_click(cx.listener(|s, _, w, cx| s.reload(w, cx))),
            )
            .child(
                tool(
                    "ssh-download",
                    Icon::default().path("icons/alula-download.svg"),
                    tr("另存本地副本"),
                )
                .disabled(self.busy.is_some())
                .on_click(cx.listener(|s, _, _, cx| {
                    if let Some(doc) = s.documents.get(s.active) {
                        s.download(doc.path.clone(), Some(doc.bytes(cx)), cx);
                    }
                })),
            )
            .child(
                tool(
                    "ssh-save",
                    Icon::default().path("icons/alula-save.svg"),
                    project.shortcut_runtime.hint("saveFile", tr("保存到远程")),
                )
                .disabled(locked || !doc.editing || !doc.dirty || doc.readonly)
                .on_click(cx.listener(|s, _, _, cx| s.save(cx))),
            )
    }

    fn status(&self, cx: &Context<Self>) -> Div {
        let error = !self.error.is_empty();
        let text = if error {
            self.error.clone()
        } else if let Some(progress) = &self.busy {
            if self.progress > 0 {
                format!("{progress}  ·  {}", size_label(self.progress))
            } else if self.notice.is_empty() {
                progress.clone()
            } else {
                format!("{progress}  ·  {}", self.notice)
            }
        } else if !self.notice.is_empty() {
            self.notice.clone()
        } else if self.online() {
            format!("SFTP  ·  {}", self.state.target_dir())
        } else {
            tr("使用系统 OpenSSH").to_owned()
        };
        let tip = text.clone();
        content::status_bar(cx)
            .debug_selector(|| "ssh-footer".into())
            .flex_shrink_0()
            .gap_2()
            .when(error, |d| d.h(gpui::auto()).min_h(px(28.)))
            .when(!self.state.alias.is_empty(), |d| {
                d.child(self.connection_status(cx))
            })
            .when_some(self.state.endpoint(), |d, address| {
                let alias = &self.state.alias;
                let tip = tf!(
                    "SSH 配置 · {alias} · {address}",
                    "SSH config · {alias} · {address}"
                );
                d.child(
                    div()
                        .id("ssh-endpoint")
                        .debug_selector(|| "ssh-endpoint".into())
                        .flex()
                        .items_center()
                        .gap_1()
                        .max_w(relative(0.35))
                        .flex_shrink_0()
                        .child(ssh_host_icon().small())
                        .child(div().min_w_0().truncate().child(address))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        }),
                )
                .child(div().w(px(1.)).h(px(14.)).bg(cx.theme().border))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .text_color(if error {
                        cx.theme().danger
                    } else {
                        cx.theme().muted_foreground
                    })
                    .when(error, |d| {
                        d.child(Icon::new(IconName::TriangleAlert).small())
                    })
                    .child(
                        div()
                            .id("ssh-status")
                            .debug_selector(|| "ssh-status".into())
                            .flex_1()
                            .min_w_0()
                            .when_else(error, |d| d.line_clamp(3), |d| d.truncate())
                            .child(text)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            }),
                    )
                    .when(error, |d| {
                        d.child(tool("ssh-dismiss", IconName::Close, tr("关闭")).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.error.clear();
                                cx.notify()
                            }),
                        ))
                    }),
            )
            .when_some(self.documents.get(self.active), |d, doc| {
                d.child(self.file_controls(doc, cx))
                    .child(div().w(px(1.)).h(px(14.)).bg(cx.theme().border))
            })
            .when(!self.state.alias.is_empty(), |d| {
                d.child(self.connection_controls(cx))
            })
    }
}

impl Render for Browser {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.upgrade().expect("SSH tab owner");
        let width = owner.read(cx).settings.ssh_sidebar_width;
        let right = owner.read(cx).settings.terminal_right;
        let reduced = owner.read(cx).reduced_motion();
        let now = cx.background_executor().now();
        self.motion
            .terminal_frame(self.terminal.visible, reduced, now, w);
        self.motion
            .sidebar_frame(!self.sidebar_hidden, reduced, now, w);
        let view = self.owner.clone();
        let panels = self.motion.panels(
            "ssh-content",
            width,
            self.sidebar(cx).into_any_element(),
            self.editor(cx)
                .debug_selector(|| "ssh-body".into())
                .into_any_element(),
            cx,
            move |width, cx| {
                let _ = view.update(cx, |s, cx| {
                    s.settings.ssh_sidebar_width = width;
                    s.save_settings();
                    cx.notify();
                });
            },
        );
        let panels = self
            .motion
            .with_terminal(&self.terminal, panels, right, w, cx);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .when(self.can_upload(), |d| {
                d.drag_over::<ExternalPaths>(|d, _, _, cx| {
                    d.border_2().border_color(cx.theme().primary)
                })
                .on_drop(
                    cx.listener(|s, paths: &ExternalPaths, w, cx| {
                        s.drop_upload(paths, None, w, cx)
                    }),
                )
            })
            .child(div().flex_1().min_h_0().child(panels))
            .child(self.status(cx))
    }
}
