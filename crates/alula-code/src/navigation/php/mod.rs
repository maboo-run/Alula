//! Resolve PHP methods from the receiver before considering same-name candidates.
//! Index keys select files only. Every edge and position comes from verified source.
mod composer;
mod locals;
mod syntax;
use super::*;
pub(super) use locals::local_variable;
use std::{
    collections::{HashSet, VecDeque},
    rc::Rc,
};
pub(crate) use syntax::keys;
use syntax::*;
use tree_sitter::Node;

fn short(name: &str) -> &str {
    name.rsplit('\\').next().unwrap()
}
fn position(n: Node<'_>) -> Position {
    let p = n.start_position();
    Position {
        row: p.row,
        byte: p.column,
    }
}
struct Method {
    at: Position,
    body: bool,
    signature: Signature,
    returns: Option<String>,
}
struct Class {
    source: SourceId,
    at: Position,
    name: String,
    concrete: bool,
    bases: Vec<String>,
    methods: HashMap<String, Method>,
    fields: HashMap<String, String>,
}
impl Class {
    fn parse(scope: &Scope, n: Node<'_>, text: &str, source: &SourceId) -> Option<Self> {
        let owner = scope.local(&name(n, text)?);
        let mut methods = HashMap::new();
        let mut fields = HashMap::new();
        for item in children(n.child_by_field_name("body")?) {
            if item.kind() == "method_declaration"
                && let Some(id) = item.child_by_field_name("name")
            {
                methods.insert(
                    raw(id, text).to_ascii_lowercase(),
                    Method {
                        at: position(id),
                        body: item.child_by_field_name("body").is_some(),
                        signature: Signature::parse(item, text),
                        returns: returns(scope, item, text, &owner),
                    },
                );
            }
            let members = match item.kind() {
                "property_declaration" => item,
                "method_declaration" if name(item, text).as_deref() == Some("__construct") => {
                    let Some(params) = item.child_by_field_name("parameters") else {
                        continue;
                    };
                    params
                }
                _ => continue,
            };
            for field in children(members).filter(|c| {
                matches!(
                    c.kind(),
                    "property_element" | "property_promotion_parameter"
                )
            }) {
                if let Some(id) = field.child_by_field_name("name")
                    && let Some(ty) = field
                        .child_by_field_name("type")
                        .or_else(|| members.child_by_field_name("type"))
                        .map(|ty| raw(ty, text))
                        .or_else(|| {
                            members
                                .prev_named_sibling()
                                .and_then(|doc| annotation(doc, text, "@var ", None))
                        })
                    && let Some(ty) = typed(scope, ty, &owner)
                {
                    fields.insert(raw(id, text).trim_start_matches('$').into(), ty);
                }
            }
        }
        Some(Self {
            source: source.clone(),
            at: position(n.child_by_field_name("name")?),
            name: owner,
            concrete: matches!(n.kind(), "class_declaration" | "enum_declaration")
                && !children(n).any(|c| c.kind() == "abstract_modifier"),
            bases: bases(scope, n, text),
            methods,
            fields,
        })
    }
}

// Keep the scan budget independent of the number of hops. Only parse a
// file when it could contain a requested name, then release the source text.
enum ColdFile {
    Pending(String),
    Parsed(HashSet<String>),
}

fn might_contain(text: &str, name: &str, type_lookup: bool) -> bool {
    let lower = text.to_ascii_lowercase();
    if !type_lookup {
        return lower.contains(name);
    }
    // Short names can occur inside thousands of unrelated words. Keep
    // possible declarations, including those separated by a comment or
    // newline. Only the syntax tree can verify the fully qualified type.
    lower.match_indices(name).any(|(at, _)| {
        if lower[at + name.len()..].starts_with(is_identifier) {
            return false;
        }
        let prefix = lower[..at].trim_end_matches([' ', '\t', '\x0b', '\x0c']);
        ["class", "interface", "trait", "enum", "*/", "\r", "\n"]
            .iter()
            .any(|marker| prefix.ends_with(marker))
    })
}

