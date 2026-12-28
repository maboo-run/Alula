//! The dock reserves space. The hover panel slides over the document at a
//! constant width so neither the editor nor the tab titles reflow as it moves.
use super::*;
use alula_platform::i18n::tr;
use alula_view::Transition;
use gpui_component::menu::PopupMenu;
use std::{cell::Cell, rc::Rc};

const EDGE: f32 = 8.;
const SLIDE_MS: f64 = 160.;

struct Resize {
    start: Pixels,
    initial: f32,
    width: f32,
}

#[derive(Default)]
pub(in crate::ui) struct State {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    resize: Option<Resize>,
    menu: Option<Subscription>,
    pending: Option<(bool, Task<()>)>,
    open: bool,
    fraction: f32,
    slide: Option<(Transition, Instant)>,
    generation: u64,
}

impl State {
    #[cfg(test)]
    pub(in crate::ui) fn idle_hidden(&self) -> bool {
        self.fraction == 0. && self.slide.is_none() && self.pending.is_none() && !self.open
    }

    fn target(&self) -> bool {
        self.pending.as_ref().map_or(self.open, |p| p.0)
    }

    fn reset(&mut self) -> bool {
        let visible = self.resize.take().is_some() || self.open || self.fraction > 0.;
        self.menu = None;
        self.pending = None;
        self.slide = None;
        self.open = false;
        self.fraction = 0.;
        visible
    }

    fn reveal(&mut self, open: bool, cx: &mut Context<Workspace>) {
        self.pending = None;
        if self.open != open {
            let now = cx.background_executor().now();
            let slide = self
                .slide
                .get_or_insert_with(|| (Transition::new(self.open, SLIDE_MS), now));
            slide.1 = now;
            self.open = open;
            cx.notify();
        }
    }

    fn hover(&mut self, inside: bool, cx: &mut Context<Workspace>) {
        if self.menu.is_some() || self.resize.is_some() || self.target() == inside {
            return;
        }
        self.pending = None;
        if self.open == inside {
            return;
        }
        if inside && self.fraction > 0. {
            self.reveal(true, cx);
            return;
        }
        // Cancel on crossing back. No frame loop while waiting at the edge.
        let delay = if inside { 100 } else { 170 };
        let timer = cx.background_executor().timer(Duration::from_millis(delay));
        self.pending = Some((
            inside,
            cx.spawn(async move |weak, cx| {
                timer.await;
                let _ = weak.update(cx, |s, cx| s.right_tabs.reveal(inside, cx));
            }),
        ));
    }
}

impl Workspace {
    pub(in crate::ui) fn show_file_tabs(&self) -> bool {
        self.editing_conflict
            || self.page == Page::Code
                && (self.parked_merge.is_some()
                    || !self.reading.tabs.paths().is_empty()
                    || self.selected.is_none() && self.settings.new_file_double)
    }

    pub(in crate::ui) fn reset_right_tabs(&mut self, cx: &mut Context<Self>) {
        if self.right_tabs.reset() {
            cx.notify();
        }
    }

    fn right_tabs_available(&self) -> bool {
        self.settings.right_tabs
            && self.sidebar_visible()
            && self.show_file_tabs()
            && self.lookup.review.is_none()
            && self.page != Page::Settings
            && self.overlay == Overlay::None
            && self.dialog == Dialog::None
            && !self.terminal_maximized
    }

    pub(in crate::ui) fn toggle_right_tabs_pin(
        &mut self,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.right_tabs_available()
            || self.tab_move.is_some()
            || self.right_tabs.resize.is_some()
            || self.right_tabs.menu.is_some()
        {
            return false;
        }
        let panel = &mut self.right_tabs;
        panel.reset();
        self.settings.right_tabs_auto_hide = !self.settings.right_tabs_auto_hide;
        if self.settings.right_tabs_auto_hide {
            // Start from the visible dock. Keep the button under the pointer
            // until it leaves, or slide away for a shortcut from the editor.
            panel.open = true;
            panel.fraction = 1.;
            if !panel.bounds.get().contains(&w.mouse_position()) {
                panel.reveal(false, cx);
            }
        }
        self.save_settings();
        cx.notify();
        true
    }

