//! Positions use unwrapped display rows and UTF-8 offsets. Split views stay
//! on the side where the drag began. Unified views follow the displayed lines.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    visual: usize,
    byte: usize,
}

#[derive(Clone, Copy)]
struct Drag {
    left: bool,
    anchor: Position,
    head: Position,
    active: bool,
}

#[derive(Default)]
pub(super) struct Selection {
    drag: Cell<Option<Drag>>,
    pub(super) cells: std::cell::RefCell<Vec<hover::CellLayout>>,
}

impl hover::CellLayout {
    fn position(&self, x: Pixels) -> Position {
        let dx = x - self.layout.bounds().left();
        let byte = self.layout.line_layout_for_index(0).map_or(0, |line| {
            let run = &line.unwrapped_layout;
            // GPUI otherwise snaps straight to EOL just past the last
            // glyph origin. Use its midpoint like every other glyph.
            if let Some(last) = run.runs.iter().rev().find_map(|r| r.glyphs.last())
                && dx >= last.position.x
            {
                if dx < (last.position.x + run.width) / 2. {
                    last.index
                } else {
                    run.len
                }
            } else {
                run.closest_index_for_x(dx)
            }
        });
        Position {
            visual: self.visual,
            byte: self.span.start + byte,
        }
    }
}

impl Selection {
    pub(super) fn clear(&self) {
        self.drag.set(None);
    }

    pub(super) fn begin(&self, cell: &hover::CellLayout, x: Pixels, offset: f32) {
        if x < cell.layout.bounds().left() + px(offset) {
            self.clear();
            return;
        }
        let anchor = cell.position(x);
        self.drag.set(Some(Drag {
            left: cell.left,
            anchor,
            head: anchor,
            active: true,
        }));
    }

    fn range(&self, side: Option<bool>) -> Option<Range<Position>> {
        let drag = self.drag.get()?;
        if drag.anchor == drag.head || side.is_some_and(|left| left != drag.left) {
            return None;
        }
        Some(drag.anchor.min(drag.head)..drag.anchor.max(drag.head))
    }

    pub(super) fn span(
        &self,
        side: Option<bool>,
        visual: usize,
        len: usize,
    ) -> Option<Range<usize>> {
        let range = self.range(side)?;
        if !(range.start.visual..=range.end.visual).contains(&visual) {
            return None;
        }
        let start = if visual == range.start.visual {
            range.start.byte
        } else {
            0
        };
        let end = if visual == range.end.visual {
            range.end.byte
        } else {
            len
        };
        Some(start..end)
    }

    pub(super) fn has_text(&self) -> bool {
        self.range(None).is_some()
    }

    pub(super) fn install(self: Rc<Self>, unified: bool, window: &mut Window) {
        let selection = self.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, w, _| {
            if !phase.capture() {
                return;
            }
            let Some(mut drag) = selection.drag.get().filter(|d| d.active) else {
                return;
            };
            if !event.dragging() {
                selection.finish();
                return;
            }
            let cells = selection.cells.borrow();
            let at = event.position;
            let Some(cell) = cells
                .iter()
                .filter(|c| unified || c.left == drag.left)
                .min_by_key(|c| (c.layout.bounds().center().y - at.y).abs())
            else {
                return;
            };
            let head = cell.position(at.x);
            if head != drag.head {
                drag.head = head;
                selection.drag.set(Some(drag));
                w.refresh();
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
            if phase.capture() && event.button == MouseButton::Left {
                self.finish();
            }
        });
    }

    fn finish(&self) {
        if let Some(mut drag) = self.drag.get().filter(|d| d.active) {
            drag.active = false;
            self.drag.set((drag.head != drag.anchor).then_some(drag));
        }
    }
}

impl Display {
    pub(in crate::ui) fn cancel_selection(&self) -> bool {
        if !self.selection.has_text() {
            return false;
        }
        self.selection.clear();
        self.selected_line.set(None);
        true
    }

    pub(in crate::ui) fn selected_text(&self, rows: &[DiffRow]) -> Option<String> {
        let drag = self.selection.drag.get()?;
        let range = self.selection.range(None)?;
        let mut text = String::new();
        for visual in range.start.visual..=range.end.visual {
            let &(index, side) = self.rows.get(visual)?;
            let row = rows.get(index)?;
            let left = side.unwrap_or(drag.left);
            let Some(line) = (if left { &row.old } else { &row.new }) else {
                continue;
            };
            let span = self.selection.span(None, visual, line.text.len())?;
            if visual != range.start.visual {
                text.push('\n');
            }
            text.push_str(line.text.get(span)?);
        }
        Some(text)
    }
}