#[test]
fn cold_filter_distinguishes_declarations_from_substrings_and_uses() {
    for source in [
        "class Form {}",
        "class OrmAdapter {}",
        "use Data\\Orm; class Record extends Orm {}",
    ] {
        assert!(!might_contain(source, "orm", true), "{source}");
    }
    for source in [
        "final class Orm {}",
        "interface ORM {}",
        "trait /* doc */ Orm {}",
        "abstract class // note\n  Orm {}",
        "enum Orm: string {}",
    ] {
        assert!(might_contain(source, "orm", true), "{source}");
    }
    assert!(might_contain("use Data\\Orm as ParentModel;", "orm", false));
}

struct Resolver<'a, 'q> {
    search: &'a mut Search<'q>,
    classes: HashMap<SourceId, Vec<Rc<Class>>>,
    paths: HashMap<String, Vec<SourceId>>,
    cold: HashMap<PathBuf, ColdFile>,
    composer: Option<composer::Autoload>,
    remaining: usize,
}
impl Resolver<'_, '_> {
    fn files(&mut self, key: &str) -> Result<Vec<SourceId>> {
        check_cancel(self.search.q.cancel)?;
        if let Some(hits) = self.paths.get(key) {
            return Ok(hits.clone());
        }
        let s = &mut self.search;
        let current = s.q.source;
        let mut paths = vec![];
        if let Some(index) = s.index {
            paths = index.php_paths(key, MAX_FILES + 1)?;
        } else {
            // Pre-filter by the short spelling. A qualified import or alias still
            // contains the imported name in the file defining the relationship.
            let needle = short(key.split_once(':').unwrap().1);
            for &path in s.cold_files(LanguageId::Php)?.iter() {
                check_cancel(s.q.cancel)?;
                if !self.cold.contains_key(path) {
                    if self.remaining == 0 {
                        s.truncated = true;
                        continue;
                    }
                    let id = current.at(Origin::Project, path)?;
                    let Ok(text) = id.read(self.remaining.min(s.scan_bytes)) else {
                        s.truncated = true;
                        continue;
                    };
                    self.remaining -= text.len();
                    self.cold.insert(path.clone(), ColdFile::Pending(text));
                }
                let file = self.cold.get_mut(path).unwrap();
                if let ColdFile::Pending(text) = file {
                    if !might_contain(text, needle, key.starts_with("type:")) {
                        continue;
                    }
                    let tree = crate::syntax::parse_source(path, text, s.q.cancel)?;
                    *file = ColdFile::Parsed(keys(tree.root_node(), text, s.q.cancel)?);
                }
                if matches!(file, ColdFile::Parsed(keys) if keys.contains(key)) {
                    paths.push(path.clone())
                }
            }
        }
        let mut sources = vec![current.clone()];
        let index = s.index;
        for path in paths {
            // A committed Composer package is still a dependency.
            let id = match composer_target(current, &path) {
                Some(source) => source,
                None => current.at(Origin::Project, &path)?,
            };
            if id == *current {
                continue;
            }
            let Some(doc) = s.load(&id)? else {
                s.truncated = true;
                continue;
            };
            if let Some(index) = index
                && !index.matches_digest(&path, doc.revision.bytes())?
            {
                s.truncated = true;
                continue;
            }
            sources.push(id);
        }
        self.paths.insert(key.into(), sources.clone());
        Ok(sources)
    }
    fn classes(&mut self, key: &str) -> Result<Vec<Rc<Class>>> {
        let sources = self.files(key)?;
        let mut out = vec![];
        for id in sources {
            self.collect_classes(id, &mut out)?;
        }
        // Git normally excludes vendor/. Only look there for an unresolved
        // fully qualified type, never for a bare method spelling.
        if let Some(owner) = key.strip_prefix("type:")
            && !out.iter().any(|c| c.name == owner)
        {
            if self.composer.is_none() {
                self.composer = Some(composer::Autoload::read(self.search)?);
            }
            let mapped = self
                .composer
                .as_ref()
                .unwrap()
                .sources(self.search, owner)?;
            for id in mapped {
                if self.search.load(&id)?.is_some() {
                    self.collect_classes(id, &mut out)?;
                }
            }
        }
        Ok(out)
    }

