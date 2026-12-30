use alula_platform::i18n::tr;
use alula_platform::{TerminalColor, TerminalSession, TerminalSnapshot};
use gpui::{prelude::FluentBuilder, *};
use std::{ops::Range, path::Path, sync::Arc, time::Duration};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone)]
struct Appearance {
    font: Font,
    size: f32,
    light: bool,
    overrides: [Option<u32>; 18],
}
impl Global for Appearance {}
impl Appearance {
    fn height(&self) -> f32 {
        (self.size * 1.38).round()
    }
    fn color(&self, color: TerminalColor) -> Rgba {
        let index = match color {
            TerminalColor::DefaultForeground => 16,
            TerminalColor::DefaultBackground => 17,
            TerminalColor::Indexed(i @ 0..=15) => i as usize,
            _ => return palette(color, self.light),
        };
        self.overrides[index]
            .map(rgb)
            .unwrap_or_else(|| palette(color, self.light))
    }
}

pub(super) fn configure(settings: &alula_platform::Settings, cx: &mut App) {
    let family = settings.terminal_font.clone().unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            "Menlo".into()
        } else {
            "Consolas".into()
        }
    });
    let light = light(settings, cx);
    let colors = settings.colors.get(if light {
        "terminal-light"
    } else {
        "terminal-dark"
    });
    let overrides = std::array::from_fn(|i| colors?.get(&key(i)).copied());
    // Each PTY column is addressable. Contextual alternates and ligatures
    // must not collapse adjacent shell characters into one glyph.
    let mut font = font(family);
    font.features = FontFeatures(Arc::new(
        ["liga", "calt", "clig", "kern"]
            .map(|tag| (tag.to_owned(), 0))
            .to_vec(),
    ));
    cx.set_global(Appearance {
        font,
        size: settings.terminal_size.clamp(10, 24) as f32,
        light,
        overrides,
    });
    cx.refresh_windows();
}

pub(super) fn light(settings: &alula_platform::Settings, cx: &App) -> bool {
    match settings.terminal_theme {
        alula_platform::Theme::System => {
            gpui_component::Theme::global(cx).mode == gpui_component::ThemeMode::Light
        }
        alula_platform::Theme::Light => true,
        alula_platform::Theme::Dark => false,
    }
}
pub(super) fn key(i: usize) -> String {
    match i {
        16 => "foreground".into(),
        17 => "background".into(),
        _ => format!("ansi{i}"),
    }
}
pub(super) fn preview(i: usize, cx: &App) -> Rgba {
    cx.global::<Appearance>().color(match i {
        16 => TerminalColor::DefaultForeground,
        17 => TerminalColor::DefaultBackground,
        _ => TerminalColor::Indexed(i as u8),
    })
}

type CellPoint = (usize, usize);

pub struct TerminalView {
    session: TerminalSession,
    screen: Arc<TerminalSnapshot>,
    focus: FocusHandle,
    viewport: Bounds<Pixels>,
    cell_width: Pixels,
    line_height: f32,
    dimensions: (u16, u16),
    selection: Option<(CellPoint, CellPoint)>,
    marked: String,
    marked_selection: Range<usize>,
    error: Option<String>,
    scroll_remainder: f32,
}

impl TerminalView {
    pub fn new(path: &Path, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        Self::spawn(window, cx, |rows, cols| {
            #[cfg(all(test, unix))]
            {
                TerminalSession::spawn_with_shell(path, Path::new("/bin/sh"), rows, cols)
            }
            #[cfg(not(all(test, unix)))]
            TerminalSession::spawn(path, rows, cols)
        })
    }

