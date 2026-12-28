//! Disclosure state belongs to the exact parsed snapshot. Unmatched
//! tags, code examples and blocks without a visible summary stay expanded.
use super::*;
use alula_platform::i18n::tr;
use gpui_component::input::Rope;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct Details {
    sections: Vec<Section>,
    stack: Vec<usize>,
    definitions: BTreeMap<usize, usize>,
    visible_gaps: std::sync::Mutex<Option<VisibleGaps>>,
}

// Carry only explicitly toggled block headers across reparses. Never apply
// another document's choices or reuse unverified body extents after edits.
#[derive(Default)]
pub(in crate::ui) struct Folds {
    generation: u64,
    choices: BTreeMap<usize, (String, bool)>,
}

impl Folds {
    pub(super) fn remember(&mut self, doc: &Document, id: usize, generation: u64, source: &Rope) {
        let Some(s) = doc
            .details
            .sections
            .get(id)
            .filter(|s| s.block != Block::Html)
        else {
            return;
        };
        if self.generation != generation {
            self.choices.clear();
            self.generation = generation;
        }
        if let Ok(header) = source.try_slice(s.start..s.label_end) {
            self.choices.insert(
                s.start,
                (header.to_string(), s.open.load(Ordering::Relaxed)),
            );
        }
    }
}

impl Workspace {
    pub(super) fn restore_block_folds(&mut self, doc: &Document, cx: &App) {
        let folds = &mut self.tools.block_folds;
        if folds.choices.is_empty() {
            return;
        }
        if self.session.key().generation != folds.generation {
            folds.choices.clear();
            return;
        }
        let input = self.reader.read(cx);
        folds.choices.retain(|&start, (header, open)| {
            if let Some((_, s)) = doc
                .details
                .parents(start)
                .find(|(_, s)| s.start == start && s.block != Block::Html)
                && input
                    .text()
                    .try_slice(start..s.label_end)
                    .is_ok_and(|line| line == header.as_str())
            {
                s.open.store(*open, Ordering::Relaxed);
                true
            } else {
                input.has_marked_text()
            }
        });
    }
}

struct VisibleGaps {
    editing: bool,
    active_definition: Option<usize>,
    counts: Arc<[u32]>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Block {
    Html,
    Yaml,
    Callout(usize),
}
struct Section {
    block: Block,
    start: usize,
    head: Option<usize>,
    label_end: usize,
    close: Option<usize>,
    end: usize,
    parent: Option<usize>,
    open: AtomicBool,
}

#[derive(Clone, Copy)]
pub(super) struct Summary {
    block: Block,
    id: usize,
    end: usize,
    open: bool,
}

impl Details {
    // A definition can have a destination and title on separate rows. Only
    // its active source row is editable in-place. Footnotes have their own
    // node type and stay visible.
    pub(super) fn definition(&mut self, text: &str, prefix: usize, bytes: Range<usize>) {
        let mut row = text[..bytes.start].rfind('\n').map_or(0, |i| i + 1);
        for line in text[row..].split_inclusive('\n') {
            if row >= bytes.end {
                break;
            }
            let start = if row == 0 { 0 } else { row + prefix };
            row += line.len();
            self.definitions
                .insert(start, prefix + row - usize::from(line.ends_with('\n')));
        }
    }

    fn parent(&self, row: usize) -> Option<usize> {
        self.parents(row)
            .next()
            .map(|(id, _)| id)
            .max(self.stack.last().copied())
    }

    pub(super) fn block(
        &mut self,
        text: &str,
        prefix: usize,
        bytes: Range<usize>,
        block: Block,
        open: bool,
    ) {
        let start = if bytes.start == 0 {
            0
        } else {
            bytes.start + prefix
        };
        let label_end =
            prefix + bytes.start + text[bytes.clone()].lines().next().unwrap_or("").len();
        self.sections.push(Section {
            block,
            start,
            head: Some(start),
            label_end,
            close: None,
            end: prefix + bytes.end,
            parent: self.parent(start),
            open: AtomicBool::new(open),
        });
    }

