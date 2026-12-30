use super::*;
use alula_core::Stash;
use alula_platform::{i18n::tr, tf};
use gpui_component::{Icon, checkbox::Checkbox};

/// The action owns a snapshot of the clicked row, independently of the preview.
pub(super) struct Confirmation {
    entry: Stash,
    target: String,
    generation: u64,
    delete: bool,
    remove: bool,
    count: Option<usize>,
}

fn description(entry: &Stash) -> (&str, &str) {
    let message = &entry.message;
    message
        .split_once(": ")
        .and_then(|(prefix, subject)| {
            prefix
                .strip_prefix("On ")
                .or_else(|| prefix.strip_prefix("WIP on "))
                .map(|branch| (subject, branch))
        })
        .unwrap_or((message, ""))
}

// Git supplies %cI. Keep the recorded date and time, as in the commit list.
fn stash_time(entry: &Stash) -> String {
    entry
        .date
        .get(..16)
        .unwrap_or(&entry.date)
        .replace('T', " ")
}

impl Workspace {
    fn stashes(&self) -> &[Stash] {
        self.snapshot.as_ref().map_or(&[], |s| s.stashes.as_slice())
    }

    pub(super) fn show_stashes(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.is_none() || self.unsaved_edits(cx) || self.editing_conflict {
            return;
        }
        self.settings.stash_open = true;
        if !self.sidebar_visible() {
            self.toggle_sidebar(cx);
        }
        self.save_settings();
        self.nav(Page::Stashes, cx);
        cx.notify();
    }

    pub(super) fn resume_stash(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self
            .stashes()
            .iter()
            .find(|e| Some(&e.id) == self.selected_stash.as_ref())
            .or_else(|| self.stashes().first())
        {
            self.preview_stash(entry.id.clone(), cx);
        } else {
            self.file_cancel.cancel();
            self.session.invalidate();
            self.listing_generation += 1;
            self.selected = None;
            self.selected_stash = None;
            self.compared_files.clear();
            self.comparison.tree = Arc::default();
            self.comparison.summary = None;
            self.comparison.loading = false;
            self.comparison.error = None;
            self.unload_document();
            self.status = tr("暂无贮藏").into();
        }
    }

    pub(super) fn sync_stashes(
        &mut self,
        previous: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::take(&mut self.reveal_stash)
            && let Some(entry) = self.stashes().first()
        {
            let id = entry.id.clone();
            self.drawers
                .stash_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            self.drawers.stash_path = None;
            search::replace_input(&self.stash_filter, "", window, cx);
            self.selected_stash = Some(id.clone());
            if self.page == Page::Stashes {
                self.preview_stash(id, cx);
            }
            self.show_stashes(cx);
        } else if !self
            .stashes()
            .iter()
            .any(|e| Some(&e.id) == self.selected_stash.as_ref())
        {
            self.drawers.stash_path = None;
            // Settings defers review replies. Invalidate the old preview now
            // so only the replacement listing can be accepted on return.
            let previewing = self.page == Page::Stashes
                || (self.page == Page::Settings && self.settings_return_page == Page::Stashes);
            if previewing {
                search::replace_input(&self.stash_filter, "", window, cx);
            }
            self.selected_stash = self
                .stashes()
                .get(
                    previous
                        .unwrap_or(0)
                        .min(self.stashes().len().saturating_sub(1)),
                )
                .map(|e| e.id.clone());
            if previewing && (previous.is_some() || self.selected_stash.is_some()) {
                self.resume_stash(cx);
            }
        }
    }

    pub(super) fn stash_controls(&self, cx: &Context<Self>) -> [Button; 2] {
        [
            Button::new("new-stash")
                .debug_selector(|| "new-stash".into())
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .tooltip(tr("贮藏当前修改…"))
                .disabled(self.busy || self.snapshot.as_ref().is_none_or(|s| s.changes.is_empty()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|s, _, w, cx| s.show_dialog(Dialog::Stash, w, cx))),
            Button::new("refresh-stash")
                .debug_selector(|| "refresh-stash".into())
                .ghost()
                .xsmall()
                .icon(refresh_icon())
                .tooltip(tr("刷新贮藏"))
                .disabled(self.busy)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
        ]
    }

