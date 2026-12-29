//! Checkboxes select whole paths locally. With no selection, the commit
//! covers the index. Hidden selections never fall back to committing the index.
use super::*;
use alula_core::Change;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::menu::ContextMenuExt;
use std::cell::RefCell;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Status {
    #[default]
    All,
    Conflict,
    Staged,
    Worktree,
    Untracked,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::All => tr("全部"),
            Self::Conflict => tr("冲突"),
            Self::Staged => tr("已暂存"),
            Self::Worktree => tr("未暂存"),
            Self::Untracked => tr("未跟踪"),
        }
    }

    fn matches(self, c: &Change, staged: bool) -> bool {
        c.in_scope(staged)
            && match self {
                Self::All => true,
                Self::Conflict => c.conflicted(),
                Self::Staged => staged,
                Self::Worktree => !staged && !c.conflicted() && !c.untracked(),
                Self::Untracked => c.untracked(),
            }
    }

    fn includes_scope(self, c: &Change, staged: bool, query: &str) -> bool {
        self.matches(c, staged)
            && (query.is_empty()
                || change_paths(c, staged)
                    .any(|p| p.to_string_lossy().to_lowercase().contains(query)))
    }

    fn includes(self, c: &Change, query: &str) -> bool {
        [false, true]
            .into_iter()
            .any(|staged| self.includes_scope(c, staged, query))
    }
}

fn change_paths(c: &Change, staged: bool) -> impl Iterator<Item = &PathBuf> {
    let rename = (if staged { c.index } else { c.worktree }) == 'R';
    std::iter::once(&c.path).chain(c.original_path.iter().filter(move |_| rename))
}

#[derive(Default)]
pub(super) struct Review {
    status: Status,
    collapsed: [bool; 2],
    rows: RefCell<Option<Arc<ChangeRows>>>,
    changed_folders: BTreeSet<PathBuf>,
    file_marks: std::collections::HashMap<PathBuf, (char, Option<usize>)>,
    pub query: SharedString,
    pub checked: BTreeSet<PathBuf>,
    selection_expired: bool,
    pub committing: Option<bool>,
    pub push_after_refresh: bool,
    pub verifying: bool,
}

pub(super) enum ChangeRow {
    Header { staged: bool, count: usize },
    File(usize),
}

#[derive(Clone, Copy)]
pub(super) struct ChangeEntry {
    change: usize,
    original: bool,
    pub staged: bool,
}

// Keep only indices into this project's snapshot. Partial changes have two
// review surfaces, and each side of a rename is independently searchable.
pub(super) struct ChangeRows {
    status: Status,
    collapsed: [bool; 2],
    staged_first: bool,
    filter: String,
    pub entries: Vec<ChangeEntry>,
    pub rows: Vec<ChangeRow>,
    pub visible: usize,
}

impl Review {
    fn rows(&self, changes: &[Change], staged_first: bool, filter: &str) -> Arc<ChangeRows> {
        let mut cache = self.rows.borrow_mut();
        if let Some(list) = cache.as_ref()
            && list.status == self.status
            && list.collapsed == self.collapsed
            && list.staged_first == staged_first
            && list.filter == filter
        {
            return list.clone();
        }
        let mut entries = Vec::with_capacity(changes.len());
        let mut rows = Vec::with_capacity(changes.len() + 2);
        let mut visible = vec![false; changes.len()];
        for staged in [staged_first, !staged_first] {
            let start = entries.len();
            let collapsed = self.collapsed[usize::from(staged)];
            for (change, c) in changes.iter().enumerate() {
                if !self.status.matches(c, staged) {
                    continue;
                }
                for (i, path) in change_paths(c, staged).enumerate() {
                    if !filter.is_empty() && !path.to_string_lossy().to_lowercase().contains(filter)
                    {
                        continue;
                    }
                    visible[change] |= !collapsed;
                    entries.push(ChangeEntry {
                        change,
                        original: i != 0,
                        staged,
                    });
                }
            }
            let count = entries.len() - start;
            if count > 0 {
                rows.push(ChangeRow::Header { staged, count });
                if !collapsed {
                    rows.extend((start..entries.len()).map(ChangeRow::File));
                }
            }
        }
        let list = Arc::new(ChangeRows {
            status: self.status,
            collapsed: self.collapsed,
            staged_first,
            filter: filter.to_owned(),
            entries,
            rows,
            visible: visible.into_iter().filter(|&v| v).count(),
        });
        *cache = Some(list.clone());
        list
    }

    pub fn folder_changed(&self, dir: &Path) -> bool {
        self.changed_folders.contains(dir)
    }

