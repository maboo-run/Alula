//! A diff row has fixed height and is already split at wrap boundaries. Shape
//! each visible fragment once and reuse the glyphs as it moves through the
//! viewport. Selection and search decorations never enter the shared cache.
use super::*;
use gpui_component::highlighter::HighlightTheme;
use std::{collections::HashMap, ops::Range, sync::Weak};

type Key = (usize, bool, Range<usize>);

#[derive(Default)]
pub(super) struct Cache {
    rows: Weak<Vec<DiffRow>>,
    syntax: Weak<HighlightTheme>,
    family: SharedString,
    size: f32,
    foreground: Hsla,
    lines: HashMap<Key, (Rc<Line>, bool)>,
}

impl Cache {
    pub fn begin(&mut self, rows: &Arc<Vec<DiffRow>>, font: f32, theme: &Theme) {
        let foreground = theme
            .highlight_theme
            .style
            .editor_foreground
            .unwrap_or(theme.foreground);
        let syntax = Arc::downgrade(&theme.highlight_theme);
        let rows = Arc::downgrade(rows);
        // Progressive coloring can replace the rows without resetting scroll.
        if !self.rows.ptr_eq(&rows)
            || !self.syntax.ptr_eq(&syntax)
            || self.family != theme.mono_font_family
            || self.size != font
            || self.foreground != foreground
        {
            self.lines.clear();
            self.rows = rows;
            self.syntax = syntax;
            self.size = font;
            self.family = theme.mono_font_family.clone();
            self.foreground = foreground;
        } else {
            // The virtual list may measure a single row before painting the
            // visible range. Prune once per frame, not on each list callback.
            self.lines.retain(|_, (_, used)| std::mem::take(used));
        }
    }

    pub fn get(&mut self, key: Key, build: impl FnOnce() -> Line) -> Rc<Line> {
        let (line, used) = self
            .lines
            .entry(key)
            .or_insert_with(|| (Rc::new(build()), true));
        *used = true;
        line.clone()
    }
}

pub(super) struct Line {
    pub shaped: ShapedLine,
    bounds: Cell<Bounds<Pixels>>,
    background: bool,
}

impl Line {
    pub fn new(
        text: &str,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        font: f32,
        w: &Window,
        theme: &Theme,
    ) -> Self {
        let style = TextStyle {
            font_family: theme.mono_font_family.clone(),
            color: theme
                .highlight_theme
                .style
                .editor_foreground
                .unwrap_or(theme.foreground),
            ..Default::default()
        };
        let mut runs = Vec::with_capacity(highlights.len() + 1);
        let mut start = 0;
        for (range, mark) in highlights {
            if start < range.start {
                runs.push(style.to_run(range.start - start));
            }
            runs.push(style.clone().highlight(mark).to_run(range.len()));
            start = range.end;
        }
        if start < text.len() {
            runs.push(style.to_run(text.len() - start));
        }
        let background = runs.iter().any(|r| r.background_color.is_some());
        let shaped = w
            .text_system()
            .shape_line(text.to_owned().into(), px(font), &runs, None);
        Self {
            shaped,
            bounds: Cell::default(),
            background,
        }
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }

    pub fn view(self: &Rc<Self>, offset: f32) -> impl IntoElement + use<> {
        let line = self.clone();
        canvas(
            move |rect, w, _| {
                // The horizontal offset moves only the code. Keep the hit
                // area and clip to the right of the fixed number/author gutter.
                let clip = Bounds::from_corners(
                    rect.origin + point(px(offset), px(0.)),
                    rect.bottom_right(),
                );
                line.bounds.set(Bounds::new(
                    rect.origin,
                    size(line.shaped.width, rect.size.height),
                ));
                let hit = w.insert_hitbox(clip, HitboxBehavior::Normal);
                (line, clip, hit)
            },
            move |rect, (line, clip, hit), w, cx| {
                w.set_cursor_style(CursorStyle::IBeam, &hit);
                if line.shaped.width <= px(offset) || clip.is_empty() {
                    return;
                }
                w.with_content_mask(Some(ContentMask { bounds: clip }), |w| {
                    if line.background {
                        let _ = line
                            .shaped
                            .paint_background(rect.origin, rect.size.height, w, cx);
                    }
                    let _ = line.shaped.paint(rect.origin, rect.size.height, w, cx);
                });
            },
        )
        .size_full()
    }
}

