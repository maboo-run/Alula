//! Lexical bindings in script expressions. Local variables and parameters
//! belong to a source snapshot, not the workspace symbol index.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::navigation) struct Local<'t> {
    pub label: Node<'t>,
    // Variable declarator, callable, class, or parameter's owning function.
    pub owner: Node<'t>,
    pub key: Option<Node<'t>>,
}

pub(in crate::navigation) fn pattern<'t>(
    node: Node<'t>,
    mut add: impl FnMut(Node<'t>, Option<Node<'t>>),
) {
    let mut stack = vec![(node, None)];
    while let Some((node, key)) = stack.pop() {
        match node.kind() {
            "identifier" | "type_identifier" => add(node, key),
            "shorthand_property_identifier_pattern" => add(node, Some(node)),
            "object_pattern" | "array_pattern" | "formal_parameters" => {
                stack.extend(node.named_children(&mut node.walk()).map(|v| (v, None)));
            }
            "pair_pattern" => {
                if let Some(value) = node.child_by_field_name("value") {
                    stack.push((value, node.child_by_field_name("key")));
                }
            }
            "rest_pattern"
            | "required_parameter"
            | "optional_parameter"
            | "assignment_pattern"
            | "object_assignment_pattern" => {
                if let Some(name) = node
                    .child_by_field_name("pattern")
                    .or_else(|| node.child_by_field_name("left"))
                    .or_else(|| node.named_child(0))
                {
                    stack.push((name, key));
                }
            }
            _ => {}
        }
    }
}

fn matching<'t>(owner: Node<'t>, names: Node<'t>, text: &str, name: &str) -> Option<Local<'t>> {
    let mut found = None;
    pattern(names, |label, key| {
        if &text[label.byte_range()] == name {
            found = Some(Local { label, owner, key });
        }
    });
    found
}

fn statement<'t>(statement: Node<'t>, text: &str, name: &str) -> Option<Local<'t>> {
    let decl = statement
        .child_by_field_name("declaration")
        .unwrap_or(statement);
    match decl.kind() {
        "lexical_declaration" | "variable_declaration" => decl
            .named_children(&mut decl.walk())
            .find_map(|v| matching(v, v.child_by_field_name("name")?, text, name)),
        "function_declaration"
        | "class_declaration"
        | "abstract_class_declaration"
        | "generator_function_declaration"
        | "interface_declaration"
        | "type_alias_declaration" => matching(decl, decl.child_by_field_name("name")?, text, name),
        _ => None,
    }
}

pub(in crate::navigation) fn local<'t>(
    node: Node<'t>,
    text: &str,
    name: &str,
) -> Option<Local<'t>> {
    for scope in std::iter::successors(node.parent(), |n| n.parent()) {
        let found = match scope.kind() {
            "program" | "statement_block" | "switch_body" => scope
                .named_children(&mut scope.walk())
                .find_map(|n| statement(n, text, name)),
            "for_statement" => scope
                .child_by_field_name("initializer")
                .and_then(|n| statement(n, text, name)),
            "for_in_statement" if scope.child_by_field_name("kind").is_some() => scope
                .child_by_field_name("left")
                .and_then(|v| matching(scope, v, text, name)),
            "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "method_definition"
            | "generator_function"
            | "generator_function_declaration"
            | "catch_clause" => scope
                .child_by_field_name("parameters")
                .or_else(|| scope.child_by_field_name("parameter"))
                .and_then(|v| matching(scope, v, text, name)),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

pub(super) fn identifier(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "identifier"
            | "shorthand_property_identifier_pattern"
            | "shorthand_property_identifier"
            | "type_identifier"
    )
}

// An import from an unavailable package still declares a local name. Keep
// its declaration and references distinct from executable implementations.
pub(super) fn external_label(node: Node<'_>, text: &str) -> bool {
    if node.kind() != "identifier" {
        return false;
    }
    let Some(p) = node.parent() else {
        return false;
    };
    if !matches!(
        p.kind(),
        "import_clause" | "namespace_import" | "import_specifier"
    ) || p
        .child_by_field_name("alias")
        .is_some_and(|alias| alias != node)
    {
        return false;
    }
    std::iter::successors(Some(p), |p| p.parent())
        .find(|p| p.kind() == "import_statement")
        .and_then(|p| field(p, "source", text))
        .is_some_and(|s| !project_spec(s.trim_matches(['\'', '"'])))
}

pub(super) fn references(
    search: &mut Search<'_>,
    root: Node<'_>,
    leaf: Node<'_>,
) -> Result<Option<Vec<Target>>> {
    if !identifier(leaf) {
        return Ok(None);
    }
    let name = search.name.as_str();
    let text = search.q.text;
    let binding = local(leaf, text, name);
    if !external_label(leaf, text) && !binding.is_some_and(|b| is_local(b.owner)) {
        return Ok(None);
    }
    let source = search.q.source;
    let mut hits = vec![];
    crate::vue::visit(root, search.q.cancel, |n| {
        if hits.len() > LIMIT
            || n == leaf
            || !identifier(n)
            || &text[n.byte_range()] != name
            || n.parent().is_some_and(|p| {
                matches!(
                    p.kind(),
                    "import_clause" | "import_specifier" | "namespace_import"
                )
            })
        {
            return;
        }
        if local(n, text, name).map(|b| b.label) == binding.map(|b| b.label)
            && !binding.is_some_and(|b| b.label == n)
        {
            hits.extend(search.docs[source].at_offset(
                source.clone(),
                n.start_byte(),
                Evidence::Document,
            ));
        }
    })?;
    search.truncated |= hits.len() > LIMIT;
    hits.truncate(LIMIT);
    Ok(Some(hits))
}

pub(super) fn is_local(node: Node<'_>) -> bool {
    if !matches!(
        node.kind(),
        "variable_declarator"
            | "function_declaration"
            | "class_declaration"
            | "generator_function_declaration"
            | "interface_declaration"
            | "type_alias_declaration"
    ) {
        return true;
    }
    std::iter::successors(node.parent(), |n| n.parent())
        .any(|n| matches!(n.kind(), "statement_block" | "for_statement"))
}