    pub fn spawn(
        window: &mut Window,
        cx: &mut App,
        start: impl FnOnce(u16, u16) -> anyhow::Result<TerminalSession>,
    ) -> anyhow::Result<Entity<Self>> {
        let dimensions = (24, 100);
        let session = start(dimensions.0, dimensions.1)?;
        let screen = Arc::new(session.snapshot());
        let entity = cx.new(|cx| {
            cx.spawn_in(window, async |weak, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                    if weak
                        .update_in(cx, |view: &mut Self, _, cx| {
                            if view.session.revision() != view.screen.revision {
                                view.screen = Arc::new(view.session.snapshot());
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            Self {
                session,
                screen,
                focus: cx.focus_handle(),
                dimensions,
                viewport: Bounds::default(),
                cell_width: px(8.0),
                line_height: cx.global::<Appearance>().height(),
                selection: None,
                marked: String::new(),
                marked_selection: 0..0,
                error: None,
                scroll_remainder: 0.0,
            }
        });
        entity.read(cx).focus.focus(window);
        Ok(entity)
    }

    pub fn is_active(&self) -> bool {
        !self.screen.exited
    }

    fn fit(&mut self, bounds: Bounds<Pixels>, width: Pixels, cx: &mut Context<Self>) {
        self.viewport = bounds;
        self.cell_width = width;
        self.line_height = cx.global::<Appearance>().height();
        let dimensions = (
            ((bounds.size.height / px(self.line_height)).floor() as u16).clamp(1, 1000),
            ((bounds.size.width / width).floor() as u16).clamp(2, 1000),
        );
        if dimensions != self.dimensions {
            match self.session.resize(dimensions.0, dimensions.1) {
                Ok(()) => self.dimensions = dimensions,
                Err(error) => self.error = Some(error.to_string()),
            }
            self.screen = Arc::new(self.session.snapshot());
            self.selection = None;
            cx.notify();
        }
    }

    fn send(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if self.screen.exited {
            return;
        }
        if self.screen.scroll_offset > 0 {
            self.session.scroll(-(self.screen.scroll_offset as i32));
        }
        self.selection = None;
        self.error = self
            .session
            .write(bytes)
            .err()
            .map(|error| error.to_string());
        cx.notify();
    }

    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        let clipboard = modifiers.platform || (modifiers.control && modifiers.shift);
        if clipboard && key.key == "c" {
            if let Some((start, end)) = self.selection {
                let text = self.session.select_text(start, end);
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        } else if clipboard && key.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let text = text.replace("\r\n", "\r").replace('\n', "\r");
                if self.screen.bracketed_paste {
                    let text = text.replace('\x1b', "");
                    self.send(format!("\x1b[200~{text}\x1b[201~").as_bytes(), cx);
                } else {
                    self.send(text.as_bytes(), cx);
                }
            }
        } else if let Some(bytes) = key_bytes(key, self.screen.application_cursor) {
            self.send(&bytes, cx);
        } else {
            // GPUI's platform input handler commits printable text and IME composition.
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn point_at(&self, point: Point<Pixels>) -> CellPoint {
        let relative = point - self.viewport.origin;
        let row = ((relative.y / px(self.line_height)).floor() as usize)
            .min(usize::from(self.dimensions.0) - 1);
        let column = ((relative.x / self.cell_width).floor() as usize)
            .min(usize::from(self.dimensions.1) - 1);
        (row, column)
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let fit_view = view.downgrade();
        let focus = self.focus.clone();
        let style = cx.global::<Appearance>().clone();
        let background = style.color(TerminalColor::DefaultBackground);
        let foreground = style.color(TerminalColor::DefaultForeground);
        let measure_font = style.font.clone();
        let font_size = style.size;
        let mut selection = self.selection;
        if let Some((first, second)) = selection
            && first > second
        {
            selection = Some((second, first));
        }
        let grid = canvas(
            move |bounds, window, cx| {
                let text = window.text_system();
                // Snap the advance once, never round the accumulated line length.
                let font_id = text.resolve_font(&measure_font);
                let advance = text.ch_advance(font_id, px(font_size)).unwrap_or(px(8.));
                let scale = window.scale_factor();
                let width = px((f32::from(advance) * scale).round().max(1.) / scale);
                window.defer(cx, move |_, cx| {
                    let _ = fit_view.update(cx, |view, cx| view.fit(bounds, width, cx));
                });
                width
            },
            move |bounds, width, window, cx| {
                let view_state = view.read(cx);
                let frame = Arc::clone(&view_state.screen);
                let marked = view_state.marked.clone();
                let active = focus.is_focused(window);
                window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
                paint_screen(
                    &frame,
                    selection,
                    &marked,
                    if active { frame.cursor } else { None },
                    bounds,
                    width,
                    &style,
                    window,
                    cx,
                );
            },
        )
        .size_full();

        div()
            .id("terminal-view")
            .debug_selector(|| "terminal-view".into())
            .track_focus(&self.focus)
            .key_context("Terminal")
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(background)
            .text_color(foreground)
            .on_key_down(cx.listener(Self::handle_key))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, event: &MouseDownEvent, window, cx| {
                            view.focus.focus(window);
                            let point = view.point_at(event.position);
                            view.selection = Some((point, point));
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                        if event.dragging()
                            && let Some((start, _)) = view.selection
                        {
                            view.selection = Some((start, view.point_at(event.position)));
                            cx.notify();
                        }
                    }))
                    .on_scroll_wheel(cx.listener(|view, event: &ScrollWheelEvent, _, cx| {
                        view.scroll_remainder +=
                            event.delta.pixel_delta(px(view.line_height)).y / px(view.line_height);
                        let lines = view.scroll_remainder.trunc() as i32;
                        if lines != 0 {
                            view.scroll_remainder -= lines as f32;
                            view.selection = None;
                            view.session.scroll(lines);
                            view.screen = Arc::new(view.session.snapshot());
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }))
                    .child(grid),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().px_2().child(error))
            })
            .when(self.screen.exited, |this| {
                this.child(div().px_2().child(tr("终端会话已退出")))
            })
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let utf16 = self.marked.encode_utf16().collect::<Vec<_>>();
        let start = range.start.min(utf16.len());
        let end = range.end.clamp(start, utf16.len());
        *actual = Some(start..end);
        Some(String::from_utf16_lossy(&utf16[start..end]))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.marked_selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.marked_selection = 0..0;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        self.marked_selection = 0..0;
        self.send(text.as_bytes(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.to_owned();
        let end = text.encode_utf16().count();
        self.marked_selection = selected.map_or(end..end, |range| {
            let start = range.start.min(end);
            start..range.end.clamp(start, end)
        });
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cursor = composition_position(
            self.screen.cursor.unwrap_or_default(),
            &self.marked,
            range.start,
            self.dimensions.1.into(),
        );
        Some(cell_bounds(
            bounds,
            self.cell_width,
            self.line_height,
            cursor,
            1,
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.marked_selection.start)
    }
}

fn cell_bounds(
    bounds: Bounds<Pixels>,
    width: Pixels,
    height: f32,
    (row, col): CellPoint,
    cells: usize,
) -> Bounds<Pixels> {
    Bounds::new(
        bounds.origin + point(width * col as f32, px(height * row as f32)),
        size(width * cells as f32, px(height)),
    )
}

#[allow(clippy::too_many_arguments)] // GPUI paint context and terminal geometry are passed together.
fn paint_screen(
    frame: &TerminalSnapshot,
    selection: Option<(CellPoint, CellPoint)>,
    marked: &str,
    active_cursor: Option<CellPoint>,
    bounds: Bounds<Pixels>,
    width: Pixels,
    style: &Appearance,
    window: &mut Window,
    cx: &mut App,
) {
    let font = &style.font;
    let system = window.text_system();
    let font_id = system.resolve_font(font);
    let size = px(style.size);
    let grid = Grid {
        width,
        baseline: cell_baseline(
            px(style.height()),
            system.ascent(font_id, size),
            system.descent(font_id, size),
        ),
    };
    let normal_background = style.color(TerminalColor::DefaultBackground);
    let highlight = rgb(if style.light { 0xbdd6ff } else { 0x364d77 });
    for (row_index, row) in frame.rows.iter().enumerate() {
        let mut text = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        let mut start_column = 0;
        for (column, cell) in row.iter().enumerate() {
            let position = (row_index, column);
            let last = (row_index, column + usize::from(cell.wide));
            let selected = selection.is_some_and(|(start, end)| start <= last && position <= end);
            let cursor =
                marked.is_empty() && active_cursor.is_some_and(|p| position <= p && p <= last);
            let mut foreground = style.color(cell.foreground);
            let mut background = style.color(cell.background);
            if cell.inverse {
                std::mem::swap(&mut foreground, &mut background);
            }
            if selected {
                background = highlight;
            }
            if cursor {
                std::mem::swap(&mut foreground, &mut background);
            }
            let cells = if cell.wide { 2 } else { 1 };
            if background != normal_background && !cell.text.is_empty() {
                window.paint_quad(fill(
                    cell_bounds(bounds, width, style.height(), position, cells),
                    background,
                ));
            }
            if cell.text.is_empty() {
                continue;
            }
            if text.is_empty() {
                start_column = column;
            }
            // Shape contiguous ASCII runs at once. Complex glyphs get their fixed grid origin.
            if cell.text.len() != 1 || !cell.text.is_ascii() {
                paint_run(
                    grid,
                    style,
                    std::mem::take(&mut text),
                    &runs,
                    cell_bounds(bounds, width, style.height(), (row_index, start_column), 1).origin,
                    window,
                    cx,
                );
                runs.clear();
                let run = text_run(font, cell.bold, foreground, cell.text.len());
                paint_run(
                    grid,
                    style,
                    cell.text.clone(),
                    &[run],
                    cell_bounds(bounds, width, style.height(), position, cells).origin,
                    window,
                    cx,
                );
                start_column = column + cells;
                continue;
            }
            text.push_str(&cell.text);
            let run = text_run(font, cell.bold, foreground, cell.text.len());
            if let Some(last) = runs.last_mut()
                && last.font == run.font
                && last.color == run.color
            {
                last.len += run.len;
            } else {
                runs.push(run);
            }
        }
        paint_run(
            grid,
            style,
            text,
            &runs,
            cell_bounds(bounds, width, style.height(), (row_index, start_column), 1).origin,
            window,
            cx,
        );
    }
    if !marked.is_empty()
        && let Some(position) = active_cursor
    {
        let columns = frame.rows.first().map_or(1, Vec::len).max(1);
        let mut cell = position;
        for glyph in marked.graphemes(true) {
            let count = glyph.width().clamp(1, 2);
            if cell.1 + count > columns {
                cell = (cell.0 + 1, 0)
            }
            if cell.0 >= frame.rows.len() {
                break;
            }
            let area = cell_bounds(bounds, width, style.height(), cell, count);
            window.paint_quad(fill(area, highlight));
            if !glyph.contains(['\r', '\n']) {
                paint_run(
                    grid,
                    style,
                    glyph.to_owned(),
                    &[text_run(
                        font,
                        false,
                        style.color(TerminalColor::DefaultForeground),
                        glyph.len(),
                    )],
                    area.origin,
                    window,
                    cx,
                );
            }
            cell.1 += count;
        }
    }
}

// Cocoa asks for UTF-16 ranges, the PTY and overlay address display cells.
fn composition_position(mut cell: CellPoint, text: &str, utf16: usize, cols: usize) -> CellPoint {
    let mut offset = 0;
    for glyph in text.graphemes(true) {
        let width = glyph.width().clamp(1, 2);
        if cell.1 + width > cols {
            cell = (cell.0 + 1, 0)
        }
        offset += glyph.encode_utf16().count();
        if offset > utf16 {
            break;
        }
        cell.1 += width;
    }
    if cell.1 >= cols {
        (cell.0 + 1, 0)
    } else {
        cell
    }
}

fn text_run(font: &Font, bold: bool, color: Rgba, len: usize) -> TextRun {
    let mut font = font.clone();
    if bold {
        font.weight = FontWeight::BOLD;
    }
    TextRun {
        len,
        font,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

#[derive(Clone, Copy)]
struct Grid {
    width: Pixels,
    baseline: Pixels,
}

// Core Text metrics carry a signed descender, while shaped lines store
// its magnitude. Apply the same baseline convention to both.
fn cell_baseline(height: Pixels, ascent: Pixels, descent: Pixels) -> Pixels {
    (height + ascent - descent.abs()) * 0.5
}

fn paint_run(
    grid: Grid,
    style: &Appearance,
    text: String,
    runs: &[TextRun],
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if !text.is_empty() && !text.bytes().all(|byte| byte == b' ') {
        let ascii = text.is_ascii();
        let line = window.text_system().shape_line(
            text.into(),
            px(style.size),
            runs,
            ascii.then_some(grid.width),
        );
        let height = px(style.height());
        // Fallback fonts (CJK, symbols, bold) may have a different ascent.
        let dy = grid.baseline - cell_baseline(height, line.ascent, line.descent);
        let _ = line.paint(origin + point(px(0.), dy), height, window, cx);
    }
}

fn palette(color: TerminalColor, light: bool) -> Rgba {
    const ANSI: [u32; 16] = [
        0x171b24, 0xf07178, 0xc3e88d, 0xffcb6b, 0x82aaff, 0xc792ea, 0x89ddff, 0xd6deeb, 0x626b82,
        0xff8b92, 0xd5f7a4, 0xffdc8e, 0x9abaff, 0xdaafff, 0xa7edff, 0xffffff,
    ];
    const LIGHT: [u32; 16] = [
        0x252935, 0xb42334, 0x136635, 0x885900, 0x1c54b3, 0x812d99, 0x00717a, 0x686a77, 0x595c66,
        0xcf2f47, 0x157949, 0x9c630f, 0x295dcc, 0x9241bf, 0x047485, 0x858891,
    ];
    let value = match color {
        TerminalColor::DefaultForeground if light => 0x242936,
        TerminalColor::DefaultBackground if light => 0xf9fafc,
        TerminalColor::Indexed(index @ 0..=15) if light => LIGHT[index as usize],
        TerminalColor::DefaultForeground => 0xd6deeb,
        TerminalColor::DefaultBackground => 0x151821,
        TerminalColor::Indexed(index @ 0..=15) => ANSI[index as usize],
        TerminalColor::Indexed(index @ 16..=231) => {
            let index = u32::from(index - 16);
            let level = |n| if n == 0 { 0 } else { 55 + 40 * n };
            level(index / 36) << 16 | level(index / 6 % 6) << 8 | level(index % 6)
        }
        TerminalColor::Indexed(index) => u32::from(8 + (index - 232) * 10) * 0x010101,
        TerminalColor::Rgb(r, g, b) => u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
    };
    rgb(value)
}

fn key_bytes(key: &Keystroke, application_cursor: bool) -> Option<Vec<u8>> {
    if key.modifiers.platform {
        return None;
    }
    let key_name = key.key.as_str();
    let navigation = match key_name {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        _ => None,
    };
    if let Some(final_char) = navigation {
        let modifiers = 1
            + u8::from(key.modifiers.shift)
            + 2 * u8::from(key.modifiers.alt)
            + 4 * u8::from(key.modifiers.control);
        return Some(if modifiers != 1 {
            format!("\x1b[1;{modifiers}{final_char}").into_bytes()
        } else if application_cursor {
            format!("\x1bO{final_char}").into_bytes()
        } else {
            format!("\x1b[{final_char}").into_bytes()
        });
    }
    let code: &[u8] = match key_name {
        "enter" => b"\r",
        "escape" => b"\x1b",
        "tab" if key.modifiers.shift => b"\x1b[Z",
        "tab" => b"\t",
        "backspace" => b"\x7f",
        "delete" => b"\x1b[3~",
        "insert" => b"\x1b[2~",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "f1" => b"\x1bOP",
        "f2" => b"\x1bOQ",
        "f3" => b"\x1bOR",
        "f4" => b"\x1bOS",
        "f5" => b"\x1b[15~",
        "f6" => b"\x1b[17~",
        "f7" => b"\x1b[18~",
        "f8" => b"\x1b[19~",
        "f9" => b"\x1b[20~",
        "f10" => b"\x1b[21~",
        "f11" => b"\x1b[23~",
        "f12" => b"\x1b[24~",
        _ if key.modifiers.control => {
            let control = match key_name.as_bytes() {
                [letter @ b'a'..=b'z'] => letter - b'a' + 1,
                b"space" | b"@" => 0,
                b"[" => 27,
                b"\\" => 28,
                b"]" => 29,
                b"^" => 30,
                b"_" => 31,
                _ => return None,
            };
            return Some(vec![control]);
        }
        _ => return None,
    };
    Some(code.to_vec())
}

impl gpui::Focusable for TerminalView {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{TerminalColor, cell_baseline, cell_bounds, key_bytes, palette};
    use gpui::{Bounds, Keystroke, point, px, size};

    #[test]
    fn font_and_shaped_line_use_the_same_baseline() {
        for descent in [px(-4.), px(4.)] {
            assert_eq!(cell_baseline(px(20.), px(14.), descent), px(15.));
        }
    }

    #[test]
    fn palette_switch_preserves_explicit_rgb_and_grid_positions() {
        let c = TerminalColor::Rgb(0x11, 0x22, 0x33);
        assert_eq!(palette(c, true), palette(c, false));
        assert_ne!(
            palette(TerminalColor::DefaultForeground, true),
            palette(TerminalColor::DefaultForeground, false)
        );
        let b = cell_bounds(Bounds::default(), px(7.), 22., (2, 4), 2);
        assert_eq!(b.origin, point(px(28.), px(44.)));
        assert_eq!(b.size, size(px(14.), px(22.)));
    }
    #[test]
    fn composition_uses_cells_for_cjk_surrogates_and_combining_marks() {
        use super::composition_position as pos;
        assert_eq!(pos((0, 2), "输入a", 2, 80), (0, 6));
        assert_eq!(pos((0, 2), "😀a", 2, 80), (0, 4));
        assert_eq!(pos((4, 2), "e\u{301}abc", 2, 80), (4, 3));
        assert_eq!(pos((0, 79), "字z", 1, 80), (1, 2));
        assert_eq!(pos((0, 2), "字z", 1, 80), (0, 4));
    }
    #[test]
    fn terminal_keys_support_interrupt_and_cursor_modes() {
        assert_eq!(
            key_bytes(&Keystroke::parse("ctrl-c").unwrap(), false),
            Some(vec![3])
        );
        assert_eq!(
            key_bytes(&Keystroke::parse("up").unwrap(), false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            key_bytes(&Keystroke::parse("up").unwrap(), true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(key_bytes(&Keystroke::parse("a").unwrap(), false), None);
    }
}
