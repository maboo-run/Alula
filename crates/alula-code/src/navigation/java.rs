//! Source-only Java links used alongside the optional semantic server.
use super::*;
use std::collections::{BTreeSet, HashSet, VecDeque};
use tree_sitter::Node;

fn field<'a>(node: Node<'_>, key: &str, text: &'a str) -> Option<&'a str> {
    Some(&text[node.child_by_field_name(key)?.byte_range()])
}
fn package<'a>(root: Node<'_>, text: &'a str) -> &'a str {
    root.named_children(&mut root.walk())
        .find(|n| n.kind() == "package_declaration")
        .and_then(|n| {
            n.named_children(&mut n.walk())
                .find(|c| matches!(c.kind(), "identifier" | "scoped_identifier"))
        })
        .map_or("", |p| &text[p.byte_range()])
}
fn qualified(root: Node<'_>, text: &str, class: &str) -> String {
    if class.contains('.') {
        return class.to_owned();
    }
    let prefix = namespaces::imported(root, text, class)
        .map(|(p, _)| p)
        .unwrap_or_else(|| package(root, text));
    if prefix.is_empty() {
        class.to_owned()
    } else {
        format!("{prefix}.{class}")
    }
}
pub(super) fn is_type(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "class_declaration"
            | "record_declaration"
            | "enum_declaration"
            | "interface_declaration"
            | "annotation_type_declaration"
    )
}

// Only defer type implementors. Method calls and overrides need their
// individual positions and signatures even when they share a class file.
pub(super) fn implementation_package(root: Node<'_>, search: &Search<'_>) -> Option<String> {
    let leaf =
        root.named_descendant_for_byte_range(search.start, search.start + search.name.len())?;
    let parent = leaf.parent()?;
    if leaf.kind() != "type_identifier"
        && !(is_type(parent) && parent.child_by_field_name("name") == Some(leaf))
        && !(parent.kind() == "scoped_identifier"
            && parent
                .parent()
                .is_some_and(|p| p.kind() == "import_declaration"))
    {
        return None;
    }
    let name = qualified(root, search.q.text, &search.name);
    Some(name.rsplit_once('.').map_or("", |(pkg, _)| pkg).to_owned())
}

