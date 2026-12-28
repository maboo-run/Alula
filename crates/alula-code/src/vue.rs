//! Vue single-file components share one coordinate system across grammars.
//! Only top-level script/style blocks contribute code. Template expressions
//! come from directive values and interpolation gaps between HTML nodes.
use crate::{
    Highlight, HighlightProject,
    files::check_cancel,
    syntax::{self, MAX_CAPTURES},
};
use anyhow::Result;
use std::{ops::Range, path::Path, sync::atomic::AtomicBool};
use tree_sitter::Node;

mod bindings;
mod store;
pub(crate) use bindings::{Component, Link, Site, key, returned_object, returned_value, visit};
pub(crate) use store::StoreKey;

/// A transient sibling of the SFC, only sent to the TypeScript server.
pub(crate) struct ScriptDocument {
    pub text: String,
    pub extension: &'static str,
    pub offset: usize,
}

type Span = Range<usize>;

#[derive(Clone)]
struct TemplateLocal {
    names: Span,
    value: Span,
    element: Span,
}

struct Listener {
    tag: Span,
    event: Span,
    handler: Span,
}

#[derive(Default)]
struct Blocks {
    scripts: Vec<Span>,
    setup: Option<Span>,
    styles: Vec<Span>,
    expressions: Vec<Span>,
    tags: Vec<Span>,
    props: Vec<(Span, Span)>,
    refs: Vec<(Span, Span)>,
    listeners: Vec<Listener>,
    // A v-for/slot binding is available only within its element.
    locals: Vec<TemplateLocal>,
    typed: bool,
    jsx: bool,
}

fn attribute<'a>(node: Node<'_>, text: &'a str) -> Option<(&'a str, Option<Span>)> {
    let name = node.named_child(0)?;
    let value = node.named_child(1).and_then(|value| {
        if value.kind() == "quoted_attribute_value" {
            value.named_child(0)
        } else {
            Some(value)
        }
    });
    Some((&text[name.byte_range()], value.map(|n| n.byte_range())))
}

impl Blocks {
    fn read(root: Node<'_>, text: &str, cancel: &AtomicBool) -> Result<Self> {
        let mut blocks = Self::default();
        for block in root.named_children(&mut root.walk()) {
            check_cancel(cancel)?;
            let Some(tag) = block.named_child(0).filter(|n| n.kind() == "start_tag") else {
                continue;
            };
            let Some(name) = tag.named_child(0) else {
                continue;
            };
            let mut setup = false;
            let mut lang = "";
            for attr in tag
                .named_children(&mut tag.walk())
                .filter(|a| a.kind() == "attribute")
            {
                match attribute(attr, text) {
                    Some(("lang", Some(range))) => lang = &text[range],
                    Some(("setup", _)) => setup = true,
                    _ => {}
                }
            }
            let body = tag.end_byte()
                ..block
                    .named_children(&mut block.walk())
                    .find(|n| n.kind() == "end_tag")
                    .map_or(block.end_byte(), |n| n.start_byte());
            if body.is_empty() {
                continue;
            }
            match &text[name.byte_range()] {
                "script"
                    if matches!(
                        lang,
                        "" | "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx"
                    ) =>
                {
                    blocks.typed |= matches!(lang, "ts" | "typescript" | "tsx");
                    // JSX with HTML-style attributes is common in Vue 2 render
                    // callbacks even in a plain <script>. JS error recovery can
                    // otherwise split the rest of the options object.
                    let code = &text[body.clone()];
                    blocks.jsx |= matches!(lang, "tsx" | "jsx")
                        || (!blocks.typed && (code.contains("</") || code.contains("/>")));
                    if setup {
                        blocks.setup = Some(body.clone());
                    }
                    blocks.scripts.push(body);
                }
                "style" => blocks.styles.push(body),
                "template" if matches!(lang, "" | "html") => {
                    blocks.template(block, text, cancel)?
                }
                _ => {}
            }
        }
        Ok(blocks)
    }

