use super::*;
use alula_platform::Bookmark;
use alula_platform::i18n::tr;
use alula_platform::tf;

// Source snippets are ephemeral. Keep them out of settings.json and never
// read files on the render thread. Dropping this snapshot cancels its task.
pub(super) struct Previews {
    marks: Arc<[Bookmark]>,
    pub lines: Vec<String>,
    _task: Task<()>,
}

fn preview_lines(marks: &[Bookmark], limit: usize) -> Vec<String> {
    let mut groups = std::collections::BTreeMap::new();
    for (i, mark) in marks.iter().enumerate() {
        groups.entry(&mark.path).or_insert_with(Vec::new).push(i);
    }
    let mut lines = vec![tr("无法读取书签文件").to_owned(); marks.len()];
    for (path, positions) in groups {
        let Ok(source) = navigation::SourceId::project(&marks[positions[0]].root, path) else {
            continue;
        };
        let Ok(text) = source.read(limit) else {
            continue;
        };
        for i in positions {
            let mark = &marks[i];
            let pos = navigation::Position {
                row: mark.row,
                byte: mark.byte,
            };
            lines[i] = match navigation::restore_line(source.clone(), &text, pos, mark.digest) {
                Ok(t) if t.line.is_empty() => tr("空行").into(),
                Ok(t) => t.line,
                Err(_) => tr("原行已变化或无法定位").into(),
            };
        }
    }
    lines
}
impl Workspace {
    pub(super) fn update_bookmark_previews(&mut self, visible: bool, cx: &mut Context<Self>) {
        if !visible || self.page != Page::Code || !self.reading.bookmarks {
            self.bookmark_previews = None;
            return;
        }
        let marks = self
            .settings
            .bookmarks
            .iter()
            .filter(|b| Some(&b.root) == self.root.as_ref());
        if self
            .bookmark_previews
            .as_ref()
            .is_some_and(|p| p.marks.iter().eq(marks.clone()))
        {
            return;
        }
        let marks: Arc<[Bookmark]> = marks.cloned().collect();
        let limit = self.reader_file_limit();
        let request = marks.clone();
        let task = cx.spawn(async move |weak, cx| {
            let batch = request.clone();
            let lines = cx
                .background_executor()
                .spawn(async move { preview_lines(&batch, limit) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if let Some(previews) = &mut s.bookmark_previews
                    && Arc::ptr_eq(&previews.marks, &request)
                {
                    previews.lines = lines;
                    cx.notify();
                }
            });
        });
        self.bookmark_previews = Some(Previews {
            marks,
            lines: vec![],
            _task: task,
        });
    }

