//! Bind only the requested identifier, inside its enclosing function. A
//! declaration becomes visible after its initializer, including in closures.
use super::*;

pub(super) fn binder(node: Node<'_>, text: &str) -> Option<usize> {
    let p = node.parent()?;
    match p.kind() {
        "parameter_declaration" | "variadic_parameter_declaration" | "var_spec" | "const_spec"
            if p.children_by_field_name("name", &mut p.walk())
                .any(|n| n == node) =>
        {
            Some(p.end_byte())
        }
        "expression_list" => {
            let decl = p.parent()?;
            if decl.child_by_field_name("left") != Some(p) {
                return None;
            }
            match decl.kind() {
                "short_var_declaration" => Some(decl.end_byte()),
                "range_clause"
                    if text[p.end_byte()..decl.end_byte()]
                        .trim_start()
                        .starts_with(":=") =>
                {
                    Some(decl.end_byte())
                }
                _ => None,
            }
        }
        _ => None,
    }
}

// A named key in T{Field: value} never refers to a local named Field.
pub(super) fn literal_key(node: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    if node.kind() != "keyed_element" {
        return None;
    }
    let key = node.child_by_field_name("key")?;
    let literal = node.parent()?.parent()?;
    let ty = literal.child_by_field_name("type")?;
    matches!(
        ty.kind(),
        "type_identifier" | "qualified_type" | "generic_type"
    )
    .then_some((key, ty))
}

// The outermost body shares a scope with parameters and the receiver.
fn scope(node: Node<'_>) -> bool {
    expressions::is_scope(node)
        && !(node.kind() == "block"
            && node.parent().is_some_and(|p| {
                matches!(
                    p.kind(),
                    "method_declaration" | "function_declaration" | "func_literal"
                )
            }))
}

pub(super) fn resolve(
    search: &mut Search<'_>,
    root: Node<'_>,
    smart: bool,
) -> Result<Option<Vec<Target>>> {
    let start = search.start;
    let text = search.q.text;
    let Some(clicked) = root
        .named_descendant_for_byte_range(start, start + search.name.len())
        .filter(|n| n.kind() == "identifier")
    else {
        return Ok(None);
    };
    let Some(function) = std::iter::successors(Some(clicked), |n| n.parent())
        .find(|n| matches!(n.kind(), "method_declaration" | "function_declaration"))
    else {
        return Ok(None);
    };
    let uses = bindings(function, text, &search.name, search.q.cancel)?;
    let pos = clicked.start_position();
    let Some(&(_, Some(decl))) = uses
        .iter()
        .find(|(p, _)| p.row == pos.row && p.byte == pos.column)
    else {
        return Ok(None);
    };
    let refs = search.q.intent == Intent::References
        || (smart && decl.row == pos.row && decl.byte == pos.column);
    search.q.intent = if refs {
        Intent::References
    } else {
        Intent::Declaration
    };
    let id = search.q.source;
    let mut targets = uses
        .into_iter()
        .filter(|(at, owner)| *owner == Some(decl) && (*at != decl) == refs)
        .filter_map(|(at, _)| search.docs[id].target(id.clone(), at, Evidence::Document))
        .take(LIMIT + 1)
        .collect::<Vec<_>>();
    search.truncated |= targets.len() > LIMIT;
    targets.truncate(LIMIT);
    Ok(Some(targets))
}

// None means no local binding covers this occurrence, including the RHS of x := x.
pub(super) fn bindings(
    root: Node<'_>,
    text: &str,
    name: &str,
    cancel: &AtomicBool,
) -> Result<Vec<(Position, Option<Position>)>> {
    let mut walker = root.walk();
    let mut scopes = Vec::new();
    let mut uses = Vec::new();
    'walk: loop {
        let n = walker.node();
        if scope(n) {
            check_cancel(cancel)?;
            scopes.push(None);
        }
        if n.kind() == "identifier"
            && value(n, text) == name
            && n.parent()
                .and_then(|p| p.parent())
                .and_then(literal_key)
                .is_none_or(|(k, _)| k.start_byte() != n.start_byte())
        {
            let pos = n.start_position();
            let at = Position {
                row: pos.row,
                byte: pos.column,
            };
            if let Some(after) = binder(n, text)
                && let Some(slot) = scopes.last_mut()
            {
                let (decl, _) = *slot.get_or_insert((at, after));
                uses.push((at, Some(decl)));
            } else if let Some((decl, _)) = scopes
                .iter()
                .rev()
                .flatten()
                .find(|(_, after)| *after <= n.start_byte())
            {
                uses.push((at, Some(*decl)));
            } else {
                uses.push((at, None));
            }
        }
        if walker.goto_first_child() {
            continue;
        }
        loop {
            if scope(walker.node()) {
                scopes.pop();
            }
            if walker.goto_next_sibling() {
                break;
            }
            if !walker.goto_parent() {
                break 'walk;
            }
        }
    }
    Ok(uses)
}