    pub fn file_mark(&self, path: &Path) -> Option<char> {
        self.file_marks.get(path).map(|&(mark, _)| mark)
    }

    // Restore the draft and its scope together. Writes stay disabled until
    // we have checked the selected paths against the new snapshot.
    pub fn park(&mut self) -> Self {
        Self {
            status: self.status,
            query: std::mem::take(&mut self.query),
            checked: std::mem::take(&mut self.checked),
            selection_expired: self.selection_expired,
            collapsed: self.collapsed,
            changed_folders: std::mem::take(&mut self.changed_folders),
            file_marks: std::mem::take(&mut self.file_marks),
            verifying: true,
            ..Default::default()
        }
    }

    pub fn refresh(&mut self, old: Option<&Snapshot>, new: &Snapshot, new_tip: bool) {
        *self.rows.get_mut() = None;
        let restoring = std::mem::take(&mut self.verifying);
        self.changed_folders.clear();
        self.file_marks.clear();
        for (index, file) in new.changes.iter().enumerate() {
            // A staged addition remains new even after further edits.
            let mark = if file.conflicted() {
                '!'
            } else if file.worktree == 'D' {
                'D'
            } else if matches!(file.index, 'A' | 'C' | 'R') || file.worktree == ' ' {
                file.index
            } else {
                file.worktree
            };
            // A deletion in the index and an untracked file may share a path.
            // Keep the mark but fall back to matching all records in that case.
            self.file_marks
                .entry(file.path.clone())
                .and_modify(|slot| *slot = (mark, None))
                .or_insert((mark, Some(index)));
            for path in std::iter::once(&file.path).chain(&file.original_path) {
                for dir in path
                    .ancestors()
                    .skip(1)
                    .take_while(|p| !p.as_os_str().is_empty())
                {
                    if !self.changed_folders.insert(dir.to_owned()) {
                        break;
                    }
                }
            }
        }
        if self.checked.is_empty() {
            return;
        }
        // Staging a file in the active tab keeps it selected. Losing a selection
        // during refresh must not redirect an existing draft to the entire index.
        if new_tip
            || (restoring && old.is_none_or(|prev| !new.same_selected_changes(prev, &self.checked)))
        {
            self.checked.clear();
        } else if !restoring {
            let present: BTreeSet<_> = new.changes.iter().map(|c| &c.path).collect();
            self.checked.retain(|path| present.contains(path));
        }
        self.selection_expired = self.checked.is_empty();
    }

    pub fn clear_selection(&mut self) {
        self.checked.clear();
        self.selection_expired = false;
    }

    fn includes_row(&self, change: &Change, staged: bool, filter: &str) -> bool {
        !self.collapsed[usize::from(staged)] && self.status.includes_scope(change, staged, filter)
    }

    fn check(&mut self, path: &Path, value: bool) {
        self.selection_expired = false;
        if value {
            self.checked.insert(path.to_owned());
        } else {
            self.checked.remove(path);
        }
    }
}

impl Workspace {
    pub(super) fn filtering_status(&self) -> bool {
        self.page == Page::Changes && self.sidebar_review.status != Status::All
    }

