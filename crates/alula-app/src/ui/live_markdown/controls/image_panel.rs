//! Image UI is anchored to painted pixels. The original UTF-8 range remains
//! untouched until the user confirms an address or finishes a resize.
use super::*;
use alula_platform::i18n::tr;

#[derive(Clone)]
pub(super) struct Target {
    pub range: Range<usize>,
    pub(super) picture: embeds::Picture,
    pub(super) bitmap: Option<figures::Bitmap>,
}

impl Target {
    pub(super) fn markup(&self, text: &str, url: &str, width: Option<u32>) -> String {
        self.rewrite(text, url, width, None)
    }

    pub(super) fn aligned(&self, text: &str, align: embeds::ImageAlign) -> String {
        self.rewrite(text, &self.picture.url, None, Some(align))
    }

    fn rewrite(
        &self,
        text: &str,
        url: &str,
        width: Option<u32>,
        align: Option<embeds::ImageAlign>,
    ) -> String {
        let pic = &self.picture;
        let raw = &text[self.range.clone()];
        if align.is_none() && width.is_none() && raw.starts_with("![") && pic.title.is_none() {
            return insert_image::markup(&pic.alt, url);
        }
        let attr = |s: &str| {
            s.replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('|', "&#124;")
        };
        if raw.starts_with('<') {
            // Keep unrelated attributes, spacing, quoting and any wrapper intact.
            let updated = embeds::IMAGE_ATTR.replace_all(raw, |c: &regex::Captures<'_>| {
                match c[1].to_ascii_lowercase().as_str() {
                    "align" if align.is_some() => String::new(),
                    "src" if width.is_none() && align.is_none() => {
                        format!(" src=\"{}\"", attr(url))
                    }
                    "width" | "height" if width.is_some() => String::new(),
                    _ => c[0].to_owned(),
                }
            });
            let mut tag = updated.into_owned();
            if let Some(value) = width {
                tag.insert_str(4, &format!(" width=\"{value}\""));
            }
            if let Some(value) = align {
                tag.insert_str(4, &format!(" align=\"{}\"", value.name()));
            }
            return tag;
        }
        let mut tag = format!("<img src=\"{}\" alt=\"{}\"", attr(url), attr(&pic.alt));
        if let Some(title) = &pic.title {
            tag.push_str(&format!(" title=\"{}\"", attr(title)));
        }
        if let Some(value) = width {
            tag.push_str(&format!(" width=\"{value}\""));
        }
        if let Some(value) = align {
            tag.push_str(&format!(" align=\"{}\"", value.name()));
        }
        tag.push('>');
        tag
    }
}

#[derive(Clone)]
pub(in crate::ui::live_markdown) struct ImageHit {
    pub(super) target: Target,
    pub(super) bounds: Bounds<Pixels>,
    limit: Pixels,
}

pub(in crate::ui) struct ImagePrompt {
    pub(super) target: Option<Target>,
    original: SharedString,
    range: Range<usize>,
    input: Entity<InputState>,
    anchor: Bounds<Pixels>,
    error: Option<String>,
}

