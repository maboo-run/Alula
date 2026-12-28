//! Explicit imports are stronger evidence than a workspace-wide spelling.
//! Each dialect translates AST nodes into a path plus an exported name. The
//! common verifier reads through SourceId and checks a real declaration.
use super::*;
use alula_platform::i18n::tr;
use std::path::{Component, PathBuf};
use tree_sitter::Node;

pub(super) struct Imports;

struct Import {
    exported: String,
    files: Vec<PathBuf>,
}

pub(crate) fn relative(dir: &Path, spec: &Path) -> Option<PathBuf> {
    let mut out = dir.to_owned();
    for component in spec.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => out.push(part),
            Component::ParentDir if out.pop() => {}
            _ => return None,
        }
    }
    source::safe(&out).then_some(out)
}

fn name<'a>(node: Node<'_>, key: &str, text: &'a str) -> Option<&'a str> {
    Some(&text[node.child_by_field_name(key)?.byte_range()])
}

/// A Python source root can lie below the repository root, e.g. a service
/// in a monorepo. Search only relative to the caller's project ancestors.
pub(crate) fn python_files(caller: &Path, module: &str) -> Result<Vec<PathBuf>> {
    let dots = module.bytes().take_while(|b| *b == b'.').count();
    let suffix = module[dots..].replace('.', "/");
    let mut files = Vec::new();
    let mut append = |dir: &Path| {
        if let Some(path) = relative(dir, Path::new(&suffix)) {
            files.extend([
                path.with_extension("py"),
                path.with_extension("pyi"),
                path.join("__init__.py"),
                path.join("__init__.pyi"),
            ]);
        }
    };
    if dots > 0 {
        append(
            caller
                .ancestors()
                .nth(dots)
                .context(tr("导入路径超出项目"))?,
        );
    } else {
        for dir in caller.ancestors().skip(1) {
            append(dir);
        }
    }
    Ok(files)
}

fn python(node: Node<'_>, search: &Search<'_>) -> Result<Option<Import>> {
    let text = search.q.text;
    let Some(module) = name(node, "module_name", text) else {
        return Ok(None);
    };
    for n in node.children_by_field_name("name", &mut node.walk()) {
        let exported = name(n, "name", text).unwrap_or(&text[n.byte_range()]);
        if name(n, "alias", text).unwrap_or(exported) != search.name {
            continue;
        }
        return Ok(Some(Import {
            files: python_files(search.q.source.path(), module)?,
            exported: exported.to_owned(),
        }));
    }
    Ok(None)
}

// File-backed module layout is shared by explicit navigation and constant colors.
pub(crate) fn rust_files(file: &Path, module: &str) -> Option<Vec<PathBuf>> {
    let parent = file.parent()?;
    let src = parent.ancestors().find(|p| p.ends_with("src"));
    let mut parts = module.split("::").map(str::trim).peekable();
    let mut base = if parts.peek() == Some(&"crate") {
        parts.next();
        src.unwrap_or(parent).to_owned()
    } else if matches!(file.file_stem()?.to_str()?, "main" | "lib" | "mod") {
        parent.to_owned()
    } else {
        parent.join(file.file_stem()?)
    };
    for part in parts {
        match part {
            "self" => {}
            "super" if Some(base.as_path()) != src && base.pop() => {}
            "super" | "" => return None,
            key if key.chars().all(|c| c == '_' || c.is_alphanumeric()) => base.push(key),
            _ => return None,
        }
    }
    if !source::safe(&base) {
        return None;
    }
    if Some(base.as_path()) == src {
        if parent == base && matches!(file.file_stem()?.to_str()?, "main" | "lib") {
            return Some(vec![file.to_owned()]);
        }
        return Some(vec![base.join("lib.rs"), base.join("main.rs")]);
    }
    Some(vec![base.with_extension("rs"), base.join("mod.rs")])
}

