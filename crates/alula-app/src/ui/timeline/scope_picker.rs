use super::*;
use gpui_component::{Icon, popover::Popover};

pub(in crate::ui) struct Picker {
    pub(in crate::ui) query: Entity<InputState>,
    // Keep fully qualified names. Branches and tags can have identical short names.
    entries: Vec<Option<String>>,
    matches: Vec<usize>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

fn label(name: Option<&str>) -> String {
    match name {
        None => tr("全部分支与标签").into(),
        Some("HEAD") => tr("当前分支（HEAD）").into(),
        Some(name) => {
            let kind = if name.starts_with("refs/heads/") {
                tr("本地")
            } else if name.starts_with("refs/tags/") {
                tr("标签")
            } else {
                tr("远程")
            };
            format!("{kind}  {}", branches::short(name))
        }
    }
}

impl Picker {
    fn entry(&self, line: usize) -> Option<&Option<String>> {
        self.entries.get(*self.matches.get(line)?)
    }

    fn filter(&mut self, current: &Option<String>, cx: &App) {
        let q = self.query.read(cx).value().trim().to_lowercase();
        self.matches = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, name)| {
                let hit = match name.as_deref() {
                    None | Some("HEAD") => label(name.as_deref()).to_lowercase().contains(&q),
                    Some(name) => branches::matches_ref(name, &q),
                };
                hit.then_some(i)
            })
            .collect();
        self.cursor = if q.is_empty() {
            self.entries
                .iter()
                .position(|r| r == current)
                .unwrap_or_default()
        } else {
            0
        };
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Center);
    }
}

impl Workspace {
    fn set_scope_picker(&mut self, open: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !open {
            if let Some(picker) = self.timeline.picker.take()
                && picker.query.read(cx).focus_handle(cx).is_focused(w)
            {
                self.history_focus.focus(w);
            }
            cx.notify();
            return;
        }
        let query =
            cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索本地分支、远程分支或标签")));
        let subscription = cx.subscribe(&query, |s, _, event, cx| {
            if let Some(picker) = &mut s.timeline.picker {
                match event {
                    InputEvent::Change => picker.filter(&s.timeline.branch, cx),
                    InputEvent::Blur => s.timeline.picker = None,
                    _ => return,
                }
                cx.notify();
            }
        });
        let mut entries = vec![None, Some("HEAD".to_owned())];
        if let Some(snapshot) = &self.snapshot {
            entries.extend(snapshot.refs.iter().map(|r| Some(r.name.clone())));
        }
        query.update(cx, |i, cx| i.focus(w, cx));
        let mut picker = Picker {
            query,
            entries,
            matches: vec![],
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        };
        picker.filter(&self.timeline.branch, cx);
        self.timeline.picker = Some(picker);
        cx.notify();
    }

    fn apply_scope(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self
            .timeline
            .picker
            .as_ref()
            .and_then(|p| p.entry(i))
            .cloned()
        else {
            return;
        };
        self.set_scope_picker(false, w, cx);
        self.history_anchor = None;
        self.drawers.resume = None;
        self.timeline.next_revision = None;
        self.timeline.branch = name;
        self.load_history(false, cx);
    }

    pub(in crate::ui) fn scope_picker_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &mut self.timeline.picker else {
            return false;
        };
        let key = k.key.as_str();
        if p.query.read(cx).has_marked_text() {
            return matches!(key, "enter" | "escape");
        }
        let i = p.cursor;
        match key {
            "escape" => self.set_scope_picker(false, w, cx),
            "enter" => self.apply_scope(i, w, cx),
            "up" | "down" => {
                p.cursor = if key == "up" {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(p.matches.len().saturating_sub(1))
                };
                p.scroll.scroll_to_item(p.cursor, ScrollStrategy::Center);
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    fn scope_menu(&self, cx: &mut Context<Self>) -> Div {
        let Some(p) = &self.timeline.picker else {
            return div();
        };
        let list = uniform_list(
            "log-scope-list",
            p.matches.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(p) = &s.timeline.picker else {
                    return vec![];
                };
                range
                    .filter_map(|i| {
                        let name = p.entry(i)?;
                        let checked = s.history_anchor.is_none() && name == &s.timeline.branch;
                        let text = label(name.as_deref());
                        let tip = name.clone().unwrap_or_else(|| text.clone());
                        Some(
                            div()
                                .id(("log-scope-row", i))
                                .debug_selector(|| format!("log-scope-row-{i}"))
                                .h(px(30.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .cursor_pointer()
                                .when(i == p.cursor, |d| d.bg(cx.theme().accent))
                                .hover(|d| d.bg(cx.theme().accent))
                                .child(div().w(px(15.)).flex_shrink_0().when(checked, |d| {
                                    d.debug_selector(|| format!("log-scope-checked-{i}"))
                                        .child(Icon::new(IconName::Check).small())
                                }))
                                .child(div().flex_1().min_w_0().truncate().child(text))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| s.apply_scope(i, w, cx))),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        );
        div()
            .w(px(320.))
            .flex()
            .flex_col()
            .gap_1()
            .text_sm()
            .child(
                div()
                    .debug_selector(|| "log-scope-search".into())
                    .child(Input::new(&p.query).small().cleanable(true)),
            )
            .when_else(
                p.matches.is_empty(),
                |d| {
                    d.child(
                        div()
                            .debug_selector(|| "log-scope-empty".into())
                            .p_3()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("没有匹配结果")),
                    )
                },
                |d| {
                    d.child(
                        viewport::scroll_list("log-scope-scroll", list, &p.scroll)
                            .h(px(30. * p.matches.len().min(11) as f32)),
                    )
                },
            )
    }

    pub(super) fn scope_button(&self, cx: &mut Context<Self>) -> Popover {
        let anchor = self.history_anchor.is_some();
        let scope = if anchor {
            tr("从当前行的提交开始").to_owned()
        } else {
            self.timeline.title()
        };
        let view = cx.entity();
        Popover::new("log-scope-popup")
            .p_1()
            .trigger(
                Button::new("log-scope")
                    .debug_selector(|| "log-scope".into())
                    .xsmall()
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .label(match self.timeline.branch.as_deref() {
                        _ if anchor => tr("行历史"),
                        Some("HEAD") => tr("当前"),
                        Some(_) => tr("分支"),
                        None => tr("全部"),
                    })
                    .tooltip(tf!(
                        "{scope}\n筛选本地分支、远程分支或标签",
                        "{scope}\nFilter local branches, remote branches or tags"
                    )),
            )
            .open(self.timeline.picker.is_some())
            .on_open_change(cx.listener(|s, open: &bool, w, cx| s.set_scope_picker(*open, w, cx)))
            .content(move |_, _, cx| view.update(cx, |s, cx| s.scope_menu(cx)))
    }
}
