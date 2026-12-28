//! File navigation uses the workspace inventory. It never reads source files
//! or mutates the project search query, preview or code index.
use super::*;
use alula_platform::i18n::tr;
use std::{cmp::Reverse, ops::Range};

pub(super) struct Picker {
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
    restore: Option<FocusHandle>,
    files: Arc<Vec<PathBuf>>,
    query: String,
    rows: Vec<usize>,
    recent: bool,
    pending: Option<Task<()>>,
    confirm: bool,
    picked: usize,
    scroll: UniformListScrollHandle,
}

impl Picker {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder(tr("输入文件名、路径或缩写…")));
        let subscription = cx.subscribe_in(&input, w, |s, _, event, w, cx| {
            if s.overlay == Overlay::QuickOpen && matches!(event, InputEvent::Change) {
                s.filter_quick_open(w, cx);
                cx.notify();
            }
        });
        Self {
            input,
            _subscription: subscription,
            restore: None,
            files: Arc::default(),
            query: String::new(),
            rows: vec![],
            recent: false,
            pending: None,
            confirm: false,
            picked: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub(super) fn dismiss(&mut self, w: &mut Window) {
        self.pending = None;
        self.files = Arc::default();
        self.rows = Vec::new();
        if let Some(handle) = self.restore.take() {
            handle.focus(w);
        }
    }
}

// Each input character matches one character in the original string. Report
// byte ranges only for visible rows, keeping the full inventory pass cheap.
fn subsequence(text: &str, query: &str, mut mark: impl FnMut(Range<usize>)) -> Option<i64> {
    let mut pattern = query.chars();
    let mut next = pattern.next()?;
    let mut score = 0;
    let mut prev = None;
    let mut previous_hit = None;
    for (i, ch) in text.char_indices() {
        let before = prev.replace(ch);
        if ch.to_lowercase().next() != Some(next) {
            continue;
        }
        if i == 0 {
            score += 32;
        } else if before
            .is_some_and(|p| !p.is_alphanumeric() || (p.is_lowercase() && ch.is_uppercase()))
        {
            score += 18;
        }
        if previous_hit == Some(i) {
            score += 12;
        }
        let end = i + ch.len_utf8();
        previous_hit = Some(end);
        mark(i..end);
        let Some(n) = pattern.next() else {
            return Some(score - end as i64);
        };
        next = n;
    }
    None
}

fn ranked(files: &[PathBuf], query: &str) -> Vec<usize> {
    let mut matches = Vec::new();
    for (i, path) in files.iter().enumerate() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (kind, score) = if let Some(score) = subsequence(&name, query, |_| {}) {
            (if name.len() == query.len() { 0 } else { 1 }, score)
        } else if let Some(score) = subsequence(&path.to_string_lossy(), query, |_| {}) {
            let exact = path.to_string_lossy().eq_ignore_ascii_case(query);
            (if exact { 0 } else { 2 }, score)
        } else {
            continue;
        };
        matches.push((kind, Reverse(score), i));
    }
    // The project inventory is path-sorted, including duplicate basenames.
    matches.sort_unstable();
    matches.into_iter().map(|(_, _, i)| i).collect()
}

