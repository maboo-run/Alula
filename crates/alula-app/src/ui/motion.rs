//! The view engine owns timing curves. GPUI lays out and hit-tests the same
//! clipped panel and only requests another frame while something is moving.
use alula_platform::i18n::tr;
mod popup;
use super::*;
use alula_view::Transition;

#[derive(Default)]
pub(super) struct Terminals {
    tabs: Vec<Entity<TerminalView>>,
    scroll: ScrollHandle,
    shell: String,
    active: usize,
}
impl Terminals {
    pub fn as_ref(&self) -> Option<&Entity<TerminalView>> {
        self.tabs.get(self.active)
    }
    pub fn is_some(&self) -> bool {
        self.as_ref().is_some()
    }
}

// Positions are in tab widths so resizing never changes the destination.
struct TabSlide {
    from: f32,
    to: usize,
    started: Instant,
}

pub(super) struct Motion {
    tab: Option<TabSlide>,
    pub tab_position: f32,
    terminal: Transition,
    terminal_open: bool,
    terminal_fraction: f32,
    terminal_size: [f32; 2],
    sidebar: Transition,
    visible: bool,
    pub fraction: f32,
    last: Instant,
    pub git_sheet: popup::Fade,
    pub git_dialog: popup::Fade,
    sheet: Option<Instant>,
    pub opacity: f32,
    pulse: Option<Instant>,
    pub emphasis: f32,
    pub diff_row: Option<usize>,
}
impl Motion {
    pub fn new(visible: bool) -> Self {
        Self {
            tab: None,
            tab_position: 0.,
            sidebar: Transition::new(visible, 190.),
            terminal: Transition::new(false, 185.),
            terminal_open: false,
            terminal_fraction: 0.,
            terminal_size: [255., 410.],
            visible,
            fraction: if visible { 1. } else { 0. },
            last: Instant::now(),
            git_sheet: popup::Fade::new("git-sheet-transition"),
            git_dialog: popup::Fade::new("git-dialog-transition"),
            sheet: None,
            opacity: 1.,
            pulse: None,
            emphasis: 0.,
            diff_row: None,
        }
    }
    pub fn tab_frame(&mut self, index: Option<usize>, reduced: bool, now: Instant, w: &Window) {
        let Some(index) = index else {
            self.tab = None;
            return;
        };
        let target = index as f32;
        let slide = self.tab.get_or_insert(TabSlide {
            from: target,
            to: index,
            started: now,
        });
        if slide.to != index {
            // Retarget from the last painted position, including rapid reversals.
            *slide = TabSlide {
                from: self.tab_position,
                to: index,
                started: now,
            };
        }
        let phase = now.duration_since(slide.started).as_secs_f64() / 0.16;
        self.tab_position = if reduced || phase >= 1. || slide.from == target {
            slide.from = target;
            target
        } else {
            w.request_animation_frame();
            slide.from + (target - slide.from) * alula_view::reveal(phase) as f32
        };
    }
    pub fn terminal_frame(&mut self, open: bool, reduced: bool, w: &Window) {
        let dt = if self.terminal_open == open {
            self.last.elapsed().as_secs_f64() * 1000.
        } else {
            0.
        };
        self.terminal_open = open;
        self.terminal_fraction = self.terminal.advance(open, dt, reduced);
        if self.terminal.running() {
            w.request_animation_frame()
        }
    }
    pub fn present(&mut self) {
        self.sheet = Some(Instant::now());
    }
    pub fn locate(&mut self, row: Option<usize>) {
        self.pulse = Some(Instant::now());
        self.diff_row = row;
    }
    pub(super) fn sidebar_frame(&mut self, visible: bool, reduced: bool, now: Instant, w: &Window) {
        let dt = if self.visible == visible {
            now.duration_since(self.last).as_secs_f64() * 1000.
        } else {
            0.
        };
        self.last = now;
        self.visible = visible;
        self.fraction = self.sidebar.advance(visible, dt, reduced);
        if self.sidebar.running() {
            w.request_animation_frame();
        }
    }

    pub fn frame(&mut self, visible: bool, reduced: bool, w: &Window) {
        let now = Instant::now();
        self.sidebar_frame(visible, reduced, now, w);
        let phase = |start: &mut Option<Instant>, ms: f64| {
            if let Some(t) = *start {
                let x = now.duration_since(t).as_secs_f64() * 1000. / ms;
                if x < 1. && !reduced {
                    return alula_view::reveal(x) as f32;
                }
                *start = None;
            }
            1.
        };
        self.opacity = 0.50 + 0.50 * phase(&mut self.sheet, 150.);
        self.emphasis = 1. - phase(&mut self.pulse, 600.);
        if self.sheet.is_some() || self.pulse.is_some() {
            w.request_animation_frame();
        }
    }

