use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use navigation::{Evidence, Intent};

pub(super) fn result_kind(result: &navigation::Resolution) -> &'static str {
    kind(result.intent)
}

pub(super) fn title(name: &str, intent: Intent) -> String {
    if name == tr("本文件大纲") || intent == Intent::Smart {
        name.to_owned()
    } else {
        tf!("{name} 的{}", "{name} · {}", kind(intent))
    }
}

fn kind(intent: Intent) -> &'static str {
    match intent {
        Intent::References => tr("用法"),
        Intent::Interfaces => tr("接口"),
        Intent::Implementations => tr("实现"),
        _ => tr("定义"),
    }
}

fn evidence(e: Evidence) -> &'static str {
    match e {
        Evidence::LanguageServer => tr("语言服务器"),
        Evidence::File => tr("项目文件"),
        Evidence::Document => tr("文件内"),
        Evidence::Package => tr("已核对来源"),
        Evidence::MethodSet => tr("方法集"),
        Evidence::Promoted => tr("嵌入方法"),
        Evidence::PromotedPointer => tr("嵌入方法 · 指针"),
        Evidence::Spelling => tr("同名候选"),
    }
}

impl reading::Reading {
    pub(super) fn loading_candidates(&self) -> bool {
        self.progress.as_ref().is_some_and(|p| p.seconds.is_some())
    }

    pub(super) fn picker_open(&self) -> bool {
        self.candidates.is_some() || self.loading_candidates()
    }

