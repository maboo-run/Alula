use super::*;
use alula_platform::Bookmark;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::menu::PopupMenu;
use std::ops::Range;

// Only inactive documents live here. Keep the baseline from the moment
// editing began, even if Git or another editor subsequently changes the file.
#[derive(Clone)]
pub(super) struct Draft {
    pub original: String,
    pub text: String,
    pub cursor: usize,
    pub rendered: Option<media::Rendered>,
}

#[derive(Default)]
pub(super) struct Tools {
    pub creation_dir: PathBuf,
    pub rename_path: PathBuf,
    pub creation_error: Option<String>,
    pub image_prompt: Option<live_markdown::ImagePrompt>,
    pub controls: live_markdown::Controls,
    pub tables: live_markdown::Tables,
    pub block_folds: live_markdown::Folds,
    pub live: Option<Arc<live_markdown::Document>>,
    pub split: Option<markdown_split::Split>,
    pub statistics: Option<markdown_stats::Statistics>,
    pub live_task: Option<Task<()>>,
    pub live_parse_gate: Arc<tokio::sync::Mutex<()>>,
    pub menu: Option<SourceMenu>,
    pub review: Option<source_review::Review>,
    pub editing: bool,
    pub modified: bool,
    pub disk: disk::Watch,
    pub saving: bool,
    pub last_edit: Option<Instant>,
    pub save_prompt: bool,
    pub restoring_draft: bool,
    pub drafts: std::collections::HashMap<PathBuf, Draft>,
    pub note: Option<Bookmark>,
    pub blame_row: u32,
    pub blame_seq: u64,
    pub blame_cancel: CancellationToken,
    pub blame_enabled: bool,
}

#[derive(Clone, Copy)]
pub(super) enum MenuTarget {
    Source(navigation::Position),
    Text(usize),
    LineCommit(usize),
    Diff {
        left: bool,
        number: usize,
        byte: Option<usize>,
    },
    MergeAuthor {
        col: usize,
        row: Option<usize>,
    },
    Merge {
        col: usize,
        offset: usize,
    },
}

pub(super) struct SourceMenu {
    at: Point<Pixels>,
    popup: Entity<PopupMenu>,
    _dismiss: Subscription,
}

impl SourceMenu {
    pub fn layer(&self) -> AnyElement {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                anchored()
                    .position(self.at)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .debug_selector(|| "line-menu".into())
                            .child(self.popup.clone()),
                    ),
            )
            .into_any_element()
    }
}

fn line_range(text: &str, selection: Range<usize>) -> Range<usize> {
    let start = text.floor_char_boundary(selection.start.min(text.len()));
    let end = text
        .floor_char_boundary(selection.end.min(text.len()))
        .max(start);
    let first = text[..start].bytes().filter(|b| *b == b'\n').count();
    let selected = &text[start..end];
    let extra = selected
        .strip_suffix('\n')
        .unwrap_or(selected)
        .bytes()
        .filter(|b| *b == b'\n')
        .count();
    first..first + extra + 1
}
pub(super) fn suffix(rows: &Range<usize>) -> String {
    if rows.len() == 1 {
        format!(":{}", rows.start + 1)
    } else {
        format!(":{}-{}", rows.start + 1, rows.end)
    }
}
fn numbered(text: &str, rows: Range<usize>) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for (i, line) in text
        .split('\n')
        .enumerate()
        .skip(rows.start)
        .take(rows.len())
    {
        if i != rows.start {
            out.push('\n');
        }
        let _ = write!(out, "{} │ {}", i + 1, line.trim_end_matches('\r'));
    }
    out
}
#[derive(Clone, Copy)]
pub(super) struct PathStyle {
    relative: bool,
    absolute: bool,
}
impl From<&Settings> for PathStyle {
    fn from(p: &Settings) -> Self {
        Self {
            relative: p.relative_backslash,
            absolute: p.absolute_backslash,
        }
    }
}
fn copied_path(path: &Path, backslash: bool) -> String {
    let text = path.display().to_string();
    if backslash {
        text.replace('/', "\\")
    } else if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    }
}
pub(super) fn file_menu(
    menu: PopupMenu,
    root: &Path,
    path: &Path,
    style: PathStyle,
    view: WeakEntity<Workspace>,
) -> PopupMenu {
    let full = root.join(path);
    let title = if cfg!(target_os = "macos") {
        tr("在访达中显示")
    } else {
        tr("在文件管理器中显示")
    };
    path_menu(menu, root, path, style, &view).item(command("menu-reveal-file", title, "").on_click(
        move |_, _, cx| {
            if let Err(error) = alula_platform::reveal_in_file_manager(&full) {
                let _ = view.update(cx, |s, cx| s.warn_toast(error.to_string(), cx));
            }
        },
    ))
}

