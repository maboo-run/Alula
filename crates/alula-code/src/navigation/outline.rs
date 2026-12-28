use super::*;
use alula_platform::i18n::tr;
use tree_sitter::Node;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutlineKind {
    Heading(u8),
    Interface,
    Namespace,
    Struct,
    Type,
    Function,
    Method,
    Field,
    Constant,
    Variable,
}

#[derive(Debug)]
pub struct OutlineItem {
    pub target: Target,
    pub kind: OutlineKind,
    pub label: String,
    /// Inclusive, zero-based last source row of this declaration.
    pub end_row: usize,
    /// An earlier index in this same source-ordered snapshot.
    pub parent: Option<usize>,
}

fn classify(declaration: Node<'_>, nested: bool) -> OutlineKind {
    use OutlineKind::*;
    match declaration.kind() {
        "type_spec" => match declaration.child_by_field_name("type").map(|t| t.kind()) {
            Some("interface_type") => Interface,
            Some("struct_type") => Struct,
            _ => Type,
        },
        "trait_item" | "interface_declaration" | "annotation_type_declaration" => Interface,
        "struct_item"
        | "struct_specifier"
        | "record_declaration"
        | "class_definition"
        | "class_declaration"
        | "abstract_class_declaration" => Struct,
        "enum_declaration"
        | "enum_item"
        | "type_item"
        | "type_alias_declaration"
        | "type_definition" => Type,
        "namespace_definition" => Namespace,
        "method_declaration"
        | "constructor_declaration"
        | "compact_constructor_declaration"
        | "method_definition"
        | "method_elem"
        | "method_signature"
        | "function_signature_item" => Method,
        "function_item"
        | "function_declaration"
        | "function_declarator"
        | "function_definition"
        | "generator_function_declaration" => {
            if nested || declaration.child_by_field_name("receiver").is_some() {
                Method
            } else {
                Function
            }
        }
        "property_signature"
        | "field_declaration"
        | "property_element"
        | "public_field_definition" => Field,
        "variable_declarator"
            if declaration
                .child_by_field_name("value")
                .is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression")) =>
        {
            Function
        }
        "variable_declarator"
            if declaration.parent().is_some_and(|d| {
                d.kind() == "lexical_declaration"
                    && d.child_by_field_name("kind")
                        .is_some_and(|k| k.kind() == "const")
            }) =>
        {
            Constant
        }
        "const_item"
        | "const_element"
        | "const_spec"
        | "enum_constant"
        | "enum_case"
        | "preproc_def"
        | "preproc_function_def" => Constant,
        _ => Variable,
    }
}