    pub(super) fn filter_candidates(&mut self, query: &str) {
        let Some(results) = self.candidates.as_ref() else {
            return;
        };
        let query = query.trim().to_lowercase();
        // Keep the original result indices: syntax spans arrive asynchronously
        // and the target carries its source identity and exact revision.
        self.candidate_rows = (0..results.candidate_count())
            .filter(|&i| {
                if query.is_empty() {
                    return true;
                }
                let Some(target) = results.targets.get(i) else {
                    let item = &results.deferred[i - results.targets.len()];
                    return item.name().to_lowercase().contains(&query)
                        || item.display().to_lowercase().contains(&query);
                };
                target.source.display().to_lowercase().contains(&query)
                    || results
                        .method_labels
                        .get(&i)
                        .is_some_and(|m| m.to_lowercase().contains(&query))
                    || target.line.to_lowercase().contains(&query)
            })
            .collect();
        self.picked = 0;
        self.target_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

impl Workspace {
    pub(super) fn leave_candidate_filter(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.candidate_query.read(cx).focus_handle(cx).is_focused(w) {
            if self.secondary_reader() {
                self.preview.update(cx, |r, cx| r.focus(w, cx));
            } else if self.page == Page::Code {
                self.reader.update(cx, |r, cx| r.focus(w, cx));
            } else {
                self.focus.focus(w);
            }
        }
    }

    pub(super) fn present_candidates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reading.anchor = self.caret_anchor(window, cx);
        // The search sheet owns its own fade. Opening a nested picker should
        // not make the already visible preview flash.
        if self.overlay == Overlay::None {
            self.motion.present();
        }
    }

    fn caret_anchor(&self, window: &mut Window, cx: &mut Context<Self>) -> [f32; 3] {
        let preview = self.secondary_reader();
        let bounds = self.reading.bounds[usize::from(preview)].get();
        let height = self.settings.font_size + 8.;
        if let Some(point) = self
            .reading
            .mouse_anchor
            .filter(|p| self.reading.review.is_some() || bounds.contains(p))
        {
            return [point.x.into(), f32::from(point.y) - height / 2., height];
        }
        let reader = if preview { &self.preview } else { &self.reader };
        reader.update(cx, |input, cx| {
            // The input handler measures the shaped glyphs, including tabs,
            // wide characters and wrapping. Its range API takes UTF-16.
            let offset = input.text().byte_to_utf16_idx(input.cursor());
            let caret = input.bounds_for_range(offset..offset, bounds, window, cx);
            let origin = bounds.origin;
            if let Some(rect) = caret {
                let line = f32::from(rect.size.height).max(height);
                let y = if self.reader_wrapped(preview) {
                    f32::from(rect.top() - bounds.top() - input.scroll_top())
                        + viewport::READER_INSET
                } else {
                    self.viewport
                        .row_y(preview, input.cursor_position().line as usize)
                };
                let y = y.clamp(0., (f32::from(bounds.size.height) - line).max(0.));
                [
                    f32::from(rect.origin.x) - self.viewport.x[usize::from(preview)].get(),
                    f32::from(origin.y) + y,
                    line,
                ]
            } else {
                [
                    f32::from(origin.x) + 60.,
                    f32::from(origin.y) + height,
                    height,
                ]
            }
        })
    }

    fn candidate_location(&self, r: &navigation::Resolution) -> String {
        self.reading
            .candidate_rows
            .get(self.reading.picked)
            .map_or_else(
                || tr("没有匹配的结果").to_owned(),
                |&index| {
                    let Some(picked) = r.targets.get(index) else {
                        let item = &r.deferred[index - r.targets.len()];
                        return tf!(
                            "选择后加载依赖源码  ·  {}",
                            "Select to load dependency source  ·  {}",
                            item.display()
                        );
                    };
                    format!(
                        "{}:{}  ·  {}",
                        picked.source.display(),
                        picked.position.row + 1,
                        if matches!(self.reading.route, Some(navigation_feedback::Route::Cached)) {
                            tr("语言服务器 · 已缓存")
                        } else {
                            evidence(picked.evidence)
                        }
                    )
                },
            )
    }

    fn candidate_list(
        &self,
        layout: alula_view::Popover,
        references: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = self.reading.candidate_rows.len();
        div()
            .flex_1()
            .min_h_0()
            .px_1()
            .child(
                uniform_list(
                    "symbol-candidates",
                    count,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|row| {
                                let i = *s.reading.candidate_rows.get(row)?;
                                let r = s.reading.candidates.as_ref()?;
                                let target = r.targets.get(i);
                                let (source, file, path) = if let Some(t) = target {
                                    let source = t.source.path();
                                    let file = source.file_name().unwrap_or_default();
                                    (
                                        source,
                                        file.to_string_lossy().into_owned(),
                                        t.source.display(),
                                    )
                                } else {
                                    let item = r.deferred.get(i - r.targets.len())?;
                                    (
                                        item.path(),
                                        item.name().to_owned(),
                                        item.display().to_owned(),
                                    )
                                };
                                let accent = cx.theme().primary;
                                let badge = tabs::badge(source, cx);
                                let file_label =
                                    tabs::filename(&file, (layout.width * 0.30 / 7.5) as usize);
                                let file_label = if let Some(t) = target.filter(|_| references) {
                                    format!("{file_label}:{}", t.position.row + 1)
                                } else {
                                    file_label
                                };
                                let path = SharedString::from(path);
                                let tooltip = path.clone();
                                let item = div()
                                    .id(("target", i))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .h(px(30.))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(row == s.reading.picked, |d| d.bg(accent.opacity(0.16)))
                                    .hover(|d| d.bg(accent.opacity(0.10)))
                                    .child(badge)
                                    .child(
                                        div()
                                            .id(("target-file", i))
                                            .text_sm()
                                            .debug_selector(move || format!("candidate-file-{i}"))
                                            .flex_shrink_0()
                                            .max_w(px(layout.width * 0.30))
                                            .when(file.chars().count() > 35, |d| d.text_xs())
                                            .min_w_0()
                                            .truncate()
                                            .child(file_label)
                                            .tooltip(move |w, cx| {
                                                gpui_component::tooltip::Tooltip::new(
                                                    tooltip.clone(),
                                                )
                                                .build(w, cx)
                                            }),
                                    )
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.activate_candidate(row, w, cx)
                                    }));
                                let Some(t) = target else {
                                    return Some(
                                        item.child(
                                            div()
                                                .debug_selector(move || {
                                                    format!("candidate-deferred-{i}")
                                                })
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(path),
                                        ),
                                    );
                                };
                                let tint = hsla(0.44, 0.63, 0.50, 0.24);
                                let syntax = &cx.theme().highlight_theme.style.syntax;
                                let colors = s
                                    .reading
                                    .candidate_colors
                                    .get(i)
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|span| {
                                        syntax
                                            .style(span.kind)
                                            .map(|style| (span.range.clone(), style))
                                    });
                                let code = StyledText::new(t.line.clone()).with_highlights(
                                    gpui::combine_highlights(
                                        colors,
                                        t.line
                                            .match_indices(&r.name)
                                            .filter(|(_, m)| !m.is_empty())
                                            .map(|(j, m)| {
                                                (
                                                    j..j + m.len(),
                                                    HighlightStyle {
                                                        background_color: Some(tint),
                                                        ..Default::default()
                                                    },
                                                )
                                            }),
                                    ),
                                );
                                Some(
                                    item.when(t.role != navigation::Role::Usage, |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .debug_selector(move || {
                                                    format!("candidate-role-{i}")
                                                })
                                                .flex_shrink_0()
                                                .text_color(match t.role {
                                                    navigation::Role::Interface => accent,
                                                    navigation::Role::Implementation => {
                                                        hsla(0.44, 0.73, 0.41, 1.)
                                                    }
                                                    navigation::Role::Mock
                                                    | navigation::Role::Test => {
                                                        hsla(0.09, 0.72, 0.49, 1.)
                                                    }
                                                    _ => cx.theme().muted_foreground,
                                                })
                                                .child(t.role.label()),
                                        )
                                    })
                                    .when(!references, |d| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .text_xs()
                                                .text_right()
                                                .text_color(cx.theme().muted_foreground)
                                                .child((t.position.row + 1).to_string()),
                                        )
                                    })
                                    .when_some(r.method_labels.get(&i), |d, method| {
                                        d.child(
                                            div()
                                                .debug_selector(move || {
                                                    format!("candidate-method-{i}")
                                                })
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_sm()
                                                .max_w(px(layout.width * 0.34))
                                                .truncate()
                                                .text_color(accent)
                                                .child(method.clone()),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(12.5))
                                            .child(code),
                                    )
                                    .when(
                                        !references && t.evidence == Evidence::Spelling,
                                        |d| {
                                            d.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(tr("同名")),
                                            )
                                        },
                                    ),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(self.reading.target_scroll.clone())
                .size_full(),
            )
            .into_any_element()
    }

    pub(super) fn candidates_view(
        &self,
        reduced: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.dialog != Dialog::None || !matches!(self.overlay, Overlay::None | Overlay::Search) {
            return None;
        }
        let results = self.reading.candidates.as_ref();
        let (title, total, location, progress) = if let Some(r) = results {
            (
                title(&r.name, r.intent),
                r.candidate_count(),
                self.candidate_location(r),
                None,
            )
        } else {
            let p = self.reading.progress.as_ref()?;
            (
                p.title.clone(),
                p.rows,
                tr("点击框外或按 Esc 取消").to_owned(),
                Some((&p.label, p.seconds?)),
            )
        };
        let loading = progress.is_some();
        let filter = !loading && total > 10;
        let viewport = window.viewport_size();
        let layout = alula_view::symbol_popover(
            [viewport.width.into(), viewport.height.into()],
            self.reading.anchor,
            total,
        );
        let body = if let Some((label, seconds)) = progress {
            loading_view(label, seconds, reduced, cx)
        } else {
            self.candidate_list(
                layout,
                results.is_some_and(|r| r.intent == Intent::References),
                cx,
            )
        };
        let card = popover_card(cx)
            .debug_selector(|| "symbol-candidate-card".into())
            .absolute()
            .left(px(layout.x))
            .top(px(layout.y))
            .w(px(layout.width))
            .h(px(layout.height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .occlude()
            .on_any_mouse_down(move |_, w, cx| {
                if loading {
                    w.prevent_default();
                }
                cx.stop_propagation();
            })
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(37.))
                    .items_center()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .when(filter, |d| {
                                d.child(div().debug_selector(|| "candidate-filter".into()).child(
                                    Input::new(&self.candidate_query).small().cleanable(true),
                                ))
                            })
                            .when(!filter, |d| {
                                d.child(if self.secondary_reader() {
                                    self.reading
                                        .preview
                                        .as_ref()
                                        .map(|t| t.source.display())
                                        .unwrap_or_default()
                                } else {
                                    self.selected
                                        .as_ref()
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default()
                                })
                            }),
                    )
                    .when_some(results, |d, r| {
                        let count = self.reading.candidate_rows.len();
                        d.child(
                            div()
                                .text_xs()
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground)
                                .child(tf!(
                                    "{} 项{}",
                                    "Results: {}{}",
                                    if count == total {
                                        count.to_string()
                                    } else {
                                        format!("{count}/{total}")
                                    },
                                    if r.truncated {
                                        tr(" · 部分结果")
                                    } else {
                                        ""
                                    }
                                )),
                        )
                    })
                    .child(
                        Button::new("dismiss-candidates")
                            .debug_selector(|| "dismiss-candidates".into())
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip(if loading {
                                tr("取消查询 · Esc")
                            } else {
                                tr("关闭候选列表 · Esc")
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    ),
            )
            .child(body)
            .child(
                div()
                    .h(px(31.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3()
                    .gap_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().min_w_0().flex_1().truncate().child(location))
                    .when(!loading, |d| d.child(tr("↑ ↓ 选择    ↵ 打开"))),
            );
        // Keep the surrounding source legible. The backdrop only intercepts
        // the first outside click; closing a list must not jump through it.
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .opacity(self.motion.opacity)
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .on_any_mouse_down(cx.listener(|s, _, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                    s.close_overlay(w, cx)
                }))
                .child(card)
                .into_any_element(),
        )
    }
}

fn loading_view(label: &str, seconds: u64, reduced: bool, cx: &App) -> AnyElement {
    let indicator = if reduced {
        gpui_component::Icon::new(IconName::LoaderCircle)
            .small()
            .text_color(cx.theme().primary)
            .into_any_element()
    } else {
        gpui_component::spinner::Spinner::new()
            .small()
            .color(cx.theme().primary)
            .into_any_element()
    };
    div()
        .debug_selector(|| "navigation-progress".into())
        .min_h_0()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px_3()
        .child(indicator)
        .child(
            div()
                .debug_selector(|| "navigation-progress-label".into())
                .min_w_0()
                .truncate()
                .text_sm()
                .child(label.to_owned()),
        )
        .when(seconds > 0, |d| {
            d.child(
                div()
                    .debug_selector(|| "navigation-progress-elapsed".into())
                    .text_xs()
                    .flex_shrink_0()
                    .text_color(cx.theme().muted_foreground)
                    .child(tf!("{seconds} 秒", "{seconds} s")),
            )
        })
        .into_any_element()
}
