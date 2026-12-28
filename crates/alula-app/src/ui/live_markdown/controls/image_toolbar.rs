//! The toolbar follows the painted image, independently of the text caret.
use super::*;
use alula_platform::i18n::tr;
use embeds::ImageAlign;

impl Marker {
    pub(super) fn sync_image(
        &self,
        view: &WeakEntity<Workspace>,
        area: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut App,
    ) {
        let Some(previous) = view
            .upgrade()
            .and_then(|v| v.read(cx).tools.controls.active_image.clone())
        else {
            return;
        };
        let hit = self
            .images
            .borrow()
            .iter()
            .find(|h| h.offset() == previous.offset() && h.bounds.intersects(&area))
            .cloned();
        if let Some(h) = &hit {
            if h.target.bitmap.is_some()
                && view.upgrade().is_some_and(|v| v.read(cx).tools.editing)
                && self
                    .hover(w.mouse_position())
                    .is_none_or(|hover| hover.offset() != h.offset())
            {
                image_panel::outline(h.bounds, w, cx);
            }
            if h.bounds == previous.bounds
                && h.target.range == previous.target.range
                && h.target.picture.alignment == previous.target.picture.alignment
                && h.target.bitmap.as_ref().map(|b| b.id)
                    == previous.target.bitmap.as_ref().map(|b| b.id)
            {
                return;
            }
        }
        let view = view.clone();
        cx.defer(move |cx| {
            let _ = view.update(cx, |s, cx| {
                if s.tools
                    .controls
                    .active_image
                    .as_ref()
                    .is_some_and(|h| h.offset() == previous.offset())
                {
                    s.tools.controls.active_image = hit;
                    cx.notify();
                }
            });
        });
    }
}

impl Workspace {
    pub(super) fn edit_active_image(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(hit) = self.tools.controls.active_image.take() {
            self.open_image_prompt(Some(hit), w, cx);
        }
    }
    pub(super) fn delete_active_image(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editable_block(cx).is_some()
            && let Some(hit) = self.tools.controls.active_image.take()
        {
            self.replace_markdown_text(hit.target.range, "", w, cx);
            self.reader.update(cx, |r, cx| r.focus(w, cx));
            cx.notify();
        }
    }
    pub(in crate::ui::live_markdown) fn copy_active_image(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tools.editing && self.editable_block(cx).is_none() {
            return false;
        }
        let Some(hit) = self.tools.controls.active_image.take() else {
            return false;
        };
        if let Some(bitmap) = &hit.target.bitmap {
            bitmap.copy_image(cx);
        } else {
            self.status = tr("图片尚未加载，无法复制").into();
        }
        if self.tools.editing {
            self.reader.update(cx, |r, cx| r.focus(w, cx));
        }
        cx.notify();
        true
    }
    fn align_active_image(&mut self, align: ImageAlign, w: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = &self.tools.controls.active_image else {
            return;
        };
        let Some(doc) = self.editable_block(cx) else {
            return;
        };
        if hit
            .target
            .picture
            .alignment
            .unwrap_or_else(|| doc.default_image_alignment(hit.offset()))
            == align
        {
            return;
        }
        let text = self.reader.read(cx).value();
        let markup = hit.target.aligned(&text, align);
        let range = hit.target.range.clone();
        self.tools.controls.retain_image = true;
        self.replace_markdown_text(range, &markup, w, cx);
        self.reader.update(cx, |r, cx| r.focus(w, cx));
        cx.notify();
    }
    pub(in crate::ui) fn image_toolbar(
        &self,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let hit = self.tools.controls.active_image.as_ref()?;
        let editing = self.tools.editing;
        let doc = if editing {
            self.editable_block(cx)?
        } else {
            self.tools.live.as_ref()?
        };
        let current = hit
            .target
            .picture
            .alignment
            .unwrap_or_else(|| doc.default_image_alignment(hit.offset()));
        let width = px(if editing { 214. } else { 38. });
        let position = point(
            hit.bounds.center().x - width * 0.5,
            (hit.bounds.top() - px(45.))
                .max(px(8.))
                .min(w.viewport_size().height - px(44.)),
        );
        let button = |id: &'static str, icon: &'static str, label: &'static str| {
            Button::new(id)
                .debug_selector(move || id.into())
                .small()
                .ghost()
                .w(px(28.))
                .h(px(28.))
                .icon(gpui_component::Icon::default().path(icon))
                .tooltip(label)
        };
        let align = |id, icon, label, value| {
            button(id, icon, label)
                .selected(current == value)
                .on_click(cx.listener(move |s, _, w, cx| s.align_active_image(value, w, cx)))
        };
        let divider = || div().w(px(1.)).h(px(16.)).bg(cx.theme().border);
        let card = crate::ui::popover_card(cx)
            .id("image-toolbar")
            .debug_selector(|| "image-toolbar".into())
            .occlude()
            .w(width)
            .h(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.tools.controls.active_image = None;
                cx.notify();
            }))
            .when(editing, |d| {
                d.child(
                    button("image-edit", "icons/alula-edit.svg", tr("修改链接"))
                        .on_click(cx.listener(|s, _, w, cx| s.edit_active_image(w, cx))),
                )
                .child(divider())
                .child(align(
                    "image-left",
                    "icons/alula-left.svg",
                    tr("左对齐"),
                    ImageAlign::Left,
                ))
                .child(align(
                    "image-center",
                    "icons/alula-center.svg",
                    tr("居中"),
                    ImageAlign::Center,
                ))
                .child(align(
                    "image-right",
                    "icons/alula-right.svg",
                    tr("右对齐"),
                    ImageAlign::Right,
                ))
                .child(divider())
            })
            .child(
                button("image-copy", "icons/copy.svg", tr("复制图片"))
                    .disabled(hit.target.bitmap.is_none())
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.copy_active_image(w, cx);
                    })),
            )
            .when(editing, |d| {
                d.child(
                    button("image-delete", "icons/alula-trash.svg", tr("删除图片"))
                        .on_click(cx.listener(|s, _, w, cx| s.delete_active_image(w, cx))),
                )
            });
        Some(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(card)
                .into_any_element(),
        )
    }
}
