//! Verified callable bodies and explicit implements/impl clauses.
use super::*;
use tree_sitter::Node;

pub(super) fn call(search: &Search<'_>) -> bool {
    if search.q.intent != Intent::Implementations {
        return false;
    }
    let rest = search.q.text[search.start + search.name.len()..].trim_start();
    rest.starts_with('(')
        || match search.lang {
            LanguageId::Go => rest.starts_with('['),
            LanguageId::Rust => rest.starts_with("::<"),
            LanguageId::JavaScript | LanguageId::TypeScript | LanguageId::Tsx => {
                rest.starts_with('<')
                    || rest.starts_with("?.(")
                    || search.q.text[..search.start].ends_with('<')
            }
            _ => false,
        }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Body {
    Direct,
    Overridable,
}

pub(super) fn local_functions(search: &Search<'_>) -> Vec<Target> {
    let source = search.q.source;
    let doc = &search.docs[source];
    let mut targets = search
        .local
        .iter()
        .filter(|s| s.name == search.name && s.kind == SymbolKind::Definition)
        .filter_map(|s| {
            doc.target(
                source.clone(),
                Position {
                    row: s.line - 1,
                    byte: s.column - 1,
                },
                Evidence::Document,
            )
        })
        .collect();
    retain_bodies(search, &mut targets);
    targets
}

// The offline resolvers have already verified the spelling (or import
// binding). Reuse the same parse for all matching names in each source.
pub(super) fn retain_bodies(search: &Search<'_>, targets: &mut Vec<Target>) {
    let mut parsed = None;
    targets.retain(|t| {
        let Some(doc) = search.docs.get(&t.source) else {
            return false;
        };
        if !matches!(&parsed, Some((id, _)) if id == &t.source) {
            parsed = Some((
                t.source.clone(),
                crate::syntax::parse_source(t.source.path(), &doc.text, search.q.cancel).ok(),
            ));
        }
        let Some((_, Some(tree))) = &parsed else {
            return false;
        };
        checked_body(search, t, &doc.text, tree.root_node()).is_some()
    });
}

/// A definition can be a prototype, an abstract method, a field or an
/// import. Require an executable body or a verified concrete Go type.
pub(super) fn body(search: &Search<'_>, target: &Target) -> Option<Body> {
    let text = &search.docs.get(&target.source)?.text;
    let tree = crate::syntax::parse_source(target.source.path(), text, search.q.cancel).ok()?;
    checked_body(search, target, text, tree.root_node())
}

fn checked_body(search: &Search<'_>, target: &Target, text: &str, root: Node<'_>) -> Option<Body> {
    use LanguageId::*;
    let path = target.source.path();
    let lang = LanguageId::detect(path);
    let at = target.position.offset(text)?;
    let compatible =
        search.lang.compatible(lang) || (search.lang == Vue && lang.compatible(JavaScript));
    if (target.source == *search.q.source && at == search.start) || !compatible {
        return None;
    }
    let name = root.named_descendant_for_byte_range(at, at + 1)?;
    let spelling = text.get(name.byte_range())?;
    if name.start_byte() != at
        || (target.evidence == Evidence::LanguageServer
            && spelling != search.name
            && !(lang == Php && spelling.eq_ignore_ascii_case(&search.name))
            && !(matches!(lang, Python | Rust | JavaScript | TypeScript | Tsx)
                && imports::matches_alias(search, spelling)))
    {
        return None;
    }
    let decl = name.parent()?;
    if target.evidence != Evidence::LanguageServer
        && matches!(lang, Python | Rust | JavaScript | TypeScript | Tsx)
    {
        // Without receiver information only a module-level binding is safe.
        let mut scope = decl.parent()?;
        while matches!(
            scope.kind(),
            "decorated_definition"
                | "export_statement"
                | "lexical_declaration"
                | "variable_declaration"
        ) {
            scope = scope.parent()?;
        }
        if scope.parent().is_some() {
            return None;
        }
    }
    if lang == C {
        let mut def = decl.parent()?;
        while def.kind() == "pointer_declarator" {
            def = def.parent()?;
        }
        return (decl.kind() == "function_declarator"
            && decl.child_by_field_name("declarator") == Some(name)
            && def.kind() == "function_definition"
            && def.child_by_field_name("body").is_some())
        .then_some(Body::Direct);
    }
    if decl.child_by_field_name("name") != Some(name) {
        return None;
    }
    if lang == Go && go::concrete_type(decl) {
        return Some(Body::Direct);
    }
    if matches!(lang, JavaScript | TypeScript | Tsx) && decl.kind() == "variable_declarator" {
        let value = decl.child_by_field_name("value")?;
        return (matches!(value.kind(), "arrow_function" | "function_expression")
            && value.child_by_field_name("body").is_some())
        .then_some(Body::Direct);
    }
    let body = decl.child_by_field_name("body")?;
    match (lang, decl.kind()) {
        (Go, "method_declaration" | "function_declaration")
        | (Php, "function_definition")
        | (
            JavaScript | TypeScript | Tsx,
            "function_declaration" | "generator_function_declaration",
        ) => Some(Body::Direct),
        (Python, "function_definition") => {
            if path.extension()? == "pyi"
                || text[body.byte_range()].trim() == "..."
                || decl.parent().is_some_and(|p| {
                    p.kind() == "decorated_definition"
                        && text[p.start_byte()..decl.start_byte()].contains("abstractmethod")
                })
            {
                return None;
            }
            Some(Body::Direct)
        }
        (Rust, "function_item") => {
            let owner = decl.parent()?.parent();
            Some(if owner.is_some_and(|n| n.kind() == "trait_item") {
                Body::Overridable
            } else {
                Body::Direct
            })
        }
        (Java | Php, "method_declaration") => {
            let fixed = |node: Node<'_>| {
                node.named_children(&mut node.walk()).any(|n| {
                    matches!(
                        n.kind(),
                        "modifiers" | "visibility_modifier" | "final_modifier"
                    ) && text[n.byte_range()]
                        .split_whitespace()
                        .any(|w| matches!(w, "private" | "final"))
                })
            };
            Some(
                if fixed(decl) || decl.parent()?.parent().is_some_and(fixed) {
                    Body::Direct
                } else {
                    Body::Overridable
                },
            )
        }
        (JavaScript | TypeScript | Tsx, "method_definition") => Some(Body::Overridable),
        _ => None,
    }
}

