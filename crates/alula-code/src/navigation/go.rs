use super::{
    modules::{Modules, Package, directory},
    *,
};
use alula_platform::i18n::tr;
use std::collections::HashSet;

mod cache;
mod constants;
pub(crate) use constants::go_bindings;
mod expressions;
mod interfaces;
mod locals;
mod markers;
pub use markers::{GoMarker, go_markers};
mod promotion;
mod references;
mod types;
use tree_sitter::Node;

pub(super) struct Go {
    pub smart: bool,
}

#[derive(Clone, Default, Debug)]
struct Facts {
    imports: HashMap<String, String>,
    implicit_imports: Vec<String>,
    namespace: String,
    package: String,
    bindings: HashMap<String, Option<expressions::Chain>>,
    selector: Option<expressions::Chain>,
    enclosing_method: Option<String>,
    factories: Vec<(String, expressions::Chain)>,
    fields: HashMap<(String, String), Field>,
    declarations: Vec<Decl>,
    embedded: HashMap<String, Vec<String>>,
    promoted: HashMap<String, Vec<(String, bool)>>,
}
#[derive(Debug, Clone)]
struct Field {
    shape: types::Shape,
    pos: Position,
}
impl Field {
    fn new(shape: types::Shape, name: Node<'_>) -> Self {
        let point = name.start_position();
        Self {
            shape,
            pos: Position {
                row: point.row,
                byte: point.column,
            },
        }
    }
}
#[derive(Debug, Clone)]
struct Decl {
    name: String,
    pos: Position,
    receiver: String,
    interface: bool,
    pointer: bool,
    is_type: bool,
    is_value: bool,
    concrete_type: bool,
    signature: String,
    results: Vec<types::Shape>,
    parameters: Vec<String>,
}

// A reference to a struct (including a generic one) already identifies its
// concrete type. A named underlying type could itself be an interface.
pub(super) fn concrete_type(decl: Node<'_>) -> bool {
    matches!(decl.kind(), "type_spec" | "type_alias")
        && decl.child_by_field_name("type").is_some_and(|ty| {
            matches!(
                ty.kind(),
                "struct_type"
                    | "slice_type"
                    | "array_type"
                    | "map_type"
                    | "pointer_type"
                    | "channel_type"
                    | "function_type"
            )
        })
}

fn interface_type(decl: Node<'_>) -> bool {
    decl.child_by_field_name("type")
        .is_some_and(|ty| ty.kind() == "interface_type")
}

