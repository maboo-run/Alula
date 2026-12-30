use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::menu::ContextMenuExt;

#[derive(Clone)]
pub(super) struct TreeFile(pub u64, pub PathBuf);
pub(super) mod drag;
mod list;
pub(super) mod right;

// Keep the last active slot with the project. Collapsing the tree replaces
// the split container, which would discard window-local element state.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct ActiveTabLayout {
    index: usize,
    start: Pixels,
    length: Pixels,
    viewport: Pixels,
    vertical: bool,
}

pub(super) struct DragLabel(pub PathBuf);
impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .px_2()
            .py_1()
            .text_sm()
            .shadow_sm()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .child(filename(
                &self.0.file_name().unwrap_or_default().to_string_lossy(),
                32,
            ))
    }
}

pub(super) fn unsaved_dot(cx: &App) -> Div {
    div()
        .size(px(6.))
        .flex_shrink_0()
        .rounded_full()
        .bg(cx.theme().primary)
}

fn tab_filename(id: (&'static str, usize), status: Option<char>, is_dark: bool) -> Stateful<Div> {
    let title = div().id(id);
    let Some(mark) = status else {
        return title;
    };
    // Keep the filename legible on both the hover tint and the active tab background.
    let (label, light, dark) = match mark {
        'A' | '?' | 'C' => (tr("新增"), 0x0b6e48, 0x71e7a5),
        '!' => (tr("冲突"), 0xb13532, 0xffbcb9),
        'D' => (tr("已删除"), 0xb13532, 0xffbcb9),
        'R' => (tr("改名"), 0x714aa7, 0xd9c3ff),
        _ => (tr("修改"), 0x1f60b0, 0x9ad4ff),
    };
    title
        .text_color(rgb(if is_dark { dark } else { light }))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
}

// One hit area and one background for both the caption and the close control.
pub(super) fn strip_tab(id: (&'static str, usize), active: bool, cx: &App) -> Stateful<Div> {
    tab_button(id, active, false, cx)
}

fn tab_button(id: (&'static str, usize), active: bool, vertical: bool, cx: &App) -> Stateful<Div> {
    let project = matches!(
        id.0,
        "project" | "ssh-project" | "local-workspace" | "changelog"
    );
    div()
        .debug_selector(|| format!("{}-{}", id.0, id.1))
        .id(id)
        .flex()
        .items_center()
        .flex_shrink_0()
        .rounded_md()
        .h(px(29.))
        .px_1()
        .text_sm()
        .cursor_pointer()
        .when(active && project, |d| {
            d.bg(cx.theme().primary.opacity(0.13))
        })
        .when(active && !project, |d| {
            d.relative()
                .bg(cx.theme().tab_active)
                .text_color(cx.theme().tab_active_foreground)
                .child(
                    div()
                        .debug_selector(|| "active-tab-line".into())
                        .absolute()
                        .when(vertical, |d| {
                            d.left_0().top(px(4.)).bottom(px(4.)).w(px(2.))
                        })
                        .when(!vertical, |d| {
                            d.left(px(5.)).right(px(5.)).bottom_0().h(px(2.))
                        })
                        .rounded_full()
                        .bg(cx.theme().primary),
                )
        })
        .when(!active, |d| d.hover(|d| d.bg(cx.theme().accent)))
}

// Preserve the extension and suffix that distinguish generated and test files.
pub(super) fn filename(name: &str, budget: usize) -> String {
    let len = name.chars().count();
    if len <= budget || budget < 4 {
        return name.to_owned();
    }
    let suffix = (budget / 2).min(16);
    let mut result = name.chars().take(budget - suffix - 1).collect::<String>();
    result.push('…');
    result.extend(name.chars().skip(len - suffix));
    result
}

// Compare paths once per list change, not once per tab per animation frame.
#[derive(Default)]
pub(super) struct Titles {
    paths: Vec<PathBuf>,
    labels: Vec<String>,
}
impl Titles {
    pub(super) fn for_paths<'a>(
        &mut self,
        paths: impl Iterator<Item = &'a Path> + Clone,
    ) -> &[String] {
        if !self.paths.iter().map(PathBuf::as_path).eq(paths.clone()) {
            self.paths = paths.map(Path::to_owned).collect();
            self.labels = self
                .paths
                .iter()
                .map(|p| tab_title(p, &self.paths))
                .collect();
        }
        &self.labels
    }
}

pub(super) fn display_title(title: &str, full: bool) -> String {
    if full {
        title.to_owned()
    } else {
        filename(title, 52)
    }
}

// Include just enough of the path to distinguish files in sibling modules,
// even when their immediate parent directories have the same name.
fn tab_title(path: &Path, paths: &[PathBuf]) -> String {
    #[cfg(test)]
    TITLE_LOOKUPS.update(|n| n + 1);
    path.ancestors()
        .skip(1)
        .filter_map(|parent| path.strip_prefix(parent).ok())
        .find(|suffix| {
            !paths
                .iter()
                .any(|other| other != path && other.ends_with(suffix))
        })
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
thread_local! {
    pub(super) static TITLE_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn badge(path: &Path, cx: &App) -> AnyElement {
    use alula_code::LanguageId::*;
    let (name, color) = match alula_code::LanguageId::detect(path) {
        Go => ("GO", 0x009bb5),
        Rust => ("RS", 0xcf712c),
        Java => ("JV", 0xd36c31),
        JavaScript => ("JS", 0xb38b0b),
        TypeScript | Tsx => ("TS", 0x317bc6),
        Thrift => ("TH", 0x5479b5),
        Vue => ("VUE", 0x26976c),
        C => ("C", 0x567ee0),
        Python => ("PY", 0x4087b9),
        Php => ("PHP", 0x8875c8),
        Markdown => ("MD", 0x7790a3),
        Xml => ("<>", 0xc47831),
        Html => ("HT", 0xe06537),
        Css => ("CSS", 0x447bc5),
        Json | Yaml | Toml => ("{}", 0x31977b),
        Shell => ("$", 0x33986d),
        Text => {
            return gpui_component::Icon::new(IconName::File)
                .small()
                .text_color(cx.theme().muted_foreground)
                .into_any_element();
        }
    };
    div()
        .w(px(22.))
        .flex_shrink_0()
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(color))
        .child(name)
        .into_any_element()
}

impl Workspace {
    pub(super) fn tab_state(&self, path: &Path) -> (bool, Option<char>) {
        let dirty = self.source_dirty(path);
        let git = self
            .snapshot
            .as_ref()
            .and_then(|_| self.sidebar_review.file_mark(path));
        (dirty, git.or(dirty.then_some('M')))
    }

    pub(super) fn open_from_tree(&mut self, path: PathBuf, keep: bool, cx: &mut Context<Self>) {
        if self.page != Page::Code {
            self.activate_review_file(path, self.staged, cx);
            return;
        }
        let mode = if keep || !self.settings.preview_on_click {
            TabOpen::Keep
        } else {
            TabOpen::Preview
        };
        if !self.settings.preview_on_click {
            self.reading.tabs.keep_preview();
        }
        if self.editing_conflict {
            self.open_merge_tab(path, None, cx);
            return;
        }
        if self.selected.as_ref() == Some(&path) && self.content_loaded {
            self.reading.tabs.open(&path, mode);
        } else {
            self.select_file(path, cx);
            self.reading.tab_mode = mode;
        }
        cx.notify();
    }

    pub(super) fn close_tab(&mut self, path: &Path, w: &mut Window, cx: &mut Context<Self>) {
        self.close_tabs(path, crate::tabs::Close::One, w, cx)
    }
    pub(super) fn trim_tabs(&mut self, active: &Path) {
        self.reading.tabs.trim(self.settings.tab_limit, |p| {
            p == active || self.tools.drafts.contains_key(p)
        });
    }

    pub(super) fn close_tabs(
        &mut self,
        path: &Path,
        mode: crate::tabs::Close,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tools.saving {
            self.warn_switch(tr("关闭文件"), cx);
            return;
        }
        if self.page != Page::Code && !self.editing_conflict {
            return;
        }
        let closing = self.reading.tabs.closing(path, mode);
        let dirty: Vec<_> = closing
            .iter()
            .filter(|p| self.source_dirty(p))
            .cloned()
            .collect();
        if dirty.is_empty() {
            self.finish_close(closing, cx);
            return;
        }
        if self.editing_conflict {
            self.status = tr("请切回源码标签处理未保存的修改").into();
            self.warn_toast(self.status.clone(), cx);
            return;
        }
        let message = dirty
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let key = self.session.key();
        self.tools.save_prompt = true;
        let answer = prompt::ask(
            w,
            PromptLevel::Critical,
            tr("关闭前保存修改？"),
            Some(&message),
            &[tr("取消"), tr("保存"), tr("放弃修改")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            let choice = answer.await.unwrap_or(0);
            let _ = weak.update(cx, |s, cx| {
                s.tools.save_prompt = false;
                if !s.session.accepts(&key) || s.page != Page::Code || s.tools.saving {
                    return;
                }
                match choice {
                    1 => s.save_files(dirty, false, Some(closing), cx),
                    2 => s.finish_close(closing, cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    pub(super) fn finish_close(&mut self, closing: Vec<PathBuf>, cx: &mut Context<Self>) {
        let active = self
            .selected
            .clone()
            .filter(|p| !self.editing_conflict && closing.contains(p));
        if active.is_some() {
            self.tools.modified = false;
            self.tools.editing = false;
        }
        self.tools.drafts.retain(|path, _| !closing.contains(path));
        for p in &closing {
            if active.as_ref() != Some(p) {
                self.reading.tabs.close(p);
            }
        }
        if let Some(active) = active {
            let next = self.reading.tabs.close(&active);
            if next.is_none() && self.parked_merge.is_some() {
                self.resume_merge(cx);
            } else if let Some(next) = next {
                self.select_file(next, cx);
            } else {
                self.annotations = None;
                self.attribution = None;
                self.file_find_visible = false;
                self.tools.menu = None;
                self.session.switch_repository();
                self.file_cancel.cancel();
                self.reading.invalidate();
                self.reading.overview = None;
                self.drawers.clear_outline();
                self.tools.editing = false;
                self.selected = None;
                self.unload_document();
                self.status = tr("选择文件继续阅读").into();
            }
        }
        self.prune_virtual_sources();
        cx.notify();
    }

    fn merge_tab_path(&self) -> Option<&PathBuf> {
        self.parked_merge
            .as_ref()
            .map(|t| &t.path)
            .or_else(|| self.selected.as_ref().filter(|_| self.editing_conflict))
    }

    pub(super) fn file_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = &self.reading.tabs;
        let mut titles = self.tab_titles.borrow_mut();
        let titles = titles.for_paths(tabs.paths().iter().map(PathBuf::as_path));
        let right = self.settings.right_tabs;
        let wrap = !right && self.settings.wrap_tabs && !self.editing_conflict;
        let scroll_y = right || wrap;
        let scroll = self.file_tabs_scroll.clone();
        let strip = div()
            .debug_selector(|| "file-tabs".into())
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .id("open-files")
            .bg(cx.theme().tab_bar_segmented)
            .when(right, |d| {
                d.flex_col()
                    .w_full()
                    .py_1()
                    .px_1()
                    .min_h_0()
                    .overflow_y_scroll()
            })
            .when(!scroll_y, |d| {
                d.h(px(if self.editing_conflict { 30. } else { 38. }))
                    .overflow_x_scroll()
                    .on_scroll_wheel(move |event, w, cx| {
                        // The window locks each gesture to one axis. Accept a mouse
                        // wheel here as well as the native horizontal gesture.
                        let delta = event.delta.pixel_delta(w.line_height());
                        let max = scroll.max_offset().width;
                        if delta.x == px(0.) && delta.y != px(0.) && max > px(0.) {
                            let x = (scroll.offset().x + delta.y).clamp(-max, px(0.));
                            scroll.set_offset(point(x, px(0.)));
                            cx.stop_propagation();
                            w.refresh();
                        }
                    })
            })
            .when(wrap, |d| {
                d.flex_wrap().py_1().max_h(px(104.)).overflow_y_scroll()
            });
        let strip = self
            .file_tab_strip(strip, cx, |i, p, tab, cx| {
                let path = p.clone();
                let title = &titles[i];
                let (dirty, status) = self.tab_state(p);
                let pinned = tabs.is_pinned(p);
                let preview = tabs.is_preview(p);
                let close = p.clone();
                let pin = p.clone();
                let keep = p.clone();
                let path_style = (&self.settings).into();
                let root = self.root.clone().unwrap_or_default();
                let menu_path = p.clone();
                let generation = self.repo_generation;
                let view = cx.entity().downgrade();
                div()
                    .id(("tab-menu", i))
                    .when(right, |d| d.w_full().min_w_0())
                    .flex_shrink_0()
                    .child(
                        tab.child(
                            div()
                                .id(("open-tab", i))
                                .when(right, |d| {
                                    let label = p.to_string_lossy().into_owned();
                                    d.flex_1().min_w_0().h_full().overflow_hidden().tooltip(
                                        move |w, cx| {
                                            gpui_component::tooltip::Tooltip::new(label.clone())
                                                .build(w, cx)
                                        },
                                    )
                                })
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .pl_1()
                                .gap_1()
                                .text_sm()
                                .when(pinned, |d| {
                                    d.child(
                                        gpui_component::Icon::new(IconName::Star)
                                            .xsmall()
                                            .text_color(cx.theme().primary),
                                    )
                                })
                                .when(self.settings.file_icons, |d| d.child(badge(p, cx)))
                                .child(
                                    tab_filename(("tab-title", i), status, cx.theme().is_dark())
                                        .debug_selector(|| format!("tab-title-{i}-{title}"))
                                        .when(right, |d| d.min_w_0().flex_1().truncate())
                                        .when(!right && !self.settings.full_tab_names, |d| {
                                            d.max_w(px(390.)).truncate()
                                        })
                                        .child(display_title(title, self.settings.full_tab_names)),
                                )
                                .when(dirty, |d| {
                                    d.child(
                                        Button::new(("dirty-tab", i))
                                            .debug_selector(|| format!("dirty-tab-{i}"))
                                            .xsmall()
                                            .ghost()
                                            .child(
                                                unsaved_dot(cx).debug_selector(|| {
                                                    format!("dirty-tab-dot-{i}")
                                                }),
                                            )
                                            .tooltip(tr("未保存 · 点击保存"))
                                            .disabled(self.busy)
                                            .on_click({
                                                let target = p.clone();
                                                cx.listener(move |s, _, _, cx| {
                                                    cx.stop_propagation();
                                                    s.save_files(
                                                        vec![target.clone()],
                                                        false,
                                                        None,
                                                        cx,
                                                    );
                                                })
                                            }),
                                    )
                                })
                                .when(p.is_absolute(), |d| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr("依赖")),
                                    )
                                }),
                        )
                        .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                            if e.click_count() == 2 && s.settings.close_tab_on_double_click {
                                s.close_tab(&path, w, cx);
                                return;
                            }
                            if e.click_count() >= 2 {
                                s.reading.tabs.open(&path, TabOpen::Keep);
                            }
                            s.activate_file_tab(&path, cx);
                        }))
                        .when(preview, |d| {
                            d.child(
                                Button::new(("keep", i))
                                    .debug_selector(|| format!("keep-tab-{i}"))
                                    .label(tr("临时"))
                                    .xsmall()
                                    .ghost()
                                    .tooltip(tr("点击保留这个临时标签"))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        cx.stop_propagation();
                                        s.reading.tabs.open(&keep, TabOpen::Keep);
                                        cx.notify()
                                    })),
                            )
                        })
                        .child(
                            Button::new(("close-tab", i))
                                .debug_selector(|| format!("close-tab-{i}"))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Close)
                                .tooltip(p.to_string_lossy().to_string())
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    s.close_tab(&close, w, cx)
                                })),
                        )
                        .context_menu(move |menu, w, cx| {
                            let Some(owner) = view.upgrade() else {
                                return menu;
                            };
                            Workspace::watch_tab_menu(&owner, w, cx);
                            let s = owner.read(cx);
                            if generation != s.repo_generation
                                || !s.reading.tabs.paths().contains(&menu_path)
                            {
                                return menu;
                            }
                            let v = view.clone();
                            let path = pin.clone();

                            let menu = menu.item(
                                PopupMenuItem::new(if pinned {
                                    tr("取消置顶")
                                } else {
                                    tr("置顶标签")
                                })
                                .on_click(move |_, _, cx| {
                                    let _ = v.update(cx, |s, cx| {
                                        if generation == s.repo_generation
                                            && s.reading.tabs.paths().contains(&path)
                                        {
                                            s.reading.tabs.pin(&path);
                                            cx.notify();
                                        }
                                    });
                                }),
                            );
                            use crate::tabs::Close;
                            let mut menu = source_tools::file_menu(
                                menu.separator(),
                                &root,
                                &menu_path,
                                path_style,
                                view.clone(),
                            )
                            .separator();
                            for (id, label, mode) in [
                                ("tab-close", tr("关闭此标签"), Close::One),
                                ("tab-close-others", tr("关闭其他标签"), Close::Others),
                                (
                                    "tab-close-right",
                                    if right {
                                        tr("关闭下方标签")
                                    } else {
                                        tr("关闭右侧标签")
                                    },
                                    Close::Right,
                                ),
                                ("tab-close-unpinned", tr("关闭未置顶标签"), Close::Unpinned),
                                ("tab-close-all", tr("关闭所有标签"), Close::All),
                            ] {
                                let count = s.reading.tabs.closing(&menu_path, mode).len();
                                let hint = match mode {
                                    Close::One if s.selected.as_ref() == Some(&menu_path) => {
                                        s.shortcut_runtime.hint("closeFile", "").trim().to_owned()
                                    }
                                    Close::One => String::new(),
                                    _ => tf!("{count} 个", "{count}"),
                                };
                                let end = view.clone();
                                let target = menu_path.clone();
                                menu = menu.item(
                                    source_tools::command(id, label, hint)
                                        .disabled(count == 0 || s.tools.saving)
                                        .on_click(move |_, w, cx| {
                                            let _ = end.update(cx, |s, cx| {
                                                if generation == s.repo_generation
                                                    && s.reading.tabs.paths().contains(&target)
                                                {
                                                    s.close_tabs(&target, mode, w, cx)
                                                }
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                    )
                    .into_any_element()
            })
            .when(self.settings.new_file_double, |d| {
                d.child(
                    div()
                        .id("tabs-empty")
                        .debug_selector(|| "tabs-empty".into())
                        .flex_1()
                        .when(right, |d| d.w_full().min_h(px(22.)))
                        .when(!right, |d| d.min_w(px(20.)).h(px(29.)))
                        .on_click(cx.listener(|s, e: &ClickEvent, w, cx| {
                            if e.click_count() == 2 {
                                s.new_file(Path::new(""), w, cx)
                            }
                        })),
                )
            });
        let edge = cx.theme().border;
        let active = tabs
            .paths()
            .iter()
            .position(|p| !self.editing_conflict && self.selected.as_ref() == Some(p));
        let scroll = self.file_tabs_scroll.clone();
        let dragging = self.tab_move.is_some();
        let previous = self.reading.tab_layout.clone();
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w_0()
            .when(!right, |d| d.w_full())
            .when(right, |d| {
                d.debug_selector(|| "right-file-tabs".into())
                    .h_full()
                    .w_full()
                    .overflow_hidden()
                    .bg(cx.theme().tab_bar_segmented)
                    .border_l_1()
                    .border_color(edge)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(33.))
                            .flex_shrink_0()
                            .pl_3()
                            .pr_1()
                            .gap_1()
                            .border_b_1()
                            .border_color(edge)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(div().flex_1().min_w_0().truncate().child(tf!(
                                "已打开 · {}",
                                "Open · {}",
                                tabs.paths().len() + usize::from(self.merge_tab_path().is_some())
                            )))
                            .child(self.right_tabs_pin_button(cx))
                            .when(!tabs.paths().is_empty(), |d| {
                                d.child(self.file_list_button(cx))
                            }),
                    )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .bg(cx.theme().tab_bar_segmented)
                    .w_full()
                    .min_w_0()
                    .when(right, |d| d.flex_col().min_h_0().flex_1())
                    .debug_selector(|| "file-tabs-row".into())
                    .on_children_prepainted(move |_, w, cx| {
                        // Observe the unscrolled slot and viewport. Following the
                        // active tab on every frame would fight wheel and drag.
                        let Some(index) = active.filter(|_| !dragging) else {
                            return;
                        };
                        let Some(slot) = scroll.bounds_for_item(index) else {
                            return;
                        };
                        let bounds = scroll.bounds();
                        let offset = scroll.offset();
                        let (start, length, viewport, shift) = if scroll_y {
                            (
                                slot.top() - bounds.top(),
                                slot.size.height,
                                bounds.size.height,
                                offset.y,
                            )
                        } else {
                            (
                                slot.left() - bounds.left(),
                                slot.size.width,
                                bounds.size.width,
                                offset.x,
                            )
                        };
                        let layout = Some(ActiveTabLayout {
                            index,
                            start,
                            length,
                            viewport,
                            vertical: scroll_y,
                        });
                        if previous.replace(layout) == layout {
                            return;
                        }
                        let start = start + shift;
                        if start < px(0.) || start + length > viewport {
                            scroll.scroll_to_item(index);
                            let view = w.current_view();
                            cx.defer(move |cx| cx.notify(view));
                        }
                    })
                    .when_some(self.merge_tab_path(), |d, path| {
                        d.child(
                            tab_button(("merge-document", 0), self.editing_conflict, right, cx)
                                .debug_selector(|| "merge-tab".into())
                                .when(right, |d| d.w_full().mt_1())
                                .when(!right, |d| d.ml_1())
                                .px_2()
                                .gap_1()
                                .child(div().min_w_0().truncate().child(tf!(
                                    "合并 · {}",
                                    "Merge · {}",
                                    filename(
                                        &path.file_name().unwrap_or_default().to_string_lossy(),
                                        22
                                    )
                                )))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.resume_merge(cx);
                                    s.focus.focus(w);
                                })),
                        )
                    })
                    .child(strip.flex_1().min_w_0())
                    .when(!scroll_y, |d| {
                        d.child(list::edge_fades(self.file_tabs_scroll.clone()))
                    })
                    .when(!right && !tabs.paths().is_empty(), |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .pl_1()
                                .pr_1()
                                .border_l_1()
                                .border_color(edge)
                                .child(self.file_list_button(cx)),
                        )
                    })
                    .when(!right && self.editing_conflict, |d| {
                        d.child(self.file_controls(cx))
                    }),
            )
            .when(
                !right && !tabs.paths().is_empty() && !self.editing_conflict,
                |d| {
                    d.child(
                        div()
                            .debug_selector(|| "file-tabs-shadow".into())
                            .w_full()
                            .h(px(3.))
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(edge.opacity(0.65), 0.),
                                linear_color_stop(edge.opacity(0.), 1.),
                            )),
                    )
                },
            )
            .into_any_element()
    }
}

#[::core::prelude::v1::test]
fn tab_filename_colors_follow_git_status_in_both_themes() {
    for (dark, green, blue) in [(false, 0x0b6e48, 0x1f60b0), (true, 0x71e7a5, 0x9ad4ff)] {
        let color = |mark| {
            tab_filename(("title", 0), mark, dark)
                .text_style()
                .as_ref()
                .and_then(|style| style.color)
        };
        assert_eq!(color(None), None);
        for mark in ['?', 'A', 'C'] {
            assert_eq!(color(Some(mark)), Some(rgb(green).into()));
        }
        assert_eq!(color(Some('M')), Some(rgb(blue).into()));
    }
}
