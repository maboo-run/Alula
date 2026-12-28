use super::*;
use alula_platform::i18n::tr;
use gpui_component::popover::{Popover, PopoverState};

// Build one directory only when it is opened. Reuse the same inventory as the
// file tree, including its ignore rules, without reading the disk on the UI thread.
struct Folder {
    dir: PathBuf,
    entries: Vec<(bool, PathBuf)>,
}
impl Folder {
    fn new(dir: &Path, files: &[PathBuf], folders: &BTreeSet<PathBuf>) -> Self {
        let mut entries = BTreeSet::new();
        for (path, directory) in file_tree::paths(files, folders) {
            let Ok(tail) = path.strip_prefix(dir) else {
                continue;
            };
            let mut parts = tail.iter();
            if let Some(child) = parts.next() {
                entries.insert((!directory && parts.next().is_none(), child));
            }
        }
        let entries = dir
            .parent()
            .map(|p| (false, p.to_owned()))
            .into_iter()
            .chain(
                entries
                    .into_iter()
                    .map(|(file, name)| (file, dir.join(name))),
            )
            .collect();
        Self {
            dir: dir.to_owned(),
            entries,
        }
    }
}

impl Workspace {
    pub(super) fn breadcrumbs(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let path = self.selected.as_ref().unwrap();
        let mut bar = div()
            .flex()
            .flex_1()
            .items_center()
            .min_w_0()
            .overflow_hidden();
        if path.is_absolute() {
            let label = self
                .reading
                .sources
                .get(path)
                .map(|s| s.display())
                .unwrap_or_else(|| path.display().to_string());
            return bar.child(div().truncate().child(label)).into_any_element();
        }
        let root = self
            .root
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_default();
        let mut segments = std::iter::once(root)
            .chain(path.iter())
            .enumerate()
            .collect::<Vec<_>>();
        let last = segments.len() - 1;
        let budget = ((f32::from(window.viewport_size().width) - 470.) / 7.5).max(32.) as usize;
        let compact = segments
            .iter()
            .map(|(_, s)| s.to_string_lossy().chars().count() + 4)
            .sum::<usize>()
            > budget;
        if compact && last > 3 {
            segments.drain(1..last - 2);
        }
        let limit = if compact {
            (budget / segments.len()).saturating_sub(4).clamp(8, 38)
        } else {
            budget
        };
        for (i, name) in segments {
            if i > 0 {
                bar = bar.child("›");
            }
            let dir = path
                .iter()
                .take(i.min(last.saturating_sub(1)))
                .collect::<PathBuf>();
            let label = name.to_string_lossy().into_owned();
            let caption = if compact && last > 3 && i == last - 2 {
                "…".to_string()
            } else {
                tabs::filename(&label, limit)
            };
            let files = self.files.clone();
            let folders = self.tree_info.folders.clone();
            let current = path.clone();
            let view = cx.weak_entity();
            bar = bar.child(
                Popover::new(SharedString::from(format!(
                    "path-picker-{i}-{}",
                    current.display()
                )))
                .anchor(Corner::BottomLeft)
                .trigger(
                    Button::new(("path", i))
                        .ghost()
                        .xsmall()
                        .debug_selector(move || format!("crumb-{i}"))
                        .tooltip(if i == last {
                            path.display().to_string()
                        } else {
                            label
                        })
                        .label(caption),
                )
                .content(move |_, w, cx| {
                    let folder = w.use_keyed_state(
                        SharedString::from(format!(
                            "folder-{i}-{:p}-{:p}",
                            Arc::as_ptr(&files),
                            Arc::as_ptr(&folders)
                        )),
                        cx,
                        |_, _| Folder::new(&dir, &files, &folders),
                    );
                    folder_menu(
                        folder,
                        files.clone(),
                        folders.clone(),
                        current.clone(),
                        view.clone(),
                        cx,
                    )
                }),
            );
        }
        bar.into_any_element()
    }
}

fn folder_menu(
    folder: Entity<Folder>,
    files: Arc<Vec<PathBuf>>,
    folders: Arc<BTreeSet<PathBuf>>,
    current: PathBuf,
    view: WeakEntity<Workspace>,
    cx: &mut Context<PopoverState>,
) -> Div {
    let count = folder.read(cx).entries.len();
    let heading = folder.read(cx).dir.display().to_string();
    let picker = cx.entity();
    let list = uniform_list(
        SharedString::from(format!("entries-{heading}")),
        count,
        move |range, _, cx| {
            range
                .map(|index| {
                    let (file, path) = folder.read(cx).entries[index].clone();
                    let up = !file && index == 0 && !folder.read(cx).dir.as_os_str().is_empty();
                    let title = if up {
                        "..".into()
                    } else {
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    };
                    let picker = picker.clone();
                    let view = view.clone();
                    let files = files.clone();
                    let folders = folders.clone();
                    let folder = folder.clone();
                    div()
                        .id(("path-entry", index))
                        .debug_selector(move || format!("path-entry-{index}"))
                        .h(px(26.))
                        .w_full()
                        .flex()
                        .items_center()
                        .px_1()
                        .gap_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(current == path, |d| d.bg(cx.theme().primary.opacity(0.12)))
                        .hover(|d| d.bg(cx.theme().accent))
                        .child(if file {
                            tabs::badge(&path, cx)
                        } else {
                            gpui_component::Icon::new(IconName::Folder)
                                .small()
                                .into_any_element()
                        })
                        .child(div().flex_1().truncate().child(title))
                        .when(!file && !up, |d| d.child("›"))
                        .on_click(move |_, w, cx| {
                            if !file {
                                folder.update(cx, |f, cx| {
                                    *f = Folder::new(&path, &files, &folders);
                                    cx.notify()
                                });
                                return;
                            }
                            picker.update(cx, |p, cx| p.dismiss(w, cx));
                            let _ = view.update(cx, |s, cx| {
                                if s.page != Page::Code || !Arc::ptr_eq(&files, &s.files) {
                                    return;
                                }
                                s.open_from_tree(path.clone(), true, cx);
                            });
                        })
                })
                .collect()
        },
    )
    .h(px(26. * count.min(12) as f32))
    .w_full();
    div()
        .w(px(320.))
        .text_sm()
        .when(!heading.is_empty(), |d| {
            d.child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .mb_1()
                    .child(heading),
            )
        })
        .when(count == 0, |d| d.child(tr("没有可选文件")))
        .child(list)
}
