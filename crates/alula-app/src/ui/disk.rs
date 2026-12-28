//! Watch only the active editor. An alert pins the exact bytes offered for
//! comparison. A later write must still pass the normal checked save.
use super::*;
use alula_platform::i18n::tr;
use std::time::SystemTime;

type Stamp = (SystemTime, u64);
pub(super) type Snapshot = Result<Arc<str>, String>;

#[derive(Default)]
pub(super) struct Watch {
    checked: Option<Instant>,
    stamp: Option<Stamp>,
    pending: Option<Task<()>>,
    notice: Option<Snapshot>,
}

impl Watch {
    pub(super) fn has_notice(&self) -> bool {
        self.notice.is_some()
    }
}

pub(super) fn read(root: &Path, path: &Path, limit: usize) -> Snapshot {
    alula_code::read_text(root, path, limit)
        .map(Arc::from)
        .map_err(|e| format!("{e:#}"))
}

impl Workspace {
    // Recheck a parked document without blocking the frame or touching the
    // reader on a cache hit. Unlock, navigation and save all replace Watch.
    pub(super) fn check_restored_source(
        &mut self,
        source: navigation::SourceId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.session.key();
        let limit = self.reader_file_limit();
        self.tools.disk.pending = Some(cx.spawn_in(w, async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { source.read(limit) })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                if !s.session.accepts(&key)
                    || s.page != Page::Code
                    || s.tools.editing
                    || s.tools.modified
                    || s.tools.saving
                {
                    return;
                }
                s.tools.disk.pending = None;
                match result {
                    Ok(text) if text == s.content => {}
                    Ok(text) => {
                        let x = s.viewport.x[0].get();
                        let y = s.reader.read(cx).scroll_top();
                        s.replace_disk_text(&text, w, cx);
                        s.viewport.x[0].set(x);
                        s.reader.update(cx, |r, _| r.restore_viewport_row(0, y));
                        cx.notify();
                    }
                    Err(error) => {
                        s.session.invalidate();
                        s.reading.invalidate();
                        s.prepare_document();
                        s.status = error.to_string();
                        s.load_error = Some(s.status.clone());
                        cx.notify();
                    }
                }
            });
        }));
    }

    pub(super) fn poll_disk(&mut self, cx: &mut Context<Self>) {
        if !self.tools.editing || self.busy || self.tools.save_prompt || !self.can_edit_source() {
            return;
        }
        let now = cx.background_executor().now();
        let watch = &self.tools.disk;
        if watch.notice.is_some()
            || watch.pending.is_some()
            || watch
                .checked
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(1))
        {
            return;
        }
        let (Some(root), Some(path)) = (self.root.clone(), self.selected.clone()) else {
            return;
        };
        let key = self.session.key();
        let last = watch.stamp;
        let limit = self.reader_file_limit();
        self.tools.disk.checked = Some(now);
        self.tools.disk.pending = Some(cx.spawn(async move |weak, cx| {
            let (stamp, snapshot) = cx
                .background_executor()
                .spawn(async move {
                    let stamp = alula_code::project_file_metadata(&root, &path)
                        .ok()
                        .and_then(|m| Some((m.modified().ok()?, m.len())));
                    let snapshot =
                        (stamp.is_none() || stamp != last).then(|| read(&root, &path, limit));
                    (stamp, snapshot)
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                s.tools.disk.pending = None;
                if !s.session.accepts(&key) || !s.tools.editing || s.tools.saving {
                    return;
                }
                s.tools.disk.stamp = stamp;
                if let Some(snapshot) = snapshot
                    && snapshot.as_deref().ok() != Some(s.content.as_str())
                {
                    s.show_disk_notice(snapshot, cx);
                }
            });
        }));
    }

    pub(super) fn show_disk_notice(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let notice = (snapshot.as_deref().ok() != Some(self.content.as_str())).then_some(snapshot);
        self.tools.disk = Watch {
            notice,
            ..Default::default()
        };
        self.tools.last_edit = None;
        cx.notify();
    }

    pub(super) fn disk_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.tools.editing || !self.can_edit_source() {
            return None;
        }
        let notice = self.tools.disk.notice.as_ref()?;
        let disabled = self.busy || self.tools.save_prompt;
        let banner = div()
            .debug_selector(|| "disk-banner".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().warning.opacity(0.5))
            .bg(cx.theme().warning.opacity(0.13))
            .text_sm()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_grow()
                    .child(match notice {
                        Ok(_) if self.settings.auto_save_seconds > 0 => {
                            tr("磁盘文件已更改，已暂停自动保存")
                        }
                        Ok(_) => tr("磁盘文件已更改"),
                        Err(_) => tr("无法读取磁盘版本，已保留编辑内容"),
                    }),
            );
        if let Err(reason) = notice {
            return Some(
                banner
                    .child(
                        Button::new("disk-retry")
                            .debug_selector(|| "disk-retry".into())
                            .small()
                            .label(tr("重新检查"))
                            .tooltip(reason.clone())
                            .disabled(disabled)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.tools.disk = Default::default();
                                s.poll_disk(cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        Some(
            banner
                .child(
                    Button::new("disk-compare")
                        .debug_selector(|| "disk-compare".into())
                        .small()
                        .label(tr("对比差异"))
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, w, cx| s.review_disk(w, cx))),
                )
                .child(
                    Button::new("disk-reload")
                        .debug_selector(|| "disk-reload".into())
                        .small()
                        .label(tr("重新加载"))
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, w, cx| s.confirm_disk(false, w, cx))),
                )
                .when(self.tools.modified, |d| {
                    d.child(
                        Button::new("disk-overwrite")
                            .debug_selector(|| "disk-overwrite".into())
                            .small()
                            .danger()
                            .outline()
                            .label(tr("覆盖保存"))
                            .disabled(disabled)
                            .on_click(cx.listener(|s, _, w, cx| s.confirm_disk(true, w, cx))),
                    )
                })
                .into_any_element(),
        )
    }

    fn confirm_disk(&mut self, overwrite: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(Ok(disk)), Some(path), Some(root)) = (
            self.tools.disk.notice.clone(),
            self.selected.clone(),
            self.root.clone(),
        ) else {
            return;
        };
        if self.busy || self.tools.save_prompt || !self.tools.editing || !self.can_edit_source() {
            return;
        }
        let key = self.session.key();
        let draft = self.reader.read(cx).value();
        let (title, detail, action) = if overwrite {
            (
                tr("覆盖磁盘版本？"),
                tr("将用当前编辑内容替换磁盘上的文件。"),
                tr("覆盖保存"),
            )
        } else {
            (
                tr("重新加载磁盘版本？"),
                tr("将放弃当前编辑内容并清空此文件的撤销记录。"),
                tr("重新加载"),
            )
        };
        let answer = prompt::ask(
            w,
            PromptLevel::Critical,
            title,
            Some(&format!("{}\n{detail}", path.display())),
            &[tr("取消"), action],
            cx,
        );
        self.tools.save_prompt = true;
        let limit = self.reader_file_limit();
        cx.spawn_in(w, async move |weak, cx| {
            let confirmed = answer.await == Ok(1);
            let reload = if confirmed && !overwrite {
                let read = cx
                    .background_executor()
                    .spawn(async move { read(&root, &path, limit) });
                Some(read.await)
            } else {
                None
            };
            let _ = weak.update_in(cx, |s, w, cx| {
                s.tools.save_prompt = false;
                let unchanged = s
                    .tools
                    .disk
                    .notice
                    .as_ref()
                    .and_then(|notice| notice.as_ref().ok())
                    .is_some_and(|current| Arc::ptr_eq(current, &disk));
                if !confirmed
                    || !unchanged
                    || !s.session.accepts(&key)
                    || !s.tools.editing
                    || !s.can_edit_source()
                    || s.busy
                    || s.reader.read(cx).value() != draft
                {
                    cx.notify();
                    return;
                }
                if let Some(current) = reload {
                    if current.as_deref().ok() == Some(&*disk) {
                        s.reload_disk(&disk, w, cx);
                    } else {
                        s.show_disk_notice(current, cx);
                        s.status = tr("磁盘版本再次变化，请重新确认").into();
                    }
                } else if s.tools.modified {
                    s.save_over_disk(&disk, cx);
                }
            });
        })
        .detach();
    }

    fn replace_disk_text(&mut self, disk: &str, w: &mut Window, cx: &mut Context<Self>) {
        let pos = self.reader.read(cx).cursor_position();
        let rendered = self
            .rendered
            .is_some()
            .then(|| media::Format::from(&self.settings).for_page(disk, self.page));
        self.reading.invalidate();
        self.session.invalidate();
        self.tools.disk = Default::default();
        self.tools.modified = false;
        self.tools.last_edit = None;
        self.tools.live = None;
        self.tools.live_task = None;
        self.tools.controls = Default::default();
        self.tools.tables = Default::default();
        self.tools.image_prompt = None;
        self.accept_file(
            self.session.key(),
            FileContent {
                source: None,
                text: disk.to_owned(),
                offset: None,
                overview: Some(Arc::new(alula_view::Overview::from_text(disk))),
                rendered,
                target: None,
                deleted: false,
                picture: None,
                old_text: String::new(),
                raw_patch: Vec::new(),
                rows: Arc::default(),
            },
            w,
            cx,
        );
        self.reader.update(cx, |r, cx| {
            r.set_cursor_position(pos, w, cx);
        });
        self.refresh_blame(cx);
        self.invalidate_project_results();
    }

    fn reload_disk(&mut self, disk: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.replace_disk_text(disk, w, cx);
        self.reader.update(cx, |r, cx| r.focus(w, cx));
        self.read_snapshot(true, cx);
        self.start_index();
        cx.notify();
    }
}
