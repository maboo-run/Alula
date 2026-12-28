//! The review owns its requests and selection. Nothing here navigates the main
//! editor or changes its tabs, scroll position, history or hunk selection.
use super::*;
use alula_core::BranchReview;
use alula_platform::i18n::tr;
use alula_platform::tf;

#[derive(Default)]
pub(super) struct Transfer {
    pub serial: u64,
    token: CancellationToken,
    mode: Direction,
    loading: bool,
    pub applying: bool,
    error: Option<String>,
    plan: Option<Arc<BranchReview>>,
    commits: Vec<Commit>,
    selected: usize, // 0 is the combined diff
    files: Vec<PathBuf>,
    file: usize,
    in_files: bool,
    display: diff::Display,
    diff: Option<Vec<DiffRow>>,
    authors: [String; 2],
    list_scroll: UniformListScrollHandle,
    file_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
}
impl Transfer {
    pub(super) fn selected_text(&self) -> Option<String> {
        self.display.selected_text(self.diff.as_ref()?)
    }
}
pub(super) enum Reply {
    Plan(Arc<BranchReview>, Vec<Commit>, Vec<PathBuf>),
    More(Vec<Commit>),
    Files(Vec<PathBuf>),
    Preview(Vec<DiffRow>, [String; 2]),
}
enum Request {
    Plan(Direction, bool),
    More(Arc<BranchReview>, usize),
    Files(DiffTarget),
    Preview(DiffTarget, PathBuf),
}
impl Request {
    fn run(self, r: Repository, stop: &AtomicBool) -> anyhow::Result<Reply> {
        Ok(match self {
            Self::Plan(mode, fetch) => {
                if fetch {
                    r.fetch()?;
                }
                let plan = match mode {
                    Direction::Pull => r.review_pull()?,
                    Direction::Push => r.review_push()?,
                };
                let commits = r.transfer_history(&plan, 0, 200)?;
                let paths = if plan.count() > 0 {
                    r.changed_files(&plan.target())?
                } else {
                    vec![]
                };
                Reply::Plan(Arc::new(plan), commits, paths)
            }
            Self::More(plan, skip) => Reply::More(r.transfer_history(&plan, skip, 200)?),
            Self::Files(target) => Reply::Files(r.changed_files(&target)?),
            Self::Preview(target, path) => {
                let diff = r.diff(&target, &path)?;
                let mut authors = r.file_authors(&target, &path).unwrap_or_default();
                if diff.old.is_none() {
                    authors[0] = tr("无此文件").into()
                }
                if diff.new.is_none() {
                    authors[1] = tr("无此文件").into()
                }
                let before = String::from_utf8(diff.old.unwrap_or_default())
                    .map_err(|_| anyhow::anyhow!(tr("二进制文件无法显示文本差异")))?;
                let after = String::from_utf8(diff.new.unwrap_or_default())
                    .map_err(|_| anyhow::anyhow!(tr("二进制文件无法显示文本差异")))?;
                Reply::Preview(
                    alula_code::highlighted_diff(&path, &before, &after, stop)?,
                    authors,
                )
            }
        })
    }
}
impl Transfer {
    pub fn cancel(&mut self) {
        self.token.cancel();
        *self = Self {
            serial: self.serial + 1,
            ..Default::default()
        };
    }
    fn target(&self) -> Option<DiffTarget> {
        if self.selected == 0 {
            Some(self.plan.as_ref()?.target())
        } else {
            Some(DiffTarget::Commit(
                self.commits.get(self.selected - 1)?.id.clone(),
            ))
        }
    }
    pub(super) fn ready(&self) -> bool {
        !self.loading && !self.applying && self.plan.as_ref().is_some_and(|p| p.can_apply())
    }
    fn label(&self) -> &'static str {
        match self.mode {
            Direction::Pull => tr("拉取"),
            Direction::Push => tr("推送"),
        }
    }
    fn summary(&self) -> String {
        let Some(plan) = &self.plan else {
            return if self.loading {
                if self.mode == Direction::Pull {
                    tr("正在获取上游更新…")
                } else {
                    tr("正在核对分支…")
                }
            } else {
                tr("暂时无法审阅")
            }
            .into();
        };
        let c = &plan.comparison;
        if c.behind > 0 && c.ahead > 0 {
            return tf!(
                "分支已分叉，领先 {}，落后 {}。请先合并或变基。",
                "Branches diverged ({} ahead, {} behind). Merge or rebase first.",
                c.ahead,
                c.behind
            );
        }
        if let Some(path) = plan.overlaps.first() {
            return tf!(
                "本地改动与更新重叠（{} 个文件），请先提交或贮藏 {}",
                "Local changes overlap incoming changes (files: {}). Commit or stash {} first",
                plan.overlaps.len(),
                path.display()
            );
        }
        if c.ahead == 0 && c.behind == 0 {
            return tr("本地与跟踪分支一致").into();
        }
        match self.mode {
            Direction::Pull if c.behind == 0 => tf!(
                "本地领先 {} 个提交，无需拉取",
                "Local branch is {} ahead. No pull needed",
                c.ahead
            ),
            Direction::Pull => tf!(
                "可快进 {} 个提交  ·  本地 {} 个文件有改动",
                "Fast-forward by {} · Locally changed files: {}",
                c.behind,
                plan.local_changes
            ),
            Direction::Push if c.ahead == 0 => tf!(
                "本地落后 {} 个提交，请先拉取",
                "Local branch is {} behind. Pull first",
                c.behind
            ),
            Direction::Push => tf!(
                "待推送 {} 个提交  ·  按本地跟踪记录核对",
                "Commits to push: {} · Based on local tracking data",
                plan.count()
            ),
        }
    }
}
impl Workspace {
    pub(super) fn start_transfer(
        &mut self,
        mode: Direction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.root.is_none() || self.busy || self.has_any_edits(cx) || self.dialog != Dialog::None
        {
            return;
        }
        self.show_overlay(Overlay::Transfer, w, cx);
        self.remote.cancel();
        self.remote.mode = mode;
        self.transfer_request(Request::Plan(mode, mode == Direction::Pull), cx);
    }
    fn transfer_request(&mut self, request: Request, cx: &mut Context<Self>) {
        if self.remote.applying {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let state = &mut self.remote;
        state.token.cancel();
        let stop = Arc::new(AtomicBool::new(false));
        let token = CancellationToken::from_flag(stop.clone());
        state.token = token.clone();
        state.serial += 1;
        state.loading = true;
        state.error = None;
        let seq = state.serial;
        let generation = self.repo_generation;
        let git = self.git_path();
        let tx = self.sender.clone();
        std::thread::spawn(move || {
            let reply = Repository::open_with_options(root, Some(git), token)
                .and_then(|r| request.run(r, &stop));
            let _ = tx.send(Response::Transfer(generation, seq, reply));
        });
        cx.notify();
    }
    pub(super) fn transfer_reply(&mut self, result: anyhow::Result<Reply>, cx: &mut Context<Self>) {
        let state = &mut self.remote;
        state.loading = false;
        match result {
            Ok(Reply::Plan(plan, commits, files)) => {
                state.plan = Some(plan);
                state.commits = commits;
                state.files = files;
            }
            Ok(Reply::More(commits)) => state.commits.extend(commits),
            Ok(Reply::Files(files)) => state.files = files,
            Ok(Reply::Preview(rows, authors)) => {
                state.authors = authors;
                let first = rows
                    .iter()
                    .position(|r| r.kind != alula_code::DiffKind::Equal)
                    .unwrap_or_default();
                state
                    .diff_scroll
                    .scroll_to_item(first, ScrollStrategy::Center);
                state.display = diff::Display::new(&rows, &[], self.unified);
                state.diff = Some(rows);
            }
            Err(e) => state.error = Some(e.to_string()),
        }
        cx.notify();
    }
    fn transfer_select(&mut self, i: usize, cx: &mut Context<Self>) {
        let state = &mut self.remote;
        if state.applying || i > state.commits.len() {
            return;
        }
        state.selected = i;
        state.file = 0;
        state.files.clear();
        state.in_files = false;
        state.diff = None;
        state.display = Default::default();
        state.list_scroll.scroll_to_item(i, ScrollStrategy::Center);
        state.file_scroll.scroll_to_item(0, ScrollStrategy::Top);
        if let Some(target) = state.target() {
            self.transfer_request(Request::Files(target), cx);
        }
    }
    fn transfer_preview(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.remote.applying {
            return;
        }
        self.remote.in_files = true;
        self.remote.file = i;
        if let (Some(target), Some(path)) = (self.remote.target(), self.remote.files.get(i)) {
            self.transfer_request(Request::Preview(target, path.clone()), cx);
        }
    }
    fn transfer_accept(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.overlay != Overlay::Transfer || self.busy || !self.remote.ready() {
            return;
        }
        let Some(plan) = self.remote.plan.clone() else {
            return;
        };
        match plan.direction {
            Direction::Push => {
                self.run_operation(
                    tr("推送"),
                    OperationKind::Push(self.remote.serial),
                    move |r| r.push_reviewed(&plan),
                    cx,
                );
                self.remote.applying = self.busy;
                self.remote.error = (!self.busy).then(|| self.status.clone());
            }
            Direction::Pull => {
                self.close_overlay(w, cx);
                self.operation(tr("拉取"), move |r| r.pull_reviewed(&plan), cx);
            }
        }
    }
    pub(super) fn finish_push(
        &mut self,
        serial: u64,
        failure: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if serial != self.remote.serial
            || !std::mem::take(&mut self.remote.applying)
            || self.overlay != Overlay::Transfer
        {
            return;
        }
        if let Some(message) = failure {
            self.remote.error = Some(message.to_owned());
        } else {
            self.close_overlay(w, cx);
        }
    }
    pub(super) fn transfer_key(
        &mut self,
        event: &KeystrokeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if self.remote.applying {
            return matches!(key, "enter" | "escape" | "left" | "right" | "up" | "down");
        }
        let selected_file = self.remote.file;
        let state = &mut self.remote;
        match key {
            "escape" | "left" if state.diff.is_some() => {
                state.diff = None;
                state.display = Default::default();
                state.in_files = true;
            }
            "escape" => self.close_overlay(w, cx),
            "left" => state.in_files = false,
            "right" if state.diff.is_none() => state.in_files = true,
            "enter" if event.keystroke.modifiers.secondary() => self.transfer_accept(w, cx),
            "enter" if state.diff.is_none() => self.transfer_preview(selected_file, cx),
            "up" | "down" if state.diff.is_none() => {
                let step = |i: usize, n: usize| {
                    if key == "up" {
                        i.saturating_sub(1)
                    } else {
                        (i + 1).min(n.saturating_sub(1))
                    }
                };
                if state.in_files || self.settings.transfer_sidebar_collapsed {
                    state.file = step(state.file, state.files.len());
                    state
                        .file_scroll
                        .scroll_to_item(state.file, ScrollStrategy::Center);
                } else {
                    let next = step(state.selected, state.commits.len() + 1);
                    self.transfer_select(next, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

impl Workspace {
    pub(super) fn transfer_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.remote;
        let pull = state.mode == Direction::Pull;
        let title = if pull {
            tr("拉取  Pull")
        } else {
            tr("推送  Push")
        };
        let muted = cx.theme().muted_foreground;
        let accent = cx.theme().primary;
        let count = state.plan.as_ref().map_or(0, |p| p.count());
        let detailed = count != 0;
        let project = self
            .root
            .as_ref()
            .and_then(|p| p.file_name())
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .rounded_md()
                    .p_1()
                    .bg(accent.opacity(0.10))
                    .text_color(accent)
                    .child(
                        gpui_component::Icon::new(if pull {
                            IconName::ArrowDown
                        } else {
                            IconName::ArrowUp
                        })
                        .small(),
                    ),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().flex_1().truncate().text_color(muted).child(project))
            .child(
                Button::new("remote-close")
                    .debug_selector(|| "remote-close".into())
                    .disabled(state.applying)
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .tooltip(tr("关闭 · Esc"))
                    .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
            );
        let card = popover_card(cx)
            .w(px(if detailed { 798. } else { 565. }))
            .h(px(if detailed { 478. } else { 245. }))
            .p_4()
            .gap_3()
            .flex()
            .flex_col()
            .child(header)
            .when_some(state.plan.as_ref(), |d, p| {
                let local = p.branch.trim_start_matches("refs/heads/").to_string();
                let upstream = format!(
                    "{}/{}",
                    p.remote,
                    p.destination.trim_start_matches("refs/heads/")
                );
                let branch = |name: String, label: &'static str| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_xs().text_color(muted).child(label))
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                };
                let local = branch(local, tr("本地"));
                let remote = branch(upstream, tr("上游"));
                let (from, to) = if pull {
                    (remote, local)
                } else {
                    (local, remote)
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .bg(cx.theme().muted)
                        .rounded_md()
                        .child(from)
                        .child(gpui_component::Icon::new(IconName::ArrowRight).small())
                        .child(to),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .when(detailed && state.diff.is_none(), |d| {
                        d.child(
                            Button::new("transfer-sidebar")
                                .icon(IconName::PanelLeft)
                                .small()
                                .ghost()
                                .tooltip(if self.settings.transfer_sidebar_collapsed {
                                    tr("展开提交列表")
                                } else {
                                    tr("收起提交列表")
                                })
                                .on_click(cx.listener(|s, _, _, cx| s.toggle_sidebar(cx))),
                        )
                    })
                    .child(
                        div()
                            .id("transfer-status")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when_some(state.error.clone(), |d, error| {
                                d.debug_selector(|| "transfer-error".into()).tooltip(
                                    move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(error.clone())
                                            .max_w(px(480.))
                                            .build(w, cx)
                                    },
                                )
                            })
                            .when(
                                state.error.is_some()
                                    || state
                                        .plan
                                        .as_ref()
                                        .is_some_and(|p| !p.can_apply() && count > 0),
                                |d| d.text_color(rgb(0xc37b26)),
                            )
                            .child(if state.applying {
                                tf!(
                                    "正在推送 {count} 个提交，请等待 Git 返回结果…",
                                    "Pushing commits ({count}). Waiting for Git…"
                                )
                            } else {
                                state.error.clone().unwrap_or_else(|| state.summary())
                            }),
                    )
                    .child(
                        Button::new("transfer-check")
                            .debug_selector(|| "transfer-check".into())
                            .small()
                            .ghost()
                            .icon(refresh_icon())
                            .label(tr("刷新"))
                            .tooltip(tr("Fetch 并重新计算提交范围"))
                            .disabled(state.loading || state.applying)
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.remote.applying {
                                    return;
                                }
                                let mode = s.remote.mode;
                                s.remote.cancel();
                                s.remote.mode = mode;
                                s.transfer_request(Request::Plan(mode, true), cx);
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().when(detailed, |d| {
                d.child(if state.diff.is_some() {
                    self.transfer_diff(cx)
                } else {
                    self.panel_pair(self.transfer_commits(cx), self.transfer_files(cx), true, cx)
                })
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(muted)
                            .text_xs()
                            .child(if pull {
                                tr("仅快进到已审阅的提交，不自动贮藏本地修改")
                            } else {
                                tr("只推送已提交的内容，不包含暂存区和工作树")
                            }),
                    )
                    .when(!state.applying, |d| {
                        d.child(
                            Button::new("transfer-cancel")
                                .debug_selector(|| "transfer-cancel".into())
                                .ghost()
                                .label(tr("取消"))
                                .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                        )
                    })
                    .child(
                        Button::new("transfer-apply")
                            .debug_selector(|| "transfer-apply".into())
                            .primary()
                            .label(if state.applying {
                                tr("推送中…").to_owned()
                            } else if count > 0 {
                                tf!("{} {} 个提交", "{} Commits ({})", state.label(), count)
                            } else {
                                state.label().to_owned()
                            })
                            .disabled(!state.ready() || self.busy)
                            .tooltip(tr("确认全部提交 · ⌘ Enter"))
                            .on_click(cx.listener(|s, _, w, cx| s.transfer_accept(w, cx))),
                    ),
            );
        self.sheet(card.into_any_element(), cx)
    }
    fn transfer_commits(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.remote;
        let more = state
            .plan
            .as_ref()
            .is_some_and(|p| p.count() > state.commits.len());
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_1()
            .child(
                uniform_list(
                    "transfer-commits",
                    state.commits.len() + 1,
                    cx.processor(move |s, range: std::ops::Range<usize>, w, cx| {
                        if more
                            && range.end + 8 >= s.remote.commits.len()
                            && !s.remote.applying
                            && !s.remote.loading
                            && s.remote.error.is_none()
                        {
                            cx.defer_in(w, |s, _, cx| {
                                if s.overlay == Overlay::Transfer
                                    && !s.remote.loading
                                    && let Some(p) = s.remote.plan.clone()
                                {
                                    s.transfer_request(Request::More(p, s.remote.commits.len()), cx)
                                }
                            });
                        }
                        range
                            .map(|i| {
                                let (subject, meta) = if i == 0 {
                                    (
                                        tr("全部提交").to_string(),
                                        tr("合并查看文件变化").to_string(),
                                    )
                                } else {
                                    let c = &s.remote.commits[i - 1];
                                    (c.subject.clone(), format!("{:.8}  {}", c.id, c.author))
                                };
                                let accent = cx.theme().primary;
                                div()
                                    .id(("transfer-commit", i))
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .h(px(49.))
                                    .rounded_md()
                                    .px_2()
                                    .cursor_pointer()
                                    .when(s.remote.selected == i, |d| d.bg(accent.opacity(0.14)))
                                    .hover(|d| d.bg(accent.opacity(0.09)))
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(subject),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(meta),
                                    )
                                    .on_click(
                                        cx.listener(move |s, _, _, cx| s.transfer_select(i, cx)),
                                    )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .map(|list| {
                    viewport::scroll_list("transfer-commits-scroll", list, &state.list_scroll)
                })
                .flex_1(),
            )
            .into_any_element()
    }
    fn transfer_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.remote;
        let heading = if state.selected == 0 {
            tr("全部改动").into()
        } else {
            format!("{:.8}", state.commits[state.selected - 1].id)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .child(
                div()
                    .flex()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().truncate().child(tf!(
                        "{heading} · {} 个文件",
                        "{heading} · Files: {}",
                        state.files.len()
                    )))
                    .child(if state.loading {
                        tr("正在读取…")
                    } else {
                        tr("选择文件查看差异")
                    }),
            )
            .when(state.files.is_empty() && !state.loading, |d| {
                d.child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("此范围没有文件变化")),
                )
            })
            .child(
                uniform_list(
                    "transfer-paths",
                    state.files.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|i| {
                                let p = &s.remote.files[i];
                                let accent = cx.theme().primary;
                                div()
                                    .id(("transfer-file", i))
                                    .relative()
                                    .children(file_tree::tint(p, "transfer", i, cx))
                                    .text_sm()
                                    .w_full()
                                    .flex()
                                    .gap_2()
                                    .px_1()
                                    .h(px(32.))
                                    .items_center()
                                    .cursor_pointer()
                                    .rounded_md()
                                    .when(s.remote.in_files && s.remote.file == i, |d| {
                                        d.bg(accent.opacity(0.14))
                                    })
                                    .hover(|d| d.bg(accent.opacity(0.09)))
                                    .child(tabs::badge(p, cx))
                                    .child(file_tree::label(p.display().to_string()).flex_1())
                                    .child(
                                        gpui_component::Icon::new(IconName::ChevronRight).xsmall(),
                                    )
                                    .on_click(
                                        cx.listener(move |s, _, _, cx| s.transfer_preview(i, cx)),
                                    )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .map(|list| {
                    viewport::scroll_list("transfer-files-scroll", list, &state.file_scroll)
                })
                .flex_1(),
            )
            .into_any_element()
    }
    fn transfer_diff(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.remote;
        let name = state
            .files
            .get(state.file)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .p_1()
                    .bg(cx.theme().muted)
                    .child(
                        Button::new("transfer-back")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .label(tr("文件列表"))
                            .tooltip(tr("返回 · Esc"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.remote.diff = None;
                                s.remote.display = Default::default();
                                cx.notify()
                            })),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        Button::new("transfer-layout")
                            .small()
                            .ghost()
                            .label(if state.display.unified {
                                tr("单栏")
                            } else {
                                tr("并排")
                            })
                            .tooltip(tr("切换单栏或并排差异"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(rows) = s.remote.diff.as_ref() {
                                    s.remote
                                        .display
                                        .project(rows, &[], !s.remote.display.unified);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .pr_2()
                            .text_color(cx.theme().muted_foreground)
                            .child(tf!(
                                "修改前 · {}   →   修改后 · {}",
                                "Before · {}   →   After · {}",
                                state.authors[0],
                                state.authors[1]
                            )),
                    ),
            )
            .child(
                uniform_list(
                    "transfer-diff",
                    state.display.rows.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        s.remote.display.clear_layouts();
                        range
                            .filter_map(|i| {
                                let (index, side) = s.remote.display.rows[i];
                                let r = s.remote.diff.as_ref()?.get(index)?;
                                let changed = r.kind != alula_code::DiffKind::Equal;
                                Some(
                                    div().flex().h(px(22.)).w_full().children(
                                        s.remote.display.cells(r, side, changed, 12., i, cx),
                                    ),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(state.diff_scroll.clone())
                .flex_1(),
            )
            .child(state.display.scroll_layer(12., px(32.), &state.diff_scroll))
            .into_any_element()
    }
}
