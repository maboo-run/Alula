//! Resolve constants and parameters in one lexical walk. Only unresolved names and direct
//! package selectors need declaration lookups outside the editor snapshot.
use super::*;
use crate::constants::Bindings;
use std::ops::Range;

type Sites<'a> = HashMap<&'a str, Vec<Range<usize>>>;
const PACKAGE_FILE_LIMIT: usize = 1024;

#[derive(Clone, Copy)]
enum Kind {
    Constant,
    Parameter,
    Other,
}

struct Binding {
    after: usize,
    depth: usize,
    kind: Kind,
}

#[derive(Default)]
struct Uses<'a> {
    package: &'a str,
    imports: Vec<(&'a str, &'a str)>,
    bare: Sites<'a>,
    selectors: HashMap<&'a str, Sites<'a>>,
    resolved: Bindings,
}

fn package_name<'a>(root: Node<'_>, text: &'a str) -> &'a str {
    root.named_children(&mut root.walk())
        .find(|n| n.kind() == "package_clause")
        .and_then(|n| {
            n.named_children(&mut n.walk())
                .find(|c| c.kind() == "package_identifier")
        })
        .map_or("", |n| value(n, text))
}

fn scope(node: Node<'_>) -> bool {
    // Only the outermost body shares the parameter scope. A new closure
    // still has a scope of its own even if it declares no parameters.
    if node.kind() == "block"
        && node.parent().is_some_and(|p| {
            matches!(
                p.kind(),
                "function_declaration" | "method_declaration" | "func_literal"
            )
        })
    {
        return false;
    }
    expressions::is_scope(node)
        || matches!(node.kind(), "default_case" | "type_spec" | "type_alias")
}

fn binding_start(node: Node<'_>, text: &str) -> Option<usize> {
    let parent = node.parent()?;
    if parent.kind() == "expression_list" {
        let declaration = parent.parent()?;
        if declaration.child_by_field_name("alias") == Some(parent) {
            return Some(declaration.child_by_field_name("value")?.end_byte());
        }
        if declaration.kind() == "receive_statement"
            && declaration.child_by_field_name("left") == Some(parent)
            && text[parent.end_byte()..declaration.end_byte()]
                .trim_start()
                .starts_with(":=")
        {
            return Some(declaration.end_byte());
        }
    }
    if parent.kind() == "type_parameter_declaration" {
        return Some(parent.end_byte());
    }
    let after = locals::binder(node, text)?;
    if matches!(
        parent.kind(),
        "parameter_declaration" | "variadic_parameter_declaration"
    ) {
        // Signature types (e.g. an array length) still use the enclosing
        // bindings. Parameters become visible only in the function body.
        let owner = parent.parent()?.parent()?;
        return Some(
            owner
                .child_by_field_name("body")
                .map_or(owner.end_byte(), |b| b.start_byte()),
        );
    }
    Some(after)
}

fn field_key(node: Node<'_>) -> bool {
    let Some(keyed) = node
        .parent()
        .and_then(|p| p.parent())
        .filter(|n| n.kind() == "keyed_element")
    else {
        return false;
    };
    keyed
        .child_by_field_name("key")
        .is_some_and(|k| k.byte_range() == node.byte_range())
        && keyed
            .parent()
            .and_then(|n| n.parent())
            .and_then(|n| n.child_by_field_name("type"))
            .is_none_or(|ty| !matches!(ty.kind(), "map_type" | "slice_type" | "array_type"))
}

fn callee(n: Node<'_>) -> bool {
    n.parent().is_some_and(|p| {
        p.kind() == "call_expression" && p.child_by_field_name("function") == Some(n)
    })
}

