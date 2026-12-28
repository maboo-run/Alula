//! The merge model and all edits use logical lines. Only the drawing and
//! scrolling boundaries convert to the input's measured visual rows.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct VisualRows<'a>(&'a [usize]);

impl<'a> VisualRows<'a> {
    pub fn new(input: &'a InputState) -> Self {
        Self(input.code_row_starts())
    }

    pub fn edge(self, line: usize) -> usize {
        self.0
            .get(line)
            .or_else(|| self.0.last())
            .copied()
            .unwrap_or(line)
    }

    pub fn span(self, lines: &Range<usize>) -> Range<usize> {
        self.edge(lines.start)..self.edge(lines.end)
    }

    pub fn logical(self, visual: usize) -> usize {
        if self.0.is_empty() {
            return visual;
        }
        self.0
            .partition_point(|&start| start <= visual)
            .saturating_sub(1)
    }

    // Apply the same fraction of the line on both sides. Unequal blocks have
    // no 1:1 correspondence, so interpolate between their two boundary pairs
    // and resume line-for-line synchronization in the following context.
    pub fn scroll_delta(
        self,
        focus: f32,
        line: usize,
        to: Self,
        source: &Range<usize>,
        target: &Range<usize>,
    ) -> f32 {
        if self.0.is_empty() {
            return target.start as f32 - source.start as f32;
        }
        let (from, dest) = if source.contains(&line) && source.len() != target.len() {
            (self.span(source), to.span(target))
        } else {
            let row = if line >= source.end {
                target.end + (line - source.end)
            } else {
                target.start + (line - source.start)
            };
            (self.span(&(line..line + 1)), to.span(&(row..row + 1)))
        };
        let ratio = dest.len() as f32 / from.len().max(1) as f32;
        dest.start as f32 - from.start as f32 + (focus - from.start as f32) * (ratio - 1.)
    }
}

// Preserve a visible caret line or the top logical line if the user has
// scrolled away from it. Never mutate the input text, selection or undo stack.
fn keep_position(input: &mut InputState) {
    let Some((first, edges)) = input.visible_code_rows() else {
        return;
    };
    let (_, h, height) = input.code_viewport();
    let row = input.cursor_position().line as usize;
    if let Some(&y) = row.checked_sub(first).and_then(|i| edges.get(i))
        && y >= px(0.)
        && y + h <= height
    {
        input.restore_viewport_row(row, -y);
    } else {
        let i = edges.partition_point(|&y| y <= px(0.)).saturating_sub(1);
        let within = (-edges[i]).clamp(px(0.), h);
        input.restore_viewport_row(first + i, within);
    }
}

// Prepaint immediately before the input. Its previous row geometry is still
// available here, and the new layout can consume the logical anchor in-frame.
// This also handles changing wrap in a source tab while a merge is parked.
pub(super) fn measure(
    draft: &MergeDraft,
    col: usize,
    input: Entity<InputState>,
    wrap: bool,
) -> impl IntoElement {
    let last_width = draft.wrap_widths[col].clone();
    let scroll = draft.scroll.clone();
    canvas(
        move |bounds, _, cx| {
            let width = if wrap { bounds.size.width } else { px(0.) };
            if last_width
                .replace(Some(width))
                .is_some_and(|old| old != width)
            {
                scroll.set(None);
                input.update(cx, |state, _| keep_position(state));
            }
        },
        |_, _, _, _| (),
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::VisualRows;
    #[test]
    fn merge_wrap_follows_unequal_and_empty_blocks() {
        let left = VisualRows(&[0, 1, 4, 5, 6]);
        let right = VisualRows(&[0, 1, 3, 4]);
        assert_eq!(left.logical(3), 1);
        assert_eq!(left.logical(4), 2);
        // Midpoint of two lines (four visual rows) maps to the midpoint of one.
        assert_eq!(left.scroll_delta(3., 1, right, &(1..3), &(1..2)), -1.);
        assert_eq!(left.scroll_delta(3., 1, right, &(1..3), &(1..1)), -2.);
        assert_eq!(left.scroll_delta(5.5, 3, right, &(1..3), &(1..2)), -2.);
    }
}