    fn extension(&self) -> &'static str {
        if self.jsx {
            "tsx"
        } else if self.typed {
            "ts"
        } else {
            "js"
        }
    }

    fn interpolations(&mut self, text: &str, gap: Span) {
        let mut at = gap.start;
        while at < gap.end && self.expressions.len() < MAX_CAPTURES {
            let Some(open) = text[at..gap.end].find("{{") else {
                break;
            };
            let start = at + open + 2;
            let Some(close) = text[start..gap.end].find("}}") else {
                break;
            };
            if close > 0 {
                self.expressions.push(start..start + close);
            }
            at = start + close + 2;
        }
    }

    fn template(&mut self, root: Node<'_>, text: &str, cancel: &AtomicBool) -> Result<()> {
        let mut cursor = root.walk();
        let mut last = root.start_byte();
        loop {
            check_cancel(cancel)?;
            if self.expressions.len() + self.props.len() + self.refs.len() + self.tags.len()
                >= MAX_CAPTURES
            {
                return Ok(());
            }
            let node = cursor.node();
            match node.kind() {
                "element" => {
                    let pre = node.named_child(0).is_some_and(|tag| {
                        tag.named_children(&mut tag.walk()).any(|a| {
                            a.kind() == "attribute"
                                && attribute(a, text).is_some_and(|(name, _)| name == "v-pre")
                        })
                    });
                    if !pre && cursor.goto_first_child() {
                        continue;
                    }
                    self.interpolations(text, last..node.start_byte());
                    last = node.end_byte();
                }
                "start_tag" | "self_closing_tag" | "end_tag" => {
                    self.interpolations(text, last..node.start_byte());
                    last = node.end_byte();
                    if node.parent() != Some(root) {
                        self.tag(node, text);
                    }
                }
                "comment" | "script_element" | "style_element" => {
                    self.interpolations(text, last..node.start_byte());
                    last = node.end_byte();
                }
                _ => {}
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return Ok(());
                }
            }
        }
    }

    fn tag(&mut self, node: Node<'_>, text: &str) {
        let Some(tag) = node.named_child(0) else {
            return;
        };
        let component = text[tag.byte_range()].contains(char::is_uppercase)
            || text[tag.byte_range()].contains('-');
        if component {
            self.tags.push(tag.byte_range());
        }
        for attr in node
            .named_children(&mut node.walk())
            .filter(|n| n.kind() == "attribute")
        {
            let Some((key, value)) = attribute(attr, text) else {
                continue;
            };
            if self.expressions.len() + self.props.len() + self.refs.len() >= MAX_CAPTURES {
                break;
            }
            if key == "ref"
                && let Some(value) = value
            {
                self.refs.push((value, tag.byte_range()));
                continue;
            }
            if let Some(event) = key.strip_prefix('@').or_else(|| key.strip_prefix("v-on:"))
                && let Some(handler) = value.clone()
            {
                let start = attr.start_byte() + key.len() - event.len();
                let name = event.split('.').next().unwrap_or_default();
                if !name.is_empty() && !name.starts_with('[') {
                    self.listeners.push(Listener {
                        tag: tag.byte_range(),
                        event: start..start + name.len(),
                        handler,
                    });
                }
            }
            let slot = key == "slot-scope" || key.starts_with('#') || key.starts_with("v-slot");
            let directive = slot || key.starts_with([':', '@', '.']) || key.starts_with("v-");
            let bound = key
                .strip_prefix(':')
                .or_else(|| key.strip_prefix("v-bind:"));
            if component && let Some(prop) = bound.or((!directive).then_some(key)) {
                let start = attr.start_byte() + key.len() - prop.len();
                let name = prop.split('.').next().unwrap_or_default();
                if !name.is_empty() && !name.starts_with('[') {
                    self.props
                        .push((start..start + name.len(), tag.byte_range()));
                }
            }
            let Some(range) = value.filter(|r| directive && !r.is_empty()) else {
                continue;
            };
            let raw = &text[range.clone()];
            let binding = if key == "v-for" {
                raw.find(" in ").or_else(|| raw.find(" of "))
            } else if slot {
                Some(raw.len())
            } else {
                None
            };
            if let Some(len) = binding
                && let Some(element) = node.parent()
            {
                // The collection expression is evaluated outside the new scope.
                self.locals.push(TemplateLocal {
                    names: range.start..range.start + len,
                    value: range.clone(),
                    element: element.byte_range(),
                });
            }
            self.expressions.push(range);
        }
    }
}

// A single parse per language, even for thousands of interpolations. Retain
// every newline and byte column, including multibyte text before inline blocks.
fn project(text: &str, ranges: &[Span], expressions: bool) -> String {
    let mut bytes: Vec<_> = text
        .bytes()
        .map(|b| if b == b'\n' { b } else { b' ' })
        .collect();
    for r in ranges {
        bytes[r.clone()].copy_from_slice(&text.as_bytes()[r.clone()]);
        if expressions && r.end < bytes.len() && bytes[r.end] != b'\n' {
            bytes[r.end] = b';';
        }
    }
    String::from_utf8(bytes).expect("projections copy complete UTF-8 ranges")
}

pub(crate) fn embedded(
    project_root: Option<&HighlightProject<'_>>,
    path: &Path,
    root: Node<'_>,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Highlight>> {
    let blocks = Blocks::read(root, text, cancel)?;
    let mut result = Vec::new();
    for (ranges, ext, expressions) in [
        (&blocks.scripts, blocks.extension(), false),
        (&blocks.expressions, "ts", true),
        (&blocks.styles, "css", false),
    ] {
        if ranges.is_empty() {
            continue;
        }
        check_cancel(cancel)?;
        let source = project(text, ranges, expressions);
        let spans = syntax::highlight_cancellable(
            project_root,
            &path.with_extension(ext),
            &source,
            cancel,
        )?;
        // Synthetic separators never style the surrounding quotes or braces.
        result.extend(spans.into_iter().filter(|h| {
            let i = ranges.partition_point(|r| r.end <= h.range.start);
            ranges
                .get(i)
                .is_some_and(|r| r.start <= h.range.start && h.range.end <= r.end)
        }));
    }
    result.sort_by_key(|h| h.range.start);
    result.truncate(MAX_CAPTURES);
    Ok(crate::diff_colors::disjoint(&result))
}

