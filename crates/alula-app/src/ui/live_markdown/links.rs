//! Source-indexed links. Only explicit HTTP(S) addresses leave the reader.
//! Project links go through the same verified file loader as ordinary jumps.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::{RopeExt, input::LineProjection};
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone)]
pub(super) enum Destination {
    Address(Arc<str>),
    Wiki(Arc<str>),
    Offset(usize),
    Disclosure(usize),
}

#[derive(Default)]
pub(super) struct Index {
    anchors: Anchors,
    notes: HashMap<String, Note>,
    toc: Vec<usize>,
    chapters: Vec<Chapter>,
}

#[derive(Default)]
struct Note {
    definition: Option<usize>,
    reference: Option<usize>,
}

struct Chapter {
    label: SharedString,
    depth: u8,
    offset: usize,
}

// Keep the next suffix with its base. A thousand equal headings do not
// require rescanning all previous duplicates for each new title.
#[derive(Default)]
pub(in crate::ui) struct Anchors(HashMap<String, (usize, usize)>);

fn slug(title: &str) -> String {
    let mut result = String::new();
    for c in title.trim().chars() {
        if c.is_whitespace() {
            result.push('-');
        } else if c.is_alphanumeric() || matches!(c, '-' | '_') {
            result.extend(c.to_lowercase());
        }
    }
    result
}

impl Anchors {
    pub(in crate::ui) fn insert(&mut self, title: &str, offset: usize) -> String {
        let name = slug(title);
        if name.is_empty() {
            return name;
        }
        let key = if let Some((_, number)) = self.0.get(&name) {
            let mut suffix = *number;
            loop {
                suffix += 1;
                let alias = format!("{name}-{suffix}");
                if !self.0.contains_key(&alias) {
                    self.0.get_mut(&name).unwrap().1 = suffix;
                    break alias;
                }
            }
        } else {
            name
        };
        self.0.insert(key.clone(), (offset, 0));
        key
    }

    fn resolve(&self, fragment: &str) -> anyhow::Result<usize> {
        if fragment.is_empty() {
            return Ok(0);
        }
        self.0
            .get(&slug(fragment))
            .map(|(offset, _)| *offset)
            .ok_or_else(|| {
                anyhow::anyhow!(tf!(
                    "未找到标题「{fragment}」",
                    "Heading “{fragment}” not found"
                ))
            })
    }
}

