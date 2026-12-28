//! The live editor and the read-only SVG renderer share one bounded layout.
//! Only cell text is projected. No raw attributes or foreign tags enter SVG.
use super::super::{Style, charts::escape, embeds};
use alula_platform::i18n::tr;
use anyhow::{Result, ensure};
use markdown::mdast::AlignKind;
use roxmltree::Node;
use std::{
    fmt::Write,
    ops::Range,
    sync::{Arc, LazyLock},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

mod edit;
mod label;

impl super::Figure {
    pub(in crate::ui::live_markdown) fn html_table(
        raw: &str,
        range: Range<usize>,
        text: &str,
        prefix: usize,
        cached: Option<&std::sync::Arc<Layout>>,
    ) -> Option<Self> {
        let body = raw.trim();
        // Plain HTML tables retain normal selection and embedded image handling.
        if body.len() > MAX_BYTES
            || !body.get(..6)?.eq_ignore_ascii_case("<table")
            || !body
                .get(body.len().checked_sub(8)?..)?
                .eq_ignore_ascii_case("</table>")
            || !text[..range.start].rsplit('\n').next()?.trim().is_empty()
            || !text[range.end..].split('\n').next()?.trim().is_empty()
            || !SPAN.is_match(body)
        {
            return None;
        }
        Self::parsed_grid(raw, range, text, prefix, cached)
    }
}

static SPAN: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)\s(?:row|col)span\s*=").unwrap());
pub(in crate::ui::live_markdown) const MAX_BYTES: usize = 32768;
pub(in crate::ui::live_markdown) const MAX_ROWS: usize = 128;
pub(in crate::ui::live_markdown) const MAX_COLS: usize = 32;
const INVALID: &str = "请检查 HTML 表格结构和合并范围";

pub(in crate::ui) struct Cell {
    pub rows: Range<usize>,
    pub cols: Range<usize>,
    pub lines: Vec<String>,
    pub text: String,
    pub rich: Vec<Rich>,
    pub header: bool,
    pub align: AlignKind,
    element: Range<usize>,
    content: Range<usize>,
    spans: Vec<Range<usize>>,
    alignment: Option<Range<usize>>,
    runs: Vec<Run>,
    metrics: Vec<(usize, usize)>,
}

// UTF-8 ranges are relative to Cell.text. Runs map them to Layout.raw().
// Adjacent leaves of one anchor share a single allocation for the target.
#[derive(Clone)]
pub(in crate::ui) struct Rich {
    pub text: Range<usize>,
    pub(in crate::ui::live_markdown) style: Style,
    pub link: Option<Arc<str>>,
    pub reference: Option<Arc<str>>,
    pub image: Option<Arc<embeds::Picture>>,
}

struct Run {
    text: Range<usize>,
    source: Range<usize>,
    legacy_link: Option<Box<LegacyLink>>,
}

// A Markdown link's opening delimiter, nested styles and destination must
// disappear together when the last character of its label is removed.
struct LegacyLink {
    end: usize,
    source: Range<usize>,
}

impl Cell {
    // Paint only the composing cell. Do not reparse HTML, mutate the layout,
    // or give uncommitted text the previous link's click target.
    pub fn composing(&self, value: &str, mark: Range<usize>) -> Option<Cell> {
        if value.len() > MAX_BYTES || value.get(mark.clone()).is_none() {
            return None;
        }
        let tail = &value[mark.end..];
        let old_end = self.text.len().checked_sub(tail.len())?;
        if old_end < mark.start
            || !self.text.starts_with(&value[..mark.start])
            || !self.text.ends_with(tail)
        {
            return None;
        }
        let before = self.rich.partition_point(|r| r.text.start < mark.start);
        let after = self.rich.partition_point(|r| r.text.end <= old_end);
        let mut rich = Vec::with_capacity(before + 1 + self.rich.len() - after);
        rich.extend_from_slice(&self.rich[..before]);
        if let Some(last) = rich.last_mut() {
            last.text.end = last.text.end.min(mark.start);
        }
        if !mark.is_empty() {
            rich.push(Rich {
                text: mark.clone(),
                style: Style {
                    preedit: true,
                    ..Style::default()
                },
                link: None,
                image: None,
                reference: None,
            });
        }
        rich.extend(self.rich[after..].iter().map(|r| Rich {
            text: mark.end + r.text.start.max(old_end) - old_end..mark.end + r.text.end - old_end,
            ..r.clone()
        }));
        let lines = Lines::wrap(value, &rich, self.cols.len());
        Some(Cell {
            rows: self.rows.clone(),
            cols: self.cols.clone(),
            header: self.header,
            align: self.align,
            text: value.to_owned(),
            rich,
            lines: lines.rows,
            metrics: lines.metrics,
            element: 0..0,
            content: 0..0,
            spans: Vec::new(),
            alignment: None,
            runs: Vec::new(),
        })
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.metrics.get(line).map_or(0, |m| m.0)
    }