    fn collect_classes(&mut self, source: SourceId, out: &mut Vec<Rc<Class>>) -> Result<()> {
        if !self.classes.contains_key(&source) {
            let text = &self.search.docs[&source].text;
            let tree = crate::syntax::parse_source(source.path(), text, self.search.q.cancel)?;
            let mut classes = vec![];
            items(tree.root_node(), text, |scope, n| {
                if is_type(n)
                    && let Some(c) = Class::parse(scope, n, text, &source)
                {
                    classes.push(Rc::new(c))
                }
            });
            self.classes.insert(source.clone(), classes);
        }
        out.extend(self.classes[&source].iter().cloned());
        Ok(())
    }
    fn lineage(&mut self, owner: &str, down: bool) -> Result<Vec<Rc<Class>>> {
        let mut queue = VecDeque::from([owner.to_owned()]);
        let mut seen = HashSet::new();
        let mut out = vec![];
        while let Some(name) = queue.pop_front() {
            if !seen.insert(name.clone()) {
                continue;
            }
            if seen.len() > MAX_FILES {
                self.search.truncated = true;
                break;
            }
            let key = if down {
                format!("base:{name}")
            } else {
                format!("type:{name}")
            };
            for class in self.classes(&key)? {
                if down && class.bases.contains(&name) {
                    queue.push_back(class.name.clone());
                    out.push(class);
                } else if !down && class.name == name {
                    queue.extend(class.bases.iter().cloned());
                    out.push(class);
                }
            }
        }
        Ok(out)
    }
    fn owner(&mut self, r: Receiver) -> Result<Option<String>> {
        let mut owner = r.owner;
        for step in r.steps {
            let classes = self.lineage(&owner, false)?;
            let next = match step {
                Step::Field(field) => classes.iter().find_map(|c| c.fields.get(&field)).cloned(),
                Step::Method(m) => {
                    let method = classes.iter().find_map(|c| c.methods.get(&m));
                    match method {
                        Some(method) => method.returns.clone(),
                        // Untyped legacy factories may live in a framework base
                        // outside the workspace. Never override a declared type.
                        None if singleton(&m) => Some(owner.clone()),
                        None => None,
                    }
                }
            };
            let Some(next) = next else { return Ok(None) };
            if next != "static" {
                owner = next
            }
        }
        Ok(Some(owner))
    }
    fn target(&self, c: &Class, method: Option<&Method>, evidence: Evidence) -> Option<Target> {
        let at = method.map_or(c.at, |m| m.at);
        let mut t = self.search.docs[&c.source].target(c.source.clone(), at, evidence)?;
        if method.is_some_and(|m| !m.body) {
            t.role = Role::Interface;
        }
        Some(t)
    }
    fn methods(&mut self, owner: Option<String>, name: &str) -> Result<Vec<Target>> {
        let implementation = self.search.q.intent == Intent::Implementations;
        let mut out = vec![];
        let Some(owner) = owner else {
            for c in self.classes(&format!("method:{name}"))? {
                if let Some(method) = c.methods.get(name)
                    && (!implementation || method.body)
                    && let Some(t) = self.target(&c, Some(method), Evidence::Spelling)
                {
                    out.push(t)
                }
            }
            return Ok(out);
        };
        let chain = self.lineage(&owner, false)?;
        let Some((decl, method)) = chain
            .iter()
            .find_map(|c| c.methods.get(name).map(|m| (c, m)))
        else {
            return Ok(out);
        };
        if !implementation || method.body {
            // Multiple modules can define the very same qualified class.
            // Keep all candidates at the winning owner, excluding overridden ancestors.
            for c in chain.iter().filter(|c| c.name == decl.name) {
                if let Some(m) = c.methods.get(name)
                    && (!implementation || m.body)
                {
                    out.extend(self.target(c, Some(m), Evidence::Package));
                }
            }
            return Ok(out);
        }
        for c in self
            .lineage(&owner, true)?
            .into_iter()
            .filter(|c| c.concrete)
        {
            for base in self.lineage(&c.name, false)? {
                if let Some(m) = base.methods.get(name)
                    && m.body
                {
                    if m.signature.accepts(&method.signature) {
                        out.extend(self.target(&base, Some(m), Evidence::Package));
                    }
                    break;
                }
            }
        }
        Ok(out)
    }
    fn references(&mut self, owner: Option<String>, name: &str) -> Result<Vec<Target>> {
        let mut out = vec![];
        for id in self.files(&format!("call:{name}"))? {
            let text = &self.search.docs[&id].text;
            let tree = crate::syntax::parse_source(id.path(), text, self.search.q.cancel)?;
            let mut calls = vec![];
            let mut status = Ok(());
            items(tree.root_node(), text, |scope, item| {
                if status.is_err() {
                    return;
                }
                status = walk(item, self.search.q.cancel, |n| {
                    if is_call(n)
                        && let Some(token) = n.child_by_field_name("name")
                        && raw(token, text).eq_ignore_ascii_case(name)
                    {
                        let r = object(n).and_then(|o| receiver(scope, o, text, 0));
                        calls.push((position(token), r));
                    }
                })
            });
            status?;
            for (at, recv) in calls {
                let actual = match recv {
                    Some(r) => self.owner(r)?,
                    None => None,
                };
                let mut evidence = Evidence::Spelling;
                if let (Some(want), Some(got)) = (&owner, actual) {
                    if want != &got && !self.lineage(&got, false)?.iter().any(|c| &c.name == want) {
                        continue;
                    }
                    evidence = Evidence::Package;
                }
                out.extend(self.search.docs[&id].target(id.clone(), at, evidence));
            }
        }
        Ok(out)
    }
}
enum Subject {
    Method(Option<Receiver>),
    Type(String),
    Function(String),
}
fn subject(
    scope: &Scope,
    item: Node<'_>,
    leaf: Node<'_>,
    text: &str,
    intent: Intent,
) -> Option<Subject> {
    let parent = leaf.parent()?;
    if is_call(parent) && parent.child_by_field_name("name") == Some(leaf) {
        return Some(Subject::Method(
            object(parent).and_then(|o| receiver(scope, o, text, 0)),
        ));
    }
    if parent.kind() == "method_declaration" && parent.child_by_field_name("name") == Some(leaf) {
        return Some(Subject::Method(Some(Receiver {
            owner: scope.local(&name(item, text)?),
            steps: vec![],
        })));
    }
    if intent == Intent::References {
        return None;
    }
    if intent == Intent::Implementations
        && parent.kind() == "function_call_expression"
        && parent.child_by_field_name("function") == Some(leaf)
    {
        return Some(Subject::Function(scope.local(raw(leaf, text))));
    }
    if is_type(parent) && parent.child_by_field_name("name") == Some(leaf) {
        return Some(Subject::Type(scope.local(raw(leaf, text))));
    }
    let id = if parent.kind() == "qualified_name" {
        parent
    } else {
        leaf
    };
    if id.parent().is_some_and(|p| {
        matches!(
            p.kind(),
            "named_type"
                | "class_interface_clause"
                | "base_clause"
                | "object_creation_expression"
                | "scoped_call_expression"
        )
    }) {
        return Some(Subject::Type(scope.resolve(raw(id, text))));
    }
    None
}
pub(super) fn refine(search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
    let q = &search.q;
    let tree = crate::syntax::parse_source(q.source.path(), q.text, q.cancel)?;
    let root = tree.root_node();
    let Some(leaf) =
        root.named_descendant_for_byte_range(search.start, search.start + search.name.len())
    else {
        return Ok(None);
    };
    let mut selected = None;
    items(root, q.text, |scope, item| {
        if item.byte_range().contains(&search.start) {
            selected = subject(scope, item, leaf, q.text, q.intent)
        }
    });
    let Some(selected) = selected else {
        return namespaces::Namespaces.refine(search);
    };
    let mut resolver = Resolver {
        search,
        classes: HashMap::new(),
        paths: HashMap::new(),
        cold: HashMap::new(),
        composer: None,
        remaining: 64 * 1024 * 1024,
    };
    let method = resolver.search.name.to_ascii_lowercase();
    let mut out = match selected {
        Subject::Method(r) => {
            let owner = match r {
                Some(r) => {
                    let resolved = resolver.owner(r)?;
                    if resolved.is_none() && resolver.search.q.intent == Intent::Implementations {
                        // A broken chain cannot be repaired by an unrelated global match.
                        return Ok(Some(Vec::new()));
                    }
                    resolved
                }
                None => None,
            };
            if resolver.search.q.intent == Intent::References {
                resolver.references(owner, &method)?
            } else {
                resolver.methods(owner, &method)?
            }
        }
        Subject::Type(owner) if resolver.search.q.intent == Intent::Declaration => {
            let classes = resolver.classes(&format!("type:{owner}"))?;
            let declared: Vec<_> = classes
                .iter()
                .filter(|c| c.name == owner)
                .filter_map(|c| resolver.target(c, None, Evidence::Package))
                .collect();
            if declared.is_empty() && !resolver.search.truncated {
                // An imported type may still be available in the configured SDK.
                return namespaces::Namespaces.refine(resolver.search);
            }
            declared
        }
        Subject::Type(owner) => resolver
            .lineage(&owner, true)?
            .iter()
            .filter(|c| c.concrete)
            .filter_map(|c| resolver.target(c, None, Evidence::Package))
            .collect(),
        Subject::Function(full) => {
            let mut out = vec![];
            for id in resolver.files(&format!("fn:{full}"))? {
                let doc = &resolver.search.docs[&id];
                let tree =
                    crate::syntax::parse_source(id.path(), &doc.text, resolver.search.q.cancel)?;
                items(tree.root_node(), &doc.text, |scope, n| {
                    if n.kind() == "function_definition"
                        && n.child_by_field_name("body").is_some()
                        && let Some(id_node) = n.child_by_field_name("name")
                        && scope.local(raw(id_node, &doc.text)) == full
                    {
                        out.extend(doc.target(id.clone(), position(id_node), Evidence::Package))
                    }
                });
            }
            out
        }
    };
    let s = resolver.search;
    out.retain(|t| t.source != *s.q.source || t.position.offset(s.q.text) != Some(s.start));
    if out.len() > LIMIT {
        s.truncated = true;
        out.truncate(LIMIT)
    }
    Ok(Some(out))
}

/// Resolve only installed Composer packages. Keep dependencies out of Git
/// even when their sources are physically inside the current working tree.
pub(super) fn composer_target(id: &SourceId, relative: &Path) -> Option<SourceId> {
    if !source::safe(relative) || LanguageId::detect(relative) != LanguageId::Php {
        return None;
    }
    let mut parts = relative.iter();
    parts.find(|p| *p == "vendor")?;
    let module = Path::new(parts.next()?).join(parts.next()?);
    let file = parts.as_path();
    let package = relative.ancestors().nth(file.components().count())?;
    if !modules::directory(id.project_root(), package) {
        return None;
    }
    let manifest = crate::read_text(
        id.project_root(),
        &package.join("composer.json"),
        512 * 1024,
    )
    .ok()?;
    let meta: serde_json::Value = serde_json::from_str(&manifest).ok()?;
    let name = meta["name"].as_str()?;
    if !name.eq_ignore_ascii_case(module.to_str()?) {
        return None;
    }
    id.at(
        Origin::Dependency {
            root: id.project_root().join(package),
            module: name.into(),
            version: "vendor".into(),
        },
        file,
    )
    .ok()
}
