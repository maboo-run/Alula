use super::*;
use alula_code::{
    ConflictChoice::{self, *},
    MergeSession,
};
use alula_core::ConflictVersions;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::{cell::Cell, ops::Range, rc::Rc};
pub(super) mod authors;
mod links;
mod tabs;
pub(super) use tabs::Parked;
mod panes;
mod wrap;
type Rows = Vec<Range<usize>>;

pub(super) struct MergeDraft {
    pub(super) session: MergeSession,
    pub(super) authors: authors::Authors,
    pub(super) versions: ConflictVersions,
    sources: [Rows; 2],
    wrap_widths: [Rc<Cell<Option<Pixels>>>; 3],
    pub(super) tokens: [code_tokens::Analysis; 3],
    scroll: Rc<Cell<Option<[Point<Pixels>; 3]>>>,
    pub(super) complete_until: Option<Instant>,
}
impl MergeDraft {
    fn file(versions: &ConflictVersions, side: ConflictChoice) -> Option<&str> {
        let bytes = match side {
            Ours => versions.ours.as_deref()?,
            Theirs => versions.theirs.as_deref()?,
            Both => return None,
        };
        std::str::from_utf8(bytes).ok()
    }

    pub(super) fn update(
        &mut self,
        cx: &App,
        apply: impl FnOnce(&mut MergeSession, &ConflictVersions),
    ) {
        let pending = self.session.remaining() > 0;
        apply(&mut self.session, &self.versions);
        self.authors
            .invalidate_changed_rows(self.session.document());
        if self.session.remaining() > 0 {
            self.complete_until = None;
        } else if pending
            && alula_code::conflicts(self.session.document()).is_ok_and(|blocks| blocks.is_empty())
        {
            self.complete_until = Some(cx.background_executor().now() + Duration::from_secs(2));
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum MergeAction {
    Accept(ConflictChoice),
    AcceptFile(ConflictChoice),
    Apply(usize, ConflictChoice),
    Ignore(usize, ConflictChoice),
    Restore(usize, ConflictChoice),
    Move(bool),
    Undo,
    Redo,
    Reset,
}
impl Workspace {
    pub(super) fn start_merge(
        &mut self,
        versions: ConflictVersions,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_resolve() || self.busy {
            return;
        }
        let Some(path) = self.selected.as_ref() else {
            return;
        };
        if versions.ours.is_none() && versions.theirs.is_none() {
            self.status = tr("索引中没有冲突版本").into();
            return;
        }
        let session = match self.saved_merges.get(path) {
            Some(d) if d.versions == versions && d.session.output() == self.content => {
                d.session.clone()
            }
            _ if alula_code::conflicts(&self.content).is_ok_and(|blocks| blocks.is_empty()) => {
                self.confirm_saved_resolution(versions, w, cx);
                return;
            }
            _ => match MergeSession::new(self.content.clone()) {
                Ok(session) => session,
                Err(e) => {
                    self.status = e.to_string();
                    return;
                }
            },
        };
        let sources = [(Ours, &versions.ours), (Theirs, &versions.theirs)].map(|(side, bytes)| {
            session.source_lines(
                side,
                &String::from_utf8_lossy(bytes.as_deref().unwrap_or_default()),
            )
        });
        self.merge = Some(MergeDraft {
            session,
            authors: Default::default(),
            versions,
            sources,
            wrap_widths: Default::default(),
            tokens: Default::default(),
            scroll: Default::default(),
            complete_until: None,
        });
        self.editing_conflict = true;
        self.show_merge(true, w, cx)
    }
    pub(super) fn selected_conflict(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot
                .changes
                .iter()
                .any(|change| change.conflicted() && Some(&change.path) == self.selected.as_ref())
        })
    }

    // An unmerged index has no single old version. Show the working copy
    // until the user opens the three-way editor.
    pub(super) fn conflict_source(&self, page: Page) -> bool {
        page == Page::Changes && !self.staged && self.selected_conflict()
    }

    pub(super) fn can_resolve(&self) -> bool {
        self.content_loaded
            && !self.editing_conflict
            && self.parked_merge.is_none()
            && self.annotations.is_none()
            && (self.page == Page::Code || (self.page == Page::Changes && !self.staged))
    }

    // A file saved by another editor or in a previous process no longer has
    // markers. Require explicit review and never rewrite it to recreate a draft.
    fn confirm_saved_resolution(
        &mut self,
        versions: ConflictVersions,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(path), Some(root)) = (self.selected.clone(), self.root.clone()) else {
            return;
        };
        let key = self.session.key();
        let text = self.content.clone();
        let answer = prompt::ask(
            w,
            PromptLevel::Warning,
            tr("暂存合并结果？"),
            Some(&tf!(
                "{}\n文件中已没有冲突标记，确认后将暂存整个文件。",
                "{}\nNo conflict markers remain. This will stage the entire file.",
                path.display()
            )),
            &[tr("取消"), tr("暂存合并结果")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            if answer.await == Ok(1) {
                let _ = weak.update_in(cx, |s, _, cx| {
                    if s.session.accepts(&key) && s.can_resolve() {
                        s.operation(
                            tr("暂存合并结果"),
                            move |repo| stage_resolution(&repo, &root, &path, &versions, &text),
                            cx,
                        );
                    }
                });
            }
        })
        .detach();
    }

