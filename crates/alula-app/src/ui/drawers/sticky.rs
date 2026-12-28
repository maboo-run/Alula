//! Sticky source rows are a sibling of the gutter and editor. Measure after
//! input prepaint so even a fractional scroll uses the current frame's offsets.
use super::*;
use std::ops::Range;

const MAX_ROWS: usize = 3;

pub(super) fn is_scope(item: &navigation::OutlineItem) -> bool {
    use navigation::OutlineKind::*;
    item.end_row > item.target.position.row
        && matches!(
            item.kind,
            Function | Method | Struct | Interface | Type | Namespace
        )
}

struct Pin {
    index: usize,
    visible: Pixels,
}

impl Drawers {
    fn pins(&self, input: &InputState) -> Vec<Pin> {
        let (scroll, h, _) = input.code_viewport();
        if h <= px(0.) || scroll <= px(viewport::READER_INSET) {
            return Vec::new();
        }
        let starts = input.code_row_starts();
        let y = |row: usize| {
            let visual = starts.get(row).copied().unwrap_or(row);
            px(viewport::READER_INSET) + h * visual as f32 - scroll
        };
        let mut pins = Vec::new();
        let mut parent = None;
        // Each nested definition sticks when it crosses the bottom edge of
        // its parent. The scope's trailing edge pushes only its own row out.
        for depth in 0..MAX_ROWS {
            let top = h * depth as f32;
            let before = self
                .outline
                .partition_point(|s| y(s.target.position.row) < top);
            let mut next = before.checked_sub(1);
            let mut candidate = None;
            while let Some(i) = next {
                if Some(i) == parent {
                    break;
                }
                let item = &self.outline[i];
                let row = item.target.position.row;
                let left = y(item.end_row + 1) - top;
                if left > px(0.)
                    && is_scope(item)
                    && parent.is_none_or(|p| self.outline[p].target.position.row != row)
                    && !input
                        .code_folds()
                        .iter()
                        .any(|r| r.contains(&row) || r.start == row + 1)
                {
                    candidate = Some(Pin {
                        index: i,
                        visible: left.min(h),
                    });
                }
                next = self.scope_parent[i];
            }
            let Some(pin) = candidate else { break };
            if next != parent {
                break;
            }
            let partial = pin.visible < h;
            parent = Some(pin.index);
            pins.push(pin);
            if partial {
                break;
            }
        }
        pins
    }
}

impl Workspace {
    pub(in crate::ui) fn sticky_reader(
        &self,
        body: AnyElement,
        gutter: f32,
        numbers: Range<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.sticky_enabled()
            || self.drawers.outline_updating
            || self.drawers.outline.is_empty()
            || !self.content_loaded
        {
            return body;
        }
        let owner = cx.weak_entity();
        let layer = canvas(
            move |rect, w, cx| {
                let (mut stack, height) = owner
                    .read_with(cx, |s, cx| s.sticky_stack(&owner, gutter, &numbers, cx))
                    .ok()
                    .flatten()?;
                let width = (rect.size.width - px(viewport::SCROLLBAR_TRACK)).max(px(0.));
                stack.prepaint_as_root(rect.origin, size(width.into(), height.into()), w, cx);
                Some(stack)
            },
            |_, stack, w, cx| {
                if let Some(mut stack) = stack {
                    stack.paint(w, cx);
                }
            },
        )
        .absolute()
        .inset_0();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(body)
            .child(layer)
            .into_any_element()
    }

    fn sticky_stack(
        &self,
        owner: &WeakEntity<Self>,
        gutter: f32,
        numbers: &Range<f32>,
        cx: &App,
    ) -> Option<(AnyElement, Pixels)> {
        let input = self.reader.read(cx);
        let pins = self.drawers.pins(input);
        if pins.is_empty() {
            return None;
        }
        let h = input.code_viewport().1;
        let theme = cx.theme();
        let style = &theme.highlight_theme.style;
        let background = style.editor_background.unwrap_or(theme.background);
        let pan = self.viewport.x[0].get();
        let mut height = px(0.);
        let mut stack = div()
            .debug_selector(|| "sticky-reader".into())
            .relative()
            .w_full()
            .overflow_hidden()
            .font_family(theme.mono_font_family.clone())
            .text_size(px(self.settings.font_size))
            .line_height(h)
            .text_color(style.editor_foreground.unwrap_or(theme.foreground));
        for Pin { index, visible } in pins {
            let row = self.drawers.outline[index].target.position.row;
            // Use the editor's actual break, not a second approximation of
            // wrapping. Bound shaping work on generated, unwrapped megabytes.
            let Some(range) = input.first_code_segment(row) else {
                break;
            };
            let start = range.start;
            let slice = input.text().slice(range);
            let source = if slice.len() > 10_000 {
                slice.chars().take(10_000).collect()
            } else {
                slice.to_string()
            };
            let styles = input.code_styles(&(start..start + source.len()), &theme.highlight_theme);
            let colored = styles.iter().any(|(_, s)| s.color.is_some());
            let code = div()
                .debug_selector(|| format!("sticky-source-{source}"))
                .absolute()
                .left(px(-pan))
                .h(h)
                .whitespace_nowrap()
                .child(
                    div().debug_selector(|| format!("sticky-ink-{row}")).child(
                        StyledText::new(source).with_highlights(
                            styles
                                .into_iter()
                                .map(|(r, style)| (r.start - start..r.end - start, style)),
                        ),
                    ),
                );
            let line = div()
                .absolute()
                .top(visible - h)
                .left_0()
                .w_full()
                .h(h)
                .when(!numbers.is_empty(), |d| {
                    d.child(
                        div()
                            .debug_selector(|| format!("sticky-line-{}", row + 1))
                            .absolute()
                            .left(px(numbers.start))
                            .w(px(numbers.end - numbers.start))
                            .h(h)
                            .flex()
                            .justify_end()
                            .text_color(theme.foreground.opacity(0.62))
                            .child((row + 1).to_string()),
                    )
                })
                .child(
                    div()
                        .debug_selector(|| {
                            format!("sticky-{}-{row}", if colored { "colored" } else { "plain" })
                        })
                        .absolute()
                        .left(px(gutter))
                        .right_0()
                        .h(h)
                        .overflow_hidden()
                        .child(code),
                );
            let target = owner.clone();
            let above = height;
            stack = stack.child(
                div()
                    .id(("sticky", index))
                    .debug_selector(|| format!("sticky-{index}"))
                    .absolute()
                    .left_0()
                    .top(height)
                    .w_full()
                    .h(visible)
                    .overflow_hidden()
                    .bg(background)
                    .block_mouse_except_scroll()
                    .cursor_pointer()
                    .hover(|d| d.bg(background.blend(theme.primary.opacity(0.055))))
                    .on_click(move |_, w, cx| {
                        let _ = target.update(cx, |s, cx| {
                            s.activate_outline(index, w, cx);
                            s.reader.update(cx, |r, cx| {
                                // Keep the target below any pinned ancestors.
                                r.restore_viewport_row(row, -above);
                                r.focus(w, cx);
                            });
                            cx.notify();
                        });
                    })
                    .child(line),
            );
            height += visible;
        }
        let stack = stack.h(height).child(
            div()
                .absolute()
                .bottom_0()
                .w_full()
                .h(px(1.))
                .bg(theme.foreground.opacity(0.09)),
        );
        Some((stack.into_any_element(), height))
    }
}
