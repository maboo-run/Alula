use super::*;
use gpui_component::Icon;

const VERSION_LIST_WIDTH: f32 = 218.;

fn heading(cx: &App) -> Div {
    div()
        .h(px(48.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .font_weight(FontWeight::MEDIUM)
        .border_b_1()
        .border_color(cx.theme().border)
}

impl Workspace {
    pub(in crate::ui) fn changelog_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        tabs::strip_tab(("changelog", 0), self.changelog.active(), cx)
            .debug_selector(|| "changelog-tab".into())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(Icon::new(IconName::BookOpen).small())
                    .child(tr("更新日志")),
            )
            .on_click(cx.listener(|s, _, w, cx| s.open_changelog(w, cx)))
            .child(
                Button::new("changelog-close")
                    .debug_selector(|| "changelog-close".into())
                    .icon(IconName::Close)
                    .ghost()
                    .xsmall()
                    .tooltip(if self.changelog.active() {
                        self.shortcut_runtime.hint("closeFile", tr("关闭更新日志"))
                    } else {
                        tr("关闭更新日志").into()
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        cx.stop_propagation();
                        s.close_changelog(w, cx);
                    })),
            )
    }

    fn changelog_versions(&self, cx: &Context<Self>) -> Div {
        let state = &self.changelog;
        let width = px(VERSION_LIST_WIDTH);
        div()
            .debug_selector(|| "changelog-version-list".into())
            .w(width * state.motion.fraction)
            .flex_shrink_0()
            .opacity(state.motion.fraction)
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .when(state.motion.fraction > 0., |d| {
                d.border_r_1().border_color(cx.theme().border).child(
                    div()
                        .flex()
                        .flex_col()
                        .h_full()
                        .w(width)
                        .child(heading(cx).child(tr("版本列表")))
                        .child(
                            div()
                                .id("changelog-versions")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&state.versions)
                                .p_2()
                                .children(state.releases().iter().enumerate().map(|(index, r)| {
                                    let active = state.index == index;
                                    div()
                                        .id(("changelog-version", index))
                                        .debug_selector(move || {
                                            format!("changelog-version-{index}")
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px_3()
                                        .py_2()
                                        .mb_1()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .when(active, |d| d.bg(cx.theme().primary.opacity(0.13)))
                                        .when(!active, |d| d.hover(|d| d.bg(cx.theme().muted)))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(r.version.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(r.date.clone()),
                                        )
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            s.changelog.select(index);
                                            cx.notify();
                                        }))
                                })),
                        ),
                )
            })
    }

    fn changelog_body(&self, width: Pixels, cx: &Context<Self>) -> AnyElement {
        let state = &self.changelog;
        let Some(version) = state.selected() else {
            let label = if state.cache.loading {
                tr("正在获取更新日志…")
            } else if state.cache.failed {
                tr("无法从 GitHub 获取更新日志，请检查网络后重试。")
            } else {
                tr("暂无已发布的版本")
            };
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(IconName::BookOpen))
                .child(label)
                .when(!state.cache.loading, |d| {
                    d.child(
                        text_button("changelog-retry")
                            .debug_selector(|| "changelog-retry".into())
                            .label(tr("重试"))
                            .on_click(cx.listener(|s, _, _, cx| s.fetch_changelog(true, cx))),
                    )
                })
                .into_any_element();
        };
        let release = &state.releases()[state.index];
        let column = div()
            .w(width.min(px(784.)))
            .max_w_full()
            .mx_auto()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px_8()
            .py_6()
            .whitespace_normal()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Alula {version}")),
                    )
                    .when(version == env!("CARGO_PKG_VERSION"), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .rounded_md()
                                .px_2()
                                .py_0p5()
                                .bg(cx.theme().primary.opacity(0.13))
                                .child(tr("当前版本")),
                        )
                    }),
            )
            .when(!release.date.is_empty(), |d| {
                d.child(
                    div()
                        .mt_1()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(release.date.clone()),
                )
            })
            .child(div().mt_4().border_b_1().border_color(cx.theme().border))
            .when(state.sections.is_empty(), |d| {
                d.child(
                    div()
                        .mt_5()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("此版本未提供更新说明。")),
                )
            })
            .children(state.sections.iter().map(|section| {
                div()
                    .mt_5()
                    .flex_shrink_0()
                    .when(!section.title.is_empty(), |d| {
                        d.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .mb_1()
                                .child(section.title.clone()),
                        )
                    })
                    .when(!section.text.is_empty(), |d| {
                        d.child(div().line_height(rems(1.5)).child(section.text.clone()))
                    })
            }));
        div()
            .id("changelog-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&state.detail)
            .child(column)
            .into_any_element()
    }

    pub(in crate::ui) fn changelog_view(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reduced = self.reduced_motion();
        let state = &mut self.changelog;
        state.motion.sidebar_frame(
            !state.sidebar_hidden,
            reduced,
            cx.background_executor().now(),
            w,
        );
        let width = w.viewport_size().width - px(VERSION_LIST_WIDTH * state.motion.fraction);
        let cache = &state.cache;
        let message = if cache.loading && cache.feed.is_some() {
            tr("正在刷新…")
        } else if cache.failed && cache.feed.is_some() {
            tr("刷新失败，正在显示上次获取的记录")
        } else if cache.feed.as_ref().is_some_and(|f| f.recent_only) {
            tr("GitHub Releases · 近期版本")
        } else {
            "GitHub Releases"
        };
        let header = heading(cx)
            .child(tr("更新日志"))
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(message),
            )
            .child(
                Button::new("changelog-refresh")
                    .debug_selector(|| "changelog-refresh".into())
                    .icon(refresh_icon())
                    .ghost()
                    .small()
                    .disabled(cache.loading)
                    .tooltip(self.shortcut_runtime.hint("refresh", tr("刷新更新日志")))
                    .on_click(cx.listener(|s, _, _, cx| s.fetch_changelog(true, cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_sm()
            .on_action(cx.listener(|s, _: &Quit, w, cx| {
                cx.stop_propagation();
                s.confirm_quit(w, cx);
            }))
            .on_action(cx.listener(|s, _: &Refresh, _, cx| s.fetch_changelog(true, cx)))
            .on_action(cx.listener(|s, _: &ShowSettings, w, cx| s.settings_from_changelog(w, cx)))
            .on_action(cx.listener(|s, _: &OpenSsh, w, cx| s.open_ssh(w, cx)))
            .on_action(cx.listener(|s, _: &OpenRepository, w, cx| s.choose_repository(w, cx)))
            .on_action(cx.listener(|s, _: &OpenPath, w, cx| {
                s.show_local_project(w, cx);
                s.show_path_dialog(w, cx);
            }))
            .on_action(cx.listener(|s, _: &ToggleTerminal, w, cx| {
                s.hide_changelog(true, w, cx);
                s.toggle_terminal(w, cx);
            }))
            .on_drop(
                cx.listener(|s, paths: &ExternalPaths, w, cx| s.open_paths(paths.paths(), w, cx)),
            )
            .child(self.toolbar(w, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.changelog_versions(cx))
                    .child(
                        div()
                            .debug_selector(|| "changelog-detail".into())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(header)
                            .child(self.changelog_body(width, cx)),
                    ),
            )
            .into_any_element()
    }
}
