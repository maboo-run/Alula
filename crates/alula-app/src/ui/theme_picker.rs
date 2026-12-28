//! Common keyboard, scrolling, focus and deletion behavior for named themes.
use super::*;
use alula_platform::{i18n::tr, tf};

const THEME_ROW: f32 = 30.;
const VISIBLE_THEMES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Picker {
    Markdown,
    Colors(colors::Scope),
}

pub(super) struct Choices<'a> {
    pub names: Vec<&'a str>,
    pub presets: usize,
    pub current: usize,
}

impl Picker {
    fn prefix(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Colors(_) => "color",
        }
    }

    fn choices(self, p: &Settings) -> Choices<'_> {
        match self {
            Self::Markdown => markdown_style::choices(p),
            Self::Colors(scope) => scope.choices(p),
        }
    }
}

impl Workspace {
    fn set_theme_picker(
        &mut self,
        picker: Picker,
        open: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_cursor = open.then(|| (picker, picker.choices(&self.settings).current));
        if let Some((_, index)) = self.theme_cursor {
            let first = index.saturating_sub(VISIBLE_THEMES / 2);
            self.theme_scroll
                .set_offset(point(px(0.), px(-(first as f32) * THEME_ROW)));
        } else {
            self.focus.focus(w);
        }
        cx.notify();
    }

    pub(super) fn theme_picker_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((picker, i)) = self.theme_cursor else {
            return false;
        };
        let last = picker.choices(&self.settings).names.len() - 1;
        let next = match key.key.as_str() {
            "up" => i.saturating_sub(1),
            "down" => (i + 1).min(last),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                self.choose_theme(picker, i, w, cx);
                return true;
            }
            _ => {
                self.set_theme_picker(picker, false, w, cx);
                return key.key == "escape";
            }
        };
        self.theme_cursor = Some((picker, next));
        self.theme_scroll.scroll_to_item(next);
        cx.notify();
        true
    }

    fn choose_theme(&mut self, picker: Picker, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.set_theme_picker(picker, false, w, cx);
        match picker {
            Picker::Markdown => self.choose_markdown_theme(i, w, cx),
            Picker::Colors(scope) => self.choose_scheme(scope, i, w, cx),
        }
    }

    fn theme_choices(&self, picker: Picker, cx: &mut Context<Self>) -> AnyElement {
        use gpui_component::Icon;
        let prefix = picker.prefix();
        let Choices {
            names,
            current,
            presets,
        } = picker.choices(&self.settings);
        let rows = names.into_iter().enumerate().map(|(i, name)| {
            let imported = i >= presets;
            let label = if imported { name } else { tr(name) };
            let selected = i == current;
            let row = div()
                .id(("theme-entry", i))
                .w_full()
                .flex()
                .items_center()
                .flex_shrink_0()
                .h(px(THEME_ROW))
                .rounded_md()
                .when(i == presets, |d| {
                    d.border_t_1().border_color(cx.theme().border)
                })
                .when(self.theme_cursor == Some((picker, i)), |d| {
                    d.bg(cx.theme().primary.opacity(0.10))
                })
                .hover(|d| d.bg(cx.theme().primary.opacity(0.16)))
                .child(
                    div()
                        .id(("choose-theme", i))
                        .debug_selector(|| {
                            if imported {
                                format!("{prefix}-theme-{name}")
                            } else {
                                format!("{prefix}-theme-{i}")
                            }
                        })
                        .flex()
                        .items_center()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .gap_2()
                        .px_2()
                        .cursor_pointer()
                        .child(
                            div()
                                .w(px(15.))
                                .flex_shrink_0()
                                .text_color(cx.theme().primary)
                                .when(selected, |d| {
                                    d.debug_selector(|| format!("{prefix}-checked-{i}"))
                                        .child(Icon::new(IconName::Check).small())
                                }),
                        )
                        .child(div().min_w_0().truncate().child(label.to_owned()))
                        .tooltip({
                            let title = label.to_owned();
                            move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                            }
                        })
                        .on_click(cx.listener(move |s, _, w, cx| s.choose_theme(picker, i, w, cx))),
                );
            let editable = i > 0 && matches!(picker, Picker::Colors(_));
            row.when(editable, |d| {
                let rename = name.to_owned();
                d.child(
                    Button::new(("theme-rename", i))
                        .debug_selector(|| format!("{prefix}-rename-{name}"))
                        .small()
                        .ghost()
                        .icon(Icon::default().path("icons/alula-edit.svg"))
                        .tooltip(tf!("重命名「{label}」", "Rename “{label}”"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Picker::Colors(scope) = picker {
                                s.set_theme_picker(picker, false, w, cx);
                                s.begin_rename_scheme(scope, &rename, w, cx);
                            }
                        })),
                )
            })
            .when(imported || editable, |d| {
                let remove = name.to_owned();
                d.child(
                    Button::new(("theme-remove", i))
                        .debug_selector(|| format!("{prefix}-remove-{name}"))
                        .small()
                        .ghost()
                        .icon(Icon::default().path("icons/alula-trash.svg"))
                        .tooltip(tf!("删除「{label}」", "Delete “{label}”"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.set_theme_picker(picker, false, w, cx);
                            match picker {
                                Picker::Markdown => s.remove_markdown_theme(remove.clone(), w, cx),
                                Picker::Colors(scope) => {
                                    s.remove_scheme(scope, remove.clone(), w, cx)
                                }
                            }
                        })),
                )
            })
        });
        div()
            .id("theme-list")
            .debug_selector(|| format!("{prefix}-theme-list"))
            .w(px(246.))
            .flex()
            .flex_col()
            .text_sm()
            .max_h(px(THEME_ROW * VISIBLE_THEMES as f32))
            .track_scroll(&self.theme_scroll)
            .overflow_y_scroll()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .children(rows)
            .into_any_element()
    }

    pub(super) fn theme_picker(&self, picker: Picker, cx: &mut Context<Self>) -> AnyElement {
        let prefix = picker.prefix();
        let choices = picker.choices(&self.settings);
        let title = choices.names[choices.current];
        let title = if choices.current < choices.presets {
            tr(title)
        } else {
            title
        };
        let view = cx.entity();
        gpui_component::popover::Popover::new("theme-popup")
            .p_1()
            .trigger(
                Button::new("theme-picker")
                    .debug_selector(|| format!("{prefix}-theme-picker"))
                    .small()
                    .tooltip(title.to_owned())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .w(px(162.))
                            .child(
                                div()
                                    .debug_selector(|| format!("{prefix}-current-{title}"))
                                    .min_w_0()
                                    .truncate()
                                    .child(title.to_owned()),
                            )
                            .child(gpui_component::Icon::new(IconName::ChevronDown).small()),
                    ),
            )
            .open(
                self.theme_cursor
                    .is_some_and(|(active, _)| active == picker),
            )
            .on_open_change(
                cx.listener(move |s, open: &bool, w, cx| s.set_theme_picker(picker, *open, w, cx)),
            )
            .content(move |_, _, cx| view.update(cx, |s, cx| s.theme_choices(picker, cx)))
            .into_any_element()
    }
}