impl<'a> Uses<'a> {
    fn read(root: Node<'_>, text: &'a str, cancel: &AtomicBool, project: bool) -> Result<Self> {
        let mut result = Self {
            package: package_name(root, text),
            ..Self::default()
        };
        let mut bindings = HashMap::<&str, Vec<Binding>>::new();
        let mut undo = Vec::new();
        let mut scopes = Vec::new();
        let mut walker = root.walk();
        let mut sites = 0;
        let collect_names = project || text.contains("const");
        'walk: loop {
            check_cancel(cancel)?;
            let n = walker.node();
            if scope(n) {
                scopes.push(undo.len());
            }
            match n.kind() {
                "import_spec" if project => {
                    let alias = field(n, "name", text);
                    let path = field(n, "path", text).trim_matches(['"', '`']);
                    if alias != "_" && result.imports.len() < 128 {
                        result.imports.push((alias, path));
                    }
                }
                "identifier" if value(n, text) != "_" => {
                    sites += 1;
                    if sites > crate::syntax::MAX_CAPTURES {
                        break;
                    }
                    let name = value(n, text);
                    let parent = n.parent().unwrap();
                    // The initializer of x := x still sees the outer x. In
                    // x, err := f(x), a same-block x is an assignment instead.
                    let bound = bindings
                        .get(name)
                        .and_then(|stack| stack.iter().rev().find(|b| b.after <= n.start_byte()));
                    let reused = bound.is_some_and(|b| b.depth == scopes.len())
                        && parent.kind() == "expression_list"
                        && parent
                            .parent()
                            .is_some_and(|p| p.kind() == "short_var_declaration");
                    let kind = if !reused && let Some(after) = binding_start(n, text) {
                        let kind = match parent.kind() {
                            "const_spec" => Kind::Constant,
                            "parameter_declaration" | "variadic_parameter_declaration" => {
                                Kind::Parameter
                            }
                            _ => Kind::Other,
                        };
                        if !scopes.is_empty() {
                            bindings.entry(name).or_default().push(Binding {
                                after,
                                depth: scopes.len(),
                                kind,
                            });
                            undo.push(name);
                        }
                        Some(kind)
                    } else if field_key(n) || parent.kind() == "function_declaration" {
                        Some(Kind::Other)
                    } else {
                        bound.map(|b| b.kind)
                    };
                    match kind {
                        Some(Kind::Constant) => result.resolved.constants.push(n.byte_range()),
                        Some(Kind::Parameter) => result.resolved.parameters.push(n.byte_range()),
                        None if collect_names && !callee(n) => result.reference(n, name, text),
                        _ => {}
                    }
                }
                _ => {}
            }
            if walker.goto_first_child() {
                continue;
            }
            loop {
                if scope(walker.node()) {
                    for name in undo.drain(scopes.pop().unwrap()..) {
                        bindings.get_mut(name).unwrap().pop();
                    }
                }
                if walker.goto_next_sibling() {
                    break;
                }
                if !walker.goto_parent() {
                    break 'walk;
                }
            }
        }
        result.resolve(root, text, None);
        Ok(result)
    }

    fn reference(&mut self, node: Node<'_>, name: &'a str, text: &'a str) {
        self.bare.entry(name).or_default().push(node.byte_range());
        if let Some(selector) = node.parent()
            && selector.kind() == "selector_expression"
            && !callee(selector)
            && let Some(member) = selector.child_by_field_name("field")
            && value(member, text).starts_with(char::is_uppercase)
        {
            let names = self.selectors.entry(name).or_default();
            names
                .entry(value(member, text))
                .or_default()
                .push(member.byte_range());
        }
    }

    fn resolve(&mut self, root: Node<'_>, text: &str, alias: Option<&str>) {
        let package = package_name(root, text);
        let sites = match alias {
            None if package != self.package => return,
            None | Some(".") => &mut self.bare,
            Some(a) => {
                let Some(sites) = self
                    .selectors
                    .get_mut(if a.is_empty() { package } else { a })
                else {
                    return;
                };
                sites
            }
        };
        for decl in root
            .named_children(&mut root.walk())
            .filter(|n| n.kind() == "const_declaration")
        {
            for spec in decl
                .named_children(&mut decl.walk())
                .filter(|n| n.kind() == "const_spec")
            {
                for node in spec.children_by_field_name("name", &mut spec.walk()) {
                    let name = value(node, text);
                    if (alias.is_none() || name.starts_with(char::is_uppercase))
                        && let Some(mut ranges) = sites.remove(name)
                    {
                        self.resolved.constants.append(&mut ranges);
                    }
                }
            }
        }
    }
}

