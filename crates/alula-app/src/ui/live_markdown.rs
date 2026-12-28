//! Decorate the editor's UTF-8 buffer. Hidden punctuation occupies no width,
//! but selections, undo, drafts and writes always use the source coordinates.
use super::*;
mod blocks;
pub(super) use blocks::export_callout_title;
mod charts;
mod columns;
mod controls;
pub(super) use columns::Tables;
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Frame {
    pub formulas: Vec<(usize, Bounds<Pixels>, Pixels)>,
    pub keycaps: Vec<Bounds<Pixels>>,
    pub scripts: Vec<(Range<usize>, Pixels)>,
    pub preedit: Vec<Range<usize>>,
    pub backgrounds: Vec<(Range<usize>, Bounds<Pixels>, Hsla)>,
    pub text_styles: Vec<(Range<usize>, Font, bool)>,
    pub tasks: Vec<Bounds<Pixels>>,
    pub alerts: Vec<(String, Hsla)>,
    pub alert_icons: Vec<(&'static str, Pixels, Pixels)>,
    pub quote_depths: Vec<usize>,
    pub overflow: Vec<(bool, bool, bool)>,
    pub tables: Vec<(Bounds<Pixels>, Vec<Pixels>)>,
    pub merged_cells: Vec<Bounds<Pixels>>,
    pub grid_images: Vec<Bounds<Pixels>>,
    pub grid_loads: Vec<String>,
    pub grid_links: Vec<(String, Bounds<Pixels>)>,
    pub grid_bold: Vec<String>,
    pub focused_cell: Option<Bounds<Pixels>>,
    pub table_caret: Option<Bounds<Pixels>>,
    pub images: Vec<Bounds<Pixels>>,
    pub heading: Option<Hsla>,
    pub link: Option<Hsla>,
    pub web_link: Option<Bounds<Pixels>>,
    pub toc: Vec<(String, Bounds<Pixels>)>,
    pub disclosures: Vec<(Bounds<Pixels>, bool)>,
    pub detail_panels: Vec<(usize, Bounds<Pixels>, bool, bool)>,
    pub detail_surfaces: Vec<(gpui::Background, Hsla)>,
    pub paper: Hsla,
    pub ordered: Vec<String>,
    pub list_rows: Vec<(usize, Bounds<Pixels>, Pixels, Pixels)>,
}
#[cfg(test)]
thread_local! {pub(super) static FRAME:std::cell::RefCell<Frame>=Default::default();}
mod details;
pub(super) use details::Folds;
pub(super) mod embeds;
pub(super) mod figures;
pub(super) mod inline;
pub(super) mod links;
mod list_layout;
mod lists;
mod pair;
mod rich;
mod table;
pub(super) use table::aligned_contents;
mod transform;
pub(super) mod typography;
pub(super) use controls::{Controls, ImagePrompt};
#[cfg(test)]
thread_local! {
    pub(super) static TABLE_TEXT: std::cell::RefCell<Option<SharedString>> = const { std::cell::RefCell::new(None) };
    pub(super) static IMAGE_HIT: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
}
pub(super) mod panel;
pub(super) mod syntax;
use markdown::mdast::Node;
use std::ops::Range;

#[cfg(test)]
pub(super) const SHOWCASE: &str = include_str!("../../../../docs/markdown-showcase.md");

#[derive(Clone, Copy, Default)]
struct Style {
    heading: u8,
    bold: bool,
    script: i8,
    italic: bool,
    strike: bool,
    underline: bool,
    preedit: bool,
    marked: bool,
    code: bool,
    keycap: bool,
    block_code: bool,
    token: Option<&'static str>,
    link: bool,
    quote: bool,
}

#[derive(Clone)]
struct Span {
    bytes: Range<usize>,
    style: Style,
    marker_for: Option<Range<usize>>,
}

#[derive(Default)]
pub(super) struct Document {
    spans: Vec<Span>,
    links: Vec<(Range<usize>, links::Destination)>,
    index: links::Index,
    grid_definitions: Option<Arc<embeds::Definitions>>,
    // Active HTML styles and the span index of each opening tag.
    tags: Vec<(String, usize)>,
    details: details::Details,
    breaks: embeds::Breaks,
    entities: embeds::Entities,
    headings: std::collections::BTreeMap<usize, (SharedString, u8)>,
    levels: [usize; 6],
    blocks: blocks::Blocks,
    // Marker offsets grouped by their immediate ordered-list parent.
    ordered_lists: Vec<Vec<usize>>,
    has_tables: bool,
    ranges: Vec<Range<usize>>,
    gap_counts: Arc<[u32]>,
    prefix: usize,
    // Hold the original shared buffer only when we have assets to relocate.
    asset_text: Option<SharedString>,
    figures: Vec<figures::Figure>,
    imported_diagrams: u8,
    inline: Vec<inline::Inline>,
    prose_lines: std::collections::BTreeMap<usize, blocks::Wrap>,
}

pub(super) fn is_break(tag: &str) -> bool {
    ["<br>", "<br/>", "<br />"]
        .iter()
        .any(|s| tag.eq_ignore_ascii_case(s))
}

pub(super) use alula_code::markdown_options as options;

pub(super) const ASYNC_THRESHOLD: usize = 32768;

impl Document {
    fn snapshot(text: SharedString, grid: Option<&Arc<figures::html_table::Layout>>) -> Self {
        let mut doc = Self::parse_reusing(&text, grid);
        if !doc.figures.is_empty() || !doc.inline.is_empty() {
            doc.asset_text = Some(text);
        }
        doc
    }

    // While the full parse runs, preserve only assets entirely inside
    // unchanged bytes. Never apply old syntax ranges to newly typed text.
    fn pending(&self, text: &SharedString) -> Option<Self> {
        let old = self.asset_text.as_ref()?;
        let same = |(a, b): &(u8, u8)| a == b;
        let prefix = old.bytes().zip(text.bytes()).take_while(same).count();
        let suffix = old
            .bytes()
            .rev()
            .zip(text.bytes().rev())
            .take(old.len().min(text.len()) - prefix)
            .take_while(same)
            .count();
        let relocate = |r: &Range<usize>| {
            if r.end <= prefix {
                Some(0)
            } else if r.start >= old.len() - suffix {
                Some(text.len() as isize - old.len() as isize)
            } else {
                None
            }
        };
        Some(Self {
            asset_text: Some(text.clone()),
            figures: self
                .figures
                .iter()
                .filter_map(|f| f.relocated(relocate))
                .collect(),
            inline: self
                .inline
                .iter()
                .filter_map(|i| i.relocated(relocate))
                .collect(),
            ..Self::default()
        })
    }

    fn parse(text: &str) -> Self {
        Self::parse_reusing(text, None)
    }

    fn parse_reusing(text: &str, grid: Option<&Arc<figures::html_table::Layout>>) -> Self {
        let mut doc = Self::default();
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        if let Ok(root) = markdown::to_mdast(body, &options()) {
            let prefix = text.len() - body.len();
            doc.prefix = prefix;
            if let Some(children) = root.children() {
                // Only neighboring top-level blocks need extra breathing room.
                // Existing blank lines, soft wraps and rows within a block keep their height.
                let mut counts = Vec::new();
                let mut previous_end = None;
                let mut count = 0u32;
                doc.ranges = children
                    .iter()
                    .filter_map(|node| {
                        let p = node.position()?;
                        let start = body[..p.start.offset].rfind('\n').map_or(0, |i| i + 1);
                        let content = body[start..p.end.offset].trim_end_matches(['\r', '\n']);
                        if let Some(end) = previous_end
                            && matches!(body.get(end..start), Some("\n" | "\r\n" | "\r"))
                        {
                            counts.resize(p.start.line - 1, count);
                            count += 1;
                            counts.push(count);
                        }
                        previous_end = Some(start + content.len());
                        Some(prefix + start..prefix + start + content.len())
                    })
                    .collect();
                doc.gap_counts = counts.into();
            }
            doc.index = links::Index::collect(&root, body, prefix);
            let defs = embeds::definitions(&root);
            doc.visit(
                &root,
                body,
                Style::default(),
                &defs,
                list_layout::Level::default(),
                grid,
            );
            if !defs.is_empty() && doc.figures.iter().any(|f| f.merged_layout.is_some()) {
                doc.grid_definitions = Some(Arc::new(defs));
            }
            for start in doc.blocks.prose_starts().chain(doc.details.summary_rows()) {
                doc.prose_lines.entry(start).or_default();
            }
            if prefix > 0 {
                for span in &mut doc.spans {
                    for r in std::iter::once(&mut span.bytes).chain(span.marker_for.iter_mut()) {
                        r.start += prefix;
                        r.end += prefix;
                    }
                }
            }
        }
        doc
    }

    fn visit(
        &mut self,
        node: &Node,
        text: &str,
        mut style: Style,
        defs: &embeds::Definitions,
        level: list_layout::Level,
        grid: Option<&Arc<figures::html_table::Layout>>,
    ) {
        let Some(p) = node.position() else { return };
        let bytes = p.start.offset..p.end.offset;
        self.has_tables |= matches!(node, Node::Table(_));
        self.blocks
            .collect(node, text, self.prefix, level, &mut self.details);
        let level = self.list_level(node, text, level);
        if matches!(
            node,
            Node::Image(_) | Node::ImageReference(_) | Node::Html(_)
        ) {
            if let Node::Html(h) = node
                && self.imported_diagrams < figures::MAX_IMPORTED
                && let Some(table) =
                    figures::Figure::html_table(&h.value, bytes, text, self.prefix, grid)
            {
                self.add_diagram(table);
                return;
            }
            self.embed(node, text, style, defs);
            return;
        }
        if matches!(
            node,
            Node::Paragraph(_) | Node::TableCell(_) | Node::Heading(_)
        ) {
            self.tags.clear();
        }

        self.collect_inline(node, &bytes, text);
        match node {
            Node::Heading(h) => {
                style.heading = h.depth;
                if !h.children.is_empty() {
                    let line = text[..bytes.start].rfind('\n').map_or(0, |i| i + 1);
                    let label = typography::number(&mut self.levels, h.depth);
                    self.headings
                        .insert(line + self.prefix, (label.into(), h.depth));
                }
            }
            Node::Strong(_) => style.bold = true,
            Node::Emphasis(_) => style.italic = true,
            Node::Delete(_) => style.strike = true,
            Node::InlineCode(_) => style.code = true,
            Node::Math(m) => {
                if let Some(f) =
                    figures::Figure::new("math", &m.value, bytes.clone(), text, self.prefix)
                {
                    self.figures.push(f);
                }
                self.code(text, bytes, None);
                return;
            }
            Node::Definition(_) => self.details.definition(text, self.prefix, bytes.clone()),
            Node::Yaml(_) | Node::Toml(_) => {
                if matches!(node, Node::Yaml(_)) {
                    self.details.block(
                        text,
                        self.prefix,
                        bytes.clone(),
                        details::Block::Yaml,
                        true,
                    );
                }
                self.code(
                    text,
                    bytes,
                    Some(if matches!(node, Node::Yaml(_)) {
                        "yaml"
                    } else {
                        "toml"
                    }),
                );
                return;
            }
            Node::Code(code) => {
                if let Some(lang) = &code.lang
                    && let Some(f) =
                        figures::Figure::new(lang, &code.value, bytes.clone(), text, self.prefix)
                {
                    self.add_diagram(f);
                }
                self.code(text, bytes, code.lang.as_deref());
                return;
            }
            Node::Link(link) => {
                style.link = true;
                self.add_link(node, link.url.as_str().into());
            }
            Node::LinkReference(reference) => {
                style.link = true;
                if let Some(url) = defs.get(&reference.identifier) {
                    self.add_link(node, url.clone());
                }
            }
            Node::Text(_) if self.wiki(bytes.clone(), text, style) => return,
            Node::Blockquote(_) => style.quote = true,
            _ => {}
        }
        // Only the delimiters of a parsed construct may disappear. Literal
        // examples, incomplete syntax and fenced code stay editable verbatim.
        let delimited = matches!(
            node,
            Node::Heading(_)
                | Node::Strong(_)
                | Node::Emphasis(_)
                | Node::Delete(_)
                | Node::Link(_)
                | Node::LinkReference(_)
                | Node::InlineCode(_)
        );
        let push = |doc: &mut Self, range: Range<usize>, marker: bool| {
            if !range.is_empty() {
                doc.spans.push(Span {
                    bytes: range,
                    style: doc.tag_style(style),
                    marker_for: marker.then(|| bytes.clone()),
                });
            }
        };
        let mut offset = self
            .footnote(node, &bytes, text, style)
            .unwrap_or(bytes.start);
        if offset == bytes.end {
            return;
        }
        if let Some(children) = node.children().filter(|c| !c.is_empty()) {
            for child in children {
                if let Some(cp) = child.position() {
                    // mdast starts a text node at the first escaped character,
                    // leaving its leading backslash in the parent gap.
                    let begin = cp.start.offset;
                    if !delimited
                        && matches!(child, Node::Text(_))
                        && begin > offset
                        && text.as_bytes()[begin - 1] == b'\\'
                        && text
                            .as_bytes()
                            .get(begin)
                            .is_some_and(u8::is_ascii_punctuation)
                    {
                        push(self, offset..begin - 1, false);
                        self.spans.push(Span {
                            bytes: begin - 1..begin,
                            style: self.tag_style(style),
                            marker_for: Some(begin - 1..begin + 1),
                        });
                    } else {
                        push(self, offset..begin, delimited);
                    }

                    self.visit(child, text, style, defs, level, grid);
                    offset = cp.end.offset;
                }
            }
            push(self, offset..bytes.end, delimited);
        } else if let Node::InlineCode(_) = node {
            let ticks = text[bytes.clone()]
                .bytes()
                .take_while(|b| *b == b'`')
                .count();
            push(self, offset..offset + ticks, true);
            push(self, offset + ticks..bytes.end - ticks, false);
            push(self, bytes.end - ticks..bytes.end, true);
        } else {
            if matches!(node, Node::Text(_)) {
                self.text_runs(text, bytes, self.tag_style(style));
                return;
            } else if matches!(node, Node::Break(_)) && text[bytes.clone()].starts_with('\\') {
                push(self, offset..offset + 1, true);
                offset += 1;
            }
            push(self, offset..bytes.end, false);
        }
    }

    // Token ranges must point into the original source, including indentation
    // and CRLF. The mdast value has already been normalized.
    fn code(&mut self, text: &str, bytes: Range<usize>, language: Option<&str>) {
        let mut offset = bytes.start;
        let mut add = |range: Range<usize>, token| {
            if !range.is_empty() {
                self.spans.push(Span {
                    bytes: range,
                    style: Style {
                        code: true,
                        block_code: true,
                        token,
                        ..Default::default()
                    },
                    marker_for: None,
                });
            }
        };
        if let Some(lang) = language
            && let Some((_, body)) = text[bytes.clone()].split_once('\n')
        {
            let start = bytes.end - body.len();
            let source = body
                .rsplit_once('\n')
                .filter(|(_, tail)| {
                    let t = tail.trim();
                    t.len() >= 3 && (t.chars().all(|c| c == '`') || t.chars().all(|c| c == '~'))
                })
                .map_or(body, |(content, _)| content);
            for token in syntax::tokens(lang, source) {
                let range = start + token.range.start..start + token.range.end;
                add(offset..range.start, None);
                offset = range.end;
                add(range, Some(token.kind));
            }
        }
        add(offset..bytes.end, None);
    }

    fn shape(
        &self,
        start: usize,
        text: SharedString,
        width: Pixels,
        marked: Option<&[gpui::TextRun]>,
        w: &Window,
        colors: &RenderStyle,
    ) -> (ShapedLine, Vec<(usize, Pixels)>) {
        let caret = colors.caret;
        let mut base = w.text_style();
        let size = base.font_size.to_pixels(w.rem_size());
        let summary = self.details.summary(start);
        let source_len = text.len();
        let text = match summary.and_then(|s| s.cutoff(caret)) {
            Some(end) if end < source_len => SharedString::new(&text[..end]),
            _ => text,
        };
        let inset = summary.map_or(px(0.), |_| details::inset(size));
        let panel_inset = if caret != usize::MAX
            && self.details.contains(start)
            && !self.blocks.in_block(start)
        {
            px(panel::INSET)
        } else {
            px(0.)
        };
        let width = width - inset - panel_inset * 2.;
        let text = if let Some(index) = self
            .blocks
            .list_item(start)
            .and_then(|i| i.symbol(start, caret))
            && index < text.len()
        {
            // Reserve a source-indexed blank for the separately painted symbol.
            let mut display = text.to_string();
            display.replace_range(index..index + 1, " ");
            display.into()
        } else {
            text
        };
        let end = start + text.len();
        let first = self.spans.partition_point(|s| s.bytes.end <= start);
        let mut runs = vec![];
        let mut hidden = vec![];
        let mut padding = Vec::new();
        let mut break_stops = Vec::new();
        let code = self.blocks.code_fence(start);
        let label = self.blocks.language_label(start, caret);
        let alert = self.blocks.alert_title(start, caret, colors.inline.dark);
        let mut scale = if label {
            0.76
        } else if code.is_some() {
            0.92
        } else {
            1.
        };
        base.color = colors.paint.text;
        if self.index.contents_at(start, caret) || self.hidden(start, caret, colors.inline.dark) {
            // Projected figures only need source offsets for navigation.
            return (ShapedLine::default().with_len(text.len()), Vec::new());
        }
        let mut offset = start;
        for span in self.spans[first..]
            .iter()
            .take_while(|s| s.bytes.start < end)
        {
            let from = start.max(span.bytes.start);
            let to = end.min(span.bytes.end);
            if from > offset {
                runs.push(base.to_run(from - offset));
            }
            offset = to;
            let mut run = base.to_run(to - from);
            let style = span.style;
            if style.heading > 0 {
                let i = usize::from(style.heading - 1);
                run.color = colors.paint.levels[i].unwrap_or(colors.paint.heading);
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| f.heading = Some(run.color));
                scale = colors.heading_scale(style.heading);
                run.font.weight = typography::heading_weight(style.heading);
            }
            if style.bold || self.blocks.header(start) {
                run.font.weight = FontWeight::BOLD;
            }
            if style.italic {
                run.font.style = FontStyle::Italic;
            }
            if style.marked {
                run.color = colors.paint.mark_text.unwrap_or(run.color);
            }
            if style.underline || style.preedit {
                run.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                });
            }
            if style.quote {
                run.color = if style.bold {
                    colors.paint.text
                } else {
                    colors.muted
                };
            }
            if let Some(color) = alert {
                run.color = color;
                run.font.weight = FontWeight::BOLD;
            }
            if style.code {
                run.font.family = colors.mono.clone();
                match code {
                    Some(true) => {
                        run.color = panel::Panel::new(colors.inline.dark).label;
                        run.font.weight = FontWeight::SEMIBOLD;
                    }
                    Some(false) => {}
                    None => {
                        run.color = colors.paint.code_text.unwrap_or(run.color);
                    }
                }
                if let Some(c) = style
                    .token
                    .and_then(|kind| colors.syntax.style.syntax.style(kind))
                    .and_then(|s| s.color)
                {
                    run.color = c;
                }
            }
            if style.link {
                run.color = colors.link;
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| f.link = Some(run.color));
                run.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                });
            }
            if style.strike {
                run.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(run.color),
                });
                run.color = run.color.opacity(0.7);
            }
            if let Some(parent) = &span.marker_for {
                run.color = colors.muted;
                if caret < parent.start || caret > parent.end {
                    let mut cut = from - start..to - start;
                    // Reserve one source-indexed space per delimiter for code
                    // and keyboard keycaps, regardless of the tag length.
                    if style.code
                        && from == span.bytes.start
                        && (text.as_bytes()[cut.start] == b'`'
                            || (style.keycap
                                && text.as_bytes()[cut.start] == b'<'
                                && (from == parent.start || to == parent.end)))
                    {
                        padding.push(cut.start);
                        cut.start += 1;
                    }
                    if is_break(&text[from - start..to - start]) {
                        break_stops.push(from - start);
                    }
                    if !cut.is_empty() {
                        hidden.push(cut);
                    }
                }
            }
            #[cfg(test)]
            if span.marker_for.is_none() && (style.quote || style.strike || style.code) {
                FRAME.with_borrow_mut(|f| {
                    f.text_styles
                        .push((from..to, run.font.clone(), run.strikethrough.is_some()))
                });
            }
            if style.script != 0 && span.marker_for.is_none() {
                // Retain the full-size hit area. The baseline-shifted text is
                // painted once, in the same projected fragment as its link.
                run.color = run.color.opacity(0.);
                run.underline = None;
            }
            if style.preedit {
                // The measurement pass has no platform decorations.
                if let Some(underline) =
                    marked.and_then(|runs| runs.iter().find_map(|r| r.underline))
                {
                    run.underline = Some(underline);
                }
                #[cfg(test)]
                if marked.is_some() && run.underline.is_some() {
                    FRAME.with_borrow_mut(|f| f.preedit.push(from..to));
                }
            }
            runs.push(run);
        }
        if offset < end || runs.is_empty() {
            runs.push(base.to_run(end - offset));
        }
        let text = if label {
            text.to_ascii_uppercase().into()
        } else {
            text
        };
        // Keep a blank glyph at each projected line end, just as we do
        // for cell separators. Without it x_for_index falls through to
        // the next column or the full row width after projection.
        let text = if !padding.is_empty() || !break_stops.is_empty() {
            let mut display = text.to_string();
            for i in padding.into_iter().chain(break_stops.iter().copied()) {
                display.replace_range(i..i + 1, " ");
            }
            display.into()
        } else {
            text
        };
        let text = self.entities.display(start, caret, text, &mut hidden);
        let text = self.inline_text(start, caret, colors.inline, text);
        let len = text.len();
        let mut line = w.text_system().shape_line(text, size * scale, &runs, None);
        // Wrapping uses the base font. Keep the end of a large heading in
        // reach even on a narrow column or with a wide fallback font.
        let available = if code.is_some() {
            let action = if self.blocks.code_body(start).is_some() {
                24.
            } else {
                0.
            };
            width - px(panel::INSET * 2. + action + if label { 32. } else { 0. })
        } else {
            width
        };
        let number = colors
            .numbered
            .then(|| self.number_line(start, size * scale, colors.paint.heading, w))
            .flatten();
        let available = available - number.as_ref().map_or(px(0.), |n| n.width);
        // Projected cells wrap independently at the body font size.
        if self.blocks.projection(start).is_none()
            && !self.prose_lines.contains_key(&start)
            && available > px(1.)
        {
            let visible_width = line.width + self.inline_delta(start, caret, colors.inline, &line)
                - hidden.iter().fold(px(0.), |sum, r| {
                    sum + (line.x_for_index(r.end) - line.x_for_index(r.start))
                });
            if visible_width > available {
                let fitted = (size * scale * (available / visible_width)).max(px(1.));
                line = w.text_system().shape_line(line.text, fitted, &runs, None);
            }
        }
        // The cache is shared with other editors. with_len creates a private
        // layout while preserving the source byte length and decoration runs.
        if !hidden.is_empty() {
            line = line.with_len(len);
            let layout = Arc::get_mut(&mut line).expect("private line layout");
            let mut shift = px(0.);
            let mut hiding = None;
            for run in &mut layout.runs {
                run.glyphs.retain_mut(|glyph| {
                    let index = hidden.partition_point(|r| r.end <= glyph.index);
                    if hidden.get(index).is_some_and(|r| r.contains(&glyph.index)) {
                        let left = *hiding.get_or_insert(glyph.position.x);
                        if break_stops.binary_search(&glyph.index).is_ok() {
                            glyph.position.x = left - shift;
                            return true;
                        }
                        return false;
                    }
                    if let Some(x) = hiding.take() {
                        shift += glyph.position.x - x;
                    }
                    glyph.position.x -= shift;
                    true
                });
            }
            layout.width = hiding.unwrap_or(layout.width) - shift;
        }
        let insets = self.arrange_inline(start, caret, colors.inline, &mut line, available);
        self.blocks.arrange(start, colors, &mut line, w);
        if !self.prose_lines.contains_key(&start) {
            self.breaks.arrange(start, caret, &mut line);
        }
        let dx = number.map_or(px(0.), |n| n.width * (line.font_size / (size * scale)));
        shift_line(&mut line, inset + dx + panel_inset);
        // A folded suffix has no display text, but the next source line
        // still starts after all its bytes.
        if source_len != len {
            line = line.with_len(source_len);
        }
        #[cfg(test)]
        if scale > 1. {
            HEADING.set(Some((
                line.font_size,
                line.runs
                    .iter()
                    .flat_map(|r| &r.glyphs)
                    .next()
                    .map(|g| g.index),
            )));
        }
        (line, insets)
    }

    fn project(
        &self,
        range: Range<usize>,
        source: &gpui_component::input::Rope,
        width: Pixels,
        height: Pixels,
        w: &Window,
        style: &RenderStyle,
    ) -> Option<gpui_component::input::LineProjection> {
        let start = range.start;
        if self.details.hidden(start, style.caret) {
            return Some(Default::default());
        }
        if self.index.contents_at(start, style.caret) {
            return Some(self.index.projection(height));
        }
        if let Some(figure) =
            self.figure_projection(start, style.caret, style.inline, width, height)
        {
            return Some(figure);
        }
        // Apply the same boundary before wrapping, reserving image height
        // and calculating the hit regions for a one-line disclosure.
        let mut range = range;
        if let Some(end) = self
            .details
            .summary(start)
            .and_then(|s| s.cutoff(style.caret))
        {
            range.end = range.end.min(start + end);
        }
        let wrapped = self.wrapped_projection(range.clone(), source, width, w, style);
        let mut rows = self
            .image_projection(range, style, width, height, wrapped)
            .or_else(|| self.breaks.projection(start, style.caret))?;
        self.blocks
            .reserve_scrollbar(start, width, height, &mut rows);
        Some(rows)
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static HEADING: std::cell::Cell<Option<(Pixels, Option<usize>)>> = const { std::cell::Cell::new(None) };
}

