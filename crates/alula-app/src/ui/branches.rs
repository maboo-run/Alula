use super::*;
use alula_core::RefKind;
use alula_platform::i18n::tr;
use alula_platform::tf;
use workbench::compact;

const REF_HEIGHT: f32 = 34.;

// Menu rows only need the label and kind. Keep the ordering between animation
// frames and discard it when the repository or its references change.
#[derive(Default)]
pub(super) struct RefMenus {
    branches: Option<Arc<BranchRows>>,
    pub comparison: Option<CompareRows>,
}

pub(super) struct RefRow {
    pub name: String,
    pub kind: RefKind,
}
impl From<&alula_core::Reference> for RefRow {
    fn from(r: &alula_core::Reference) -> Self {
        Self {
            name: r.name.clone(),
            kind: r.kind,
        }
    }
}

pub(super) struct CompareRows {
    pub query: String,
    pub base: String,
    pub entries: Arc<Vec<RefRow>>,
}

#[derive(Default)]
pub(super) struct BranchRows {
    query: String,
    groups: [bool; 3],
    attached: bool,
    headers: [usize; 3],
    counts: [usize; 3],
    pub entries: Vec<Option<RefRow>>,
}

pub(super) fn short(name: &str) -> &str {
    ["refs/heads/", "refs/remotes/", "refs/tags/"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name)
}
// The query is trimmed and case-folded by the caller, once per edit.
pub(super) fn matches_ref(name: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let label = if query.starts_with("refs/") {
        name
    } else {
        short(name)
    };
    label.to_lowercase().contains(query)
}

