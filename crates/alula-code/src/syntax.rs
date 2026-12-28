use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tree_sitter::{ParseOptions, Parser, QueryCursor, QueryCursorOptions, StreamingIterator, Tree};

pub(crate) const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_CAPTURES: usize = 100_000;

use crate::grammars::{self, Grammar, Symbols};

pub(crate) fn grammar(path: &Path) -> Option<&'static Grammar> {
    grammars::get(crate::LanguageId::detect(path), true)
}

pub(crate) fn parse(grammar: &Grammar, text: &str, cancel: &AtomicBool) -> Result<Tree> {
    ensure!(
        text.len() <= MAX_SOURCE_BYTES,
        "source exceeds parser byte limit"
    );
    crate::files::check_cancel(cancel)?;
    let mut parser = Parser::new();
    parser.set_language(&grammar.language)?;
    let mut progress = |_: &tree_sitter::ParseState| cancel.load(Ordering::Relaxed);
    parser
        .parse_with_options(
            &mut |offset, _| &text.as_bytes()[offset.min(text.len())..],
            None,
            Some(ParseOptions::new().progress_callback(&mut progress)),
        )
        .context("source parsing interrupted")
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Highlight {
    pub range: Range<usize>,
    /// Borrow from the cached grammar instead of allocating per token.
    pub kind: &'static str,
}

pub fn highlight(path: &Path, text: &str) -> Result<Vec<Highlight>> {
    let spans = highlight_cancellable(None, path, text, &AtomicBool::new(false))?;
    if spans.windows(2).any(|w| w[0].range.end > w[1].range.start) {
        return Ok(crate::diff_colors::disjoint(&spans));
    }
    Ok(spans)
}

/// Only the working copy has a filesystem context. Committed and staged
/// blobs use their own declarations, never today's working tree.
pub struct HighlightProject<'a> {
    pub root: &'a Path,
    pub go_paths: [Option<PathBuf>; 3],
}

impl<'a> HighlightProject<'a> {
    pub fn new(root: &'a Path) -> Self {
        Self {
            root,
            go_paths: Default::default(),
        }
    }
}

fn binding_tokens(
    project: Option<&HighlightProject<'_>>,
    path: &Path,
    root: tree_sitter::Node<'_>,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Highlight>> {
    let lang = crate::LanguageId::detect(path);
    if lang == crate::LanguageId::Vue {
        return crate::vue::embedded(project, path, root, text, cancel);
    }
    let crate::constants::Bindings {
        parameters,
        constants,
    } = if lang == crate::LanguageId::Go {
        crate::navigation::go_bindings(project, path, root, text, cancel)?
    } else {
        crate::constants::bindings(project.map(|p| p.root), path, root, text, cancel)?
    };
    crate::files::check_cancel(cancel)?;
    let mut tokens = parameters
        .into_iter()
        .map(|range| Highlight {
            range,
            kind: "variable.special",
        })
        .chain(constants.into_iter().map(|range| Highlight {
            range,
            kind: "constant",
        }))
        .collect::<Vec<_>>();
    tokens.sort_by_key(|h| h.range.start);
    tokens.dedup_by(|a, b| a.range == b.range);
    tokens.truncate(MAX_CAPTURES);
    Ok(tokens)
}