    pub(super) fn bookmark_at(&self, row: usize) -> Option<&Bookmark> {
        self.settings.bookmarks.iter().find(|b| {
            Some(&b.root) == self.root.as_ref()
                && Some(&b.path) == self.selected.as_ref()
                && b.row == row
                && self
                    .content
                    .split('\n')
                    .nth(row)
                    .is_some_and(|line| navigation::line_digest(line) == b.digest)
        })
    }
    pub(super) fn mark_for(&self, at: navigation::Position) -> Option<Bookmark> {
        if self.page != Page::Code
            || !self.content_loaded
            || self.editing_conflict
            || self.tools.modified
        {
            return None;
        }
        let source = self.reading.sources.get(self.selected.as_ref()?)?;
        if let Some(b) = self.bookmark_at(at.row) {
            return Some(b.clone());
        }
        let line = self.content.split('\n').nth(at.row)?;
        Some(Bookmark {
            root: source.project_root().to_owned(),
            path: source.git_path()?.to_owned(),
            row: at.row,
            byte: at.byte,
            digest: navigation::line_digest(line),
            note: String::new(),
        })
    }
    pub(super) fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        if let Some(pos) = navigation::Position::at(&self.content, self.reader.read(cx).cursor()) {
            self.mark_position(pos, cx)
        }
    }
    pub(super) fn mark_position(&mut self, pos: navigation::Position, cx: &mut Context<Self>) {
        let Some(mark) = self.mark_for(pos) else {
            return;
        };
        if let Some(i) = self.settings.bookmarks.iter().position(|b| *b == mark) {
            self.settings.bookmarks.remove(i);
            self.toast(tr("已移除书签"), cx)
        } else {
            self.toast(
                tf!(
                    "已添加书签 · {}:{}",
                    "Bookmark added · {}:{}",
                    mark.path.display(),
                    pos.row + 1
                ),
                cx,
            );
            self.settings.bookmarks.insert(0, mark)
        }
        self.save_settings();
        cx.notify()
    }
    pub(super) fn edit_note(&mut self, bookmark: Bookmark, w: &mut Window, cx: &mut Context<Self>) {
        if self.dialog != Dialog::None {
            return;
        }
        self.show_dialog(Dialog::Bookmark, w, cx);
        self.form
            .update(cx, |s, cx| s.set_value(bookmark.note.clone(), w, cx));
        self.tools.note = Some(bookmark);
        cx.notify()
    }
    pub(super) fn finish_note(&mut self, note: String, cx: &mut Context<Self>) {
        if let Some(mut b) = self.tools.note.take()
            && Some(&b.root) == self.root.as_ref()
        {
            let index = self.settings.bookmarks.iter().position(|v| v == &b);
            b.note = note.trim().to_string();
            if let Some(i) = index {
                self.settings.bookmarks[i] = b;
            } else {
                self.settings.bookmarks.insert(0, b)
            }
            self.save_settings();
            self.toast(tr("书签已保存"), cx);
            cx.notify()
        }
    }
    fn visit_bookmark(&mut self, bookmark: Bookmark) {
        if self.root.as_ref() != Some(&bookmark.root) || self.editing_conflict {
            return;
        }
        self.reading.invalidate();
        let key = self.session.key();
        let seq = self.reading.serial;
        let tx = self.sender.clone();
        let reader_bytes = self.reader_file_limit();
        std::thread::spawn(move || {
            let result = (|| {
                let source = navigation::SourceId::project(&bookmark.root, &bookmark.path)?;
                let text = source.read(reader_bytes)?;
                navigation::restore_line(
                    source,
                    &text,
                    navigation::Position {
                        row: bookmark.row,
                        byte: bookmark.byte,
                    },
                    bookmark.digest,
                )
            })();
            let _ = tx.send(Response::VerifiedTarget(key, seq, None, result));
        });
    }
    pub(super) fn bookmark_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = self
            .settings
            .bookmarks
            .iter()
            .filter(|b| Some(&b.root) == self.root.as_ref())
            .cloned()
            .collect::<Vec<_>>();
        div()
            .flex_1()
            .min_h_0()
            .id("bookmark-list")
            .overflow_y_scroll()
            .px_1()
            .py_1()
            .when(items.is_empty(), |d| {
                d.child(
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(
                            "单击行号添加书签，再次单击移除。右键点击源码或文件大纲可添加备注。",
                        )),
                )
            })
            .children(items.into_iter().enumerate().map(|(i, b)| {
                let dest = b.clone();
                let note = b.clone();
                let name = b
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let directory = b.path.parent().filter(|p| !p.as_os_str().is_empty());
                let row = b.row + 1;
                let mut hint = format!("{}:{row}", b.path.display());
                if !b.note.is_empty() {
                    hint.push('\n');
                    hint.push_str(&b.note);
                }
                div()
                    .id(("mark", i))
                    .debug_selector(|| format!("bookmark-row-{i}"))
                    .tooltip(move |w, cx| {
                        let hint = hint.clone();
                        gpui_component::tooltip::Tooltip::element(move |_, _| {
                            div()
                                .debug_selector(|| format!("bookmark-tip-{i}"))
                                .max_w(px(420.))
                                .max_h(px(252.))
                                .line_height(px(18.))
                                .line_clamp(14)
                                .text_ellipsis()
                                .child(hint.clone())
                        })
                        .build(w, cx)
                    })
                    .flex()
                    .items_start()
                    .px_2()
                    .py_1()
                    .gap_0p5()
                    .cursor_pointer()
                    .rounded_md()
                    .hover(|d| d.bg(cx.theme().accent))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .text_sm()
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(
                                        div()
                                            .debug_selector(|| format!("bookmark-name-{i}-{name}"))
                                            .min_w_0()
                                            .truncate()
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| format!("bookmark-line-{i}-{row}"))
                                            .flex_shrink_0()
                                            .child(format!(":{row}")),
                                    ),
                            )
                            .when_some(directory, |d, dir| {
                                d.child(
                                    div()
                                        .debug_selector(|| format!("bookmark-folder-{i}"))
                                        .truncate()
                                        .text_xs()
                                        .line_height(px(16.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tabs::filename(&dir.to_string_lossy(), 36)),
                                )
                            })
                            .when_some(
                                self.bookmark_previews.as_ref().and_then(|p| p.lines.get(i)),
                                |d, line| {
                                    d.child(
                                        div()
                                            .debug_selector(move || format!("bookmark-preview-{i}"))
                                            .truncate()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_xs()
                                            .line_height(px(16.))
                                            .text_color(cx.theme().foreground.opacity(0.83))
                                            .child(line.clone()),
                                    )
                                },
                            )
                            .when(!b.note.is_empty(), |d| {
                                d.child(
                                    div()
                                        .debug_selector(|| format!("bookmark-note-{i}"))
                                        .text_xs()
                                        .line_height(px(16.))
                                        .max_h(px(32.))
                                        .line_clamp(2)
                                        .text_ellipsis()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(b.note.replace(['\r', '\n'], " ")),
                                )
                            }),
                    )
                    .child(
                        Button::new(("note", i))
                            .debug_selector(|| format!("bookmark-edit-{i}"))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Ellipsis)
                            .tooltip(tr("编辑书签备注"))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.edit_note(note.clone(), w, cx)
                            })),
                    )
                    .child(
                        Button::new(("remove-mark", i))
                            .debug_selector(|| format!("bookmark-remove-{i}"))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip(tr("移除书签"))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                s.settings.bookmarks.retain(|other| *other != b);
                                s.save_settings();
                                cx.notify()
                            })),
                    )
                    .on_click(cx.listener(move |s, _, _, _| s.visit_bookmark(dest.clone())))
            }))
            .into_any_element()
    }
}
