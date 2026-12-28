//! Only file tabs reorder by dragging. Hit-test the original slots so
//! unequal tab widths and animated siblings cannot flip the target back.
use super::*;

#[derive(Clone)]
struct Drag {
    path: PathBuf,
    generation: u64,
}

pub(in crate::ui) struct Preview {
    drag: Drag,
    bounds: Vec<Bounds<Pixels>>,
    from: usize,
    to: usize,
    offsets: Vec<Pixels>,
    last: Instant,
    visible: bool,
    vertical: bool,
}

impl Preview {
    fn retarget(&mut self, pos: Point<Pixels>, pinned: usize, now: Instant) {
        let Some((target, _)) = self
            .bounds
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                self.vertical || b.top() <= pos.y + px(3.) && b.bottom() >= pos.y - px(3.)
            })
            .min_by_key(|(_, b)| {
                if self.vertical {
                    (pos.y - pos.y.clamp(b.top(), b.bottom())).abs()
                } else {
                    (pos.x - pos.x.clamp(b.left(), b.right())).abs()
                }
            })
        else {
            return;
        };
        let next = crate::tabs::destination(self.from, target, pinned);
        if self.to == next {
            return;
        }
        let size = self.bounds[self.from].size;
        let distance = if self.vertical {
            size.height
        } else {
            size.width
        } + px(4.);
        // Start each displaced caption at its previous visual position.
        for i in self.to.min(next)..self.to.max(next) {
            let index = if i >= self.from { i + 1 } else { i };
            if self.vertical || self.bounds[index].top() == self.bounds[self.from].top() {
                self.offsets[index] += if next > self.to { distance } else { -distance };
            }
        }
        self.to = next;
        self.last = now;
    }
    fn frame(&mut self, reduced: bool, now: Instant, w: &Window) {
        let dt = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        let mut running = false;
        for offset in &mut self.offsets {
            *offset *= (-40. * dt).exp();
            if reduced || offset.abs() < px(0.5) {
                *offset = px(0.)
            } else {
                running = true
            }
        }
        if running {
            w.request_animation_frame()
        }
    }
}

impl Workspace {
    pub(in crate::ui) fn tab_drag_frame(&mut self, reduced: bool, w: &Window, cx: &App) {
        let Some(p) = &mut self.tab_move else { return };
        let paths = self.reading.tabs.paths();
        if !cx.has_active_drag()
            || self.repo_generation != p.drag.generation
            || paths.len() != p.bounds.len()
            || paths.get(p.from) != Some(&p.drag.path)
        {
            self.tab_move = None;
        } else {
            p.frame(reduced, cx.background_executor().now(), w)
        }
    }

