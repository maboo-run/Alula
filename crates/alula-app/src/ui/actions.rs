use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

impl Dialog {
    pub(super) fn is_commit(self) -> bool {
        matches!(self, Self::Commit | Self::CommitFile)
    }

    fn size(self) -> (f32, f32) {
        match self {
            Self::GoLine => (260., 34.),
            Self::OpenPath => (520., 34.),
            Self::NewFile
            | Self::NewFolder
            | Self::RenameFile
            | Self::SaveScheme(_)
            | Self::Branch
            | Self::Stash => (384., 34.),
            Self::Bookmark => (400., 76.),
            _ => (520., 120.),
        }
    }
    pub(super) fn single_line(self) -> bool {
        matches!(
            self,
            Self::OpenPath
                | Self::GoLine
                | Self::NewFile
                | Self::NewFolder
                | Self::RenameFile
                | Self::SaveScheme(_)
                | Self::Branch
                | Self::Stash
        )
    }
}

impl Workspace {
    pub(super) fn can_stage_file(&self) -> bool {
        self.content_loaded
            && !self.review_readonly()
            && !self.busy
            && !self.editing_conflict
            && matches!(self.page, Page::Code | Page::Changes)
            && self.selected.as_ref().is_some_and(|path| {
                !path.is_absolute()
                    && self.snapshot.as_ref().is_some_and(|snap| {
                        snap.changes
                            .iter()
                            .any(|c| &c.path == path && !c.conflicted())
                    })
            })
    }

    pub(super) fn set_staged(&mut self, stage: bool, cx: &mut Context<Self>) {
        if self.can_stage_file()
            && let Some(change) = self.snapshot.as_ref().and_then(|snap| {
                snap.changes
                    .iter()
                    .find(|c| Some(&c.path) == self.selected.as_ref())
            })
        {
            self.set_file_staged(change.clone(), stage, cx);
        }
    }

    // Whole-file commands target the clicked file even when another file is open.
    pub(super) fn set_file_staged(
        &mut self,
        change: alula_core::Change,
        stage: bool,
        cx: &mut Context<Self>,
    ) {
        if self.editing_conflict || self.review_readonly() || change.conflicted() {
            return;
        }
        self.operation(
            if stage {
                tr("暂存")
            } else {
                tr("取消暂存")
            },
            move |r| {
                anyhow::ensure!(
                    r.status()?.contains(&change),
                    tr("文件状态已改变，请刷新后重试")
                );
                if stage {
                    r.stage(&change.path)
                } else {
                    r.unstage(&change.path)
                }
            },
            cx,
        );
    }

