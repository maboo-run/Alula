//! Older merges stored the original Markdown link or image as XML text.
//! Project it in place, leaving unrelated punctuation and the source intact.
use super::*;
use crate::ui::live_markdown::options;
use markdown::mdast::Node as Md;

struct Legacy<'a> {
    raw: &'a str,
    // For each XML entity, the decoded end and cumulative extra source bytes.
    offsets: Vec<(usize, usize)>,
}

impl<'a> Legacy<'a> {
    fn new(raw: &'a str, range: Range<usize>, value: &str) -> Option<Self> {
        static ESCAPE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\r\n|&(?:amp|apos|quot|lt|gt|nbsp|#[0-9]+|#x[0-9a-fA-F]+);")
                .unwrap()
        });
        let source = &raw[range.clone()];
        let mut offsets = vec![(0, range.start)];
        if value.len() != source.len() {
            let mut shift = 0;
            for m in ESCAPE.find_iter(source) {
                let at = m.start() - shift;
                let end = at + value.get(at..)?.chars().next()?.len_utf8();
                shift = m.end().checked_sub(end)?;
                offsets.push((end, range.start + shift));
            }
            if value.len() + shift != source.len() {
                return None;
            }
        }
        Some(Self { raw, offsets })
    }

    fn source(&self, start: usize, end: usize) -> Range<usize> {
        let offset = |i| i + self.offsets[self.offsets.partition_point(|&(end, _)| end <= i) - 1].1;
        offset(start)..offset(end)
    }

    fn leaf(&self, label: &mut Label, n: &Md, fmt: &Format, depth: usize) -> bool {
        let Some(pos) = n.position() else {
            return false;
        };
        let range = self.source(pos.start.offset, pos.end.offset);
        let src = &self.raw[range.clone()];
        let mut nested = fmt.clone();
        if depth > 32 || (depth == 0 && !candidate(src)) {
            return false;
        }
        match n {
            Md::Link(link) if src.starts_with('[') && safe_url(&link.url, false) => {
                nested.style.link = true;
                nested.link = Some(link.url.as_str().into());
            }
            Md::LinkReference(link) if src.contains("][") => {
                nested.style.link = true;
                nested.reference = Some(link.identifier.as_str().into());
            }
            Md::Image(_) | Md::ImageReference(_) => {
                let (url, alt, title) = match n {
                    Md::Image(pic) if safe_url(&pic.url, true) => {
                        (pic.url.as_str(), &pic.alt, pic.title.clone())
                    }
                    Md::ImageReference(pic) if src.contains("][") && nested.reference.is_none() => {
                        nested.reference = Some(pic.identifier.as_str().into());
                        ("", &pic.alt, None)
                    }
                    _ => return false,
                };
                let pic = embeds::Picture {
                    url: url.into(),
                    alt: alt.clone(),
                    title,
                    dimensions: embeds::Dimensions::default(),
                    alignment: None,
                };
                label.push("\u{fffc}", range, &nested, Some(pic));
                return true;
            }
            Md::Text(text) if depth > 0 => {
                label.push(&text.value, range, &nested, None);
                return true;
            }
            Md::Strong(_) if depth > 0 => nested.style.bold = true,
            Md::Emphasis(_) if depth > 0 => nested.style.italic = true,
            Md::Delete(_) if depth > 0 => nested.style.strike = true,
            _ => return false,
        }
        n.children().is_some_and(|children| {
            !children.is_empty()
                && children
                    .iter()
                    .all(|c| self.leaf(label, c, &nested, depth + 1))
        })
    }
}

fn candidate(source: &str) -> bool {
    source.contains("](") || source.contains("][")
}

impl Label {
    pub(super) fn legacy(
        &mut self,
        value: &str,
        range: Range<usize>,
        raw: &str,
        fmt: &Format,
    ) -> bool {
        if !value.contains('[') || !candidate(&raw[range.clone()]) {
            return false;
        }
        // The document, not this individual cell, owns the real definitions.
        // Let mdast recognize explicit references and normalize their IDs.
        let mut doc = value.to_owned();
        if value.contains("][") {
            static REF: LazyLock<regex::Regex> =
                LazyLock::new(|| regex::Regex::new(r"\[([^\[\]]*)\]\[([^\[\]]*)\]").unwrap());
            doc.push('\n');
            for cap in REF.captures_iter(value) {
                let id = if cap[2].is_empty() { &cap[1] } else { &cap[2] };
                write!(doc, "\n[{id}]: .").unwrap();
            }
        }
        let Ok(root) = markdown::to_mdast(&doc, &options()) else {
            return false;
        };
        let Some(Md::Paragraph(p)) = root.children().and_then(|c| c.first()) else {
            return false;
        };
        let Some(map) = Legacy::new(raw, range, value) else {
            return false;
        };
        let mut start = 0;
        for child in &p.children {
            let Some(pos) = child.position() else {
                continue;
            };
            let (a, b) = (pos.start.offset, pos.end.offset);
            if b > value.len()
                || !matches!(
                    child,
                    Md::Link(_) | Md::LinkReference(_) | Md::Image(_) | Md::ImageReference(_)
                )
            {
                continue;
            }
            self.push(&value[start..a], map.source(start, a), fmt, None);
            let saved = (self.text.len(), self.runs.len(), self.rich.len());
            if map.leaf(self, child, fmt, 0) {
                if matches!(child, Md::Link(_) | Md::LinkReference(_))
                    && let Some(run) = self.runs.get_mut(saved.1)
                {
                    run.legacy_link = Some(Box::new(LegacyLink {
                        end: self.text.len(),
                        source: map.source(a, b),
                    }));
                }
                start = b;
            } else {
                start = a;
                self.text.truncate(saved.0);
                self.runs.truncate(saved.1);
                self.rich.truncate(saved.2);
            }
        }
        if start == 0 {
            return false;
        }
        self.push(&value[start..], map.source(start, value.len()), fmt, None);
        true
    }
}
