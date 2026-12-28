//! Static Vuex action, mutation and computed mappings. Preserve the namespace
//! rather than looking up a key globally across unrelated stores.
use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StoreKey<'a> {
    pub namespace: &'a str,
    pub section: &'static str,
    pub name: &'a str,
}

fn literal<'t>(arg: Node<'t>) -> Option<Node<'t>> {
    (arg.kind() == "string" && arg.named_child_count() == 1).then(|| arg.named_child(0))?
}

fn namespace<'a>(root: Node<'_>, node: Node<'_>, text: &'a str) -> Option<&'a str> {
    if let Some(value) = literal(node) {
        return Some(&text[value.byte_range()]);
    }
    if node.kind() != "identifier" {
        return None;
    }
    for decl in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "lexical_declaration")
    {
        if decl.child(0).is_none_or(|c| c.kind() != "const") {
            continue;
        }
        for var in decl.named_children(&mut decl.walk()) {
            if var
                .child_by_field_name("name")
                .is_some_and(|k| text[k.byte_range()] == text[node.byte_range()])
            {
                return Some(&text[literal(var.child_by_field_name("value")?)?.byte_range()]);
            }
        }
    }
    None
}

pub(super) fn helpers<'a>(root: Node<'_>, text: &'a str) -> HashMap<&'a str, &'static str> {
    let mut result = HashMap::new();
    for import in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "import_statement")
    {
        if !import
            .child_by_field_name("source")
            .and_then(literal)
            .is_some_and(|s| &text[s.byte_range()] == "vuex")
        {
            continue;
        }
        let Some(clause) = import
            .named_children(&mut import.walk())
            .find(|n| n.kind() == "import_clause")
        else {
            continue;
        };
        for items in clause
            .named_children(&mut clause.walk())
            .filter(|n| n.kind() == "named_imports")
        {
            for binding in items.named_children(&mut items.walk()) {
                let Some(name) = binding.child_by_field_name("name") else {
                    continue;
                };
                let local = binding.child_by_field_name("alias").unwrap_or(name);
                let section = match &text[name.byte_range()] {
                    "mapActions" => "actions",
                    "mapMutations" => "mutations",
                    "mapState" => "state",
                    "mapGetters" => "getters",
                    _ => continue,
                };
                result.insert(&text[local.byte_range()], section);
            }
        }
    }
    result
}

pub(super) fn mapping<'a>(
    root: Node<'_>,
    spread: Node<'_>,
    text: &'a str,
    helpers: &HashMap<&str, &'static str>,
    mut add: impl FnMut(Span, Span, StoreKey<'a>),
) -> Option<()> {
    let call = spread.named_child(0)?;
    let section = *helpers.get(&text[call.child_by_field_name("function")?.byte_range()])?;
    let args = call.child_by_field_name("arguments")?;
    let first = args.named_child(0)?;
    let (namespace, opts) = if let Some(opts) = args.named_child(1) {
        (namespace(root, first, text)?, opts)
    } else {
        ("", first)
    };
    for item in opts.named_children(&mut opts.walk()) {
        let Some(alias) = key(item) else { continue };
        let target = if item.kind() == "string" {
            alias
        } else {
            let Some(value) = item.child_by_field_name("value") else {
                continue;
            };
            if let Some(literal) = literal(value) {
                literal
            } else if section == "state"
                && value.kind() == "arrow_function"
                && let Some(param) = value.child_by_field_name("parameter")
                && let Some((obj, prop)) = value.child_by_field_name("body").and_then(access)
                && text[param.byte_range()] == text[obj.byte_range()]
            {
                prop
            } else {
                continue;
            }
        };
        let key = StoreKey {
            namespace,
            section,
            name: &text[target.byte_range()],
        };
        add(alias.byte_range(), target.byte_range(), key);
    }
    Some(())
}

pub(super) fn action<'a>(
    call: Node<'_>,
    text: &'a str,
    is_this: impl Fn(Node<'_>) -> bool,
) -> Option<(Span, Span, StoreKey<'a>)> {
    let (store, method) = access(call.child_by_field_name("function")?)?;
    let section = match &text[method.byte_range()] {
        "commit" => "mutations",
        "dispatch" => "actions",
        _ => return None,
    };
    if &text[store.byte_range()] != "$store" {
        let (owner, field) = access(store)?;
        if !is_this(owner) || &text[field.byte_range()] != "$store" {
            return None;
        }
    }
    let action = literal(call.child_by_field_name("arguments")?.named_child(0)?)?;
    let path = &text[action.byte_range()];
    let (namespace, name) = path.rsplit_once('/').unwrap_or(("", path));
    Some((
        method.byte_range(),
        action.byte_range(),
        StoreKey {
            namespace,
            section,
            name,
        },
    ))
}
