//! A PHP variable belongs to its function, even across nested statement blocks.
use super::*;

fn function(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "method_declaration" | "function_definition" | "anonymous_function" | "arrow_function"
    )
}

fn binding(mut n: Node<'_>) -> bool {
    while let Some(parent) = n.parent()
        && matches!(parent.kind(), "list_literal" | "pair" | "by_ref")
    {
        n = parent;
    }
    let Some(parent) = n.parent() else {
        return false;
    };
    match parent.kind() {
        "simple_parameter"
        | "variadic_parameter"
        | "property_promotion_parameter"
        | "catch_clause"
        | "static_variable_declaration" => parent.child_by_field_name("name") == Some(n),
        "assignment_expression" | "reference_assignment_expression" => {
            parent.child_by_field_name("left") == Some(n)
        }
        "foreach_statement" => n.prev_sibling().is_some_and(|p| p.kind() == "as"),
        _ => false,
    }
}

pub(in crate::navigation) fn local_variable(
    q: &Query<'_>,
    start: usize,
    name: &str,
) -> Result<Option<Resolution>> {
    if name == "$this" || q.intent == Intent::Implementations {
        return Ok(None);
    }
    let tree = crate::syntax::parse_source(q.source.path(), q.text, q.cancel)?;
    let Some(var) = tree
        .root_node()
        .named_descendant_for_byte_range(start, start + name.len())
        .filter(|v| v.kind() == "variable_name" && raw(*v, q.text) == name)
    else {
        return Ok(None);
    };
    let Some(scope) = std::iter::successors(var.parent(), |p| p.parent()).find(|p| function(*p))
    else {
        return Ok(None);
    };
    let mut definition = None;
    let mut selected = false;
    let mut usages = Vec::new();
    let mut cursor = scope.walk();
    'walk: loop {
        check_cancel(q.cancel)?;
        let n = cursor.node();
        if n.kind() == "variable_name" && raw(n, q.text) == name {
            let parent = n.parent().unwrap();
            if parent.kind() == "global_declaration"
                || parent.kind() == "anonymous_function_use_clause"
            {
                return Ok(None);
            }
            if parent.kind() != "scoped_property_access_expression"
                || parent.child_by_field_name("name") != Some(n)
            {
                if definition.is_none() && binding(n) {
                    definition = Some(n);
                }
                selected |= n == var;
                if n != var && Some(n) != definition && usages.len() <= LIMIT {
                    usages.push(position(n));
                }
            }
        }
        if (n == scope || !(function(n) || is_type(n) || n.kind() == "anonymous_class"))
            && cursor.goto_first_child()
        {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    let Some(definition) = definition.filter(|d| d.start_byte() <= start && selected) else {
        return Ok(None);
    };
    let intent = match q.intent {
        Intent::Smart if var == definition => Intent::References,
        Intent::Smart => Intent::Declaration,
        explicit => explicit,
    };
    let doc = Document::new(q.text.to_owned());
    let positions = if intent == Intent::Declaration {
        vec![position(definition)]
    } else {
        usages
    };
    let truncated = positions.len() > LIMIT;
    let mut targets = positions
        .into_iter()
        .take(LIMIT)
        .filter_map(|pos| doc.target(q.source.clone(), pos, Evidence::Document))
        .collect::<Vec<_>>();
    ranking::rank(&mut targets, q.source, intent);
    Ok(Some(Resolution {
        deferred: Vec::new(),
        name: name.to_owned(),
        intent,
        targets,
        truncated,
        server: None,
        method_labels: Default::default(),
    }))
}
