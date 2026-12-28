//! Resolve the exact bytes under the pointer. Worktree destinations open in
//! normal tabs. Keep immutable merge versions separate from the editable file.
use super::*;
use alula_platform::i18n::tr;
use gpui_component::menu::PopupMenu;
use navigation::{Intent, SourceId, Target};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pane {
    Merge(usize),
    Diff(bool),
}
#[derive(Clone)]
pub(super) struct Snapshot {
    pub source: SourceId,
    pub text: Arc<str>,
    pub revision: navigation::Revision,
    pub pane: Pane,
}
impl Snapshot {
    pub fn current(&self, s: &Workspace) -> bool {
        s.selected.as_deref() == Some(self.source.path())
            && s.review_text(self.pane) == Some(&self.text)
    }
    // The normal source tab contains the working file, including conflict
    // markers. Exclude the opposite side before matching repeated lines.
    pub fn worktree_offset(&self, text: &str, at: navigation::Position) -> anyhow::Result<usize> {
        let mut row = at.row;
        if text != self.text.as_ref() {
            let mut projected = String::new();
            let mut rows = Vec::new();
            let mut start = 0;
            if let Pane::Merge(col @ (0 | 2)) = self.pane {
                let mut line = 0;
                for block in alula_code::conflicts(text)? {
                    let piece = if col == 0 { block.ours } else { block.theirs };
                    for range in [start..block.range.start, piece] {
                        line += text[start..range.start].lines().count();
                        let chunk = &text[range.clone()];
                        projected.push_str(chunk);
                        let end = line + chunk.lines().count();
                        rows.extend(line..end);
                        line = end;
                        start = range.end;
                    }
                    line += text[start..block.range.end].lines().count();
                    start = block.range.end;
                }
                if start > 0 {
                    projected.push_str(&text[start..]);
                    rows.extend(line..line + text[start..].lines().count());
                }
            }
            let aligned = if start > 0 { projected.as_str() } else { text };
            let matched = if aligned == self.text.as_ref() {
                Some(at.row)
            } else {
                alula_code::matching_rows(aligned, &self.text)
                    .get(at.row)
                    .copied()
                    .flatten()
            };
            let index = if let Some(i) = matched {
                i
            } else {
                // A manual edit can be absent from the working tree. Never
                // redirect it to an unrelated line with the same row number.
                let line = self.text.split('\n').nth(row).unwrap_or_default();
                let target = navigation::restore_line(
                    self.source.clone(),
                    aligned,
                    at,
                    navigation::line_digest(line),
                )
                .map_err(|_| anyhow::anyhow!(tr("工作区中找不到对应行，已保留合并编辑")))?;
                target.position.row
            };
            row = rows.get(index).copied().unwrap_or(index);
        }
        navigation::Position { row, byte: at.byte }
            .offset(text)
            .ok_or_else(|| anyhow::anyhow!(tr("此位置在工作区文件中不存在")))
    }
    pub fn label(&self) -> &'static str {
        match self.pane {
            Pane::Merge(0) => tr("当前版本"),
            Pane::Merge(1) => tr("合并结果"),
            Pane::Merge(_) => tr("传入版本"),
            Pane::Diff(true) => tr("变更前"),
            Pane::Diff(false) => tr("变更后"),
        }
    }
}
impl Workspace {
    fn review_text(&self, pane: Pane) -> Option<&str> {
        match pane {
            Pane::Merge(col) if self.editing_conflict => {
                let draft = self.merge.as_ref()?;
                match col {
                    0 => std::str::from_utf8(draft.versions.ours.as_deref()?).ok(),
                    1 => Some(draft.session.document()),
                    _ => std::str::from_utf8(draft.versions.theirs.as_deref()?).ok(),
                }
            }
            Pane::Diff(left) if self.is_diff_view() && !self.editing_conflict => {
                Some(if left { &self.old_text } else { &self.content })
            }
            _ => None,
        }
    }

    fn review_snapshot(&self, pane: Pane) -> Option<Snapshot> {
        let source = SourceId::project(self.root.as_deref()?, self.selected.as_deref()?).ok()?;
        let text = self.review_text(pane)?;
        Some(Snapshot {
            source,
            revision: navigation::Revision::of(text),
            text: Arc::from(text),
            pane,
        })
    }

    pub(super) fn review_click(&self, e: &ClickEvent) -> Option<Intent> {
        let ClickEvent::Mouse(event) = e else {
            return None;
        };
        let delta = event.up.position - event.down.position;
        if !e.standard_click() || delta.x.abs() > px(5.) || delta.y.abs() > px(5.) {
            return None;
        }
        self.click_intent(event.down.modifiers, false)
    }

    pub(super) fn review_symbol(
        &mut self,
        pane: Pane,
        offset: usize,
        intent: Intent,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.overlay != Overlay::None || self.dialog != Dialog::None || self.busy {
            return;
        }
        let Some(snapshot) = self.review_snapshot(pane) else {
            return;
        };
        if !snapshot.text.is_char_boundary(offset) {
            return;
        }
        self.resolve_symbol(
            snapshot.source.clone(),
            snapshot.text.clone(),
            offset,
            intent,
            Some(snapshot),
            cx,
        );
        self.reading.mouse_anchor = Some(at);
    }

    pub(super) fn secondary_reader(&self) -> bool {
        self.overlay == Overlay::Search || self.lookup.review.is_some()
    }

