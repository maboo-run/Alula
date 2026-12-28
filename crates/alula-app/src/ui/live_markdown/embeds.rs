//! The reader and editable projection consume the same source ranges. Only
//! opaque indices go into TextView. Never give its URL loader project input.
use super::*;
use alula_platform::i18n::tr;
use base64::Engine;
use regex::Regex;
use std::{collections::HashMap, path::Component, sync::LazyLock};

#[derive(Clone, Hash, PartialEq, Eq)]
pub(in crate::ui) struct Base {
    pub source: navigation::SourceId,
    pub generation: u64,
    pub remote: bool,
}
pub(in crate::ui) type Definitions = HashMap<String, Arc<str>>;

pub(in crate::ui) fn definitions(root: &Node) -> Definitions {
    fn walk(n: &Node, out: &mut Definitions) {
        if let Node::Definition(d) = n {
            out.entry(d.identifier.clone())
                .or_insert_with(|| d.url.as_str().into());
        }
        for child in n.children().into_iter().flatten() {
            walk(child, out);
        }
    }
    let mut out = Definitions::new();
    walk(root, &mut out);
    out
}

#[derive(Clone, Copy, Debug, Default, Hash, Eq, PartialEq)]
pub(super) struct Dimensions {
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
}
impl Dimensions {
    pub(super) fn fit(self, image: &RenderImage, max_height: f32) -> Size<Pixels> {
        let s = image.size(0);
        let aspect = s.width.0 as f32 / s.height.0 as f32;
        let preferred = match (self.width, self.height) {
            (Some(w), Some(h)) => (w as f32 / aspect).min(h as f32),
            (Some(w), _) => w as f32 / aspect,
            (_, Some(h)) => h as f32,
            _ => s.height.0 as f32,
        };
        let height = preferred.min(max_height).min(1280. / aspect);
        size(px(height * aspect), px(height))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub(in crate::ui) enum ImageAlign {
    Left,
    #[default]
    Center,
    Right,
}
impl ImageAlign {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
    pub(super) fn x(self, space: Pixels) -> Pixels {
        match self {
            Self::Left => px(0.),
            Self::Center => space * 0.5,
            Self::Right => space,
        }
    }
    pub(super) fn place(self, area: Bounds<Pixels>, size: Size<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            area.origin
                + point(
                    self.x(area.size.width - size.width),
                    (area.size.height - size.height) * 0.5,
                ),
            size,
        )
    }
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct Picture {
    pub(super) url: Arc<str>,
    pub(super) title: Option<String>,
    pub(in crate::ui) alt: String,
    pub(super) dimensions: Dimensions,
    pub(super) alignment: Option<ImageAlign>,
}

pub(super) fn relative_path(document: &Path, url: &str) -> Option<PathBuf> {
    let raw = url.split(['?', '#']).next()?;
    let path = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?;
    if path.is_empty() || path.contains([':', '\\', '\0']) {
        return None;
    }
    let mut result = document.parent()?.to_owned();
    for part in Path::new(path.as_ref()).components() {
        match part {
            Component::Normal(name) if !name.eq_ignore_ascii_case(".git") => result.push(name),
            Component::ParentDir if result.pop() => {}
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(result)
}

pub(super) fn decode(url: &str, base: Option<&Base>) -> anyhow::Result<figures::Bitmap> {
    const LIMIT: usize = 16 * 1024 * 1024;
    let bytes = if let Some(data) = url.strip_prefix("data:image/") {
        let (format, payload) = data
            .split_once(";base64,")
            .ok_or_else(|| anyhow::anyhow!(tr("图片编码无效")))?;
        anyhow::ensure!(
            matches!(format, "png" | "jpeg" | "webp" | "gif") && payload.len() <= LIMIT,
            tr("不支持的内嵌图片")
        );
        base64::engine::general_purpose::STANDARD.decode(payload)?
    } else {
        let source = &base
            .ok_or_else(|| anyhow::anyhow!(tr("当前版本无图片上下文")))?
            .source;
        let path = source
            .git_path()
            .and_then(|doc| relative_path(doc, url))
            .ok_or_else(|| anyhow::anyhow!(tr("请使用项目内相对路径或公网 HTTPS 地址")))?;
        let bytes = alula_code::read_file_bytes(source.root(), &path, LIMIT)
            .map_err(|_| anyhow::anyhow!(tr("图片不存在或无法读取")))?;
        return bitmap(&path, bytes);
    };
    bitmap(Path::new(""), bytes)
}

pub(super) fn bitmap(path: &Path, bytes: Vec<u8>) -> anyhow::Result<figures::Bitmap> {
    use gpui::ImageFormat as Clip;
    use image::{ImageEncoder, ImageFormat};
    let render = decode_file(path, &bytes)?;
    let (format, bytes) = match image::guess_format(&bytes).ok() {
        Some(ImageFormat::Png) => (Clip::Png, bytes),
        Some(ImageFormat::Jpeg) => (Clip::Jpeg, bytes),
        Some(ImageFormat::Gif) => (Clip::Gif, bytes),
        Some(ImageFormat::WebP) => (Clip::Webp, bytes),
        Some(ImageFormat::Bmp) => (Clip::Bmp, bytes),
        Some(ImageFormat::Tiff) => (Clip::Tiff, bytes),
        _ => {
            // Use the rendered pixels for SVG and formats without a native
            // clipboard type. GPUI textures are BGRA, PNG needs straight RGBA.
            let mut pixels = render.as_bytes(0).unwrap().to_vec();
            let premultiplied = alula_platform::preview::PREMULTIPLIED
                && !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
            for p in pixels.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
                if premultiplied && (1..255).contains(&p[3]) {
                    let alpha = u16::from(p[3]);
                    for c in &mut p[..3] {
                        *c = ((u16::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
            let mut png = Vec::new();
            let size = render.size(0);
            image::codecs::png::PngEncoder::new(&mut png).write_image(
                &pixels,
                size.width.0 as u32,
                size.height.0 as u32,
                image::ExtendedColorType::Rgba8,
            )?;
            (Clip::Png, png)
        }
    };
    Ok(figures::Bitmap {
        render,
        original: Some(Arc::new(gpui::Image::from_bytes(format, bytes))),
    })
}

pub(super) fn decode_file(path: &Path, bytes: &[u8]) -> anyhow::Result<Arc<RenderImage>> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        anyhow::ensure!(bytes.len() <= 1024 * 1024, tr("SVG 过大"));
        return figures::raster_svg(std::str::from_utf8(bytes)?, false, false, 1.);
    }
    anyhow::ensure!(
        image::guess_format(bytes).is_ok() || bytes.get(4..8) == Some(b"ftyp"),
        tr("无法识别图片")
    );
    let (pixels, _) = media::decode(bytes, false, 1, 1600)?;
    Ok(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

pub(in crate::ui) enum Part {
    Image(Picture),
    Tag(String, bool),
    Text,
    Omit,
    Blocked,
}
pub(in crate::ui) struct Piece {
    pub range: Range<usize>,
    pub part: Part,
}

static ENTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"&([a-zA-Z][a-zA-Z0-9]{1,31}|#[0-9]{1,7}|#[xX][a-fA-F0-9]{1,6});").unwrap()
});

fn decode_entity(value: &str) -> Option<String> {
    if let Some(n) = value.strip_prefix('#') {
        Some(if n.starts_with(['x', 'X']) {
            markdown::decode_numeric(&n[1..], 16)
        } else {
            markdown::decode_numeric(n, 10)
        })
    } else {
        markdown::decode_named(value, true)
    }
}

// Resolve character references once, before checking a URL or serializing
// it again. In particular, a literal "&amp;lt;" means "&lt;", not "<".
pub(super) fn attribute(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    ENTITY
        .replace_all(s, |caps: &regex::Captures<'_>| {
            decode_entity(&caps[1]).unwrap_or_else(|| caps[0].to_owned())
        })
        .into_owned()
}
pub(super) static IMAGE_ATTR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\s+([\w:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap()
});
fn html_image(raw: &str) -> Option<Picture> {
    let mut url = None;
    let mut alt = String::new();
    let mut dimensions = Dimensions::default();
    let mut title = None;
    let mut alignment = None;
    for c in IMAGE_ATTR.captures_iter(raw) {
        let value = c.iter().skip(2).flatten().next()?.as_str();
        let length = || {
            value
                .trim()
                .trim_end_matches("px")
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
        };
        match c[1].to_ascii_lowercase().as_str() {
            "src" => url = Some(attribute(value).into()),
            "alt" => alt = attribute(value),
            "align" => {
                alignment = match value.trim().to_ascii_lowercase().as_str() {
                    "left" => Some(ImageAlign::Left),
                    "center" => Some(ImageAlign::Center),
                    "right" => Some(ImageAlign::Right),
                    _ => None,
                }
            }
            "title" => title = Some(attribute(value)),
            "width" => dimensions.width = length(),
            "height" => dimensions.height = length(),
            _ => {}
        }
    }
    Some(Picture {
        url: url?,
        alignment,
        title,
        alt,
        dimensions,
    })
}

// Tokenize only mdast HTML nodes. Quoted '>' characters belong to the
// attribute. Never interpret event handlers, CSS or arbitrary HTML elements.
pub(in crate::ui) fn pieces(node: &Node, text: &str, defs: &Definitions) -> Vec<Piece> {
    let Some(pos) = node.position() else {
        return vec![];
    };
    let start = pos.start.offset;
    let range = start..pos.end.offset;
    let image = |url: Arc<str>, alt: &str, title: Option<String>| {
        vec![Piece {
            range: range.clone(),
            part: Part::Image(Picture {
                url,
                alt: alt.to_owned(),
                title,
                dimensions: Dimensions::default(),
                alignment: None,
            }),
        }]
    };
    match node {
        Node::Image(i) => return image(i.url.as_str().into(), &i.alt, i.title.clone()),
        Node::ImageReference(i) => {
            return image(
                defs.get(&i.identifier).cloned().unwrap_or_default(),
                &i.alt,
                None,
            );
        }
        Node::Html(_) => {}
        _ => return vec![],
    }
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<!--.*?-->|<(/?)([a-zA-Z][a-zA-Z0-9-]*)\b(?:[^<>"']|"[^"]*"|'[^']*')*>"#)
            .unwrap()
    });
    let raw = &text[range.clone()];
    let mut out = vec![];
    let mut cursor = 0;
    for cap in TAG.captures_iter(raw) {
        let tag = cap.get(0).unwrap();
        if tag.start() > cursor {
            out.push(Piece {
                range: start + cursor..start + tag.start(),
                part: Part::Text,
            });
        }
        let closing = cap.get(1).is_some_and(|m| m.as_str() == "/");
        let name = cap.get(2).map_or("", |s| s.as_str()).to_ascii_lowercase();
        let part = match name.as_str() {
            "script" | "style" | "object" | "iframe" | "embed" | "form" | "svg" | "audio"
            | "video" => {
                return vec![Piece {
                    range,
                    part: Part::Blocked,
                }];
            }
            "img" => html_image(tag.as_str()).map_or(Part::Blocked, Part::Image),
            "strong" | "b" => Part::Tag("b".into(), closing),
            "em" | "i" => Part::Tag("i".into(), closing),
            "del" | "s" | "strike" => Part::Tag("s".into(), closing),
            "code" | "samp" => Part::Tag("code".into(), closing),
            "kbd" => Part::Tag(name, closing),
            "ins" | "u" => Part::Tag("u".into(), closing),
            "details" | "sub" | "sup" | "mark" | "br" | "hr" | "li" | "p" | "div"
            | "blockquote" | "pre" | "summary" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr"
            | "td" | "th" => Part::Tag(name, closing),
            _ => Part::Omit,
        };
        out.push(Piece {
            range: start + tag.start()..start + tag.end(),
            part,
        });
        cursor = tag.end();
    }
    if cursor < raw.len() {
        out.push(Piece {
            range: start + cursor..range.end,
            part: Part::Text,
        });
    }
    out
}

pub(in crate::ui) fn reader(part: Part, raw: &str, images: &mut Vec<Picture>) -> String {
    match part {
        Part::Image(pic) => {
            let index = images.len();
            images.push(pic);
            format!("![](alula-{index})")
        }
        Part::Tag(name, close) => match name.as_str() {
            "details" | "sub" | "sup" => String::new(),
            "br" => "&#10;".into(),
            "hr" => "\n\n---\n\n".into(),
            "p" | "div" | "tr" => "\n\n".into(),
            "td" | "th" => {
                if close {
                    "　".into()
                } else {
                    String::new()
                }
            }
            "li" => {
                if close {
                    "\n".into()
                } else {
                    "- ".into()
                }
            }
            "blockquote" => {
                if close {
                    "\n\n".into()
                } else {
                    "\n\n> ".into()
                }
            }
            "summary" => {
                if close {
                    "</b>\n\n".into()
                } else {
                    "<b>".into()
                }
            }
            "kbd" => {
                if close {
                    "</code>".into()
                } else {
                    "<code>".into()
                }
            }
            "pre" => {
                if close {
                    "</code>\n\n".into()
                } else {
                    "<code>".into()
                }
            }
            n if n.starts_with('h') => {
                if close {
                    "\n\n".into()
                } else {
                    format!("\n\n{} ", "#".repeat((n.as_bytes()[1] - b'0') as usize))
                }
            }
            _ => format!("<{}{name}>", if close { "/" } else { "" }),
        },
        Part::Text => {
            // Preserve entities and punctuation without turning HTML text into
            // a second independently interpreted source of Markdown links.
            let mut escaped = String::new();
            for c in raw.chars() {
                if c.is_ascii_punctuation() && c != '&' {
                    escaped.push('\\');
                }
                escaped.push(c);
            }
            escaped
        }
        Part::Omit => String::new(),
        Part::Blocked => "⟦HTML⟧".into(),
    }
}

impl Document {
    pub(super) fn tag_style(&self, mut style: Style) -> Style {
        for (tag, _) in &self.tags {
            match tag.as_str() {
                "b" | "summary" | "th" => style.bold = true,
                "i" => style.italic = true,
                "s" => style.strike = true,
                "sub" => style.script = -1,
                "sup" => style.script = 1,
                "mark" => style.marked = true,
                "u" => style.underline = true,
                "code" | "pre" => style.code = true,
                "kbd" => {
                    style.code = true;
                    style.keycap = true;
                }
                "blockquote" => style.quote = true,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => style.heading = tag.as_bytes()[1] - b'0',
                _ => {}
            }
        }
        style
    }

    pub(super) fn embed(&mut self, node: &Node, text: &str, style: Style, defs: &Definitions) {
        for Piece { range, part } in pieces(node, text, defs) {
            let mut marker_for = None;
            let mut current = self.tag_style(style);
            match part {
                Part::Image(pic) => {
                    let origin = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
                    let rest = text[range.end..].split('\n').next().unwrap_or_default();
                    let absolute = self.prefix + range.start..self.prefix + range.end;
                    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
                        Regex::new(r"(?i)^<(?:p|div|center|figure|a)(?:\s+[^<>]*)?>$").unwrap()
                    });
                    static CLOSE: LazyLock<Regex> = LazyLock::new(|| {
                        Regex::new(r"(?i)^</(?:p|div|center|figure|a)>$").unwrap()
                    });
                    let before = text[origin..range.start].trim();
                    if (before.is_empty() && rest.trim().is_empty())
                        || (OPEN.is_match(before) && CLOSE.is_match(rest.trim()))
                    {
                        self.figures.push(figures::Figure::picture(
                            &pic,
                            absolute,
                            if origin == 0 { 0 } else { self.prefix + origin },
                        ));
                    } else {
                        let start = if origin == 0 { 0 } else { self.prefix + origin };
                        if self.blocks.projection(start).is_none() {
                            self.prose_lines.entry(start).or_default();
                        }
                        let standalone = rest.trim().is_empty()
                            && self.blocks.item_or_quote(start).is_some()
                            && lists::PREFIX
                                .find(before)
                                .is_some_and(|m| m.end() == before.len());
                        self.inline
                            .push(inline::Inline::image(absolute, pic, standalone));
                    }
                }
                Part::Tag(name, closing) => {
                    current.keycap = false;
                    self.details.tag(&name, closing, &range, text, self.prefix);
                    marker_for = Some(range.clone());
                    if name == "br" && self.blocks.cell(self.prefix + range.start).is_none() {
                        self.breaks.add(text, range.clone(), self.prefix);
                    }
                    if closing {
                        if let Some(i) = self.tags.iter().rposition(|(n, _)| *n == name) {
                            let (_, index) = self.tags.remove(i);
                            let open = &mut self.spans[index];
                            // As with Markdown emphasis, both delimiters appear
                            // when editing anywhere in the same inline pair.
                            if matches!(
                                name.as_str(),
                                "sup" | "sub" | "b" | "i" | "s" | "u" | "mark" | "code" | "kbd"
                            ) && !text[open.bytes.start..range.end].contains(['\r', '\n'])
                            {
                                let pair = open.bytes.start..range.end;
                                if name == "kbd" {
                                    open.style.keycap = true;
                                    open.style.code = true;
                                    current.keycap = true;
                                    let start = text[..pair.start]
                                        .rfind('\n')
                                        .map_or(0, |i| self.prefix + i + 1);
                                    if self.blocks.projection(start).is_none() {
                                        self.prose_lines.entry(start).or_default();
                                    }
                                }
                                open.marker_for = Some(pair.clone());
                                marker_for = Some(pair);
                            }
                        }
                    } else if !matches!(name.as_str(), "br" | "hr")
                        && self.tags.len() < 64
                        && !text[range.clone()].ends_with("/>")
                    {
                        self.tags.push((name, self.spans.len()));
                    }
                }
                Part::Omit => marker_for = Some(range.clone()),
                Part::Text => self
                    .entities
                    .collect(self.prefix + range.start, &text[range.clone()]),
                Part::Blocked => {}
            }
            self.spans.push(Span {
                bytes: range,
                style: current,
                marker_for,
            });
        }
    }
}

// Split a prose line into visual rows without inserting newlines into the
// buffer. The editor's existing table projection owns breaks inside cells.
#[derive(Default)]
pub(super) struct Breaks(std::collections::BTreeMap<usize, Vec<Range<usize>>>);
impl Breaks {
    fn add(&mut self, text: &str, range: Range<usize>, prefix: usize) {
        let start = text[..range.start].rfind('\n').map_or(0, |p| p + 1);
        let origin = if start == 0 { 0 } else { start + prefix };
        let rows = self.0.entry(origin).or_insert_with(|| {
            let end = text[start..].find('\n').unwrap_or(text.len() - start);
            std::iter::once(0..end + start + prefix - origin).collect()
        });
        if rows.len() >= 128 {
            return;
        }
        let last = rows.last_mut().unwrap();
        let end = last.end;
        if prefix + range.end - origin > end {
            return;
        }
        last.end = prefix + range.start - origin;
        rows.push(prefix + range.end - origin..end);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn rows(&self, start: usize, caret: usize) -> Option<&[Range<usize>]> {
        let rows = self.0.get(&start)?;
        // Reveal the literal tag to edit it when the caret reaches a delimiter.
        if let Some(offset) = caret.checked_sub(start)
            && rows
                .windows(2)
                .any(|p| (p[0].end..=p[1].start).contains(&offset))
        {
            return None;
        }
        Some(rows)
    }

    pub(super) fn projection(
        &self,
        start: usize,
        caret: usize,
    ) -> Option<gpui_component::input::LineProjection> {
        self.projection_until(start, caret, usize::MAX)
    }

    pub(super) fn projection_until(
        &self,
        start: usize,
        caret: usize,
        end: usize,
    ) -> Option<gpui_component::input::LineProjection> {
        let rows = self.rows(start, caret)?;
        Some(gpui_component::input::LineProjection::new(
            rows.iter()
                .take_while(|r| r.start <= end)
                .map(|r| std::iter::once(r.start..r.end.min(end)).collect())
                .collect(),
        ))
    }

    pub(super) fn hit(
        &self,
        start: usize,
        caret: usize,
        visual: usize,
        offset: usize,
    ) -> Option<usize> {
        let r = self.rows(start, caret)?.get(visual)?;
        Some(start + offset.clamp(r.start, r.end))
    }

    pub(super) fn arrange(&self, start: usize, caret: usize, line: &mut ShapedLine) {
        let Some(rows) = self.rows(start, caret) else {
            return;
        };
        let left: Vec<_> = rows.iter().map(|r| line.x_for_index(r.start)).collect();
        let last = line.width - *left.last().unwrap();
        let layout = blocks::private_layout(line);
        for glyph in layout.runs.iter_mut().flat_map(|r| &mut r.glyphs) {
            let i = rows
                .partition_point(|r| r.start <= glyph.index)
                .saturating_sub(1);
            glyph.position.x -= left[i];
        }
        layout.width = last;
    }
}
// Keep every UTF-8 byte position stable for input, selection and undo.
// The decoded text replaces just the front of the original entity, and
// the same layout pass that hides syntax removes the remaining spaces.
#[derive(Default)]
pub(super) struct Entities(Vec<(Range<usize>, String)>);
impl Entities {
    pub(super) fn definition(&mut self, start: usize) {
        self.0.push((start..start + 2, "  ".into()));
    }

    pub(super) fn collect(&mut self, start: usize, text: &str) {
        if !text.contains('&') {
            return;
        }
        for caps in ENTITY.captures_iter(text) {
            let range = caps.get(0).unwrap().range();
            if text[..range.start].ends_with('\\') {
                continue;
            }
            let Some(decoded) = decode_entity(&caps[1]) else {
                continue;
            };
            if decoded.len() <= range.len() && !decoded.chars().any(char::is_control) {
                self.0
                    .push((start + range.start..start + range.end, decoded));
            }
        }
    }
    pub(super) fn display(
        &self,
        start: usize,
        caret: usize,
        text: SharedString,
        hidden: &mut Vec<Range<usize>>,
    ) -> SharedString {
        let first = self.0.partition_point(|(r, _)| r.start < start);
        let mut result = None;
        for (r, value) in self.0[first..]
            .iter()
            .take_while(|(r, _)| r.end <= start + text.len())
        {
            if (r.start..=r.end).contains(&caret) {
                continue;
            }
            let local = r.start - start..r.end - start;
            let fill = local.len() - value.len();
            let replacement = result.get_or_insert_with(|| text.to_string());
            replacement.replace_range(local.clone(), &format!("{value}{}", " ".repeat(fill)));
            if fill > 0 {
                hidden.push(local.start + value.len()..local.end);
            }
        }
        if result.is_some() {
            hidden.sort_by_key(|r| r.start);
        }
        result.map_or(text, Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, relative_path};
    #[test]
    fn markdown_merge_table_decodes_html_attributes_once() {
        let input = "&quot;&lt;&gt;&#124;&amp; &#39;&#x26;&nbsp; &amp;lt; &unknown; &test=2";
        assert_eq!(
            super::attribute(input),
            "\"<>|& '&\u{a0} &lt; &unknown; &test=2"
        );
        assert_eq!(
            super::attribute("&#106;avascript&colon;demo"),
            "javascript:demo"
        );
    }

    #[test]
    fn markdown_html_pairs_stay_within_their_source_line() {
        let text = "\u{feff}X<sup>1<sup>2</sup>3</sup> 和 <sub/>a</sub>\n\nY<sub>4\n5</sub> 与 `<sup>6</sup>`";
        let doc = super::Document::parse(text);
        let pairs = doc
            .spans
            .iter()
            .filter_map(|span| {
                let outer = span.marker_for.clone()?;
                let tag = &text[span.bytes.clone()];
                tag.starts_with('<').then(|| (tag, &text[outer]))
            })
            .collect::<Vec<_>>();
        let outer = "<sup>1<sup>2</sup>3</sup>";
        let inner = "<sup>2</sup>";
        assert_eq!(
            pairs,
            [
                ("<sup>", outer),
                ("<sup>", inner),
                ("</sup>", inner),
                ("</sup>", outer),
                ("<sub/>", "<sub/>"),
                ("</sub>", "</sub>"),
                ("<sub>", "<sub>"),
                ("</sub>", "</sub>"),
            ]
        );
    }

    #[test]
    fn alula_embed_project_scope() {
        let doc = Path::new("docs/readme.md");
        assert_eq!(
            relative_path(doc, "../assets/图%20片.png?v=3#x").unwrap(),
            Path::new("assets/图 片.png")
        );
        for url in [
            "/tmp/a.png",
            "//example/a",
            "file:///a",
            "https://example/a",
            "../../a",
            "../%2e%2e/x",
            "../.GiT/config",
            "%2Fa.png",
            "..%5Ca.png",
        ] {
            assert!(relative_path(doc, url).is_none(), "{url}");
        }
    }

    #[test]
    fn alula_embed_inline_data_and_svg_are_local() {
        use base64::Engine;
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 4, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png.get_ref());
        let image = super::decode(&format!("data:image/png;base64,{data}"), None).unwrap();
        assert_eq!(image.size(0).width.0, 8);
        assert_eq!(image.original.unwrap().bytes, *png.get_ref());
        let dir = tempfile::tempdir().unwrap();
        let base = super::Base {
            source: super::navigation::SourceId::project(dir.path(), Path::new("doc.md")).unwrap(),
            generation: 1,
            remote: false,
        };
        std::fs::write(dir.path().join("shape.svg"),r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="24"><rect width="48" height="24" fill="blue"/></svg>"#).unwrap();
        let svg = super::decode("shape.svg", Some(&base)).unwrap();
        assert_eq!(svg.size(0).height.0, 24);
        let copy = svg.original.unwrap();
        assert_eq!(copy.format, gpui::ImageFormat::Png);
        let pixels = image::load_from_memory(&copy.bytes).unwrap().to_rgba8();
        assert_eq!(pixels.get_pixel(10, 10).0, [0, 0, 255, 255]);
        assert!(super::decode("shape.svg", None).is_err());
        assert!(super::decode("https://invalid/shape.svg", Some(&base)).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("shape.svg", dir.path().join("link.svg")).unwrap();
            assert!(super::decode("link.svg", Some(&base)).is_err());
        }
    }
}