fn branch_tip(name: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |w, cx| {
        let name = name.clone();
        gpui_component::tooltip::Tooltip::element(move |_, _| {
            div()
                .debug_selector(|| format!("full-branch-{name}"))
                .child(name.clone())
        })
        .build(w, cx)
    }
}
impl Workspace {
    pub(super) fn branch_picker(
        &self,
        snap: &Snapshot,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let tracking = snap
            .review
            .tracking
            .as_ref()
            .filter(|t| t.behind > 0 || t.ahead > 0);
        let label = if narrow {
            tabs::filename(&snap.branch, 12)
        } else {
            compact(&snap.branch)
        };
        let name = div()
            .min_w_0()
            .truncate()
            .debug_selector(|| "branch-button-label".into())
            .line_height(relative(1.5))
            .child(label);
        let mut content = div()
            .flex()
            .items_center()
            .gap_1()
            .max_w(px(if narrow { 132. } else { 218. }))
            .child(name);
        let mut tip = snap.branch.clone();
        if let Some(t) = tracking {
            let up_color = if cx.theme().is_dark() {
                rgb(0x66cc9b)
            } else {
                rgb(0x197751)
            };
            tip.push_str(&tf!(" · 上游 {}", " · Upstream {}", short(&t.upstream)));
            for (id, arrow, count, meaning, color) in [
                ("behind", "↓", t.behind, tr("落后"), cx.theme().primary),
                ("ahead", "↑", t.ahead, tr("领先"), Hsla::from(up_color)),
            ] {
                if count == 0 {
                    continue;
                }
                tip.push_str(&tf!(
                    "  {arrow} {meaning} {count} 个提交",
                    "  {arrow} {count} {meaning}"
                ));
                content = content.child(
                    div()
                        .debug_selector(|| format!("branch-{id}-{count}"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .child(format!("{arrow}{count}")),
                );
            }
        }
        Button::new("branch-picker")
            .debug_selector(|| "branch-picker".into())
            .icon(IconName::ChevronDown)
            .child(content)
            .small()
            .ghost()
            .tooltip(tip)
            .on_click(cx.listener(|s, _, w, cx| s.show_overlay(Overlay::Branches, w, cx)))
    }

    pub(super) fn branch_rows(&mut self, cx: &App) -> Arc<BranchRows> {
        let Some(snapshot) = &self.snapshot else {
            return Arc::default();
        };
        let query = self.branch_query.read(cx).value().to_lowercase();
        if let Some(cached) = &self.ref_menus.branches
            && cached.query == query
            && cached.groups == self.branch_groups
        {
            return cached.clone();
        }
        let mut rows = BranchRows {
            query,
            groups: self.branch_groups,
            ..Default::default()
        };
        let mut groups: [Vec<Option<RefRow>>; 3] = Default::default();
        for r in &snapshot.refs {
            let i = match r.kind {
                RefKind::Local => 0,
                RefKind::Remote => 1,
                RefKind::Tag => 2,
            };
            let current = i == 0 && short(&r.name) == snapshot.branch;
            rows.attached |= current;
            if !rows.query.is_empty() && !short(&r.name).to_lowercase().contains(&rows.query) {
                continue;
            }
            rows.counts[i] += 1;
            if rows.groups[i] || !rows.query.is_empty() {
                let row = Some(RefRow::from(r));
                if current {
                    groups[i].insert(0, row);
                } else {
                    groups[i].push(row);
                }
            }
        }
        for (i, group) in groups.into_iter().enumerate() {
            rows.headers[i] = rows.entries.len();
            rows.entries.push(None);
            rows.entries.extend(group);
        }
        let rows = Arc::new(rows);
        self.ref_menus.branches = Some(rows.clone());
        rows
    }
    pub(super) fn compare_ref(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        self.overlay = Overlay::None;
        if self.page == Page::Code && self.comparison.base != name {
            self.comparison.prefer_source(self.selected.clone());
        }
        self.review_filter
            .update(cx, |i, cx| i.set_value("", w, cx));
        self.comparison.base = name;
        self.branch_query.update(cx, |s, cx| s.set_value("", w, cx));
        self.focus.focus(w);
        if self.page == Page::Compare {
            self.load_changed_files(cx)
        } else {
            self.nav(Page::Compare, cx)
        }
    }

    pub(super) fn ref_history(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(w, cx);
        self.branch_query.update(cx, |s, cx| s.set_value("", w, cx));
        self.show_history(name, None, String::new(), w, cx);
    }

    pub(super) fn choose_branch(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .snapshot
            .as_ref()
            .is_some_and(|snap| name == format!("refs/heads/{}", snap.branch))
        {
            self.close_overlay(w, cx);
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.busy || self.has_any_edits(cx) {
            self.status = tr("切换前请等待操作完成并处理未保存的文件").into();
            cx.notify();
            return;
        }
        self.branch_request += 1;
        let seq = self.branch_request;
        let g = self.repo_generation;
        let tx = self.sender.clone();
        let git = self.git_path();
        std::thread::spawn(move || {
            let result =
                Repository::open_with_git(root, git).and_then(|repo| repo.branch_worktree(&name));
            let _ = tx.send(Response::BranchLocation(g, seq, name, result));
        });
    }

    pub(super) fn confirm_switch(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        let request = self.branch_request;
        let g = self.repo_generation;
        let title = if name.starts_with("refs/tags/") {
            tr("检出标签会进入分离 HEAD，继续吗？")
        } else if name.starts_with("refs/remotes/") {
            tr("切换到跟踪该远程分支的本地分支，若不存在则新建？")
        } else {
            tr("切换分支？")
        };
        let answer = prompt::ask(
            w,
            PromptLevel::Warning,
            title,
            Some(&name),
            &[tr("取消"), tr("切换")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            if answer.await == Ok(1) {
                let _ = weak.update(cx, |s, cx| {
                    if s.repo_generation == g
                        && request == s.branch_request
                        && s.overlay == Overlay::Branches
                    {
                        s.overlay = Overlay::None;
                        s.operation(tr("切换分支"), move |repo| repo.branch_switch(&name), cx);
                    }
                });
            }
        })
        .detach()
    }
    pub(super) fn branches_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.overlay == Overlay::Worktrees {
            return self.worktrees_view(cx);
        }
        let rows = self.branch_rows(cx);
        let branch = self
            .snapshot
            .as_ref()
            .map(|s| s.branch.clone())
            .unwrap_or_default();
        let attached = rows.attached;
        let file = self.can_commit_file();
        let icon = |name| gpui_component::Icon::new(name).small().into_any_element();
        let actions = [
            (icon(IconName::Plus), tr("新建分支…")),
            (icon(IconName::Check), tr("提交当前文件…")),
            (icon(IconName::CircleCheck), tr("提交暂存区…")),
            (refresh_icon().small().into_any_element(), "Fetch"),
            (icon(IconName::ArrowDown), "Pull…"),
            (icon(IconName::ArrowUp), "Push…"),
            (icon(IconName::FolderOpen), "Worktree…"),
        ];
        let card = popover_card(cx)
            .flex()
            .flex_col()
            .gap_2()
            .debug_selector(|| "branch-card".into())
            .w(px(616.))
            .h(px(422.))
            .p_3()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1()
                            .child(tr("分支与 Git 操作")),
                    )
                    .child(
                        div()
                            .id("branch-current")
                            .debug_selector(|| "branch-current".into())
                            .tooltip(branch_tip(branch.clone()))
                            .line_height(px(20.))
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .bg(cx.theme().accent)
                            .text_color(cx.theme().primary)
                            .child(compact(&branch)),
                    )
                    .child(
                        Button::new("close-branch")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    ),
            )
            .child(Input::new(&self.branch_query).cleanable(true))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().h(px(9. * REF_HEIGHT)).child(
                            uniform_list(
                                "references",
                                rows.entries.len(),
                                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .filter_map(|i| {
                                            let row = rows.entries.get(i)?;
                                            let group =
                                                rows.headers.partition_point(|&header| header <= i)
                                                    - 1;
                                            let mut line = div()
                                                .id(("ref-row", i))
                                                .debug_selector(|| format!("branch-entry-{i}"))
                                                .w_full()
                                                .flex()
                                                .gap_1()
                                                .items_center()
                                                .h(px(REF_HEIGHT))
                                                .px_2()
                                                .rounded_md()
                                                .cursor_pointer()
                                                .hover(|d| d.bg(cx.theme().muted));
                                            if let Some(r) = row {
                                                let name = r.name.clone();
                                                let copy = short(&name).to_string();
                                                let history = name.clone();
                                                let active = r.kind == RefKind::Local
                                                    && short(&name) == branch;
                                                line = line
                                                    .when(i - group - 1 == s.branch_index, |d| {
                                                        d.bg(cx.theme().accent)
                                                    })
                                                    .child(
                                                        div()
                                                            .w(px(18.))
                                                            .flex()
                                                            .justify_center()
                                                            .text_color(cx.theme().primary)
                                                            .when(active, |d| {
                                                                d.child(
                                                                    gpui_component::Icon::new(
                                                                        IconName::Check,
                                                                    )
                                                                    .small(),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .id(("branch-name", i))
                                                            .debug_selector(|| {
                                                                format!("branch-name-{i}")
                                                            })
                                                            .line_height(relative(1.55))
                                                            .tooltip(branch_tip(copy.clone()))
                                                            .truncate()
                                                            .child(compact(&copy)),
                                                    )
                                                    .child(
                                                        Button::new(("ref-history", i))
                                                            .debug_selector(|| {
                                                                format!("ref-history-{i}")
                                                            })
                                                            .xsmall()
                                                            .ghost()
                                                            .label(tr("历史"))
                                                            .tooltip(tf!(
                                                                "查看 {} 的提交历史  ⌥↵",
                                                                "View commit history for {}  ⌥↵",
                                                                copy
                                                            ))
                                                            .on_click(cx.listener(
                                                                move |s, _, w, cx| {
                                                                    cx.stop_propagation();
                                                                    s.ref_history(
                                                                        history.clone(),
                                                                        w,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(("copy-ref", i))
                                                            .small()
                                                            .ghost()
                                                            .tooltip(copy.clone())
                                                            .icon(IconName::Copy)
                                                            .on_click(move |_, _, cx| {
                                                                cx.stop_propagation();
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        copy.clone(),
                                                                    ),
                                                                )
                                                            }),
                                                    )
                                                    .on_click(cx.listener(move |s, _, w, cx| {
                                                        s.choose_branch(name.clone(), w, cx)
                                                    }));
                                            } else {
                                                let expanded = s.branch_groups[group]
                                                    || !s.branch_query.read(cx).value().is_empty();
                                                let n = rows.counts[group];
                                                line = line
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(
                                                        gpui_component::Icon::new(if expanded {
                                                            IconName::ChevronDown
                                                        } else {
                                                            IconName::ChevronRight
                                                        })
                                                        .xsmall(),
                                                    )
                                                    .child(
                                                        [
                                                            tr("本地分支"),
                                                            tr("远程分支"),
                                                            tr("标签"),
                                                        ][group],
                                                    )
                                                    .child(
                                                        div()
                                                            .rounded_full()
                                                            .px_2()
                                                            .bg(cx.theme().muted)
                                                            .child(n.to_string()),
                                                    )
                                                    .on_click(cx.listener(move |s, _, _, cx| {
                                                        s.branch_groups[group] =
                                                            !s.branch_groups[group];
                                                        s.branch_index = 0;
                                                        cx.notify()
                                                    }));
                                            }
                                            Some(line)
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .map(|list| {
                                viewport::scroll_list("branches-scroll", list, &self.branch_scroll)
                            })
                            .size_full(),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .p_2()
                            .gap_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .w(px(176.))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr("Git 操作")),
                            )
                            .children(actions.into_iter().enumerate().map(|(i, (icon, label))| {
                                Button::new(("branch-action", i))
                                    .debug_selector(|| format!("branch-action-{i}"))
                                    .small()
                                    .ghost()
                                    .w_full()
                                    .child(
                                        div()
                                            .flex()
                                            .w(px(134.))
                                            .items_center()
                                            .gap_2()
                                            .text_size(px(13.))
                                            .child(icon)
                                            .child(label),
                                    )
                                    .tooltip(match i {
                                        1 if !file => tr("仅限选中含未暂存修改的已跟踪文件"),
                                        2 if !self.commit_ready() => tr("暂存区没有可提交的改动"),
                                        1 | 2 | 4 | 5 if !attached => tr("请先切换到本地分支"),
                                        _ => label,
                                    })
                                    .disabled(
                                        self.busy
                                            || (!attached && matches!(i, 1 | 2 | 4 | 5))
                                            || i == 1 && !file
                                            || i == 2 && !self.commit_ready(),
                                    )
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        if matches!(i, 3..=5) {
                                            s.overlay = Overlay::None
                                        }
                                        match i {
                                            0 => s.show_dialog(Dialog::Branch, w, cx),
                                            1 => s.show_dialog(Dialog::CommitFile, w, cx),
                                            2 => s.show_dialog(Dialog::Commit, w, cx),
                                            3 => {
                                                s.operation("Fetch", |r| r.fetch().map(|_| ()), cx)
                                            }
                                            4 => s.start_transfer(Direction::Pull, w, cx),
                                            5 => s.start_transfer(Direction::Push, w, cx),
                                            _ => s.show_overlay(Overlay::Worktrees, w, cx),
                                        }
                                        cx.notify()
                                    }))
                            })),
                    ),
            );
        self.sheet(card.into_any_element(), cx)
    }
    pub(super) fn can_commit_file(&self) -> bool {
        self.content_loaded
            && !self.review_readonly()
            && matches!(self.page, Page::Code | Page::Changes)
            && !self.editing_conflict
            && (self.page != Page::Changes || !self.staged)
            && self.snapshot.as_ref().is_some_and(|s| {
                s.changes.iter().any(|c| {
                    Some(&c.path) == self.selected.as_ref() && c.index == ' ' && c.worktree == 'M'
                })
            })
    }
}
