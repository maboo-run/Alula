//! Preserve the inline semantics of every cell, including those outside the
//! selection. Only generate tags understood by the editable table layout.
use super::*;
use crate::ui::live_markdown::{charts::escape, embeds, links::Destination};
use markdown::mdast::{Definition, Table};
use std::collections::HashMap;

// A standalone table parse loses reference links. The live parser already
// recognized them: only those tables need the surrounding document and its
// definitions. Ordinary links and images end with ')' and take the fast path.
pub(super) fn source<'a>(doc: &Document, text: &'a str, grid: Grid) -> (&'a str, usize) {
    let raw = &text[grid.start..grid.end];
    if raw.contains('[') {
        let first = doc.spans.partition_point(|s| s.bytes.end <= grid.start);
        let references = doc.spans[first..]
            .iter()
            .take_while(|s| s.bytes.start < grid.end)
            .any(|s| {
                let src = &text[s.bytes.clone()];
                src.ends_with(']')
                    && (src.starts_with("![") || (s.style.link && s.marker_for.is_some()))
            });
        if references && text.contains("]:") {
            return (&text[doc.prefix..], doc.prefix);
        }
    }
    (raw, grid.start)
}

pub(super) struct Content<'a> {
    source: &'a str,
    offset: usize,
    doc: &'a Document,
    defs: HashMap<&'a str, &'a Definition>,
}

impl<'a> Content<'a> {
    pub(super) fn parse(
        root: &'a Node,
        source: &'a str,
        offset: usize,
        doc: &'a Document,
        grid: Grid,
    ) -> Result<(&'a Table, Self), &'static str> {
        let mut content = Self {
            source,
            offset,
            doc,
            defs: HashMap::new(),
        };
        // In a standalone parse, leading list indentation belongs to the
        // first row instead of its outer container.
        if source.len() == grid.end - grid.start {
            let [Node::Table(table)] = root.children().ok_or(tr(INVALID))?.as_slice() else {
                return Err(tr(INVALID));
            };
            return Ok((table, content));
        }
        let mut table = None;
        content.collect(root, grid.header_start, &mut table);
        Ok((table.ok_or(tr(INVALID))?, content))
    }

    fn collect(&mut self, node: &'a Node, start: usize, selected: &mut Option<&'a Table>) {
        match node {
            Node::Definition(def) => {
                self.defs.entry(&def.identifier).or_insert(def);
            }
            Node::Table(table) => {
                if node
                    .position()
                    .is_some_and(|p| p.start.offset + self.offset == start)
                {
                    *selected = Some(table);
                }
            }
            _ => {
                for child in node.children().into_iter().flatten() {
                    self.collect(child, start, selected);
                }
            }
        }
    }

    fn resource<'b>(
        &'b self,
        node: &'b Node,
    ) -> Option<(&'b str, Option<&'b str>, Option<&'b str>)> {
        let (id, alt) = match node {
            Node::Link(l) => return Some((&l.url, l.title.as_deref(), None)),
            Node::Image(i) => return Some((&i.url, i.title.as_deref(), Some(&i.alt))),
            Node::ImageReference(i) => (&i.identifier, Some(i.alt.as_str())),
            Node::LinkReference(l) => (&l.identifier, None),
            _ => return None,
        };
        let def = self.defs.get(id.as_str())?;
        Some((&def.url, def.title.as_deref(), alt))
    }

