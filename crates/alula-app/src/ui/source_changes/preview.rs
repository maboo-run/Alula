use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::scroll::{Scrollbar, ScrollbarShow};
use std::{cell::OnceCell, ops::Range, rc::Rc};
use unicode_width::UnicodeWidthStr;

fn split_line(line: &str) -> (&str, &'static str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, " ↵")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, " ⏎")
    } else {
        (line, tr(" 末行无换行"))
    }
}

struct WordChanges {
    sides: [Vec<Range<usize>>; 2],
    ending: bool,
}

impl WordChanges {
    fn new(old: &str, new: &str) -> Self {
        let (before, old_end) = split_line(old);
        let (after, new_end) = split_line(new);
        let (left, right) = alula_code::diff_word_spans(before, after);
        Self {
            sides: [left, right],
            ending: old_end != new_end,
        }
    }
}

// Each tab is displayed as four spaces. Walk the sorted byte offsets once,
// without changing the text used to compare or roll back a hunk.
fn display_ranges<'a>(
    body: &'a str,
    spans: &'a [Range<usize>],
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut tabs = body.match_indices('\t').peekable();
    let mut extra = 0;
    let mut offset = move |byte| {
        while tabs.next_if(|(at, _)| *at < byte).is_some() {
            extra += 3;
        }
        byte + extra
    };
    spans.iter().map(move |r| offset(r.start)..offset(r.end))
}

pub(super) struct Preview {
    pub index: usize,
    pub anchor: usize,
    removed: usize,
    lines: Arc<Vec<Range<usize>>>,
    pairs: Rc<[OnceCell<WordChanges>]>,
    widest: usize,
    scroll: UniformListScrollHandle,
}

impl Preview {
    pub const SAMPLE_ROWS: usize = 3;
    // Keep offsets for just the open block. A large deletion can then be
    // inspected in full without shaping thousands of off-screen lines.
    pub fn new(state: &Changes, index: usize, anchor: usize) -> Self {
        Self::build(state, index, anchor, None)
    }

    pub fn for_mark(state: &mut Changes, index: usize, row: usize, offset: usize) -> Self {
        let block = &state.diff.blocks[index];
        let skip = row - block.rows.start;
        // Red/green tails have only one side. The current buffer already has
        // a line index. Grow the old side's index only as far as requested.
        let before = if skip == 0 {
            block.old.start
        } else if skip >= block.removed {
            block.old.end
        } else {
            let rows = &mut state.sampled_rows;
            if rows.first() != Some(&block.old.start) {
                rows.clear();
                rows.push(block.old.start);
            }
            if rows.len() <= skip {
                let start = rows[rows.len() - 1];
                let old = state.before.as_ref().map_or("", SharedString::as_str);
                let count = skip + 1 - rows.len();
                rows.extend(
                    old[start..block.old.end]
                        .match_indices('\n')
                        .take(count)
                        .map(|(i, _)| start + i + 1),
                );
            }
            rows[skip]
        };
        let after = offset.clamp(block.new.start, block.new.end);
        Self::build(state, index, row, Some((before, after)))
    }