    pub fn line_units(&self, line: usize) -> usize {
        self.metrics.get(line).map_or(20, |m| m.1)
    }

    pub fn merged(&self) -> bool {
        self.rows.len() > 1 || self.cols.len() > 1
    }

    pub fn offset(&self) -> usize {
        self.content.start
    }
}

fn span(cell: Node<'_, '_>, name: &str, limit: usize) -> Result<usize> {
    let n = cell
        .attributes()
        .find(|a| a.name().eq_ignore_ascii_case(name))
        .map_or(Ok(1), |a| a.value().trim().parse::<usize>())?;
    ensure!((1..=limit).contains(&n), tr(INVALID));
    Ok(n)
}

#[derive(Default)]
struct Lines {
    rows: Vec<String>,
    metrics: Vec<(usize, usize)>,
    width: usize,
    height: usize,
}

impl Lines {
    fn add(&mut self, text: &str, offset: usize, width: usize, height: usize) {
        self.rows.push(text.to_owned());
        if height != 20 || !self.metrics.is_empty() || self.rows.len() > 1 {
            if self.rows.len() == 2 && self.metrics.is_empty() {
                self.metrics.push((0, 20));
            }
            self.metrics.push((offset, height));
        }
        self.height += height;
        self.width = self.width.max(width);
    }

    fn words(&mut self, text: &str, offset: usize, limit: usize) {
        let mut start = 0;
        let mut used = 0;
        for (i, glyph) in text.grapheme_indices(true) {
            let width = glyph.width();
            if used + width > limit {
                self.add(&text[start..i], offset + start, used * 9, 20);
                start = i;
                used = 0;
            }
            used += width;
        }
        self.add(&text[start..], offset + start, used * 9, 20);
    }

    fn wrap(text: &str, rich: &[Rich], cols: usize) -> Self {
        let mut lines = Self {
            rows: Vec::with_capacity(1),
            ..Self::default()
        };
        let mut images = rich
            .iter()
            .filter_map(|r| r.image.as_ref().map(|p| (&r.text, p)))
            .peekable();
        let mut offset = 0;
        for paragraph in text.split('\n') {
            let end = offset + paragraph.len();
            while let Some((range, pic)) = images.next_if(|(range, _)| range.start < end) {
                if offset < range.start {
                    lines.words(&text[offset..range.start], offset, 24 * cols);
                }
                let height = pic.dimensions.height.unwrap_or(80).clamp(20, 160);
                let width = pic.dimensions.width.unwrap_or(120).clamp(20, 240);
                lines.add(
                    &text[range.clone()],
                    range.start,
                    width as usize,
                    height as usize,
                );
                offset = range.end;
            }
            if offset < end || paragraph.is_empty() {
                lines.words(&text[offset..end], offset, 24 * cols);
            }
            offset = end + 1;
        }
        lines
    }
}

fn offsets(sizes: &[usize]) -> Vec<usize> {
    let mut offsets = vec![1];
    for size in sizes {
        offsets.push(offsets.last().unwrap() + size);
    }
    offsets
}

pub(in crate::ui) struct Layout {
    pub cells: Vec<Cell>,
    pub x: Vec<usize>,
    pub y: Vec<usize>,
    raw: String,
    rows: Vec<Range<usize>>,
}

pub(in crate::ui::live_markdown) fn supported(text: &str) -> bool {
    text.len() <= MAX_BYTES && layout(text).is_ok()
}

// Only project references that Alula knows how to open. Image decoding,
// network policy and project-relative path checks stay in the usual loader.
pub(in crate::ui::live_markdown) fn safe_url(url: &str, image: bool) -> bool {
    if url.is_empty()
        || url.trim() != url
        || url.contains(['\\', '\u{fffc}'])
        || url.chars().any(char::is_control)
        || url.starts_with('/')
    {
        return false;
    }
    if image && let Some(data) = url.strip_prefix("data:image/") {
        return data.split_once(";base64,").is_some_and(|(kind, bytes)| {
            matches!(kind, "png" | "jpeg" | "webp" | "gif") && !bytes.is_empty()
        });
    }
    url.starts_with("https://")
        || url.starts_with("http://")
        || !url
            .split(['/', '#', '?'])
            .next()
            .unwrap_or_default()
            .contains(':')
}

// XML needs a slash for <br>/<img>, quoted attributes and escaped '&'.
// Record only the inserted bytes so edits refer to the original HTML,
// including CRLF, whitespace, entities and attribute quoting.
struct SourceMap(Vec<usize>);