    pub(super) fn clear_status_filter(&mut self) {
        self.sidebar_review.status = Status::All;
        self.review_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(super) fn status_filter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let current = self.sidebar_review.status;
        Button::new("status-filter")
            .debug_selector(|| "status-filter".into())
            .small()
            .compact()
            .ghost()
            .w(px(76.))
            .label(if current == Status::All {
                tr("筛选")
            } else {
                current.label()
            })
            .dropdown_caret(true)
            .when(current != Status::All, |b| b.text_color(cx.theme().primary))
            .tooltip(tr("按 Git 状态筛选文件"))
            .dropdown_menu_with_anchor(gpui::Corner::TopRight, move |mut menu, _, cx| {
                let Some(workspace) = view.upgrade() else {
                    return menu;
                };
                let s = workspace.read(cx);
                let query = s.path_filter(&s.changes_filter.read(cx).value());
                for status in [
                    Status::All,
                    Status::Conflict,
                    Status::Staged,
                    Status::Worktree,
                    Status::Untracked,
                ] {
                    let n = s
                        .snapshot
                        .iter()
                        .flat_map(|s| &s.changes)
                        .filter(|c| status.includes(c, &query))
                        .count();
                    let target = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{}  ·  {n}", status.label()))
                            .checked(status == s.sidebar_review.status)
                            .on_click(move |_, _, cx| {
                                let _ = target.update(cx, |s, cx| {
                                    if s.sidebar_review.status != status {
                                        s.sidebar_review.status = status;
                                        s.review_scroll.scroll_to_item(0, ScrollStrategy::Top);
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            })
    }

    // The diff toolbar, conflict state and file actions all query the same
    // file on every scroll. Reuse the path index built for the project tree.
    pub(super) fn selected_changes(&self) -> impl Iterator<Item = &Change> {
        let changes = self
            .snapshot
            .as_ref()
            .map_or(&[][..], |s| s.changes.as_slice());
        let selected = self.selected.as_ref();
        let indexed = selected
            .and_then(|path| self.sidebar_review.file_marks.get(path))
            .and_then(|&(_, index)| index)
            .and_then(|i| changes.get(i))
            .filter(|change| Some(&change.path) == selected);
        let candidates = if selected.is_none() {
            &[][..]
        } else {
            indexed.map_or(changes, std::slice::from_ref)
        };
        candidates
            .iter()
            .filter(move |change| Some(&change.path) == selected)
    }

    pub(super) fn change_rows(&self, filter: &str) -> Arc<ChangeRows> {
        let changes = self
            .snapshot
            .as_ref()
            .map_or(&[][..], |s| s.changes.as_slice());
        self.sidebar_review
            .rows(changes, self.settings.git_staged_first, filter)
    }

    pub(super) fn change_header(
        &self,
        staged: bool,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = if staged {
            "group-staged"
        } else {
            "group-working"
        };
        let name = if staged {
            tr("已暂存")
        } else {
            tr("未暂存")
        };
        let index = usize::from(staged);
        let collapsed = self.sidebar_review.collapsed[index];
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .h(px(42.))
            .px_2()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(|d| d.bg(cx.theme().accent))
            .child(
                gpui_component::Icon::new(if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                })
                .small(),
            )
            .child(format!("{name} ({count})"))
            .on_click(cx.listener(move |s, _, _, cx| {
                let flag = &mut s.sidebar_review.collapsed[index];
                *flag = !*flag;
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn change_row(
        &self,
        i: usize,
        entry: ChangeEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(snap) = &self.snapshot else {
            return div().into_any_element();
        };
        let Some(c) = snap.changes.get(entry.change) else {
            return div().into_any_element();
        };
        let staged = entry.staged;
        let path = if entry.original {
            c.original_path.as_ref().unwrap_or(&c.path)
        } else {
            &c.path
        }
        .clone();
        let partial = c.in_scope(true) && c.in_scope(false);
        let active = self.selected.as_ref() == Some(&path) && staged == self.staged;
        let conflict = c.conflicted();
        let checked = self.sidebar_review.checked.contains(&c.path);
        let mark = if conflict {
            if self.saved_resolution(&path).is_some() {
                'S'
            } else {
                'U'
            }
        } else if c.untracked() {
            '?'
        } else if staged {
            c.index
        } else {
            c.worktree
        };
        let stats = snap
            .review
            .lines(&path, staged)
            .filter(|_| !conflict && self.settings.git_line_counts);
        let green = rgb(0x26a478);
        let red = rgb(0xdd5851);
        let scope = if staged {
            tr("暂存区")
        } else {
            tr("工作区")
        };

        let rollback = !staged && c.can_rollback();
        let change = c.clone();
        let ready = self.can_toggle_change(c, staged) || (partial && c.original_path.is_none());
        let action = if conflict {
            tr("暂存合并结果")
        } else if staged {
            tr("取消整个文件的暂存")
        } else {
            tr("暂存整个文件")
        };
        let disabled =
            self.busy || self.editing_conflict || self.has_any_edits(cx) || self.review_readonly();
        let view = cx.weak_entity();
        let hint = if checked {
            tr("取消勾选文件")
        } else {
            tr("勾选文件，不改变暂存区")
        };
        let file = c.path.clone();
        let display = path.display().to_string();
        let quick_change = change.clone();
        let (badge, kind, color) = match mark {
            'U' => (tr("冲突"), tr("冲突"), red),
            'S' => (tr("待暂存"), tr("合并结果待暂存"), rgb(0xc48a35)),
            'D' => ("D", tr("已删除"), red),
            '?' => ("?", tr("未跟踪"), green),
            'A' => ("A", tr("新增"), green),
            'R' => ("R", tr("重命名"), green),
            'C' => ("C", tr("已复制"), green),
            _ => ("M", tr("修改"), rgb(0xc48a35)),
        };
        let title = format!("{scope} · {kind} · {display}");
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.display().to_string());
        let path_style = (&self.settings).into();
        let root = self.root.clone().unwrap_or_default();
        let menu_path = path.clone();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        div()
            .w_full()
            .h(px(42.))
            .pb(px(3.))
            .child(
                div()
                    .id(("change", i))
                    .debug_selector(|| format!("change-bg-{i}"))
                    .w_full()
                    .h(px(39.))
                    .relative()
                    .children(file_tree::tint(&path, "changes", i, cx))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .text_xs()
                    .when(active, |d| d.bg(cx.theme().primary.opacity(0.12)))
                    .when(!active, |d| {
                        d.bg(if checked {
                            cx.theme().primary.opacity(0.06)
                        } else {
                            cx.theme().muted.opacity(0.48)
                        })
                        .hover(|d| d.bg(cx.theme().accent))
                    })
                    .child(
                        div()
                            .id(("file-check", i))
                            .flex_shrink_0()
                            .child(
                                Checkbox::new(("check-file", i))
                                    .debug_selector(|| format!("check-file-{i}"))
                                    .small()
                                    .checked(checked)
                                    .disabled(self.sidebar_review.committing.is_some())
                                    .on_click(cx.listener(move |s, value: &bool, _, cx| {
                                        cx.stop_propagation();
                                        s.sidebar_review.check(&file, *value);
                                        cx.notify();
                                    })),
                            )
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                            }),
                    )
                    .child(
                        div()
                            .id(("read-change", i))
                            .debug_selector(|| format!("read-change-{i}"))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .h_full()
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .min_w_0()
                                    .child(
                                        file_tree::label(name)
                                            .debug_selector(|| format!("change-name-{i}"))
                                            .text_sm(),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(move || format!("change-{mark}-{i}"))
                                            .flex_shrink_0()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(color)
                                            .child(badge),
                                    ),
                            )
                            .when(directory.is_some() || partial || stats.is_some(), |row| {
                                row.child(
                                    div()
                                        .flex()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1()
                                        .text_color(cx.theme().muted_foreground)
                                        .when(partial, |d| {
                                            d.child(div().flex_shrink_0().child(tr("部分暂存")))
                                        })
                                        .child(
                                            file_tree::label(directory.unwrap_or_default())
                                                .flex_1(),
                                        )
                                        .when_some(stats, |d, (plus, minus)| {
                                            d.child(
                                                div().text_color(green).child(format!("+{plus}")),
                                            )
                                            .child(div().text_color(red).child(format!("−{minus}")))
                                        }),
                                )
                            })
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if !s.unsaved_edits(cx) {
                                    s.activate_review_file(path.clone(), staged, cx);
                                }
                            })),
                    )
                    .when(ready, |d| {
                        d.child(
                            Button::new(("toggle-file", i))
                                .debug_selector(move || format!("toggle-file-{i}"))
                                .ghost()
                                .xsmall()
                                .icon(if staged {
                                    IconName::Minus
                                } else {
                                    IconName::Plus
                                })
                                .tooltip(if disabled {
                                    tr("请等待操作完成、处理草稿并退出只读预览")
                                } else {
                                    action
                                })
                                .disabled(disabled)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    s.toggle_change(quick_change.clone(), staged, cx);
                                })),
                        )
                    })
                    .context_menu(move |m, _, _| {
                        let m = if ready {
                            let project = root.clone();
                            let view = view.clone();
                            let change = change.clone();
                            m.item(PopupMenuItem::new(action).disabled(disabled).on_click(
                                move |_, _, cx| {
                                    let _ = view.update(cx, |s, cx| {
                                        if s.root.as_ref() == Some(&project)
                                            && s.page == Page::Changes
                                        {
                                            s.toggle_change(change.clone(), staged, cx);
                                        }
                                    });
                                },
                            ))
                        } else {
                            m
                        };
                        let m = if rollback {
                            let target = menu_path.clone();
                            let view = view.clone();
                            let project = root.clone();
                            m.item(
                                PopupMenuItem::new(tr("回滚文件的未暂存修改…"))
                                    .disabled(disabled)
                                    .on_click(move |_, w, cx| {
                                        let _ = view.update(cx, |s, cx| {
                                            if s.root.as_ref() == Some(&project) {
                                                s.rollback_files(vec![target.clone()], w, cx);
                                            }
                                        });
                                    }),
                            )
                        } else {
                            m
                        };
                        let m = if ready || rollback { m.separator() } else { m };
                        source_tools::file_menu(m, &root, &menu_path, path_style, view.clone())
                    }),
            )
            .into_any_element()
    }

    pub(super) fn visible_changes<'a>(&'a self, cx: &App) -> Vec<&'a alula_core::Change> {
        let filter = self.path_filter(&self.changes_filter.read(cx).value());
        self.snapshot
            .iter()
            .flat_map(|snap| &snap.changes)
            .filter(|c| {
                [false, true]
                    .into_iter()
                    .any(|staged| self.sidebar_review.includes_row(c, staged, &filter))
            })
            .collect()
    }

    fn checked_files<'a>(&'a self, cx: &App) -> Vec<&'a alula_core::Change> {
        self.visible_changes(cx)
            .into_iter()
            .filter(|c| self.sidebar_review.checked.contains(&c.path))
            .collect()
    }

    fn can_toggle_change(&self, c: &Change, staged: bool) -> bool {
        c.whole_file(staged)
            || (!staged && c.conflicted() && self.saved_resolution(&c.path).is_some())
    }

    pub(super) fn stage_checked(&mut self, staged: bool, cx: &mut Context<Self>) {
        if self.page != Page::Changes {
            return;
        }
        let files = self
            .checked_files(cx)
            .into_iter()
            .filter(|c| self.can_toggle_change(c, staged))
            .cloned()
            .collect();
        self.toggle_changes(files, staged, cx);
    }

    pub(super) fn stage_current_resolution(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.snapshot.as_ref().and_then(|snap| {
            snap.changes
                .iter()
                .find(|c| Some(&c.path) == self.selected.as_ref() && c.conflicted())
        }) {
            self.toggle_changes(vec![c.clone()], false, cx);
        }
    }

    // Only an explicit single-file action may replace an existing partial selection.
    fn toggle_change(&mut self, change: Change, staged: bool, cx: &mut Context<Self>) {
        if change.in_scope(true) && change.in_scope(false) {
            self.set_file_staged(change, !staged, cx);
        } else {
            self.toggle_changes(vec![change], staged, cx);
        }
    }

    fn toggle_changes(&mut self, files: Vec<Change>, staged: bool, cx: &mut Context<Self>) {
        if files.is_empty() || self.review_readonly() || self.editing_conflict {
            return;
        }
        let resolutions = files
            .iter()
            .filter(|c| c.conflicted())
            .filter_map(|c| {
                let draft = self.saved_resolution(&c.path)?;
                Some((
                    c.path.clone(),
                    (draft.versions.clone(), draft.session.output()),
                ))
            })
            .collect();
        self.operation(
            if staged {
                tr("取消暂存")
            } else {
                tr("暂存")
            },
            move |r| r.toggle_reviewed_files(&files, staged, &resolutions),
            cx,
        );
    }

    pub(super) fn file_actions(&self, total: usize, cx: &mut Context<Self>) -> AnyElement {
        let selected = if self.sidebar_review.checked.is_empty() {
            Vec::new()
        } else {
            self.checked_files(cx)
        };
        let n = selected.len();
        let all = total > 0 && total == n;
        let blocked =
            self.busy || self.editing_conflict || self.has_any_edits(cx) || self.review_readonly();
        let stage = selected
            .iter()
            .filter(|c| self.can_toggle_change(c, false))
            .count();
        let filter = self.path_filter(&self.changes_filter.read(cx).value());
        let rollback: Vec<_> = selected
            .iter()
            .filter(|c| self.sidebar_review.includes_row(c, false, &filter) && c.can_rollback())
            .map(|c| c.path.clone())
            .collect();
        let hint = if self.busy {
            tr("请等待当前操作完成")
        } else if self.editing_conflict || self.has_any_edits(cx) {
            tr("请先处理文件草稿")
        } else if self.sidebar_review.verifying {
            tr("请等待工作区状态核对完成")
        } else if self.review_readonly() {
            tr("请关闭只读预览或忽略空白")
        } else {
            tr("请先勾选文件")
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_1()
            .text_xs()
            .child(
                div()
                    .id("select-files")
                    .relative()
                    .flex_shrink_0()
                    .child(
                        Checkbox::new("check-all-files")
                            .debug_selector(|| "check-all-files".into())
                            .small()
                            .checked(all)
                            .disabled(total == 0 || self.sidebar_review.committing.is_some())
                            .on_click(cx.listener(move |s, value: &bool, _, cx| {
                                cx.stop_propagation();
                                let paths: Vec<_> = s
                                    .visible_changes(cx)
                                    .iter()
                                    .map(|c| c.path.clone())
                                    .collect();
                                for path in paths {
                                    s.sidebar_review.check(&path, *value);
                                }
                                cx.notify();
                            })),
                    )
                    .when(n > 0 && !all, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(div().w(px(8.)).h(px(2.)).bg(cx.theme().primary)),
                        )
                    })
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(if total == 0 {
                            tr("当前没有可勾选的文件")
                        } else if all {
                            tr("取消勾选列表中的文件")
                        } else {
                            tr("全选列表中的文件，不执行 Git 操作")
                        })
                        .build(w, cx)
                    }),
            )
            .child(
                div()
                    .id("selection-count")
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().foreground)
                    .child(tf!("已选 {n}/{total}", "{n}/{total} selected"))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tf!(
                            "当前列表已勾选 {n} 个文件，共 {total} 个",
                            "Checked files: {n} of {total}"
                        ))
                        .build(w, cx)
                    }),
            )
            .child(div().flex_1())
            .child(
                Button::new("stage-checked")
                    .debug_selector(|| "stage-checked".into())
                    .xsmall()
                    .ghost()
                    .icon(IconName::Plus)
                    .tooltip(if blocked || n == 0 {
                        hint.into()
                    } else if stage == 0 {
                        tr("所选文件没有可整文件暂存的修改").into()
                    } else {
                        tf!("暂存 {stage} 个文件", "Stage Files ({stage})")
                    })
                    .disabled(blocked || stage == 0)
                    .on_click(cx.listener(|s, _, _, cx| s.stage_checked(false, cx))),
            )
            .child(
                Button::new("rollback-checked")
                    .debug_selector(|| "rollback-checked".into())
                    .xsmall()
                    .ghost()
                    .icon(IconName::Undo2)
                    .tooltip(if blocked || n == 0 {
                        hint.into()
                    } else if rollback.is_empty() {
                        tr("所选文件没有可回滚的已跟踪修改").into()
                    } else {
                        tf!(
                            "回滚勾选的 {} 个文件的未暂存修改…",
                            "Discard Unstaged Changes in Checked Files ({})…",
                            rollback.len()
                        )
                    })
                    .disabled(blocked || rollback.is_empty())
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.rollback_files(rollback.clone(), w, cx)),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn open_commit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Changes {
            self.show_dialog(Dialog::Commit, w, cx);
            return;
        }
        self.reading_expanded = false;
        if self.settings.sidebar_collapsed {
            self.toggle_sidebar(cx);
        }
        if self.history_visible() && self.compact_git() {
            self.open_drawer(false, false, cx);
        }
        if self.settings.stash_open && self.compact_git() {
            self.settings.stash_open = false;
            self.save_settings();
        }
        self.composer.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    fn commit_files<'a>(&'a self, cx: &App) -> Vec<&'a Change> {
        if !self.sidebar_review.checked.is_empty() {
            self.checked_files(cx)
        } else {
            self.snapshot
                .iter()
                .flat_map(|s| &s.changes)
                .filter(|c| c.in_scope(true))
                .collect()
        }
    }

    fn commit_reason(&self, selected: &[&alula_core::Change], cx: &App) -> &'static str {
        if self.busy {
            tr("请等待当前操作完成")
        } else if self.editing_conflict || self.has_any_edits(cx) {
            tr("请先处理文件草稿")
        } else if self.sidebar_review.verifying {
            tr("请等待工作区状态核对完成")
        } else if self.review_readonly() {
            tr("请关闭只读预览或忽略空白")
        } else if self
            .snapshot
            .as_ref()
            .is_none_or(|s| s.changes.iter().any(|c| c.conflicted()))
        {
            tr("请先解决冲突并暂存合并结果")
        } else if self.sidebar_review.selection_expired {
            tr("勾选已失效，请重新勾选")
        } else if selected.is_empty() {
            if !self.sidebar_review.checked.is_empty() {
                tr("勾选项已隐藏，请展开分组或调整筛选")
            } else {
                tr("请勾选文件或暂存变更")
            }
        } else if self.sidebar_review.checked.is_empty()
            && self
                .snapshot
                .as_ref()
                .and_then(|s| s.review.index())
                .is_none_or(<[u8]>::is_empty)
        {
            tr("暂存区信息不可用，请刷新后重试")
        } else if !self.sidebar_review.checked.is_empty()
            && selected
                .iter()
                .any(|c| !c.whole_file(false) && !c.whole_file(true))
        {
            tr("部分暂存或重命名文件请清空勾选，核对暂存区后提交")
        } else if self.composer.read(cx).value().trim().is_empty() {
            tr("请填写提交说明")
        } else {
            ""
        }
    }

    fn commit_draft(&mut self, push: bool, cx: &mut Context<Self>) {
        let selected = self.commit_files(cx);
        if !self.commit_reason(&selected, cx).is_empty() {
            return;
        }
        let message = self.composer.read(cx).value().to_string();
        if !self.sidebar_review.checked.is_empty() {
            let Some(snap) = self.snapshot.clone() else {
                return;
            };
            let paths = selected.into_iter().map(|c| c.path.clone()).collect();
            self.sidebar_review.committing = Some(push);
            self.operation(
                tr("提交所选文件"),
                move |r| r.commit_selected(&message, &snap, &paths),
                cx,
            )
        } else {
            self.commit_index(message, Some(push), cx);
        }
    }

    pub(super) fn commit_index(
        &mut self,
        message: String,
        sidebar: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = &self.snapshot else { return };
        let Some(index) = snap.review.index().filter(|bytes| !bytes.is_empty()) else {
            self.status = tr("暂存区信息不可用，请刷新后重试").into();
            cx.notify();
            return;
        };
        let branch = snap.branch.clone();
        let expected = index.to_vec();
        self.sidebar_review.committing = sidebar;
        self.run_operation(
            tr("提交暂存区"),
            if sidebar.is_some() {
                OperationKind::Standard
            } else {
                OperationKind::CommitDialog(Dialog::Commit)
            },
            move |r| r.commit_reviewed(&message, &expected, &branch),
            cx,
        );
    }

    pub(super) fn commit_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.commit_files(cx);
        let n = selected.len();
        let reason = self.commit_reason(&selected, cx);
        let disabled = !reason.is_empty();
        let expired = self.sidebar_review.selection_expired;
        let has_checks = !self.sidebar_review.checked.is_empty();
        let summary = if disabled && reason != tr("请填写提交说明") {
            reason.to_owned()
        } else if has_checks {
            tf!("本次提交所选的 {n} 个文件", "Selected files to commit: {n}")
        } else {
            tf!("本次提交已暂存的 {n} 个文件", "Staged files to commit: {n}")
        };
        let hidden = if has_checks {
            self.sidebar_review.checked.len().saturating_sub(n)
        } else {
            let query = self.path_filter(&self.changes_filter.read(cx).value());
            selected
                .iter()
                .filter(|c| !self.sidebar_review.includes_row(c, true, &query))
                .count()
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .px_1()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .when(expired || (has_checks && hidden > 0), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .child(if expired {
                                    tr("请重新勾选文件").to_owned()
                                } else {
                                    tf!("已隐藏 {hidden} 个勾选项", "Hidden selections: {hidden}")
                                }),
                        )
                        .child(
                            Button::new("clear-checked")
                                .debug_selector(|| "clear-checked".into())
                                .ghost()
                                .xsmall()
                                .label(if expired {
                                    tr("使用暂存区")
                                } else {
                                    tr("清空勾选")
                                })
                                .tooltip(if expired {
                                    tr("改为提交整个暂存区，请先核对范围")
                                } else {
                                    tr("清空所有勾选，保留暂存区")
                                })
                                .disabled(self.sidebar_review.committing.is_some())
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.sidebar_review.clear_selection();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(!expired && !has_checks && hidden > 0, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("hidden-staged-{hidden}"))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tf!("包含隐藏的 {hidden} 个已暂存文件", "Includes hidden staged files ({hidden})")),
                )
            })
            .when(!expired, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(summary),
                )
            })
            .child(
                div().debug_selector(|| "commit-message".into()).child(
                    Input::new(&self.composer)
                        .small()
                        .h(px(54.))
                        .disabled(self.sidebar_review.committing.is_some()),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .gap_1()
                    .child(
                        Button::new("sidebar-commit")
                            .debug_selector(|| "sidebar-commit".into())
                            .primary()
                            .small()
                            .flex_1()
                            .min_w_0()
                            .label(tr("提交"))
                            .tooltip(if disabled {
                                reason.to_owned()
                            } else if has_checks {
                                tf!("只提交当前列表勾选的 {n} 个文件，保留其他暂存内容", "Commit only checked files ({n}), keeping other staged changes")
                            } else {
                                tf!("提交全部 {n} 个已暂存文件，包含隐藏的文件，保留未暂存修改", "Commit all staged files ({n}), including hidden files. Keep unstaged changes")
                            })
                            .disabled(disabled)
                            .on_click(cx.listener(|s, _, _, cx| s.commit_draft(false, cx))),
                    )
                    .child(
                        Button::new("commit-review-push")
                            .debug_selector(|| "commit-review-push".into())
                            .outline()
                            .small()
                            .flex_1()
                            .min_w_0()
                            .label(tr("提交并推送"))
                            .tooltip(if disabled {
                                reason
                            } else if has_checks {
                                tr("提交所选文件并打开推送预览")
                            } else {
                                tr("提交整个暂存区并打开推送预览")
                            })
                            .disabled(disabled)
                            .on_click(cx.listener(|s, _, _, cx| s.commit_draft(true, cx))),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn can_rollback_selected(&self) -> bool {
        self.page == Page::Changes
            && !self.staged
            && self.content_loaded
            && !self.review_readonly()
            && self.selected_changes().any(Change::can_rollback)
    }

    pub(super) fn rollback_files(
        &mut self,
        paths: Vec<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty()
            || self.busy
            || self.has_any_edits(cx)
            || self.review_readonly()
            || self.page != Page::Changes
        {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let key = self.session.key();
        let generation = self.repo_generation;
        let git = self.git_path();
        let visible = self
            .selected
            .as_ref()
            .filter(|p| self.can_rollback_selected() && paths.contains(p))
            .map(|p| (p.clone(), self.raw_patch.clone(), self.content.clone()));
        let title = tf!(
            "回滚 {} 个文件的未暂存修改？",
            "Discard unstaged changes in selected files ({})?",
            paths.len()
        );
        let mut body = paths
            .iter()
            .take(10)
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        if paths.len() > 10 {
            body.push_str(&tf!(
                "\n另有 {} 个文件",
                "\nAdditional files: {}",
                paths.len() - 10
            ));
        }
        body.push_str(tr(
            "\n\n将从暂存区恢复这些文件，保留已暂存的改动。未暂存修改将永久丢失。",
        ));
        let review = cx.background_executor().spawn(async move {
            let repo = Repository::open_with_git(root, git)?;
            let review = repo.review_rollback(&paths)?;
            if let Some((path, patch, content)) = visible {
                let diff = repo.diff(&DiffTarget::Working, &path)?;
                anyhow::ensure!(
                    diff.patch == patch
                        && diff.new.as_deref().unwrap_or_default() == content.as_bytes(),
                    tr("文件已改变，请重新检查差异")
                );
            }
            Ok::<_, anyhow::Error>(review)
        });
        cx.spawn_in(w, async move |weak, cx| {
            let result = review.await;
            let current = |s: &Self| {
                s.repo_generation == generation
                    && s.page == Page::Changes
                    && s.session.accepts(&key)
                    && !s.busy
                    && !s.review_readonly()
            };
            let Ok(Some((review, answer))) = weak.update_in(cx, |s, w, cx| {
                if !current(s) || s.has_any_edits(cx) {
                    return None;
                }
                match result {
                    Ok(review) => Some((
                        review,
                        prompt::ask(
                            w,
                            PromptLevel::Critical,
                            &title,
                            Some(&body),
                            &[tr("取消"), tr("回滚文件")],
                            cx,
                        ),
                    )),
                    Err(e) => {
                        s.status = e.to_string();
                        cx.notify();
                        None
                    }
                }
            }) else {
                return;
            };
            if answer.await == Ok(1) {
                let _ = weak.update(cx, |s, cx| {
                    if current(s) {
                        s.operation(
                            tr("回滚文件"),
                            move |repo| repo.rollback_reviewed(review),
                            cx,
                        )
                    }
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Change, Review, Snapshot, Status};

    #[test]
    fn git_sidebar_rows_cache_indices_until_the_view_or_snapshot_changes() {
        let mut review = Review::default();
        let mut snap = Snapshot {
            branch: "main".into(),
            changes: vec![
                Change {
                    path: "new-name.txt".into(),
                    original_path: Some("Old-Name.txt".into()),
                    index: 'R',
                    worktree: 'M',
                },
                Change {
                    path: "other.txt".into(),
                    original_path: None,
                    index: ' ',
                    worktree: 'M',
                },
            ],
            refs: vec![],
            stashes: vec![],
            review: Default::default(),
        };
        let first = review.rows(&snap.changes, true, "");
        assert_eq!(
            (first.entries.len(), first.rows.len(), first.visible),
            (4, 6, 2)
        );
        assert!(first.entries[0].staged && first.entries[1].original);
        assert!(Arc::ptr_eq(&first, &review.rows(&snap.changes, true, "")));
        assert!(!review.rows(&snap.changes, false, "").entries[0].staged);
        let old = review.rows(&snap.changes, false, "old-name");
        assert_eq!(old.entries.len(), 1);
        assert!(old.entries[0].original && old.entries[0].change == 0);
        review.collapsed[1] = true;
        let closed = review.rows(&snap.changes, false, "old-name");
        assert_eq!((closed.rows.len(), closed.visible), (1, 0));
        review.status = Status::Worktree;
        assert!(
            review
                .rows(&snap.changes, false, "old-name")
                .rows
                .is_empty()
        );
        snap.changes[1].path = "old-name.txt".into();
        review.refresh(None, &snap, false);
        let refreshed = review.rows(&snap.changes, false, "old-name");
        assert_eq!(refreshed.entries[0].change, 1);
        let parked = review.park();
        assert!(!Arc::ptr_eq(
            &refreshed,
            &parked.rows(&snap.changes, false, "old-name")
        ));
    }
}
