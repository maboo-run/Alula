//! File-backed modules and explicit imports. Re-exports and dependency crates
//! require a module graph beyond the direct files read for coloring.
use super::*;
use crate::navigation::{rust_files, rust_uses};

fn exports(tree: Node<'_>, text: &str, descendant: bool) -> HashSet<String> {
    tree.named_children(&mut tree.walk())
        .filter(|n| {
            n.kind() == "const_item" && (descendant || has_child(*n, "visibility_modifier"))
        })
        .filter_map(|n| n.child_by_field_name("name"))
        .map(|n| text[n.byte_range()].to_owned())
        .collect()
}

fn module(loader: &mut Modules<'_>, name: &str) -> Result<Option<Exports>> {
    if name.len() <= 4096
        && let Some(files) = rust_files(loader.path, name)
    {
        for file in files {
            // Children can read private constants of their ancestor modules.
            let dir = match file.file_stem().and_then(|s| s.to_str()) {
                Some("lib" | "main" | "mod") => file.parent().unwrap().to_owned(),
                _ => file.with_extension(""),
            };
            let descendant = loader.path.starts_with(dir);
            if let Some(values) = loader.read(&file, |n, s| exports(n, s, descendant))? {
                return Ok(Some(values));
            }
        }
    }
    Ok(None)
}

pub(super) fn imports(loader: &mut Modules<'_>, tree: Node<'_>, text: &str) -> Result<Imports> {
    let mut out = Imports::default();
    for item in tree.named_children(&mut tree.walk()) {
        if item.kind() == "mod_item"
            && item.child_by_field_name("body").is_none()
            && let Some(n) = item.child_by_field_name("name")
            && let name = &text[n.byte_range()]
            && let Some(values) = module(loader, name)?
        {
            out.namespaces
                .insert(format!("self::{name}"), values.clone());
            if matches!(
                loader.path.file_stem().and_then(|s| s.to_str()),
                Some("main" | "lib")
            ) {
                out.namespaces
                    .insert(format!("crate::{name}"), values.clone());
            }
            out.namespaces.insert(name.to_owned(), values);
        }
        if item.kind() != "use_declaration" {
            continue;
        }
        for (path, exported, alias) in rust_uses(item, text) {
            let local = &text[alias.byte_range()];
            if local == "_" {
                continue;
            }
            if let Some((owner, _)) = path.rsplit_once("::")
                && let Some(values) = module(loader, owner)?
                && values.contains(&text[exported.byte_range()])
            {
                out.names.insert(local.to_owned());
                out.ranges.push(exported.byte_range());
                if alias != exported {
                    out.ranges.push(alias.byte_range());
                }
                out.namespaces.insert(owner.to_owned(), values);
            } else if let Some(values) = module(loader, &path)? {
                let local = if local == "self" {
                    path.rsplit("::").nth(1).unwrap_or(local)
                } else {
                    local
                };
                out.namespaces.insert(local.to_owned(), values);
            }
        }
    }
    Ok(out)
}