// Cross-file anchors are resolved on the loader's exact snapshot. This walk
// doesn't construct styles, image slots, code highlights or a second editor.
pub(in crate::ui) fn anchor(text: &str, fragment: &str) -> anyhow::Result<usize> {
    if fragment.is_empty() {
        return Ok(0);
    }
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let root = markdown::to_mdast(body, &options()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut index = Index::default();
    index.walk(&root, text.len() - body.len(), true);
    index.anchors.resolve(fragment)
}

pub(in crate::ui) use alula_code::chapter_label;

pub(in crate::ui) fn toc_directive(node: &Node, body: &str) -> bool {
    matches!(node, Node::Paragraph(_))
        && node.position().is_some_and(|p| {
            body[p.start.offset..p.end.offset]
                .trim()
                .eq_ignore_ascii_case("[toc]")
        })
}

impl Index {
    pub(super) fn collect(root: &Node, body: &str, prefix: usize) -> Self {
        let mut index = Self::default();
        // After merging a table, the last Markdown link may have become an HTML anchor.
        let html_links = body.contains('#')
            && body.contains('<')
            && body
                .as_bytes()
                .windows(4)
                .any(|w| w.eq_ignore_ascii_case(b"href"));
        if !body.contains('[') && !html_links {
            return index;
        }
        for node in root.children().into_iter().flatten() {
            if toc_directive(node, body)
                && let Some(p) = node.position()
            {
                // A BOM belongs to the first projected row too.
                let start = body[..p.start.offset]
                    .rfind('\n')
                    .map_or(0, |i| prefix + i + 1);
                index.toc.push(start);
            }
        }
        let anchors = body.contains('#')
            && (html_links || body.contains("](") || body.contains("]:") || body.contains("[["));
        if anchors || body.contains("[^") || !index.toc.is_empty() {
            index.walk(root, prefix, anchors);
        }
        if index.chapters.is_empty() {
            index.toc.clear();
        } else {
            // Bound the number of virtual rows even for a repeated directive.
            index.toc.truncate((16_384 / index.chapters.len()).max(1));
        }
        index
    }

    fn walk(&mut self, node: &Node, prefix: usize, anchors: bool) {
        match node {
            Node::Heading(h) if anchors || !self.toc.is_empty() => {
                if let Some((offset, label)) = navigation::markdown_heading(node) {
                    let offset = prefix + offset;
                    if anchors {
                        self.anchors.insert(&label, offset);
                    }
                    if !self.toc.is_empty() {
                        self.chapters.push(Chapter {
                            label: chapter_label(node, label).into(),
                            depth: h.depth,
                            offset,
                        });
                    }
                }
            }
            Node::FootnoteDefinition(n) => {
                if let Some(p) = node.position() {
                    self.notes
                        .entry(n.identifier.clone())
                        .or_default()
                        .definition
                        .get_or_insert(prefix + p.start.offset);
                }
            }
            Node::FootnoteReference(n) => {
                if let Some(p) = node.position() {
                    self.notes
                        .entry(n.identifier.clone())
                        .or_default()
                        .reference
                        .get_or_insert(prefix + p.start.offset);
                }
            }
            _ => {}
        }
        for child in node.children().into_iter().flatten() {
            self.walk(child, prefix, anchors);
        }
    }

    pub(super) fn has_toc(&self) -> bool {
        !self.toc.is_empty()
    }

    pub(super) fn contents_at(&self, start: usize, caret: usize) -> bool {
        caret == usize::MAX && self.toc.binary_search(&start).is_ok()
    }

    pub(super) fn projection(&self, height: Pixels) -> LineProjection {
        let mut projection = LineProjection::new(vec![Vec::new()].into());
        projection.reserve(0, self.chapters.len() * height, height);
        projection
    }

    pub(super) fn paint(
        &self,
        area: Bounds<Pixels>,
        marker: &controls::Marker,
        color: Hsla,
        w: &mut Window,
        cx: &mut App,
    ) {
        let height = w.line_height();
        let bounds = w.content_mask().bounds;
        let top = ((bounds.top() - area.top()) / height).floor().max(0.) as usize;
        let end = ((bounds.bottom() - area.top()) / height).ceil() as usize;
        let base = w.text_style();
        let em = base.font_size.to_pixels(w.rem_size());
        for (i, chapter) in self.chapters.iter().enumerate().take(end).skip(top) {
            let x = area.left() + usize::from(chapter.depth - 1) * em;
            let y = area.top() + i * height;
            let mut run = base.to_run(chapter.label.len());
            run.color = color;
            let line = w
                .text_system()
                .shape_line(chapter.label.clone(), em, &[run], None);
            let origin = point(x, y);
            let _ = line.paint(origin, height, w, cx);
            let width = line.width.min(area.right() - x);
            if width > px(0.) {
                let hit = Bounds::new(origin, size(width, height));
                marker.insert_link(hit, Destination::Offset(chapter.offset));
                #[cfg(test)]
                FRAME.with_borrow_mut(|f| f.toc.push((chapter.label.to_string(), hit)));
            }
        }
    }
}

impl Document {
    pub(super) fn add_link(&mut self, node: &Node, url: Arc<str>) {
        let Some(children) = node.children() else {
            return;
        };
        if !url.is_empty()
            && url.len() <= 8192
            && let Some(first) = children.first().and_then(Node::position)
            && let Some(last) = children.last().and_then(Node::position)
        {
            self.links.push((
                first.start.offset + self.prefix..last.end.offset + self.prefix,
                Destination::Address(url),
            ));
        }
    }

    // Hide the caret syntax, leaving a clickable [label] and editable
    // punctuation. Definitions link back to the first citation.
    pub(super) fn footnote(
        &mut self,
        node: &Node,
        bytes: &Range<usize>,
        text: &str,
        style: Style,
    ) -> Option<usize> {
        let target = match node {
            Node::FootnoteReference(n) => self.index.notes.get(&n.identifier)?.definition?,
            Node::FootnoteDefinition(n) => self.index.notes.get(&n.identifier)?.reference?,
            _ => return None,
        };
        let start = bytes.start;
        let end = match node {
            Node::FootnoteDefinition(_) => start + text[bytes.clone()].find("]:")? + 1,
            _ => bytes.end,
        };
        if end < start + 4 || !text[start..end].starts_with("[^") {
            return None;
        }
        self.links.push((
            self.prefix + start..self.prefix + end,
            Destination::Offset(target),
        ));
        let mut style = self.tag_style(style);
        style.link = true;
        style.script = i8::from(matches!(node, Node::FootnoteReference(_)));
        for range in [start..start + 1, start + 1..start + 2, start + 2..end] {
            self.spans.push(Span {
                marker_for: (range.start == start + 1).then_some(start..end),
                bytes: range,
                style,
            });
        }
        Some(end)
    }

    pub(super) fn wiki(&mut self, range: Range<usize>, text: &str, style: Style) -> bool {
        static WIKI: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\[\[([^\[\]\r\n|]+)(?:\|([^\[\]\r\n|]+))?\]\]").unwrap()
        });
        let raw = &text[range.clone()];
        if style.link || style.code || !raw.contains("[[") {
            return false;
        }
        let mut at = range.start;
        let style = self.tag_style(style);
        for captures in WIKI.captures_iter(raw) {
            let pair = captures.get(0).unwrap();
            let start = range.start + pair.start();
            let end = range.start + pair.end();
            let url = captures[1].trim();
            if text[..start].ends_with(['\\', '!']) || url.is_empty() || url.len() > 8192 {
                continue;
            }
            let label = captures.get(2).unwrap_or_else(|| captures.get(1).unwrap());
            let visible = range.start + label.start()..range.start + label.end();
            self.links.push((
                self.prefix + visible.start..self.prefix + visible.end,
                Destination::Wiki(url.into()),
            ));
            if at < start {
                self.text_runs(text, at..start, style);
            }
            self.entities
                .collect(self.prefix + visible.start, &text[visible.clone()]);
            for part in [start..visible.start, visible.clone(), visible.end..end] {
                if part == visible {
                    self.text_runs(
                        text,
                        part,
                        Style {
                            link: true,
                            ..style
                        },
                    );
                } else {
                    self.spans.push(Span {
                        marker_for: Some(start..end),
                        bytes: part,
                        style,
                    });
                }
            }
            at = end;
        }
        if at == range.start {
            return false;
        }
        if at < range.end {
            self.text_runs(text, at..range.end, style);
        }
        true
    }
}