/// Only the sigil and the (possibly qualified) name belong to the annotation
/// link. Its arguments can contain their own names and nested annotations.
pub(super) fn annotation_name(root: Node<'_>, at: usize) -> Option<Node<'_>> {
    let mut node = root.descendant_for_byte_range(at, at + 1)?;
    if !matches!(node.kind(), "@" | "identifier" | ".") {
        return None;
    }
    while let Some(path) = node.parent().filter(|n| n.kind() == "scoped_identifier") {
        node = path;
    }
    let annotation = node.parent()?;
    if !matches!(annotation.kind(), "annotation" | "marker_annotation") {
        return None;
    }
    annotation.child_by_field_name("name")
}

fn wildcard_import<'a>(n: Node<'_>, text: &'a str) -> Option<&'a str> {
    if n.kind() != "import_declaration"
        || n.children(&mut n.walk()).any(|c| c.kind() == "static")
        || !n
            .named_children(&mut n.walk())
            .any(|c| c.kind() == "asterisk")
    {
        return None;
    }
    n.named_children(&mut n.walk())
        .find(|c| matches!(c.kind(), "identifier" | "scoped_identifier"))
        .map(|c| &text[c.byte_range()])
}

fn mybatis_annotation(root: Node<'_>, text: &str, name: &str) -> bool {
    const PACKAGE: &str = "org.apache.ibatis.annotations";
    if let Some((prefix, _)) = name
        .rsplit_once('.')
        .or_else(|| namespaces::imported(root, text, name))
    {
        return prefix == PACKAGE;
    }
    root.named_children(&mut root.walk())
        .any(|n| wildcard_import(n, text) == Some(PACKAGE))
}

fn sql_annotation(root: Node<'_>, method: Node<'_>, text: &str) -> Option<usize> {
    let modifiers = method.named_child(0).filter(|n| n.kind() == "modifiers")?;
    for n in modifiers.named_children(&mut modifiers.walk()) {
        if n.kind() == "annotation"
            && let Some(name) = n.child_by_field_name("name")
            && matches!(
                text[name.byte_range()].rsplit('.').next()?,
                "Select"
                    | "Update"
                    | "Insert"
                    | "Delete"
                    | "SelectProvider"
                    | "InsertProvider"
                    | "UpdateProvider"
                    | "DeleteProvider"
            )
            && mybatis_annotation(root, text, &text[name.byte_range()])
        {
            return Some(name.start_byte());
        }
    }
    None
}

pub(super) fn declarations(
    search: &mut Search<'_>,
    owner: &str,
    member: Option<&str>,
) -> Result<Vec<Target>> {
    candidates(search, owner, member, Lookup::Declaration)
}

#[derive(Clone, Copy)]
enum Lookup<'a> {
    Declaration,
    Annotation(&'a [String]),
    Sql,
    Body(usize),
}

// A raw qualified name locates the inheritance edge. Carry concrete
// arguments along simple substitutions (e.g. Child<T> implements Base<T>)
// so a Base<String> call does not select a Base<Integer> implementation.
fn type_parts(ty: &str) -> (&str, Vec<String>) {
    let Some((base, args)) = ty.split_once('<') else {
        return (ty.trim(), vec![]);
    };
    let Some(args) = args.strip_suffix('>').filter(|args| !args.contains('<')) else {
        return (base.trim(), vec![]);
    };
    (
        base.trim(),
        args.split(',').map(|s| s.trim().to_owned()).collect(),
    )
}

fn bases(ty: Node<'_>) -> Vec<Node<'_>> {
    let mut parents = vec![];
    for clause in ty.named_children(&mut ty.walk()).filter(|c| {
        matches!(
            c.kind(),
            "superclass" | "super_interfaces" | "extends_interfaces"
        )
    }) {
        let list = clause
            .named_child(0)
            .filter(|n| n.kind() == "type_list")
            .unwrap_or(clause);
        for parent in list
            .named_children(&mut list.walk())
            .filter(|n| !n.is_extra())
        {
            parents.push(parent);
        }
    }
    parents
}

// Without an index, scanning once per intermediary class would multiply the
// cold byte budget by the depth of the hierarchy. Record candidate paths
// once, then verify the exact package and type arguments on each visited edge.
fn cold_edges(search: &mut Search<'_>) -> Result<HashMap<String, BTreeSet<PathBuf>>> {
    let mut edges = HashMap::<String, BTreeSet<PathBuf>>::new();
    let cancel = search.q.cancel;
    search.visit_cold(LanguageId::Java, |path, text| {
        if !text.contains("extends") && !text.contains("implements") {
            return Ok(true);
        }
        let tree = crate::syntax::parse_source(path, text, cancel)?;
        let root = tree.root_node();
        for ty in root
            .named_children(&mut root.walk())
            .filter(|n| is_type(*n))
        {
            check_cancel(cancel)?;
            for base in bases(ty) {
                let (name, _) = type_parts(&text[base.byte_range()]);
                let name = name.rsplit('.').next().unwrap();
                edges
                    .entry(name.into())
                    .or_default()
                    .insert(path.to_owned());
            }
        }
        Ok(true)
    })?;
    Ok(edges)
}

fn child_arguments(
    ty: Node<'_>,
    root: Node<'_>,
    text: &str,
    owner: &str,
    args: &[String],
) -> Option<Vec<String>> {
    let params = ty
        .child_by_field_name("type_parameters")
        .map(|p| {
            p.named_children(&mut p.walk())
                .filter_map(|t| t.named_child(0).map(|n| &text[n.byte_range()]))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    'edge: for parent in bases(ty) {
        let (base, types) = type_parts(&text[parent.byte_range()]);
        if qualified(root, text, base) != owner {
            continue;
        }
        let mut bound = vec![String::new(); params.len()];
        for (expected, actual) in args.iter().zip(&types) {
            if expected.is_empty() || expected.starts_with('?') {
                continue;
            }
            if let Some(i) = params.iter().position(|n| n == actual) {
                bound[i] = expected.clone();
            } else if expected.rsplit('.').next() != actual.rsplit('.').next() {
                continue 'edge;
            }
        }
        return Some(bound);
    }
    None
}

fn descendants(
    search: &mut Search<'_>,
    owner: String,
    args: Vec<String>,
    arity: Option<usize>,
) -> Result<Vec<Target>> {
    let cold = if search.index.is_none() {
        Some(cold_edges(search)?)
    } else {
        None
    };
    let mut queue = VecDeque::from([(owner, args)]);
    let mut seen = HashSet::new();
    let mut hits = vec![];
    let member = search.name.clone();
    let cancel = search.q.cancel;
    while let Some((owner, args)) = queue.pop_front() {
        check_cancel(cancel)?;
        if !seen.insert(owner.clone()) {
            continue;
        }
        if seen.len() > 64 {
            search.truncated = true;
            break;
        }
        let name = owner.rsplit('.').next().unwrap();
        let mut files = if let Some(cold) = &cold {
            cold.get(name).cloned().unwrap_or_default()
        } else {
            search
                .symbols(name, SymbolKind::Reference)?
                .into_iter()
                .map(|s| s.path)
                .collect()
        };
        files.insert(search.q.source.path().to_owned());
        for file in files {
            let id = search.q.source.at(Origin::Project, &file)?;
            let Some(doc) = search.load(&id)? else {
                continue;
            };
            if !doc.text.contains(name) {
                continue;
            }
            let tree = crate::syntax::parse_source(&file, &doc.text, cancel)?;
            let root = tree.root_node();
            for ty in root
                .named_children(&mut root.walk())
                .filter(|n| is_type(*n))
            {
                check_cancel(cancel)?;
                let Some(args) = child_arguments(ty, root, &doc.text, &owner, &args) else {
                    continue;
                };
                let Some(child) = ty.child_by_field_name("name") else {
                    continue;
                };
                let child_name = qualified(root, &doc.text, &doc.text[child.byte_range()]);
                if seen.contains(&child_name) {
                    continue;
                }
                queue.push_back((child_name, args));
                let mut add = |n: Node<'_>| {
                    let p = n.start_position();
                    if let Some(t) = doc.target(
                        id.clone(),
                        Position {
                            row: p.row,
                            byte: p.column,
                        },
                        Evidence::Package,
                    ) {
                        hits.push(t);
                    }
                };
                let Some(arity) = arity else {
                    if ty.kind() != "interface_declaration" && !modifier(ty, "abstract") {
                        add(child);
                    }
                    continue;
                };
                let Some(body) = ty.child_by_field_name("body") else {
                    continue;
                };
                for method in body.named_children(&mut body.walk()) {
                    if method.kind() == "method_declaration"
                        && field(method, "name", &doc.text) == Some(&member)
                        && method.child_by_field_name("body").is_some()
                        && method
                            .child_by_field_name("parameters")
                            .is_some_and(|p| p.named_child_count() == arity)
                        && !modifier(method, "static")
                        && !modifier(method, "private")
                    {
                        add(method.child_by_field_name("name").unwrap());
                    }
                }
            }
        }
        if hits.len() >= LIMIT {
            hits.truncate(LIMIT);
            search.truncated = true;
            break;
        }
    }
    Ok(hits)
}

fn modifier(node: Node<'_>, key: &str) -> bool {
    node.named_child(0).is_some_and(|mods| {
        mods.kind() == "modifiers" && mods.children(&mut mods.walk()).any(|m| m.kind() == key)
    })
}

fn type_sources(
    search: &mut Search<'_>,
    prefix: &str,
    class: &str,
    lookup: Lookup<'_>,
) -> Result<Vec<SourceId>> {
    let mut files = BTreeSet::new();
    if search.lang == LanguageId::Java {
        files.insert(search.q.source.path().to_owned());
    }
    for hit in search.symbols_for(LanguageId::Java, class, SymbolKind::Definition)? {
        files.insert(hit.path);
    }
    let mut ids = files
        .iter()
        .map(|path| search.q.source.at(Origin::Project, path))
        .collect::<Result<Vec<_>>>()?;
    if let Lookup::Annotation(imports) = lookup
        && search.sdk.is_some()
    {
        // SDK lookup checks the path. Verify the actual package and @interface
        // in the same pass as project declarations, even for java.lang.*.
        let paths: Vec<_> = std::iter::once(prefix)
            .chain(imports.iter().map(String::as_str))
            .map(|p| {
                PathBuf::from(p.replace('.', "/"))
                    .join(class)
                    .with_extension("java")
            })
            .collect();
        if let Some(hit) = sdk::imported(search, &paths, class)?.first() {
            ids.push(hit.source.clone());
        }
    }
    Ok(ids)
}

fn candidates(
    search: &mut Search<'_>,
    owner: &str,
    member: Option<&str>,
    lookup: Lookup<'_>,
) -> Result<Vec<Target>> {
    let (prefix, class) = owner.rsplit_once('.').unwrap_or(("", owner));
    let mut out = vec![];
    let mut on_demand = vec![];
    let mut shadowed = false;
    let cancel = search.q.cancel;
    for id in type_sources(search, prefix, class, lookup)? {
        let Some(doc) = search.load(&id)? else {
            continue;
        };
        let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
        let root = tree.root_node();
        let actual_package = package(root, &doc.text);
        // A declaration in the same package wins over on-demand imports.
        // Check every imported package in one scan, including before indexing.
        let dest = if actual_package == prefix {
            &mut out
        } else if let Lookup::Annotation(imports) = lookup
            && imports.iter().any(|p| p == actual_package)
        {
            &mut on_demand
        } else {
            continue;
        };
        let mut add = |offset| {
            if let Some(pos) = Position::at(&doc.text, offset)
                && let Some(t) = doc.target(id.clone(), pos, Evidence::Package)
            {
                dest.push(t)
            }
        };
        for ty in root
            .named_children(&mut root.walk())
            .filter(|n| is_type(*n))
        {
            if field(ty, "name", &doc.text) != Some(class) {
                continue;
            }
            if matches!(lookup, Lookup::Annotation(_)) && ty.kind() != "annotation_type_declaration"
            {
                shadowed |= actual_package == prefix;
                continue;
            }
            let Some(method) = member else {
                add(ty.child_by_field_name("name").unwrap().start_byte());
                continue;
            };
            let Some(body) = ty.child_by_field_name("body") else {
                continue;
            };
            for item in body.named_children(&mut body.walk()) {
                if item.kind() == "method_declaration"
                    && field(item, "name", &doc.text) == Some(method)
                {
                    match lookup {
                        Lookup::Sql => {
                            if let Some(offset) = sql_annotation(root, item, &doc.text) {
                                add(offset);
                            }
                        }
                        Lookup::Body(arity)
                            if item.child_by_field_name("body").is_none()
                                || !item
                                    .child_by_field_name("parameters")
                                    .is_some_and(|p| p.named_child_count() == arity) => {}
                        _ => add(item.child_by_field_name("name").unwrap().start_byte()),
                    }
                }
            }
        }
    }
    Ok(if out.is_empty() && !shadowed {
        on_demand
    } else {
        out
    })
}

// Recognize Javadoc and explicit Type#method links without adding prose to
// the reference index. Plain mentions should not create false incoming calls.
fn comment_link(
    search: &mut Search<'_>,
    root: Node<'_>,
    comment: Node<'_>,
) -> Result<Option<Vec<Target>>> {
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?P<tag>@(?:link|linkplain|see)\s+)?",
            r"(?:(?P<owner>[\w$]+(?:\.[\w$]+)*)(?:#(?P<method>[\w$]+))?",
            r"|#(?P<local>[\w$]+))",
        ))
        .unwrap()
    });
    let text = search.q.text;
    let at = search.start - comment.start_byte();
    for caps in LINK.captures_iter(&text[comment.byte_range()]) {
        let hit = |key| caps.name(key).is_some_and(|m| m.range().contains(&at));
        if !hit("owner") && !hit("method") && !hit("local") {
            continue;
        }
        if caps.name("tag").is_none() && caps.name("method").is_none() {
            continue;
        }
        let owner = caps.name("owner").map(|m| m.as_str()).or_else(|| {
            let mut node = comment;
            while let Some(parent) = node.parent() {
                if is_type(parent) {
                    return field(parent, "name", text);
                }
                node = parent;
            }
            None
        });
        if let Some(owner) = owner {
            let class = qualified(root, text, owner);
            let method = caps
                .name("method")
                .or_else(|| caps.name("local"))
                .filter(|_| !hit("owner"))
                .map(|m| m.as_str());
            return Ok(Some(declarations(search, &class, method)?));
        }
    }
    Ok(None)
}

