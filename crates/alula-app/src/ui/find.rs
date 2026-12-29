//! File search uses byte positions in the current editor buffer, or the visible
//! projection of a diff. One hit per occurrence, even on the same line.
use super::*;
use alula_platform::i18n::tr;
use gpui_component::input::RopeExt;

// Fold during matching so every returned range still refers to the original
// UTF-8 bytes (e.g. a Kelvin sign and ASCII K have different lengths).
#[derive(Default, Clone)]
pub(super) struct Pattern {
    pub text: SharedString,
    compiled: Option<Arc<regex::Regex>>,
}
impl Pattern {
    pub fn new(text: SharedString, sensitive: bool) -> Self {
        Self::compile(text, sensitive, false, false).unwrap_or_default()
    }
    pub fn compile(
        text: SharedString,
        sensitive: bool,
        word: bool,
        regex: bool,
    ) -> anyhow::Result<Self> {
        let compiled = if text.is_empty() || (sensitive && !word && !regex) {
            None
        } else {
            Some(Arc::new(alula_code::search_pattern(
                &text, sensitive, word, regex,
            )?))
        };
        Ok(Self { text, compiled })
    }
    pub fn hits<'a>(&'a self, line: &'a str) -> impl Iterator<Item = (usize, &'a str)> + 'a {
        self.compiled
            .iter()
            .flat_map(move |re| {
                re.find_iter(line)
                    .filter(|m| !m.is_empty())
                    .map(|m| (m.start(), m.as_str()))
            })
            .chain(
                (self.compiled.is_none() && !self.text.is_empty())
                    .then_some(self.text.as_ref())
                    .into_iter()
                    .flat_map(move |q| line.match_indices(q)),
            )
    }
}
#[derive(Default)]
pub(super) struct Matches {
    pub stale: bool,
    pub query: Pattern,
    error: Option<String>,
    offsets: Vec<usize>,
    // One marker per matching row, paired with its first occurrence.
    markers: Arc<[(usize, usize)]>,
    line_count: usize,
    sides: Vec<(usize, bool, usize)>, // visual row, left, original line number
    current: usize,
}

pub(super) const MARK_WIDTH: f32 = 7.;

// All right-edge indicators use visual rows, including folds and soft wraps.
// Leave room for a three-pixel mark at the end of the viewport.
pub(super) fn mark_y(
    input: Option<&InputState>,
    rows: usize,
    height: Pixels,
) -> impl Fn(usize) -> f32 + '_ {
    let starts = input.map_or(&[][..], |r| r.code_row_starts());
    let total = starts.last().copied().unwrap_or(rows).max(1);
    let extent = (f32::from(height) - 3.).max(0.);
    move |row| {
        let visual = starts.get(row).copied().unwrap_or(row);
        (visual.min(total) as f32 * extent / total as f32).round()
    }
}

pub(super) fn tint(active: bool) -> Hsla {
    if active {
        hsla(0.078, 0.98, 0.53, 0.74)
    } else {
        hsla(0.138, 0.98, 0.52, 0.45)
    }
}

type Highlight = (std::ops::Range<usize>, HighlightStyle);

/// GPUI merges overlapping styles in hash order. Explicitly give the search
/// background priority over a changed word while retaining its syntax color.
pub(super) fn with_match_tints(
    styles: impl Iterator<Item = Highlight>,
    marks: impl Iterator<Item = Highlight>,
) -> Vec<Highlight> {
    let marks: Vec<_> = marks.collect();
    if marks.is_empty() {
        return styles.collect();
    }
    let mut current = 0;
    gpui::combine_highlights(styles, marks.iter().cloned())
        .map(|(span, mut style)| {
            while current < marks.len() && marks[current].0.end <= span.start {
                current += 1;
            }
            if let Some((range, mark)) = marks.get(current)
                && range.contains(&span.start)
            {
                style.background_color = mark.background_color;
            }
            (span, style)
        })
        .collect()
}

impl Matches {
    pub fn first(&mut self) {
        self.current = 0;
    }
    pub fn invalidate(&mut self) {
        self.stale = true;
    }
    pub fn current_offset(&self) -> Option<usize> {
        self.offsets.get(self.current).copied()
    }
    pub fn has_diff_row(&self, visual: usize) -> bool {
        self.markers
            .binary_search_by_key(&visual, |&(row, _)| row)
            .is_ok()
    }