/// Return bindings and embedded language spans for the editor's syntax overlay.
pub fn binding_highlights(
    project: Option<&HighlightProject<'_>>,
    path: &Path,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Highlight>> {
    let Some(profile) = grammars::get(crate::LanguageId::detect(path), false) else {
        return Ok(Vec::new());
    };
    let tree = parse(profile, text, cancel)?;
    binding_tokens(project, path, tree.root_node(), text, cancel)
}

/// Return sorted UTF-8 ranges, independent of the active color scheme.
pub fn constant_ranges(
    project: Option<&HighlightProject<'_>>,
    path: &Path,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Range<usize>>> {
    Ok(binding_highlights(project, path, text, cancel)?
        .into_iter()
        .filter(|h| h.kind == "constant")
        .map(|h| h.range)
        .collect())
}

pub(crate) fn highlight_cancellable(
    project: Option<&HighlightProject<'_>>,
    path: &Path,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Vec<Highlight>> {
    let Some(grammar) = grammars::get(crate::LanguageId::detect(path), false) else {
        return Ok(Vec::new());
    };
    let tree = parse(grammar, text, cancel)?;
    let mut cursor = QueryCursor::new();
    cursor.set_match_limit(1024);
    let mut progress = |_: &tree_sitter::QueryCursorState| cancel.load(Ordering::Relaxed);
    let highlights_query = grammar.highlight_query()?;
    let mut captures = cursor.captures_with_options(
        highlights_query,
        tree.root_node(),
        text.as_bytes(),
        QueryCursorOptions::new().progress_callback(&mut progress),
    );
    let mut highlights = Vec::new();
    while let Some((matched, index)) = captures.next() {
        if highlights.len() == MAX_CAPTURES {
            break;
        }
        let capture = matched.captures[*index];
        // Generic identifiers are fallbacks. Keep the same first match as
        // the editor, and never give StyledText two runs for one token.
        let range = capture.node.byte_range();
        if highlights
            .last()
            .is_some_and(|h: &Highlight| h.range == range)
        {
            continue;
        }
        highlights.push(Highlight {
            range,
            kind: highlights_query.capture_names()[capture.index as usize],
        });
    }
    crate::files::check_cancel(cancel)?;
    // Bindings also cover tokens that have no syntax capture. Supersede
    // their sub-captures (e.g. PHP's separate $ operator) as a unit.
    let bindings = binding_tokens(project, path, tree.root_node(), text, cancel)?;
    if !bindings.is_empty() {
        highlights.retain(|h| {
            let end = bindings.partition_point(|b| b.range.start <= h.range.start);
            end == 0 || bindings[end - 1].range.end < h.range.end
        });
        highlights.extend(bindings);
        highlights.sort_by_key(|h| h.range.start);
        highlights.truncate(MAX_CAPTURES);
    }
    Ok(highlights)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SymbolKind {
    Definition,
    Reference,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Symbol {
    pub path: PathBuf,
    pub name: String,
    pub kind: SymbolKind,
    pub line: usize,
    /// One-based UTF-8 byte column.
    pub column: usize,
}

/// Assignment targets must be direct module bindings. Keep attributes,
/// subscripts and names in classes, functions and comprehensions as references.
fn python_module_binding(mut node: tree_sitter::Node<'_>) -> bool {
    if node.kind() != "identifier" {
        return false;
    }
    let mut bound = false;
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "pattern_list" | "tuple_pattern" | "list_pattern" | "list_splat_pattern" => {}
            "assignment" if parent.child_by_field_name("left") == Some(node) => bound = true,
            "assignment" if bound => {}
            "expression_statement" => {
                return bound && parent.parent().is_some_and(|p| p.kind() == "module");
            }
            _ => return false,
        }
        node = parent;
    }
    false
}

fn is_constant_name(node: tree_sitter::Node<'_>) -> bool {
    let kind = node.kind();
    if !matches!(kind, "identifier" | "name") {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    match (kind, parent.kind()) {
        ("identifier", "variable_declarator")
            if parent.child_by_field_name("name") == Some(node) =>
        {
            let Some(declaration) = parent.parent() else {
                return false;
            };
            match declaration.kind() {
                "constant_declaration" => true,
                // JavaScript and TypeScript share this grammar shape. Keep local
                // bindings out of the workspace index, including block-scoped ones.
                "lexical_declaration" => {
                    declaration
                        .child_by_field_name("kind")
                        .is_some_and(|kind| kind.kind() == "const")
                        && declaration.parent().is_some_and(|scope| {
                            scope.kind() == "program"
                                || (scope.kind() == "export_statement"
                                    && scope.parent().is_some_and(|p| p.kind() == "program"))
                        })
                }
                "field_declaration" => declaration.named_child(0).is_some_and(|modifiers| {
                    modifiers.kind() == "modifiers"
                        && modifiers
                            .children(&mut modifiers.walk())
                            .any(|child| child.kind() == "final")
                }),
                _ => false,
            }
        }
        ("identifier", "enum_constant") | ("name", "enum_case") => {
            parent.child_by_field_name("name") == Some(node)
        }
        ("name", "const_element") => parent.named_child(0) == Some(node),
        _ => false,
    }
}

pub(crate) fn php_defined_constant<'source>(
    call: tree_sitter::Node<'_>,
    text: &'source str,
) -> Option<(&'source str, tree_sitter::Point)> {
    let callee = call.child_by_field_name("function")?;
    let callee = &text[callee.byte_range()];
    if !callee
        .strip_prefix('\\')
        .unwrap_or(callee)
        .eq_ignore_ascii_case("define")
    {
        return None;
    }
    let arguments = call.child_by_field_name("arguments")?;
    let mut cursor = arguments.walk();
    let mut values = arguments
        .named_children(&mut cursor)
        .filter(|node| node.kind() == "argument");
    let first = values.next()?;
    if values.next().is_none() || first.child_by_field_name("name").is_some() {
        return None;
    }
    let literal = first.named_child(0)?;
    if !matches!(literal.kind(), "string" | "encapsed_string") {
        return None;
    }
    let range = literal.byte_range();
    if !(3..=1026).contains(&range.len()) {
        return None;
    }
    let name = text.get(range.start + 1..range.end - 1)?;
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_alphabetic() || first == '_')
        || !chars.all(|ch| ch.is_alphanumeric() || ch == '_')
    {
        return None;
    }
    let mut point = literal.start_position();
    point.column += 1;
    Some((name, point))
}

pub(crate) fn index_symbols(
    grammar: &Grammar,
    text: &str,
    cancel: &AtomicBool,
    visit_tree: impl FnOnce(tree_sitter::Node<'_>) -> Result<()>,
    mut insert: impl FnMut(&str, SymbolKind, tree_sitter::Point) -> Result<()>,
) -> Result<()> {
    walk_symbols(grammar, text, cancel, visit_tree, |name, kind, point, _| {
        insert(name, kind, point)
    })
}

/// The outline needs the enclosing declaration while the syntax tree is alive.
/// Indexing and lookups keep using the same symbol stream and byte coordinates.
pub(crate) fn walk_symbols(
    grammar: &Grammar,
    text: &str,
    cancel: &AtomicBool,
    visit_tree: impl FnOnce(tree_sitter::Node<'_>) -> Result<()>,
    insert: impl FnMut(
        &str,
        SymbolKind,
        tree_sitter::Point,
        Option<tree_sitter::Node<'_>>,
    ) -> Result<()>,
) -> Result<()> {
    walk_parsed_symbols(grammar, text, cancel, None, visit_tree, insert)
}

fn walk_parsed_symbols(
    grammar: &Grammar,
    text: &str,
    cancel: &AtomicBool,
    parsed: Option<&Tree>,
    visit_tree: impl FnOnce(tree_sitter::Node<'_>) -> Result<()>,
    mut insert: impl FnMut(
        &str,
        SymbolKind,
        tree_sitter::Point,
        Option<tree_sitter::Node<'_>>,
    ) -> Result<()>,
) -> Result<()> {
    let sources = match grammar.symbols {
        Symbols::Mapper => {
            return crate::navigation::mybatis::index(text, cancel, |name, kind, point| {
                insert(name, kind, point, None)
            });
        }
        Symbols::Component => {
            let tree = parse(grammar, text, cancel)?;
            let component = crate::vue::Component::read(tree.root_node(), text, cancel)?;
            visit_tree(component.script.root_node())?;
            return component.symbols(cancel, insert);
        }
        Symbols::HighlightOnly => return Ok(()),
        Symbols::Tags(sources) => sources,
    };
    let owned;
    let tree = match parsed {
        Some(tree) => tree,
        None => {
            owned = parse(grammar, text, cancel)?;
            &owned
        }
    };
    visit_tree(tree.root_node())?;
    let mut cursor = QueryCursor::new();
    cursor.set_match_limit(1024);
    let mut progress = |_: &tree_sitter::QueryCursorState| cancel.load(Ordering::Relaxed);
    let tags = grammar.tags(sources)?;
    let mut matches = cursor.matches_with_options(
        tags,
        tree.root_node(),
        text.as_bytes(),
        QueryCursorOptions::new().progress_callback(&mut progress),
    );
    let mut tagged = HashMap::new();
    while let Some(matched) = matches.next() {
        let capture_names = tags.capture_names();
        let kind = if matched
            .captures
            .iter()
            .any(|capture| capture_names[capture.index as usize].starts_with("definition."))
        {
            SymbolKind::Definition
        } else if matched
            .captures
            .iter()
            .any(|capture| capture_names[capture.index as usize].starts_with("reference."))
        {
            SymbolKind::Reference
        } else {
            continue;
        };
        for capture in matched
            .captures
            .iter()
            .filter(|capture| capture_names[capture.index as usize] == "name")
        {
            let node = capture.node;
            if tagged.len() == MAX_CAPTURES {
                break;
            }
            tagged
                .entry(node.id())
                .and_modify(|existing: &mut SymbolKind| {
                    if kind == SymbolKind::Definition {
                        *existing = kind;
                    }
                })
                .or_insert(kind);
        }
        if tagged.len() == MAX_CAPTURES {
            break;
        }
    }
    let mut count = 0;
    let mut walker = tree.walk();
    loop {
        crate::files::check_cancel(cancel)?;
        let node = walker.node();
        if node.kind() == "function_call_expression"
            && let Some((name, point)) = php_defined_constant(node, text)
        {
            insert(name, SymbolKind::Definition, point, Some(node))?;
            count += 1;
            if count == MAX_CAPTURES {
                break;
            }
        }
        let kind = if grammar.id == crate::LanguageId::Thrift {
            // Namespace parts, annotation keys and RPC argument names use the
            // same identifier nodes as references. Only index explicit tags.
            tagged.get(&node.id()).copied()
        } else if node.kind() == "variable_name" && grammar.id == crate::LanguageId::Php {
            // PHP's sigil is part of the navigable identifier, including its
            // byte offset. Do not also index the bare child as a class name.
            let binding = node.parent().is_some_and(|parent| match parent.kind() {
                "assignment_expression" => parent.child_by_field_name("left") == Some(node),
                "simple_parameter" | "variadic_parameter" | "property_element" => {
                    parent.child_by_field_name("name") == Some(node)
                }
                _ => false,
            });
            Some(if binding {
                SymbolKind::Definition
            } else {
                SymbolKind::Reference
            })
        } else if (grammar.id == crate::LanguageId::Go
            && walker.field_name() == Some("name")
            && node.parent().is_some_and(|n| {
                matches!(
                    (n.kind(), node.kind()),
                    ("field_declaration", "field_identifier")
                        | ("var_spec" | "const_spec", "identifier")
                )
            }))
            || (grammar.id == crate::LanguageId::Python && python_module_binding(node))
            || is_constant_name(node)
            || node.parent().is_some_and(|p| {
                matches!(
                    p.kind(),
                    "annotation_type_declaration"
                        | "record_declaration"
                        | "preproc_def"
                        | "preproc_function_def"
                        | "function_signature_item"
                        | "method_elem"
                        | "method_signature"
                        | "interface_declaration"
                        | "type_alias_declaration"
                        | "property_signature"
                        | "field_declaration"
                        | "type_spec"
                ) && p.child_by_field_name("name") == Some(node)
            })
        {
            Some(SymbolKind::Definition)
        } else {
            tagged.get(&node.id()).copied().or_else(|| {
                matches!(
                    node.kind(),
                    "identifier"
                        | "type_identifier"
                        | "field_identifier"
                        | "name"
                        | "property_identifier"
                        | "package_identifier"
                )
                .then_some(SymbolKind::Reference)
            })
        };
        if let Some(kind) = kind {
            let name = &text[node.byte_range()];
            let point = node.start_position();
            if !name.is_empty() && name != "_" && name.len() <= 1024 {
                insert(name, kind, point, Some(node))?;
                count += 1;
                if count == MAX_CAPTURES {
                    break;
                }
            }
            // Tagged names can include child nodes that represent the same symbol.
        } else if walker.goto_first_child() {
            continue;
        }
        while !walker.goto_next_sibling() {
            if !walker.goto_parent() {
                return Ok(());
            }
        }
    }
    Ok(())
}

pub(crate) fn parse_source(path: &Path, text: &str, cancel: &AtomicBool) -> Result<Tree> {
    parse(
        grammar(path).context("unsupported source language")?,
        text,
        cancel,
    )
}

pub fn document_symbols(path: &Path, text: &str, cancel: &AtomicBool) -> Result<Vec<Symbol>> {
    parsed_symbols(path, text, cancel, None)
}

pub(crate) fn parsed_symbols(
    path: &Path,
    text: &str,
    cancel: &AtomicBool,
    parsed: Option<&Tree>,
) -> Result<Vec<Symbol>> {
    let mut symbols = Vec::new();
    if let Some(grammar) = grammar(path) {
        walk_parsed_symbols(
            grammar,
            text,
            cancel,
            parsed,
            |_| Ok(()),
            |name, kind, point, _| {
                symbols.push(Symbol {
                    path: path.to_owned(),
                    name: name.into(),
                    kind,
                    line: point.row + 1,
                    column: point.column + 1,
                });
                Ok(())
            },
        )?;
    }
    Ok(symbols)
}

pub fn supports_folding(path: &Path) -> bool {
    grammar(path).is_some()
}

/// Map a visible block header to the first row after its body. The syntax tree
/// excludes braces in strings and comments. Ignore incomplete delimiters.
pub fn foldable_blocks(
    path: &Path,
    text: &str,
    cancel: &AtomicBool,
) -> Result<std::collections::BTreeMap<usize, usize>> {
    let tree = parse_source(path, text, cancel)?;
    let language = crate::LanguageId::detect(path);
    let mut blocks = std::collections::BTreeMap::new();
    let mut cursor = tree.walk();
    loop {
        crate::files::check_cancel(cancel)?;
        let node = cursor.node();
        let end = node.end_position().row;
        let mut start = node.start_position().row;
        if node.is_named()
            && !node.has_error()
            && (matches!(
                node.kind(),
                "block"
                    | "class_body"
                    | "struct_type"
                    | "interface_type"
                    | "interface_body"
                    | "enum_body"
                    | "declaration_list"
                    | "field_declaration_list"
                    | "statement_block"
                    | "object_type"
                    | "compound_statement"
                    | "enum_variant_list"
                    | "match_block"
                    | "switch_block"
            ) || (language == crate::LanguageId::Thrift
                && matches!(
                    node.kind(),
                    "enum_definition"
                        | "senum_definition"
                        | "struct_definition"
                        | "union_definition"
                        | "exception_definition"
                        | "service_definition"
                        | "interaction_definition"
                        | "function_definition"
                ))
                || (language == crate::LanguageId::Vue
                    && matches!(node.kind(), "element" | "script_element" | "style_element")))
        {
            if language == crate::LanguageId::Python
                && let Some(parent) = node.parent()
            {
                start = parent.start_position().row;
            }
            if start < end {
                blocks.entry(start).or_insert(end + 1);
            }
        }
        if node.start_position().row < end && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(blocks);
            }
        }
    }
}

#[cfg(test)]
mod folding_tests {
    use super::*;
    #[test]
    fn folds_only_complete_multiline_syntax_blocks() {
        let parse = |path: &str, text: &str| {
            foldable_blocks(Path::new(path), text, &AtomicBool::new(false)).unwrap()
        };
        let src = "package demo\nfunc read() {\n if ok {\n  println(\"}\")\n }\n}\n// {\n// }\nfunc once() {}\n";
        assert_eq!(
            parse("demo.go", src).into_iter().collect::<Vec<_>>(),
            vec![(1, 6), (2, 5)]
        );
        assert_eq!(
            parse("demo.py", "def f(x):\n    print(x)\n    return x\n").get(&0),
            Some(&3)
        );
        assert_eq!(
            parse("Demo.java", "class Demo {\n void f() {\n }\n}\n").get(&0),
            Some(&4)
        );
        assert!(parse("broken.rs", "fn broken() {\n abc();\n").is_empty());
        assert!(foldable_blocks(Path::new("test.go"), src, &AtomicBool::new(true)).is_err());
    }
}