    pub(super) fn tag(
        &mut self,
        name: &str,
        closing: bool,
        range: &Range<usize>,
        text: &str,
        prefix: usize,
    ) {
        if !matches!(name, "details" | "summary") {
            return;
        }
        let origin = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let row = if origin == 0 { 0 } else { prefix + origin };
        if name == "details" && !closing {
            let standalone = text[origin..range.start].trim().is_empty();
            let open = text[range.clone()]
                .trim_end_matches('>')
                .split_ascii_whitespace()
                .any(|attr| {
                    attr.split('=')
                        .next()
                        .is_some_and(|v| v.eq_ignore_ascii_case("open"))
                });
            let id = self.sections.len();
            self.sections.push(Section {
                block: Block::Html,
                start: row,
                head: None,
                label_end: 0,
                close: None,
                end: 0,
                parent: self.parent(row),
                open: AtomicBool::new(open),
            });
            // An inline opening must not consume an unrelated paragraph.
            if !standalone {
                self.sections[id].label_end = usize::MAX;
            }
            self.stack.push(id);
            return;
        }
        let Some(&id) = self.stack.last() else { return };
        let section = &mut self.sections[id];
        if name == "details" {
            self.stack.pop();
            if section.label_end > 0
                && section.label_end <= prefix + range.start
                && text[range.end..]
                    .split('\n')
                    .next()
                    .is_some_and(|s| s.trim().is_empty())
            {
                section.close = text[origin..range.start].trim().is_empty().then_some(row);
                section.end = prefix + range.end;
            }
        } else if !closing && section.label_end == 0 {
            section.head = Some(row);
        } else if closing && section.head == Some(row) && section.label_end == 0 {
            section.label_end = prefix + range.end;
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.sections.is_empty() || !self.definitions.is_empty()
    }

    pub(super) fn summary_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.sections
            .iter()
            .filter(|s| s.end > 0)
            .filter_map(|s| s.head)
    }

    fn parents(&self, offset: usize) -> impl Iterator<Item = (usize, &Section)> {
        let nearest = self
            .sections
            .partition_point(|s| s.start <= offset)
            .checked_sub(1);
        std::iter::successors(nearest, |&i| self.sections[i].parent)
            .take(64)
            .filter_map(move |i| {
                let s = &self.sections[i];
                (s.end > offset && s.head.is_some()).then_some((i, s))
            })
    }

    pub(super) fn contains(&self, row: usize) -> bool {
        self.parents(row).any(|(_, s)| s.block == Block::Html)
    }

    pub(super) fn hidden(&self, row: usize, caret: usize) -> bool {
        if self
            .definitions
            .get(&row)
            .is_some_and(|&end| !(row..=end).contains(&caret))
        {
            return true;
        }
        self.parents(row).any(|(_, s)| {
            if s.head == Some(row) {
                return false;
            }
            if s.block == Block::Html {
                return caret == usize::MAX
                    && (row == s.start || Some(row) == s.close || !s.open.load(Ordering::Relaxed));
            }
            !s.open.load(Ordering::Relaxed) && !s.body_contains(caret)
        })
    }

    // Arrow-key and search navigation may enter collapsed source bytes.
    // A live caret must never be left editing invisible text.
    pub(super) fn reveal_caret(&self, caret: usize) {
        for (_, s) in self.parents(caret.saturating_sub(1)) {
            if s.block != Block::Html
                && s.body_contains(caret)
                && !s.open.swap(true, Ordering::Relaxed)
            {
                self.visible_gaps.lock().unwrap().take();
            }
        }
    }

    pub(super) fn collapse_target(&self, id: usize, caret: usize) -> Option<usize> {
        let s = self.sections.get(id)?;
        (s.open.load(Ordering::Relaxed) && s.body_contains(caret)).then_some(s.label_end)
    }

    // A hidden heading must not contribute a paragraph gap to scroll height.
    // Reuse the original prefix counts unless a disclosure actually removes
    // a gap. Scrolling and resizing can share the result until the next toggle.
    pub(super) fn gaps(
        &self,
        counts: &Arc<[u32]>,
        source: &gpui_component::input::Rope,
        caret: usize,
    ) -> Arc<[u32]> {
        use gpui_component::input::RopeExt;
        if !self.active() || counts.is_empty() {
            return counts.clone();
        }
        let editing = caret != usize::MAX;
        let active_definition = self
            .definitions
            .range(..=caret)
            .next_back()
            .and_then(|(&row, &end)| (caret <= end).then_some(row));
        let mut cached = self.visible_gaps.lock().unwrap();
        if let Some(v) = cached.as_ref()
            && v.editing == editing
            && v.active_definition == active_definition
        {
            return v.counts.clone();
        }
        let mut visible = counts.clone();
        let mut removed = 0;
        for (i, pair) in counts.windows(2).enumerate() {
            let row = i + 1;
            if pair[1] > pair[0] && self.hidden(source.line_start_offset(row), caret) {
                removed += pair[1] - pair[0];
            }
            if removed > 0 {
                Arc::make_mut(&mut visible)[row] -= removed;
            }
        }
        *cached = Some(VisibleGaps {
            editing,
            active_definition,
            counts: visible.clone(),
        });
        visible
    }