    pub(super) fn append_cell(
        &self,
        out: &mut String,
        cell: &Node,
        separate: bool,
    ) -> Result<(), &'static str> {
        let (_, children) = aligned_contents(cell.children().ok_or(tr(INVALID))?);
        if children.is_empty() {
            return Ok(());
        }
        if separate {
            out.push_str("<br>");
        }
        self.children(out, children)
    }

    fn append(&self, out: &mut String, node: &Node) -> Result<(), &'static str> {
        // Many short references may point to the same long title or URL.
        if out.len() > html_table::MAX_BYTES {
            return Err(tr(LIMIT));
        }
        let tag = match node {
            Node::Strong(_) => "strong",
            Node::Emphasis(_) => "em",
            Node::Delete(_) => "del",
            Node::InlineCode(code) => {
                write!(out, "<code>{}</code>", escape(&code.value)).unwrap();
                return Ok(());
            }
            Node::Text(text) => {
                let p = node.position().ok_or(tr(INVALID))?;
                self.text(out, p.start.offset..p.end.offset, &text.value);
                return Ok(());
            }
            _ => {
                if let Some((url, title, alt)) = self.resource(node) {
                    if out.len() + url.len() + title.map_or(0, str::len) > html_table::MAX_BYTES {
                        return Err(tr(LIMIT));
                    }
                    if html_table::safe_url(url, alt.is_some()) {
                        if let Some(alt) = alt {
                            image(out, url, alt, title, Default::default(), None);
                        } else {
                            anchor(out, url, title);
                            self.children(out, node.children().ok_or(tr(INVALID))?)?;
                            out.push_str("</a>");
                        }
                        return Ok(());
                    }
                }
                let p = node.position().ok_or(tr(INVALID))?;
                out.push_str(&escape(&self.source[p.start.offset..p.end.offset]));
                return Ok(());
            }
        };
        write!(out, "<{tag}>").unwrap();
        self.children(out, node.children().ok_or(tr(INVALID))?)?;
        write!(out, "</{tag}>").unwrap();
        Ok(())
    }

    fn children(&self, out: &mut String, children: &[Node]) -> Result<(), &'static str> {
        if out.len() > html_table::MAX_BYTES {
            return Err(tr(LIMIT));
        }
        let tags = html_tags(children, self.source);
        for (i, child) in children.iter().enumerate() {
            if let Some(tag) = tags.get(&i) {
                out.push_str(tag);
            } else {
                self.append(out, child)?;
            }
        }
        Ok(())
    }

    // Use the same marker ranges as the live editor. For instance an
    // escaped "==" or a "==" in a code example must remain literal.
    fn text(&self, out: &mut String, range: Range<usize>, value: &str) {
        let raw = &self.source[range.clone()];
        if !raw.contains("==") && !raw.contains("[[") {
            literal(out, value);
            return;
        }
        let start = range.start + self.offset;
        let mut at = 0;
        let first = self.doc.spans.partition_point(|s| s.bytes.end <= start);
        for span in self.doc.spans[first..]
            .iter()
            .take_while(|s| s.bytes.end <= start + raw.len())
        {
            let Some(pair) = &span.marker_for else {
                continue;
            };
            if pair.start < start || pair.end > start + raw.len() || span.bytes.start < start {
                continue;
            }
            let opening = pair.start == span.bytes.start;
            let marker = &raw[span.bytes.start - start..span.bytes.end - start];
            let tag = if marker == "==" {
                if opening { "<mark>" } else { "</mark>" }
            } else if marker.starts_with("[[") || marker == "]]" {
                let i = self
                    .doc
                    .links
                    .partition_point(|(r, _)| r.start < pair.start);
                let Some((label, Destination::Wiki(path))) = self.doc.links.get(i) else {
                    continue;
                };
                // Wiki jumps are project-local. They only infer ".md"
                // for a target with no extension.
                let file = path.split('#').next().unwrap_or_default();
                if label.end >= pair.end || file.contains(':') || !html_table::safe_url(path, false)
                {
                    continue;
                }
                if opening {
                    source_text(out, &raw[at..span.bytes.start - start]);
                    if !file.is_empty() && std::path::Path::new(file).extension().is_none() {
                        anchor(out, &format!("{file}.md{}", &path[file.len()..]), None);
                    } else {
                        anchor(out, path, None);
                    }
                    at = span.bytes.end - start;
                    continue;
                }
                "</a>"
            } else {
                continue;
            };
            source_text(out, &raw[at..span.bytes.start - start]);
            out.push_str(tag);
            at = span.bytes.end - start;
        }
        if at == 0 {
            literal(out, value);
        } else {
            source_text(out, &raw[at..]);
        }
    }
}

fn literal(out: &mut String, value: &str) {
    // Distinguish an escaped example from legacy tables that stored active
    // Markdown links and images as plain text.
    let text = escape(value);
    if text.contains("](") || text.contains("][") {
        out.push_str(&text.replace("](", "&#93;(").replace("][", "&#93;["));
    } else {
        out.push_str(&text);
    }
}