fn receiver<'a>(call: Node<'_>, text: &'a str, implementation: bool) -> Option<&'a str> {
    let raw = field(call, "object", text).or(implementation.then_some("this"))?;
    let object = raw.strip_prefix("this.").unwrap_or(raw);
    let mut node = call;
    while let Some(parent) = node.parent() {
        if raw == object && parent.kind() == "block" {
            // Only preceding declarations in enclosing blocks are in scope.
            for decl in parent
                .named_children(&mut parent.walk())
                .take_while(|n| n.start_byte() < node.start_byte())
                .filter(|n| n.kind() == "local_variable_declaration")
            {
                if decl
                    .children_by_field_name("declarator", &mut decl.walk())
                    .any(|v| field(v, "name", text) == Some(object))
                {
                    return field(decl, "type", text);
                }
            }
        }
        if raw == object
            && let Some(params) = parent.child_by_field_name("parameters")
            && let Some(param) = params
                .named_children(&mut params.walk())
                .find(|v| field(*v, "name", text) == Some(object))
        {
            return field(param, "type", text);
        }
        if parent.kind() == "class_body" {
            if implementation && raw == "this" {
                return field(parent.parent()?, "name", text);
            }
            for decl in parent
                .named_children(&mut parent.walk())
                .filter(|n| n.kind() == "field_declaration")
            {
                if decl
                    .children_by_field_name("declarator", &mut decl.walk())
                    .any(|v| field(v, "name", text) == Some(object))
                {
                    return field(decl, "type", text);
                }
            }
            break;
        }
        node = parent;
    }
    None
}