    pub(super) fn right_tabs_pin_button(&self, cx: &mut Context<Self>) -> Button {
        let auto = self.settings.right_tabs_auto_hide;
        let icon = gpui_component::Icon::default()
            .path("icons/alula-pin.svg")
            .when(auto, |i| {
                i.rotate(gpui::radians(std::f32::consts::FRAC_PI_4))
            });
        Button::new("right-tabs-pin")
            .debug_selector(|| "right-tabs-pin".into())
            .small()
            .ghost()
            .icon(icon)
            .tooltip(self.shortcut_runtime.hint(
                "toggleRightTabsPin",
                if auto {
                    tr("固定右侧标签栏")
                } else {
                    tr("自动隐藏右侧标签栏")
                },
            ))
            .on_click(cx.listener(|s, _, w, cx| {
                s.toggle_right_tabs_pin(w, cx);
            }))
    }

    pub(in crate::ui) fn right_tabs_frame(&mut self, reduced: bool, w: &Window, cx: &App) {
        if !self.right_tabs_available() || self.right_tabs.generation != self.repo_generation {
            self.right_tabs.reset();
            self.right_tabs.generation = self.repo_generation;
            return;
        }
        let panel = &mut self.right_tabs;
        if let Some((transition, last)) = &mut panel.slide {
            let now = cx.background_executor().now();
            let dt = now.duration_since(*last).as_secs_f64() * 1000.;
            *last = now;
            panel.fraction = transition.advance(panel.open, dt, reduced);
            if transition.running() {
                w.request_animation_frame();
            } else {
                panel.slide = None;
            }
        }
    }

    // Both the dropdown and each tab's context menu can extend past the panel.
    pub(super) fn watch_tab_menu(owner: &Entity<Self>, w: &Window, cx: &mut Context<PopupMenu>) {
        if !owner.read(cx).settings.right_tabs {
            return;
        }
        let menu = cx.entity();
        owner.update(cx, |s, cx| {
            s.right_tabs.pending = None;
            s.right_tabs.menu = Some(cx.subscribe_in(&menu, w, |s, _, _: &DismissEvent, w, cx| {
                let state = &mut s.right_tabs;
                state.menu = None;
                if s.settings.right_tabs_auto_hide {
                    state.hover(state.bounds.get().contains(&w.mouse_position()), cx);
                }
            }));
        });
    }