fn path_menu(
    mut menu: PopupMenu,
    root: &Path,
    path: &Path,
    style: PathStyle,
    view: &WeakEntity<Workspace>,
) -> PopupMenu {
    if !path.is_absolute() {
        menu = menu.item(copy_command(
            view,
            command("menu-copy-relative", tr("复制相对路径"), ""),
            copied_path(path, style.relative),
            tr("已复制相对路径"),
        ));
    }
    let full = root.join(path);
    if let Some(name) = path.file_name() {
        menu = menu.item(copy_command(
            view,
            command("menu-copy-name", tr("复制名称"), ""),
            name.to_string_lossy().into_owned(),
            tr("已复制名称"),
        ));
    }
    if let Some(dir) = full.parent() {
        menu = menu.item(copy_command(
            view,
            command("menu-copy-dir", tr("复制所在目录"), ""),
            copied_path(dir, style.absolute),
            tr("已复制所在目录"),
        ));
    }
    menu.item(copy_command(
        view,
        command("menu-copy-path", tr("复制路径"), tr("绝对路径")),
        copied_path(&full, style.absolute),
        tr("已复制路径"),
    ))
}

pub(super) fn copy_command(
    view: &WeakEntity<Workspace>,
    item: PopupMenuItem,
    value: String,
    feedback: impl Into<SharedString>,
) -> PopupMenuItem {
    let feedback = feedback.into();
    let view = view.clone();
    item.on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
        let _ = view.update(cx, |s, cx| s.toast(feedback.clone(), cx));
    })
}

pub(super) fn copy_item(
    menu: PopupMenu,
    title: &'static str,
    value: String,
    view: &WeakEntity<Workspace>,
) -> PopupMenu {
    menu.item(copy_command(
        view,
        PopupMenuItem::new(title),
        value,
        tf!("已{title}", "{title} complete"),
    ))
}

pub(super) fn command(
    id: &'static str,
    label: &'static str,
    hint: impl Into<SharedString>,
) -> PopupMenuItem {
    let hint = hint.into();
    PopupMenuItem::element(move |_, cx| {
        div()
            .debug_selector(|| id.into())
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap_3()
            .child(label)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(hint.clone()),
            )
    })
}

impl Workspace {
    pub(super) fn source_selection(&self, w: &mut Window, cx: &mut Context<Self>) -> Range<usize> {
        self.reader.update(cx, |r, cx| {
            let range = r
                .selected_text_range(false, w, cx)
                .map(|s| s.range)
                .unwrap_or_default();
            let text = r.text();
            text.utf16_to_byte_idx(range.start)..text.utf16_to_byte_idx(range.end)
        })
    }
    pub(super) fn copy_location(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.selected
            && self.page == Page::Code
            && self.content_loaded
        {
            let rows = line_range(&self.reader.read(cx).value(), self.source_selection(w, cx));
            cx.write_to_clipboard(ClipboardItem::new_string(format!(
                "{}{}",
                p.display(),
                suffix(&rows)
            )));
            self.toast(tr("已复制位置"), cx);
        }
    }
    // Mount one popup above the whole workbench. A popup inside a clipped
    // input or a recycled list row can lose pointer events during relayout.
    pub(super) fn show_source_menu(
        &mut self,
        pos: navigation::Position,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_line_menu(MenuTarget::Source(pos), w, cx)
    }
    pub(super) fn show_line_menu(
        &mut self,
        target: MenuTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if self.tools.menu.is_some() || !self.content_loaded {
            return;
        }
        let view = cx.entity();
        let at = w.mouse_position();
        let key = self.session.key();
        w.defer(cx, move |w, cx| {
            if !view.read(cx).session.accepts(&key) {
                return;
            }
            let popup = PopupMenu::build(w, cx, |menu, w, cx| {
                let menu = menu
                    .min_w(px(236.))
                    .max_w(px(308.))
                    .scrollable(true)
                    .max_h(w.viewport_size().height - px(36.));
                view.update(cx, |s, cx| match target {
                    MenuTarget::Source(pos) => s.source_menu(menu, pos, None, w, cx),
                    MenuTarget::LineCommit(index) => s.line_commit_menu(menu, index, cx),
                    MenuTarget::Text(offset) => {
                        let Some(pos) =
                            navigation::Position::at(&s.reader.read(cx).value(), offset)
                        else {
                            return menu;
                        };
                        s.source_menu(menu, pos, Some(offset), w, cx)
                    }
                    MenuTarget::Diff { left, number, byte } => {
                        s.diff_menu(menu, left, number, byte, at, cx)
                    }
                    MenuTarget::MergeAuthor { col, row } => s.merge_author_menu(menu, col, row, cx),
                    MenuTarget::Merge { col, offset } => s.merge_menu(menu, col, offset, w, cx),
                })
            });
            if popup.read(cx).is_empty() {
                return;
            }
            view.update(cx, |s, cx| s.mount_editor_menu(at, popup, w, cx));
        });
    }

