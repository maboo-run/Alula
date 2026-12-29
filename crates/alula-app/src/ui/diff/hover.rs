//! Use the very same shaped runs as review clicks. Store just the visible
//! cells and convert back to a logical byte even on a wrapped continuation.
use super::*;
use std::ops::Range;

#[derive(Clone)]
pub(super) struct CellLayout {
    pub visual: usize,
    pub left: bool,
    pub span: Range<usize>,
    pub layout: Rc<paint::Line>,
}

pub(in crate::ui) struct Word {
    pub left: bool,
    pub position: navigation::Position,
    pub anchor: Bounds<Pixels>,
    pub segments: Vec<Bounds<Pixels>>,
}

impl Workspace {
    pub(in crate::ui) fn diff_word(&self, at: Point<Pixels>) -> Option<Word> {
        let pane = self.diff_scroll.0.borrow().base_handle.bounds();
        if !pane.contains(&at) || self.display.target.is_none() || self.preview_left.is_some() {
            return None;
        }
        let cells = self.display.selection.cells.borrow();
        let left_half = at.x < pane.center().x;
        let cell = cells
            .iter()
            .find(|c| (self.unified || c.left == left_half) && c.layout.bounds().contains(&at))?;
        let row = self.rows.get(self.display.rows.get(cell.visual)?.0)?;
        let line = if cell.left {
            row.old.as_ref()?
        } else {
            row.new.as_ref()?
        };
        let byte = cell.span.start
            + cell
                .layout
                .shaped
                .index_for_x(at.x - cell.layout.bounds().left())?;
        let (before, after) = line.text.split_at_checked(byte)?;
        let word = words::hover_span(
            self.selected.as_deref()?,
            byte,
            before.chars().rev(),
            after.chars(),
        )?;
        let mut segments = Vec::new();
        for part in cells
            .iter()
            .filter(|p| p.visual == cell.visual && p.left == cell.left)
        {
            let lo = word.start.max(part.span.start);
            let hi = word.end.min(part.span.end);
            if lo >= hi {
                continue;
            }
            let layout = &part.layout;
            let position = |byte| {
                layout.bounds().origin
                    + point(layout.shaped.x_for_index(byte - part.span.start), px(0.))
            };
            let start = position(lo);
            let end = position(hi);
            let visible_left = layout.bounds().left() + px(self.display.offset.get());
            let visible_right = if cell.left && !self.unified {
                pane.center().x
            } else {
                pane.right()
            };
            let rect = Bounds::from_corners(
                point(start.x.max(visible_left), start.y),
                point(
                    end.x.min(visible_right),
                    start.y + layout.bounds().size.height,
                ),
            )
            .intersect(&pane);
            if rect.size.width > px(0.) && rect.size.height > px(1.) {
                segments.push(rect);
            }
        }
        Some(Word {
            left: cell.left,
            position: navigation::Position {
                row: line.number.checked_sub(1)?,
                byte: word.start,
            },
            anchor: *segments.iter().find(|b| b.contains(&at))?,
            segments,
        })
    }
}
