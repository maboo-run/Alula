use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
mod hover;
mod paint;
mod scroll;
mod selection;
mod wrap;
use wrap::Band;

impl Workspace {
    pub(super) fn set_unified(
        &mut self,
        unified: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview_left.take().is_some() {
            self.rendered = None;
        }
        self.unified = unified;
        self.settings.unified_diff = unified;
        self.save_settings();
        self.matches.invalidate();
        self.display
            .project(&self.rows, &self.review.visible, unified);
        self.locate_change(cx);
    }

    pub(super) fn diff_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let (before, after) = match self.page {
            Page::Changes if self.staged => ("HEAD".to_owned(), tr("暂存区").to_owned()),
            Page::Changes => (tr("暂存区").to_owned(), tr("工作树").to_owned()),
            Page::History => (
                self.history
                    .iter()
                    .find(|c| Some(&c.id) == self.selected_commit.as_ref())
                    .and_then(|c| c.parents.first())
                    .map(|id| tf!("父提交  {id:.8}", "Parent  {id:.8}"))
                    .unwrap_or_else(|| tr("初始提交前 · 空树").into()),
                tf!(
                    "提交  {:.8}",
                    "Commit  {:.8}",
                    self.selected_commit.as_deref().unwrap_or_default()
                ),
            ),
            Page::Stashes => (tr("存储前").into(), tr("Stash 快照").into()),
            Page::Compare => match &self.active_compare {
                Some(DiffTarget::Between { old, new }) => {
                    let current = self
                        .snapshot
                        .as_ref()
                        .map(|s| s.branch.as_str())
                        .unwrap_or("HEAD");
                    let (left, right) = self.comparison.sides(current);
                    (
                        format!("{left}  ·  {old:.8}"),
                        format!("{right}  ·  {new:.8}"),
                    )
                }
                _ => (tr("修改前").into(), tr("修改后").into()),
            },
            _ => (tr("修改前").into(), tr("修改后").into()),
        };
        let rows = self.rows.clone();
        self.display
            .cache
            .borrow_mut()
            .begin(&rows, self.settings.font_size, cx.theme());
        let count = self.display.row_count();
        let view = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .h_8()
                    .items_center()
                    .bg(cx.theme().muted)
                    .when(self.unified, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "unified-caption".into())
                                .flex_1()
                                .min_w_0()
                                .pl_3()
                                .truncate()
                                .text_xs()
                                .child(format!("{before}  →  {after}")),
                        )
                    })
                    .children(
                        [(true, before), (false, after)]
                            .into_iter()
                            .map(|(left, label)| {
                                let who = &self.comparison.authors[usize::from(!left)];
                                let side = if left {
                                    tr("变更前")
                                } else {
                                    tr("变更后")
                                };
                                let title = format!("{side}  ·  {label}");
                                let label = format!("{title}  ·  {who}");
                                div()
                                    .when(!self.unified, |d| d.w(relative(0.5)))
                                    .pl_3()
                                    .pr_1()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .when(!self.unified, |d| {
                                        d.child(div().flex_1().min_w_0().truncate().child(title))
                                            .child(
                                                div()
                                                    .max_w(relative(0.40))
                                                    .truncate()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(who.clone()),
                                            )
                                    })
                                    .when(self.unified, |d| d.child(side))
                                    .child(
                                        Button::new(if left {
                                            "snapshot-old"
                                        } else {
                                            "snapshot-new"
                                        })
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Eye)
                                        .debug_selector(|| {
                                            if left {
                                                "snapshot-old".into()
                                            } else {
                                                "snapshot-new".into()
                                            }
                                        })
                                        .tooltip(tf!(
                                            "只读查看「{label}」全文",
                                            "View “{label}” in read-only mode"
                                        ))
                                        .on_click(
                                            cx.listener(move |s, _, w, cx| {
                                                s.preview_diff(Some(left), w, cx)
                                            }),
                                        ),
                                    )
                            }),
                    ),
            )
            .child(
                uniform_list(
                    "diff-rows",
                    count,
                    cx.processor(move |s, range: std::ops::Range<usize>, w, cx| {
                        s.display.clear_layouts();
                        range
                            .map(|i| {
                                let visual = s.display.unwrapped_row(i);
                                let (index, side) = s.display.rows[visual];
                                let row = &rows[index];
                                let changed = s.review.visible[index];
                                let block = s.review.blocks[index];
                                let checked = block.is_some_and(|b| s.selected_hunks.contains(&b));
                                let focused = block == Some(s.change_index);
                                let edge = cx.theme().primary;
                                let cells = s.display.paint_cells(
                                    s.display.band(row, i, side, changed),
                                    s.settings.font_size,
                                    s.file_find_visible.then_some(&s.matches),
                                    w,
                                    cx,
                                );
                                div()
                                    .debug_selector(|| format!("diff-{i}"))
                                    .id(("diff", i))
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .h(px(s.settings.font_size + 9.))
                                    .relative()
                                    .children(cells)
                                    .when(checked || focused, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(px(if checked { 6. } else { 3. }))
                                                .bg(if checked {
                                                    edge
                                                } else {
                                                    edge.opacity(0.55)
                                                }),
                                        )
                                    })
                                    .when(block.is_some(), |d| d.cursor_pointer())
                                    .on_click(cx.listener(move |s, ev: &ClickEvent, _, cx| {
                                        if s.display.selection.has_text() {
                                            return;
                                        }
                                        if ev.click_count() == 2
                                            && s.display.selected_line.get().is_some()
                                            && let Some(path) = s.selected.clone()
                                        {
                                            s.open_diff_row(path, index, cx);
                                        } else if let Some(b) = block {
                                            s.change_index = b;
                                            if ev.modifiers().secondary() && s.writable_hunks() {
                                                s.toggle_hunk();
                                            }
                                            cx.notify();
                                        }
                                    }))
                                    .when(
                                        s.motion.emphasis > 0. && s.motion.diff_row == Some(index),
                                        |d| {
                                            d.child(
                                                div().absolute().inset_0().bg(cx
                                                    .theme()
                                                    .primary
                                                    .opacity(0.25 * s.motion.emphasis)),
                                            )
                                        },
                                    )
                            })
                            .collect()
                    }),
                )
                .track_scroll(self.diff_scroll.clone())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        let top = s.diff_scroll.0.borrow().base_handle.bounds().top();
                        if e.position.y >= top + px(s.settings.font_size + 9.) * count
                            && s.display.cancel_selection()
                        {
                            cx.notify();
                        }
                    }),
                )
                .w_full()
                .min_w_0()
                .flex_1(),
            )
            .child(
                canvas(
                    |rect, w, _| w.insert_hitbox(rect, HitboxBehavior::Normal),
                    move |_, hit, w, _| symbol_hover::install(view, hit, w),
                )
                .absolute()
                .top(px(32.))
                .bottom_0()
                .left_0()
                .right_0(),
            )
            .children(self.find_marks(px(32.)))
            .child(
                self.display
                    .scroll_layer(self.settings.font_size, px(32.), &self.diff_scroll),
            )
            .into_any_element()
    }
}
pub(super) fn change_background(left: bool) -> Hsla {
    if left {
        hsla(0., 0.55, 0.35, 0.16)
    } else {
        hsla(0.38, 0.5, 0.35, 0.16)
    }
}
impl Display {
    fn number_width(&self, font: f32) -> f32 {
        let digits = self.max_line.max(1).ilog10() + 1;
        let columns = if self.unified { 2 * digits + 3 } else { digits };
        (columns as f32 * font * 0.64 + 10.).ceil()
    }
    fn gutter_width(&self, font: f32) -> f32 {
        self.number_width(font)
            + if self.authors.is_some() {
                gutter::author_width(font)
            } else {
                0.
            }
    }
    pub fn cells(
        &self,
        row: &DiffRow,
        side: Option<bool>,
        font: f32,
        visual: usize,
        w: &Window,
        cx: &mut Context<Workspace>,
    ) -> Vec<AnyElement> {
        self.paint_cells(
            Band {
                visual,
                row,
                side,
                changed: row.kind != alula_code::DiffKind::Equal,
                spans: None,
                continuation: false,
            },
            font,
            None,
            w,
            cx,
        )
    }
    fn paint_cells(
        &self,
        band: Band<'_>,
        font: f32,
        matches: Option<&find::Matches>,
        w: &Window,
        cx: &mut Context<Workspace>,
    ) -> Vec<AnyElement> {
        let row = band.row;
        [true, false]
            .into_iter()
            .filter(|left| band.side.is_none_or(|v| v == *left))
            .map(|left| {
                let line = if left {
                    row.old.as_ref()
                } else {
                    row.new.as_ref()
                };
                let span = band.span(left);
                let base = span.start;
                let line = line.filter(|_| !band.continuation || !span.is_empty());
                let (cell, layout) = self.cell(&band, left, font, matches, w, cx);
                let placed = layout.map(|layout| hover::CellLayout {
                    visual: band.visual,
                    left,
                    span,
                    layout,
                });
                if let Some(cell) = &placed {
                    self.selection.cells.borrow_mut().push(cell.clone());
                }
                let drag = self.selection.clone();
                let offset = self.offset.get();
                let selection = self.selected_line.clone();
                let clicked = line.map(|l| (left, l.number));
                let cell = cell.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        drag.clear();
                        if let Some(cell) = &placed
                            && e.click_count == 1
                            && !e.modifiers.secondary()
                        {
                            drag.begin(cell, e.position.x, offset);
                        }
                        selection.set(clicked);
                        s.focus.focus(w);
                        cx.notify();
                    }),
                );
                let Some(line) = line else {
                    return cell.into_any_element();
                };
                let side = usize::from(!left);
                let number = line.number;
                let cell = cell
                    .id((if left { "diff-old" } else { "diff-new" }, number))
                    .debug_selector(|| {
                        if band.continuation {
                            format!("continuation-{side}-{number}-{base}")
                        } else {
                            format!("cell-{side}-{number}")
                        }
                    });
                if self.target.is_none() {
                    use gpui_component::menu::ContextMenuExt;
                    let text = line.text.clone();
                    let view = cx.weak_entity();
                    return cell
                        .context_menu(move |m, _, _| {
                            source_tools::copy_item(m, tr("复制此行代码"), text.clone(), &view)
                        })
                        .into_any_element();
                }
                let symbol_byte = move |s: &Workspace, at| {
                    s.diff_word(at)
                        .filter(|word| word.left == left && word.position.row + 1 == number)
                        .map(|word| word.position.byte)
                };
                cell.on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                    if !s.display.selection.has_text()
                        && let Some(intent) = s.review_click(e)
                    {
                        cx.stop_propagation();
                        if let Some(byte) = symbol_byte(s, e.position())
                            && let Some(offset) = s.diff_offset(left, number, byte)
                        {
                            s.review_symbol(
                                review_code::Pane::Diff(left),
                                offset,
                                intent,
                                e.position(),
                                cx,
                            );
                        }
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        let byte = symbol_byte(s, e.position);
                        s.show_line_menu(
                            source_tools::MenuTarget::Diff { left, number, byte },
                            w,
                            cx,
                        )
                    }),
                )
                .when_some(
                    self.authors.as_ref().and_then(|a| a.0[side].as_ref().ok()),
                    |cell, rows| {
                        let rows = rows.clone();
                        cell.tooltip(move |w, cx| {
                            gutter::commit_tip(
                                rows.get(number - 1),
                                format!("commit-tip-{side}"),
                                w,
                                cx,
                            )
                        })
                    },
                )
                .into_any_element()
            })
            .collect()
    }
    fn cell(
        &self,
        band: &Band<'_>,
        left: bool,
        font: f32,
        matches: Option<&find::Matches>,
        w: &Window,
        cx: &App,
    ) -> (Div, Option<Rc<paint::Line>>) {
        let span = band.span(left);
        let line = if left { &band.row.old } else { &band.row.new };
        let line = line
            .as_ref()
            .filter(|_| !band.continuation || !span.is_empty());
        let changed = band.changed;
        let bg = if changed {
            change_background(left)
        } else {
            cx.theme()
                .highlight_theme
                .style
                .editor_background
                .unwrap_or(cx.theme().background)
        };
        let numbers = self.number_width(font);
        let gutter = self.gutter_width(font);
        let side = usize::from(!left);
        let author = self
            .authors
            .as_ref()
            .and_then(|a| line.map(|l| a.label(side, l.number, cx.theme().is_dark())));
        let offset = self.offset.get();
        let selected = line.and_then(|l| {
            self.selection
                .span((!self.unified).then_some(left), band.visual, l.text.len())
        });
        let highlighted = selected
            .as_ref()
            .is_some_and(|r| r.start.max(span.start) < r.end.min(span.end));
        let matches = matches.filter(|m| m.has_diff_row(band.visual));
        let build = || {
            let text = line.map_or("", |l| &l.text[span.clone()]);
            let muted;
            let line = if let Some(l) = line
                && !changed
                && !l.changed.is_empty()
            {
                muted = alula_code::DiffLine {
                    changed: vec![],
                    ..l.clone()
                };
                Some(&muted)
            } else {
                line
            };
            let styles = line
                .into_iter()
                .flat_map(|l| crate::palette::diff_styles(l, left, cx.theme()));
            let marks = line
                .zip(matches)
                .into_iter()
                .flat_map(|(l, m)| m.diff_styles(l, left));
            let clip = |(r, style): (std::ops::Range<usize>, HighlightStyle)| {
                let a = r.start.max(span.start);
                let b = r.end.min(span.end);
                (a < b).then(|| (a - span.start..b - span.start, style))
            };
            let mut highlights =
                find::with_match_tints(styles.filter_map(clip), marks.filter_map(clip));
            if let Some(mark) = selected.and_then(|range| {
                clip((
                    range,
                    HighlightStyle {
                        background_color: Some(cx.theme().selection),
                        ..Default::default()
                    },
                ))
            }) {
                highlights = find::with_match_tints(highlights.into_iter(), std::iter::once(mark));
            }
            paint::Line::new(text, highlights, font, w, cx.theme())
        };
        // A blank continuation on the shorter side is only padding. It must
        // not share or reposition the hit box for a real empty line.
        let layout = line.map(|_| {
            if self.target.is_some() && !highlighted && matches.is_none() {
                self.cache
                    .borrow_mut()
                    .get((band.visual, left, span.clone()), build)
            } else {
                Rc::new(build())
            }
        });
        let cell = div()
            .relative()
            .w(relative(if self.unified { 1. } else { 0.5 }))
            .flex_shrink_0()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .bg(bg)
            .line_height(px(font + 9.))
            .border_r_1()
            .border_color(cx.theme().border)
            .when_else(
                self.unified,
                |d| {
                    let half = (numbers - font - 1.) / 2.;
                    let marker = if changed && !band.continuation {
                        if left { "−" } else { "+" }
                    } else {
                        ""
                    };
                    let number = |old: bool| {
                        let value = band.number(old);
                        div()
                            .absolute()
                            .left(px(if old { 0. } else { half + 1. }))
                            .w(px(half))
                            .h_full()
                            .when_some(value, |d, n| {
                                d.debug_selector(|| {
                                    format!("{}-number-{n}", if old { "old" } else { "new" })
                                })
                            })
                            .child(paint::number(value, font, half))
                    };
                    d.child(number(true))
                        .child(
                            div()
                                .absolute()
                                .left(px(half))
                                .w(px(1.))
                                .h_full()
                                .bg(cx.theme().border),
                        )
                        .child(number(false))
                        .when(!marker.is_empty(), |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(numbers - font))
                                    .text_color(cx.theme().muted_foreground)
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(font))
                                    .child(marker),
                            )
                        })
                },
                |d| d.child(paint::number(band.number(left), font, numbers)),
            )
            .when_some(author, |d, (who, tint)| {
                d.child(
                    div()
                        .debug_selector(|| format!("author-{side}"))
                        .absolute()
                        .left(px(numbers))
                        .h_full()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(font))
                        .w(px(gutter::author_width(font)))
                        .when_some(tint, |d, color| d.bg(color))
                        .pr_2()
                        .truncate()
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground)
                        .child(if band.continuation {
                            String::new()
                        } else {
                            who
                        }),
                )
            })
            .when_some(layout.as_ref(), |d, line_view| {
                d.child(
                    div()
                        .absolute()
                        .left(px(gutter - offset))
                        .right_0()
                        .h_full()
                        .debug_selector(|| format!("text-{side}"))
                        .when_some(line.filter(|_| highlighted), |d, l| {
                            d.debug_selector(|| format!("diff-selection-{side}-{}", l.number))
                        })
                        .child(line_view.view(offset)),
                )
            });
        (cell, layout)
    }
}
impl Workspace {
    pub(super) fn set_rows(&mut self, rows: impl Into<Arc<Vec<DiffRow>>>) {
        let rows = rows.into();
        self.review = if rows.is_empty() {
            self.old_text = String::new();
            Default::default()
        } else {
            alula_code::DiffReview::new(&rows, &self.raw_patch, self.settings.ignore_whitespace)
        };
        self.preview_left = None;
        self.selected_hunks.clear();
        self.change_index = 0;
        self.display = Display::new(&rows, &self.review.visible, self.unified);
        self.matches.invalidate();
        self.rows = rows;
        if let Some(&i) = self.review.starts.first() {
            self.diff_scroll
                .scroll_to_item(self.display.visual(i), ScrollStrategy::Center);
        }
    }
    pub(super) fn set_whitespace(&mut self, value: bool, cx: &mut Context<Self>) {
        self.settings.ignore_whitespace = value;
        self.save_settings();
        let anchor = self
            .review
            .starts
            .get(self.change_index)
            .copied()
            .unwrap_or(0);
        self.review = alula_code::DiffReview::new(&self.rows, &self.raw_patch, value);
        self.matches.invalidate();
        self.display
            .project(&self.rows, &self.review.visible, self.unified);
        self.change_index = self
            .review
            .starts
            .partition_point(|&i| i < anchor)
            .min(self.review.starts.len().saturating_sub(1));
        self.selected_hunks.clear();
        self.locate_change(cx);
    }
    fn locate_change(&mut self, cx: &mut Context<Self>) {
        if let Some(&row) = self.review.starts.get(self.change_index) {
            self.motion.locate(Some(row));
            self.diff_scroll
                .scroll_to_item(self.display.visual(row), ScrollStrategy::Center);
        }
        cx.notify();
    }
    pub(super) fn jump_change(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.preview_left.is_some() {
            return;
        }
        let len = self.review.starts.len();
        if len == 0 {
            return;
        }
        self.change_index = (self.change_index + if next { 1 } else { len - 1 }) % len;
        self.locate_change(cx);
    }
    pub(super) fn preview_diff(
        &mut self,
        left: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.content_loaded || !self.is_diff_view() {
            return;
        }
        self.display.selection.clear();
        self.preview_left = left;
        self.matches.invalidate();
        let text = match left {
            Some(true) => self.old_text.clone(),
            Some(false) => self.content.clone(),
            None => String::new(),
        };
        self.rendered = (self.settings.markdown_preview
            && !text.is_empty()
            && self.selected.as_deref().is_some_and(media::markdown))
        .then(|| media::Format::from(&self.settings).render(&text));
        self.viewport.measure(false, &text);
        let start = self
            .review
            .starts
            .get(self.change_index)
            .and_then(|&i| self.rows.get(i))
            .and_then(|r| {
                if left == Some(true) {
                    r.old.as_ref()
                } else {
                    r.new.as_ref()
                }
            })
            .map_or(0, |line| line.number.saturating_sub(1));
        self.reader.update(cx, |r, cx| {
            r.set_value(text, w, cx);
            if left.is_some() {
                self.viewport.reveal(false, r, None);
                r.set_cursor_position(Position::new(start as u32, 0), w, cx);
            }
        });
        if left.is_none() {
            self.locate_change(cx);
        }
        cx.notify();
    }
    pub(super) fn review_readonly(&self) -> bool {
        self.page == Page::Stashes
            || self.sidebar_review.verifying
            || (self.is_diff_view()
                && (self.settings.ignore_whitespace || self.preview_left.is_some()))
    }
    fn writable_hunks(&self) -> bool {
        self.page == Page::Changes && !self.review.ranges.is_empty() && self.can_stage_file()
    }
    fn toggle_hunk(&mut self) {
        if !self.selected_hunks.insert(self.change_index) {
            self.selected_hunks.remove(&self.change_index);
        }
    }

