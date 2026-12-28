//! Relative ECMAScript imports and explicit TypeScript inheritance. Resolve
//! aliases against the source that declares them, including at barrel hops.
use super::*;
use std::collections::{BTreeSet, HashSet, VecDeque};
use tree_sitter::Node;
pub(super) mod bindings;
pub(super) mod members;
pub(super) mod npm;

fn field<'a>(n: Node<'_>, key: &str, text: &'a str) -> Option<&'a str> {
    Some(&text[n.child_by_field_name(key)?.byte_range()])
}

fn position(n: Node<'_>) -> Position {
    let p = n.start_position();
    Position {
        row: p.row,
        byte: p.column,
    }
}

pub(super) fn project_spec(spec: &str) -> bool {
    spec.starts_with("./") || spec.starts_with("../") || spec.starts_with("@/")
}

pub(crate) fn paths(caller: &Path, spec: &str) -> Vec<PathBuf> {
    let path = if let Some(suffix) = spec.strip_prefix("@/") {
        let src = caller
            .ancestors()
            .find(|p| p.ends_with("src"))
            .unwrap_or(Path::new("src"));
        imports::relative(src, Path::new(suffix)).filter(|p| p.starts_with(src))
    } else if project_spec(spec) {
        caller
            .parent()
            .and_then(|dir| imports::relative(dir, Path::new(spec)))
    } else {
        None
    };
    let Some(path) = path else {
        return vec![];
    };
    // NodeNext imports use the emitted extension even in TypeScript source.
    let mut files = vec![];
    if matches!(
        LanguageId::detect(caller),
        LanguageId::TypeScript | LanguageId::Tsx
    ) {
        let extensions: &[&str] = match path.extension().and_then(|e| e.to_str()) {
            Some("js") => &["ts", "tsx", "d.ts"],
            Some("jsx") => &["tsx", "d.ts"],
            Some("mjs") => &["mts", "d.mts"],
            Some("cjs") => &["cts", "d.cts"],
            _ => &[],
        };
        files.extend(extensions.iter().map(|ext| path.with_extension(ext)));
    }
    if path.extension().is_some() {
        files.push(path);
    } else {
        for base in [path.clone(), path.join("index")] {
            for ext in ["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "vue"] {
                files.push(base.with_extension(ext));
            }
        }
    }
    files
}

#[derive(Clone)]
struct Binding {
    spec: Option<String>,
    name: String,
}