// Number columns have known widths. A right-aligned single line avoids
// measuring a nested flex/text hierarchy on both sides of every row.
pub(super) fn number(value: Option<usize>, font_size: f32, width: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |rect, _, w, cx| {
            let Some(value) = value else { return };
            let text: SharedString = value.to_string().into();
            let run = TextRun {
                len: text.len(),
                font: font(cx.theme().mono_font_family.clone()),
                color: cx.theme().muted_foreground,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = w
                .text_system()
                .shape_line(text, px(font_size), &[run], None);
            let at = point(rect.right() - line.width - px(4.), rect.top());
            let _ = line.paint(at, rect.size.height, w, cx);
        },
    )
    .absolute()
    .left_0()
    .top_0()
    .w(px(width))
    .h_full()
}

#[cfg(test)]
mod tests {
    use super::{Arc, DiffTarget, Page, Rc};
    use gpui::{
        ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase, VisualTestContext, point, px,
    };
    #[gpui::test]
    fn diff_scroll_reuses_visible_glyphs_and_discards_stale_layouts(cx: &mut TestAppContext) {
        let (view, win) = crate::ui::virtual_tests::workspace(cx);
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                s.page = Page::Compare;
                s.selected = Some("example.go".into());
                s.content_loaded = true;
                s.soft_wrap = false;
                s.unified = false;
                s.content = (0..3000)
                    .map(|i| format!("var value{i} = 42 // 结果\n"))
                    .collect();
                s.old_text = s.content.replacen("42", "11", 1);
                s.set_rows(alula_code::diff(&s.old_text, &s.content));
                s.display.target = Some(DiffTarget::Working);
                cx.notify();
            })
        });
        win.run_until_parked();
        let line = |win: &mut VisualTestContext| {
            win.update(|_, cx| {
                let s = view.read(cx);
                let cells = s.display.selection.cells.borrow();
                cells
                    .iter()
                    .find(|c| !c.left && c.visual == 6)
                    .unwrap()
                    .layout
                    .clone()
            })
        };
        let position = win.debug_bounds("diff-scrollbars").unwrap().center();
        let scroll = |win: &mut VisualTestContext, dy| {
            win.simulate_event(ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                touch_phase: TouchPhase::Started,
                ..Default::default()
            });
            win.run_until_parked();
        };
        let first = line(win);
        let y = first.bounds().top();
        scroll(win, -12.);
        assert!(Rc::ptr_eq(&line(win), &first));
        assert_eq!(first.bounds().top(), y - px(12.));
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                // Same geometry, new Arc, like progressive syntax coloring.
                s.rows = Arc::new((*s.rows).clone());
                cx.notify();
            })
        });
        win.run_until_parked();
        let colored = line(win);
        assert!(!Rc::ptr_eq(&colored, &first));
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                s.settings.font_size += 2.;
                cx.notify();
            })
        });
        win.run_until_parked();
        assert_eq!(
            line(win).shaped.font_size,
            colored.shaped.font_size + px(2.)
        );
        for _ in 0..8 {
            scroll(win, -1100.);
        }
        win.update(|_, cx| {
            let display = &view.read(cx).display;
            let cache = display.cache.borrow();
            let visible = display.selection.cells.borrow().len();
            assert!(visible > 20);
            assert!(cache.lines.len() <= 2 * (visible + 4));
            assert!(cache.lines.keys().all(|(row, _, _)| *row != 6));
        });
    }

    #[gpui::test]
    fn diff_wrap_padding_keeps_empty_line_at_its_actual_position(cx: &mut TestAppContext) {
        let (view, win) = crate::ui::virtual_tests::workspace(cx);
        win.update(|_, cx| {
            view.update(cx, |s, cx| {
                s.page = Page::Compare;
                s.selected = Some("wrapped.txt".into());
                s.content_loaded = true;
                s.soft_wrap = true;
                s.unified = false;
                s.content = format!("a\n{}\nb\n", "long code ".repeat(32));
                s.old_text = "a\n\nb\n".into();
                s.set_rows(alula_code::diff(&s.old_text, &s.content));
                s.display.target = Some(DiffTarget::Working);
                cx.notify();
            })
        });
        win.run_until_parked();
        let empty = win.debug_bounds("cell-0-2").unwrap();
        let last = win.debug_bounds("cell-0-3").unwrap();
        assert!(last.top() > empty.bottom() + empty.size.height);
        win.update(|_, cx| {
            let display = &view.read(cx).display;
            let cells = display.selection.cells.borrow();
            let blank = cells.iter().find(|c| c.left && c.visual == 1).unwrap();
            assert!(blank.span.is_empty());
            assert_eq!(blank.layout.bounds().top(), empty.top());
        });
    }
}