    pub(super) fn panels(
        &self,
        id: &'static str,
        width: f32,
        sidebar: AnyElement,
        body: AnyElement,
        cx: &App,
        on_resize: impl Fn(f32, &mut App) + 'static,
    ) -> AnyElement {
        let panel = |content: AnyElement| {
            div()
                .size_full()
                .p(px(3.))
                .bg(cx.theme().muted)
                .child(
                    div()
                        .size_full()
                        .rounded_lg()
                        .overflow_hidden()
                        .bg(cx.theme().background)
                        .child(content),
                )
                .into_any_element()
        };
        let sidebar = panel(sidebar);
        let body = panel(body);
        let min = 230.;
        let max = 480.;
        let width = width.clamp(min, max);
        let fraction = self.fraction;
        if fraction == 1. && self.visible {
            return h_resizable(id)
                .child(
                    resizable_panel()
                        .size(px(width))
                        .size_range(px(min)..px(max))
                        .child(sidebar),
                )
                .child(resizable_panel().child(body))
                .on_resize(move |state, _, cx| {
                    if let Some(w) = state.read(cx).sizes().first().copied() {
                        on_resize(f32::from(w).clamp(min, max), cx);
                    }
                })
                .into_any_element();
        }
        div()
            .flex()
            .size_full()
            .overflow_hidden()
            .when(fraction > 0., |d| {
                d.child(
                    div()
                        .h_full()
                        .w(px(width * fraction))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(div().w(px(width)).h_full().opacity(fraction).child(sidebar)),
                )
            })
            .child(div().flex_1().min_w_0().h_full().child(body))
            .into_any_element()
    }
}
impl Workspace {
    pub(super) fn reduced_motion(&self) -> bool {
        // Virtual windows use only their own preferences, independent of the host.
        self.settings.reduced_motion || (!cfg!(test) && alula_platform::prefers_reduced_motion())
    }