    pub(in crate::ui) fn cancel_right_tabs_resize(&mut self, cx: &mut Context<Self>) -> bool {
        if self.right_tabs.resize.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    fn resize_right_tabs(&mut self, x: Pixels, release: bool, cx: &mut Context<Self>) {
        let panel = &mut self.right_tabs;
        let Some(drag) = &mut panel.resize else {
            return;
        };
        let delta = f32::from(drag.start - x);
        let width = (drag.initial + delta).clamp(
            Settings::MIN_RIGHT_TABS_WIDTH,
            Settings::MAX_RIGHT_TABS_WIDTH,
        );
        if release {
            // A narrow window can cap the displayed width below the saved one.
            let changed = delta.abs() >= 1.
                && width != self.settings.right_tabs_width
                && !(delta > 0. && width < self.settings.right_tabs_width);
            panel.resize = None;
            if changed {
                self.settings.right_tabs_width = width;
                self.save_settings();
            }
        } else if width != drag.width {
            drag.width = width;
        } else {
            return;
        }
        cx.notify();
    }

    fn right_tabs_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("right-tabs-resize")
            .debug_selector(|| "right-tabs-resize".into())
            .absolute()
            .left_0()
            .top_0()
            .h_full()
            .w(px(6.))
            .occlude()
            .cursor(CursorStyle::ResizeColumn)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    let panel = &mut s.right_tabs;
                    let width = f32::from(panel.bounds.get().size.width);
                    panel.pending = None;
                    panel.resize = Some(Resize {
                        start: e.position.x,
                        initial: width,
                        width,
                    });
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    pub(in crate::ui) fn with_right_tabs(&self, parent: Div, cx: &mut Context<Self>) -> Div {
        let auto = self.settings.right_tabs_auto_hide;
        let state = &self.right_tabs;
        let fraction = if auto {
            state.fraction
        } else {
            self.motion.fraction
        };
        let width = state
            .resize
            .as_ref()
            .map_or(self.settings.right_tabs_width, |d| d.width);
        let bounds = state.bounds.clone();
        let owner = cx.weak_entity();
        let resizing = state.resize.is_some();
        let open = state.open;
        let listen = resizing
            || auto
                && self.sidebar_visible()
                && self.overlay == Overlay::None
                && self.dialog == Dialog::None;
        let events = canvas(
            move |rect, w, _| {
                bounds.set(rect);
                listen.then(|| w.insert_hitbox(rect, HitboxBehavior::Normal))
            },
            move |_, hit, w, _| {
                if let Some(hit) = hit {
                    install_events(&owner, hit, open, fraction, resizing, w);
                }
            },
        )
        .absolute()
        .inset_0();
        let mut host = div().relative().flex_shrink_0().h_full();
        let mut parent = parent;
        if auto {
            // A separate rail keeps the editor's own scrollbar fully accessible.
            let tint = cx.theme().muted_foreground;
            parent = parent.child(
                div()
                    .id("right-tabs-edge")
                    .debug_selector(|| "right-tabs-edge".into())
                    .flex_shrink_0()
                    .w(px(EDGE))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(cx.theme().tab_bar_segmented)
                    .hover(|d| d.bg(cx.theme().accent))
                    .child(
                        div()
                            .rounded_full()
                            .w(px(3.))
                            .h(px(38.))
                            .bg(tint.opacity(0.55)),
                    ),
            );
            host = host
                .absolute()
                .top_0()
                .right_0()
                .w(px(width))
                .max_w(relative(0.82));
        } else {
            host = host
                .w(px(width * fraction))
                .max_w(relative(0.44 * fraction))
                .opacity(fraction);
        }
        if fraction > 0. {
            let panel = div()
                .relative()
                .size_full()
                .when(auto, |d| {
                    d.absolute()
                        .top_0()
                        .left(relative(1. - fraction))
                        .occlude()
                        .shadow_lg()
                })
                .child(self.file_tabs(cx))
                .when(fraction == 1., |d| d.child(self.right_tabs_handle(cx)));
            host = host.child(panel);
        }
        parent.child(host.child(events))
    }
}

fn install_events(
    owner: &WeakEntity<Workspace>,
    hit: Hitbox,
    open: bool,
    fraction: f32,
    resizing: bool,
    w: &mut Window,
) {
    let view = owner.clone();
    let bounds = hit.bounds;
    let left = if open {
        bounds.left()
    } else {
        bounds.right() - (bounds.size.width * fraction).max(px(EDGE))
    };
    if resizing {
        w.set_window_cursor_style(CursorStyle::ResizeColumn);
    }
    w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
        if !phase.capture() {
            return;
        }
        if resizing {
            if e.dragging() {
                let _ = view.update(cx, |s, cx| s.resize_right_tabs(e.position.x, false, cx));
                cx.stop_propagation();
            }
        } else if e.pressed_button.is_none() {
            // Include the outer panel's padding so aiming at the window edge works.
            // A terminal docked further right owns its own edge.
            let at_window_edge = w.viewport_size().width - bounds.right() <= px(3.)
                && e.position.x >= bounds.right()
                && (bounds.top()..bounds.bottom()).contains(&e.position.y);
            let inside = e.position.x >= left && (hit.is_hovered(w) || at_window_edge);
            if view
                .read_with(cx, |s, _| s.right_tabs.target() != inside)
                .unwrap_or(false)
            {
                let _ = view.update(cx, |s, cx| s.right_tabs.hover(inside, cx));
            }
        }
    });
    let view = owner.clone();
    w.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
        if (resizing || open) && phase.capture() && e.button == MouseButton::Left {
            let _ = view.update(cx, |s, cx| {
                if resizing {
                    s.resize_right_tabs(e.position.x, true, cx);
                    cx.stop_propagation();
                }
                if open {
                    s.right_tabs.hover(bounds.contains(&e.position), cx);
                }
            });
        }
    });
    if !resizing {
        if !open {
            let view = owner.clone();
            w.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase.capture() {
                    let _ = view.update(cx, |s, _| s.right_tabs.pending = None);
                }
            });
        }
        let view = owner.clone();
        w.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
            if phase.capture() {
                let _ = view.update(cx, |s, cx| s.right_tabs.hover(false, cx));
            }
        });
    }
}
