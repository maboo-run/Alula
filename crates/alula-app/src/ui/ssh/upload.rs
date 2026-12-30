use super::*;
use gpui_component::{Icon, tooltip::Tooltip};
use std::collections::{HashMap, HashSet};

// The dialog owns both callbacks. Closing it (including on disconnect) drops
// the tasks, so a late picker result cannot populate a different upload.
#[derive(Default)]
pub(super) struct Selection {
    picker: Option<Task<()>>,
    checking: Option<Task<()>>,
    sizes: HashMap<PathBuf, u64>,
    scroll: UniformListScrollHandle,
}

impl Browser {
    pub(super) fn can_upload(&self) -> bool {
        self.online() && self.busy.is_none() && self.modal.is_none()
    }

    pub(super) fn begin_upload(
        &mut self,
        dir: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_upload() || prompt::active(w, cx).is_some() {
            return;
        }
        self.error.clear();
        self.modal = Some(Modal::Upload {
            dir: dir.unwrap_or_else(|| self.state.target_dir().to_owned()),
            paths: Vec::new(),
            selection: Selection::default(),
        });
        self.focus.focus(w);
        cx.notify();
    }

    pub(super) fn drop_upload(
        &mut self,
        paths: &ExternalPaths,
        dir: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        #[cfg(test)]
        let paths = tests::dropped_paths(paths.paths(), cx);
        #[cfg(not(test))]
        let paths = paths.paths().to_vec();
        if paths.is_empty()
            || !self.online()
            || self.busy.is_some()
            || prompt::active(w, cx).is_some()
        {
            return;
        }
        if self.modal.is_none() {
            self.begin_upload(dir, w, cx);
        }
        self.add_files(paths, cx);
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::Upload { selection, .. }) = &mut self.modal else {
            return;
        };
        if selection.picker.is_some() {
            return;
        }
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("选择文件").into()),
        };
        #[cfg(test)]
        let picker = tests::pick_files(options, cx);
        #[cfg(not(test))]
        let picker = cx.prompt_for_paths(options);
        selection.picker = Some(cx.spawn(async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update(cx, |s, cx| {
                let Some(Modal::Upload { selection, .. }) = &mut s.modal else {
                    return;
                };
                selection.picker = None;
                match result {
                    Ok(Ok(Some(files))) => s.add_files(files, cx),
                    Ok(Err(e)) => s.fail(e.to_string(), cx),
                    _ => (),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn add_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(Modal::Upload {
            paths, selection, ..
        }) = &mut self.modal
        else {
            return;
        };
        let mut seen = paths.iter().cloned().collect::<HashSet<_>>();
        self.error.clear();
        for file in files {
            if file.file_name().and_then(|name| name.to_str()).is_none() {
                self.error = tr("已跳过文件夹、符号链接或无法读取的文件。").into();
                continue;
            }
            if seen.insert(file.clone()) {
                paths.push(file);
            }
        }
        cx.notify();
        // Stat local paths off the UI thread, even when they live on mounted
        // volumes. The transfer worker rechecks the file before reading it.
        let pending: Vec<_> = paths
            .iter()
            .filter(|p| !selection.sizes.contains_key(*p))
            .cloned()
            .collect();
        if pending.is_empty() {
            return;
        }
        let check = cx.background_executor().spawn(async move {
            pending
                .into_iter()
                .filter_map(|path| {
                    let meta = path.symlink_metadata().ok()?;
                    meta.is_file().then_some((path, meta.len()))
                })
                .collect::<HashMap<_, _>>()
        });
        selection.checking = Some(cx.spawn(async move |weak, cx| {
            let mut sizes = check.await;
            let _ = weak.update(cx, |s, cx| {
                let Some(Modal::Upload {
                    paths, selection, ..
                }) = &mut s.modal
                else {
                    return;
                };
                selection.checking = None;
                selection
                    .sizes
                    .extend(paths.iter().filter_map(|p| sizes.remove_entry(p)));
                // Only a regular file can claim a destination name. Iterate in
                // selection order so the first valid file always wins.
                let mut names = HashSet::new();
                paths.retain(|p| {
                    if !selection.sizes.contains_key(p) {
                        s.error = tr("已跳过文件夹、符号链接或无法读取的文件。").into();
                        return false;
                    }
                    if !names.insert(p.file_name().unwrap_or_default().to_owned()) {
                        selection.sizes.remove(p);
                        s.error = tr("已跳过与列表中文件同名的文件。").into();
                        return false;
                    }
                    true
                });
                cx.notify();
            });
        }));
    }

    pub(super) fn upload_ready(&self) -> bool {
        self.online()
            && self.busy.is_none()
            && matches!(&self.modal,
            Some(Modal::Upload { paths, selection, .. })
                if !paths.is_empty() && selection.picker.is_none() && selection.checking.is_none())
    }

    fn upload_row(&self, i: usize, cx: &Context<Self>) -> Option<Div> {
        let Modal::Upload {
            paths, selection, ..
        } = self.modal.as_ref()?
        else {
            return None;
        };
        let path = paths.get(i)?;
        let name = path.file_name()?.to_string_lossy().into_owned();
        let tip = path.display().to_string();
        Some(
            div()
                .flex()
                .items_center()
                .h(px(30.))
                .w_full()
                .pr_2()
                .gap_2()
                .child(tabs::badge(path, cx))
                .child(
                    div()
                        .id(("ssh-upload-name", i))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(name)
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                )
                .when_some(selection.sizes.get(path), |d, bytes| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(size_label(*bytes)),
                    )
                })
                .child(
                    Button::new(("ssh-upload-remove", i))
                        .debug_selector(|| format!("ssh-upload-remove-{i}"))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(tr("从上传列表移除"))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(Modal::Upload {
                                paths, selection, ..
                            }) = &mut s.modal
                                && i < paths.len()
                            {
                                selection.sizes.remove(&paths.remove(i));
                                s.error.clear();
                                cx.notify();
                            }
                        })),
                ),
        )
    }

    pub(super) fn upload_body(&self, dir: &str, count: usize, cx: &Context<Self>) -> Div {
        let scroll = match &self.modal {
            Some(Modal::Upload { selection, .. }) if count > 0 => Some(&selection.scroll),
            _ => None,
        };
        let host = self
            .state
            .endpoint()
            .unwrap_or_else(|| self.state.alias.clone());
        let destination = format!("{host}  ·  {dir}");
        let note = if count == 0 {
            tr("仅支持普通文件，不会覆盖同名文件。").to_owned()
        } else {
            tf!(
                "已选择 {count} 个文件，不会覆盖同名文件。",
                "{count} file(s) selected. Existing files will not be overwritten."
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("ssh-upload-destination")
                    .text_sm()
                    .line_clamp(2)
                    .child(destination.clone())
                    .tooltip(move |w, cx| Tooltip::new(destination.clone()).build(w, cx)),
            )
            .child(
                div()
                    .id("ssh-pick-files")
                    .debug_selector(|| "ssh-pick-files".into())
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .py_3()
                    .gap_1()
                    .hover(|d| d.bg(cx.theme().accent))
                    .drag_over::<ExternalPaths>(|d, _, _, cx| {
                        d.bg(cx.theme().primary.opacity(0.12))
                            .border_color(cx.theme().primary)
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_sm()
                            .text_color(cx.theme().primary)
                            .child(Icon::default().path("icons/alula-upload.svg").small())
                            .child(tr("选择文件")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("或将文件拖到这里，支持多选")),
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.pick_files(cx))),
            )
            .when_some(scroll, |d, handle| {
                let list = uniform_list(
                    "ssh-upload-files",
                    count,
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| s.upload_row(i, cx))
                            .collect::<Vec<_>>()
                    }),
                );
                d.child(
                    viewport::scroll_list("ssh-upload-scroll", list, handle)
                        .debug_selector(|| "ssh-upload-viewport".into())
                        .h(px(30. * count.min(5) as f32)),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(note),
            )
    }
}
