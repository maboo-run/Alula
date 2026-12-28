use super::*;
use alula_platform::i18n::tr;
use gpui_component::Icon;

impl Workspace {
    pub(in crate::ui) fn advanced_settings(&self, fields: Div, cx: &mut Context<Self>) -> Div {
        self.settings_panel(
            "languages-advanced",
            tr("高级设置"),
            |t| &mut t.advanced,
            self.go.advanced.then_some(fields),
            cx,
        )
    }

    pub(in crate::ui) fn custom_languages(&self, cx: &mut Context<Self>) -> Div {
        let fields = self
            .go
            .custom
            .then(|| div().py_3().child(self.extension_settings(cx)));
        self.settings_panel(
            "custom-languages",
            tr("自定义语言"),
            |t| &mut t.custom,
            fields,
            cx,
        )
    }

    fn settings_panel(
        &self,
        id: &'static str,
        label: &'static str,
        state: fn(&mut Tools) -> &mut bool,
        fields: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Div {
        let foreground = cx.theme().foreground;
        let title = div()
            .debug_selector(move || format!("{id}-title"))
            .child(label);
        let header = settings::heading(title, cx)
            .id(id)
            .debug_selector(move || id.into())
            .flex()
            .items_center()
            .gap_1()
            .h(rems(1.75))
            .hover(move |d| d.text_color(foreground))
            .cursor_pointer()
            .child(
                div()
                    .debug_selector(move || format!("{id}-chevron"))
                    .flex()
                    .items_center()
                    .child(
                        Icon::new(if fields.is_some() {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small(),
                    ),
            )
            .on_click(cx.listener(move |s, _, w, cx| {
                s.finish_number(w, cx);
                let open = state(&mut s.go);
                *open = !*open;
                s.focus.focus(w);
                cx.notify();
            }));
        let panel = div()
            .flex()
            .flex_col()
            .debug_selector(move || format!("{id}-panel"))
            .child(header);
        if let Some(fields) = fields {
            self.reveal_panel(panel.child(settings::card(cx).child(fields)), id)
        } else {
            panel
        }
    }

    // Only follow expansion and reflow. A wheel event must not pull the user
    // back to an editor or a different, previously opened section.
    pub(super) fn reveal_panel(&self, panel: Div, key: impl Into<ElementId>) -> Div {
        let scroll = self.go.language_scroll.clone();
        let key = key.into();
        panel.on_children_prepainted(move |children, w, cx| {
            let [row, editor] = children.as_slice() else {
                return;
            };
            let pane = scroll.bounds();
            let layout = Some((editor.size, pane.size));
            let last = w.use_keyed_state(key.clone(), cx, |_, _| std::cell::Cell::new(None));
            let previous = last.read(cx).replace(layout);
            if previous == layout
                || (previous.is_some()
                    && (row.top() > pane.bottom() || editor.bottom() < pane.top()))
            {
                return;
            }
            let dy = (pane.bottom() - editor.bottom())
                .min(px(0.))
                .max(pane.top() - row.top());
            if dy != px(0.) {
                scroll.set_offset(scroll.offset() + point(px(0.), dy));
                let view = w.current_view();
                cx.defer(move |cx| cx.notify(view));
            }
        })
    }
}