pub(super) fn supported(lang: LanguageId) -> bool {
    matches!(
        lang,
        LanguageId::Java
            | LanguageId::Php
            | LanguageId::TypeScript
            | LanguageId::Tsx
            | LanguageId::Rust
    )
}

fn owner(mut node: Node<'_>) -> Option<Node<'_>> {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "impl_item" if parent.child_by_field_name("trait") == Some(node) => {
                let ty = parent.child_by_field_name("type")?;
                return Some(ty.child_by_field_name("type").unwrap_or(ty));
            }
            "super_interfaces" | "class_interface_clause" | "implements_clause" => {
                let mut class = parent.parent()?;
                if class.kind() == "class_heritage" {
                    class = class.parent()?;
                }
                return class.child_by_field_name("name");
            }
            "type_list" => {}
            "generic_type" if parent.child_by_field_name("type") == Some(node) => {}
            "scoped_type_identifier" | "nested_type_identifier" | "qualified_name"
                if node.end_byte() == parent.end_byte() => {}
            _ => return None,
        }
        node = parent;
    }
    None
}

pub(super) fn explicit(search: &Search<'_>, mut hits: Vec<Target>) -> Result<Vec<Target>> {
    // All candidates have already passed the index digest and spelling checks.
    // Parse each matching document once, even for heavily referenced traits.
    hits.sort_by(|a, b| a.source.path().cmp(b.source.path()));
    let mut out = vec![];
    for group in hits.chunk_by(|a, b| a.source == b.source) {
        let id = &group[0].source;
        let doc = &search.docs[id];
        let tree = crate::syntax::parse_source(id.path(), &doc.text, search.q.cancel)?;
        for hit in group {
            let offset = doc.lines[hit.position.row] + hit.position.byte;
            if let Some(name) = tree
                .root_node()
                .named_descendant_for_byte_range(offset, offset + search.name.len())
                .and_then(owner)
            {
                let pos = name.start_position();
                if let Some(t) = doc.target(
                    id.clone(),
                    Position {
                        row: pos.row,
                        byte: pos.column,
                    },
                    Evidence::Spelling,
                ) {
                    out.push(t);
                }
            }
        }
    }
    Ok(out)
}