    pub(in crate::ui) fn file_tab_strip(
        &self,
        container: Stateful<Div>,
        cx: &mut Context<Self>,
        mut render: impl FnMut(usize, &PathBuf, Stateful<Div>, &mut Context<Self>) -> AnyElement,
    ) -> Stateful<Div> {
        let paths = self.reading.tabs.paths();
        let vertical = self.settings.right_tabs;
        let pinned = self.reading.tabs.pinned_count();
        let preview = self.tab_move.as_ref().filter(|p| p.visible);
        let mut order: Vec<_> = (0..paths.len()).collect();
        if let Some(p) = preview {
            order.remove(p.from);
            order.insert(p.to, p.from);
        }
        let scroll = &self.file_tabs_scroll;
        let viewport = scroll.clone();
        container
            .track_scroll(scroll)
            .on_drag_move(cx.listener(move |s, e: &DragMoveEvent<Drag>, _, cx| {
                let Some(p) = s.tab_move.as_mut() else {
                    return;
                };
                let before = (p.visible, p.to, viewport.offset());
                p.visible = e.bounds.contains(&e.event.position);
                if p.visible {
                    let mouse = e.event.position;
                    let mut offset = viewport.offset();
                    let max = viewport.max_offset();
                    let nudge = |position: Pixels, low: Pixels, high: Pixels| {
                        if position < low + px(14.) {
                            px(9.)
                        } else if position > high - px(14.) {
                            px(-9.)
                        } else {
                            px(0.)
                        }
                    };
                    if max.width > px(0.) {
                        offset.x = (offset.x + nudge(mouse.x, e.bounds.left(), e.bounds.right()))
                            .clamp(-max.width, px(0.));
                    }
                    if max.height > px(0.) {
                        offset.y = (offset.y + nudge(mouse.y, e.bounds.top(), e.bounds.bottom()))
                            .clamp(-max.height, px(0.));
                    }
                    viewport.set_offset(offset);
                    p.retarget(mouse - offset, pinned, cx.background_executor().now())
                }
                if before != (p.visible, p.to, viewport.offset()) {
                    cx.notify()
                }
            }))
            .on_drop(cx.listener(move |s, drag: &Drag, _, cx| {
                let Some(p) = s.tab_move.take() else { return };
                if drag.generation == s.repo_generation
                    && p.visible
                    && let Some(target) = s.reading.tabs.paths().get(p.to).cloned()
                {
                    s.reading.tabs.reorder(&drag.path, &target);
                }
                cx.notify();
            }))
            .children(order.into_iter().map(|i| {
                if let Some(p) = preview
                    && i == p.from
                {
                    return div()
                        .debug_selector(|| "file-drop-slot".into())
                        .flex_shrink_0()
                        .w(p.bounds[i].size.width)
                        .h(px(29.))
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().primary.opacity(0.56))
                        .bg(cx.theme().primary.opacity(0.09))
                        .into_any_element();
                }
                let path = &paths[i];
                let active = !self.editing_conflict && self.selected.as_ref() == Some(path);
                let view = cx.weak_entity();
                let slots = scroll.clone();
                let count = paths.len();
                let tab = tab_button(("tab-container", i), active, vertical, cx)
                    .relative()
                    .when(vertical, |d| d.w_full().min_w_0())
                    .when_some(preview, |d, p| {
                        if vertical {
                            d.top(p.offsets[i])
                        } else {
                            d.left(p.offsets[i])
                        }
                    })
                    .on_drag(
                        Drag {
                            path: path.clone(),
                            generation: self.repo_generation,
                        },
                        move |drag, offset, w, cx| {
                            let bounds: Vec<_> = (0..count)
                                .map(|i| slots.bounds_for_item(i).unwrap_or_default())
                                .collect();
                            let width = bounds[i].size.width;
                            let _ = view.update(cx, |s, cx| {
                                let mut p = Preview {
                                    drag: drag.clone(),
                                    vertical,
                                    from: i,
                                    to: i,
                                    visible: slots.bounds().contains(&w.mouse_position()),
                                    offsets: vec![px(0.); bounds.len()],
                                    bounds,
                                    last: cx.background_executor().now(),
                                };
                                p.retarget(w.mouse_position() - slots.offset(), pinned, p.last);
                                s.tab_move = Some(p);
                                cx.notify();
                            });
                            // GPUI reports the offset of the first move past its
                            // threshold, which can already be over another tab.
                            cx.new(|_| TabGhost {
                                path: drag.path.clone(),
                                width,
                                offset,
                            })
                        },
                    );
                render(i, path, tab, cx)
            }))
    }
}

struct TabGhost {
    path: PathBuf,
    width: Pixels,
    offset: Point<Pixels>,
}
impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(
                self.offset.x
                    - self
                        .offset
                        .x
                        .clamp(px(8.), (self.width - px(8.)).max(px(8.))),
            )
            .top(self.offset.y - px(3.))
            .opacity(0.92)
            .w(self.width)
            .h(px(29.))
            .flex()
            .items_center()
            .px_2()
            .rounded_md()
            .shadow_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().primary.opacity(0.35))
            .text_sm()
            .text_color(cx.theme().popover_foreground)
            .child(
                div().truncate().child(
                    self.path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ),
            )
    }
}

#[cfg(not(test))]
pub(in crate::ui) use alula_platform::desktop::move_window;
#[cfg(test)]
pub(in crate::ui) fn move_window(_: &Window) {
    WINDOW_DRAGS.set(WINDOW_DRAGS.get() + 1);
}
#[cfg(test)]
thread_local! {
    pub(in crate::ui) static WINDOW_DRAGS:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};
}

// The test platform only sees GPUI events, after AppKit has decided whether
// a press can move the window. Check the loaded native class without creating
// a window or sending events to the desktop.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn alula_drag_tabs_native_view_overrides_implicit_window_drag() {
        use std::ffi::{c_char, c_void};
        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *const c_void;
            fn sel_registerName(name: *const c_char) -> *const c_void;
            fn class_getInstanceMethod(
                class: *const c_void,
                selector: *const c_void,
            ) -> *const c_void;
        }
        // SAFETY: all names are static C strings. Query only registered classes,
        // and compare the runtime's method descriptors without invoking either.
        unsafe {
            let view = objc_getClass(c"GPUIView".as_ptr());
            let base = objc_getClass(c"NSView".as_ptr());
            assert!(!view.is_null() && !base.is_null());
            let selector = sel_registerName(c"mouseDownCanMoveWindow".as_ptr());
            let method = class_getInstanceMethod(view, selector);
            assert!(!method.is_null());
            assert_ne!(method, class_getInstanceMethod(base, selector));
        }
    }
}