    fn build(state: &Changes, index: usize, anchor: usize, sample: Option<(usize, usize)>) -> Self {
        let block = &state.diff.blocks[index];
        let old = state.before.as_ref().map_or("", SharedString::as_str);
        let mut before = block.old.clone();
        let mut after = block.new.clone();
        if let Some((left, right)) = sample {
            before.start = left;
            after.start = right;
        }
        let limit = if sample.is_some() {
            Self::SAMPLE_ROWS
        } else {
            usize::MAX
        };
        let mut lines = Vec::with_capacity(block.removed.min(limit) + block.added.min(limit));
        let mut widest = 0;
        let mut width = 0;
        let mut removed = 0;
        for (added, text, range) in [(false, old, before), (true, state.current.as_str(), after)] {
            let mut offset = range.start;
            // Hovering over a whole new file must not index or shape the entire file.
            let text = &text[range];
            let text = if sample.is_some() {
                &text[..text.floor_char_boundary(2048)]
            } else {
                text
            };
            for line in text.split_inclusive('\n').take(limit) {
                let columns = line.width()
                    + 3 * line.matches('\t').count()
                    + if line.ends_with('\n') { 1 } else { 10 };
                if columns > width {
                    width = columns;
                    widest = lines.len();
                }
                lines.push(offset..offset + line.len());
                offset += line.len();
            }
            if !added {
                removed = lines.len();
            }
        }
        let paired = removed.min(lines.len() - removed);
        Self {
            index,
            anchor,
            removed,
            lines: Arc::new(lines),
            pairs: (0..paired).map(|_| OnceCell::new()).collect(),
            widest,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn list(&self, state: &Changes, compact: bool, cx: &App) -> Div {
        let lines = self.lines.clone();
        let pairs = self.pairs.clone();
        let old = state.before.clone().unwrap_or_default();
        let new = state.current.clone();
        let removed = self.removed;
        let rows = move |range: Range<usize>, cx: &App| {
            range
                .map(|i| {
                    let added = i >= removed;
                    let text = if added { &new } else { &old };
                    let line = &text[lines[i].clone()];
                    let (sign, color) = if added {
                        ("+", cx.theme().success)
                    } else {
                        ("−", cx.theme().danger)
                    };
                    let (body, mut end) = split_line(line);
                    if compact && !line.ends_with('\n') && lines[i].end < text.len() {
                        end = "…";
                    }
                    // The preview stacks all removals above all additions. Pair them
                    // by their position within each half, as in the side-by-side diff.
                    let row = if added { i - removed } else { i };
                    let pair = pairs.get(row).map(|cell| {
                        cell.get_or_init(|| {
                            WordChanges::new(
                                &old[lines[row].clone()],
                                &new[lines[removed + row].clone()],
                            )
                        })
                    });
                    let whole = 0..body.len();
                    let spans = match pair {
                        Some(changes) => changes.sides[usize::from(added)].as_slice(),
                        None if !body.is_empty() => std::slice::from_ref(&whole),
                        None => &[],
                    };
                    let tint = crate::palette::diff_word_tint(!added);
                    let highlights = display_ranges(body, spans).map(|r| {
                        (
                            r,
                            HighlightStyle {
                                background_color: Some(tint),
                                ..Default::default()
                            },
                        )
                    });
                    let styled =
                        StyledText::new(body.replace('\t', "    ")).with_highlights(highlights);
                    div()
                        .when(compact, |d| {
                            let side = if added { "new" } else { "old" };
                            d.debug_selector(|| format!("change-mark-{side}-{body}"))
                                .overflow_hidden()
                        })
                        .when(!compact, |d| {
                            d.debug_selector(move || format!("change-line-{i}"))
                        })
                        .h(px(21.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .bg(color.opacity(if cx.theme().is_dark() { 0.16 } else { 0.1 }))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(13.))
                        .whitespace_nowrap()
                        .child(div().flex_shrink_0().text_color(color).child(sign))
                        .child(
                            div()
                                .flex_shrink_0()
                                .when(!spans.is_empty(), |d| {
                                    d.debug_selector(move || format!("change-words-{i}"))
                                })
                                .child(styled),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .when(pair.is_some_and(|p| p.ending), |d| {
                                    d.bg(tint)
                                        .debug_selector(move || format!("change-ending-{i}"))
                                })
                                .child(end),
                        )
                })
                .collect::<Vec<_>>()
        };
        if compact {
            return div().children(rows(0..self.lines.len(), cx));
        }
        let list = uniform_list("change-lines", self.lines.len(), move |range, _, cx| {
            rows(range, cx)
        })
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(Some(self.widest))
        .track_scroll(self.scroll.clone())
        .size_full();
        div()
            .debug_selector(|| "change-preview".into())
            .relative()
            .overflow_hidden()
            .h(px(21. * self.lines.len().min(9) as f32))
            .child(list)
            .child(
                Scrollbar::new(&self.scroll)
                    .id("change-scroll")
                    .scrollbar_show(ScrollbarShow::Hover),
            )
    }

    pub fn mark_card(&self, state: &Changes, cx: &App) -> Div {
        let block = &state.diff.blocks[self.index];
        let row = self.anchor + 1;
        let summary = tf!(
            "第 {row} 行  ·  −{}  +{}",
            "Line {row}  ·  −{}  +{}",
            block.removed,
            block.added
        );
        popover_card(cx)
            .debug_selector(|| "change-mark-preview".into())
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .h(px(28.))
                    .gap_2()
                    .text_xs()
                    .child(div().flex_1().min_w_0().truncate().child(summary))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("点击标记跳转")),
                    ),
            )
            .child(self.list(state, true, cx))
    }
}