impl Workspace {
    pub(super) fn show_quick_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == Overlay::None && self.dialog == Dialog::None {
            self.show_overlay(Overlay::QuickOpen, w, cx);
        }
    }

    pub(super) fn start_quick_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.quick.restore = w.focused(cx).or_else(|| Some(self.focus.clone()));
        self.quick.input.update(cx, |field, cx| {
            field.set_value("", w, cx);
            field.focus(w, cx);
        });
        self.filter_quick_open(w, cx);
    }

    fn filter_quick_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let query = self
            .path_filter(&self.quick.input.read(cx).value())
            .replace('\\', "/");
        let picker = &mut self.quick;
        picker.files = self.files.clone();
        picker.query = query;
        picker.recent = false;
        // Dropping the previous task cancels delivery, including queued Enter.
        picker.pending = None;
        picker.confirm = false;
        picker.rows = if picker.query.is_empty() {
            let recent: Vec<_> = self
                .reading
                .tabs
                .recent()
                .iter()
                .filter_map(|path| self.files.binary_search(path).ok())
                .collect();
            if recent.is_empty() {
                (0..self.files.len()).collect()
            } else {
                picker.recent = true;
                recent
            }
        } else if self.files.len() <= 4096 {
            ranked(&self.files, &picker.query)
        } else {
            let files = self.files.clone();
            let query = picker.query.clone();
            let work = cx.background_executor().spawn(async move {
                let rows = ranked(&files, &query);
                (files, rows)
            });
            picker.pending = Some(cx.spawn_in(w, async move |weak, cx| {
                let (files, rows) = work.await;
                let _ = weak.update_in(cx, |s, w, cx| {
                    if s.overlay != Overlay::QuickOpen || !Arc::ptr_eq(&s.files, &files) {
                        return;
                    }
                    s.quick.pending = None;
                    s.quick.rows = rows;
                    s.quick.picked = s.quick.picked.min(s.quick.rows.len().saturating_sub(1));
                    s.quick
                        .scroll
                        .scroll_to_item(s.quick.picked, ScrollStrategy::Center);
                    if s.quick.confirm {
                        s.choose_quick_file(s.quick.picked, w, cx);
                    }
                    cx.notify();
                });
            }));
            vec![]
        };
        picker.picked = 0;
        picker.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn choose_quick_file(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !Arc::ptr_eq(&self.files, &self.quick.files) {
            self.filter_quick_open(w, cx);
            cx.notify();
            return;
        }
        let Some(&index) = self.quick.rows.get(i) else {
            return;
        };
        let path = self.files[index].clone();
        self.close_overlay(w, cx);
        self.terminal_maximized = false;
        self.focus.focus(w);
        if self.page == Page::Code {
            self.open_from_tree(path, true, cx);
        } else if self.editing_conflict {
            self.open_merge_tab(path, None, cx);
        } else {
            self.open_worktree_line(path, None, cx);
        }
    }

    pub(super) fn quick_open_key(
        &mut self,
        event: &KeystrokeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers != Modifiers::default()
            || !matches!(
                key,
                "escape" | "enter" | "up" | "down" | "home" | "end" | "pageup" | "pagedown"
            )
        {
            return false;
        }
        let picker = &mut self.quick;
        let i = picker.picked;
        let last = if picker.pending.is_some() {
            picker.files.len()
        } else {
            picker.rows.len()
        }
        .saturating_sub(1);
        match key {
            "escape" => self.close_overlay(w, cx),
            "enter" if picker.pending.is_some() => picker.confirm = true,
            "enter" => self.choose_quick_file(i, w, cx),
            _ => {
                picker.picked = match key {
                    "home" => 0,
                    "end" => last,
                    "up" => i.saturating_sub(1),
                    "down" => (i + 1).min(last),
                    "pageup" => i.saturating_sub(8),
                    _ => (i + 8).min(last),
                };
                picker
                    .scroll
                    .scroll_to_item(picker.picked, ScrollStrategy::Center);
            }
        }
        true
    }

    pub(super) fn tree_filter_key(
        &mut self,
        event: &KeystrokeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers != Modifiers::default()
            || !matches!(key, "escape" | "enter" | "up" | "down")
            || !self.filter.read(cx).focus_handle(cx).is_focused(w)
            || self.filter.read(cx).value().is_empty()
        {
            return false;
        }
        if key == "escape" {
            self.filter.update(cx, |s, cx| s.set_value("", w, cx));
            return true;
        }
        let Some(i) = self.filter_cursor.filter(|&i| i < self.tree.len()) else {
            return true;
        };
        if key == "enter" {
            if let Some(row) = self.tree.get(i).filter(|row| !row.directory) {
                self.open_from_tree(row.path.clone(), true, cx);
                self.focus.focus(w);
            }
        } else {
            let next = if key == "up" {
                (0..i).rev().find(|&j| !self.tree[j].directory)
            } else {
                (i + 1..self.tree.len()).find(|&j| !self.tree[j].directory)
            }
            .unwrap_or(i);
            self.filter_cursor = Some(next);
            self.reading
                .tree_scroll
                .scroll_to_item(next, ScrollStrategy::Center);
        }
        true
    }

    pub(super) fn quick_open_view(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !Arc::ptr_eq(&self.quick.files, &self.files) {
            self.filter_quick_open(w, cx);
        }
        let picker = &self.quick;
        let count = picker.rows.len();
        let title = if picker.recent {
            tr("最近打开")
        } else if picker.query.is_empty() {
            tr("项目文件")
        } else {
            tr("匹配文件")
        };
        let card = popover_card(cx)
            .debug_selector(|| "quick-open-card".into())
            .w(px(620.))
            .h(px(442.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "quick-open-input".into())
                            .child(Input::new(&picker.input).cleanable(true)),
                    )
                    .child(
                        Button::new("close-quick-open")
                            .icon(IconName::Close)
                            .tooltip(tr("关闭快速打开 (Esc)"))
                            .ghost()
                            .small()
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    ),
            )
            .child(
                div()
                    .px_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .debug_selector(|| format!("quick-open-count-{count}"))
                            .child(
                                div()
                                    .when(picker.recent, |d| {
                                        d.debug_selector(|| "quick-open-recent".into())
                                    })
                                    .child(format!("{title}  {count}")),
                            ),
                    )
                    .child(tr("↑ ↓  选择     ↵  打开     Esc  取消")),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .debug_selector(|| "quick-list".into())
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(count == 0, |d| {
                        d.flex().items_center().justify_center().child(
                            div()
                                .debug_selector(|| "quick-open-empty".into())
                                .text_color(cx.theme().muted_foreground)
                                .child(if picker.pending.is_some() {
                                    tr("正在匹配文件…")
                                } else if self.root.is_none() {
                                    tr("打开项目后可快速查找文件")
                                } else if self.files.is_empty() {
                                    tr("项目中暂无文件")
                                } else {
                                    tr("没有匹配的文件")
                                }),
                        )
                    })
                    .when(count != 0, |d| {
                        d.child(
                            uniform_list(
                                "quick-results",
                                count,
                                cx.processor(|s, range: Range<usize>, _, cx| {
                                    range.filter_map(|i| s.quick_open_row(i, cx)).collect()
                                }),
                            )
                            .track_scroll(picker.scroll.clone())
                            .size_full(),
                        )
                    }),
            );
        self.sheet(card.into_any_element(), cx)
    }

    fn quick_open_row(&self, i: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let path = self.quick.files.get(*self.quick.rows.get(i)?)?;
        let selected = self.quick.picked == i;
        let name = path.file_name()?.to_string_lossy();
        let folder = path.parent()?.to_string_lossy();
        let tooltip = path.display().to_string();
        let mut marks = Vec::new();
        let style = HighlightStyle {
            color: Some(cx.theme().primary),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        if subsequence(&name, &self.quick.query, |range| marks.push((range, style))).is_none() {
            marks.clear();
        }
        let title = StyledText::new(name.into_owned()).with_highlights(marks);
        Some(
            div()
                .id(("quick-result", i))
                .debug_selector(|| format!("quick-result-{i}"))
                .w_full()
                .h(px(40.))
                .flex()
                .items_center()
                .px_4()
                .gap_2()
                .cursor_pointer()
                .when(selected, |d| d.bg(cx.theme().primary.opacity(0.12)))
                .when(!selected, |d| d.hover(|d| d.bg(cx.theme().accent)))
                .child(tabs::badge(path, cx))
                .child(
                    div()
                        .when(selected, |d| {
                            d.debug_selector(|| format!("quick-picked-{i}"))
                        })
                        .max_w(relative(0.62))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(folder.into_owned()),
                )
                .when(selected, |d| {
                    d.child(div().text_color(cx.theme().primary).child("↵"))
                })
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                })
                .on_click(cx.listener(move |s, _, w, cx| s.choose_quick_file(i, w, cx)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, PathBuf, TabOpen, ranked, subsequence};

    #[test]
    fn exact_names_prefixes_and_camel_case_rank_above_incidental_path_hits() {
        let paths = [
            "api/InVoiceService.java",
            "api/Invs",
            "invs/Bar.rs",
            "misc/PinVs.txt",
        ]
        .map(PathBuf::from);
        assert_eq!(ranked(&paths, "invs"), vec![1, 0, 3, 2]);
        assert_eq!(ranked(&paths, "api/invs"), vec![1, 0]);
        let mut marks = vec![];
        assert!(subsequence("订单Index.rs", "单i", |range| marks.push(range)).is_some());
        assert_eq!(marks, [3..6, 6..7]);
    }

    #[test]
    fn recent_is_bounded_and_local_even_after_preview_replacement_and_rename() {
        let mut tabs = crate::tabs::Tabs::default();
        for i in 0..40 {
            tabs.open(Path::new(&format!("src/{i}")), TabOpen::Preview);
        }
        tabs.rename(Path::new("src/39"), Path::new("new.rs"));
        tabs.open(Path::new("src/38"), TabOpen::Keep);
        tabs.open(Path::new("/external/dependency.rs"), TabOpen::Keep);
        assert_eq!(tabs.recent().len(), 32);
        assert_eq!(
            &tabs.recent()[..3],
            &["src/38", "new.rs", "src/37"].map(PathBuf::from)
        );
    }
}
