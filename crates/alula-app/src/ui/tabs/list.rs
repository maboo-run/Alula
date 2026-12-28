//! Keep the picker outside the scrollport so even an oversized tab is reachable.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

impl Workspace {
    pub(super) fn activate_file_tab(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(index) = self.reading.tabs.paths().iter().position(|p| p == path) else {
            return;
        };
        if self.editing_conflict {
            self.open_merge_tab(path.to_owned(), None, cx);
        } else if self.selected.as_deref() != Some(path) {
            self.select_file(path.to_owned(), cx);
        } else {
            // Re-selecting the current file after scrolling away must reveal it too.
            self.file_tabs_scroll.scroll_to_item(index);
        }
        cx.notify();
    }

    pub(super) fn file_list_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let workspace = cx.weak_entity();
        Button::new("open-file-list")
            .debug_selector(|| "open-file-list".into())
            .small()
            .ghost()
            .icon(IconName::ChevronDown)
            .tooltip(tr("已打开的标签页"))
            .dropdown_menu_with_anchor(Corner::TopRight, move |mut menu, w, cx| {
                let Some(view) = workspace.upgrade() else {
                    return menu;
                };
                Workspace::watch_tab_menu(&view, w, cx);
                let s = view.read(cx);
                let generation = s.repo_generation;
                menu = menu
                    .scrollable(true)
                    .max_h(px(366.))
                    .min_w(px(346.))
                    .max_w(px(370.));
                if let Some(path) = s.merge_tab_path() {
                    let label = tf!(
                        "合并 · {}",
                        "Merge · {}",
                        filename(&path.file_name().unwrap_or_default().to_string_lossy(), 36)
                    );
                    let view = workspace.clone();
                    menu = menu
                        .item(
                            PopupMenuItem::element(move |_, _| {
                                div()
                                    .debug_selector(|| "file-list-merge".into())
                                    .truncate()
                                    .child(label.clone())
                            })
                            .checked(s.editing_conflict)
                            .on_click(move |_, w, cx| {
                                let _ = view.update(cx, |s, cx| {
                                    if s.repo_generation == generation {
                                        s.resume_merge(cx);
                                        s.focus.focus(w);
                                    }
                                });
                            }),
                        )
                        .separator();
                }
                for (i, path) in s.reading.tabs.paths().iter().enumerate() {
                    let view = workspace.clone();
                    let active = !s.editing_conflict && s.selected.as_ref() == Some(path);
                    let pinned = s.reading.tabs.is_pinned(path);
                    let (dirty, status) = s.tab_state(path);
                    let name =
                        filename(&path.file_name().unwrap_or_default().to_string_lossy(), 32);
                    let directory = path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(|p| filename(&p.to_string_lossy(), 32));
                    let path = path.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            div()
                                .debug_selector(|| format!("file-list-item-{i}"))
                                .flex()
                                .items_center()
                                .gap_1()
                                .w(px(295.))
                                .min_w_0()
                                .when(pinned, |d| {
                                    d.child(
                                        gpui_component::Icon::new(IconName::Star)
                                            .xsmall()
                                            .text_color(cx.theme().primary),
                                    )
                                })
                                .when(dirty, |d| d.child(unsaved_dot(cx)))
                                .child(
                                    tab_filename(
                                        ("file-list-title", i),
                                        status,
                                        cx.theme().is_dark(),
                                    )
                                    .debug_selector(|| format!("file-list-title-{i}"))
                                    .min_w_0()
                                    .max_w(px(220.))
                                    .truncate()
                                    .child(name.clone()),
                                )
                                .when_some(directory.clone(), |d, dir| {
                                    d.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(dir),
                                    )
                                })
                        })
                        .checked(active)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |s, cx| {
                                if s.repo_generation == generation {
                                    s.activate_file_tab(&path, cx);
                                }
                            });
                        }),
                    );
                }
                menu
            })
            .into_any_element()
    }
}

// Paint above the scrollport without adding a child to the draggable tab slots.
pub(super) fn edge_fades(scroll: ScrollHandle) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, w, cx| {
            let bounds = scroll.bounds();
            let x = scroll.offset().x;
            let width = px(9.).min(bounds.size.width / 2.);
            let background = cx.theme().tab_bar_segmented;
            for (visible, left, angle) in [
                (x < px(0.), bounds.left(), 90.),
                (-x < scroll.max_offset().width, bounds.right() - width, 270.),
            ] {
                if visible {
                    w.paint_quad(fill(
                        Bounds::new(point(left, bounds.top()), size(width, bounds.size.height)),
                        linear_gradient(
                            angle,
                            linear_color_stop(background, 0.),
                            linear_color_stop(background.opacity(0.), 1.),
                        ),
                    ));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}
