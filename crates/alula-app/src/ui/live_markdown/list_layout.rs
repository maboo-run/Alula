//! A list owns its marker column. Optional source indentation is not a new
//! level, even when a different kind of list splits a run of siblings.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Level {
    depth: usize,
    extra_digits: usize,
    pub(super) quotes: usize,
    digits: usize,
    pub(super) first: usize,
    pub(super) parent: Option<usize>,
}

// mdast starts the item after the container prefix but *before* the
// optional leading spaces. All edits must refer to the actual marker.
fn marker_at(text: &str, start: usize) -> usize {
    text.len() - text[start..].trim_start_matches([' ', '\t']).len()
}

impl Document {
    pub(super) fn list_level(&mut self, node: &Node, text: &str, mut level: Level) -> Level {
        match node {
            Node::Blockquote(_) => level.quotes += 1,
            Node::List(list) => {
                let markers = list.children.iter().filter_map(|n| {
                    Some(self.prefix + marker_at(text, n.position()?.start.offset))
                });
                level.first = markers.clone().next().unwrap_or_default();
                if list.ordered {
                    let markers: Vec<_> = markers.collect();
                    level.digits = markers
                        .iter()
                        .map(|&at| {
                            text[at - self.prefix..]
                                .bytes()
                                .take_while(u8::is_ascii_digit)
                                .count()
                        })
                        .max()
                        .unwrap_or_default();
                    self.ordered_lists.push(markers);
                } else {
                    level.digits = 0;
                }
            }
            Node::ListItem(item) => {
                level.depth += 1;
                level.extra_digits += level.digits.saturating_sub(1);
                level.parent = item
                    .position
                    .as_ref()
                    .map(|p| self.prefix + marker_at(text, p.start.offset));
            }
            _ => {}
        }
        level
    }
}

pub(super) struct Item {
    pub(super) end: usize,
    pub(super) level: Level,
    pub(super) marker: usize,
    pub(super) content: usize,
    pub(super) task: Option<(usize, bool)>,
}

impl Item {
    pub(super) fn new(
        line: &str,
        start: usize,
        bom: usize,
        end: usize,
        checked: Option<bool>,
        level: Level,
    ) -> Self {
        let marker = marker_at(line, start);
        let after = marker
            + line[marker..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count()
            + 1;
        let task = checked.and_then(|done| {
            let index = after + line[after..].find('[')? + 1;
            Some((index + bom, done))
        });
        let content = marker_at(line, task.map_or(after, |(i, _)| i - bom + 2));
        Self {
            end,
            level,
            marker: marker + bom,
            content: content + bom,
            task,
        }
    }

    pub(super) fn ordered(&self) -> bool {
        self.level.digits > 0
    }

    // The separately painted symbol still needs a glyph at its source
    // offset for click tests, the caret and the left edge of a selection.
    pub(super) fn symbol(&self, start: usize, caret: usize) -> Option<usize> {
        if (start..start + self.content).contains(&caret) {
            return None;
        }
        if self.ordered() {
            self.task.map(|(at, _)| at - 1)
        } else {
            Some(self.marker)
        }
    }

    pub(super) fn arrange(
        &self,
        line: &mut ShapedLine,
        start: usize,
        colors: &RenderStyle,
        w: &Window,
    ) {
        if self.content > line.len() {
            return;
        }
        let metrics = colors.list_metrics.get_or_init(|| Metrics::measure(w));
        let left = metrics.indent(self.level.depth, self.level.extra_digits)
            + blocks::quote_inset(self.level.quotes);
        let mut body = left + metrics.indent(1, self.level.digits.saturating_sub(1));
        let origin = line.x_for_index(self.marker);
        let old_body = line.x_for_index(self.content);
        let symbol = self.symbol(start, colors.caret);
        if self.task.is_some() {
            if symbol.is_none() {
                // Leave room for the literal checkbox while editing it.
                body = body.max(left + old_body - origin);
            } else if self.ordered() {
                body += metrics.column;
            }
        }
        let dx = body - old_body;
        // Keep individual caret stops even when several spaces are
        // compressed into a single visual gap.
        let end = symbol.unwrap_or(self.content);
        let gap = line.text[..end].trim_end_matches([' ', '\t']).len();
        let right = if symbol.is_some() {
            body - metrics.column
        } else {
            body
        };
        let gap_x = (left + (line.x_for_index(gap) - origin)).min(right);
        let layout = blocks::private_layout(line);
        for run in &mut layout.runs {
            run.glyphs.retain_mut(|g| {
                if g.index >= self.content {
                    g.position.x += dx;
                } else if symbol == Some(g.index) {
                    g.position.x = right;
                } else if (self.marker..end).contains(&g.index) {
                    if g.index < gap {
                        g.position.x = left + (g.position.x - origin);
                    } else {
                        let t = (g.index - gap) as f32 / (end - gap) as f32;
                        g.position.x = gap_x + (right - gap_x) * t;
                    }
                } else {
                    return false;
                }
                true
            });
        }
        layout.width += dx;
    }
}

// Use the widest digit and delimiter in the selected body font. Compute
// once per render, including for lists that start outside the viewport.
#[derive(Clone, Copy)]
pub(super) struct Metrics {
    digit: Pixels,
    column: Pixels,
}

impl Metrics {
    fn measure(w: &Window) -> Self {
        let style = w.text_style();
        let size = style.font_size.to_pixels(w.rem_size());
        let sample = "0123456789.) ";
        let line =
            w.text_system()
                .shape_line(sample.into(), size, &[style.to_run(sample.len())], None);
        let advance = |i| line.x_for_index(i + 1) - line.x_for_index(i);
        let digit = (0..10).map(advance).fold(px(0.), Pixels::max);
        let column = (digit + advance(10).max(advance(11)) + advance(12))
            .max(px(22.))
            .ceil();
        Self { digit, column }
    }

    fn indent(self, depth: usize, extra: usize) -> Pixels {
        depth * self.column + extra * self.digit
    }
}
