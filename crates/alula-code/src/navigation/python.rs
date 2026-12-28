//! Offline Python navigation. Source identities, rather than class spelling,
//! distinguish independently deployed packages in a shared repository.
use super::*;
use std::collections::{BTreeSet, HashSet, VecDeque};
use tree_sitter::Node;

fn field<'a>(n: Node<'_>, key: &str, text: &'a str) -> Option<&'a str> {
    Some(&text[n.child_by_field_name(key)?.byte_range()])
}

fn definition(node: Node<'_>) -> Node<'_> {
    node.child_by_field_name("definition").unwrap_or(node)
}

fn position(n: Node<'_>) -> Position {
    let p = n.start_position();
    Position {
        row: p.row,
        byte: p.column,
    }
}

// Restrict inference to the nearest lexical binding. An untyped parameter
// shadows any module annotation with the same name.
fn receiver<'a>(obj: Node<'_>, text: &'a str) -> Option<&'a str> {
    if obj.kind() != "identifier" {
        return None;
    }
    let name = &text[obj.byte_range()];
    let mut node = obj;
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "block" | "module" => {
                let mut previous = node.prev_named_sibling();
                while let Some(statement) = previous {
                    previous = statement.prev_named_sibling();
                    if statement.kind() == "expression_statement"
                        && let Some(assign) = statement.named_child(0)
                        && assign.kind() == "assignment"
                        && field(assign, "left", text) == Some(name)
                    {
                        return field(assign, "type", text).or_else(|| {
                            let value = assign.child_by_field_name("right")?;
                            field(value, "function", text)
                        });
                    }
                }
            }
            "function_definition" if !matches!(name, "self" | "cls") => {
                let params = parent.child_by_field_name("parameters")?;
                for param in params.named_children(&mut params.walk()) {
                    let id = param
                        .child_by_field_name("name")
                        .or_else(|| param.named_child(0))
                        .unwrap_or(param);
                    if &text[id.byte_range()] == name {
                        return field(param, "type", text);
                    }
                }
            }
            "class_definition" if matches!(name, "self" | "cls") => {
                return field(parent, "name", text);
            }
            _ => {}
        }
        node = parent;
    }
    Some(name)
}

#[derive(Default)]
struct Module {
    // name -> (module path, original spelling). A plain module import
    // leaves the second part empty and is used for qualified annotations.
    imports: HashMap<String, (String, String)>,
    classes: HashMap<String, Class>,
}

struct Class {
    pos: Position,
    bases: Vec<String>,
    methods: HashMap<String, (Position, bool)>,
}

fn read_module(root: Node<'_>, text: &str, cancel: &AtomicBool) -> Result<Module> {
    let mut module = Module::default();
    for item in root.named_children(&mut root.walk()) {
        check_cancel(cancel)?;
        let item = definition(item);
        match item.kind() {
            "import_from_statement" | "import_statement" => {
                let from = field(item, "module_name", text);
                for n in item.children_by_field_name("name", &mut item.walk()) {
                    let original = field(n, "name", text).unwrap_or(&text[n.byte_range()]);
                    let alias = field(n, "alias", text).unwrap_or(original);
                    let (path, name) = from.map_or((original, ""), |p| (p, original));
                    module
                        .imports
                        .insert(alias.into(), (path.into(), name.into()));
                }
            }
            "class_definition" => {
                let Some(name) = item.child_by_field_name("name") else {
                    continue;
                };
                let Some(body) = item.child_by_field_name("body") else {
                    continue;
                };
                let mut class = Class {
                    pos: position(name),
                    bases: vec![],
                    methods: HashMap::new(),
                };
                if let Some(bases) = item.child_by_field_name("superclasses") {
                    for base in bases.named_children(&mut bases.walk()) {
                        if matches!(base.kind(), "identifier" | "attribute" | "subscript") {
                            class.bases.push(text[base.byte_range()].to_owned());
                        }
                    }
                }
                for node in body.named_children(&mut body.walk()) {
                    check_cancel(cancel)?;
                    let f = definition(node);
                    if f.kind() != "function_definition" {
                        continue;
                    }
                    let Some(id) = f.child_by_field_name("name") else {
                        continue;
                    };
                    let abstract_method = node.named_children(&mut node.walk()).any(|decorator| {
                        decorator.kind() == "decorator"
                            && text[decorator.byte_range()]
                                .trim()
                                .ends_with("abstractmethod")
                    });
                    let concrete = !abstract_method
                        && field(f, "body", text).is_some_and(|body| {
                            body.trim() != "..."
                                && !body.trim_start().starts_with("raise NotImplementedError")
                        });
                    class
                        .methods
                        .insert(text[id.byte_range()].to_owned(), (position(id), concrete));
                }
                module
                    .classes
                    .insert(text[name.byte_range()].to_owned(), class);
            }
            _ => {}
        }
    }
    Ok(module)
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: SourceId,
    name: String,
}

