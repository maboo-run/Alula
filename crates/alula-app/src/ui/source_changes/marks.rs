//! The overview strip shares its projection with search and its changes with
//! the gutter. Register only painted marks, leaving gaps to the editor.
use super::*;
use crate::ui::viewport::SCROLLBAR_TRACK;
use std::rc::Rc;

const WIDTH: f32 = 5.;
const HIT_PADDING: f32 = 4.;

// Only document-relative geometry survives a frame. A scroll or a horizontal
// move does not change it. GPUI hitboxes and clipping masks are frame-local.
#[derive(Default)]
pub(super) struct Projection {
    height: Pixels,
    revision: u64,
    marks: Vec<Mark>,
}

struct Mark {
    rows: std::ops::Range<usize>,
    kind: alula_code::DiffKind,
    top: Pixels,
    bottom: Pixels,
}

impl Projection {
    fn build(
        diff: &alula_code::LineChanges,
        input: &InputState,
        height: Pixels,
        revision: u64,
    ) -> Self {
        #[cfg(test)]
        MARK_WORK.update(|(builds, hits, frames)| (builds + 1, hits, frames));
        let y = find::mark_y(Some(input), input.text().lines_len(), height);
        let mut blocks = diff.blocks.as_slice();
        let mut marks = Vec::new();
        while let Some(block) = blocks.first() {
            let start = block.rows.start;
            let split = start + block.added.min(block.removed);
            for rows in [start..split, split..block.rows.end] {
                if !rows.is_empty() {
                    marks.push(Mark {
                        top: px(y(rows.start)),
                        bottom: px(y(rows.end - 1) + 3.),
                        kind: diff.markers[rows.start],
                        rows,
                    });
                }
            }
            // Skip any remaining blocks projected onto the same pixel.
            let bottom = y(block.rows.end - 1);
            blocks = &blocks[1..];
            if blocks.first().is_some_and(|b| y(b.rows.end - 1) <= bottom) {
                let n = blocks.partition_point(|b| y(b.rows.end - 1) <= bottom);
                blocks = &blocks[n..];
            }
        }
        Self {
            height,
            revision,
            marks,
        }
    }

    fn at(&self, y: Pixels) -> Option<&Mark> {
        let n = self.marks.partition_point(|m| m.top <= y);
        self.marks.get(n.checked_sub(1)?).filter(|m| y < m.bottom)
    }

    fn bands(&self, same_color: bool) -> impl Iterator<Item = (&Mark, Pixels)> {
        self.marks
            .chunk_by(move |a, b| b.top <= a.bottom && (!same_color || a.kind == b.kind))
            .map(|band| (&band[0], band[band.len() - 1].bottom))
    }
}

fn strip_left(pane: Bounds<Pixels>) -> Pixels {
    pane.right() - px(SCROLLBAR_TRACK.max(find::MARK_WIDTH) + 1. + WIDTH)
}

impl Changes {
    pub fn hovered_mark(&self) -> Option<usize> {
        self.hover.as_ref().map(|p| p.anchor)
    }
}

impl Workspace {
    pub(in crate::ui) fn clear_mark_hover(&mut self, cx: &mut Context<Self>) {
        if self.source_changes.hover.take().is_some() {
            cx.notify();
        }
    }

    fn hover_mark(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        if row == self.source_changes.hovered_mark() {
            return;
        }
        let input = self.reader.read(cx);
        let state = &mut self.source_changes;
        let hover = row.and_then(|row| {
            let index = state.diff.block_at(row)?;
            Some(Preview::for_mark(
                state,
                index,
                row,
                input.text().line_start_offset(row),
            ))
        });
        state.hover = hover;
        cx.notify();
    }

