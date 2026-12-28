//! Split display rows only. Patch, copy, search and symbol navigation all retain
//! the original row numbers and byte offsets.
use super::*;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Wrap {
    pub(super) key: Option<(Pixels, Pixels, SharedString)>,
    starts: Vec<usize>,
    pieces: Vec<Piece>,
}

struct Piece {
    visual: usize,
    spans: [Range<usize>; 2],
}

pub(super) struct Band<'a> {
    pub visual: usize,
    pub row: &'a DiffRow,
    pub side: Option<bool>,
    pub changed: bool,
    pub spans: Option<&'a [Range<usize>; 2]>,
    pub continuation: bool,
}

impl Band<'_> {
    pub fn span(&self, left: bool) -> Range<usize> {
        if let Some(spans) = self.spans {
            return spans[usize::from(!left)].clone();
        }
        let line = if left { &self.row.old } else { &self.row.new };
        0..line.as_ref().map_or(0, |line| line.text.len())
    }

    pub fn number(&self, left: bool) -> Option<usize> {
        if self.continuation || self.changed && self.side.is_some_and(|side| side != left) {
            return None;
        }
        let line = if left { &self.row.old } else { &self.row.new };
        line.as_ref().map(|line| line.number)
    }
}

impl Workspace {
    pub(in crate::ui) fn diff_scroll_anchor(&self) -> (usize, ScrollStrategy) {
        // Remember the logical row before replacing the layout. A pending
        // explicit navigation takes precedence over the old viewport.
        let (anchor, strategy) = {
            let list = self.diff_scroll.0.borrow();
            if let Some(target) = list.deferred_scroll_to_item {
                (target.item_index, target.strategy)
            } else {
                let first =
                    (-list.base_handle.offset().y / px(self.settings.font_size + 9.)) as usize;
                (first, ScrollStrategy::Top)
            }
        };
        (self.display.unwrapped_row(anchor), strategy)
    }

    pub(in crate::ui) fn reflow_diff(&mut self, cx: &App) {
        if !self.soft_wrap && self.display.wrap.key.is_none() {
            return;
        }
        let (logical, strategy) = self.diff_scroll_anchor();
        if self
            .display
            .reflow(&self.rows, self.soft_wrap, self.settings.font_size, cx)
        {
            let target = self.display.wrapped_row(logical);
            if target < self.display.row_count() {
                self.diff_scroll.scroll_to_item_strict(target, strategy);
            }
        }
    }
}

impl Display {
    pub fn row_count(&self) -> usize {
        if self.wrap.key.is_none() {
            self.rows.len()
        } else {
            self.wrap.pieces.len()
        }
    }
    pub fn wrapped_row(&self, visual: usize) -> usize {
        self.wrap.starts.get(visual).copied().unwrap_or(visual)
    }
    pub fn unwrapped_row(&self, painted: usize) -> usize {
        self.wrap
            .pieces
            .get(painted)
            .map_or(painted, |part| part.visual)
    }
    pub fn match_row(&self, visual: usize, left: bool, byte: usize) -> usize {
        let start = self.wrapped_row(visual);
        let end = self
            .wrap
            .starts
            .get(visual + 1)
            .copied()
            .unwrap_or(self.wrap.pieces.len());
        if start >= end {
            return start;
        }
        let side = usize::from(!left);
        start
            + self.wrap.pieces[start..end]
                .iter()
                .position(|p| p.spans[side].contains(&byte))
                .unwrap_or(0)
    }

    fn reflow(&mut self, rows: &[DiffRow], wrap: bool, font_size: f32, cx: &App) -> bool {
        if wrap {
            self.offset.set(0.);
        }
        let width = self.pane.get();
        if !wrap || width <= 0. {
            let changed = self.wrap.key.is_some();
            self.wrap = Wrap::default();
            return changed;
        }
        let gutter = self.gutter_width(font_size);
        let width = px((width - gutter - 8.).max(2. * font_size));
        let family = cx.theme().mono_font_family.clone();
        let key = (width, px(font_size), family.clone());
        if self.wrap.key.as_ref() == Some(&key) {
            return false;
        }
        let mut wrapper = cx
            .text_system()
            .line_wrapper(gpui::font(family), px(font_size));
        let mut result = Wrap {
            key: Some(key),
            starts: Vec::with_capacity(self.rows.len()),
            pieces: Vec::with_capacity(self.rows.len()),
        };
        let mut splits = [Vec::new(), Vec::new()];
        for (visual, &(index, side)) in self.rows.iter().enumerate() {
            let row = &rows[index];
            result.starts.push(result.pieces.len());
            for (column, line) in [&row.old, &row.new].into_iter().enumerate() {
                let spans = &mut splits[column];
                spans.clear();
                let Some(line) = line
                    .as_ref()
                    .filter(|_| side.is_none_or(|left| left == (column == 0)))
                else {
                    continue;
                };
                let mut start = 0;
                for boundary in wrapper.wrap_line(&[LineFragment::text(&line.text)], width) {
                    if boundary.ix > start && boundary.ix < line.text.len() {
                        spans.push(start..boundary.ix);
                        start = boundary.ix;
                    }
                }
                spans.push(start..line.text.len());
            }
            for i in 0..splits[0].len().max(splits[1].len()).max(1) {
                result.pieces.push(Piece {
                    visual,
                    spans: std::array::from_fn(|side| {
                        splits[side].get(i).cloned().unwrap_or_default()
                    }),
                });
            }
        }
        self.wrap = result;
        true
    }

    pub(super) fn band<'a>(
        &'a self,
        row: &'a DiffRow,
        painted: usize,
        side: Option<bool>,
        changed: bool,
    ) -> Band<'a> {
        let piece = self.wrap.pieces.get(painted);
        Band {
            visual: self.unwrapped_row(painted),
            row,
            side,
            changed,
            continuation: piece.is_some_and(|p| self.wrap.starts[p.visual] != painted),
            spans: piece.map(|p| &p.spans),
        }
    }
}