fn imports(
    node: Node<'_>,
    text: &str,
    bindings: &mut HashMap<String, Binding>,
    mut locals: Option<&mut HashMap<String, Position>>,
) {
    let Some(spec) = field(node, "source", text) else {
        return;
    };
    let spec = spec.trim_matches(['"', '\'']);
    let Some(clause) = node
        .named_children(&mut node.walk())
        .find(|n| n.kind() == "import_clause")
    else {
        return;
    };
    let mut insert = |label: Node<'_>, exported: &str| {
        let local = &text[label.byte_range()];
        if !project_spec(spec)
            && let Some(locals) = &mut locals
        {
            locals.insert(local.to_owned(), position(label));
        }
        bindings.insert(
            local.into(),
            Binding {
                spec: Some(spec.into()),
                name: exported.into(),
            },
        );
    };
    for item in clause.named_children(&mut clause.walk()) {
        match item.kind() {
            "identifier" => insert(item, "default"),
            "namespace_import" => {
                if let Some(name) = item.named_child(0) {
                    insert(name, "*");
                }
            }
            "named_imports" => {
                for n in item.named_children(&mut item.walk()) {
                    if let Some(exported) = n.child_by_field_name("name") {
                        insert(
                            n.child_by_field_name("alias").unwrap_or(exported),
                            &text[exported.byte_range()],
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

pub(super) fn matches_alias(root: Node<'_>, search: &Search<'_>, exported: &str) -> bool {
    let mut names = HashMap::new();
    for item in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "import_statement")
    {
        imports(item, search.q.text, &mut names, None);
    }
    names
        .get(&search.name)
        .is_some_and(|import| import.name == exported || import.name == "default")
}

#[derive(Default)]
struct Module {
    imports: HashMap<String, Binding>,
    exports: HashMap<String, Binding>,
    stars: Vec<String>,
    locals: HashMap<String, Position>,
    types: HashMap<String, Class>,
}

#[derive(Default)]
struct Class {
    bases: Vec<String>,
    methods: Vec<(Position, bool)>,
    concrete: bool,
}

fn class(node: Node<'_>, text: &str, query: &str, arity: Option<usize>) -> Class {
    let mut class = Class {
        concrete: node.kind() == "class_declaration",
        ..Default::default()
    };
    let mut base = |n: Node<'_>| {
        let raw = &text[n.byte_range()];
        let name = raw.split('<').next().unwrap_or(raw).trim();
        if !name.is_empty() && name.chars().all(is_identifier) {
            class.bases.push(name.into());
        }
    };
    for part in node.named_children(&mut node.walk()) {
        match part.kind() {
            "extends_type_clause" => {
                for n in part.children_by_field_name("type", &mut part.walk()) {
                    base(n)
                }
            }
            "class_heritage" => {
                for clause in part.named_children(&mut part.walk()) {
                    for n in clause
                        .named_children(&mut clause.walk())
                        .filter(|n| n.kind() != "type_arguments" && !n.is_extra())
                    {
                        base(n)
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(body) = node.child_by_field_name("body") {
        for method in body.named_children(&mut body.walk()) {
            if !matches!(
                method.kind(),
                "method_definition" | "method_signature" | "abstract_method_signature"
            ) || field(method, "name", text) != Some(query)
            {
                continue;
            }
            if method.children(&mut method.walk()).any(|n| {
                n.kind() == "static"
                    || (n.kind() == "accessibility_modifier" && &text[n.byte_range()] == "private")
            }) {
                continue;
            }
            if let Some(arity) = arity
                && let Some(params) = method.child_by_field_name("parameters")
            {
                let mut required = 0;
                let mut count = 0;
                let mut rest = false;
                for param in params
                    .named_children(&mut params.walk())
                    .filter(|n| !n.is_extra())
                {
                    count += 1;
                    rest |= param
                        .child_by_field_name("pattern")
                        .is_some_and(|p| p.kind() == "rest_pattern");
                    if !rest
                        && param.kind() != "optional_parameter"
                        && param.child_by_field_name("value").is_none()
                    {
                        required += 1;
                    }
                }
                if arity < required || (!rest && arity > count) {
                    continue;
                }
            }
            if let Some(name) = method.child_by_field_name("name") {
                class
                    .methods
                    .push((position(name), method.child_by_field_name("body").is_some()));
            }
        }
    }
    class
}

impl Module {
    fn read(
        root: Node<'_>,
        text: &str,
        query: &str,
        arity: Option<usize>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let mut module = Self::default();
        for item in root.named_children(&mut root.walk()) {
            check_cancel(cancel)?;
            if item.kind() == "import_statement" {
                imports(item, text, &mut module.imports, Some(&mut module.locals));
                continue;
            }
            let export = item.kind() == "export_statement";
            let default = export
                && item
                    .children(&mut item.walk())
                    .any(|n| n.kind() == "default");
            if export && item.child_by_field_name("declaration").is_none() {
                let spec =
                    field(item, "source", text).map(|s| s.trim_matches(['"', '\'']).to_owned());
                if let Some(clause) = item
                    .named_children(&mut item.walk())
                    .find(|n| n.kind() == "export_clause")
                {
                    for pair in clause.named_children(&mut clause.walk()) {
                        let Some(name) = field(pair, "name", text) else {
                            continue;
                        };
                        let alias = field(pair, "alias", text).unwrap_or(name);
                        if spec.as_deref().is_some_and(|s| !project_spec(s)) {
                            let label = pair
                                .child_by_field_name("alias")
                                .or_else(|| pair.child_by_field_name("name"))
                                .unwrap_or(pair);
                            module.locals.insert(alias.into(), position(label));
                        }
                        module.exports.insert(
                            alias.into(),
                            Binding {
                                spec: spec.clone(),
                                name: name.into(),
                            },
                        );
                    }
                } else if default && let Some(value) = item.child_by_field_name("value") {
                    // Anonymous default objects/functions have no local name.
                    // Retain their position so an imported service can be followed.
                    let name = if value.kind() == "identifier" {
                        text[value.byte_range()].into()
                    } else {
                        module.locals.insert(String::new(), position(value));
                        String::new()
                    };
                    module
                        .exports
                        .insert("default".into(), Binding { spec: None, name });
                } else if let Some(spec) = spec
                    && item.children(&mut item.walk()).any(|n| n.kind() == "*")
                {
                    module.stars.push(spec);
                }
                continue;
            }
            let decl = item.child_by_field_name("declaration").unwrap_or(item);
            let mut add = |name: Node<'_>| {
                let id = &text[name.byte_range()];
                module.locals.insert(id.into(), position(name));
                if export {
                    let label = if default { "default" } else { id };
                    module.exports.insert(
                        label.into(),
                        Binding {
                            spec: None,
                            name: id.into(),
                        },
                    );
                }
            };
            if matches!(decl.kind(), "lexical_declaration" | "variable_declaration") {
                for v in decl.named_children(&mut decl.walk()) {
                    if let Some(name) = v.child_by_field_name("name") {
                        bindings::pattern(name, |label, _| add(label));
                    }
                }
            } else if let Some(name) = decl.child_by_field_name("name") {
                add(name);
                if matches!(
                    decl.kind(),
                    "interface_declaration" | "class_declaration" | "abstract_class_declaration"
                ) {
                    module.types.insert(
                        text[name.byte_range()].into(),
                        class(decl, text, query, arity),
                    );
                }
            }
        }
        Ok(module)
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: SourceId,
    name: String,
}

struct Graph<'a, 'q> {
    search: &'a mut Search<'q>,
    modules: HashMap<SourceId, Module>,
    arity: Option<usize>,
}

impl Graph<'_, '_> {
    fn load(&mut self, source: &SourceId) -> Result<bool> {
        if self.modules.contains_key(source) {
            return Ok(true);
        }
        let cancel = self.search.q.cancel;
        let query = self.search.name.clone();
        let limit = (self.search.lsp_bytes > 0 && npm::is_dependency(source))
            .then_some(self.search.lsp_bytes.min(crate::syntax::MAX_SOURCE_BYTES));
        let Some(doc) = self.search.load_bounded(source, limit)? else {
            return Ok(false);
        };
        let vue = LanguageId::detect(source.path()) == LanguageId::Vue;
        let tree = if vue {
            crate::vue::script(&doc.text, cancel)?
        } else {
            crate::syntax::parse_source(source.path(), &doc.text, cancel)?
        };
        let mut module = Module::read(tree.root_node(), &doc.text, &query, self.arity, cancel)?;
        if vue {
            // The default export is the component itself, including for a
            // template-only component or <script setup> with no export node.
            let start = doc.text.len() - doc.text.trim_start().len();
            module
                .locals
                .insert(String::new(), Position::at(&doc.text, start).unwrap());
            module.exports.insert(
                "default".into(),
                Binding {
                    spec: None,
                    name: String::new(),
                },
            );
        }
        self.modules.insert(source.clone(), module);
        Ok(true)
    }

    // Local bindings and exports are distinct: an unexported homonym in a
    // barrel must not hide a re-export, and a star never forwards default.
    fn resolve(&mut self, source: &SourceId, name: &str) -> Result<Vec<Key>> {
        let mut queue = VecDeque::from([(
            Key {
                source: source.clone(),
                name: name.into(),
            },
            false,
        )]);
        let mut seen = HashSet::new();
        let mut found = vec![];
        while let Some((key, public)) = queue.pop_front() {
            check_cancel(self.search.q.cancel)?;
            if !seen.insert((key.clone(), public)) {
                continue;
            }
            if seen.len() > 128 {
                self.search.truncated = true;
                break;
            }
            let module = &self.modules[&key.source];
            let links = if public {
                if let Some(explicit) = module.exports.get(&key.name) {
                    vec![explicit.clone()]
                } else if key.name == "default" {
                    vec![]
                } else {
                    module
                        .stars
                        .iter()
                        .map(|s| Binding {
                            spec: Some(s.clone()),
                            name: key.name.clone(),
                        })
                        .collect()
                }
            } else if let Some(import) = module.imports.get(&key.name) {
                vec![import.clone()]
            } else {
                if module.locals.contains_key(&key.name) {
                    found.push(key);
                }
                continue;
            };
            for link in links {
                if let Some(spec) = link.spec {
                    if !public
                        && key.source == *self.search.q.source
                        && self.search.lsp_bytes != 0
                        && self.search.q.intent != Intent::References
                        && let Some(name) = npm::package_name(&spec)
                    {
                        self.search.npm_packages.insert(name.to_owned());
                    }
                    // No package/module loader is run. A declaration request can
                    // stop at the last explicit binding in the project.
                    if !project_spec(&spec)
                        && self.search.q.intent == Intent::Declaration
                        && self.modules[&key.source].locals.contains_key(&key.name)
                        && (!public || self.modules[&key.source].exports.contains_key(&key.name))
                    {
                        found.push(key.clone());
                        continue;
                    }
                    for path in paths(key.source.path(), &spec) {
                        if !module_path(&path) {
                            continue;
                        }
                        let next = key.source.at(key.source.origin().clone(), &path)?;
                        if self.load(&next)? {
                            queue.push_back((
                                Key {
                                    source: next,
                                    name: link.name,
                                },
                                true,
                            ));
                            break;
                        }
                    }
                } else {
                    queue.push_back((
                        Key {
                            source: key.source.clone(),
                            name: link.name,
                        },
                        false,
                    ));
                }
            }
        }
        Ok(found)
    }

    fn lineage(&mut self, key: &Key) -> Result<Vec<Key>> {
        let mut queue = VecDeque::from([key.clone()]);
        let mut seen = HashSet::new();
        let mut result = vec![];
        while let Some(k) = queue.pop_front() {
            if !seen.insert(k.clone()) {
                continue;
            }
            if seen.len() > 64 {
                self.search.truncated = true;
                break;
            }
            let Some(class) = self.modules[&k.source].types.get(&k.name) else {
                continue;
            };
            for base in class.bases.clone() {
                queue.extend(self.resolve(&k.source, &base)?);
            }
            result.push(k);
        }
        Ok(result)
    }

    fn target(&self, source: &SourceId, p: Position) -> Option<Target> {
        self.search.docs[source].target(source.clone(), p, Evidence::Package)
    }

    fn members(&mut self, owner: Key, method: bool) -> Result<Vec<Target>> {
        let mut result = vec![];
        if self.search.q.intent == Intent::Declaration {
            for key in self.lineage(&owner)? {
                let class = &self.modules[&key.source].types[&key.name];
                for &(pos, _) in &class.methods {
                    result.extend(self.target(&key.source, pos));
                }
                if !result.is_empty() {
                    break;
                }
            }
            return Ok(result);
        }
        let (name, kind) = if method {
            (self.search.name.clone(), SymbolKind::Definition)
        } else {
            (owner.name.clone(), SymbolKind::Reference)
        };
        let mut files = self
            .search
            .symbols(&name, kind)?
            .into_iter()
            .map(|s| s.path)
            .collect::<BTreeSet<_>>();
        for source in [&owner.source, self.search.q.source] {
            if let Some(path) = source.git_path() {
                files.insert(path.to_owned());
            }
        }
        for path in files {
            check_cancel(self.search.q.cancel)?;
            if path.to_str().is_some_and(|p| p.ends_with(".d.ts")) {
                continue;
            }
            let id = self.search.q.source.at(Origin::Project, &path)?;
            if !self.load(&id)? {
                continue;
            }
            let names = self.modules[&id]
                .types
                .iter()
                .filter(|(_, class)| {
                    if method {
                        class.methods.iter().any(|(_, body)| *body)
                    } else {
                        class.concrete && !class.bases.is_empty()
                    }
                })
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            for name in names {
                let key = Key {
                    source: id.clone(),
                    name,
                };
                if key != owner && !self.lineage(&key)?.contains(&owner) {
                    continue;
                }
                let module = &self.modules[&id];
                if method {
                    for &(pos, body) in &module.types[&key.name].methods {
                        if body
                            && !(id == *self.search.q.source
                                && pos.offset(self.search.q.text) == Some(self.search.start))
                        {
                            result.extend(self.target(&id, pos));
                        }
                    }
                } else if key != owner {
                    result.extend(self.target(&id, module.locals[&key.name]));
                }
                if result.len() >= LIMIT {
                    self.search.truncated = true;
                    result.truncate(LIMIT);
                    return Ok(result);
                }
            }
        }
        Ok(result)
    }
}

fn declared_type<'a>(n: Node<'_>, text: &'a str) -> Option<&'a str> {
    if let Some(ty) = n.child_by_field_name("type") {
        let raw = text[ty.byte_range()].trim_start_matches(':').trim();
        return raw.split('<').next().map(str::trim);
    }
    let value = n.child_by_field_name("value")?;
    if value.kind() == "new_expression" {
        field(value, "constructor", text)
    } else {
        None
    }
}

fn receiver<'a>(obj: Node<'_>, text: &'a str) -> Option<&'a str> {
    let name = &text[obj.byte_range()];
    let mut node = obj;
    while let Some(parent) = node.parent() {
        if matches!(parent.kind(), "statement_block" | "program") {
            let mut previous = node.prev_named_sibling();
            while let Some(item) = previous {
                previous = item.prev_named_sibling();
                if !matches!(item.kind(), "lexical_declaration" | "variable_declaration") {
                    continue;
                }
                for v in item.named_children(&mut item.walk()) {
                    if field(v, "name", text) == Some(name) {
                        return declared_type(v, text);
                    }
                }
            }
        }
        if let Some(params) = parent.child_by_field_name("parameters") {
            for p in params.named_children(&mut params.walk()) {
                if field(p, "pattern", text)
                    .or_else(|| field(p, "name", text))
                    .unwrap_or(&text[p.byte_range()])
                    == name
                {
                    return declared_type(p, text);
                }
            }
        }
        if name == "this"
            && matches!(
                parent.kind(),
                "class_declaration" | "abstract_class_declaration"
            )
        {
            return field(parent, "name", text);
        }
        node = parent;
    }
    None
}

pub(super) fn refine(search: &mut Search<'_>, root: Node<'_>) -> Result<Option<Vec<Target>>> {
    let implementation = search.q.intent == Intent::Implementations;
    let source = search.q.source;
    let text = search.q.text;
    let Some(leaf) =
        root.named_descendant_for_byte_range(search.start, search.start + search.name.len())
    else {
        return Ok(None);
    };
    let Some(parent) = leaf.parent() else {
        return Ok(None);
    };
    if search.q.intent == Intent::References {
        if let Some(hits) = bindings::references(search, root, leaf)? {
            return Ok(Some(hits));
        }
        if let Some(hits) = members::references(search, root, leaf)? {
            return Ok(Some(hits));
        }
        return vue_references(search, root);
    }
    if !implementation {
        if let Some(hits) = members::resolve(search, root, leaf)? {
            return Ok(Some(hits));
        }
        if bindings::identifier(leaf)
            && let Some(binding) = bindings::local(leaf, text, &search.name)
            && binding.label != leaf
        {
            return Ok(Some(
                search.docs[source]
                    .at_offset(
                        source.clone(),
                        binding.label.start_byte(),
                        Evidence::Document,
                    )
                    .into_iter()
                    .collect(),
            ));
        }
    }
    let invocation = parent.kind() == "member_expression"
        && parent.child_by_field_name("property") == Some(leaf);
    let signature = implementation
        && matches!(
            parent.kind(),
            "method_signature" | "abstract_method_signature" | "method_definition"
        )
        && parent.child_by_field_name("name") == Some(leaf);
    let owner = if invocation {
        parent
            .child_by_field_name("object")
            .and_then(|obj| receiver(obj, text))
    } else if signature {
        parent
            .parent()
            .and_then(|body| body.parent())
            .and_then(|ty| field(ty, "name", text))
    } else {
        None
    };
    if (invocation || signature) && owner.is_none() {
        return Ok(implementation.then(Vec::new));
    }
    let arity = if invocation {
        parent
            .parent()
            .and_then(|call| call.child_by_field_name("arguments"))
    } else if signature {
        parent.child_by_field_name("parameters")
    } else {
        None
    }
    .map(|list| {
        list.named_children(&mut list.walk())
            .filter(|n| !n.is_extra())
            .count()
    });
    let name = owner.unwrap_or(&text[leaf.byte_range()]);
    let local = Module::read(root, text, &search.name, arity, search.q.cancel)?;
    if owner.is_none()
        && !implementation
        && let Some(&pos) = local.locals.get(name)
        && pos.offset(text) != Some(search.start)
    {
        let t = search.docs[source].target(source.clone(), pos, Evidence::Document);
        return Ok(Some(t.into_iter().collect()));
    }
    let imported = local.imports.contains_key(name);
    if owner.is_none() && !imported && (!implementation || !local.types.contains_key(name)) {
        return if implementations::call(search) {
            Ok(Some(implementations::local_functions(search)))
        } else {
            Ok(None)
        };
    }
    let mut graph = Graph {
        search,
        modules: HashMap::from([(source.clone(), local)]),
        arity,
    };
    let mut result = vec![];
    let keys = graph.resolve(source, name)?;
    for key in keys {
        let module = &graph.modules[&key.source];
        if owner.is_some() || (implementation && module.types.contains_key(&key.name)) {
            result.extend(graph.members(key, owner.is_some())?);
        } else {
            result.extend(graph.target(&key.source, module.locals[&key.name]));
        }
    }
    if owner.is_none() && implementation && implementations::call(graph.search) {
        implementations::retain_bodies(graph.search, &mut result);
    }
    Ok(Some(result))
}

pub(super) fn module_path(path: &Path) -> bool {
    let id = LanguageId::detect(path);
    id == LanguageId::Vue || id.compatible(LanguageId::JavaScript)
}

// If TS cannot infer a member of an object returned by an imported factory,
// we can still ask it to resolve the factory itself in the same document.
pub(super) fn factory_offset(
    root: Node<'_>,
    text: &str,
    start: usize,
    end: usize,
) -> Option<usize> {
    let leaf = root.named_descendant_for_byte_range(start, end)?;
    let mut node = members::property(leaf)?;
    for _ in 0..12 {
        node = match node.kind() {
            "identifier" => {
                let local = bindings::local(node, text, &text[node.byte_range()])?;
                if local.owner.kind() != "variable_declarator" || local.key.is_some() {
                    return None;
                }
                local.owner.child_by_field_name("value")?
            }
            "parenthesized_expression"
            | "await_expression"
            | "non_null_expression"
            | "as_expression" => node.named_child(0)?,
            "call_expression" => {
                let callee = node.child_by_field_name("function")?;
                let (binding, label) = crate::vue::access(callee).unwrap_or((callee, callee));
                let name = &text[binding.byte_range()];
                if binding.kind() != "identifier" || bindings::local(binding, text, name).is_some()
                {
                    return None;
                }
                let mut bindings = HashMap::new();
                for stmt in root
                    .named_children(&mut root.walk())
                    .filter(|s| s.kind() == "import_statement")
                {
                    imports(stmt, text, &mut bindings, None);
                }
                npm::package_name(bindings.get(name)?.spec.as_deref()?)?;
                return Some(label.start_byte());
            }
            _ => return None,
        };
    }
    None
}

/// An SFC only enters the ECMAScript module graph at an explicit import.
pub(super) fn imported(search: &mut Search<'_>, root: Node<'_>, name: &str) -> Result<Vec<Target>> {
    Ok(imported_from(search, search.q.source, root, name, None)?.1)
}

// A namespace import consumes the first member of the path as the
// requested export. Ordinary imports still need that member on the value.
pub(super) fn imported_from(
    search: &mut Search<'_>,
    source: &SourceId,
    root: Node<'_>,
    name: &str,
    member: Option<&str>,
) -> Result<(bool, Vec<Target>)> {
    let mut local = Module::read(root, &search.docs[source].text, name, None, search.q.cancel)?;
    let Some(binding) = local.imports.get_mut(name) else {
        return Ok((false, vec![]));
    };
    let namespace = binding.name == "*";
    if namespace {
        let Some(export) = member else {
            return Ok((true, vec![]));
        };
        binding.name = export.to_owned();
    }
    let mut graph = Graph {
        search,
        modules: HashMap::from([(source.clone(), local)]),
        arity: None,
    };
    Ok((
        namespace,
        graph
            .resolve(source, name)?
            .into_iter()
            .filter_map(|key| {
                graph.target(&key.source, graph.modules[&key.source].locals[&key.name])
            })
            .collect(),
    ))
}

// Only a direct, named export opens the additional Vue reference search.
// Other JS/TS requests keep their existing language-family fallback.
fn vue_references(search: &mut Search<'_>, root: Node<'_>) -> Result<Option<Vec<Target>>> {
    let source = search.q.source;
    let text = search.q.text;
    let cancel = search.q.cancel;
    let name = search.name.clone();
    if source.git_path().is_none()
        || !(text.contains("export")
            || text.contains("prototype")
            || text.contains("globalProperties"))
    {
        return Ok(None);
    }
    if let Some(hits) = vue::instance::references(search, root)? {
        return Ok(Some(hits));
    }
    let module = Module::read(root, text, &name, None, cancel)?;
    if module.locals.get(&name).and_then(|p| p.offset(text)) != Some(search.start)
        || !module
            .exports
            .get(&name)
            .is_some_and(|b| b.spec.is_none() && b.name == name)
    {
        return Ok(None);
    }
    let candidates: BTreeSet<_> = search
        .symbols_for(LanguageId::Vue, &name, SymbolKind::Reference)?
        .into_iter()
        .map(|s| s.path)
        .collect();
    if candidates.is_empty() {
        return Ok(None);
    }
    let local = search.local;
    let mut targets = search.generic(local)?;
    let index = search.index;
    for path in candidates {
        check_cancel(cancel)?;
        let id = source.at(Origin::Project, &path)?;
        if search.load(&id)?.is_none() {
            continue;
        }
        let doc = &search.docs[&id];
        if let Some(index) = index
            && !index.matches_digest(&path, doc.revision.bytes())?
        {
            search.truncated = true;
            continue;
        }
        let component = crate::vue::Component::parse(&doc.text, cancel)?;
        let module = Module::read(component.script.root_node(), &doc.text, &name, None, cancel)?;
        for (alias, binding) in module.imports {
            let Some(spec) = binding.spec.filter(|_| binding.name == name) else {
                continue;
            };
            let resolved = paths(&path, &spec)
                .into_iter()
                .filter(|p| module_path(p))
                .find(|p| crate::files::open_regular(source.root(), p).is_ok());
            if resolved.as_deref() != Some(source.path()) {
                continue;
            }
            for at in component.references(crate::vue::Link::Import(&alias)) {
                if targets.len() >= LIMIT {
                    search.truncated = true;
                    return Ok(Some(targets));
                }
                targets.extend(doc.at_offset(id.clone(), at, Evidence::Package));
            }
        }
    }
    Ok(Some(targets))
}

// Only a default binding resolving to this exact component can identify its
// parent. Directory indexes and extension priority match forward navigation.
pub(super) fn component_aliases(
    root: Node<'_>,
    text: &str,
    parent: &SourceId,
    child: &SourceId,
) -> HashSet<String> {
    let mut bindings = HashMap::new();
    for import in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "import_statement")
    {
        imports(import, text, &mut bindings, None);
    }
    bindings
        .into_iter()
        .filter_map(|(local, binding)| {
            let spec = binding.spec?;
            if binding.name != "default" {
                return None;
            }
            let resolved = paths(parent.path(), &spec)
                .into_iter()
                .find(|p| module_path(p) && crate::files::open_regular(parent.root(), p).is_ok())?;
            (resolved == child.path()).then_some(local)
        })
        .collect()
}

// Refine only the queried token. Lexical declarations do not become
// workspace symbols merely because they participate in local navigation.
pub(super) fn symbol(
    root: Node<'_>,
    text: &str,
    start: usize,
    end: usize,
    lang: LanguageId,
    cancel: &AtomicBool,
) -> Result<Option<SymbolKind>> {
    let Some(leaf) = root.named_descendant_for_byte_range(start, end) else {
        return Ok(None);
    };
    if members::offset(leaf) != start || leaf.end_byte() != end {
        return Ok(None);
    }
    if bindings::external_label(leaf, text)
        || members::declaration(leaf, text, cancel)?
        || lang != LanguageId::Vue
            && bindings::identifier(leaf)
            && bindings::local(leaf, text, &text[start..end])
                .is_some_and(|v| v.label == leaf && bindings::is_local(v.owner))
    {
        return Ok(Some(SymbolKind::Definition));
    }
    if members::property(leaf).is_some()
        || lang != LanguageId::Vue
            && matches!(
                leaf.kind(),
                "shorthand_property_identifier_pattern" | "shorthand_property_identifier"
            )
    {
        return Ok(Some(SymbolKind::Reference));
    }
    Ok(None)
}

pub(super) fn component_member(
    search: &mut Search<'_>,
    root: Node<'_>,
    missing: bool,
) -> Result<Option<Vec<Target>>> {
    let Some(leaf) =
        root.named_descendant_for_byte_range(search.start, search.start + search.name.len())
    else {
        return Ok(None);
    };
    if !missing && !members::in_class(leaf) {
        if search.q.intent == Intent::Declaration
            && matches!(search.name.as_str(), "dispatch" | "commit")
            && let Some(object) = members::property(leaf)
            && object.kind() == "identifier"
        {
            let hits = vue::store::explicit(search, root, leaf, object)?;
            if !hits.is_empty() {
                return Ok(Some(hits));
            }
        }
        return Ok(None);
    }
    match search.q.intent {
        Intent::Declaration => members::resolve(search, root, leaf),
        Intent::References => members::references(search, root, leaf),
        _ => Ok(None),
    }
}