fn declaration_at(root: Node<'_>, at: usize) -> Option<Node<'_>> {
    let name = root.named_descendant_for_byte_range(at, at + 1)?;
    name.parent()
        .filter(|decl| name.start_byte() == at && decl.child_by_field_name("name") == Some(name))
}

// LSP and spelling matches carry a location, not the declaration kind. A
// method's snippet can omit its enclosing interface or contain an unrelated
// interface parameter. Inspect each returned source snapshot just once.
pub(super) fn declaration_roles(search: &Search<'_>, targets: &mut Vec<Target>) {
    if search.q.intent == Intent::References || targets.is_empty() {
        return;
    }
    // LSP uses the implementation method for both directions. The command
    // selects the direction even when a provider returns a mixture of the two.
    let wanted = match search.q.intent {
        Intent::Implementations => Some(Role::Implementation),
        Intent::Interfaces => Some(Role::Interface),
        _ => None,
    };
    let mut groups: HashMap<_, Vec<_>> = HashMap::new();
    for t in targets.iter_mut() {
        if matches!(t.evidence, Evidence::LanguageServer | Evidence::Spelling)
            && LanguageId::detect(t.source.path()) == LanguageId::Go
            && (wanted.is_some() || Role::for_path(t.source.path()).is_none())
        {
            groups
                .entry(&t.source)
                .or_default()
                .push((t.position, &mut t.role));
        }
    }
    for (id, positions) in groups {
        let Some(doc) = search.docs.get(id) else {
            continue;
        };
        let Ok(tree) = crate::syntax::parse_source(id.path(), &doc.text, search.q.cancel) else {
            continue;
        };
        for (pos, role) in positions {
            let at = doc.lines[pos.row] + pos.byte;
            if wanted.is_some() && id == search.q.source && at == search.start {
                continue;
            }
            let Some(decl) = declaration_at(tree.root_node(), at) else {
                continue;
            };
            // Method names are invariant across Go interface dispatch. Type
            // names differ and a named alias can point back to the contract.
            if wanted.is_some()
                && !matches!(decl.kind(), "type_spec" | "type_alias")
                && field(decl, "name", &doc.text) != search.name
            {
                continue;
            }
            match decl.kind() {
                "method_elem" => *role = Role::Interface,
                "type_spec" | "type_alias" if interface_type(decl) => *role = Role::Interface,
                "type_spec" if wanted.is_some() => *role = Role::Implementation,
                "type_alias" if wanted.is_some() && concrete_type(decl) => {
                    *role = Role::Implementation
                }
                "method_declaration" | "function_declaration"
                    if decl.child_by_field_name("body").is_some()
                        && (wanted.is_some() || decl.kind() == "method_declaration") =>
                {
                    *role = Role::Implementation
                }
                _ => {}
            }
        }
    }
    if let Some(wanted) = wanted {
        let mut seen = HashSet::new();
        targets.retain(|t| {
            t.role == wanted && seen.insert((t.source.clone(), t.position.row, t.position.byte))
        });
    }
}

fn value<'a>(node: Node<'_>, text: &'a str) -> &'a str {
    &text[node.byte_range()]
}
fn field<'a>(node: Node<'_>, key: &str, text: &'a str) -> &'a str {
    node.child_by_field_name(key)
        .map(|n| value(n, text))
        .unwrap_or_default()
}
fn bare(name: &str) -> &str {
    name.trim_start_matches('*')
        .split('[')
        .next()
        .unwrap_or(name)
}
fn visit(node: Node<'_>, mut f: impl FnMut(Node<'_>)) {
    let mut walk = node.walk();
    loop {
        f(walk.node());
        if walk.goto_first_child() {
            continue;
        }
        while !walk.goto_next_sibling() {
            if !walk.goto_parent() {
                return;
            }
        }
    }
}
fn base_type(node: Node<'_>, text: &str) -> String {
    let mut found = String::new();
    visit(node, |n| {
        if found.is_empty() && n.kind() == "parameter_declaration" {
            found = field(n, "type", text).into()
        }
    });
    found
}