    pub(super) fn mount_editor_menu(
        &mut self,
        at: Point<Pixels>,
        popup: Entity<PopupMenu>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dismiss = cx.subscribe_in(&popup, w, |s, menu, _: &DismissEvent, w, cx| {
            if s.tools.menu.as_ref().is_some_and(|m| &m.popup == menu) {
                if menu.focus_handle(cx).contains_focused(w, cx)
                    && s.dialog == Dialog::None
                    && s.overlay == Overlay::None
                    && !s.editing_conflict
                    && !s.is_diff_view()
                {
                    s.reader.update(cx, |r, cx| r.focus(w, cx));
                }
                s.tools.menu = None;
                cx.notify()
            }
        });
        popup.focus_handle(cx).focus(w);
        self.tools.menu = Some(SourceMenu {
            at,
            popup,
            _dismiss: dismiss,
        });
        cx.notify();
    }

    pub(super) fn blame_commit_item(
        &self,
        record: alula_core::BlameLine,
        cx: &Context<Self>,
    ) -> PopupMenuItem {
        if record.uncommitted {
            return command("menu-uncommitted", tr("该行尚未提交"), "").disabled(true);
        }
        if self.unsaved_edits(cx) {
            return command("menu-unsaved", tr("请先保存修改再跳转到提交历史"), "").disabled(true);
        }
        let key = self.session.key();
        command(
            "menu-blame-commit",
            tr("跳转到提交历史"),
            format!("{:.8}", record.id),
        )
        .on_click(cx.listener(move |s, _, w, cx| {
            if s.session.accepts(&key) {
                s.jump_to_commit(record.clone(), w, cx);
            }
        }))
    }