    pub(super) fn stash_card(&self, cx: &App) -> Div {
        let Some(entry) = self
            .stashes()
            .iter()
            .find(|e| Some(&e.id) == self.selected_stash.as_ref())
        else {
            return div();
        };
        let (subject, branch) = description(entry);
        div()
            .mx_1()
            .p_2()
            .rounded_md()
            .bg(cx.theme().muted)
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(subject.to_owned()),
            )
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{}  ·  {}  {branch}",
                        entry.selector,
                        stash_time(entry)
                    )),
            )
    }

    pub(super) fn stash_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.stashes().is_empty() {
            return div()
                .debug_selector(|| "stash-empty".into())
                .text_xs()
                .p_3()
                .child(tr("暂无贮藏"))
                .into_any_element();
        }
        let list = uniform_list(
            "stash-list",
            self.stashes().len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                range.map(|i| s.stash_row(i, cx)).collect::<Vec<_>>()
            }),
        );
        viewport::scroll_list("stash-scroll", list, &self.drawers.stash_scroll)
            .size_full()
            .into_any_element()
    }

    fn stash_row(&self, i: usize, cx: &Context<Self>) -> AnyElement {
        let entry = &self.stashes()[i];
        let id = entry.id.clone();
        let (subject, branch) = description(entry);
        let selected = self.page == Page::Stashes && Some(&id) == self.selected_stash.as_ref();
        let details = format!("{}  ·  {}\n{}", entry.selector, entry.date, entry.message);
        let actions = div()
            .debug_selector(|| format!("stash-actions-{i}"))
            .flex()
            .flex_shrink_0()
            .invisible()
            .group_hover("stash-row", |d| d.visible())
            .children([false, true].map(|delete| {
                let entry = entry.clone();
                let (action, icon, tip) = if delete {
                    (
                        "stash-delete",
                        Icon::default()
                            .path("icons/alula-trash.svg")
                            .text_color(cx.theme().danger),
                        tr("删除整条贮藏"),
                    )
                } else {
                    (
                        "stash-restore",
                        Icon::new(IconName::Undo2),
                        tr("恢复整条贮藏"),
                    )
                };
                Button::new((action, i))
                    .debug_selector(|| format!("{action}-{i}"))
                    .ghost()
                    .xsmall()
                    .icon(icon)
                    .tooltip(format!("{tip} · {}", entry.selector))
                    .disabled(self.busy)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.ask_stash(entry.clone(), delete, w, cx);
                    }))
            }));
        let title = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(21.))
            .gap_1()
            .child(
                div()
                    .debug_selector(|| format!("stash-title-{i}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(subject.to_owned()),
            )
            .child(actions);
        let metadata = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(18.))
            .gap_1()
            .text_size(px(11.))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .debug_selector(|| format!("stash-branch-{i}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{}  {branch}", entry.selector)),
            )
            .child(
                div()
                    .debug_selector(|| format!("stash-date-{i}"))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .child(stash_time(entry)),
            );
        div()
            .id(("stash-preview", i))
            .debug_selector(|| format!("stash-preview-{i}"))
            .group("stash-row")
            .w_full()
            .h(px(48.))
            .pl_1()
            .pr_2()
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .rounded_md()
            .when(selected, |d| d.bg(cx.theme().primary.opacity(0.12)))
            .when(!selected, |d| d.hover(|d| d.bg(cx.theme().accent)))
            .child(Icon::new(IconName::Inbox).small())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .flex_1()
                    .min_w_0()
                    .child(title)
                    .child(metadata),
            )
            .tooltip(move |w, cx| {
                let text = details.clone();
                gpui_component::tooltip::Tooltip::element(move |_, _| {
                    div().max_w(px(520.)).child(text.clone())
                })
                .build(w, cx)
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.unsaved_edits(cx) || s.editing_conflict {
                    return;
                }
                search::replace_input(&s.stash_filter, "", w, cx);
                s.focus.focus(w);
                if s.selected_stash.as_ref() != Some(&id) {
                    s.drawers.stash_path = None;
                }
                s.selected_stash = Some(id.clone());
                if s.page == Page::Stashes {
                    s.preview_stash(id.clone(), cx);
                } else {
                    s.nav(Page::Stashes, cx);
                }
            }))
            .into_any_element()
    }

    fn ask_stash(&mut self, entry: Stash, delete: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(snap), Some(root)) = (&self.snapshot, &self.root) else {
            return;
        };
        if self.busy || self.dialog != Dialog::None {
            return;
        }
        let generation = self.repo_generation;
        let id = entry.id.clone();
        self.stash_prompt = Some(Confirmation {
            entry,
            target: snap.branch.clone(),
            generation,
            delete,
            remove: false,
            count: None,
        });
        self.dialog = Dialog::ConfirmStash;
        self.focus.focus(w);
        if !delete {
            let reader = self.review_reader(root);
            let task = cx.background_executor().spawn(async move {
                let files = reader(CancellationToken::default()).and_then(|r| r.stash_files(&id));
                (id, files)
            });
            cx.spawn(async move |weak, cx| {
                let (id, files) = task.await;
                let _ = weak.update(cx, |s, cx| {
                    if let Some(p) = &mut s.stash_prompt
                        && p.generation == generation
                        && p.entry.id == id
                    {
                        p.count = files.ok().map(|v| v.len());
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn stash_confirmation(&self, cx: &Context<Self>) -> AnyElement {
        let Some(p) = &self.stash_prompt else {
            return div().into_any_element();
        };
        let title = if p.delete {
            tr("永久删除这条贮藏？")
        } else {
            tr("恢复整条贮藏？")
        };
        let message = if p.delete {
            tr("只删除这条贮藏，不影响本地文件。").to_owned()
        } else if let Some(n) = p.count {
            tf!(
                "将全部 {n} 个文件的修改恢复到当前工作树 {}。",
                "Restore all {n} files to the current worktree ({}).",
                p.target
            )
        } else {
            tf!(
                "将整条贮藏恢复到当前工作树 {}。",
                "Restore the entire stash to the current worktree ({}).",
                p.target
            )
        };
        prompt::backdrop()
            .child(
                prompt::card(cx, px(448.))
                    .debug_selector(|| "stash-confirm".into())
                    .child(
                        prompt::heading()
                            .debug_selector(|| {
                                if p.delete {
                                    "stash-delete-title"
                                } else {
                                    "stash-restore-title"
                                }
                                .into()
                            })
                            .child(title),
                    )
                    .child(
                        div()
                            .line_clamp(3)
                            .child(format!("{}  ·  {}", p.entry.selector, p.entry.message)),
                    )
                    .child(message)
                    .when(!p.delete, |d| {
                        d.child(
                            Checkbox::new("stash-pop")
                                .debug_selector(|| "stash-pop".into())
                                .checked(p.remove)
                                .label(tr("恢复成功后移除这条贮藏"))
                                .on_click(cx.listener(|s, v: &bool, _, cx| {
                                    if let Some(p) = &mut s.stash_prompt {
                                        p.remove = *v;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                action_button("cancel-stash")
                                    .debug_selector(|| "cancel-stash".into())
                                    .ghost()
                                    .label(tr("取消"))
                                    .on_click(cx.listener(|s, _, w, cx| s.close_dialog(w, cx))),
                            )
                            .child(
                                action_button("confirm-stash")
                                    .debug_selector(|| "confirm-stash".into())
                                    .primary()
                                    .disabled(self.busy)
                                    .label(if p.delete {
                                        tr("删除贮藏")
                                    } else {
                                        tr("恢复贮藏")
                                    })
                                    .on_click(cx.listener(|s, _, w, cx| s.confirm_stash(w, cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn confirm_stash(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.stash_prompt.take() else {
            return;
        };
        self.close_dialog(w, cx);
        if p.generation != self.repo_generation {
            return;
        }
        let id = p.entry.id;
        if p.delete {
            self.operation(tr("删除贮藏"), move |repo| repo.stash_drop(&id), cx);
        } else {
            self.operation(
                tr("恢复贮藏"),
                move |repo| repo.restore_stash_to(&id, &p.target, p.remove),
                cx,
            );
        }
    }
}