fn source_text(out: &mut String, value: &str) {
    let mut at = 0;
    let mut decoded = String::with_capacity(value.len());
    let mut chars = value.bytes().enumerate().peekable();
    while let Some((index, ch)) = chars.next() {
        if ch == b'\\' && chars.next_if(|(_, c)| c.is_ascii_punctuation()).is_some() {
            decoded.push_str(&embeds::attribute(&value[at..index]));
            decoded.push_str(&value[index + 1..index + 2]);
            at = index + 2;
        }
    }
    decoded.push_str(&embeds::attribute(&value[at..]));
    literal(out, &decoded);
}

fn attr(out: &mut String, key: &str, value: &str) {
    let value = escape(value)
        .replace('"', "&quot;")
        .replace(['\r', '\n'], " ");
    write!(out, " {key}=\"{value}\"").unwrap();
}

fn anchor(out: &mut String, url: &str, title: Option<&str>) {
    out.push_str("<a");
    attr(out, "href", url);
    if let Some(title) = title {
        attr(out, "title", title);
    }
    out.push('>');
}

fn image(
    out: &mut String,
    url: &str,
    alt: &str,
    title: Option<&str>,
    dimensions: embeds::Dimensions,
    align: Option<embeds::ImageAlign>,
) {
    out.push_str("<img");
    attr(out, "src", url);
    attr(out, "alt", alt);
    if let Some(title) = title {
        attr(out, "title", title);
    }
    if let Some(width) = dimensions.width {
        write!(out, " width=\"{width}\"").unwrap();
    }
    if let Some(height) = dimensions.height {
        write!(out, " height=\"{height}\"").unwrap();
    }
    if let Some(align) = align {
        attr(out, "align", align.name());
    }
    out.push_str(" />");
}

// mdast represents the two halves of an HTML element as separate siblings.
// Keep only paired, properly nested tags in this run. Unpaired or blocked
// markup falls back to escaped text without breaking the surrounding grid.
fn html_tags(children: &[Node], source: &str) -> HashMap<usize, String> {
    let mut tags = HashMap::new();
    let mut stack = Vec::new();
    for (i, node) in children.iter().enumerate() {
        let Node::Html(html) = node else { continue };
        let raw = html.value.as_str();
        let mut parts = embeds::pieces(node, source, &Default::default());
        if parts.len() != 1 {
            continue;
        }
        let (name, close) = match parts.pop().unwrap().part {
            embeds::Part::Image(pic) if html_table::safe_url(&pic.url, true) => {
                image(
                    tags.entry(i).or_default(),
                    &pic.url,
                    &pic.alt,
                    pic.title.as_deref(),
                    pic.dimensions,
                    pic.alignment,
                );
                continue;
            }
            embeds::Part::Tag(name, false) if name == "br" => {
                tags.insert(i, "<br>".into());
                continue;
            }
            embeds::Part::Tag(name, close)
                if matches!(
                    name.as_str(),
                    "b" | "i" | "s" | "u" | "sub" | "sup" | "mark" | "code"
                ) =>
            {
                (name, close)
            }
            embeds::Part::Omit => {
                let close = raw.starts_with("</");
                let name = raw
                    .trim_start_matches(['<', '/'])
                    .split([' ', '\t', '>', '/'])
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !matches!(name.as_str(), "a" | "span" | "small") {
                    continue;
                }
                (name, close)
            }
            _ => continue,
        };
        if close {
            if let Some((_, open, _)) = stack.last()
                && open == &name
            {
                let (index, _, tag) = stack.pop().unwrap();
                tags.insert(index, tag);
                tags.insert(i, format!("</{name}>"));
            }
        } else if !raw.ends_with("/>") && stack.len() < 64 {
            let tag = if name == "a" {
                let mut url = None;
                let mut title = None;
                for captures in embeds::IMAGE_ATTR.captures_iter(raw) {
                    let Some(value) = captures.iter().skip(2).flatten().next() else {
                        continue;
                    };
                    match captures[1].to_ascii_lowercase().as_str() {
                        "href" => url = Some(embeds::attribute(value.as_str())),
                        "title" => title = Some(embeds::attribute(value.as_str())),
                        _ => {}
                    }
                }
                let Some(url) = url.filter(|u| html_table::safe_url(u, false)) else {
                    continue;
                };
                let mut tag = String::new();
                anchor(&mut tag, &url, title.as_deref());
                tag
            } else {
                format!("<{name}>")
            };
            stack.push((i, name, tag));
        }
    }
    tags
}