impl SourceMap {
    fn normalize(text: &str) -> (String, Self) {
        static TAG: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r#"(?i)<(?:br|img|t[hd]|a)\b(?:"[^"]*"|'[^']*'|[^'">])*>"#).unwrap()
        });
        static ATTR: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r#"(?i)"[^"]*"|'[^']*'|\s(?:(?:row|col)span|align|width|height|src|alt|href|title)\s*=\s*([^\s'"><]+)"#).unwrap()
        });
        static ENTITY: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"&(?:amp|apos|quot|lt|gt|nbsp|#[0-9]+|#x[\da-fA-F]+);|&").unwrap()
        });
        let mut changes = Vec::new();
        for tag in TAG.find_iter(text) {
            let body = tag.as_str().trim_end_matches('>');
            if body.contains('=') {
                for n in ATTR
                    .captures_iter(body.strip_suffix('/').unwrap_or(body))
                    .filter_map(|a| a.get(1))
                {
                    changes.push((tag.start() + n.start(), "\""));
                    changes.push((tag.start() + n.end(), "\""));
                }
            }
            if !body.ends_with('/')
                && (body.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("<br"))
                    || body
                        .get(..4)
                        .is_some_and(|s| s.eq_ignore_ascii_case("<img")))
            {
                changes.push((tag.end() - 1, "/"));
            }
        }
        if text.contains('&') {
            changes.extend(
                ENTITY
                    .find_iter(text)
                    .filter(|m| m.len() == 1)
                    .map(|m| (m.end(), "amp;")),
            );
            changes.sort_by_key(|(offset, chars)| (*offset, *chars != "amp;"));
        }
        let mut out = String::with_capacity(text.len());
        let mut inserted = Vec::new();
        let mut start = 0;
        for (offset, chars) in changes {
            out.push_str(&text[start..offset]);
            inserted.extend(out.len()..out.len() + chars.len());
            out.push_str(chars);
            start = offset;
        }
        out.push_str(&text[start..]);
        if out.contains("&nbsp;") {
            out = out.replace("&nbsp;", "&#160;");
        }
        (out, Self(inserted))
    }

    fn range(&self, r: Range<usize>) -> Range<usize> {
        let at = |i| i - self.0.partition_point(|&p| p < i);
        at(r.start)..at(r.end)
    }
}