    fn show_merge(&mut self, initial: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.merge.as_mut() else { return };
        let lang = self
            .selected
            .as_ref()
            .map(|p| language(p))
            .unwrap_or("text");
        let i = d.session.current();
        let middle = &d.session.document()[..d.session.spans()[i].start];
        let row = middle.bytes().filter(|c| *c == b'\n').count();
        let left = String::from_utf8_lossy(d.versions.ours.as_deref().unwrap_or_default());
        let right = String::from_utf8_lossy(d.versions.theirs.as_deref().unwrap_or_default());
        for (analysis, (input, text, line)) in d.tokens.iter_mut().zip([
            (&self.source_left, left.as_ref(), d.sources[0][i].start),
            (&self.editor, d.session.document(), row),
            (&self.source_right, right.as_ref(), d.sources[1][i].start),
        ]) {
            let changed = input.update(cx, |state, cx| {
                let top = if initial { px(0.) } else { state.scroll_top() };
                if initial {
                    state.set_highlighter(lang, cx);
                    state.set_line_number(!self.settings.hide_line_numbers, w, cx);
                }
                let changed = initial || state.value().as_ref() != text;
                if changed {
                    state.set_value(text.to_owned(), w, cx);
                    state.reset_history();
                }
                state.reveal_code_cursor(Some(top));
                state.set_cursor_position(Position::new(line as u32, 0), w, cx);
                changed
            });
            if changed && let Some(path) = &self.selected {
                analysis.vue_snapshot(input, path, false, cx);
            }
        }
        for width in &d.wrap_widths {
            width.set(None);
        }
        d.scroll.set(None);
        cx.notify();
    }
    pub(super) fn merge_action(
        &mut self,
        action: MergeAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.editing_conflict {
            return;
        }
        let Some(d) = &mut self.merge else { return };
        let mut keep_viewport = false;
        d.update(cx, |session, versions| {
            session.edit_document(&self.editor.read(cx).value());
            match action {
                MergeAction::Accept(side) => session.accept(side),
                MergeAction::AcceptFile(side) => {
                    if let Some(text) = MergeDraft::file(versions, side) {
                        session.accept_file(side, text);
                    }
                }
                MergeAction::Apply(i, side) => {
                    session.jump(i);
                    session.accept(side);
                }
                MergeAction::Ignore(i, side) => {
                    session.jump(i);
                    keep_viewport =
                        session.edit().resolved() && !session.edit().order.contains(&side);
                    session.ignore(side);
                }
                MergeAction::Restore(i, side) => {
                    session.jump(i);
                    keep_viewport = true;
                    session.restore(side);
                }
                MergeAction::Move(next) => session.select(next),
                MergeAction::Undo => session.undo(),
                MergeAction::Redo => session.redo(),
                MergeAction::Reset => session.reset(),
            }
        });
        if keep_viewport {
            cx.notify();
        } else {
            self.show_merge(false, w, cx);
        }
    }
    pub(super) fn saved_resolution(&self, path: &Path) -> Option<&MergeDraft> {
        self.saved_merges
            .get(path)
            .filter(|draft| draft.session.remaining() == 0)
    }

