//! File chooser, explicit paths and platform drops share the same routing.
//! Markdown image insertion handles editor drops before this open-file fallback. Resolve file identities relative to
//! the actual worktree root before creating tabs.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

fn project_for(dir: &Path, active: Option<&Path>) -> PathBuf {
    dir.ancestors()
        .find(|p| p.join(".git").exists())
        .or_else(|| active.filter(|p| dir.starts_with(p)))
        .unwrap_or(dir)
        .to_owned()
}

fn resolve(paths: &[PathBuf], active: Option<&Path>) -> anyhow::Result<(PathBuf, Vec<PathBuf>)> {
    let mut files = Vec::new();
    let mut folder = None;
    for path in paths {
        let path = path.canonicalize().map_err(|e| {
            anyhow::anyhow!(tf!(
                "无法打开 {} · {e}",
                "Can’t open {} · {e}",
                path.display()
            ))
        })?;
        anyhow::ensure!(
            !path
                .components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".git")),
            tr("不能打开 Git 内部目录")
        );
        if path.is_dir() {
            anyhow::ensure!(
                folder.is_none(),
                tr("一次请选择一个项目，可同时选择项目内的多个文件")
            );
            folder = Some(path);
        } else {
            anyhow::ensure!(path.is_file(), tr("请选择文件或文件夹"));
            if !files.contains(&path) {
                files.push(path);
            }
        }
    }
    let root = if let Some(dir) = folder {
        project_for(&dir, None)
    } else {
        let dir = files
            .first()
            .and_then(|p| p.parent())
            .ok_or_else(|| anyhow::anyhow!(tr("请输入项目或文件路径")))?;
        project_for(dir, active)
    };
    anyhow::ensure!(
        files
            .iter()
            .all(|p| p.starts_with(&root) && project_for(p.parent().unwrap(), Some(&root)) == root),
        tr("请一次打开同一项目内的文件")
    );
    Ok((root, files))
}

impl Workspace {
    // GPUI's test platform has no existing-file dialog. Only substitute its
    // response, keeping the button, options and asynchronous handling in tests.
    pub(super) fn pick_paths(
        &mut self,
        options: PathPromptOptions,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = anyhow::Result<Option<Vec<PathBuf>>>> + use<> {
        #[cfg(not(test))]
        {
            let paths = cx.prompt_for_paths(options);
            async move { paths.await? }
        }
        #[cfg(test)]
        {
            let _ = cx;
            let picker = self.test_picker.take().expect("missing test path picker");
            std::future::ready(picker(options))
        }
    }

    pub(super) fn drop_tree_file(
        &mut self,
        file: &tabs::TreeFile,
        editor: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Code
            || self.repo_generation != file.0
            || !self.has_worktree_file(&file.1)
        {
            return;
        }
        if self.tools.saving || self.editing_conflict {
            self.warn_switch(tr("切换文件"), cx);
            return;
        }
        if editor
            && let Some(root) = &self.root
            && self.drop_images(&[root.join(&file.1)], w, cx)
        {
            return;
        }
        self.open_from_tree(file.1.clone(), true, cx);
    }

    pub(super) fn open_paths(&mut self, paths: &[PathBuf], w: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() || self.dialog != Dialog::None || self.tools.save_prompt {
            return;
        }
        self.show_local_project(w, cx);
        let (root, files) =
            match resolve(paths, self.root.as_deref().filter(|_| self.project_ready())) {
                Ok(selection) => selection,
                Err(e) => {
                    self.status = e.to_string();
                    cx.notify();
                    return;
                }
            };
        self.open_selection(root, files, w, cx);
    }

    fn open_selection(
        &mut self,
        root: PathBuf,
        files: Vec<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !files.is_empty() && self.root.as_ref() == Some(&root) && self.project_ready() {
            if self.busy || self.tools.saving || self.editing_conflict {
                self.warn_switch(tr("切换文件"), cx);
                return;
            }
            self.show_local_project(w, cx);
            self.close_overlay(w, cx);
            self.open_local_files(files, cx);
        } else {
            let before = self.repo_generation;
            self.request_open(root, w, cx);
            if self.repo_generation != before && !files.is_empty() {
                if self.project_ready() {
                    self.open_local_files(files, cx);
                } else {
                    self.pending_files = files;
                }
            }
        }
    }

    pub(super) fn open_local_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(root) = self.root.as_deref() else {
            return;
        };
        let paths: Vec<_> = files
            .iter()
            .filter_map(|file| file.strip_prefix(root).ok())
            .filter(|p| crate::tabs::local_path(p))
            .map(Path::to_owned)
            .collect();
        if paths.len() != files.len() {
            self.status = tr("文件不在当前项目内").into();
            return;
        }
        let Some((last, others)) = paths.split_last() else {
            return;
        };
        self.nav(Page::Code, cx);
        if self.page != Page::Code {
            return;
        }
        self.reading.bookmarks = false;
        self.terminal.maximized = false;
        for path in others {
            self.reading.tabs.open(path, TabOpen::Keep);
        }
        self.expanded.extend(
            last.ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned),
        );
        self.rebuild_tree(cx);
        self.open_from_tree(last.clone(), true, cx);
    }
}