    pub(super) fn summary(&self, row: usize) -> Option<Summary> {
        let (id, section) = self.parents(row).find(|(_, s)| s.head == Some(row))?;
        Some(Summary {
            block: section.block,
            id,
            end: section.label_end - row,
            open: section.open.load(Ordering::Relaxed),
        })
    }

    pub(super) fn toggle(&self, id: usize) {
        if let Some(s) = self.sections.get(id) {
            s.open.fetch_xor(true, Ordering::Relaxed);
            self.visible_gaps.lock().unwrap().take();
        }
    }
    pub(super) fn reveal(&self, byte: usize) {
        for (_, s) in self.parents(byte) {
            if !s.open.swap(true, Ordering::Relaxed) {
                self.visible_gaps.lock().unwrap().take();
            }
        }
    }
}

impl Section {
    fn body_contains(&self, caret: usize) -> bool {
        self.label_end < caret && caret <= self.end
    }
}

// The live editor paints in source order. Use the previous painted edge
// to bridge paragraph spacing, without changing glyph or hit coordinates.
pub(super) struct Editor {
    bottom: std::cell::Cell<Option<Pixels>>,
    panel: panel::Panel,
    caret: usize,
}

impl Editor {
    pub(super) fn new(panel: panel::Panel, caret: usize) -> Self {
        Self {
            bottom: Default::default(),
            panel,
            caret,
        }
    }

    pub(super) fn paint(
        &self,
        details: &Details,
        start: usize,
        mut b: Bounds<Pixels>,
        line: &ShapedLine,
        w: &mut Window,
    ) {
        let Some((_, section)) = details.parents(start).find(|(_, s)| s.block == Block::Html)
        else {
            self.bottom.set(None);
            return;
        };
        let first = start == section.start;
        let last = start + line.len() >= section.end;
        if let Some(top) = self.bottom.replace(Some(b.bottom()))
            && !first
            && top < b.top()
            && b.top() - top < w.line_height()
        {
            b.size.height += b.top() - top;
            b.origin.y = top;
        }
        // Hidden delimiters provide the same padding as a closed code fence.
        // Keep the full row when the user is editing the tag itself.
        let trim = (first || last)
            && section.parent.is_none()
            && !(start..=start + line.len()).contains(&self.caret)
            && line.runs.iter().all(|r| r.glyphs.is_empty());
        let opening = trim && first && section.head != Some(start);
        let closing = trim && last && section.close == Some(start);
        let row = self.panel.row(b, first, last, opening || closing);
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| {
            f.detail_surfaces.push((row.background, row.border_color));
            f.detail_panels.push((start, row.bounds, first, last))
        });
        w.paint_quad(row);
    }
}

// The input clips at the column edge. Reserve an inset inside the line and
// shift only the projected glyphs, keeping every UTF-8 source offset intact.
pub(super) fn inset(em: Pixels) -> Pixels {
    (em * 1.5).round().max(px(20.))
}

