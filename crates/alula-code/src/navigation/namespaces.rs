//! Java packages and PHP namespaces are source declarations. Folder names
//! alone are insufficient, especially in multi-module and legacy repositories.
use super::*;
use tree_sitter::Node;

pub(super) struct Namespaces;

fn slice<'a>(n: Node<'_>, text: &'a str) -> &'a str {
    &text[n.byte_range()]
}

pub(super) fn imported<'a>(
    root: Node<'_>,
    text: &'a str,
    name: &str,
) -> Option<(&'a str, &'a str)> {
    for node in root.named_children(&mut root.walk()) {
        match node.kind() {
            "import_declaration" => {
                let mut walk = node.walk();
                if node
                    .children(&mut walk)
                    .any(|c| matches!(c.kind(), "static" | "asterisk"))
                {
                    continue;
                }
                if let Some(path) = node
                    .named_children(&mut walk)
                    .find(|c| c.kind() == "scoped_identifier")
                    && let Some((prefix, class)) = slice(path, text).rsplit_once('.')
                    && class == name
                {
                    return Some((prefix, class));
                }
            }
            "namespace_use_declaration" => {
                for clause in node.named_children(&mut node.walk()) {
                    if clause.kind() != "namespace_use_clause"
                        || clause.child_by_field_name("type").is_some()
                    {
                        continue;
                    }
                    if let Some(path) = clause
                        .named_children(&mut clause.walk())
                        .find(|c| c.kind() == "qualified_name")
                        && let Some((prefix, class)) =
                            slice(path, text).trim_start_matches('\\').rsplit_once('\\')
                        && clause
                            .child_by_field_name("alias")
                            .map(|n| slice(n, text))
                            .unwrap_or(class)
                            == name
                    {
                        return Some((prefix, class));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

impl Provider for Namespaces {
    fn refine(&self, search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
        if search.q.intent != Intent::Declaration {
            return Ok(None);
        }
        let q = &search.q;
        let tree = crate::syntax::parse_source(q.source.path(), q.text, q.cancel)?;
        let root = tree.root_node();
        let Some((prefix, class)) = imported(root, q.text, &search.name) else {
            return Ok(None);
        };
        let Some(leaf) =
            root.named_descendant_for_byte_range(search.start, search.start + search.name.len())
        else {
            return Ok(None);
        };
        if search.lang == LanguageId::Java && leaf.kind() != "type_identifier"
            || search.lang == LanguageId::Php
                && leaf.parent().is_some_and(|p| {
                    matches!(
                        p.kind(),
                        "variable_name"
                            | "function_call_expression"
                            | "member_call_expression"
                            | "qualified_name"
                    )
                })
        {
            return Ok(None);
        }
        let cancel = q.cancel;
        let source = q.source;
        let mut visited = std::collections::HashSet::new();
        let mut matches = Vec::new();
        for hit in search.symbols(class, SymbolKind::Definition)? {
            if !visited.insert(hit.path.clone()) {
                continue;
            }
            let id = source.at(Origin::Project, &hit.path)?;
            let Some(doc) = search.load(&id)? else {
                continue;
            };
            let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
            let root = tree.root_node();
            let mut same = false;
            for n in root.named_children(&mut root.walk()) {
                check_cancel(cancel)?;
                match n.kind() {
                    "package_declaration" => {
                        same = n.named_children(&mut n.walk()).any(|name| {
                            matches!(name.kind(), "identifier" | "scoped_identifier")
                                && slice(name, &doc.text) == prefix
                        })
                    }
                    "namespace_definition" => {
                        same = n.child_by_field_name("body").is_none()
                            && n.child_by_field_name("name")
                                .is_some_and(|name| slice(name, &doc.text) == prefix)
                    }
                    "class_declaration"
                    | "interface_declaration"
                    | "enum_declaration"
                    | "annotation_type_declaration"
                    | "record_declaration"
                    | "trait_declaration"
                        if same =>
                    {
                        if let Some(name) = n.child_by_field_name("name")
                            && slice(name, &doc.text) == class
                        {
                            let pos = name.start_position();
                            if let Some(target) = doc.target(
                                id.clone(),
                                Position {
                                    row: pos.row,
                                    byte: pos.column,
                                },
                                Evidence::Package,
                            ) {
                                matches.push(target);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if matches.is_empty() {
            let (sep, ext) = if search.lang == LanguageId::Java {
                ('.', "java")
            } else {
                ('\\', "php")
            };
            let file = PathBuf::from(prefix.replace(sep, "/"))
                .join(class)
                .with_extension(ext);
            matches = sdk::imported(search, &[file], class)?;
        }
        Ok(Some(matches))
    }
}