// Only links that aren't part of Java semantics take priority over the LSP.
// Keep the receiver and arity for offline resolution if the server declines.
pub(super) enum Link {
    None,
    Direct(Vec<Target>),
    Annotation {
        package: String,
        wildcards: Vec<String>,
    },
    Method {
        owner: String,
        arity: usize,
        args: Vec<String>,
    },
    Type(String, Vec<String>),
}
pub(super) fn link(
    search: &mut Search<'_>,
    root: Node<'_>,
    smart: bool,
    symbol: bool,
) -> Result<Link> {
    if !smart && search.q.intent == Intent::References {
        return Ok(Link::None);
    }
    let text = search.q.text;
    if let Some(name) = annotation_name(root, search.start)
        && name.end_byte() == search.start + search.name.len()
    {
        search.q.intent = Intent::Declaration;
        let explicit = field(name, "scope", text)
            .or_else(|| namespaces::imported(root, text, &search.name).map(|(p, _)| p));
        let mut wildcards = Vec::new();
        if explicit.is_none() {
            wildcards.push("java.lang".to_owned());
            wildcards.extend(
                root.named_children(&mut root.walk())
                    .filter_map(|n| wildcard_import(n, text).map(str::to_owned)),
            );
        }
        return Ok(Link::Annotation {
            package: explicit.unwrap_or_else(|| package(root, text)).to_owned(),
            wildcards,
        });
    }
    if search.q.source.git_path().is_none() {
        return Ok(Link::None);
    }
    let Some(leaf) =
        root.named_descendant_for_byte_range(search.start, search.start + search.name.len())
    else {
        return Ok(Link::None);
    };
    if matches!(leaf.kind(), "line_comment" | "block_comment") {
        return Ok(comment_link(search, root, leaf)?.map_or(Link::None, Link::Direct));
    }
    let Some(parent) = leaf.parent() else {
        return Ok(Link::None);
    };
    let implementation = search.q.intent == Intent::Implementations;
    if symbol && implementation && leaf.kind() == "type_identifier" {
        let mut ty = leaf;
        while let Some(container) = ty
            .parent()
            .filter(|p| matches!(p.kind(), "generic_type" | "scoped_type_identifier"))
        {
            ty = container;
        }
        let (raw, args) = type_parts(&text[ty.byte_range()]);
        if raw.rsplit('.').next() == Some(&search.name) {
            return Ok(Link::Type(qualified(root, text, raw), args));
        }
    }
    if !symbol || parent.child_by_field_name("name") != Some(leaf) {
        return Ok(Link::None);
    }
    let member = search.name.clone();
    let (owner, params, args) = match parent.kind() {
        "interface_declaration" | "class_declaration" if implementation => {
            return Ok(Link::Type(qualified(root, text, &member), vec![]));
        }
        "method_declaration" if smart || implementation => {
            let Some(ty) = parent.parent().and_then(|n| n.parent()).filter(|n| {
                n.kind() == "interface_declaration"
                    || (implementation && n.kind() == "class_declaration")
            }) else {
                return Ok(Link::None);
            };
            let Some(class) = field(ty, "name", text) else {
                return Ok(Link::None);
            };
            (qualified(root, text, class), "parameters", vec![])
        }
        "method_invocation" => {
            let Some(class) = receiver(parent, text, implementation) else {
                return Ok(Link::None);
            };
            let (class, args) = type_parts(class);
            (qualified(root, text, class), "arguments", args)
        }
        _ => return Ok(Link::None),
    };
    if implementation || parent.kind() == "method_declaration" {
        let mut hits = mybatis::lookup(search, &owner, &member, "statement")?;
        if hits.is_empty() && implementation {
            hits = candidates(search, &owner, Some(&member), Lookup::Sql)?;
        }
        if !hits.is_empty() {
            search.q.intent = Intent::Implementations;
            return Ok(Link::Direct(hits));
        }
    }
    let arity = parent
        .child_by_field_name(params)
        .map_or(0, |n| n.named_child_count());
    Ok(Link::Method { owner, arity, args })
}

impl Link {
    pub(super) fn fallback(self, search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
        if let Self::Annotation { package, wildcards } = self {
            if search.q.source.git_path().is_none() {
                return Ok(Some(vec![]));
            }
            let owner = format!("{package}.{}", search.name);
            return candidates(search, &owner, None, Lookup::Annotation(&wildcards)).map(Some);
        }
        if let Self::Type(owner, args) = self {
            return Ok(Some(descendants(search, owner, args, None)?));
        }
        if let Self::Method { owner, arity, args } = self {
            let member = search.name.clone();
            match search.q.intent {
                Intent::Declaration => {
                    let hits = declarations(search, &owner, Some(&member))?;
                    if !hits.is_empty() {
                        return Ok(Some(hits));
                    }
                }
                Intent::Implementations => {
                    let mut hits = descendants(search, owner.clone(), args, Some(arity))?;
                    if hits.is_empty() {
                        hits = candidates(search, &owner, Some(&member), Lookup::Body(arity))?;
                        hits.retain(|t| {
                            t.source != *search.q.source
                                || t.position.offset(search.q.text) != Some(search.start)
                        });
                    }
                    return Ok(Some(hits));
                }
                _ => {}
            }
        }
        namespaces::Namespaces.refine(search)
    }
}