    pub(super) fn sidebar_visible(&self) -> bool {
        !self.settings.sidebar_collapsed && (!self.reading_expanded || self.page == Page::Settings)
    }

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.overlay == Overlay::Transfer {
            self.settings.transfer_sidebar_collapsed = !self.settings.transfer_sidebar_collapsed;
        } else {
            // Expanding the reader temporarily hides an otherwise open panel.
            // A request to show it must clear both reasons it may be hidden.
            self.settings.sidebar_collapsed = self.sidebar_visible();
            if self.page != Page::Settings {
                self.reading_expanded = false;
            }
        }
        self.save_settings();
        cx.notify()
    }

    pub(super) fn split(
        &self,
        sidebar: AnyElement,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.panel_pair(sidebar, body, false, cx)
    }
    pub(super) fn panel_pair(
        &self,
        sidebar: AnyElement,
        body: AnyElement,
        transfer: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (motion, id, width) = if transfer {
            (
                &self.transfer_motion,
                "transfer-content",
                self.settings.transfer_sidebar_width,
            )
        } else {
            (&self.motion, "main-content", self.settings.sidebar_width)
        };
        let view = cx.weak_entity();
        motion.panels(id, width, sidebar, body, cx, move |width, cx| {
            let _ = view.update(cx, |s, cx| {
                if transfer {
                    s.settings.transfer_sidebar_width = width;
                } else {
                    s.settings.sidebar_width = width;
                }
                s.save_settings();
                cx.notify();
            });
        })
    }

    pub(super) fn new_terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.as_ref() else {
            return;
        };
        match TerminalView::new(root, w, cx) {
            Ok(t) => {
                self.terminal.active = self.terminal.tabs.len();
                if self.terminal.tabs.is_empty() {
                    self.terminal.shell = alula_platform::detect_shell()
                        .ok()
                        .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
                        .unwrap_or_else(|| tr("终端").into());
                }
                self.terminal.tabs.push(t);
                self.terminal.scroll.scroll_to_item(self.terminal.active);
                self.terminal_visible = true;
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }
    fn remove_terminal(
        &mut self,
        tab: &Entity<TerminalView>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.terminal.tabs.iter().position(|t| t == tab) else {
            return;
        };
        self.terminal.tabs.remove(i);
        self.terminal.active = (self.terminal.active - usize::from(i < self.terminal.active))
            .min(self.terminal.tabs.len().saturating_sub(1));
        if let Some(t) = self.terminal.as_ref() {
            t.read(cx).focus_handle(cx).focus(w);
        } else {
            self.terminal_maximized = false;
            self.terminal_visible = false;
            self.focus.focus(w);
        }
        cx.notify()
    }
    pub(super) fn with_terminal(
        &self,
        body: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(view) = self
            .terminal
            .as_ref()
            .filter(|_| self.motion.terminal_fraction > 0. && !self.reading_expanded)
        else {
            return body;
        };
        let right = self.settings.terminal_right;
        let shell = &self.terminal.shell;
        let terminal = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(34.))
                    .bg(cx.theme().sidebar)
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("terminal-tabs")
                            .track_scroll(&self.terminal.scroll)
                            .flex()
                            .min_w_0()
                            .overflow_x_scroll()
                            .items_center()
                            .gap_1()
                            .children(self.terminal.tabs.iter().enumerate().map(|(i, tab)| {
                                let tab = tab.clone();
                                let title = format!(
                                    "{shell} {}{}",
                                    i + 1,
                                    if tab.read(cx).is_active() {
                                        ""
                                    } else {
                                        tr(" · 已退出")
                                    }
                                );
                                tabs::strip_tab(
                                    ("select-terminal", i),
                                    i == self.terminal.active,
                                    cx,
                                )
                                .child(div().px_2().child(title))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if let Some(t) = s.terminal.tabs.get(i) {
                                        s.terminal.active = i;
                                        t.read(cx).focus_handle(cx).focus(w);
                                        cx.notify();
                                    }
                                }))
                                .child(
                                    Button::new(("close-terminal", i))
                                        .debug_selector(|| format!("close-terminal-{i}"))
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Close)
                                        .tooltip(tr("关闭终端"))
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            cx.stop_propagation();
                                            s.remove_terminal(&tab, w, cx)
                                        })),
                                )
                            })),
                    )
                    .child(
                        Button::new("new-terminal")
                            .debug_selector(|| "new-terminal".into())
                            .small()
                            .ghost()
                            .icon(IconName::Plus)
                            .tooltip(tr("在当前项目新建终端"))
                            .on_click(cx.listener(|s, _, w, cx| s.new_terminal(w, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("terminal-dock")
                            .small()
                            .ghost()
                            .icon(if right {
                                IconName::PanelBottom
                            } else {
                                IconName::PanelRight
                            })
                            .tooltip(if right {
                                tr("停靠到底部")
                            } else {
                                tr("停靠到右侧")
                            })
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.terminal_maximized = false;
                                s.settings.terminal_right = !s.settings.terminal_right;
                                s.save_settings();
                                cx.notify()
                            })),
                    )
                    .child(
                        Button::new("terminal-fit")
                            .small()
                            .ghost()
                            .icon(if self.terminal_maximized {
                                IconName::Minimize
                            } else {
                                IconName::Maximize
                            })
                            .tooltip(tr("展开或还原终端"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.terminal_maximized = !s.terminal_maximized;
                                cx.notify()
                            })),
                    )
                    .child(
                        Button::new("terminal-hide")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronDown)
                            .tooltip(tr("收起终端，保留当前会话"))
                            .on_click(cx.listener(|s, _, w, cx| s.toggle_terminal(w, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(view.clone()));
        if self.terminal_maximized {
            return terminal.into_any_element();
        }
        let fraction = self.motion.terminal_fraction;
        let size = self.motion.terminal_size[usize::from(right)];
        if fraction < 1. {
            // Clip the full-sized terminal during the transition to keep PTY dimensions stable.
            let dimension = |d: Div, n: f32| {
                if right {
                    d.w(px(n)).h_full()
                } else {
                    d.h(px(n)).w(window.viewport_size().width)
                }
            };
            return div()
                .size_full()
                .flex()
                .when(!right, |d| d.flex_col())
                .child(div().flex_1().min_h_0().min_w_0().child(body))
                .child(
                    dimension(div(), size * fraction)
                        .flex_shrink_0()
                        .overflow_hidden()
                        .relative()
                        .child(
                            dimension(div().absolute().top_0().left_0(), size)
                                .opacity(fraction)
                                .child(terminal),
                        ),
                )
                .into_any_element();
        }
        let view = cx.weak_entity();
        let group = if right {
            h_resizable("terminal-right")
        } else {
            v_resizable("terminal-bottom")
        };
        group
            .child(resizable_panel().child(body))
            .child(resizable_panel().size(px(size)).child(terminal))
            .on_resize(move |state, _, cx| {
                if let Some(n) = state.read(cx).sizes().get(1).copied() {
                    let _ = view.update(cx, |s, _| {
                        s.motion.terminal_size[usize::from(right)] = n.into()
                    });
                }
            })
            .into_any_element()
    }
}
