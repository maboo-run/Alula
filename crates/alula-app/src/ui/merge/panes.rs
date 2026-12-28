//! Three continuous documents. Gutters live outside the horizontally scrolling
//! inputs and use the same measured row height as the text.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::input::RopeExt;

#[derive(Clone)]
struct Mark {
    rows: Range<usize>,
    resolved: bool,
    chosen: bool,
    ignored: bool,
    can_ignore: bool,
    append_from: Option<ConflictChoice>,
    active: bool,
}

fn file_button(
    side: ConflictChoice,
    draft: &MergeDraft,
    enabled: bool,
    cx: &mut Context<Workspace>,
) -> Button {
    let (id, icon, hint) = if side == Ours {
        (
            "merge-file-ours",
            IconName::ChevronRight,
            tr("采用左侧文件"),
        )
    } else {
        (
            "merge-file-theirs",
            IconName::ChevronLeft,
            tr("采用右侧文件"),
        )
    };
    let available = MergeDraft::file(&draft.versions, side).is_some();
    Button::new(id)
        .debug_selector(move || id.into())
        .small()
        .ghost()
        .w(px(24.))
        .px_0()
        .child(
            div()
                .relative()
                .flex_shrink_0()
                .w(px(20.))
                .h(px(14.))
                .children([0., 6.].map(|x| {
                    gpui_component::Icon::new(icon.clone())
                        .absolute()
                        .left(px(x))
                        .top_0()
                        .size(px(14.))
                })),
        )
        .disabled(!enabled || !available)
        .tooltip(if !available {
            tr("此侧没有可采用的文本文件")
        } else if enabled {
            hint
        } else {
            tr("正在保存")
        })
        .on_click(
            cx.listener(move |s, _, w, cx| s.merge_action(MergeAction::AcceptFile(side), w, cx)),
        )
}

fn block_controls(
    mark: &Mark,
    i: usize,
    side: ConflictChoice,
    y: Pixels,
    can_choose: bool,
    view: &WeakEntity<Workspace>,
) -> Div {
    let left = side == Ours;
    let append = mark.resolved && !mark.chosen;
    let name = if left { "ours" } else { "theirs" };
    let button = |id: &'static str, icon, hint: &'static str, action: MergeAction, disabled| {
        let target = view.clone();
        Button::new((id, i))
            .debug_selector(move || format!("merge-{id}-{i}"))
            .with_size(px(links::BUTTON))
            .rounded(px(3.))
            .ghost()
            .icon(icon)
            .tooltip(if can_choose { hint } else { tr("正在保存") })
            .disabled(!can_choose || disabled)
            .on_click(move |_, w, cx| {
                let _ = target.update(cx, |s, cx| s.merge_action(action, w, cx));
            })
    };
    let mut controls = div()
        .absolute()
        .top(y)
        .w_full()
        .h(px(links::BUTTON))
        .flex()
        .items_center()
        .justify_center();
    if mark.ignored {
        controls = controls.child(button(
            if left {
                "restore-ours"
            } else {
                "restore-theirs"
            },
            IconName::Undo2,
            if left {
                tr("恢复左侧选项")
            } else {
                tr("恢复右侧选项")
            },
            MergeAction::Restore(i, side),
            false,
        ));
    } else {
        let ignore = || {
            button(
                if left { "ignore-ours" } else { "ignore-theirs" },
                IconName::Close,
                if left {
                    tr("只保留右侧")
                } else {
                    tr("只保留左侧")
                },
                MergeAction::Ignore(i, side),
                false,
            )
        };
        let (icon, hint) = if mark.chosen {
            (IconName::Check, tr("已采用此侧"))
        } else if left {
            (
                IconName::ArrowRight,
                if append {
                    tr("追加左侧改动")
                } else {
                    tr("采用左侧改动")
                },
            )
        } else {
            (
                IconName::ArrowLeft,
                if append {
                    tr("追加右侧改动")
                } else {
                    tr("采用右侧改动")
                },
            )
        };
        controls = controls
            .when(left && mark.can_ignore, |d| d.child(ignore()))
            .child(button(
                name,
                icon,
                hint,
                MergeAction::Apply(i, side),
                mark.chosen,
            ))
            .when(!left && mark.can_ignore, |d| d.child(ignore()));
    }
    controls
}

