//! Direct imports and adjacent source types. Never resolve by filename alone.
use super::{Imports, Modules, has_child};
use std::{collections::HashSet, path::Path};
use tree_sitter::Node;

fn identifier(node: Node<'_>) -> Option<Node<'_>> {
    node.named_children(&mut node.walk())
        .find(|c| matches!(c.kind(), "identifier" | "scoped_identifier"))
}

fn package<'a>(tree: Node<'_>, text: &'a str) -> &'a str {
    tree.named_children(&mut tree.walk())
        .find(|n| n.kind() == "package_declaration")
        .and_then(identifier)
        .map_or("", |n| &text[n.byte_range()])
}

fn members(body: Node<'_>, text: &str, local: bool, names: &mut HashSet<String>) {
    for item in body.named_children(&mut body.walk()) {
        let mut add = |n: Node<'_>| {
            if let Some(name) = n.child_by_field_name("name") {
                names.insert(text[name.byte_range()].into());
            }
        };
        match item.kind() {
            "enum_body_declarations" => members(item, text, local, names),
            "enum_constant" => add(item),
            "field_declaration"
                if !item.named_child(0).is_some_and(|m| {
                    has_child(m, "static")
                        && has_child(m, "final")
                        && !has_child(m, "private")
                        && (local || has_child(m, "public"))
                }) =>
            {
                continue;
            }
            "constant_declaration" | "field_declaration" => item
                .children_by_field_name("declarator", &mut item.walk())
                .for_each(add),
            _ => {}
        }
    }
}

pub(super) fn imports(
    loader: &mut Modules<'_>,
    tree: Node<'_>,
    text: &str,
) -> anyhow::Result<Imports> {
    let mut imports = Imports::default();
    let dir = loader.path.parent().unwrap_or(Path::new(""));
    let current = package(tree, text);
    let pkg = current.replace('.', "/");
    let source = dir
        .ancestors()
        .find(|base| base.join(&pkg) == dir)
        .unwrap_or(dir);
    let mut load = |namespace: &str, class: &str| {
        let base = if namespace == current {
            dir.to_owned()
        } else {
            source.join(namespace.replace('.', "/"))
        };
        loader.read(&base.join(format!("{class}.java")), |root, data| {
            let mut names = HashSet::new();
            if package(root, data) == namespace {
                for item in root.named_children(&mut root.walk()) {
                    if item
                        .child_by_field_name("name")
                        .is_some_and(|id| &data[id.byte_range()] == class)
                        && let Some(body) = item.child_by_field_name("body")
                    {
                        members(body, data, namespace == current, &mut names);
                    }
                }
            }
            names
        })
    };
    let mut seen = HashSet::new();
    for item in tree
        .named_children(&mut tree.walk())
        .filter(|n| n.kind() == "import_declaration")
    {
        let Some(path) = identifier(item).filter(|p| p.byte_range().len() <= 4096) else {
            continue;
        };
        let bare = has_child(item, "static");
        let wildcard = has_child(item, "asterisk");
        let owner = match (bare, wildcard) {
            (false, true) => continue,
            (true, false) => path.child_by_field_name("scope").unwrap_or(path),
            _ => path,
        };
        let Some((namespace, class)) = text[owner.byte_range()].rsplit_once('.') else {
            continue;
        };
        if !bare {
            seen.insert(class);
        }
        let Some(names) = load(namespace, class)? else {
            continue;
        };
        if !bare {
            imports.namespaces.insert(class.to_owned(), names);
        } else if wildcard {
            imports.names.extend(names.iter().cloned());
        } else if let Some(name) = path.child_by_field_name("name")
            && names.contains(&text[name.byte_range()])
        {
            imports.names.insert(text[name.byte_range()].into());
            imports.ranges.push(name.byte_range());
        }
    }
    let mut pending = vec![tree];
    while let Some(node) = pending.pop() {
        pending.extend(node.named_children(&mut node.walk()));
        if node.kind() == "field_access"
            && let Some(id) = node.child_by_field_name("object")
            && id.kind() == "identifier"
        {
            let class = &text[id.byte_range()];
            if !class.starts_with(|c: char| c.is_ascii_lowercase())
                && seen.insert(class)
                && let Some(names) = load(current, class)?
            {
                imports.namespaces.insert(class.to_owned(), names);
            }
        }
    }
    Ok(imports)
}