    fn save_merge(&mut self, cx: &mut Context<Self>) {
        let (Some(d), Some(root), Some(path)) =
            (&mut self.merge, self.root.clone(), self.selected.clone())
        else {
            return;
        };
        d.session.edit_document(&self.editor.read(cx).value());
        let output = d.session.output();
        if d.session.remaining() == 0
            && !alula_code::conflicts(&output).is_ok_and(|blocks| blocks.is_empty())
        {
            self.status = tr("文件里还有冲突标记").into();
            cx.notify();
            return;
        }
        let original = self.original.clone();
        let expected = d.versions.clone();
        self.merge_operation(
            tr("保存合并结果"),
            move |repo| {
                anyhow::ensure!(
                    repo.conflict_versions(&path)? == expected,
                    tr("索引中的冲突版本已改变，请重新加载")
                );
                alula_code::save_checked_in(&root, &path, &original, &output)?;
                Ok(())
            },
            cx,
        )
    }
    pub(super) fn conflict_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = self.merge.as_ref() else {
            return div().into_any_element();
        };
        let m = &d.session;
        let remaining = m.remaining();
        let selected = |side| m.edit().order.contains(&side);
        let (left, right) = m.labels();
        let compact = |name: &str, fallback: &str| {
            if name.is_empty() {
                fallback.to_string()
            } else {
                workbench::compact(name)
            }
        };
        let left = compact(
            if left == "HEAD" {
                self.snapshot
                    .as_ref()
                    .map_or(left, |snap| snap.branch.as_str())
            } else {
                left
            },
            "Ours",
        );
        let right = compact(right, "Theirs");
        let action = |id: &'static str,
                      icon: IconName,
                      hint: &'static str,
                      action,
                      disabled,
                      cx: &mut Context<Self>| {
            Button::new(id)
                .debug_selector(move || id.into())
                .xsmall()
                .ghost()
                .icon(icon)
                .tooltip(hint)
                .disabled(self.busy || disabled)
                .on_click(cx.listener(move |s, _, w, cx| s.merge_action(action, w, cx)))
        };
        let chrome = cx.theme().border;
        div()
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .py(px(3.))
                    .gap_1()
                    .child(action(
                        "prev-block",
                        IconName::ChevronUp,
                        tr("上一个冲突 · ⇧ F7"),
                        MergeAction::Move(false),
                        m.total() == 1,
                        cx,
                    ))
                    .child(
                        div()
                            .debug_selector(|| "merge-progress".into())
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{}/{}", m.current() + 1, m.total())),
                    )
                    .child(action(
                        "next-block",
                        IconName::ChevronDown,
                        tr("下一个冲突 · F7"),
                        MergeAction::Move(true),
                        m.total() == 1,
                        cx,
                    ))
                    .when(remaining > 0, |d| {
                        d.child(
                            div()
                                .ml_1()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tf!("待处理 {remaining}", "Remaining: {remaining}")),
                        )
                    })
                    .child(div().flex_1())
                    .child(self.wrap_button(cx))
                    .child(action(
                        "reset-one",
                        IconName::Undo2,
                        tr("重置当前冲突块"),
                        MergeAction::Reset,
                        !m.edit().resolved(),
                        cx,
                    ))
                    .child(action(
                        "undo-block",
                        IconName::Undo,
                        tr("撤销上次编辑"),
                        MergeAction::Undo,
                        !m.can_undo(),
                        cx,
                    ))
                    .child(action(
                        "redo-block",
                        IconName::Redo,
                        tr("重做"),
                        MergeAction::Redo,
                        !m.can_redo(),
                        cx,
                    )),
            )
            .child(self.merge_panes(d, left, right, cx))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(chrome)
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py_1()
                    .child(div().flex_1())
                    .when(!selected(Ours) && !selected(Theirs), |d| {
                        d.child(
                            Button::new("both")
                                .debug_selector(|| "both".into())
                                .xsmall()
                                .ghost()
                                .label(tr("加入两版"))
                                .tooltip(tr("先追加当前版本，再追加传入版本"))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.merge_action(MergeAction::Accept(Both), w, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("cancel-conflict")
                            .debug_selector(|| "cancel-conflict".into())
                            .label(tr("取消编辑"))
                            .xsmall()
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, w, cx| {
                                let key = s.session.key();
                                let a = prompt::ask(
                                    w,
                                    PromptLevel::Critical,
                                    tr("放弃未保存的合并编辑？"),
                                    s.selected.as_deref().and_then(Path::to_str),
                                    &[tr("继续编辑"), tr("放弃编辑")],
                                    cx,
                                );
                                cx.spawn_in(w, async move |weak, cx| {
                                    if a.await == Ok(1) {
                                        let _ = weak.update(cx, |s, cx| {
                                            if s.session.accepts(&key) {
                                                s.editing_conflict = false;
                                                s.merge = None;
                                                if let Some(path) = s.selected.clone() {
                                                    s.load_source(path, cx);
                                                }
                                                cx.notify();
                                            }
                                        });
                                    }
                                })
                                .detach();
                            })),
                    )
                    .child(
                        Button::new("save-only")
                            .debug_selector(|| "save-only".into())
                            .label(if remaining == 0 {
                                tr("保存合并结果")
                            } else {
                                tr("保存进度")
                            })
                            .xsmall()
                            .primary()
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| s.save_merge(cx))),
                    ),
            )
            .into_any_element()
    }
}

impl Workspace {
    pub(super) fn begin_conflict(&mut self, cx: &mut Context<Self>) {
        let (Some(root), Some(path)) = (self.root.clone(), self.selected.clone()) else {
            return;
        };
        let git = self.git_path();
        let key = self.session.key();
        let tx = self.sender.clone();

        std::thread::spawn(move || {
            let result =
                Repository::open_with_git(root, git).and_then(|r| r.conflict_versions(&path));
            let _ = tx.send(Response::Conflict(key, result));
        });
        cx.notify();
    }
    pub(super) fn unsaved_edits(&self, cx: &App) -> bool {
        self.tools.modified
            || self.editing_conflict
                && self.merge.as_ref().is_some_and(|d| {
                    self.editor.read(cx).value().as_ref() != d.session.document()
                        || d.session.output() != self.original
                })
    }
}

fn stage_resolution(
    repo: &Repository,
    root: &Path,
    path: &Path,
    expected: &ConflictVersions,
    output: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        &repo.conflict_versions(path)? == expected
            && alula_code::read_text(root, path, 8 * 1024 * 1024)? == output,
        tr("文件或索引已变更，结果尚未暂存")
    );
    repo.stage(path)
}