fn shift_line(line: &mut ShapedLine, dx: Pixels) {
    if dx > px(0.) {
        let layout = blocks::private_layout(line);
        for glyph in layout.runs.iter_mut().flat_map(|r| &mut r.glyphs) {
            glyph.position.x += dx;
        }
        layout.width += dx;
    }
}

fn visual_bounds(
    mut b: Bounds<Pixels>,
    projection: &gpui_component::input::LineProjection,
    row: usize,
    line_height: Pixels,
) -> Bounds<Pixels> {
    b.origin.y += projection.top(row, line_height);
    b.size.height = projection.row_height(row, line_height);
    b
}

// A link or text decoration may span several visual rows in a single cell.
// Intersect before measuring so neither its hit area nor its background can
// extend to the next column.
fn visual_spans(
    range: Range<usize>,
    projection: Option<&gpui_component::input::LineProjection>,
) -> impl Iterator<Item = (usize, Range<usize>)> + '_ {
    let single = projection.is_none().then(|| (0, range.clone()));
    single.into_iter().chain(
        projection
            .into_iter()
            .flat_map(|p| p.0.iter().enumerate())
            .flat_map(move |(row, spans)| {
                let range = range.clone();
                spans.iter().filter_map(move |r| {
                    let part = r.start.max(range.start)..r.end.min(range.end);
                    (!part.is_empty()).then_some((row, part))
                })
            }),
    )
}

