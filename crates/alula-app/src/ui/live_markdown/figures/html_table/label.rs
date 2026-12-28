//! Project a cell into editable text, retaining exact source ranges for every
//! leaf. Only a small set of inline tags has presentation or link semantics.
use super::*;
use alula_platform::i18n::tr;

mod legacy;

#[derive(Default)]
pub(super) struct Label {
    pub text: String,
    pub rich: Vec<Rich>,
    pub runs: Vec<Run>,
}

#[derive(Clone, Default)]
struct Format {
    style: Style,
    link: Option<Arc<str>>,
    reference: Option<Arc<str>>,
}

pub(super) fn parse(cell: Node<'_, '_>, map: &SourceMap, raw: &str) -> Result<Label> {
    let mut label = Label::default();
    label.children(cell, map, raw, Format::default(), 0)?;
    Ok(label)
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name().eq_ignore_ascii_case(name))
        .map(|a| a.value())
}

fn picture(node: Node<'_, '_>) -> Result<embeds::Picture> {
    let url = attr(node, "src").unwrap_or_default();
    ensure!(safe_url(url, true), tr("请检查合并表格中的图片地址"));
    let length = |name| {
        attr(node, name)?
            .trim()
            .trim_end_matches("px")
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
    };
    let alignment =
        attr(node, "align").and_then(|value| match value.trim().to_ascii_lowercase().as_str() {
            "left" => Some(embeds::ImageAlign::Left),
            "right" => Some(embeds::ImageAlign::Right),
            "center" => Some(embeds::ImageAlign::Center),
            _ => None,
        });
    Ok(embeds::Picture {
        url: url.into(),
        alt: attr(node, "alt").unwrap_or_default().to_owned(),
        title: attr(node, "title").map(str::to_owned),
        dimensions: embeds::Dimensions {
            width: length("width"),
            height: length("height"),
        },
        alignment,
    })
}

impl Label {
    fn push(
        &mut self,
        value: &str,
        source: Range<usize>,
        fmt: &Format,
        image: Option<embeds::Picture>,
    ) {
        if value.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(value);
        let text = start..self.text.len();
        self.runs.push(Run {
            text: text.clone(),
            source,
            legacy_link: None,
        });
        let s = fmt.style;
        if image.is_some()
            || (value != "\n"
                && (s.bold
                    || s.italic
                    || s.strike
                    || s.underline
                    || s.code
                    || s.marked
                    || s.script != 0
                    || s.link))
        {
            self.rich.push(Rich {
                text,
                style: s,
                link: fmt.link.clone(),
                reference: fmt.reference.clone(),
                image: image.map(Arc::new),
            });
        }
    }

    fn children(
        &mut self,
        node: Node<'_, '_>,
        map: &SourceMap,
        raw: &str,
        fmt: Format,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth <= 32, tr(INVALID));
        for child in node.children() {
            let range = map.range(child.range());
            if child.is_text() {
                let value = child.text().unwrap_or_default();
                let value = if value.contains(['\r', '\n']) {
                    &value.replace(['\r', '\n'], " ")
                } else {
                    value
                };
                if !fmt.style.code
                    && !fmt.style.link
                    && self.legacy(value, range.clone(), raw, &fmt)
                {
                    continue;
                }
                if depth == 0 && child.prev_sibling().is_none() && child.next_sibling().is_none() {
                    // A single plain run can be replaced without a range map.
                    self.text.push_str(value);
                } else {
                    self.push(value, range, &fmt, None);
                }
            } else if child.is_element() {
                let mut nested = fmt.clone();
                match child.tag_name().name().to_ascii_lowercase().as_str() {
                    "br" if !child.has_children() => {
                        self.push("\n", range, &fmt, None);
                        continue;
                    }
                    "img" if !child.has_children() => {
                        self.push("\u{fffc}", range, &fmt, Some(picture(child)?));
                        continue;
                    }
                    "a" => {
                        nested.link = attr(child, "href")
                            .filter(|url| safe_url(url, false))
                            .map(Arc::from);
                        nested.style.link = nested.link.is_some();
                    }
                    "strong" | "b" => nested.style.bold = true,
                    "em" | "i" => nested.style.italic = true,
                    "s" | "del" | "strike" => nested.style.strike = true,
                    "ins" | "u" => nested.style.underline = true,
                    "code" | "samp" => nested.style.code = true,
                    "kbd" => {
                        nested.style.code = true;
                        nested.style.keycap = true;
                    }
                    "mark" => nested.style.marked = true,
                    "sup" => nested.style.script = 1,
                    "sub" => nested.style.script = -1,
                    "span" | "small" => {}
                    _ => anyhow::bail!(tr("合并表格中包含不支持的内容")),
                }
                self.children(child, map, raw, nested, depth + 1)?;
            }
        }
        Ok(())
    }
}