impl Facts {
    fn read(
        id: &SourceId,
        doc: &Document,
        cursor: Option<usize>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        check_cancel(cancel)?;
        if cursor.is_none() && doc.text.len() <= 256 * 1024 {
            return cache::declarations(id, doc, cancel);
        }
        let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
        Self::from_tree(id, &doc.text, tree.root_node(), cursor, cancel)
    }
    fn from_tree(
        id: &SourceId,
        text: &str,
        root: Node<'_>,
        cursor: Option<usize>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let mut out = Facts {
            namespace: Modules::read(id).name(id),
            ..Default::default()
        };
        let mut owner = String::new();
        visit(root, |n| {
            match n.kind() {
                "package_clause" => {
                    out.package = value(n, text).trim_start_matches("package").trim().into()
                }
                "import_spec" => {
                    let path = field(n, "path", text).trim_matches(['"', '\x60']);
                    let alias = field(n, "name", text);
                    let alias = if alias.is_empty() {
                        out.implicit_imports.push(path.to_owned());
                        let mut parts = path.rsplit('/');
                        let last = parts.next().unwrap_or("");
                        if last
                            .strip_prefix('v')
                            .is_some_and(|s| s.parse::<u32>().is_ok())
                        {
                            parts.next().unwrap_or(last)
                        } else {
                            last
                        }
                    } else {
                        alias
                    };
                    out.imports.insert(alias.into(), path.into());
                }
                "type_spec" | "type_alias" => {
                    owner = field(n, "name", text).into();
                    let interface = interface_type(n);
                    if let Some(body) = n.child_by_field_name("type").filter(|_| interface) {
                        let parents = body
                            .named_children(&mut body.walk())
                            .filter(|item| item.kind() == "type_elem")
                            .map(|item| value(item, text).to_owned())
                            .collect();
                        out.embedded.insert(owner.clone(), parents);
                    }
                    out.declare(n, text, "", interface);
                }
                "method_elem" => out.declare(n, text, &owner, true),
                "field_declaration" => {
                    let Some(spec) = n
                        .parent()
                        .and_then(|p| p.parent())
                        .and_then(|p| p.parent())
                        .filter(|s| matches!(s.kind(), "type_spec" | "type_alias"))
                    else {
                        return;
                    };
                    let owner = field(spec, "name", text).to_string();
                    if n.child_by_field_name("name").is_none()
                        && let Some(ty) = n.child_by_field_name("type")
                    {
                        let shape = types::Shape::read(ty, text);
                        if let types::Shape::Named(ref name, _) = shape {
                            let simple = name.rsplit('.').next().unwrap_or(name);
                            let base = ty.child_by_field_name("type").unwrap_or(ty);
                            let ident = base.child_by_field_name("name").unwrap_or(base);
                            out.fields.insert(
                                (owner.clone(), simple.to_string()),
                                Field::new(shape.clone(), ident),
                            );
                            out.promoted
                                .entry(owner.clone())
                                .or_default()
                                .push((name.clone(), value(n, text).trim_start().starts_with('*')));
                        }
                    }
                    let mut c = n.walk();
                    for name in n.children_by_field_name("name", &mut c) {
                        out.fields.insert(
                            (owner.clone(), value(name, text).into()),
                            Field::new(
                                n.child_by_field_name("type")
                                    .map(|ty| types::Shape::read(ty, text))
                                    .unwrap_or(types::Shape::Unknown),
                                name,
                            ),
                        );
                    }
                }
                "method_declaration" | "function_declaration" => {
                    let receiver = n
                        .child_by_field_name("receiver")
                        .map(|r| base_type(r, text))
                        .unwrap_or_default();
                    if n.kind() == "function_declaration" {
                        out.record_factory(n, text);
                    } else if cursor.is_some_and(|at| n.byte_range().contains(&at)) {
                        out.enclosing_method = Some(field(n, "name", text).to_owned());
                    }
                    out.declare(n, text, bare(&receiver), false);
                }
                "var_spec" | "const_spec" => out.declare(n, text, "", false),
                _ => {}
            }
            if let Some(at) = cursor
                && n.start_byte() <= at
            {
                match n.kind() {
                    "selector_expression" | "keyed_element" => out.record_selector(n, text, at),
                    "parameter_declaration"
                    | "var_spec"
                    | "short_var_declaration"
                    | "range_clause" => out.record_binding(n, text, at),
                    _ => {}
                }
            }
        });
        check_cancel(cancel)?;
        Ok(out)
    }
    fn declare(&mut self, node: Node<'_>, text: &str, receiver: &str, interface: bool) {
        let is_value = matches!(node.kind(), "var_spec" | "const_spec");
        if is_value {
            // Grouped var declarations add an intermediate var_spec_list.
            let declaration = match node.parent() {
                Some(parent) if parent.kind() == "var_spec_list" => parent.parent(),
                other => other,
            };
            if !declaration
                .and_then(|n| n.parent())
                .is_some_and(|p| p.kind() == "source_file")
            {
                return;
            }
        }
        for n in node
            .children_by_field_name("name", &mut node.walk())
            .filter(|n| n.is_named())
        {
            let point = n.start_position();
            let signature = if let Some(params) = node.child_by_field_name("parameters") {
                let result = node
                    .child_by_field_name("result")
                    .map(|r| self.params(r, text))
                    .unwrap_or_default();
                format!("({})->({result})", self.params(params, text))
            } else {
                String::new()
            };
            self.declarations.push(Decl {
                name: value(n, text).into(),
                pos: Position {
                    row: point.row,
                    byte: point.column,
                },
                receiver: receiver.to_string(),
                is_value,
                is_type: matches!(node.kind(), "type_spec" | "type_alias"),
                concrete_type: concrete_type(node),
                pointer: node
                    .child_by_field_name("receiver")
                    .is_some_and(|r| base_type(r, text).starts_with('*')),
                interface,
                signature,
                results: expressions::results(node, text),
                parameters: types::parameters(node, text),
            });
        }
    }
    fn params(&self, node: Node<'_>, text: &str) -> String {
        if node.kind() != "parameter_list" {
            return self.ty(node, text);
        }
        let mut args = vec![];
        for p in node.named_children(&mut node.walk()) {
            let Some(ty) = p.child_by_field_name("type") else {
                continue;
            };
            let count = p
                .children_by_field_name("name", &mut p.walk())
                .count()
                .max(1);
            let mut ty = self.ty(ty, text);
            if p.kind() == "variadic_parameter_declaration" {
                ty.insert_str(0, "...")
            }
            args.extend(std::iter::repeat_n(ty, count));
        }
        args.join(",")
    }
    fn ty(&self, n: Node<'_>, text: &str) -> String {
        if n.kind() == "qualified_type" {
            let pkg = field(n, "package", text);
            return format!(
                "{}.{}",
                self.imports.get(pkg).map(String::as_str).unwrap_or(pkg),
                field(n, "name", text)
            );
        }
        if n.child_count() == 0 {
            let name = value(n, text);
            if n.kind() == "type_identifier" && name.starts_with(char::is_uppercase) {
                return format!("{}.{}", self.namespace, name);
            }
            return name.into();
        }
        let mut out = String::new();
        let mut walk = n.walk();
        if walk.goto_first_child() {
            loop {
                let child = walk.node();
                if child.child_count() == 0 || child.kind() == "qualified_type" {
                    if child.kind() != "comment" {
                        out.push_str(&self.ty(child, text))
                    }
                } else if walk.goto_first_child() {
                    continue;
                }
                while !walk.goto_next_sibling() {
                    if !walk.goto_parent() || walk.node() == n {
                        return out;
                    }
                }
            }
        }
        out
    }
}

