use super::*;
use alula_core::RefKind;
use alula_platform::i18n::tr;

pub(super) struct Picker {
    query: Entity<InputState>,
    entries: Vec<(&'static str, String)>,
    matches: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

impl Picker {
    fn entry(&self, i: usize) -> Option<&(&'static str, String)> {
        self.entries.get(*self.matches.get(i)?)
    }
}

impl Workspace {
    pub(super) fn choose_ref(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(form), Some(snap)) = (&mut self.tree_form, &self.snapshot) else {
            return;
        };
        let mut entries = Vec::new();
        if form.new_branch {
            entries.push((tr("当前"), "HEAD".to_owned()));
        }
        for r in &snap.refs {
            let kind = match r.kind {
                RefKind::Local => tr("本地"),
                _ if !form.new_branch => continue,
                RefKind::Remote => tr("远程"),
                RefKind::Tag => tr("标签"),
            };
            // Keep qualified starting refs so identically named branches and tags
            // cannot change the commit Git resolves.
            entries.push((kind, r.name.clone()));
        }
        let placeholder = if form.new_branch {
            tr("搜索本地分支、远程分支或标签")
        } else {
            tr("搜索本地分支")
        };
        let query = cx.new(|cx| InputState::new(w, cx).placeholder(placeholder));
        let subscription = cx.subscribe(&query, |s, query, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(p) = s.tree_form.as_mut().and_then(|f| f.picker.as_mut())
            {
                let q = query.read(cx).value().trim().to_lowercase();
                p.matches = p
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, name))| {
                        q.is_empty() || branches::short(name).to_lowercase().contains(&q)
                    })
                    .map(|(i, _)| i)
                    .collect();
                p.selected = 0;
                p.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        query.update(cx, |r, cx| r.focus(w, cx));
        let current = form.ref_input().read(cx).value();
        let selected = entries
            .iter()
            .position(|(_, name)| {
                if form.new_branch {
                    name == current.as_ref()
                } else {
                    branches::short(name) == current.as_ref()
                }
            })
            .unwrap_or_default();
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(selected, ScrollStrategy::Center);
        form.picker = Some(Picker {
            query,
            matches: (0..entries.len()).collect(),
            entries,
            selected,
            scroll,
            _subscription: subscription,
        });
        self.tree_error = None;
        cx.notify();
    }

    fn apply_ref(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.tree_form else { return };
        let Some((_, name)) = form.picker.as_ref().and_then(|p| p.entry(index)) else {
            return;
        };
        let value = if form.new_branch {
            name.as_str()
        } else {
            branches::short(name)
        };
        search::replace_input(form.ref_input(), value.to_owned(), w, cx);
        self.back_tree(w, cx);
    }

    pub(super) fn picker_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.tree_form.as_mut().and_then(|f| f.picker.as_mut()) else {
            return false;
        };
        if !matches!(key, "up" | "down" | "enter")
            || p.query
                .update(cx, |r, cx| r.marked_text_range(w, cx).is_some())
        {
            return false;
        }
        let i = p.selected;
        if key == "enter" {
            self.apply_ref(i, w, cx);
        } else {
            p.selected = if key == "up" {
                i.saturating_sub(1)
            } else {
                (i + 1).min(p.matches.len().saturating_sub(1))
            };
            p.scroll.scroll_to_item(p.selected, ScrollStrategy::Center);
            cx.notify();
        }
        true
    }
    pub(super) fn tree_picker(&self, picker: &Picker, cx: &mut Context<Self>) -> Div {
        let list = uniform_list(
            "tree-refs",
            picker.matches.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let Some(p) = s.tree_form.as_ref().and_then(|f| f.picker.as_ref()) else {
                    return vec![];
                };
                range
                    .filter_map(|i| {
                        let (kind, name) = p.entry(i)?;
                        let tip = name.clone();
                        Some(
                            div()
                                .id(("tree-ref", i))
                                .debug_selector(|| format!("tree-ref-{i}"))
                                .h(px(34.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .cursor_pointer()
                                .when(i == p.selected, |d| d.bg(cx.theme().accent))
                                .hover(|d| d.bg(cx.theme().accent))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(*kind),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(branches::short(name).to_owned()),
                                )
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| s.apply_ref(i, w, cx))),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Input::new(&picker.query)
                    .cleanable(true)
                    .prefix(gpui_component::Icon::new(IconName::Search).small()),
            )
            .when_else(
                picker.matches.is_empty(),
                |d| {
                    d.child(
                        div()
                            .debug_selector(|| "tree-no-refs".into())
                            .p_3()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("没有匹配结果")),
                    )
                },
                |d| {
                    d.child(
                        viewport::scroll_list("tree-ref-scroll", list, &picker.scroll)
                            .h(px(34. * picker.matches.len().min(8) as f32)),
                    )
                },
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("↑ ↓ 选择    回车确认    Esc 返回")),
            )
    }
}