impl Workspace {
    pub(in crate::ui) fn source_change_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let state = &self.source_changes;
        let preview = state.preview.as_ref()?;
        let index = preview.index;
        let block = state.diff.blocks.get(index)?;
        if !self.changes_visible() {
            return None;
        }
        let count = state.diff.blocks.len();
        let new_file = state.new_file && !self.tools.modified;
        let base = if new_file {
            tr("新文件")
        } else if state.original.is_some() {
            tr("HEAD → 当前")
        } else {
            tr("已保存 → 当前")
        };
        let label = if block.removed == 0 {
            tr("新增")
        } else if block.added == 0 {
            tr("已删除")
        } else {
            tr("修改")
        };
        let button = |id: &'static str, icon: IconName| {
            Button::new(id)
                .debug_selector(move || id.into())
                .small()
                .ghost()
                .icon(icon)
        };
        let previous = button("change-previous", IconName::ArrowUp)
            .tooltip(
                self.shortcut_runtime
                    .hint("previousDifference", tr("上一处改动")),
            )
            .disabled(count < 2)
            .on_click(cx.listener(|s, _, w, cx| s.move_source_change(false, w, cx)));
        let next = button("change-next", IconName::ArrowDown)
            .tooltip(
                self.shortcut_runtime
                    .hint("nextDifference", tr("下一处改动")),
            )
            .disabled(count < 2)
            .on_click(cx.listener(|s, _, w, cx| s.move_source_change(true, w, cx)));
        let restore = button("change-rollback", IconName::Undo2)
            .label(if state.check.is_some() {
                tr("检查中…")
            } else {
                tr("回滚此处")
            })
            .disabled(!self.can_restore_change() || state.check.is_some())
            .tooltip(if new_file {
                tr("新文件没有可恢复的旧版本")
            } else if self.tools.disk.has_notice() {
                tr("请先处理磁盘文件的变化")
            } else {
                tr("只修改当前编辑内容，可撤销。暂存区保持不变")
            })
            .on_click(cx.listener(|s, _, w, cx| s.restore_source_change(w, cx)));
        let close = button("change-close", IconName::Close)
            .tooltip(tr("关闭  Esc"))
            .on_click(cx.listener(|s, _, _, cx| s.close_source_change(cx)));
        let bar = div()
            .h(px(36.))
            .flex()
            .items_center()
            .px_1()
            .gap_1()
            .child(previous)
            .child(next)
            .child(div().text_sm().child(format!("{} / {count}", index + 1)))
            .child(div().mx_1().h(px(14.)).w(px(1.)).bg(cx.theme().border))
            .child(div().flex_1().min_w_0().truncate().text_sm().child(format!(
                "{label} · {base}  −{}  +{}",
                block.removed, block.added
            )))
            .child(restore)
            .child(close);
        let card = popover_card(cx)
            .id("source-change")
            .debug_selector(|| "source-change".into())
            .occlude()
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| s.close_source_change(cx)))
            .child(bar)
            .child(preview.list(state, false, cx));
        // Cursor jumps and folds are resolved by the input during layout.
        // Use the same frame's visual rows as the gutter hit boxes.
        let bounds = self.reading.bounds[0].clone();
        let reader = self.reader.clone();
        let anchor = preview.anchor;
        Some(
            canvas(
                move |_, w, cx| {
                    let pane = bounds.get();
                    let input = reader.read(cx);
                    let (scroll, height, _) = input.code_viewport();
                    let starts = input.code_row_starts();
                    let row_y = |i: usize| {
                        let row = starts.get(i).copied().unwrap_or(i);
                        pane.top() + px(viewport::READER_INSET) + height * row as f32 - scroll
                    };
                    let top = row_y(anchor).clamp(pane.top(), pane.bottom());
                    let below = row_y(anchor + 1) + px(4.);
                    let window = w.viewport_size();
                    let width = pane
                        .size
                        .width
                        .clamp(px(374.), px(570.))
                        .min(window.width - px(16.));
                    let mut card = card.w(width).into_any_element();
                    let size = card.layout_as_root(
                        gpui::size(width.into(), AvailableSpace::MinContent),
                        w,
                        cx,
                    );
                    let y = if below + size.height <= pane.bottom() {
                        below
                    } else if top - size.height - px(4.) >= pane.top() {
                        top - size.height - px(4.)
                    } else {
                        // The wrapped row itself can fill the entire pane.
                        pane.bottom() - size.height
                    };
                    let left = (pane.left() + px(2.)).min(window.width - size.width - px(8.));
                    let y = y.min(window.height - size.height - px(8.)).max(px(8.));
                    card.prepaint_at(point(left, y), w, cx);
                    card
                },
                |_, mut card, w, cx| card.paint(w, cx),
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{WordChanges, display_ranges, split_line};

    #[test]
    fn preview_word_spans_follow_git_after_expanding_tabs() {
        let before = "\t标题🦀: old,\tenabled: false,\r\n";
        let after = "\t标题🦀: new,\tenabled: true,\r\n";
        let changes = WordChanges::new(before, after);
        assert!(!changes.ending);
        let git = alula_code::diff(before, after);
        assert_eq!(changes.sides[0], git[0].old.as_ref().unwrap().changed);
        assert_eq!(changes.sides[1], git[0].new.as_ref().unwrap().changed);
        // The Git view groups adjacent punctuation with each whitespace-delimited word.
        for (side, line, words) in [
            (0, before, ["old,", "false,"]),
            (1, after, ["new,", "true,"]),
        ] {
            let body = split_line(line).0;
            let expanded = body.replace('\t', "    ");
            let highlighted: Vec<_> = display_ranges(body, &changes.sides[side])
                .map(|r| &expanded[r])
                .collect();
            assert_eq!(highlighted, words);
        }
        for end in ["\n", ""] {
            let only_end = WordChanges::new("same\r\n", &format!("same{end}"));
            assert!(only_end.ending && only_end.sides.iter().all(Vec::is_empty));
        }
    }
}
