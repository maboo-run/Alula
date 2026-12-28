//! Read only values exported by directly imported project files. No transitive module walks.
use super::*;
// Local declarations and explicit export lists are order-independent.
fn exports(tree: Node<'_>, text: &str) -> HashSet<String> {
    let mut constants = HashSet::new();
    let mut exported = Vec::new();
    for item in tree.named_children(&mut tree.walk()) {
        let public = item.kind() == "export_statement";
        if item.child_by_field_name("source").is_some() || has_child(item, "type") {
            continue;
        }
        let decl = item.child_by_field_name("declaration").unwrap_or(item);
        if decl.kind() == "lexical_declaration" && is_const(decl) {
            for var in decl.named_children(&mut decl.walk()) {
                if let Some(n) = var.child_by_field_name("name")
                    && n.kind() == "identifier"
                    && !callable(var)
                {
                    let name = &text[n.byte_range()];
                    constants.insert(name);
                    if public {
                        exported.push((name, name));
                    }
                }
            }
        } else if public
            && let Some(clause) = item
                .named_children(&mut item.walk())
                .find(|c| c.kind() == "export_clause")
        {
            for pair in clause.named_children(&mut clause.walk()) {
                if let Some(name) = pair.child_by_field_name("name")
                    && !has_child(pair, "type")
                {
                    let alias = pair.child_by_field_name("alias").unwrap_or(name);
                    exported.push((&text[name.byte_range()], &text[alias.byte_range()]));
                }
            }
        }
    }
    exported
        .into_iter()
        .filter(|(local, _)| constants.contains(local))
        .map(|(_, name)| name.to_owned())
        .collect()
}

pub(super) fn imports(loader: &mut Modules<'_>, tree: Node<'_>, text: &str) -> Result<Imports> {
    let mut imports = Imports::default();
    for item in tree
        .named_children(&mut tree.walk())
        .filter(|i| i.kind() == "import_statement")
    {
        check_cancel(loader.cancel)?;
        if has_child(item, "type") {
            continue;
        }
        let Some(source) = item.child_by_field_name("source") else {
            continue;
        };
        let spec = text[source.byte_range()].trim_matches(['"', '\'']);
        if !spec.starts_with('.') || spec.len() > 4096 {
            continue;
        }
        let Some(clause) = item
            .named_children(&mut item.walk())
            .find(|n| n.kind() == "import_clause")
        else {
            continue;
        };
        let mut found = None;
        for file in crate::navigation::ecma_paths(loader.path, spec) {
            if LanguageId::detect(&file).compatible(JavaScript) {
                found = loader.read(&file, exports)?;
                if found.is_some() {
                    break;
                }
            }
        }
        let Some(names) = found else { continue };
        for part in clause.named_children(&mut clause.walk()) {
            match part.kind() {
                "namespace_import" => {
                    if let Some(alias) = part.named_child(0) {
                        imports
                            .namespaces
                            .insert(text[alias.byte_range()].into(), Rc::clone(&names));
                    }
                }
                "named_imports" => {
                    for pair in part.named_children(&mut part.walk()) {
                        if let Some(name) = pair.child_by_field_name("name")
                            && name.kind() == "identifier"
                            && !has_child(pair, "type")
                            && names.contains(&text[name.byte_range()])
                        {
                            let local = pair.child_by_field_name("alias").unwrap_or(name);
                            imports.names.insert(text[local.byte_range()].into());
                            imports.ranges.push(name.byte_range());
                            if local != name {
                                imports.ranges.push(local.byte_range());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    check_cancel(loader.cancel)?;
    Ok(imports)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn imported_constants_are_verified_and_respect_local_shadowing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("shared")).unwrap();
        fs::write(root.join("limits.ts"),
            "export const maxRows = 50, delayMs = 1; export let editable = true; const hidden = 2; export const run = () => hidden;").unwrap();
        fs::write(
            root.join("shared/index.js"),
            "const size = 2; export {size as cap};",
        )
        .unwrap();
        for file in ["src/demo.js", "src/demo.ts", "src/demo.tsx"] {
            let (text, expected) = super::super::tests::unmark(
                r#"
                import { §maxRows as §limit, §delayMs, editable, hidden, run } from "../limits";
                import * as opts from "../limits";
                import { §cap } from "../shared";
                import { unknown } from "bare/module";
                const §size = §limit + §delayMs + opts.§maxRows + §cap;
                function f(limit, opts) { return limit + opts.maxRows + §delayMs; }
                { let cap = 0; use(cap); }
                use(editable, hidden, run(), other.maxRows, unknown, §size);
            "#,
            );
            let cancel = AtomicBool::new(false);
            let path = Path::new(file);
            let tree = crate::syntax::parse_source(path, &text, &cancel).unwrap();
            let ranges = bindings(Some(root), path, tree.root_node(), &text, &cancel)
                .unwrap()
                .constants;
            assert_eq!(ranges, expected, "{file}: {}", tree.root_node().to_sexp());
        }
    }

    #[test]
    fn typescript_node_next_never_follows_external_or_type_only_imports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("src");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("limits.ts"), "export const bound = 3, other = 4;").unwrap();
        fs::write(dir.path().join("outside.ts"), "export const outside = 3;").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("outside.ts"), root.join("link.ts")).unwrap();
        let (text, expected) = super::super::tests::unmark(
            r#"
            import {§bound, type other} from './limits.js';
            import type {bound as importedType} from './limits.js';
            import {outside} from '../outside';
            import {outside as linked} from './link';
            log(§bound, other, importedType, outside, linked);
        "#,
        );
        let cancel = AtomicBool::new(false);
        let path = Path::new("demo.ts");
        let tree = crate::syntax::parse_source(path, &text, &cancel).unwrap();
        let ranges = bindings(Some(&root), path, tree.root_node(), &text, &cancel)
            .unwrap()
            .constants;
        assert_eq!(ranges, expected, "{}", tree.root_node().to_sexp());
        assert!(
            bindings(
                Some(&root),
                path,
                tree.root_node(),
                &text,
                &AtomicBool::new(true)
            )
            .is_err()
        );
    }
}