impl Workspace {
    pub(super) fn follow_markdown(
        &mut self,
        destination: &Destination,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let split = self.tools.split.is_some();
        if self.page != Page::Code
            || (!split && self.rendered.is_none())
            || self.tools.saving
            || self.reader.read(cx).has_marked_text()
            || self
                .tools
                .split
                .as_ref()
                .is_some_and(|s| s.pending.is_some())
        {
            return;
        }
        let Some(current) = self.selected.clone() else {
            return;
        };
        let position = match destination {
            Destination::Disclosure(id) => {
                self.hold_live_row(cx);
                if let Some(doc) = &self.tools.live {
                    if self.tools.editing
                        && !split
                        && let Some(offset) = doc
                            .details
                            .collapse_target(*id, self.reader.read(cx).cursor())
                    {
                        self.reader.update(cx, |r, cx| {
                            r.set_cursor_position(reading::cursor(&r.value(), offset), w, cx);
                        });
                    }
                    doc.details.toggle(*id);
                    self.tools.block_folds.remember(
                        doc,
                        *id,
                        self.session.key().generation,
                        self.reader.read(cx).text(),
                    );
                }
                cx.notify();
                return;
            }
            Destination::Offset(byte) => Ok(*byte),
            Destination::Address(url)
                if url.starts_with("https://") || url.starts_with("http://") =>
            {
                cx.open_url(url);
                return;
            }
            Destination::Wiki(url) | Destination::Address(url) => {
                let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
                let Ok(fragment) = percent_encoding::percent_decode_str(fragment).decode_utf8()
                else {
                    self.status = tr("标题编码无效").into();
                    cx.notify();
                    return;
                };
                let mut target = current.clone();
                if !path.is_empty() {
                    let Some(mut path) = (!current.is_absolute())
                        .then(|| embeds::relative_path(&current, path))
                        .flatten()
                        .filter(|p| !p.as_os_str().is_empty())
                    else {
                        self.status = tr("仅能跳转到当前项目内的相对路径").into();
                        cx.notify();
                        return;
                    };
                    if matches!(destination, Destination::Wiki(_)) && path.extension().is_none() {
                        path.set_extension("md");
                    }
                    target = path;
                }
                if target != current {
                    if self.tools.editing && !split {
                        self.warn_switch(tr("切换文件"), cx);
                        return;
                    }
                    if !fragment.is_empty() && !media::markdown(&target) {
                        self.status = tr("标题定位仅适用于 Markdown 文件").into();
                        cx.notify();
                        return;
                    }
                    self.open_markdown_link(target, fragment.into_owned(), cx);
                    return;
                }
                let Some(doc) = self.tools.live.as_ref() else {
                    return;
                };
                doc.index.anchors.resolve(&fragment)
            }
        };
        match position {
            Ok(offset) => {
                if let Some(doc) = &self.tools.live {
                    doc.details.reveal(offset);
                }
                if !self.tools.modified {
                    self.remember_position(cx);
                    self.reading.tabs.open(&current, TabOpen::Keep);
                    self.session.jump_with_view(current, Some(offset), true);
                }
                if split {
                    self.split_position(offset, w, cx);
                } else if self.tools.editing {
                    // Anchor offsets come from the unsaved buffer, not the last disk snapshot.
                    let pos = self.reader.read(cx).text().offset_to_position(offset);
                    self.tools.controls.merged = None;
                    self.reveal_reader_position(pos, w, cx);
                } else {
                    self.reveal_source_position(offset, w, cx);
                }
            }
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod toc_tests {
    use super::Document;

    #[test]
    fn markdown_inline_toc_shortcodes_respect_code_and_heading_anchors() {
        let source = "# 计划 **:sparkles:** `:smile:` :not_a_name:\n\n[TOC]\n\n[标题](#计划-sparkles-smile-not_a_name)";
        let doc = Document::parse(source);
        assert_eq!(
            doc.index.chapters[0].label.as_str(),
            "计划 ✨ :smile: :not_a_name:"
        );
        assert_eq!(
            doc.index
                .anchors
                .resolve("计划-sparkles-smile-not_a_name")
                .unwrap(),
            source.find("计划").unwrap()
        );
    }
}
