//! Persistent failures and conflict actions. The repository snapshot is the
//! authority for unresolved paths, even after a refresh or a failed operation.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

pub(super) enum Failure {
    Git(String),
    Save { path: PathBuf, reason: String },
}

pub(super) fn banner(selector: &'static str, color: Hsla, message: String) -> Div {
    div()
        .debug_selector(move || selector.into())
        .w_full()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .border_b_1()
        .border_color(color.opacity(0.5))
        .bg(color.opacity(0.13))
        .text_sm()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(message.replace(['\n', '\r'], " ")),
        )
}

impl Workspace {
    pub(super) fn record_git_result(&mut self, message: String, succeeded: bool) {
        if !succeeded {
            self.feedback = Some(Failure::Git(message.clone()));
        } else if matches!(self.feedback, Some(Failure::Git(_))) {
            self.feedback = None;
        }
        self.push_git_log(message.clone());
        self.status = message;
    }

    pub(super) fn push_git_log(&mut self, message: String) {
        self.log.push(message);
        if self.log.len() > 100 {
            self.log.remove(0);
        }
    }

    pub(super) fn failure_banner(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // A discarded or reverted draft must not resurrect its old error on a
        // subsequent edit. A disk change takes over with its own checked actions.
        if let Some(Failure::Save { path, .. }) = &self.feedback
            && (!self.source_dirty(path)
                || self.selected.as_ref() == Some(path) && self.tools.disk.has_notice())
        {
            self.feedback = None;
        }
        if self.page == Page::Settings {
            return None;
        }
        let banner = match self.feedback.as_ref()? {
            Failure::Git(message) => banner("git-error-banner", cx.theme().danger, message.clone())
                .child(
                    Button::new("failure-log")
                        .debug_selector(|| "failure-log".into())
                        .small()
                        .label(tr("查看日志"))
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.nav(Page::Settings, cx);
                            s.choose_section(settings::Section::Logs, w, cx);
                        })),
                ),
            Failure::Save { path, reason } => {
                if self.page != Page::Code {
                    return None;
                }
                let text = tf!(
                    "保存失败 · {} · {reason}",
                    "Save failed · {} · {reason}",
                    path.display()
                );
                let path = path.clone();
                let generation = self.repo_generation;
                banner("save-error-banner", cx.theme().danger, text.clone()).child(
                    Button::new("retry-save")
                        .debug_selector(|| "retry-save".into())
                        .small()
                        .label(tr("重试保存"))
                        .tooltip(text)
                        .disabled(self.busy || self.tools.save_prompt)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if generation == s.repo_generation && s.source_dirty(&path) {
                                s.save_files(vec![path.clone()], false, None, cx);
                            }
                        })),
                )
            }
        };
        Some(
            banner
                .child(
                    Button::new("dismiss-failure")
                        .debug_selector(|| "dismiss-failure".into())
                        .small()
                        .ghost()
                        .icon(IconName::Close)
                        .tooltip(tr("关闭提示"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.feedback = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn conflict_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.page, Page::Code | Page::Changes)
            || self.editing_conflict
            || self.parked_merge.is_some()
            || self.lookup.review.is_some()
        {
            return None;
        }
        let mut conflicts = self
            .snapshot
            .as_ref()?
            .changes
            .iter()
            .filter(|c| c.conflicted());
        let first = &conflicts.next()?.path;
        let count = 1 + conflicts.count();
        let current = self
            .selected
            .as_deref()
            .filter(|_| self.selected_conflict() && self.can_resolve());
        let ready = current
            .and_then(|p| self.saved_resolution(p))
            .is_some_and(|draft| draft.session.document() == self.content);
        let label = if ready {
            tf!(
                "已保存合并结果，仍需暂存 · {}",
                "Merge result saved. Staging still required · {}",
                current?.display()
            )
        } else {
            tf!(
                "合并冲突 · {count} 个文件 · {}",
                "Conflicts · Files: {count} · {}",
                current.unwrap_or(first).display()
            )
        };
        let banner = banner("conflict-banner", cx.theme().warning, label);
        if current.is_none() {
            let path = first.clone();
            return Some(
                banner
                    .child(
                        Button::new("inspect-conflict")
                            .debug_selector(|| "inspect-conflict".into())
                            .small()
                            .label(tr("查看冲突"))
                            .disabled(self.busy || self.tools.saving)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.open_worktree_line(path.clone(), None, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        Some(
            banner
                .when(ready, |d| {
                    d.child(
                        Button::new("stage-resolution")
                            .debug_selector(|| "stage-resolution".into())
                            .primary()
                            .small()
                            .label(tr("暂存合并结果"))
                            .disabled(self.busy || self.has_any_edits(cx))
                            .on_click(cx.listener(|s, _, _, cx| s.stage_current_resolution(cx))),
                    )
                })
                .child(
                    Button::new("resolve")
                        .debug_selector(|| "resolve".into())
                        .when(!ready, |b| b.primary())
                        .label(if ready {
                            tr("继续编辑")
                        } else {
                            tr("解决冲突…")
                        })
                        .small()
                        .disabled(self.busy || self.tools.modified)
                        .when(self.tools.modified, |b| {
                            b.tooltip(tr("请先处理当前文件的未保存修改"))
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.begin_conflict(cx))),
                )
                .into_any_element(),
        )
    }
}
