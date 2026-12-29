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
        self.listing_generation += 1;
        let listing = self.listing_generation;
        self.comparison.loading = true;
        self.comparison.error = None;
        self.comparison.summary = None;
        self.comparison.trees = None;
        self.drawers
            .stash_files_scroll
            .scroll_to_item(0, ScrollStrategy::Top);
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
            let _ = tx.send(Response::StashFiles(generation, listing, id, result));
            let _ = wake.try_send(());
        });
        cx.notify();
    }
}