struct Graph<'a, 'q> {
    search: &'a mut Search<'q>,
    modules: HashMap<SourceId, Module>,
    missing: HashSet<SourceId>,
}

impl Graph<'_, '_> {
    fn load(&mut self, id: &SourceId) -> Result<bool> {
        if self.modules.contains_key(id) {
            return Ok(true);
        }
        let cancel = self.search.q.cancel;
        if self.missing.contains(id) {
            return Ok(false);
        }
        let Some(doc) = self.search.load(id)? else {
            self.missing.insert(id.clone());
            return Ok(false);
        };
        let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
        let module = read_module(tree.root_node(), &doc.text, cancel)?;
        self.modules.insert(id.clone(), module);
        Ok(true)
    }

    fn resolve_type(&mut self, source: &SourceId, annotation: &str) -> Result<Option<Key>> {
        let raw = annotation.trim().trim_matches(['"', '\'']);
        let raw = if let Some((a, b)) = raw.split_once('|') {
            match (a.trim(), b.trim()) {
                (ty, "None") | ("None", ty) => ty,
                _ => return Ok(None),
            }
        } else {
            raw
        };
        let raw = raw
            .strip_prefix("Optional[")
            .or_else(|| raw.strip_prefix("typing.Optional["))
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(raw);
        let raw = raw.split('[').next().unwrap_or(raw).trim();
        let (module, name) = match raw.rsplit_once('.') {
            Some((prefix, name)) => {
                let Some((path, exported)) = self.modules[source].imports.get(prefix) else {
                    return Ok(None);
                };
                let module = if exported.is_empty() {
                    path.clone()
                } else if path.ends_with('.') {
                    format!("{path}{exported}")
                } else {
                    format!("{path}.{exported}")
                };
                (Some(module), name.to_owned())
            }
            None if self.modules[source].classes.contains_key(raw) => (None, raw.to_owned()),
            None => {
                let Some((path, exported)) = self.modules[source].imports.get(raw) else {
                    return Ok(None);
                };
                (Some(path.clone()), exported.clone())
            }
        };
        let Some(module) = module else {
            return Ok(Some(Key {
                source: source.clone(),
                name,
            }));
        };
        let Ok(files) = imports::python_files(source.path(), &module) else {
            return Ok(None);
        };
        for path in files {
            let id = source.at(source.origin().clone(), &path)?;
            if self.load(&id)? {
                return Ok(self.modules[&id]
                    .classes
                    .contains_key(&name)
                    .then_some(Key { source: id, name }));
            }
        }
        Ok(None)
    }

    fn class(&self, key: &Key) -> &Class {
        &self.modules[&key.source].classes[&key.name]
    }

    // Walk explicit bases only. Cyclic/incomplete code must not loop or
    // accidentally match an unrelated class in a different module.
    fn lineage(&mut self, start: &Key) -> Result<Vec<Key>> {
        let mut result = vec![];
        let mut queue = VecDeque::from([start.clone()]);
        let mut seen = HashSet::new();
        while let Some(key) = queue.pop_front() {
            if !seen.insert(key.clone()) {
                continue;
            }
            if seen.len() > 64 {
                self.search.truncated = true;
                break;
            }
            for parent in self.class(&key).bases.clone() {
                if let Some(base) = self.resolve_type(&key.source, &parent)? {
                    queue.push_back(base);
                }
            }
            result.push(key);
        }
        Ok(result)
    }

    // An inherited abstract method must have a concrete override. A subclass
    // with no decorators of its own can still be abstract.
    fn concrete_class(&self, lineage: &[Key]) -> bool {
        let mut seen = HashSet::new();
        for key in lineage {
            for (name, (_, concrete)) in &self.class(key).methods {
                if seen.insert(name) && !concrete {
                    return false;
                }
            }
        }
        true
    }

