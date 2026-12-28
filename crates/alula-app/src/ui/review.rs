use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

impl Workspace {
    pub(super) fn load_history(&mut self, append: bool, cx: &mut Context<Self>) {
        if append && (self.history_loading || !self.history_more) {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        self.drawers.history_error = false;
        if !append {
            self.drawers.saved_commit = None;
            self.drawers
                .history_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            self.history_more = false;
            self.history.clear();
            self.timeline.reset_pages(self.history_anchor.is_some());
            self.selected_commit = None;
            if self.page == Page::History {
                self.listing_generation += 1;
                self.file_cancel.cancel();
                self.session.invalidate();
                self.selected = None;
                self.unload_document();
                self.comparison.loading = false;
                self.comparison.error = None;
                self.compared_files.clear();
                self.comparison.tree = Arc::default();
            }
        }
        self.history_loading = true;
        self.history_generation += 1;
        let seq = self.history_generation;
        let scope = self.timeline.scope.clone();
        let revision = self
            .history_anchor
            .as_ref()
            .map(|a| a.id.clone())
            .or_else(|| self.timeline.next_revision.take())
            .or_else(|| self.timeline.branch.clone());
        let query = if self.history_anchor.is_some() {
            String::new()
        } else {
            self.timeline.query.clone()
        };
        let skip = self.history.len();
        let generation = self.repo_generation;
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        let reader = self.review_reader(&root);
        self.status = tr("正在加载提交历史…").into();
        std::thread::spawn(move || {
            let result = reader(CancellationToken::default()).and_then(|r| {
                let scope = match scope {
                    Some(scope) => scope,
                    None => Arc::new(r.history_scope(revision.as_deref())?),
                };
                let commits = r.history_page(&scope, skip, 81, &query)?;
                Ok((scope, commits))
            });
            let _ = tx.send(Response::History(generation, seq, result, append));
            let _ = wake.try_send(());
        });
        cx.notify();
    }
    pub(super) fn load_changed_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.page == Page::Compare && !self.has_compare_base(&self.comparison.base) {
            self.comparison.base = self
                .compare_refs(cx)
                .first()
                .map(|r| r.name.clone())
                .unwrap_or_default();
        }
        let target = if self.page == Page::History {
            let Some(id) = self.selected_commit.clone() else {
                return;
            };
            DiffTarget::Commit(id)
        } else {
            let base = self.comparison.base.clone();
            let head = "HEAD".to_owned();
            let (old, new) = if self.comparison.reversed {
                (head, base)
            } else {
                (base, head)
            };
            DiffTarget::Between { old, new }
        };
        self.remember_comparison();
        self.comparison.summary = None;
        self.comparison.trees = None;
        self.comparison.loading = true;
        self.comparison.error = None;
        if let Some(p) = self.selected.clone() {
            self.session.request(p);
        }
        self.file_cancel.cancel();
        self.selected = None;
        self.compared_files.clear();
        self.comparison.tree = Arc::default();
        self.unload_document();
        self.active_compare = Some(target.clone());
        if self.page == Page::Compare && self.comparison.base.is_empty() {
            self.comparison.loading = false;
            self.comparison.error = Some(tr("没有其他分支或标签可供对比").into());
            cx.notify();
            return;
        }
        self.listing_generation += 1;
        let page = self.page;
        let previous = if page == Page::Compare {
            self.comparison.take_listing()
        } else {
            None
        };
        let q = self.listing_generation;
        let g = self.repo_generation;
        let reader = self.review_reader(&root);
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        std::thread::spawn(move || {
            let result = reader(CancellationToken::default())
                .and_then(|r| comparison::Listing::load(&r, target, previous));
            let _ = tx.send(Response::Files(g, q, page, result));
            let _ = wake.try_send(());
        });
        cx.notify();
    }
    pub(super) fn commit_card(&self, cx: &Context<Self>) -> AnyElement {
        let Some(c) = self
            .history
            .iter()
            .find(|c| Some(&c.id) == self.selected_commit.as_ref())
        else {
            return div().into_any_element();
        };
        let labels = self.timeline.labels(&c.id);
        // Let the message wrap to the pane, then scroll it independently so
        // even a long subject cannot push the parent IDs below the card.
        let message = div()
            .id(SharedString::from(c.id.clone()))
            .min_h(px(24.))
            .overflow_y_scroll()
            .child(
                div()
                    .debug_selector(|| "commit-subject".into())
                    .font_weight(FontWeight::MEDIUM)
                    .child(c.subject.clone()),
            )
            .when(!labels.is_empty(), |d| {
                d.child(div().flex().flex_wrap().gap_1().pt_1().children(
                    labels.iter().enumerate().map(|(i, name)| {
                        let full = name.clone();
                        timeline::ref_badge(name, 0, cx)
                            .max_w(relative(1.))
                            .id(("detail-ref", i))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                            })
                    }),
                ))
            })
            .when(!c.body.is_empty(), |d| {
                d.child(div().text_xs().child(c.body.clone()))
            });
        let card = div()
            .debug_selector(|| "commit-details".into())
            .id("commit-details")
            .mx_1()
            .p_2()
            .flex()
            .flex_col()
            .max_h(relative(0.55))
            .overflow_y_scroll()
            .rounded_md()
            .bg(cx.theme().muted)
            .child(message)
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{}  ·  {:.8}  ·  {:.10}", c.author, c.id, c.date)),
            )
            .when(!c.parents.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "commit-parents".into())
                        .flex_shrink_0()
                        .text_xs()
                        .child(tf!(
                            "父提交  {}",
                            "Parent  {}",
                            c.parents
                                .iter()
                                .map(|id| format!("{id:.8}"))
                                .collect::<Vec<_>>()
                                .join("  ")
                        )),
                )
            });
        self.commit_menu(card, c, cx).into_any_element()
    }
    pub(super) fn preview_stash(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.file_cancel.cancel();
        self.session.invalidate();
        self.unload_document();
        self.selected_stash = Some(id.clone());
        self.selected = None;
        self.compared_files.clear();
        self.comparison.tree = Arc::default();
        let reader = self.review_reader(&root);
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        let generation = self.repo_generation;
        std::thread::spawn(move || {
            let result = reader(CancellationToken::default()).and_then(|r| r.stash_files(&id));
            let _ = tx.send(Response::StashFiles(generation, id, result));
            let _ = wake.try_send(());
        });
        cx.notify();
    }
    fn stashes_list(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("stashes-page")
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_3()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().text_lg().child(tr("贮藏")))
                    .child(
                        Button::new("new-stash")
                            .label(tr("贮藏当前修改…"))
                            .primary()
                            .on_click(
                                cx.listener(|s, _, w, cx| s.show_dialog(Dialog::Stash, w, cx)),
                            ),
                    ),
            )
            .children(
                self.snapshot
                    .iter()
                    .flat_map(|s| s.stashes.iter())
                    .enumerate()
                    .map(|(i, stash)| {
                        let id = stash.id.clone();
                        let preview = id.clone();
                        let pop = id.clone();
                        let drop_id = id.clone();
                        div()
                            .flex()
                            .flex_col()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .bg(cx.theme().muted)
                            .child(format!("{} · {}", stash.selector, stash.message))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        Button::new(("preview", i))
                                            .label(tr("预览"))
                                            .small()
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                s.preview_stash(preview.clone(), cx)
                                            })),
                                    )
                                    .child(
                                        Button::new(("apply", i))
                                            .label(tr("应用"))
                                            .small()
                                            .disabled(self.busy)
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                let id = id.clone();
                                                s.operation(
                                                    "Apply stash",
                                                    move |r| r.stash_apply(&id),
                                                    cx,
                                                )
                                            })),
                                    )
                                    .child(
                                        Button::new(("pop", i))
                                            .label(tr("应用并移除"))
                                            .small()
                                            .disabled(self.busy)
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                let id = pop.clone();
                                                s.operation(
                                                    "Pop stash",
                                                    move |r| r.stash_pop(&id),
                                                    cx,
                                                )
                                            })),
                                    )
                                    .child(
                                        Button::new(("drop", i))
                                            .label(tr("删除…"))
                                            .small()
                                            .disabled(self.busy)
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                let generation = s.repo_generation;
                                                let id = drop_id.clone();
                                                let answer = prompt::ask(
                                                    w,
                                                    PromptLevel::Critical,
                                                    tr("永久删除这条贮藏？"),
                                                    Some(&id),
                                                    &[tr("取消"), tr("删除")],
                                                    cx,
                                                );
                                                cx.spawn_in(w, async move |weak, cx| {
                                                    if answer.await == Ok(1) {
                                                        let _ = weak.update_in(cx, |s, _, cx| {
                                                            if s.repo_generation == generation {
                                                                s.operation(
                                                                    "Delete stash",
                                                                    move |r| r.stash_drop(&id),
                                                                    cx,
                                                                )
                                                            }
                                                        });
                                                    }
                                                })
                                                .detach();
                                            })),
                                    ),
                            )
                    }),
            )
            .into_any_element()
    }
    pub(super) fn stashes_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let side = h_resizable("stash-view")
            .child(
                resizable_panel()
                    .size(px(310.))
                    .size_range(px(200.)..px(420.))
                    .child(self.stashes_list(cx)),
            )
            .child(
                resizable_panel()
                    .size(px(220.))
                    .size_range(px(150.)..px(340.))
                    .child(self.file_list(cx)),
            )
            .into_any_element();
        self.split(side, self.content_panel(None, cx), cx)
    }
}