    pub(super) fn diff_toolbar(&self, conflict: bool, cx: &mut Context<Self>) -> AnyElement {
        let count = self.review.starts.len();
        let selected = self.selected_hunks.len();
        let muted = cx.theme().muted_foreground;
        let bar = div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .text_xs()
            .border_b_1()
            .border_color(cx.theme().border);
        if let Some(left) = self.preview_left {
            return bar
                .child(
                    Button::new("return-diff")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .label(tr("返回对比"))
                        .tooltip("Esc")
                        .on_click(cx.listener(|s, _, w, cx| s.preview_diff(None, w, cx))),
                )
                .child(div().flex_1().text_color(muted).child(if left {
                    tr("修改前 · 只读快照")
                } else {
                    tr("修改后 · 只读快照")
                }))
                .child(self.wrap_button(cx))
                .child(
                    Button::new("swap-snapshot")
                        .debug_selector(|| "swap-snapshot".into())
                        .small()
                        .ghost()
                        .label(if left {
                            tr("查看修改后")
                        } else {
                            tr("查看修改前")
                        })
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.preview_diff(Some(!left), w, cx)),
                        ),
                )
                .into_any_element();
        }
        let writable = self.page == Page::Changes
            && !conflict
            && !self.review.ranges.is_empty()
            && !self.settings.ignore_whitespace;
        let rollback = !self.staged
            && self.page == Page::Changes
            && self
                .selected_changes()
                .any(|c| c.worktree == 'M' && !c.conflicted());
        let partial = self.page == Page::Changes
            && self
                .selected_changes()
                .any(|c| c.in_scope(false) && c.in_scope(true));
        bar.child(
            Button::new("previous-change")
                .small()
                .ghost()
                .icon(IconName::ChevronUp)
                .tooltip(tr("上一处改动 · ⇧ F7"))
                .disabled(count == 0)
                .on_click(cx.listener(|s, _, _, cx| s.jump_change(false, cx))),
        )
        .child(
            div()
                .debug_selector(|| format!("diff-counter-{}-{count}", self.change_index + 1))
                .child(if count == 0 {
                    tr("无可见差异").to_owned()
                } else {
                    format!("{}/{}", self.change_index + 1, count)
                }),
        )
        .child(
            Button::new("next-change")
                .small()
                .ghost()
                .icon(IconName::ChevronDown)
                .tooltip(tr("下一处改动 · F7"))
                .disabled(count == 0)
                .on_click(cx.listener(|s, _, _, cx| s.jump_change(true, cx))),
        )
        .when(writable && count > 0, |d| {
            let disabled = !self.writable_hunks() || self.has_any_edits(cx);
            let scope = if selected == 0 {
                tr("当前块").to_owned()
            } else {
                tf!("所选 {selected} 块", "selection ({selected})")
            };
            let action = if self.staged {
                tr("取消暂存")
            } else {
                tr("暂存")
            };
            let suffix = if selected == 0 {
                tr("块").to_owned()
            } else {
                tf!(" {selected} 块", " Selection ({selected})")
            };
            d.child(
                Button::new("stage-hunk")
                    .debug_selector(|| "stage-hunk".into())
                    .xsmall()
                    .ghost()
                    .label(format!("{action}{suffix}"))
                    .tooltip(tf!("{action}{scope}", "{action} {scope}"))
                    .disabled(disabled)
                    .on_click(cx.listener(|s, _, w, cx| s.apply_selection(false, w, cx))),
            )
            .when(rollback, |d| {
                d.child(
                    Button::new("rollback-hunk")
                        .debug_selector(|| "rollback-hunk".into())
                        .xsmall()
                        .ghost()
                        .label(tf!("回滚{suffix}…", "Discard{suffix}…"))
                        .tooltip(tf!(
                            "回滚{scope}，保留暂存区",
                            "Discard {scope} and keep staged changes"
                        ))
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, w, cx| s.apply_selection(true, w, cx))),
                )
            })
        })
        .child(div().w(px(1.)).h(px(15.)).mx_1().bg(cx.theme().border))
        .child(
            Button::new("whitespace")
                .small()
                .ghost()
                .label(tr("忽略空白"))
                .selected(self.settings.ignore_whitespace)
                .tooltip(tr("只读过滤，仅隐藏空白变化"))
                .on_click(
                    cx.listener(|s, _, _, cx| s.set_whitespace(!s.settings.ignore_whitespace, cx)),
                ),
        )
        .child(self.wrap_button(cx))
        .child(div().flex_1().min_w_0().truncate().text_color(muted).child(
            if self.settings.ignore_whitespace {
                tr("只读").into()
            } else if selected > 0 {
                tf!("已选 {selected} 处改动", "Selected changes: {selected}")
            } else {
                String::new()
            },
        ))
        .when(partial, |bar| {
            bar.children([false, true].map(|staged| {
                let id = if staged {
                    "scope-staged"
                } else {
                    "scope-working"
                };
                Button::new(id)
                    .debug_selector(move || id.into())
                    .small()
                    .ghost()
                    .label(if staged {
                        tr("已暂存")
                    } else {
                        tr("未暂存")
                    })
                    .selected(staged == self.staged)
                    .disabled(self.busy)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if staged != s.staged
                            && let Some(path) = s.selected.clone()
                        {
                            s.staged = staged;
                            s.select_file(path, cx);
                        }
                    }))
            }))
        })
        .when(writable && count > 1, |d| {
            d.child(self.hunk_menu(count, rollback, cx))
        })
        .into_any_element()
    }

    fn hunk_menu(&self, count: usize, rollback: bool, cx: &mut Context<Self>) -> impl IntoElement {
        #[derive(Clone, Copy)]
        enum Action {
            Toggle,
            All,
            Stage,
            Discard,
        }
        let selected = self.selected_hunks.len();
        let checked = self.selected_hunks.contains(&self.change_index);
        let staged = self.staged;
        let key = self.session.key();
        let view = cx.weak_entity();
        Button::new("hunk-menu")
            .debug_selector(|| "hunk-menu".into())
            .small()
            .ghost()
            .icon(IconName::Ellipsis)
            .tooltip(tr("按改动操作"))
            .disabled(!self.writable_hunks())
            .dropdown_menu_with_anchor(gpui::Corner::TopRight, move |mut menu, _, _| {
                let range = if selected == 0 {
                    tr("此处改动").to_owned()
                } else {
                    tf!("所选 {selected} 处改动", "selection ({selected})")
                };
                let verb = if staged {
                    tr("取消暂存")
                } else {
                    tr("暂存")
                };
                for (action, label) in [
                    (Action::Toggle, tr("选择此处改动").to_owned()),
                    (
                        Action::All,
                        if selected == count {
                            tr("清空选择")
                        } else {
                            tr("选择全部改动")
                        }
                        .to_owned(),
                    ),
                    (Action::Stage, tf!("{verb}{range}", "{verb} {range}")),
                    (Action::Discard, tf!("回滚{range}…", "Discard {range}…")),
                ] {
                    if matches!(action, Action::Discard) && !rollback {
                        continue;
                    }
                    if matches!(action, Action::Stage) {
                        menu = menu.separator();
                    }
                    let view = view.clone();
                    let key = key.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(matches!(action, Action::Toggle) && checked)
                            .on_click(move |_, w, cx| {
                                let _ = view.update(cx, |s, cx| {
                                    if !s.session.accepts(&key)
                                        || !s.writable_hunks()
                                        || s.staged != staged
                                    {
                                        return;
                                    }
                                    match action {
                                        Action::Toggle => s.toggle_hunk(),
                                        Action::All if selected == count => {
                                            s.selected_hunks.clear()
                                        }
                                        Action::All => {
                                            s.selected_hunks.extend(0..s.review.starts.len())
                                        }
                                        Action::Stage => s.apply_selection(false, w, cx),
                                        Action::Discard => s.apply_selection(true, w, cx),
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn apply_selection(&mut self, rollback: bool, w: &mut Window, cx: &mut Context<Self>) {
        use alula_core::HunkAction;
        if !self.writable_hunks() || (rollback && self.staged) {
            return;
        }
        let Some(path) = self.selected.clone() else {
            return;
        };
        let ids = if self.selected_hunks.is_empty() {
            vec![self.change_index]
        } else {
            self.selected_hunks.iter().copied().collect()
        };
        let patch = self.raw_patch.clone();
        if !rollback {
            let (label, action) = if self.staged {
                (tr("取消暂存改动"), HunkAction::Unstage)
            } else {
                (tr("暂存改动"), HunkAction::Stage)
            };
            self.operation(
                label,
                move |r| r.apply_hunks_checked(&path, &ids, action, &patch),
                cx,
            );
            return;
        }
        let mut ranges = ids
            .iter()
            .take(8)
            .map(|&i| {
                let span = &self.review.ranges[i].new;
                tf!(
                    "第 {} 处 · L{}–{}",
                    "Change {} · L{}–{}",
                    i + 1,
                    span.start,
                    span.end.saturating_sub(1).max(span.start)
                )
            })
            .collect::<Vec<_>>()
            .join(if alula_platform::i18n::english() {
                ", "
            } else {
                "，"
            });
        if ids.len() > 8 {
            ranges.push('…');
        }
        let detail = tf!(
            "{}\n{ranges}（含上下文）\n其余改动和暂存区将保留。此操作无法撤销。",
            "{}\n{ranges} (with context)\nOther changes and the index will be preserved. This cannot be undone.",
            path.display()
        );
        let key = self.session.key();
        let answer = prompt::ask(
            w,
            PromptLevel::Critical,
            &tf!(
                "回滚选中的 {} 处改动？",
                "Discard selected changes ({})?",
                ids.len()
            ),
            Some(&detail),
            &[tr("取消"), tr("回滚所选改动")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            if answer.await == Ok(1) {
                let _ = weak.update(cx, |s, cx| {
                    if s.session.accepts(&key) && s.writable_hunks() && !s.staged {
                        s.operation(
                            tr("回滚所选改动"),
                            move |r| {
                                r.apply_hunks_checked(&path, &ids, HunkAction::Rollback, &patch)
                            },
                            cx,
                        );
                    }
                });
            }
        })
        .detach();
    }
}

use std::{cell::Cell, rc::Rc};
#[derive(Default)]
pub(super) struct Display {
    cache: std::cell::RefCell<paint::Cache>,
    selection: Rc<selection::Selection>,
    painted_y: Rc<Cell<Option<Pixels>>>,
    pub coloring: bool,
    pub deleted: bool,
    pub target: Option<DiffTarget>,
    pub(super) selected_line: Rc<Cell<Option<(bool, usize)>>>,
    // Logical rows own the patch ranges. Only presentation expands replacements.
    pub rows: Vec<(usize, Option<bool>)>,
    visual_rows: Vec<usize>,
    pane: Rc<Cell<f32>>,
    wrap: wrap::Wrap,
    pub unified: bool,
    pub(super) offset: Rc<Cell<f32>>,
    columns: [usize; 2],
    max_line: usize,
    pub authors: Option<Authors>,
    pub loading: bool,
    pub pending_history: Option<(bool, usize)>,
}
impl Display {
    pub fn new(rows: &[DiffRow], visible: &[bool], unified: bool) -> Self {
        let mut display = Self::default();
        for row in rows {
            for (side, line) in [&row.old, &row.new].into_iter().enumerate() {
                if let Some(line) = line {
                    display.max_line = display.max_line.max(line.number);
                    let width = line
                        .text
                        .chars()
                        .map(|c| {
                            if c == '\t' {
                                4
                            } else {
                                unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)
                            }
                        })
                        .sum();
                    display.columns[side] = display.columns[side].max(width);
                }
            }
        }
        display.project(rows, visible, unified);
        display
    }
    pub fn project(&mut self, rows: &[DiffRow], visible: &[bool], unified: bool) {
        self.unified = unified;
        self.cache = Default::default();
        self.wrap = Default::default();
        self.selected_line.set(None);
        self.offset = Default::default();
        self.rows.clear();
        self.clear_layouts();
        self.selection.clear();
        self.painted_y.set(None);
        self.visual_rows = if unified {
            Vec::with_capacity(rows.len())
        } else {
            Vec::new()
        };
        self.rows.reserve(rows.len());
        for (i, row) in rows.iter().enumerate() {
            if !unified {
                self.rows.push((i, None));
                continue;
            }
            self.visual_rows.push(self.rows.len());
            if row.old.is_some()
                && (visible
                    .get(i)
                    .copied()
                    .unwrap_or(row.kind != alula_code::DiffKind::Equal)
                    || row.new.is_none())
            {
                self.rows.push((i, Some(true)));
            }
            if row.new.is_some() {
                self.rows.push((i, Some(false)));
            }
        }
    }
    pub fn clear_layouts(&self) {
        self.selection.cells.borrow_mut().clear();
    }
    pub fn visual(&self, index: usize) -> usize {
        self.wrapped_row(self.visual_rows.get(index).copied().unwrap_or(index))
    }
    pub fn show_authors(&self) -> bool {
        self.authors.is_some() || self.loading
    }
    pub fn reveal_column(&self, text: &str, byte: usize, size: f32, w: &Window, cx: &App) {
        let available = self.pane.get() - self.gutter_width(size);
        if available <= 0. || !text.is_char_boundary(byte) {
            return;
        }
        let run = TextRun {
            len: text.len(),
            font: font(cx.theme().mono_font_family.clone()),
            color: cx.theme().foreground,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = w
            .text_system()
            .shape_line(text.to_owned().into(), px(size), &[run], None);
        let x = f32::from(line.x_for_index(byte));
        let pan = self.offset.get();
        if x < pan || x > pan + available * 0.7 {
            self.offset.set(
                (x - available * 0.35).clamp(0., (f32::from(line.width) + 16. - available).max(0.)),
            );
        }
    }
}
pub(super) struct Authors([anyhow::Result<Arc<gutter::BlameRows>>; 2]);
impl Authors {
    fn label(&self, side: usize, number: usize, dark: bool) -> (String, Option<Hsla>) {
        match &self.0[side] {
            Ok(lines) => match lines.get(number - 1) {
                Some(row) => (
                    gutter::author(row).into(),
                    gutter::blame_tint(row, chrono::Utc::now().timestamp(), dark),
                ),
                None => ("—".into(), None),
            },
            Err(_) => (tr("不可用").into(), None),
        }
    }
    pub fn status(&self) -> String {
        let errors = self
            .0
            .iter()
            .zip([tr("变更前"), tr("变更后")])
            .filter_map(|(lines, side)| lines.as_ref().err().map(|e| format!("{side} · {e}")))
            .collect::<Vec<_>>();
        errors.join("  ")
    }
}
impl Workspace {
    fn diff_record(&self, left: bool, number: usize) -> Option<alula_core::BlameLine> {
        self.display.authors.as_ref()?.0[usize::from(!left)]
            .as_ref()
            .ok()?
            .line(number - 1)
    }
    pub(super) fn line_history(
        &mut self,
        left: bool,
        number: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.display.authors.is_none() {
            if !self.display.loading {
                self.load_blame(w, cx);
            }
            if self.display.loading {
                self.display.pending_history = Some((left, number));
            }
            return;
        }
        match self.diff_record(left, number) {
            Some(line) if !line.uncommitted => self.jump_to_commit(line, w, cx),
            Some(_) => self.status = tr("该行尚未提交").into(),
            None => self.status = tr("无法读取该行的提交记录").into(),
        }
        cx.notify();
    }

    fn line_text(&self, left: bool, number: usize) -> Option<&str> {
        let text = if left { &self.old_text } else { &self.content };
        text.lines().nth(number.checked_sub(1)?)
    }

    pub(super) fn copy_diff_line(&self, w: &Window, cx: &mut App) -> bool {
        if !self.focus.is_focused(w) || self.dialog != Dialog::None {
            return false;
        }
        let text = match self.overlay {
            Overlay::SourceReview => self.tools.review.as_ref().and_then(|r| r.selected_text()),
            Overlay::Transfer => self.remote.selected_text(),
            Overlay::None if self.is_diff_view() && self.preview_left.is_none() => {
                self.display.selected_text(&self.rows).or_else(|| {
                    self.display
                        .selected_line
                        .get()
                        .and_then(|(left, number)| self.line_text(left, number))
                        .map(str::to_owned)
                })
            }
            _ => None,
        };
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return true;
        }
        false
    }

    fn diff_offset(&self, left: bool, number: usize, byte: usize) -> Option<usize> {
        let text = if left { &self.old_text } else { &self.content };
        navigation::Position {
            row: number.checked_sub(1)?,
            byte,
        }
        .offset(text)
    }

    pub(super) fn diff_menu(
        &self,
        mut menu: gpui_component::menu::PopupMenu,
        left: bool,
        number: usize,
        byte: Option<usize>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> gpui_component::menu::PopupMenu {
        if !self.is_diff_view() || self.preview_left.is_some() {
            return menu;
        }
        let Some(path) = self.selected.clone() else {
            return menu;
        };
        let record = self.diff_record(left, number);
        let uncommitted = record.as_ref().is_some_and(|l| l.uncommitted);
        menu = menu
            .item(
                PopupMenuItem::new(if self.display.show_authors() {
                    tr("关闭作者")
                } else {
                    tr("显示逐行作者")
                })
                .on_click(cx.listener(|s, _, w, cx| s.load_blame(w, cx))),
            )
            .item(
                PopupMenuItem::new(if left {
                    tr("查看变更前文件")
                } else {
                    tr("查看变更后文件")
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.preview_diff(Some(left), w, cx);
                    s.rendered = None;
                    let row = (number - 1) as u32;
                    s.reader.update(cx, |i, cx| {
                        s.viewport.reveal(false, i, None);
                        i.set_cursor_position(Position::new(row, 0), w, cx)
                    });
                })),
            )
            .item(
                PopupMenuItem::new(tr("跳转到工作区文件（双击）"))
                    .disabled(!self.has_worktree_file(&path))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.open_diff_line(path.clone(), left, number, cx);
                    })),
            );
        if let Some(text) = self.display.selected_text(&self.rows) {
            let hint = self.shortcut_runtime.hint("copy", "");
            menu = menu.item(source_tools::copy_command(
                &cx.weak_entity(),
                source_tools::command("menu-copy", tr("复制选中代码"), hint.trim().to_owned()),
                text,
                tr("已复制选中代码"),
            ));
        }
        if let Some(text) = self.line_text(left, number) {
            menu = source_tools::copy_item(
                menu,
                tr("复制此行代码"),
                text.to_owned(),
                &cx.weak_entity(),
            );
        }
        menu = menu.item(
            PopupMenuItem::new(if uncommitted {
                tr("该行尚未提交")
            } else {
                tr("跳转到提交历史")
            })
            .disabled(uncommitted)
            .on_click(cx.listener(move |s, _, w, cx| s.line_history(left, number, w, cx))),
        );
        if let Some(line) = record.filter(|r| !r.uncommitted) {
            menu = source_tools::copy_item(
                menu.separator(),
                tr("复制提交号"),
                line.id,
                &cx.weak_entity(),
            );
        }
        if let Some(offset) = byte.and_then(|byte| self.diff_offset(left, number, byte)) {
            menu = self.review_symbol_items(
                menu.separator(),
                review_code::Pane::Diff(left),
                offset,
                at,
                cx,
            );
        }
        menu
    }

    pub(super) fn load_diff_authors(&mut self, seq: u64, cx: &mut Context<Self>) {
        self.tools.blame_cancel.cancel();
        if self.display.show_authors() {
            self.display.authors = None;
            self.display.pending_history = None;
            self.display.loading = false;
            self.status.clear();
            cx.notify();
            return;
        }
        let (Some(root), Some(path)) = (self.root.clone(), self.selected.clone()) else {
            return;
        };
        let Some(target) = self.display.target.clone() else {
            return;
        };
        let reader = self.review_reader(&root);
        let key = self.session.key();
        let tx = self.sender.clone();
        let wake = self.diff_ready.clone();
        self.tools.blame_cancel = CancellationToken::default();
        let token = self.tools.blame_cancel.clone();
        let before = self.old_text.clone();
        let after = self.content.clone();
        self.display.loading = true;
        std::thread::spawn(move || {
            let result = reader(token).map(|r| {
                Authors(
                    r.diff_blame(&target, &path, [before.as_bytes(), after.as_bytes()])
                        .map(|side| side.map(|lines| Arc::new(lines.into()))),
                )
            });
            let _ = tx.send(Response::DiffBlame(key, seq, result));
            let _ = wake.try_send(());
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::Display;
    #[test]
    fn single_column_represents_both_sides_and_keeps_patch_coordinates() {
        let rows = alula_code::diff("a\nold\nb\n", "a\nnew\nb\n");
        let mut d = Display::new(&rows, &[false, true, false], true);
        assert_eq!(
            d.rows,
            [
                (0, Some(false)),
                (1, Some(true)),
                (1, Some(false)),
                (2, Some(false))
            ]
        );
        assert_eq!(d.visual(2), 3);
        d.project(&rows, &[false, true, false], false);
        assert_eq!(d.rows, [(0, None), (1, None), (2, None)]);
        assert_eq!(d.visual(2), 2);
    }
}