    pub(super) fn operation(
        &mut self,
        label: &str,
        work: impl FnOnce(Repository) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_operation(label, OperationKind::Standard, work, cx)
    }
    pub(super) fn merge_operation(
        &mut self,
        label: &str,
        work: impl FnOnce(Repository) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.run_operation(label, OperationKind::SaveMerge, work, cx)
    }
    pub(super) fn run_operation(
        &mut self,
        label: &str,
        kind: OperationKind,
        work: impl FnOnce(Repository) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.has_any_edits(cx) && kind != OperationKind::SaveMerge {
            self.status = tr("执行 Git 操作前，请先保存或取消编辑").into();
            cx.notify();
            return;
        }
        if self.busy {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let generation = self.repo_generation;
        let tx = self.sender.clone();
        let git = self.git_path();
        let token = CancellationToken::default();
        self.operation_cancel = token.clone();
        let label = label.to_owned();
        self.status = format!("{label}…");
        self.stop_automatic_refresh();
        self.busy = true;
        std::thread::spawn(move || {
            let result = Repository::open_with_options(root, Some(git), token).and_then(work);
            let _ = tx.send(Response::Operation(generation, label, kind, result));
        });
        cx.notify();
    }
    pub(super) fn new_file(&mut self, dir: &Path, w: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = &self.root else {
            return;
        };
        if self.page != Page::Code
            || self.dialog != Dialog::None
            || self.busy
            || self.editing_conflict
        {
            return;
        }
        let mut n = 1;
        loop {
            let path = dir.join(if n == 1 {
                tr("未命名.md").to_owned()
            } else {
                tf!("未命名 {n}.md", "Untitled {n}.md")
            });
            if !self.source_dirty(&path) {
                match alula_code::create_project_file(root, &path) {
                    Ok(()) => {
                        self.open_created(path, w, cx);
                        return;
                    }
                    Err(e)
                        if e.downcast_ref::<std::io::Error>()
                            .is_some_and(|io| io.kind() == std::io::ErrorKind::AlreadyExists) => {}
                    Err(e) => {
                        self.status = tf!("新建文件失败 · {e}", "Couldn’t create file · {e}");
                        cx.notify();
                        return;
                    }
                }
            }
            n += 1;
        }
    }

    pub(super) fn begin_create(
        &mut self,
        dialog: Dialog,
        dir: &Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Code && self.root.is_some() && !self.editing_conflict {
            self.tools.creation_dir = dir.to_owned();
            self.tools.creation_error = None;
            self.show_dialog(dialog, w, cx);
        }
    }

    // The exclusive create already established an empty baseline. Install it
    // before returning from this click so the first keystroke reaches the editor.
    fn open_created(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.as_deref() else {
            return;
        };
        let source = match navigation::SourceId::project(root, &path) {
            Ok(id) => id,
            Err(err) => {
                self.status = err.to_string();
                cx.notify();
                return;
            }
        };
        self.remember_position(cx);
        if !self.park_before_open(&path, cx) {
            return;
        }
        self.dialog = Dialog::None;
        self.filter.update(cx, |i, cx| i.set_value("", window, cx));
        let files = Arc::make_mut(&mut self.files);
        if let Err(index) = files.binary_search(&path) {
            files.insert(index, path.clone());
            self.refresh_text_index();
        }
        self.rebuild_tree(cx);
        self.file_cancel.cancel();
        self.file_cancel = CancellationToken::default();
        self.reading.invalidate();
        self.reading.route = None;
        self.file_find_visible = false;
        self.prepare_document();
        self.selected = Some(path.clone());
        self.reading.tab_mode = TabOpen::Keep;
        let rendered = (media::markdown(&path) && self.settings.markdown_preview)
            .then(media::Rendered::default);
        let key = self.session.request(path);
        self.accept_file(
            key,
            FileContent {
                deleted: false,
                source: Some(source),
                offset: Some(0),
                rendered,
                overview: Some(Arc::new(alula_view::Overview::from_text(""))),
                picture: None,
                target: None,
                text: String::new(),
                old_text: String::new(),
                raw_patch: Vec::new(),
                rows: Arc::default(),
            },
            window,
            cx,
        );
        if self.can_edit_source() {
            self.tools.editing = true;
            self.reader.update(cx, |r, cx| r.focus(window, cx));
        }
        self.invalidate_project_results();
        self.stop_automatic_refresh();
        self.read_snapshot(true, cx);
        cx.notify();
    }
    pub(super) fn show_dialog(
        &mut self,
        dialog: Dialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog != Dialog::None
            || (self.busy
                && !matches!(
                    dialog,
                    Dialog::Bookmark | Dialog::GoLine | Dialog::SaveScheme(_)
                ))
        {
            return;
        }
        if dialog == Dialog::Commit && !self.commit_ready() {
            self.status = tr("请先解决冲突并暂存改动").into();
            cx.notify();
            return;
        }
        if !dialog.is_git() {
            self.motion.present();
        }
        self.dialog = dialog;
        if dialog.is_commit() || matches!(dialog, Dialog::SaveScheme(_)) {
            self.tools.creation_error = None;
        }
        window.dismiss_tooltips();
        self.form = cx.new(|cx| {
            InputState::new(window, cx)
                .multi_line(!dialog.single_line())
                .placeholder(
                    match dialog {
                        Dialog::OpenPath => tr("绝对路径、~/ 路径或本地 file:// 地址"),
                        Dialog::GoLine => tr("输入行号，如 128"),
                        Dialog::NewFile => tr("文件名或相对路径"),
                        Dialog::NewFolder => tr("文件夹名或相对路径"),
                        Dialog::RenameFile => tr("新文件名"),
                        Dialog::SaveScheme(_) => tr("配色方案名称"),
                        Dialog::Branch => tr("分支名称"),
                        Dialog::Stash => tr("贮藏说明"),
                        Dialog::Bookmark => tr("书签备注"),
                        _ => tr("提交说明"),
                    }
                    .to_owned(),
                )
        });
        self.form_subscription = (dialog.is_commit()
            || matches!(
                dialog,
                Dialog::OpenPath
                    | Dialog::NewFile
                    | Dialog::NewFolder
                    | Dialog::RenameFile
                    | Dialog::SaveScheme(_)
            ))
        .then(|| {
            cx.subscribe(&self.form, |s, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && s.tools.creation_error.take().is_some() {
                    cx.notify();
                }
            })
        });
        self.form.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }
    pub(super) fn close_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_commit() && self.busy {
            return;
        }
        if matches!(self.dialog, Dialog::SaveScheme(_)) {
            self.scheme_draft = None;
            self.focus.focus(w);
        }
        if matches!(
            self.dialog,
            Dialog::RenameFile | Dialog::OpenPath | Dialog::NewFile | Dialog::NewFolder
        ) {
            if self.tools.editing {
                self.reader.update(cx, |r, cx| r.focus(w, cx));
            } else {
                self.focus.focus(w);
            }
        }
        self.dialog = Dialog::None;
        self.stash_prompt = None;
        cx.notify();
    }
    pub(super) fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_commit() && self.busy {
            return;
        }
        if self.dialog == Dialog::ConfirmStash {
            self.confirm_stash(window, cx);
            return;
        }
        let text = self.form.read(cx).value().to_string();
        if let Dialog::SaveScheme(scope) = self.dialog {
            self.save_scheme(scope, &text, window, cx);
            return;
        }
        if self.dialog == Dialog::OpenPath {
            self.submit_path(&text, window, cx);
            return;
        }
        if self.dialog == Dialog::RenameFile {
            self.submit_rename(&text, window, cx);
            return;
        }
        if matches!(self.dialog, Dialog::NewFile | Dialog::NewFolder) {
            let Some(root) = self.root.clone() else {
                return;
            };
            if self.busy || self.page != Page::Code || self.editing_conflict {
                return;
            }
            let name = text.trim();
            let mut path = self.tools.creation_dir.join(name);
            if name.is_empty()
                || text.chars().any(char::is_control)
                || name.ends_with('/')
                || matches!(name.rsplit('/').next(), Some("." | ".."))
            {
                self.tools.creation_error = Some(tr("请填写有效名称").into());
                cx.notify();
                return;
            }
            if self.dialog == Dialog::NewFolder {
                if let Err(err) = alula_code::create_project_folder(&root, &path) {
                    self.tools.creation_error = Some(err.to_string());
                    cx.notify();
                    return;
                }
                self.stop_local_refresh();
                self.filter.update(cx, |i, cx| i.set_value("", window, cx));
                Arc::make_mut(&mut self.tree_info.folders).insert(path.clone());
                self.reveal_tree_path(&path, cx);
                self.refresh_tree_info(cx);
                self.close_dialog(window, cx);
                self.toast(
                    tf!("已新建文件夹 /{}", "Created folder /{}", path.display()),
                    cx,
                );
                return;
            }
            if path.extension().is_none()
                && !path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                path.set_extension("md");
            }
            if media::supported(&path) {
                self.tools.creation_error =
                    Some(tr("新建的是空文本文件，请使用文本或源码扩展名").into());
                cx.notify();
                return;
            }
            if let Err(err) = alula_code::create_project_file(&root, &path) {
                self.tools.creation_error = Some(err.to_string());
                cx.notify();
                return;
            }
            self.open_created(path, window, cx);
            return;
        }
        if !matches!(self.dialog, Dialog::Bookmark | Dialog::Stash) && text.trim().is_empty() {
            self.status = tr("请填写内容").into();
            if self.dialog.is_commit() {
                self.tools.creation_error = Some(tr("请填写提交说明").into());
                cx.notify();
            }
            return;
        }
        if self.dialog == Dialog::GoLine && text.trim().parse::<u32>().unwrap_or(0) == 0 {
            self.status = tr("请输入从 1 开始的行号").into();
            cx.notify();
            return;
        }
        let kind = self.dialog;
        if kind.is_commit() {
            self.tools.creation_error = None;
        } else {
            self.dialog = Dialog::None;
            self.overlay = Overlay::None;
        }
        match kind {
            Dialog::Bookmark => self.finish_note(text, cx),
            Dialog::GoLine => {
                if let Ok(line) = text.trim().parse::<u32>() {
                    if self.is_diff_view() && self.preview_left.is_none() {
                        let target = [false, true].into_iter().find_map(|left| {
                            self.display.rows.iter().position(|&(index, side)| {
                                if side.is_some_and(|v| v != left) {
                                    return false;
                                }
                                let row = &self.rows[index];
                                let cell = if left { &row.old } else { &row.new };
                                cell.as_ref().is_some_and(|l| l.number == line as usize)
                            })
                        });
                        if let Some(i) = target {
                            self.diff_scroll.scroll_to_item(
                                self.display.wrapped_row(i),
                                ScrollStrategy::Center,
                            );
                            self.motion.locate(Some(self.display.rows[i].0));
                        } else {
                            self.status = tr("行号超出文件范围").into();
                        }
                        self.focus.focus(window);
                    } else {
                        let input = if self.editing_conflict {
                            self.editor.clone()
                        } else {
                            self.reader.clone()
                        };
                        let from = input.read(cx).cursor();
                        input.update(cx, |s, cx| {
                            if !self.editing_conflict {
                                self.viewport.reveal(false, s, Some(s.scroll_top()));
                            }
                            s.set_cursor_position(
                                Position::new(line.saturating_sub(1), 0),
                                window,
                                cx,
                            )
                        });
                        self.record_reader_move(false, from, cx);
                    }
                } else {
                    self.status = tr("请输入有效行号").into();
                }
                cx.notify();
            }
            Dialog::CommitFile => {
                if self.can_commit_file()
                    && let Some(path) = self.selected.clone()
                {
                    let expected = self.content.clone();
                    self.run_operation(
                        tr("提交当前文件"),
                        OperationKind::CommitDialog(kind),
                        move |r| r.commit_file(&path, expected.as_bytes(), &text),
                        cx,
                    )
                } else {
                    self.status = tr("文件状态已变化，请重新核对改动").into();
                }
            }
            Dialog::Commit => self.commit_index(text, None, cx),
            Dialog::Branch => self.operation(
                tr("新建分支"),
                move |r| r.branch_create(&text).map(|_| ()),
                cx,
            ),
            Dialog::Stash => self.run_operation(
                tr("保存贮藏"),
                OperationKind::SaveStash,
                move |r| r.stash_save(&text),
                cx,
            ),
            _ => {}
        }
        if kind.is_commit() && !self.busy {
            self.tools.creation_error = Some(self.status.clone());
            cx.notify();
        }
    }
    pub(super) fn dialog_view(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.dialog == Dialog::ConfirmStash {
            return self.stash_confirmation(cx);
        }
        let submitting = self.dialog.is_commit() && self.busy;
        let title = match self.dialog {
            Dialog::Commit => tr("提交暂存区"),
            Dialog::CommitFile => tr("提交当前文件的全部未暂存修改"),
            Dialog::Branch => tr("新建分支"),
            Dialog::Stash => tr("保存贮藏"),
            Dialog::NewFile => tr("指定名称新建文件"),
            Dialog::NewFolder => tr("新建文件夹"),
            Dialog::RenameFile => tr("重命名文件"),
            Dialog::SaveScheme(_)
                if matches!(self.scheme_draft, Some(colors::SchemeDraft::Rename(_))) =>
            {
                tr("重命名配色方案")
            }
            Dialog::SaveScheme(_) => tr("另存为新配色方案"),
            Dialog::GoLine => tr("跳转行号"),
            Dialog::OpenPath => tr("指定项目或文件路径"),
            Dialog::Bookmark => tr("书签备注"),
            _ => "Operation",
        };
        prompt::backdrop()
            .when(!self.dialog.is_git(), |d| d.opacity(self.motion.opacity))
            .child(
                prompt::card(cx, px(self.dialog.size().0))
                    .debug_selector(|| "dialog-card".into())
                    .child(prompt::heading().child(title))
                    .when(self.dialog == Dialog::Stash, |d| {
                        d.when_some(self.snapshot.as_ref(), |d, snap| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(tf!(
                                        "{} · {} 个文件（含未跟踪文件）",
                                        "{} · Files: {} (including untracked)",
                                        snap.branch,
                                        snap.changes.len()
                                    )),
                            )
                        })
                    })
                    .when(self.dialog == Dialog::Bookmark, |d| {
                        d.when_some(self.tools.note.as_ref(), |d, b| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{}:{}", b.path.display(), b.row + 1)),
                            )
                        })
                    })
                    .when(self.dialog == Dialog::Commit, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tf!(
                                    "将提交暂存区内的 {} 个文件，不包含未暂存的修改",
                                    "Staged files to commit: {}. Unstaged changes are excluded",
                                    self.change_counts().1
                                )),
                        )
                    })
                    .when(self.dialog == Dialog::CommitFile, |d| {
                        d.child(
                            self.selected
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default(),
                        )
                    })
                    .when(self.dialog == Dialog::RenameFile, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "rename-file".into())
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tf!(
                                    "原文件 /{}",
                                    "Original file /{}",
                                    self.tools.rename_path.display()
                                )),
                        )
                    })
                    .child(
                        Input::new(&self.form)
                            .disabled(submitting)
                            .h(px(self.dialog.size().1)),
                    )
                    .when(self.dialog.is_commit(), |d| {
                        d.when_some(self.tools.creation_error.clone(), |d, err| {
                            d.child(
                                div()
                                    .debug_selector(|| "commit-dialog-error".into())
                                    .text_xs()
                                    .line_clamp(3)
                                    .text_ellipsis()
                                    .text_color(cx.theme().danger)
                                    .child(err),
                            )
                        })
                    })
                    .when(
                        matches!(self.dialog, Dialog::NewFile | Dialog::NewFolder),
                        |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tf!(
                                        "目录 /{}{}",
                                        "Folder /{}{}",
                                        self.tools.creation_dir.display(),
                                        if self.dialog == Dialog::NewFile {
                                            tr(" · 省略扩展名时添加 .md")
                                        } else {
                                            ""
                                        }
                                    )),
                            )
                        },
                    )
                    .when(
                        matches!(
                            self.dialog,
                            Dialog::OpenPath
                                | Dialog::NewFile
                                | Dialog::NewFolder
                                | Dialog::RenameFile
                                | Dialog::SaveScheme(_)
                        ),
                        |d| {
                            d.when_some(self.tools.creation_error.clone(), |d, err| {
                                d.child(
                                    div()
                                        .when(matches!(self.dialog, Dialog::SaveScheme(_)), |d| {
                                            d.debug_selector(|| "scheme-name-error".into())
                                        })
                                        .text_xs()
                                        .text_color(cx.theme().danger)
                                        .child(err),
                                )
                            })
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("cancel-dialog")
                                    .small()
                                    .disabled(submitting)
                                    .debug_selector(|| "cancel-dialog".into())
                                    .label(tr("取消"))
                                    .on_click(cx.listener(|s, _, w, cx| s.close_dialog(w, cx))),
                            )
                            .child(
                                Button::new("submit-dialog")
                                    .small()
                                    .debug_selector(|| "submit-dialog".into())
                                    .label(if submitting {
                                        tr("提交中…")
                                    } else if matches!(self.dialog, Dialog::SaveScheme(_)) {
                                        tr("保存")
                                    } else if self.dialog == Dialog::Bookmark {
                                        tr("保存备注")
                                    } else {
                                        tr("确认")
                                    })
                                    .tooltip(if self.dialog.single_line() {
                                        tr("回车确认")
                                    } else {
                                        tr("⌘↵ 确认")
                                    })
                                    .primary()
                                    .disabled(
                                        self.busy
                                            && !matches!(
                                                self.dialog,
                                                Dialog::Bookmark
                                                    | Dialog::GoLine
                                                    | Dialog::SaveScheme(_)
                                            ),
                                    )
                                    .on_click(cx.listener(|s, _, w, cx| s.submit_dialog(w, cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_maximized = false;
        if let Some(view) = self.terminal.as_ref() {
            self.terminal_visible = !self.terminal_visible;
            if self.terminal_visible {
                view.read(cx).focus_handle(cx).focus(window)
            } else {
                self.focus.focus(window)
            }
        } else {
            self.new_terminal(window, cx);
        }
        cx.notify();
    }
}
