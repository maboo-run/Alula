//! Continuous HSV picker. Keep the unrounded components during a drag so that
//! crossing black or a neutral gray does not lose the selected hue.
use super::*;
use alula_platform::i18n::tr;

const WIDTH: f32 = 240.;
const HEIGHT: f32 = 132.;

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Hue,
    Field,
}

enum Target {
    Accent,
    Token { original: String },
}

pub(in crate::ui) struct Palette {
    target: Target,
    hue: f32,
    saturation: f32,
    value: f32,
    drag: Option<Axis>,
}

impl Palette {
    fn new(target: Target, active: Rgba) -> Self {
        let c = Hsla::from(active);
        let value = c.l + c.s * c.l.min(1. - c.l);
        Self {
            target,
            hue: c.h,
            saturation: if value == 0. {
                0.
            } else {
                2. * (1. - c.l / value)
            },
            value,
            drag: None,
        }
    }

    fn color(&self) -> Rgba {
        let light = self.value * (1. - self.saturation * 0.5);
        let sat = if light == 0. || light == 1. {
            0.
        } else {
            (self.value - light) / light.min(1. - light)
        };
        hsla(self.hue.fract(), sat, light, 1.).to_rgb()
    }
}

impl Workspace {
    pub(in crate::ui) fn palette_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(key.key.as_str(), "escape" | "enter") {
            return false;
        }
        let Some(picker) = self.palette.as_ref() else {
            return false;
        };
        if key.key == "enter" {
            self.finish_palette(hex_value(picker.color()), w, cx);
        } else {
            if let Some(Palette {
                target: Target::Token { original },
                ..
            }) = self.palette.take()
            {
                self.color_input
                    .update(cx, |i, cx| i.set_value(original, w, cx));
            }
            cx.notify();
        }
        true
    }

    fn finish_palette(&mut self, color: u32, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.palette.take() else { return };
        match p.target {
            Target::Accent => {
                self.settings.custom_accent = Some(color);
                self.preference_changed("accent", w, cx);
            }
            Target::Token { .. } => {
                self.color_input
                    .update(cx, |i, cx| i.set_value(format!("#{color:06X}"), w, cx));
                cx.notify();
            }
        }
    }

    pub(in crate::ui) fn palette_button(
        &self,
        active: Rgba,
        accent: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let draft = if accent {
            active
        } else {
            parse_hex(&self.color_input.read(cx).value())
                .map(rgb)
                .unwrap_or(active)
        };
        let id = if accent { "accent-picker" } else { "palette" };
        gpui_component::popover::Popover::new(if accent {
            "accent-popup"
        } else {
            "color-popup"
        })
        .p_3()
        .trigger(
            Button::new(id)
                .debug_selector(move || id.into())
                .selected(accent && self.settings.custom_accent.is_some())
                .small()
                .child(
                    div()
                        .size(px(14.))
                        .rounded_sm()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(draft),
                )
                .label(if accent {
                    tr("自定义")
                } else {
                    tr("选色")
                }),
        )
        .open(
            self.palette
                .as_ref()
                .is_some_and(|p| matches!(p.target, Target::Accent) == accent),
        )
        .on_open_change(cx.listener(move |s, open: &bool, _, cx| {
            s.palette = open.then(|| {
                let target = if accent {
                    Target::Accent
                } else {
                    Target::Token {
                        original: s.color_input.read(cx).value().to_string(),
                    }
                };
                Palette::new(target, draft)
            });
            cx.notify();
        }))
        .content(move |_, _, cx| view.update(cx, |s, cx| s.palette_panel(cx)))
        .into_any_element()
    }

    fn pick(
        &mut self,
        axis: Axis,
        bounds: Bounds<Pixels>,
        point: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.palette.as_mut() else {
            return;
        };
        let x = ((point.x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        match axis {
            Axis::Hue => p.hue = x,
            Axis::Field => {
                p.saturation = x;
                p.value = 1. - ((point.y - bounds.top()) / bounds.size.height).clamp(0., 1.);
            }
        }
        if matches!(p.target, Target::Token { .. }) {
            let hex = format!("#{:06X}", hex_value(p.color()));
            self.color_input.update(cx, |i, cx| i.set_value(hex, w, cx));
        }
        cx.notify();
    }

    fn picker_surface(&self, axis: Axis, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let dragging = self.palette.as_ref().is_some_and(|p| p.drag == Some(axis));
        canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hit, w, _| {
                if dragging {
                    let drag = view.clone();
                    w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                        if phase.capture() {
                            drag.update(cx, |s, cx| {
                                if let Some(p) = &mut s.palette
                                    && p.drag == Some(axis)
                                {
                                    if e.dragging() {
                                        s.pick(axis, bounds, e.position, w, cx);
                                    } else {
                                        p.drag = None;
                                        cx.notify();
                                    }
                                }
                            });
                        }
                    });
                    let end = view.clone();
                    w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                        if phase.capture() && e.button == MouseButton::Left {
                            end.update(cx, |s, cx| {
                                if let Some(p) = &mut s.palette
                                    && p.drag == Some(axis)
                                {
                                    p.drag = None;
                                    s.pick(axis, bounds, e.position, w, cx);
                                }
                            });
                        }
                    });
                }
                w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                    if phase.bubble() && e.button == MouseButton::Left && hit.is_hovered(w) {
                        view.update(cx, |s, cx| {
                            if let Some(p) = &mut s.palette {
                                p.drag = Some(axis);
                                s.pick(axis, bounds, e.position, w, cx);
                            }
                        });
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn palette_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = &self.palette else {
            return div().into_any_element();
        };
        let current = hex_value(p.color());
        let gradient = |angle, a: Hsla, b: Hsla| {
            linear_gradient(angle, linear_color_stop(a, 0.), linear_color_stop(b, 1.))
        };
        let hue = |h: f32| hsla(h.fract(), 1., 0.5, 1.);
        let marker = |x: f32, y: f32| {
            div()
                .absolute()
                .size(px(12.))
                .left(px(x * WIDTH - 6.))
                .top(px(y - 6.))
                .rounded_full()
                .border_2()
                .border_color(rgb(0xffffff))
                .shadow_sm()
        };
        let swatches = [
            0x151515, 0x697586, 0xffffff, 0xef4444, 0xf97316, 0xeab308, 0x16a34a, 0x0d9488,
            0x2563eb, 0x7c3aed, 0xdb2777,
        ];
        div()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .children(swatches.into_iter().map(|color| {
                        div()
                            .id(("quick-color", color as usize))
                            .size(px(18.))
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(rgb(color))
                            .cursor_pointer()
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.finish_palette(color, w, cx);
                            }))
                    })),
            )
            .child(
                div()
                    .relative()
                    .debug_selector(|| "palette-field".into())
                    .w_full()
                    .h(px(HEIGHT))
                    .cursor_crosshair()
                    .bg(gradient(90., rgb(0xffffff).into(), hue(p.hue)))
                    .child(div().absolute().inset_0().bg(gradient(
                        180.,
                        hsla(0., 0., 0., 0.),
                        hsla(0., 0., 0., 1.),
                    )))
                    .child(marker(p.saturation, (1. - p.value) * HEIGHT).bg(p.color()))
                    .child(self.picker_surface(Axis::Field, cx)),
            )
            .child(
                div()
                    .relative()
                    .debug_selector(|| "palette-hue".into())
                    .w_full()
                    .flex()
                    .h(px(16.))
                    .cursor_pointer()
                    .children((0..6).map(|i| {
                        div().flex_1().h_full().bg(gradient(
                            90.,
                            hue(i as f32 / 6.),
                            hue((i + 1) as f32 / 6.),
                        ))
                    }))
                    .child(marker(p.hue, 8.).bg(hue(p.hue)))
                    .child(self.picker_surface(Axis::Hue, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(22.))
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(p.color()),
                    )
                    .child(format!("#{current:06X}"))
                    .child(div().flex_1())
                    .child(
                        Button::new("finish-color")
                            .debug_selector(|| "finish-color".into())
                            .small()
                            .label(if matches!(p.target, Target::Accent) {
                                tr("应用")
                            } else {
                                tr("完成")
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.finish_palette(current, w, cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Palette, hex_value, rgb};

    #[test]
    fn picker_round_trips_neutrals_and_saturated_channels() {
        for color in [
            0, 0xffffff, 0x808080, 0x010101, 0x00ff00, 0xff0000, 0x0000ff, 0x12bc7d, 0xfffefe,
        ] {
            let picker = Palette::new(super::Target::Accent, rgb(color));
            assert_eq!(hex_value(picker.color()), color);
        }
    }
}
