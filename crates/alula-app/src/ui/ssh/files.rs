use super::*;
use gpui_component::RopeExt;
use std::io::Write;

const BOM: &[u8] = b"\xef\xbb\xbf";
fn decode(bytes: &[u8]) -> Option<(&str, bool)> {
    let text = std::str::from_utf8(bytes.strip_prefix(BOM).unwrap_or(bytes)).ok()?;
    if text.contains('\0') {
        return None;
    }
    let crlf = text.contains("\r\n")
        && text
            .split_inclusive('\n')
            .all(|line| !line.ends_with('\n') || line.ends_with("\r\n"));
    Some((text, crlf))
}

impl Document {
    pub(super) fn bytes(&self, cx: &App) -> Vec<u8> {
        let mut bytes = Vec::new();
        if self.original.starts_with(BOM) {
            bytes.extend_from_slice(BOM);
        }
        let value = self.editor.read(cx).value();
        if self.crlf {
            bytes.extend_from_slice(value.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes())
        } else {
            bytes.extend_from_slice(value.as_bytes())
        }
        bytes
    }

    fn modified(&self, cx: &App) -> bool {
        let text = self.editor.read(cx).text();
        let raw = self.original.strip_prefix(BOM).unwrap_or(&self.original);
        let extra = if self.crlf {
            text.lines_len().saturating_sub(1)
        } else {
            0
        };
        if text.len() + extra != raw.len() {
            return true;
        }
        self.bytes(cx).as_slice() != self.original.as_ref()
    }
}

impl Browser {
    pub(super) fn select_entry(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let Some(e) = self.state.entries.get(index) else {
            return;
        };
        if self.busy.is_some() {
            if let Some(i) = self.documents.iter().position(|d| d.path == e.path) {
                self.activate(i, w, cx);
            }
            return;
        }
        let path = e.path.clone();
        self.error.clear();
        self.notice.clear();
        self.state.selected = Some(path.clone());
        cx.notify();
        if matches!(e.kind, Kind::Directory | Kind::Link) && self.state.tree.toggle_cached(&path) {
            self.rebuild_tree(cx);
            return;
        }
        match e.kind {
            Kind::Directory => self.request(
                Request::Expand(path),
                tf!("正在读取目录…", "Reading folder…"),
                cx,
            ),
            Kind::Other => self.fail(
                tf!("不支持打开特殊文件", "Special files cannot be opened"),
                cx,
            ),
            _ => {
                if let Some(i) = self.documents.iter().position(|d| d.path == path) {
                    self.activate(i, w, cx);
                } else if e.kind == Kind::File && e.size.is_some_and(|n| n > worker::LIMIT as u64) {
                    self.fail(
                        tf!(
                            "超过 4 MB 的文件请下载后查看",
                            "Download files over 4 MB to view them locally"
                        ),
                        cx,
                    )
                } else {
                    // Move out of the filter on Enter. If the user subsequently
                    // focuses any field, a delayed read leaves it alone.
                    self.focus.focus(w);
                    self.request(
                        Request::Open(path, e.kind == Kind::Link),
                        tf!("正在打开…", "Opening…"),
                        cx,
                    );
                }
            }
        }
    }

    pub(super) fn receive_document(
        &mut self,
        path: String,
        data: Vec<u8>,
        readonly: bool,
        created: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        // One request is in flight per browser. A later selection cancels
        // only its activation, never the read or its revision guard.
        let activate = std::mem::take(&mut self.activate_on_open)
            && self.local_focus.is_some()
            && self.modal.is_none()
            && self.focus.is_focused(w);
        let revision = self.reload_revision.take();
        if let Some(existing) = self.documents.iter().find(|d| d.path == path)
            && (created || revision != Some(existing.revision))
        {
            self.fail(
                tf!(
                    "读取期间文档已更改，已保留编辑。",
                    "The document changed during reload. Your edits are intact."
                ),
                cx,
            );
            return None;
        }
        let refresh =
            (created || self.state.tree.child(&path).is_none()).then(|| parent(&path).to_owned());
        let loaded = if activate {
            self.open_buffer(path, data, readonly, w, cx)
        } else {
            self.load_buffer(path, data, readonly, w, cx)
        };
        if created && let Some(index) = loaded {
            self.documents[index].editing = true;
        }
        refresh
    }

    pub(super) fn open_buffer(
        &mut self,
        path: String,
        data: Vec<u8>,
        readonly: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let index = self.load_buffer(path, data, readonly, w, cx)?;
        self.activate(index, w, cx);
        Some(index)
    }

