//! Map searchable names to the same commands as the block and inline menus.
//! Keep the most frequent insertions at the top and TOC one Up key away.
use super::super::{
    Command, Format,
    formatting::{self, FormatText},
    insert::Insert,
    transform,
};
use alula_platform::i18n::tr;
use std::sync::LazyLock;

pub(super) struct Entry {
    pub name: &'static str,
    keys: &'static str,
    pub command: Command,
}

impl Entry {
    pub fn alias(&self) -> &'static str {
        self.keys.split_ascii_whitespace().next().unwrap()
    }

    fn matches(&self, query: &str) -> bool {
        self.name.contains(query)
            || (!query.is_empty()
                && tr(self.name)
                    .as_bytes()
                    .windows(query.len())
                    .any(|part| part.eq_ignore_ascii_case(query.as_bytes())))
            || self
                .keys
                .split_ascii_whitespace()
                .any(|key| key.starts_with(query))
    }
}

pub(super) fn matching(query: &str) -> Vec<&'static Entry> {
    let query = query.to_ascii_lowercase();
    let mut results: Vec<_> = ALL.iter().filter(|e| e.matches(&query)).collect();
    // "链接" also occurs in the names of Wiki and reference links.
    if let Some(i) = results.iter().position(|e| {
        tr(e.name).eq_ignore_ascii_case(&query) || e.name == query || e.alias() == query
    }) {
        results[..=i].rotate_right(1);
    }
    results
}

fn insert(name: &'static str, keys: &'static str, kind: Insert) -> Entry {
    Entry {
        name,
        keys,
        command: Command::Insert(kind),
    }
}

pub(super) static ALL: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    use FormatText::Pair;
    use Insert::*;
    let mut entries = Vec::new();
    for &(name, _, kind) in transform::FORMATS {
        let keys = match kind {
            Format::Text => continue, // The current line is already empty text.
            Format::Heading(n) => ["h1", "h2", "h3", "h4", "h5", "h6"][n - 1],
            Format::Table => "table grid",
            Format::Quote => "quote blockquote",
            Format::Tasks => "todo task checkbox",
            Format::Ordered => "ol ordered numbered",
            Format::Bullets => "ul bullet unordered",
            Format::Fence("", _) => "code fence",
            k if k == transform::MERMAID => "mermaid",
            Format::Fence("mermaid", _) => "sequence",
            Format::Fence("vega-lite", _) => "vega-lite chart",
            Format::Fence("flowchart", _) => "flowchart",
            Format::Fence("dot", _) => "graphviz dot",
            Format::Fence(lang, _) => lang,
        };
        entries.push(insert(name, keys, Block(kind)));
    }
    entries.extend([
        insert("数学公式", "math latex", Math),
        insert("提示块", "note callout", Callout("NOTE")),
        Entry {
            name: "图片",
            keys: "image img picture",
            command: Command::Image,
        },
        insert("分隔线", "hr divider", Divider),
        insert("折叠区", "details fold", Details),
        insert("定义列表", "definition dl", Definition),
        insert("脚注", "footnote", Footnote),
        insert("引用式链接", "reference ref", Reference),
        insert("Wiki 链接", "wiki", Inline(FormatText::WIKI)),
    ]);
    for &(name, _, kind) in formatting::COMMANDS {
        let (name, keys) = match kind {
            FormatText::Emphasis("**") => (name, "bold strong"),
            FormatText::Emphasis("*") => (name, "italic em"),
            FormatText::Emphasis("~~") => (name, "strike del"),
            FormatText::Code => ("行内代码", "inline code-inline"),
            FormatText::Link => (name, "link url"),
            _ => (name, name),
        };
        entries.push(insert(name, keys, Inline(kind)));
    }
    entries.extend([
        insert("高亮", "highlight mark", Inline(FormatText::HIGHLIGHT)),
        insert("下划线", "underline", Inline(Pair("<u>", "</u>", "文字"))),
        insert("上标", "sup", Inline(FormatText::SUP)),
        insert("下标", "sub", Inline(FormatText::SUB)),
        insert(
            "键盘按键",
            "kbd key",
            Inline(Pair("<kbd>", "</kbd>", "Enter")),
        ),
        insert(
            "行内公式",
            "formula inline-math",
            Inline(Pair("$", "$", "x")),
        ),
        insert("强制换行", "br break", Break),
        insert("技巧块", "tip", Callout("TIP")),
        insert("重要块", "important", Callout("IMPORTANT")),
        insert("警告块", "warning warn", Callout("WARNING")),
        insert("注意块", "caution", Callout("CAUTION")),
    ]);

    entries.push(insert("目录", "toc contents", Contents));
    entries.sort_by_key(|e| match e.command {
        Command::Insert(Block(Format::Heading(n @ 1..=3))) => n,
        Command::Insert(Block(Format::Table)) => 4,
        Command::Insert(Block(Format::Fence("", _))) => 5,
        Command::Insert(Block(k)) if k == transform::MERMAID => 6,
        Command::Insert(Math) => 7,
        Command::Insert(Callout("NOTE")) => 8,
        Command::Image => 9,
        Command::Insert(Block(Format::Fence(..))) => 11,
        Command::Insert(Contents) => 12,
        _ => 10,
    });
    entries
});