pub(in crate::ui) fn layout(text: &str) -> Result<Layout> {
    ensure!(text.len() <= MAX_BYTES, tr(INVALID));
    let (normalized, source) = SourceMap::normalize(text);
    let doc = roxmltree::Document::parse_with_options(
        &normalized,
        roxmltree::ParsingOptions {
            nodes_limit: 4096,
            ..Default::default()
        },
    )?;
    let table = doc.root_element();
    ensure!(
        table.tag_name().name().eq_ignore_ascii_case("table"),
        tr(INVALID)
    );
    let mut rows = Vec::new();
    for group in table.children().filter(Node::is_element) {
        match group.tag_name().name().to_ascii_lowercase().as_str() {
            "tr" => rows.push(group),
            "thead" | "tbody" | "tfoot" => rows.extend(group.children().filter(Node::is_element)),
            _ => anyhow::bail!(tr(INVALID)),
        }
    }
    ensure!((1..=MAX_ROWS).contains(&rows.len()), tr(INVALID));
    let mut widths = Vec::new();
    let mut heights = vec![34; rows.len()];
    let mut cells = Vec::new();
    // Keep only the exclusive end row of each occupied column. This avoids a
    // sparse allocation based on untrusted colspan/rowspan values.
    let mut occupied = [0usize; MAX_COLS];
    for (r, row) in rows.iter().enumerate() {
        ensure!(
            row.tag_name().name().eq_ignore_ascii_case("tr"),
            tr(INVALID)
        );
        let mut c = 0;
        for cell in row.children().filter(Node::is_element) {
            let header = cell.tag_name().name().eq_ignore_ascii_case("th");
            ensure!(
                header || cell.tag_name().name().eq_ignore_ascii_case("td"),
                tr(INVALID)
            );
            while c < MAX_COLS && occupied[c] > r {
                c += 1;
            }
            let h = span(cell, "rowspan", rows.len() - r)?;
            let w = span(cell, "colspan", MAX_COLS - c)?;
            ensure!(occupied[c..c + w].iter().all(|&end| end <= r), tr(INVALID));
            occupied[c..c + w].fill(r + h);
            let label = label::parse(cell, &source, text)?;
            let lines = Lines::wrap(&label.text, &label.rich, w);
            widths.resize(widths.len().max(c + w), 86);
            for width in &mut widths[c..c + w] {
                *width = (*width).max((lines.width + 22).div_ceil(w));
            }
            for height in &mut heights[r..r + h] {
                *height = (*height).max((lines.height + 12).div_ceil(h));
            }
            let element = source.range(cell.range());
            let html = &text[element.clone()];
            ensure!(
                html.get(..3).is_some_and(
                    |tag| tag.eq_ignore_ascii_case("<th") || tag.eq_ignore_ascii_case("<td")
                ),
                tr(INVALID)
            );
            let content = if html.ends_with("/>") {
                element.end - 2..element.end - 2
            } else {
                let close = element.start
                    + html
                        .rfind("</")
                        .ok_or_else(|| anyhow::anyhow!(tr(INVALID)))?;
                let open = cell
                    .first_child()
                    .map_or(close, |n| source.range(n.range()).start);
                open..close
            };
            let spans = cell
                .attributes()
                .filter(|a| {
                    a.name().eq_ignore_ascii_case("rowspan")
                        || a.name().eq_ignore_ascii_case("colspan")
                })
                .map(|a| source.range(a.range()))
                .collect();
            let alignment = cell
                .attributes()
                .find(|a| a.name().eq_ignore_ascii_case("align"));
            cells.push(Cell {
                rows: r..r + h,
                cols: c..c + w,
                lines: lines.rows,
                element,
                content,
                text: label.text,
                rich: label.rich,
                metrics: lines.metrics,
                runs: label.runs,
                spans,
                alignment: alignment.map(|a| source.range(a.range())),
                header,
                align: match alignment.map(|a| a.value().trim()) {
                    Some(v) if v.eq_ignore_ascii_case("left") => AlignKind::Left,
                    Some(v) if v.eq_ignore_ascii_case("right") => AlignKind::Right,
                    Some(v) if v.eq_ignore_ascii_case("center") => AlignKind::Center,
                    _ => AlignKind::None,
                },
            });
            c += w;
        }
    }
    ensure!(!cells.is_empty(), tr(INVALID));
    let x = offsets(&widths);
    let y = offsets(&heights);
    let width = x.last().unwrap() + 1;
    let height = y.last().unwrap() + 1;
    ensure!(width <= 4096 && height <= 4096, tr("表格过大，请查看源码"));
    let rows = rows.iter().map(|r| source.range(r.range())).collect();
    Ok(Layout {
        cells,
        x,
        y,
        rows,
        raw: text.to_owned(),
    })
}

pub(super) fn svg(text: &str, dark: bool) -> Result<String> {
    let Layout { cells, x, y, .. } = layout(text)?;
    let width = x.last().unwrap() + 1;
    let height = y.last().unwrap() + 1;
    let (paper, header, edge, ink) = if dark {
        ("#202124", "#303239", "#555861", "#eeeeef")
    } else {
        ("#ffffff", "#f2f4f7", "#ccd0d6", "#1e2025")
    };
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" font-family="Helvetica, Arial, PingFang SC, sans-serif" font-size="15">"#
    );
    for cell in cells {
        let left = x[cell.cols.start];
        let top = y[cell.rows.start];
        let w = x[cell.cols.end] - left;
        let h = y[cell.rows.end] - top;
        let fill = if cell.header { header } else { paper };
        write!(
            out,
            r#"<rect x="{left}" y="{top}" width="{w}" height="{h}" fill="{fill}" stroke="{edge}"/>"#
        )?;
        let weight = if cell.header { 600 } else { 400 };
        let (start, anchor) = match cell.align {
            AlignKind::Right => (left + w - 10, "end"),
            AlignKind::Center => (left + w / 2, "middle"),
            AlignKind::None if cell.header => (left + w / 2, "middle"),
            _ => (left + 10, "start"),
        };
        let mut baseline = top + (h - cell.lines.len() * 20) / 2 + 15;
        let mut pictures = cell.rich.iter().filter(|r| r.image.is_some()).peekable();
        for (row, line) in cell.lines.iter().enumerate() {
            let label = pictures
                .next_if(|r| r.text.start == cell.line_start(row))
                .and_then(|r| r.image.as_ref())
                .map_or(line.as_str(), |image| {
                    if image.alt.is_empty() {
                        tr("图片")
                    } else {
                        &image.alt
                    }
                });
            write!(
                out,
                r#"<text x="{start}" y="{baseline}" fill="{ink}" text-anchor="{anchor}" font-weight="{weight}">{}</text>"#,
                escape(label)
            )?;
            baseline += 20;
        }
    }
    out.push_str("</svg>");
    Ok(out)
}

#[cfg(test)]
mod tests;