    fn load_buffer(
        &mut self,
        path: String,
        data: Vec<u8>,
        readonly: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let Some((text, crlf)) = decode(&data) else {
            self.fail(
                tf!(
                    "二进制或非 UTF-8 文件，请下载后查看",
                    "Download binary or non-UTF-8 files to view them locally"
                ),
                cx,
            );
            return None;
        };
        let text = if crlf {
            text.replace("\r\n", "\n")
        } else {
            text.to_owned()
        };
        if let Some(i) = self.documents.iter().position(|d| d.path == path) {
            // Retain the focus handle if the user returned to this editor
            // while the reload was in flight.
            let doc = &mut self.documents[i];
            doc.editor.update(cx, |input, cx| {
                input.set_value(text, w, cx);
                input.reset_history();
            });
            doc.original = Arc::from(data);
            doc.crlf = crlf;
            doc.readonly = readonly;
            doc.dirty = false;
            doc.editing = false;
            return Some(i);
        }
        let editor = cx.new(|cx| {
            let mut input = InputState::new(w, cx)
                .code_editor(language(Path::new(&path)))
                .line_number(self.line_numbers)
                .soft_wrap(true);
            input.set_value(text, w, cx);
            input
        });
        let changes = cx.subscribe(&editor, |s, input, e, cx| {
            if matches!(e, InputEvent::Change)
                && let Some(doc) = s.documents.iter_mut().find(|doc| doc.editor == input)
            {
                doc.revision = doc.revision.wrapping_add(1);
                let modified = doc.modified(cx);
                if modified != doc.dirty {
                    doc.dirty = modified;
                    cx.notify();
                }
            }
        });
        self.documents.push(Document {
            path,
            editor,
            original: Arc::from(data),
            crlf,
            readonly,
            editing: false,
            dirty: false,
            revision: 0,
            _changes: changes,
        });
        Some(self.documents.len() - 1)
    }

