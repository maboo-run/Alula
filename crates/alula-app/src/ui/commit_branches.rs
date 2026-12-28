//! Run the ancestry query only for the commit under the context menu.
use super::*;
use alula_core::{RefKind, Reference};
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::menu::ContextMenuExt;

pub(super) struct Lookup {
    pub request: u64,
    pub result: Option<anyhow::Result<Vec<Reference>>>,
    pub id: String,
    subject: String,
    query: Entity<InputState>,
    scroll: UniformListScrollHandle,
    selected: usize,
    _subscription: Subscription,
}

impl Lookup {
    pub fn branches(&self) -> &[Reference] {
        match &self.result {
            Some(Ok(rows)) => rows,
            _ => &[],
        }
    }

    pub fn matches(&self, cx: &App) -> Vec<usize> {
        let q = self.query.read(cx).value().trim().to_lowercase();
        self.branches()
            .iter()
            .enumerate()
            .filter(|(_, r)| q.is_empty() || branches::short(&r.name).to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }
}

impl Workspace {
    pub(super) fn commit_menu(
        &self,
        row: Stateful<Div>,
        commit: &Commit,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = commit.id.clone();
        let subject = commit.subject.clone();
        let generation = self.repo_generation;
        let view = cx.weak_entity();
        row.context_menu(move |menu, _, _| {
            let view = view.clone();
            let id = id.clone();
            let subject = subject.clone();
            let copy = id.clone();
            let owner = view.clone();
            let menu = menu.item(PopupMenuItem::new(tr("查看包含此提交的分支")).on_click(
                move |_, w, cx| {
                    let _ = view.update(cx, |s, cx| {
                        if s.repo_generation == generation {
                            s.open_containing(id.clone(), subject.clone(), w, cx);
                        }
                    });
                },
            ));
            source_tools::copy_item(menu, tr("复制提交号"), copy, &owner)
        })
    }

    fn open_containing(
        &mut self,
        id: String,
        subject: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.show_overlay(Overlay::Containing, w, cx);
        if self.overlay != Overlay::Containing {
            return;
        }
        let request = self.branch_request;
        let generation = self.repo_generation;
        let query = cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索本地或远程跟踪分支")));
        let subscription = cx.subscribe(&query, |s, _, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(lookup) = &mut s.timeline.containing
            {
                lookup.selected = 0;
                lookup.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        query.update(cx, |i, cx| i.focus(w, cx));
        self.timeline.containing = Some(Lookup {
            request,
            id: id.clone(),
            subject,
            query,
            result: None,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        });
        let git = self.git_path();
        let tx = self.sender.clone();
        std::thread::spawn(move || {
            let result =
                Repository::open_with_git(root, git).and_then(|r| r.branches_containing(&id));
            let _ = tx.send(Response::Containing(generation, request, result));
        });
    }

    pub(super) fn containing_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(lookup) = &mut self.timeline.containing else {
            return false;
        };
        if !matches!(key, "up" | "down" | "enter") {
            return false;
        }
        let indexes = lookup.matches(cx);
        if indexes.is_empty() {
            return true;
        }
        if key == "enter" {
            let Some(&index) = indexes.get(lookup.selected) else {
                return true;
            };
            let name = lookup.branches()[index].name.clone();
            self.ref_history(name, w, cx);
        } else {
            lookup.selected = if key == "up" {
                lookup.selected.saturating_sub(1)
            } else {
                (lookup.selected + 1).min(indexes.len() - 1)
            };
            lookup
                .scroll
                .scroll_to_item(lookup.selected, ScrollStrategy::Center);
            cx.notify();
        }
        true
    }

    pub(super) fn containing_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(lookup) = &self.timeline.containing else {
            return div().into_any_element();
        };
        let indexes = lookup.matches(cx);
        let count = lookup.branches().len();
        let message = match &lookup.result {
            None => Some(tr("正在查询分支…").to_owned()),
            Some(Err(e)) => Some(tf!("查询失败 · {e}", "Query failed · {e}")),
            Some(Ok(_)) if count == 0 => Some(tr("没有本地或远程跟踪分支包含此提交").into()),
            _ if indexes.is_empty() => Some(tr("没有匹配的分支").into()),
            _ => None,
        };
        let card = popover_card(cx)
            .debug_selector(|| "containing-card".into())
            .w(px(510.))
            .h(px(388.))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("包含此提交的分支")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if !matches!(lookup.result, Some(Ok(_))) {
                                String::new()
                            } else if indexes.len() == count {
                                tf!("{count} 个", "{count}")
                            } else {
                                format!("{} / {count}", indexes.len())
                            }),
                    )
                    .child(
                        Button::new("close-containing")
                            .debug_selector(|| "close-containing".into())
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip(tr("关闭"))
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{:.8}   {}", lookup.id, lookup.subject)),
            )
            .child(Input::new(&lookup.query).cleanable(true))
            .when_some(message, |d, m| {
                d.child(
                    div()
                        .p_3()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(m),
                )
            })
            .child(
                uniform_list(
                    "containing-branches",
                    indexes.len(),
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let lookup = s.timeline.containing.as_ref().unwrap();
                        range
                            .map(|i| {
                                let r = &lookup.branches()[indexes[i]];
                                let local = r.kind == RefKind::Local;
                                let name = r.name.clone();
                                let short = branches::short(&name).to_owned();
                                let tip =
                                    tf!("查看 {short} 的提交历史", "View history for {short}");
                                let tint = if local {
                                    cx.theme().primary
                                } else {
                                    cx.theme().success
                                };
                                div()
                                    .id(("containing-row", i))
                                    .debug_selector(|| format!("containing-row-{i}"))
                                    .w_full()
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(i == lookup.selected, |d| d.bg(cx.theme().accent))
                                    .hover(|d| d.bg(cx.theme().accent))
                                    .child(
                                        div()
                                            .rounded_md()
                                            .px_1p5()
                                            .text_xs()
                                            .bg(tint.opacity(0.12))
                                            .text_color(tint)
                                            .child(if local { tr("本地") } else { tr("远程") }),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().truncate().text_sm().child(short),
                                    )
                                    .when(r.target == lookup.id, |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(tr("最新提交")),
                                        )
                                    })
                                    .child(
                                        gpui_component::Icon::new(IconName::ChevronRight).xsmall(),
                                    )
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(tip.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.ref_history(name.clone(), w, cx)
                                    }))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(lookup.scroll.clone())
                .flex_1()
                .min_h_0(),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("点击分支或按回车查看提交历史，工作区保持不变。")),
            );
        self.sheet(card.into_any_element(), cx)
    }
}