fn qualifier(text: &str, start: usize) -> Vec<&str> {
    let before = text[..start].trim_end();
    if !before.ends_with('.') {
        return vec![];
    }
    let chain = before
        .trim_end_matches('.')
        .trim_end()
        .rsplit(|c: char| c != '.' && !is_identifier(c))
        .next()
        .unwrap_or("");
    chain.split('.').collect()
}

// A path such as "domain/logic-lib" may declare "package engine".
// Only inspect existing source files from imports without an explicit alias.
fn declares_package(
    pkg: &Package,
    id: &SourceId,
    alias: &str,
    cancel: &AtomicBool,
) -> Result<bool> {
    let root = pkg.root(id);
    if !directory(root, &pkg.1) {
        return Ok(false);
    }
    let Ok(dir) = std::fs::read_dir(root.join(&pkg.1)) else {
        return Ok(false);
    };
    for file in dir
        .flatten()
        .take(256)
        .filter(|f| {
            let name = f.file_name();
            let name = name.to_string_lossy();
            name.ends_with(".go") && !name.ends_with("_test.go") && !name.starts_with(['.', '_'])
        })
        .take(3)
    {
        check_cancel(cancel)?;
        let path = pkg.1.join(file.file_name());
        let Ok(text) = crate::read_text(root, &path, 512 * 1024) else {
            continue;
        };
        let tree = crate::syntax::parse_source(&path, &text, cancel)?;
        let root = tree.root_node();
        for n in root.named_children(&mut root.walk()) {
            if n.kind() == "package_clause" {
                return Ok(value(n, &text).trim_start_matches("package").trim() == alias);
            }
        }
    }
    Ok(false)
}