#[derive(Clone)]
struct RenderStyle {
    em: Pixels,
    list_metrics: std::cell::OnceCell<list_layout::Metrics>,
    caret: usize,
    paint: markdown_style::Paint,
    numbered: bool,
    inline: inline::InlineLayout,
    syntax: Arc<gpui_component::highlighter::HighlightTheme>,
    mono: SharedString,
    muted: Hsla,
    link: Hsla,
}

impl RenderStyle {
    fn heading_scale(&self, depth: u8) -> f32 {
        match self.paint.scales[usize::from(depth - 1)] {
            0 => typography::heading_scale(depth),
            pct => f32::from(pct.clamp(80, 240)) / 100.,
        }
    }
}

impl Workspace {
    pub(super) fn live_editor(&self, doc: Arc<Document>, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.settings;
        let size = px(p.markdown_size.clamp(12, 24) as f32);
        let numbered = p.markdown_numbered;
        let inline = inline::InlineLayout {
            dark: cx.theme().is_dark(),
            preview: self.tools.controls.image_preview(),
        };
        let split = self.tools.split.is_some();
        let reader = self
            .tools
            .split
            .as_ref()
            .map_or(&self.reader, |s| &s.reader);
        let editing = self.tools.editing && !split;
        let has_toc = doc.index.has_toc();
        let paint = markdown_style::Paint::new(p, cx);
        #[cfg(test)]
        FRAME.replace(Frame {
            paper: paint.paper,
            ..Frame::default()
        });
        let caret = if editing {
            self.reader.read(cx).cursor()
        } else {
            usize::MAX
        };
        if editing {
            doc.details.reveal_caret(caret);
        }
        let colors = RenderStyle {
            em: size,
            list_metrics: Default::default(),
            caret,
            paint,
            numbered,
            inline,
            syntax: cx.theme().highlight_theme.clone(),
            mono: p
                .markdown_mono
                .clone()
                .map(Into::into)
                .unwrap_or_else(|| cx.theme().mono_font_family.clone()),
            muted: paint.quote,
            link: paint.link,
        };
        let dark = colors.inline.dark;
        let detail_panel = (editing && doc.details.active())
            .then(|| details::Editor::new(panel::Panel::editor(dark, paint.code_block), caret));
        let image = doc.editing_image(caret, inline);
        let row = self.reader.read(cx).cursor_position().line as usize;
        let active = doc.figures.iter().find_map(|f| f.active(caret, cx));
        let marker = controls::Marker::for_document(self, &doc, &colors);
        let cell_overlay = marker.clone();
        let observed = marker.clone();
        let target = marker.columns.clone();
        let links = marker.clone();
        let tasks = marker.clone();
        let hover = marker.clone();
        let cell_hits = marker.clone();
        let attachment = marker.clone();
        let selected = self.tools.controls.selection;
        let active_column = if editing && !self.busy && selected.is_none() {
            doc.blocks.active_column(caret)
        } else {
            None
        };
        let handle = (!split).then(|| self.block_handle(cx)).flatten();
        let menu_viewport = self.tools.controls.menu_viewport.clone();
        let copies = self
            .tools
            .controls
            .copies
            .iter()
            .enumerate()
            .filter_map(|(i, &(start, top))| {
                let body = doc.blocks.code_body(start)?.clone();
                Some(
                    div()
                        .absolute()
                        // Align the 12px copy glyph with the code's inner margin.
                        .right(px(panel::INSET + 6.))
                        .top(top)
                        .occlude()
                        .text_color(cx.theme().muted_foreground)
                        .child(panel::copy_button(body, editing.then_some(i))),
                )
            })
            .collect::<Vec<_>>();
        let background = doc.clone();
        let hit = doc.clone();
        let projection = doc.clone();
        let measure = colors.clone();
        let up = doc.clone();
        let up_reader = self.reader.clone();
        let down = doc.clone();
        let down_reader = self.reader.clone();
        let typing = doc.clone();
        let typing_reader = self.reader.clone();
        let deletion = doc.clone();
        let backspace_reader = self.reader.clone();
        let enter = doc.clone();
        let enter_reader = self.reader.clone();
        let wheel = reader.clone();
        let leading = size * typography::leading(p);
        div()
            .size_full()
            .flex()
            .justify_center()
            .p_4()
            .px(px(typography::MARGIN))
            .debug_selector(|| {
                if editing {
                    "markdown-editor".into()
                } else {
                    "markdown".into()
                }
            })
            .bg(paint.paper)
            .text_color(paint.text)
            .relative()
            // Input consumes wheel events when it scrolls. Also allow vertical
            // scrolling over the page margins, including the scrollbar itself.
            .on_scroll_wheel(move |e, _, cx| {
                let dy = e.delta.pixel_delta(leading).y;
                if dy != px(0.) {
                    wheel.update(cx, |input, cx| {
                        let mut pos = input.code_scroll();
                        pos.y -= dy;
                        input.sync_code_scroll(pos, cx);
                    });
                }
            })
            .when(editing, |d| {
                let view = cx.entity_id();
                d.child(
                    canvas(
                        move |area, _, cx| {
                            let old = menu_viewport.replace(area);
                            if old.size.height != area.size.height && old.size.height > px(0.) {
                                // Reflow an open, scrollable menu when the pane shrinks.
                                cx.defer(move |cx| cx.notify(view));
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset(px(8.)),
                )
            })
            .child(
                div()
                    .relative()
                    .debug_selector(|| {
                        if editing {
                            "markdown-live".into()
                        } else {
                            "markdown-column".into()
                        }
                    })
                    .when(editing && self.tools.controls.merged.is_none(), |d| {
                        d.capture_key_down(move |event, w, cx| {
                            typing.pair(&typing_reader, event, w, cx)
                        })
                        .capture_action(cx.listener(|s, _: &gpui_component::input::Copy, w, cx| {
                            if s.copy_active_image(w, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        .capture_action(cx.listener(
                            |s, _: &gpui_component::input::Paste, w, cx| s.paste_in_cell(w, cx),
                        ))
                        .capture_action(move |_: &gpui_component::input::MoveUp, w, cx| {
                            up.blocks.move_cell(&up_reader, false, w, cx);
                        })
                        .capture_action(move |_: &gpui_component::input::MoveDown, w, cx| {
                            down.blocks.move_cell(&down_reader, true, w, cx);
                        })
                        .capture_action(move |_: &gpui_component::input::Backspace, w, cx| {
                            pair::empty_pair(&deletion, &backspace_reader, true, w, cx);
                        })
                        .capture_action(
                            move |action: &gpui_component::input::Enter, w, cx| {
                                if !action.secondary {
                                    pair::empty_pair(&enter, &enter_reader, false, w, cx);
                                }
                            },
                        )
                    })
                    .size_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when_some(typography::column_width(p), |d, width| d.max_w(width))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .overflow_hidden()
                            .id("markdown-body")
                            .when(!editing, |d| {
                                d.on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                                    links.preview_click(s, event, w, cx);
                                }))
                            })
                            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                                if split {
                                    return;
                                }
                                s.column_hover(&hover.columns, e.position, cx);
                                if hover.columns.hover_changed(e.position) {
                                    cx.notify();
                                }
                                if !editing {
                                    return;
                                }
                                let current = hover.hover(e.position).map(|hit| hit.offset());
                                if current.is_some() || s.tools.controls.image_hover != current {
                                    s.tools.controls.image_hover = current;
                                    cx.notify();
                                }
                            }))
                            .capture_any_mouse_down(cx.listener(
                                move |s, e: &MouseDownEvent, w, cx| {
                                    // Other controls may consume this mouse-down before
                                    // the slash picker's outside-click listener runs.
                                    s.dismiss_slash(w, cx);
                                    if editing && e.button == MouseButton::Right {
                                        s.markdown_context(&cell_hits, e, w, cx);
                                        return;
                                    }
                                    if editing
                                        && e.button == MouseButton::Left
                                        && e.modifiers == Modifiers::default()
                                        && let Some(target) = cell_hits.disclosure_at(e.position)
                                    {
                                        s.follow_markdown(&target, w, cx);
                                        w.prevent_default();
                                        cx.stop_propagation();
                                        return;
                                    }
                                    // Tables and contents lists can be taller than the
                                    // viewport. Keep their hitboxes stable until mouse-up.
                                    if !editing
                                        && (has_toc || cell_hits.over_grid(e.position))
                                        && e.button == MouseButton::Left
                                    {
                                        s.hold_live_row(cx);
                                    }
                                    if e.button == MouseButton::Left
                                        && e.click_count == 2
                                        && e.modifiers == Modifiers::default()
                                        && !s.reader.read(cx).has_marked_text()
                                        && !s
                                            .tools
                                            .controls
                                            .cell_input()
                                            .is_some_and(|i| i.read(cx).has_marked_text())
                                        && let Some(bitmap) = cell_hits
                                            .grid
                                            .as_ref()
                                            .and_then(|g| g.preview_at(e.position))
                                    {
                                        s.show_image_preview(bitmap, w, cx);
                                        w.prevent_default();
                                        cx.stop_propagation();
                                        return;
                                    }
                                    if split
                                        || editing && s.merged_press(&cell_hits, e, w, cx)
                                        || s.column_press(&tasks.columns, e, w, cx)
                                        || s.image_press(&tasks, e, w, cx)
                                        || s.select_markdown_text(e, w, cx)
                                        || !editing
                                    {
                                        return;
                                    }
                                    if e.button == MouseButton::Left
                                        && e.modifiers == Modifiers::default()
                                        && let Some(index) = tasks.task_at(e.position)
                                    {
                                        s.toggle_task(index, w, cx);
                                        cx.stop_propagation();
                                    } else {
                                        s.table_press(e, w, cx)
                                    }
                                },
                            ))
                            .when(!split, |d| d.child(self.drag_layer(target, cx)))
                            .child(
                                Input::new(reader)
                                    .h_full()
                                    .appearance(false)
                                    .px_0()
                                    .py_0()
                                    .disabled(self.busy || !editing)
                                    .when_some(p.markdown_font.clone(), |i, font| {
                                        i.font_family(font)
                                    })
                                    .text_size(size)
                                    .line_height(leading)
                                    .line_gaps(
                                        doc.details.gaps(
                                            &doc.gap_counts,
                                            reader.read(cx).text(),
                                            caret,
                                        ),
                                        (size * 0.5).round(),
                                    )
                                    .when_some(image, |input, image| {
                                        let measure = image.clone();
                                        input.line_attachment(
                                            row,
                                            move |width| measure.height(width),
                                            move |area, w, cx| {
                                                image.paint(area, &attachment, w, cx)
                                            },
                                        )
                                    })
                                    .when(
                                        doc.has_tables
                                            || doc.index.has_toc()
                                            || doc.details.active()
                                            || !doc.prose_lines.is_empty()
                                            || !doc.inline.is_empty()
                                            || !doc.figures.is_empty()
                                            || !doc.breaks.is_empty(),
                                        |input| {
                                            input.project_line(
                                                move |range, source, width, line_height, w| {
                                                    projection.project(
                                                        range,
                                                        source,
                                                        width,
                                                        line_height,
                                                        w,
                                                        &measure,
                                                    )
                                                },
                                            )
                                        },
                                    )
                                    .line_hit_test(move |start, offset, visual, x, width| {
                                        hit.figure_hit(start, caret, dark)
                                            .or_else(|| {
                                                let row = hit.prose_lines.get(&start)?;
                                                Some(start + row.hit(visual, offset)?)
                                            })
                                            .or_else(|| {
                                                hit.breaks.hit(start, caret, visual, offset)
                                            })
                                            .unwrap_or_else(|| {
                                                hit.blocks.hit(start, offset, visual, x, width)
                                            })
                                    })
                                    .line_background(
                                        move |start, _, bounds, lines, projection, w, cx| {
                                            let line = &lines[0];
                                            if let Some(panel) = &detail_panel {
                                                panel.paint(
                                                    &background.details,
                                                    start,
                                                    bounds,
                                                    line,
                                                    w,
                                                );
                                            }
                                            let caret_bounds = projection
                                                .filter(|p| p.0.len() > 1)
                                                .map_or(bounds, |p| {
                                                    visual_bounds(
                                                        bounds,
                                                        p,
                                                        p.row(caret.saturating_sub(start)),
                                                        w.line_height(),
                                                    )
                                                });
                                            observed.observe(start, caret, caret_bounds, line);
                                            for (range, url) in background.links[background
                                                .links
                                                .partition_point(|(r, _)| r.end <= start)..]
                                                .iter()
                                                .take_while(|(r, _)| r.start < start + line.len())
                                            {
                                                let from = range.start.saturating_sub(start);
                                                let to = (range.end - start).min(line.len());
                                                for (row, part) in
                                                    visual_spans(from..to, projection)
                                                {
                                                    let b = projection.map_or(bounds, |p| {
                                                        visual_bounds(
                                                            bounds,
                                                            p,
                                                            row,
                                                            w.line_height(),
                                                        )
                                                    });
                                                    observed.web_link(b, &lines[row], part, url);
                                                }
                                            }
                                            #[cfg(test)]
                                            if background.blocks.projection(start).is_some()
                                                && (start..=start + line.len()).contains(&caret)
                                            {
                                                TABLE_TEXT.replace(Some(line.text.clone()));
                                            }
                                            #[cfg(test)]
                                            if (start..=start + line.len()).contains(&caret) {
                                                CARET_ROWS.with_borrow_mut(|rows| {
                                                    rows.push(caret_bounds.top())
                                                });
                                            }
                                            if let Some(summary) = background.details.summary(start)
                                            {
                                                summary.paint(
                                                    bounds,
                                                    lines,
                                                    projection,
                                                    &observed,
                                                    editing,
                                                    if editing { paint.quote } else { paint.link },
                                                    w,
                                                    cx,
                                                );
                                            }
                                            if background.index.contents_at(start, caret) {
                                                background
                                                    .index
                                                    .paint(bounds, &observed, paint.link, w, cx);
                                            } else if !background.paint_figure(
                                                start, caret, bounds, &observed, inline, w, cx,
                                            ) {
                                                #[cfg(test)]
                                                if line.text.starts_with("```") {
                                                    VISIBLE_FENCES
                                                        .with_borrow_mut(|v| v.push(start));
                                                }
                                                if background.blocks.code_body(start).is_some() {
                                                    observed.code(start, bounds);
                                                }
                                                let leading = projection.map_or(px(0.), |p| {
                                                    p.text_top(0, w.line_height())
                                                });
                                                background.blocks.paint(
                                                    start, caret, bounds, leading, line, &observed,
                                                    paint, w, cx,
                                                );
                                                if numbered
                                                    && let Some(n) = background.number_line(
                                                        start,
                                                        line.font_size,
                                                        paint.heading,
                                                        w,
                                                    )
                                                {
                                                    let _ = n.paint(
                                                        bounds.origin + point(px(0.), leading),
                                                        w.line_height(),
                                                        w,
                                                        cx,
                                                    );
                                                }
                                                background.paint_text_backgrounds(
                                                    start, bounds, lines, projection, paint, w, cx,
                                                );
                                                if let Some(sel) = selected {
                                                    background
                                                        .blocks
                                                        .highlight(sel, start, bounds, w, cx);
                                                }
                                                background.paint_inline(
                                                    start, caret, bounds, lines, projection,
                                                    &observed, inline, w, cx,
                                                );
                                            }
                                        },
                                    )
                                    .line_renderer(move |start, _, text, width, marked, w| {
                                        let (line, insets) =
                                            doc.shape(start, text, width, marked, w, &colors);
                                        if let Some(wrap) = doc.prose_lines.get(&start) {
                                            wrap.arrange_prose(line, doc.prose_content(start))
                                        } else {
                                            doc.blocks.arrange_cells(start, width, line, &insets, w)
                                        }
                                    }),
                            )
                            .when(!split, |d| d.child(marker.finish(active_column, cx)))
                            .when(editing, |d| d.children(self.merged_input(cell_overlay, cx))),
                    )
                    .children(active)
                    .children(handle)
                    .children(copies)
                    .when(editing, |d| d.children(self.slash_menu(cx))),
            )
            .when(!split, |d| d.children(self.source_change_marks(cx)))
            .child(markdown_scroll::live_track(reader, cx))
            .into_any_element()
    }

