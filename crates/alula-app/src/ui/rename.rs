use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

impl Workspace {
    pub(super) fn begin_rename(
        &mut self,
        project: &Path,
        path: &Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.root.as_deref() != Some(project)
            || self.page != Page::Code
            || self.busy
            || self.tools.saving
            || self.editing_conflict
            || self.dialog != Dialog::None
            || !self.has_worktree_file(path)
        {
            return;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            self.status = tr("无法编辑此文件名").into();
            cx.notify();
            return;
        };
        self.tools.rename_path = path.to_owned();
        self.tools.creation_error = None;
        self.show_dialog(Dialog::RenameFile, w, cx);
        let stem = path.file_stem().unwrap_or_default().len();
        self.form.update(cx, |r, cx| {
            r.set_value(name.to_owned(), w, cx);
            r.set_cursor_position(reading::cursor(name, stem), w, cx);
            r.select_to_start(&gpui_component::input::SelectToStart, w, cx);
        });
    }

    pub(super) fn submit_rename(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.busy || self.page != Page::Code || self.tools.saving || self.editing_conflict {
            return;
        }
        let old = self.tools.rename_path.clone();
        let name = text.trim();
        if old.file_name().and_then(|n| n.to_str()) == Some(name) {
            self.close_dialog(w, cx);
            return;
        }
        let (new, source) = match self.rename_on_disk(&root, &old, text) {
            Ok(pair) => pair,
            Err(err) => {
                self.tools.creation_error = Some(err.to_string());
                self.form.update(cx, |r, cx| r.focus(w, cx));
                cx.notify();
                return;
            }
        };

        // Only migrate state after the exclusive rename succeeds. In particular,
        // don't reopen text from disk: the active buffer may contain unsaved edits.
        self.session.rename(&old, &new);
        self.reading.tabs.rename(&old, &new);
        if self.reading.sources.remove(&old).is_some() {
            self.reading.sources.insert(new.clone(), source);
        }
        self.reading.invalidate();
        self.reading.route = None;
        self.tools.menu = None;
        self.invalidate_project_results();
        for mark in &mut self.settings.bookmarks {
            if mark.root == root && mark.path == old {
                mark.path = new.clone();
            }
        }
        let changed_format = media::markdown(&old) != media::markdown(&new);
        let preview = media::markdown(&new) && self.settings.markdown_preview;
        let format = media::Format::from(&self.settings);
        if changed_format {
            self.reading.tabs.markdown_modes.remove(&new);
        }
        if let Some(mut draft) = self.tools.drafts.remove(&old) {
            if changed_format {
                draft.rendered = preview.then(|| format.for_page(&draft.text, Page::Code));
            }
            self.tools.drafts.insert(new.clone(), draft);
        }
        self.rename_in_tree(&old, &new, w, cx);
        if self.selected.as_ref() == Some(&old) {
            self.selected = Some(new.clone());
            self.annotations = None;
            self.attribution = None;
            self.tools.blame_seq += 1;
            if self.picture.is_some() || media::supported(&new) || !self.content_loaded {
                self.load_source(new.clone(), cx);
            } else {
                if changed_format {
                    self.tools.split = None;
                    self.tools.live = None;
                    self.tools.live_task = None;
                    self.rendered =
                        preview.then(|| format.for_page(&self.reader.read(cx).value(), self.page));
                }
                self.reader.update(cx, |r, cx| {
                    r.start_undo_step();
                    if language(&old) != language(&new) || changed_format {
                        r.set_highlighter(language(&new), cx);
                    }
                });
                self.refresh_code_tokens(false, cx);
                self.refresh_outline();
                self.refresh_blame(cx);
            }
        }
        self.close_dialog(w, cx);
        if self.settings.restore_reading {
            self.checkpoint(cx);
        } else {
            self.save_settings();
        }
        self.stop_automatic_refresh();
        self.read_snapshot(true, cx);
        self.start_index();
        self.status = tf!("已重命名为 {}", "Renamed to {}", new.display());
        cx.notify();
    }

    fn rename_on_disk(
        &self,
        root: &Path,
        old: &Path,
        text: &str,
    ) -> anyhow::Result<(PathBuf, navigation::SourceId)> {
        let name = text.trim();
        anyhow::ensure!(
            !matches!(name, "" | "." | "..")
                && !name.eq_ignore_ascii_case(".git")
                && !name.contains(['/', '\\'])
                && !text.chars().any(char::is_control),
            tr("请输入文件名，不能包含路径")
        );
        let new = old.with_file_name(name);
        anyhow::ensure!(
            !self.reading.tabs.paths().contains(&new) && !self.tools.drafts.contains_key(&new),
            tr("该名称已在其他标签中使用")
        );
        anyhow::ensure!(
            !self.snapshot.as_ref().is_some_and(|s| s
                .changes
                .iter()
                .any(|c| (c.path == old || c.path == new) && c.conflicted())),
            tr("请先解决此文件的 Git 冲突")
        );
        anyhow::ensure!(
            !self.source_dirty(old) || !media::supported(&new),
            tr("请先保存文本再更改为媒体文件扩展名")
        );
        let source = navigation::SourceId::project(root, &new)?;
        alula_code::rename_project_file(root, old, &new)?;
        Ok((new, source))
    }
}