    pub fn diff_styles<'a>(
        &'a self,
        line: &'a alula_code::DiffLine,
        left: bool,
    ) -> impl Iterator<Item = (std::ops::Range<usize>, HighlightStyle)> + 'a {
        let active = self
            .sides
            .get(self.current)
            .is_some_and(|&(_, side, n)| side == left && n == line.number);
        self.query.hits(&line.text).map(move |(i, text)| {
            (
                i..i + text.len(),
                HighlightStyle {
                    background_color: Some(tint(active && self.current_offset() == Some(i))),
                    ..Default::default()
                },
            )
        })
    }
}
impl Workspace {
    pub(super) fn open_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.file_find_visible = true;
        self.scan_matches(cx);
        self.file_find.update(cx, |r, cx| r.focus(w, cx));
        let focus = self.file_find.read(cx).focus_handle(cx);
        w.on_next_frame(move |w, cx| {
            if focus.is_focused(w) {
                w.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
            }
        });
        cx.notify();
    }
    pub(super) fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.file_find_visible = false;
        self.matches = Matches::default();
        if self.is_diff_view() && self.preview_left.is_none() {
            self.focus.focus(w)
        } else {
            self.find_input().update(cx, |r, cx| r.focus(w, cx))
        }
        cx.notify();
    }
    fn find_input(&self) -> &Entity<InputState> {
        if self.editing_conflict {
            &self.editor
        } else {
            &self.reader
        }
    }
    pub(super) fn scan_matches(&mut self, cx: &App) {
        let query = match Pattern::compile(
            self.file_find.read(cx).value(),
            self.settings.file_case_sensitive,
            self.file_word,
            self.file_regex,
        ) {
            Ok(q) => q,
            Err(e) => {
                self.matches = Matches {
                    error: Some(e.to_string()),
                    ..Default::default()
                };
                return;
            }
        };
        let mut result = Matches::default();
        let mut markers = Vec::new();
        if !query.text.is_empty() && self.content_loaded {
            if self.is_diff_view() && self.preview_left.is_none() {
                result.line_count = self.display.rows.len();
                for (visual, &(index, side)) in self.display.rows.iter().enumerate() {
                    let previous = result.offsets.len();
                    let row = &self.rows[index];
                    for (left, line) in [(true, &row.old), (false, &row.new)] {
                        if let Some(l) = line
                            && side.is_none_or(|s| s == left)
                        {
                            for (byte, _) in query.hits(&l.text) {
                                result.offsets.push(byte);
                                result.sides.push((visual, left, l.number));
                            }
                        }
                    }
                    if result.offsets.len() > previous {
                        markers.push((visual, previous));
                    }
                }
            } else {
                let input = self.find_input().read(cx);
                let value = input.value();
                result.line_count = input.text().lines_len();
                let mut start = 0;
                for (row, line) in value.split_inclusive('\n').enumerate() {
                    let previous = result.offsets.len();
                    let content = line.trim_end_matches(['\r', '\n']);
                    result
                        .offsets
                        .extend(query.hits(content).map(|(i, _)| start + i));
                    if result.offsets.len() > previous {
                        markers.push((row, previous));
                    }
                    start += line.len();
                }
                let at = result.offsets.partition_point(|&i| i < input.cursor());
                if at < result.offsets.len() {
                    result.current = at;
                }
            }
        }
        result.markers = markers.into();
        result.query = query;
        self.matches = result;
    }
    pub(super) fn show_match(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(offset) = self.matches.current_offset() {
            if let Some(&(row, left, _)) = self.matches.sides.get(self.matches.current) {
                self.diff_scroll.scroll_to_item(
                    self.display.match_row(row, left, offset),
                    ScrollStrategy::Center,
                );
                if !self.soft_wrap
                    && let Some(&(index, _)) = self.display.rows.get(row)
                {
                    let diff = &self.rows[index];
                    if let Some(line) = if left { &diff.old } else { &diff.new } {
                        self.display.reveal_column(
                            &line.text,
                            offset,
                            self.settings.font_size,
                            w,
                            cx,
                        );
                    }
                }
            } else {
                let input = self.find_input().clone();
                let pos = input.read(cx).text().offset_to_position(offset);
                input.update(cx, |r, cx| {
                    if !self.editing_conflict {
                        self.viewport.reveal(false, r, Some(r.scroll_top()));
                    }
                    r.set_cursor_position(pos, w, cx)
                });
            }
        }
        self.file_find.update(cx, |r, cx| r.focus(w, cx));
        cx.notify();
    }
    pub(super) fn find_in_file(&mut self, next: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.file_find_visible || self.matches.stale {
            self.open_find(w, cx);
        }
        let len = self.matches.offsets.len();
        if len > 0 {
            self.matches.current = (self.matches.current + if next { 1 } else { len - 1 }) % len;
        }
        // Only explicit next/previous commands create stops. Incremental
        // matches while typing in the search field are transient.
        let from = self.reader.read(cx).cursor();
        self.show_match(w, cx);
        self.record_reader_move(false, from, cx);
    }
    pub(super) fn find_marks(&self, header: Pixels) -> Option<AnyElement> {
        let words = !self.file_find_visible;
        let marks = if words {
            self.words.marks.clone()
        } else {
            self.matches.markers.clone()
        };
        if marks.is_empty() {
            return None;
        }
        let reader = (words || self.page == Page::Code && !self.editing_conflict)
            .then(|| self.reader.clone());
        let active = marks
            .partition_point(|&(_, first)| first <= self.matches.current)
            .saturating_sub(1);
        let mut total = self.matches.line_count.max(1);
        let mut active_row = marks[active].0;
        let marks = if !words && !self.matches.sides.is_empty() && self.display.row_count() != total
        {
            total = self.display.row_count().max(1);
            let index = self.matches.current;
            let (visual, left, _) = self.matches.sides[index];
            active_row = self
                .display
                .match_row(visual, left, self.matches.offsets[index]);
            marks
                .iter()
                .map(|&(visual, i)| (self.display.wrapped_row(visual), i))
                .collect::<Arc<[_]>>()
        } else {
            marks
        };
        let count = marks.len();
        Some(
            div()
                .absolute()
                .top(header)
                .bottom_0()
                .right_0()
                .w(px(MARK_WIDTH))
                .debug_selector(move || {
                    if words {
                        format!("word-marks-{count}")
                    } else {
                        "find-marks".into()
                    }
                })
                .child(
                    canvas(
                        |_, _, _| (),
                        move |rect, _, w, cx| {
                            let input = reader.as_ref().map(|r| r.read(cx));
                            let rows = if words {
                                input.map_or(total, |r| r.text().lines_len())
                            } else {
                                total
                            };
                            let y = mark_y(input, rows, rect.size.height);
                            let color = if words {
                                cx.theme().primary.opacity(0.62)
                            } else {
                                tint(false).opacity(0.9)
                            };
                            let mut i = 0;
                            // Dense matches, even in large files, cost at most one quad per pixel.
                            while i < marks.len() {
                                let top = y(marks[i].0);
                                w.paint_quad(fill(
                                    Bounds::new(
                                        point(rect.left(), rect.top() + px(top)),
                                        size(rect.size.width, px(2.)),
                                    ),
                                    color,
                                ));
                                i += marks[i..].partition_point(|&(row, _)| y(row) <= top);
                            }
                            if words {
                                return;
                            }
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(rect.left(), rect.top() + px(y(active_row))),
                                    size(rect.size.width, px(3.)),
                                ),
                                tint(true).opacity(1.),
                            ));
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }
    pub(super) fn file_find_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let total = self.matches.offsets.len();
        let n = if total == 0 {
            0
        } else {
            self.matches.current + 1
        };
        let count = if self.matches.error.is_some() {
            tr("正则无效").into()
        } else if self.matches.query.text.is_empty() {
            String::new()
        } else if total == 0 {
            tr("无匹配").into()
        } else {
            format!("{n} / {total}")
        };
        div()
            .flex()
            .gap_1()
            .p_2()
            .items_center()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&self.file_find).small().cleanable(true)),
            )
            .child(
                Button::new("file-find-case")
                    .debug_selector(|| "file-find-case".into())
                    .small()
                    .ghost()
                    .label("Aa")
                    .tooltip(tr("区分大小写"))
                    .selected(self.settings.file_case_sensitive)
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.settings.file_case_sensitive = !s.settings.file_case_sensitive;
                        s.save_settings();
                        s.scan_matches(cx);
                        s.show_match(w, cx);
                    })),
            )
            .children(
                [
                    (
                        "file-find-word",
                        tr("全词"),
                        tr("只匹配完整单词"),
                        self.file_word,
                    ),
                    (
                        "file-find-regex",
                        ".*",
                        tr("正则表达式 · 按行匹配"),
                        self.file_regex,
                    ),
                ]
                .map(|(id, label, tip, selected)| {
                    Button::new(id)
                        .debug_selector(|| id.into())
                        .small()
                        .ghost()
                        .label(label)
                        .tooltip(tip)
                        .selected(selected)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if id == "file-find-word" {
                                s.file_word = !s.file_word;
                            } else {
                                s.file_regex = !s.file_regex;
                            }
                            s.scan_matches(cx);
                            s.show_match(w, cx);
                        }))
                }),
            )
            .child(
                div()
                    .debug_selector(|| format!("find-count-{n}-{total}"))
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(count)
                    .id("find-count")
                    .when_some(self.matches.error.clone(), |d, error| {
                        d.debug_selector(|| "find-pattern-error".into())
                            .text_color(cx.theme().danger)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(error.clone()).build(w, cx)
                            })
                    }),
            )
            .children(
                [
                    ("file-find-prev", tr("上一个"), false),
                    ("file-find-next", tr("下一个"), true),
                ]
                .map(|(id, label, next)| {
                    Button::new(id)
                        .debug_selector(|| id.into())
                        .small()
                        .label(label)
                        .disabled(total == 0)
                        .on_click(cx.listener(move |s, _, w, cx| s.find_in_file(next, w, cx)))
                }),
            )
            .child(
                Button::new("file-find-close")
                    .debug_selector(|| "file-find-close".into())
                    .small()
                    .label(tr("关闭"))
                    .on_click(cx.listener(|s, _, w, cx| s.close_find(w, cx))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Pattern;
    #[test]
    fn folded_search_preserves_original_utf8_offsets_and_literal_punctuation() {
        let q = Pattern::new("k.".into(), false);
        assert_eq!(
            q.hits("K. Kx k.").collect::<Vec<_>>(),
            [(0, "K."), (8, "k.")]
        );
        assert_eq!(
            Pattern::new("k.".into(), true)
                .hits("K. Kx k.")
                .collect::<Vec<_>>(),
            [(8, "k.")]
        );
    }
    #[test]
    fn all_diff_hits_take_precedence_over_changed_words_and_keep_syntax_colors() {
        use super::{Matches, tint, with_match_tints};
        use gpui::{HighlightStyle, hsla};
        let line = alula_code::diff("", "token token\n")[0]
            .new
            .clone()
            .unwrap();
        let matches = Matches {
            query: Pattern::compile("tok.n".into(), true, true, true).unwrap(),
            offsets: vec![0, 6],
            current: 1,
            sides: vec![(0, false, 1); 2],
            ..Default::default()
        };
        let syntax = hsla(0.2, 0.6, 0.4, 1.);
        let changed = hsla(0.3, 0.5, 0.4, 0.2);
        let style = HighlightStyle {
            color: Some(syntax),
            background_color: Some(changed),
            ..Default::default()
        };
        for left in [false, true] {
            let runs = with_match_tints(
                std::iter::once((0..line.text.len(), style)),
                matches.diff_styles(&line, left),
            );
            assert_eq!(runs.len(), 3);
            assert_eq!(runs[0].1.background_color, Some(tint(false)));
            assert_eq!(runs[1].1.background_color, Some(changed));
            assert_eq!(runs[2].1.background_color, Some(tint(!left)));
            assert!(runs.iter().all(|(_, style)| style.color == Some(syntax)));
        }
    }
}