// Include Java fields and constructors in the outline without introducing
// duplicate definitions into ordinary class or local-variable lookups.
fn java_member(node: Node<'_>) -> Option<OutlineKind> {
    let decl = node.parent()?;
    if decl.child_by_field_name("name") != Some(node) {
        return None;
    }
    match decl.kind() {
        "constructor_declaration" | "compact_constructor_declaration" => Some(OutlineKind::Method),
        "variable_declarator" => {
            let field = decl.parent()?;
            match field.kind() {
                "constant_declaration" => Some(OutlineKind::Constant),
                "field_declaration" => {
                    let constant = field.named_child(0).is_some_and(|mods| {
                        mods.kind() == "modifiers"
                            && ["static", "final"]
                                .iter()
                                .all(|m| mods.children(&mut mods.walk()).any(|c| c.kind() == *m))
                    });
                    Some(if constant {
                        OutlineKind::Constant
                    } else {
                        OutlineKind::Field
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

// Only use parameter names. An initializer, type expression or function body
// can be arbitrarily long and may contain sensitive literals.
fn signature(declaration: Node<'_>, text: &str, lang: LanguageId) -> String {
    let parameters = if lang == LanguageId::Thrift {
        thrift::child(declaration, "parameters")
    } else {
        declaration.child_by_field_name("parameters")
    };
    let Some(parameters) = parameters else {
        return String::new();
    };
    let mut names = vec![];
    let mut cursor = parameters.walk();
    'outer: for param in parameters
        .named_children(&mut cursor)
        .filter(|p| !p.is_extra())
    {
        let mut walk = param.walk();
        let mut declared = param.children_by_field_name("name", &mut walk).peekable();
        let fallback = (declared.peek().is_none()).then(|| match param.kind() {
            "parameter" if lang == LanguageId::Thrift => {
                thrift::child(param, "identifier").unwrap_or(param)
            }
            "typed_parameter" => param.named_child(0).unwrap_or(param),
            _ => param.child_by_field_name("pattern").unwrap_or(param),
        });
        for node in declared.chain(fallback) {
            if names.len() >= 5 {
                names.push("…");
                break 'outer;
            }
            let name = &text[node.byte_range()];
            if name.len() <= 96 && name.chars().all(is_identifier) {
                names.push(name);
            } else {
                names.push("…");
            }
        }
    }
    format!("({})", names.join(", "))
}

#[derive(Debug, Default)]
pub struct OutlineSnapshot {
    pub items: Vec<OutlineItem>,
    /// The syntax walk reached its capture budget (including references).
    pub truncated: bool,
}

/// Share inline text normalization between the outline and rendered links.
/// The byte offset points past the heading marker, including inside lists.
pub fn markdown_heading(node: &markdown::mdast::Node) -> Option<(usize, String)> {
    use markdown::mdast::Node;
    fn title(node: &Node, label: &mut String) {
        match node {
            Node::Text(t) => label.push_str(&t.value),
            Node::InlineCode(c) => label.push_str(&c.value),
            Node::InlineMath(m) => label.push_str(&m.value),
            Node::Image(image) => label.push_str(&image.alt),
            Node::ImageReference(image) => label.push_str(&image.alt),
            Node::Break(_) => label.push(' '),
            _ => {
                if let Some(children) = node.children() {
                    for child in children {
                        title(child, label);
                    }
                }
            }
        }
    }

    let Node::Heading(heading) = node else {
        return None;
    };
    let first = heading.children.first()?.position()?;
    let mut label = String::new();
    title(node, &mut label);
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    (!label.is_empty()).then_some((first.start.offset, label))
}

fn markdown_outline(
    source: &SourceId,
    text: String,
    cancel: &AtomicBool,
) -> Result<OutlineSnapshot> {
    use markdown::mdast::Node;

    check_cancel(cancel)?;
    let document = Document::new(text);
    let body = document
        .text
        .strip_prefix('\u{feff}')
        .unwrap_or(&document.text);
    let prefix = document.text.len() - body.len();
    let root = markdown::to_mdast(body, &crate::markdown_options())
        .map_err(|err| anyhow::anyhow!("{err}"))?;
    let mut outline = OutlineSnapshot::default();
    let mut parents = Vec::new();
    let mut pending = vec![&root];
    while let Some(node) = pending.pop() {
        check_cancel(cancel)?;
        let Node::Heading(heading) = node else {
            if let Some(children) = node.children() {
                pending.extend(children.iter().rev());
            }
            continue;
        };
        let Some((offset, label)) = markdown_heading(node) else {
            continue;
        };
        let offset = prefix + offset;
        let row = document.lines.partition_point(|&at| at <= offset) - 1;
        let position = Position {
            row,
            byte: offset - document.lines[row],
        };
        let Some(target) = document.target(source.clone(), position, Evidence::Document) else {
            continue;
        };
        while parents
            .last()
            .is_some_and(|&(depth, _)| depth >= heading.depth)
        {
            parents.pop();
        }
        outline.items.push(OutlineItem {
            target,
            kind: OutlineKind::Heading(heading.depth),
            label: crate::chapter_label(node, label),
            end_row: row,
            parent: parents.last().map(|&(_, i)| i),
        });
        parents.push((heading.depth, outline.items.len() - 1));
        if outline.items.len() == crate::syntax::MAX_CAPTURES {
            outline.truncated = true;
            break;
        }
    }
    Ok(outline)
}

// The virtual outline needs the entire file, independently of the result limit
// for cross-file navigation. Keep the parser's existing resource bounds.
pub fn outline_snapshot(
    source: &SourceId,
    text: String,
    cancel: &AtomicBool,
) -> Result<OutlineSnapshot> {
    if LanguageId::detect(source.path()) == LanguageId::Markdown {
        return markdown_outline(source, text, cancel);
    }
    let Some(grammar) = crate::syntax::grammar(source.path()) else {
        return Ok(OutlineSnapshot::default());
    };
    let document = Document::new(text);
    let mut items = Vec::new();
    let mut containers: Vec<(usize, usize)> = vec![];
    let mut captures = 0;
    crate::syntax::walk_symbols(
        grammar,
        &document.text,
        cancel,
        |_| Ok(()),
        |name, kind, point, node| {
            captures += 1;
            let member = match grammar.id {
                LanguageId::Java => node.and_then(java_member),
                LanguageId::Php
                    if node.and_then(|n| n.parent()).is_some_and(|p| {
                        matches!(p.kind(), "simple_parameter" | "variadic_parameter")
                    }) =>
                {
                    return Ok(());
                }
                _ => None,
            };
            if kind != SymbolKind::Definition && member.is_none() {
                return Ok(());
            }
            let Some(target) = document.target(
                source.clone(),
                Position {
                    row: point.row,
                    byte: point.column,
                },
                Evidence::Document,
            ) else {
                return Ok(());
            };
            let mut label = name.to_owned();
            let mut parent = None;
            let mut end_row = point.row;
            let mut kind = OutlineKind::Constant;
            if let Some(node) = node
                && let Some(declaration) = node.parent()
            {
                while containers
                    .last()
                    .is_some_and(|(_, end)| *end <= node.start_byte())
                {
                    containers.pop();
                }
                parent = containers.last().map(|(i, _)| *i);
                kind = if grammar.id == LanguageId::Thrift {
                    thrift::declaration(node, declaration)
                } else {
                    member.unwrap_or_else(|| classify(declaration, parent.is_some()))
                };
                // C/C++ attach the name to the declarator, outside the body.
                let extent = if declaration.kind() == "function_declarator" {
                    declaration
                        .parent()
                        .filter(|p| p.kind() == "function_definition")
                        .unwrap_or(declaration)
                } else {
                    declaration
                };
                end_row = extent.end_position().row;
                if grammar.id == LanguageId::Python
                    && kind == OutlineKind::Variable
                    && name.chars().any(char::is_uppercase)
                    && !name.chars().any(char::is_lowercase)
                {
                    kind = OutlineKind::Constant;
                }
                if matches!(kind, OutlineKind::Method | OutlineKind::Function) {
                    label.push_str(&signature(declaration, &document.text, grammar.id));
                }
                if matches!(
                    kind,
                    OutlineKind::Struct | OutlineKind::Interface | OutlineKind::Type
                ) {
                    containers.push((items.len(), declaration.end_byte()));
                }
            }
            items.push(OutlineItem {
                target,
                kind,
                label,
                end_row,
                parent,
            });
            Ok(())
        },
    )?;
    Ok(OutlineSnapshot {
        items,
        truncated: captures >= crate::syntax::MAX_CAPTURES,
    })
}

pub fn outline_items(
    source: &SourceId,
    text: String,
    cancel: &AtomicBool,
) -> Result<Vec<OutlineItem>> {
    outline_snapshot(source, text, cancel).map(|snapshot| snapshot.items)
}

pub fn outline(source: &SourceId, text: String, cancel: &AtomicBool) -> Result<Resolution> {
    let OutlineSnapshot { items, truncated } = outline_snapshot(source, text, cancel)?;
    Ok(Resolution {
        deferred: Vec::new(),
        server: None,
        method_labels: Default::default(),
        name: tr("本文件大纲").into(),
        intent: Intent::Declaration,
        targets: items.into_iter().map(|item| item.target).collect(),
        truncated,
    })
}

// Resolve names against the exact queried document (including unsaved source
// and LSP snapshots). Keep the snippet, target position and ranking intact.
fn possible_method_offset(doc: &Document, pos: Position) -> Option<usize> {
    let at = doc.lines.get(pos.row)?.checked_add(pos.byte)?;
    let bytes = doc.text.as_bytes().get(at..)?;
    // An owner must precede its method. JDT often returns 0:0 for every class
    // in a library, which would otherwise cause a full parse per candidate.
    let name_byte =
        |&b: &u8| !b.is_ascii() || b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$');
    if at == 0 || !name_byte(bytes.first()?) {
        return None;
    }
    // Reject clear type/field declarations only. A comment, Python type
    // parameters, a continuation or a long name still needs the grammar.
    let next = bytes
        .iter()
        .copied()
        .take(128)
        .skip_while(name_byte)
        .find(|b| !b.is_ascii_whitespace());
    if matches!(
        next,
        Some(b'{' | b'<' | b':' | b';' | b'=' | b',' | b'.' | b')' | b'a'..=b'z' | b'A'..=b'Z')
    ) {
        return None;
    }
    Some(at)
}

pub(super) fn method_labels(search: &Search<'_>, targets: &[Target]) -> HashMap<usize, String> {
    let mut labels = HashMap::new();
    if targets.len() < 2 || search.q.intent == Intent::References {
        return labels;
    }
    let mut groups = HashMap::new();
    for (i, target) in targets.iter().enumerate() {
        if matches!(
            LanguageId::detect(target.source.path()),
            LanguageId::Python | LanguageId::Java | LanguageId::Php
        ) {
            groups
                .entry(&target.source)
                .or_insert_with(Vec::new)
                .push(i);
        }
    }
    for (source, indices) in groups {
        if search.q.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let Some(doc) = search.docs.get(source) else {
            continue;
        };
        let mut offsets = indices
            .into_iter()
            .filter_map(|i| Some((i, possible_method_offset(doc, targets[i].position)?)))
            .peekable();
        if offsets.peek().is_none() {
            continue;
        }
        let Ok(tree) = crate::syntax::parse_source(source.path(), &doc.text, search.q.cancel)
        else {
            continue;
        };
        for (i, at) in offsets {
            let Some(name) = tree.root_node().named_descendant_for_byte_range(at, at + 1) else {
                continue;
            };
            let Some(decl) = name.parent() else { continue };
            if !matches!(decl.kind(), "method_declaration" | "function_definition")
                || decl.child_by_field_name("name") != Some(name)
            {
                continue;
            }
            let mut owner = decl.parent();
            while let Some(node) = owner {
                match node.kind() {
                    "class_declaration"
                    | "class_definition"
                    | "interface_declaration"
                    | "trait_declaration"
                    | "record_declaration"
                    | "enum_declaration" => {
                        if let Some(class) = node.child_by_field_name("name") {
                            labels.insert(
                                i,
                                format!(
                                    "{}.{}",
                                    &doc.text[class.byte_range()],
                                    &doc.text[name.byte_range()]
                                ),
                            );
                        }
                        break;
                    }
                    "function_definition" | "method_declaration" | "anonymous_class" => break,
                    _ => owner = node.parent(),
                }
            }
        }
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_method_parse_for_file_headers_and_type_declarations() {
        let doc = Document::new("// header\n/* doc */ class Impl<K> { int value; }".into());
        for needle in ["//", "/*", "Impl", "value"] {
            let at = doc.text.find(needle).unwrap();
            let pos = Position::at(&doc.text, at).unwrap();
            assert_eq!(possible_method_offset(&doc, pos), None);
        }
    }

    #[test]
    fn method_labels_preserve_same_name_owners_and_nontrivial_signatures() {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in [
            (
                "Classes.java",
                "// header\nclass A<T> { <U> U 查询 /* generic */\n(U v) { return v; } }\n\
                 class B { int 查询\n() { return 0; } }",
            ),
            (
                "classes.py",
                "# header\nclass A:\n    def 查询[T](self, v: T): return v\n\
                 class B:\n    def 查询 \\\n        (self): pass",
            ),
            (
                "classes.php",
                "<?php\nclass A { function &查询 /* ref */\n($x) { return $x; } }\n\
                 class B { function 查询\n() {} }",
            ),
        ] {
            let source = SourceId::project(root.path(), Path::new(path)).unwrap();
            let cancel = AtomicBool::new(false);
            let mut search = Search::document(
                Query {
                    source: &source,
                    text,
                    offset: 0,
                    intent: Intent::Implementations,
                    cancel: &cancel,
                },
                None,
                &[],
                4,
            );
            let doc = &search.docs[&source];
            let targets: Vec<_> = [0, text.find('查').unwrap(), text.rfind('查').unwrap()]
                .into_iter()
                .map(|at| {
                    doc.at_offset(source.clone(), at, Evidence::LanguageServer)
                        .unwrap()
                })
                .collect();
            assert_eq!(
                method_labels(&search, &targets),
                HashMap::from([(1, "A.查询".into()), (2, "B.查询".into())]),
                "{path}"
            );
            search.q.intent = Intent::References;
            assert!(method_labels(&search, &targets).is_empty());
        }
    }
}