#[derive(Default)]
struct Packages {
    paths: GoPaths,
    files: HashMap<SourceId, Facts>,
    loaded: HashSet<Package>,
}
impl Packages {
    fn scan(&mut self, search: &mut Search<'_>, pkg: &Package) -> Result<()> {
        if !self.loaded.insert(pkg.clone()) {
            return Ok(());
        }
        let source = search.q.source;
        if search.exhausted() {
            search.truncated = true;
            for (id, doc) in &search.docs {
                if Package::of(id) == *pkg
                    && !self.files.contains_key(id)
                    && id.path().extension().is_some_and(|ext| ext == "go")
                    && !id.path().to_string_lossy().ends_with("_test.go")
                {
                    self.files
                        .insert(id.clone(), Facts::read(id, doc, None, search.q.cancel)?);
                }
            }
            return Ok(());
        }
        let root = pkg.root(source);
        if !directory(root, &pkg.1) {
            return Ok(());
        }
        let Ok(files) = std::fs::read_dir(root.join(&pkg.1)) else {
            return Ok(());
        };
        let mut names = Vec::new();
        for (i, file) in files.flatten().enumerate() {
            if i >= 4096 {
                search.truncated = true;
                break;
            }
            let path = pkg.1.join(file.file_name());
            if path.extension().is_some_and(|e| e == "go")
                && !path.to_string_lossy().ends_with("_test.go")
            {
                names.push(path)
            }
        }
        names.sort();
        for path in names {
            let id = source.at(pkg.0.clone(), &path)?;
            if self.files.contains_key(&id) {
                continue;
            }
            let cancel = search.q.cancel;
            if let Some(doc) = search.load(&id)? {
                self.files
                    .insert(id.clone(), Facts::read(&id, doc, None, cancel)?);
            }
        }
        Ok(())
    }
    fn declarations<'a>(
        &'a self,
        pkg: &'a Package,
    ) -> impl Iterator<Item = (&'a SourceId, &'a Facts, &'a Decl)> {
        self.files
            .iter()
            .filter(move |(id, _)| Package::of(id) == *pkg)
            .flat_map(|(id, f)| f.declarations.iter().map(move |d| (id, f, d)))
    }
}
impl Provider for Go {
    fn refine(&self, search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
        let id = search.q.source;
        let tree = crate::syntax::parse_source(id.path(), search.q.text, search.q.cancel)?;
        if search.q.intent != Intent::Interfaces
            && let Some(local) = locals::resolve(search, tree.root_node(), self.smart)?
        {
            return Ok(Some(local));
        }
        let here = Facts::from_tree(
            id,
            search.q.text,
            tree.root_node(),
            Some(search.start),
            search.q.cancel,
        )?;
        let parts = qualifier(search.q.text, search.start);
        let mut cache = Packages {
            paths: std::mem::take(&mut search.go_paths),
            ..Default::default()
        };
        let pos = Position::at(search.q.text, search.start).unwrap();
        let own = here.declarations.iter().find(|d| d.pos == pos).cloned();
        if search.q.intent == Intent::References {
            let generic = search.generic(search.local)?;
            if own.as_ref().is_some_and(|d| d.is_value) {
                return references::package_values(search, &here, generic).map(Some);
            }
            cache.files.insert(id.clone(), here);
            if let Some(filtered) = cache.member_references(search, own.as_ref(), &generic)? {
                return Ok(Some(filtered));
            }
            if !matches!(id.origin(), Origin::Dependency { .. }) {
                return Ok(Some(generic));
            }
            let mut found = Vec::new();
            let mut callers = HashMap::new();
            for mut t in generic {
                let doc = &search.docs[&t.source];
                if t.source.origin() == id.origin() {
                    found.push(t);
                    continue;
                }
                let offset = doc.lines[t.position.row] + t.position.byte;
                if !callers.contains_key(&t.source) {
                    callers.insert(
                        t.source.clone(),
                        Facts::read(&t.source, doc, None, search.q.cancel)?,
                    );
                }
                let facts = &callers[&t.source];
                if let [alias] = qualifier(&doc.text, offset).as_slice()
                    && (facts.imports.get(*alias) == Some(&cache.files[id].namespace)
                        || (*alias == cache.files[id].package
                            && facts.implicit_imports.contains(&cache.files[id].namespace)))
                {
                    t.evidence = Evidence::Package;
                    found.push(t)
                }
            }
            return Ok(Some(found));
        }
        let local = Package::of(id);
        cache.files.insert(id.clone(), here);
        if search.q.intent == Intent::Interfaces {
            let decl = own
                .as_ref()
                .filter(|d| !d.interface && (d.concrete_type || !d.receiver.is_empty()))
                .context(tr("请在 Go 具体类型或方法的声明处查找接口"))?;
            cache.scan(search, &local)?;
            return cache.interfaces_for(search, &local, decl).map(Some);
        }
        if search.q.intent == Intent::Implementations
            && own
                .as_ref()
                .is_some_and(|d| !d.interface && (d.is_type || !d.signature.is_empty()))
        {
            return Ok(Some(Vec::new()));
        }
        // A large caller directory must not exhaust the request budget before
        // we have even opened the explicitly imported package.
        let direct = if let [alias] = parts.as_slice()
            && !cache.files[id].bindings.contains_key(*alias)
        {
            let here = &cache.files[id];
            if let Some(import) = here.imports.get(*alias).cloned() {
                Some(cache.imported(search, id, &import)?)
            } else {
                let modules = Modules::read(id);
                let mut matched = None;
                for import in here.implicit_imports.iter().take(48) {
                    check_cancel(search.q.cancel)?;
                    if let Some(pkg) = modules.locate(id, import, &cache.paths)
                        && declares_package(&pkg, id, alias, search.q.cancel)?
                    {
                        if matched.is_some() {
                            return Ok(Some(vec![]));
                        }
                        matched = Some(pkg);
                    }
                }
                matched
            }
        } else {
            None
        };
        let resolved = if let Some(pkg) = direct {
            cache.scan(search, &pkg)?;
            Some((pkg, String::new()))
        } else {
            cache.scan(search, &local)?;
            cache.receiver(search, id, &parts)?
        };
        let qualified_type = resolved.is_some();
        let (pkg, receiver) = resolved
            .unwrap_or_else(|| (local.clone(), own.map(|d| d.receiver).unwrap_or_default()));
        let imported = pkg != local;
        // A forwarding method can itself satisfy the interface. Searching by
        // its common name first may fill the entire budget with unrelated packages.
        let forwarding = cache.files[id].enclosing_method.as_ref() == Some(&search.name)
            && cache.files[id].selector.is_some()
            && qualified_type;
        if (self.smart || search.q.intent == Intent::Implementations)
            && forwarding
            && cache
                .declarations(&pkg)
                .any(|(_, _, d)| d.interface && d.receiver == receiver && d.name == search.name)
            && let Some(target) = cache.factory_method(search, &pkg, &receiver)?
        {
            return Ok(Some(vec![target]));
        }
        let candidates = cache
            .declarations(&pkg)
            .filter(|(_, f, d)| {
                d.name == search.name
                    && d.receiver == receiver
                    && (imported || f.package == cache.files[id].package)
            })
            .collect::<Vec<_>>();
        // An embedded method belongs to the declared receiver's full contract.
        // Its declaration can be in another package, with a different import alias.
        let inherited = candidates.is_empty()
            && !receiver.is_empty()
            && cache.files.iter().any(|(source, facts)| {
                Package::of(source) == pkg && facts.embedded.contains_key(&receiver)
            });
        if candidates.is_empty() && !receiver.is_empty() && qualified_type && !inherited {
            let name = search.name.clone();
            let Some((owner, at, evidence)) = cache.selector(search, &pkg, &receiver, &name)?
            else {
                return Ok(Some(Vec::new()));
            };
            // A struct can embed an interface. Its promoted declaration still
            // dispatches through that contract and has no executable body.
            let contract = cache.files[&owner]
                .declarations
                .iter()
                .find(|d| d.interface && d.pos == at);
            if search.q.intent == Intent::Implementations
                && let Some(decl) = contract
            {
                let iface = decl.receiver.clone();
                let methods = cache.required_methods(search, &Package::of(&owner), &iface)?;
                return cache.implementations(search, &methods, true).map(Some);
            }
            let mut target = search.docs[&owner].target(owner.clone(), at, evidence);
            if let Some(t) = target.as_mut()
                && contract.is_some()
            {
                t.role = Role::Interface;
            }
            return Ok(Some(target.into_iter().collect()));
        }
        // A concrete type, method or function can be opened directly.
        if search.q.intent == Intent::Implementations
            && !inherited
            && candidates.iter().any(|(source, _, d)| {
                (!d.interface && !d.signature.is_empty())
                    || (d.concrete_type && (*source != id || d.pos != pos))
            })
        {
            search.q.intent = Intent::Declaration;
        }
        if search.q.intent == Intent::Implementations || inherited {
            let (iface, method) = if inherited {
                (receiver, true)
            } else {
                let d = candidates
                    .iter()
                    .find(|(_, _, d)| d.interface)
                    .map(|(_, _, d)| d)
                    .context(tr("请从接口、接口方法或可推断类型的调用查找实现"))?;
                if d.receiver.is_empty() {
                    (d.name.clone(), false)
                } else {
                    (d.receiver.clone(), true)
                }
            };
            let methods = cache.required_methods(search, &pkg, &iface)?;
            if method && !methods.contains_key(&search.name) {
                return Ok(Some(Vec::new()));
            }
            if search.q.intent == Intent::Implementations {
                return cache.implementations(search, &methods, method).map(Some);
            }
            return Ok(Some(
                methods[&search.name]
                    .locations
                    .iter()
                    .filter_map(|(id, pos)| {
                        search.docs[id]
                            .target(id.clone(), *pos, Evidence::Package)
                            .map(|mut t| {
                                t.role = Role::Interface;
                                t
                            })
                    })
                    .collect(),
            ));
        }
        if (!parts.is_empty() && !imported && !qualified_type)
            || (candidates.is_empty() && !imported && !qualified_type)
        {
            return Ok(None);
        }
        Ok(Some(
            candidates
                .into_iter()
                .filter_map(|(source, _, d)| {
                    search.docs[source]
                        .target(source.clone(), d.pos, Evidence::Package)
                        .map(|mut t| {
                            if d.interface {
                                t.role = Role::Interface
                            } else if !d.receiver.is_empty() {
                                t.role = Role::Implementation
                            }
                            t
                        })
                })
                .collect(),
        ))
    }
}