    pub(super) fn open_review_target(
        &mut self,
        snapshot: Snapshot,
        target: Target,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.tools.saving || !snapshot.current(self) {
            self.reading.invalidate();
            return;
        }
        if matches!(snapshot.pane, Pane::Merge(_)) {
            let path = target
                .source
                .git_path()
                .map(Path::to_owned)
                .unwrap_or_else(|| target.source.root().join(target.source.path()));
            self.reading
                .sources
                .insert(path.clone(), target.source.clone());
            self.reading.pending = Some(target);
            self.open_merge_tab(path, Some(snapshot), cx);
            return;
        }
        if target.source != snapshot.source {
            self.goto_source(target, cx);
            return;
        }
        let path = target.source.path().to_owned();
        if self.has_worktree_file(&path) {
            let line = snapshot
                .text
                .split('\n')
                .nth(target.position.row)
                .map(|text| alula_platform::LineAnchor {
                    row: target.position.row,
                    byte: target.position.byte,
                    digest: navigation::line_digest(text),
                });
            self.open_worktree_line(path, line, cx);
            return;
        }
        // A deleted file has no equivalent on disk.
        self.clear_search();
        self.lookup.review = Some(snapshot);
        self.follow_preview(target, cx);
    }

    pub(super) fn merge_author_menu(
        &self,
        mut menu: PopupMenu,
        col: usize,
        row: Option<usize>,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let Some(d) = self.merge.as_ref() else {
            return menu;
        };
        menu = menu.item(PopupMenuItem::new(tr("关闭作者")).on_click(cx.listener(
            move |s, _, _, cx| {
                if let Some(d) = s.merge.as_mut() {
                    d.authors.visible[col] = false;
                    cx.notify();
                }
            },
        )));
        if d.authors.errors[col].is_some() {
            return menu.item(PopupMenuItem::new(tr("重新加载作者")).on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(d) = s.merge.as_mut() {
                        d.authors.errors[col] = None;
                        d.authors.rows[1] = None;
                        s.poll_merge_authors();
                        cx.notify();
                    }
                },
            )));
        }
        if let Some(line) = row.and_then(|i| d.authors.rows[col].as_ref()?.line(i)) {
            menu = menu
                .separator()
                .item(self.blame_commit_item(line.clone(), cx));
            if line.uncommitted {
                return menu;
            }
            menu = source_tools::copy_item(
                menu,
                tr("复制作者"),
                line.author.clone(),
                &cx.weak_entity(),
            );
            menu = source_tools::copy_item(
                menu,
                tr("复制提交哈希"),
                line.id.clone(),
                &cx.weak_entity(),
            );
        }
        menu
    }

    pub(super) fn merge_menu(
        &self,
        mut menu: PopupMenu,
        col: usize,
        offset: usize,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let Some(d) = self.merge.as_ref() else {
            return menu;
        };
        let pane = Pane::Merge(col);
        let Some(text) = self.review_text(pane) else {
            return menu;
        };
        let Some(pos) = navigation::Position::at(text, offset) else {
            return menu;
        };
        let at = w.mouse_position();
        let visible = d.authors.visible[col];
        menu = menu.item(
            PopupMenuItem::new(if visible {
                tr("关闭作者")
            } else {
                tr("显示逐行作者")
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                if let Some(d) = s.merge.as_mut() {
                    d.authors.visible[col] = !visible;
                    d.authors.errors[col] = None;
                    s.poll_merge_authors();
                    cx.notify();
                }
            })),
        );
        if let Some(line) = d.authors.rows[col]
            .as_ref()
            .filter(|_| visible)
            .and_then(|rows| rows.get(pos.row))
        {
            menu = menu.item(PopupMenuItem::new(gutter::author(line).to_owned()).disabled(true));
        }
        menu = menu.item(PopupMenuItem::new(tr("打开此处源码")).on_click(cx.listener(
            move |s, _, _, cx| {
                if let Some(snapshot) = s.review_snapshot(pane) {
                    let target = Target {
                        source: snapshot.source.clone(),
                        position: pos,
                        revision: snapshot.revision,
                        role: navigation::Role::Usage,
                        evidence: navigation::Evidence::Document,
                        line: String::new(),
                    };
                    s.open_review_target(snapshot, target, cx);
                }
            },
        )));
        menu = self.review_symbol_items(menu, pane, offset, at, cx);
        if let Some(line) = text.lines().nth(pos.row) {
            menu = source_tools::copy_item(
                menu.separator(),
                tr("复制此行代码"),
                line.to_owned(),
                &cx.weak_entity(),
            );
        }
        menu
    }

    pub(super) fn review_symbol_items(
        &self,
        mut menu: PopupMenu,
        pane: Pane,
        offset: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        for (name, intent) in [
            (tr("跳转到定义"), Intent::Declaration),
            (tr("查找引用"), Intent::References),
            (tr("查找实现"), Intent::Implementations),
        ] {
            menu = menu.item(PopupMenuItem::new(name).on_click(
                cx.listener(move |s, _, _, cx| s.review_symbol(pane, offset, intent, at, cx)),
            ));
        }
        if self
            .selected
            .as_deref()
            .is_some_and(|path| alula_code::LanguageId::detect(path) == alula_code::LanguageId::Go)
        {
            menu = menu.item(
                source_tools::command("menu-interface", tr("查找接口"), "").on_click(cx.listener(
                    move |s, _, _, cx| s.review_symbol(pane, offset, Intent::Interfaces, at, cx),
                )),
            );
        }
        menu
    }
}