    fn parse_live_async(&mut self, text: SharedString, cx: &mut Context<Self>) {
        // Dropping a task cannot interrupt a synchronous mdast parse. Allow
        // at most one such working set per window, even during rapid typing.
        let gate = self.tools.live_parse_gate.clone();
        let grid = self.tools.controls.cell_layout().cloned();
        self.tools.live_task = Some(cx.spawn(async move |weak, cx| {
            let doc = cx
                .background_executor()
                .spawn(async move {
                    let _guard = gate.lock().await;
                    Document::snapshot(text, grid.as_ref())
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                // The initial pass on long notes uses plain lines. Re-anchor
                // before tables, wrapping and figures change their heights.
                s.hold_live_row(cx);
                s.tools.live_task = None;
                s.restore_block_folds(&doc, cx);
                s.tools.live = Some(Arc::new(doc));
                cx.notify();
            });
        }));
    }

    pub(super) fn invalidate_live(&mut self, text: &SharedString, cx: &mut Context<Self>) {
        self.tools.live_task = None;
        let previous = self.tools.live.take();
        if text.len() >= ASYNC_THRESHOLD
            && let Some(mut pending) = previous.and_then(|doc| doc.pending(text))
        {
            if let Some(editor) = &self.tools.controls.merged {
                editor.pending(&mut pending, text);
            }
            if let Some(split) = &mut self.tools.split {
                split.pending = Some(text.clone());
            }
            self.hold_live_row(cx);
            self.tools.live = Some(Arc::new(pending));
            self.parse_live_async(text.clone(), cx);
        }
    }