impl Summary {
    pub(super) fn cutoff(self, caret: usize) -> Option<usize> {
        (self.block == Block::Html && !self.open && caret == usize::MAX).then_some(self.end)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &self,
        mut bounds: Bounds<Pixels>,
        lines: &[ShapedLine],
        projection: Option<&gpui_component::input::LineProjection>,
        marker: &controls::Marker,
        editing: bool,
        color: Hsla,
        w: &mut Window,
        cx: &mut App,
    ) {
        if bounds.size.height <= px(0.) {
            return;
        }
        // HTML summaries remain text-only in the editor. A callout or
        // metadata header reserves a separate arrow beside editable text.
        let passive = editing && self.block == Block::Html;
        let open = passive || self.open;
        let inset_x = match self.block {
            Block::Callout(depth) => blocks::quote_inset(depth),
            _ if passive => px(panel::INSET),
            _ => px(0.),
        };
        let gap = inset(w.text_style().font_size.to_pixels(w.rem_size()));
        bounds.size.height = bounds.size.height.min(w.line_height());
        let side = (gap - px(4.)).min(bounds.size.height);
        let origin = bounds.origin + point(inset_x, (bounds.size.height - side) * 0.5);
        let button = Bounds::new(origin, size(side, side));
        let mut extra = px(0.);
        if self.block == Block::Yaml {
            let label = tr("YAML 元数据");
            let mut run = w.text_style().to_run(label.len());
            run.color = color;
            run.font.weight = FontWeight::SEMIBOLD;
            let label = w
                .text_system()
                .shape_line(label.into(), lines[0].font_size, &[run], None);
            let dx = lines[0].width + px(8.);
            let _ = label.paint(bounds.origin + point(dx, px(0.)), bounds.size.height, w, cx);
            extra = label.width + px(8.);
        }
        if !passive {
            w.paint_quad(fill(button, color.opacity(0.12)).corner_radii(px(4.)));
        }
        if editing && !passive {
            marker.insert_link(button, links::Destination::Disclosure(self.id));
        } else if !editing {
            for (row, part) in visual_spans(0..self.end, projection) {
                let mut hit =
                    projection.map_or(bounds, |p| visual_bounds(bounds, p, row, w.line_height()));
                let line = &lines[row];
                let left = if row == 0 {
                    px(0.)
                } else {
                    line.x_for_index(part.start)
                };
                let right = (line.x_for_index(part.end) + extra)
                    .max(gap)
                    .min(bounds.size.width);
                if right > left {
                    hit.origin.x += left;
                    hit.size.width = right - left;
                    marker.insert_link(hit, links::Destination::Disclosure(self.id));
                }
            }
        }

        // Draw the triangle independently of the user's Markdown font.
        let center = button.center();
        let r = side * 0.25;
        let vertices = if open {
            [point(-r, -r * 0.6), point(r, -r * 0.6), point(px(0.), r)]
        } else {
            [point(-r * 0.6, -r), point(-r * 0.6, r), point(r, px(0.))]
        };
        let mut arrow = PathBuilder::fill();
        arrow.move_to(center + vertices[0]);
        arrow.line_to(center + vertices[1]);
        arrow.line_to(center + vertices[2]);
        arrow.line_to(center + vertices[0]);
        if let Ok(path) = arrow.build() {
            w.paint_path(path, color);
            #[cfg(test)]
            FRAME.with_borrow_mut(|f| f.disclosures.push((button, open)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Document;
    #[test]
    fn markdown_extra_details_open_boundaries_and_code() {
        let text = "\u{feff}<details open>\n<summary>标题</summary>\n正文</details>\n\n```html\n<details><summary>x</summary>不折叠</details>\n```";
        let doc = Document::parse(text);
        assert_eq!(doc.details.sections.len(), 1);
        let body = text.find("正文").unwrap();
        assert!(!doc.details.hidden(body, usize::MAX));
        doc.details.toggle(0);
        assert!(doc.details.hidden(body, usize::MAX));
        assert!(!doc.details.hidden(body, body));
        doc.details.reveal(body);
        assert!(!doc.details.hidden(body, usize::MAX));
    }
    #[test]
    fn markdown_extra_details_unfinished_keeps_source() {
        let text = "<details>\n<summary>标题</summary>\n正文";
        let doc = Document::parse(text);
        assert!(!doc.details.hidden(text.find("正文").unwrap(), usize::MAX));
    }

    #[test]
    fn markdown_ux_block_disclosure_ranges_exclude_footnotes_fences_and_malformed_tags() {
        let source = "\u{feff}---\r\ntitle: 测试\r\n---\r\n\r\n> [!INFO]- 标题\r\n> 正文\r\n\r\n> [!WHAT]- 内容\r\n> 普通\r\n\r\n```md\r\n> [!TIP]-\r\n[code]: url\r\n```\r\n\r\n[id]: /doc\r\n\r\n[^note]: 脚注";
        let doc = Document::parse(source);
        let reading = usize::MAX;
        let row = |label: &str| source.find(label).unwrap();
        assert_eq!(
            doc.details.summary_rows().collect::<Vec<_>>(),
            [0, row("> [!INFO]")]
        );
        assert!(doc.details.hidden(row("> 正文"), reading));
        assert!(!doc.details.hidden(row("> 正文"), row("正文")));
        doc.details.toggle(0);
        assert!(doc.details.hidden(row("title:"), reading));
        assert!(doc.details.hidden(row("[id]"), reading));
        assert!(!doc.details.hidden(row("[id]"), row("/doc")));
        for label in ["> 普通", "> [!TIP]", "[code]", "[^note]"] {
            assert!(!doc.details.hidden(row(label), reading));
        }
    }
}