/// Scan only the containing package and directly imported packages. Historical
/// snapshots are resolved lexically and never read project files.
pub(crate) fn go_bindings(
    project: Option<&crate::HighlightProject<'_>>,
    path: &Path,
    tree: Node<'_>,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Bindings> {
    check_cancel(cancel)?;
    let mut uses = Uses::read(tree, text, cancel, project.is_some())?;
    let Some(project) = project else {
        return Ok(uses.resolved);
    };
    ensure!(
        project.root.is_absolute(),
        "expected an absolute project root"
    );
    let source = SourceId::project(project.root, path)?;
    // Skip parsing an unrelated file even when its package declares constants.
    // This matters for large generated packages and standard library imports.
    let members: HashSet<_> = uses
        .selectors
        .values()
        .flat_map(|s| s.keys().copied())
        .collect();
    let mut remaining = MAX_BYTES;
    let mut files = 0;
    let mut scan = |pkg: Package, alias: Option<&str>, uses: &mut Uses<'_>| -> Result<()> {
        let root = pkg.root(&source);
        if remaining == 0 || files >= PACKAGE_FILE_LIMIT || !directory(root, &pkg.1) {
            return Ok(());
        }
        let Ok(entries) = std::fs::read_dir(root.join(&pkg.1)) else {
            return Ok(());
        };
        let tests = alias.is_none() && path.to_string_lossy().ends_with("_test.go");
        let mut names = Vec::new();
        for entry in entries.flatten().take(4096) {
            check_cancel(cancel)?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.ends_with(".go")
                && !name.starts_with(['.', '_'])
                && (tests || !name.ends_with("_test.go"))
                && entry.file_type().is_ok_and(|ty| ty.is_file())
            {
                names.push(pkg.1.join(name));
            }
        }
        names.sort();
        for file in names {
            check_cancel(cancel)?;
            if remaining == 0 || files >= PACKAGE_FILE_LIMIT {
                break;
            }
            if alias.is_none() && file == path {
                continue;
            }
            files += 1;
            let Ok(contents) =
                crate::read_text(root, &file, remaining.min(crate::scan_file_bytes(4)))
            else {
                continue;
            };
            remaining -= contents.len();
            if contents.contains("const")
                && contents
                    .split(|c| !is_identifier(c))
                    .filter(|name| !name.is_empty())
                    .any(|name| match alias {
                        None | Some(".") => uses.bare.contains_key(name),
                        Some("") => members.contains(name),
                        Some(a) => uses.selectors.get(a).is_some_and(|s| s.contains_key(name)),
                    })
                && let Ok(tree) = crate::syntax::parse_source(&file, &contents, cancel)
            {
                uses.resolve(tree.root_node(), &contents, alias);
            }
        }
        Ok(())
    };
    if !uses.bare.is_empty() {
        scan(Package::of(&source), None, &mut uses)?;
    }
    if !uses.selectors.is_empty() || uses.imports.iter().any(|(a, _)| *a == ".") {
        let modules = Modules::read(&source);
        let paths = GoPaths::detect(Some(&source), project.go_paths.clone());
        let mut imports = Vec::new();
        for (alias, import) in std::mem::take(&mut uses.imports) {
            check_cancel(cancel)?;
            let needed = match alias {
                "." => !uses.bare.is_empty(),
                "" => !uses.selectors.is_empty(),
                _ => uses.selectors.contains_key(alias),
            };
            if needed && let Some(pkg) = modules.locate(&source, import, &paths) {
                imports.push((alias, pkg));
            }
        }
        // Large SDKs or generated dependencies must not consume the entire
        // budget before the queried project's own packages.
        imports.sort_by_key(|(_, pkg)| !matches!(pkg.0, Origin::Project));
        for (alias, pkg) in imports {
            scan(pkg, Some(alias), &mut uses)?;
        }
    }
    check_cancel(cancel)?;
    Ok(uses.resolved)
}