    fn source_menu(
        &mut self,
        mut menu: PopupMenu,
        at: navigation::Position,
        hit: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        if self.dialog != Dialog::None
            || self.overlay != Overlay::None
            || self.reading.picker_open()
        {
            return menu;
        }
        let (Some(path), Some(root)) = (self.selected.clone(), self.root.clone()) else {
            return menu;
        };
        let selection = self.source_selection(w, cx);
        let text = self.reader.read(cx).value();
        let mut rows = line_range(&text, selection.clone());
        let selected = !selection.is_empty()
            && rows.contains(&at.row)
            && hit.is_none_or(|i| (selection.start..=selection.end).contains(&i));
        if !selected {
            rows = at.row..at.row + 1;
        }
        let key = self.session.key();
        let hint = |id| self.shortcut_runtime.hint(id, "").trim().to_owned();
        let item = |entry: PopupMenuItem,
                    action: fn(
            &mut Workspace,
            navigation::Position,
            &mut Window,
            &mut Context<Self>,
        )| {
            let key = key.clone();
            entry.on_click(cx.listener(move |s, _, w, cx| {
                if s.session.accepts(&key) {
                    action(s, at, w, cx)
                }
            }))
        };
        if self.page == Page::Code {
            let record = self
                .annotations
                .as_ref()
                .and_then(|a| a.rows.line(at.row))
                .or_else(|| {
                    self.viewport
                        .note
                        .get()
                        .filter(|b| b.contains(&w.mouse_position()))
                        .and_then(|_| self.shown_attribution(cx))
                        .filter(|r| r.line == at.row + 1)
                });
            if let Some(record) = record {
                menu = menu.item(self.blame_commit_item(record, cx)).separator();
            }
            let lang = alula_code::LanguageId::detect(&path);
            let enabled = !self.tools.modified
                && !self.editing_conflict
                && at.offset(&text).is_some_and(|offset| {
                    text[offset..].starts_with(navigation::is_identifier)
                        || text[..offset].ends_with(navigation::is_identifier)
                        || navigation::java_annotation_prefix(lang, text[offset..].chars())
                });
            for (id, title, action, intent) in [
                (
                    "menu-declaration",
                    tr("跳转到声明"),
                    "declaration",
                    navigation::Intent::Declaration,
                ),
                (
                    "menu-implementation",
                    tr("跳转到实现"),
                    "implementation",
                    navigation::Intent::Implementations,
                ),
                (
                    "menu-references",
                    tr("查找引用"),
                    "references",
                    navigation::Intent::References,
                ),
            ] {
                let key = key.clone();
                menu = menu.item(
                    command(id, title, hint(action))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if enabled && s.session.accepts(&key) {
                                s.navigate_at(at, intent, w, cx)
                            }
                        })),
                );
            }
            if lang == alula_code::LanguageId::Go {
                menu = menu.item(item(
                    command("menu-interface", tr("查找接口"), "").disabled(!enabled),
                    |s, at, w, cx| s.navigate_at(at, navigation::Intent::Interfaces, w, cx),
                ));
            }
            for (id, title, action, back) in [
                ("menu-back", tr("后退"), "back", true),
                ("menu-forward", tr("前进"), "forward", false),
            ] {
                let key = key.clone();
                menu = menu.item(
                    command(id, title, hint(action))
                        .disabled(!self.can_travel(back))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.session.accepts(&key) && s.can_travel(back) {
                                s.travel(back, w, cx)
                            }
                        })),
                );
            }
            menu = menu.separator();
        }
        if self.page == Page::Code && !path.is_absolute() {
            let saved = self.bookmark_at(at.row).is_some();
            if !self.tools.modified {
                let toggle = if saved {
                    tr("移除书签")
                } else {
                    tr("添加书签")
                };
                let note = if saved {
                    tr("编辑书签备注…")
                } else {
                    tr("添加书签并备注…")
                };
                menu = menu
                    .item(item(
                        command("menu-bookmark", toggle, hint("toggleBookmark")),
                        |s, pos, _, cx| s.mark_position(pos, cx),
                    ))
                    .item(item(PopupMenuItem::new(note), |s, pos, w, cx| {
                        if let Some(b) = s.mark_for(pos) {
                            s.edit_note(b, w, cx)
                        }
                    }))
                    .separator();
            }
            if !self.plain_folder {
                let blame = if self.tools.blame_enabled {
                    tr("关闭逐行作者")
                } else if self.tools.modified {
                    tr("保存或撤销后显示逐行作者")
                } else {
                    tr("显示逐行作者")
                };
                menu = menu.item(item(
                    command("menu-blame", blame, hint("blame")),
                    |s, _, w, cx| s.load_blame(w, cx),
                ));
            }
        }
        let editable = self.can_edit_source() && !self.busy && !self.tools.saving;
        if editable && self.source_changes.diff.block_at(at.row).is_some() {
            menu = menu.item(item(
                command("menu-source-change", tr("查看此处改动"), ""),
                |s, at, w, cx| {
                    s.tools.menu = None;
                    s.reader.update(cx, |r, cx| r.focus(w, cx));
                    s.show_source_change(at.row, cx);
                },
            ));
        }
        if editable && !self.plain_folder {
            menu = self.review_items(menu, selected, &rows, cx);
        }
        let edit = |entry: PopupMenuItem, action: &'static str| {
            let key = key.clone();
            entry.on_click(cx.listener(move |s, _, w, cx| {
                if !s.session.accepts(&key) || !s.tools.editing || s.busy || !s.can_edit_source() {
                    return;
                }
                s.reader.update(cx, |r, cx| {
                    if !selected && let Some(offset) = at.offset(&r.value()) {
                        r.set_cursor_position(reading::cursor(&r.value(), offset), w, cx);
                    }
                    r.focus(w, cx);
                });
                s.dispatch_shortcut(action, w, cx);
            }))
        };
        if !menu.is_empty() {
            menu = menu.separator();
        }
        if editable && self.tools.editing && selected {
            menu = menu.item(edit(command("menu-cut", tr("剪切"), hint("cut")), "cut"));
        }
        let (title, fragment, key_hint) = if selected {
            (tr("复制"), text[selection].to_owned(), hint("copy"))
        } else {
            (
                tr("复制当前行"),
                text.split('\n')
                    .nth(at.row)
                    .unwrap_or_default()
                    .trim_end_matches('\r')
                    .to_owned(),
                String::new(),
            )
        };
        let view = cx.weak_entity();
        menu = menu.item(copy_command(
            &view,
            command("menu-copy", title, key_hint),
            fragment,
            tr("已复制代码"),
        ));
        if editable {
            if self.tools.editing {
                menu = menu.item(edit(
                    command("menu-paste", tr("粘贴"), hint("paste")),
                    "paste",
                ));
            } else {
                menu = menu.item(item(
                    command("menu-unlock", tr("解锁编辑"), hint("toggleEdit")),
                    |s, _, w, cx| s.toggle_lock(w, cx),
                ));
            }
        }
        menu = menu.separator();
        menu = path_menu(menu, &root, &path, (&self.settings).into(), &view);
        let location = format!("{}{}", path.display(), suffix(&rows));
        menu.item(copy_command(
            &view,
            command("menu-location", tr("复制位置"), hint("copyLocation")),
            location,
            tr("已复制位置"),
        ))
        .item(copy_command(
            &view,
            command("menu-numbered", tr("复制代码（带行号）"), ""),
            numbered(&text, rows),
            tr("已复制带行号的代码"),
        ))
    }

    fn review_items(
        &self,
        menu: PopupMenu,
        selected: bool,
        rows: &Range<usize>,
        cx: &Context<Self>,
    ) -> PopupMenu {
        let location = suffix(rows).trim_start_matches(':').to_owned();
        let run = |cmd: PopupMenuItem, range: Option<Range<usize>>| {
            let key = self.session.key();
            cmd.on_click(cx.listener(move |s, _, w, cx| {
                if s.session.accepts(&key) {
                    s.review_source(range.clone(), w, cx)
                }
            }))
        };
        let history = if selected {
            tr("查看所选行历史")
        } else {
            tr("查看当前行历史")
        };
        menu.item(run(
            command("menu-history-lines", history, location),
            Some(rows.clone()),
        ))
        .item(run(
            command("menu-history-file", tr("查看文件历史"), ""),
            None,
        ))
    }

    pub(super) fn can_edit_source(&self) -> bool {
        self.picture.is_none()
            && self.page == Page::Code
            && self.content_loaded
            && !self.editing_conflict
            && !self.selected_conflict()
            && !self.content.contains('\0')
            && self
                .selected
                .as_ref()
                .and_then(|p| self.reading.sources.get(p))
                .is_some_and(|s| {
                    s.git_path().is_some() && Some(s.project_root()) == self.root.as_deref()
                })
    }
    pub(super) fn toggle_lock(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.tools.save_prompt || self.tools.saving || !self.can_edit_source() {
            return;
        }
        if self.tools.modified {
            let key = self.session.key();
            self.tools.save_prompt = true;
            let answer = prompt::ask(
                w,
                PromptLevel::Critical,
                tr("将文件锁定为只读？"),
                Some(tr("有尚未保存的修改。")),
                &[tr("取消"), tr("保存并锁定"), tr("放弃修改")],
                cx,
            );
            cx.spawn_in(w, async move |weak, cx| {
                let choice = answer.await.unwrap_or(0);
                let _ = weak.update_in(cx, |s, w, cx| {
                    s.tools.save_prompt = false;
                    if !s.session.accepts(&key) || !s.tools.editing {
                        return;
                    }
                    match choice {
                        1 => s.save_source(true, cx),
                        2 => {
                            s.tools.editing = false;
                            s.tools.live = None;
                            s.tools.live_task = None;
                            s.tools.modified = false;
                            if s.tools.disk.has_notice()
                                && let Some(path) = s.selected.clone()
                            {
                                s.select_file(path, cx);
                                return;
                            }
                            s.hold_live_row(cx);
                            let pos = s.reader.read(cx).cursor_position();
                            s.reader.update(cx, |r, cx| {
                                r.reset_history();
                                r.set_value(s.content.clone(), w, cx);
                                r.set_cursor_position(pos, w, cx)
                            });
                            s.update_locked_preview();
                            s.refresh_gutter_changes(cx);
                            s.status.clear();
                            s.refresh_blame(cx);
                            s.refresh_outline();
                            cx.notify()
                        }
                        _ => {}
                    }
                });
            })
            .detach();
            return;
        }
        if self.tools.editing
            && self.tools.disk.has_notice()
            && let Some(path) = self.selected.clone()
        {
            self.select_file(path, cx);
            return;
        }
        self.hold_live_row(cx);
        self.tools.disk = Default::default();
        self.tools.editing = !self.tools.editing;
        self.reader
            .update(cx, |r, cx| r.set_code_folds(Vec::new(), cx));
        self.update_locked_preview();
        if self.tools.editing
            && let Some(p) = &self.selected
        {
            self.reading.tabs.open(p, TabOpen::Keep);
        }
        self.status.clear();
        self.reader.update(cx, |r, cx| r.focus(w, cx));
        cx.notify()
    }
    fn update_locked_preview(&mut self) {
        if !self.tools.editing && self.rendered.is_some() {
            self.rendered =
                Some(media::Format::from(&self.settings).for_page(&self.content, self.page));
            self.tools.controls = Default::default();
            self.tools.image_prompt = None;
        }
    }
    pub(super) fn source_dirty(&self, path: &Path) -> bool {
        self.tools.drafts.contains_key(path)
            || self.tools.modified && self.selected.as_deref() == Some(path)
    }

    pub(super) fn has_any_edits(&self, cx: &App) -> bool {
        self.unsaved_edits(cx) || self.parked_merge.is_some() || !self.tools.drafts.is_empty()
    }

    fn active_draft(&self, cx: &App) -> Draft {
        let reader = self.reader.read(cx);
        Draft {
            original: self.content.clone(),
            text: reader.value().to_string(),
            cursor: reader.cursor(),
            rendered: self
                .rendered
                .clone()
                .or_else(|| self.tools.split.as_ref()?.previous.clone()),
        }
    }

    pub(super) fn park_before_open(&mut self, target: &Path, cx: &mut Context<Self>) -> bool {
        let modified = self.tools.modified;
        if !self.park_source(cx) {
            return false;
        }
        if modified
            && let Some(path) = self.selected.as_deref()
            && path != target
        {
            let name = Self::draft_name(path);
            self.toast(
                tf!(
                    "「{name}」已保留为草稿，尚未保存到磁盘",
                    "“{name}” kept as a draft. Changes haven’t been saved to disk"
                ),
                cx,
            );
        }
        true
    }

    pub(super) fn park_source(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tools.saving {
            self.warn_switch(tr("切换文件"), cx);
            return false;
        }
        if self.tools.modified {
            let Some(path) = self.selected.clone() else {
                self.warn_switch(tr("切换文件"), cx);
                return false;
            };
            self.reading.tabs.open(&path, TabOpen::Keep);
            self.tools.drafts.insert(path, self.active_draft(cx));
            self.tools.modified = false;
            self.tools.editing = false;
        }
        if self.unsaved_edits(cx) {
            self.warn_switch(tr("切换文件"), cx);
            return false;
        }
        true
    }

    // A checkbox click is a single checked save. Keep the input locked while
    // it is in flight and make the draft editable if the disk check fails.
    pub(super) fn save_preview_change(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        let text = self.reader.read(cx).value();
        if text.as_str() == self.content {
            return;
        }
        self.invalidate_live(&text, cx);
        self.tools.modified = true;
        self.reading.invalidate();
        self.write_sources(vec![(path, self.active_draft(cx))], true, None, cx);
    }

    pub(super) fn save_source(&mut self, lock: bool, cx: &mut Context<Self>) {
        if self.page == Page::Code
            && self.tools.editing
            && let Some(path) = self.selected.clone()
        {
            self.save_files(vec![path], lock, None, cx);
        }
    }

    pub(super) fn save_files(
        &mut self,
        paths: Vec<PathBuf>,
        lock: bool,
        close: Option<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.page != Page::Code {
            self.status = tr("当前操作尚未完成，请稍后再试").into();
            cx.notify();
            return;
        }
        let mut writes = Vec::new();
        for path in paths {
            let draft = if let Some(draft) = self.tools.drafts.get(&path) {
                draft.clone()
            } else if self.tools.editing
                && self.tools.modified
                && self.selected.as_ref() == Some(&path)
            {
                self.active_draft(cx)
            } else {
                continue;
            };
            if self.snapshot.as_ref().is_some_and(|snap| {
                snap.changes
                    .iter()
                    .any(|c| c.path == path && c.conflicted())
            }) {
                self.status = tf!(
                    "{} 存在合并冲突，编辑内容已保留",
                    "{} has merge conflicts. Your edits are preserved",
                    path.display()
                );
                cx.notify();
                return;
            }
            writes.push((path, draft));
        }
        if !writes.is_empty() {
            self.write_sources(writes, lock, close, cx);
        }
    }

    pub(super) fn save_over_disk(&mut self, disk: &str, cx: &mut Context<Self>) {
        if let Some(path) = self.selected.clone() {
            let mut draft = self.active_draft(cx);
            draft.original = disk.to_owned();
            self.write_sources(vec![(path, draft)], false, None, cx);
        }
    }

    fn write_sources(
        &mut self,
        writes: Vec<(PathBuf, Draft)>,
        lock: bool,
        close: Option<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let limit = self.reader_file_limit();
        self.stop_automatic_refresh();
        self.busy = true;
        self.tools.last_edit = None;
        self.tools.saving = true;
        if let Some(operation_banner::Failure::Save { path, .. }) = &self.feedback
            && writes.iter().any(|(p, _)| p == path)
        {
            self.feedback = None;
        }
        let generation = self.repo_generation;
        self.status.clear();
        cx.spawn(async move |weak, cx| {
            let (saved, error) = cx
                .background_executor()
                .spawn(async move {
                    let mut saved = vec![];
                    for (path, draft) in writes {
                        if let Err(e) =
                            alula_code::save_checked_in(&root, &path, &draft.original, &draft.text)
                        {
                            let current = disk::read(&root, &path, limit);
                            let notice = (current.as_deref().ok() != Some(draft.original.as_str()))
                                .then_some(current);
                            return (saved, Some((path, e, notice)));
                        }
                        saved.push((path, draft.text));
                    }
                    (saved, None)
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if generation != s.repo_generation {
                    return;
                }
                s.busy = false;
                s.tools.saving = false;
                let changed = !saved.is_empty();
                for (path, text) in saved {
                    if s.tools.drafts.remove(&path).is_some() || s.selected.as_ref() != Some(&path)
                    {
                        continue;
                    }
                    s.tools.disk = Default::default();
                    s.assistance_saved(&text);
                    s.content = text;
                    s.tools.modified = s.reader.read(cx).value().as_ref() != s.content;
                    if lock && !s.tools.modified {
                        s.hold_live_row(cx);
                    }
                    s.tools.editing = !lock || s.tools.modified;
                    s.update_locked_preview();
                    s.viewport.measure(false, &s.content);
                    s.reading.overview =
                        Some(Arc::new(alula_view::Overview::from_text(&s.content)));
                    s.attribution = None;
                    s.refresh_gutter_changes(cx);
                    s.refresh_folds(cx);
                    s.refresh_blame(cx);
                    s.refresh_outline();
                }
                if changed {
                    s.invalidate_project_results();
                    s.read_snapshot(true, cx);
                    s.start_index();
                }
                if let Some((path, error, notice)) = error {
                    if !s.tools.editing && s.tools.modified && s.selected.as_ref() == Some(&path) {
                        s.tools.editing = true;
                        s.reading.tabs.open(&path, TabOpen::Keep);
                    }
                    let message = if let Some(notice) = notice {
                        let reason = if notice.is_ok() {
                            tr("磁盘文件已更改")
                        } else {
                            tr("无法读取磁盘版本")
                        };
                        if s.selected.as_ref() == Some(&path) {
                            s.show_disk_notice(notice, cx);
                        } else if s.tools.drafts.contains_key(&path) {
                            // A batch close may fail on a parked tab. Bring the draft to
                            // the front and let its own watcher read the current version.
                            s.select_file(path.clone(), cx);
                        }
                        reason.to_owned()
                    } else {
                        let reason = format!("{error:#}");
                        s.feedback = Some(operation_banner::Failure::Save {
                            path: path.clone(),
                            reason: reason.clone(),
                        });
                        reason
                    };
                    s.status = tf!(
                        "保存失败 · {} · {message}",
                        "Save failed · {} · {message}",
                        path.display()
                    );
                } else if let Some(paths) = close
                    && s.page == Page::Code
                    && !paths.iter().any(|p| s.source_dirty(p))
                {
                    s.finish_close(paths, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Workspace {
    pub(super) fn lock_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.tools.editing;
        let mut tip = self.shortcut_runtime.hint(
            "toggleEdit",
            match (self.rendered.is_some(), editing) {
                (true, true) => tr("锁定为只读"),
                (true, false) => tr("在文档中实时编辑 Markdown"),
                (false, true) => tr("可编辑 · 锁定为只读"),
                (false, false) => tr("只读 · 解锁当前文件"),
            },
        );
        if editing && self.selected.as_deref().is_some_and(media::markdown) {
            tip.push('\n');
            tip.push_str(&self.markdown_inline_hint());
        }
        if self.rendered.is_some() {
            return content::state_button("source-lock", editing, cx)
                .small()
                .label(if editing {
                    tr("编辑中")
                } else {
                    tr("编辑")
                })
                .tooltip(tip)
                .on_click(cx.listener(|s, _, w, cx| s.toggle_lock(w, cx)))
                .into_any_element();
        }
        let ink = if editing {
            cx.theme().primary
        } else {
            cx.theme().foreground
        };
        content::state_button("source-lock", editing, cx)
            .small()
            .w(px(24.))
            .px_0()
            .tooltip(tip)
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        let rect = |x: f32, y: f32, width: f32, height: f32| {
                            Bounds::new(b.origin + point(px(x), px(y)), size(px(width), px(height)))
                        };
                        w.paint_quad(quad(
                            rect(if editing { 7. } else { 4.5 }, 1., 7., 10.),
                            px(3.5),
                            gpui::transparent_black(),
                            px(1.35),
                            ink,
                            BorderStyle::Solid,
                        ));
                        if editing {
                            w.paint_quad(fill(
                                rect(12., 5., 3., 5.),
                                cx.theme().background.blend(ink.opacity(0.14)),
                            ));
                        }
                        w.paint_quad(quad(
                            rect(2., 7., 12., 8.),
                            px(2.),
                            gpui::transparent_black(),
                            px(1.35),
                            ink,
                            BorderStyle::Solid,
                        ));
                        w.paint_quad(fill(rect(7.25, 9.5, 1.5, 3.), ink));
                    },
                )
                .size(px(16.)),
            )
            .on_click(cx.listener(|s, _, w, cx| s.toggle_lock(w, cx)))
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::{line_range, numbered, suffix};
    #[test]
    fn copy_selection_excludes_next_line_at_column_zero() {
        let s = "甲\r\nbeta\n\nlast";
        assert_eq!(suffix(&line_range(s, 0..10)), ":1-2");
        assert_eq!(suffix(&line_range(s, 5..5)), ":2");
        assert_eq!(numbered(s, 0..3), "1 │ 甲\n2 │ beta\n3 │ ");
        assert_eq!(suffix(&line_range(s, 10..s.len())), ":3-4");
    }
}