    fn targets(&mut self, owner: Key, method: bool) -> Result<Vec<Target>> {
        let mut result = vec![];
        // An annotated class can inherit a concrete body without overriding
        // it. Use only its nearest declaration and still consider descendants.
        let declaration = self.search.q.intent == Intent::Declaration;
        let direct = self.class(&owner).methods.contains_key(&self.search.name);
        if method && (declaration || !direct) {
            let chain = if direct {
                vec![owner.clone()]
            } else {
                self.lineage(&owner)?
            };
            for key in chain {
                let Some(&(pos, concrete)) = self.class(&key).methods.get(&self.search.name) else {
                    continue;
                };
                if (declaration
                    || (concrete && key.source.path().extension().is_none_or(|s| s != "pyi")))
                    && let Some(target) = self.search.docs[&key.source].target(
                        key.source.clone(),
                        pos,
                        Evidence::Package,
                    )
                {
                    result.push(target);
                }
                break;
            }
            if declaration {
                return Ok(result);
            }
        }
        let mut sources = vec![owner.source.clone()];
        if owner.source != *self.search.q.source {
            sources.push(self.search.q.source.clone());
        }
        let (name, kind) = if method {
            (self.search.name.clone(), SymbolKind::Definition)
        } else {
            (owner.name.clone(), SymbolKind::Reference)
        };
        let files = self
            .search
            .symbols(&name, kind)?
            .into_iter()
            .map(|s| s.path)
            .collect::<BTreeSet<_>>();
        for file in files {
            let id = self.search.q.source.at(Origin::Project, &file)?;
            if !sources.contains(&id) && self.load(&id)? {
                sources.push(id);
            }
        }
        for source in sources {
            if source.path().extension().is_some_and(|s| s == "pyi") {
                continue;
            }
            let candidates = self.modules[&source]
                .classes
                .iter()
                .filter_map(|(name, class)| {
                    let pos = if method {
                        class
                            .methods
                            .get(&self.search.name)
                            .filter(|(_, concrete)| *concrete)?
                            .0
                    } else if !class.bases.is_empty() {
                        class.pos
                    } else {
                        return None;
                    };
                    Some((
                        Key {
                            source: source.clone(),
                            name: name.clone(),
                        },
                        pos,
                    ))
                })
                .collect::<Vec<_>>();
            for (key, pos) in candidates {
                check_cancel(self.search.q.cancel)?;
                if key == owner {
                    if !method
                        || (source == *self.search.q.source
                            && pos.offset(self.search.q.text) == Some(self.search.start))
                    {
                        continue;
                    }
                } else {
                    let lineage = self.lineage(&key)?;
                    if !lineage.contains(&owner) || (!method && !self.concrete_class(&lineage)) {
                        continue;
                    }
                }
                if let Some(t) =
                    self.search.docs[&source].target(source.clone(), pos, Evidence::Package)
                {
                    result.push(t);
                    if result.len() == LIMIT {
                        self.search.truncated = true;
                        return Ok(result);
                    }
                }
            }
        }
        Ok(result)
    }
}

pub(super) fn refine(search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
    let implementation = search.q.intent == Intent::Implementations;
    if !implementation
        && (search.q.intent != Intent::Declaration
            || !search.q.text[..search.start].trim_end().ends_with('.'))
    {
        return Ok(None);
    }
    let source = search.q.source;
    let text = search.q.text;
    let tree = crate::syntax::parse_source(source.path(), text, search.q.cancel)?;
    let root = tree.root_node();
    let Some(name) =
        root.named_descendant_for_byte_range(search.start, search.start + search.name.len())
    else {
        return Ok(None);
    };
    let Some(parent) = name.parent() else {
        return Ok(None);
    };
    let (annotation, method) = match parent.kind() {
        "attribute" if parent.child_by_field_name("attribute") == Some(name) => (
            parent
                .child_by_field_name("object")
                .and_then(|obj| receiver(obj, text)),
            true,
        ),
        "function_definition" if parent.child_by_field_name("name") == Some(name) => {
            let mut owner = parent.parent();
            while let Some(node) = owner {
                if node.kind() == "class_definition" {
                    break;
                }
                if node.kind() == "function_definition" {
                    return Ok(None);
                }
                owner = node.parent();
            }
            (owner.and_then(|class| field(class, "name", text)), true)
        }
        _ => (Some(&text[name.byte_range()]), false),
    };
    let Some(annotation) = annotation else {
        return Ok(None);
    };
    let local = read_module(root, text, search.q.cancel)?;
    let mut graph = Graph {
        search,
        missing: HashSet::new(),
        modules: HashMap::from([(source.clone(), local)]),
    };
    let Some(owner) = graph.resolve_type(source, annotation)? else {
        return Ok(None);
    };
    Ok(Some(graph.targets(owner, method)?))
}