    pub(in crate::ui) fn source_change_marks(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.source_changes.diff.blocks.is_empty() {
            return None;
        }
        let view = cx.weak_entity();
        let layout = view.clone();
        let active = self.marks_active() && !self.reader.read(cx).has_marked_text();
        let hover = self.source_changes.hovered_mark();
        let card = self
            .source_changes
            .hover
            .as_ref()
            .filter(|_| active)
            .map(|p| p.mark_card(&self.source_changes, cx));
        Some(
            canvas(
                move |pane, w, cx| {
                    let marks = layout
                        .read_with(cx, |s, cx| s.mark_projection(pane.size.height, cx))
                        .unwrap_or_default();
                    let left = strip_left(pane);
                    let mut hits = Vec::new();
                    if active {
                        for (first, bottom) in marks.bands(false) {
                            let bounds = Bounds::new(
                                point(left - px(HIT_PADDING), pane.top() + first.top),
                                size(px(WIDTH + HIT_PADDING), bottom - first.top),
                            );
                            hits.push(
                                w.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll),
                            );
                        }
                    }
                    #[cfg(test)]
                    MARK_WORK
                        .update(|(builds, count, frames)| (builds, count + hits.len(), frames + 1));
                    let card = card.and_then(|card| {
                        let mouse = w.mouse_position();
                        let row = hover?;
                        if mouse.x < left - px(HIT_PADDING)
                            || mouse.x >= left + px(WIDTH)
                            || !marks.at(mouse.y - pane.top())?.rows.contains(&row)
                        {
                            return None;
                        }
                        let width = (pane.size.width - px(32.)).clamp(px(1.), px(520.));
                        let mut card = card.w(width).max_h(pane.size.height).into_any_element();
                        let size = card.layout_as_root(
                            gpui::size(width.into(), AvailableSpace::MinContent),
                            w,
                            cx,
                        );
                        let y = (mouse.y - size.height / 2.)
                            .min(pane.bottom() - size.height)
                            .max(pane.top());
                        card.prepaint_at(point(left - width - px(10.), y), w, cx);
                        Some(card)
                    });
                    (marks, hits, card)
                },
                move |pane, (marks, hits, card), w, cx| {
                    #[cfg(test)]
                    PAINTED_CHANGE_MARKS.with_borrow_mut(Vec::clear);
                    for (first, bottom) in marks.bands(true) {
                        let rect = Bounds::new(
                            point(strip_left(pane), pane.top() + first.top),
                            size(px(WIDTH), bottom - first.top),
                        );
                        if let Some(color) = marker_color(first.kind) {
                            w.paint_quad(fill(rect, color));
                        }
                        #[cfg(test)]
                        PAINTED_CHANGE_MARKS.with_borrow_mut(|v| v.push((first.kind, rect)));
                    }
                    if let Some(mut card) = card {
                        card.paint(w, cx);
                    }
                    if active {
                        listen(view, marks, hits, pane, hover, w);
                    }
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    fn mark_projection(&self, height: Pixels, cx: &App) -> Rc<Projection> {
        let input = self.reader.read(cx);
        let revision = input.code_row_revision();
        let mut cached = self.source_changes.projection.borrow_mut();
        if let Some(projection) = &*cached
            && projection.height == height
            && projection.revision == revision
        {
            return projection.clone();
        }
        let projection = Rc::new(Projection::build(
            &self.source_changes.diff,
            input,
            height,
            revision,
        ));
        *cached = Some(projection.clone());
        projection
    }
}

fn listen(
    view: WeakEntity<Workspace>,
    marks: Rc<Projection>,
    hits: Vec<Hitbox>,
    pane: Bounds<Pixels>,
    hover: Option<usize>,
    w: &mut Window,
) {
    for hit in &hits {
        w.set_cursor_style(CursorStyle::PointingHand, hit);
    }
    let hits = Rc::new(hits);
    let reader_view = view.clone();
    let target = move |w: &Window, cx: &App| {
        let p = w.mouse_position();
        let strip = hits.first()?;
        if p.x < strip.left() || p.x >= strip.right() {
            return None;
        }
        let n = hits.partition_point(|hit| hit.top() <= p.y);
        let hit = hits.get(n.checked_sub(1)?)?;
        if !hit.is_hovered(w) {
            return None;
        }
        let mark = marks.at(p.y - pane.top())?;
        // Short spans fit in one preview. In longer spans (including whole
        // new files), invert the painted visual projection, including wraps.
        if mark.rows.len() <= Preview::SAMPLE_ROWS {
            return Some(mark.rows.start);
        }
        reader_view
            .read_with(cx, |s, cx| {
                let input = s.reader.read(cx);
                let y = find::mark_y(Some(input), input.text().lines_len(), pane.size.height);
                let at = f32::from(p.y - pane.top()) - 1.5;
                let mut rows = mark.rows.clone();
                while rows.len() > 1 {
                    let middle = rows.start + rows.len() / 2;
                    if y(middle) <= at {
                        rows.start = middle;
                    } else {
                        rows.end = middle;
                    }
                }
                rows.start
            })
            .ok()
    };
    let moved = target.clone();
    let mut last = hover;
    let owner = view.clone();
    w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
        if phase.capture() {
            let row = if e.pressed_button.is_none() {
                moved(w, cx)
            } else {
                None
            };
            if row != last {
                last = row;
                let _ = owner.update(cx, |s, cx| {
                    if s.source_changes.selected().is_none() {
                        s.hover_mark(row, cx);
                    }
                });
            }
        }
    });
    if hover.is_some() {
        let owner = view.clone();
        w.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
            if phase.capture() {
                let _ = owner.update(cx, |s, cx| s.clear_mark_hover(cx));
            }
        });
        let owner = view.clone();
        w.on_mouse_event(move |_: &ScrollWheelEvent, phase, _, cx| {
            if phase.capture() {
                let _ = owner.update(cx, |s, cx| s.clear_mark_hover(cx));
            }
        });
    }
    w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
        if !phase.capture() {
            return;
        }
        if e.button == MouseButton::Left
            && let Some(row) = target(w, cx)
        {
            cx.stop_propagation();
            let _ = view.update(cx, |s, cx| {
                s.close_source_change(cx);
                if s.marks_active() && s.source_changes.diff.block_at(row).is_some() {
                    s.jump_to_change(row, w, cx);
                }
            });
        } else if hover.is_some() {
            let _ = view.update(cx, |s, cx| s.clear_mark_hover(cx));
        }
    });
}