impl Workspace {
    pub(super) fn merge_panes(
        &self,
        d: &MergeDraft,
        left: String,
        right: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = &d.session;
        let (mut row, mut pos) = (0, 0);
        let mut result = Vec::new();
        for span in m.spans() {
            let count = |s: &str| s.bytes().filter(|c| *c == b'\n').count();
            row += count(&m.document()[pos..span.start]);
            let text = &m.document()[span.clone()];
            let start = row;
            row += count(text);
            result.push(start..row + usize::from(!text.is_empty() && !text.ends_with('\n')));
            pos = span.end;
        }
        let columns = [&d.sources[0], &result, &d.sources[1]];
        let inputs = [
            self.source_left.clone(),
            self.editor.clone(),
            self.source_right.clone(),
        ];
        let accent = cx.theme().primary;
        let incoming = hsla(0.43, 0.63, 0.40, 1.);
        let border = cx.theme().border;
        let quiet = cx.theme().muted_foreground;
        let background = cx.theme().muted.opacity(0.48);
        let mut search = Some(self.merge_match_layer(cx));
        let scroll = d.scroll.clone();
        let mut rails = Vec::new();
        // Keep the whole-file action on the same axis as the per-block arrows.
        let rail_column = || {
            div()
                .w(px(links::RAIL))
                .h_full()
                .flex_shrink_0()
                .bg(background)
                .border_x_1()
                .border_color(border)
        };
        let mut pane = |col: usize, title: String, color: Hsla| {
            let edit = col == 1;
            let left = col == 0;
            let side = if left { Ours } else { Theirs };
            let id = ["merge-left", "merge-result", "merge-right"][col];
            let marks: Rc<Vec<Mark>> = Rc::new(
                columns[col]
                    .iter()
                    .enumerate()
                    .map(|(i, rows)| {
                        let decision = m.decision(i);
                        Mark {
                            rows: rows.clone(),
                            resolved: decision.resolved(),
                            chosen: decision.order.contains(&side),
                            ignored: !edit && decision.ignored == Some(side),
                            can_ignore: decision.can_ignore(side),
                            append_from: match (decision.ignored, decision.order.as_slice()) {
                                (None, [Ours]) => Some(Theirs),
                                (None, [Theirs]) => Some(Ours),
                                _ => None,
                            },
                            active: m.current() == i,
                        }
                    })
                    .collect(),
            );
            let source = inputs[col].clone();
            let state = source.clone();
            let highlights = marks.clone();
            let targets = marks.clone();
            let editable = edit && !self.busy;
            let can_choose = !self.busy;
            let view = cx.weak_entity();
            let pointer = source.clone();
            let context = source.clone();
            let code = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .id(id)
                .debug_selector(move || id.into())
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        if s.click_intent(e.modifiers, false).is_some() {
                            return;
                        }
                        let input = source.read(cx);
                        let index = input.index_for_mouse_position(e.position);
                        let row = input.text().offset_to_position(index).line as usize;
                        if let Some(i) = targets.iter().position(|mark| {
                            mark.rows.contains(&row)
                                || mark.rows.is_empty() && mark.rows.start == row
                        }) && let Some(d) = s.merge.as_mut()
                            && d.session.current() != i
                        {
                            d.session.jump(i);
                            cx.notify();
                        }
                        if e.click_count == 3 && e.modifiers == Modifiers::default() {
                            reading::select_line(&source, w, cx)
                        }
                    }),
                )
                .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                    if let Some(intent) = s.review_click(e) {
                        let offset = pointer.read(cx).index_for_mouse_position(e.position());
                        s.review_symbol(
                            review_code::Pane::Merge(col),
                            offset,
                            intent,
                            e.position(),
                            cx,
                        );
                        cx.stop_propagation();
                    }
                }))
                .child(wrap::measure(d, col, inputs[col].clone(), self.soft_wrap))
                .child(
                    Input::new(&inputs[col])
                        .code_wrap(self.soft_wrap)
                        .px_0()
                        .py(px(viewport::READER_INSET))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(self.settings.font_size))
                        .h_full()
                        .appearance(false)
                        .disabled(!editable),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, w, cx| {
                            let (top, h, _) = state.read(cx).code_viewport();
                            if h <= px(0.) {
                                return;
                            }
                            let map = wrap::VisualRows::new(state.read(cx));
                            for mark in highlights.iter() {
                                let visual = map.span(&mark.rows);
                                let edges = links::band(&visual, top, h);
                                let y = bounds.top() + edges.start;
                                if y > bounds.bottom() {
                                    break;
                                }
                                let bottom = bounds.top() + edges.end;
                                if bottom <= bounds.top() {
                                    continue;
                                }
                                if mark.ignored {
                                    continue;
                                }
                                if edit && let Some(from) = mark.append_from {
                                    let tip = links::destination(&visual, top, h, true);
                                    let tint = if from == Ours { accent } else { incoming };
                                    w.paint_quad(fill(
                                        links::insertion_line(bounds, tip),
                                        tint.opacity(if mark.active { 0.85 } else { 0.55 }),
                                    ));
                                }
                                let shade = if mark.resolved {
                                    incoming
                                } else if edit {
                                    rgb(0xdd9423).into()
                                } else {
                                    color
                                };
                                let rect = Bounds::new(
                                    point(bounds.left(), y),
                                    size(bounds.size.width, bottom - y),
                                );
                                w.paint_quad(fill(
                                    rect,
                                    shade.opacity(if mark.active { 0.15 } else { 0.085 }),
                                ));
                                w.paint_quad(fill(
                                    Bounds::new(
                                        rect.origin,
                                        size(
                                            px(if mark.active { 3. } else { 2. }),
                                            rect.size.height,
                                        ),
                                    ),
                                    shade.opacity(if mark.active { 0.94 } else { 0.55 }),
                                ));
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .when(edit, |d| {
                    d.children(search.take()).children(self.find_marks(px(0.)))
                })
                .child(div().absolute().inset_0().on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        let offset = context.read(cx).index_for_mouse_position(e.position);
                        s.show_line_menu(source_tools::MenuTarget::Merge { col, offset }, w, cx)
                    }),
                ));
            let code = div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .when(d.authors.visible[col], |v| {
                    v.child(authors::lane(
                        col,
                        inputs[col].clone(),
                        d.authors.rows[col].clone(),
                        d.authors.errors[col].is_some(),
                        self.settings.font_size,
                        cx,
                    ))
                })
                .child(code);
            let mut body = div().flex_1().min_h_0().flex().relative().overflow_hidden();
            if !edit {
                let state = inputs[col].clone();
                let to = inputs[1].clone();
                let result_rows = result.clone();
                // Measure each separator in place. Lay out the arrows after all
                // three inputs have resolved their scroll offsets for this frame.
                let rail_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
                let bounds_reader = rail_bounds.clone();
                let gutter = canvas(
                    move |_, w, cx| {
                        let bounds = bounds_reader.get();
                        let (top, h, _) = state.read(cx).code_viewport();
                        let (dest_top, dest_h, _) = to.read(cx).code_viewport();
                        let source = wrap::VisualRows::new(state.read(cx));
                        let result = wrap::VisualRows::new(to.read(cx));
                        let mut lane = div().relative().size_full().overflow_hidden();
                        let mut ribbons = Vec::new();
                        for (i, (mark, rows)) in marks.iter().zip(&result_rows).enumerate() {
                            let src = links::band(&source.span(&mark.rows), top, h);
                            let append = mark.resolved && !mark.chosen;
                            let dest =
                                links::destination(&result.span(rows), dest_top, dest_h, append);
                            if src.start.min(dest.start) >= bounds.size.height {
                                break;
                            }
                            if src.end.max(dest.end) <= px(0.) {
                                continue;
                            }
                            let ribbon = links::Ribbon::new(src, dest, bounds.size.height, append);
                            let y = ribbon.button_top;
                            if !mark.ignored {
                                let tint = if mark.chosen { incoming } else { color };
                                ribbons.push((ribbon, tint, mark.active || mark.chosen));
                            }
                            let Some(y) = y else { continue };
                            lane = lane.child(block_controls(mark, i, side, y, can_choose, &view));
                        }
                        let mut lane = lane.into_any_element();
                        lane.prepaint_as_root(bounds.origin, bounds.size.into(), w, cx);
                        (bounds, lane, ribbons)
                    },
                    move |_, (bounds, mut lane, ribbons), w, cx| {
                        w.with_content_mask(Some(ContentMask { bounds }), |w| {
                            for (ribbon, tint, strong) in ribbons {
                                links::paint(bounds, ribbon, left, tint, strong, w);
                            }
                        });
                        lane.paint(w, cx);
                    },
                )
                .absolute()
                .inset_0();
                rails.push(gutter);
                let rail = rail_column()
                    .debug_selector(move || {
                        if left {
                            "merge-link-left".into()
                        } else {
                            "merge-link-right".into()
                        }
                    })
                    .relative()
                    .child(
                        canvas(move |bounds, _, _| rail_bounds.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    );
                body = if left {
                    body.child(code).child(rail)
                } else {
                    body.child(rail).child(code)
                };
            } else {
                body = body.child(code);
            }
            let caption = div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .items_center()
                .px_2()
                .gap_2()
                .bg(if edit {
                    accent.opacity(0.09)
                } else {
                    background
                })
                .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(quiet)
                        .child(if edit { tr("可编辑") } else { tr("只读") }),
                );
            let header = div()
                .flex()
                .h(px(26.))
                .flex_shrink_0()
                .border_b_1()
                .border_color(border);
            let header = if edit {
                header.child(caption)
            } else {
                let action = rail_column()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(file_button(side, d, can_choose, cx));
                if left {
                    header.child(caption).child(action)
                } else {
                    header.child(action).child(caption)
                }
            };
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(header)
                .child(body)
        };
        let lanes = div()
            .flex()
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .border_t_1()
            .border_color(border)
            .child(pane(
                0,
                tf!("当前版本  ·  {left}", "Current  ·  {left}"),
                accent,
            ))
            .child(pane(1, tr("合并结果").into(), accent))
            .child(pane(
                2,
                tf!("传入版本  ·  {right}", "Incoming  ·  {right}"),
                incoming,
            ))
            .children(rails);
        let anchors: Vec<_> = (0..m.total())
            .map(|i| columns.map(|rows| rows[i].clone()))
            .collect();
        lanes
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, cx| {
                        let offsets = inputs.each_ref().map(|state| state.read(cx).code_scroll());
                        let Some(previous) = scroll.replace(Some(offsets)) else {
                            return;
                        };
                        let Some(origin) = (0..3).find(|&i| previous[i] != offsets[i]) else {
                            return;
                        };
                        let offset = offsets[origin];
                        let horizontal = offset.x != previous[origin].x;
                        let vertical = offset.y != previous[origin].y;
                        let (_, h, height) = inputs[origin].read(cx).code_viewport();
                        if h <= px(0.) {
                            return;
                        }
                        let maps = inputs
                            .each_ref()
                            .map(|input| wrap::VisualRows::new(input.read(cx)));
                        let focus = (offset.y + height / 3.) / h;
                        let line = maps[origin].logical(focus.floor() as usize);
                        let anchor = anchors
                            .iter()
                            .rev()
                            .find(|a| a[origin].start <= line)
                            .unwrap_or(&[0..0, 0..0, 0..0]);
                        let deltas = std::array::from_fn::<_, 3, _>(|i| {
                            maps[origin].scroll_delta(
                                focus,
                                line,
                                maps[i],
                                &anchor[origin],
                                &anchor[i],
                            ) * h
                        });
                        let inputs = inputs.clone();
                        let scroll = scroll.clone();
                        w.defer(cx, move |_, cx| {
                            if scroll.get() != Some(offsets) {
                                return;
                            }
                            for (i, input) in inputs.iter().enumerate() {
                                if i == origin {
                                    continue;
                                }
                                // Apply only axes that moved. A narrow pane can clamp x
                                // without dragging the other panes back on a vertical wheel.
                                let mut target = offsets[i];
                                if horizontal {
                                    target.x = offset.x;
                                }
                                if vertical {
                                    target.y = if offset.y <= px(0.) {
                                        px(0.)
                                    } else {
                                        offset.y + deltas[i]
                                    };
                                }
                                if target != offsets[i] {
                                    input
                                        .update(cx, |state, cx| state.sync_code_scroll(target, cx));
                                }
                            }
                            scroll.set(Some(inputs.each_ref().map(|i| i.read(cx).code_scroll())));
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }
}