fn local_url(url: &str) -> anyhow::Result<PathBuf> {
    reqwest::Url::parse(url)?
        .to_file_path()
        .map_err(|_| anyhow::anyhow!(tr("仅支持本地文件和文件夹")))
}

fn explicit_path(text: &str) -> anyhow::Result<PathBuf> {
    let text = text.trim();
    let path = if text.starts_with("file:") {
        local_url(text)?
    } else if let Ok(tail) = Path::new(text).strip_prefix("~") {
        std::env::home_dir()
            .ok_or_else(|| anyhow::anyhow!(tr("无法定位主目录")))?
            .join(tail)
    } else {
        PathBuf::from(text)
    };
    anyhow::ensure!(
        path.is_absolute() && path.exists(),
        tr("请输入存在的绝对路径或以 ~/ 开头的路径")
    );
    Ok(path)
}

pub(super) fn compact_path(path: &Path, columns: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    let path = std::env::home_dir()
        .and_then(|home| path.strip_prefix(home).ok())
        .map(|tail| Path::new("~").join(tail))
        .unwrap_or_else(|| path.to_owned());
    let full = path.to_string_lossy();
    if full.width() <= columns {
        return full.into_owned();
    }
    let prefix = if full.starts_with("~/") {
        "~/…/"
    } else {
        "/…/"
    };
    let mut suffix = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    for part in path.parent().into_iter().flat_map(|p| p.iter().rev()) {
        let part = part.to_string_lossy();
        if prefix.width() + part.width() + 1 + suffix.width() > columns {
            break;
        }
        suffix = format!("{part}/{suffix}");
    }
    format!("{prefix}{suffix}")
}

impl Workspace {
    pub fn with_external_opens(mut self, urls: Receiver<Vec<String>>) -> Self {
        self.external_opens = Some(urls);
        self
    }

    pub(super) fn poll_external_opens(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.ssh_modal_active(cx)
            || self.dialog != Dialog::None
            || self.tools.save_prompt
            || prompt::active(w, cx).is_some()
        {
            return;
        }
        let Some(urls) = self
            .external_opens
            .as_ref()
            .and_then(|queue| queue.try_recv().ok())
        else {
            return;
        };
        match urls
            .iter()
            .map(|s| local_url(s))
            .collect::<anyhow::Result<Vec<_>>>()
        {
            Ok(paths) => self.open_paths(&paths, w, cx),
            Err(err) => {
                self.status = err.to_string();
                cx.notify();
            }
        }
    }

    pub(super) fn show_path_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.dialog != Dialog::None || !matches!(self.overlay, Overlay::None | Overlay::Projects)
        {
            return;
        }
        if self.overlay == Overlay::Projects {
            self.close_overlay(w, cx);
        }
        self.tools.creation_error = None;
        self.show_dialog(Dialog::OpenPath, w, cx);
    }

    pub(super) fn submit_path(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            self.tools.creation_error = Some(if self.tools.saving {
                tr("文件正在保存，请稍后再打开").into()
            } else {
                tr("当前操作尚未完成，请稍后再打开").into()
            });
            cx.notify();
            return;
        }
        let selection = explicit_path(text)
            .and_then(|p| resolve(&[p], self.root.as_deref().filter(|_| self.project_ready())));
        match selection {
            Ok((root, files)) => {
                self.close_dialog(w, cx);
                self.open_selection(root, files, w, cx);
            }
            Err(e) => {
                self.tools.creation_error = Some(e.to_string());
                self.form.update(cx, |input, cx| input.focus(w, cx));
                cx.notify();
            }
        }
    }
}

#[::core::prelude::v1::test]
fn paths_roundtrip_without_losing_unicode_or_last_component() {
    let p = Path::new("/long/parent/tree/文件名 with #.go");
    assert_eq!(
        local_url(reqwest::Url::from_file_path(p).unwrap().as_str()).unwrap(),
        p
    );
    assert!(local_url("https://example.org/x").is_err());
    assert!(local_url("file://elsewhere/x").is_err());
    assert_eq!(compact_path(p, 20), "/…/文件名 with #.go");
    assert_eq!(
        compact_path(&std::env::home_dir().unwrap().join("folder"), 20),
        "~/folder"
    );
}
