//! Direct Python imports only. Inspect top-level assignments without executing module code.
use super::{Exports, Imports, Modules, Role, role};
use crate::{LanguageId::Python, navigation::python_files};
use anyhow::Result;
use std::collections::HashSet;
use tree_sitter::Node;

fn exports(root: Node<'_>, text: &str) -> HashSet<String> {
    let mut constants = HashSet::new();
    for stmt in root.named_children(&mut root.walk()) {
        if stmt.kind() == "expression_statement"
            && let Some(assign) = stmt.named_child(0)
            && assign.kind() == "assignment"
            && let Some(name) = assign.child_by_field_name("left")
            && name.kind() == "identifier"
            && matches!(
                role(Python, name, &[root, stmt, assign], text),
                Role::Binding(true)
            )
        {
            constants.insert(text[name.byte_range()].to_owned());
        }
    }
    constants
}

fn module(loader: &mut Modules<'_>, spec: &str) -> Result<Option<Exports>> {
    // A bare relative prefix in 'from . import x' denotes the package itself.
    let package = spec.trim_start_matches('.').is_empty();
    if spec.len() <= 4096
        && let Ok(files) = python_files(loader.path, spec)
    {
        for file in files {
            if package && !file.file_stem().is_some_and(|name| name == "__init__") {
                continue;
            }
            if let Some(names) = loader.read(&file, exports)? {
                return Ok(Some(names));
            }
        }
    }
    Ok(None)
}

pub(super) fn imports(loader: &mut Modules<'_>, tree: Node<'_>, text: &str) -> Result<Imports> {
    let mut imports = Imports::default();
    for stmt in tree.named_children(&mut tree.walk()) {
        if !matches!(stmt.kind(), "import_statement" | "import_from_statement") {
            continue;
        }
        let from = stmt
            .child_by_field_name("module_name")
            .map(|n| &text[n.byte_range()]);
        let names = match from {
            Some(spec) => module(loader, spec)?,
            None => None,
        };
        for item in stmt.children_by_field_name("name", &mut stmt.walk()) {
            let original = item.child_by_field_name("name").unwrap_or(item);
            let local = item.child_by_field_name("alias").unwrap_or(original);
            let name = &text[original.byte_range()];
            let alias = &text[local.byte_range()];
            // A later import replaces an earlier binding, even for an external module.
            imports.names.remove(alias);
            imports.namespaces.remove(alias);
            if names.as_ref().is_some_and(|set| set.contains(name)) {
                imports.names.insert(alias.to_owned());
                imports.ranges.push(original.byte_range());
                if local != original {
                    imports.ranges.push(local.byte_range());
                }
            } else {
                // A from-import can also bind a submodule, e.g. from app import limits.
                let spec = match from {
                    Some(prefix) if prefix.ends_with('.') => format!("{prefix}{name}"),
                    Some(prefix) => format!("{prefix}.{name}"),
                    None => name.to_owned(),
                };
                if let Some(values) = module(loader, &spec)? {
                    imports.namespaces.insert(alias.to_owned(), values);
                }
            }
        }
    }
    Ok(imports)
}