// Expand grouped uses once, preserving the source tokens for both sides of 'as'.
pub(crate) fn rust_uses<'t>(
    node: Node<'t>,
    text: &str,
) -> impl Iterator<Item = (String, Node<'t>, Node<'t>)> {
    use std::rc::Rc;
    let mut pending = Vec::new();
    if let Some(arg) = node.child_by_field_name("argument") {
        pending.push((arg, Rc::<str>::from("")));
    }
    std::iter::from_fn(move || {
        while let Some((n, prefix)) = pending.pop() {
            match n.kind() {
                "scoped_use_list" => {
                    let path = name(n, "path", text)?;
                    if prefix.len() + path.len() <= 4096 {
                        pending.push((
                            n.child_by_field_name("list")?,
                            format!("{prefix}{path}::").into(),
                        ));
                    }
                }
                "use_list" => {
                    for child in n.named_children(&mut n.walk()) {
                        pending.push((child, prefix.clone()));
                    }
                }
                "use_as_clause" | "identifier" | "scoped_identifier" | "self" => {
                    let path = if n.kind() == "use_as_clause" {
                        n.child_by_field_name("path")?
                    } else {
                        n
                    };
                    let exported = path.child_by_field_name("name").unwrap_or(path);
                    let local = n.child_by_field_name("alias").unwrap_or(exported);
                    return Some((
                        format!("{prefix}{}", &text[path.byte_range()]),
                        exported,
                        local,
                    ));
                }
                _ => {}
            }
        }
        None
    })
}

fn rust(node: Node<'_>, search: &Search<'_>) -> Option<Import> {
    let text = search.q.text;
    for (full, exported, local) in rust_uses(node, text) {
        if text[local.byte_range()] == search.name
            && let Some((module, _)) = full.rsplit_once("::")
        {
            return Some(Import {
                files: rust_files(search.q.source.path(), module)?,
                exported: text[exported.byte_range()].to_owned(),
            });
        }
    }
    None
}

fn binding(node: Node<'_>, search: &Search<'_>) -> Result<Option<Import>> {
    Ok(match (search.lang, node.kind()) {
        (LanguageId::Rust, "use_declaration") => rust(node, search),
        (LanguageId::Python, "import_from_statement") => python(node, search)?,
        _ => None,
    })
}

pub(super) fn matches_alias(search: &Search<'_>, exported: &str) -> bool {
    if search.lang == LanguageId::Vue {
        return crate::vue::script(search.q.text, search.q.cancel)
            .is_ok_and(|tree| ecma::matches_alias(tree.root_node(), search, exported));
    }
    let Ok(tree) =
        crate::syntax::parse_source(search.q.source.path(), search.q.text, search.q.cancel)
    else {
        return false;
    };
    let root = tree.root_node();
    if search.lang.compatible(LanguageId::JavaScript) {
        return ecma::matches_alias(root, search, exported);
    }
    root.named_children(&mut root.walk()).any(|node| {
        binding(node, search)
            .ok()
            .flatten()
            .is_some_and(|import| import.exported == exported || import.exported == "default")
    })
}

impl Provider for Imports {
    fn refine(&self, search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
        let implementation = implementations::call(search);
        if search.q.intent != Intent::Declaration && !implementation {
            return Ok(None);
        }
        // A selector such as obj.run() does not refer to an imported run().
        if implementation
            && search.q.text[..search.start]
                .trim_end()
                .ends_with(['.', ':'])
        {
            return Ok(Some(Vec::new()));
        }
        let source = search.q.source;
        let cancel = search.q.cancel;
        let tree = crate::syntax::parse_source(source.path(), search.q.text, cancel)?;
        let root = tree.root_node();
        for node in root.named_children(&mut root.walk()) {
            check_cancel(cancel)?;
            let import = binding(node, search)?;
            let Some(import) = import else { continue };
            let mut targets = vec![];
            for file in &import.files {
                if !search.lang.compatible(LanguageId::detect(file)) {
                    continue;
                }
                let id = source.at(source.origin().clone(), file)?;
                let Some(doc) = search.load(&id)? else {
                    continue;
                };
                for symbol in crate::document_symbols(id.path(), &doc.text, cancel)? {
                    if symbol.kind == SymbolKind::Definition
                        && symbol.name == import.exported
                        && let Some(t) = doc.target(
                            id.clone(),
                            Position {
                                row: symbol.line - 1,
                                byte: symbol.column - 1,
                            },
                            Evidence::Package,
                        )
                    {
                        targets.push(t)
                    }
                }
                if !targets.is_empty() {
                    break;
                }
            }
            if targets.is_empty() && search.lang == LanguageId::Rust {
                continue;
            }
            if targets.is_empty()
                && search.lang == LanguageId::Python
                && name(node, "module_name", search.q.text).is_some_and(|m| !m.starts_with('.'))
            {
                // An SDK import has no project directory prefix.
                let module_files = &import.files[import.files.len().saturating_sub(4)..];
                targets = sdk::imported(search, module_files, &import.exported)?;
            }
            if implementation {
                implementations::retain_bodies(search, &mut targets);
            }
            return Ok(Some(targets));
        }
        if implementation {
            return Ok(Some(implementations::local_functions(search)));
        }
        Ok(None)
    }
}
