//! Preview the exact asset that was painted. Opening or copying an image
//! never changes the document selection, URL, zoom or source history.
use super::*;
use alula_platform::i18n::tr;

pub(in crate::ui::live_markdown) struct Viewer {
    bitmap: figures::Bitmap,
    restore: Option<FocusHandle>,
}

impl figures::Bitmap {
    pub(super) fn copy_image(&self, cx: &mut App) {
        if let Some(image) = &self.original {
            cx.write_to_clipboard(ClipboardItem::new_image(image));
        }
    }
}

impl Workspace {
    pub(in crate::ui::live_markdown) fn show_image_preview(
        &mut self,
        bitmap: figures::Bitmap,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let controls = &mut self.tools.controls;
        controls.active_image = None;
        controls.viewer = Some(Viewer {
            bitmap,
            restore: w.focused(cx),
        });
        self.focus.focus(w);
        cx.notify();
    }

    fn close_image_preview(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(viewer) = self.tools.controls.viewer.take() {
            if let Some(handle) = viewer.restore {
                handle.focus(w);
            }
            cx.notify();
        }
    }

    pub(super) fn preview_image_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(viewer) = &self.tools.controls.viewer else {
            return false;
        };
        match key.key.as_str() {
            "escape" => self.close_image_preview(w, cx),
            "c" if key.modifiers.platform || key.modifiers.control => viewer.bitmap.copy_image(cx),
            _ => {}
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(super) fn image_preview_layer(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let viewer = self.tools.controls.viewer.as_ref()?;
        let viewport = w.viewport_size();
        let pixels = viewer.bitmap.size(0);
        let aspect = pixels.width.0 as f32 / pixels.height.0 as f32;
        let width = (viewport.width - px(64.))
            .min((viewport.height - px(128.)) * aspect)
            .max(px(1.));
        let toolbar = crate::ui::popover_card(cx)
            .absolute()
            .top(px(12.))
            .right(px(16.))
            .occlude()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .child(
                Button::new("image-preview-copy")
                    .debug_selector(|| "image-preview-copy".into())
                    .small()
                    .ghost()
                    .icon(IconName::Copy)
                    .label(tr("复制图片"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(viewer) = &s.tools.controls.viewer {
                            viewer.bitmap.copy_image(cx);
                        }
                    })),
            )
            .child(
                Button::new("image-preview-close")
                    .debug_selector(|| "image-preview-close".into())
                    .small()
                    .ghost()
                    .icon(IconName::Close)
                    .tooltip(tr("关闭预览 (Esc)"))
                    .on_click(cx.listener(|s, _, w, cx| s.close_image_preview(w, cx))),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(black().opacity(0.84))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|s, _, w, cx| {
                                s.close_image_preview(w, cx);
                                w.prevent_default();
                                cx.stop_propagation();
                            }),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "image-preview-bitmap".into())
                        .occlude()
                        .w(width)
                        .h(width / aspect)
                        .child(
                            img(viewer.bitmap.render.clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                )
                .child(toolbar)
                .into_any_element(),
        )
    }
}
