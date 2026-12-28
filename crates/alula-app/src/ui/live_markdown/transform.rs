//! Block commands operate on mdast byte ranges; blank lines have no AST node.
use super::*;
use alula_platform::i18n::tr;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Format {
    Text,
    Heading(usize),
    Quote,
    Ordered,
    Bullets,
    Tasks,
    Table,
    Fence(&'static str, &'static str),
}

pub(super) const IMAGE_KEY: &str = "shift-cmd-i";
pub(super) const MERMAID: Format = Format::Fence("mermaid", "graph LR\nA --> B");
pub(super) const FORMATS: &[(&str, &str, Format)] = &[
    ("代码块", "alt-cmd-c", Format::Fence("", "")),
    ("表格", "alt-cmd-t", Format::Table),
    ("引用块", "alt-cmd-r", Format::Quote),
    ("有序列表", "alt-cmd-7", Format::Ordered),
    ("无序列表", "alt-cmd-8", Format::Bullets),
    ("任务列表", "alt-cmd-9", Format::Tasks),
    ("正文", "alt-cmd-0", Format::Text),
    ("一级标题", "alt-cmd-1", Format::Heading(1)),
    ("二级标题", "alt-cmd-2", Format::Heading(2)),
    ("三级标题", "alt-cmd-3", Format::Heading(3)),
    ("四级标题", "alt-cmd-4", Format::Heading(4)),
    ("五级标题", "alt-cmd-5", Format::Heading(5)),
    ("六级标题", "alt-cmd-6", Format::Heading(6)),
    (
        "Vega-Lite 图表",
        "alt-shift-cmd-v",
        Format::Fence(
            "vega-lite",
            r#"{"data":{"values":[{"x":"A","y":1},{"x":"B","y":2}]},"mark":"bar","encoding":{"x":{"field":"x","type":"nominal"},"y":{"field":"y","type":"quantitative"}}}"#,
        ),
    ),
    (
        "流程图",
        "alt-shift-cmd-f",
        Format::Fence("flowchart", "flowchart TD\nA[开始] --> B[结束]"),
    ),
    (
        "时序图",
        "alt-shift-cmd-s",
        Format::Fence("mermaid", "sequenceDiagram\n    A->>B: 你好"),
    ),
    (
        "PlantUML 时序图",
        "alt-shift-cmd-p",
        Format::Fence("plantuml", "@startuml\nAlice -> Bob: Hello\n@enduml"),
    ),
    (
        "Graphviz 图",
        "alt-shift-cmd-g",
        Format::Fence("dot", "digraph { A -> B }"),
    ),
    ("Mermaid 图表", "alt-shift-cmd-m", MERMAID),
];

impl Document {
    pub(super) fn block_range(&self, text: &str, caret: usize) -> Range<usize> {
        let i = self.ranges.partition_point(|r| r.end < caret);
        if let Some(range) = self.ranges.get(i).filter(|r| r.start <= caret) {
            return range.clone();
        }
        let start = text[..caret]
            .rfind('\n')
            .map_or(0, |i| i + 1)
            .max(self.prefix);
        let end = start
            + text[start..]
                .split(['\r', '\n'])
                .next()
                .unwrap_or_default()
                .len();
        start..end
    }
}

fn unmark(line: &str) -> &str {
    for marker in ["- [ ] ", "- [x] ", "- [X] ", "- ", "+ ", "* ", "> ", ">"] {
        if let Some(body) = line.strip_prefix(marker) {
            return body;
        }
    }
    let title = line.trim_start_matches('#');
    if (1..=6).contains(&(line.len() - title.len()))
        && let Some(body) = title.strip_prefix(' ')
    {
        return body;
    }
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() != line.len()
        && let Some(body) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
    {
        return body;
    }
    line
}

impl Format {
    pub fn apply(self, raw: &str, nl: &str) -> (String, usize) {
        let mut body = raw.replace("\r\n", "\n");
        let mut fenced = false;
        if let Some((first, rest)) = body.split_once('\n')
            && let Some(marker) = first.chars().next().filter(|c| matches!(c, '~' | '`'))
            && let n = first.chars().take_while(|c| *c == marker).count()
            && n >= 3
            && let Some((content, last)) = rest.rsplit_once('\n')
            && last.trim().len() >= n
            && last.trim().chars().all(|c| c == marker)
        {
            body = content.to_owned();
            fenced = true;
        }
        if matches!(self, Self::Table) {
            return table::from_text(&body, nl).unwrap_or_else(|| (raw.to_owned(), raw.len()));
        }
        if !fenced && !matches!(self, Self::Fence(..)) {
            body = body.split('\n').map(unmark).collect::<Vec<_>>().join("\n");
        }
        if let Self::Fence(lang, sample) = self {
            let value = if body.is_empty() { tr(sample) } else { &body };
            let fence =
                "`".repeat(3.max(value.split(|c| c != '`').map(str::len).max().unwrap_or(0) + 1));
            let open = format!("{fence}{lang}{nl}");
            let body = value.replace('\n', nl);
            let caret = open.len() + body.len();
            return (format!("{open}{body}{nl}{fence}"), caret);
        }
        let value = body
            .split('\n')
            .enumerate()
            .map(|(i, line)| match self {
                Self::Heading(level) if i == 0 => format!("{} {line}", "#".repeat(level)),
                Self::Quote => format!("> {line}"),
                Self::Ordered => format!("{}. {line}", i + 1),
                Self::Bullets => format!("- {line}"),
                Self::Tasks => format!("- [ ] {line}"),
                _ => line.to_owned(),
            })
            .collect::<Vec<_>>()
            .join(nl);
        let caret = value.len();
        (value, caret)
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, FORMATS, Format};

    #[test]
    fn alula_block_formats_keep_source_and_neighbors() {
        let raw = "第一段\r\n\r\n- 甲\r\n- 乙\r\n\r\n尾段";
        let d = Document::parse(raw);
        let list = &raw[d.block_range(raw, raw.find('乙').unwrap())];
        assert_eq!(Format::Ordered.apply(list, "\r\n").0, "1. 甲\r\n2. 乙");
        assert_eq!(Format::Tasks.apply(list, "\n").0, "- [ ] 甲\n- [ ] 乙");
        assert_eq!(Format::Heading(2).apply("# 标题", "\n").0, "## 标题");
        for (_, _, kind) in FORMATS {
            let (out, caret) = kind.apply("保留正文", "\n");
            assert!(out.contains("保留正文") && out.is_char_boundary(caret));
            if let Format::Fence(lang, _) = kind {
                let (example, _) = kind.apply("", "\n");
                let doc = Document::parse(&example);
                assert_eq!(doc.ranges.len(), 1);
                assert_eq!(doc.ranges[0], 0..example.len());
                if !lang.is_empty() {
                    assert_eq!(doc.figures.len(), 1);
                }
            }
        }
    }
}