fn validate(raw: &str) -> Result<(), String> {
    if raw.is_empty() || raw.contains(['\r', '\n', '<', '>', '"', '\\']) {
        return Err(tr("请输入图片地址或选择本地文件").into());
    }
    if raw.contains(':') || raw.starts_with('/') {
        let url = reqwest::Url::parse(raw).map_err(|_| tr("请输入 HTTPS 地址或项目内相对路径"))?;
        figures::remote::validate(&url).map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl Workspace {
    pub(super) fn open_image_prompt(
        &mut self,
        hit: Option<ImageHit>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_markdown_text(cx) {
            return;
        }
        let range = hit
            .as_ref()
            .map_or_else(|| self.source_selection(w, cx), |h| h.target.range.clone());
        let original = self.reader.read(cx).value();
        if original
            .get(range.clone())
            .is_none_or(|s| s.contains(['\r', '\n']))
        {
            self.status = tr("请选择单行文字作为图片说明").into();
            cx.notify();
            return;
        }
        let anchor = hit
            .as_ref()
            .map(|h| h.bounds)
            .or_else(|| self.reader.read(cx).caret_bounds())
            .unwrap_or_else(|| Bounds::new(w.mouse_position(), Size::default()));
        let target = hit.map(|h| h.target);
        let input =
            cx.new(|cx| InputState::new(w, cx).placeholder(tr("https://… 或项目内相对路径")));
        input.update(cx, |i, cx| {
            if let Some(t) = &target {
                i.set_value(t.picture.url.to_string(), w, cx);
                i.select_to(0, cx);
            }
            i.focus(w, cx);
        });
        self.tools.controls.active_image = None;
        self.tools.image_prompt = Some(ImagePrompt {
            target,
            original,
            range,
            anchor,
            input,
            error: None,
        });
        cx.notify();
    }

    // Only intercept Copy for the untouched, fully selected address. Once
    // someone edits the URL or selects a substring, use normal text copy.
    fn copy_selected_image(
        &mut self,
        _: &gpui_component::input::Copy,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.tools.image_prompt else {
            return;
        };
        let Some(target) = &panel.target else { return };
        let Some(bitmap) = &target.bitmap else { return };
        if panel.input.update(cx, |r, cx| {
            let url = r.value();
            !r.has_marked_text()
                && url.as_str() == target.picture.url.as_ref()
                && r.selected_text_range(false, w, cx)
                    .is_some_and(|s| s.range.len() == url.encode_utf16().count())
        }) {
            cx.stop_propagation();
            bitmap.copy_image(cx);
            self.close_image_prompt(w, cx);
        }
    }

    fn close_image_prompt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.tools.image_prompt = None;
        self.reader.update(cx, |r, cx| r.focus(w, cx));
        cx.notify();
    }

    fn apply_image_url(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.tools.image_prompt else {
            return;
        };
        let raw = panel.input.read(cx).value();
        let url = raw.trim();
        if let Err(message) = validate(url) {
            self.tools.image_prompt.as_mut().unwrap().error = Some(message);
            cx.notify();
            return;
        }
        if !self.can_edit_markdown_text(cx) || self.reader.read(cx).value() != panel.original {
            self.status = tr("插入位置已改变，请重新选择图片").into();
            self.close_image_prompt(w, cx);
            return;
        }
        let mut range = panel.range.clone();
        let markup = if let Some(target) = &panel.target {
            if url == target.picture.url.as_ref() {
                self.close_image_prompt(w, cx);
                return;
            }
            target.markup(&panel.original, url, None)
        } else {
            let link = insert_image::markup(&panel.original[range.clone()], url);
            self.image_lines(&panel.original, &mut range, &[link])
        };
        self.close_image_prompt(w, cx);
        self.replace_markdown_text(range, &markup, w, cx);
    }

    pub(in crate::ui) fn image_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.preview_image_key(k, w, cx) {
            return true;
        }
        if k.key == "escape"
            && let Some(drag) = self.tools.controls.resize.take()
        {
            drag.restore(&self.reader, cx);
            cx.notify();
        } else if let Some(panel) = &self.tools.image_prompt {
            if panel.input.read(cx).has_marked_text() {
                return true;
            }
            match k.key.as_str() {
                "escape" => self.close_image_prompt(w, cx),
                "enter" => self.apply_image_url(w, cx),
                _ => return true,
            }
        } else if let Some(hit) = &self.tools.controls.active_image {
            match k.key.as_str() {
                "c" if !self.tools.editing && (k.modifiers.platform || k.modifiers.control) => {
                    self.copy_active_image(w, cx);
                }
                _ if !self.tools.editing => {
                    self.tools.controls.active_image = None;
                    cx.notify();
                    if k.key != "escape" {
                        return false;
                    }
                }
                "escape" => {
                    self.tools.controls.active_image = None;
                    cx.notify();
                }
                "backspace" | "delete" => self.delete_active_image(w, cx),
                "enter" if k.modifiers.shift => {
                    // Selecting a picture leaves the input caret at its previous
                    // location. Insert inside the picture's cell, even if another
                    // paragraph still holds a text selection.
                    let at = hit.target.range.end;
                    let cell = self
                        .editable_block(cx)
                        .and_then(|doc| doc.table_at(hit.offset()));
                    self.tools.controls.active_image = None;
                    cx.notify();
                    if cell.is_none()
                        || k.modifiers.alt
                        || k.modifiers.control
                        || k.modifiers.platform
                    {
                        return false;
                    }
                    self.replace_markdown_text(at..at, "<br>", w, cx);
                    self.reader.update(cx, |r, cx| r.focus(w, cx));
                }
                "enter" => self.edit_active_image(w, cx),
                "c" if k.modifiers.platform || k.modifiers.control => return false,
                _ => {
                    self.tools.controls.active_image = None;
                    cx.notify();
                    return false;
                }
            }
        } else {
            return false;
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(in crate::ui) fn image_panel(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some(preview) = self.image_preview_layer(w, cx) {
            return Some(preview);
        }
        let panel = self.tools.image_prompt.as_ref()?;
        let editing = panel.target.is_some();
        let width = px(368.).min(w.viewport_size().width - px(24.));
        let anchor = panel.anchor;
        let below = w.viewport_size().height - anchor.bottom();
        let (corner, position) = if below < px(172.) && anchor.top() > below {
            (Corner::BottomLeft, anchor.origin - point(px(0.), px(8.)))
        } else {
            (
                Corner::TopLeft,
                anchor.bottom_left() + point(px(0.), px(8.)),
            )
        };
        let card = crate::ui::popover_card(cx)
            .id("image-panel")
            .capture_action(cx.listener(Self::copy_selected_image))
            .debug_selector(|| "image-panel".into())
            .occlude()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .w(width)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if editing {
                        tr("图片地址")
                    } else {
                        tr("插入图片")
                    }),
            )
            .child(
                div()
                    .debug_selector(|| "image-url".into())
                    .child(Input::new(&panel.input)),
            )
            .when_some(panel.error.clone(), |el, msg| {
                el.child(
                    div()
                        .debug_selector(|| "image-url-error".into())
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(msg),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("image-file")
                            .debug_selector(|| "image-file".into())
                            .small()
                            .ghost()
                            .icon(IconName::Folder)
                            .label(tr("选择本地图片…"))
                            .on_click(
                                cx.listener(|s, _, w, cx| s.insert_images(None, None, w, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("image-cancel")
                            .small()
                            .ghost()
                            .label(tr("取消"))
                            .on_click(cx.listener(|s, _, w, cx| s.close_image_prompt(w, cx))),
                    )
                    .child(
                        Button::new("image-apply")
                            .debug_selector(|| "image-apply".into())
                            .small()
                            .primary()
                            .label(if editing { tr("应用") } else { tr("插入") })
                            .on_click(cx.listener(|s, _, w, cx| s.apply_image_url(w, cx))),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(div().absolute().inset_0().occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| s.close_image_prompt(w, cx)),
                ))
                .child(
                    anchored()
                        .anchor(corner)
                        .position(position)
                        .snap_to_window_with_margin(px(12.))
                        .child(card),
                )
                .into_any_element(),
        )
    }
}

#[derive(Clone)]
pub(super) struct Resize {
    hit: ImageHit,
    corner: Corner,
    start: Point<Pixels>,
    width: Pixels,
    viewport: Option<(usize, Pixels)>,
    original: SharedString,
}

const CORNERS: [Corner; 4] = [
    Corner::TopLeft,
    Corner::TopRight,
    Corner::BottomLeft,
    Corner::BottomRight,
];

fn resize_cursor(corner: Corner) -> CursorStyle {
    match corner {
        Corner::TopLeft | Corner::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        Corner::TopRight | Corner::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

impl Controls {
    pub(in crate::ui::live_markdown) fn image_preview(&self) -> Option<(usize, u32)> {
        let drag = self.resize.as_ref()?;
        ((drag.width - drag.hit.bounds.size.width).abs() >= px(1.))
            .then(|| (drag.hit.offset(), f32::from(drag.width) as u32))
    }
}

impl Resize {
    // Shrinking a picture at EOF clamps scrolling. Anchor reversals and
    // cancellation to the viewport at mouse-down, before that clamp.
    fn restore(&self, reader: &Entity<InputState>, cx: &mut App) {
        if let Some((row, within)) = self.viewport {
            reader.update(cx, |r, _| r.restore_viewport_row(row, within));
        }
    }
    pub(super) fn cursor(&self) -> CursorStyle {
        resize_cursor(self.corner)
    }
    fn measure(&self, pos: Point<Pixels>) -> Pixels {
        let delta = pos - self.start;
        let size = self.hit.bounds.size;
        let aspect = size.width / size.height;
        let horizontal = if matches!(self.corner, Corner::TopLeft | Corner::BottomLeft) {
            -delta.x
        } else {
            delta.x
        };
        let vertical = if matches!(self.corner, Corner::TopLeft | Corner::TopRight) {
            -delta.y
        } else {
            delta.y
        };
        // Project the pointer onto the aspect-ratio diagonal. Switching the
        // dominant axis mid-drag used to cause sudden size changes.
        let dx = (horizontal * aspect + vertical) * aspect / (aspect * aspect + 1.);
        let max = self
            .hit
            .limit
            .min(px(480.) * aspect)
            .min(px(1280.))
            .max(px(1.));
        (size.width + dx)
            .clamp(px(20.).min(size.width).min(max), max)
            .round()
    }
    pub(super) fn paint(&self, marker: &Marker, w: &mut Window, cx: &mut App) {
        let hits = marker.images.borrow();
        let Some(hit) = hits.iter().find(|h| h.offset() == self.hit.offset()) else {
            return;
        };
        let target = hit.bounds;
        outline(target, w, cx);
        let label = format!(
            "{} × {}",
            f32::from(target.size.width.round()) as u32,
            f32::from(target.size.height.round()) as u32
        );
        let mut style = w.text_style();
        style.color = cx.theme().background;
        let line = w.text_system().shape_line(
            label.clone().into(),
            px(12.),
            &[style.to_run(label.len())],
            None,
        );
        let origin = target.origin - point(px(0.), px(23.));
        w.paint_quad(fill(
            Bounds::new(origin, size(line.width + px(12.), px(21.))),
            cx.theme().foreground,
        ));
        let _ = line.paint(origin + point(px(6.), px(0.)), px(21.), w, cx);
    }
}

pub(super) fn outline(b: Bounds<Pixels>, w: &mut Window, cx: &App) {
    let color = cx.theme().primary;
    w.paint_quad(quad(
        b,
        px(2.),
        transparent_black(),
        px(1.),
        color,
        BorderStyle::Solid,
    ));
    for corner in CORNERS {
        w.paint_quad(quad(
            Bounds::centered_at(b.corner(corner), size(px(12.), px(12.))),
            px(6.),
            color,
            px(1.5),
            cx.theme().background,
            BorderStyle::Solid,
        ));
    }
}

impl ImageHit {
    pub(in crate::ui::live_markdown) fn offset(&self) -> usize {
        self.target.range.start
    }
    fn grip(&self, pos: Point<Pixels>) -> Option<Corner> {
        self.target.bitmap.as_ref()?;
        let size = self.bounds.size;
        let radius = px(9.).min(size.width * 0.35).min(size.height * 0.35);
        CORNERS.into_iter().find(|&corner| {
            let delta = pos - self.bounds.corner(corner);
            delta.x.abs() <= radius && delta.y.abs() <= radius
        })
    }
}

impl Marker {
    pub(in crate::ui::live_markdown) fn image(
        &self,
        range: Range<usize>,
        pic: &embeds::Picture,
        bounds: Bounds<Pixels>,
        bitmap: Option<&figures::Bitmap>,
        limit: Pixels,
    ) {
        #[cfg(test)]
        IMAGE_HIT.set(Some(bounds));
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| f.images.push(bounds));
        self.images.borrow_mut().push(ImageHit {
            target: Target {
                range,
                picture: pic.clone(),
                bitmap: bitmap.cloned(),
            },
            bounds,
            limit,
        });
    }

    pub(in crate::ui::live_markdown) fn hover(&self, pos: Point<Pixels>) -> Option<ImageHit> {
        self.images
            .borrow()
            .iter()
            .find(|hit| hit.grip(pos).is_some() || hit.bounds.contains(&pos))
            .cloned()
    }

    pub(super) fn draw_grip(&self, hitbox: &Hitbox, w: &mut Window, cx: &App) {
        if let Some(hit) = self.hover(w.mouse_position()) {
            let cursor = hit
                .grip(w.mouse_position())
                .map_or(CursorStyle::PointingHand, resize_cursor);
            w.set_cursor_style(cursor, hitbox);
            if hit.target.bitmap.is_some() {
                outline(hit.bounds, w, cx);
            }
        }
    }
}

impl Workspace {
    pub(in crate::ui::live_markdown) fn image_press(
        &mut self,
        marker: &Marker,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if e.button != MouseButton::Left
            || e.modifiers != Modifiers::default()
            || self.reader.read(cx).has_marked_text()
        {
            return false;
        }
        let Some(hit) = marker.hover(e.position) else {
            if self.tools.controls.active_image.take().is_some() {
                cx.notify();
            }
            return false;
        };
        if e.click_count == 2
            && hit.bounds.contains(&e.position)
            && let Some(bitmap) = &hit.target.bitmap
        {
            self.show_image_preview(bitmap.clone(), w, cx);
            w.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if self.tools.editing && self.editable_block(cx).is_none() {
            return false;
        }
        self.tools.controls.selection = None;
        self.tools.controls.drag = None;
        if !self.tools.editing {
            if hit.target.bitmap.is_none() || !hit.bounds.contains(&e.position) {
                return false;
            }
            self.tools.controls.active_image = Some(hit);
        } else if let Some(corner) = hit.grip(e.position) {
            self.tools.controls.active_image = None;
            self.tools.controls.resize = Some(Resize {
                corner,
                start: e.position,
                width: hit.bounds.size.width,
                viewport: self
                    .reader
                    .read(cx)
                    .viewport_rows()
                    .and_then(|(rows, _)| rows.last().map(|top| (rows.len() - 1, -*top))),
                hit,
                original: self.reader.read(cx).value(),
            });
        } else {
            self.tools.controls.active_image = Some(hit);
            self.reader.update(cx, |r, cx| r.focus(w, cx));
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }
    pub(super) fn resize_move(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.tools.controls.resize.as_mut() else {
            return false;
        };
        let next = drag.measure(pos);
        if drag.width != next {
            drag.width = next;
            drag.restore(&self.reader, cx);
            cx.notify();
        }
        cx.stop_propagation();
        true
    }
    pub(super) fn resize_end(
        &mut self,
        pos: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.tools.controls.resize.take() else {
            return;
        };
        cx.stop_propagation();
        cx.notify();
        drag.restore(&self.reader, cx);
        let width = drag.measure(pos);
        if (width - drag.hit.bounds.size.width).abs() < px(1.)
            || self.editable_block(cx).is_none()
            || self.reader.read(cx).value() != drag.original
        {
            return;
        }
        let target = drag.hit.target;
        let markup = target.markup(
            &drag.original,
            &target.picture.url,
            Some(f32::from(width) as u32),
        );
        self.replace_markdown_text(target.range, &markup, w, cx);
        self.reader.update(cx, |r, cx| r.focus(w, cx));
    }
}