    pub(super) fn activate(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = self.documents.get(index) {
            self.activate_on_open = false;
            self.state.selected = Some(doc.path.clone());
            if self.state.tree.reveal(&self.state.dir, &doc.path) {
                self.rebuild_tree(cx);
            }
            self.active = index;
            // Reveal on selection only. Transfer progress and redraws must
            // leave a manually scrolled strip where the user put it.
            self.file_tabs_scroll.scroll_to_item(index);
            self.focus_current(w, cx);
            cx.notify();
        }
    }
    pub(super) fn close_tab(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.modal.is_some() {
            return;
        }
        if let Some(doc) = self.documents.get(index) {
            if doc.dirty {
                self.confirm(Confirm::Close(doc.path.clone()), w, cx);
            } else {
                self.remove_tab(index, w, cx);
            }
        }
    }
    pub(super) fn remove_tab(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if index >= self.documents.len() {
            return;
        }
        self.documents.remove(index);
        let closed_active = index == self.active;
        self.active = (self.active - usize::from(index < self.active))
            .min(self.documents.len().saturating_sub(1));
        if closed_active && !self.documents.is_empty() {
            self.file_tabs_scroll.scroll_to_item(self.active);
        }
        self.state.selected = self.documents.get(self.active).map(|d| d.path.clone());
        self.focus_current(w, cx);
        cx.notify();
    }
    pub(super) fn toggle_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.documents.get_mut(self.active) else {
            return;
        };
        if doc.readonly
            || self.busy.is_some()
            || self.modal.is_some()
            || prompt::active(w, cx).is_some()
        {
            return;
        }
        if !doc.dirty {
            doc.editing = !doc.editing;
            self.focus_current(w, cx);
            cx.notify();
            return;
        }
        let key = (doc.editor.entity_id(), doc.revision);
        let path = doc.path.clone();
        let answer = prompt::ask(
            w,
            PromptLevel::Critical,
            tr("将文件锁定为只读？"),
            Some(&format!("{} · {path}", tr("有尚未保存的修改。"))),
            &[tr("取消"), tr("保存并锁定"), tr("放弃修改")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            let choice = answer.await.unwrap_or(0);
            let _ = weak.update_in(cx, |s, w, cx| {
                let Some(doc) = s.documents.get_mut(s.active) else {
                    return;
                };
                if (doc.editor.entity_id(), doc.revision) != key || !doc.editing {
                    return;
                }
                match choice {
                    1 => s.save_document(true, cx),
                    2 => {
                        let Some((text, crlf)) = decode(&doc.original) else {
                            return;
                        };
                        let text = if crlf {
                            text.replace("\r\n", "\n")
                        } else {
                            text.to_owned()
                        };
                        doc.editor.update(cx, |input, cx| {
                            let cursor = input.cursor_position();
                            input.set_value(text, w, cx);
                            input.reset_history();
                            input.set_cursor_position(cursor, w, cx);
                        });
                        doc.dirty = false;
                        doc.editing = false;
                        cx.notify();
                    }
                    _ => {}
                }
                s.focus_current(w, cx);
            });
        })
        .detach();
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        self.save_document(false, cx)
    }

    fn save_document(&mut self, lock: bool, cx: &mut Context<Self>) {
        let Some(d) = self.documents.get(self.active) else {
            return;
        };
        if d.readonly || !d.editing || !d.dirty || self.modal.is_some() {
            return;
        }
        if !self.online() {
            self.fail(
                tf!(
                    "连接已断开，请重新连接后保存。",
                    "Reconnect before saving to the remote host."
                ),
                cx,
            );
            return;
        }
        let data = d.bytes(cx);
        if data.len() > worker::LIMIT {
            self.fail(
                tf!(
                    "编辑内容超过 4 MB，请先另存到本地",
                    "Content exceeds 4 MB. Save a local copy first"
                ),
                cx,
            );
            return;
        }
        self.request(
            Request::Save(
                self.state.alias.clone(),
                d.path.clone(),
                d.original.clone(),
                Arc::from(data),
                lock.then_some(d.revision),
            ),
            tf!("正在保存到远程…", "Saving to remote host…"),
            cx,
        )
    }
    pub(super) fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.documents.get(self.active) else {
            return;
        };
        if doc.dirty {
            self.confirm(Confirm::Reload(doc.path.clone()), w, cx);
        } else {
            self.request(
                Request::Open(doc.path.clone(), doc.readonly),
                tf!("正在重新读取…", "Reloading…"),
                cx,
            )
        }
    }

    pub(super) fn upload(&mut self, dir: String, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if !paths.is_empty() {
            let total = paths.len();
            self.request(
                Request::Upload(dir, paths),
                tf!("正在上传 {total} 个文件…", "Uploading {total} file(s)…"),
                cx,
            );
        }
    }

    pub(super) fn download(
        &mut self,
        path: String,
        draft: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() || self.modal.is_some() {
            return;
        }
        let alias = self.state.alias.clone();
        let home = std::env::home_dir().unwrap_or_else(|| ".".into());
        let dir = home.join("Downloads");
        let suggested = basename(&path);
        // A server-provided name is never allowed to select a local directory.
        let name = if !suggested.contains(['\\', ':']) && !suggested.chars().any(char::is_control) {
            suggested
        } else {
            "download"
        };
        let picker = cx.prompt_for_new_path(if dir.is_dir() { &dir } else { &home }, Some(name));
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(to))) = picker.await else {
                return;
            };
            if let Some(bytes) = draft {
                let result =
                    cx.background_executor()
                        .spawn(async move {
                            worker::safe_local_file(&to, |out| Ok(out.write_all(&bytes)?))
                        })
                        .await;
                let _ = weak.update(cx, |s, cx| {
                    if s.state.alias == alias {
                        match result {
                            Ok(()) => {
                                s.notice = tf!("已保存本地副本", "Local copy saved");
                                s.error.clear();
                                cx.notify();
                            }
                            Err(e) => s.fail(format!("{e:#}"), cx),
                        }
                    }
                });
            } else {
                let _ = weak.update(cx, |s, cx| {
                    if s.state.alias == alias && s.modal.is_none() {
                        s.request(
                            Request::Download(path, to),
                            tf!("正在下载…", "Downloading…"),
                            cx,
                        )
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn manage(
        &mut self,
        index: usize,
        remove: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = self.state.entries.get(index) else {
            return;
        };
        let path = e.path.clone();
        if self
            .documents
            .iter()
            .any(|d| d.path == path || d.path.starts_with(&format!("{path}/")))
        {
            self.fail(
                tf!(
                    "请先关闭该路径下的远程文件",
                    "Close open files at this path first"
                ),
                cx,
            );
            return;
        }
        if remove {
            self.confirm(Confirm::Delete(path, e.kind == Kind::Directory), w, cx);
        } else {
            self.begin_name(NameAction::Rename(path), w, cx);
        }
    }
}