impl Blocks {
    fn script(&self, text: &str, cancel: &AtomicBool) -> Result<tree_sitter::Tree> {
        let grammar = syntax::grammar(Path::new(&format!("script.{}", self.extension()))).unwrap();
        syntax::parse(grammar, &project(text, &self.scripts, false), cancel)
    }
}

pub(crate) fn edit_script(text: &str, cancel: &AtomicBool) -> Result<(ScriptDocument, Vec<Span>)> {
    let html = syntax::parse(
        crate::grammars::get(crate::LanguageId::Vue, false).unwrap(),
        text,
        cancel,
    )?;
    let blocks = Blocks::read(html.root_node(), text, cancel)?;
    Ok((
        ScriptDocument {
            text: project(text, &blocks.scripts, false),
            extension: blocks.extension(),
            offset: 0,
        },
        blocks.scripts,
    ))
}

pub(crate) fn script(text: &str, cancel: &AtomicBool) -> Result<tree_sitter::Tree> {
    let html = syntax::parse(
        crate::grammars::get(crate::LanguageId::Vue, false).unwrap(),
        text,
        cancel,
    )?;
    Blocks::read(html.root_node(), text, cancel)?.script(text, cancel)
}

/// The reverse index records Vue component and mixin paths. Plain script
/// modules only contribute the Vuex marker used to find store definitions.
pub(crate) fn visit_imports(
    language: crate::LanguageId,
    path: &Path,
    root: Node<'_>,
    text: &str,
    mut emit: impl FnMut(&Path) -> Result<()>,
) -> Result<()> {
    use crate::LanguageId::{JavaScript, Vue};
    let mixins = (language == Vue).then(|| mixin_names(root, text));
    for item in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "import_statement")
    {
        let Some(spec) = item.child_by_field_name("source").and_then(module_source) else {
            continue;
        };
        let spec = &text[spec.byte_range()];
        let Some(names) = &mixins else {
            if spec == "vuex" {
                emit(Path::new(spec))?;
            }
            continue;
        };
        let mixin = item
            .named_children(&mut item.walk())
            .find(|n| n.kind() == "import_clause")
            .and_then(|n| n.named_child(0))
            .is_some_and(|n| names.contains(&text[n.byte_range()]));
        for target in crate::navigation::ecma_paths(path, spec) {
            let lang = crate::LanguageId::detect(&target);
            if lang == Vue || (mixin && lang.compatible(JavaScript)) {
                emit(&target)?;
            }
        }
    }
    Ok(())
}

/// Only syntax-confirmed, literal module sources are paths. Keep ordinary
/// strings, interpolated URLs and computed import arguments out of navigation.
pub(crate) fn module_source(n: Node<'_>) -> Option<Node<'_>> {
    if n.kind() != "string" || n.named_child_count() != 1 {
        return None;
    }
    let parent = n.parent()?;
    match parent.kind() {
        "import_statement" | "export_statement"
            if parent.child_by_field_name("source") == Some(n) =>
        {
            n.named_child(0)
        }
        "arguments"
            if parent.named_child(0) == Some(n)
                && parent.parent()?.child_by_field_name("function")?.kind() == "import" =>
        {
            n.named_child(0)
        }
        _ => None,
    }
}

/// A static member name, including a literal string subscript.
pub(crate) fn access<'t>(node: Node<'t>) -> Option<(Node<'t>, Node<'t>)> {
    let obj = node.child_by_field_name("object")?;
    let property = match node.kind() {
        "member_expression" => node.child_by_field_name("property")?,
        "subscript_expression" => {
            let index = node.child_by_field_name("index")?;
            if index.kind() != "string" || index.named_child_count() != 1 {
                return None;
            }
            index.named_child(0)?
        }
        _ => return None,
    };
    Some((obj, property))
}

// A script imported for side effects or as a helper does not acquire the
// component instance. Only explicit mixins and extends bind that receiver.
pub(crate) fn mixin_names<'a>(root: Node<'_>, text: &'a str) -> std::collections::HashSet<&'a str> {
    let mut names = std::collections::HashSet::new();
    for item in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "export_statement")
    {
        let Some(mut options) = item.child_by_field_name("value") else {
            continue;
        };
        if options.kind() == "call_expression"
            && let Some(arg) = options
                .child_by_field_name("arguments")
                .and_then(|n| n.named_child(0))
        {
            options = arg;
        }
        for entry in options.named_children(&mut options.walk()) {
            let Some(label) = key(entry) else { continue };
            let Some(value) = entry.child_by_field_name("value") else {
                continue;
            };
            match &text[label.byte_range()] {
                "extends" if value.kind() == "identifier" => {
                    names.insert(&text[value.byte_range()]);
                }
                "mixins" if value.kind() == "array" => {
                    names.extend(
                        value
                            .named_children(&mut value.walk())
                            .filter(|n| n.kind() == "identifier")
                            .map(|n| &text[n.byte_range()]),
                    );
                }
                _ => {}
            }
        }
    }
    names
}