    pub(super) fn prepare_live_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Document>> {
        if self.page != Page::Code || (self.rendered.is_none() && self.tools.split.is_none()) {
            // A search result can preview an image over a non-Markdown tab.
            if self.tools.controls.viewer.is_none() {
                self.tools.controls = Default::default();
            }
            return None;
        }
        // Preedit changes byte offsets before InputEvent::Change. Prepare assets
        // on the exact snapshot being painted, leaving the committed one intact.
        let input = self.reader.read(cx);
        let preedit = input
            .marked_text_bytes()
            .filter(|_| self.tools.split.is_none());
        let cached = self.tools.live.is_some() && preedit.is_none();
        let doc = if let Some(bytes) = preedit {
            let mut doc = Document::snapshot(input.value(), None);
            doc.mark_preedit(bytes);
            Arc::new(doc)
        } else if let Some(doc) = &self.tools.live {
            doc.clone()
        } else {
            // A reload or discarded draft replaces the locked input without
            // a Change event. Only the current source can seed a new parse.
            let text = input.value();
            if let Some(split) = &mut self.tools.split {
                split.pending = Some(text.clone());
            }
            let doc = if text.len() < ASYNC_THRESHOLD {
                Arc::new(Document::snapshot(text, self.tools.controls.cell_layout()))
            } else {
                self.parse_live_async(text, cx);
                Arc::default()
            };
            self.tools.live = Some(doc.clone());
            doc
        };
        if !cached && self.tools.live_task.is_none() {
            self.restore_block_folds(&doc, cx);
        }
        let doc = if let Some(split) = &mut self.tools.split {
            split.project(doc, self.tools.live_task.is_some(), window, cx)
        } else {
            doc
        };
        doc.blocks.bind_tables(self);
        self.sync_merged(&doc, window, cx);
        let base = self.markdown_base();
        let mut changed = false;
        for f in &doc.figures {
            changed |= f.prepare(base.as_ref(), window, cx);
        }
        for f in &doc.inline {
            changed |= f.prepare(base.as_ref(), window, cx);
        }
        if changed && cached {
            self.hold_live_row(cx);
        }
        Some(doc)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn alula_embed_html_keeps_offsets_and_nesting() {
        let text =
            "\u{feff}<p><STRONG>甲<i>斜</i></STRONG>尾<br><u>线</u></p>\r\n\r\n`<b>源码</b>`";
        let doc = super::Document::parse(text);
        let at = |needle: &str| {
            doc.spans
                .iter()
                .find(|s| s.bytes.contains(&text.find(needle).unwrap()))
                .unwrap()
        };
        assert!(at("甲").style.bold && at("斜").style.italic && at("斜").style.bold);
        assert!(!at("尾").style.bold);
        assert!(at("<STRONG>").marker_for.is_some());
        let rows = doc.breaks.projection(0, text.len()).unwrap();
        assert_eq!(rows.0.len(), 2);
        assert_eq!(rows.0[1][0].start, text.find("<u>").unwrap());
        assert!(at("<b>").style.code && at("<b>").marker_for.is_none());
        let raw = "茶 &amp; &#x5496;啡 `&lt;`";
        let doc = super::Document::parse(raw);
        let mut hidden = Vec::new();
        let visible = doc.entities.display(0, raw.len(), raw.into(), &mut hidden);
        assert_eq!(visible.len(), raw.len());
        assert_eq!(hidden.len(), 2);
        assert!(visible.contains("咖") && visible.contains("`&lt;`"));
    }

    use super::Document;

    #[test]
    fn alula_fence_preserves_source_token_offsets() {
        let text = "~~~rust\r\n// 中文\r\nconst LIMIT: i32 = 123;\r\nlet x = LIMIT;\r\n~~~\r\n";
        let doc = Document::parse(text);
        for (value, token) in [("123", "number"), ("LIMIT", "constant"), ("x", "variable")] {
            for (start, _) in text.match_indices(value) {
                let expected = start..start + value.len();
                assert!(
                    doc.spans
                        .iter()
                        .any(|span| { span.style.token == Some(token) && span.bytes == expected }),
                    "{value} at {start} should be {token}"
                );
            }
        }
    }

    #[test]
    fn alula_fence_languages() {
        for (lang, body) in [
            ("SQL", "SELECT 'abc', 123 FROM names;"),
            ("bash", "echo \"hi\" # note"),
            ("cpp", "int x = 23; // value"),
            ("JavaScript", "const s = 'hi'; // note"),
            ("py", "print('a') # hi"),
            ("yaml", "thing: true # info"),
        ] {
            let raw = format!("```{lang}\n{body}\n```");
            let doc = Document::parse(&raw);
            let tokens = doc
                .spans
                .iter()
                .filter_map(|s| s.style.token)
                .collect::<std::collections::HashSet<_>>();
            assert!(tokens.len() >= 2, "{lang}: {tokens:?}");
        }
    }

    #[test]
    fn alula_table_breaks_use_parsed_html_and_preserve_literals() {
        let text = "|项目|注释|\r\n|---|---|\r\n|甲<BR />乙<br/>丙|`<br>`|";
        let doc = Document::parse(text);
        let start = text.rfind('\n').unwrap() + 1;
        let layout = doc.blocks.projection(start).unwrap();
        let parts: Vec<_> = layout
            .0
            .iter()
            .map(|line| {
                line.iter()
                    .map(|r| &text[start + r.start..start + r.end])
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(parts, [vec!["甲", "`<br>`"], vec!["乙"], vec!["丙"]]);
        let at = text.find("乙").unwrap();
        assert_eq!(doc.blocks.adjacent_break(at, true), Some(at - 6..at));
        assert_eq!(doc.blocks.vertical_cell(at, true, None), text.find("丙"));
        assert_eq!(doc.blocks.vertical_cell(at, false, None), text.find("甲"));
    }

    #[test]
    fn alula_table_coordinates_stay_in_one_table() {
        let table = "| 名称 | 值 |\r\n| --- | ---: |\r\n| 甲 | a\\|b |";
        let text = format!("\u{feff}{table}\r\n\r\n{table}");
        let doc = Document::parse(&text);
        let header = text.find("值").unwrap();
        let cell = text.find("a\\|b").unwrap();
        assert_eq!(doc.blocks.vertical_cell(header, true, None), Some(cell));
        assert_eq!(doc.blocks.vertical_cell(cell, false, None), Some(header));
        assert_eq!(doc.blocks.vertical_cell(cell, true, None), None);
        let separator = text.find("| ---").unwrap();
        assert_eq!(
            doc.blocks
                .hit(separator, 0, 0, super::px(300.), super::px(400.)),
            header + "值".len()
        );
    }

    #[test]
    fn alula_blank_table_cell_hit() {
        let text = "\u{feff}|项目|结果|\n|---|---|\n|甲| |";
        let doc = Document::parse(text);
        let start = text.rfind('\n').unwrap() + 1;
        let insertion = doc.blocks.hit(
            start,
            text.len() - start,
            0,
            super::px(300.),
            super::px(400.),
        );
        assert!(insertion < text.len() && text[insertion..].trim() == "|");
        assert!(doc.blocks.header(0));
    }

    #[test]
    fn alula_showcase_prose_and_literal_code() {
        let text = super::SHOWCASE;
        let doc = Document::parse(text);
        let span_at = |pos: usize| doc.spans.iter().find(|s| s.bytes.contains(&pos)).unwrap();
        let style = |word: &str| span_at(text.find(word).unwrap()).style;
        for level in 1..=6 {
            let marker = format!("\n{} ", "#".repeat(level));
            let start = text.find(&marker).unwrap() + marker.len();
            assert_eq!(span_at(start).style.heading, level as u8);
        }
        assert!(style("author:").code);
        assert!(style("四处").strike);
        assert!(style("核对*数字").italic && style("核对*数字").bold);
        assert!(style("GitHub Flavored Markdown").link);
        assert!(style("草稿保留").quote);
        assert!(style("**文字**").code && style("这行仍是代码").code);
        assert_eq!(style("这行仍是代码").heading, 0);
        assert!(!doc.blocks.header(text.find("| A | B |").unwrap()));
        assert!(doc.blocks.header(text.find("| 负责人").unwrap()));
        assert_eq!(
            doc.inline.len(),
            2,
            "only the prose emoji and formula should expand"
        );
        for span in &doc.spans {
            assert!(text.get(span.bytes.clone()).is_some(), "{:?}", span.bytes);
        }
        let toml = Document::parse("+++\ntitle = \"校对\"\n+++\n\n正文");
        assert!(toml.spans.first().unwrap().style.code);
        assert!(!toml.spans.last().unwrap().style.code);
    }

    #[test]
    fn alula_nested_markup_keeps_source_offsets() {
        let input = "\u{feff}# 中 **粗 *斜***\r\n\r\n> [链接](https://example.org) ~~旧~~ `**原文**`\n\n```md\n**示例**\n```\n";
        let doc = Document::parse(input);
        let at = |word: &str| {
            let pos = input.find(word).unwrap();
            doc.spans.iter().find(|s| s.bytes.contains(&pos)).unwrap()
        };
        assert_eq!(at("中").style.heading, 1);
        assert!(at("斜").style.bold && at("斜").style.italic);
        assert!(at("链接").style.link && at("链接").style.quote);
        assert!(at("https").marker_for.is_some());
        assert!(at("旧").style.strike);
        for key in ["**原文", "**示例"] {
            assert!(at(key).style.code && at(key).marker_for.is_none());
        }
        assert!(
            doc.spans
                .windows(2)
                .all(|pair| pair[0].bytes.end <= pair[1].bytes.start)
        );
    }
}

#[cfg(test)]
#[derive(Debug, Default)]
pub(super) struct PaintedBlocks {
    pub(super) selected_cells: usize,
    pub aligned_cell: bool,
    pub centered_header: bool,
    pub code: bool,
    pub quote: bool,
    pub bullet: bool,
    pub rule: bool,
}

#[cfg(test)]
thread_local! { pub(super) static BLOCKS: std::cell::RefCell<PaintedBlocks> = Default::default(); }

#[cfg(test)]
thread_local! {
    pub(super) static VISIBLE_FENCES: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(super) static CODE_PANEL:std::cell::RefCell<Vec<PaintQuad>>=const{std::cell::RefCell::new(Vec::new())};
}
#[cfg(test)]
pub(super) fn assert_code_panel() {
    CODE_PANEL.with(|panels| {
        let panels = panels.take();
        let rows = &panels[panels.len() - 3..];
        assert!(rows[0].corner_radii.top_left >= px(8.));
        assert_eq!(rows[0].corner_radii.bottom_left, px(0.));
        assert_eq!(rows[1].border_widths.top, px(0.));
        assert_eq!(rows[1].border_widths.left, rows[1].border_widths.right);
        assert_eq!(rows[0].background, rows[1].background);
        assert_eq!(rows[1].background, rows[2].background);
        assert!(rows[2].corner_radii.bottom_right >= px(8.));
        assert!(rows[2].bounds.size.height < rows[1].bounds.size.height);
    });
}

#[cfg(test)]
thread_local! { pub(super) static CARET_ROWS: std::cell::RefCell<Vec<Pixels>> = const { std::cell::RefCell::new(Vec::new()) }; }

#[cfg(test)]
mod rich_text_tests {
    use super::Document;
    #[test]
    fn markdown_batch_escapes() {
        let raw = "\\*星号\\* \\#标题 \\a \\\\ `\\*`\\\r\n第二行";

        let doc = Document::parse(raw);
        let mut visible = raw.to_string();
        for span in doc.spans.iter().rev().filter(|s| s.marker_for.is_some()) {
            visible.replace_range(span.bytes.clone(), "");
        }
        assert_eq!(visible, "*星号* #标题 \\a \\ \\*\r\n第二行");
    }
}

// Keep workload and measurements identical between revisions. Run in a
// separate test process to avoid attributing other windows' caches to it.
#[cfg(target_os = "macos")]
#[cfg(test)]
mod perf_sample {
    use super::Document;
    #[test]
    fn markdown_long_document_sample() {
        if std::env::var_os("ALULA_MARKDOWN_BENCH").is_none() {
            return;
        }
        let sample = |stage| crate::ui::virtual_tests::memory_sample(stage, std::process::id());
        let text=(0..1600).map(|i|format!("## 章节 {i}\n\n1. 选项 **甲** 和 `代码`\n   - 说明 {i}\n2. 选项 [链接](#章节-{i})\n\n中文与英文 sample ==标记== &amp; X<sup>2</sup> \\*文字\\*。\n\n")).collect::<String>();
        sample("before");
        let mut times = Vec::new();
        for i in 0..6 {
            let t = std::time::Instant::now();
            let doc = Document::parse(std::hint::black_box(&text));
            times.push(t.elapsed().as_millis());
            assert_eq!(doc.headings.len(), 1600);
            assert_eq!(doc.ordered_lists.len(), 1600);
            if i == 0 {
                sample("first");
            }
            if i == 5 {
                sample("last");
            }
        }
        eprintln!("bytes={} times_ms={times:?}", text.len());
        sample("released");
    }
}

#[cfg(test)]
mod extension_tests {
    use super::Document;
    #[test]
    fn markdown_extra_definition() {
        let raw = "术语\n: 第一条释义\n: 第二条释义\n\n`==未高亮==`";
        let doc = Document::parse(raw);
        assert!(
            doc.spans
                .iter()
                .any(|s| s.style.bold && &raw[s.bytes.clone()] == "术语")
        );
        assert!(!doc.spans.iter().any(|s| s.style.marked));
    }
}
