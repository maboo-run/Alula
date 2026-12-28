//! Direct quoted includes only. Never search system paths or expand macros.
use super::{Imports, Modules, Role, role};
use crate::{LanguageId::C, navigation::relative};
use std::{collections::HashSet, path::Path};
use tree_sitter::Node;

// Traverse header guards and enum lists, but never descend into function bodies.
fn items(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut stack = vec![root];
    std::iter::from_fn(move || {
        while let Some(item) = stack.pop() {
            match item.kind() {
                "translation_unit"
                | "preproc_if"
                | "preproc_ifdef"
                | "preproc_else"
                | "preproc_elif"
                | "enum_specifier"
                | "enumerator_list"
                | "type_definition"
                | "linkage_specification"
                | "declaration_list" => {
                    stack.extend(item.named_children(&mut item.walk()));
                }
                "preproc_include" | "preproc_def" | "enumerator" | "declaration" => {
                    if item.kind() == "declaration" {
                        stack.extend(item.child_by_field_name("type"));
                    }
                    return Some(item);
                }
                _ => {}
            }
        }
        None
    })
}

fn exports(root: Node<'_>, text: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in items(root) {
        if item.kind() == "declaration" {
            for d in item.children_by_field_name("declarator", &mut item.walk()) {
                let mut name = d;
                while matches!(name.kind(), "init_declarator" | "array_declarator")
                    && let Some(inner) = name.child_by_field_name("declarator")
                {
                    name = inner;
                }
                if name.kind() == "identifier"
                    && matches!(role(C, d, &[item], text), Role::Binding(true))
                {
                    names.insert(text[name.byte_range()].to_owned());
                }
            }
        } else if (item.kind() == "enumerator" || item.child_by_field_name("value").is_some())
            && let Some(name) = item.child_by_field_name("name")
        {
            names.insert(text[name.byte_range()].to_owned());
        }
    }
    names
}

pub(super) fn imports(
    loader: &mut Modules<'_>,
    tree: Node<'_>,
    text: &str,
) -> anyhow::Result<Imports> {
    let mut imports = Imports::default();
    let dir = loader.path.parent().unwrap_or(Path::new(""));
    for include in items(tree).filter(|item| item.kind() == "preproc_include") {
        if let Some(literal) = include.child_by_field_name("path")
            && literal.kind() == "string_literal"
            && let Some(spec) = text[literal.byte_range()]
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
            && let Some(path) = relative(dir, Path::new(spec))
            && crate::LanguageId::detect(&path) == C
            && let Some(names) = loader.read(&path, exports)?
        {
            imports.names.extend(names.iter().cloned());
        }
    }
    Ok(imports)
}
