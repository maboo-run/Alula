//! Vuex calls are qualified by the store's actual modules tree. Neither
//! directory names nor unrelated action/mutation spellings identify a store.
use super::{
    values::{Goal, follow},
    *,
};
use crate::vue::{StoreKey, access, visit};
use tree_sitter::Node;

fn stores<'a>(root: Node<'a>, text: &str, cancel: &AtomicBool) -> Result<Vec<Node<'a>>> {
    let mut constructors = vec![];
    let mut modules = vec![];
    for import in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "import_statement")
    {
        if !import
            .child_by_field_name("source")
            .is_some_and(|s| text[s.byte_range()].trim_matches(['\'', '"']) == "vuex")
        {
            continue;
        }
        let Some(clause) = import
            .named_children(&mut import.walk())
            .find(|n| n.kind() == "import_clause")
        else {
            continue;
        };
        for binding in clause.named_children(&mut clause.walk()) {
            match binding.kind() {
                "identifier" => modules.push(&text[binding.byte_range()]),
                "namespace_import" => {
                    if let Some(n) = binding.named_child(0) {
                        modules.push(&text[n.byte_range()])
                    }
                }
                "named_imports" => {
                    for item in binding.named_children(&mut binding.walk()) {
                        if let Some(name) = item.child_by_field_name("name")
                            && matches!(&text[name.byte_range()], "Store" | "createStore")
                        {
                            let alias = item.child_by_field_name("alias").unwrap_or(name);
                            constructors.push(&text[alias.byte_range()]);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut result = vec![];
    visit(root, cancel, |node| {
        let Some(callee) = (match node.kind() {
            "new_expression" => node.child_by_field_name("constructor"),
            "call_expression" => node.child_by_field_name("function"),
            _ => None,
        }) else {
            return;
        };
        if (constructors.contains(&&text[callee.byte_range()])
            || access(callee).is_some_and(|(obj, key)| {
                modules.contains(&&text[obj.byte_range()])
                    && matches!(&text[key.byte_range()], "Store" | "createStore")
            }))
            && let Some(options) = node
                .child_by_field_name("arguments")
                .and_then(|n| n.named_child(0))
        {
            result.push(options);
        }
    })?;
    Ok(result)
}

pub(super) fn targets(search: &mut Search<'_>, key: StoreKey<'_>) -> Result<Vec<Target>> {
    let source = search.q.source;
    if source.git_path().is_none() {
        return Ok(vec![]);
    }
    let Some(path) = store_path(key) else {
        return Ok(vec![]);
    };
    let mut results = vec![];
    let cancel = search.q.cancel;
    let index = search.index;
    let mut files = vec![];
    if let Some(index) = index {
        files = index.vue_importers(Path::new("vuex"), LIMIT + 1)?;
        search.truncated |= files.len() > LIMIT;
        files.truncate(LIMIT);
    } else {
        search.visit_cold(LanguageId::JavaScript, |file, text| {
            if text.contains("vuex") && text.contains("Store") {
                files.push(file.to_owned());
            }
            Ok(files.len() < LIMIT)
        })?;
    }
    for file in files {
        let id = source.at(Origin::Project, &file)?;
        let Some(doc) = search.load(&id)? else {
            continue;
        };
        if !doc.text.contains("vuex") {
            continue;
        }
        if let Some(index) = index
            && !index.matches_digest(&file, doc.revision.bytes())?
        {
            search.truncated = true;
            continue;
        }
        let tree = crate::syntax::parse_source(&file, &doc.text, cancel)?;
        let root = tree.root_node();
        for options in stores(root, &doc.text, cancel)? {
            results.extend(follow(search, &id, root, options, Goal::Path(&path), 0)?);
        }
    }
    Ok(results)
}

fn store_path(key: StoreKey<'_>) -> Option<Vec<&str>> {
    let mut path = vec![];
    for namespace in key.namespace.split('/').filter(|s| !s.is_empty()) {
        if path.len() >= 16 {
            return None;
        }
        path.extend(["modules", namespace]);
    }
    path.extend([key.section, key.name]);

    Some(path)
}

// For imported stores follow the actual constructor, so different stores
// exposing the same action path cannot satisfy the same lookup.
pub(in crate::navigation) fn explicit(
    search: &mut Search<'_>,
    root: Node<'_>,
    method: Node<'_>,
    object: Node<'_>,
) -> Result<Vec<Target>> {
    let text = search.q.text;
    let section = match &text[method.byte_range()] {
        "dispatch" => "actions",
        "commit" => "mutations",
        _ => return Ok(vec![]),
    };
    let Some(call) = method.parent().and_then(|m| {
        m.parent()
            .filter(|p| p.child_by_field_name("function") == Some(m))
    }) else {
        return Ok(vec![]);
    };
    let Some(path) = call
        .child_by_field_name("arguments")
        .and_then(|args| args.named_child(0))
        .filter(|s| s.kind() == "string")
        .and_then(|s| s.named_child(0))
    else {
        return Ok(vec![]);
    };
    let path = &text[path.byte_range()];
    let (namespace, name) = path.rsplit_once('/').unwrap_or(("", path));
    let key = StoreKey {
        namespace,
        name,
        section,
    };
    if access(object)
        .is_some_and(|(base, key)| base.kind() == "this" && &text[key.byte_range()] == "$store")
    {
        return targets(search, key);
    }
    let Some(path) = store_path(key) else {
        return Ok(vec![]);
    };
    follow(search, search.q.source, root, object, Goal::Store(&path), 0)
}

pub(in crate::navigation) fn store_options<'t>(
    root: Node<'t>,
    node: Node<'t>,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Option<Node<'t>>> {
    let Some(arg) = node
        .child_by_field_name("arguments")
        .and_then(|args| args.named_child(0))
    else {
        return Ok(None);
    };
    Ok(stores(root, text, cancel)?.into_iter().find(|&n| n == arg))
}
