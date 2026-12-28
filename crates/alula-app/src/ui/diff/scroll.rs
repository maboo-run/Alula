//! One scrollbar pair for the virtual list. Horizontal offsets are shared by
//! the two panes while line numbers and authors stay fixed.
use super::*;
use gpui_component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarShow};

#[derive(Clone)]
struct ReviewScroll {
    list: UniformListScrollHandle,
    x: Rc<Cell<f32>>,
    columns: f32,
    width: f32,
}

impl ReviewScroll {
    fn limit(&self, width: Pixels) -> f32 {
        (self.width - f32::from(width) / self.columns).max(0.)
    }
}

impl ScrollbarHandle for ReviewScroll {
    fn offset(&self) -> Point<Pixels> {
        point(px(-self.x.get() * self.columns), self.list.offset().y)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let width = self.list.0.borrow().base_handle.bounds().size.width;
        self.x
            .set((-f32::from(offset.x) / self.columns).clamp(0., self.limit(width)));
        self.list.set_offset(point(px(0.), offset.y));
    }

    fn content_size(&self) -> Size<Pixels> {
        size(
            px(self.width * self.columns),
            self.list.content_size().height,
        )
    }
}

impl Display {
    pub(in crate::ui) fn scroll_layer(
        &self,
        font: f32,
        header: Pixels,
        list: &UniformListScrollHandle,
    ) -> impl IntoElement {
        let pane = self.pane.clone();
        let painted_y = self.painted_y.clone();
        let selection = self.selection.clone();
        let unified = self.unified;
        let scroll = ReviewScroll {
            list: list.clone(),
            x: self.offset.clone(),
            columns: if self.unified { 1. } else { 2. },
            width: if self.wrap.key.is_some() {
                0.
            } else {
                self.columns[0].max(self.columns[1]) as f32 * font * 0.64
                    + self.gutter_width(font)
                    + 16.
            },
        };
        let bar = Scrollbar::new(&scroll)
            .id("diff-scroll")
            .scrollbar_show(ScrollbarShow::Hover);
        div()
            .absolute()
            .debug_selector(|| "diff-scrollbars".into())
            .top(header)
            .left_0()
            .bottom_0()
            .right_0()
            .child(
                canvas(
                    |rect, w, _| w.insert_hitbox(rect, HitboxBehavior::Normal),
                    move |rect, hit, w, _| {
                        painted_y.set(Some(scroll.offset().y));
                        selection.install(unified, w);
                        let width = f32::from(rect.size.width) / scroll.columns;
                        if pane.replace(width) != width {
                            w.request_animation_frame();
                        }
                        let limit = scroll.limit(rect.size.width);
                        let x = scroll.x;
                        if x.get() > limit {
                            x.set(limit);
                            w.request_animation_frame();
                        }
                        if limit == 0. {
                            return;
                        }
                        w.on_mouse_event(move |e: &ScrollWheelEvent, phase, w, cx| {
                            if !phase.capture() || !hit.should_handle_scroll(w) {
                                return;
                            }
                            let dx = f32::from(e.delta.pixel_delta(px(font + 9.)).x);
                            if dx != 0. {
                                x.set((x.get() - dx).clamp(0., limit));
                                cx.stop_propagation();
                                w.refresh();
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(bar)
    }
}

impl Workspace {
    /// Compare with the last painted offset so explicit jumps, restored views
    /// and reflows keep their own target even when several changes fit on screen.
    pub(in crate::ui) fn sync_scrolled_change(&mut self) {
        let list = self.diff_scroll.0.borrow();
        let y = list.base_handle.offset().y;
        let Some(previous) = self.display.painted_y.get() else {
            return;
        };
        if y == previous || list.deferred_scroll_to_item.is_some() || self.review.starts.len() < 2 {
            return;
        }
        let height = list.base_handle.bounds().size.height;
        let line = px(self.settings.font_size + 9.);
        let count = self.display.row_count();
        let top = (-y).clamp(px(0.), (line * count - height).max(px(0.)));
        let bottom = top + height;
        let first = (top / line).floor() as usize;
        let end = ((bottom / line).ceil() as usize).min(count);
        let center = (top + height / 2.) / line;
        let visible = (first..end).filter_map(|i| {
            let (index, _) = self.display.rows[self.display.unwrapped_row(i)];
            Some((self.review.blocks[index]?, (i as f32 + 0.5 - center).abs()))
        });
        self.change_index = if top == px(0.) {
            0
        } else if bottom >= line * count - px(1.) {
            self.review.starts.len() - 1
        } else if let Some((block, _)) = visible.min_by(|a, b| a.1.total_cmp(&b.1)) {
            block
        } else {
            // A large wheel or thumb movement can skip entire blocks.
            let next = self
                .review
                .starts
                .partition_point(|&row| self.display.visual(row) < first);
            self.change_index.clamp(
                next.saturating_sub(1),
                next.min(self.review.starts.len() - 1),
            )
        };
    }
}
